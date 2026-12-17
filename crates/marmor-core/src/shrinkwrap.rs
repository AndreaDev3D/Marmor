//! Shrinkwrap & conform: fit a detail mesh (a "floater": boss, badge, bezel, button) onto
//! another part's surface, curved or not.
//!
//! - [`shrinkwrap`] moves each vertex of the detail onto the target surface, in one of three modes:
//!   - [`WrapMode::Project`]: along a fixed direction (or each vertex's own normal) to the first hit;
//!   - [`WrapMode::Nearest`]: to the closest point on the target;
//!   - [`WrapMode::Drape`]: every vertex moves along the direction by the distance its footprint
//!     (its projection onto the detail's lowest plane) has to travel, so the detail bends onto the
//!     surface and keeps its thickness along that direction (labels, badges, plates).
//!
//!   With `falloff > 0` (project/nearest), the wrap fades with height above the detail's bottom
//!   along `dir` (its contact plane once it touches the target): bottom vertices snap fully, the
//!   weight eases to zero at `falloff`, and vertices higher than that ride along rigidly with a
//!   [`conform`]. The base of a boss then hugs the surface while its top stays flat.
//! - [`conform`] translates the whole mesh rigidly along a direction until it touches the target
//!   (exact polyhedral first contact: vertex-face both ways plus edge-edge), generalising `on(base)`.
//!
//! Faces keep their corners when bent out of plane (as in Blender); only a face folded over or
//! self-crossing is split into triangles of its pre-move layout. `subdivs` refines the detail first by linear
//! (shape-preserving) subdivision, so a flat base gains interior vertices that can follow a curve.
//! Only vertices land on the target: the faces between them are chords, so on a faceted target a
//! wrapped base can dip slightly below its surface (a small `offset` clears it).

use crate::fmath::Fmath;
use crate::bvh::{RayHit, TriBvh};
pub use crate::shrinkwrap_blender::{Cull, SnapMode};
use crate::shrinkwrap_blender::{shrinkwrap_blender, BlenderWrap, WrapMethod};
use crate::math::Vec3;
use crate::mesh::{edge_key, Face, PolyMesh};
use smallvec::SmallVec;
use std::collections::{HashMap, HashSet};

/// Face budget for `subdivs` refinement; levels that would exceed it are skipped and reported.
pub const MAX_WRAP_FACES: usize = 200_000;
/// Most subdivision levels `shrinkwrap` accepts.
pub const MAX_WRAP_SUBDIVS: usize = 6;

/// How [`shrinkwrap`] finds each vertex's place on the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrapMode {
    /// Move along the wrap direction (or the vertex normal) to the first surface hit.
    Project,
    /// Snap to the closest point on the target.
    Nearest,
    /// Move every vertex by its footprint's projection distance, keeping thickness along `dir`.
    Drape,
    /// Blender's Nearest Vertex: snap to the closest target vertex.
    NearestVertex,
    /// Blender's Target Normal Project: the surface point whose smooth normal points at the vertex.
    TargetProject,
}

impl WrapMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "project" | "projection" | "ray" => Ok(Self::Project),
            "nearest" | "nearest_surface" | "closest" => Ok(Self::Nearest),
            "drape" => Ok(Self::Drape),
            "nearest_vertex" | "vertex" => Ok(Self::NearestVertex),
            "target_project" | "target_normal_project" => Ok(Self::TargetProject),
            other => Err(format!("unknown shrinkwrap mode '{other}' (use nearest, project, nearest_vertex, target_project, drape)")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Nearest => "nearest",
            Self::Drape => "drape",
            Self::NearestVertex => "nearest_vertex",
            Self::TargetProject => "target_project",
        }
    }
}

/// Projection direction for [`WrapMode::Project`] (and the rigid ride of `falloff` / drape).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WrapDir {
    /// A fixed world direction (need not be unit length).
    Axis(Vec3),
    /// Each vertex's own area-weighted normal (project mode only).
    Normal,
}

