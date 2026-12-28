//! Normals tools (parity backlog E9): per-edge sharp marks honoured by smooth shading, and
//! custom split normals (point to target, average, from faces, merge, split, Weighted Normal,
//! Normal Edit). Custom normals are stored per face corner in [`crate::marks`] and are what
//! [`PolyMesh::compute_corner_normals`] returns, so `.glb`, `.obj` and the renderer use them.
//!
//! None of these tools moves a vertex: the geometry is unchanged.

use crate::fmath::Fmath;
use crate::marks::{self, EdgeMark, UnionFind};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::hash::{HashMap, HashSet};

/// Edges within this many degrees of a smoothing angle count as not sharper than it. Shapes with
/// faces meeting at exactly the angle (a 12-sided prism at 30 degrees, a three-segment bevel of a
/// right angle) otherwise split at random by rounding: Blender's Smooth by Angle leaves 4 of a
/// 12-sided cylinder's 12 side edges sharp. Exactly the angle is smooth in Blender's rule too.
pub const ANGLE_TIE_DEG: f64 = 1e-3;

/// Cosine below which two unit face normals meet at more than `angle_deg` (with [`ANGLE_TIE_DEG`]).
pub(crate) fn sharp_cos(angle_deg: f64) -> f64 {
    (angle_deg.clamp(0.0, 180.0) + ANGLE_TIE_DEG).fmin(180.0).to_radians().fcos()
}

/// A mesh has one smoothing angle, but the two sides of a boolean may each have their own (flat
/// beside smooth). As in Blender every face keeps the shading of the piece it came from: all
/// pieces take the widest angle, and the creases only the crisper piece shows become sharp edges.
/// `a` gets them as marks, which follow it through the op; the creases of the tools come back as
/// segments (at each placement), with the sharp edges a tool was given by hand, for
/// [`marks::mark_sharp_segments`] on the result. Empty when the pieces already agree.
pub fn settle_shading(a: &mut PolyMesh, tools: &mut [(&mut PolyMesh, Vec<Vec3>)]) -> Vec<(Vec3, Vec3)> {
    // Flat is an angle below every crease.
    let own = |m: &PolyMesh| m.smooth_angle_deg.unwrap_or(-1.0);
    let widest = tools.iter().fold(own(a), |w, (t, _)| w.fmax(own(t)));
    let creases = |m: &PolyMesh| -> Vec<(usize, usize)> {
        let lo = own(m);
        if lo >= widest || marks::custom_normals_world(m).is_some() {
            return Vec::new();
        }
        // Faces of one plane need no mark: they shade the same either way.
        let (lo, hi) = (sharp_cos(lo.fmax(0.02)), sharp_cos(widest));
        let normal: Vec<Vec3> = (0..m.faces.len()).map(|f| m.face_normal(f)).collect();
        marks::edge_face_pairs(m)
            .into_iter()
            .filter(|&(_, f, g, _)| {
                let c = normal[f].dot(normal[g]);
                c < lo && (c >= hi || widest >= 180.0)
            })
            .map(|(e, ..)| e)
            .collect()
    };
    let mut out = Vec::new();
    for (t, places) in tools.iter_mut() {
        let mut edges: HashSet<(usize, usize)> = marks::edge_marks(t, EdgeMark::Sharp);
        edges.extend(creases(t));
        let mut edges: Vec<(usize, usize)> = edges.into_iter().collect();
        edges.sort_unstable();
        let here = [Vec3::ZERO];
        for &p in if places.is_empty() { &here[..] } else { &places[..] } {
            out.extend(edges.iter().map(|&(i, j)| (t.verts[i] + p, t.verts[j] + p)));
        }
    }
    let mine = creases(a);
    if !mine.is_empty() {
        marks::set_edge_marks(a, EdgeMark::Sharp, Some(&mine), true);
    }
    if widest >= 0.0 {
        a.smooth_angle_deg = Some(widest);
        for (t, _) in tools.iter_mut() {
            t.smooth_angle_deg = Some(widest);
        }
    }
    out
}

/// Corner normals when the part has custom normals or sharp edge marks; `None` otherwise (the
/// plain auto-smooth path in `compute_corner_normals` applies).
pub fn marked_corner_normals(mesh: &PolyMesh) -> Option<Vec<Vec<Vec3>>> {
    if mesh.marks.is_empty() {
        return None;
    }
    if let Some(c) = marks::custom_normals_world(mesh) {
        return Some(c);
    }
    let angle = mesh.smooth_angle_deg?;
    let sharp = marks::edge_marks(mesh, EdgeMark::Sharp);
    if sharp.is_empty() {
        return None;
    }
    Some(marked_cone_normals(mesh, angle, &sharp))
}

/// Auto-smooth shading with sharp edges, by the same rule as the unmarked shading
/// ([`PolyMesh::compute_corner_normals`]: each corner averages the faces at its vertex within
/// `angle` of its own face, weighted by corner angle, times area when weighted). A vertex that no
/// sharp edge touches shades exactly as without marks; at a vertex on a sharp edge only the faces
/// reachable from the corner's face without crossing a sharp edge count.
fn marked_cone_normals(mesh: &PolyMesh, angle: f64, sharp: &HashSet<(usize, usize)>) -> Vec<Vec<Vec3>> {
    let mut plain = mesh.clone();
    plain.marks = Default::default();
    let mut out = plain.compute_corner_normals();
    let on_sharp: HashSet<usize> = sharp.iter().flat_map(|&(a, b)| [a, b]).collect();
    if on_sharp.is_empty() {
        return out;
    }
    let (fan, off) = corner_fans(mesh, None, sharp);
    let ct = sharp_cos(angle);
    let fnorm: Vec<Vec3> = (0..mesh.faces.len()).map(|fi| mesh.face_normal(fi)).collect();
    let mut at: HashMap<usize, Vec<(usize, usize)>> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            if on_sharp.contains(&v) {
                at.entry(v).or_default().push((fi, ci));
            }
        }
    }
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n0 = fnorm[fi];
        if n0.len_sq() <= 1e-18 {
            continue;
        }
        for (ci, v) in f.verts.iter().enumerate() {
            let Some(corners) = at.get(v) else { continue };
            let my_fan = fan[off[fi] + ci];
            let mut acc = Vec3::ZERO;
            for &(g, gc) in corners {
                let n1 = fnorm[g];
                if fan[off[g] + gc] != my_fan || n1.len_sq() <= 1e-18 || n0.dot(n1) < ct {
                    continue;
                }
                let area = if mesh.weighted_normals { mesh.face_area(g).fmax(1e-12) } else { 1.0 };
                acc += n1 * (area * corner_angle(mesh, g, gc));
            }
            if acc.len_sq() > 1e-18 {
                out[fi][ci] = acc.normalized();
            }
        }
    }
    out
}

/// How face normals are weighted inside a smooth fan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weighting {
    Angle,
    Area,
    AreaAngle,
}

