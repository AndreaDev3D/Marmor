//! Separate (Blender's Mesh > Separate): split a part into its loose shells or by material.
//!
//! - [`split_shells`]: one mesh per edge-connected shell, largest volume first.
//! - [`split_by_material`]: one mesh per material, each made of whole shells (a material region
//!   that does not close on itself would leave an open part, so it is refused).
//!
//! Every piece keeps its faces' tags, lineage, UVs and materials (the material table is reduced
//! to the materials the piece uses).

use crate::mesh::{edge_key, PolyMesh};
use std::collections::HashMap;

/// Shell index of every face: faces sharing an edge belong to the same shell. Shells are
/// numbered in order of their first face.
pub fn shell_ids(mesh: &PolyMesh) -> (Vec<usize>, usize) {
    let nf = mesh.faces.len();
    let mut parent: Vec<usize> = (0..nf).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let mut first: HashMap<(usize, usize), usize> = HashMap::with_capacity(nf * 2);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            let k = edge_key(f.verts[i], f.verts[(i + 1) % n]);
            match first.get(&k) {
                Some(&g) => {
                    let (a, b) = (find(&mut parent, fi), find(&mut parent, g));
                    if a != b {
                        parent[a.max(b)] = a.min(b);
                    }
                }
                None => {
                    first.insert(k, fi);
                }
            }
        }
    }
    let mut id_of_root: HashMap<usize, usize> = HashMap::new();
    let mut ids = vec![0; nf];
    for (fi, id) in ids.iter_mut().enumerate() {
        let r = find(&mut parent, fi);
        let next = id_of_root.len();
        *id = *id_of_root.entry(r).or_insert(next);
    }
    (ids, id_of_root.len())
}

/// The faces of `mesh` for which `keep` is true, as a new mesh (unused vertices and materials
/// dropped, material ids remapped).
fn sub_mesh(mesh: &PolyMesh, keep: impl Fn(usize) -> bool) -> PolyMesh {
    let mut out = mesh.clone();
    out.faces = mesh.faces.iter().enumerate().filter(|(fi, _)| keep(*fi)).map(|(_, f)| f.clone()).collect();
    out.compact_unused_verts();
    if !mesh.materials.is_empty() {
        let mut used = vec![false; mesh.materials.len()];
        for f in &out.faces {
            if let Some(u) = used.get_mut(f.mat_id as usize) {
                *u = true;
            }
        }
        // Material 0 stays first so faces that never had a material keep the default.
        used[0] = true;
        let mut remap = vec![0u16; mesh.materials.len()];
        let mut mats = Vec::new();
        for (i, m) in mesh.materials.iter().enumerate() {
            if used[i] {
                remap[i] = mats.len() as u16;
                mats.push(m.clone());
            }
        }
        for f in &mut out.faces {
            f.mat_id = remap.get(f.mat_id as usize).copied().unwrap_or(0);
        }
        out.materials = mats;
    }
    out
}

/// Split into loose parts: one mesh per shell, sorted by decreasing volume (ties: lower
/// bounding-box corner, x then y then z).
pub fn split_shells(mesh: &PolyMesh) -> Vec<PolyMesh> {
    let (ids, n) = shell_ids(mesh);
    let mut pieces: Vec<PolyMesh> = (0..n).map(|s| sub_mesh(mesh, |fi| ids[fi] == s)).collect();
    let key = |m: &PolyMesh| {
        let b = m.aabb();
        (m.signed_volume().abs(), b.min)
    };
    pieces.sort_by(|a, b| {
        let ((va, ma), (vb, mb)) = (key(a), key(b));
        vb.total_cmp(&va).then(ma.x.total_cmp(&mb.x)).then(ma.y.total_cmp(&mb.y)).then(ma.z.total_cmp(&mb.z))
    });
    pieces
}

/// Split by material: one mesh per material in use (in material-table order), named after the
/// material. Fails when a shell mixes materials (separating it would open the part).
pub fn split_by_material(mesh: &PolyMesh) -> Result<Vec<(String, PolyMesh)>, String> {
    let (ids, n) = shell_ids(mesh);
    let mut shell_mat: Vec<Option<u16>> = vec![None; n];
    for (fi, f) in mesh.faces.iter().enumerate() {
        match shell_mat[ids[fi]] {
            None => shell_mat[ids[fi]] = Some(f.mat_id),
            Some(m) if m != f.mat_id => {
                let name = |id: u16| mesh.materials.get(id as usize).map_or_else(|| "default".to_string(), |m| m.name.clone());
                return Err(format!(
                    "a shell mixes materials '{}' and '{}': separating them would leave open parts (separate by=\"loose\" first, or cut the part)",
                    name(m),
                    name(f.mat_id)
                ));
            }
            Some(_) => {}
        }
    }
    let mut mats: Vec<u16> = shell_mat.iter().flatten().copied().collect();
    mats.sort_unstable();
    mats.dedup();
    Ok(mats
        .into_iter()
        .map(|mid| {
            let name = mesh.materials.get(mid as usize).map_or_else(|| "default".to_string(), |m| m.name.clone());
            (name, sub_mesh(mesh, |fi| mesh.faces[fi].mat_id == mid))
        })
        .collect())
}
