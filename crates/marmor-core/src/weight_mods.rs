//! Modifiers that read or write stored data layers (parity backlog F3, G5): Mask (vertex group
//! mode), Vertex Weight Edit / Mix / Proximity and Data Transfer. Only Mask changes geometry.

use crate::fmath::Fmath;
use crate::attributes::{self as at, AttrType, Domain, Layer, Role};
use crate::bvh::TriBvh;
use crate::math::Vec3;
use crate::mesh::PolyMesh;

// ---------------------------------------------------------------------------------------------
// Mask
// ---------------------------------------------------------------------------------------------

/// Blender's Mask modifier (vertex group mode): keep the faces whose vertices all have
/// `keep[v]`; unused vertices go. A result with open edges is a surface. Returns the mesh and the
/// number of faces removed.
pub fn mask(mesh: &PolyMesh, keep: &[bool]) -> Result<(PolyMesh, usize), String> {
    let drop: Vec<bool> = mesh.faces.iter().map(|f| f.verts.iter().any(|&v| !keep.get(v).copied().unwrap_or(false))).collect();
    let n = drop.iter().filter(|d| **d).count();
    if n == 0 {
        return Ok((mesh.clone(), 0));
    }
    if n == mesh.faces.len() {
        return Err("mask: no face has all its vertices in the mask; nothing would be left".into());
    }
    let mut out = mesh.clone();
    let mut k = 0usize;
    out.faces.retain(|_| {
        let keep = !drop[k];
        k += 1;
        keep
    });
    out.compact_unused_verts();
    if mesh.surface || has_open_edges(&out) {
        crate::surface::mark_surface(&mut out);
    }
    Ok((out, n))
}

/// Blender's Mask modifier with Smooth (vertex group mode, Blender 4.1+): faces partly in the
/// mask are cut along the threshold contour instead of dropped. Each edge from a kept vertex to
/// a dropped one gets a new vertex where the weight crosses `threshold` (linear along the edge),
/// and every run of kept corners in a face becomes a face from the entry cut through the kept
/// corners to the exit cut. `keep[v]` is the mask (after `invert`), `weights` the group's raw
/// weights. Full faces come first, then the cut ones, as in Blender; the script's attribute carry
/// interpolates the layers onto the new vertices. Returns the mesh and the number of faces removed
/// or cut.
pub fn mask_smooth(mesh: &PolyMesh, keep: &[bool], weights: &[f64], threshold: f64) -> Result<(PolyMesh, usize), String> {
    if keep.len() != mesh.verts.len() || weights.len() != mesh.verts.len() {
        return Err("mask: one mask flag and one weight per vertex".into());
    }
    let mut verts: Vec<Vec3> = Vec::new();
    let mut map = vec![usize::MAX; mesh.verts.len()];
    for (i, &p) in mesh.verts.iter().enumerate() {
        if keep[i] {
            map[i] = verts.len();
            verts.push(p);
        }
    }
    // One new vertex per cut edge, keyed by the edge.
    let mut cuts: std::collections::HashMap<(usize, usize), usize> = std::collections::HashMap::new();
    let mut cut = |a: usize, b: usize, verts: &mut Vec<Vec3>| -> (usize, f64) {
        let (w1, w2) = (weights[a], weights[b]);
        let fac = if (w2 - w1).abs() > 0.0 { (threshold - w1) / (w2 - w1) } else { 0.5 };
        let key = crate::mesh::edge_key(a, b);
        let id = *cuts.entry(key).or_insert_with(|| {
            // Blender interpolates from the edge's first vertex to its second.
            let (e0, e1) = key;
            let f = if e0 == a { fac } else { 1.0 - fac };
            verts.push(mesh.verts[e0].lerp(mesh.verts[e1], f));
            verts.len() - 1
        });
        (id, fac)
    };
    let mut full = Vec::new();
    let mut parts = Vec::new();
    let mut changed = 0usize;
    for f in &mesh.faces {
        let n = f.verts.len();
        let inside = f.verts.iter().filter(|&&v| keep[v]).count();
        if inside == n {
            let mut g = f.clone();
            g.verts = f.verts.iter().map(|&v| map[v]).collect();
            full.push(g);
            continue;
        }
        changed += 1;
        if inside == 0 {
            continue;
        }
        let has_uv = f.uvs.len() == n;
        let start = (0..n).find(|&j| !keep[f.verts[j]]).unwrap_or(0);
        let mut run: Vec<(usize, [f32; 2])> = Vec::new();
        for s in 1..=n {
            let j = (start + s) % n;
            let prev = (start + s - 1) % n;
            let (vj, vp) = (f.verts[j], f.verts[prev]);
            let uv = |k: usize| if has_uv { f.uvs[k] } else { [0.0, 0.0] };
            let mix = |a: [f32; 2], b: [f32; 2], t: f64| [a[0] + (b[0] - a[0]) * t as f32, a[1] + (b[1] - a[1]) * t as f32];
            match (keep[vp], keep[vj]) {
                (false, true) => {
                    let (id, fac) = cut(vj, vp, &mut verts);
                    run.clear();
                    run.push((id, mix(uv(j), uv(prev), fac)));
                    run.push((map[vj], uv(j)));
                }
                (true, true) => run.push((map[vj], uv(j))),
                (true, false) => {
                    let (id, fac) = cut(vp, vj, &mut verts);
                    run.push((id, mix(uv(prev), uv(j), fac)));
                    let mut g = f.clone();
                    g.verts = run.iter().map(|c| c.0).collect();
                    g.uvs = if has_uv { run.iter().map(|c| c.1).collect() } else { Vec::new() };
                    parts.push(g);
                    run.clear();
                }
                (false, false) => {}
            }
        }
    }
    if changed == 0 {
        return Ok((mesh.clone(), 0));
    }
    if full.is_empty() && parts.is_empty() {
        return Err("mask: no vertex is in the mask; nothing would be left".into());
    }
    let mut out = mesh.clone();
    out.verts = verts;
    out.faces = full;
    out.faces.extend(parts);
    out.compact_unused_verts();
    if mesh.surface || has_open_edges(&out) {
        crate::surface::mark_surface(&mut out);
    }
    Ok((out, changed))
}