/// Global corner index offsets: corner `(fi, ci)` is `off[fi] + ci`.
pub(crate) fn corner_offsets(mesh: &PolyMesh) -> (Vec<usize>, usize) {
    let mut off = Vec::with_capacity(mesh.faces.len());
    let mut n = 0;
    for f in &mesh.faces {
        off.push(n);
        n += f.verts.len();
    }
    (off, n)
}

/// Corner opening angle of face `fi` at corner `ci`.
pub(crate) fn corner_angle(mesh: &PolyMesh, fi: usize, ci: usize) -> f64 {
    let f = &mesh.faces[fi];
    let k = f.verts.len();
    let p = mesh.verts[f.verts[ci]];
    let a = mesh.verts[f.verts[(ci + k - 1) % k]] - p;
    let b = mesh.verts[f.verts[(ci + 1) % k]] - p;
    if a.len_sq() <= 1e-24 || b.len_sq() <= 1e-24 {
        return 1e-4;
    }
    a.normalized().dot(b.normalized()).clamp(-1.0, 1.0).facos().fmax(1e-4)
}

/// Smooth fans: corners around a vertex joined across edges that are not sharp (marked, open,
/// or with a dihedral angle above `angle_deg` when given). Returns the fan id of every corner.
pub(crate) fn corner_fans(mesh: &PolyMesh, angle_deg: Option<f64>, sharp: &HashSet<(usize, usize)>) -> (Vec<usize>, Vec<usize>) {
    let (off, n) = corner_offsets(mesh);
    let cos_t = angle_deg.map(sharp_cos);
    let fnorm: Vec<Vec3> = (0..mesh.faces.len()).map(|fi| mesh.face_normal(fi)).collect();
    let mut uf = UnionFind::new(n);
    for (e, f, g, c) in marks::edge_face_pairs(mesh) {
        if sharp.contains(&e) {
            continue;
        }
        if let Some(ct) = cos_t {
            let (a, b) = (fnorm[f], fnorm[g]);
            if a.len_sq() > 1e-18 && b.len_sq() > 1e-18 && a.normalized().dot(b.normalized()) < ct {
                continue;
            }
        }
        uf.union(off[f] + c[0], off[g] + c[2]);
        uf.union(off[f] + c[1], off[g] + c[3]);
    }
    let fan: Vec<usize> = (0..n).map(|i| uf.find(i)).collect();
    (fan, off)
}

/// The fan-splitting angle of Keep Sharp: the part's smoothing angle, or every face on its own
/// when the part is flat shaded (Blender's sharp faces; coplanar neighbours share a normal anyway).
fn keep_sharp_angle(mesh: &PolyMesh) -> Option<f64> {
    Some(mesh.smooth_angle_deg.unwrap_or(0.0))
}

/// Normals averaged over smooth fans.
pub fn fan_normals(mesh: &PolyMesh, angle_deg: Option<f64>, sharp: &HashSet<(usize, usize)>, w: Weighting) -> Vec<Vec<Vec3>> {
    let (fan, off) = corner_fans(mesh, angle_deg, sharp);
    let mut acc = vec![Vec3::ZERO; fan.len()];
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = mesh.face_normal(fi);
        if n.len_sq() <= 1e-18 {
            continue;
        }
        let n = n.normalized();
        let area = mesh.face_area(fi).fmax(1e-12);
        for ci in 0..f.verts.len() {
            let wt = match w {
                Weighting::Angle => corner_angle(mesh, fi, ci),
                Weighting::Area => area,
                Weighting::AreaAngle => area * corner_angle(mesh, fi, ci),
            };
            acc[fan[off[fi] + ci]] += n * wt;
        }
    }
    mesh.faces
        .iter()
        .enumerate()
        .map(|(fi, f)| {
            let fnrm = mesh.face_normal(fi);
            let fb = if fnrm.len_sq() > 1e-18 { fnrm.normalized() } else { Vec3::Z };
            (0..f.verts.len())
                .map(|ci| {
                    let a = acc[fan[off[fi] + ci]];
                    if a.len_sq() > 1e-18 { a.normalized() } else { fb }
                })
                .collect()
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Sharp marks
// ---------------------------------------------------------------------------------------------

/// Edges whose faces meet at more than `angle_deg` (Set Sharpness by Angle).
pub fn edges_sharper_than(mesh: &PolyMesh, angle_deg: f64) -> Vec<(usize, usize)> {
    edges_by_angle(mesh, angle_deg).0
}

/// Sorted edge keys `(min, max)`.
pub type EdgeList = Vec<(usize, usize)>;

/// Edges between exactly two faces, split into those meeting at more than `angle_deg` and the
/// rest (Set Sharpness by Angle marks the first and, without Extend, clears the second).
pub fn edges_by_angle(mesh: &PolyMesh, angle_deg: f64) -> (EdgeList, EdgeList) {
    let ct = sharp_cos(angle_deg);
    let (mut sharp, mut smooth) = (Vec::new(), Vec::new());
    for (e, f, g, _) in marks::edge_face_pairs(mesh) {
        let (a, b) = (mesh.face_normal(f), mesh.face_normal(g));
        if a.len_sq() > 1e-18 && b.len_sq() > 1e-18 && a.normalized().dot(b.normalized()) < ct {
            sharp.push(e);
        } else {
            smooth.push(e);
        }
    }
    sharp.sort_unstable();
    smooth.sort_unstable();
    (sharp, smooth)
}

// ---------------------------------------------------------------------------------------------
// Custom normals
// ---------------------------------------------------------------------------------------------

/// Corners `(face, corner)` of every vertex.
fn vertex_corners(mesh: &PolyMesh) -> Vec<Vec<(usize, usize)>> {
    let mut out = vec![Vec::new(); mesh.verts.len()];
    for (fi, f) in mesh.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            out[v].push((fi, ci));
        }
    }
    out
}

fn unit_or(v: Vec3, fb: Vec3) -> Vec3 {
    if v.is_finite() && v.len_sq() > 1e-18 { v.normalized() } else { fb }
}

/// Store world-space corner normals as the part's custom normals.
fn store(mesh: &mut PolyMesh, n: Vec<Vec<Vec3>>) {
    marks::set_custom_normals(mesh, &n);
}

/// Report of a custom-normal operation.
#[derive(Debug, Clone, Default)]
pub struct NormalsReport {
    /// How many corner normals turned ([`TURNED_DEG`]).
    pub corners: usize,
    /// Largest angle (degrees) a corner normal turned.
    pub max_turn_deg: f64,
    /// Why none of them did, where that is known.
    pub because: Option<&'static str>,
}

/// A corner normal that turns less stays where it is: storing it in 16 bits moves it by up to that.
const TURNED_DEG: f64 = 0.01;

impl NormalsReport {
    pub fn summary(&self, op: &str) -> String {
        if self.corners == 0 {
            return format!("{op}: no normal changed{}", self.because.map_or(String::new(), |b| format!(": {b}")));
        }
        format!("{op}: {} corner normal(s) changed, largest turn {:.1}deg", self.corners, self.max_turn_deg)
    }
}

