//! Pure-Rust, zero-external-crate 3D asset importers (`.glb`, `.obj`, `.stl`).
//! Designed for fast, deterministic headless server item processing & CAD round-tripping.

use crate::fmath::Fmath;
use crate::import_rig::Rig;
use crate::math::Vec3;
use crate::mesh::{Material, PolyMesh};
use crate::texture::{AlphaMode, Finish, MaterialMaps, Texture, UvTransform};
use serde_json::Value;
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Weak};

const MAX_IMPORT_BYTES: usize = 32 * 1024 * 1024;
/// A `.glb` may be larger: most of it is images, which are counted in pixels (`GlbImages`). Its
/// description, the part that takes many times its size once read, keeps the limit above.
pub(crate) const MAX_GLB_BYTES: usize = 256 * 1024 * 1024;
/// Normals of a file within this angle of Marmor's own shading are that shading.
const SAME_SHADING_DEG: f64 = 1.0;
const MAX_IMPORT_FACES: usize = if cfg!(target_arch = "wasm32") { 200_000 } else { 1_000_000 };
const NOT_A_TREE: &str = "the nodes of the GLB are not a tree: some hang under several others, or under themselves";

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
#[derive(Clone, Debug, PartialEq)]
pub struct ImportOptions {
    pub yup: Option<bool>,
    pub weld: Option<f64>,
    /// The parts of a `.glb` to read, by name (`*` for any letters). None: all, but of a game asset
    /// only what one sees close up, not its lower levels and its collision shapes.
    pub parts: Vec<String>,
    /// Pixels of images to decode at most, those of `known` among them.
    pub pixels: usize,
    /// Images there are already: one that the file has too is shared.
    pub known: Vec<Arc<Texture>>,
}

thread_local! {
    static LEFT_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static UNSEEN: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    static READ: std::cell::RefCell<Vec<Weak<Texture>>> = const { std::cell::RefCell::new(Vec::new()) };
    static MOVES: std::cell::RefCell<Moves> = const { std::cell::RefCell::new(Moves { clips: Vec::new(), lost: 0, warning: None }) };
}

/// The clips of a file, and what of its movement could not be read.
#[derive(Default)]
pub struct Moves {
    pub clips: Vec<crate::animation::Clip>,
    /// Movements of nodes that are no bones, and of shapes.
    pub lost: usize,
    pub warning: Option<String>,
}

/// The clips of the last `.glb`, for the bones its parts have now.
pub fn moves_read() -> Moves {
    MOVES.with(|m| m.take())
}

/// The images the last `.glb` brought that were not in [`ImportOptions::known`].
pub(crate) fn images_read() -> Vec<Weak<Texture>> {
    READ.with(|r| r.take())
}

/// Which images of the last `.glb` were too many to be decoded, as a warning.
pub fn unseen_images() -> Option<String> {
    UNSEEN.with(|u| u.borrow_mut().take())
}

/// How many lower levels and collision shapes the last `.glb` had that were left out.
pub fn left_out() -> usize {
    LEFT_OUT.with(|l| l.replace(0))
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self { yup: None, weld: Some(WELD_DISTANCE), parts: Vec::new(), pixels: crate::texture::MAX_LIVE_PIXELS_SANDBOX, known: Vec::new() }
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
    // Marmor writes one object (`o`) for each part, and parts that lie on each other stay apart.
    let ours = text.lines().next().and_then(|l| l.strip_prefix("# Exported by ")).is_some_and(written_by_marmor);
    let mut object = 0usize;
    let mut object_of: Vec<usize> = Vec::new();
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
            object_of.push(object);
        } else if tag == "o" && ours {
            object += 1;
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
        let mut cells: HashMap<(usize, (i64, i64, i64)), usize> = HashMap::default();
        for (vi, &p) in raw_verts.iter().enumerate() {
            rep[vi] = *cells.entry((object_of[vi], weld_key_at(p, k))).or_insert(vi);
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
    if ours {
        take_apart(&mut mesh);
    }
    ensure_outward_winding_if_closed(&mut mesh);
    if any_s {
        apply_obj_smoothing(&mut mesh, &face_groups);
    }
    apply_obj_normals(&mut mesh, &raw_normals, &face_normals);
    if object > 1 {
        welcome_back(&mut mesh);
    }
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
    let mut owner: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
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
            let mut weld: HashMap<(i64, i64, i64), usize> = crate::hash::map_for(n_tris);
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
            let ours = bytes.starts_with(b"Marmor");
            if ours {
                take_apart(&mut mesh);
            }
            ensure_outward_winding_if_closed(&mut mesh);
            if ours {
                welcome_back(&mut mesh);
            }
            return Ok(mesh);
        }
    }

    // Fallback: ASCII STL
    let text = std::str::from_utf8(bytes).map_err(|_| "STL is neither valid binary nor UTF-8 ASCII".to_string())?;
    let mut mesh = PolyMesh::new();
    let mut weld: HashMap<(i64, i64, i64), usize> = HashMap::default();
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

