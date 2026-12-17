//! Blender 5.1's Shrinkwrap modifier (`blenkernel/intern/shrinkwrap.cc`), ported: the four wrap
//! methods (Nearest Surface Point, Project, Nearest Vertex, Target Normal Project), the five snap
//! modes with Offset, and the projection options (axis or vertex normals, Positive / Negative,
//! Cull Faces with Invert Cull, Limit, Subdivision Levels, Auxiliary Target).
//!
//! The target is read as Blender's corner triangles: triangles as they are, quads split along their
//! 0-2 diagonal, n-gons ear clipped by `BLI_polyfill_calc`. Smooth normals (Above Surface, Target
//! Normal Project) interpolate the target's angle-weighted vertex normals. Everything is in world
//! space, so the object transforms of Blender's `SpaceTransform` are identities.

use crate::fmath::Fmath;
use crate::bvh::{closest_pt_on_tri, TriBvh};
use crate::math::{Aabb, Vec3};
use crate::mesh::{edge_key, PolyMesh};
use std::collections::BTreeMap;

/// Blender's `FLT_EPSILON`.
const FLT_EPS: f64 = f32::EPSILON as f64;

/// Wrap Method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrapMethod {
    NearestSurface,
    Project,
    NearestVertex,
    TargetProject,
}

/// Snap Mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SnapMode {
    #[default]
    OnSurface,
    Inside,
    Outside,
    OutsideSurface,
    AboveSurface,
}

impl SnapMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "on_surface" | "surface" => Self::OnSurface,
            "inside" => Self::Inside,
            "outside" => Self::Outside,
            "outside_surface" => Self::OutsideSurface,
            "above_surface" | "above" => Self::AboveSurface,
            o => return Err(format!("unknown snap mode '{o}' (use on_surface, inside, outside, outside_surface, above_surface)")),
        })
    }
}

/// Cull Faces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cull {
    #[default]
    Off,
    Front,
    Back,
}

impl Cull {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "off" | "none" => Self::Off,
            "front" => Self::Front,
            "back" => Self::Back,
            o => return Err(format!("unknown cull '{o}' (use off, front, back)")),
        })
    }
    fn swapped(self) -> Self {
        match self {
            Self::Off => Self::Off,
            Self::Front => Self::Back,
            Self::Back => Self::Front,
        }
    }
}

/// Options of [`shrinkwrap_blender`] (Blender's defaults from [`Default`]).
#[derive(Debug, Clone)]
pub struct BlenderWrap<'a> {
    pub method: WrapMethod,
    pub snap: SnapMode,
    /// Offset (Blender's `keepDist`).
    pub offset: f64,
    /// Project: the axis to cast along (`None`: each vertex's normal).
    pub axis: Option<Vec3>,
    pub positive: bool,
    pub negative: bool,
    pub cull: Cull,
    pub invert_cull: bool,
    /// Project: hits farther than this are ignored (0: no limit).
    pub limit: f64,
    /// Project along normals: cast from the Catmull-Clark limit positions of the vertices.
    pub levels: usize,
    /// Project: Auxiliary Target, cast against as well (never culled).
    pub aux: Option<&'a PolyMesh>,
}

impl Default for BlenderWrap<'_> {
    fn default() -> Self {
        Self {
            method: WrapMethod::NearestSurface,
            snap: SnapMode::OnSurface,
            offset: 0.0,
            axis: None,
            positive: true,
            negative: false,
            cull: Cull::Off,
            invert_cull: false,
            limit: 0.0,
            levels: 0,
            aux: None,
        }
    }
}

/// Boundary data of Target Normal Project (`shrinkwrap_build_boundary_data`).
struct Boundary {
    /// Edge (sorted vertex pair) is used by exactly one face.
    edge_is_boundary: BTreeMap<(usize, usize), bool>,
    /// Per vertex: (average boundary direction, normal plane), for boundary vertices.
    vert: Vec<Option<(Vec3, Vec3)>>,
}