/// Options for [`shrinkwrap`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShrinkwrapOptions {
    pub mode: WrapMode,
    pub dir: WrapDir,
    /// Stand-off from the surface: along the target normal (project/nearest) or against `dir` (drape).
    pub offset: f64,
    /// Linear subdivision levels applied to the detail before wrapping (0..=6).
    pub subdivs: usize,
    /// Height above the detail's bottom, along `dir`, over which the wrap fades out (bottom snaps
    /// fully, `falloff` and above ride rigidly). 0 snaps every vertex.
    pub falloff: f64,
    /// Blender's Snap Mode (without `falloff` and drape).
    pub snap: SnapMode,
    /// Project: cast along `dir` (Blender's Positive) and against it (Negative).
    pub positive: bool,
    pub negative: bool,
    /// Project: Cull Faces and Invert Cull (for the negative direction).
    pub cull: Cull,
    pub invert_cull: bool,
    /// Project: hits farther than this are ignored (0: no limit).
    pub limit: f64,
    /// Project along normals: Blender's Subdivision Levels (cast from limit-surface positions).
    pub levels: usize,
}

impl Default for ShrinkwrapOptions {
    fn default() -> Self {
        Self {
            mode: WrapMode::Project,
            dir: WrapDir::Axis(Vec3::new(0.0, 0.0, -1.0)),
            offset: 0.0,
            subdivs: 0,
            falloff: 0.0,
            snap: SnapMode::OnSurface,
            positive: true,
            negative: false,
            cull: Cull::Off,
            invert_cull: false,
            limit: 0.0,
            levels: 0,
        }
    }
}

/// What [`shrinkwrap`] did, for notes and warnings.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShrinkwrapStats {
    /// Vertices considered (after subdivision).
    pub verts: usize,
    /// Vertices placed on the surface with full weight.
    pub snapped: usize,
    /// Vertices with partial weight (falloff band).
    pub blended: usize,
    /// Vertices that found no target surface (left in place, or rode rigidly with falloff).
    pub missed: usize,
    /// Subdivision levels actually applied.
    pub subdivs: usize,
    /// Rigid travel along `dir` used for unsnapped vertices (0 without falloff).
    pub rigid_travel: f64,
    /// Faces split into triangles because they folded over or crossed themselves.
    pub triangulated: usize,
}

impl ShrinkwrapStats {
    /// One-line summary such as `shrinkwrap: verts=130 snapped=66 blended=0 missed=0`.
    pub fn summary(&self, mode: WrapMode) -> String {
        let mut s = format!(
            "shrinkwrap({}): verts={} snapped={} blended={} missed={}",
            mode.as_str(),
            self.verts,
            self.snapped,
            self.blended,
            self.missed
        );
        if self.subdivs > 0 {
            s.push_str(&format!(" subdivs={}", self.subdivs));
        }
        if self.rigid_travel != 0.0 {
            s.push_str(&format!(" ride={:.4}", self.rigid_travel));
        }
        s
    }
}

fn unit_dir(v: Vec3, what: &str) -> Result<Vec3, String> {
    let l = v.len();
    if !v.is_finite() || !l.is_finite() || l < 1e-12 {
        return Err(format!("{what} must be a finite non-zero (x,y,z) vector"));
    }
    Ok(v / l)
}

fn used_vert_mask(mesh: &PolyMesh) -> Vec<bool> {
    let mut used = vec![false; mesh.verts.len()];
    for f in &mesh.faces {
        for &v in &f.verts {
            if v < used.len() {
                used[v] = true;
            }
        }
    }
    used
}

/// Every edge is shared by exactly two faces (a closed shell, so volume is meaningful).
fn is_closed(mesh: &PolyMesh) -> bool {
    let mut count: HashMap<(usize, usize), u32> = HashMap::with_capacity(mesh.faces.len() * 2);
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 0..n {
            *count.entry(edge_key(f.verts[k], f.verts[(k + 1) % n])).or_insert(0) += 1;
        }
    }
    !count.is_empty() && count.values().all(|&c| c == 2)
}

pub(crate) fn union_diag(a: &PolyMesh, b: &PolyMesh) -> f64 {
    let mut bb = a.aabb();
    let bt = b.aabb();
    if bt.is_valid() {
        bb.include(bt.min);
        bb.include(bt.max);
    }
    if bb.is_valid() {
        bb.size().len().fmax(1e-9)
    } else {
        1.0
    }
}

/// Area-weighted vertex normals (zero for unused vertices).
fn vertex_normals(mesh: &PolyMesh) -> Vec<Vec3> {
    let mut acc = vec![Vec3::ZERO; mesh.verts.len()];
    for fi in 0..mesh.faces.len() {
        for [a, b, c] in mesh.triangulate_face(fi) {
            let n = (mesh.verts[b] - mesh.verts[a]).cross(mesh.verts[c] - mesh.verts[a]);
            if n.is_finite() {
                acc[a] += n;
                acc[b] += n;
                acc[c] += n;
            }
        }
    }
    acc.into_iter().map(Vec3::normalized).collect()
}