pub(crate) fn mat4_mul(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut out = [[0.0; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c] + a[r][3] * b[3][c];
        }
    }
    out
}

pub(crate) fn mat4_transform_pt(m: &[[f64; 4]; 4], p: Vec3) -> Vec3 {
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

/// `n` on the surface that `m` moves: turned by the inverse transpose, unit length again.
fn mat4_transform_normal(m: &[[f64; 4]; 4], n: Vec3) -> Vec3 {
    let row = |r: usize| Vec3::new(m[r][0], m[r][1], m[r][2]);
    let (a, b, c) = (row(0), row(1), row(2));
    let w = Vec3::new(b.cross(c).dot(n), c.cross(a).dot(n), a.cross(b).dot(n));
    if w.len_sq() <= 1e-300 {
        return Vec3::ZERO;
    }
    w.normalized() * if mat4_det3(m) < 0.0 { -1.0 } else { 1.0 }
}

pub(crate) fn node_local_matrix(node: &Value) -> [[f64; 4]; 4] {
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

/// The images of a glTF file that the meshes to be read use, by their number in the file.
struct GlbImages<'a> {
    gltf: &'a Value,
    bin: &'a [u8],
    read: HashMap<usize, Option<Arc<Texture>>>,
}

/// The textures a material names, in the order of its keys.
fn textures_of(v: &Value, out: &mut Vec<u64>) {
    for (k, v) in v.as_object().into_iter().flatten() {
        match v.get("index").and_then(Value::as_u64) {
            Some(i) if k.ends_with("Texture") => out.push(i),
            _ => textures_of(v, out),
        }
    }
}

impl<'a> GlbImages<'a> {
    /// The images of `nodes`, of which at most `opts.pixels` are decoded: the colours of every
    /// material before anything else, for without them a part is white.
    fn new(gltf: &'a Value, bin: &'a [u8], nodes: &[Placed], opts: &ImportOptions) -> Self {
        let at = |key: &str, i: usize| gltf.get(key).and_then(|a| a.get(i));
        let index = |v: &Value, key: &str| v.get(key).and_then(Value::as_u64).map(|i| i as usize);
        let mut materials: Vec<usize> = nodes.iter().filter_map(|n| at("meshes", n.0)?.get("primitives")?.as_array()).flatten().filter_map(|p| index(p, "material")).collect();
        let mut seen = HashSet::default();
        materials.retain(|&m| seen.insert(m));
        let (mut colours, mut others) = (Vec::new(), Vec::new());
        for m in materials.into_iter().filter_map(|m| at("materials", m)) {
            colours.extend(m.get("pbrMetallicRoughness").and_then(|p| p.get("baseColorTexture")?.get("index")?.as_u64()));
            textures_of(m, &mut others);
        }
        let mut sources: Vec<usize> = colours.into_iter().chain(others).filter_map(|t| index(at("textures", t as usize)?, "source")).collect();
        let mut seen = HashSet::default();
        sources.retain(|&i| seen.insert(i));
        let bytes = |i: usize| -> Option<(&str, &[u8])> {
            let img = at("images", i)?;
            let view = at("bufferViews", index(img, "bufferView")?)?;
            let off = index(view, "byteOffset").unwrap_or(0);
            Some((img.get("name").and_then(Value::as_str).unwrap_or("texture"), bin.get(off..off.checked_add(index(view, "byteLength")?)?)?))
        };
        let pixels = |t: &Arc<Texture>| t.size().map_or(0, |(w, h)| w * h);
        let same: Vec<Option<&Arc<Texture>>> = sources.iter().map(|&i| bytes(i).and_then(|(_, b)| opts.known.iter().filter(|t| t.bytes == b).max_by_key(|t| pixels(t)))).collect();
        // However full the scene is, a new file gets what the smallest limit gives. Only a file that is
        // read again does not get more than the first time, unless it is asked for some of its parts.
        let mut room = opts.pixels.saturating_sub(opts.known.iter().map(pixels).sum());
        let mut left = room.max(opts.pixels.min(crate::texture::MAX_LIVE_PIXELS_SANDBOX));
        let mut unseen: Vec<&str> = Vec::new();
        let decode: Vec<bool> = sources
            .iter()
            .zip(&same)
            .map(|(&i, same)| {
                let Some((name, b)) = bytes(i) else { return false };
                if same.is_some_and(|t| t.size().is_some()) {
                    return false;
                }
                let Some(px) = crate::texture::importable_pixels(b) else { return false };
                let fits = px <= if same.is_some() && opts.parts.is_empty() { room } else { left };
                if fits {
                    left = left.saturating_sub(px);
                    room = room.saturating_sub(px);
                } else {
                    unseen.push(name);
                }
                fits
            })
            .collect();
        if !unseen.is_empty() {
            let more = if unseen.len() > 6 { format!(" and {} more", unseen.len() - 6) } else { String::new() };
            UNSEEN.with(|u| *u.borrow_mut() = Some(format!("more than {} megapixels of images in the scene; not shown and not baked, only kept: {}{more} (parts=[...] reads a part of the file)", opts.pixels >> 20, unseen[..unseen.len().min(6)].join(", "))));
        }
        let read = crate::par::each(sources.len(), |k| match same[k] {
            Some(t) if !decode[k] => Some(Arc::clone(t)),
            _ => bytes(sources[k]).and_then(|(name, b)| Texture::imported(name, b.to_vec(), decode[k])).map(Arc::new),
        });
        READ.with(|r| *r.borrow_mut() = read.iter().flatten().filter(|t| !opts.known.iter().any(|k| Arc::ptr_eq(k, t))).map(Arc::downgrade).collect());
        Self { gltf, bin, read: sources.into_iter().zip(read).collect() }
    }

    /// Texture `ti`'s image; `None` when it is not a PNG or JPEG stored in the file.
    fn get(&self, ti: usize) -> Option<Arc<Texture>> {
        let src = self.gltf.get("textures")?.get(ti)?.get("source")?.as_u64()? as usize;
        self.read.get(&src)?.clone()
    }
}

/// Textures, alpha mode and clearcoat of a glTF material, and the UV set they use. All of a
/// material's textures share one UV set and transform here: the first texture's (one on another
/// UV set is left out). `None` when the material has nothing beyond its scalar values.
fn glb_material_maps(mval: &Value, images: &GlbImages<'_>) -> Option<(MaterialMaps, usize)> {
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
    maps.clearcoat_roughness_map = slot(cc.and_then(|c| c.get("clearcoatRoughnessTexture")));
    let ext = |name: &str| mval.get("extensions").and_then(|e| e.get(name));
    let (sheen, film) = (ext("KHR_materials_sheen"), ext("KHR_materials_iridescence"));
    // Colour and roughness of the sheen are one image here.
    maps.sheen_map = slot(sheen.and_then(|c| c.get("sheenColorTexture")));
    maps.iridescence_map = slot(film.and_then(|c| c.get("iridescenceTexture")));
    maps.transmission_map = slot(ext("KHR_materials_transmission").and_then(|c| c.get("transmissionTexture")));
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
    let rgb = |v: Option<&Value>, key: &str, d: [f32; 3]| -> [f32; 3] {
        let a = v.and_then(|v| v.get(key)).and_then(|x| x.as_array());
        std::array::from_fn(|k| a.and_then(|a| a.get(k)).and_then(|x| x.as_f64()).map_or(d[k], |x| x as f32))
    };
    let (aniso, volume, spec) = (ext("KHR_materials_anisotropy"), ext("KHR_materials_volume"), ext("KHR_materials_specular"));
    maps.finish = Finish {
        sheen: rgb(sheen, "sheenColorFactor", [0.0; 3]),
        sheen_roughness: num(sheen, "sheenRoughnessFactor", 0.0),
        anisotropy: num(aniso, "anisotropyStrength", 0.0),
        anisotropy_turn: num(aniso, "anisotropyRotation", 0.0).to_degrees(),
        iridescence: num(film, "iridescenceFactor", 0.0),
        iridescence_ior: num(film, "iridescenceIor", 1.3),
        iridescence_thickness: num(film, "iridescenceThicknessMaximum", 400.0),
        thickness: num(volume, "thicknessFactor", 0.0),
        tint: rgb(volume, "attenuationColor", [1.0; 3]),
        tint_distance: num(volume, "attenuationDistance", 0.0),
        specular: num(spec, "specularFactor", 1.0),
        specular_color: rgb(spec, "specularColorFactor", [1.0; 3]),
        dispersion: num(ext("KHR_materials_dispersion"), "dispersion", 0.0),
    };
    let plain = !maps.has_textures() && maps.clearcoat == 0.0 && maps.finish.is_plain() && !matches!(maps.alpha, AlphaMode::Mask(_));
    (!plain).then_some((maps, set))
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

/// The unit normals of accessor `acc_i` (float, or normalized bytes or shorts); zero where the file
/// has none that can be used.
fn read_glb_normals(gltf: &Value, bin: &[u8], acc_i: usize) -> Option<Vec<Vec3>> {
    let acc = gltf.get("accessors")?.get(acc_i)?;
    let bv = gltf.get("bufferViews")?.get(acc.get("bufferView")?.as_u64()? as usize)?;
    let int = |v: &Value, key: &str| v.get(key).and_then(|x| x.as_u64()).unwrap_or(0) as usize;
    let size = match int(acc, "componentType") {
        5126 => 4,
        5122 => 2,
        5120 => 1,
        _ => return None,
    };
    let stride = match int(bv, "byteStride") {
        0 => size * 3,
        s => s,
    };
    let start = int(bv, "byteOffset").checked_add(int(acc, "byteOffset"))?;
    let count = int(acc, "count");
    if count > MAX_IMPORT_FACES * 3 || acc.get("type")?.as_str() != Some("VEC3") {
        return None;
    }
    let read = |o: usize| -> Option<f64> {
        let b = bin.get(o..o.checked_add(size)?)?;
        Some(match size {
            4 => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            2 => f64::from(i16::from_le_bytes([b[0], b[1]])) / 32767.0,
            _ => f64::from(b[0] as i8) / 127.0,
        })
    };
    (0..count)
        .map(|i| {
            let o = start.checked_add(i.checked_mul(stride)?)?;
            let n = Vec3::new(read(o)?, read(o + size)?, read(o + 2 * size)?);
            Some(if n.is_finite() && n.len_sq() > 1e-12 { n.normalized() } else { Vec3::ZERO })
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
    read_glb_bytes_opts(bytes, &ImportOptions { yup: yup_override, ..Default::default() })
}

/// A mesh in a file: the name of its node, that of the node above, and where it stands.
struct Hung {
    name: String,
    under: Option<String>,
    at: Placed,
}

/// Of the meshes in a file the ones to read, each with its name.
fn wanted(all: Vec<Hung>, parts: &[String]) -> Result<Vec<(String, Placed)>, String> {
    let names: Vec<String> = all.iter().map(|a| a.name.clone()).collect();
    let hung: Vec<(&str, Option<&str>)> = all.iter().map(|a| (a.name.as_str(), a.under.as_deref())).collect();
    if let Some(p) = parts.iter().find(|p| !names.iter().any(|n| crate::game_ready::fits(p, n))) {
        let more = if names.len() > 40 { format!(" and {} more", names.len() - 40) } else { String::new() };
        return Err(format!("parts=: no part of the file fits '{p}' (parts: {}{more})", names[..names.len().min(40)].join(", ")));
    }
    let has = |n: &str| names.iter().any(|x| x == n);
    let far = |n: &str| {
        crate::rig::lower_level(n).is_some_and(|s| has(s) || has(&format!("{s}_LOD0"))) || crate::rig::collision_of(n).is_some_and(|s| crate::rig::has_full_level(s, hung.iter().copied()))
    };
    let count = all.len();
    let out: Vec<_> = all.iter().filter(|a| if parts.is_empty() { !far(&a.name) } else { parts.iter().any(|p| crate::game_ready::fits(p, &a.name)) }).map(|a| (a.name.clone(), a.at)).collect();
    if parts.is_empty() {
        LEFT_OUT.with(|l| l.set(count - out.len()));
    }
    Ok(out)
}

/// [`read_glb_bytes_with_opts`] with a weld distance in the file's units (`None`: no weld) and a
/// choice of parts. The vertices keep the file's order (each primitive's POSITION accessor in turn).
pub fn read_glb_bytes_opts(bytes: &[u8], opts: &ImportOptions) -> Result<PolyMesh, String> {
    let (gltf, bin) = open_glb(bytes)?;
    let nodes: Vec<Placed> = wanted(glb_nodes(&gltf)?, &opts.parts)?.into_iter().map(|n| n.1).collect();
    let (out, rig) = read_glb_nodes(&GlbImages::new(&gltf, bin, &nodes, opts), &nodes, opts)?;
    keep_moves(&gltf, bin, vec![(String::new(), rig)]);
    if out.faces.is_empty() {
        return Err("GLB contained no triangle meshes".into());
    }
    Ok(out)
}

/// The meshes of a `.glb` one by one, each with the name of its node: a scene as its parts.
pub fn read_glb_parts(bytes: &[u8], opts: &ImportOptions) -> Result<Vec<(String, PolyMesh)>, String> {
    left_out();
    let (gltf, bin) = open_glb(bytes)?;
    unseen_images();
    let nodes = wanted(glb_nodes(&gltf)?, &opts.parts)?;
    let images = GlbImages::new(&gltf, bin, &nodes.iter().map(|n| n.1).collect::<Vec<_>>(), opts);
    let mut out: Vec<(String, PolyMesh)> = Vec::new();
    let mut rigs = Vec::new();
    let mut taken: HashMap<String, usize> = HashMap::default();
    let mut faces = 0;
    for (name, at) in nodes {
        let (mesh, rig) = read_glb_nodes(&images, &[at], opts)?;
        if mesh.faces.is_empty() {
            continue;
        }
        faces += mesh.faces.len();
        if faces > 10 * MAX_IMPORT_FACES {
            return Err(format!("GLB exceeds max face budget ({})", 10 * MAX_IMPORT_FACES));
        }
        let name = if name.trim().is_empty() { "model".to_string() } else { name };
        // Nodes may share a name, parts may not.
        let mut own = name.clone();
        while taken.contains_key(&own) {
            let n = taken.entry(name.clone()).or_insert(1);
            *n += 1;
            own = format!("{name}_{n}");
        }
        taken.insert(own.clone(), 1);
        rigs.push((own.clone(), rig));
        out.push((own, mesh));
    }
    if out.is_empty() {
        return Err("GLB contained no triangle meshes".into());
    }
    keep_moves(&gltf, bin, rigs);
    Ok(out)
}

/// The description and the data of a `.glb`.
fn open_glb(bytes: &[u8]) -> Result<(Value, &[u8]), String> {
    if bytes.len() < 20 {
        return Err("GLB too short".into());
    }
    if bytes.len() > MAX_GLB_BYTES {
        return Err(format!("GLB exceeds max size ({MAX_GLB_BYTES} bytes)"));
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
    if json_bytes.len() > MAX_IMPORT_BYTES {
        return Err(format!("GLB description (JSON chunk) exceeds max size ({MAX_IMPORT_BYTES} bytes)"));
    }
    let bin = bin_slice.ok_or("GLB missing BIN chunk")?;
    let gltf: Value = serde_json::from_slice(json_bytes).map_err(|e| format!("GLB JSON parse: {e}"))?;
    Ok((gltf, bin))
}

/// A mesh of the file by its number, where a node puts it, and its skin.
type Placed = (usize, [[f64; 4]; 4], Option<usize>);

/// The nodes that hold a mesh, each with its name.
fn glb_nodes(gltf: &Value) -> Result<Vec<Hung>, String> {
    let meshes_arr = gltf.get("meshes").and_then(|v| v.as_array()).ok_or("GLB missing meshes")?;
    // Build node world transforms -> (mesh_idx, world_matrix) starting from active scene roots
    let mut mesh_instances: Vec<Hung> = Vec::new();
    if let Some(nodes) = gltf.get("nodes").and_then(|v| v.as_array()) {
        // A node, where the one above it stands, how deep it hangs, and the one above.
        type Next = (usize, [[f64; 4]; 4], usize, Option<usize>);
        let mut stack: Vec<Next> = Vec::new();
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
                        stack.push((ri, mat4_identity(), 0, None));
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
                    stack.push((i, mat4_identity(), 0, None));
                }
            }
        }
        // Taking away the nodes that hang on none, again and again, leaves those that hang on
        // themselves, alone or in a ring.
        let children = |i: usize| nodes[i].get("children").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|c| c.as_u64()).map(|c| c as usize).filter(|&c| c < nodes.len());
        let mut above = vec![0usize; nodes.len()];
        (0..nodes.len()).flat_map(children).for_each(|c| above[c] += 1);
        let mut free: Vec<usize> = (0..nodes.len()).filter(|&i| above[i] == 0).collect();
        let mut taken = 0;
        while let Some(i) = free.pop() {
            taken += 1;
            for c in children(i) {
                above[c] -= 1;
                if above[c] == 0 {
                    free.push(c);
                }
            }
        }
        if taken < nodes.len() {
            return Err(NOT_A_TREE.into());
        }
        const MAX_GLB_MESH_INSTANCES: usize = 4_096;
        // A tree hangs every node once, and bones are nodes too. More than that are nodes under
        // several others.
        let most = nodes.len() + 16_384;
        let mut hung = 0usize;
        while let Some((ni, parent_m, depth, above)) = stack.pop() {
            if depth > 64 || ni >= nodes.len() {
                continue;
            }
            let local = node_local_matrix(&nodes[ni]);
            let world = mat4_mul(&parent_m, &local);
            if let Some(mi) = nodes[ni].get("mesh").and_then(|v| v.as_u64()) {
                if mesh_instances.len() >= MAX_GLB_MESH_INSTANCES {
                    return Err(format!(
                        "GLB exceeds max mesh instance budget ({MAX_GLB_MESH_INSTANCES})"
                    ));
                }
                let name = |i: usize| nodes[i].get("name").and_then(|v| v.as_str()).map(str::to_string);
                mesh_instances.push(Hung { name: name(ni).unwrap_or_default(), under: above.and_then(name), at: (mi as usize, world, nodes[ni].get("skin").and_then(Value::as_u64).map(|s| s as usize)) });
            }
            if let Some(ch) = nodes[ni].get("children").and_then(|v| v.as_array()) {
                hung += ch.len();
                if hung > most {
                    return Err(NOT_A_TREE.into());
                }
                for c in ch {
                    if let Some(ci) = c.as_u64() {
                        if let Ok(ci_usize) = usize::try_from(ci) {
                            stack.push((ci_usize, world, depth + 1, Some(ni)));
                        }
                    }
                }
            }
        }
    }
    if mesh_instances.is_empty() {
        for i in 0..meshes_arr.len() {
            mesh_instances.push(Hung { name: String::new(), under: None, at: (i, mat4_identity(), None) });
        }
    }
    Ok(mesh_instances)
}

/// The meshes at `nodes` as one part (empty when they hold no triangles).
fn read_glb_nodes(images: &GlbImages, nodes: &[Placed], opts: &ImportOptions) -> Result<(PolyMesh, Rig), String> {
    let (gltf, bin) = (images.gltf, images.bin);
    let weld_scale = weld_scale(opts.weld)?;
    // Determine whether to convert glTF Y-up -> Marmor Z-up: (x, y, z) -> (x, -z, y).
    // Standard glTF 2.0 is strictly Y-up; legacy marmor-core 0.2/0.4 GLBs without `asset.extras.marmor_yup`
    // were emitted Z-up and are preserved transparently for backwards compatibility.
    let gen = gltf
        .get("asset")
        .and_then(|a| a.get("generator"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let convert_yup = if let Some(explicit) = opts.yup {
        explicit
    } else if let Some(flag) = gltf
        .get("asset")
        .and_then(|a| a.get("extras"))
        .and_then(|e| e.get("marmor_yup"))
        .and_then(|v| v.as_bool())
    {
        flag
    } else {
        !(gen.starts_with("marmor-core 0.2") || gen.starts_with("marmor-core 0.4"))
    };

    let accessors = gltf.get("accessors").and_then(|v| v.as_array()).ok_or("GLB missing accessors")?;
    let buffer_views = gltf.get("bufferViews").and_then(|v| v.as_array()).ok_or("GLB missing bufferViews")?;
    let meshes_arr = gltf.get("meshes").and_then(|v| v.as_array()).ok_or("GLB missing meshes")?;
    let mats_arr = gltf.get("materials").and_then(|v| v.as_array());

    let mut out = PolyMesh::new();
    // Marmor writes one node for each part, and parts that lie on each other stay apart.
    let ours = written_by_marmor(gen);
    let mut weld: HashMap<(usize, (i64, i64, i64)), usize> = HashMap::default();
    let mut mat_map: HashMap<usize, u16> = HashMap::default();
    // UV set read by each textured material slot.
    let mut uv_sets: HashMap<u16, usize> = HashMap::default();
    // The second UV map per face, for materials whose occlusion image is laid out on it.
    let mut second: Vec<Vec<[f32; 2]>> = Vec::new();
    // The file's normals per face corner, in the scene; a face without them has an empty list.
    let mut shading: Vec<Vec<Vec3>> = Vec::new();

    let mut rig = Rig::default();
    for (ni, &(mesh_idx, world_m, skin)) in nodes.iter().enumerate() {
        let part = if ours { ni } else { 0 };
        let Some(mobj) = meshes_arr.get(mesh_idx) else { continue };
        let Some(prims) = mobj.get("primitives").and_then(|v| v.as_array()) else { continue };
        let flip_winding = mat4_det3(&world_m) < 0.0;
        let in_model = if convert_yup { mat4_mul(&[[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]], &world_m) } else { world_m };
        let joints = skin.and_then(|s| rig.skin(gltf, bin, s, &in_model));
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
                    Some(k) => *weld.entry((part, weld_key_at(wp, k))).or_insert_with(|| out.add_vert(wp)),
                    None => out.add_vert(wp),
                };
                local_v.push(vi);
            }
            if let Some(bones) = &joints {
                rig.weigh(gltf, bin, prim, bones, &local_v);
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
                    let maps = glb_material_maps(mval, images);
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
                .and_then(|a| read_glb_uvs(gltf, bin, a as usize))
                .filter(|v| v.len() == pos_count);
            let uvs2: Option<Vec<[f32; 2]>> = mat_slot
                .filter(|s| out.materials.get(*s as usize).is_some_and(|m| m.maps.as_ref().is_some_and(|x| x.occlusion_uv2)))
                .and_then(|_| prim.get("attributes")?.get("TEXCOORD_1")?.as_u64())
                .and_then(|a| read_glb_uvs(gltf, bin, a as usize))
                .filter(|v| v.len() == pos_count);

            let normals: Option<Vec<Vec3>> = prim
                .get("attributes")
                .and_then(|a| a.get("NORMAL")?.as_u64())
                .and_then(|a| read_glb_normals(gltf, bin, a as usize))
                .filter(|v| v.len() == pos_count)
                .map(|v| {
                    let turned = v.into_iter().map(|n| mat4_transform_normal(&world_m, n));
                    if convert_yup { turned.map(|n| Vec3::new(n.x, -n.z, n.y)).collect() } else { turned.collect() }
                });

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
                    if let Some(uv) = &uvs {
                        let order = if flip_winding { [0, 2, 1] } else { [0, 1, 2] };
                        out.faces[fi].uvs = order.iter().map(|&k| uv[corners[k]]).collect();
                    }
                    if let Some(uv) = &uvs2 {
                        let order = if flip_winding { [0, 2, 1] } else { [0, 1, 2] };
                        second.resize(fi, Vec::new());
                        second.push(order.iter().map(|&k| uv[corners[k]]).collect());
                    }
                    if let Some(n) = &normals {
                        let order = if flip_winding { [0, 2, 1] } else { [0, 1, 2] };
                        shading.resize(fi, Vec::new());
                        shading.push(order.iter().map(|&k| n[corners[k]]).collect());
                    }
                }
            }
        }
    }

    if out.faces.is_empty() {
        return Ok((out, rig));
    }
    let copies = if ours { take_apart(&mut out) } else { Vec::new() };
    let first = out.faces[0].verts[0];
    ensure_outward_winding_if_closed(&mut out);
    let turned = out.faces[0].verts[0] != first;
    if !shading.is_empty() {
        shading.resize(out.faces.len(), Vec::new());
        if turned {
            shading.iter_mut().for_each(|c| c.reverse());
        }
        keep_file_normals(&mut out, shading);
    }
    if !second.is_empty() {
        second.resize(out.faces.len(), Vec::new());
        if turned {
            second.iter_mut().for_each(|c| c.reverse());
        }
        crate::marks::set_second_uvs(&mut out, crate::bake::ao::UV_MAP, second);
    }
    if ours {
        welcome_back(&mut out);
    }
    rig.dress(&mut out, &copies);
    Ok((out, rig))
}