// ---------------------------------------------------------------------------------------------
// Blender's custom normal storage (mesh_normals.cc, v5.1): every smooth fan has a corner normal
// space, a custom normal is stored as two 16-bit angle factors in it, and a fan's corners share
// the decoded mean of their factors. Edit-mode tools write through this encoding, so the stored
// normal is the decoded one (quantised, and pulled onto the reference edge when it lies within
// about 0.8 degrees of it around the fan normal).
// ---------------------------------------------------------------------------------------------

/// `LNOR_SPACE_TRIGO_THRESHOLD`.
const LNOR_TRIGO: f64 = 1.0 - 1e-4;

/// Blender's `math::safe_acos_approx` (max error 4.5e-5), used for fan weights and angles.
fn acos_approx(x: f64) -> f64 {
    let f = x.abs();
    let m = if f < 1.0 { f } else { 1.0 };
    let a = (1.0 - m).sqrt() * (std::f64::consts::FRAC_PI_2 + m * (-0.213_300_989 + m * (0.077_980_478 + m * -0.021_640_95)));
    if x < 0.0 { std::f64::consts::PI - a } else { a }
}

/// Blender's `CornerNormalSpace`; `ref_alpha == 0` or `ref_beta == 0` marks an invalid space.
#[derive(Clone, Copy, Debug)]
struct LnorSpace {
    lnor: Vec3,
    vref: Vec3,
    vortho: Vec3,
    ref_alpha: f64,
    ref_beta: f64,
}

impl LnorSpace {
    /// `corner_fan_space_define`.
    fn define(lnor: Vec3, vec_ref: Vec3, vec_other: Vec3, edge_vectors: &[Vec3]) -> Self {
        let pi2 = std::f64::consts::TAU;
        let (dtp_ref, dtp_other) = (vec_ref.dot(lnor), vec_other.dot(lnor));
        let mut s = LnorSpace { lnor, vref: Vec3::ZERO, vortho: Vec3::ZERO, ref_alpha: 0.0, ref_beta: 0.0 };
        if dtp_ref.abs() >= LNOR_TRIGO || dtp_other.abs() >= LNOR_TRIGO {
            return s;
        }
        s.ref_alpha = if edge_vectors.is_empty() {
            (acos_approx(dtp_ref) + acos_approx(dtp_other)) / 2.0
        } else {
            edge_vectors.iter().map(|v| acos_approx(v.dot(lnor))).sum::<f64>() / edge_vectors.len() as f64
        };
        s.vref = (vec_ref - lnor * dtp_ref).normalized();
        s.vortho = lnor.cross(s.vref).normalized();
        let other = (vec_other - lnor * dtp_other).normalized();
        let dtp = s.vref.dot(other);
        s.ref_beta = if dtp < LNOR_TRIGO {
            let beta = acos_approx(dtp);
            if s.vortho.dot(other) < 0.0 { pi2 - beta } else { beta }
        } else {
            pi2
        };
        s
    }

    fn valid(&self) -> bool {
        self.ref_alpha != 0.0 && self.ref_beta != 0.0
    }

    /// `corner_space_custom_normal_to_data`.
    fn encode(&self, custom: Vec3) -> [i32; 2] {
        let pi2 = std::f64::consts::TAU;
        let d = custom - self.lnor;
        if custom.len_sq() == 0.0 || (d.x.abs() <= 1e-4 && d.y.abs() <= 1e-4 && d.z.abs() <= 1e-4) {
            return [0, 0];
        }
        let to_short = |v: f64| (v * 32767.0 + 0.5).floor().clamp(-32768.0, 32767.0) as i32;
        let cos_alpha = self.lnor.dot(custom);
        let alpha = acos_approx(cos_alpha);
        let a = if alpha > self.ref_alpha {
            to_short(-(pi2 - alpha) / (pi2 - self.ref_alpha))
        } else {
            to_short(alpha / self.ref_alpha)
        };
        let vec = (self.lnor * -cos_alpha + custom).normalized();
        let cos_beta = self.vref.dot(vec);
        let b = if cos_beta < LNOR_TRIGO {
            let mut beta = acos_approx(cos_beta);
            if self.vortho.dot(vec) < 0.0 {
                beta = pi2 - beta;
            }
            if beta > self.ref_beta {
                to_short(-(pi2 - beta) / (pi2 - self.ref_beta))
            } else {
                to_short(beta / self.ref_beta)
            }
        } else {
            0
        };
        [a, b]
    }

    /// `corner_space_custom_data_to_normal`.
    fn decode(&self, data: [i32; 2]) -> Vec3 {
        if data[0] == 0 || !self.valid() {
            return self.lnor;
        }
        let pi2 = std::f64::consts::TAU;
        let af = f64::from(data[0]) / 32767.0;
        let alpha = (if af > 0.0 { self.ref_alpha } else { pi2 - self.ref_alpha }) * af;
        let bf = f64::from(data[1]) / 32767.0;
        let mut n = self.lnor * alpha.fcos();
        if bf == 0.0 {
            n += self.vref * alpha.fsin();
        } else {
            let beta = (if bf > 0.0 { self.ref_beta } else { pi2 - self.ref_beta }) * bf;
            n += self.vref * (alpha.fsin() * beta.fcos()) + self.vortho * (alpha.fsin() * beta.fsin());
        }
        n
    }
}

/// Blender's smooth fans (split at sharp marks, open edges, faces past the smoothing angle, and
/// around every corner of a flat-shaded part): fan id per global corner, plus the corner offsets.
fn blender_fans(mesh: &PolyMesh) -> (Vec<usize>, Vec<usize>) {
    match mesh.smooth_angle_deg {
        Some(a) => corner_fans(mesh, Some(a), &all_sharp(mesh)),
        None => {
            let (off, n) = corner_offsets(mesh);
            ((0..n).collect(), off)
        }
    }
}

