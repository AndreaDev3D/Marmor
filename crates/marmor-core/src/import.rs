//! Pure-Rust, zero-external-crate 3D asset importers (`.glb`, `.obj`, `.stl`).
//! Designed for fast, deterministic headless server item processing & CAD round-tripping.

use crate::math::Vec3;
use crate::mesh::{Material, PolyMesh};
use crate::texture::{AlphaMode, MaterialMaps, Texture, UvTransform};
use serde_json::Value;
use smallvec::SmallVec;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

const MAX_IMPORT_BYTES: usize = 32 * 1024 * 1024;
const MAX_IMPORT_FACES: usize = 200_000;

fn ensure_outward_winding_if_closed(mesh: &mut PolyMesh) {
    let inv = crate::invariants::MeshInvariants::compute(mesh);
    if inv.boundary_edges == 0 && inv.signed_volume < 0.0 {
        mesh.flip_winding();
    }
}

/// One kept OBJ face: corners (weld representatives), per-corner normals, smoothing group, material.
type ObjFace = (SmallVec<[usize; 4]>, Vec<(usize, Option<usize>)>, Option<u32>, Option<String>);

/// The default weld: points on the same 1e-5 grid cell are one vertex.
pub const WELD_DISTANCE: f64 = 1e-5;

/// How an import joins points: `weld` is the grid spacing points are joined on (`None`: every
/// point of the file stays its own vertex); `yup` overrides a `.glb`'s up axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImportOptions {
    pub yup: Option<bool>,
    pub weld: Option<f64>,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self { yup: None, weld: Some(WELD_DISTANCE) }
    }
}

/// Grid cell of `v` at `scale` cells per unit (the default weld: 1e5, as always).
fn weld_key_at(v: Vec3, scale: f64) -> (i64, i64, i64) {
    ((v.x * scale).round() as i64, (v.y * scale).round() as i64, (v.z * scale).round() as i64)
}

/// Cells per unit for a weld distance (`None` = no weld), refusing a distance that is not a
/// positive finite number.
fn weld_scale(weld: Option<f64>) -> Result<Option<f64>, String> {
    match weld {
        None => Ok(None),
        Some(d) if d == WELD_DISTANCE => Ok(Some(1e5)),
        Some(d) if d.is_finite() && d > 0.0 => Ok(Some(1.0 / d)),
        Some(d) => Err(format!("weld distance must be a finite amount > 0 (got {d})")),
    }
}

/// Import a Wavefront `.obj` mesh from bytes (supports `v`, `f`, `v/vt/vn`, negative indices, n-gons).
/// Materials need the `.mtl` files: see [`read_obj_bytes_with_mtl`].
pub fn read_obj_bytes(bytes: &[u8]) -> Result<PolyMesh, String> {
    read_obj_bytes_with_mtl(bytes, &|_: &str| None)
}

/// [`read_obj_bytes`] with materials: `load_mtl` returns the text of a `mtllib` file by its name.
/// Faces take the material of the `usemtl` before them ([`crate::obj_mtl::read_mtl`]); a name no
/// library defines gets the default material under that name. Without any library found,
/// `usemtl` is ignored.
pub fn read_obj_bytes_with_mtl(bytes: &[u8], load_mtl: &dyn Fn(&str) -> Option<String>) -> Result<PolyMesh, String> {
    read_obj_bytes_opts(bytes, load_mtl, Some(WELD_DISTANCE))
}

