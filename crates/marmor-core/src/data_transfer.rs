//! Blender's Data Transfer (parity backlog F3): every element mapping of the modifier
//! (`BKE_mesh_remap_calc_*_from_mesh`), its mix modes and factor, max distance, ray radius,
//! the vertex-group mask, and the data it carries: vertex groups (with membership), float and
//! colour layers, bevel weights and creases, sharp and seam marks, UVs and custom normals.
//!
//! A mapping turns every target element into a list of weighted source elements (or none: the
//! target keeps its value). Values are then interpolated from those sources and mixed into the
//! target value by Blender's per-type rules.
//!
//! Deviations from Blender: `polyinterp_pnorproj` casts its rays on a fixed stratified pattern
//! instead of Blender's seeded random one; UV islands come from seam marks (as Blender's) but
//! Blender's island-precision A* correction is not done (its default precision 0 skips it too);
//! the sphere-swept rays of `ray_radius` place the hit at the sphere centre as Blender does.

use crate::fmath::Fmath;
use crate::attributes::{self as at, AttrType, Domain, Layer, Role};
use crate::bvh::TriBvh;
use crate::marks::{self, EdgeMark};
use crate::math::{Aabb, Vec3};
use crate::mesh::{edge_key, PolyMesh};
use smallvec::SmallVec;
use crate::hash::HashMap;

/// Weighted sources of one target element.
pub type Sources = SmallVec<[(usize, f64); 4]>;

/// Vertex mappings (Blender's `vert_mapping`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VertMap {
    Topology,
    Nearest,
    EdgeNearest,
    EdgeInterpNearest,
    PolyNearest,
    PolyInterpNearest,
    PolyInterpVnorProj,
}

/// Edge mappings (Blender's `edge_mapping`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeMap {
    Topology,
    VertNearest,
    Nearest,
    PolyNearest,
    EdgeInterpVnorProj,
}

/// Face-corner mappings (Blender's `loop_mapping`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopMap {
    Topology,
    NearestNormal,
    NearestPolyNor,
    NearestPoly,
    PolyInterpNearest,
    PolyInterpLnorProj,
}

/// Face mappings (Blender's `poly_mapping`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceMap {
    Topology,
    Nearest,
    Normal,
    PolyInterpPnorProj,
}

fn norm(s: &str) -> String {
    s.trim().to_ascii_lowercase().replace([' ', '-'], "_")
}

impl VertMap {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match norm(s).as_str() {
            "topology" => Self::Topology,
            "nearest" => Self::Nearest,
            "edge_nearest" => Self::EdgeNearest,
            "edgeinterp_nearest" | "edge_interpolated" => Self::EdgeInterpNearest,
            "poly_nearest" | "face_nearest" => Self::PolyNearest,
            "polyinterp_nearest" | "face_interpolated" | "nearest_face_interpolated" => Self::PolyInterpNearest,
            "polyinterp_vnorproj" | "projected" => Self::PolyInterpVnorProj,
            o => return Err(format!("unknown vert_mapping '{o}' (topology, nearest, edge_nearest, edgeinterp_nearest, poly_nearest, polyinterp_nearest, polyinterp_vnorproj)")),
        })
    }
}

impl EdgeMap {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match norm(s).as_str() {
            "topology" => Self::Topology,
            "vert_nearest" => Self::VertNearest,
            "nearest" => Self::Nearest,
            "poly_nearest" | "face_nearest" => Self::PolyNearest,
            "edgeinterp_vnorproj" | "projected" => Self::EdgeInterpVnorProj,
            o => return Err(format!("unknown edge_mapping '{o}' (topology, vert_nearest, nearest, poly_nearest, edgeinterp_vnorproj)")),
        })
    }
}

impl LoopMap {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match norm(s).as_str() {
            "topology" => Self::Topology,
            "nearest_normal" | "nearest_loopnor" => Self::NearestNormal,
            "nearest_polynor" => Self::NearestPolyNor,
            "nearest_poly" | "nearest_face" => Self::NearestPoly,
            "polyinterp_nearest" | "face_interpolated" | "nearest_face_interpolated" => Self::PolyInterpNearest,
            "polyinterp_lnorproj" | "projected" => Self::PolyInterpLnorProj,
            o => return Err(format!("unknown loop_mapping '{o}' (topology, nearest_normal, nearest_polynor, nearest_poly, polyinterp_nearest, polyinterp_lnorproj)")),
        })
    }
}

impl FaceMap {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match norm(s).as_str() {
            "topology" => Self::Topology,
            "nearest" => Self::Nearest,
            "normal" => Self::Normal,
            "polyinterp_pnorproj" | "projected" => Self::PolyInterpPnorProj,
            o => return Err(format!("unknown face_mapping '{o}' (topology, nearest, normal, polyinterp_pnorproj)")),
        })
    }
}

/// Blender's mix modes (`mix_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DtMix {
    Replace,
    AboveThreshold,
    BelowThreshold,
    Mix,
    Add,
    Sub,
    Mul,
}

impl DtMix {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match norm(s).as_str() {
            "replace" => Self::Replace,
            "above_threshold" | "above" => Self::AboveThreshold,
            "below_threshold" | "below" => Self::BelowThreshold,
            "mix" => Self::Mix,
            "add" => Self::Add,
            "sub" | "subtract" => Self::Sub,
            "mul" | "multiply" => Self::Mul,
            o => return Err(format!("unknown mix_mode '{o}' (replace, above_threshold, below_threshold, mix, add, sub, mul)")),
        })
    }
}

/// Which data to carry.
#[derive(Debug, Clone, Default)]
pub struct DtData {
    pub vgroups: bool,
    pub colors: bool,
    /// Generic layers (any domain).
    pub attrs: bool,
    /// Edge crease and bevel weight layers (and the vertex ones).
    pub edge_data: bool,
    pub sharp: bool,
    pub seam: bool,
    pub uvs: bool,
    pub normals: bool,
}

/// Mapping and mixing options.
#[derive(Debug, Clone)]
pub struct DtOptions {
    pub vert: VertMap,
    pub edge: EdgeMap,
    pub corner: LoopMap,
    pub face: FaceMap,
    pub mix: DtMix,
    pub factor: f64,
    /// Sources farther than this are ignored (`None`: no limit).
    pub max_distance: Option<f64>,
    pub ray_radius: f64,
    /// Per target vertex mix weights (Blender's vertex-group mask), already inverted if asked.
    pub mask: Option<Vec<f64>>,
}

impl Default for DtOptions {
    fn default() -> Self {
        Self {
            vert: VertMap::Nearest,
            edge: EdgeMap::Nearest,
            corner: LoopMap::NearestPolyNor,
            face: FaceMap::Nearest,
            mix: DtMix::Replace,
            factor: 1.0,
            max_distance: None,
            ray_radius: 0.0,
            mask: None,
        }
    }
}

/// What a transfer did.
#[derive(Debug, Clone, Default)]
pub struct DtReport {
    /// Layer / data names carried.
    pub names: Vec<String>,
    /// Target elements without a source, per domain carried (`point`, `edge`, `corner`, `face`).
    pub unmapped: Vec<(&'static str, usize, usize)>,
}

// ---------------------------------------------------------------------------------------------
// Source acceleration
// ---------------------------------------------------------------------------------------------

/// A source mesh (or one UV island of it) with its queries.
struct Src<'a> {
    m: &'a PolyMesh,
    /// Faces of this tree (all faces, or one island).
    faces: Vec<usize>,
    bvh: TriBvh,
    /// BVH face index -> source face index.
    bvh_face: Vec<usize>,
}