/// Keep the clips for the bones of these parts until [`moves_read`] asks for them.
fn keep_moves(gltf: &Value, bin: &[u8], rigs: Vec<(String, Rig)>) {
    let warning = rigs.iter().find_map(|(_, r)| r.warning.clone());
    let joints: Vec<_> = rigs.into_iter().map(|(name, r)| (name, r.joints)).collect();
    let (clips, lost) = crate::import_rig::clips(gltf, bin, &joints);
    MOVES.with(|m| m.replace(Moves { clips, lost, warning }));
}

/// Does the file name Marmor as the program that wrote it?
fn written_by_marmor(generator: &str) -> bool {
    generator.trim_start().to_ascii_lowercase().starts_with("marmor")
}

/// Solids that lie flush or meet at a corner within one mesh of ours, as the parts of a game asset
/// do, share points once these are welded. Each gets its own again.
fn take_apart(mesh: &mut PolyMesh) -> Vec<(usize, usize)> {
    let inv = crate::invariants::MeshInvariants::compute(mesh);
    if inv.non_manifold_edges + inv.non_manifold_verts > 0 { crate::dualcon::split_pinches(mesh, None) } else { Vec::new() }
}

/// What Marmor has written comes back in: several parts of a scene, or a group of `game_ready`, are
/// one part here, whose shells may lie in each other, and grip pads and cards are open skins.
fn welcome_back(mesh: &mut PolyMesh) {
    let inv = crate::invariants::MeshInvariants::compute(mesh);
    mesh.surface = inv.boundary_edges > 0 && inv.is_valid_surface();
    mesh.attrs.touching = passes_through_itself(mesh);
}