fn has_open_edges(m: &PolyMesh) -> bool {
    let mut count: std::collections::HashMap<(usize, usize), u32> = std::collections::HashMap::new();
    for f in &m.faces {
        let k = f.verts.len();
        for i in 0..k {
            *count.entry(crate::mesh::edge_key(f.verts[i], f.verts[(i + 1) % k])).or_insert(0) += 1;
        }
    }
    count.values().any(|&c| c == 1)
}

// ---------------------------------------------------------------------------------------------
// Vertex Weight Edit / Mix / Proximity
// ---------------------------------------------------------------------------------------------

/// Falloff curve of the Vertex Weight modifiers (`weightvg_do_map` in Blender).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeightFalloff {
    Linear,
    Sharp,
    Smooth,
    Root,
    Sphere,
    Step,
    Random(u64),
}

impl WeightFalloff {
    pub fn parse(s: &str, seed: u64) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "linear" | "none" => Self::Linear,
            "sharp" => Self::Sharp,
            "smooth" => Self::Smooth,
            "root" => Self::Root,
            "sphere" => Self::Sphere,
            "step" | "median_step" => Self::Step,
            "random" => Self::Random(seed),
            o => return Err(format!("unknown falloff_type '{o}' (use linear, sharp, smooth, root, sphere, step or random)")),
        })
    }

    pub fn map(self, x: f64, index: usize) -> f64 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Self::Linear => x,
            Self::Sharp => x * x,
            Self::Smooth => 3.0 * x * x - 2.0 * x * x * x,
            Self::Root => x.sqrt(),
            Self::Sphere => (2.0 * x - x * x).fmax(0.0).sqrt(),
            Self::Step => {
                if x >= 0.5 {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Random(seed) => crate::noise::random(seed as f64 * 65_537.0 + index as f64) * x,
        }
    }
}

/// Options shared by the three Vertex Weight modifiers.
#[derive(Debug, Clone)]
pub struct WeightCommon {
    pub falloff: WeightFalloff,
    pub invert_falloff: bool,
    /// Global influence (Blender "Global Influence" / mask constant).
    pub factor: f64,
    /// Per-vertex influence (a mask vertex group: weights, non-members 0; 1 when absent).
    pub mask: Option<Vec<f64>>,
    /// Vertices that may change (`sel=`, a Marmor extra; all when absent).
    pub only: Option<Vec<bool>>,
    /// Normalize the processed weights to 0..1 (Blender "Normalize Weights").
    pub normalize: bool,
}