impl<'a> Src<'a> {
    fn new(m: &'a PolyMesh, faces: Option<Vec<usize>>) -> Self {
        match faces {
            None => {
                let faces: Vec<usize> = (0..m.faces.len()).collect();
                let bvh = TriBvh::build(m);
                Self { m, bvh_face: faces.clone(), faces, bvh }
            }
            Some(fs) => {
                let mut sub = PolyMesh::new();
                sub.verts = m.verts.clone();
                sub.faces = fs.iter().map(|&f| m.faces[f].clone()).collect();
                let bvh = TriBvh::build(&sub);
                Self { m, bvh_face: fs.clone(), faces: fs, bvh }
            }
        }
    }

    /// Nearest point of the surface: (face, point, distance).
    fn nearest_surface(&self, p: Vec3, max_d: f64) -> Option<(usize, Vec3, f64)> {
        let h = self.bvh.closest_point(p)?;
        (h.dist <= max_d).then(|| (self.bvh_face[h.face_idx], h.point, h.dist))
    }

    /// Source faces with a triangle whose box meets the ball (p, r).
    fn faces_near(&self, p: Vec3, r: f64) -> Vec<usize> {
        let mut bx = Aabb::empty();
        bx.include(p - Vec3::new(r, r, r));
        bx.include(p + Vec3::new(r, r, r));
        let mut tris = Vec::new();
        self.bvh.query_aabb(&bx, 1e-12, &mut tris);
        let mut out: Vec<usize> = tris.into_iter().map(|t| self.bvh_face[self.bvh.tris()[t].face_idx]).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Exact nearest vertex of the tree (every vertex lies on a face, and no vertex is nearer
    /// than the surface): (vertex, distance).
    fn nearest_vert(&self, p: Vec3, max_d: f64) -> Option<(usize, f64)> {
        let (f0, _, d0) = self.nearest_surface(p, max_d)?;
        let mut best = (usize::MAX, f64::INFINITY);
        for &v in &self.m.faces[f0].verts {
            let d = (self.m.verts[v] - p).len();
            if d < best.1 || (d == best.1 && v < best.0) {
                best = (v, d);
            }
        }
        let _ = d0;
        for f in self.faces_near(p, best.1) {
            for &v in &self.m.faces[f].verts {
                let d = (self.m.verts[v] - p).len();
                if d < best.1 || (d == best.1 && v < best.0) {
                    best = (v, d);
                }
            }
        }
        (best.1 <= max_d).then_some(best)
    }

    /// Exact nearest edge: (edge key, distance, factor along a->b of the nearest point).
    fn nearest_edge(&self, p: Vec3, max_d: f64) -> Option<((usize, usize), f64)> {
        let (f0, _, _) = self.nearest_surface(p, max_d)?;
        let mut best = ((usize::MAX, usize::MAX), f64::INFINITY);
        let test = |f: usize, best: &mut ((usize, usize), f64)| {
            let vs = &self.m.faces[f].verts;
            let k = vs.len();
            for i in 0..k {
                let e = edge_key(vs[i], vs[(i + 1) % k]);
                if e.0 == e.1 {
                    continue;
                }
                let d = seg_dist(p, self.m.verts[e.0], self.m.verts[e.1]).0;
                if d < best.1 || (d == best.1 && e < best.0) {
                    *best = (e, d);
                }
            }
        };
        test(f0, &mut best);
        let r = best.1;
        for f in self.faces_near(p, r) {
            test(f, &mut best);
        }
        (best.1 <= max_d).then_some(best)
    }

    /// Ray along `no` and against it (Blender casts both ways): (face, hit point, distance).
    /// `radius > 0` sweeps a sphere of that radius (the point is the sphere centre at contact).
    fn raycast(&self, co: Vec3, no: Vec3, radius: f64, max_d: f64) -> Option<(usize, Vec3, f64)> {
        if no.len_sq() < 1e-24 {
            return None;
        }
        let d = no.normalized();
        let mut best: Option<(usize, Vec3, f64)> = None;
        for dir in [d, -d] {
            let hit = if radius <= 0.0 {
                // Start a hair behind the point so a surface through it (t = 0) is not missed.
                let back = 1e-9 * (1.0 + co.x.abs().fmax(co.y.abs()).fmax(co.z.abs()));
                self.bvh
                    .raycast_min_t(co - dir * back, dir, f64::MIN_POSITIVE, None)
                    .map(|h| (self.bvh_face[h.face_idx], h.point, (h.t - back).fmax(0.0)))
            } else {
                self.spherecast(co, dir, radius, max_d)
            };
            if let Some(h) = hit {
                if h.2 <= max_d && best.is_none_or(|b| h.2 < b.2) {
                    best = Some(h);
                }
            }
        }
        best
    }

    /// Blender's ray cast against edges (`mesh_edges_spherecast`), both directions: the edge
    /// whose closest approach to the ray line is within `radius`, nearest along the ray.
    fn edge_raycast(&self, co: Vec3, no: Vec3, radius: f64, max_d: f64) -> Option<(usize, usize)> {
        if no.len_sq() < 1e-24 {
            return None;
        }
        let d = no.normalized();
        let rb = self.bvh.root_aabb();
        let far = ((rb.max - rb.min).len() + (co - (rb.min + rb.max) * 0.5).len() + radius).fmin(max_d);
        let mut best: Option<((usize, usize), f64)> = None;
        for dir in [d, -d] {
            let mut bx = Aabb::empty();
            bx.include(co);
            bx.include(co + dir * far);
            bx.include(bx.min - Vec3::new(radius, radius, radius));
            bx.include(bx.max + Vec3::new(radius, radius, radius));
            let mut tris = Vec::new();
            self.bvh.query_aabb(&bx, 1e-12, &mut tris);
            let mut faces: Vec<usize> = tris.into_iter().map(|t| self.bvh_face[self.bvh.tris()[t].face_idx]).collect();
            faces.sort_unstable();
            faces.dedup();
            for f in faces {
                let vs = &self.m.faces[f].verts;
                let k = vs.len();
                for i in 0..k {
                    let e = edge_key(vs[i], vs[(i + 1) % k]);
                    if e.0 == e.1 {
                        continue;
                    }
                    let (v1, v2) = (self.m.verts[e.0], self.m.verts[e.1]);
                    // Closest points of the two lines.
                    let u = v2 - v1;
                    let w0 = v1 - co;
                    let (a, b, c) = (u.dot(u), u.dot(dir), dir.dot(dir));
                    let (dd, ee) = (u.dot(w0), dir.dot(w0));
                    let den = a * c - b * b;
                    if den.abs() < 1e-18 {
                        continue;
                    }
                    let s = (b * ee - c * dd) / den;
                    let t = (a * ee - b * dd) / den;
                    if t < 0.0 {
                        continue;
                    }
                    let i2 = co + dir * t;
                    let i1 = v1 + u * s.clamp(0.0, 1.0);
                    if (i1 - i2).len_sq() > radius * radius || t > far {
                        continue;
                    }
                    if best.is_none_or(|b| t < b.1) {
                        best = Some((e, t));
                    }
                }
            }
        }
        best.map(|b| b.0)
    }

    fn spherecast(&self, o: Vec3, d: Vec3, r: f64, max_d: f64) -> Option<(usize, Vec3, f64)> {
        let rb = self.bvh.root_aabb();
        let far = [rb.min, rb.max].iter().flat_map(|a| [rb.min, rb.max].map(move |b| (*a, b))).fold(0.0f64, |m, (a, b)| {
            let c = Vec3::new(a.x, b.y, if m > 0.0 { a.z } else { b.z });
            m.fmax((c - o).len())
        });
        let far = (far + (rb.max - rb.min).len() + r).fmin(max_d);
        let mut bx = Aabb::empty();
        bx.include(o);
        bx.include(o + d * far);
        bx.include(bx.min - Vec3::new(r, r, r));
        bx.include(bx.max + Vec3::new(r, r, r));
        let mut tris = Vec::new();
        self.bvh.query_aabb(&bx, 1e-12, &mut tris);
        let mut best: Option<(usize, f64)> = None;
        for t in tris {
            let tr = &self.bvh.tris()[t];
            if let Some(l) = sweep_sphere_tri(o, d, r, tr.v0, tr.v1, tr.v2) {
                if l <= far && best.is_none_or(|b| l < b.1) {
                    best = Some((self.bvh_face[tr.face_idx], l));
                }
            }
        }
        best.map(|(f, l)| (f, o + d * l, l))
    }
}

/// Distance from `p` to segment ab and the factor of the nearest point.
fn seg_dist(p: Vec3, a: Vec3, b: Vec3) -> (f64, f64) {
    let ab = b - a;
    let l2 = ab.len_sq();
    let t = if l2 > 0.0 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    ((a + ab * t - p).len(), t)
}

/// First contact of a sphere of radius `r` moving from `o` along unit `d` with triangle abc.
fn sweep_sphere_tri(o: Vec3, d: Vec3, r: f64, a: Vec3, b: Vec3, c: Vec3) -> Option<f64> {
    let mut best = f64::INFINITY;
    let n = (b - a).cross(c - a);
    if n.len_sq() > 1e-30 {
        let n = n.normalized();
        let s0 = (o - a).dot(n);
        let dn = d.dot(n);
        if dn.abs() > 1e-15 {
            // Contact with the face interior: the sphere touches the plane at signed distance r.
            let side = if s0 >= 0.0 { 1.0 } else { -1.0 };
            let t = (side * r - s0) / dn;
            if t >= 0.0 {
                let q = o + d * t - n * (side * r);
                if point_in_tri(q, a, b, c, n) {
                    best = best.fmin(t);
                }
            } else if s0.abs() <= r {
                let q = o - n * s0;
                if point_in_tri(q, a, b, c, n) {
                    best = 0.0;
                }
            }
        }
    }
    // Vertices.
    for v in [a, b, c] {
        if let Some(t) = ray_sphere(o, d, v, r) {
            best = best.fmin(t);
        }
    }
    // Edges (capsules).
    for (p, q) in [(a, b), (b, c), (c, a)] {
        let e = q - p;
        let el2 = e.len_sq();
        if el2 < 1e-30 {
            continue;
        }
        let m = o - p;
        let de = d.dot(e);
        let me = m.dot(e);
        let aa = el2 - de * de;
        let bb = el2 * m.dot(d) - me * de;
        let cc = el2 * (m.len_sq() - r * r) - me * me;
        if aa.abs() < 1e-30 {
            continue;
        }
        let disc = bb * bb - aa * cc;
        if disc < 0.0 {
            continue;
        }
        let t = (-bb - disc.sqrt()) / aa;
        let t = if t < 0.0 && cc <= 0.0 { 0.0 } else { t };
        if t >= 0.0 {
            let s = (me + t * de) / el2;
            if (0.0..=1.0).contains(&s) {
                best = best.fmin(t);
            }
        }
    }
    best.is_finite().then_some(best)
}

fn ray_sphere(o: Vec3, d: Vec3, c: Vec3, r: f64) -> Option<f64> {
    let m = o - c;
    let b = m.dot(d);
    let cc = m.len_sq() - r * r;
    if cc <= 0.0 {
        return Some(0.0);
    }
    let disc = b * b - cc;
    if disc < 0.0 || b > 0.0 {
        return None;
    }
    Some(-b - disc.sqrt())
}

fn point_in_tri(p: Vec3, a: Vec3, b: Vec3, c: Vec3, n: Vec3) -> bool {
    let e = 1e-12;
    (b - a).cross(p - a).dot(n) >= -e && (c - b).cross(p - b).dot(n) >= -e && (a - c).cross(p - c).dot(n) >= -e
}

/// Blender's `interp_weights_poly_v3`: mean-value weights of face `f` at `co` (which may lie off
/// the face, as a swept-sphere hit does) over its corners (local corner index, weight); a point on
/// a corner or an edge interpolates linearly there.
fn face_interp(m: &PolyMesh, f: usize, co: Vec3) -> Sources {
    let vs = &m.faces[f].verts;
    let n = vs.len();
    let v: SmallVec<[Vec3; 8]> = vs.iter().map(|&i| m.verts[i]).collect();
    let max_value = v.iter().fold(0.0f64, |a, p| a.fmax((p.x - co.x).abs()).fmax((p.y - co.y).abs()).fmax((p.z - co.z).abs()));
    let eps = 16.0 * f32::EPSILON as f64 * max_value;
    let half_tan = |a: (Vec3, f64), b: (Vec3, f64)| -> f64 {
        let area = a.0.cross(b.0).len();
        if area != 0.0 {
            let r = (a.1 * b.1 - a.0.dot(b.0)) / area;
            if r.is_finite() {
                return r;
            }
        }
        0.0
    };
    let dir = |p: Vec3| (p - co, (p - co).len());
    let mut w = vec![0.0f64; n];
    let mut total = 0.0;
    let mut i_curr = n - 1;
    let mut d_curr;
    let mut d_next = dir(v[n - 1]);
    let mut ht_prev = half_tan(dir(v[(n + n - 2) % n]), d_next);
    let mut hit: Option<(bool, usize, usize)> = None;
    for i_next in 0..n {
        if d_next.1 < eps {
            hit = Some((true, i_curr, i_next));
            break;
        }
        if seg_dist(co, v[i_curr], v[i_next]).0.powi(2) < eps * eps {
            hit = Some((false, i_curr, i_next));
            break;
        }
        d_curr = d_next;
        d_next = dir(v[i_next]);
        let ht = half_tan(d_curr, d_next);
        w[i_curr] = (ht_prev + ht) / d_curr.1;
        total += w[i_curr];
        i_curr = i_next;
        ht_prev = ht;
    }
    let mut out = Sources::new();
    match hit {
        Some((true, c, _)) => out.push((c, 1.0)),
        Some((false, c, nx)) => {
            let (_, t) = seg_dist(co, v[c], v[nx]);
            out.push((c, 1.0 - t));
            out.push((nx, t));
        }
        None => {
            for (i, x) in w.into_iter().enumerate() {
                let x = if total != 0.0 { x / total } else { x };
                if x != 0.0 {
                    out.push((i, x));
                }
            }
        }
    }
    out
}

/// The corner of face `f` whose vertex is nearest to `p` (local index).
fn face_nearest_corner(m: &PolyMesh, f: usize, p: Vec3) -> usize {
    let vs = &m.faces[f].verts;
    (0..vs.len()).min_by(|&a, &b| (m.verts[vs[a]] - p).len_sq().total_cmp(&(m.verts[vs[b]] - p).len_sq())).unwrap_or(0)
}

fn face_center(m: &PolyMesh, f: usize) -> Vec3 {
    let vs = &m.faces[f].verts;
    vs.iter().fold(Vec3::ZERO, |a, &v| a + m.verts[v]) / vs.len().max(1) as f64
}

fn unit_face_normal(m: &PolyMesh, f: usize) -> Vec3 {
    let n = m.face_normal(f);
    if n.len_sq() > 1e-30 {
        n.normalized()
    } else {
        Vec3::Z
    }
}

const APPROX_NR: usize = 3;
const APPROX_FAC: f64 = 5.0;

/// Blender's ray with up to three widening retries (`ray_radius > 0`): (face, point, dist, w).
fn approx_ray(src: &Src, co: Vec3, no: Vec3, radius: f64, max_d: f64) -> Option<(usize, Vec3, f64, f64)> {
    let n = if radius > 0.0 { APPROX_NR } else { 1 };
    let mut w = 1.0;
    for _ in 0..n {
        if let Some((f, p, d)) = src.raycast(co, no, radius / w, max_d) {
            return Some((f, p, d, w));
        }
        w /= APPROX_FAC;
    }
    None
}

// ---------------------------------------------------------------------------------------------
// Mappings
// ---------------------------------------------------------------------------------------------

fn count_err(what: &str, a: usize, b: usize) -> String {
    format!("mapping \"topology\" needs the same number of {what}s ({a} on the source, {b} here)")
}

/// Vertex mapping: sources are source vertex indices.
pub fn map_verts(src_m: &PolyMesh, dst: &PolyMesh, mode: VertMap, max_d: f64, ray_radius: f64) -> Result<Vec<Option<Sources>>, String> {
    if mode == VertMap::Topology {
        if src_m.verts.len() != dst.verts.len() {
            return Err(count_err("vertex", src_m.verts.len(), dst.verts.len()));
        }
        return Ok((0..dst.verts.len()).map(|i| Some(SmallVec::from_slice(&[(i, 1.0)]))).collect());
    }
    let src = Src::new(src_m, None);
    let vn = if mode == VertMap::PolyInterpVnorProj { crate::deformers::vertex_normals(dst) } else { Vec::new() };
    let mut out = Vec::with_capacity(dst.verts.len());
    for (i, &p) in dst.verts.iter().enumerate() {
        let item = match mode {
            VertMap::Topology => unreachable!(),
            VertMap::Nearest => src.nearest_vert(p, max_d).map(|(v, _)| SmallVec::from_slice(&[(v, 1.0)])),
            VertMap::EdgeNearest | VertMap::EdgeInterpNearest => src.nearest_edge(p, max_d).map(|((a, b), _)| {
                let (pa, pb) = (src_m.verts[a], src_m.verts[b]);
                if mode == VertMap::EdgeNearest {
                    let v = if (p - pa).len_sq() > (p - pb).len_sq() { b } else { a };
                    SmallVec::from_slice(&[(v, 1.0)])
                } else {
                    // Blender: weight of a = line factor of p from b to a, clamped.
                    let ab = pa - pb;
                    let wa = if ab.len_sq() > 0.0 { ((p - pb).dot(ab) / ab.len_sq()).clamp(0.0, 1.0) } else { 0.5 };
                    SmallVec::from_slice(&[(a, wa), (b, 1.0 - wa)])
                }
            }),
            VertMap::PolyNearest | VertMap::PolyInterpNearest => src.nearest_surface(p, max_d).map(|(f, q, _)| {
                let vs = &src_m.faces[f].verts;
                if mode == VertMap::PolyNearest {
                    SmallVec::from_slice(&[(vs[face_nearest_corner(src_m, f, q)], 1.0)])
                } else {
                    face_interp(src_m, f, q).into_iter().map(|(k, w)| (vs[k], w)).collect()
                }
            }),
            VertMap::PolyInterpVnorProj => src.raycast(p, vn[i], ray_radius, max_d).map(|(f, q, _)| {
                let vs = &src_m.faces[f].verts;
                face_interp(src_m, f, q).into_iter().map(|(k, w)| (vs[k], w)).collect()
            }),
        };
        out.push(item);
    }
    Ok(out)
}

/// Edge mapping: sources are indices into `at::mesh_edges(src)`.
pub fn map_edges(src_m: &PolyMesh, dst: &PolyMesh, mode: EdgeMap, max_d: f64, ray_radius: f64) -> Result<Vec<Option<Sources>>, String> {
    let se = at::mesh_edges(src_m);
    let de = at::mesh_edges(dst);
    if mode == EdgeMap::Topology {
        if se.len() != de.len() {
            return Err(count_err("edge", se.len(), de.len()));
        }
        return Ok((0..de.len()).map(|i| Some(SmallVec::from_slice(&[(i, 1.0)]))).collect());
    }
    let sidx = at::edge_index(&se);
    let src = Src::new(src_m, None);
    let mut out = Vec::with_capacity(de.len());
    match mode {
        EdgeMap::Topology => unreachable!(),
        EdgeMap::VertNearest => {
            let mut vert_edges: Vec<Vec<usize>> = vec![Vec::new(); src_m.verts.len()];
            for (i, &(a, b)) in se.iter().enumerate() {
                vert_edges[a].push(i);
                vert_edges[b].push(i);
            }
            let mut near: HashMap<usize, Option<(usize, f64)>> = HashMap::default();
            for &(a, b) in &de {
                let mut best = (usize::MAX, f64::INFINITY);
                for (v, other) in [(a, b), (b, a)] {
                    let nv = *near.entry(v).or_insert_with(|| src.nearest_vert(dst.verts[v], max_d));
                    let Some((sv, d0)) = nv else { continue };
                    for &ei in &vert_edges[sv] {
                        let (x, y) = se[ei];
                        let so = if x == sv { y } else { x };
                        let tot = d0 + (src_m.verts[so] - dst.verts[other]).len();
                        if tot < best.1 {
                            best = (ei, tot);
                        }
                    }
                }
                out.push((best.0 != usize::MAX).then(|| SmallVec::from_slice(&[(best.0, 1.0)])));
            }
        }
        EdgeMap::Nearest => {
            for &(a, b) in &de {
                let m = (dst.verts[a] + dst.verts[b]) * 0.5;
                out.push(src.nearest_edge(m, max_d).and_then(|(e, _)| sidx.get(&e).map(|&i| SmallVec::from_slice(&[(i, 1.0)]))));
            }
        }
        EdgeMap::PolyNearest => {
            for &(a, b) in &de {
                let m = (dst.verts[a] + dst.verts[b]) * 0.5;
                let item = src.nearest_surface(m, max_d).and_then(|(f, _, _)| {
                    let vs = &src_m.faces[f].verts;
                    let k = vs.len();
                    (0..k)
                        .map(|i| edge_key(vs[i], vs[(i + 1) % k]))
                        .filter(|e| e.0 != e.1)
                        .min_by(|x, y| {
                            let dx = ((src_m.verts[x.0] + src_m.verts[x.1]) * 0.5 - m).len_sq();
                            let dy = ((src_m.verts[y.0] + src_m.verts[y.1]) * 0.5 - m).len_sq();
                            dx.total_cmp(&dy)
                        })
                        .and_then(|e| sidx.get(&e).map(|&i| SmallVec::from_slice(&[(i, 1.0)])))
                });
                out.push(item);
            }
        }
        EdgeMap::EdgeInterpVnorProj => {
            // Rays from points along the edge (normals slerped from its vertices); each ray's
            // hit counts for the nearest edge of the hit face (Blender casts against the edges).
            let vn = crate::deformers::vertex_normals(dst);
            for &(a, b) in &de {
                let (p1, p2) = (dst.verts[a], dst.verts[b]);
                let len = (p2 - p1).len();
                let grid = if ray_radius > 0.0 { ((len / ray_radius) + 0.5) as usize } else { usize::MAX };
                let grid = grid.clamp(5, 100);
                let mut acc: HashMap<usize, f64> = HashMap::default();
                let mut tot = 0.0;
                for j in 0..grid {
                    let t = j as f64 / grid as f64;
                    let co = p1 + (p2 - p1) * t;
                    let no = slerp(vn[a], vn[b], t);
                    // Blender casts against the source edges: a ray hits an edge passing within
                    // the ray radius (so a zero radius practically never hits).
                    let n = if ray_radius > 0.0 { APPROX_NR } else { 1 };
                    let mut w = 1.0;
                    for _ in 0..n {
                        if let Some(e) = src.edge_raycast(co, no, ray_radius / w, max_d) {
                            if let Some(ei) = sidx.get(&e) {
                                *acc.entry(*ei).or_default() += w;
                                tot += w;
                            }
                            break;
                        }
                        w /= APPROX_FAC;
                    }
                }
                if tot > grid as f64 / 2.0 {
                    let mut s: Sources = acc.into_iter().map(|(i, w)| (i, w / tot)).collect();
                    s.sort_by_key(|x| x.0);
                    out.push(Some(s));
                } else {
                    out.push(None);
                }
            }
        }
    }
    Ok(out)
}

fn slerp(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    let (a, b) = (a.normalized(), b.normalized());
    let c = a.dot(b).clamp(-1.0, 1.0);
    let th = c.facos();
    if th < 1e-6 {
        return (a * (1.0 - t) + b * t).normalized();
    }
    let s = th.fsin();
    if s.abs() < 1e-9 {
        return (a * (1.0 - t) + b * t).normalized();
    }
    a * (((1.0 - t) * th).fsin() / s) + b * ((t * th).fsin() / s)
}

/// Faces of each UV island of `m` (split by seam marks and open edges), or `None` with no seams.
fn seam_islands(m: &PolyMesh) -> Option<Vec<Vec<usize>>> {
    let seams = marks::edge_marks(m, EdgeMark::Seam);
    if seams.is_empty() {
        return None;
    }
    let mut ef: HashMap<(usize, usize), SmallVec<[usize; 2]>> = HashMap::default();
    for (fi, f) in m.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            ef.entry(edge_key(f.verts[i], f.verts[(i + 1) % k])).or_default().push(fi);
        }
    }
    let mut uf = marks::UnionFind::new(m.faces.len());
    for (e, fs) in &ef {
        if fs.len() == 2 && !seams.contains(e) {
            uf.union(fs[0], fs[1]);
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::default();
    for fi in 0..m.faces.len() {
        groups.entry(uf.find(fi)).or_default().push(fi);
    }
    let mut out: Vec<Vec<usize>> = groups.into_values().collect();
    out.sort_by_key(|g| g[0]);
    (out.len() > 1).then_some(out)
}

/// Face-corner mapping: sources are flat corner indices of the source (`at::corner_offsets`).
/// `islands`: split the source into seam islands (UVs).
pub fn map_corners(src_m: &PolyMesh, dst: &PolyMesh, mode: LoopMap, max_d: f64, ray_radius: f64, islands: bool) -> Result<Vec<Option<Sources>>, String> {
    let soff = at::corner_offsets(src_m);
    let doff = at::corner_offsets(dst);
    let n_dst = *doff.last().unwrap_or(&0);
    if mode == LoopMap::Topology {
        let n_src = *soff.last().unwrap_or(&0);
        if n_src != n_dst {
            return Err(count_err("face corner", n_src, n_dst));
        }
        return Ok((0..n_dst).map(|i| Some(SmallVec::from_slice(&[(i, 1.0)]))).collect());
    }
    let trees: Vec<Src> = match islands.then(|| seam_islands(src_m)).flatten() {
        Some(groups) => groups.into_iter().map(|g| Src::new(src_m, Some(g))).collect(),
        None => vec![Src::new(src_m, None)],
    };
    let use_from_vert = matches!(mode, LoopMap::NearestNormal | LoopMap::NearestPolyNor);
    let dst_lnor = if matches!(mode, LoopMap::NearestNormal | LoopMap::PolyInterpLnorProj) { dst.compute_corner_normals() } else { Vec::new() };
    let src_lnor = if mode == LoopMap::NearestNormal { src_m.compute_corner_normals() } else { Vec::new() };
    let src_fnor: Vec<Vec3> = (0..src_m.faces.len()).map(|f| unit_face_normal(src_m, f)).collect();
    let src_cent: Vec<Vec3> = if use_from_vert { (0..src_m.faces.len()).map(|f| face_center(src_m, f)).collect() } else { Vec::new() };
    // Source corners around each vertex: (face, local corner).
    let mut vert_corners: Vec<Vec<(usize, usize)>> = vec![Vec::new(); src_m.verts.len()];
    if use_from_vert {
        for (fi, f) in src_m.faces.iter().enumerate() {
            for (ci, &v) in f.verts.iter().enumerate() {
                vert_corners[v].push((fi, ci));
            }
        }
    }
    let mut face_in_tree: Vec<Vec<bool>> = Vec::new();
    for t in &trees {
        let mut m = vec![false; src_m.faces.len()];
        for &f in &t.faces {
            m[f] = true;
        }
        face_in_tree.push(m);
    }
    struct Res {
        factor: f64,
        /// Use-from-vert: (face, local corner); else face.
        face: usize,
        corner: usize,
        point: Vec3,
        ok: bool,
    }
    let mut out: Vec<Option<Sources>> = vec![None; n_dst];
    for (fd, f) in dst.faces.iter().enumerate() {
        let pnor_dst = unit_face_normal(dst, fd);
        let pcent_dst = face_center(dst, fd);
        let mut best_tree: Option<(usize, f64)> = None;
        let mut all: Vec<Vec<Res>> = Vec::with_capacity(trees.len());
        for (ti, tree) in trees.iter().enumerate() {
            let mut res = Vec::with_capacity(f.verts.len());
            for (ci, &v) in f.verts.iter().enumerate() {
                let p = dst.verts[v];
                let r = if use_from_vert {
                    match tree.nearest_vert(p, max_d) {
                        Some((sv, hit)) => {
                            let (nor_dst, use_loops) = if mode == LoopMap::NearestNormal { (dst_lnor[fd][ci], true) } else { (pnor_dst, false) };
                            let mut best_dot = -2.0f64;
                            let mut best_sq = f64::INFINITY;
                            let mut best: Option<(usize, usize)> = None;
                            for &(sf, sc) in &vert_corners[sv] {
                                if !face_in_tree[ti][sf] {
                                    continue;
                                }
                                let ns = if use_loops { src_lnor[sf][sc] } else { src_fnor[sf] };
                                let dot = ns.dot(nor_dst);
                                if dot > best_dot - 1e-6 {
                                    let sq = (pcent_dst - src_cent[sf]).len_sq();
                                    if dot > best_dot + 1e-6 || sq < best_sq {
                                        best_dot = dot;
                                        best_sq = sq;
                                        best = Some((sf, sc));
                                    }
                                }
                            }
                            match best {
                                Some((sf, sc)) => {
                                    let bd = (best_dot + 1.0) * 0.5;
                                    Res { factor: if hit > 0.0 { bd / hit } else { 1e18 }, face: sf, corner: sc, point: p, ok: true }
                                }
                                None => Res { factor: if hit > 0.0 { 0.0 } else { 1e18 }, face: 0, corner: 0, point: p, ok: false },
                            }
                        }
                        None => Res { factor: 0.0, face: 0, corner: 0, point: p, ok: false },
                    }
                } else if mode == LoopMap::PolyInterpLnorProj {
                    match approx_ray(tree, p, dst_lnor[fd][ci], ray_radius, max_d) {
                        Some((sf, q, hit, w)) => Res { factor: (if hit > 0.0 { 1.0 / hit } else { 1e18 }) * w, face: sf, corner: 0, point: q, ok: true },
                        // Fallback to the nearest point, with no say in the island choice.
                        None => match tree.nearest_surface(p, max_d) {
                            Some((sf, q, _)) => Res { factor: 0.0, face: sf, corner: 0, point: q, ok: true },
                            None => Res { factor: 0.0, face: 0, corner: 0, point: p, ok: false },
                        },
                    }
                } else {
                    match tree.nearest_surface(p, max_d) {
                        Some((sf, q, hit)) => Res { factor: if hit > 0.0 { 1.0 / hit } else { 1e18 }, face: sf, corner: 0, point: q, ok: true },
                        None => Res { factor: 0.0, face: 0, corner: 0, point: p, ok: false },
                    }
                };
                res.push(r);
            }
            let fac = res.iter().map(|r| r.factor).sum::<f64>() / f.verts.len().max(1) as f64;
            if fac > best_tree.map_or(0.0, |b| b.1) {
                best_tree = Some((ti, fac));
            }
            all.push(res);
        }
        let Some((bt, _)) = best_tree else { continue };
        for (ci, r) in all[bt].iter().enumerate() {
            if !r.ok {
                continue;
            }
            let li = doff[fd] + ci;
            let sf = r.face;
            out[li] = Some(if use_from_vert {
                SmallVec::from_slice(&[(soff[sf] + r.corner, 1.0)])
            } else if mode == LoopMap::NearestPoly {
                SmallVec::from_slice(&[(soff[sf] + face_nearest_corner(src_m, sf, r.point), 1.0)])
            } else {
                face_interp(src_m, sf, r.point).into_iter().map(|(k, w)| (soff[sf] + k, w)).collect()
            });
        }
    }
    Ok(out)
}

/// Face mapping: sources are source face indices.
pub fn map_faces(src_m: &PolyMesh, dst: &PolyMesh, mode: FaceMap, max_d: f64, ray_radius: f64) -> Result<Vec<Option<Sources>>, String> {
    if mode == FaceMap::Topology {
        if src_m.faces.len() != dst.faces.len() {
            return Err(count_err("face", src_m.faces.len(), dst.faces.len()));
        }
        return Ok((0..dst.faces.len()).map(|i| Some(SmallVec::from_slice(&[(i, 1.0)]))).collect());
    }
    let src = Src::new(src_m, None);
    let mut out = Vec::with_capacity(dst.faces.len());
    for fd in 0..dst.faces.len() {
        let c = face_center(dst, fd);
        let n = unit_face_normal(dst, fd);
        let item = match mode {
            FaceMap::Topology => unreachable!(),
            FaceMap::Nearest => src.nearest_surface(c, max_d).map(|(f, _, _)| SmallVec::from_slice(&[(f, 1.0)])),
            FaceMap::Normal => src.raycast(c, n, ray_radius, max_d).map(|(f, _, _)| SmallVec::from_slice(&[(f, 1.0)])),
            FaceMap::PolyInterpPnorProj => {
                // Stratified samples over the face's triangles (Blender: seeded random samples),
                // 4x4 .. 20x20 rays by ray_radius, each hit weighted (widening retries count less).
                let tris = dst.triangulate_face_corners(fd);
                let vs = &dst.faces[fd].verts;
                let pts: Vec<Vec3> = vs.iter().map(|&v| dst.verts[v]).collect();
                let (lo, hi) = pts.iter().fold((Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY)), |(lo, hi), p| {
                    (Vec3::new(lo.x.fmin(p.x), lo.y.fmin(p.y), lo.z.fmin(p.z)), Vec3::new(hi.x.fmax(p.x), hi.y.fmax(p.y), hi.z.fmax(p.z)))
                });
                let size = (hi - lo).len();
                let side = if ray_radius > 0.0 { (((size / ray_radius) + 0.5) as usize).clamp(4, 20) } else { 4 };
                let total = side * side;
                let area: Vec<f64> = tris.iter().map(|t| (pts[t[1]] - pts[t[0]]).cross(pts[t[2]] - pts[t[0]]).len() * 0.5).collect();
                let tot_area: f64 = area.iter().sum::<f64>().fmax(1e-30);
                let mut acc: HashMap<usize, f64> = HashMap::default();
                let mut tot = 0.0;
                let (mut done_area, mut done_rays) = (0.0, 0usize);
                for (ti, t) in tris.iter().enumerate() {
                    done_area += area[ti];
                    let want = ((total as f64 * done_area / tot_area + 0.5) as usize).saturating_sub(done_rays);
                    done_rays += want;
                    let g = (want as f64).sqrt().ceil().fmax(1.0) as usize;
                    let mut k = 0;
                    'samples: for i in 0..g {
                        for j in 0..g {
                            if k >= want {
                                break 'samples;
                            }
                            k += 1;
                            let (mut u, mut v) = ((i as f64 + 0.5) / g as f64, (j as f64 + 0.5) / g as f64);
                            if u + v > 1.0 {
                                u = 1.0 - u;
                                v = 1.0 - v;
                            }
                            let co = pts[t[0]] + (pts[t[1]] - pts[t[0]]) * u + (pts[t[2]] - pts[t[0]]) * v;
                            if let Some((f, _, _, w)) = approx_ray(&src, co, n, ray_radius, max_d) {
                                *acc.entry(f).or_default() += w;
                                tot += w;
                            }
                        }
                    }
                }
                (tot > 0.0).then(|| {
                    let mut s: Sources = acc.into_iter().map(|(i, w)| (i, w / tot)).collect();
                    s.sort_by_key(|x| x.0);
                    s
                })
            }
        };
        out.push(item);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Mixing (Blender's data_transfer_interp_float_do, layerCopyValue_* rules)
// ---------------------------------------------------------------------------------------------

/// Float rule (vertex groups, bevel weights, creases, generic floats).
pub fn mix_float(mode: DtMix, dst: f64, src: f64, f: f64) -> f64 {
    if (mode == DtMix::AboveThreshold && dst < f) || (mode == DtMix::BelowThreshold && dst > f) {
        return dst;
    }
    let r = match mode {
        DtMix::AboveThreshold | DtMix::BelowThreshold => return src,
        DtMix::Mix => (dst + src) * 0.5,
        DtMix::Add => dst + src,
        DtMix::Sub => dst - src,
        DtMix::Mul => dst * src,
        DtMix::Replace => src,
    };
    f * r + (1.0 - f) * dst
}

/// Colour rule (`layerCopyValue_propcol` with Blender's pre-multiplied blend functions).
pub fn mix_color(mode: DtMix, dst: [f64; 4], src: [f64; 4], f: f64) -> [f64; 4] {
    match mode {
        DtMix::AboveThreshold | DtMix::BelowThreshold => {
            let g = (dst[0] + dst[1] + dst[2]) / 3.0;
            if (mode == DtMix::AboveThreshold && g < f) || (mode == DtMix::BelowThreshold && g > f) {
                return dst;
            }
            src
        }
        _ => {
            let (s1, s2) = (dst, src);
            let tmp = if s2[3] == 0.0 && mode != DtMix::Replace {
                s1
            } else {
                match mode {
                    DtMix::Mix => {
                        let mt = 1.0 - s2[3];
                        [mt * s1[0] + s2[0], mt * s1[1] + s2[1], mt * s1[2] + s2[2], mt * s1[3] + s2[3]]
                    }
                    DtMix::Add => [s1[0] + s2[0] * s1[3], s1[1] + s2[1] * s1[3], s1[2] + s2[2] * s1[3], s1[3]],
                    DtMix::Sub => [(s1[0] - s2[0] * s1[3]).fmax(0.0), (s1[1] - s2[1] * s1[3]).fmax(0.0), (s1[2] - s2[2] * s1[3]).fmax(0.0), s1[3]],
                    DtMix::Mul => {
                        let mt = 1.0 - s2[3];
                        [mt * s1[0] + s1[0] * s2[0] * s1[3], mt * s1[1] + s1[1] * s2[1] * s1[3], mt * s1[2] + s1[2] * s2[2] * s1[3], s1[3]]
                    }
                    _ => s2,
                }
            };
            let mt = 1.0 - f;
            [mt * dst[0] + f * tmp[0], mt * dst[1] + f * tmp[1], mt * dst[2] + f * tmp[2], mt * dst[3] + f * tmp[3]]
        }
    }
}

/// UV rule (`layerCopyValue_propfloat2`): every mode interpolates by the factor.
pub fn mix_uv(dst: [f64; 2], src: [f64; 2], f: f64) -> [f64; 2] {
    [dst[0] + (src[0] - dst[0]) * f, dst[1] + (src[1] - dst[1]) * f]
}

/// Normal rule (`layerCopyValue_normal`).
pub fn mix_normal(mode: DtMix, dst: Vec3, src: Vec3, f: f64) -> Vec3 {
    let unit = |v: Vec3| if v.len_sq() > 1e-30 { v.normalized() } else { v };
    match mode {
        DtMix::AboveThreshold | DtMix::BelowThreshold => src,
        _ => {
            let tmp = match mode {
                DtMix::Mix | DtMix::Add => unit(dst + src),
                DtMix::Sub => unit(dst - src),
                DtMix::Mul => unit(Vec3::new(dst.x * src.x, dst.y * src.y, dst.z * src.z)),
                _ => src,
            };
            slerp_safe(dst, tmp, f)
        }
    }
}

/// Blender's `interp_v3_v3v3_slerp_safe`.
fn slerp_safe(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    let (la, lb) = (a.len(), b.len());
    if la < 1e-30 || lb < 1e-30 {
        return a * (1.0 - t) + b * t;
    }
    let (a, b) = (a / la, b / lb);
    let c = a.dot(b);
    if c > 1.0 - 1e-7 {
        return (a * (1.0 - t) + b * t).normalized();
    }
    if c < -1.0 + 1e-7 {
        // Opposite: rotate through any perpendicular.
        let p = if a.x.abs() < 0.9 { Vec3::X.cross(a) } else { Vec3::Y.cross(a) }.normalized();
        let th = std::f64::consts::PI * t;
        return a * th.fcos() + p * th.fsin();
    }
    slerp(a, b, t)
}

// ---------------------------------------------------------------------------------------------
// Transfer
// ---------------------------------------------------------------------------------------------

/// Per-element mix factors of a domain from the per-vertex mask (Blender: edges and faces
/// average their vertices, corners take their vertex).
fn domain_factors(dst: &PolyMesh, d: Domain, factor: f64, mask: &Option<Vec<f64>>) -> Vec<f64> {
    let n = at::domain_len(dst, d);
    let Some(m) = mask else { return vec![factor; n] };
    let w = |v: usize| m.get(v).copied().unwrap_or(0.0);
    match d {
        Domain::Point => (0..n).map(|v| factor * w(v)).collect(),
        Domain::Edge => at::mesh_edges(dst).iter().map(|&(a, b)| factor * (w(a) + w(b)) * 0.5).collect(),
        Domain::Face => dst.faces.iter().map(|f| factor * f.verts.iter().map(|&v| w(v)).sum::<f64>() / f.verts.len().max(1) as f64).collect(),
        Domain::Corner => dst.faces.iter().flat_map(|f| f.verts.iter().map(|&v| factor * w(v)).collect::<Vec<_>>()).collect(),
    }
}

/// The weighted source value of a layer (interpolated for blending types, else the strongest
/// source; bools: true when the true sources weigh >= 0.5, as Blender's flags).
fn source_value(l: &Layer, s: &Sources) -> [f64; 4] {
    let c = l.comps();
    let mut out = [0.0; 4];
    if l.ty.blends() {
        for &(i, w) in s {
            let v = l.get(i);
            for j in 0..c {
                out[j] += v[j] as f64 * w;
            }
        }
    } else if l.ty == AttrType::Bool {
        let t: f64 = s.iter().filter(|(i, _)| l.scalar(*i) != 0.0).map(|x| x.1).sum();
        out[0] = if t >= 0.5 { 1.0 } else { 0.0 };
    } else {
        let mut best = (0usize, f64::NEG_INFINITY);
        for &(i, w) in s {
            if w > best.1 {
                best = (i, w);
            }
        }
        for (j, o) in out.iter_mut().enumerate().take(c) {
            *o = l.get(best.0)[j] as f64;
        }
    }
    out
}

struct Maps<'a> {
    src: &'a PolyMesh,
    dst: &'a PolyMesh,
    o: &'a DtOptions,
    max_d: f64,
    cache: HashMap<(u8, bool), Vec<Option<Sources>>>,
}

impl Maps<'_> {
    fn get(&mut self, d: Domain, islands: bool) -> Result<&Vec<Option<Sources>>, String> {
        let key = (d as u8, islands && d == Domain::Corner);
        if !self.cache.contains_key(&key) {
            let (o, max_d) = (self.o, self.max_d);
            let m = match d {
                Domain::Point => map_verts(self.src, self.dst, o.vert, max_d, o.ray_radius)?,
                Domain::Edge => map_edges(self.src, self.dst, o.edge, max_d, o.ray_radius)?,
                Domain::Corner => map_corners(self.src, self.dst, o.corner, max_d, o.ray_radius, key.1)?,
                Domain::Face => map_faces(self.src, self.dst, o.face, max_d, o.ray_radius)?,
            };
            self.cache.insert(key, m);
        }
        Ok(&self.cache[&key])
    }
}

fn is_edge_data(l: &Layer) -> bool {
    l.role == Role::Generic && l.ty == AttrType::Float && matches!(l.name.as_str(), at::CREASE_EDGE | at::CREASE_VERT | at::BEVEL_WEIGHT_EDGE | at::BEVEL_WEIGHT_VERT)
}

/// Blender's Data Transfer from `src` onto `dst`.
pub fn transfer(src: &PolyMesh, dst: &mut PolyMesh, data: &DtData, o: &DtOptions) -> Result<DtReport, String> {
    if src.faces.is_empty() {
        return Err("the source has no faces".into());
    }
    if !(0.0..=1.0).contains(&o.factor) {
        return Err("mix_factor must be in 0..1".into());
    }
    let max_d = o.max_distance.unwrap_or(f64::INFINITY);
    let before = dst.clone();
    let mut maps = Maps { src, dst: &before, o, max_d, cache: HashMap::default() };
    let mut rep = DtReport::default();
    let note_unmapped = |rep: &mut DtReport, d: Domain, m: &Vec<Option<Sources>>| {
        let name = d.name();
        if !rep.unmapped.iter().any(|u| u.0 == name) {
            rep.unmapped.push((name, m.iter().filter(|x| x.is_none()).count(), m.len()));
        }
    };

    // Layers.
    let picked: Vec<Layer> = at::layers(src)
        .iter()
        .filter(|l| match l.role {
            Role::VertexGroup => data.vgroups && l.domain == Domain::Point,
            Role::Members | Role::ShapeKey | Role::Internal | Role::Paint => false,
            Role::Generic => {
                if is_edge_data(l) {
                    data.edge_data
                } else if l.ty == AttrType::Color {
                    data.colors
                } else {
                    data.attrs
                }
            }
        })
        .cloned()
        .collect();
    for l in &picked {
        let map = maps.get(l.domain, false)?.clone();
        note_unmapped(&mut rep, l.domain, &map);
        let fac = domain_factors(&before, l.domain, o.factor, &o.mask);
        if l.role == Role::VertexGroup {
            transfer_vgroup(src, dst, l, &map, o.mix, &fac)?;
        } else {
            let c = l.comps();
            let existed = at::layer(&before, &l.name).is_some();
            let li = at::ensure_layer(dst, &l.name, l.domain, l.ty, l.role)?;
            let cur = dst.attrs.layers[li].data.clone();
            let mut vals = cur.clone();
            for (i, item) in map.iter().enumerate() {
                let Some(s) = item else { continue };
                let sv = source_value(l, s);
                let mut dv = [0.0; 4];
                for j in 0..c {
                    dv[j] = cur[i * c + j] as f64;
                }
                let r: [f64; 4] = match l.ty {
                    // Blender copies creases and bevel weights as plain floats: no mix rule.
                    AttrType::Float if is_edge_data(l) => sv,
                    AttrType::Color => mix_color(o.mix, dv, sv, fac[i]),
                    AttrType::Float | AttrType::Vec3 => {
                        let mut r = [0.0; 4];
                        for j in 0..c {
                            r[j] = mix_float(o.mix, dv[j], sv[j], fac[i]);
                        }
                        r
                    }
                    AttrType::Bool => {
                        let set = dv[0] != 0.0;
                        let ok = fac[i] >= 0.5 && (o.mix == DtMix::Replace || (o.mix == DtMix::AboveThreshold && set) || (o.mix == DtMix::BelowThreshold && !set));
                        if ok { sv } else { dv }
                    }
                    AttrType::Int => {
                        if fac[i] >= 0.5 { sv } else { dv }
                    }
                };
                for j in 0..c {
                    vals[i * c + j] = r[j] as f32;
                }
            }
            let _ = existed;
            dst.attrs.layers[li].data = vals;
        }
        rep.names.push(l.name.clone());
    }

    // Sharp and seam marks (edge flags).
    for (on, kind) in [(data.sharp, EdgeMark::Sharp), (data.seam, EdgeMark::Seam)] {
        if !on {
            continue;
        }
        let smarks = marks::edge_marks(src, kind);
        let se = at::mesh_edges(src);
        let de = at::mesh_edges(&before);
        let map = maps.get(Domain::Edge, false)?.clone();
        note_unmapped(&mut rep, Domain::Edge, &map);
        let fac = domain_factors(&before, Domain::Edge, o.factor, &o.mask);
        let cur = marks::edge_marks(&before, kind);
        let mut set: Vec<(usize, usize)> = Vec::new();
        let mut clear: Vec<(usize, usize)> = Vec::new();
        for (i, item) in map.iter().enumerate() {
            let Some(s) = item else { continue };
            let t: f64 = s.iter().filter(|(k, _)| smarks.contains(&se[*k])).map(|x| x.1).sum();
            let v = t >= 0.5;
            let was = cur.contains(&de[i]);
            let ok = fac[i] >= 0.5 && (o.mix == DtMix::Replace || (o.mix == DtMix::AboveThreshold && was) || (o.mix == DtMix::BelowThreshold && !was));
            if ok && v != was {
                if v { set.push(de[i]) } else { clear.push(de[i]) }
            }
        }
        if !set.is_empty() {
            marks::set_edge_marks(dst, kind, Some(&set), true);
        }
        if !clear.is_empty() {
            marks::set_edge_marks(dst, kind, Some(&clear), false);
        }
        rep.names.push(kind.name().to_string());
    }

    // UVs (the active map, face corners; islands from the source's seams).
    if data.uvs {
        if src.faces.iter().all(|f| f.uvs.len() != f.verts.len()) {
            return Err("the source has no UVs".into());
        }
        let map = maps.get(Domain::Corner, true)?.clone();
        note_unmapped(&mut rep, Domain::Corner, &map);
        let fac = domain_factors(&before, Domain::Corner, o.factor, &o.mask);
        let soff = at::corner_offsets(src);
        let corner_uv = |k: usize| -> Option<[f64; 2]> {
            let f = soff.partition_point(|&s| s <= k) - 1;
            let uv = src.faces[f].uvs.get(k - soff[f])?;
            Some([uv[0] as f64, uv[1] as f64])
        };
        let mut li = 0;
        let mut n = 0;
        for f in dst.faces.iter_mut() {
            let k = f.verts.len();
            let mut uvs: Vec<[f32; 2]> = if f.uvs.len() == k { f.uvs.clone() } else { vec![[0.0, 0.0]; k] };
            let mut any = false;
            for (ci, uv) in uvs.iter_mut().enumerate() {
                if let Some(s) = &map[li + ci] {
                    let mut acc = [0.0; 2];
                    let mut okw = 0.0;
                    for &(sk, w) in s {
                        if let Some(u) = corner_uv(sk) {
                            acc[0] += u[0] * w;
                            acc[1] += u[1] * w;
                            okw += w;
                        }
                    }
                    if okw > 0.0 {
                        let r = mix_uv([uv[0] as f64, uv[1] as f64], acc, fac[li + ci]);
                        *uv = [r[0] as f32, r[1] as f32];
                        any = true;
                    }
                }
            }
            if any || f.uvs.len() == k {
                f.uvs = uvs;
                n += any as usize;
            }
            li += k;
        }
        rep.names.push(format!("uvs on {n}/{} faces", dst.faces.len()));
    }

    // Custom normals: the source's corner normals (custom or shading), mixed into the target's,
    // stored as custom normals; corners of one smooth fan share their average (Blender's normal
    // spaces).
    if data.normals {
        let map = maps.get(Domain::Corner, false)?.clone();
        note_unmapped(&mut rep, Domain::Corner, &map);
        let fac = domain_factors(&before, Domain::Corner, o.factor, &o.mask);
        let sn: Vec<Vec3> = src.compute_corner_normals().into_iter().flatten().collect();
        let dn_nested = before.compute_corner_normals();
        let mut dn: Vec<Vec3> = dn_nested.iter().flatten().copied().collect();
        for (i, item) in map.iter().enumerate() {
            let Some(s) = item else { continue };
            let mut acc = Vec3::ZERO;
            for &(k, w) in s {
                acc += sn[k] * w;
            }
            if acc.len_sq() < 1e-30 {
                continue;
            }
            dn[i] = mix_normal(o.mix, dn[i], acc.normalized(), fac[i]);
        }
        // Smooth fans of the target share one normal.
        if before.smooth_angle_deg.is_some() {
            let sharp = marks::edge_marks(&before, EdgeMark::Sharp);
            let (fan, _) = crate::normals::corner_fans(&before, before.smooth_angle_deg, &sharp);
            let mut sum: HashMap<usize, Vec3> = HashMap::default();
            for (i, &f) in fan.iter().enumerate() {
                *sum.entry(f).or_insert(Vec3::ZERO) = sum.get(&f).copied().unwrap_or(Vec3::ZERO) + dn[i];
            }
            for (i, &f) in fan.iter().enumerate() {
                let s = sum[&f];
                if s.len_sq() > 1e-30 {
                    dn[i] = s.normalized();
                }
            }
        }
        let mut nested = Vec::with_capacity(dst.faces.len());
        let mut k = 0;
        for f in &dst.faces {
            nested.push(dn[k..k + f.verts.len()].to_vec());
            k += f.verts.len();
        }
        marks::set_custom_normals(dst, &nested);
        rep.names.push("custom normals".into());
    }
    Ok(rep)
}

/// Vertex group with Blender's membership rule (`vgroups_datatransfer_interp`): a target vertex
/// joins when any source is a member; non-members of the target count as 0 (and are left alone
/// by `above_threshold`).
fn transfer_vgroup(src: &PolyMesh, dst: &mut PolyMesh, l: &Layer, map: &[Option<Sources>], mix: DtMix, fac: &[f64]) -> Result<(), String> {
    let s_mem: Vec<bool> = match at::layer(src, &at::members_name(&l.name)) {
        Some(m) => (0..src.verts.len()).map(|v| m.scalar(v) != 0.0).collect(),
        None => (0..src.verts.len()).map(|v| l.scalar(v) > 0.0).collect(),
    };
    let had = at::layer(dst, &l.name).is_some();
    let d_w: Vec<f64> = (0..dst.verts.len()).map(|v| at::layer(dst, &l.name).map_or(0.0, |x| x.scalar(v) as f64)).collect();
    let d_mem: Vec<bool> = match (had, at::layer(dst, &at::members_name(&l.name))) {
        (false, _) => vec![false; dst.verts.len()],
        (true, Some(m)) => (0..dst.verts.len()).map(|v| m.scalar(v) != 0.0).collect(),
        (true, None) => d_w.iter().map(|&w| w > 0.0).collect(),
    };
    let mut w = d_w;
    let mut mem = d_mem;
    for (i, item) in map.iter().enumerate() {
        let Some(s) = item else { continue };
        let mut ws = 0.0;
        let mut has = false;
        for &(k, wk) in s {
            if s_mem[k] {
                ws += l.scalar(k) as f64 * wk;
                has = true;
            }
        }
        let wd = if mem[i] {
            w[i]
        } else if mix == DtMix::AboveThreshold {
            continue;
        } else {
            0.0
        };
        let v = mix_float(mix, wd, ws, fac[i]).clamp(0.0, 1.0);
        if !has {
            if mem[i] {
                w[i] = v;
            }
        } else {
            w[i] = v;
            mem[i] = true;
        }
    }
    let pairs: Vec<(usize, f64)> = (0..dst.verts.len()).filter(|&v| mem[v]).map(|v| (v, w[v])).collect();
    at::remove(dst, &l.name);
    crate::vgroups::ensure(dst, &l.name)?;
    crate::vgroups::ensure_members(dst, &l.name)?;
    crate::vgroups::assign(dst, &l.name, &pairs, crate::vgroups::AssignMode::Replace)?;
    Ok(())
}