/// The corner normal space of every corner (`None` where the fan is not a simple chain of faces
/// around its vertex, which Blender splits differently).
fn corner_spaces(mesh: &PolyMesh, fan: &[usize]) -> Vec<Option<(usize, LnorSpace)>> {
    let n = fan.len();
    // (face, corner) of every global corner.
    let mut at = Vec::with_capacity(n);
    for (fi, f) in mesh.faces.iter().enumerate() {
        for ci in 0..f.verts.len() {
            at.push((fi, ci));
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::default();
    for (k, &g) in fan.iter().enumerate() {
        groups.entry(g).or_default().push(k);
    }
    let fnorm: Vec<Vec3> = (0..mesh.faces.len()).map(|fi| unit_or(mesh.face_normal(fi), Vec3::Z)).collect();
    let nb = |k: usize| -> (usize, usize, usize) {
        let (fi, ci) = at[k];
        let f = &mesh.faces[fi].verts;
        let m = f.len();
        (f[ci], f[(ci + m - 1) % m], f[(ci + 1) % m])
    };
    let dir = |v: usize, w: usize| -> Vec3 { unit_or(mesh.verts[w] - mesh.verts[v], Vec3::ZERO) };
    let mut out: Vec<Option<(usize, LnorSpace)>> = vec![None; n];
    let mut keys: Vec<usize> = groups.keys().copied().collect();
    keys.sort_unstable();
    for g in keys {
        let corners = &groups[&g];
        // Chain order (Blender's traversal): each corner's previous edge is the next corner's next
        // edge; the first corner's next edge and the last one's previous edge bound the fan.
        let succ = |k: usize| -> Option<usize> {
            let (_, prev, _) = nb(k);
            corners.iter().copied().find(|&j| j != k && nb(j).2 == prev)
        };
        let has_pred = |k: usize| corners.iter().any(|&j| j != k && nb(j).1 == nb(k).2);
        let first = corners.iter().copied().find(|&k| !has_pred(k)).unwrap_or_else(|| corners.iter().copied().min().unwrap_or(0));
        let mut order = vec![first];
        let mut cur = first;
        while let Some(nx) = succ(cur) {
            if nx == first || order.len() > corners.len() {
                break;
            }
            order.push(nx);
            cur = nx;
        }
        if order.len() != corners.len() {
            continue;
        }
        let last = order[order.len() - 1];
        let (v, _, first_next) = nb(first);
        let (_, last_prev, _) = nb(last);
        let lnor = if order.len() == 1 {
            fnorm[at[first].0]
        } else {
            let mut acc = Vec3::ZERO;
            for &k in &order {
                let (vv, p, q) = nb(k);
                acc += fnorm[at[k].0] * acos_approx(dir(vv, p).dot(dir(vv, q)));
            }
            unit_or(acc, fnorm[at[first].0])
        };
        let mut edges = Vec::new();
        if order.len() > 1 {
            edges.extend(order.iter().map(|&k| {
                let (vv, _, q) = nb(k);
                dir(vv, q)
            }));
            if last_prev != first_next {
                edges.push(dir(v, last_prev));
            }
        }
        let space = LnorSpace::define(lnor, dir(v, first_next), dir(v, last_prev), &edges);
        for &k in &order {
            out[k] = Some((g, space));
        }
    }
    out
}

/// Store `n` as Blender would: encode each corner in its fan's normal space, share the mean of
/// the fan's factors (integer mean, as Blender) and decode. `split`: every corner is its own fan
/// (Split Normals makes the selection flat and its edges sharp first).
fn blender_roundtrip(mesh: &PolyMesh, n: &[Vec<Vec3>], split: bool) -> Vec<Vec<Vec3>> {
    let (fan, off) = if split {
        let (off, n) = corner_offsets(mesh);
        ((0..n).collect(), off)
    } else {
        blender_fans(mesh)
    };
    let spaces = corner_spaces(mesh, &fan);
    let mut sum: HashMap<usize, ([i32; 2], i32)> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for ci in 0..f.verts.len() {
            if let Some((g, s)) = spaces[off[fi] + ci] {
                let d = s.encode(n[fi][ci]);
                let e = sum.entry(g).or_insert(([0, 0], 0));
                e.0[0] += d[0];
                e.0[1] += d[1];
                e.1 += 1;
            }
        }
    }
    n.iter()
        .enumerate()
        .map(|(fi, cs)| {
            cs.iter()
                .enumerate()
                .map(|(ci, &w)| match spaces[off[fi] + ci] {
                    Some((g, s)) => {
                        let (d, c) = sum[&g];
                        unit_or(s.decode([d[0] / c, d[1] / c]), w)
                    }
                    None => w,
                })
                .collect()
        })
        .collect()
}

/// Finish an edit-mode tool: the normals go through Blender's storage ([`blender_roundtrip`]).
fn finish(mesh: &mut PolyMesh, before: &[Vec<Vec3>], after: Vec<Vec<Vec3>>) -> NormalsReport {
    let after = blender_roundtrip(mesh, &after, false);
    finish_exact(mesh, before, after)
}

/// Finish without the edit-mode encoding (the Weighted Normal and Normal Edit modifiers).
fn finish_exact(mesh: &mut PolyMesh, before: &[Vec<Vec3>], after: Vec<Vec<Vec3>>) -> NormalsReport {
    let mut rep = NormalsReport::default();
    for (a, b) in before.iter().zip(&after) {
        for (p, q) in a.iter().zip(b) {
            let t = p.dot(*q).clamp(-1.0, 1.0).facos().to_degrees();
            if t > TURNED_DEG {
                rep.corners += 1;
            }
            rep.max_turn_deg = rep.max_turn_deg.fmax(t);
        }
    }
    store(mesh, after);
    rep
}

/// Selected vertices from a vertex mask (`None` = all).
fn sel_mask(mesh: &PolyMesh, verts: Option<&[usize]>) -> Vec<bool> {
    match verts {
        None => vec![true; mesh.verts.len()],
        Some(vs) => {
            let mut m = vec![false; mesh.verts.len()];
            for &v in vs {
                if v < m.len() {
                    m[v] = true;
                }
            }
            m
        }
    }
}

/// `point_normals(to=, invert=, align=, strength=)`: Point Normals to Target.
pub fn point_normals(mesh: &mut PolyMesh, target: Vec3, verts: Option<&[usize]>, invert: bool, align: bool, strength: f64) -> Result<NormalsReport, String> {
    if !target.is_finite() {
        return Err("to= must be a finite point".into());
    }
    let sel = sel_mask(mesh, verts);
    let before = mesh.compute_corner_normals();
    let mut after = before.clone();
    let chosen: Vec<usize> = (0..mesh.verts.len()).filter(|&v| sel[v]).collect();
    if chosen.is_empty() {
        return Err("the selection has no vertices".into());
    }
    let centre = chosen.iter().fold(Vec3::ZERO, |a, &v| a + mesh.verts[v]) / chosen.len() as f64;
    let s = strength.clamp(0.0, 1.0);
    for (fi, f) in mesh.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            if !sel[v] {
                continue;
            }
            let from = if align { centre } else { mesh.verts[v] };
            let mut d = unit_or(target - from, before[fi][ci]);
            if invert {
                d = -d;
            }
            after[fi][ci] = unit_or(before[fi][ci] * (1.0 - s) + d * s, d);
        }
    }
    Ok(finish(mesh, &before, after))
}

/// How a per-vertex normal is averaged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AverageMode {
    /// Mean of the current corner normals.
    CustomNormal,
    FaceArea,
    CornerAngle,
    FaceAreaAngle,
}

impl AverageMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "custom_normal" | "custom" => Ok(Self::CustomNormal),
            "face_area" | "area" => Ok(Self::FaceArea),
            "corner_angle" | "angle" => Ok(Self::CornerAngle),
            "face_area_with_angle" | "face_area_angle" => Ok(Self::FaceAreaAngle),
            o => Err(format!("unknown mode '{o}' (use \"face_area\", \"corner_angle\", \"face_area_with_angle\" or \"custom_normal\")")),
        }
    }
}