/// A target as Blender's `ShrinkwrapTreeData`.
struct Tree<'m> {
    mesh: &'m PolyMesh,
    bvh: TriBvh,
    /// Corner triangles in the BVH's order: vertex indices.
    tris: Vec<[usize; 3]>,
    /// Real (polygon) edges of each triangle: `[v0-v1, v1-v2, v2-v0]` is an edge of its face.
    real: Vec<[bool; 3]>,
    vnorm: Vec<Vec3>,
    boundary: Option<Boundary>,
}

/// Blender's `axis_dominant_v3_to_m3_negate` projection of a face, for `BLI_polyfill_calc`.
fn ngon_points(mesh: &PolyMesh, fi: usize) -> Vec<(f64, f64)> {
    let f = &mesh.faces[fi];
    let n = f.verts.len();
    let mut nrm = Vec3::ZERO;
    for (k, &v) in f.verts.iter().enumerate() {
        nrm += mesh.verts[v].cross(mesh.verts[f.verts[(k + 1) % n]]);
    }
    let nrm = nrm.normalized();
    let fxy = nrm.x * nrm.x + nrm.y * nrm.y;
    let r1 = if fxy > 1e-35 {
        let d = 1.0 / fxy.sqrt();
        Vec3::new(nrm.y * d, -nrm.x * d, 0.0)
    } else {
        Vec3::new(if nrm.z >= 0.0 { 1.0 } else { -1.0 }, 0.0, 0.0)
    };
    let r2 = nrm.cross(r1);
    let mut pts: Vec<(f64, f64)> = f.verts.iter().map(|&v| (r1.dot(mesh.verts[v]), r2.dot(mesh.verts[v]))).collect();
    let mut twice_area = 0.0;
    for (k, a) in pts.iter().enumerate() {
        let b = pts[(k + 1) % n];
        twice_area += a.0 * b.1 - b.0 * a.1;
    }
    if twice_area > 0.0 {
        for p in &mut pts {
            p.0 = -p.0;
        }
    }
    pts
}

/// Blender's corner triangles of face `fi` (corner indices into the face).
pub(crate) fn corner_tris(mesh: &PolyMesh, fi: usize) -> Vec<[usize; 3]> {
    match mesh.faces[fi].verts.len() {
        0..=2 => Vec::new(),
        3 => vec![[0, 1, 2]],
        4 => {
            // `is_quad_flip_v3_first_third_fast` (in float, as Blender): a quad folded or
            // concave across 0-2 is split along 1-3.
            let p = mesh.faces[fi].verts.iter().map(|&v| mesh.verts.get(v).map_or([0.0f32; 3], |q| [q.x as f32, q.y as f32, q.z as f32])).collect::<Vec<_>>();
            let d = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
            let x = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let d13 = d(p[2], p[0]);
            let (ca, cb) = (x(d(p[1], p[0]), d13), x(d(p[3], p[0]), d13));
            if ca[0] * cb[0] + ca[1] * cb[1] + ca[2] * cb[2] > 0.0 {
                vec![[0, 1, 3], [1, 2, 3]]
            } else {
                vec![[0, 1, 2], [0, 2, 3]]
            }
        }
        n => {
            let t = crate::tri_methods::blender_polyfill(&ngon_points(mesh, fi));
            if t.len() == n - 2 {
                t
            } else {
                (1..n - 1).map(|k| [0, k, k + 1]).collect()
            }
        }
    }
}

impl<'m> Tree<'m> {
    fn new(mesh: &'m PolyMesh, boundary: bool) -> Result<Self, String> {
        // A triangle soup in Blender's corner-triangle order; degenerate triangles are dropped as
        // the BVH drops them.
        let mut soup = PolyMesh::default();
        soup.verts = mesh.verts.clone();
        let mut tris = Vec::new();
        let mut real = Vec::new();
        for (fi, f) in mesh.faces.iter().enumerate() {
            let n = f.verts.len();
            for c in corner_tris(mesh, fi) {
                let t = c.map(|k| f.verts[k]);
                if t.iter().any(|&v| v >= mesh.verts.len()) {
                    continue;
                }
                let (a, b, cc) = (mesh.verts[t[0]], mesh.verts[t[1]], mesh.verts[t[2]]);
                let len = (b - a).cross(cc - a).len();
                if !(a.is_finite() && b.is_finite() && cc.is_finite()) || !len.is_finite() || len < 1e-12 {
                    continue;
                }
                let is_edge = |i: usize, j: usize| (i + 1) % n == j || (j + 1) % n == i;
                real.push([is_edge(c[0], c[1]), is_edge(c[1], c[2]), is_edge(c[2], c[0])]);
                tris.push(t);
                soup.add_face(t.to_vec(), 0, None);
            }
        }
        let bvh = TriBvh::build(&soup);
        if bvh.len() != tris.len() {
            return Err("shrinkwrap: the target's triangles could not be indexed".into());
        }
        if bvh.is_empty() {
            return Err("target has no faces".into());
        }
        let vnorm = crate::deformers::vertex_normals(mesh);
        let boundary = if boundary { build_boundary(mesh, &vnorm) } else { None };
        Ok(Self { mesh, bvh, tris, real, vnorm, boundary })
    }