/// First hit along the full line through `p` (from far on the `-d` side), as signed travel along `d`.
fn line_first_hit(bvh: &TriBvh, p: Vec3, d: Vec3, reach: f64) -> Option<(f64, RayHit)> {
    bvh.raycast_min_t(p - d * reach, d, 1e-12, None).map(|h| (h.t - reach, h))
}

/// Signed travel along `d` from `p` to the surface the detail should land on, plus the hit.
/// Forward hits on a front face win; a back-face hit (or none) means `p` is inside or past the
/// target, so the nearest surface behind `p` is used instead.
fn project_hit(bvh: &TriBvh, p: Vec3, d: Vec3, eps: f64) -> Option<(f64, Vec3, Vec3)> {
    if let Some(cp) = bvh.closest_point(p) {
        if cp.dist <= eps {
            return Some((0.0, cp.point, cp.normal));
        }
    }
    let fwd = bvh.raycast_min_t(p, d, eps * 0.5, None);
    let back = || bvh.raycast_min_t(p, -d, eps * 0.5, None);
    match fwd {
        Some(h) if h.normal.dot(d) <= 0.0 => Some((h.t, h.point, h.normal)),
        Some(h) => match back() {
            Some(b) => Some((-b.t, b.point, b.normal)),
            None => Some((h.t, h.point, h.normal)),
        },
        None => back().map(|b| (-b.t, b.point, b.normal)),
    }
}

/// Signed distance from `p` to the target (negative inside) with the closest point and its normal.
fn nearest_hit(bvh: &TriBvh, p: Vec3, eps: f64) -> Option<(f64, Vec3, Vec3)> {
    let cp = bvh.closest_point(p)?;
    if cp.dist <= eps {
        return Some((0.0, cp.point, cp.normal));
    }
    let sign = if (p - cp.point).dot(cp.normal) < 0.0 { -1.0 } else { 1.0 };
    Some((sign * cp.dist, cp.point, cp.normal))
}

fn unique_edges(mesh: &PolyMesh) -> Vec<(usize, usize)> {
    let mut seen: HashSet<(usize, usize)> = HashSet::with_capacity(mesh.faces.len() * 2);
    let mut out = Vec::with_capacity(mesh.faces.len() * 2);
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 0..n {
            let e = edge_key(f.verts[k], f.verts[(k + 1) % n]);
            if e.0 != e.1 && e.1 < mesh.verts.len() && seen.insert(e) {
                out.push(e);
            }
        }
    }
    out
}

/// Exact first-contact travel along `d` for rigidly translating `mesh` into `target`:
/// the smallest `t` such that `mesh` moved by `t * d` touches `target`. Negative when the parts
/// already overlap (`mesh` backs out against `d`). `None` when they never meet moving along `d`
/// (no overlap of their shadows, or `target` lies entirely behind `mesh`).
pub fn contact_travel(mesh: &PolyMesh, target: &PolyMesh, d: Vec3) -> Option<f64> {
    let d = unit_dir(d, "contact direction").ok()?;
    let ctx = ContactCtx::new(mesh, target)?;
    let first = ctx.line_contact(d)?;
    // Travel at which the part has passed the target completely (last contact of the same sweep).
    let last = -ctx.line_contact(-d)?;
    (last > 1e-12 * ctx.diag).then_some(first)
}

type Seg2 = ((f64, f64), (f64, f64), [f64; 4]);

/// Shared state for exact polyhedral contact sweeps between a detail and a target.
struct ContactCtx<'a> {
    mesh: &'a PolyMesh,
    target: &'a PolyMesh,
    bvh_m: TriBvh,
    bvh_t: TriBvh,
    used_m: Vec<bool>,
    used_t: Vec<bool>,
    edges_m: Vec<(usize, usize)>,
    edges_t: Vec<(usize, usize)>,
    diag: f64,
}

impl<'a> ContactCtx<'a> {
    fn new(mesh: &'a PolyMesh, target: &'a PolyMesh) -> Option<Self> {
        let bvh_m = TriBvh::build(mesh);
        let bvh_t = TriBvh::build(target);
        if bvh_m.is_empty() || bvh_t.is_empty() {
            return None;
        }
        Some(Self {
            mesh,
            target,
            bvh_m,
            bvh_t,
            used_m: used_vert_mask(mesh),
            used_t: used_vert_mask(target),
            edges_m: unique_edges(mesh),
            edges_t: unique_edges(target),
            diag: union_diag(mesh, target),
        })
    }