/// Blender's mapping of the 1..100 weight to the per-level divisor (MOD_weighted_normal and the
/// Average Normals operator): 50 is neutral, 100 keeps only the largest value, 1 only the smallest.
fn blender_weight(weight: f64) -> f64 {
    let w = weight / 50.0;
    if weight >= 100.0 {
        f64::from(i16::MAX)
    } else if weight <= 1.0 {
        1.0 / f64::from(i16::MAX)
    } else if (w - 1.0) * 25.0 > 1.0 {
        (w - 1.0) * 25.0
    } else {
        w
    }
}

/// Weighted Normal weighting of one corner (Blender's MOD_weighted_normal): faces are taken in
/// decreasing value; each step down of more than `threshold` divides later weights by the
/// mapped weight ([`blender_weight`]).
struct Weigher {
    mode: AverageMode,
    factor: f64,
    threshold: f64,
}

impl Weigher {
    fn value(&self, mesh: &PolyMesh, fi: usize, ci: usize) -> f64 {
        match self.mode {
            AverageMode::FaceArea | AverageMode::CustomNormal => mesh.face_area(fi),
            AverageMode::CornerAngle => corner_angle(mesh, fi, ci),
            AverageMode::FaceAreaAngle => mesh.face_area(fi) * corner_angle(mesh, fi, ci),
        }
    }
    fn new(mode: AverageMode, weight: f64, threshold: f64) -> Self {
        Self { mode, factor: blender_weight(weight), threshold: threshold.fmax(0.0) }
    }
    /// Normal of a group of corners `(face, corner, value)`.
    fn normal(&self, mesh: &PolyMesh, mut items: Vec<(usize, usize, f64)>) -> Vec3 {
        items.sort_by(|a, b| b.2.total_cmp(&a.2));
        let mut acc = Vec3::ZERO;
        // Blender starts each vertex at level 0 with reference value 0 and moves down one level
        // whenever the value differs from the level's reference by more than the threshold.
        let mut level = 0i32;
        let mut level_val = 0.0;
        for (fi, _ci, val) in items {
            if (level_val - val).abs() > self.threshold {
                level += 1;
                level_val = val;
            }
            let w = val / self.factor.powi(level);
            let n = mesh.face_normal(fi);
            if n.len_sq() > 1e-18 {
                acc += n.normalized() * w;
            }
        }
        acc
    }
}

/// `average_normals(mode=, weight=50, threshold=0.01)`: Blender's Average Normals. Each smooth fan
/// of a selected vertex (corners joined across edges that are neither marked sharp nor sharper
/// than the part's smoothing angle; every face its own fan on a flat part) gets one normal. Its
/// corners are taken by increasing `1 / value` (value: face area or corner angle; face area for
/// Custom Normal); whenever that key moves more than `threshold` from the level's first key the
/// level goes up, and each corner adds its face normal (Custom Normal: its current normal) times
/// `value / weight^level`, with `weight` mapped as in Blender (50 = 1, no levels).
pub fn average_normals(mesh: &mut PolyMesh, mode: AverageMode, weight: f64, threshold: f64, verts: Option<&[usize]>) -> Result<NormalsReport, String> {
    if !(1.0..=100.0).contains(&weight) {
        return Err("weight must be between 1 and 100".into());
    }
    let sel = sel_mask(mesh, verts);
    let before = mesh.compute_corner_normals();
    let mut after = before.clone();
    let factor = blender_weight(weight);
    let threshold = threshold.fmax(0.0);
    let sharp = all_sharp(mesh);
    let (fan, off) = corner_fans(mesh, keep_sharp_angle(mesh), &sharp);
    let mut groups: std::collections::BTreeMap<usize, Vec<(f64, usize, usize, f64)>> = std::collections::BTreeMap::new();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            if !sel[v] {
                continue;
            }
            let value = match mode {
                AverageMode::CornerAngle => corner_angle(mesh, fi, ci),
                AverageMode::FaceAreaAngle => mesh.face_area(fi) * corner_angle(mesh, fi, ci),
                AverageMode::FaceArea | AverageMode::CustomNormal => mesh.face_area(fi),
            }
            .fmax(1e-12);
            groups.entry(fan[off[fi] + ci]).or_default().push((1.0 / value, fi, ci, value));
        }
    }
    for items in groups.values_mut() {
        items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        let mut acc = Vec3::ZERO;
        let (mut level, mut level_key) = (0i32, 0.0);
        for &(key, fi, ci, value) in items.iter() {
            if (level_key - key).abs() > threshold {
                level += 1;
                level_key = key;
            }
            let n = if mode == AverageMode::CustomNormal { before[fi][ci] } else { mesh.face_normal(fi) };
            if n.len_sq() > 1e-18 {
                acc += n.normalized() * (value / factor.powi(level));
            }
        }
        let (f0, c0) = (items[0].1, items[0].2);
        let n = unit_or(acc, before[f0][c0]);
        for &(_, fi, ci, _) in items.iter() {
            after[fi][ci] = n;
        }
    }
    Ok(finish(mesh, &before, after))
}

/// `merge_normals(sel)`: the corners of each selected vertex share their mean normal.
pub fn merge_normals(mesh: &mut PolyMesh, verts: Option<&[usize]>) -> Result<NormalsReport, String> {
    let sel = sel_mask(mesh, verts);
    let before = mesh.compute_corner_normals();
    let mut after = before.clone();
    for corners in vertex_corners(mesh).iter().enumerate().filter(|(v, c)| sel[*v] && !c.is_empty()).map(|(_, c)| c) {
        let n = unit_or(corners.iter().fold(Vec3::ZERO, |a, &(f, c)| a + before[f][c]), before[corners[0].0][corners[0].1]);
        for &(f, c) in corners {
            after[f][c] = n;
        }
    }
    Ok(finish(mesh, &before, after))
}

/// `split_normals(sel)`: each corner of the selected vertices takes its face normal.
pub fn split_normals(mesh: &mut PolyMesh, verts: Option<&[usize]>) -> Result<NormalsReport, String> {
    let sel = sel_mask(mesh, verts);
    let before = mesh.compute_corner_normals();
    let mut after = before.clone();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = unit_or(mesh.face_normal(fi), before[fi][0]);
        for (ci, &v) in f.verts.iter().enumerate() {
            if sel[v] {
                after[fi][ci] = n;
            }
        }
    }
    let after = blender_roundtrip(mesh, &after, true);
    Ok(finish_exact(mesh, &before, after))
}