impl Default for WeightCommon {
    fn default() -> Self {
        Self { falloff: WeightFalloff::Linear, invert_falloff: false, factor: 1.0, mask: None, only: None, normalize: false }
    }
}

impl WeightCommon {
    fn mapped(&self, x: f64, i: usize) -> f64 {
        let y = self.falloff.map(x, i);
        if self.invert_falloff { 1.0 - y } else { y }
    }
    /// Blender's `weightvg_do_mask`: `org * (1 - f) + new * f`, `f` = factor x mask weight.
    fn mix(&self, old: f64, new: f64, i: usize) -> f64 {
        let m = self.factor * self.mask.as_ref().map_or(1.0, |m| m.get(i).copied().unwrap_or(0.0));
        old * (1.0 - m) + new * m
    }
    fn allowed(&self, i: usize) -> bool {
        self.only.as_ref().is_none_or(|o| o.get(i).copied().unwrap_or(false))
    }
}

/// Blender's `weightvg_update_vg`: `weights` (for `idx`) are optionally normalized to 0..1 over
/// the processed vertices, clamped, then written: a member is updated, or leaves when `remove`
/// is set and the weight is at or below it; a non-member joins when `add` is set and the weight
/// is at or above it. Returns the number of vertices whose weight or membership changed.
fn update_group(g: &mut crate::vgroups::Group, idx: &[usize], weights: &[f64], add: Option<f64>, remove: Option<f64>, normalize: bool) -> usize {
    let (mut lo, mut fac) = (0.0, 1.0);
    if normalize && !weights.is_empty() {
        let lo0 = weights.iter().copied().fold(f64::INFINITY, f64::fmin);
        let hi0 = weights.iter().copied().fold(f64::NEG_INFINITY, f64::fmax);
        if (hi0 - lo0).abs() > f32::EPSILON as f64 {
            lo = lo0;
            fac = 1.0 / (hi0 - lo0);
        }
    }
    let mut changed = 0;
    for (&v, &w0) in idx.iter().zip(weights) {
        let w = if normalize { (w0 - lo) * fac } else { w0 }.clamp(0.0, 1.0);
        let (old_w, old_m) = (g.w[v], g.member[v]);
        if g.member[v] {
            match remove {
                Some(t) if w <= t => g.remove(v),
                _ => g.w[v] = w,
            }
        } else if let Some(t) = add {
            if w >= t {
                g.set(v, w);
            }
        }
        if (g.w[v] - old_w).abs() > 1e-9 || g.member[v] != old_m {
            changed += 1;
        }
    }
    changed
}

/// Options of [`weight_edit`] (Blender's Vertex Weight Edit).
#[derive(Debug, Clone, Default)]
pub struct EditOpts {
    pub common: WeightCommon,
    /// Weight of vertices outside the group.
    pub default_weight: f64,
    /// Add Threshold (`Some` = "Group Add" on).
    pub add: Option<f64>,
    /// Remove Threshold (`Some` = "Group Remove" on).
    pub remove: Option<f64>,
}

/// Blender's Vertex Weight Edit (`MOD_weightvgedit`): every vertex starts from its weight (a
/// non-member from `default_weight`), goes through the falloff map, is mixed back by the
/// influence, normalized if asked, and written by the add / remove rules of
/// [`update_group`]. Returns the number of vertices changed.
pub fn weight_edit(mesh: &mut PolyMesh, name: &str, o: &EditOpts) -> Result<usize, String> {
    let mut g = crate::vgroups::Group::open(mesh, name)?;
    let idx: Vec<usize> = (0..mesh.verts.len()).filter(|&i| o.common.allowed(i)).collect();
    let c = &o.common;
    let map = c.invert_falloff || c.falloff != WeightFalloff::Linear;
    let vals: Vec<f64> = idx
        .iter()
        .map(|&i| {
            let org = if g.member[i] { g.w[i] } else { o.default_weight };
            let new = if map { c.mapped(org, i) } else { org };
            c.mix(org, new, i)
        })
        .collect();
    let changed = update_group(&mut g, &idx, &vals, o.add, o.remove, c.normalize);
    g.write(mesh);
    Ok(changed)
}

/// Mix operation of [`weight_mix`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixMode {
    Set,
    Add,
    Sub,
    Mul,
    Div,
    Diff,
    Avg,
    Min,
    Max,
}