/// [`read_obj_bytes_with_mtl`] with a weld distance (`None`: no weld). The vertices keep the
/// file's order: vertex k of the mesh is the k-th `v` line that a face uses (with a weld, the
/// first of the points joined into it); `v` lines no face uses are dropped.
pub fn read_obj_bytes_opts(bytes: &[u8], load_mtl: &dyn Fn(&str) -> Option<String>, weld: Option<f64>) -> Result<PolyMesh, String> {
    let weld_scale = weld_scale(weld)?;
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(format!("OBJ exceeds max size ({MAX_IMPORT_BYTES} bytes)"));
    }
    let text = std::str::from_utf8(bytes).map_err(|e| format!("OBJ invalid UTF-8: {e}"))?;
    let mut raw_verts: Vec<Vec3> = Vec::new();
    let mut mesh = PolyMesh::new();
    // `vn` normals and, per face, each corner's file vertex and normal (mapped to the welded
    // vertices once every `v` line is read).
    let mut raw_normals: Vec<Vec3> = Vec::new();
    let mut raw_faces: Vec<Vec<(usize, Option<usize>)>> = Vec::new();
    let mut face_normals: Vec<Vec<(usize, Option<usize>)>> = Vec::new();
    // Smoothing group (`s`) per kept face: `None` = flat (`s off` / `s 0`), before any `s` line too.
    let mut cur_group: Option<u32> = None;
    let mut any_s = false;
    let mut face_groups: Vec<Option<u32>> = Vec::new();
    // Materials: libraries found (`mtllib`), current `usemtl`, its name per kept face.
    let mut library: Vec<Material> = Vec::new();
    let mut any_lib = false;
    let mut cur_mtl: Option<String> = None;
    let mut face_mtl: Vec<Option<String>> = Vec::new();
    let mut raw_uvs: Vec<[f32; 2]> = Vec::new();
    let mut face_uvs: Vec<Vec<Option<[f32; 2]>>> = Vec::new();

    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let mut parts = l.split_whitespace();
        let Some(tag) = parts.next() else { continue };
        if tag == "v" {
            let x: f64 = parts.next().ok_or("OBJ v missing x")?.parse().map_err(|e| format!("OBJ v x: {e}"))?;
            let y: f64 = parts.next().ok_or("OBJ v missing y")?.parse().map_err(|e| format!("OBJ v y: {e}"))?;
            let z: f64 = parts.next().ok_or("OBJ v missing z")?.parse().map_err(|e| format!("OBJ v z: {e}"))?;
            if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                return Err("OBJ contains non-finite vertex coordinate".into());
            }
            raw_verts.push(Vec3::new(x, y, z));
        } else if tag == "mtllib" {
            for name in parts {
                if let Some(t) = load_mtl(name) {
                    any_lib = true;
                    library.extend(crate::obj_mtl::read_mtl(&t));
                }
            }
        } else if tag == "usemtl" {
            let name = l["usemtl".len()..].trim();
            cur_mtl = (!name.is_empty()).then(|| name.to_string());
        } else if tag == "s" {
            any_s = true;
            cur_group = match parts.next().unwrap_or("off") {
                "off" | "0" => None,
                g => Some(g.parse::<u32>().unwrap_or(1)),
            };
        } else if tag == "vt" {
            let mut c = [0.0f32; 2];
            for (k, slot) in c.iter_mut().enumerate() {
                *slot = parts.next().and_then(|s| s.parse().ok()).filter(|v: &f32| v.is_finite()).ok_or(format!("OBJ vt {k}: needs 2 numbers"))?;
            }
            raw_uvs.push(c);
        } else if tag == "vn" {
            let mut c = [0.0f64; 3];
            for (k, slot) in c.iter_mut().enumerate() {
                *slot = parts.next().ok_or("OBJ vn needs 3 components")?.parse().map_err(|e| format!("OBJ vn {k}: {e}"))?;
            }
            raw_normals.push(Vec3::new(c[0], c[1], c[2]));
        } else if tag == "f" {
            if raw_faces.len() >= MAX_IMPORT_FACES {
                return Err(format!("OBJ exceeds max face budget ({MAX_IMPORT_FACES})"));
            }
            let mut corner_n: Vec<(usize, Option<usize>)> = Vec::new();
            let mut corner_t: Vec<Option<[f32; 2]>> = Vec::new();
            for tok in parts {
                let idx_str = tok.split('/').next().unwrap_or("");
                // `v/vt/vn` or `v//vn`: the normal index (1-based, negative = from the end).
                let n_idx = tok.split('/').nth(2).and_then(|s| s.parse::<isize>().ok()).and_then(|r| {
                    if r > 0 && (r as usize) <= raw_normals.len() {
                        Some(r as usize - 1)
                    } else if r < 0 && r.unsigned_abs() <= raw_normals.len() {
                        Some(raw_normals.len() - r.unsigned_abs())
                    } else {
                        None
                    }
                });
                if idx_str.is_empty() {
                    continue;
                }
                let raw_idx: isize = idx_str.parse().map_err(|e| format!("OBJ face index '{tok}': {e}"))?;
                let vi = if raw_idx > 0 {
                    (raw_idx - 1) as usize
                } else if raw_idx < 0 {
                    let abs = raw_idx.unsigned_abs();
                    if abs > raw_verts.len() {
                        return Err(format!("OBJ negative vertex index {raw_idx} out of range"));
                    }
                    raw_verts.len() - abs
                } else {
                    return Err("OBJ vertex index 0 is invalid".into());
                };
                if vi >= raw_verts.len() {
                    return Err(format!("OBJ vertex index {raw_idx} out of range"));
                }
                corner_n.push((vi, n_idx));
                corner_t.push(tok.split('/').nth(1).and_then(|s| s.parse::<isize>().ok()).and_then(|r| {
                    let i = if r > 0 { r as usize - 1 } else { raw_uvs.len().checked_sub(r.unsigned_abs()).filter(|_| r < 0)? };
                    raw_uvs.get(i).copied()
                }));
            }
            raw_faces.push(corner_n);
            face_uvs.push(corner_t);
            face_groups.push(cur_group);
            face_mtl.push(cur_mtl.clone());
        }
    }
    // Vertices in file order: each `v` line joins the first earlier line in its weld cell; the
    // kept faces' points are then numbered in the order of their first `v` line.
    let mut rep: Vec<usize> = (0..raw_verts.len()).collect();
    if let Some(k) = weld_scale {
        let mut cells: HashMap<(i64, i64, i64), usize> = HashMap::new();
        for (vi, &p) in raw_verts.iter().enumerate() {
            rep[vi] = *cells.entry(weld_key_at(p, k)).or_insert(vi);
        }
    }
    // Faces: repeated corners (after the weld) dropped; faces left with fewer than 3 skipped.
    let mut kept: Vec<ObjFace> = Vec::new();
    let (groups_all, mtl_all) = (std::mem::take(&mut face_groups), std::mem::take(&mut face_mtl));
    let mut kept_uvs: Vec<Vec<[f32; 2]>> = Vec::new();
    for (((f, g), m), t) in raw_faces.iter().zip(groups_all).zip(mtl_all).zip(&face_uvs) {
        let mut face_verts: SmallVec<[usize; 4]> = SmallVec::new();
        let mut uvs: Vec<Option<[f32; 2]>> = Vec::with_capacity(f.len());
        let mut corner_n: Vec<(usize, Option<usize>)> = Vec::with_capacity(f.len());
        for (&(vi, n), t) in f.iter().zip(t) {
            let r = rep[vi];
            if face_verts.last().copied() != Some(r) {
                face_verts.push(r);
                uvs.push(*t);
            }
            corner_n.push((r, n));
        }
        if face_verts.len() >= 3 && face_verts.first() == face_verts.last() {
            face_verts.pop();
            uvs.pop();
        }
        if face_verts.len() >= 3 {
            kept.push((face_verts, corner_n, g, m));
            kept_uvs.push(uvs.into_iter().collect::<Option<Vec<_>>>().unwrap_or_default());
        }
    }
    let mut used = vec![false; raw_verts.len()];
    for (fv, _, _, _) in &kept {
        for &r in fv {
            used[r] = true;
        }
    }
    let mut map = vec![usize::MAX; raw_verts.len()];
    for (vi, &p) in raw_verts.iter().enumerate() {
        if used[vi] {
            map[vi] = mesh.add_vert(p);
        }
    }
    for ((fv, cn, g, m), uvs) in kept.into_iter().zip(kept_uvs) {
        let f = mesh.add_face(fv.iter().map(|&r| map[r]).collect::<SmallVec<[usize; 4]>>(), 0, Some("imported"));
        mesh.faces[f].uvs = uvs;
        face_normals.push(cn.into_iter().map(|(r, n)| (map[r], n)).collect());
        face_groups.push(g);
        face_mtl.push(m);
    }
    if mesh.faces.is_empty() {
        return Err("OBJ contained no valid faces".into());
    }
    if any_lib && face_mtl.iter().any(|m| m.is_some()) {
        // Slots in order of first use; faces before any `usemtl` take the default material.
        let mut names: Vec<Option<String>> = Vec::new();
        for (fi, m) in face_mtl.iter().enumerate() {
            let slot = match names.iter().position(|n| n == m) {
                Some(k) => k,
                None => {
                    names.push(m.clone());
                    names.len() - 1
                }
            };
            mesh.faces[fi].mat_id = slot as u16;
        }
        mesh.materials = names
            .iter()
            .map(|n| match n {
                Some(n) => library.iter().find(|m| &m.name == n).cloned().unwrap_or(Material { name: n.clone(), ..Material::default() }),
                None => Material::default(),
            })
            .collect();
    }
    ensure_outward_winding_if_closed(&mut mesh);
    if any_s {
        apply_obj_smoothing(&mut mesh, &face_groups);
    }
    apply_obj_normals(&mut mesh, &raw_normals, &face_normals);
    Ok(mesh)
}

/// `s` smoothing groups (as Blender reads them): all faces flat = flat shading; otherwise smooth
/// shading with sharp marks on the edges between different groups and around flat faces.
fn apply_obj_smoothing(mesh: &mut PolyMesh, groups: &[Option<u32>]) {
    if groups.len() != mesh.faces.len() {
        return;
    }
    if groups.iter().all(|g| g.is_none()) {
        mesh.smooth_angle_deg = None;
        return;
    }
    mesh.smooth_angle_deg = Some(180.0);
    let mut owner: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            owner.entry(crate::mesh::edge_key(f.verts[i], f.verts[(i + 1) % k])).or_default().push(fi);
        }
    }
    let sharp: Vec<(usize, usize)> = owner
        .into_iter()
        .filter(|(_, fs)| fs.len() == 2 && (groups[fs[0]].is_none() || groups[fs[1]].is_none() || groups[fs[0]] != groups[fs[1]]))
        .map(|(e, _)| e)
        .collect();
    if !sharp.is_empty() {
        crate::marks::set_edge_marks(mesh, crate::marks::EdgeMark::Sharp, Some(&sharp), true);
    }
}