    fn tri_co(&self, t: usize) -> [Vec3; 3] {
        self.tris[t].map(|v| self.mesh.verts[v])
    }

    /// `BKE_shrinkwrap_compute_smooth_normal` (the vertex normals interpolated at `hit`).
    fn smooth_normal(&self, t: usize, hit: Vec3) -> Vec3 {
        let w = interp_weights_tri(self.tri_co(t), hit);
        let n = self.tris[t];
        (self.vnorm[n[0]] * w[0] + self.vnorm[n[1]] * w[1] + self.vnorm[n[2]] * w[2]).normalized()
    }
}

/// `shrinkwrap_build_boundary_data`: `None` when the target has no open edge.
fn build_boundary(mesh: &PolyMesh, vnorm: &[Vec3]) -> Option<Boundary> {
    // Edges in first-use order with their first direction, and their face counts (up to 2).
    let mut count: BTreeMap<(usize, usize), u8> = BTreeMap::new();
    let mut order: Vec<(usize, usize)> = Vec::new();
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 0..n {
            let (a, b) = (f.verts[k], f.verts[(k + 1) % n]);
            if a == b {
                continue;
            }
            let c = count.entry(edge_key(a, b)).or_insert_with(|| {
                order.push((a, b));
                0
            });
            *c = (*c + 1).min(2);
        }
    }
    let edge_is_boundary: BTreeMap<(usize, usize), bool> = count.iter().map(|(&e, &c)| (e, c == 1)).collect();
    if !edge_is_boundary.values().any(|&b| b) {
        return None;
    }
    let nv = mesh.verts.len();
    let mut dir = vec![Vec3::ZERO; nv];
    let mut status = vec![0i8; nv];
    let mut is_bv = vec![false; nv];
    // `merge_vert_dir`.
    let merge = |i: usize, d: Vec3, side: i8, dir: &mut [Vec3], status: &mut [i8]| {
        let flip = if status[i] >= 0 { status[i] == side } else { dir[i].dot(d) < 0.0 };
        if flip {
            dir[i] = dir[i] - d;
        } else {
            dir[i] += d;
        }
        status[i] = if status[i] == 0 { side } else { -1 };
    };
    for &(a, b) in &order {
        if edge_is_boundary.get(&edge_key(a, b)) == Some(&true) {
            let d = (mesh.verts[b] - mesh.verts[a]).normalized();
            merge(a, d, 1, &mut dir, &mut status);
            merge(b, d, 2, &mut dir, &mut status);
            is_bv[a] = true;
            is_bv[b] = true;
        }
    }
    let vert = (0..nv)
        .map(|i| {
            is_bv[i].then(|| {
                let d = dir[i].normalized();
                let plane = vnorm[i].cross(d).cross(vnorm[i]).normalized();
                (d, plane)
            })
        })
        .collect();
    Some(Boundary { edge_is_boundary, vert })
}

/// `interp_weights_tri_v3` for a point in the triangle's plane.
fn interp_weights_tri(t: [Vec3; 3], p: Vec3) -> [f64; 3] {
    let n = (t[1] - t[0]).cross(t[2] - t[0]).normalized();
    let w = [
        n.dot((t[1] - p).cross(t[2] - p)),
        n.dot((t[2] - p).cross(t[0] - p)),
        n.dot((t[0] - p).cross(t[1] - p)),
    ];
    let s = w[0] + w[1] + w[2];
    if s != 0.0 {
        w.map(|x| x / s)
    } else {
        [1.0 / 3.0; 3]
    }
}

