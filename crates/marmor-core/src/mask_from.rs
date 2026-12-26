//! Blender 5.1's Mask From Cavity and Mask From Boundary (`SCULPT_OT_mask_from_cavity`,
//! `SCULPT_OT_mask_from_boundary`, `editors/sculpt_paint/mesh/sculpt_ops.cc`) on the float point
//! layer `sculpt_mask`. Mask From Cavity took the place of the older Dirty Mask.
//!
//! Both build a new mask from Blender's auto-masking (`sculpt_automasking.cc`) and mix it into
//! the old one: Mix keeps the new value, Multiply / Divide / Add / Subtract combine it with the
//! old one (Divide gives 0 where the new value is at most 1e-5), the result is clamped to 0..1,
//! then the mask moves towards it by `mix_factor` (`m += (new - m) * mix_factor`, not clamped
//! again, as Blender).
//!
//! Cavity (`calc_blurred_cavity_mesh`): a breadth-first walk from each vertex over `blur_steps
//! + 1` rings of neighbours (Blender's neighbour order) averages the positions of everything
//! reached and, separately, the positions and normals of the rings before the last; the cavity
//! is the offset between the two averages along the averaged normal, divided by the mean
//! distance from the vertex, mapped by `factor * 50` around 0.5 and clamped. Invert flips it,
//! `curve` (Blender's Custom Curve) remaps it. Vertex normals are Blender's
//! (`Mesh::vert_normals_true`). Boundary (`init_boundary_masking_mesh`): vertices on an open
//! edge (Mesh) or between face sets (Face Sets) and those up to `propagation_steps - 1` rings
//! away get `(1 - d / steps)^2`.
//!
//! Arithmetic is single precision in Blender's order. Vertices that belong to no face keep
//! their mask (Blender's sculpt nodes hold only vertices of faces).

use crate::laplacian_blender::{add3, dot3, f3, sub3, F3};
use crate::mask_filter::vert_neighbors;
use crate::mesh::{edge_key, PolyMesh};
use crate::sculpt_pressure::CurveMap;
use crate::hash::HashMap;
use std::collections::VecDeque;

/// How the new mask combines with the old one (Blender's `mix_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixMode {
    Mix,
    Multiply,
    Divide,
    Add,
    Subtract,
}

impl MixMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "mix" => Self::Mix,
            "multiply" => Self::Multiply,
            "divide" => Self::Divide,
            "add" => Self::Add,
            "subtract" => Self::Subtract,
            o => return Err(format!("mix_mode is mix, multiply, divide, add or subtract (got '{o}')")),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Mix => "mix",
            Self::Multiply => "multiply",
            Self::Divide => "divide",
            Self::Add => "add",
            Self::Subtract => "subtract",
        }
    }
}

/// Mask From Cavity's settings (Blender's operator properties; defaults as Blender's).
#[derive(Debug, Clone)]
pub struct CavityOpts {
    pub mix_mode: MixMode,
    /// 0..5, default 1.
    pub mix_factor: f32,
    /// The contrast of the cavity mask, 0..5, default 0.5.
    pub factor: f32,
    /// 0..25, default 2.
    pub blur_steps: usize,
    pub invert: bool,
    /// Custom Curve (`use_curve`): Blender's `automasking_cavity_curve_op`.
    pub curve: Option<CurveMap>,
}

impl Default for CavityOpts {
    fn default() -> Self {
        CavityOpts { mix_mode: MixMode::Mix, mix_factor: 1.0, factor: 0.5, blur_steps: 2, invert: false, curve: None }
    }
}

/// Mask From Boundary's boundary type (Blender's `boundary_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryMode {
    /// Open edges of the mesh.
    Mesh,
    /// Edges between face sets.
    FaceSets,
}

impl BoundaryMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "mesh" => Self::Mesh,
            "face_sets" | "face_set" => Self::FaceSets,
            o => return Err(format!("boundary_mode is mesh or face_sets (got '{o}')")),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Mesh => "mesh",
            Self::FaceSets => "face_sets",
        }
    }
}

/// Mask From Boundary's settings (defaults as Blender's).
#[derive(Debug, Clone, Copy)]
pub struct BoundaryOpts {
    pub mix_mode: MixMode,
    pub mix_factor: f32,
    pub mode: BoundaryMode,
    /// 1..20, default 1.
    pub propagation_steps: usize,
}

