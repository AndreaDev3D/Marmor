//! Face extrusion (Blender's Extrude family): region, along normals with even thickness,
//! individual faces, and manifold (inward) extrusion.
//!
//! - `Normals` (the default): every vertex of the selected region moves along its own normal by a
//!   shell factor that keeps every moved face at distance `d` from its original plane (even
//!   thickness). On a flat region this is exactly a translation along the face normal.
//! - `Region`: the whole region translates along its average normal (or an explicit direction).
//! - `Individual`: every face (adjacent coplanar faces together) moves along its own normal with
//!   its own walls.
//!
//! Outward results are built directly (moved faces + side walls); when the moved surface would
//! cross itself or the part (a concave region pushed out), the swept volume is added with the exact
//! boolean instead. Inward results always remove the swept volume (a pocket, Blender's "Extrude
//! Manifold"), so the part stays a valid solid however deep the cut goes, unless it goes through.

use crate::fmath::Fmath;
use crate::boolean::{boolean_op, has_self_intersections, BoolOp};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtrudeMode {
    /// Per-vertex normals with even thickness.
    Normals,
    /// Translate the region along its average normal.
    Region,
    /// Each face (coplanar neighbours together) along its own normal.
    Individual,
}

impl ExtrudeMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "normals" | "normal" | "along_normals" => Ok(Self::Normals),
            "region" => Ok(Self::Region),
            "individual" | "faces" => Ok(Self::Individual),
            o => Err(format!("extrude: unknown mode '{o}' (use normals, region or individual)")),
        }
    }
}

/// Groups of faces that move together, each with an offset per vertex.
struct Group {
    faces: Vec<usize>,
    offset: HashMap<usize, Vec3>,
}

fn connected_groups(mesh: &PolyMesh, faces: &[usize], same: &dyn Fn(usize, usize) -> bool) -> Vec<Vec<usize>> {
    let set: HashSet<usize> = faces.iter().copied().collect();
    let mut owner: HashMap<(usize, usize), usize> = HashMap::default();
    for &f in faces {
        let fv = &mesh.faces[f].verts;
        let n = fv.len();
        for i in 0..n {
            owner.insert((fv[i], fv[(i + 1) % n]), f);
        }
    }
    let mut seen: HashSet<usize> = HashSet::default();
    let mut sorted: Vec<usize> = faces.to_vec();
    sorted.sort_unstable();
    let mut out = Vec::new();
    for &start in &sorted {
        if !seen.insert(start) {
            continue;
        }
        let mut group = vec![start];
        let mut stack = vec![start];
        while let Some(f) = stack.pop() {
            let fv = &mesh.faces[f].verts;
            let n = fv.len();
            for i in 0..n {
                if let Some(&g) = owner.get(&(fv[(i + 1) % n], fv[i])) {
                    if set.contains(&g) && !seen.contains(&g) && same(f, g) {
                        seen.insert(g);
                        group.push(g);
                        stack.push(g);
                    }
                }
            }
        }
        group.sort_unstable();
        out.push(group);
    }
    out
}

/// Angle-weighted vertex normal of the group's faces around `v`, scaled so that every one of those
/// faces moves by exactly `d` along its own normal where possible (Blender's even thickness).
pub(crate) fn even_offsets(mesh: &PolyMesh, faces: &[usize], normals: &[Vec3], d: f64) -> Result<HashMap<usize, Vec3>, String> {
    let mut acc: BTreeMap<usize, (Vec3, Vec<Vec3>)> = BTreeMap::new();
    for &f in faces {
        let fv = &mesh.faces[f].verts;
        let n = fv.len();
        for i in 0..n {
            let v = fv[i];
            let a = (mesh.verts[fv[(i + 1) % n]] - mesh.verts[v]).normalized();
            let b = (mesh.verts[fv[(i + n - 1) % n]] - mesh.verts[v]).normalized();
            let ang = a.dot(b).clamp(-1.0, 1.0).facos();
            let e = acc.entry(v).or_insert((Vec3::ZERO, Vec::new()));
            e.0 += normals[f] * ang;
            e.1.push(normals[f]);
        }
    }
    let mut out = crate::hash::map_for(acc.len());
    for (v, (sum, ns)) in acc {
        let m = sum.normalized();
        if m.len_sq() < 0.5 {
            return Err(format!("extrude: the selected faces around vertex {v} cancel out (no outward direction there)"));
        }
        // Clusters of (nearly) equal normals count once.
        let mut uniq: Vec<Vec3> = Vec::new();
        for n in ns {
            if !uniq.iter().any(|u| u.dot(n) > 1.0 - 1e-9) {
                uniq.push(n);
            }
        }
        let shell = uniq.iter().map(|n| 1.0 / m.dot(*n).fmax(0.2)).sum::<f64>() / uniq.len() as f64;
        out.insert(v, m * (d * shell));
    }
    Ok(out)
}

