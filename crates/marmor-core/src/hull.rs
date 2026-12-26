//! 3D convex hull (Blender's Convex Hull operator and Geometry Nodes Convex Hull).
//!
//! Incremental quickhull: start from a tetrahedron of extreme points, repeatedly add the point
//! farthest outside a face, replace the faces it sees by a fan to their horizon. As Blender's
//! operator (Join Triangles on, 40 degrees / 40 degrees), the hull triangles are then joined into
//! quads where they make a good one (the hull of a box is six quads, a torus's flat cap stays
//! triangles); `planar` joins each flat region into one convex polygon instead.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::SmallVec;
use crate::hash::HashMap;

struct HullFace {
    v: [usize; 3],
    n: Vec3,
    d: f64,
    outside: Vec<usize>,
    alive: bool,
}

impl HullFace {
    fn new(pts: &[Vec3], v: [usize; 3]) -> Self {
        let n = (pts[v[1]] - pts[v[0]]).cross(pts[v[2]] - pts[v[0]]).normalized();
        Self { v, n, d: n.dot(pts[v[0]]), outside: Vec::new(), alive: true }
    }
    fn dist(&self, p: Vec3) -> f64 {
        self.n.dot(p) - self.d
    }
}

/// Outward triangles, centred points and tolerance of a hull.
type HullCore = (Vec<[usize; 3]>, Vec<Vec3>, f64);

/// Quickhull: the outward triangles, the centred points and the tolerance.
fn hull_core(points: &[Vec3]) -> Result<HullCore, String> {
    if let Some(p) = points.iter().find(|p| !p.is_finite()) {
        return Err(format!("convex hull: point ({}, {}, {}) is not finite", p.x, p.y, p.z));
    }
    if points.len() < 4 {
        return Err(format!("convex hull: needs at least 4 points, got {}", points.len()));
    }
    let mut lo = points[0];
    let mut hi = points[0];
    for &p in points {
        lo = lo.min(p);
        hi = hi.max(p);
    }
    let scale = (hi - lo).len().fmax(lo.len()).fmax(hi.len()).fmax(1e-300);
    let eps = 1e-10 * scale;
    // Work relative to the box centre for precision.
    let c = (lo + hi) * 0.5;
    let pts: Vec<Vec3> = points.iter().map(|&p| p - c).collect();

    // Initial tetrahedron: the farthest pair of axis extremes, then the farthest point from that
    // line, then from that plane.
    let mut ext = [0usize; 6];
    for (i, p) in pts.iter().enumerate() {
        for (axis, (k_lo, k_hi)) in [(0usize, (0usize, 1usize)), (1, (2, 3)), (2, (4, 5))] {
            let c = |q: &Vec3| [q.x, q.y, q.z][axis];
            if c(p) < c(&pts[ext[k_lo]]) {
                ext[k_lo] = i;
            }
            if c(p) > c(&pts[ext[k_hi]]) {
                ext[k_hi] = i;
            }
        }
    }
    let (mut i0, mut i1, mut best) = (0, 0, -1.0);
    for a in 0..6 {
        for b in (a + 1)..6 {
            let d = (pts[ext[a]] - pts[ext[b]]).len_sq();
            if d > best {
                best = d;
                i0 = ext[a];
                i1 = ext[b];
            }
        }
    }
    if best.sqrt() <= eps {
        return Err("convex hull: all points coincide, the hull has no volume".into());
    }
    let dir = (pts[i1] - pts[i0]).normalized();
    let (i2, d2) = pts
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let r = p - pts[i0];
            (i, (r - dir * r.dot(dir)).len())
        })
        .fold((0, -1.0), |acc, x| if x.1 > acc.1 { x } else { acc });
    if d2 <= eps {
        return Err("convex hull: all points lie on one line, the hull has no volume".into());
    }
    let nrm = (pts[i1] - pts[i0]).cross(pts[i2] - pts[i0]).normalized();
    let (i3, d3) = pts
        .iter()
        .enumerate()
        .map(|(i, &p)| (i, (p - pts[i0]).dot(nrm)))
        .fold((0, 0.0f64), |acc, x| if x.1.abs() > acc.1.abs() { x } else { acc });
    if d3.abs() <= eps {
        return Err("convex hull: all points lie in one plane, the hull has no volume".into());
    }

    let mut faces: Vec<HullFace> = Vec::new();
    let mut edge_face: HashMap<(usize, usize), usize> = HashMap::default();
    let push_face = |faces: &mut Vec<HullFace>, edge_face: &mut HashMap<(usize, usize), usize>, v: [usize; 3]| {
        let fi = faces.len();
        faces.push(HullFace::new(&pts, v));
        for k in 0..3 {
            edge_face.insert((v[k], v[(k + 1) % 3]), fi);
        }
        fi
    };
    // Orient the tetrahedron so every face looks away from the fourth vertex.
    let tet = if d3 > 0.0 { [i0, i2, i1, i3] } else { [i0, i1, i2, i3] };
    let [a, b, cc, d] = tet;
    for v in [[a, b, cc], [a, d, b], [b, d, cc], [cc, d, a]] {
        push_face(&mut faces, &mut edge_face, v);
    }
    let mut pending: Vec<usize> = vec![0, 1, 2, 3];
    let in_tet = [i0, i1, i2, i3];
    for (i, &p) in pts.iter().enumerate() {
        if in_tet.contains(&i) {
            continue;
        }
        assign(&mut faces, &[0, 1, 2, 3], i, p, eps);
    }

    while let Some(fi) = pending.pop() {
        if !faces[fi].alive || faces[fi].outside.is_empty() {
            continue;
        }
        let eye = *faces[fi]
            .outside
            .iter()
            .max_by(|&&x, &&y| faces[fi].dist(pts[x]).total_cmp(&faces[fi].dist(pts[y])))
            .expect("non-empty outside set");
        let ep = pts[eye];
        // Faces the eye sees, found by walking across edges from `fi`.
        let mut visible = vec![fi];
        let mut seen: HashMap<usize, bool> = HashMap::default();
        seen.insert(fi, true);
        let mut k = 0;
        while k < visible.len() {
            let f = visible[k];
            k += 1;
            let v = faces[f].v;
            for e in 0..3 {
                let nb = edge_face[&(v[(e + 1) % 3], v[e])];
                if seen.contains_key(&nb) {
                    continue;
                }
                let vis = faces[nb].dist(ep) > eps;
                seen.insert(nb, vis);
                if vis {
                    visible.push(nb);
                }
            }
        }
        let mut horizon: Vec<(usize, usize)> = Vec::new();
        for &f in &visible {
            let v = faces[f].v;
            for e in 0..3 {
                let (x, y) = (v[e], v[(e + 1) % 3]);
                let nb = edge_face[&(y, x)];
                if !seen.get(&nb).copied().unwrap_or(false) {
                    horizon.push((x, y));
                }
            }
        }
        let mut orphans: Vec<usize> = Vec::new();
        for &f in &visible {
            faces[f].alive = false;
            orphans.append(&mut faces[f].outside);
            let v = faces[f].v;
            for e in 0..3 {
                edge_face.remove(&(v[e], v[(e + 1) % 3]));
            }
        }
        let mut new_faces = Vec::with_capacity(horizon.len());
        for (x, y) in horizon {
            new_faces.push(push_face(&mut faces, &mut edge_face, [x, y, eye]));
        }
        for o in orphans {
            if o != eye {
                assign(&mut faces, &new_faces, o, pts[o], eps);
            }
        }
        pending.extend(new_faces.iter().copied().filter(|&f| !faces[f].outside.is_empty()));
    }

    let tris: Vec<[usize; 3]> = faces.iter().filter(|f| f.alive).map(|f| f.v).collect();
    Ok((tris, pts, eps))
}