impl MixMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "set" | "replace" => Self::Set,
            "add" => Self::Add,
            "sub" | "subtract" => Self::Sub,
            "mul" | "multiply" => Self::Mul,
            "div" | "divide" => Self::Div,
            "dif" | "diff" | "difference" => Self::Diff,
            "avg" | "average" => Self::Avg,
            "min" | "minimum" => Self::Min,
            "max" | "maximum" => Self::Max,
            o => return Err(format!("unknown mix_mode '{o}' (use set, add, sub, mul, div, diff, avg, min or max)")),
        })
    }
    /// Blender's `mix_weight` (division floors |b| at 1e-6, keeping its sign).
    pub fn apply(self, a: f64, b: f64) -> f64 {
        const FLOOR: f64 = 1e-6;
        match self {
            Self::Set => b,
            Self::Add => a + b,
            Self::Sub => a - b,
            Self::Mul => a * b,
            Self::Div => {
                let b = if b < 0.0 && b > -FLOOR {
                    -FLOOR
                } else if (0.0..FLOOR).contains(&b) {
                    FLOOR
                } else {
                    b
                };
                a / b
            }
            Self::Diff => (a - b).abs(),
            Self::Avg => (a + b) * 0.5,
            Self::Min => a.fmin(b),
            Self::Max => a.fmax(b),
        }
    }
}

/// Which vertices [`weight_mix`] touches (Blender "Vertex Set").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixSet {
    All,
    A,
    B,
    Or,
    And,
}

impl MixSet {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "all" => Self::All,
            "a" => Self::A,
            "b" => Self::B,
            "or" => Self::Or,
            "and" => Self::And,
            o => return Err(format!("unknown mix_set '{o}' (use all, a, b, or, and)")),
        })
    }
}

/// Options of [`weight_mix`] (Blender's Vertex Weight Mix).
#[derive(Debug, Clone)]
pub struct MixOpts {
    pub mode: MixMode,
    pub set: MixSet,
    pub default_a: f64,
    pub default_b: f64,
    /// Use `1 - w` for group A / B (Blender "Invert Weights A / B"; membership unchanged).
    pub invert_a: bool,
    pub invert_b: bool,
    pub factor: f64,
    pub mask: Option<Vec<f64>>,
    pub only: Option<Vec<bool>>,
    /// Normalize the processed weights to 0..1.
    pub normalize: bool,
}

impl Default for MixOpts {
    fn default() -> Self {
        Self {
            mode: MixMode::Set,
            set: MixSet::All,
            default_a: 0.0,
            default_b: 0.0,
            invert_a: false,
            invert_b: false,
            factor: 1.0,
            mask: None,
            only: None,
            normalize: false,
        }
    }
}

/// Blender's Vertex Weight Mix (`MOD_weightvgmix`): on the vertex set chosen by membership,
/// `a = a (op) b` (a non-member reads the group's default), mixed back by the influence; every
/// processed vertex joins group A. Returns the number of vertices processed.
pub fn weight_mix(mesh: &mut PolyMesh, a: &str, b: Option<&str>, o: &MixOpts) -> Result<usize, String> {
    let gb: Option<(Vec<f64>, Vec<bool>)> = match b {
        Some(n) => {
            crate::vgroups::index(mesh, n)?;
            let w = at::point_weights(mesh, n).unwrap_or_default();
            let m = crate::vgroups::members(mesh, n).unwrap_or_default();
            Some((w, m))
        }
        None => None,
    };
    let mut g = crate::vgroups::Group::open(mesh, a)?;
    let n = mesh.verts.len();
    let mut idx = Vec::new();
    let mut vals = Vec::new();
    for i in 0..n {
        if !o.only.as_ref().is_none_or(|s| s.get(i).copied().unwrap_or(false)) {
            continue;
        }
        let in_a = g.member[i];
        let in_b = gb.as_ref().is_some_and(|(_, m)| m[i]);
        let take = match o.set {
            MixSet::All => true,
            MixSet::A => in_a,
            MixSet::B => in_b,
            MixSet::Or => in_a || in_b,
            MixSet::And => in_a && in_b,
        };
        if !take {
            continue;
        }
        let mut x = if in_a { g.w[i] } else { o.default_a };
        if o.invert_a {
            x = 1.0 - x;
        }
        let mut y = if in_b { gb.as_ref().map_or(o.default_b, |(w, _)| w[i]) } else { o.default_b };
        if o.invert_b {
            y = 1.0 - y;
        }
        let m = o.factor * o.mask.as_ref().map_or(1.0, |m| m.get(i).copied().unwrap_or(0.0));
        idx.push(i);
        vals.push(x * (1.0 - m) + o.mode.apply(x, y) * m);
    }
    update_group(&mut g, &idx, &vals, Some(f64::NEG_INFINITY), None, o.normalize);
    g.write(mesh);
    Ok(idx.len())
}