/// `vn` normals given on every corner become the part's custom split normals (as Blender keeps
/// them on import); a file with no or partial normals keeps Marmor's own shading.
fn apply_obj_normals(mesh: &mut PolyMesh, normals: &[Vec3], faces: &[Vec<(usize, Option<usize>)>]) {
    if normals.is_empty() || faces.len() != mesh.faces.len() {
        return;
    }
    let mut world: Vec<Vec<Vec3>> = Vec::with_capacity(mesh.faces.len());
    for (f, corners) in mesh.faces.iter().zip(faces) {
        let mut cs = Vec::with_capacity(f.verts.len());
        for v in &f.verts {
            match corners.iter().find(|c| c.0 == *v).and_then(|c| c.1).map(|i| normals[i]) {
                Some(n) if n.is_finite() && n.len_sq() > 1e-18 => cs.push(n.normalized()),
                _ => return,
            }
        }
        world.push(cs);
    }
    crate::marks::set_custom_normals(mesh, &world);
}

/// Import a binary or ASCII `.stl` mesh from bytes with automatic vertex welding.
pub fn read_stl_bytes(bytes: &[u8]) -> Result<PolyMesh, String> {
    read_stl_bytes_opts(bytes, WELD_DISTANCE)
}

/// [`read_stl_bytes`] with a weld distance. STL stores each triangle's corners apart, so it is
/// always welded.
pub fn read_stl_bytes_opts(bytes: &[u8], weld: f64) -> Result<PolyMesh, String> {
    let cells = weld_scale(Some(weld))?.unwrap_or(1e5);
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(format!("STL exceeds max size ({MAX_IMPORT_BYTES} bytes)"));
    }
    // Check binary STL exact length match
    if bytes.len() >= 84 {
        let n_tris = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        if n_tris > 0 && n_tris <= MAX_IMPORT_FACES && 84 + n_tris * 50 == bytes.len() {
            let mut mesh = PolyMesh::new();
            let mut weld: HashMap<(i64, i64, i64), usize> = HashMap::with_capacity(n_tris);
            for i in 0..n_tris {
                let base = 84 + i * 50 + 12; // skip normal (12 bytes)
                let mut tri = [0usize; 3];
                for (k, slot) in tri.iter_mut().enumerate() {
                    let off = base + k * 12;
                    let x = f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]) as f64;
                    let y = f32::from_le_bytes([bytes[off + 4], bytes[off + 5], bytes[off + 6], bytes[off + 7]]) as f64;
                    let z = f32::from_le_bytes([bytes[off + 8], bytes[off + 9], bytes[off + 10], bytes[off + 11]]) as f64;
                    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                        return Err("STL contains non-finite vertex".into());
                    }
                    let p = Vec3::new(x, y, z);
                    *slot = *weld.entry(weld_key_at(p, cells)).or_insert_with(|| mesh.add_vert(p));
                }
                if tri[0] != tri[1] && tri[1] != tri[2] && tri[2] != tri[0] {
                    mesh.add_face(SmallVec::from_slice(&tri), 0, Some("imported"));
                }
            }
            if mesh.faces.is_empty() {
                return Err("binary STL contained no valid triangles".into());
            }
            ensure_outward_winding_if_closed(&mut mesh);
            return Ok(mesh);
        }
    }

    // Fallback: ASCII STL
    let text = std::str::from_utf8(bytes).map_err(|_| "STL is neither valid binary nor UTF-8 ASCII".to_string())?;
    let mut mesh = PolyMesh::new();
    let mut weld: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut cur: Vec<usize> = Vec::with_capacity(3);
    for line in text.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("vertex") {
            let mut nums = rest.split_whitespace();
            let x: f64 = nums.next().ok_or("ASCII STL vertex x")?.parse().map_err(|e| format!("STL x: {e}"))?;
            let y: f64 = nums.next().ok_or("ASCII STL vertex y")?.parse().map_err(|e| format!("STL y: {e}"))?;
            let z: f64 = nums.next().ok_or("ASCII STL vertex z")?.parse().map_err(|e| format!("STL z: {e}"))?;
            if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                return Err("ASCII STL contains non-finite vertex".into());
            }
            let p = Vec3::new(x, y, z);
            let vi = *weld.entry(weld_key_at(p, cells)).or_insert_with(|| mesh.add_vert(p));
            cur.push(vi);
            if cur.len() == 3 {
                if mesh.faces.len() >= MAX_IMPORT_FACES {
                    return Err(format!("STL exceeds max face budget ({MAX_IMPORT_FACES})"));
                }
                if cur[0] != cur[1] && cur[1] != cur[2] && cur[2] != cur[0] {
                    mesh.add_face(SmallVec::from_slice(&cur), 0, Some("imported"));
                }
                cur.clear();
            }
        }
    }
    if mesh.faces.is_empty() {
        return Err("STL contained no valid triangles".into());
    }
    ensure_outward_winding_if_closed(&mut mesh);
    Ok(mesh)
}

fn mat4_identity() -> [[f64; 4]; 4] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn mat4_mul(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut out = [[0.0; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c] + a[r][3] * b[3][c];
        }
    }
    out
}

fn mat4_transform_pt(m: &[[f64; 4]; 4], p: Vec3) -> Vec3 {
    Vec3::new(
        m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z + m[0][3],
        m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z + m[1][3],
        m[2][0] * p.x + m[2][1] * p.y + m[2][2] * p.z + m[2][3],
    )
}

fn mat4_det3(m: &[[f64; 4]; 4]) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

fn node_local_matrix(node: &Value) -> [[f64; 4]; 4] {
    if let Some(arr) = node.get("matrix").and_then(|v| v.as_array()) {
        if arr.len() == 16 {
            // glTF column-major matrix
            let mut m = mat4_identity();
            for c in 0..4 {
                for r in 0..4 {
                    m[r][c] = arr[c * 4 + r].as_f64().unwrap_or(if r == c { 1.0 } else { 0.0 });
                }
            }
            return m;
        }
    }
    let t = node
        .get("translation")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 3)
        .map(|a| [a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0), a[2].as_f64().unwrap_or(0.0)])
        .unwrap_or([0.0, 0.0, 0.0]);
    let s = node
        .get("scale")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 3)
        .map(|a| [a[0].as_f64().unwrap_or(1.0), a[1].as_f64().unwrap_or(1.0), a[2].as_f64().unwrap_or(1.0)])
        .unwrap_or([1.0, 1.0, 1.0]);
    let q = node
        .get("rotation")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 4)
        .map(|a| [a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0), a[2].as_f64().unwrap_or(0.0), a[3].as_f64().unwrap_or(1.0)])
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let qlen = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    let (qx, qy, qz, qw) = if qlen > 1e-12 {
        (q[0] / qlen, q[1] / qlen, q[2] / qlen, q[3] / qlen)
    } else {
        (0.0, 0.0, 0.0, 1.0)
    };
    let r00 = 1.0 - 2.0 * (qy * qy + qz * qz);
    let r01 = 2.0 * (qx * qy - qz * qw);
    let r02 = 2.0 * (qx * qz + qy * qw);
    let r10 = 2.0 * (qx * qy + qz * qw);
    let r11 = 1.0 - 2.0 * (qx * qx + qz * qz);
    let r12 = 2.0 * (qy * qz - qx * qw);
    let r20 = 2.0 * (qx * qz - qy * qw);
    let r21 = 2.0 * (qy * qz + qx * qw);
    let r22 = 1.0 - 2.0 * (qx * qx + qy * qy);
    [
        [r00 * s[0], r01 * s[1], r02 * s[2], t[0]],
        [r10 * s[0], r11 * s[1], r12 * s[2], t[1]],
        [r20 * s[0], r21 * s[1], r22 * s[2], t[2]],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// The images of a glTF file, read when a material first uses them.
struct GlbImages<'a> {
    gltf: &'a Value,
    bin: &'a [u8],
    cache: HashMap<usize, Option<Arc<Texture>>>,
    /// Pixels still allowed to be decoded for the preview.
    budget: usize,
}