fn manhattan(v: Vec3) -> f64 {
    v.x.abs() + v.y.abs() + v.z.abs()
}

/// Blender's `signf`.
fn signf(f: f64) -> f64 {
    if f < 0.0 {
        -1.0
    } else {
        1.0
    }
}

/// `shrinkwrap_snap_with_side`.
fn snap_with_side(point: Vec3, hit: Vec3, hit_no: Vec3, goal: f64, forcesign: f64, forcesnap: bool) -> Vec3 {
    let delta = point - hit;
    let dist = delta.len();
    if dist < FLT_EPS {
        if forcesnap || goal > 0.0 {
            hit + hit_no * (goal * forcesign)
        } else {
            hit
        }
    } else {
        let dsign = signf(delta.dot(hit_no));
        let forcesign = if forcesign == 0.0 { dsign } else { forcesign };
        if forcesnap || dsign * dist * forcesign < goal {
            let mut d = delta * (dsign / dist);
            // At very small distance Blender blends in the hit normal.
            let eps = (goal.abs() + manhattan(hit)) * 1e-4;
            if dist < eps {
                let t = dist / eps;
                d = hit_no * (1.0 - t) + d * t;
            }
            hit + d * (goal * forcesign)
        } else {
            point
        }
    }
}

/// `BKE_shrinkwrap_snap_point_to_surface`.
fn snap_point(tree: &Tree, mode: SnapMode, tri: usize, hit: Vec3, hit_no: Vec3, goal: f64, point: Vec3) -> Vec3 {
    match mode {
        SnapMode::OnSurface if goal != 0.0 => snap_with_side(point, hit, hit_no, goal, 0.0, true),
        SnapMode::OnSurface => hit,
        SnapMode::Inside => snap_with_side(point, hit, hit_no, goal, -1.0, false),
        SnapMode::Outside => snap_with_side(point, hit, hit_no, goal, 1.0, false),
        SnapMode::OutsideSurface if goal != 0.0 => snap_with_side(point, hit, hit_no, goal, 1.0, true),
        SnapMode::OutsideSurface => hit,
        SnapMode::AboveSurface if goal != 0.0 => hit + tree.smooth_normal(tri, hit) * goal,
        SnapMode::AboveSurface => hit,
    }
}

// ---------------------------------------------------------------------------------------------
// Target Normal Project: Newton's method on (w0, w1, l) with
// (w0 V0 + w1 V1 + w2 V2) + l (w0 N0 + w1 N1 + w2 N2) - CO = 0, w2 = 1 - w0 - w1.
// ---------------------------------------------------------------------------------------------

struct TriSolve {
    co: [Vec3; 3],
    no: [Vec3; 3],
    p: Vec3,
    n0n2: Vec3,
    n1n2: Vec3,
    c0c2: Vec3,
    c1c2: Vec3,
}

impl TriSolve {
    /// (deviation, interpolated position, interpolated normal).
    fn deviation(&self, x: [f64; 3]) -> (Vec3, Vec3, Vec3) {
        let w = [x[0], x[1], 1.0 - x[0] - x[1]];
        let c = self.co[0] * w[0] + self.co[1] * w[1] + self.co[2] * w[2];
        let n = self.no[0] * w[0] + self.no[1] * w[1] + self.no[2] * w[2];
        (c + n * x[2] - self.p, c, n)
    }
    /// Jacobian columns.
    fn jacobian(&self, x: [f64; 3]) -> [Vec3; 3] {
        [self.c0c2 + self.n0n2 * x[2], self.c1c2 + self.n1n2 * x[2], self.no[2] + self.n0n2 * x[0] + self.n1n2 * x[1]]
    }
}

fn tri_clamp(x: &mut [f64; 3]) {
    x[0] = x[0].fmax(0.0);
    x[1] = x[1].fmax(0.0);
    if x[0] + x[1] > 1.0 {
        x[0] /= x[0] + x[1];
        x[1] = 1.0 - x[0];
    }
}

