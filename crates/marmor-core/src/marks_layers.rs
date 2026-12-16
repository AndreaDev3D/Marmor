//! Seams, sharp marks, UV maps, custom normals and face strengths ([`crate::marks`]) carried
//! through operations that change a part's topology, by the attribute carry
//! ([`crate::attributes::AttrCarry`]) instead of by position only.
//!
//! Before a pipe op, [`inject`] copies the part's marks into hidden layers (role
//! [`Role::Internal`], names starting with `!`, which a script cannot write):
//!
//! | mark                      | layer                     | carried as                          |
//! |---------------------------|---------------------------|-------------------------------------|
//! | seam / sharp edge         | `!seam`, `!sharp` edge bool | a new edge on an old marked edge   |
//! | UV map `k` (active too)   | `!uv<k>` corner (u, v, set) | interpolated inside the old face   |
//! | custom split normal       | `!normal` corner vec3 (world) | interpolated, turned with mirrored / arrayed copies, negated on reversed faces |
//! | face strength             | `!strength` face int      | copied from the old face            |
//!
//! After the op, [`restore`] turns the carried layers back into marks and removes them; they
//! never outlive the op. The position rule of [`crate::marks::MarksCarry`] still runs first, and
//! seams and sharp marks are the union of both (the position rule also finds edges cut along
//! an old marked edge). Data the op set itself (a bevel's own sharp marks or hardened normals)
//! is kept: carried normals, UV maps and strengths only fill what the op left empty. The active
//! UV map (carried also on a part with no other marks, and taken from a boolean tool's own UVs)
//! fills only faces the op left without UVs; corners with no source get (0, 0), as in Blender.

use crate::attributes::{self as at, AttrType, Domain, Layer, Role};
use crate::marks::{self, EdgeMark, MeshMarks, UvMap};
use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// Edge bool layer of the seam marks.
pub const SEAM: &str = "!seam";
/// Edge bool layer of the sharp marks.
pub const SHARP: &str = "!sharp";
/// Corner vec3 layer of the custom normals (world space).
pub const NORMAL: &str = at::NORMAL_LAYER;
/// Face int layer of the face strengths.
pub const STRENGTH: &str = "!strength";

fn uv_name(k: usize) -> String {
    format!("!uv{k}")
}

/// The marks of the part before the op.
pub struct Before {
    marks: MeshMarks,
    topo: u64,
    /// UV maps carried (index into `marks.uv_maps`, or 0 for the lone unnamed map).
    maps: usize,
    active: usize,
    had_active_uvs: bool,
}

/// Copy the marks of `mesh` into hidden layers. `None` when the part has no valid marks.
pub fn inject(mesh: &mut PolyMesh) -> Option<Before> {
    let valid = marks::marks_valid(mesh);
    // The active UV map lives on the faces: carry it even when the part has no other marks.
    if !valid && !has_active_uvs(mesh) {
        return None;
    }
    at::refresh(mesh);
    mesh.attrs.layers.retain(|l| l.role != Role::Internal);
    let m = if valid { mesh.marks.clone() } else { MeshMarks::default() };
    let edges = at::mesh_edges(mesh);
    let push = |mesh: &mut PolyMesh, name: &str, domain: Domain, ty: AttrType, data: Vec<f32>| {
        mesh.attrs.layers.push(Layer { name: name.to_string(), domain, ty, role: Role::Internal, data });
    };
    for (name, list) in [(SEAM, &m.seams), (SHARP, &m.sharp)] {
        if list.is_empty() {
            continue;
        }
        let set: std::collections::HashSet<(usize, usize)> = list.iter().map(|&(a, b)| crate::mesh::edge_key(a, b)).collect();
        let data: Vec<f32> = edges.iter().map(|e| if set.contains(e) { 1.0 } else { 0.0 }).collect();
        push(mesh, name, Domain::Edge, AttrType::Bool, data);
    }
    let had_active_uvs = has_active_uvs(mesh);
    let maps = if m.uv_maps.is_empty() { usize::from(had_active_uvs) } else { m.uv_maps.len() };
    let active = if m.uv_maps.is_empty() { 0 } else { m.active_uv.min(m.uv_maps.len() - 1) };
    for k in 0..maps {
        let mut data = Vec::new();
        for (fi, f) in mesh.faces.iter().enumerate() {
            let uvs: Option<&[[f32; 2]]> = if k == active {
                (f.uvs.len() == f.verts.len()).then_some(&f.uvs[..])
            } else {
                m.uv_maps.get(k).and_then(|map| map.uvs.get(fi)).filter(|c| c.len() == f.verts.len()).map(|c| &c[..])
            };
            for ci in 0..f.verts.len() {
                match uvs {
                    Some(u) => data.extend_from_slice(&[u[ci][0], u[ci][1], 1.0]),
                    None => data.extend_from_slice(&[0.0, 0.0, 0.0]),
                }
            }
        }
        push(mesh, &uv_name(k), Domain::Corner, AttrType::Vec3, data);
    }
    if let Some(world) = marks::custom_normals_world(mesh) {
        let data: Vec<f32> = world.iter().flatten().flat_map(|n| [n.x as f32, n.y as f32, n.z as f32]).collect();
        push(mesh, NORMAL, Domain::Corner, AttrType::Vec3, data);
    }
    if m.face_strength.len() == mesh.faces.len() {
        let data: Vec<f32> = m.face_strength.iter().map(|&s| s as f32).collect();
        push(mesh, STRENGTH, Domain::Face, AttrType::Int, data);
    }
    Some(Before { topo: marks::topo_hash(mesh), marks: m, maps, active, had_active_uvs })
}

