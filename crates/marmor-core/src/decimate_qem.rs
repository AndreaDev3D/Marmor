//! Decimate, Collapse mode: Blender's edge collapse and its re-join of the triangles of one
//! source face when Triangulate is off ([`crate::decimate_collapse`]), as a [`PolyMesh`].

use crate::decimate_collapse::{decimate_collapse, CollapseOpts};
use crate::mesh::PolyMesh;
use smallvec::SmallVec;

/// Decimate toward `target_ratio` (in `(0.05..=1.0]`) or `target_faces` triangles. `weights`:
/// Blender's vertex group (`(weights, factor)`); `symmetry`: Blender's Symmetry axis (0 = X).
/// The result is all triangles (Blender's Triangulate on); see [`decimate_with`].
pub fn decimate(
    mesh: &PolyMesh,
    target_ratio: f64,
    target_faces: Option<usize>,
    weights: Option<(&[f64], f64)>,
    symmetry: Option<usize>,
    op_id: u32,
) -> Result<PolyMesh, String> {
    decimate_with(mesh, target_ratio, target_faces, weights, symmetry, true, op_id)
}

/// [`decimate`] with Blender's Triangulate option: off, the triangles left from one source face
/// that still share one of its triangulation edges are joined again (a lone pair only into a
/// convex quad), as Blender's default.
pub fn decimate_with(
    mesh: &PolyMesh,
    target_ratio: f64,
    target_faces: Option<usize>,
    weights: Option<(&[f64], f64)>,
    symmetry: Option<usize>,
    triangulate: bool,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let o = CollapseOpts { ratio: target_ratio.clamp(0.05, 1.0), target_faces, weights, symmetry, triangulate, edges: None, poses: &[], keep_uvs: false, detail: None };
    decimate_blender(mesh, &o, op_id)
}

/// Blender's Decimate Collapse with every option (see [`CollapseOpts`]); a ratio of 1 or a mesh
/// of three faces or fewer is returned unchanged, as Blender.
pub fn decimate_blender(mesh: &PolyMesh, o: &CollapseOpts, op_id: u32) -> Result<PolyMesh, String> {
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return Err("decimate: empty mesh".into());
    }
    if (o.target_faces.is_none() && o.ratio >= 1.0) || mesh.faces.len() <= 3 {
        return Ok(mesh.clone());
    }
    let (verts, faces, mut uvs) = decimate_collapse(mesh, o);
    let mut out = PolyMesh::new();
    out.materials = mesh.materials.clone();
    out.smooth_angle_deg = mesh.smooth_angle_deg;
    out.weighted_normals = mesh.weighted_normals;
    out.own_uvs = mesh.own_uvs && !uvs.is_empty();
    let mut remap: Vec<Option<usize>> = vec![None; verts.len()];
    for (i, (poly, src)) in faces.into_iter().enumerate() {
        let mut nv = SmallVec::<[usize; 4]>::new();
        for &vi in &poly {
            let mapped = match remap[vi] {
                Some(id) => id,
                None => {
                    let id = out.add_vert(verts[vi]);
                    remap[vi] = Some(id);
                    id
                }
            };
            nv.push(mapped);
        }
        let fi = out.add_face(nv, op_id, None);
        out.faces[fi].mat_id = mesh.faces[src].mat_id;
        out.faces[fi].tags = mesh.faces[src].tags.clone();
        if let Some(uv) = uvs.get_mut(i) {
            out.faces[fi].uvs = std::mem::take(uv);
        }
    }
    // A closed part must stay closed: refuse (naming decimate) rather than hand on a collapse
    // that left an edge on more or fewer than two faces.
    if open_edges(mesh).0 == 0 {
        let (bad, at) = open_edges(&out);
        if bad > 0 {
            let sym = if o.symmetry.is_some() { " or without symmetry=" } else { "" };
            return Err(format!(
                "decimate: the collapse left {bad} non-manifold edge(s) near ({:.3}, {:.3}, {:.3}); try another ratio{sym}",
                at.x, at.y, at.z
            ));
        }
    }
    // The collapse keeps every face's winding; a closed part is turned outward as before.
    if !mesh.surface {
        out.ensure_outward_winding();
    }
    Ok(out)
}

/// Edges not shared by exactly two faces in opposite directions, and the midpoint of the first.
fn open_edges(mesh: &PolyMesh) -> (usize, crate::math::Vec3) {
    let mut count: crate::hash::HashMap<(usize, usize), (u32, i32)> = crate::hash::HashMap::default();
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            let c = count.entry((a.min(b), a.max(b))).or_insert((0, 0));
            c.0 += 1;
            c.1 += if a < b { 1 } else { -1 };
        }
    }
    let mut bad: Vec<(usize, usize)> = count.iter().filter(|(_, c)| c.0 != 2 || c.1 != 0).map(|(k, _)| *k).collect();
    bad.sort_unstable();
    let at = bad.first().map_or(crate::math::Vec3::ZERO, |&(a, b)| (mesh.verts[a] + mesh.verts[b]) * 0.5);
    (bad.len(), at)
}