    /// First contact of the sweep along the whole line, coming in from far on the `-d` side.
    fn line_contact(&self, d: Vec3) -> Option<f64> {
        let reach = 4.0 * self.diag + 1.0;
        let mut best = f64::INFINITY;
        // Detail vertices onto target faces.
        for (i, &p) in self.mesh.verts.iter().enumerate() {
            if self.used_m[i] {
                if let Some((t, _)) = line_first_hit(&self.bvh_t, p, d, reach) {
                    best = best.fmin(t);
                }
            }
        }
        // Target vertices onto detail faces, cast from the +d side towards -d: the hit is at
        // q + a*d with a = reach - t, which the detail reaches after travelling -a = t - reach.
        for (i, &q) in self.target.verts.iter().enumerate() {
            if self.used_t[i] {
                if let Some((t, _)) = line_first_hit(&self.bvh_m, q, -d, reach) {
                    best = best.fmin(t);
                }
            }
        }
        self.edge_edge(d, &mut best);
        best.is_finite().then_some(best)
    }

    /// Edge-edge contacts: crossings of the two edge sets projected onto the plane normal to `d`,
    /// bucketed in a 2D grid over the detail's footprint.
    fn edge_edge(&self, d: Vec3, best: &mut f64) {
        let u = if d.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let u = (u - d * u.dot(d)).normalized();
        let v = d.cross(u);
        let seg2 = |verts: &[Vec3], e: (usize, usize)| -> Seg2 {
            let a = (verts[e.0].dot(u), verts[e.0].dot(v));
            let b = (verts[e.1].dot(u), verts[e.1].dot(v));
            (a, b, [a.0.fmin(b.0), a.1.fmin(b.1), a.0.fmax(b.0), a.1.fmax(b.1)])
        };
        let segs_m: Vec<Seg2> = self.edges_m.iter().map(|&e| seg2(&self.mesh.verts, e)).collect();
        let tol = 1e-12 * self.diag;
        let mut fbb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for (_, _, bb) in &segs_m {
            fbb = [fbb[0].fmin(bb[0]), fbb[1].fmin(bb[1]), fbb[2].fmax(bb[2]), fbb[3].fmax(bb[3])];
        }
        if segs_m.is_empty() || !fbb.iter().all(|x| x.is_finite()) {
            return;
        }
        let overlaps = |a: &[f64; 4], b: &[f64; 4]| {
            a[0] <= b[2] + tol && b[0] <= a[2] + tol && a[1] <= b[3] + tol && b[1] <= a[3] + tol
        };
        // Grid over the footprint, about one detail edge per cell.
        let side = ((segs_m.len() as f64).sqrt().ceil() as usize).clamp(1, 256);
        let cw = ((fbb[2] - fbb[0]) / side as f64).fmax(1e-300);
        let ch = ((fbb[3] - fbb[1]) / side as f64).fmax(1e-300);
        let cells = |bb: &[f64; 4]| {
            let c = |x: f64, lo: f64, w: f64| (((x - lo) / w).floor().fmax(0.0) as usize).min(side - 1);
            (c(bb[0] - tol, fbb[0], cw), c(bb[1] - tol, fbb[1], ch), c(bb[2] + tol, fbb[0], cw), c(bb[3] + tol, fbb[1], ch))
        };
        let mut grid: Vec<Vec<u32>> = vec![Vec::new(); side * side];
        for (k, (_, _, bb)) in segs_m.iter().enumerate() {
            let (x0, y0, x1, y1) = cells(bb);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    grid[y * side + x].push(k as u32);
                }
            }
        }
        let mut stamp = vec![usize::MAX; segs_m.len()];
        for (ti, &et) in self.edges_t.iter().enumerate() {
            let (c0, c1, bbt) = seg2(&self.target.verts, et);
            if !overlaps(&bbt, &fbb) {
                continue;
            }
            let s = (c1.0 - c0.0, c1.1 - c0.1);
            let (x0, y0, x1, y1) = cells(&bbt);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    for &k in &grid[y * side + x] {
                        let k = k as usize;
                        if stamp[k] == ti {
                            continue;
                        }
                        stamp[k] = ti;
                        let (a0, a1, bbm) = &segs_m[k];
                        if !overlaps(&bbt, bbm) {
                            continue;
                        }
                        let r = (a1.0 - a0.0, a1.1 - a0.1);
                        let denom = r.0 * s.1 - r.1 * s.0;
                        let scale = (r.0.fhypot(r.1) * s.0.fhypot(s.1)).fmax(1e-300);
                        if denom.abs() <= 1e-12 * scale {
                            continue; // parallel in projection: vertex-face contacts cover it
                        }
                        let w = (c0.0 - a0.0, c0.1 - a0.1);
                        let a = (w.0 * s.1 - w.1 * s.0) / denom;
                        let b = (w.0 * r.1 - w.1 * r.0) / denom;
                        if !(0.0..=1.0).contains(&a) || !(0.0..=1.0).contains(&b) {
                            continue;
                        }
                        let em = self.edges_m[k];
                        let pm = self.mesh.verts[em.0].lerp(self.mesh.verts[em.1], a);
                        let pt = self.target.verts[et.0].lerp(self.target.verts[et.1], b);
                        let t = (pt - pm).dot(d);
                        if t.is_finite() {
                            *best = best.fmin(t);
                        }
                    }
                }
            }
        }
    }
}