/// The normals of the file (unit, or zero where it gives none) as the part's shading. Where they
/// are Marmor's own shading by angle, flat or smooth, the part takes that setting, which later
/// edits follow; else they are kept as custom normals, as Blender keeps them.
fn keep_file_normals(mesh: &mut PolyMesh, mut file: Vec<Vec<Vec3>>) {
    // A file made inside out has its normals turned with its faces.
    let sides: f64 = file.iter().enumerate().map(|(fi, c)| { let n = mesh.face_normal(fi).normalized(); c.iter().map(|w| w.dot(n)).sum::<f64>() }).sum();
    if sides < 0.0 {
        file.iter_mut().flatten().for_each(|w| *w = *w * -1.0);
    }
    let least = SAME_SHADING_DEG.to_radians().fcos();
    let given = |w: &Vec3| w.len_sq() > 0.5;
    let own = mesh.smooth_angle_deg;
    let mut auto = Vec::new();
    for setting in [own, None, Some(180.0)] {
        mesh.smooth_angle_deg = setting;
        let mine = mesh.compute_corner_normals();
        if file.iter().zip(&mine).all(|(f, m)| f.iter().zip(m).all(|(w, n)| !given(w) || w.dot(*n) >= least)) {
            return;
        }
        if setting == own {
            auto = mine;
        }
    }
    mesh.smooth_angle_deg = own;
    for (corners, mine) in file.iter_mut().zip(auto) {
        if corners.is_empty() {
            *corners = mine;
        } else {
            corners.iter_mut().zip(mine).filter(|(w, _)| !given(w)).for_each(|(w, n)| *w = n);
        }
    }
    crate::marks::set_custom_normals(mesh, &file);
}