/// What [`weight_proximity`] measures the distance to.
#[derive(Debug, Clone)]
pub enum ProximityTarget {
    /// Blender "Object Distance": one distance for every vertex, between this part's origin and
    /// the target's origin.
    Object { origin: Vec3, target: Vec3 },
    /// Distance from each vertex to a point (Blender's Geometry Distance with no target
    /// geometry: the target object's origin).
    Point(Vec3),
    /// Another part's geometry (Blender "Geometry Distance"): nearest vertex, edge and/or face.
    Geometry { mesh: Box<PolyMesh>, verts: bool, edges: bool, faces: bool },
}

/// Distance from every vertex of `mesh` to the target.
pub fn distances(mesh: &PolyMesh, target: &ProximityTarget) -> Vec<f64> {
    match target {
        ProximityTarget::Object { origin, target } => vec![(*target - *origin).len(); mesh.verts.len()],
        ProximityTarget::Point(c) => mesh.verts.iter().map(|p| (*p - *c).len()).collect(),
        ProximityTarget::Geometry { mesh: t, verts, edges, faces } => {
            let bvh = if *faces { Some(TriBvh::build(t)) } else { None };
            let tedges = if *edges { at::mesh_edges(t) } else { Vec::new() };
            mesh.verts
                .iter()
                .map(|p| {
                    let mut d = f64::INFINITY;
                    if *verts {
                        for q in &t.verts {
                            d = d.fmin((*q - *p).len());
                        }
                    }
                    for &(a, b) in &tedges {
                        let (a, b) = (t.verts[a], t.verts[b]);
                        let ab = b - a;
                        let l2 = ab.len_sq();
                        let s = if l2 > 1e-300 { ((*p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
                        d = d.fmin((a + ab * s - *p).len());
                    }
                    if let Some(h) = bvh.as_ref().and_then(|b| b.closest_point(*p)) {
                        d = d.fmin(h.dist);
                    }
                    d
                })
                .collect()
        }
    }
}

/// Blender's distance map (`do_map` in `MOD_weightvgproximity`): `lo` -> 0, `hi` -> 1, clamped;
/// `lo > hi` inverts; `lo == hi` is a step at `hi`.
pub fn proximity_map(d: f64, lo: f64, hi: f64) -> f64 {
    if hi == lo {
        if d >= hi { 1.0 } else { 0.0 }
    } else if hi > lo {
        if d >= hi {
            1.0
        } else if d <= lo {
            0.0
        } else {
            (d - lo) / (hi - lo)
        }
    } else if d <= hi {
        1.0
    } else if d >= lo {
        0.0
    } else {
        (d - lo) / (hi - lo)
    }
}

/// Blender's Vertex Weight Proximity: only the group's members change. The distance maps by
/// [`proximity_map`], then through the falloff, then is mixed with the old weight by the
/// influence (and normalized when asked). Returns the distances' range over the members.
pub fn weight_proximity(mesh: &mut PolyMesh, name: &str, target: &ProximityTarget, lo: f64, hi: f64, c: &WeightCommon) -> Result<(f64, f64), String> {
    let d = distances(mesh, target);
    crate::vgroups::index(mesh, name)?;
    let mut g = crate::vgroups::Group::read(mesh, name)?;
    let idx: Vec<usize> = (0..mesh.verts.len()).filter(|&i| g.member[i] && c.allowed(i) && d[i].is_finite()).collect();
    let mut range = (f64::INFINITY, f64::NEG_INFINITY);
    let map = c.invert_falloff || c.falloff != WeightFalloff::Linear;
    let vals: Vec<f64> = idx
        .iter()
        .map(|&i| {
            range = (range.0.fmin(d[i]), range.1.fmax(d[i]));
            let t = proximity_map(d[i], lo, hi);
            let new = if map { c.mapped(t, i) } else { t };
            c.mix(g.w[i], new, i)
        })
        .collect();
    update_group(&mut g, &idx, &vals, None, None, c.normalize);
    g.write(mesh);
    Ok(range)
}

// ---------------------------------------------------------------------------------------------
// Data Transfer
// ---------------------------------------------------------------------------------------------

/// How Data Transfer matches target elements to source elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mapping {
    /// Same index (the meshes must have the same element counts).
    Topology,
    /// Nearest source element (vertex, edge midpoint, face, corner of the nearest face).
    Nearest,
    /// Interpolated at the nearest point of the source surface.
    NearestFaceInterpolated,
}

impl Mapping {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "topology" => Self::Topology,
            "nearest" => Self::Nearest,
            "nearest_face_interpolated" | "interpolated" | "polyinterp_nearest" => Self::NearestFaceInterpolated,
            o => return Err(format!("unknown mapping '{o}' (use \"nearest\", \"nearest_face_interpolated\" or \"topology\")")),
        })
    }
}