/// `set_normals_from_faces(sel, keep_sharp=false)`: each vertex of the selected faces takes the
/// corner-angle weighted mean normal of the selected faces around it (per smooth fan with `keep_sharp`).
pub fn set_normals_from_faces(mesh: &mut PolyMesh, faces: &[usize], keep_sharp: bool) -> Result<NormalsReport, String> {
    if faces.is_empty() {
        return Err("the face selection is empty".into());
    }
    let before = mesh.compute_corner_normals();
    let mut after = before.clone();
    // Each vertex's normal: the selected faces around it, weighted by corner angle.
    let mut vnor = vec![Vec3::ZERO; mesh.verts.len()];
    let mut selected = vec![false; mesh.faces.len()];
    for &fi in faces {
        let Some(s) = selected.get_mut(fi) else { continue };
        if std::mem::replace(s, true) {
            continue;
        }
        let n = mesh.face_normal(fi);
        if n.len_sq() <= 1e-18 {
            continue;
        }
        for (ci, &v) in mesh.faces[fi].verts.iter().enumerate() {
            vnor[v] += n.normalized() * corner_angle(mesh, fi, ci);
        }
    }
    for n in &mut vnor {
        *n = if n.len_sq() > 1e-18 { n.normalized() } else { Vec3::ZERO };
    }
    // Blender's loop selection: every face's corners at the ends of its edges (with Keep Sharp,
    // only edges that are smooth and selected, i.e. on a selected face), widened to their whole
    // smooth fan; those corners take their vertex's normal.
    let (fan, off) = blender_fans(mesh);
    let mut sel_edges: HashSet<(usize, usize)> = HashSet::default();
    let mut smooth_edges: HashSet<(usize, usize)> = HashSet::default();
    if keep_sharp {
        for (fi, f) in mesh.faces.iter().enumerate() {
            if selected[fi] {
                let k = f.verts.len();
                sel_edges.extend((0..k).map(|i| crate::mesh::edge_key(f.verts[i], f.verts[(i + 1) % k])));
            }
        }
        // Smooth: not marked sharp and, when the part is smooth shaded, not past its angle
        // (Smooth by Angle marks those sharp in Blender).
        let sharp = all_sharp(mesh);
        smooth_edges = marks::mesh_edges(mesh).into_iter().filter(|e| !sharp.contains(e)).collect();
        if let Some(ct) = mesh.smooth_angle_deg.map(sharp_cos) {
            for (e, f, g, _) in marks::edge_face_pairs(mesh) {
                let (a, b) = (mesh.face_normal(f), mesh.face_normal(g));
                if a.len_sq() > 1e-18 && b.len_sq() > 1e-18 && a.normalized().dot(b.normalized()) < ct {
                    smooth_edges.remove(&e);
                }
            }
        }
    }
    let mut fan_set: HashSet<usize> = HashSet::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let j = (i + 1) % k;
            let e = crate::mesh::edge_key(f.verts[i], f.verts[j]);
            if keep_sharp && !(smooth_edges.contains(&e) && sel_edges.contains(&e)) {
                continue;
            }
            for c in [i, j] {
                if vnor[f.verts[c]] != Vec3::ZERO {
                    fan_set.insert(fan[off[fi] + c]);
                }
            }
        }
    }
    for (fi, f) in mesh.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            if fan_set.contains(&fan[off[fi] + ci]) && vnor[v] != Vec3::ZERO {
                after[fi][ci] = vnor[v];
            }
        }
    }
    let mut rep = finish(mesh, &before, after);
    if keep_sharp && fan_set.is_empty() {
        rep.because = Some("every edge of these faces is sharp, and keep_sharp=true stops there; smooth(angle=) first, or leave keep_sharp out");
    }
    Ok(rep)
}

/// Marked sharp edges plus open and non-manifold edges.
fn all_sharp(mesh: &PolyMesh) -> HashSet<(usize, usize)> {
    marks::edge_marks(mesh, EdgeMark::Sharp)
}

#[derive(Clone, Debug)]
pub struct WeightedOptions {
    pub mode: AverageMode,
    pub weight: f64,
    pub threshold: f64,
    pub keep_sharp: bool,
    pub face_influence: bool,
    /// Blender's Vertex Group: only these vertices get weighted normals; the others keep the
    /// normals they had (`None`: every vertex).
    pub only: Option<Vec<bool>>,
}

impl Default for WeightedOptions {
    fn default() -> Self {
        Self { mode: AverageMode::FaceArea, weight: 50.0, threshold: 0.01, keep_sharp: false, face_influence: false, only: None }
    }
}

/// Weighted Normal modifier: custom normals from weighted face normals per smooth fan
/// (`keep_sharp`: fans split at sharp marks and at the auto-smooth angle; otherwise one fan per
/// vertex). With `face_influence` only the strongest faces of each fan count.
pub fn weighted_normal(mesh: &mut PolyMesh, o: &WeightedOptions) -> Result<NormalsReport, String> {
    if !(1.0..=100.0).contains(&o.weight) {
        return Err("weight must be between 1 and 100".into());
    }
    if o.mode == AverageMode::CustomNormal {
        return Err("mode must be face_area, corner_angle or face_area_with_angle".into());
    }
    let before = mesh.compute_corner_normals();
    let sharp = if o.keep_sharp { all_sharp(mesh) } else { HashSet::default() };
    let (fan, off) = corner_fans(mesh, if o.keep_sharp { keep_sharp_angle(mesh) } else { None }, &sharp);
    let key = |fi: usize, ci: usize| -> usize { if o.keep_sharp { fan[off[fi] + ci] } else { mesh.faces[fi].verts[ci] } };
    let strength = marks::face_strengths(mesh);
    let w = Weigher::new(o.mode, o.weight, o.threshold);
    let mut groups: HashMap<usize, Vec<(usize, usize, f64)>> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for ci in 0..f.verts.len() {
            groups.entry(key(fi, ci)).or_default().push((fi, ci, w.value(mesh, fi, ci)));
        }
    }
    let mut normal_of: HashMap<usize, Vec3> = HashMap::default();
    for (k, mut items) in groups {
        if o.face_influence {
            let top = items.iter().map(|x| strength[x.0]).max().unwrap_or(2);
            items.retain(|x| strength[x.0] == top);
        }
        normal_of.insert(k, w.normal(mesh, items));
    }
    let after: Vec<Vec<Vec3>> = mesh
        .faces
        .iter()
        .enumerate()
        .map(|(fi, f)| {
            (0..f.verts.len())
                .map(|ci| {
                    let member = o.only.as_ref().is_none_or(|m| m.get(f.verts[ci]).copied().unwrap_or(false));
                    if member { unit_or(normal_of[&key(fi, ci)], before[fi][ci]) } else { before[fi][ci] }
                })
                .collect()
        })
        .collect();
    Ok(finish_exact(mesh, &before, after))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Default)]
pub enum EditMode {
    #[default]
    Radial,
    Directional,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Default)]
pub enum MixMode {
    #[default]
    Copy,
    Add,
    Subtract,
    Multiply,
}