fn validate(out: &PolyMesh) -> Result<(), String> {
    let inv = crate::invariants::MeshInvariants::compute(out);
    if !inv.is_valid_solid() || inv.boundary_edges > 0 || inv.signed_volume <= 0.0 {
        return Err("not a clean solid".into());
    }
    if has_self_intersections(out) {
        return Err("self-intersecting".into());
    }
    Ok(())
}

/// The closed solid swept by a group between its faces and their moved copies.
fn sweep_tool(mesh: &PolyMesh, g: &Group, op_id: u32) -> PolyMesh {
    let mut tool = PolyMesh::new();
    tool.materials = mesh.materials.clone();
    let mut base: BTreeMap<usize, usize> = BTreeMap::new();
    let mut moved: BTreeMap<usize, usize> = BTreeMap::new();
    let mut dir_edges: HashSet<(usize, usize)> = HashSet::default();
    for &f in &g.faces {
        let fv = &mesh.faces[f].verts;
        let n = fv.len();
        for i in 0..n {
            let v = fv[i];
            if let std::collections::btree_map::Entry::Vacant(e) = base.entry(v) {
                e.insert(tool.add_vert(mesh.verts[v]));
                moved.insert(v, tool.add_vert(mesh.verts[v] + g.offset[&v]));
            }
            dir_edges.insert((v, fv[(i + 1) % n]));
        }
    }
    for &f in &g.faces {
        let fv = &mesh.faces[f].verts;
        let b: SmallVec<[usize; 4]> = fv.iter().rev().map(|v| base[v]).collect();
        let m: SmallVec<[usize; 4]> = fv.iter().map(|v| moved[v]).collect();
        let bi = tool.add_face(b, op_id, None);
        tool.faces[bi].mat_id = mesh.faces[f].mat_id;
        let mi = tool.add_face(m, op_id, Some("cap"));
        tool.faces[mi].mat_id = mesh.faces[f].mat_id;
    }
    let mut walls: Vec<(usize, usize)> = dir_edges.iter().copied().filter(|&(u, v)| !dir_edges.contains(&(v, u))).collect();
    walls.sort_unstable();
    for (u, v) in walls {
        tool.add_face(vec![base[&u], base[&v], moved[&v], moved[&u]], op_id, Some("wall"));
    }
    if tool.signed_volume() < 0.0 {
        tool.flip_winding();
    }
    tool
}