impl Default for BoundaryOpts {
    fn default() -> Self {
        BoundaryOpts { mix_mode: MixMode::Mix, mix_factor: 1.0, mode: BoundaryMode::Mesh, propagation_steps: 1 }
    }
}

/// Vertices that belong to a face.
fn in_faces(mesh: &PolyMesh) -> Vec<bool> {
    let mut out = vec![false; mesh.verts.len()];
    for f in &mesh.faces {
        for &v in &f.verts {
            if v < out.len() {
                out[v] = true;
            }
        }
    }
    out
}

/// `calc_new_masks`, `clamp_mask` and `mix_new_masks` on the vertices that belong to a face.
fn apply(mesh: &PolyMesh, mask: &mut [f32], new: &[f32], mode: MixMode, mix_factor: f32) {
    let used = in_faces(mesh);
    for v in 0..mask.len().min(new.len()) {
        if !used[v] {
            continue;
        }
        let (old, n) = (mask[v], new[v]);
        let m = match mode {
            MixMode::Mix => n,
            MixMode::Multiply => old * n,
            MixMode::Divide => {
                if n > 0.00001 {
                    old / n
                } else {
                    0.0
                }
            }
            MixMode::Add => old + n,
            MixMode::Subtract => old - n,
        };
        let m = m.clamp(0.0, 1.0);
        // The factor: `fill_factor_from_hide` (1) scaled by the mix factor.
        mask[v] = old + (m - old) * mix_factor;
    }
}

/// `calc_cavity_factor`.
fn cavity_factor(f: f32, contrast: f32, inverted: bool) -> f32 {
    let sign = if f < 0.0 { -1.0f32 } else { 1.0 };
    let f = f.abs() * contrast * 50.0;
    let f = (f * sign * 0.5 + 0.5).clamp(0.0, 1.0);
    if inverted {
        1.0 - f
    } else {
        f
    }
}

/// `math::normalize` in float (divides by the length; tiny vectors become zero).
fn normalize(a: F3) -> F3 {
    let d = dot3(a, a);
    if d > 1.0e-35 {
        let l = d.sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    } else {
        [0.0; 3]
    }
}

/// Blender's cavity auto-masking factor of every vertex (`calc_blurred_cavity_mesh` and
/// `calc_cavity_factor`), before the custom curve.
pub fn cavity_factors(mesh: &PolyMesh, contrast: f32, blur_steps: usize, inverted: bool) -> Vec<f32> {
    let n = mesh.verts.len();
    let p: Vec<F3> = mesh.verts.iter().map(|&v| f3(v)).collect();
    let nor: Vec<F3> = crate::displace_blender::vert_normals_true(mesh).into_iter().map(f3).collect();
    let nbs = vert_neighbors(mesh);
    let num_steps = blur_steps + 1;
    let mut out = vec![0.0f32; n];
    let mut seen = vec![usize::MAX; n];
    let mut queue: VecDeque<(usize, usize)> = VecDeque::new();
    for vert in 0..n {
        let start = p[vert];
        let (mut all_pos, mut all_dist, mut all_count) = ([0.0f32; 3], 0.0f32, 0usize);
        let (mut in_pos, mut in_nor, mut in_count) = ([0.0f32; 3], [0.0f32; 3], 0usize);
        seen[vert] = vert;
        queue.clear();
        queue.push_back((vert, 0));
        while let Some((cur, depth)) = queue.pop_front() {
            let pos = p[cur];
            let d = sub3(pos, start);
            let dist = dot3(d, d).sqrt();
            all_pos = add3(all_pos, pos);
            all_dist += dist;
            all_count += 1;
            if depth < num_steps {
                in_pos = add3(in_pos, pos);
                in_nor = add3(in_nor, nor[cur]);
                in_count += 1;
            }
            if depth >= num_steps {
                continue;
            }
            for &nb in &nbs[cur] {
                if seen[nb] == vert {
                    continue;
                }
                seen[nb] = vert;
                queue.push_back((nb, depth + 1));
            }
        }
        // `position /= float(count)` divides each component.
        let c = all_count as f32;
        let all_pos = [all_pos[0] / c, all_pos[1] / c, all_pos[2] / c];
        let all_dist = all_dist / c;
        let c = in_count as f32;
        let in_pos = [in_pos[0] / c, in_pos[1] / c, in_pos[2] / c];
        let mut normal = normalize(in_nor);
        if dot3(normal, normal) == 0.0 {
            normal = nor[vert];
        }
        let vec = sub3(all_pos, in_pos);
        let dt = dot3(vec, normal);
        let factor_sum = if all_dist == 0.0 { 0.0 } else { dt / all_dist };
        out[vert] = cavity_factor(factor_sum, contrast, inverted);
    }
    out
}

