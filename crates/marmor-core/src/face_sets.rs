//! Blender 5.1's face set operators on the int face layer `face_set` (Blender's
//! `.sculpt_face_set`), ported from `editors/sculpt_paint/sculpt_face_set.cc`:
//!
//! - Init Face Sets (`SCULPT_OT_face_sets_init`): a new face set per region of faces joined
//!   across edges that pass the mode's test. The faces are visited in index order; each face not
//!   yet visited starts a new set (1, 2, ...) that floods breadth-first across every edge whose
//!   two faces pass the test (edges in corner order, the faces of an edge in index order). The
//!   tests: loose parts: always; normals: `|n_a . n_b| > threshold` with Blender's single
//!   precision face normals (Newell's method for every face, `Mesh::face_normals`); UV seams /
//!   sharp edges: the edge is not marked; creases / bevel weight: the edge's weight is below
//!   `threshold`; face set boundaries: both faces had the same face set. Materials gives each
//!   face its material index plus one, with no flood.
//! - Face Set Edit (`SCULPT_OT_face_set_edit`) grow, shrink and delete geometry. Grow puts every
//!   face that shares a vertex with a face of the set into it; shrink gives every face of the set
//!   that shares a vertex with a face outside it the old set of the last such face (the corners
//!   in order, the faces around each corner in index order); both read the sets as they were
//!   before the edit. Delete geometry removes the faces of the set and the edges and vertices
//!   only they used. Blender cancels grow and shrink on a mesh without face sets, and delete
//!   geometry when the mesh has one face set or none.

use crate::attributes as at;
use crate::mesh::{edge_key, PolyMesh};
use crate::hash::{HashMap, HashSet};
use std::collections::VecDeque;

/// What separates the new face sets (Blender's `mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitMode {
    LooseParts,
    Materials,
    Normals,
    UvSeams,
    Creases,
    SharpEdges,
    BevelWeight,
    FaceSetBoundaries,
}

impl InitMode {
    /// Blender's enum name in lower case, or a short alias.
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "loose" | "loose_parts" | "shells" => Self::LooseParts,
            "material" | "materials" => Self::Materials,
            "normal" | "normals" => Self::Normals,
            "uv_seams" | "seams" | "seam" => Self::UvSeams,
            "creases" | "crease" => Self::Creases,
            "sharp_edges" | "sharp" => Self::SharpEdges,
            "bevel_weight" | "bevel_weights" => Self::BevelWeight,
            "face_set_boundaries" | "face_sets" => Self::FaceSetBoundaries,
            o => {
                return Err(format!(
                    "face set init mode is loose_parts, materials, normals, uv_seams, creases, sharp_edges, bevel_weight or face_set_boundaries (got '{o}')"
                ))
            }
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::LooseParts => "loose_parts",
            Self::Materials => "materials",
            Self::Normals => "normals",
            Self::UvSeams => "uv_seams",
            Self::Creases => "creases",
            Self::SharpEdges => "sharp_edges",
            Self::BevelWeight => "bevel_weight",
            Self::FaceSetBoundaries => "face_set_boundaries",
        }
    }
}

/// The stored face sets, one per face, or `None` when the part has no (valid) face set layer.
pub fn read(mesh: &PolyMesh) -> Option<Vec<i32>> {
    let nf = mesh.faces.len();
    match at::layer(mesh, crate::shape_keys::FACE_SET) {
        Some(l) if l.domain == at::Domain::Face && l.data.len() >= nf * l.comps() => Some((0..nf).map(|i| l.data[i * l.comps()] as i32).collect()),
        _ => None,
    }
}

/// Each face's neighbours across each of its edges: per face, per corner edge, the other faces
/// of that edge in index order (Blender's edge-to-face map).
fn edge_faces(mesh: &PolyMesh) -> HashMap<(usize, usize), Vec<usize>> {
    let mut by_edge: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let list = by_edge.entry(edge_key(f.verts[i], f.verts[(i + 1) % k])).or_default();
            if list.last() != Some(&fi) {
                list.push(fi);
            }
        }
    }
    by_edge
}

/// The face set of every face after Init Face Sets in `mode` (`threshold` as Blender's, 0..1,
/// default 0.5; read by normals, creases and bevel weight).
pub fn init(mesh: &PolyMesh, mode: InitMode, threshold: f32) -> Vec<i32> {
    let nf = mesh.faces.len();
    if mode == InitMode::Materials {
        return mesh.faces.iter().map(|f| f.mat_id as i32 + 1).collect();
    }
    let by_edge = edge_faces(mesh);
    let marked = |which: &[(usize, usize)]| -> HashSet<(usize, usize)> {
        if crate::marks::marks_valid(mesh) {
            which.iter().map(|&(a, b)| edge_key(a, b)).collect()
        } else {
            HashSet::default()
        }
    };
    let weights = |name: &str| -> HashMap<(usize, usize), f32> {
        at::edge_values(mesh, name).map(|m| m.into_iter().map(|(e, w)| (e, w as f32)).collect()).unwrap_or_default()
    };
    let seams = if mode == InitMode::UvSeams { marked(&mesh.marks.seams) } else { HashSet::default() };
    let sharp = if mode == InitMode::SharpEdges { marked(&mesh.marks.sharp) } else { HashSet::default() };
    let edge_w = match mode {
        InitMode::Creases => weights(at::CREASE_EDGE),
        InitMode::BevelWeight => weights(at::BEVEL_WEIGHT_EDGE),
        _ => HashMap::default(),
    };
    let normals = if mode == InitMode::Normals { crate::displace_blender::face_normals_true(mesh) } else { Vec::new() };
    let old_sets = if mode == InitMode::FaceSetBoundaries { read(mesh).unwrap_or_else(|| vec![0; nf]) } else { Vec::new() };
    let pass = |a: usize, e: (usize, usize), b: usize| -> bool {
        match mode {
            InitMode::LooseParts | InitMode::Materials => true,
            InitMode::Normals => crate::laplacian_blender::dot3(normals[a], normals[b]).abs() > threshold,
            InitMode::UvSeams => !seams.contains(&e),
            InitMode::SharpEdges => !sharp.contains(&e),
            InitMode::Creases | InitMode::BevelWeight => edge_w.get(&e).copied().unwrap_or(0.0) < threshold,
            InitMode::FaceSetBoundaries => old_sets[a] == old_sets[b],
        }
    };
    let mut sets = vec![0i32; nf];
    let mut visited = vec![false; nf];
    let mut next = 1;
    let mut queue = VecDeque::new();
    for start in 0..nf {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        sets[start] = next;
        queue.push_back(start);
        while let Some(fi) = queue.pop_front() {
            let f = &mesh.faces[fi];
            let k = f.verts.len();
            for i in 0..k {
                let e = edge_key(f.verts[i], f.verts[(i + 1) % k]);
                let Some(nbrs) = by_edge.get(&e) else { continue };
                for &g in nbrs {
                    if g == fi || visited[g] || !pass(fi, e, g) {
                        continue;
                    }
                    visited[g] = true;
                    sets[g] = next;
                    queue.push_back(g);
                }
            }
        }
        next += 1;
    }
    sets
}