/// Extrude the faces `selected` by `dist` (negative = into the part).
pub fn extrude_selected(
    mesh: &PolyMesh,
    selected: &[usize],
    dist: f64,
    mode: ExtrudeMode,
    dir: Option<Vec3>,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if selected.is_empty() {
        return Err("extrude: face selector matched 0 faces".into());
    }
    if !dist.is_finite() || dist.abs() < 1e-12 {
        return Err(format!("extrude: distance must be a finite non-zero amount (got {dist})"));
    }
    let normals: Vec<Vec3> = (0..mesh.faces.len()).map(|f| mesh.face_normal(f)).collect();
    let mut sel: Vec<usize> = selected.to_vec();
    sel.sort_unstable();
    sel.dedup();
    let own: Vec3 = sel.iter().fold(Vec3::ZERO, |s, &f| s + normals[f] * mesh.face_area(f));

    // Groups and their per-vertex offsets.
    let mut groups: Vec<Group> = Vec::new();
    let translate = match (dir, mode) {
        (Some(d), _) => Some(d.normalized()),
        (None, ExtrudeMode::Region) => {
            let s = sel.iter().fold(Vec3::ZERO, |s, &f| s + normals[f]).normalized();
            if s.len_sq() < 0.5 {
                return Err("extrude: selected faces have zero average normal (use mode=\"normals\" or \"individual\")".into());
            }
            Some(s)
        }
        _ => None,
    };
    if let Some(t) = translate {
        if !t.is_finite() || t.len_sq() < 0.5 {
            return Err("extrude: direction must be a non-zero vector".into());
        }
        for faces in connected_groups(mesh, &sel, &|_, _| true) {
            let offset = faces.iter().flat_map(|&f| mesh.faces[f].verts.iter().copied()).map(|v| (v, t * dist)).collect();
            groups.push(Group { faces, offset });
        }
    } else if mode == ExtrudeMode::Individual {
        let coplanar = |a: usize, b: usize| normals[a].dot(normals[b]) > 1.0 - 1e-9;
        for faces in connected_groups(mesh, &sel, &coplanar) {
            let n = normals[faces[0]];
            let offset = faces.iter().flat_map(|&f| mesh.faces[f].verts.iter().copied()).map(|v| (v, n * dist)).collect();
            groups.push(Group { faces, offset });
        }
    } else {
        for faces in connected_groups(mesh, &sel, &|_, _| true) {
            let offset = even_offsets(mesh, &faces, &normals, dist)?;
            groups.push(Group { faces, offset });
        }
    }
    if groups.iter().any(|g| g.offset.values().any(|o| !o.is_finite())) {
        return Err(format!("extrude: distance {dist} gives a non-finite offset"));
    }

    // Inward (against the faces' own normals): remove the swept volume.
    let probe = groups[0].offset[&mesh.faces[groups[0].faces[0]].verts[0]];
    let inward = if translate.is_some() { probe.dot(own) < 0.0 } else { dist < 0.0 };
    if inward {
        let mut out = mesh.clone();
        for g in &groups {
            let tool = sweep_tool(mesh, g, op_id);
            if tool.signed_volume().abs() < 1e-300 {
                return Err(format!("extrude: distance {dist} sweeps no volume (faces parallel to the direction)"));
            }
            out = boolean_op(&out, &tool, BoolOp::Difference, Some("extrude"), op_id)
                .map_err(|e| format!("extrude: inward distance {dist} could not be cut as a pocket ({e})"))?;
            if out.faces.is_empty() {
                return Err(format!("extrude: inward distance {dist} pushes the selected faces through the whole part (nothing would remain)"));
            }
        }
        for f in out.faces.iter_mut() {
            if f.tags.iter().any(|t| t == "bool:extrude") && !f.tags.iter().any(|t| t == "cap" || t == "wall") {
                f.tags.push("wall".into());
            }
        }
        validate(&out).map_err(|e| format!("extrude: inward distance {dist} breaks the part ({e})"))?;
        return Ok(out);
    }

    // Outward: moved faces + walls.
    let mut out = mesh.clone();
    for g in &groups {
        let mut dup: BTreeMap<usize, usize> = BTreeMap::new();
        let sorted: BTreeMap<usize, Vec3> = g.offset.iter().map(|(&v, &o)| (v, o)).collect();
        for (v, o) in sorted {
            dup.insert(v, out.add_vert(mesh.verts[v] + o));
        }
        let mut dir_edges: HashSet<(usize, usize)> = HashSet::default();
        for &f in &g.faces {
            let fv = mesh.faces[f].verts.clone();
            let n = fv.len();
            for i in 0..n {
                dir_edges.insert((fv[i], fv[(i + 1) % n]));
            }
            for vi in out.faces[f].verts.iter_mut() {
                *vi = dup[vi];
            }
            out.faces[f].uvs.clear();
            out.faces[f].add_tag("cap");
            out.faces[f].op_id = op_id;
        }
        let mut walls: Vec<(usize, usize)> = dir_edges.iter().copied().filter(|&(u, v)| !dir_edges.contains(&(v, u))).collect();
        walls.sort_unstable();
        // The face across each wall's base edge, outside the region.
        let in_group: HashSet<usize> = g.faces.iter().copied().collect();
        let mut across: HashMap<(usize, usize), usize> = HashMap::default();
        for (fi, f) in mesh.faces.iter().enumerate() {
            if in_group.contains(&fi) {
                continue;
            }
            let n = f.verts.len();
            for i in 0..n {
                across.insert((f.verts[i], f.verts[(i + 1) % n]), fi);
            }
        }
        for (u, v) in walls {
            let wi = out.add_face(vec![u, v, dup[&v], dup[&u]], op_id, Some("wall"));
            // As Blender's `bm_extrude_copy_face_loop_attributes`: the wall takes the face data
            // of the side face across its base edge (its material) and that face's corners at
            // both ends (the attribute carry reads the side face: the top corners project onto
            // its base corners). Without a side face (an open edge) it keeps the region's.
            match across.get(&(v, u)) {
                Some(&side) => {
                    out.faces[wi].mat_id = mesh.faces[side].mat_id;
                    let l = mesh.faces[side].lineage;
                    if l & crate::attributes::PROV_BIT != 0 {
                        out.faces[wi].lineage = l;
                    }
                }
                None => out.faces[wi].mat_id = mesh.faces[g.faces[0]].mat_id,
            }
        }
    }
    out.compact_unused_verts();
    out.ensure_outward_winding();
    if validate(&out).is_ok() {
        return Ok(out);
    }
    // The moved surface crosses itself or the part: add the swept volumes instead.
    let mut out = mesh.clone();
    for g in &groups {
        let tool = sweep_tool(mesh, g, op_id);
        out = boolean_op(&out, &tool, BoolOp::Union, Some("extrude"), op_id)
            .map_err(|e| format!("extrude: distance {dist} folds the moved faces and the swept volume could not be added ({e})"))?;
    }
    validate(&out).map_err(|e| {
        format!("extrude: distance {dist} folds the moved faces over each other ({e}); use a smaller distance or mode=\"individual\"")
    })?;
    Ok(out)
}