/// Translate `mesh` rigidly along `dir` until it touches `target`, stopping `gap` short of contact.
/// Returns the signed travel applied along the unit direction.
pub fn conform(mesh: &mut PolyMesh, target: &PolyMesh, dir: Vec3, gap: f64) -> Result<f64, String> {
    let d = unit_dir(dir, "conform dir")?;
    if !gap.is_finite() {
        return Err(format!("conform gap must be finite (got {gap})"));
    }
    if TriBvh::build(target).is_empty() {
        return Err("conform target has no faces".into());
    }
    let t = contact_travel(mesh, target, d)
        .ok_or_else(|| format!("part never touches the target along dir=({:.3},{:.3},{:.3})", d.x, d.y, d.z))?;
    let travel = t - gap;
    mesh.translate(d * travel);
    Ok(travel)
}

fn polygon_is_convex_planar(mesh: &PolyMesh, fi: usize, tol: f64) -> bool {
    let fv = &mesh.faces[fi].verts;
    let n = fv.len();
    let nrm = mesh.face_normal(fi);
    if nrm.len_sq() < 0.5 {
        return false;
    }
    let v0 = mesh.verts[fv[0]];
    for k in 0..n {
        let a = mesh.verts[fv[k]];
        let b = mesh.verts[fv[(k + 1) % n]];
        let c = mesh.verts[fv[(k + 2) % n]];
        if (a - v0).dot(nrm).abs() > tol || (b - a).cross(c - b).dot(nrm) < 0.0 {
            return false;
        }
    }
    true
}

/// Shape-preserving linear subdivision: every edge is split at its midpoint; triangles split 1→4,
/// convex planar polygons split into quads around their centroid, other polygons are triangulated
/// first. Watertight in, watertight out. Returns the mesh and the levels applied (stops before
/// exceeding `max_faces`).
pub fn subdivide_linear(mesh: &PolyMesh, levels: usize, max_faces: usize, op_id: u32) -> (PolyMesh, usize) {
    subdivide_linear_ex(mesh, levels, max_faces, op_id, false)
}

