//! SDF weld: a smooth union ("blend") of two overlapping solids, like a floater welded into a
//! surface with a soft fillet that runs about `r` up the detail and `r` out along the base.
//!
//! Hybrid exact/implicit method, so geometry away from the seam stays exact:
//! 1. Exact boolean union `A ∪ B` (watertight, sharp seam).
//! 2. Signed distances `a`, `b` to the two input meshes (BVH closest point plus inside test).
//!    The blend band is where `|a - b| < r`: a strip about `r` wide on each side of the seam.
//!    Points whose nearest feature on the other part lies behind solid material (a thin plate's
//!    underside below a sunk boss) are excluded, so only the visible seam blends.
//! 3. Conforming longest-edge refinement of the union inside the band, down to edges of `r / segs`.
//! 4. Each band vertex is Newton-projected onto the zero set of the polynomial smooth-min
//!    `smin(a, b, r) = mix(b, a, h) - r·h·(1-h)`, `h = clamp(½ + ½(b-a)/r, 0, 1)`, whose gradient
//!    is exactly `h·∇a + (1-h)·∇b`. Outside the band `smin = min`, so nothing else moves.
//!
//! Only vertex positions change after step 1, so the union's watertight topology carries over;
//! polygons whose corners leave their plane are triangulated. Faces in the blend are tagged `weld`.

use crate::fmath::Fmath;
use crate::boolean::{boolean_op, BoolOp};
use crate::bvh::TriBvh;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::{edge_key, Face, PolyMesh};
use crate::shrinkwrap::{triangulate_warped, union_diag};
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};

/// Face budget for band refinement.
pub const MAX_WELD_FACES: usize = 300_000;
/// Most band segments per blend radius.
pub const MAX_WELD_SEGS: usize = 32;

/// What [`weld`] did.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeldStats {
    /// Vertices moved onto the blend surface.
    pub moved: usize,
    /// Band vertices whose projection did not converge (left at their best estimate).
    pub unconverged: usize,
    /// Refinement passes run.
    pub passes: usize,
    /// True when refinement stopped at the face budget before reaching `r / segs` edges.
    pub capped: bool,
    /// Faces in the result.
    pub faces: usize,
}

impl WeldStats {
    /// One-line summary such as `weld: moved=812 faces=2950`.
    pub fn summary(&self, r: f64) -> String {
        let mut s = format!("weld(r={r}): moved={} faces={}", self.moved, self.faces);
        if self.unconverged > 0 {
            s.push_str(&format!(" unconverged={}", self.unconverged));
        }
        s
    }
}

/// Signed distance to a closed mesh (negative inside) with a unit gradient.
struct Sdf {
    bvh: TriBvh,
    eps: f64,
}

/// Skewed ray direction for inside tests (avoids running along axis-aligned edges and faces).
const RAY_DIR: Vec3 = Vec3::new(0.432_337, 0.571_093, 0.697_827);

impl Sdf {
    fn new(mesh: &PolyMesh, eps: f64) -> Self {
        Self { bvh: TriBvh::build(mesh), eps }
    }

    fn eval(&self, p: Vec3) -> Option<(f64, Vec3)> {
        self.eval_cp(p).map(|(d, g, _)| (d, g))
    }

    /// Signed distance, unit gradient and the closest surface point.
    fn eval_cp(&self, p: Vec3) -> Option<(f64, Vec3, Vec3)> {
        let cp = self.bvh.closest_point(p)?;
        if cp.dist <= self.eps {
            return Some((0.0, cp.normal, cp.point));
        }
        let away = (p - cp.point) / cp.dist;
        let tri = &self.bvh.tris()[cp.tri_idx];
        // Inside a triangle the face normal decides the side; at edges and corners it can lie,
        // so use the first hit of a ray instead (exiting a face means we started inside).
        let inside = if barycentric_min(cp.point, tri.v0, tri.v1, tri.v2) > 1e-7 {
            away.dot(cp.normal) < 0.0
        } else {
            match self.bvh.raycast_min_t(p, RAY_DIR, self.eps * 0.01, None) {
                Some(h) => h.normal.dot(RAY_DIR) > 0.0,
                None => false,
            }
        };
        Some(if inside { (-cp.dist, -away, cp.point) } else { (cp.dist, away, cp.point) })
    }
}

