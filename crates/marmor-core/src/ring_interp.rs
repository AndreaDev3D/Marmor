//! Where the new points of an edge-ring subdivision go (Blender's `subdivide_edgering`, also
//! used by Bridge Edge Loops with cuts): linear along each ring edge, along a path (a Bezier
//! between the two loops' centres, the loops carried along it), or along the surface (a Bezier
//! per ring edge whose handles follow the faces around each end). A profile factor then scales
//! each new loop about the line between the loop centres.
//!
//! Matches Blender 5.1 to float precision on the cases measured (cylinder and cone with caps,
//! bands of a tube, cube): see `tests/edge_ring_interp.rs`.

use crate::fmath::Fmath;
use crate::edit::Falloff;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use std::collections::HashMap;

/// How the points between the two loops are placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingInterp {
    /// Straight along each ring edge, evenly spaced.
    Linear,
    /// Along a Bezier between the loop centres (handles along the loop normals).
    Path,
    /// Along a Bezier per ring edge (handles along the surface at each end).
    Surface,
}

impl RingInterp {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "linear" => Ok(Self::Linear),
            "path" | "blend_path" => Ok(Self::Path),
            "surface" | "blend_surface" | "surf" => Ok(Self::Surface),
            o => Err(format!("unknown interpolation '{o}' (use linear, path or surface)")),
        }
    }
}

/// Shape of the cut loops (Blender's interpolation, smoothness, profile shape and factor).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RingShape {
    pub interp: RingInterp,
    /// Handle length factor for path and surface (Blender's Smoothness).
    pub smoothness: f64,
    pub profile: Falloff,
    /// Profile factor: each loop is scaled by 1 + factor * profile(position) about the centre line
    /// (Blender's Profile Factor; negative pinches).
    pub factor: f64,
}

impl Default for RingShape {
    fn default() -> Self {
        Self { interp: RingInterp::Linear, smoothness: 0.0, profile: Falloff::Smooth, factor: 0.0 }
    }
}

impl RingShape {
    pub fn is_linear(&self) -> bool {
        self.interp == RingInterp::Linear && self.factor == 0.0
    }
}

/// The ring between two loops: `pairs[i] = (a_i, b_i)`, the ring edges from loop A to loop B in
/// loop order; `closed` when the loops are closed.
pub struct RingPair {
    pub pairs: Vec<(usize, usize)>,
    pub closed: bool,
}

/// Loop centre weighted by the edge lengths at each point (Blender's `BM_edgeloop_calc_center`,
/// which wraps round even for open loops).
fn loop_center(pts: &[Vec3]) -> Vec3 {
    let n = pts.len();
    if n == 1 {
        return pts[0];
    }
    let mut c = Vec3::ZERO;
    let mut tot = 0.0;
    for i in 0..n {
        let w = (pts[i] - pts[(i + n - 1) % n]).len() + (pts[(i + 1) % n] - pts[i]).len();
        c += pts[i] * w;
        tot += w;
    }
    if tot > 0.0 { c * (1.0 / tot) } else { pts[0] }
}

/// Newell normal of a loop (wrapping round); `None` when it vanishes (a straight loop).
fn loop_normal(pts: &[Vec3]) -> Option<Vec3> {
    let n = pts.len();
    let mut no = Vec3::ZERO;
    for i in 0..n {
        let (p, q) = (pts[(i + n - 1) % n], pts[i]);
        no += Vec3::new((p.y - q.y) * (p.z + q.z), (p.z - q.z) * (p.x + q.x), (p.x - q.x) * (p.y + q.y));
    }
    (no.len() > 1e-12).then(|| no.normalized())
}

/// Normal of a straight loop from an alignment direction: the part of `align` across the loop.
fn loop_normal_aligned(pts: &[Vec3], align: Vec3) -> Vec3 {
    let mut no = Vec3::ZERO;
    for w in pts.windows(2) {
        let d = (w[1] - w[0]).normalized();
        no += align - d * d.dot(align);
    }
    if no.len() > 1e-12 { no.normalized() } else { align }
}

/// Blender's `bezier_handle_calc_length_v3`: about a circle for parallel handles, shorter when
/// they point at each other.
fn handle_len(ca: Vec3, na: Vec3, cb: Vec3, nb: Vec3) -> f64 {
    let dot = na.dot(nb);
    let mut fac = 1.333333;
    if dot < 0.0 {
        let t = 1.0 + dot;
        fac = fac * t + 0.75 * (1.0 - t);
    }
    let c = na.cross(nb);
    let len = if c.len_sq() > f32::EPSILON as f64 {
        // The distance in the plane of the two handles.
        let u = c;
        let t = (cb - ca).dot(u) / u.len_sq();
        ((ca + u * t) - cb).len()
    } else {
        (ca - cb).len()
    };
    len * 0.5 * fac
}