/// A face and its corner weights.
type Landing = (usize, smallvec::SmallVec<[(usize, f64); 4]>);

/// Where on the source a target point lands: face and corner weights.
fn locate(src: &PolyMesh, bvh: &TriBvh, p: Vec3) -> Option<Landing> {
    let hit = bvh.closest_point(p)?;
    let (_, w) = at::face_weights(src, hit.face_idx, Vec3::ZERO, hit.point);
    Some((hit.face_idx, w))
}

fn nearest_vertex(src: &PolyMesh, p: Vec3) -> Option<usize> {
    src.verts.iter().enumerate().min_by(|a, b| (*a.1 - p).len_sq().total_cmp(&(*b.1 - p).len_sq())).map(|x| x.0)
}

/// Copy one source layer onto `dst` under `mapping`. Returns an error for a topology mapping
/// on different element counts.
fn transfer_layer(src: &PolyMesh, l: &Layer, dst: &PolyMesh, mapping: Mapping, bvh: &TriBvh) -> Result<Vec<f32>, String> {
    let c = l.comps();
    let n_dst = at::domain_len(dst, l.domain);
    if mapping == Mapping::Topology {
        let n_src = at::domain_len(src, l.domain);
        if n_src != n_dst {
            return Err(format!(
                "mapping=\"topology\" needs the same number of {}s ({} on the source, {} here)",
                l.domain.name(),
                n_src,
                n_dst
            ));
        }
        return Ok(l.data.clone());
    }
    let blend = l.ty.blends() && mapping == Mapping::NearestFaceInterpolated;
    let pick = |vals: &mut Vec<f32>, w: &[(usize, f64)], idx: &dyn Fn(usize) -> usize| {
        if blend {
            let mut acc = [0f64; 4];
            for &(k, wk) in w {
                let s = l.get(idx(k));
                for j in 0..c {
                    acc[j] += s[j] as f64 * wk;
                }
            }
            vals.extend(acc[..c].iter().map(|&x| x as f32));
        } else {
            let k = w.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0).unwrap_or(0);
            vals.extend_from_slice(l.get(idx(k)));
        }
    };
    let mut vals: Vec<f32> = Vec::with_capacity(n_dst * c);
    match l.domain {
        Domain::Point => {
            for p in &dst.verts {
                if mapping == Mapping::Nearest {
                    match nearest_vertex(src, *p) {
                        Some(v) => vals.extend_from_slice(l.get(v)),
                        None => vals.extend(std::iter::repeat_n(0.0, c)),
                    }
                    continue;
                }
                match locate(src, bvh, *p) {
                    Some((fi, w)) => pick(&mut vals, &w, &|k| src.faces[fi].verts[k]),
                    None => vals.extend(std::iter::repeat_n(0.0, c)),
                }
            }
        }
        Domain::Face => {
            for fi in 0..dst.faces.len() {
                match bvh.closest_point(dst.face_centroid(fi)) {
                    Some(h) => vals.extend_from_slice(l.get(h.face_idx)),
                    None => vals.extend(std::iter::repeat_n(0.0, c)),
                }
            }
        }
        Domain::Corner => {
            let off = at::corner_offsets(src);
            for f in &dst.faces {
                for &v in &f.verts {
                    match locate(src, bvh, dst.verts[v]) {
                        Some((sf, w)) => pick(&mut vals, &w, &|k| off[sf] + k),
                        None => vals.extend(std::iter::repeat_n(0.0, c)),
                    }
                }
            }
        }
        Domain::Edge => {
            let se = at::mesh_edges(src);
            let sidx = at::edge_index(&se);
            for (a, b) in at::mesh_edges(dst) {
                let m = (dst.verts[a] + dst.verts[b]) * 0.5;
                // The nearest source edge among the edges of the nearest face.
                let best = bvh.closest_point(m).and_then(|h| {
                    let f = &src.faces[h.face_idx];
                    let k = f.verts.len();
                    (0..k)
                        .map(|i| crate::mesh::edge_key(f.verts[i], f.verts[(i + 1) % k]))
                        .min_by(|x, y| {
                            let dx = ((src.verts[x.0] + src.verts[x.1]) * 0.5 - m).len_sq();
                            let dy = ((src.verts[y.0] + src.verts[y.1]) * 0.5 - m).len_sq();
                            dx.total_cmp(&dy)
                        })
                        .and_then(|e| sidx.get(&e).copied())
                });
                match best {
                    Some(e) => vals.extend_from_slice(l.get(e)),
                    None => vals.extend(std::iter::repeat_n(0.0, c)),
                }
            }
        }
    }
    Ok(vals)
}