impl GlbImages<'_> {
    /// Texture `ti`'s image; `None` when it is not a PNG or JPEG stored in the file.
    fn get(&mut self, ti: usize) -> Option<Arc<Texture>> {
        let src = self.gltf.get("textures")?.get(ti)?.get("source")?.as_u64()? as usize;
        if let Some(t) = self.cache.get(&src) {
            return t.clone();
        }
        let t = self.read(src).map(Arc::new);
        self.cache.insert(src, t.clone());
        t
    }

    fn read(&mut self, src: usize) -> Option<Texture> {
        let img = self.gltf.get("images")?.get(src)?;
        let bv = self.gltf.get("bufferViews")?.get(img.get("bufferView")?.as_u64()? as usize)?;
        let off = bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let end = off.checked_add(bv.get("byteLength")?.as_u64()? as usize)?;
        let name = img.get("name").and_then(|v| v.as_str()).unwrap_or("texture");
        Texture::imported(name, self.bin.get(off..end)?.to_vec(), &mut self.budget)
    }
}

/// Textures, alpha mode and clearcoat of a glTF material, and the UV set they use. All of a
/// material's textures share one UV set and transform here: the first texture's (one on another
/// UV set is left out). `None` when the material has nothing beyond its scalar values.
fn glb_material_maps(mval: &Value, images: &mut GlbImages<'_>) -> Option<(MaterialMaps, usize)> {
    // One occlusion map for the whole model on the second set, beside textures on the first.
    let second = |v: Option<&Value>| v.is_some_and(|v| v.get("texCoord").and_then(|t| t.as_u64()) == Some(1) && v.get("extensions").is_none());
    let others = ["normalTexture", "emissiveTexture"].map(|k| mval.get(k)).into_iter().chain(["baseColorTexture", "metallicRoughnessTexture"].map(|k| mval.get("pbrMetallicRoughness").and_then(|p| p.get(k))));
    let ao_apart = second(mval.get("occlusionTexture")) && !others.into_iter().any(second);
    let pbr = mval.get("pbrMetallicRoughness");
    let cc = mval.get("extensions").and_then(|e| e.get("KHR_materials_clearcoat"));
    let mut maps = MaterialMaps::default();
    let mut placed: Option<(usize, UvTransform)> = None;
    let mut slot = |info: Option<&Value>| -> Option<Arc<Texture>> {
        let info = info?;
        let tex = images.get(info.get("index")?.as_u64()? as usize)?;
        let xf = info.get("extensions").and_then(|e| e.get("KHR_texture_transform"));
        let set = xf.and_then(|x| x.get("texCoord")).or_else(|| info.get("texCoord")).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let (first, _) = *placed.get_or_insert_with(|| (set, xf.map(UvTransform::from_gltf).unwrap_or_default()));
        (first == set).then_some(tex)
    };
    let num = |v: Option<&Value>, key: &str, d: f64| v.and_then(|v| v.get(key)).and_then(|x| x.as_f64()).unwrap_or(d) as f32;
    maps.base_color = slot(pbr.and_then(|p| p.get("baseColorTexture")));
    maps.metallic_roughness = slot(pbr.and_then(|p| p.get("metallicRoughnessTexture")));
    maps.normal = slot(mval.get("normalTexture"));
    if !ao_apart {
        maps.occlusion = slot(mval.get("occlusionTexture"));
    }
    maps.emissive = slot(mval.get("emissiveTexture"));
    maps.clearcoat_map = slot(cc.and_then(|c| c.get("clearcoatTexture")));
    maps.normal_strength = num(mval.get("normalTexture"), "scale", 1.0);
    maps.ao_strength = num(mval.get("occlusionTexture"), "strength", 1.0);
    maps.clearcoat = num(cc, "clearcoatFactor", 0.0);
    maps.clearcoat_roughness = num(cc, "clearcoatRoughnessFactor", 0.0);
    maps.alpha = match mval.get("alphaMode").and_then(|v| v.as_str()) {
        Some("BLEND") => AlphaMode::Blend,
        Some("MASK") => AlphaMode::Mask(num(Some(mval), "alphaCutoff", 0.5)),
        _ => AlphaMode::Opaque,
    };
    let (set, uv) = placed.unwrap_or_default();
    maps.uv = uv;
    if ao_apart {
        maps.occlusion = mval.get("occlusionTexture").and_then(|t| t.get("index")?.as_u64()).and_then(|i| images.get(i as usize));
        maps.occlusion_uv2 = maps.occlusion.is_some();
    }
    let plain = !maps.has_textures() && maps.clearcoat == 0.0 && !matches!(maps.alpha, AlphaMode::Mask(_));
    (!plain).then_some((maps, set))
}