fn bezier(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f64) -> Vec3 {
    let s = 1.0 - t;
    p0 * (s * s * s) + p1 * (3.0 * s * s * t) + p2 * (3.0 * s * t * t) + p3 * (t * t * t)
}

/// Rotation (unit axis, angle) applied to a vector.
fn rot(v: Vec3, k: Vec3, a: f64) -> Vec3 {
    let (s, c) = a.fsin_cos();
    v * c + k.cross(v) * s + k * (k.dot(v) * (1.0 - c))
}

/// A rotation as the three images of the axes (columns).
#[derive(Clone, Copy)]
struct Mat([Vec3; 3]);

impl Mat {
    const I: Mat = Mat([Vec3 { x: 1.0, y: 0.0, z: 0.0 }, Vec3 { x: 0.0, y: 1.0, z: 0.0 }, Vec3 { x: 0.0, y: 0.0, z: 1.0 }]);
    fn apply(&self, v: Vec3) -> Vec3 {
        self.0[0] * v.x + self.0[1] * v.y + self.0[2] * v.z
    }
    fn apply_t(&self, v: Vec3) -> Vec3 {
        Vec3::new(self.0[0].dot(v), self.0[1].dot(v), self.0[2].dot(v))
    }
    fn then_rot(&self, k: Vec3, a: f64) -> Mat {
        Mat([rot(self.0[0], k, a), rot(self.0[1], k, a), rot(self.0[2], k, a)])
    }
}

/// In-face tangent of edge `a -> b` (as the face runs) of face `fi`, pointing into the face
/// (Blender's `BM_edge_calc_face_tangent`).
fn face_tangent(mesh: &PolyMesh, a: usize, b: usize, fnorm: Vec3) -> Vec3 {
    (mesh.verts[a] - mesh.verts[b]).cross(fnorm).normalized()
}

/// Surface handle direction at loop point `v`: the in-face tangents of the loop edges at `v`
/// over all their faces, summed; when they cancel (a loop in the middle of a band), only the
/// faces of the ring itself.
fn surface_tangent(mesh: &PolyMesh, v: usize, loop_edges: &[(usize, usize)], ring_faces: &std::collections::HashSet<usize>, half: &HashMap<(usize, usize), usize>, fnorm: &[Vec3]) -> Vec3 {
    let mut all = Vec3::ZERO;
    let mut inner = Vec3::ZERO;
    for &(p, q) in loop_edges {
        if p != v && q != v {
            continue;
        }
        for (x, y) in [(p, q), (q, p)] {
            if let Some(&f) = half.get(&(x, y)) {
                let t = face_tangent(mesh, x, y, fnorm[f]);
                all += t;
                if ring_faces.contains(&f) {
                    inner += t;
                }
            }
        }
    }
    if all.len() > 1e-6 { all.normalized() } else { inner.normalized() }
}

