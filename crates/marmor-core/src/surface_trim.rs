//! Profiled relief projected from a planar guide onto a host mesh.

use crate::bvh::TriBvh;
use crate::curve_geom::{make_sweep_shaped, CurveShape};
use crate::math::Vec3;
use crate::{MeshInvariants, PolyMesh};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy)]
pub struct TrimOptions {
    pub direction: Vec3,
    pub limit: f64,
    pub tolerance: f64,
    pub step: f64,
    pub max_triangles: usize,
    pub closed: bool,
}

#[derive(Debug)]
pub struct TrimReport {
    pub triangles: usize,
    pub max_probe_error: f64,
}

struct Projector {
    host: TriBvh,
    origin: Vec3,
    x: Vec3,
    y: Vec3,
    up: Vec3,
    limit: f64,
}

impl Projector {
    fn project(&self, local: Vec3) -> Result<Vec3, String> {
        let start = self.origin + self.x * local.x + self.y * local.y;
        let direction = -self.up;
        let hit = self
            .host
            .raycast_range(start, direction, 1e-7, self.limit, None)
            .ok_or_else(|| {
                format!(
                    "projection missed host from ({:.6}, {:.6}, {:.6})",
                    start.x, start.y, start.z
                )
            })?;
        if hit.normal.dot(direction) >= -0.05 {
            return Err(format!(
                "projection hit a back-facing or grazing surface at ({:.6}, {:.6}, {:.6})",
                hit.point.x, hit.point.y, hit.point.z
            ));
        }
        Ok(hit.point + self.up * local.z)
    }
}

#[derive(Clone, Copy)]
struct Vertex {
    local: Vec3,
    world: Vec3,
}

#[derive(Clone, Copy)]
struct Triangle {
    vertices: [usize; 3],
    uv: [[f32; 2]; 3],
    parent: usize,
}

type Edge = (usize, usize);

fn edge(a: usize, b: usize) -> Edge {
    (a.min(b), a.max(b))
}

fn midpoint(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
}

fn seed_guide(
    guide: &[Vec3],
    profile_len: usize,
    options: &TrimOptions,
) -> Result<Vec<Vec3>, String> {
    let segments = guide.len() - usize::from(!options.closed);
    let max_segments = (options.max_triangles / (2 * profile_len)).min(4095);
    let mut result = Vec::new();
    for i in 0..segments {
        let (a, b) = (guide[i], guide[(i + 1) % guide.len()]);
        let subdivisions = ((b - a).len() / (0.5 * options.step)).ceil().max(1.0) as usize;
        if subdivisions > max_segments.saturating_sub(result.len()) {
            return Err("trim exceeds triangle budget when sampling the guide".into());
        }
        result.extend((0..subdivisions).map(|j| a.lerp(b, j as f64 / subdivisions as f64)));
    }
    if !options.closed {
        result.push(guide[guide.len() - 1]);
    }
    Ok(result)
}

/// Insert a shared edge midpoint into the child which still has that original edge.
fn bisect(children: &mut Vec<Triangle>, a: usize, b: usize, mid: usize) -> Result<(), String> {
    for child in children.iter_mut() {
        for i in 0..3 {
            let j = (i + 1) % 3;
            if child.vertices[i] == a && child.vertices[j] == b {
                let k = (i + 2) % 3;
                let c = child.vertices[k];
                let [u, v, w] = [child.uv[i], child.uv[j], child.uv[k]];
                let m = midpoint(u, v);
                let parent = child.parent;
                *child = Triangle {
                    vertices: [a, mid, c],
                    uv: [u, m, w],
                    parent,
                };
                children.push(Triangle {
                    vertices: [mid, b, c],
                    uv: [m, v, w],
                    parent,
                });
                return Ok(());
            }
        }
    }
    Err("cannot split trim edge".into())
}