impl MixMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "copy" | "set" => Ok(Self::Copy),
            "add" => Ok(Self::Add),
            "subtract" | "sub" => Ok(Self::Subtract),
            "multiply" | "mul" => Ok(Self::Multiply),
            o => Err(format!("unknown mix_mode '{o}' (use \"copy\", \"add\", \"subtract\" or \"multiply\")")),
        }
    }
}

#[derive(Clone, Debug)]
pub struct NormalEditOptions {
    pub mode: EditMode,
    /// The object origin of Blender's modifier (default: the part origin, [`PolyMesh::origin`]).
    pub center: Option<Vec3>,
    /// Blender's `offset`: moves the radial centre (without a target) and the start of the
    /// parallel direction; ignored by directional mode without `parallel`, as in Blender.
    pub offset: Vec3,
    /// Blender's target object position (required for directional mode; radial mode then
    /// centres the ellipsoid there).
    pub target: Option<Vec3>,
    /// Directional: every normal parallel to origin + offset -> target.
    pub parallel: bool,
    /// Radial ellipsoid size (Blender: the bounding-box size, or the target object's scale,
    /// default (1,1,1), when there is a target).
    pub size: Option<Vec3>,
    pub mix_mode: MixMode,
    pub mix_factor: f64,
    pub mix_limit_deg: f64,
    pub faces: Option<Vec<usize>>,
    /// Per-vertex mix factor (vertex group weight, already inverted when asked).
    pub weights: Option<Vec<f64>>,
}

impl Default for NormalEditOptions {
    fn default() -> Self {
        Self {
            mode: EditMode::Radial,
            center: None,
            offset: Vec3::ZERO,
            target: None,
            parallel: false,
            size: None,
            mix_mode: MixMode::Copy,
            mix_factor: 1.0,
            mix_limit_deg: 180.0,
            faces: None,
            weights: None,
        }
    }
}



/// Blender's `interp_v3_v3v3_slerp_safe` for unit vectors.
fn slerp(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    let d = a.dot(b).clamp(-1.0, 1.0);
    let th = d.facos();
    if th < 1e-9 {
        return unit_or(a * (1.0 - t) + b * t, a);
    }
    if (std::f64::consts::PI - th) < 1e-6 {
        // Opposite vectors: turn about any axis perpendicular to `a`.
        let k = if a.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let perp = (k - a * a.dot(k)).normalized();
        let ang = th * t;
        return unit_or(a * ang.fcos() + perp * ang.fsin(), a);
    }
    let s = th.fsin();
    unit_or(a * (((1.0 - t) * th).fsin() / s) + b * ((t * th).fsin() / s), a)
}

/// Normal Edit modifier (Blender's MOD_normal_edit): radial (normals of an ellipsoid of the
/// bounding-box proportions around origin + offset, or around the target) or directional
/// (`normalize(2 target - origin - v)`: Blender measures the vertex from the target and then
/// points the normal from that position to the target; `parallel`: target - origin - offset),
/// mixed with the current normals: add / subtract (new - old) / multiply, then a slerp from the
/// old normal by `mix_factor` x vertex weight, limited to `mix_limit` degrees.
pub fn normal_edit(mesh: &mut PolyMesh, o: &NormalEditOptions) -> Result<NormalsReport, String> {
    if !(0.0..=1.0).contains(&o.mix_factor) {
        return Err("mix_factor must be between 0 and 1".into());
    }
    if let Some(w) = &o.weights {
        if w.len() != mesh.verts.len() {
            return Err("vertex group weights do not match the vertex count".into());
        }
    }
    let origin = o.center.unwrap_or(mesh.origin);
    let fsel: Option<HashSet<usize>> = o.faces.as_ref().map(|f| f.iter().copied().collect());
    let before = mesh.compute_corner_normals();
    let mut after = before.clone();
    if o.mode == EditMode::Directional && o.target.is_none() {
        return Err("directional mode needs target=(x,y,z)".into());
    }
    // Radial ellipsoid proportions.
    let size = {
        let s = match (o.size, o.target) {
            (Some(s), _) => Vec3::new(s.x.abs(), s.y.abs(), s.z.abs()),
            (None, Some(_)) => Vec3::new(1.0, 1.0, 1.0),
            (None, None) => mesh.aabb().size(),
        };
        if s.x == 0.0 && s.y == 0.0 && s.z == 0.0 {
            Vec3::new(1.0, 1.0, 1.0)
        } else {
            let e = f64::from(f32::EPSILON);
            Vec3::new(s.x.fmax(e), s.y.fmax(e), s.z.fmax(e))
        }
    };
    let new_of = |p: Vec3, old: Vec3| -> Vec3 {
        match o.mode {
            EditMode::Radial => {
                let d = match o.target {
                    Some(t) => p - t,
                    None => p - origin - o.offset,
                };
                unit_or(Vec3::new(d.x / (size.x * size.x), d.y / (size.y * size.y), d.z / (size.z * size.z)), old)
            }
            EditMode::Directional => {
                let t = o.target.unwrap_or(Vec3::Z);
                if o.parallel { unit_or(t - origin - o.offset, old) } else { unit_or(t * 2.0 - origin - p, old) }
            }
        }
    };
    let limit = o.mix_limit_deg.clamp(0.0, 180.0).to_radians();
    let unlimited = limit >= std::f64::consts::PI - 1e-9;
    for (fi, f) in mesh.faces.iter().enumerate() {
        if let Some(s) = &fsel {
            if !s.contains(&fi) {
                continue;
            }
        }
        for (ci, &v) in f.verts.iter().enumerate() {
            let old = before[fi][ci];
            let new = new_of(mesh.verts[v], old);
            let mixed = match o.mix_mode {
                MixMode::Copy => new,
                MixMode::Add => unit_or(new + old, new),
                MixMode::Subtract => unit_or(new - old, new),
                MixMode::Multiply => unit_or(Vec3::new(new.x * old.x, new.y * old.y, new.z * old.z), new),
            };
            let fac = o.mix_factor * o.weights.as_ref().map_or(1.0, |w| w[v].clamp(0.0, 1.0));
            let t = if unlimited {
                fac
            } else {
                let ang = mixed.dot(old).clamp(-1.0, 1.0).facos();
                if ang > 0.0 { fac.fmin(limit / ang) } else { fac }
            };
            after[fi][ci] = slerp(old, mixed, t);
        }
    }
    Ok(finish_exact(mesh, &before, after))
}

// ---------------------------------------------------------------------------------------------
// Normals tools, smooth, rotate, flip (Blender's editmesh_tools.cc)
// ---------------------------------------------------------------------------------------------

/// Blender's CLNORS_VALID_VEC_LEN: shorter vectors are not used as normals.
const VALID_LEN: f64 = 1e-4;

/// The corner normals the part would have without custom normals (Blender's "initial" normal of
/// a corner's normal space, what Reset restores).
fn auto_normals(mesh: &PolyMesh) -> Vec<Vec<Vec3>> {
    let mut plain = mesh.clone();
    plain.marks.custom_normals.clear();
    plain.compute_corner_normals()
}