/// `target_project_tri_correct`: keep the step inside the triangle; false aborts.
fn tri_correct(x: [f64; 3], step: &mut [f64; 3], x_next: &mut [f64; 3]) -> bool {
    let epsilon = 1e-5;
    let dir_epsilon = 0.5;
    let (mut fixed, mut locked) = (false, false);
    let sum = x[0] + x[1];
    let sstep = -(step[0] + step[1]);
    let sqrt2 = std::f64::consts::SQRT_2;
    if sum + sstep > 1.0 {
        let ldist = 1.0 - sum;
        if ldist < epsilon * sqrt2 {
            let step_len = step[0].fhypot(step[1]);
            if step_len > epsilon && sstep > step_len * dir_epsilon * sqrt2 {
                return false;
            }
            let add = (sum + sstep - 1.0) * 0.5;
            step[0] += add;
            step[1] += add;
            fixed = true;
            locked = true;
        } else {
            let s = ldist / sstep;
            for v in step.iter_mut() {
                *v *= s;
            }
            fixed = true;
        }
    }
    for i in 0..2 {
        if step[i] > x[i] {
            if x[i] < epsilon {
                let step_len = step[0].fhypot(step[1]);
                if step_len > epsilon && (locked || step[i] > step_len * dir_epsilon) {
                    return false;
                }
                step[i] = x[i];
                fixed = true;
            } else {
                let s = x[i] / step[i];
                for v in step.iter_mut() {
                    *v *= s;
                }
                fixed = true;
            }
        }
    }
    if fixed {
        *x_next = [x[0] - step[0], x[1] - step[1], x[2] - step[2]];
        tri_clamp(x_next);
    }
    true
}

/// Solve `m * s = r` for a 3x3 matrix given by columns; `None` when singular (`invert_m3`).
fn solve3(cols: [Vec3; 3], r: Vec3) -> Option<[f64; 3]> {
    let det = cols[0].dot(cols[1].cross(cols[2]));
    if det == 0.0 {
        return None;
    }
    Some([r.dot(cols[1].cross(cols[2])) / det, cols[0].dot(r.cross(cols[2])) / det, cols[0].dot(cols[1].cross(r)) / det])
}

/// `target_project_solve_point_tri` with `BLI_newton3d_solve` (20 iterations).
fn solve_point_tri(co: [Vec3; 3], no: [Vec3; 3], p: Vec3, hit: Vec3, hit_d2: f64) -> Option<(Vec3, Vec3)> {
    let dist = hit_d2.sqrt();
    let magnitude = dist + manhattan(co[0]) + manhattan(co[1]) + manhattan(co[2]);
    let eps2 = (magnitude * 1e-6).powi(2);
    let w = interp_weights_tri(co, hit);
    let n = no[0] * w[0] + no[1] * w[1] + no[2] * w[2];
    let mut x = [w[0], w[1], if (p - hit).dot(n) < 0.0 { -dist } else { dist }];
    let s = TriSolve { co, no, p, n0n2: no[0] - no[2], n1n2: no[1] - no[2], c0c2: co[0] - co[2], c1c2: co[1] - co[2] };
    tri_clamp(&mut x);
    let (mut fdelta, mut c, mut nn) = s.deviation(x);
    let mut fdv = fdelta.len_sq();
    let mut i = 0;
    while i == 0 || (i < 20 && fdv > eps2) {
        let mut step = solve3(s.jacobian(x), fdelta)?;
        let mut x_next = [x[0] - step[0], x[1] - step[1], x[2] - step[2]];
        if !tri_correct(x, &mut step, &mut x_next) {
            return None;
        }
        let (mut fd, mut cc, mut nc) = s.deviation(x_next);
        let mut next = fd.len_sq();
        // Line search.
        while next > fdv && next > eps2 {
            let (g0, g1) = (fdv.sqrt(), next.sqrt());
            let step_len = (step[0] * step[0] + step[1] * step[1] + step[2] * step[2]).sqrt();
            let g01 = -g0 / step_len;
            let det = 2.0 * (g1 - g0 - g01);
            let l = if det == 0.0 { 0.1 } else { -g01 / det }.fmax(0.1);
            for v in step.iter_mut() {
                *v *= l;
            }
            x_next = [x[0] - step[0], x[1] - step[1], x[2] - step[2]];
            (fd, cc, nc) = s.deviation(x_next);
            next = fd.len_sq();
        }
        x = x_next;
        (fdelta, c, nn) = (fd, cc, nc);
        fdv = next;
        i += 1;
    }
    (fdv <= eps2).then_some((c, nn))
}