/// [`subdivide_linear`]; with `keep_ngons` a face of 5 or more corners is not split but takes the
/// new vertices on its edges (Blender's Subdivide: a 32-gon cap becomes a 64-gon).
pub fn subdivide_linear_ex(mesh: &PolyMesh, levels: usize, max_faces: usize, op_id: u32, keep_ngons: bool) -> (PolyMesh, usize) {
    let mut cur = mesh.clone();
    let mut applied = 0;
    for _ in 0..levels {
        let est: usize = cur.faces.iter().map(|f| match f.verts.len() {
            3 => 4,
            n if keep_ngons && n > 4 => 1,
            n => n,
        }).sum();
        if est > max_faces {
            break;
        }
        let bb = cur.aabb();
        let tol = if bb.is_valid() { 1e-9 * bb.size().len().fmax(1e-9) } else { 1e-12 };
        let mut next = PolyMesh::new();
        next.verts = cur.verts.clone();
        next.materials = cur.materials.clone();
        next.smooth_angle_deg = cur.smooth_angle_deg;
        next.weighted_normals = cur.weighted_normals;
        let mut mids: HashMap<(usize, usize), usize> = HashMap::with_capacity(cur.faces.len() * 2);
        let mut mid = |a: usize, b: usize, verts: &mut Vec<Vec3>| -> usize {
            *mids.entry(edge_key(a, b)).or_insert_with(|| {
                verts.push((verts[a] + verts[b]) * 0.5);
                verts.len() - 1
            })
        };
        for (fi, f) in cur.faces.iter().enumerate() {
            let n = f.verts.len();
            let push = |vs: &[usize], next: &mut PolyMesh| {
                let nf = next.add_face_with_tags(SmallVec::from_slice(vs), op_id, None, &f.tags);
                next.faces[nf].mat_id = f.mat_id;
            };
            if n < 3 {
                continue;
            }
            if keep_ngons && n > 4 {
                let mut vs: SmallVec<[usize; 4]> = SmallVec::with_capacity(2 * n);
                for k in 0..n {
                    vs.push(f.verts[k]);
                    vs.push(mid(f.verts[k], f.verts[(k + 1) % n], &mut next.verts));
                }
                push(&vs, &mut next);
                continue;
            }
            if n > 3 && polygon_is_convex_planar(&cur, fi, tol) {
                let c = f.verts.iter().fold(Vec3::ZERO, |acc, &v| acc + cur.verts[v]) / n as f64;
                next.verts.push(c);
                let ci = next.verts.len() - 1;
                let m: Vec<usize> = (0..n).map(|k| mid(f.verts[k], f.verts[(k + 1) % n], &mut next.verts)).collect();
                for k in 0..n {
                    let prev = m[(k + n - 1) % n];
                    push(&[ci, prev, f.verts[k], m[k]], &mut next);
                }
                continue;
            }
            let tris: SmallVec<[[usize; 3]; 2]> =
                if n == 3 { SmallVec::from_slice(&[[f.verts[0], f.verts[1], f.verts[2]]]) } else { cur.triangulate_face(fi) };
            for [a, b, c] in tris {
                let ab = mid(a, b, &mut next.verts);
                let bc = mid(b, c, &mut next.verts);
                let ca = mid(c, a, &mut next.verts);
                for t in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
                    push(&t, &mut next);
                }
            }
        }
        cur = next;
        applied += 1;
    }
    (cur, applied)
}

/// Height of each used vertex above the mesh's lowest point along `d` (the point furthest along `d`).
fn heights_along(mesh: &PolyMesh, used: &[bool], d: Vec3) -> Vec<f64> {
    let lowest = mesh
        .verts
        .iter()
        .zip(used)
        .filter(|(_, u)| **u)
        .map(|(p, _)| p.dot(d))
        .fold(f64::NEG_INFINITY, f64::fmax);
    mesh.verts.iter().map(|p| lowest - p.dot(d)).collect()
}

/// Snap weight for a vertex `height` above the part's bottom: 1 at the bottom, easing to 0 at
/// `falloff`. Strictly decreasing in between, so a vertical column never folds onto itself.
fn smooth_weight(height: f64, falloff: f64) -> f64 {
    if falloff <= 0.0 || height <= 0.0 {
        1.0
    } else if height >= falloff {
        0.0
    } else {
        let x = height / falloff;
        1.0 - x * x * (3.0 - 2.0 * x)
    }
}

/// Replace polygons that are no longer planar after moving vertices by triangles taken from
/// their pre-move layout (`before`), keeping tags, material, lineage and corner UVs.
pub(crate) fn triangulate_warped(before: &PolyMesh, after: &mut PolyMesh, tol: f64) -> usize {
    let mut changed = 0;
    let mut faces: Vec<Face> = Vec::with_capacity(after.faces.len());
    for fi in 0..after.faces.len() {
        let f = &after.faces[fi];
        if f.verts.len() <= 3 {
            faces.push(f.clone());
            continue;
        }
        let nrm = after.face_normal(fi);
        let v0 = after.verts[f.verts[0]];
        let planar = nrm.len_sq() > 0.5 && f.verts.iter().all(|&v| (after.verts[v] - v0).dot(nrm).abs() <= tol);
        if planar {
            faces.push(f.clone());
            continue;
        }
        changed += 1;
        for tri in before.triangulate_face(fi) {
            let mut nf = f.clone();
            nf.verts = SmallVec::from_slice(&tri);
            nf.uvs = if f.uvs.len() == f.verts.len() {
                tri.iter()
                    .filter_map(|v| f.verts.iter().position(|x| x == v).map(|k| f.uvs[k]))
                    .collect()
            } else {
                Vec::new()
            };
            if nf.uvs.len() != 3 {
                nf.uvs.clear();
            }
            faces.push(nf);
        }
    }
    after.faces = faces;
    changed
}