/// Create a trim solid. Guide points lie on a plane perpendicular to the projection direction.
/// Profile coordinates are lateral position and height measured opposite the ray direction.
pub fn surface_trim(
    host: &PolyMesh,
    path: &[Vec3],
    profile: &[(f64, f64)],
    options: &TrimOptions,
    op_id: u32,
) -> Result<(PolyMesh, TrimReport), String> {
    let up = -options.direction.normalized();
    if !options.direction.is_finite()
        || up.len_sq() < 0.5
        || [options.limit, options.tolerance, options.step]
            .iter()
            .any(|x| !x.is_finite() || *x <= 1e-7)
    {
        return Err(
            "provide a finite direction and positive limit, tolerance and step above 1e-7".into(),
        );
    }
    let minimum = if options.closed { 3 } else { 2 };
    if !(minimum..=256).contains(&path.len()) || path.iter().any(|p| !p.is_finite()) {
        return Err(format!("guide needs {minimum} to 256 finite points"));
    }
    if !(3..=128).contains(&profile.len())
        || profile
            .iter()
            .any(|(x, z)| !x.is_finite() || !z.is_finite() || *z < 0.0)
        || !profile
            .iter()
            .zip(profile.iter().cycle().skip(1))
            .any(|(a, b)| a.1 == 0.0 && b.1 == 0.0 && a != b)
    {
        return Err(
            "profile needs 3 to 128 finite points, nonnegative heights and an edge at height zero"
                .into(),
        );
    }
    if !(4..=200_000).contains(&options.max_triangles) {
        return Err("triangle budget must be between 4 and 200000".into());
    }
    let origin = path[0];
    let first = path[1] - origin;
    let x = (first - up * first.dot(up)).normalized();
    if x.len_sq() < 0.5 {
        return Err("first guide segment needs length in the projection plane".into());
    }
    let y = up.cross(x);
    let guide: Vec<_> = path
        .iter()
        .map(|p| {
            let p = *p - origin;
            Vec3::new(p.dot(x), p.dot(y), p.dot(up))
        })
        .collect();
    if guide.iter().any(|p| p.z.abs() > 1e-7) {
        return Err("guide must be planar and perpendicular to the projection direction".into());
    }
    let guide: Vec<_> = guide
        .into_iter()
        .map(|p| Vec3::new(p.x, p.y, 0.0))
        .collect();
    let guide = seed_guide(&guide, profile.len(), options)?;
    let base = {
        let _uvs = crate::gen_uvs::scope(true);
        make_sweep_shaped(
            profile,
            &guide,
            options.closed,
            &CurveShape::default(),
            op_id,
        )?
        .triangulated()
    };
    if base.faces.len() > options.max_triangles {
        return Err("trim exceeds triangle budget before projection".into());
    }
    let projector = Projector {
        host: TriBvh::build(host),
        origin,
        x,
        y,
        up,
        limit: options.limit,
    };
    let mut vertices = base
        .verts
        .iter()
        .map(|&local| {
            projector
                .project(local)
                .map(|world| Vertex { local, world })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut faces = base
        .faces
        .iter()
        .enumerate()
        .map(|(parent, face)| {
            let vertices = face
                .verts
                .as_slice()
                .try_into()
                .map_err(|_| "trim sweep did not triangulate")?;
            let uv = face
                .uvs
                .as_slice()
                .try_into()
                .map_err(|_| "trim sweep did not produce corner UVs")?;
            Ok::<_, &str>(Triangle {
                vertices,
                uv,
                parent,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    for _ in 0..16 {
        let (split, probes, error) = refinement(&vertices, &faces, &projector, options)?;
        if split.is_empty() {
            let mut mesh = PolyMesh::new();
            mesh.origin = origin;
            mesh.verts = vertices.into_iter().map(|v| v.world).collect();
            for face in &faces {
                let tags = &base.faces[face.parent].tags;
                let index = mesh.add_face_with_tags(
                    smallvec::SmallVec::from_slice(&face.vertices),
                    op_id,
                    None,
                    tags,
                );
                mesh.faces[index].add_tag("surface_trim");
                mesh.faces[index].uvs = face.uv.into_iter().collect();
            }
            let invariants = MeshInvariants::compute(&mesh);
            if !invariants.is_valid_solid() || invariants.degenerate_faces != 0 {
                return Err(format!(
                    "projected trim fails solid validation: {}, degenerate faces={}",
                    invariants.summary_line("surface_trim"),
                    invariants.degenerate_faces
                ));
            }
            if crate::boolean::has_self_intersections(&mesh) {
                return Err(
                    "projected trim intersects itself; widen the guide turns or narrow the profile"
                        .into(),
                );
            }
            return Ok((
                mesh,
                TrimReport {
                    triangles: faces.len(),
                    max_probe_error: error,
                },
            ));
        }

        let midpoint_ids: BTreeMap<_, _> = split
            .into_iter()
            .map(|e| {
                let index = vertices.len();
                vertices.push(probes[&e]);
                (e, index)
            })
            .collect();
        let mut next = Vec::new();
        for face in faces {
            let [a, b, c] = face.vertices;
            let edges = [(a, b), (b, c), (c, a)];
            let mids = edges.map(|(a, b)| midpoint_ids.get(&edge(a, b)).copied());
            if let [Some(ab), Some(bc), Some(ca)] = mids {
                let [u, v, w] = face.uv;
                let [uv, vw, wu] = [midpoint(u, v), midpoint(v, w), midpoint(w, u)];
                for (vertices, uv) in [
                    ([a, ab, ca], [u, uv, wu]),
                    ([ab, b, bc], [uv, v, vw]),
                    ([ca, bc, c], [wu, vw, w]),
                    ([ab, bc, ca], [uv, vw, wu]),
                ] {
                    next.push(Triangle {
                        vertices,
                        uv,
                        parent: face.parent,
                    });
                }
            } else {
                let mut children = vec![face];
                for ((from, to), mid) in edges.into_iter().zip(mids) {
                    if let Some(mid) = mid {
                        bisect(&mut children, from, to, mid)?;
                    }
                }
                next.extend(children);
            }
            if next.len() > options.max_triangles {
                return Err("trim exceeds triangle budget during projection refinement".into());
            }
        }
        faces = next;
    }
    Err(
        "trim projection did not converge; check for discontinuities or increase the tolerance"
            .into(),
    )
}

type Refinement = (BTreeSet<Edge>, BTreeMap<Edge, Vertex>, f64);

fn refinement(
    vertices: &[Vertex],
    faces: &[Triangle],
    projector: &Projector,
    options: &TrimOptions,
) -> Result<Refinement, String> {
    let mut split = BTreeSet::new();
    let mut probes = BTreeMap::new();
    let mut maximum: f64 = 0.0;
    for face in faces {
        let [a, b, c] = face.vertices;
        let edges = [edge(a, b), edge(b, c), edge(c, a)];
        for e @ (lo, hi) in edges {
            if let std::collections::btree_map::Entry::Vacant(entry) = probes.entry(e) {
                let (a, b) = (vertices[lo], vertices[hi]);
                let local = a.local.lerp(b.local, 0.5);
                let world = projector.project(local)?;
                let error = (world - a.world.lerp(b.world, 0.5)).len();
                let span = b.local - a.local;
                maximum = maximum.max(error);
                if error > options.tolerance || span.x.hypot(span.y) > options.step {
                    split.insert(e);
                }
                entry.insert(Vertex { local, world });
            }
        }
        let [a, b, c] = face.vertices.map(|index| vertices[index]);
        let local = (a.local + b.local + c.local) / 3.0;
        let linear = (a.world + b.world + c.world) / 3.0;
        let error = (projector.project(local)? - linear).len();
        maximum = maximum.max(error);
        if error > options.tolerance && !edges.iter().any(|e| split.contains(e)) {
            let longest = edges
                .into_iter()
                .max_by(|&(a, b), &(c, d)| {
                    let lhs = vertices[b].local - vertices[a].local;
                    let rhs = vertices[d].local - vertices[c].local;
                    lhs.x.hypot(lhs.y).total_cmp(&rhs.x.hypot(rhs.y))
                })
                .ok_or("trim triangle has no edges")?;
            split.insert(longest);
        }
    }
    Ok((split, probes, maximum))
}