/// Mask From Cavity on `mask` (one value per vertex).
pub fn mask_from_cavity(mesh: &PolyMesh, mask: &mut [f32], o: &CavityOpts) {
    let mut new = cavity_factors(mesh, o.factor, o.blur_steps, o.invert);
    if let Some(curve) = &o.curve {
        // `process_cavity_factor`.
        for f in &mut new {
            let x = if o.invert { 1.0 - *f } else { *f };
            let y = curve.eval(f64::from(x)) as f32;
            *f = if o.invert { 1.0 - y } else { y };
        }
    }
    // Blender's `new_mask` starts at 1 and is multiplied by the factor: the factor itself.
    apply(mesh, mask, &new, o.mix_mode, o.mix_factor);
}

/// The boundary auto-masking factor of every vertex (`init_boundary_masking_mesh`): 1 away from
/// the boundary, `1 - (1 - d / steps)^2` within `steps` rings of it (0 on it). `face_sets` is
/// read by [`BoundaryMode::FaceSets`] (none: no vertex is between face sets).
pub fn boundary_factors(mesh: &PolyMesh, mode: BoundaryMode, steps: usize, face_sets: Option<&[i32]>) -> Vec<f32> {
    const INF: usize = usize::MAX;
    let n = mesh.verts.len();
    let mut dist = vec![INF; n];
    match mode {
        BoundaryMode::Mesh => {
            // Edges used by fewer than two face corners.
            let mut count: HashMap<(usize, usize), u32> = HashMap::default();
            for f in &mesh.faces {
                let k = f.verts.len();
                for i in 0..k {
                    *count.entry(edge_key(f.verts[i], f.verts[(i + 1) % k])).or_insert(0) += 1;
                }
            }
            for ((a, b), c) in count {
                if c < 2 {
                    dist[a] = 0;
                    dist[b] = 0;
                }
            }
        }
        BoundaryMode::FaceSets => {
            if let Some(sets) = face_sets {
                let mut first: Vec<Option<i32>> = vec![None; n];
                for (fi, f) in mesh.faces.iter().enumerate() {
                    for &v in &f.verts {
                        match first[v] {
                            None => first[v] = Some(sets[fi]),
                            Some(s) if s != sets[fi] => dist[v] = 0,
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    let nbs = vert_neighbors(mesh);
    for it in 0..steps {
        for v in 0..n {
            if dist[v] != INF {
                continue;
            }
            if nbs[v].iter().any(|&u| dist[u] == it) {
                dist[v] = it + 1;
            }
        }
    }
    dist.iter()
        .map(|&d| {
            if d == INF {
                1.0
            } else {
                let p = 1.0f32 - (d as f32 / steps as f32);
                1.0 - p * p
            }
        })
        .collect()
}

/// Mask From Boundary on `mask` (one value per vertex); `face_sets` as [`boundary_factors`].
pub fn mask_from_boundary(mesh: &PolyMesh, mask: &mut [f32], o: &BoundaryOpts, face_sets: Option<&[i32]>) {
    let steps = o.propagation_steps.max(1);
    // The auto-masking factor, inverted (`invert_automask`).
    let new: Vec<f32> = boundary_factors(mesh, o.mode, steps, face_sets).into_iter().map(|f| 1.0 - f).collect();
    apply(mesh, mask, &new, o.mix_mode, o.mix_factor);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cavity_factor_maps_around_one_half() {
        assert_eq!(cavity_factor(0.0, 0.5, false), 0.5);
        assert_eq!(cavity_factor(0.015625, 0.5, false), 0.6953125);
        assert_eq!(cavity_factor(-0.015625, 0.5, false), 0.3046875);
        assert_eq!(cavity_factor(1.0, 0.5, false), 1.0);
        assert_eq!(cavity_factor(1.0, 0.5, true), 0.0);
    }
}
