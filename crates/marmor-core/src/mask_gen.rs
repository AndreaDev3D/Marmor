//! Blender 5.1's mask generators that read no brush: Mask by Color (`sculpt_ops.cc`) and Init
//! Mask (`sculpt_mask_init.cc`: random per vertex, per face set, per loose part), ported in
//! `f32` as Blender computes them. The mask is the float point layer `sculpt_mask`.

use crate::mesh::PolyMesh;
use std::collections::VecDeque;

/// Blender's `MASK_BY_COLOR_SLOPE`.
const SLOPE: f32 = 0.25;

/// Mask by Color settings (Blender's defaults: threshold 0.35, the rest off).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorOpts {
    pub threshold: f32,
    pub contiguous: bool,
    pub invert: bool,
    pub preserve_previous_mask: bool,
}

impl Default for ColorOpts {
    fn default() -> Self {
        Self { threshold: 0.35, contiguous: false, invert: false, preserve_previous_mask: false }
    }
}

/// Blender's `color_delta_get`.
fn color_delta(a: [f32; 3], b: [f32; 3], threshold: f32, invert: bool) -> f32 {
    let mut len = color_len(a, b);
    if len < threshold - SLOPE {
        len = 1.0;
    } else if len >= threshold {
        len = 0.0;
    } else {
        len = (-len + threshold) / SLOPE;
    }
    if invert {
        1.0 - len
    } else {
        len
    }
}

/// The colour distance normalised to 0..1 (`|a - b| / sqrt(3)`).
fn color_len(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / 1.732_050_8_f32
}

/// Blender's `final_mask_get`.
fn final_mask(current: f32, new: f32, invert: bool, preserve: bool) -> f32 {
    if preserve {
        if invert {
            return if new < current { new } else { current };
        }
        return if current < new { new } else { current };
    }
    new
}

/// Mask by Color: `colors` are the scene-linear RGB of every vertex (Blender reads the active
/// colour attribute on the point domain), `active` the vertex under the cursor. Writes `mask`.
/// Contiguous fills out from `active` through the vertices whose colour is within the threshold
/// (Blender's flood fill does not mark the start vertex visited, so it gets its value only when
/// a neighbour within the threshold reaches it again).
pub fn mask_by_color(mesh: &PolyMesh, mask: &mut [f32], colors: &[[f32; 3]], active: usize, o: &ColorOpts) {
    let n = mesh.verts.len();
    if active >= n || colors.len() != n || mask.len() != n {
        return;
    }
    let ac = colors[active];
    if o.contiguous {
        let nbrs = crate::mask_filter::vert_neighbors(mesh);
        let mut new = vec![if o.invert { 1.0f32 } else { 0.0 }; n];
        let mut visited = vec![false; n];
        let mut queue = VecDeque::from([active]);
        while let Some(v) = queue.pop_front() {
            for &nb in &nbrs[v] {
                if visited[nb] {
                    continue;
                }
                visited[nb] = true;
                new[nb] = color_delta(colors[nb], ac, o.threshold, o.invert);
                if color_len(colors[nb], ac) <= o.threshold {
                    queue.push_back(nb);
                }
            }
        }
        for v in 0..n {
            mask[v] = final_mask(mask[v], new[v], o.invert, o.preserve_previous_mask);
        }
    } else {
        for v in 0..n {
            let new = color_delta(ac, colors[v], o.threshold, o.invert);
            mask[v] = final_mask(mask[v], new, o.invert, o.preserve_previous_mask);
        }
    }
}

/// The scene-linear point colours Blender's Mask by Color reads from a colour layer stored as
/// display sRGB (`data`, 4 floats per element): converted per element, then (corner layers)
/// averaged onto the vertices as Blender's attribute domain interpolation does.
pub fn linear_point_colors(mesh: &PolyMesh, data: &[f32], corner: bool) -> Vec<[f32; 3]> {
    let lin = |k: usize| -> [f32; 3] {
        let c = data.get(k * 4..k * 4 + 3).unwrap_or(&[1.0, 1.0, 1.0]);
        [crate::export::srgb_to_linear(c[0]), crate::export::srgb_to_linear(c[1]), crate::export::srgb_to_linear(c[2])]
    };
    let n = mesh.verts.len();
    if !corner {
        return (0..n).map(lin).collect();
    }
    let mut sum = vec![[0.0f32; 3]; n];
    let mut cnt = vec![0u32; n];
    let mut k = 0usize;
    for f in &mesh.faces {
        for &v in &f.verts {
            let c = lin(k);
            for i in 0..3 {
                sum[v][i] += c[i];
            }
            cnt[v] += 1;
            k += 1;
        }
    }
    (0..n)
        .map(|v| {
            if cnt[v] == 0 {
                return [0.0; 3];
            }
            let w = 1.0 / cnt[v] as f32;
            [sum[v][0] * w, sum[v][1] * w, sum[v][2] * w]
        })
        .collect()
}