/// Decode `COLOR_0` in the primitive's vertex order. RGB is linear in glTF and sRGB on a Marmor layer.
fn read_glb_colors(gltf: &Value, bin: &[u8], id: &Value, count: usize) -> Result<Vec<[f32; 4]>, &'static str> {
    let uint = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or("invalid unsigned integer");
    let offset = |v: &Value| v.get("byteOffset").map(uint).unwrap_or(Ok(0));
    let acc = gltf["accessors"].get(uint(id)?).ok_or("missing accessor")?;
    if count == 0 || uint(&acc["count"])? != count {
        return Err("count must match POSITION");
    }
    let channels = match acc["type"].as_str() {
        Some("VEC3") => 3,
        Some("VEC4") => 4,
        _ => return Err("expected VEC3 or VEC4"),
    };
    let normalized = match acc.get("normalized") {
        Some(v) => v.as_bool().ok_or("invalid normalized flag")?,
        None => false,
    };
    let size = match (uint(&acc["componentType"])?, normalized) {
        (5126, false) => 4,
        (5123, true) => 2,
        (5121, true) => 1,
        _ => return Err("expected floats or normalized unsigned bytes or shorts"),
    };
    // Limit each read to the declared view, excluding neighbouring data and BIN padding.
    let buffer = &gltf["buffers"][0];
    let bounds = "buffer slice out of bounds";
    let bin = bin.get(..uint(&buffer["byteLength"])?).ok_or(bounds)?;
    let rows = |source: &Value, n: usize, unit: usize, width: usize, sparse: bool| {
        let view = gltf["bufferViews"].get(uint(&source["bufferView"])?).ok_or("missing buffer view")?;
        if uint(&view["buffer"])? != 0 || buffer.get("uri").is_some() {
            return Err("expected the embedded buffer");
        }
        if sparse && (view.get("byteStride").is_some() || view.get("target").is_some()) {
            return Err("sparse views must be tightly packed and have no target");
        }
        let stride = match view.get("byteStride") {
            None => width,
            Some(s) => {
                let step = uint(s)?;
                if !(width..=252).contains(&step) || step % 4 != 0 {
                    return Err("invalid byte stride");
                }
                step
            }
        };
        let start = offset(view)?;
        let local = offset(source)?;
        let alignment = if sparse { unit } else { 4 };
        if start % unit != 0 || local % alignment != 0 {
            return Err("misaligned component");
        }
        let end = start.checked_add(uint(&view["byteLength"])?).ok_or(bounds)?;
        let data = bin.get(start..end).and_then(|b| b.get(local..)).ok_or(bounds)?;
        if data.len() < width || (data.len() - width) / stride < n - 1 {
            return Err(bounds);
        }
        Ok(data.chunks(stride).take(n))
    };

    let width = channels * size;
    let decode = |row: &[u8]| {
        let mut rgba = [1.0; 4];
        for (c, b) in rgba.iter_mut().zip(row[..width].chunks_exact(size)) {
            *c = match size {
                1 => b[0] as f32 / 255.0,
                2 => u16::from_le_bytes([b[0], b[1]]) as f32 / 65535.0,
                _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            };
            if !(0.0..=1.0).contains(c) {
                return Err("expected finite values in 0..=1");
            }
        }
        Ok(crate::export::linear_rgba_to_srgb(rgba))
    };
    let mut colors = if acc.get("bufferView").is_some() {
        rows(acc, count, size, width, false)?.map(decode).collect::<Result<Vec<_>, _>>()?
    } else {
        if acc.get("byteOffset").is_some() || acc.get("sparse").is_none() {
            return Err("missing buffer view");
        }
        // Sparse-only accessors start at zero. RGB has implicit opaque alpha.
        vec![[0.0, 0.0, 0.0, if channels == 3 { 1.0 } else { 0.0 }]; count]
    };
    if let Some(sparse) = acc.get("sparse") {
        let n = uint(&sparse["count"])?;
        if n == 0 || n > count {
            return Err("invalid sparse count");
        }
        let indices = &sparse["indices"];
        let index_size = match uint(&indices["componentType"])? {
            5121 => 1,
            5123 => 2,
            5125 => 4,
            _ => return Err("expected unsigned sparse indices"),
        };
        let ids = rows(indices, n, index_size, index_size, true)?;
        let values = rows(&sparse["values"], n, size, width, true)?;
        let mut previous = None;
        for (b, row) in ids.zip(values) {
            let i = match index_size {
                1 => b[0] as usize,
                2 => u16::from_le_bytes([b[0], b[1]]) as usize,
                _ => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize,
            };
            if i >= count || previous.is_some_and(|p| i <= p) {
                return Err("sparse indices must be in bounds and strictly increasing");
            }
            colors[i] = decode(row)?;
            previous = Some(i);
        }
    }
    Ok(colors)
}

/// A `TEXCOORD` accessor (float, or normalised bytes / shorts) as Marmor UVs (origin bottom left).
fn read_glb_uvs(gltf: &Value, bin: &[u8], acc_i: usize) -> Option<Vec<[f32; 2]>> {
    let acc = gltf.get("accessors")?.get(acc_i)?;
    let bv = gltf.get("bufferViews")?.get(acc.get("bufferView")?.as_u64()? as usize)?;
    let int = |v: &Value, key: &str| v.get(key).and_then(|x| x.as_u64()).unwrap_or(0) as usize;
    let size = match int(acc, "componentType") {
        5126 => 4,
        5123 => 2,
        5121 => 1,
        _ => return None,
    };
    let stride = match int(bv, "byteStride") {
        0 => size * 2,
        s => s,
    };
    let start = int(bv, "byteOffset").checked_add(int(acc, "byteOffset"))?;
    let count = int(acc, "count");
    if count > MAX_IMPORT_FACES * 3 {
        return None;
    }
    let read = |o: usize| -> Option<f32> {
        let b = bin.get(o..o.checked_add(size)?)?;
        let x = match size {
            4 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            2 => u16::from_le_bytes([b[0], b[1]]) as f32 / 65535.0,
            _ => b[0] as f32 / 255.0,
        };
        Some(if x.is_finite() { x } else { 0.0 })
    };
    (0..count)
        .map(|i| {
            let o = start.checked_add(i.checked_mul(stride)?)?;
            Some([read(o)?, 1.0 - read(o + size)?])
        })
        .collect()
}

/// Import a glTF 2.0 binary `.glb` mesh from bytes (positions, triangle indices, node transforms,
/// PBR materials with the PNG / JPEG textures inside the file, and the UVs those textures use).
/// By default (`yup_override = None`), converts glTF 2.0 Y-up coordinates into Marmor's Z-up convention
/// `(x, y, z) -> (x, -z, y)`, while auto-detecting legacy `marmor-core 0.2`/`0.4` Z-up exports.
pub fn read_glb_bytes(bytes: &[u8]) -> Result<PolyMesh, String> {
    read_glb_bytes_with_opts(bytes, None)
}

/// Import a glTF 2.0 binary `.glb` mesh from bytes with an optional explicit `yup` axis override.
pub fn read_glb_bytes_with_opts(bytes: &[u8], yup_override: Option<bool>) -> Result<PolyMesh, String> {
    read_glb_bytes_opts(bytes, yup_override, Some(WELD_DISTANCE))
}