/// Best hit so far of a nearest search: (squared distance, point, unit normal, triangle).
type Nearest = Option<(f64, Vec3, Vec3, usize)>;

fn update_hit(best: &mut Nearest, t: usize, p: Vec3, hit: Vec3, no: Vec3) {
    let d2 = (hit - p).len_sq();
    if best.is_none_or(|b| d2 < b.0) {
        *best = Some((d2, hit, no.normalized(), t));
    }
}

/// `target_project_edge`: a boundary edge as an infinitely thin cylinder.
fn target_project_edge(tree: &Tree, b: &Boundary, t: usize, p: Vec3, best: &mut Nearest, e: (usize, usize)) {
    let (Some((dir0, pl0)), Some((dir1, pl1))) = (b.vert[e.0], b.vert[e.1]) else { return };
    let (v0, v1) = (tree.mesh.verts[e.0], tree.mesh.verts[e.1]);
    let dir = v1 - v0;
    let d0 = if dir0.dot(dir) < 0.0 { -pl0 } else { pl0 };
    let d1 = if dir1.dot(dir) < 0.0 { -pl1 } else { pl1 };
    let (d0v0, d0v1, d1v0, d1v1, d0co) = (d0.dot(v0), d0.dot(v1), d1.dot(v0), d1.dot(v1), d0.dot(p));
    let a = d0v1 - d0v0 + d1v0 - d1v1;
    if a == 0.0 {
        return;
    }
    let bq = 2.0 * d0v0 - d0v1 - d0co - d1v0 + d1.dot(p);
    let c = d0co - d0v0;
    let det = bq * bq - 4.0 * a * c;
    if det < 0.0 {
        return;
    }
    // Blender's two roots `(-b +- sqrt(det)) / 2a`, written so that a nearly vanishing `a` (the
    // planes of a regular rim) does not cancel: `q / a` and `c / q` with `q = -(b + sign(b) sqrt(det)) / 2`.
    let sdet = det.sqrt();
    let q = -0.5 * (bq + if bq < 0.0 { -sdet } else { sdet });
    let roots: &[f64] = if det > 0.0 { &[q / a, if q != 0.0 { c / q } else { q / a }] } else { &[-bq / (2.0 * a)] };
    for &x0 in roots {
        let mut x = x0;
        if (-1e-6..=1.0 + 1e-6).contains(&x) {
            x = x.clamp(0.0, 1.0);
            let hit = v0 + (v1 - v0) * x;
            let no = tree.vnorm[e.0] * (1.0 - x) + tree.vnorm[e.1] * x;
            update_hit(best, t, p, hit, no);
        }
    }
}

/// `mesh_corner_tris_target_project` for one triangle.
fn target_project_tri(tree: &Tree, t: usize, p: Vec3, best: &mut Nearest) {
    let co = tree.tri_co(t);
    let raw = closest_pt_on_tri(p, co[0], co[1], co[2]);
    let d2 = (p - raw).len_sq();
    if best.is_some_and(|b| d2 >= b.0) {
        return;
    }
    let no = tree.tris[t].map(|v| tree.vnorm[v]);
    if let Some((hit, n)) = solve_point_tri(co, no, p, raw, d2) {
        update_hit(best, t, p, hit, n);
    } else if let Some(b) = &tree.boundary {
        let v = tree.tris[t];
        for (k, (i, j)) in [(0, 1), (1, 2), (2, 0)].into_iter().enumerate() {
            let e = edge_key(v[i], v[j]);
            if tree.real[t][k] && b.edge_is_boundary.get(&e) == Some(&true) {
                target_project_edge(tree, b, t, p, best, e);
            }
        }
    }
}