/// Init Mask mode (Blender's `mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitMode {
    RandomPerVertex,
    RandomPerFaceSet,
    RandomPerLoosePart,
}

impl InitMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "random_per_vertex" | "vertex" | "per_vertex" => Self::RandomPerVertex,
            "random_per_face_set" | "face_set" | "per_face_set" => Self::RandomPerFaceSet,
            "random_per_loose_part" | "loose_part" | "per_loose_part" => Self::RandomPerLoosePart,
            o => return Err(format!("mask_init mode is random_per_vertex, random_per_face_set or random_per_loose_part (got '{o}')")),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::RandomPerVertex => "random_per_vertex",
            Self::RandomPerFaceSet => "random_per_face_set",
            Self::RandomPerLoosePart => "random_per_loose_part",
        }
    }
}

/// Blender's `BLI_hash_int_2d(k, 0)` (Bob Jenkins' `final` mix).
pub fn hash_int(k: u32) -> u32 {
    let rot = |x: u32, r: u32| x.rotate_left(r);
    let init = 0xdead_beef_u32.wrapping_add((2 << 2) + 13);
    let (mut a, mut b, mut c) = (init, init, init);
    a = a.wrapping_add(k);
    c ^= b;
    c = c.wrapping_sub(rot(b, 14));
    a ^= c;
    a = a.wrapping_sub(rot(c, 11));
    b ^= a;
    b = b.wrapping_sub(rot(a, 25));
    c ^= b;
    c = c.wrapping_sub(rot(b, 16));
    a ^= c;
    a = a.wrapping_sub(rot(c, 4));
    b ^= a;
    b = b.wrapping_sub(rot(a, 14));
    c ^= b;
    c = c.wrapping_sub(rot(b, 24));
    c
}

/// Blender's `BLI_hash_int_01`: the hash as a float in 0..1.
pub fn hash_int_01(k: u32) -> f32 {
    hash_int(k) as f32 * (1.0f32 / u32::MAX as f32)
}

/// Init Mask: a value per vertex from the hash of its key plus `seed` (Blender takes the whole
/// seconds of its clock as the seed; here it is given). Keys: the vertex index, the largest face
/// set of the vertex's faces (`face_sets` `None`: Blender's missing layer, every face in set 1),
/// or the vertex's loose part (numbered by first vertex, as a byte; 0 for every vertex when the
/// part is one piece).
pub fn mask_init(mesh: &PolyMesh, mode: InitMode, seed: i32, face_sets: Option<&[i32]>) -> Vec<f32> {
    let n = mesh.verts.len();
    let key = |k: i32| hash_int_01(k.wrapping_add(seed) as u32);
    match mode {
        InitMode::RandomPerVertex => (0..n).map(|v| key(v as i32)).collect(),
        InitMode::RandomPerFaceSet => {
            // face_set_none_id (0) is the start, as Blender's vert_face_set_get.
            let mut best = vec![0i32; n];
            for (fi, f) in mesh.faces.iter().enumerate() {
                let s = face_sets.and_then(|s| s.get(fi).copied()).unwrap_or(1);
                for &v in &f.verts {
                    if s > best[v] {
                        best[v] = s;
                    }
                }
            }
            best.into_iter().map(key).collect()
        }
        InitMode::RandomPerLoosePart => {
            let ids = island_ids(mesh);
            ids.into_iter().map(|i| key(i32::from(i))).collect()
        }
    }
}

/// Blender's sculpt topology islands: vertices joined by faces, numbered in order of their first
/// vertex and stored as a byte; all 0 when there is a single island (loose vertices are islands).
fn island_ids(mesh: &PolyMesh) -> Vec<u8> {
    let n = mesh.verts.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for f in &mesh.faces {
        if let Some(&first) = f.verts.first() {
            for &v in &f.verts[1..] {
                let (a, b) = (find(&mut parent, first), find(&mut parent, v));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
    }
    let mut id_of_root: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let mut ids = vec![0usize; n];
    for (v, id) in ids.iter_mut().enumerate() {
        let r = find(&mut parent, v);
        let next = id_of_root.len();
        *id = *id_of_root.entry(r).or_insert(next);
    }
    if id_of_root.len() <= 1 {
        return vec![0; n];
    }
    ids.into_iter().map(|i| i as u8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_matches_blender() {
        // BLI_hash_int(0) and (1) as Blender 5.1's BLI_hash.h gives them.
        assert_eq!(hash_int(0), 3_695_015_161);
        assert_eq!(hash_int(1), 1_267_069_554);
        assert_eq!(hash_int_01(0), 3_695_015_161u32 as f32 / 4_294_967_296.0);
    }

    #[test]
    fn delta_ramp() {
        let a = [0.0, 0.0, 0.0];
        assert_eq!(color_delta(a, a, 0.35, false), 1.0);
        assert_eq!(color_delta(a, [1.0, 1.0, 1.0], 0.35, false), 0.0);
        assert_eq!(color_delta(a, [1.0, 1.0, 1.0], 0.35, true), 1.0);
    }
}