/// [`read_glb_bytes_with_opts`] with a weld distance in the file's units (`None`: no weld). The
/// vertices keep the file's order (each primitive's POSITION accessor in turn).
pub fn read_glb_bytes_opts(bytes: &[u8], yup_override: Option<bool>, weld_dist: Option<f64>) -> Result<PolyMesh, String> {
    let weld_scale = weld_scale(weld_dist)?;
    if bytes.len() < 20 {
        return Err("GLB too short".into());
    }
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(format!("GLB exceeds max size ({MAX_IMPORT_BYTES} bytes)"));
    }
    let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if magic != 0x4654_6C67 {
        return Err("GLB invalid magic header (expected 'glTF')".into());
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if version != 2 {
        return Err(format!("unsupported GLB version {version} (expected 2)"));
    }
    let mut off = 12usize;
    let mut json_slice: Option<&[u8]> = None;
    let mut bin_slice: Option<&[u8]> = None;
    while bytes.len().saturating_sub(off) >= 8 {
        let clen = u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]) as usize;
        let ctype = u32::from_le_bytes([bytes[off + 4], bytes[off + 5], bytes[off + 6], bytes[off + 7]]);
        off += 8;
        let end = off.checked_add(clen).ok_or("GLB chunk length overflow")?;
        if end > bytes.len() {
            return Err("GLB chunk length out of bounds".into());
        }
        let chunk = &bytes[off..end];
        if ctype == 0x4E4F_534A {
            json_slice = Some(chunk);
        } else if ctype == 0x004E_4942 {
            bin_slice = Some(chunk);
        }
        off = end;
    }
    let json_bytes = json_slice.ok_or("GLB missing JSON chunk")?;
    let bin = bin_slice.ok_or("GLB missing BIN chunk")?;
    let gltf: Value = serde_json::from_slice(json_bytes).map_err(|e| format!("GLB JSON parse: {e}"))?;

    // Determine whether to convert glTF Y-up -> Marmor Z-up: (x, y, z) -> (x, -z, y).
    // Standard glTF 2.0 is strictly Y-up; legacy marmor-core 0.2/0.4 GLBs without `asset.extras.marmor_yup`
    // were emitted Z-up and are preserved transparently for backwards compatibility.
    let convert_yup = if let Some(explicit) = yup_override {
        explicit
    } else if let Some(flag) = gltf
        .get("asset")
        .and_then(|a| a.get("extras"))
        .and_then(|e| e.get("marmor_yup"))
        .and_then(|v| v.as_bool())
    {
        flag
    } else {
        let gen = gltf
            .get("asset")
            .and_then(|a| a.get("generator"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        !(gen.starts_with("marmor-core 0.2") || gen.starts_with("marmor-core 0.4"))
    };

    let accessors = gltf.get("accessors").and_then(|v| v.as_array()).ok_or("GLB missing accessors")?;
    let buffer_views = gltf.get("bufferViews").and_then(|v| v.as_array()).ok_or("GLB missing bufferViews")?;
    let meshes_arr = gltf.get("meshes").and_then(|v| v.as_array()).ok_or("GLB missing meshes")?;
    let mats_arr = gltf.get("materials").and_then(|v| v.as_array());

    // Build node world transforms -> (mesh_idx, world_matrix) starting from active scene roots
    let mut mesh_instances: Vec<(usize, [[f64; 4]; 4])> = Vec::new();
    if let Some(nodes) = gltf.get("nodes").and_then(|v| v.as_array()) {
        let mut stack: Vec<(usize, [[f64; 4]; 4], usize)> = Vec::new();
        let active_scene_idx = gltf.get("scene").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        if let Some(root_nodes) = gltf
            .get("scenes")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.get(active_scene_idx).or_else(|| arr.first()))
            .and_then(|sc| sc.get("nodes"))
            .and_then(|v| v.as_array())
        {
            for rn in root_nodes.iter().rev() {
                if let Some(ri) = rn.as_u64().map(|x| x as usize) {
                    if ri < nodes.len() {
                        stack.push((ri, mat4_identity(), 0));
                    }
                }
            }
        }
        if stack.is_empty() {
            let mut has_parent = vec![false; nodes.len()];
            for n in nodes {
                if let Some(ch) = n.get("children").and_then(|v| v.as_array()) {
                    for c in ch {
                        if let Some(ci) = c.as_u64().map(|x| x as usize) {
                            if ci < has_parent.len() {
                                has_parent[ci] = true;
                            }
                        }
                    }
                }
            }
            for (i, &hp) in has_parent.iter().enumerate() {
                if !hp {
                    stack.push((i, mat4_identity(), 0));
                }
            }
        }
        const MAX_GLB_NODE_VISITS: usize = 16_384;
        const MAX_GLB_MESH_INSTANCES: usize = 4_096;
        let mut visits = 0usize;
        while let Some((ni, parent_m, depth)) = stack.pop() {
            if depth > 64 || ni >= nodes.len() {
                continue;
            }
            visits += 1;
            if visits > MAX_GLB_NODE_VISITS {
                return Err(format!(
                    "GLB node hierarchy exceeds max traversal budget ({MAX_GLB_NODE_VISITS}; possible cycle or DAG blowup)"
                ));
            }
            let local = node_local_matrix(&nodes[ni]);
            let world = mat4_mul(&parent_m, &local);
            if let Some(mi) = nodes[ni].get("mesh").and_then(|v| v.as_u64()) {
                if mesh_instances.len() >= MAX_GLB_MESH_INSTANCES {
                    return Err(format!(
                        "GLB exceeds max mesh instance budget ({MAX_GLB_MESH_INSTANCES})"
                    ));
                }
                mesh_instances.push((mi as usize, world));
            }
            if let Some(ch) = nodes[ni].get("children").and_then(|v| v.as_array()) {
                for c in ch {
                    if let Some(ci) = c.as_u64() {
                        if let Ok(ci_usize) = usize::try_from(ci) {
                            stack.push((ci_usize, world, depth + 1));
                        }
                    }
                }
            }
        }
    }
    if mesh_instances.is_empty() {
        for i in 0..meshes_arr.len() {
            mesh_instances.push((i, mat4_identity()));
        }
    }

    let mut out = PolyMesh::new();
    let mut weld: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut mat_map: HashMap<usize, u16> = HashMap::new();
    let mut images = GlbImages { gltf: &gltf, bin, cache: HashMap::new(), budget: crate::texture::MAX_LIVE_PIXELS_SANDBOX };
    // UV set read by each textured material slot.
    let mut uv_sets: HashMap<u16, usize> = HashMap::new();
    // The second UV map per face, for materials whose occlusion image is laid out on it.
    let mut second: Vec<Vec<[f32; 2]>> = Vec::new();
    let mut corner_colors = Vec::new();

    for (mesh_idx, world_m) in mesh_instances {
        let Some(mobj) = meshes_arr.get(mesh_idx) else { continue };
        let Some(prims) = mobj.get("primitives").and_then(|v| v.as_array()) else { continue };
        let flip_winding = mat4_det3(&world_m) < 0.0;
        for prim in prims {
            // Mode defaults to 4 (TRIANGLES)
            let mode = prim.get("mode").and_then(|v| v.as_u64()).unwrap_or(4);
            if mode != 4 {
                continue;
            }
            let Some(pos_acc_i) = prim.get("attributes").and_then(|a| a.get("POSITION")).and_then(|v| v.as_u64()) else {
                continue;
            };
            let pos_acc = accessors.get(pos_acc_i as usize).ok_or("GLB POSITION accessor OOB")?;
            let pos_bv_i = pos_acc.get("bufferView").and_then(|v| v.as_u64()).ok_or("GLB POSITION missing bufferView")? as usize;
            let pos_bv = buffer_views.get(pos_bv_i).ok_or("GLB POSITION bufferView OOB")?;
            let pos_count = usize::try_from(pos_acc.get("count").and_then(|v| v.as_u64()).unwrap_or(0))
                .map_err(|_| "GLB POSITION count overflow")?;
            let pos_bv_off = usize::try_from(pos_bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0))
                .map_err(|_| "GLB POSITION bufferView offset overflow")?;
            let pos_acc_off = usize::try_from(pos_acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0))
                .map_err(|_| "GLB POSITION accessor offset overflow")?;
            let pos_off = pos_bv_off.checked_add(pos_acc_off).ok_or("GLB POSITION offset overflow")?;
            let pos_stride = usize::try_from(pos_bv.get("byteStride").and_then(|v| v.as_u64()).unwrap_or(12))
                .map_err(|_| "GLB POSITION stride overflow")?;
            let pos_end = pos_count
                .checked_sub(1)
                .and_then(|last| last.checked_mul(pos_stride))
                .and_then(|span| pos_off.checked_add(span))
                .and_then(|end| end.checked_add(12));
            if pos_stride < 12 || pos_count == 0 || pos_end.is_none_or(|end| end > bin.len()) {
                return Err("GLB POSITION buffer slice out of bounds".into());
            }
            if pos_count > MAX_IMPORT_FACES * 3 {
                return Err(format!("GLB POSITION vertex count ({pos_count}) exceeds budget"));
            }

            let mut local_v: Vec<usize> = Vec::with_capacity(pos_count);
            for i in 0..pos_count {
                let p_off = pos_off + i * pos_stride;
                let x = f32::from_le_bytes([bin[p_off], bin[p_off + 1], bin[p_off + 2], bin[p_off + 3]]) as f64;
                let y = f32::from_le_bytes([bin[p_off + 4], bin[p_off + 5], bin[p_off + 6], bin[p_off + 7]]) as f64;
                let z = f32::from_le_bytes([bin[p_off + 8], bin[p_off + 9], bin[p_off + 10], bin[p_off + 11]]) as f64;
                if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                    return Err("GLB contains non-finite vertex".into());
                }
                let wp_raw = mat4_transform_pt(&world_m, Vec3::new(x, y, z));
                let wp = if convert_yup {
                    Vec3::new(wp_raw.x, -wp_raw.z, wp_raw.y)
                } else {
                    wp_raw
                };
                let vi = match weld_scale {
                    Some(k) => *weld.entry(weld_key_at(wp, k)).or_insert_with(|| out.add_vert(wp)),
                    None => out.add_vert(wp),
                };
                local_v.push(vi);
            }

            // Optional PBR material
            let mat_slot: Option<u16> = prim
                .get("material")
                .and_then(|v| v.as_u64())
                .map(|mi| mi as usize)
                .and_then(|mi| {
                    if let Some(&slot) = mat_map.get(&mi) {
                        return Some(slot);
                    }
                    let mval = mats_arr?.get(mi)?;
                    let pbr = mval.get("pbrMetallicRoughness");
                    let col = pbr
                        .and_then(|p| p.get("baseColorFactor"))
                        .and_then(|v| v.as_array())
                        .filter(|a| a.len() >= 3)
                        .map(|a| {
                            crate::export::linear_rgba_to_srgb([
                                a[0].as_f64().unwrap_or(0.7) as f32,
                                a[1].as_f64().unwrap_or(0.7) as f32,
                                a[2].as_f64().unwrap_or(0.7) as f32,
                                a.get(3).and_then(|x| x.as_f64()).unwrap_or(1.0) as f32,
                            ])
                        });
                    let maps = glb_material_maps(mval, &mut images);
                    // A missing factor is glTF's 1 where an image is multiplied by it.
                    let (no_col, no_metal, no_rough) = match &maps {
                        Some((m, _)) => {
                            let mr = m.metallic_roughness.is_some();
                            (if m.base_color.is_some() { [1.0; 4] } else { [0.72, 0.75, 0.80, 1.0] }, if mr { 1.0 } else { 0.0 }, if mr { 1.0 } else { 0.5 })
                        }
                        None => ([0.72, 0.75, 0.80, 1.0], 0.0, 0.5),
                    };
                    let metallic = pbr.and_then(|p| p.get("metallicFactor")).and_then(|v| v.as_f64()).unwrap_or(no_metal) as f32;
                    let roughness = pbr.and_then(|p| p.get("roughnessFactor")).and_then(|v| v.as_f64()).unwrap_or(no_rough) as f32;
                    let emissive = mval
                        .get("emissiveFactor")
                        .and_then(|v| v.as_array())
                        .filter(|a| a.len() >= 3)
                        .map(|a| [
                            crate::export::linear_to_srgb(a[0].as_f64().unwrap_or(0.0) as f32),
                            crate::export::linear_to_srgb(a[1].as_f64().unwrap_or(0.0) as f32),
                            crate::export::linear_to_srgb(a[2].as_f64().unwrap_or(0.0) as f32),
                        ])
                        .unwrap_or([0.0, 0.0, 0.0]);
                    let exts = mval.get("extensions");
                    let emissive_strength = exts
                        .and_then(|e| e.get("KHR_materials_emissive_strength"))
                        .and_then(|e| e.get("emissiveStrength"))
                        .and_then(|v| v.as_f64())
                        .unwrap_or(1.0) as f32;
                    let transmission = exts
                        .and_then(|e| e.get("KHR_materials_transmission"))
                        .and_then(|e| e.get("transmissionFactor"))
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0) as f32;
                    let ior = exts
                        .and_then(|e| e.get("KHR_materials_ior"))
                        .and_then(|e| e.get("ior"))
                        .and_then(|v| v.as_f64())
                        .unwrap_or(1.5) as f32;
                    let double_sided = mval
                        .get("doubleSided")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let name = mval.get("name").and_then(|v| v.as_str()).unwrap_or("imported_mat").to_string();
                    let slot = out.materials.len() as u16;
                    if let Some((_, set)) = maps.as_ref().filter(|(m, _)| m.has_textures()) {
                        uv_sets.insert(slot, *set);
                    }
                    out.materials.push(Material {
                        name,
                        color: col.unwrap_or(no_col),
                        metallic,
                        roughness,
                        emissive,
                        emissive_strength,
                        transmission,
                        ior,
                        double_sided,
                        maps: maps.map(|(m, _)| Arc::new(m)),
                        paint: None,
                    });
                    mat_map.insert(mi, slot);
                    Some(slot)
                });

            // The UV set the texture reads; without a texture the first, for one that comes later.
            let uvs: Option<Vec<[f32; 2]>> = Some(mat_slot.and_then(|s| uv_sets.get(&s)).copied().unwrap_or(0))
                .and_then(|set| prim.get("attributes")?.get(format!("TEXCOORD_{set}"))?.as_u64())
                .and_then(|a| read_glb_uvs(&gltf, bin, a as usize))
                .filter(|v| v.len() == pos_count);
            let uvs2: Option<Vec<[f32; 2]>> = mat_slot
                .filter(|s| out.materials.get(*s as usize).is_some_and(|m| m.maps.as_ref().is_some_and(|x| x.occlusion_uv2)))
                .and_then(|_| prim.get("attributes")?.get("TEXCOORD_1")?.as_u64())
                .and_then(|a| read_glb_uvs(&gltf, bin, a as usize))
                .filter(|v| v.len() == pos_count);

            let colors = prim["attributes"].get("COLOR_0")
                .map(|id| read_glb_colors(&gltf, bin, id, pos_count))
                .transpose().map_err(|why| format!("GLB COLOR_0: {why}"))?;

            // Read triangle indices (or non-indexed triples)
            let indices: Vec<usize> = if let Some(idx_acc_i) = prim.get("indices").and_then(|v| v.as_u64()) {
                let idx_acc = accessors.get(idx_acc_i as usize).ok_or("GLB indices accessor OOB")?;
                let idx_bv_i = idx_acc.get("bufferView").and_then(|v| v.as_u64()).ok_or("GLB indices missing bufferView")? as usize;
                let idx_bv = buffer_views.get(idx_bv_i).ok_or("GLB indices bufferView OOB")?;
                let count = usize::try_from(idx_acc.get("count").and_then(|v| v.as_u64()).unwrap_or(0))
                    .map_err(|_| "GLB indices count overflow")?;
                let ctype = idx_acc.get("componentType").and_then(|v| v.as_u64()).unwrap_or(5123);
                let idx_bv_off = usize::try_from(idx_bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0))
                    .map_err(|_| "GLB indices bufferView offset overflow")?;
                let idx_acc_off = usize::try_from(idx_acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0))
                    .map_err(|_| "GLB indices accessor offset overflow")?;
                let ioff = idx_bv_off.checked_add(idx_acc_off).ok_or("GLB indices offset overflow")?;
                let elem_sz = match ctype {
                    5121 => 1usize,
                    5123 => 2usize,
                    5125 => 4usize,
                    other => return Err(format!("GLB unsupported index componentType {other}")),
                };
                let iend = count.checked_mul(elem_sz).and_then(|n| ioff.checked_add(n));
                if iend.is_none_or(|end| end > bin.len()) {
                    return Err("GLB indices buffer out of bounds".into());
                }
                if count > MAX_IMPORT_FACES * 3 + 3 {
                    return Err(format!("GLB exceeds max face budget ({MAX_IMPORT_FACES})"));
                }
                let mut v = Vec::with_capacity(count);
                for i in 0..count {
                    let o = ioff + i * elem_sz;
                    let ix = match ctype {
                        5121 => bin[o] as usize,
                        5123 => u16::from_le_bytes([bin[o], bin[o + 1]]) as usize,
                        5125 => u32::from_le_bytes([bin[o], bin[o + 1], bin[o + 2], bin[o + 3]]) as usize,
                        _ => 0,
                    };
                    if ix >= local_v.len() {
                        return Err("GLB index exceeds POSITION count".into());
                    }
                    v.push(ix);
                }
                v
            } else {
                (0..pos_count).collect()
            };

            for corners in indices.chunks_exact(3) {
                let tri = [local_v[corners[0]], local_v[corners[1]], local_v[corners[2]]];
                if out.faces.len() >= MAX_IMPORT_FACES {
                    return Err(format!("GLB exceeds max face budget ({MAX_IMPORT_FACES})"));
                }
                if tri[0] != tri[1] && tri[1] != tri[2] && tri[2] != tri[0] {
                    let ordered = if flip_winding {
                        [tri[0], tri[2], tri[1]]
                    } else {
                        [tri[0], tri[1], tri[2]]
                    };
                    let fi = out.add_face(SmallVec::from_slice(&ordered), 0, Some("imported"));
                    if let Some(slot) = mat_slot {
                        out.faces[fi].mat_id = slot;
                    }
                    let order = if flip_winding { [0, 2, 1] } else { [0, 1, 2] };
                    if let Some(rgba) = &colors {
                        // Only allocate for coloured meshes. White leaves uncoloured primitives unchanged.
                        corner_colors.resize(fi * 3, [1.0; 4]);
                        corner_colors.extend(order.map(|k| rgba[corners[k]]));
                    }
                    if let Some(uv) = &uvs {
                        out.faces[fi].uvs = order.iter().map(|&k| uv[corners[k]]).collect();
                    }
                    if let Some(uv) = &uvs2 {
                        second.resize(fi, Vec::new());
                        second.push(order.iter().map(|&k| uv[corners[k]]).collect());
                    }
                }
            }
        }
    }

    if out.faces.is_empty() {
        return Err("GLB contained no triangle meshes".into());
    }
    if !corner_colors.is_empty() {
        use crate::attributes::{self, AttrType, Domain, Layer, Role};
        corner_colors.resize(out.faces.len() * 3, [1.0; 4]);
        attributes::refresh(&mut out);
        out.attrs.layers.push(Layer {
            name: "active".into(),
            domain: Domain::Corner,
            ty: AttrType::Color,
            role: Role::Generic,
            data: corner_colors.into_flattened(),
        });
    }
    let first = out.faces[0].verts[0];
    ensure_outward_winding_if_closed(&mut out);
    if !second.is_empty() {
        second.resize(out.faces.len(), Vec::new());
        if out.faces[0].verts[0] != first {
            second.iter_mut().for_each(|c| c.reverse());
        }
        crate::marks::set_second_uvs(&mut out, crate::bake::ao::UV_MAP, second);
    }
    Ok(out)
}