/// Do faces of the part cross each other, or do its shells lie in each other?
fn passes_through_itself(m: &PolyMesh) -> bool {
    use crate::boolean::{check_overlapping_components, check_self_intersections, OverlapCheck, SELF_INTERSECTION_BUDGET};
    (!m.surface && crate::invariants::MeshInvariants::compute(m).components > 1 && check_overlapping_components(m) == OverlapCheck::Overlap)
        || check_self_intersections(m, SELF_INTERSECTION_BUDGET) == OverlapCheck::Overlap
}

/// Import mesh bytes by format extension (`glb`, `obj`, `stl`) with optional `yup` override for `.glb`.
pub fn import_mesh_bytes_with_opts(bytes: &[u8], ext: &str, yup: Option<bool>) -> Result<PolyMesh, String> {
    import_mesh_bytes_opts(bytes, ext, &ImportOptions { yup, ..Default::default() }, &|_: &str| None)
}

/// Import mesh bytes by format extension with [`ImportOptions`]; `load_mtl` finds an OBJ's
/// `.mtl` libraries. STL is always welded (`weld: None` is refused).
pub fn import_mesh_bytes_opts(bytes: &[u8], ext: &str, opts: &ImportOptions, load_mtl: &dyn Fn(&str) -> Option<String>) -> Result<PolyMesh, String> {
    left_out();
    unseen_images();
    match ext.trim_start_matches('.').to_lowercase().as_str() {
        "glb" => read_glb_bytes_opts(bytes, opts),
        "obj" | "stl" if !opts.parts.is_empty() => Err("parts= chooses parts of a .glb".into()),
        "obj" => read_obj_bytes_opts(bytes, load_mtl, opts.weld),
        "stl" => match opts.weld {
            Some(d) => read_stl_bytes_opts(bytes, d),
            None => Err("an STL file is always welded (it stores every triangle's corners apart); give a weld distance or leave weld= out".into()),
        },
        "gltf" => Err("a .gltf keeps its buffer and its images in files beside it, and can only be read from its folder on disk: attach the model as .glb, which holds them".into()),
        other => Err(format!("unsupported import extension '.{other}' (supported: .glb, .gltf, .obj, .stl)")),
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
    if ext.eq_ignore_ascii_case("gltf") {
        return import_mesh_bytes_opts(&crate::gltf_files::as_glb(path)?.0, "glb", opts, &|_: &str| None);
    }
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