/// Blender's Data Transfer: copy the source's layers (those `want` accepts) onto `dst`, matched
/// by `mapping`. Existing layers of the same name are overwritten (domain and type must match).
/// Returns the names copied.
pub fn data_transfer(src: &PolyMesh, dst: &mut PolyMesh, want: &dyn Fn(&Layer) -> bool, mapping: Mapping) -> Result<Vec<String>, String> {
    if src.faces.is_empty() {
        return Err("the source has no faces".into());
    }
    let bvh = TriBvh::build(src);
    let mut names = Vec::new();
    let picked: Vec<Layer> = at::layers(src).iter().filter(|l| want(l)).cloned().collect();
    for l in &picked {
        let vals = transfer_layer(src, l, dst, mapping, &bvh)?;
        let li = at::ensure_layer(dst, &l.name, l.domain, l.ty, l.role)?;
        dst.attrs.layers[li].data = vals;
        if l.role != at::Role::Members {
            names.push(l.name.clone());
        }
    }
    Ok(names)
}

/// Face-corner UVs of `src` (`Face::uvs`) interpolated onto every corner of `dst`. Faces of
/// `src` without UVs give none. Returns how many target faces got UVs.
pub fn transfer_uvs(src: &PolyMesh, dst: &mut PolyMesh, mapping: Mapping) -> Result<usize, String> {
    if mapping == Mapping::Topology {
        if src.faces.len() != dst.faces.len() || src.faces.iter().zip(&dst.faces).any(|(a, b)| a.verts.len() != b.verts.len()) {
            return Err("mapping=\"topology\" needs the same faces on both parts".into());
        }
        let mut n = 0;
        for (a, b) in src.faces.iter().zip(dst.faces.iter_mut()) {
            b.uvs = a.uvs.clone();
            n += (!b.uvs.is_empty()) as usize;
        }
        return Ok(n);
    }
    let bvh = TriBvh::build(src);
    let mut n = 0;
    let verts = dst.verts.clone();
    for f in &mut dst.faces {
        let mut uvs = Vec::with_capacity(f.verts.len());
        for &v in &f.verts {
            let Some((sf, w)) = locate(src, &bvh, verts[v]) else { break };
            let su = &src.faces[sf].uvs;
            if su.len() != src.faces[sf].verts.len() {
                break;
            }
            let uv = if mapping == Mapping::Nearest {
                let k = w.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0).unwrap_or(0);
                su[k]
            } else {
                let mut acc = [0f64; 2];
                for &(k, wk) in &w {
                    acc[0] += su[k][0] as f64 * wk;
                    acc[1] += su[k][1] as f64 * wk;
                }
                [acc[0] as f32, acc[1] as f32]
            };
            uvs.push(uv);
        }
        if uvs.len() == f.verts.len() {
            f.uvs = uvs;
            n += 1;
        }
    }
    Ok(n)
}

/// Shorthand used by the language: a float point layer marked as a vertex group.
pub fn is_vertex_group(l: &Layer) -> bool {
    (l.role == Role::VertexGroup && l.domain == Domain::Point && l.ty == AttrType::Float) || l.role == Role::Members
}

/// Colour layers (any domain).
pub fn is_color(l: &Layer) -> bool {
    l.ty == AttrType::Color
}