/// Target Normal Project's nearest search: the triangle solution closest to `p` (every
/// triangle whose closest point could beat the best one is tried, as Blender's BVH search does).
fn target_project_nearest(tree: &Tree, p: Vec3) -> Nearest {
    let r0 = tree.bvh.closest_point(p)?.dist;
    let span = tree.bvh.root_aabb().size().len().fmax(1e-12);
    let mut r = r0 * 1.5 + span * 1e-6;
    let mut cand = Vec::new();
    loop {
        let all = r >= span * 4.0 + r0;
        if all {
            cand = (0..tree.tris.len()).collect();
        } else {
            let q = Aabb { min: p - Vec3::new(r, r, r), max: p + Vec3::new(r, r, r) };
            tree.bvh.query_aabb(&q, 0.0, &mut cand);
            cand.sort_unstable();
        }
        let mut best: Nearest = None;
        for &t in &cand {
            target_project_tri(tree, t, p, &mut best);
        }
        match best {
            Some(b) if b.0.sqrt() <= r || all => return Some(b),
            None if all => return None,
            Some(b) => r = b.0.sqrt() * (1.0 + 1e-9),
            None => r *= 2.0,
        }
    }
}

/// Nearest vertex of the target to `p` (`BLI_bvhtree_find_nearest` on the vertex tree).
struct VertIndex {
    /// (x, vertex) sorted by x.
    sorted: Vec<(f64, usize)>,
}

impl VertIndex {
    fn new(mesh: &PolyMesh) -> Self {
        let mut used = vec![false; mesh.verts.len()];
        for f in &mesh.faces {
            for &v in &f.verts {
                if v < used.len() {
                    used[v] = true;
                }
            }
        }
        let mut sorted: Vec<(f64, usize)> = used.iter().enumerate().filter(|(_, u)| **u).map(|(i, _)| (mesh.verts[i].x, i)).collect();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        Self { sorted }
    }
    fn nearest(&self, mesh: &PolyMesh, p: Vec3) -> Option<(f64, usize)> {
        let start = self.sorted.partition_point(|e| e.0 < p.x);
        let mut best: Option<(f64, usize)> = None;
        let try_at = |k: usize, best: &mut Option<(f64, usize)>| -> bool {
            let (x, v) = self.sorted[k];
            if best.is_some_and(|b| (x - p.x).powi(2) > b.0) {
                return false;
            }
            let d2 = (mesh.verts[v] - p).len_sq();
            if best.is_none_or(|b| d2 < b.0 || (d2 == b.0 && v < b.1)) {
                *best = Some((d2, v));
            }
            true
        };
        for k in start..self.sorted.len() {
            if !try_at(k, &mut best) {
                break;
            }
        }
        for k in (0..start).rev() {
            if !try_at(k, &mut best) {
                break;
            }
        }
        best
    }
}