/// Whether any face has the active UV map (one UV per corner).
pub fn has_active_uvs(mesh: &PolyMesh) -> bool {
    mesh.faces.iter().any(|f| !f.uvs.is_empty() && f.uvs.len() == f.verts.len())
}

/// The hidden layer [`inject`] put the active UV map in, when there is one.
pub fn active_uv_layer(mesh: &PolyMesh) -> Option<String> {
    let m = &mesh.marks;
    let active = if marks::marks_valid(mesh) && !m.uv_maps.is_empty() { m.active_uv.min(m.uv_maps.len() - 1) } else { 0 };
    let name = uv_name(active);
    mesh.attrs.layers.iter().any(|l| l.role == Role::Internal && l.name == name).then_some(name)
}

/// Copy a boolean operand's active UV map into the hidden layer `name` (the input's active map,
/// [`active_uv_layer`]), so the faces taken from the operand keep its UVs, as in Blender. Returns
/// false (nothing added) when the operand has no UVs.
pub fn inject_operand_uvs(operand: &mut PolyMesh, name: &str) -> bool {
    if !has_active_uvs(operand) {
        return false;
    }
    at::refresh(operand);
    operand.attrs.layers.retain(|l| l.role != Role::Internal);
    let mut data = Vec::new();
    for f in &operand.faces {
        if f.uvs.len() == f.verts.len() {
            for uv in &f.uvs {
                data.extend_from_slice(&[uv[0], uv[1], 1.0]);
            }
        } else {
            for _ in &f.verts {
                data.extend_from_slice(&[0.0, 0.0, 0.0]);
            }
        }
    }
    operand.attrs.layers.push(Layer { name: name.to_string(), domain: Domain::Corner, ty: AttrType::Vec3, role: Role::Internal, data });
    true
}

/// Remove the hidden mark layers from `mesh` (returns them).
pub fn strip(mesh: &mut PolyMesh) -> Vec<Layer> {
    let valid = at::valid(mesh);
    let (taken, kept): (Vec<Layer>, Vec<Layer>) = std::mem::take(&mut mesh.attrs.layers).into_iter().partition(|l| l.role == Role::Internal);
    mesh.attrs.layers = kept;
    if valid { taken } else { Vec::new() }
}

