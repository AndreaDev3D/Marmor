//! Sculpt mask filters: Blender 5.1's Mask Filter operator (`SCULPT_OT_mask_filter`,
//! `editors/sculpt_paint/mesh/sculpt_filter_mask.cc`) on the float point layer `sculpt_mask`.
//!
//! - Smooth: each vertex moves halfway to the average of its neighbours, clamped to 0..1.
//! - Sharpen: the neighbour average's difference halved and added, plus 0.05 away from 0.5.
//! - Grow / Shrink: the largest / smallest of the vertex and its neighbours.
//! - Increase / Decrease Contrast: `gain * m + offset` with Blender's 0.1 contrast, clamped.
//!
//! Smooth, sharpen, grow and shrink read the mask of the previous iteration for every vertex
//! (all new values are computed before any is written), as Blender's node-wise pass does. The
//! neighbours are Blender's (`append_neighbors_to_vector`): for each face around the vertex in
//! face order, the corners before and after it, each vertex once. Arithmetic is single precision
//! like Blender's, in the same order.

use crate::fmath::Fmath;
use crate::mesh::PolyMesh;

/// The filter types of Blender's Mask Filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskFilter {
    Smooth,
    Sharpen,
    Grow,
    Shrink,
    ContrastIncrease,
    ContrastDecrease,
}

impl MaskFilter {
    /// Blender's enum names, lower case (`smooth`, `sharpen`, `grow`, `shrink`,
    /// `contrast_increase`, `contrast_decrease`).
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "smooth" => Self::Smooth,
            "sharpen" => Self::Sharpen,
            "grow" => Self::Grow,
            "shrink" => Self::Shrink,
            "contrast_increase" | "increase_contrast" => Self::ContrastIncrease,
            "contrast_decrease" | "decrease_contrast" => Self::ContrastDecrease,
            o => {
                return Err(format!(
                    "mask filter type is smooth, sharpen, grow, shrink, contrast_increase or contrast_decrease (got '{o}')"
                ))
            }
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Smooth => "smooth",
            Self::Sharpen => "sharpen",
            Self::Grow => "grow",
            Self::Shrink => "shrink",
            Self::ContrastIncrease => "contrast_increase",
            Self::ContrastDecrease => "contrast_decrease",
        }
    }
}

/// Blender's Auto Iteration Count: one iteration per 50,000 vertices, plus one.
pub fn auto_iterations(vert_count: usize) -> usize {
    (vert_count as f32 / 50000.0f32) as usize + 1
}

/// Each vertex's neighbours in Blender's order (see the module notes).
pub fn vert_neighbors(mesh: &PolyMesh) -> Vec<Vec<usize>> {
    let n = mesh.verts.len();
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    // vert_to_face: faces in ascending order; per face the corner of the vertex.
    for f in &mesh.faces {
        let k = f.verts.len();
        for c in 0..k {
            let v = f.verts[c];
            if v >= n {
                continue;
            }
            // face_find_adjacent_verts: (previous corner, next corner).
            for nb in [f.verts[(c + k - 1) % k], f.verts[(c + 1) % k]] {
                if !out[v].contains(&nb) {
                    out[v].push(nb);
                }
            }
        }
    }
    out
}

/// Blender's `calc_average` in single precision (each term scaled by 1/count, then summed).
fn average(mask: &[f32], nbs: &[usize]) -> f32 {
    let factor = if nbs.is_empty() { 0.0f32 } else { 1.0f32 / nbs.len() as f32 };
    let mut r = 0.0f32;
    for &i in nbs {
        r += mask[i] * factor;
    }
    r
}

/// Apply `kind` `iterations` times to `mask` (one value per vertex of `mesh`).
pub fn apply(mesh: &PolyMesh, mask: &mut [f32], kind: MaskFilter, iterations: usize) {
    let nbs = match kind {
        MaskFilter::ContrastIncrease | MaskFilter::ContrastDecrease => Vec::new(),
        _ => vert_neighbors(mesh),
    };
    let mut new = vec![0.0f32; mask.len()];
    for _ in 0..iterations {
        match kind {
            MaskFilter::Smooth => {
                for (v, nv) in new.iter_mut().enumerate() {
                    let avg = average(mask, &nbs[v]);
                    let m = mask[v] + (avg - mask[v]) * 0.5f32;
                    *nv = m.clamp(0.0, 1.0);
                }
            }
            MaskFilter::Sharpen => {
                for (v, nv) in new.iter_mut().enumerate() {
                    let val = average(mask, &nbs[v]) - mask[v];
                    let mut m = mask[v];
                    if m > 0.5f32 {
                        m += 0.05f32;
                    } else {
                        m -= 0.05f32;
                    }
                    m += val / 2.0f32;
                    *nv = m.clamp(0.0, 1.0);
                }
            }
            MaskFilter::Grow | MaskFilter::Shrink => {
                let grow = kind == MaskFilter::Grow;
                for (v, nv) in new.iter_mut().enumerate() {
                    let mut m = mask[v];
                    for &nb in &nbs[v] {
                        m = if grow { mask[nb].fmax(m) } else { mask[nb].fmin(m) };
                    }
                    *nv = m;
                }
            }
            MaskFilter::ContrastIncrease | MaskFilter::ContrastDecrease => {
                let (gain, offset) = contrast(kind == MaskFilter::ContrastIncrease);
                for m in mask.iter_mut() {
                    *m = (gain * *m + offset).clamp(0.0, 1.0);
                }
                continue;
            }
        }
        mask.copy_from_slice(&new);
    }
}

/// Gain and offset of Blender's contrast filters (contrast 0.1 / -0.1).
fn contrast(increase: bool) -> (f32, f32) {
    if increase {
        let contrast = 0.1f32;
        let delta = contrast * 0.5f32;
        let gain = 1.0f32 / (1.0f32 - contrast);
        (gain, gain * -delta)
    } else {
        let contrast = -0.1f32;
        let delta = contrast * 0.5f32;
        let gain = 1.0f32 - contrast;
        (gain, gain * -delta)
    }
}