/// Moves every vertex of `mesh` as Blender's Shrinkwrap modifier; returns the new positions and
/// how many vertices found the target.
pub fn shrinkwrap_blender(mesh: &PolyMesh, target: &PolyMesh, o: &BlenderWrap, op_id: u32) -> Result<(Vec<Vec3>, usize), String> {
    if !o.offset.is_finite() {
        return Err(format!("offset must be finite (got {})", o.offset));
    }
    if !(o.limit.is_finite() && o.limit >= 0.0) {
        return Err(format!("limit must be a distance >= 0 (got {})", o.limit));
    }
    if o.levels > 6 {
        return Err(format!("levels must be 0..=6 (got {})", o.levels));
    }
    let mut out = mesh.verts.clone();
    let mut used = vec![false; mesh.verts.len()];
    for f in &mesh.faces {
        for &v in &f.verts {
            if v < used.len() {
                used[v] = true;
            }
        }
    }
    let mut hits = 0usize;
    let goal = o.offset;
    match o.method {
        WrapMethod::NearestVertex => {
            let idx = VertIndex::new(target);
            if idx.sorted.is_empty() {
                return Err("target has no vertices".into());
            }
            for (i, co) in out.iter_mut().enumerate() {
                if !used[i] {
                    continue;
                }
                let Some((d2, v)) = idx.nearest(target, *co) else { continue };
                let mut w = 1.0;
                if d2 > FLT_EPS {
                    let d = d2.sqrt();
                    w *= (d - goal) / d;
                }
                *co += (target.verts[v] - *co) * w;
                hits += 1;
            }
        }
        WrapMethod::NearestSurface | WrapMethod::TargetProject => {
            let tree = Tree::new(target, o.method == WrapMethod::TargetProject)?;
            for (i, co) in out.iter_mut().enumerate() {
                if !used[i] {
                    continue;
                }
                let p = *co;
                let found = if o.method == WrapMethod::TargetProject {
                    target_project_nearest(&tree, p).or_else(|| tree.bvh.closest_point(p).map(|h| (h.dist_sq, h.point, h.normal, h.tri_idx)))
                } else {
                    tree.bvh.closest_point(p).map(|h| (h.dist_sq, h.point, h.normal, h.tri_idx))
                };
                if let Some((_, hit, no, t)) = found {
                    *co = snap_point(&tree, o.snap, t, hit, no, goal, p);
                    hits += 1;
                }
            }
        }
        WrapMethod::Project => {
            if !o.positive && !o.negative {
                return Ok((out, 0));
            }
            let axis = match o.axis {
                Some(a) if a.is_finite() && a.len_sq() >= FLT_EPS => Some(a.normalized()),
                Some(_) => return Ok((out, 0)),
                None => None,
            };
            let tree = Tree::new(target, false)?;
            let aux = o.aux.map(|m| Tree::new(m, false)).transpose()?;
            // Ray origins and directions: along normals Blender casts from the (limit) positions
            // with the vertex normals of the unsubdivided mesh.
            let (origins, normals) = if axis.is_none() {
                let n = crate::deformers::vertex_normals(mesh);
                let pos = if o.levels > 0 {
                    let s = crate::subsurf_limit::subsurf_limit(mesh, o.levels, None, op_id)?;
                    s.verts[..mesh.verts.len()].to_vec()
                } else {
                    mesh.verts.clone()
                };
                (pos, n)
            } else {
                (mesh.verts.clone(), Vec::new())
            };
            let limit2 = o.limit * o.limit;
            for (i, co) in out.iter_mut().enumerate() {
                if !used[i] {
                    continue;
                }
                let (origin, dir) = match axis {
                    Some(a) => (*co, a),
                    None => (origins[i], normals[i]),
                };
                if dir.len_sq() == 0.0 {
                    continue;
                }
                // (t, point, normal, triangle, from the auxiliary target)
                let mut hit: Option<(f64, Vec3, Vec3, usize, bool)> = None;
                let cast = |tree: &Tree, d: Vec3, cull: Cull, hit: &mut Option<(f64, Vec3, Vec3, usize, bool)>, is_aux: bool| -> bool {
                    let Some(h) = tree.bvh.raycast_min_t(origin, d, 1e-12, None) else { return false };
                    if hit.is_some_and(|b| h.t >= b.0) {
                        return false;
                    }
                    let dot = d.dot(h.normal);
                    if (cull == Cull::Front && dot <= 0.0) || (cull == Cull::Back && dot >= 0.0) {
                        return false;
                    }
                    *hit = Some((h.t, h.point, h.normal, h.tri_idx, is_aux));
                    true
                };
                if o.positive {
                    if let Some(a) = &aux {
                        cast(a, dir, Cull::Off, &mut hit, true);
                    }
                    cast(&tree, dir, o.cull, &mut hit, false);
                }
                if o.negative {
                    let cull = if o.invert_cull { o.cull.swapped() } else { o.cull };
                    if let Some(a) = &aux {
                        cast(a, -dir, Cull::Off, &mut hit, true);
                    }
                    cast(&tree, -dir, cull, &mut hit, false);
                }
                if limit2 != 0.0 && hit.is_some_and(|h| (h.1 - *co).len_sq() > limit2) {
                    hit = None;
                }
                if let Some((_, pt, no, t, is_aux)) = hit {
                    let tr = match (&aux, is_aux) {
                        (Some(a), true) => a,
                        _ => &tree,
                    };
                    *co = snap_point(tr, o.snap, t, pt, no, goal, origin);
                    hits += 1;
                }
            }
        }
    }
    Ok((out, hits))
}