/// Put the carried marks back on `out` (the op's result) and remove the hidden layers. `note` is
/// the position rule's note ([`crate::marks::MarksCarry::apply`]); the returned note lists only
/// what is still lost. The count is the new faces that had no old face to take UVs from and got
/// (0, 0), as in Blender: the caller names the part and the ops and says it once per part.
pub fn restore(out: &mut PolyMesh, before: &Before, note: Option<String>) -> (Option<String>, usize) {
    let layers = strip(out);
    let h = marks::topo_hash(out);
    if h == before.topo || layers.is_empty() || out.faces.is_empty() {
        return (note, 0);
    }
    let get = |name: &str| layers.iter().find(|l| l.name == name);
    marks::refresh(out);
    let edges = at::mesh_edges(out);
    for (name, kind) in [(SEAM, EdgeMark::Seam), (SHARP, EdgeMark::Sharp)] {
        if let Some(l) = get(name).filter(|l| l.len() == edges.len()) {
            let on: Vec<(usize, usize)> = edges.iter().enumerate().filter(|(i, _)| l.scalar(*i) > 0.5).map(|(_, &e)| e).collect();
            if !on.is_empty() {
                marks::set_edge_marks(out, kind, Some(&on), true);
            }
        }
    }
    let off = at::corner_offsets(out);
    let n_corners = off[out.faces.len()];
    let mut unset_uv = 0usize;
    // Active map: fill the faces the op left without UVs.
    if before.had_active_uvs {
        if let Some(l) = get(&uv_name(before.active)).filter(|l| l.len() == n_corners) {
            for (fi, f) in out.faces.iter_mut().enumerate() {
                if f.uvs.len() == f.verts.len() {
                    continue;
                }
                let cs: Vec<&[f32]> = (0..f.verts.len()).map(|ci| l.get(off[fi] + ci)).collect();
                if !cs.iter().all(|c| c[2] > 0.5) {
                    unset_uv += 1;
                }
                // A corner without a source (a boolean tool without UVs) gets (0, 0), as in
                // Blender, so the part keeps one UV per corner.
                f.uvs = cs.iter().map(|c| if c[2] > 0.5 { [c[0], c[1]] } else { [0.0, 0.0] }).collect();
            }
        }
    }
    // Inactive maps: when the op kept only the active one.
    let bm = &before.marks.uv_maps;
    let mut maps_back = 0;
    if bm.len() > 1 && out.marks.uv_maps.iter().all(|m| m.uvs.is_empty()) && out.marks.uv_maps.len() <= 1 {
        let mut maps = Vec::with_capacity(bm.len());
        let mut ok = true;
        for (k, m) in bm.iter().enumerate() {
            if k == before.active {
                maps.push(UvMap { name: m.name.clone(), uvs: Vec::new() });
                continue;
            }
            let Some(l) = get(&uv_name(k)).filter(|l| l.len() == n_corners) else {
                ok = false;
                break;
            };
            let uvs: Vec<Vec<[f32; 2]>> = out
                .faces
                .iter()
                .enumerate()
                .map(|(fi, f)| (0..f.verts.len()).map(|ci| {
                    let c = l.get(off[fi] + ci);
                    [c[0], c[1]]
                }).collect())
                .collect();
            maps.push(UvMap { name: m.name.clone(), uvs });
        }
        if ok && before.maps == bm.len() {
            out.marks.uv_maps = maps;
            out.marks.active_uv = before.active;
            maps_back = bm.len() - 1;
        }
    }
    // Custom normals: unless the op set its own.
    let mut normals_back = false;
    if !before.marks.custom_normals.is_empty() && out.marks.custom_normals.is_empty() {
        if let Some(l) = get(NORMAL).filter(|l| l.len() == n_corners) {
            // Auto normals only for corners that took no value (no source face).
            let any_zero = (0..n_corners).any(|i| {
                let c = l.get(i);
                c[0] * c[0] + c[1] * c[1] + c[2] * c[2] <= 1e-12
            });
            let auto = if any_zero { out.compute_corner_normals() } else { Vec::new() };
            let world: Vec<Vec<Vec3>> = out
                .faces
                .iter()
                .enumerate()
                .map(|(fi, f)| {
                    (0..f.verts.len())
                        .map(|ci| {
                            let c = l.get(off[fi] + ci);
                            let n = Vec3::new(c[0] as f64, c[1] as f64, c[2] as f64);
                            if n.len_sq() > 1e-12 { n.normalized() } else { auto[fi][ci] }
                        })
                        .collect()
                })
                .collect();
            marks::set_custom_normals(out, &world);
            normals_back = true;
        }
    }
    let mut strength_back = false;
    if !before.marks.face_strength.is_empty() && out.marks.face_strength.is_empty() {
        if let Some(l) = get(STRENGTH).filter(|l| l.len() == out.faces.len()) {
            // Faces without a source (an operand's) are medium, the default.
            out.marks.face_strength = (0..out.faces.len())
                .map(|fi| match l.scalar(fi).round() as i64 {
                    x @ 1..=3 => x as u8,
                    _ => 2,
                })
                .collect();
            strength_back = true;
        }
    }
    // What is still lost.
    let mut dropped = Vec::new();
    if bm.len() > 1 && maps_back == 0 && out.marks.uv_maps.iter().filter(|m| !m.uvs.is_empty()).count() == 0 {
        dropped.push(format!("{} inactive UV map(s)", bm.len() - 1));
    }
    if !before.marks.custom_normals.is_empty() && !normals_back && out.marks.custom_normals.is_empty() {
        dropped.push("custom normals".to_string());
    }
    if !before.marks.face_strength.is_empty() && !strength_back && out.marks.face_strength.is_empty() {
        dropped.push("face strengths".to_string());
    }
    if !before.marks.seams.is_empty() && out.marks.seams.is_empty() {
        dropped.push("seams".to_string());
    }
    if !before.marks.sharp.is_empty() && out.marks.sharp.is_empty() {
        dropped.push("sharp marks".to_string());
    }
    if out.marks.is_empty() {
        out.marks = MeshMarks::default();
    }
    let mut parts = Vec::new();
    if !dropped.is_empty() {
        parts.push(format!("topology changed; dropped {}", dropped.join(", ")));
    }
    (if parts.is_empty() { None } else { Some(format!("marks: {}", parts.join("; "))) }, unset_uv)
}