/// Mode of [`normals_tools`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolsMode {
    Copy,
    Paste,
    Add,
    Multiply,
    Reset,
}

impl ToolsMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "copy" => Ok(Self::Copy),
            "paste" => Ok(Self::Paste),
            "add" => Ok(Self::Add),
            "multiply" | "mul" => Ok(Self::Multiply),
            "reset" => Ok(Self::Reset),
            o => Err(format!("unknown mode '{o}' (use \"copy\", \"paste\", \"add\", \"multiply\" or \"reset\")")),
        }
    }
}

/// Blender's Copy: the normal of one face, of one corner, or of one vertex whose corner normals
/// agree (within 1e-4).
pub fn copy_normal(mesh: &PolyMesh, faces: Option<&[usize]>, verts: Option<&[usize]>) -> Result<Vec3, String> {
    let cur = mesh.compute_corner_normals();
    match (faces, verts) {
        (Some([f]), None) => {
            let n = mesh.face_normal(*f);
            if n.len_sq() <= 1e-18 {
                return Err("the face has no normal (zero area)".into());
            }
            Ok(n.normalized())
        }
        (None, Some([v])) => {
            let cs: Vec<Vec3> = mesh
                .faces
                .iter()
                .enumerate()
                .flat_map(|(fi, f)| f.verts.iter().enumerate().filter(|(_, &w)| w == *v).map(move |(ci, _)| (fi, ci)))
                .map(|(fi, ci)| cur[fi][ci])
                .collect();
            let first = *cs.first().ok_or("the vertex has no faces")?;
            if cs.iter().any(|n| (*n - first).to_array().iter().any(|d| d.abs() > 1e-4)) {
                return Err("the vertex's corner normals differ; copy one face or split the selection".into());
            }
            Ok(first)
        }
        _ => Err("copy needs exactly one face (faces=) or one vertex (verts=)".into()),
    }
}

/// `normals_tools(mode, vector=, absolute=, verts=)` (Blender's Normals Tools on the selected
/// corners, with `vector` as the clipboard): `paste` sets the normal (`absolute`: points it from
/// each vertex towards `vector`), `add` adds `vector` and `multiply` multiplies by it per
/// component (both renormalised), `reset` returns to the automatic normal. A result shorter than
/// 1e-4 falls back to the automatic normal, as in Blender.
pub fn normals_tools(mesh: &mut PolyMesh, mode: ToolsMode, vector: Vec3, absolute: bool, verts: Option<&[usize]>) -> Result<NormalsReport, String> {
    if !vector.is_finite() {
        return Err("vector= must be finite".into());
    }
    let sel = sel_mask(mesh, verts);
    let before = mesh.compute_corner_normals();
    if mode == ToolsMode::Copy {
        return Ok(NormalsReport::default());
    }
    let auto = auto_normals(mesh);
    let mut after = before.clone();
    if mode == ToolsMode::Paste && !absolute && vector.len() < VALID_LEN {
        return Ok(finish(mesh, &before, after));
    }
    for (fi, f) in mesh.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            if !sel[v] {
                continue;
            }
            let cur = before[fi][ci];
            let raw = match mode {
                ToolsMode::Paste if absolute => vector - mesh.verts[v],
                ToolsMode::Paste => vector,
                ToolsMode::Add => cur + vector,
                ToolsMode::Multiply => Vec3::new(cur.x * vector.x, cur.y * vector.y, cur.z * vector.z),
                ToolsMode::Reset | ToolsMode::Copy => Vec3::ZERO,
            };
            after[fi][ci] = if raw.len() < VALID_LEN { auto[fi][ci] } else { raw.normalized() };
        }
    }
    Ok(finish(mesh, &before, after))
}

/// `smooth_normals(factor=0.5, verts=)` (Blender's Smooth Normals Vectors): each selected corner
/// moves towards the normalised sum of every corner normal of the faces around its vertex,
/// `(1 - factor) * own + factor * sum`, renormalised.
pub fn smooth_normals(mesh: &mut PolyMesh, factor: f64, verts: Option<&[usize]>) -> Result<NormalsReport, String> {
    if !(factor.is_finite() && (0.0..=1.0).contains(&factor)) {
        return Err("factor must be between 0 and 1".into());
    }
    let sel = sel_mask(mesh, verts);
    let before = mesh.compute_corner_normals();
    let vc = vertex_corners(mesh);
    let mut after = before.clone();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            if !sel[v] {
                continue;
            }
            // Every corner of every face around the vertex (Blender's choice, see its note).
            let mut sum = Vec3::ZERO;
            for &(g, _) in &vc[v] {
                for n in &before[g] {
                    sum += *n;
                }
            }
            if sum.len() < VALID_LEN {
                continue;
            }
            let mixed = before[fi][ci] * (1.0 - factor) + sum.normalized() * factor;
            if mixed.len() < VALID_LEN {
                continue;
            }
            after[fi][ci] = mixed.normalized();
        }
    }
    Ok(finish(mesh, &before, after))
}

/// `rotate_normals(angle, axis=(x,y,z), verts=)`: turn the selected corner normals by `angle`
/// degrees about `axis` (right-handed: counter-clockwise looking down the axis), Blender's
/// Rotate Normals with a typed value.
pub fn rotate_normals(mesh: &mut PolyMesh, angle_deg: f64, axis: Vec3, verts: Option<&[usize]>) -> Result<NormalsReport, String> {
    if !(angle_deg.is_finite() && axis.is_finite() && axis.len_sq() > 1e-18) {
        return Err("rotate_normals needs a finite angle and a non-zero axis".into());
    }
    let k = axis.normalized();
    let (s, c) = angle_deg.to_radians().fsin_cos();
    let sel = sel_mask(mesh, verts);
    let before = mesh.compute_corner_normals();
    let mut after = before.clone();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            if sel[v] {
                let n = before[fi][ci];
                // Rodrigues.
                after[fi][ci] = unit_or(n * c + k.cross(n) * s + k * (k.dot(n) * (1.0 - c)), n);
            }
        }
    }
    Ok(finish(mesh, &before, after))
}

/// `flip_normals(only_clnors=true, verts=)`: reverse the selected corner normals without turning
/// the faces (Blender's Flip with Custom Normals Only). Like Blender, a part without custom
/// normals is left as it is.
pub fn flip_custom_normals(mesh: &mut PolyMesh, verts: Option<&[usize]>) -> Result<NormalsReport, String> {
    if marks::custom_normals_world(mesh).is_none() {
        return Ok(NormalsReport { because: Some("the part has no custom normals"), ..Default::default() });
    }
    let sel = sel_mask(mesh, verts);
    let before = mesh.compute_corner_normals();
    let mut after = before.clone();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            if sel[v] {
                after[fi][ci] = -before[fi][ci];
            }
        }
    }
    Ok(finish(mesh, &before, after))
}