/// New point positions for `cuts` cuts on each ring edge of `ring`: `out[i][c]` is cut `c + 1`
/// (from the A side) on edge `pairs[i]`. `ring_faces` are the faces between the loops.
pub fn ring_points(mesh: &PolyMesh, ring: &RingPair, ring_faces: &std::collections::HashSet<usize>, cuts: usize, shape: &RingShape) -> Vec<Vec<Vec3>> {
    let n = ring.pairs.len();
    let res = cuts + 2;
    let pa: Vec<Vec3> = ring.pairs.iter().map(|p| mesh.verts[p.0]).collect();
    let pb: Vec<Vec3> = ring.pairs.iter().map(|p| mesh.verts[p.1]).collect();
    let tt = |i: usize| i as f64 / (res - 1) as f64;
    // Linear positions.
    let mut out: Vec<Vec<Vec3>> = (0..n).map(|e| (1..=cuts).map(|i| pa[e].lerp(pb[e], tt(i))).collect()).collect();
    let falloff: Option<Vec<f64>> = (shape.factor != 0.0).then(|| {
        (0..res)
            .map(|i| {
                let f = (1.0 - 2.0 * (0.5 - tt(i)).abs()).abs();
                1.0 + shape.profile.weight(f) * shape.factor
            })
            .collect()
    });
    if shape.interp == RingInterp::Linear && falloff.is_none() {
        return out;
    }
    // The loops themselves: between unequal loops a vertex repeats over a fan of ring edges.
    let own = |side: &dyn Fn(&(usize, usize)) -> usize| -> Vec<Vec3> {
        let mut ids: Vec<usize> = Vec::with_capacity(n);
        for p in &ring.pairs {
            if ids.last() != Some(&side(p)) {
                ids.push(side(p));
            }
        }
        if ids.len() > 1 && ids.first() == ids.last() {
            ids.pop();
        }
        ids.iter().map(|&v| mesh.verts[v]).collect()
    };
    let (ua, ub) = (own(&|p| p.0), own(&|p| p.1));
    let ca = loop_center(&ua);
    let cb = loop_center(&ub);
    let el_dir = ca - cb;
    let no = el_dir.normalized();
    let mut na = loop_normal(&ua).unwrap_or_else(|| loop_normal_aligned(&ua, no));
    let mut nb = loop_normal(&ub).unwrap_or_else(|| loop_normal_aligned(&ub, no));
    if na.dot(el_dir) > 0.0 {
        na = -na;
    }
    if nb.dot(el_dir) < 0.0 {
        nb = -nb;
    }
    // The centre line: a Bezier between the loop centres for path and surface (the profile
    // scales about it), straight for linear.
    let main: Vec<Vec3> = if shape.interp == RingInterp::Linear {
        (0..res).map(|i| ca.lerp(cb, tt(i))).collect()
    } else {
        let h = handle_len(ca, na, cb, nb) * shape.smoothness;
        let (ha, hb) = (ca + na * h, cb + nb * h);
        (0..res).map(|i| bezier(ca, ha, hb, cb, tt(i))).collect()
    };
    match shape.interp {
        RingInterp::Linear => {}
        RingInterp::Path => {
            // Directions along the path, then frames turned by the least rotation step to step.
            let mut dir: Vec<Vec3> = vec![Vec3::ZERO; res];
            dir[0] = na;
            dir[res - 1] = -nb;
            for i in 1..res - 1 {
                dir[i] = ((main[i] - main[i - 1]).normalized() + (main[i + 1] - main[i]).normalized()).normalized();
            }
            let mut frame = vec![Mat::I; res];
            for i in 1..res {
                let a = dir[i - 1].dot(dir[i]).clamp(-1.0, 1.0).facos();
                frame[i] = if a > 0.0 {
                    let k = dir[i - 1].cross(dir[i]);
                    if k.len() > 1e-300 { frame[i - 1].then_rot(k.normalized(), a) } else { frame[i - 1] }
                } else {
                    frame[i - 1]
                };
            }
            let s = |i: usize| falloff.as_ref().map_or(1.0, |f| f[i]);
            let end = frame[res - 1];
            for e in 0..n {
                for i in 1..res - 1 {
                    let fa = main[i] + frame[i].apply(pa[e] - main[0]) * (s(i) / s(0));
                    let fb = main[i] + frame[i].apply(end.apply_t(pb[e] - main[res - 1])) * (s(i) / s(res - 1));
                    out[e][i - 1] = fa.lerp(fb, tt(i));
                }
            }
            return out;
        }
        RingInterp::Surface => {
            let mut half: HashMap<(usize, usize), usize> = HashMap::with_capacity(mesh.faces.len() * 4);
            for (fi, f) in mesh.faces.iter().enumerate() {
                let k = f.verts.len();
                for i in 0..k {
                    half.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
                }
            }
            let fnorm: Vec<Vec3> = (0..mesh.faces.len()).map(|f| mesh.face_normal(f)).collect();
            let edges_of = |side: &dyn Fn(usize) -> usize| -> Vec<(usize, usize)> {
                let m = if ring.closed { n } else { n - 1 };
                (0..m).map(|i| (side(i), side((i + 1) % n))).collect()
            };
            let la = edges_of(&|i| ring.pairs[i].0);
            let lb = edges_of(&|i| ring.pairs[i].1);
            for e in 0..n {
                let (a, b) = ring.pairs[e];
                let ta = surface_tangent(mesh, a, &la, ring_faces, &half, &fnorm);
                let tb = surface_tangent(mesh, b, &lb, ring_faces, &half, &fnorm);
                let h = handle_len(pa[e], ta, pb[e], tb) * shape.smoothness;
                let (ha, hb) = (pa[e] + ta * h, pb[e] + tb * h);
                for i in 1..res - 1 {
                    out[e][i - 1] = bezier(pa[e], ha, hb, pb[e], tt(i));
                }
            }
        }
    }
    if let Some(f) = falloff {
        for row in out.iter_mut() {
            for (c, p) in row.iter_mut().enumerate() {
                let i = c + 1;
                let center = main[i];
                *p = center + (*p - center) * f[i];
            }
        }
    }
    out
}