/// Import mesh bytes by format extension (`glb`, `obj`, `stl`) with optional `yup` override for `.glb`.
pub fn import_mesh_bytes_with_opts(bytes: &[u8], ext: &str, yup: Option<bool>) -> Result<PolyMesh, String> {
    import_mesh_bytes_opts(bytes, ext, &ImportOptions { yup, ..Default::default() }, &|_: &str| None)
}

/// Import mesh bytes by format extension with [`ImportOptions`]; `load_mtl` finds an OBJ's
/// `.mtl` libraries. STL is always welded (`weld: None` is refused).
pub fn import_mesh_bytes_opts(bytes: &[u8], ext: &str, opts: &ImportOptions, load_mtl: &dyn Fn(&str) -> Option<String>) -> Result<PolyMesh, String> {
    match ext.trim_start_matches('.').to_lowercase().as_str() {
        "glb" => read_glb_bytes_opts(bytes, opts.yup, opts.weld),
        "obj" => read_obj_bytes_opts(bytes, load_mtl, opts.weld),
        "stl" => match opts.weld {
            Some(d) => read_stl_bytes_opts(bytes, d),
            None => Err("an STL file is always welded (it stores every triangle's corners apart); give a weld distance or leave weld= out".into()),
        },
        other => Err(format!("unsupported import extension '.{other}' (supported: .glb, .obj, .stl)")),
    }
}