/// The faces around each vertex in index order (Blender's vertex-to-face map; a face that uses
/// a vertex twice is listed twice, as Blender's corner-based map does).
fn vert_faces(mesh: &PolyMesh) -> Vec<Vec<usize>> {
    let mut out = vec![Vec::new(); mesh.verts.len()];
    for (fi, f) in mesh.faces.iter().enumerate() {
        for &v in &f.verts {
            if v < out.len() {
                out[v].push(fi);
            }
        }
    }
    out
}

/// Face Set Edit, Grow: every face sharing a vertex with a face of set `id` joins it.
pub fn grow(mesh: &PolyMesh, sets: &[i32], id: i32) -> Vec<i32> {
    let vf = vert_faces(mesh);
    let mut out = sets.to_vec();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for &v in &f.verts {
            for &g in &vf[v] {
                if g != fi && sets[g] == id {
                    out[fi] = id;
                }
            }
        }
    }
    out
}

/// Face Set Edit, Shrink: every face of set `id` sharing a vertex with a face outside it takes
/// the old set of the last such face (corners in order, faces around a corner in index order).
pub fn shrink(mesh: &PolyMesh, sets: &[i32], id: i32) -> Vec<i32> {
    let vf = vert_faces(mesh);
    let mut out = sets.to_vec();
    for (fi, f) in mesh.faces.iter().enumerate() {
        if sets[fi] != id {
            continue;
        }
        for &v in &f.verts {
            for &g in &vf[v] {
                if g != fi && sets[g] != id {
                    out[fi] = sets[g];
                }
            }
        }
    }
    out
}

/// Blender's `check_single_face_set`: true when the mesh has no face sets or only one. Blender
/// also answers true when the first face's set is 0 (its "none", which its own operators never
/// write: a new face set layer starts at 1); in Marmor 0 is the set of every face never given
/// one, an ordinary set, so only "all equal" counts.
pub fn single_face_set(sets: Option<&[i32]>) -> bool {
    let Some(s) = sets else { return true };
    let Some(&first) = s.first() else { return true };
    s.iter().all(|&x| x == first)
}

/// Face Set Edit, Delete Geometry: the part without the faces of set `id`, and the number of
/// faces removed (0 leaves the part as it is). Edges and vertices used only by those faces go
/// with them; everything else keeps its order.
pub fn delete_geometry(mesh: &PolyMesh, sets: &[i32], id: i32) -> (PolyMesh, usize) {
    let removed = sets.iter().filter(|&&s| s == id).count();
    if removed == 0 {
        return (mesh.clone(), 0);
    }
    let mut out = mesh.clone();
    let mut k = 0usize;
    out.faces.retain(|_| {
        let keep = sets[k] != id;
        k += 1;
        keep
    });
    out.compact_unused_verts();
    if mesh.surface || crate::surface::count_boundary_edges(&out) > 0 {
        crate::surface::mark_surface(&mut out);
    }
    (out, removed)
}

/// Blender's Create Face Set, Face Set from Masked: every face with a vertex whose mask is above
/// 0.5 goes into a new set, one above the largest. `sets` `None` is Blender's missing layer
/// (every face in set 1). Returns the sets and the number of faces moved.
pub fn create_masked(mesh: &PolyMesh, sets: Option<&[i32]>, mask: &[f32]) -> (Vec<i32>, usize) {
    let mut out: Vec<i32> = match sets {
        Some(s) => s.to_vec(),
        None => vec![1; mesh.faces.len()],
    };
    // find_next_available_id: the reduction starts at 1.
    let next = out.iter().fold(1i32, |m, &s| if s > m { s } else { m }) + 1;
    let mut n = 0usize;
    for (fi, f) in mesh.faces.iter().enumerate() {
        if f.verts.iter().any(|&v| mask.get(v).is_some_and(|&m| m > 0.5)) {
            out[fi] = next;
            n += 1;
        }
    }
    (out, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_face_set_follows_blender() {
        assert!(single_face_set(None));
        assert!(single_face_set(Some(&[2, 2, 2])));
        assert!(!single_face_set(Some(&[0, 1, 2])));
        assert!(!single_face_set(Some(&[1, 2, 1])));
    }
}