fn barycentric_min(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> f64 {
    let n = (b - a).cross(c - a);
    let area2 = n.len_sq();
    if area2 <= 0.0 {
        return 0.0;
    }
    let u = (c - b).cross(p - b).dot(n) / area2;
    let v = (a - c).cross(p - c).dot(n) / area2;
    u.fmin(v).fmin(1.0 - u - v)
}

/// Polynomial smooth minimum of radius `k` and its exact gradient.
fn smin(a: f64, ga: Vec3, b: f64, gb: Vec3, k: f64) -> (f64, Vec3) {
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    (b * (1.0 - h) + a * h - k * h * (1.0 - h), ga * h + gb * (1.0 - h))
}

fn components(m: &PolyMesh) -> usize {
    MeshInvariants::compute(m).components
}

/// Split every marked edge at its midpoint, conformingly: triangles always bisect their longest
/// edge (closure marks it), then any other marked edges; polygons get the midpoints in their loop.
fn split_marked(mesh: &mut PolyMesh, marked: &HashSet<(usize, usize)>) -> Vec<usize> {
    let mut mids: HashMap<(usize, usize), usize> = crate::hash::map_for(marked.len());
    let mut new_verts = Vec::with_capacity(marked.len());
    // Sorted so vertex numbering (and every export) is deterministic.
    let mut order: Vec<(usize, usize)> = marked.iter().copied().collect();
    order.sort_unstable();
    for e in order {
        mesh.verts.push((mesh.verts[e.0] + mesh.verts[e.1]) * 0.5);
        mids.insert(e, mesh.verts.len() - 1);
        new_verts.push(mesh.verts.len() - 1);
    }
    let mid = |x: usize, y: usize| mids.get(&edge_key(x, y)).copied();
    let mut faces: Vec<Face> = Vec::with_capacity(mesh.faces.len() + marked.len() * 3);
    for f in &mesh.faces {
        let n = f.verts.len();
        let with = |vs: &[usize]| {
            let mut nf = f.clone();
            nf.verts = SmallVec::from_slice(vs);
            nf.uvs.clear();
            nf
        };
        if n != 3 {
            if (0..n).all(|k| mid(f.verts[k], f.verts[(k + 1) % n]).is_none()) {
                faces.push(f.clone());
                continue;
            }
            let mut lp = Vec::with_capacity(n * 2);
            for k in 0..n {
                lp.push(f.verts[k]);
                if let Some(m) = mid(f.verts[k], f.verts[(k + 1) % n]) {
                    lp.push(m);
                }
            }
            faces.push(with(&lp));
            continue;
        }
        let v = [f.verts[0], f.verts[1], f.verts[2]];
        let li = longest_edge(&mesh.verts, v);
        let (a, b, c) = (v[li], v[(li + 1) % 3], v[(li + 2) % 3]);
        let Some(m) = mid(a, b) else {
            faces.push(f.clone());
            continue;
        };
        match mid(c, a) {
            Some(mca) => {
                faces.push(with(&[a, m, mca]));
                faces.push(with(&[mca, m, c]));
            }
            None => faces.push(with(&[a, m, c])),
        }
        match mid(b, c) {
            Some(mbc) => {
                faces.push(with(&[m, b, mbc]));
                faces.push(with(&[m, mbc, c]));
            }
            None => faces.push(with(&[m, b, c])),
        }
    }
    mesh.faces = faces;
    new_verts
}

/// Replace every polygon (more than 3 corners) that has a marked edge by its triangulation.
fn triangulate_marked_polygons(mesh: &mut PolyMesh, marked: &HashSet<(usize, usize)>) {
    let hit = |f: &Face| {
        let n = f.verts.len();
        n > 3 && (0..n).any(|k| marked.contains(&edge_key(f.verts[k], f.verts[(k + 1) % n])))
    };
    if !mesh.faces.iter().any(hit) {
        return;
    }
    let mut faces: Vec<Face> = Vec::with_capacity(mesh.faces.len() * 2);
    for fi in 0..mesh.faces.len() {
        let f = &mesh.faces[fi];
        if !hit(f) {
            faces.push(f.clone());
            continue;
        }
        for tri in mesh.triangulate_face(fi) {
            let mut nf = f.clone();
            nf.verts = SmallVec::from_slice(&tri);
            nf.uvs.clear();
            faces.push(nf);
        }
    }
    mesh.faces = faces;
}

fn tri_normal(v: &[Vec3], t: [usize; 3]) -> Vec3 {
    (v[t[1]] - v[t[0]]).cross(v[t[2]] - v[t[0]])
}

fn angle_at(v: &[Vec3], apex: usize, p: usize, q: usize) -> f64 {
    let (a, b) = (v[p] - v[apex], v[q] - v[apex]);
    a.cross(b).len().fatan2(a.dot(b))
}

/// Delaunay edge flips between coplanar triangles with matching tags and material, on edges with
/// an endpoint in `band`. Changes only the triangulation of flat regions, never the geometry.
fn delaunay_flips(mesh: &mut PolyMesh, band: &[bool]) {
    for _ in 0..8 {
        let mut edge_faces: HashMap<(usize, usize), SmallVec<[usize; 2]>> = HashMap::default();
        for (fi, f) in mesh.faces.iter().enumerate() {
            if f.verts.len() == 3 {
                for k in 0..3 {
                    edge_faces.entry(edge_key(f.verts[k], f.verts[(k + 1) % 3])).or_default().push(fi);
                }
            }
        }
        let mut touched = vec![false; mesh.faces.len()];
        let mut flips = 0usize;
        let mut edges: Vec<(usize, usize)> = edge_faces.keys().copied().collect();
        edges.sort_unstable();
        for e in edges {
            let fs = &edge_faces[&e];
            if fs.len() != 2 || !(band[e.0] || band[e.1]) {
                continue;
            }
            let (f1, f2) = (fs[0], fs[1]);
            if touched[f1] || touched[f2] {
                continue;
            }
            let (a_face, b_face) = (&mesh.faces[f1], &mesh.faces[f2]);
            if a_face.mat_id != b_face.mat_id || a_face.tags != b_face.tags {
                continue;
            }
            // Rotate f1 to (u, v, a) with u->v the shared edge; f2 must then be (v, u, b).
            let t1 = [a_face.verts[0], a_face.verts[1], a_face.verts[2]];
            let Some(k) = (0..3).find(|&k| edge_key(t1[k], t1[(k + 1) % 3]) == e) else { continue };
            let (u, v, a) = (t1[k], t1[(k + 1) % 3], t1[(k + 2) % 3]);
            let t2 = [b_face.verts[0], b_face.verts[1], b_face.verts[2]];
            let Some(j) = (0..3).find(|&j| t2[j] == v && t2[(j + 1) % 3] == u) else { continue };
            let b = t2[(j + 2) % 3];
            if a == b {
                continue;
            }
            let vs = &mesh.verts;
            let (n1, n2) = (tri_normal(vs, [u, v, a]), tri_normal(vs, [v, u, b]));
            let (l1, l2) = (n1.len(), n2.len());
            if l1 <= 0.0 || l2 <= 0.0 || n1.dot(n2) < (1.0 - 1e-12) * l1 * l2 {
                continue;
            }
            if angle_at(vs, a, u, v) + angle_at(vs, b, v, u) <= std::f64::consts::PI + 1e-9 {
                continue; // already Delaunay
            }
            let (m1, m2) = (tri_normal(vs, [u, b, a]), tri_normal(vs, [b, v, a]));
            let nn = n1 + n2;
            if m1.dot(nn) <= 0.0 || m2.dot(nn) <= 0.0 {
                continue; // flipped quad is not convex
            }
            mesh.faces[f1].verts = SmallVec::from_slice(&[u, b, a]);
            mesh.faces[f2].verts = SmallVec::from_slice(&[b, v, a]);
            touched[f1] = true;
            touched[f2] = true;
            flips += 1;
        }
        if flips == 0 {
            break;
        }
    }
}

fn longest_edge(verts: &[Vec3], v: [usize; 3]) -> usize {
    let l = |i: usize| (verts[v[i]] - verts[v[(i + 1) % 3]]).len_sq();
    let (l0, l1, l2) = (l(0), l(1), l(2));
    if l0 >= l1 && l0 >= l2 {
        0
    } else if l1 >= l2 {
        1
    } else {
        2
    }
}

/// Smooth union of `a` and `b` with blend radius `r` (see the module docs). `segs` sets the band
/// resolution: edges in the blend are refined to about `r / segs`.
pub fn weld(a: &PolyMesh, b: &PolyMesh, r: f64, segs: usize, op_id: u32) -> Result<(PolyMesh, WeldStats), String> {
    if !r.is_finite() || r <= 0.0 {
        return Err(format!("blend radius r must be a finite distance > 0 (got {r})"));
    }
    if segs == 0 || segs > MAX_WELD_SEGS {
        return Err(format!("segs must be 1..={MAX_WELD_SEGS} (got {segs})"));
    }
    let mut out = boolean_op(a, b, BoolOp::Union, None, op_id)?;
    if components(&out) >= components(a) + components(b) {
        return Err("the parts do not overlap: weld blends a union seam, so sink the detail slightly into the base \
                    (e.g. conform() then move it in a little)"
            .into());
    }
    let diag = union_diag(a, b);
    let eps = 1e-10 * diag;
    let sa = Sdf::new(a, eps);
    let sb = Sdf::new(b, eps);
    // Signed distances (a, b). A point whose nearest feature on the other part is only reachable
    // through solid material (the plate's underside below a sunk boss's buried cap) is not part of
    // the seam: it reports b = inf so it never blends. Seam neighbours only graze the surface
    // (path sag / length <= ~1/8 on convex bases); buried pairs sit at about 1/2.
    let dist = |p: Vec3| -> (f64, f64) {
        let (Some((da, _, ca)), Some((db, _, cb))) = (sa.eval_cp(p), sb.eval_cp(p)) else {
            return (f64::INFINITY, f64::INFINITY);
        };
        if (da - db).abs() < r {
            let (own, other_cp) = if da <= db { (&sa, cb) } else { (&sb, ca) };
            let len = (other_cp - p).len();
            if len > eps {
                let depth = own.eval((p + other_cp) * 0.5).map_or(0.0, |x| -x.0);
                if depth > 0.3 * len {
                    return (da, f64::INFINITY);
                }
            }
        }
        (da, db)
    };
    let in_band = |d: (f64, f64)| (d.0 - d.1).abs() < r;
    let target_len = r / segs as f64;
    let mut stats = WeldStats::default();

    // Signed distances of every vertex, kept in step with `out.verts`.
    let mut vals: Vec<(f64, f64)> = out.verts.iter().map(|&p| dist(p)).collect();
    for _ in 0..24 {
        let mut marked: HashSet<(usize, usize)> = HashSet::default();
        for f in &out.faces {
            let n = f.verts.len();
            for k in 0..n {
                let e = edge_key(f.verts[k], f.verts[(k + 1) % n]);
                if e.0 == e.1 || marked.contains(&e) {
                    continue;
                }
                let (p, q) = (out.verts[e.0], out.verts[e.1]);
                if (p - q).len() <= target_len {
                    continue;
                }
                if in_band(vals[e.0]) || in_band(vals[e.1]) || in_band(dist((p + q) * 0.5)) {
                    marked.insert(e);
                }
            }
        }
        if marked.is_empty() {
            break;
        }
        // Polygons touching the band become triangles first, so the band is refined inside them
        // (not only along their boundary) and nothing warps a big planar face.
        triangulate_marked_polygons(&mut out, &marked);
        // Longest-edge closure keeps triangles well shaped: a triangle that splits any edge
        // splits its longest edge too.
        loop {
            let mut grew = false;
            for f in &out.faces {
                if f.verts.len() != 3 {
                    continue;
                }
                let v = [f.verts[0], f.verts[1], f.verts[2]];
                let any = (0..3).any(|k| marked.contains(&edge_key(v[k], v[(k + 1) % 3])));
                if any {
                    let li = longest_edge(&out.verts, v);
                    grew |= marked.insert(edge_key(v[li], v[(li + 1) % 3]));
                }
            }
            if !grew {
                break;
            }
        }
        if out.faces.len() + marked.len() * 3 > MAX_WELD_FACES {
            stats.capped = true;
            break;
        }
        let added = split_marked(&mut out, &marked);
        vals.extend(added.iter().map(|&i| dist(out.verts[i])));
        stats.passes += 1;
        let band: Vec<bool> = vals.iter().map(|&d| (d.0 - d.1).abs() < 1.5 * r).collect();
        delaunay_flips(&mut out, &band);
    }

    // Project band vertices onto the smooth-union surface.
    let before = out.clone();
    let mut used = vec![false; out.verts.len()];
    for f in &out.faces {
        for &v in &f.verts {
            used[v] = true;
        }
    }
    let tol = 1e-9 * r.fmax(eps);
    let mut moved = vec![false; out.verts.len()];
    for i in 0..out.verts.len() {
        if !used[i] || !in_band(vals[i]) {
            continue;
        }
        let mut p = out.verts[i];
        let mut converged = false;
        for _ in 0..60 {
            let (Some((da, ga)), Some((db, gb))) = (sa.eval(p), sb.eval(p)) else { break };
            let (f, g) = smin(da, ga, db, gb, r);
            if f.abs() <= tol {
                converged = true;
                break;
            }
            let g2 = g.len_sq();
            if g2 < 1e-8 {
                break;
            }
            let mut step = g * (f / g2);
            let sl = step.len();
            if sl > 0.25 * r {
                step = step * (0.25 * r / sl);
            }
            p = p - step;
        }
        if !converged {
            stats.unconverged += 1;
        }
        if (p - out.verts[i]).len() > tol {
            out.verts[i] = p;
            moved[i] = true;
            stats.moved += 1;
        }
    }
    triangulate_warped(&before, &mut out, 1e-9 * diag);
    for f in &mut out.faces {
        if f.verts.iter().any(|&v| moved[v]) {
            f.add_tag("weld");
        }
    }
    stats.faces = out.faces.len();
    Ok((out, stats))
}