/// Outward triangles of the convex hull of `points` (indices into `points`; points inside the
/// hull or inside a hull face are left out). Errors as [`convex_hull_points`].
pub(crate) fn hull_triangles(points: &[Vec3]) -> Result<Vec<[usize; 3]>, String> {
    hull_core(points).map(|(t, _, _)| t)
}

/// Convex hull of `points` as a closed, outward-wound solid, faces tagged `hull`: triangles joined
/// into quads as Blender's Convex Hull does (see [`convex_hull_points_ex`]). Errors when there are
/// fewer than four distinct points or they are all coplanar, since the hull then has no volume.
pub fn convex_hull_points(points: &[Vec3], op_id: u32) -> Result<PolyMesh, String> {
    convex_hull_points_ex(points, op_id, false)
}

/// [`convex_hull_points`]; with `planar` every flat region of the hull becomes one convex polygon
/// (a torus's hull gets two flat 48-gon caps) instead of Blender's triangles and quads.
pub fn convex_hull_points_ex(points: &[Vec3], op_id: u32, planar: bool) -> Result<PolyMesh, String> {
    let (tris, pts, eps) = hull_core(points)?;
    let polys = if planar { join_coplanar(&pts, &tris, eps) } else { tris.iter().map(|t| t.to_vec()).collect() };

    let mut out = PolyMesh::new();
    let mut remap: HashMap<usize, usize> = HashMap::default();
    for poly in polys {
        let vs: SmallVec<[usize; 4]> = poly
            .iter()
            .map(|&i| *remap.entry(i).or_insert_with(|| out.add_vert(points[i])))
            .collect();
        out.add_face(vs, op_id, Some("hull"));
    }
    out.ensure_outward_winding();
    if !planar {
        // Blender's Convex Hull joins triangles at its default 40 degrees face / 40 degrees shape.
        if let Ok((joined, _)) = crate::facetools::tris_to_quads(&out, 40.0, 40.0, None) {
            return Ok(joined);
        }
    }
    Ok(out)
}