/// Conform `mesh` onto `target`'s surface (see the module docs for the modes and `falloff`).
pub fn shrinkwrap(
    mesh: &PolyMesh,
    target: &PolyMesh,
    opts: &ShrinkwrapOptions,
    op_id: u32,
) -> Result<(PolyMesh, ShrinkwrapStats), String> {
    shrinkwrap_aux(mesh, target, None, opts, op_id)
}

/// [`shrinkwrap`] with Blender's Auxiliary Target for projections. Without `falloff` and drape,
/// every mode is Blender's Shrinkwrap modifier ([`crate::shrinkwrap_blender`]).
pub fn shrinkwrap_aux(
    mesh: &PolyMesh,
    target: &PolyMesh,
    aux: Option<&PolyMesh>,
    opts: &ShrinkwrapOptions,
    op_id: u32,
) -> Result<(PolyMesh, ShrinkwrapStats), String> {
    if !opts.offset.is_finite() {
        return Err(format!("offset must be finite (got {})", opts.offset));
    }
    if !opts.falloff.is_finite() || opts.falloff < 0.0 {
        return Err(format!("falloff must be a finite distance >= 0 (got {})", opts.falloff));
    }
    if opts.subdivs > MAX_WRAP_SUBDIVS {
        return Err(format!("subdivs must be 0..={MAX_WRAP_SUBDIVS} (got {})", opts.subdivs));
    }
    let axis = match opts.dir {
        WrapDir::Axis(v) => Some(unit_dir(v, "dir")?),
        WrapDir::Normal => None,
    };
    let blender = opts.mode != WrapMode::Drape && opts.falloff == 0.0;
    if !blender
        && (opts.snap != SnapMode::OnSurface || !opts.positive || opts.negative || opts.cull != Cull::Off || opts.invert_cull || opts.limit != 0.0 || opts.levels != 0 || aux.is_some())
    {
        return Err("snap=, positive=, negative=, cull=, invert_cull=, limit=, levels= and aux= apply without falloff= and drape".into());
    }
    if matches!(opts.mode, WrapMode::NearestVertex | WrapMode::TargetProject) && opts.falloff > 0.0 {
        return Err("falloff= applies to mode=\"project\" or \"nearest\"".into());
    }
    if axis.is_none() && !blender {
        return Err("dir=\"normal\" only applies to mode=\"project\" without falloff; give dir=(x,y,z)".into());
    }
    if opts.mode == WrapMode::Drape && opts.falloff > 0.0 {
        return Err("falloff= applies to mode=\"project\" or \"nearest\", not \"drape\"".into());
    }
    let bvh = TriBvh::build(target);
    if bvh.is_empty() {
        return Err("target has no faces".into());
    }
    if mesh.faces.is_empty() {
        return Err("part has no faces".into());
    }

    let (mut out, applied) = if opts.subdivs > 0 {
        subdivide_linear(mesh, opts.subdivs, MAX_WRAP_FACES, op_id)
    } else {
        (mesh.clone(), 0)
    };
    let before = out.clone();
    let diag = union_diag(&out, target);
    let eps = 1e-9 * diag;
    let used = used_vert_mask(&out);
    let normals = if axis.is_none() { vertex_normals(&out) } else { Vec::new() };
    let mut stats = ShrinkwrapStats { verts: used.iter().filter(|u| **u).count(), subdivs: applied, ..Default::default() };
    if blender {
        let bl = BlenderWrap {
            method: match opts.mode {
                WrapMode::Project => WrapMethod::Project,
                WrapMode::NearestVertex => WrapMethod::NearestVertex,
                WrapMode::TargetProject => WrapMethod::TargetProject,
                WrapMode::Nearest | WrapMode::Drape => WrapMethod::NearestSurface,
            },
            snap: opts.snap,
            offset: opts.offset,
            axis,
            positive: opts.positive,
            negative: opts.negative,
            cull: opts.cull,
            invert_cull: opts.invert_cull,
            limit: opts.limit,
            levels: opts.levels,
            aux,
        };
        let (pos, hits) = shrinkwrap_blender(&out, target, &bl, op_id)?;
        if hits == 0 {
            return Err("no vertex reaches the target (check dir=, positive= / negative= and the part's placement)".into());
        }
        out.verts = pos;
        stats.snapped = hits;
        stats.missed = stats.verts.saturating_sub(hits);
        return finish_checks(mesh, before, out, stats, diag);
    }

    // Per-vertex (signed distance, landing point) or None for a miss.
    let mut hits: Vec<Option<(f64, Vec3)>> = vec![None; out.verts.len()];
    for (i, &p) in out.verts.iter().enumerate() {
        if !used[i] {
            continue;
        }
        let h = match opts.mode {
            WrapMode::Nearest | WrapMode::NearestVertex | WrapMode::TargetProject => nearest_hit(&bvh, p, eps),
            WrapMode::Project | WrapMode::Drape => {
                let d = match axis {
                    Some(d) => d,
                    None if normals[i].len_sq() > 0.5 => normals[i],
                    None => Vec3::new(0.0, 0.0, -1.0),
                };
                project_hit(&bvh, p, d, eps)
            }
        };
        hits[i] = h.map(|(s, pt, n)| {
            let land = if opts.mode == WrapMode::Drape { pt } else { pt + n * opts.offset };
            (s, land)
        });
    }
    if hits.iter().all(Option::is_none) {
        return Err("no vertex reaches the target (check dir= and the part's placement)".into());
    }

    match opts.mode {
        WrapMode::Drape => {
            let d = axis.ok_or("drape needs dir=(x,y,z)")?;
            let height = heights_along(&out, &used, d);
            for i in 0..out.verts.len() {
                if !used[i] {
                    continue;
                }
                match hits[i] {
                    Some((s, _)) => {
                        let travel = s - height[i] - opts.offset;
                        out.verts[i] += d * travel;
                        stats.snapped += 1;
                    }
                    None => stats.missed += 1,
                }
            }
        }
        WrapMode::Project | WrapMode::Nearest | WrapMode::NearestVertex | WrapMode::TargetProject => {
            let ride = if opts.falloff > 0.0 {
                let d = axis.ok_or("falloff needs dir=(x,y,z)")?;
                let t = contact_travel(mesh, target, d)
                    .ok_or("part never touches the target along dir, so falloff has nothing to ride")?;
                stats.rigid_travel = t - opts.offset;
                Some((d * (t - opts.offset), t))
            } else {
                None
            };
            // Falloff is measured from the part's bottom along `dir` (its contact plane once it
            // touches), so a flat base snaps whole however much the surface curves away under it.
            let height = match ride {
                Some(_) => heights_along(&out, &used, axis.ok_or("falloff needs dir=(x,y,z)")?),
                None => Vec::new(),
            };
            for i in 0..out.verts.len() {
                if !used[i] {
                    continue;
                }
                let p = out.verts[i];
                match (hits[i], ride) {
                    (Some((_, land)), None) => {
                        out.verts[i] = land;
                        stats.snapped += 1;
                    }
                    (Some((_, land)), Some((r, _))) => {
                        let w = smooth_weight(height[i], opts.falloff);
                        out.verts[i] = (land - p) * w + r * (1.0 - w) + p;
                        if w >= 1.0 {
                            stats.snapped += 1;
                        } else if w > 0.0 {
                            stats.blended += 1;
                        }
                    }
                    (None, Some((r, _))) => {
                        out.verts[i] = p + r;
                        stats.missed += 1;
                    }
                    (None, None) => stats.missed += 1,
                }
            }
        }
    }

    finish_checks(mesh, before, out, stats, diag)
}

/// Split folded faces, then refuse a collapsed or inverted solid or an invalid move.
fn finish_checks(mesh: &PolyMesh, before: PolyMesh, mut out: PolyMesh, mut stats: ShrinkwrapStats, diag: f64) -> Result<(PolyMesh, ShrinkwrapStats), String> {
    stats.triangulated = crate::validity::split_invalid_polygons(&before, &mut out);

    let v0 = mesh.signed_volume();
    let v1 = out.signed_volume();
    if is_closed(mesh) && v0.abs() > 1e-12 * diag.powi(3) {
        if v1.abs() <= 1e-3 * v0.abs() {
            return Err(
                "the part collapsed flat onto the target (volume ~0): pass falloff= so its far side rides along, \
                 or mode=\"drape\" to keep its thickness"
                    .into(),
            );
        }
        if v1.signum() != v0.signum() {
            return Err("the part turned inside out (its far side crossed its base): lower falloff or use mode=\"drape\"".into());
        }
    }
    crate::validity::check_moved(&before, &out, "shrinkwrap", "add an offset=, a falloff= or use mode=\"drape\"")?;
    Ok((out, stats))
}