/// Import mesh bytes by format extension (`glb`, `obj`, `stl`).
pub fn import_mesh_bytes(bytes: &[u8], ext: &str) -> Result<PolyMesh, String> {
    import_mesh_bytes_with_opts(bytes, ext, None)
}

/// Import mesh file from disk by extension (`.glb`, `.obj`, `.stl`) with optional `yup` override for `.glb`.
pub fn import_mesh_with_opts(path: &Path, yup: Option<bool>) -> Result<PolyMesh, String> {
    import_mesh_opts(path, &ImportOptions { yup, ..Default::default() })
}

/// Import mesh file from disk by extension with [`ImportOptions`] (an OBJ's `.mtl` libraries are
/// read from beside it).
pub fn import_mesh_opts(path: &Path, opts: &ImportOptions) -> Result<PolyMesh, String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if ext.eq_ignore_ascii_case("obj") {
        // `.mtl` libraries next to the file.
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let load = |name: &str| -> Option<String> {
            let file = Path::new(name).file_name()?;
            std::fs::read_to_string(dir.join(file)).ok()
        };
        return import_mesh_bytes_opts(&bytes, ext, opts, &load);
    }
    import_mesh_bytes_opts(&bytes, ext, opts, &|_: &str| None)
}

/// Import mesh file from disk by extension (`.glb`, `.obj`, `.stl`).
pub fn import_mesh(path: &Path) -> Result<PolyMesh, String> {
    import_mesh_with_opts(path, None)
}