/// Convex hull of a mesh's vertices (the ones its faces use), keeping its material list.
pub fn convex_hull(mesh: &PolyMesh, op_id: u32) -> Result<PolyMesh, String> {
    convex_hull_ex(mesh, op_id, false)
}

/// [`convex_hull`]; `planar` as in [`convex_hull_points_ex`].
pub fn convex_hull_ex(mesh: &PolyMesh, op_id: u32, planar: bool) -> Result<PolyMesh, String> {
    let mut used = vec![false; mesh.verts.len()];
    for f in &mesh.faces {
        for &v in &f.verts {
            if v < used.len() {
                used[v] = true;
            }
        }
    }
    let pts: Vec<Vec3> = mesh.verts.iter().zip(&used).filter(|(_, u)| **u).map(|(p, _)| *p).collect();
    let mut out = convex_hull_points_ex(&pts, op_id, planar)?;
    out.materials = mesh.materials.clone();
    out.smooth_angle_deg = mesh.smooth_angle_deg;
    out.weighted_normals = mesh.weighted_normals;
    Ok(out)
}

/// Give point `i` to the candidate face it lies farthest outside of (if any).
fn assign(faces: &mut [HullFace], candidates: &[usize], i: usize, p: Vec3, eps: f64) {
    let mut best: Option<(usize, f64)> = None;
    for &f in candidates {
        let d = faces[f].dist(p);
        if d > eps && best.is_none_or(|(_, bd)| d > bd) {
            best = Some((f, d));
        }
    }
    if let Some((f, _)) = best {
        faces[f].outside.push(i);
    }
}

/// Join edge-connected hull triangles lying in one plane into a single convex polygon.
fn join_coplanar(pts: &[Vec3], tris: &[[usize; 3]], eps: f64) -> Vec<Vec<usize>> {
    let plane = |t: &[usize; 3]| {
        let n = (pts[t[1]] - pts[t[0]]).cross(pts[t[2]] - pts[t[0]]).normalized();
        (n, n.dot(pts[t[0]]))
    };
    let planes: Vec<(Vec3, f64)> = tris.iter().map(plane).collect();
    let mut edge_tri: HashMap<(usize, usize), usize> = HashMap::default();
    for (ti, t) in tris.iter().enumerate() {
        for k in 0..3 {
            edge_tri.insert((t[k], t[(k + 1) % 3]), ti);
        }
    }
    let same_plane = |a: usize, b: usize| {
        let (na, da) = planes[a];
        let (nb, db) = planes[b];
        na.dot(nb) > 1.0 - 1e-12 && (da - db).abs() <= eps && tris[b].iter().all(|&v| (na.dot(pts[v]) - da).abs() <= eps)
    };
    let mut group = vec![usize::MAX; tris.len()];
    let mut out = Vec::new();
    for start in 0..tris.len() {
        if group[start] != usize::MAX {
            continue;
        }
        let gid = start;
        group[start] = gid;
        let mut members = vec![start];
        let mut k = 0;
        while k < members.len() {
            let t = tris[members[k]];
            k += 1;
            for e in 0..3 {
                if let Some(&nb) = edge_tri.get(&(t[(e + 1) % 3], t[e])) {
                    if group[nb] == usize::MAX && same_plane(start, nb) {
                        group[nb] = gid;
                        members.push(nb);
                    }
                }
            }
        }
        if members.len() == 1 {
            out.push(tris[start].to_vec());
            continue;
        }
        // Boundary edges of the group, chained into one loop.
        let mut next: HashMap<usize, usize> = HashMap::default();
        let mut ok = true;
        for &m in &members {
            let t = tris[m];
            for e in 0..3 {
                let (x, y) = (t[e], t[(e + 1) % 3]);
                let inner = edge_tri.get(&(y, x)).is_some_and(|&nb| group[nb] == gid);
                if !inner && next.insert(x, y).is_some() {
                    ok = false;
                }
            }
        }
        let mut poly = Vec::with_capacity(next.len());
        if ok {
            // Start at the lowest vertex index: the map's own order changes from run to run.
            let first = *next.keys().min().expect("a group has a boundary");
            let mut cur = first;
            loop {
                poly.push(cur);
                cur = next[&cur];
                if cur == first || poly.len() > next.len() {
                    break;
                }
            }
            ok = poly.len() == next.len() && cur == first;
        }
        if ok {
            out.push(poly);
        } else {
            out.extend(members.iter().map(|&m| tris[m].to_vec()));
        }
    }
    out
}
