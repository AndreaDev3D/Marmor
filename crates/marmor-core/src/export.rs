//! Native exporters: Binary glTF 2.0 (.glb), Wavefront (.obj), Binary (.stl),
//! 3MF (.3mf), faceted STEP (.step/.stp), and Blender (.blend via optional Blender CLI bridge).

use crate::gltf_files::{Apart, Gltf};
use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{Material, PolyMesh};
use crate::texture::{AlphaMode, MaterialMaps, Texture};
use crate::units::Unit;
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

/// The program and version that exported files name.
pub const WRITER: &str = concat!("Marmor ", env!("CARGO_PKG_VERSION"));

/// Convert a single sRGB channel `[0, 1]` to linear light (IEC 61966-2-1) for glTF 2.0 `baseColorFactor`.
#[inline]
pub(crate) fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).fpowf(2.4)
    }
}

/// Convert a single linear channel `[0, 1]` back to sRGB (IEC 61966-2-1) when importing glTF 2.0 colors.
#[inline]
pub(crate) fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.fpowf(1.0 / 2.4) - 0.055
    }
}

/// Convert sRGB `[r, g, b, a]` (alpha stays linear per glTF 2.0) to linear `[r, g, b, a]`.
#[inline]
pub fn srgb_rgba_to_linear(rgba: [f32; 4]) -> [f32; 4] {
    [
        srgb_to_linear(rgba[0]),
        srgb_to_linear(rgba[1]),
        srgb_to_linear(rgba[2]),
        rgba[3].clamp(0.0, 1.0),
    ]
}

/// Convert linear `[r, g, b, a]` (alpha stays linear per glTF 2.0) to sRGB `[r, g, b, a]`.
#[inline]
pub(crate) fn linear_rgba_to_srgb(rgba: [f32; 4]) -> [f32; 4] {
    [
        linear_to_srgb(rgba[0]),
        linear_to_srgb(rgba[1]),
        linear_to_srgb(rgba[2]),
        rgba[3].clamp(0.0, 1.0),
    ]
}

/// Build a spec-compliant glTF 2.0 material JSON object from a Marmor `Material`.
/// Converts sRGB `color[0..3]` and `emissive[0..3]` to linear RGB per glTF 2.0,
/// emits `alphaMode: "BLEND"` whenever `color[3] < 1.0`, and records any used KHR
/// material extensions (`KHR_materials_transmission`, `KHR_materials_ior`,
/// `KHR_materials_emissive_strength`) in `used_extensions`.
fn build_gltf_material(
    mat: &Material,
    used_extensions: &mut BTreeSet<&'static str>,
    images: &mut GltfImages<'_>,
    unit: f64,
) -> serde_json::Value {
    let base_color = srgb_rgba_to_linear(mat.color);
    let mut obj = serde_json::json!({
        "name": mat.name,
        "pbrMetallicRoughness": {
            "baseColorFactor": base_color,
            "metallicFactor": mat.metallic.clamp(0.0, 1.0),
            "roughnessFactor": mat.roughness.clamp(0.0, 1.0)
        }
    });
    if mat.is_alpha_blended() {
        obj["alphaMode"] = serde_json::json!("BLEND");
    }
    if mat.double_sided {
        obj["doubleSided"] = serde_json::json!(true);
    }
    let mut mat_exts = serde_json::Map::new();
    if mat.has_emissive() {
        let em = [
            srgb_to_linear(mat.emissive[0]),
            srgb_to_linear(mat.emissive[1]),
            srgb_to_linear(mat.emissive[2]),
        ];
        obj["emissiveFactor"] = serde_json::json!(em);
        if (mat.emissive_strength - 1.0).abs() > 1e-4 {
            used_extensions.insert("KHR_materials_emissive_strength");
            mat_exts.insert(
                "KHR_materials_emissive_strength".into(),
                serde_json::json!({ "emissiveStrength": mat.emissive_strength.fmax(0.0) }),
            );
        }
    }
    let trans = mat.transmission.clamp(0.0, 1.0);
    if trans > 1e-4 {
        used_extensions.insert("KHR_materials_transmission");
        mat_exts.insert(
            "KHR_materials_transmission".into(),
            serde_json::json!({ "transmissionFactor": trans }),
        );
    }
    let ior = mat.ior.clamp(1.0, 3.0);
    if (ior - 1.5).abs() > 1e-4 {
        used_extensions.insert("KHR_materials_ior");
        mat_exts.insert("KHR_materials_ior".into(), serde_json::json!({ "ior": ior }));
    }
    if let Some(maps) = &mat.maps {
        apply_gltf_maps(maps, &mut obj, &mut mat_exts, used_extensions, images, unit);
    }
    if !mat_exts.is_empty() {
        obj["extensions"] = serde_json::Value::Object(mat_exts);
    }
    obj
}

/// Images used by a glTF file's materials, each written once.
struct GltfImages<'a> {
    list: Vec<std::sync::Arc<Texture>>,
    /// In files of their own, not in the buffer.
    apart: Option<&'a Apart<'a>>,
    /// Those files.
    files: Vec<String>,
}

/// The images among `files` that this program made, for `asset.extras`.
fn made_here(files: &[String], apart: &Apart<'_>) -> serde_json::Value {
    files.iter().filter(|f| (apart.made)(f)).map(|f| format!("{}/{f}", apart.folder)).collect()
}

impl<'a> GltfImages<'a> {
    fn new(apart: Option<&'a Apart<'a>>) -> Self {
        Self { list: Vec::new(), apart, files: Vec::new() }
    }

    /// The images that go into files, by their names.
    fn files(self) -> Vec<(String, std::sync::Arc<Texture>)> {
        self.files.into_iter().zip(self.list).collect()
    }

    /// Index of `t` in `images` (and in `textures`, which are written in the same order).
    fn index(&mut self, t: &std::sync::Arc<Texture>) -> usize {
        self.list.iter().position(|x| x == t).unwrap_or_else(|| {
            self.list.push(std::sync::Arc::clone(t));
            self.list.len() - 1
        })
    }

    /// Append the image files to `bin`. Returns their buffer views (numbered from `bv_base`) and
    /// the `images`, `textures` and `samplers` arrays; `None` without images. Images in files of
    /// their own take no buffer view.
    fn write(&mut self, bin: &mut Vec<u8>, bv_base: usize) -> Option<(Vec<serde_json::Value>, [serde_json::Value; 3])> {
        if self.list.is_empty() {
            return None;
        }
        let (mut views, mut images, mut textures) = (Vec::new(), Vec::new(), Vec::new());
        self.files = self.apart.map_or_else(Vec::new, |a| crate::gltf_files::image_files(&self.list, a.file));
        for (i, t) in self.list.iter().enumerate() {
            textures.push(serde_json::json!({"sampler": 0, "source": i}));
            if let (Some(file), Some(a)) = (self.files.get(i), self.apart) {
                let uri = crate::gltf_files::uri;
                images.push(serde_json::json!({"uri": format!("{}/{}", uri(&a.folder), uri(file)), "name": t.name}));
                continue;
            }
            while (bin.len() & 3) != 0 {
                bin.push(0);
            }
            views.push(serde_json::json!({"buffer":0,"byteOffset":bin.len(),"byteLength":t.bytes.len()}));
            bin.extend_from_slice(&t.bytes);
            images.push(serde_json::json!({"bufferView": bv_base + i, "mimeType": t.mime, "name": t.name}));
        }
        while (bin.len() & 3) != 0 {
            bin.push(0);
        }
        // Linear filtering with mipmaps, repeating both ways.
        let sampler = serde_json::json!([{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}]);
        Some((views, [images.into(), textures.into(), sampler]))
    }
}

/// Texture slots, alpha mode and clearcoat of a glTF material.
fn apply_gltf_maps(
    maps: &MaterialMaps,
    obj: &mut serde_json::Value,
    mat_exts: &mut serde_json::Map<String, serde_json::Value>,
    used_extensions: &mut BTreeSet<&'static str>,
    images: &mut GltfImages<'_>,
    unit: f64,
) {
    let mut info = |t: &std::sync::Arc<Texture>, images: &mut GltfImages<'_>| {
        let mut v = serde_json::json!({ "index": images.index(t) });
        if !maps.uv.is_identity() {
            used_extensions.insert("KHR_texture_transform");
            v["extensions"] = serde_json::json!({ "KHR_texture_transform": maps.uv.to_gltf() });
        }
        v
    };
    if let Some(t) = &maps.base_color {
        obj["pbrMetallicRoughness"]["baseColorTexture"] = info(t, images);
    }
    if let Some(t) = &maps.metallic_roughness {
        obj["pbrMetallicRoughness"]["metallicRoughnessTexture"] = info(t, images);
    }
    if let Some(t) = &maps.normal {
        let mut v = info(t, images);
        v["scale"] = serde_json::json!(maps.normal_strength);
        obj["normalTexture"] = v;
    }
    if let Some(t) = &maps.occlusion {
        let mut v = if maps.occlusion_uv2 { serde_json::json!({ "index": images.index(t), "texCoord": 1 }) } else { info(t, images) };
        v["strength"] = serde_json::json!(maps.ao_strength);
        obj["occlusionTexture"] = v;
    }
    if let Some(t) = &maps.emissive {
        obj["emissiveTexture"] = info(t, images);
    }
    if maps.clearcoat > 0.0 {
        let mut cc = serde_json::json!({"clearcoatFactor": maps.clearcoat, "clearcoatRoughnessFactor": maps.clearcoat_roughness});
        if let Some(t) = &maps.clearcoat_map {
            cc["clearcoatTexture"] = info(t, images);
        }
        if let Some(t) = &maps.clearcoat_roughness_map {
            cc["clearcoatRoughnessTexture"] = info(t, images);
        }
        mat_exts.insert("KHR_materials_clearcoat".into(), cc);
    }
    let f = &maps.finish;
    if f.has_sheen() {
        let mut v = serde_json::json!({"sheenColorFactor": f.sheen, "sheenRoughnessFactor": f.sheen_roughness});
        if let Some(t) = &maps.sheen_map {
            v["sheenColorTexture"] = info(t, images);
            v["sheenRoughnessTexture"] = info(t, images);
        }
        mat_exts.insert("KHR_materials_sheen".into(), v);
    }
    if f.anisotropy > 0.0 {
        mat_exts.insert("KHR_materials_anisotropy".into(), serde_json::json!({"anisotropyStrength": f.anisotropy, "anisotropyRotation": f.anisotropy_turn.to_radians()}));
    }
    if f.iridescence > 0.0 {
        let mut v = serde_json::json!({
            "iridescenceFactor": f.iridescence, "iridescenceIor": f.iridescence_ior,
            "iridescenceThicknessMinimum": f.iridescence_thickness, "iridescenceThicknessMaximum": f.iridescence_thickness
        });
        if let Some(t) = &maps.iridescence_map {
            v["iridescenceTexture"] = info(t, images);
        }
        mat_exts.insert("KHR_materials_iridescence".into(), v);
    }
    if let (Some(t), Some(v)) = (&maps.transmission_map, mat_exts.get_mut("KHR_materials_transmission")) {
        v["transmissionTexture"] = info(t, images);
    }
    if f.thickness > 0.0 {
        let mut v = serde_json::json!({"thicknessFactor": f.thickness as f64 * unit, "attenuationColor": f.tint});
        if f.tint_distance > 0.0 {
            v["attenuationDistance"] = serde_json::json!(f.tint_distance as f64 * unit);
        }
        mat_exts.insert("KHR_materials_volume".into(), v);
    }
    if f.specular != 1.0 || f.specular_color != [1.0; 3] {
        mat_exts.insert("KHR_materials_specular".into(), serde_json::json!({"specularFactor": f.specular, "specularColorFactor": f.specular_color}));
    }
    if f.dispersion > 0.0 {
        mat_exts.insert("KHR_materials_dispersion".into(), serde_json::json!({"dispersion": f.dispersion}));
    }
    for name in [
        "KHR_materials_clearcoat", "KHR_materials_sheen", "KHR_materials_anisotropy", "KHR_materials_iridescence", "KHR_materials_volume", "KHR_materials_specular",
        "KHR_materials_dispersion",
    ] {
        if mat_exts.contains_key(name) {
            used_extensions.insert(name);
        }
    }
    match maps.alpha {
        AlphaMode::Opaque => {
            if let Some(o) = obj.as_object_mut() {
                o.remove("alphaMode");
            }
        }
        AlphaMode::Mask(cutoff) => {
            obj["alphaMode"] = serde_json::json!("MASK");
            obj["alphaCutoff"] = serde_json::json!(cutoff);
        }
        AlphaMode::Blend => obj["alphaMode"] = serde_json::json!("BLEND"),
    }
}

pub(crate) fn gltf_material_dedup_key(mat: &Material) -> String {
    format!(
        "{}:{:?}:{}:{}:{:?}:{}:{}:{}:{}:{}",
        mat.name,
        mat.color,
        mat.metallic,
        mat.roughness,
        mat.emissive,
        mat.emissive_strength,
        mat.transmission,
        mat.ior,
        mat.double_sided,
        mat.maps.as_ref().map(|m| m.key()).unwrap_or_default(),
    )
}

/// A Marmor UV (origin bottom left, V up) as a glTF `TEXCOORD` (origin top left, V down).
#[inline]
fn gltf_uv(uv: [f32; 2]) -> [f32; 2] {
    [uv[0] + 0.0, 1.0 - uv[1] + 0.0]
}

/// `x` with `prec` decimals as written to text formats: never a negative zero ("-0.000000" from
/// -0.0 or a tiny negative), so equal geometry always gives equal bytes.
pub fn fixed(x: f64, prec: usize) -> String {
    let s = format!("{:.*}", prec, x);
    match s.strip_prefix('-') {
        Some(rest) if rest.bytes().all(|b| b == b'0' || b == b'.') => rest.to_string(),
        _ => s,
    }
}

/// A mesh coordinate at the same precision `.stl` stores (shortest text that reads back to the same f32),
/// so `.3mf` and `.stl` describe the same triangles. `-0` is written as `0`.
pub fn coord(x: f64) -> String {
    format!("{}", (x as f32) + 0.0)
}

#[inline]
fn normalize_f32_unit(n: [f32; 3], fallback: [f32; 3], yup: bool) -> [f32; 3] {
    if n[0].is_finite() && n[1].is_finite() && n[2].is_finite() {
        let l2 = (n[0] as f64) * (n[0] as f64) + (n[1] as f64) * (n[1] as f64) + (n[2] as f64) * (n[2] as f64);
        if l2 > 1e-12 {
            let inv = 1.0 / l2.sqrt();
            return [(n[0] as f64 * inv) as f32, (n[1] as f64 * inv) as f32, (n[2] as f64 * inv) as f32];
        }
    }
    if fallback[0].is_finite() && fallback[1].is_finite() && fallback[2].is_finite() {
        let l2 = (fallback[0] as f64) * (fallback[0] as f64)
            + (fallback[1] as f64) * (fallback[1] as f64)
            + (fallback[2] as f64) * (fallback[2] as f64);
        if l2 > 1e-12 {
            let inv = 1.0 / l2.sqrt();
            return [
                (fallback[0] as f64 * inv) as f32,
                (fallback[1] as f64 * inv) as f32,
                (fallback[2] as f64 * inv) as f32,
            ];
        }
    }
    if yup { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] }
}

struct PackedGlbPrim {
    gid: usize,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    /// Extra UV maps (`TEXCOORD_1`, ...), one vector per map, parallel to `positions`.
    extra_uvs: Vec<Vec<[f32; 2]>>,
    /// The active colour layer as linear RGBA (`COLOR_0`), parallel to `positions` (empty: none).
    colors: Vec<[f32; 4]>,
    /// Shape-key position deltas (morph targets), one vector per key, parallel to `positions`.
    morphs: Vec<Vec<[f32; 3]>>,
    /// What each key adds to the normals, parallel to `morphs`.
    morph_normals: Vec<Vec<[f32; 3]>>,
    morph_names: Vec<String>,
    /// Skin: up to four joints and weights per vertex (`JOINTS_0` / `WEIGHTS_0`; empty: none).
    joints: Vec<[u16; 4]>,
    weights: Vec<[f32; 4]>,
    /// `TANGENT` of primitives with a normal map (empty: none).
    tangents: Vec<[f32; 4]>,
    indices: Vec<u32>,
    bmin: [f32; 3],
    bmax: [f32; 3],
}

/// Build per-material-group compacted, unconditionally welded triangle primitives with
/// strictly unit-length normals for compact, engine-clean glTF 2.0 export.
/// Positions are scaled by `scale` (`unit.meters_per_unit()`) to glTF metres.
fn pack_glb_primitives(mesh: &PolyMesh, yup: bool, scale: f64) -> Result<Vec<PackedGlbPrim>, String> {
    use crate::hash::HashMap;
    let face_tris = mesh.export_triangles()?;
    let pos_quant = 1e6 / scale.clamp(1e-12, 1.0);
    let conv = |p: Vec3| -> [f32; 3] {
        if yup {
            [p.x as f32 + 0.0, p.z as f32 + 0.0, (-p.y) as f32 + 0.0]
        } else {
            p.to_f32_array().map(|c| c + 0.0)
        }
    };

    let has_mats = !mesh.materials.is_empty();
    let num_groups = if has_mats { mesh.materials.len() } else { 1 };
    let mut group_has_uvs = vec![false; num_groups];
    for f in &mesh.faces {
        if !f.uvs.is_empty() && f.uvs.len() == f.verts.len() {
            let gid = if has_mats { (f.mat_id as usize).min(num_groups - 1) } else { 0 };
            group_has_uvs[gid] = true;
        }
    }
    // A textured material must find a UV map in its primitive, even when no face has UVs.
    for (g, m) in group_has_uvs.iter_mut().zip(&mesh.materials) {
        *g |= m.has_textures();
    }
    let corner_normals = mesh.compute_corner_normals();
    // Extra named UV maps (`uv_map`): every group then carries every map.
    // `first_layer` replaces the face UVs as TEXCOORD_0 (the active map may be another one).
    type UvLayer = Vec<Vec<[f32; 2]>>;
    let (first_layer, extra_layers): (Option<UvLayer>, Vec<UvLayer>) = {
        let mut layers = crate::marks::uv_layers_for_export(mesh);
        if layers.len() > 1 {
            group_has_uvs.iter_mut().for_each(|g| *g = true);
            let first = layers.remove(0);
            (Some(first), layers)
        } else {
            (None, Vec::new())
        }
    };

    // Stored data layers (marmor_core::shape_keys): the active colour per corner, shape keys.
    let layer_colors = crate::shape_keys::corner_colors(mesh);
    let corner_base = crate::attributes::corner_offsets(mesh);
    let shape_keys = crate::shape_keys::key_shapes(mesh, &corner_normals);
    let skin = crate::armature::joints_weights(mesh);

    // Tangents for normal-mapped materials, so every viewer uses the frame the map was baked in.
    // The active UV map must be the face UVs they are built from.
    let bumpy: Vec<bool> = mesh.materials.iter().map(|m| m.maps.as_ref().is_some_and(|x| x.normal.is_some())).collect();
    let active_first = first_layer.is_none() || mesh.marks.active_uv == 0;
    let tangents = (bumpy.contains(&true) && active_first).then(|| crate::bake::corner_tangents(mesh, &corner_normals, &face_tris));

    type WeldKey = ([i64; 3], [i64; 3], [u32; 2], u64);
    struct GroupBuilder {
        positions: Vec<[f32; 3]>,
        normals: Vec<[f32; 3]>,
        uvs: Vec<[f32; 2]>,
        extra_uvs: Vec<Vec<[f32; 2]>>,
        colors: Vec<[f32; 4]>,
        morphs: Vec<Vec<[f32; 3]>>,
        morph_normals: Vec<Vec<[f32; 3]>>,
        joints: Vec<[u16; 4]>,
        weights: Vec<[f32; 4]>,
        tangents: Vec<[f32; 4]>,
        indices: Vec<u32>,
        bmin: [f32; 3],
        bmax: [f32; 3],
        cache: HashMap<WeldKey, u32>,
    }

    let mut groups: Vec<GroupBuilder> = (0..num_groups)
        .map(|_| GroupBuilder {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            extra_uvs: vec![Vec::new(); extra_layers.len()],
            colors: Vec::new(),
            morphs: vec![Vec::new(); shape_keys.len()],
            morph_normals: vec![Vec::new(); shape_keys.len()],
            joints: Vec::new(),
            weights: Vec::new(),
            tangents: Vec::new(),
            indices: Vec::new(),
            bmin: [f32::INFINITY; 3],
            bmax: [f32::NEG_INFINITY; 3],
            cache: HashMap::default(),
        })
        .collect();

    for (fi, f) in mesh.faces.iter().enumerate() {
        let raw_n = mesh.face_normal(fi);
        let gid = if has_mats { (f.mat_id as usize).min(num_groups - 1) } else { 0 };
        let emit_group_uvs = group_has_uvs[gid];
        let grp = &mut groups[gid];
        let face_uvs: &[[f32; 2]] = match &first_layer {
            Some(l) => l.get(fi).map(|v| v.as_slice()).unwrap_or(&[]),
            None => &f.uvs,
        };
        let has_face_uvs = face_uvs.len() == f.verts.len();
        let cn = &corner_normals[fi];

        for &[ca, cb, cc] in face_tris[fi].iter() {
            let va = mesh.verts[f.verts[ca]];
            let vb = mesh.verts[f.verts[cb]];
            let vc = mesh.verts[f.verts[cc]];
            let tri_n = (vb - va).cross(vc - va).normalized();
            let fallback_n = if tri_n.len_sq() > 1e-18 {
                conv(tri_n)
            } else {
                conv(raw_n)
            };

            let mut tri_idx = [0u32; 3];
            for (slot, ci) in [ca, cb, cc].into_iter().enumerate() {
                let vi = f.verts[ci];
                let v = mesh.verts[vi] * scale;
                let p = conv(v);
                let n = normalize_f32_unit(conv(cn[ci]), fallback_n, yup);
                let uv_opt = if emit_group_uvs {
                    let uv = if has_face_uvs {
                        let u = face_uvs[ci];
                        [
                            if u[0].is_finite() { u[0] } else { 0.0 },
                            if u[1].is_finite() { u[1] } else { 0.0 },
                        ]
                    } else {
                        // A face the map leaves out: (0, 0), as `.obj` writes it.
                        [0.0, 0.0]
                    };
                    Some(uv)
                } else {
                    None
                };
                let uv_bits = |x: f32| -> u32 {
                    if x == 0.0 { 0 } else { x.to_bits() }
                };
                let uv_key = match uv_opt {
                    Some(uv) => [uv_bits(uv[0]), uv_bits(uv[1])],
                    None => [0, 0],
                };
                let extra: Vec<[f32; 2]> = extra_layers
                    .iter()
                    .map(|layer| match layer.get(fi) {
                        Some(fu) if fu.len() == f.verts.len() => {
                            let u = fu[ci];
                            [if u[0].is_finite() { u[0] } else { 0.0 }, if u[1].is_finite() { u[1] } else { 0.0 }]
                        }
                        _ => [0.0, 0.0],
                    })
                    .collect();
                // FNV-1a over the extra maps' bits (0 when there are none).
                let mut extra_key = extra.iter().fold(if extra.is_empty() { 0u64 } else { 0xcbf2_9ce4_8422_2325 }, |h, uv| {
                    let h = (h ^ uv_bits(uv[0]) as u64).wrapping_mul(0x0100_0000_01b3);
                    (h ^ uv_bits(uv[1]) as u64).wrapping_mul(0x0100_0000_01b3)
                });
                // Data layers split vertices too: colour per corner, shape-key deltas per vertex.
                let col: Option<[f32; 4]> = layer_colors.as_ref().map(|c| srgb_rgba_to_linear(c[corner_base[fi] + ci]));
                let morph: Vec<[f32; 3]> = shape_keys.iter().map(|k| conv(k.offsets[vi] * scale)).collect();
                let turned: Vec<[f32; 3]> = shape_keys.iter().map(|k| conv(k.normals[corner_base[fi] + ci])).collect();
                if col.is_some() || !morph.is_empty() {
                    extra_key ^= 0x9e37_79b9_7f4a_7c15;
                    for x in col.iter().flatten().chain(morph.iter().flatten()) {
                        extra_key = (extra_key ^ uv_bits(*x) as u64).wrapping_mul(0x0100_0000_01b3);
                    }
                    for x in turned.iter().flatten() {
                        extra_key = (extra_key ^ (*x as f64 * 1e3).round() as i64 as u64).wrapping_mul(0x0100_0000_01b3);
                    }
                }
                let jw = skin.as_ref().map(|(j, w)| (j[vi], w[vi]));
                if let Some((j, w)) = jw {
                    for x in j.iter().map(|&x| x as u32).chain(w.iter().map(|&x| uv_bits(x))) {
                        extra_key = (extra_key ^ x as u64).wrapping_mul(0x0100_0000_01b3);
                    }
                }
                let tangent = tangents.as_ref().filter(|_| bumpy.get(gid) == Some(&true)).map(|t| {
                    let [x, y, z, w] = t[fi][ci];
                    let [x, y, z] = conv(Vec3::new(x as f64, y as f64, z as f64));
                    [x, y, z, w]
                });
                if let Some(t) = tangent {
                    for x in t {
                        extra_key = (extra_key ^ (x as f64 * 1e3).round() as i64 as u64).wrapping_mul(0x0100_0000_01b3);
                    }
                }
                let key = (
                    [
                        (p[0] as f64 * pos_quant).round() as i64,
                        (p[1] as f64 * pos_quant).round() as i64,
                        (p[2] as f64 * pos_quant).round() as i64,
                    ],
                    [
                        (n[0] as f64 * 1e4).round() as i64,
                        (n[1] as f64 * 1e4).round() as i64,
                        (n[2] as f64 * 1e4).round() as i64,
                    ],
                    uv_key,
                    extra_key,
                );
                let idx = *grp.cache.entry(key).or_insert_with(|| {
                    let id = grp.positions.len() as u32;
                    for (k, &coord) in p.iter().enumerate() {
                        grp.bmin[k] = grp.bmin[k].fmin(coord);
                        grp.bmax[k] = grp.bmax[k].fmax(coord);
                    }
                    grp.positions.push(p);
                    grp.normals.push(n);
                    // glTF puts the UV origin at the top left with V pointing down; Marmor's UVs
                    // (like Blender's and OBJ's) start at the bottom left: write v' = 1 - v.
                    if let Some(uv) = uv_opt {
                        grp.uvs.push(gltf_uv(uv));
                    }
                    for (layer, uv) in grp.extra_uvs.iter_mut().zip(&extra) {
                        layer.push(gltf_uv(*uv));
                    }
                    if let Some(c) = col {
                        grp.colors.push(c);
                    }
                    for (layer, d) in grp.morphs.iter_mut().zip(&morph).chain(grp.morph_normals.iter_mut().zip(&turned)) {
                        layer.push(*d);
                    }
                    if let Some((j, w)) = jw {
                        grp.joints.push(j);
                        grp.weights.push(w);
                    }
                    grp.tangents.extend(tangent);
                    id
                });
                tri_idx[slot] = idx;
            }
            if tri_idx[0] != tri_idx[1] && tri_idx[1] != tri_idx[2] && tri_idx[2] != tri_idx[0] {
                grp.indices.extend_from_slice(&tri_idx);
            }
        }
    }

    Ok(groups
        .into_iter()
        .enumerate()
        .filter(|(_, g)| !g.indices.is_empty() && !g.positions.is_empty())
        .map(|(gid, g)| PackedGlbPrim {
            gid,
            positions: g.positions,
            normals: g.normals,
            uvs: g.uvs,
            extra_uvs: g.extra_uvs,
            colors: g.colors,
            morphs: g.morphs,
            morph_normals: g.morph_normals,
            morph_names: shape_keys.iter().map(|k| k.name.clone()).collect(),
            joints: g.joints,
            weights: g.weights,
            tangents: g.tangents,
            indices: g.indices,
            bmin: g.bmin,
            bmax: g.bmax,
        })
        .collect())
}

/// Vertex attributes by name with their accessors, and the two accessors of each morph target.
type LayerChannels = (Vec<(String, usize)>, Vec<(usize, usize)>);

/// Buffers and accessors of a primitive's data-layer channels (`COLOR_0`, morph-target
/// `POSITION` and `NORMAL` deltas). New buffer views and accessors are numbered from `bv_base` / `acc_base`.
fn push_layer_channels(
    p: &PackedGlbPrim,
    bin: &mut Vec<u8>,
    bv_base: usize,
    acc_base: usize,
    bviews: &mut Vec<serde_json::Value>,
    accs: &mut Vec<serde_json::Value>,
) -> LayerChannels {
    #[expect(clippy::too_many_arguments, reason = "local helper appending one accessor; a struct would only rename its arguments")]
    fn push(
        bin: &mut Vec<u8>,
        data: &[f32],
        comps: usize,
        ty: &str,
        minmax: bool,
        (bv_base, acc_base): (usize, usize),
        bviews: &mut Vec<serde_json::Value>,
        accs: &mut Vec<serde_json::Value>,
    ) -> usize {
        while (bin.len() & 3) != 0 {
            bin.push(0);
        }
        let off = bin.len();
        for x in data {
            bin.extend_from_slice(&x.to_le_bytes());
        }
        let bv = bv_base + bviews.len();
        bviews.push(serde_json::json!({"buffer":0,"byteOffset":off,"byteLength":data.len()*4,"target":34962}));
        let mut acc = serde_json::json!({"bufferView":bv,"componentType":5126,"count":data.len()/comps,"type":ty});
        if minmax {
            let mut lo = vec![f32::INFINITY; comps];
            let mut hi = vec![f32::NEG_INFINITY; comps];
            for c in data.chunks(comps) {
                for k in 0..comps {
                    lo[k] = lo[k].fmin(c[k]);
                    hi[k] = hi[k].fmax(c[k]);
                }
            }
            acc["min"] = serde_json::json!(lo);
            acc["max"] = serde_json::json!(hi);
        }
        let ai = acc_base + accs.len();
        accs.push(acc);
        ai
    }
    let mut attrs = Vec::new();
    let mut targets = Vec::new();
    if !p.colors.is_empty() && p.colors.len() == p.positions.len() {
        let flat: Vec<f32> = p.colors.iter().flatten().copied().collect();
        attrs.push(("COLOR_0".to_string(), push(bin, &flat, 4, "VEC4", false, (bv_base, acc_base), bviews, accs)));
    }
    if !p.tangents.is_empty() && p.tangents.len() == p.positions.len() {
        let flat: Vec<f32> = p.tangents.iter().flatten().copied().collect();
        attrs.push(("TANGENT".to_string(), push(bin, &flat, 4, "VEC4", false, (bv_base, acc_base), bviews, accs)));
    }
    for (m, n) in p.morphs.iter().zip(&p.morph_normals) {
        let (flat, turned): (Vec<f32>, Vec<f32>) = (m.iter().flatten().copied().collect(), n.iter().flatten().copied().collect());
        let mut delta = |data: &[f32], moved: &[[f32; 3]], minmax: bool| match push_sparse(bin, moved, minmax, (bv_base, acc_base), bviews, accs) {
            Some(ai) => ai,
            None => push(bin, data, 3, "VEC3", minmax, (bv_base, acc_base), bviews, accs),
        };
        targets.push((delta(&flat, m, true), delta(&turned, n, false)));
    }
    if !p.joints.is_empty() && p.joints.len() == p.positions.len() {
        while (bin.len() & 3) != 0 {
            bin.push(0);
        }
        let off = bin.len();
        for j in &p.joints {
            for x in j {
                bin.extend_from_slice(&x.to_le_bytes());
            }
        }
        let bv = bv_base + bviews.len();
        bviews.push(serde_json::json!({"buffer":0,"byteOffset":off,"byteLength":p.joints.len()*8,"target":34962}));
        let ai = acc_base + accs.len();
        accs.push(serde_json::json!({"bufferView":bv,"componentType":5123,"count":p.joints.len(),"type":"VEC4"}));
        attrs.push(("JOINTS_0".to_string(), ai));
        let flat: Vec<f32> = p.weights.iter().flatten().copied().collect();
        attrs.push(("WEIGHTS_0".to_string(), push(bin, &flat, 4, "VEC4", false, (bv_base, acc_base), bviews, accs)));
    }
    (attrs, targets)
}

/// A morph target's deltas as a sparse accessor: only the vertices that move, with their numbers.
/// A key of a face moves a few hundred of its points, and the others would be zeros. `None`
/// (nothing written) when that is not clearly smaller than all the deltas. Nothing is rounded.
fn push_sparse(
    bin: &mut Vec<u8>,
    deltas: &[[f32; 3]],
    minmax: bool,
    (bv_base, acc_base): (usize, usize),
    bviews: &mut Vec<serde_json::Value>,
    accs: &mut Vec<serde_json::Value>,
) -> Option<usize> {
    // What the two extra buffer views and the `sparse` object take in the JSON.
    const JSON_BYTES: usize = 256;
    let mut moved: Vec<usize> = (0..deltas.len()).filter(|&i| deltas[i] != [0.0; 3]).collect();
    if moved.is_empty() && !deltas.is_empty() {
        moved.push(0); // a sparse accessor holds one entry at least
    }
    let wide = deltas.len() > usize::from(u16::MAX);
    let index_bytes = if wide { 4 } else { 2 };
    if moved.is_empty() || (moved.len() * (index_bytes + 12) + JSON_BYTES) * 4 > deltas.len() * 12 * 3 {
        return None;
    }
    let pad = |bin: &mut Vec<u8>| bin.resize(bin.len().next_multiple_of(4), 0);
    pad(bin);
    let at = bin.len();
    for &i in &moved {
        if wide {
            bin.extend_from_slice(&(i as u32).to_le_bytes());
        } else {
            bin.extend_from_slice(&(i as u16).to_le_bytes());
        }
    }
    pad(bin);
    let values = bin.len();
    moved.iter().flat_map(|&i| deltas[i]).for_each(|x| bin.extend_from_slice(&x.to_le_bytes()));
    let bv = bv_base + bviews.len();
    bviews.push(serde_json::json!({"buffer":0,"byteOffset":at,"byteLength":moved.len()*index_bytes}));
    bviews.push(serde_json::json!({"buffer":0,"byteOffset":values,"byteLength":moved.len()*12}));
    let mut acc = serde_json::json!({"componentType":5126,"count":deltas.len(),"type":"VEC3","sparse":{
        "count":moved.len(),
        "indices":{"bufferView":bv,"componentType":if wide { 5125 } else { 5123 }},
        "values":{"bufferView":bv + 1}
    }});
    if minmax {
        let range = |pick: fn(f32, f32) -> f32| deltas.iter().skip(1).fold(deltas[0], |a, d| [pick(a[0], d[0]), pick(a[1], d[1]), pick(a[2], d[2])]);
        acc["min"] = serde_json::json!(range(|a, b| a.fmin(b)));
        acc["max"] = serde_json::json!(range(|a, b| a.fmax(b)));
    }
    accs.push(acc);
    Some(acc_base + accs.len() - 1)
}

/// Mesh-level morph-target defaults (`weights`, `extras.targetNames`) for a glTF mesh.
fn morph_mesh_fields(names: &[String]) -> Option<(serde_json::Value, serde_json::Value)> {
    if names.is_empty() {
        return None;
    }
    Some((serde_json::json!(vec![0.0f32; names.len()]), serde_json::json!({"targetNames": names})))
}

/// Serialize a PolyMesh to binary glTF 2.0 (.glb) bytes in memory (zero disk I/O),
/// treating model coordinates as metres.
pub fn write_glb_bytes(mesh: &PolyMesh, yup: bool) -> Result<Vec<u8>, String> {
    write_glb_bytes_with_unit(mesh, yup, Unit::Meter)
}

/// Serialize a PolyMesh to binary glTF 2.0 (.glb) bytes. glTF positions are defined in metres,
/// so vertex positions are scaled from `unit` to metres (normals are unaffected).
pub fn write_glb_bytes_with_unit(mesh: &PolyMesh, yup: bool, unit: Unit) -> Result<Vec<u8>, String> {
    Ok(mesh_gltf(mesh, yup, unit, None)?.glb())
}

/// A part as glTF; `apart`: with the buffer and the images in files of their own.
pub(crate) fn mesh_gltf(mesh: &PolyMesh, yup: bool, unit: Unit, apart: Option<&Apart<'_>>) -> Result<Gltf, String> {
    let has_mats = !mesh.materials.is_empty();
    let prims = pack_glb_primitives(mesh, yup, unit.meters_per_unit())?;
    if prims.is_empty() {
        return Err("cannot export empty mesh to GLB".into());
    }

    let est_bytes: usize = prims
        .iter()
        .map(|p| p.positions.len() * if p.uvs.is_empty() { 24 } else { 32 } + p.indices.len() * 4 + 16)
        .sum();
    let mut bin = Vec::with_capacity(est_bytes);
    let mut bviews_json = String::new();
    let mut accs_json = String::new();
    let mut prims_json = String::new();
    let mut bv_idx = 0usize;
    let mut acc_idx = 0usize;

    for (k, p) in prims.iter().enumerate() {
        while (bin.len() & 3) != 0 {
            bin.push(0);
        }
        let pos_off = bin.len();
        for v in &p.positions {
            bin.extend_from_slice(&v[0].to_le_bytes());
            bin.extend_from_slice(&v[1].to_le_bytes());
            bin.extend_from_slice(&v[2].to_le_bytes());
        }
        let pos_blen = p.positions.len() * 12;

        let nrm_off = bin.len();
        for n in &p.normals {
            bin.extend_from_slice(&n[0].to_le_bytes());
            bin.extend_from_slice(&n[1].to_le_bytes());
            bin.extend_from_slice(&n[2].to_le_bytes());
        }
        let nrm_blen = p.normals.len() * 12;

        let has_uvs = !p.uvs.is_empty();
        let uv_slice = if has_uvs {
            let uv_off = bin.len();
            for uv in &p.uvs {
                bin.extend_from_slice(&uv[0].to_le_bytes());
                bin.extend_from_slice(&uv[1].to_le_bytes());
            }
            Some((uv_off, p.uvs.len() * 8))
        } else {
            None
        };
        let extra_slices: Vec<(usize, usize)> = p
            .extra_uvs
            .iter()
            .map(|layer| {
                let off = bin.len();
                for uv in layer {
                    bin.extend_from_slice(&uv[0].to_le_bytes());
                    bin.extend_from_slice(&uv[1].to_le_bytes());
                }
                (off, layer.len() * 8)
            })
            .collect();

        let idx_off = bin.len();
        let use_u16 = p.positions.len() < u16::MAX as usize;
        let (idx_ctype, idx_blen) = if use_u16 {
            for &ix in &p.indices {
                bin.extend_from_slice(&(ix as u16).to_le_bytes());
            }
            (5123u32, p.indices.len() * 2)
        } else {
            for &ix in &p.indices {
                bin.extend_from_slice(&ix.to_le_bytes());
            }
            (5125u32, p.indices.len() * 4)
        };
        while (bin.len() & 3) != 0 {
            bin.push(0);
        }

        if k > 0 {
            bviews_json.push(',');
            accs_json.push(',');
            prims_json.push(',');
        }
        let pos_bv = bv_idx;
        let pos_acc = acc_idx;
        let nrm_bv = bv_idx + 1;
        let nrm_acc = acc_idx + 1;
        bv_idx += 2;
        acc_idx += 2;

        bviews_json.push_str(&format!(
            r#"{{"buffer":0,"byteOffset":{pos_off},"byteLength":{pos_blen},"target":34962}},{{"buffer":0,"byteOffset":{nrm_off},"byteLength":{nrm_blen},"target":34962}}"#
        ));
        accs_json.push_str(&format!(
            r#"{{"bufferView":{pos_bv},"componentType":5126,"count":{},"type":"VEC3","min":[{},{},{}],"max":[{},{},{}]}},{{"bufferView":{nrm_bv},"componentType":5126,"count":{},"type":"VEC3"}}"#,
            p.positions.len(),
            p.bmin[0], p.bmin[1], p.bmin[2],
            p.bmax[0], p.bmax[1], p.bmax[2],
            p.normals.len(),
        ));

        let uv_acc_opt = if let Some((uv_off, uv_blen)) = uv_slice {
            let uv_bv = bv_idx;
            let uv_acc = acc_idx;
            bv_idx += 1;
            acc_idx += 1;
            bviews_json.push_str(&format!(
                r#",{{"buffer":0,"byteOffset":{uv_off},"byteLength":{uv_blen},"target":34962}}"#
            ));
            accs_json.push_str(&format!(
                r#",{{"bufferView":{uv_bv},"componentType":5126,"count":{},"type":"VEC2"}}"#,
                p.uvs.len(),
            ));
            Some(uv_acc)
        } else {
            None
        };
        let mut extra_attrs = String::new();
        for (n, (off, blen)) in extra_slices.iter().enumerate() {
            bviews_json.push_str(&format!(r#",{{"buffer":0,"byteOffset":{off},"byteLength":{blen},"target":34962}}"#));
            accs_json.push_str(&format!(r#",{{"bufferView":{bv_idx},"componentType":5126,"count":{},"type":"VEC2"}}"#, blen / 8));
            extra_attrs.push_str(&format!(r#","TEXCOORD_{}":{acc_idx}"#, n + 1));
            bv_idx += 1;
            acc_idx += 1;
        }

        let idx_bv = bv_idx;
        let idx_acc = acc_idx;
        bv_idx += 1;
        acc_idx += 1;
        bviews_json.push_str(&format!(
            r#",{{"buffer":0,"byteOffset":{idx_off},"byteLength":{idx_blen},"target":34963}}"#
        ));
        accs_json.push_str(&format!(
            r#",{{"bufferView":{idx_bv},"componentType":{idx_ctype},"count":{},"type":"SCALAR"}}"#,
            p.indices.len(),
        ));

        // Data layers: COLOR_0 and morph targets.
        let (chan_attrs, chan_targets) = {
            let (mut bvs, mut acs) = (Vec::new(), Vec::new());
            let r = push_layer_channels(p, &mut bin, bv_idx, acc_idx, &mut bvs, &mut acs);
            for v in &bvs {
                bviews_json.push(',');
                bviews_json.push_str(&v.to_string());
            }
            for v in &acs {
                accs_json.push(',');
                accs_json.push_str(&v.to_string());
            }
            bv_idx += bvs.len();
            acc_idx += acs.len();
            r
        };
        let chan_str: String = chan_attrs.iter().map(|(n, a)| format!(r#","{n}":{a}"#)).collect();
        let targets_str = if chan_targets.is_empty() {
            String::new()
        } else {
            let t: Vec<String> = chan_targets.iter().map(|(a, n)| format!(r#"{{"POSITION":{a},"NORMAL":{n}}}"#)).collect();
            format!(r#","targets":[{}]"#, t.join(","))
        };
        let attrs = match uv_acc_opt {
            Some(uv_acc) => format!(r#"{{"POSITION":{pos_acc},"NORMAL":{nrm_acc},"TEXCOORD_0":{uv_acc}{extra_attrs}{chan_str}}}"#),
            None => format!(r#"{{"POSITION":{pos_acc},"NORMAL":{nrm_acc}{chan_str}}}"#),
        };
        if has_mats {
            prims_json.push_str(&format!(
                r#"{{"attributes":{attrs}{targets_str},"indices":{idx_acc},"material":{},"mode":4}}"#,
                p.gid
            ));
        } else {
            prims_json.push_str(&format!(
                r#"{{"attributes":{attrs}{targets_str},"indices":{idx_acc},"mode":4}}"#,
            ));
        }
    }

    let mut used_extensions: BTreeSet<&'static str> = BTreeSet::new();
    let mut images = GltfImages::new(apart);
    let mats_json = if has_mats {
        let mats: Vec<serde_json::Value> = mesh
            .materials
            .iter()
            .map(|mat| build_gltf_material(mat, &mut used_extensions, &mut images, unit.meters_per_unit()))
            .collect();
        format!(r#","materials":{}"#, serde_json::Value::Array(mats))
    } else {
        String::new()
    };
    let exts_json = if used_extensions.is_empty() {
        String::new()
    } else {
        let list: Vec<&str> = used_extensions.into_iter().collect();
        format!(r#","extensionsUsed":{}"#, serde_json::json!(list))
    };

    // Skin: one joint node per bone (translation from its parent's head) and the inverse bind
    // matrices (the bones' rest frames are translations to their heads).
    let mut nodes_json = r#"[{"mesh":0,"name":"marmor_mesh"}]"#.to_string();
    let mut scene_nodes = "[0]".to_string();
    let mut skins_json = String::new();
    let bones = crate::attributes::bones(mesh);
    if !bones.is_empty() && !prims[0].joints.is_empty() {
        let k = unit.meters_per_unit();
        let conv = |p: Vec3| -> [f64; 3] {
            let p = p * k;
            if yup { [p.x + 0.0, p.z + 0.0, -p.y + 0.0] } else { [p.x + 0.0, p.y + 0.0, p.z + 0.0] }
        };
        let mut nodes = vec![serde_json::json!({"mesh":0,"name":"marmor_mesh","skin":0})];
        let mut roots = vec![0usize];
        for (bi, b) in bones.iter().enumerate() {
            let h = conv(b.head);
            let t = match b.parent {
                Some(pi) => {
                    let ph = conv(bones[pi].head);
                    [h[0] - ph[0], h[1] - ph[1], h[2] - ph[2]]
                }
                None => {
                    roots.push(1 + bi);
                    h
                }
            };
            let children: Vec<usize> = bones.iter().enumerate().filter(|(_, c)| c.parent == Some(bi)).map(|(ci, _)| 1 + ci).collect();
            let tail = conv(b.tail - b.head);
                        let mut n = serde_json::json!({"name": b.name, "translation": t, "extras": {"marmor_tail": tail}});
            if !children.is_empty() {
                n["children"] = serde_json::json!(children);
            }
            nodes.push(n);
        }
        while (bin.len() & 3) != 0 {
            bin.push(0);
        }
        let off = bin.len();
        for b in bones {
            let h = conv(b.head);
            let m: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -h[0] as f32, -h[1] as f32, -h[2] as f32, 1.0];
            for x in m {
                bin.extend_from_slice(&x.to_le_bytes());
            }
        }
        bviews_json.push_str(&format!(r#",{{"buffer":0,"byteOffset":{off},"byteLength":{}}}"#, bones.len() * 64));
        accs_json.push_str(&format!(r#",{{"bufferView":{bv_idx},"componentType":5126,"count":{},"type":"MAT4"}}"#, bones.len()));
        let joints: Vec<usize> = (1..=bones.len()).collect();
        bv_idx += 1;
        skins_json = format!(r#","skins":[{{"inverseBindMatrices":{acc_idx},"joints":{}}}]"#, serde_json::json!(joints));
        nodes_json = serde_json::Value::Array(nodes).to_string();
        scene_nodes = serde_json::json!(roots).to_string();
    }
    let mut images_json = String::new();
    if let Some((views, [imgs, texs, samplers])) = images.write(&mut bin, bv_idx) {
        for v in views {
            bviews_json.push(',');
            bviews_json.push_str(&v.to_string());
        }
        images_json = format!(r#","images":{imgs},"textures":{texs},"samplers":{samplers}"#);
    }
    let yup_flag = if yup { "true" } else { "false" };
    let morph_json = match morph_mesh_fields(&prims[0].morph_names) {
        Some((w, x)) => format!(r#","weights":{w},"extras":{x}"#),
        None => String::new(),
    };
    let json = format!(
        r#"{{"asset":{{"version":"2.0","generator":"{WRITER}","extras":{{"marmor_yup":{}}}}},"scene":0,"scenes":[{{"nodes":{}}}],"nodes":{},"meshes":[{{"name":"marmor_mesh","primitives":[{}]{}}}]{}{}{}{},"buffers":[{{"byteLength":{}{}}}],"bufferViews":[{}],"accessors":[{}]}}"#,
        apart.map_or(yup_flag.to_string(), |a| format!(r#"{yup_flag},"{}":{}"#, crate::gltf_files::MADE, made_here(&images.files, a))),
        scene_nodes,
        nodes_json,
        prims_json,
        morph_json,
        mats_json,
        exts_json,
        skins_json,
        images_json,
        bin.len(),
        apart.map_or(String::new(), |a| format!(r#","uri":"{}""#, a.bin)),
        bviews_json,
        accs_json,
    );
    Ok(Gltf { json, bin, images: images.files() })
}

/// Export a multi-object named scene graph to binary glTF 2.0 (`.glb`) with true mesh instancing.
/// Multiple nodes referencing the same `Arc<PolyMesh>` share a single glTF mesh buffer.
pub fn write_scene_glb_bytes(
    nodes: &[(&str, &std::sync::Arc<PolyMesh>, [f64; 3])],
    yup: bool,
) -> Result<Vec<u8>, String> {
    write_scene_glb_bytes_with_unit(nodes, yup, Unit::Meter)
}

/// Multi-node glTF export with positions and node translations scaled from `unit` to metres.
/// Automatically runs O(V) structural/geometric deduplication (`deduplicate_scene_nodes`) so
/// moved or turned copies share a single glTF mesh buffer (other sizes keep their own: nodes have scale 1).
pub fn write_scene_glb_bytes_with_unit(
    nodes: &[(&str, &std::sync::Arc<PolyMesh>, [f64; 3])],
    yup: bool,
    unit: Unit,
) -> Result<Vec<u8>, String> {
    use crate::instancing::{GlbSceneOptions, SceneExportNode, Trs};
    let wrapped: Vec<SceneExportNode<'_>> = nodes
        .iter()
        .map(|&(name, mesh, trans)| SceneExportNode {
            name,
            group: None,
            mesh,
            trs: Trs::from_translation(Vec3::new(trans[0], trans[1], trans[2])),
        })
        .collect();
    let opts = GlbSceneOptions { yup, ..Default::default() };
    write_scene_glb_bytes_with_options(&wrapped, unit, opts)
}

/// Hierarchical multi-node glTF 2.0 export with O(V) structural/geometric deduplication,
/// nested slash-path group nodes, and quantized `int4` packaging policy (`DataInstance`,
/// `EXT_mesh_gpu_instancing`, or spatial-cell GPU instancing).
pub fn write_scene_glb_bytes_with_options(
    nodes: &[crate::instancing::SceneExportNode<'_>],
    unit: Unit,
    opts: crate::instancing::GlbSceneOptions,
) -> Result<Vec<u8>, String> {
    write_scene_glb_bytes_with_rig(nodes, unit, opts, &std::collections::BTreeMap::new())
}

/// Rig data for one exported node (see [`crate::rig`]): the node is nested under `parent`'s
/// node with a parent-local transform, and `joint` goes to `extras.marmor_joint`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NodeRig<'a> {
    pub parent: Option<&'a str>,
    pub joint: Option<crate::rig::Joint>,
}

/// [`write_scene_glb_bytes_with_options`] plus part rigging (parent/child nesting and joints).
/// Rigged nodes are always written as standalone nodes so each keeps its own transform.
pub fn write_scene_glb_bytes_with_rig(
    nodes: &[crate::instancing::SceneExportNode<'_>],
    unit: Unit,
    opts: crate::instancing::GlbSceneOptions,
    rig: &std::collections::BTreeMap<&str, NodeRig<'_>>,
) -> Result<Vec<u8>, String> {
    write_scene_glb_bytes_moving(nodes, unit, opts, rig, &[], &[])
}

/// [`write_scene_glb_bytes_with_rig`] with animation clips (see [`crate::animation`]) and sockets
/// (see [`crate::socket`]).
pub fn write_scene_glb_bytes_moving(
    nodes: &[crate::instancing::SceneExportNode<'_>],
    unit: Unit,
    opts: crate::instancing::GlbSceneOptions,
    rig: &std::collections::BTreeMap<&str, NodeRig<'_>>,
    clips: &[crate::animation::Clip],
    sockets: &[crate::socket::Socket],
) -> Result<Vec<u8>, String> {
    Ok(scene_gltf(nodes, unit, opts, rig, clips, sockets, None)?.glb())
}

/// A scene as glTF; `apart`: with the buffer and the images in files of their own.
pub(crate) fn scene_gltf(
    nodes: &[crate::instancing::SceneExportNode<'_>],
    unit: Unit,
    opts: crate::instancing::GlbSceneOptions,
    rig: &std::collections::BTreeMap<&str, NodeRig<'_>>,
    clips: &[crate::animation::Clip],
    sockets: &[crate::socket::Socket],
    apart: Option<&Apart<'_>>,
) -> Result<Gltf, String> {
    use crate::instancing::{
        choose_scene_pack_strategy, deduplicate_scene_nodes, partition_spatial_cells,
        ClusterPackFeatures, DedupInstance, ScenePackStrategy,
    };
    use crate::hash::HashMap;
    use std::collections::BTreeMap;

    let k = unit.meters_per_unit();
    if nodes.is_empty() {
        return Err("cannot export empty scene to GLB".into());
    }

    // Rigged parts (in a parent/child link) keep their own mesh: a deduplicated node would carry
    // the match's rotation/scale, so its local axes would no longer be the joint's frame.
    let holds = |name: &str| sockets.iter().any(|s| s.part.as_deref() == Some(name));
    let in_rig = |name: &str| rig.contains_key(name) || rig.values().any(|r| r.parent == Some(name)) || holds(name);
    // Skinned parts (with an armature) keep their own mesh and node too: the skin's joints are
    // written per node.
    let skinned = |m: &PolyMesh| !crate::attributes::bones(m).is_empty();
    // A clip moves the shape keys of one node.
    let keyed = |m: &PolyMesh| crate::attributes::layers(m).iter().any(|l| l.role == crate::attributes::Role::ShapeKey);
    let (free_nodes, rigged_nodes): (Vec<_>, Vec<_>) = nodes.iter().copied().partition(|n| !in_rig(n.name) && !skinned(n.mesh));
    let (prototypes, instances): (Vec<&std::sync::Arc<PolyMesh>>, Vec<DedupInstance<'_>>) = {
        let (mut protos, mut insts, plain): (Vec<_>, Vec<_>, Vec<_>) = if opts.deduplicate {
            let dedup = deduplicate_scene_nodes(&free_nodes);
            (dedup.prototypes, dedup.instances, rigged_nodes)
        } else {
            (Vec::new(), Vec::new(), nodes.to_vec())
        };
        {
            let mut ptr_map: HashMap<usize, usize> = HashMap::default();
            for n in &plain {
                if n.mesh.faces.is_empty() || n.mesh.verts.is_empty() {
                    continue;
                }
                let ptr = std::sync::Arc::as_ptr(n.mesh) as usize;
                let proto_idx = *ptr_map.entry(ptr).or_insert_with(|| {
                    let id = protos.len();
                    protos.push(n.mesh);
                    id
                });
                insts.push(DedupInstance {
                    name: n.name,
                    group: n.group,
                    proto_idx,
                    trs: n.trs,
                });
            }
        }
        (protos, insts)
    };

    if prototypes.is_empty() || instances.is_empty() {
        return Err("scene had no non-empty meshes to export".into());
    }

    let mut bin: Vec<u8> = Vec::new();
    let mut bviews: Vec<serde_json::Value> = Vec::new();
    let mut accessors: Vec<serde_json::Value> = Vec::new();
    let mut gltf_materials: Vec<serde_json::Value> = Vec::new();
    let mut mat_dedup: HashMap<String, usize> = HashMap::default();
    let mut images = GltfImages::new(apart);
    let mut used_extensions: BTreeSet<&'static str> = BTreeSet::new();
    let mut gltf_meshes: Vec<serde_json::Value> = Vec::new();
    let mut proto_to_gltf_mesh: Vec<Option<usize>> = vec![None; prototypes.len()];

    let mut proto_clusters: Vec<Vec<usize>> = vec![Vec::new(); prototypes.len()];
    for (ii, inst) in instances.iter().enumerate() {
        proto_clusters[inst.proto_idx].push(ii);
    }

    for (pi, arc_mesh) in prototypes.iter().enumerate() {
        let mesh = arc_mesh.as_ref();
        let has_mats = !mesh.materials.is_empty();
        let packed = pack_glb_primitives(mesh, opts.yup, k)?;
        if packed.is_empty() {
            continue;
        }

        let mut prims: Vec<serde_json::Value> = Vec::with_capacity(packed.len());
        for p in &packed {
            while (bin.len() & 3) != 0 { bin.push(0); }
            let pos_off = bin.len();
            for v in &p.positions { for c in v { bin.extend_from_slice(&c.to_le_bytes()); } }
            let pos_bv = bviews.len();
            bviews.push(serde_json::json!({"buffer":0,"byteOffset":pos_off,"byteLength":p.positions.len()*12,"target":34962}));
            let pos_acc = accessors.len();
            accessors.push(serde_json::json!({"bufferView":pos_bv,"componentType":5126,"count":p.positions.len(),"type":"VEC3","min":p.bmin,"max":p.bmax}));

            let nrm_off = bin.len();
            for n in &p.normals { for c in n { bin.extend_from_slice(&c.to_le_bytes()); } }
            let nrm_bv = bviews.len();
            bviews.push(serde_json::json!({"buffer":0,"byteOffset":nrm_off,"byteLength":p.normals.len()*12,"target":34962}));
            let nrm_acc = accessors.len();
            accessors.push(serde_json::json!({"bufferView":nrm_bv,"componentType":5126,"count":p.normals.len(),"type":"VEC3"}));

            let mut attrs = serde_json::json!({"POSITION": pos_acc, "NORMAL": nrm_acc});
            if !p.uvs.is_empty() {
                let uv_off = bin.len();
                for uv in &p.uvs { for c in uv { bin.extend_from_slice(&c.to_le_bytes()); } }
                let uv_bv = bviews.len();
                bviews.push(serde_json::json!({"buffer":0,"byteOffset":uv_off,"byteLength":p.uvs.len()*8,"target":34962}));
                let uv_acc = accessors.len();
                accessors.push(serde_json::json!({"bufferView":uv_bv,"componentType":5126,"count":p.uvs.len(),"type":"VEC2"}));
                attrs["TEXCOORD_0"] = serde_json::json!(uv_acc);
            }
            for (n, layer) in p.extra_uvs.iter().enumerate() {
                let off = bin.len();
                for uv in layer { for c in uv { bin.extend_from_slice(&c.to_le_bytes()); } }
                let bv = bviews.len();
                bviews.push(serde_json::json!({"buffer":0,"byteOffset":off,"byteLength":layer.len()*8,"target":34962}));
                let acc = accessors.len();
                accessors.push(serde_json::json!({"bufferView":bv,"componentType":5126,"count":layer.len(),"type":"VEC2"}));
                attrs[format!("TEXCOORD_{}", n + 1)] = serde_json::json!(acc);
            }
            let (chan_attrs, chan_targets) = {
                let (mut bvs, mut acs) = (Vec::new(), Vec::new());
                let r = push_layer_channels(p, &mut bin, bviews.len(), accessors.len(), &mut bvs, &mut acs);
                bviews.extend(bvs);
                accessors.extend(acs);
                r
            };
            for (n, a) in chan_attrs {
                attrs[n] = serde_json::json!(a);
            }

            let ioff = bin.len();
            let use_u16 = p.positions.len() < u16::MAX as usize;
            let (ictype, iblen) = if use_u16 {
                for &ix in &p.indices { bin.extend_from_slice(&(ix as u16).to_le_bytes()); }
                (5123u32, p.indices.len() * 2)
            } else {
                for &ix in &p.indices { bin.extend_from_slice(&ix.to_le_bytes()); }
                (5125u32, p.indices.len() * 4)
            };
            while (bin.len() & 3) != 0 { bin.push(0); }
            let ibv = bviews.len();
            bviews.push(serde_json::json!({"buffer":0,"byteOffset":ioff,"byteLength":iblen,"target":34963}));
            let iacc = accessors.len();
            accessors.push(serde_json::json!({"bufferView":ibv,"componentType":ictype,"count":p.indices.len(),"type":"SCALAR"}));

            let mut prim = serde_json::json!({
                "attributes": attrs,
                "indices": iacc,
                "mode": 4
            });
            if !chan_targets.is_empty() {
                prim["targets"] = serde_json::json!(chan_targets.iter().map(|(a, n)| serde_json::json!({"POSITION": a, "NORMAL": n})).collect::<Vec<_>>());
            }
            if has_mats {
                let mat = &mesh.materials[p.gid];
                let key = gltf_material_dedup_key(mat);
                let mslot = *mat_dedup.entry(key).or_insert_with(|| {
                    let idx = gltf_materials.len();
                    gltf_materials.push(build_gltf_material(mat, &mut used_extensions, &mut images, k));
                    idx
                });
                prim["material"] = serde_json::json!(mslot);
            }
            prims.push(prim);
        }

        let mesh_name = proto_clusters[pi]
            .first()
            .map(|&ii| instances[ii].name)
            .unwrap_or("mesh");
        let mid = gltf_meshes.len();
        let mut gmesh = serde_json::json!({"name": mesh_name, "primitives": prims});
        if let Some((w, x)) = morph_mesh_fields(&packed[0].morph_names) {
            gmesh["weights"] = w;
            gmesh["extras"] = x;
        }
        gltf_meshes.push(gmesh);
        proto_to_gltf_mesh[pi] = Some(mid);
    }

    let mut gltf_nodes: Vec<serde_json::Value> = Vec::new();
    let mut root_node_indices: Vec<usize> = Vec::new();
    let mut group_node_map: HashMap<String, usize> = HashMap::default();
    let mut group_children: BTreeMap<usize, Vec<usize>> = BTreeMap::new();

    let ensure_group = |group_path: &str,
                        gltf_nodes: &mut Vec<serde_json::Value>,
                        root_nodes: &mut Vec<usize>,
                        group_map: &mut HashMap<String, usize>,
                        children_map: &mut BTreeMap<usize, Vec<usize>>|
     -> Option<usize> {
        let mut cur_path = String::new();
        let mut parent_idx: Option<usize> = None;
        for seg in group_path.split('/').map(str::trim).filter(|s| !s.is_empty()) {
            if !cur_path.is_empty() {
                cur_path.push('/');
            }
            cur_path.push_str(seg);
            let idx = if let Some(&existing) = group_map.get(&cur_path) {
                existing
            } else {
                let id = gltf_nodes.len();
                gltf_nodes.push(serde_json::json!({"name": seg}));
                group_map.insert(cur_path.clone(), id);
                if let Some(pidx) = parent_idx {
                    children_map.entry(pidx).or_default().push(id);
                } else {
                    root_nodes.push(id);
                }
                id
            };
            parent_idx = Some(idx);
        }
        parent_idx
    };

    let push_child_node = |node_obj: serde_json::Value,
                           group: Option<&str>,
                           gltf_nodes: &mut Vec<serde_json::Value>,
                           root_nodes: &mut Vec<usize>,
                           group_map: &mut HashMap<String, usize>,
                           children_map: &mut BTreeMap<usize, Vec<usize>>| {
        let parent = group.and_then(|g| ensure_group(g, gltf_nodes, root_nodes, group_map, children_map));
        let node_idx = gltf_nodes.len();
        gltf_nodes.push(node_obj);
        if let Some(pidx) = parent {
            children_map.entry(pidx).or_default().push(node_idx);
        } else {
            root_nodes.push(node_idx);
        }
    };

    let emit_trs_node = |name: &str, mesh_idx: usize, trs: crate::instancing::Trs| -> serde_json::Value {
        let mut node_obj = serde_json::json!({"name": name, "mesh": mesh_idx});
        if trs.has_translation() {
            node_obj["translation"] = serde_json::json!([
                trs.translation[0] as f32,
                trs.translation[1] as f32,
                trs.translation[2] as f32
            ]);
        }
        if trs.has_rotation() {
            node_obj["rotation"] = serde_json::json!([
                trs.rotation[0] as f32,
                trs.rotation[1] as f32,
                trs.rotation[2] as f32,
                trs.rotation[3] as f32
            ]);
        }
        if trs.has_scale() {
            node_obj["scale"] = serde_json::json!([
                trs.scale[0] as f32,
                trs.scale[1] as f32,
                trs.scale[2] as f32
            ]);
        }
        node_obj
    };

    let mut used_gpu_instancing = false;

    let mut proto_strategies: Vec<ScenePackStrategy> = vec![ScenePackStrategy::Standalone; prototypes.len()];
    for (pi, idxs) in proto_clusters.iter().enumerate() {
        let Some(_) = proto_to_gltf_mesh[pi] else { continue };
        let proto = prototypes[pi];
        let proto_bb = proto.aabb();
        let proto_diag = proto_bb.size().len().fmax(1e-6);
        let proto_center = (proto_bb.min + proto_bb.max) * 0.5;

        let mut cmin = [f64::INFINITY; 3];
        let mut cmax = [f64::NEG_INFINITY; 3];
        let mut has_rot = false;
        let mut has_nonunif = false;
        let mut group_counts: HashMap<Option<&str>, usize> = HashMap::default();
        for &ii in idxs {
            let inst = &instances[ii];
            let c = inst.trs.apply_point(proto_center);
            cmin[0] = cmin[0].fmin(c.x);
            cmin[1] = cmin[1].fmin(c.y);
            cmin[2] = cmin[2].fmin(c.z);
            cmax[0] = cmax[0].fmax(c.x);
            cmax[1] = cmax[1].fmax(c.y);
            cmax[2] = cmax[2].fmax(c.z);
            has_rot |= inst.trs.has_rotation();
            has_nonunif |= inst.trs.is_nonuniform_scale();
            *group_counts.entry(inst.group).or_insert(0) += 1;
        }
        let spread_diag = ((cmax[0] - cmin[0]).powi(2)
            + (cmax[1] - cmin[1]).powi(2)
            + (cmax[2] - cmin[2]).powi(2))
        .sqrt();
        let max_grp = group_counts.values().copied().max().unwrap_or(0);
        let feats = ClusterPackFeatures {
            instance_count: idxs.len(),
            faces_per_instance: proto.faces.len(),
            verts_per_instance: proto.verts.len(),
            material_count: proto.materials.len().max(1),
            has_uvs: proto.faces.iter().any(|f| !f.uvs.is_empty()),
            has_rotation: has_rot,
            has_nonuniform_scale: has_nonunif,
            spatial_spread_ratio: spread_diag / proto_diag,
            same_group_fraction: if idxs.is_empty() { 0.0 } else { max_grp as f64 / idxs.len() as f64 },
            allow_gpu_instancing: opts.gpu_instancing,
            preserve_node_names: opts.preserve_node_names,
        };
        proto_strategies[pi] = choose_scene_pack_strategy(&feats);
    }
    // Parents and children of rig links need their own nodes.
    let rigged: crate::hash::HashSet<&str> = rig
        .iter()
        .flat_map(|(name, r)| std::iter::once(*name).chain(r.parent))
        .collect();
    for inst in &instances {
        if rigged.contains(inst.name) || holds(inst.name) || skinned(prototypes[inst.proto_idx]) || keyed(prototypes[inst.proto_idx]) {
            proto_strategies[inst.proto_idx] = ScenePackStrategy::Standalone;
        }
    }
    // Moving parts with lower levels of detail hanging on them (see `crate::rig`).
    let levelled: crate::hash::HashSet<&str> =
        rig.iter().filter_map(|(name, r)| r.parent.filter(|p| crate::rig::lower_level(name) == Some(*p))).collect();
    let mut gltf_skins: Vec<serde_json::Value> = Vec::new();
    // Parts with the same bones in the same place (levels of detail, armour over a body) share one skeleton.
    // A part on a joint has one of its own, which moves with it.
    let mut skeletons: Vec<(Option<&str>, NodeRig<'_>, crate::instancing::Trs, &[crate::attributes::Bone])> = Vec::new();
    let mut moving = crate::animation::GltfTargets::default();
    let mut name_to_node: HashMap<&str, (usize, crate::instancing::Trs)> = HashMap::default();
    let mut pending_children: Vec<(usize, &str, crate::instancing::Trs)> = Vec::new();

    let mut emitted_gpu_proto = vec![false; prototypes.len()];
    for inst in &instances {
        let Some(mesh_idx) = proto_to_gltf_mesh[inst.proto_idx] else { continue };
        let strat = proto_strategies[inst.proto_idx];
        match strat {
            ScenePackStrategy::Standalone | ScenePackStrategy::DataInstance => {
                let gtrs = inst.trs.to_gltf_space(opts.yup, k);
                let mut node_obj = emit_trs_node(inst.name, mesh_idx, gtrs);
                let r = rig.get(inst.name).copied().unwrap_or_default();
                if let Some(j) = r.joint {
                    let a = if opts.yup { [j.axis.x, j.axis.z, -j.axis.y] } else { [j.axis.x, j.axis.y, j.axis.z] };
                    // A part of a game asset can hang on the asset's own node, which is a group.
                    let parent = r.parent.or_else(|| inst.group.and_then(|g| g.rsplit('/').next()));
                    let mut jo = serde_json::json!({"type": j.kind.as_str(), "parent": parent});
                    if j.kind != crate::rig::JointKind::Fixed {
                        jo["axis"] = serde_json::json!(a);
                    }
                    if let Some((lo, hi)) = j.limits {
                        // prismatic limits are lengths: convert to metres like the geometry
                        let slides = j.kind == crate::rig::JointKind::Prismatic;
                        let s = if slides { k } else { 1.0 };
                        jo["limits"] = serde_json::json!([lo * s, hi * s]);
                        jo["limit_unit"] = serde_json::json!(if slides { "m" } else { "deg" });
                    }
                    node_obj["extras"] = serde_json::json!({"marmor_joint": jo});
                }
                let split = levelled.contains(inst.name) && !skinned(prototypes[inst.proto_idx]);
                if split {
                    if let Some(obj) = node_obj.as_object_mut() {
                        obj.remove("mesh");
                    }
                }
                // A new group's nodes come before the part's own, so make them before counting.
                if let (None, Some(g)) = (r.parent, inst.group) {
                    ensure_group(g, &mut gltf_nodes, &mut root_node_indices, &mut group_node_map, &mut group_children);
                }
                let node_idx = gltf_nodes.len();
                name_to_node.insert(inst.name, (node_idx, inst.trs));
                moving.parts.entry(inst.name).or_default().push(node_idx);
                if let Some(parent) = r.parent {
                    gltf_nodes.push(node_obj);
                    pending_children.push((node_idx, parent, inst.trs));
                } else {
                    push_child_node(
                        node_obj,
                        inst.group,
                        &mut gltf_nodes,
                        &mut root_node_indices,
                        &mut group_node_map,
                        &mut group_children,
                    );
                }
                let mesh_node = gltf_nodes.len() - 1;
                if split {
                    group_children.entry(mesh_node).or_default().push(gltf_nodes.len());
                    gltf_nodes.push(serde_json::json!({"name": format!("{}_LOD0", inst.name), "mesh": mesh_idx}));
                }
                let keys = crate::shape_keys::live_keys(prototypes[inst.proto_idx]);
                if !keys.is_empty() {
                    moving.shapes.push((inst.name, gltf_nodes.len() - 1, keys));
                }
                let bones = crate::attributes::bones(prototypes[inst.proto_idx]);
                let known = skeletons.iter().position(|(g, q, t, b)| *g == inst.group && *t == gtrs && *b == bones && q.parent == r.parent && q.joint.is_none() && r.joint.is_none());
                if let Some(i) = known {
                    moving.skeletons[i].parts.push(inst.name);
                    gltf_nodes[mesh_node]["skin"] = serde_json::json!(i);
                } else if !bones.is_empty() {
                    skeletons.push((inst.group, r, gtrs, bones));
                    // The groups of an asset share a skeleton with the asset's name.
                    let asset = |s: &str| inst.group?.rsplit('/').next().filter(|g| crate::rig::has_full_level(g, std::iter::once((inst.name, inst.group))) && s.len() > g.len());
                    let owner = inst.name.strip_suffix("_LOD0").map_or(inst.name, |s| asset(s).unwrap_or(s));
                    // Skin: an armature node with the part's transform holds the joint hierarchy
                    // (bone heads, parent-relative); the skinned mesh node's own transform is
                    // ignored by glTF, so the joints carry the placement.
                    let conv = |p: Vec3| -> [f64; 3] {
                        let p = p * k;
                        if opts.yup { [p.x + 0.0, p.z + 0.0, -p.y + 0.0] } else { [p.x + 0.0, p.y + 0.0, p.z + 0.0] }
                    };
                    let mut arm = emit_trs_node(&format!("{owner}_armature"), 0, gtrs);
                    if let Some(o) = arm.as_object_mut() {
                        o.remove("mesh");
                    }
                    if let Some(parent) = r.parent {
                        pending_children.push((gltf_nodes.len(), parent, inst.trs));
                        gltf_nodes.push(arm);
                    } else {
                        push_child_node(arm, inst.group, &mut gltf_nodes, &mut root_node_indices, &mut group_node_map, &mut group_children);
                    }
                    let arm_idx = gltf_nodes.len() - 1;
                    moving.parts.entry(inst.name).or_default().push(arm_idx);
                    let first = gltf_nodes.len();
                    moving.skeletons.push(crate::animation::GltfSkeleton { parts: vec![inst.name], first, bones });
                    for (bi, b) in bones.iter().enumerate() {
                        let h = conv(b.head);
                        let t = match b.parent {
                            Some(pi) => {
                                let ph = conv(bones[pi].head);
                                [h[0] - ph[0], h[1] - ph[1], h[2] - ph[2]]
                            }
                            None => {
                                group_children.entry(arm_idx).or_default().push(first + bi);
                                h
                            }
                        };
                        let children: Vec<usize> = bones.iter().enumerate().filter(|(_, c)| c.parent == Some(bi)).map(|(ci, _)| first + ci).collect();
                        let tail = conv(b.tail - b.head);
                        let mut n = serde_json::json!({"name": b.name, "translation": t, "extras": {"marmor_tail": tail}});
                        if !children.is_empty() {
                            n["children"] = serde_json::json!(children);
                        }
                        gltf_nodes.push(n);
                    }
                    while (bin.len() & 3) != 0 { bin.push(0); }
                    let off = bin.len();
                    for b in bones {
                        let h = conv(b.head);
                        let m: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -h[0] as f32, -h[1] as f32, -h[2] as f32, 1.0];
                        for x in m {
                            bin.extend_from_slice(&x.to_le_bytes());
                        }
                    }
                    let bv = bviews.len();
                    bviews.push(serde_json::json!({"buffer":0,"byteOffset":off,"byteLength":bones.len()*64}));
                    let acc = accessors.len();
                    accessors.push(serde_json::json!({"bufferView":bv,"componentType":5126,"count":bones.len(),"type":"MAT4"}));
                    let joints: Vec<usize> = (first..first + bones.len()).collect();
                    gltf_nodes[mesh_node]["skin"] = serde_json::json!(gltf_skins.len());
                    gltf_skins.push(serde_json::json!({"inverseBindMatrices": acc, "joints": joints, "skeleton": arm_idx, "name": format!("{owner}_skin")}));
                }
            }
            ScenePackStrategy::GpuInstance | ScenePackStrategy::GpuInstanceSpatialCells => {
                if emitted_gpu_proto[inst.proto_idx] {
                    continue;
                }
                emitted_gpu_proto[inst.proto_idx] = true;
                let cluster = &proto_clusters[inst.proto_idx];
                let proto = prototypes[inst.proto_idx];
                let proto_center = {
                    let bb = proto.aabb();
                    (bb.min + bb.max) * 0.5
                };
                let mut by_group: BTreeMap<Option<&str>, Vec<usize>> = BTreeMap::new();
                for &ii in cluster {
                    by_group.entry(instances[ii].group).or_default().push(ii);
                }

                let world_centers: Vec<[f64; 3]> = instances
                    .iter()
                    .map(|it| {
                        let c = it.trs.apply_point(proto_center);
                        [c.x, c.y, c.z]
                    })
                    .collect();

                for (grp_opt, grp_idxs) in by_group {
                    let batches = if strat == ScenePackStrategy::GpuInstanceSpatialCells {
                        partition_spatial_cells(&world_centers, &grp_idxs)
                    } else {
                        vec![grp_idxs]
                    };
                    let multi_cell = batches.len() > 1;
                    for (cell_i, batch) in batches.into_iter().enumerate() {
                        if batch.len() == 1 {
                            let one = &instances[batch[0]];
                            let gtrs = one.trs.to_gltf_space(opts.yup, k);
                            push_child_node(
                                emit_trs_node(one.name, mesh_idx, gtrs),
                                grp_opt,
                                &mut gltf_nodes,
                                &mut root_node_indices,
                                &mut group_node_map,
                                &mut group_children,
                            );
                            continue;
                        }
                        let gtrs_list: Vec<crate::instancing::Trs> = batch
                            .iter()
                            .map(|&ii| instances[ii].trs.to_gltf_space(opts.yup, k))
                            .collect();
                        let any_rot = gtrs_list.iter().any(|t| t.has_rotation());
                        let any_scale = gtrs_list.iter().any(|t| t.has_scale());

                        let mut inst_attrs = serde_json::Map::new();

                        while (bin.len() & 3) != 0 { bin.push(0); }
                        let t_off = bin.len();
                        for t in &gtrs_list {
                            for c in t.translation {
                                bin.extend_from_slice(&(c as f32).to_le_bytes());
                            }
                        }
                        let t_bv = bviews.len();
                        bviews.push(serde_json::json!({"buffer":0,"byteOffset":t_off,"byteLength":gtrs_list.len()*12}));
                        let t_acc = accessors.len();
                        accessors.push(serde_json::json!({"bufferView":t_bv,"componentType":5126,"count":gtrs_list.len(),"type":"VEC3"}));
                        inst_attrs.insert("TRANSLATION".into(), serde_json::json!(t_acc));

                        if any_rot {
                            let r_off = bin.len();
                            for t in &gtrs_list {
                                for c in t.rotation {
                                    bin.extend_from_slice(&(c as f32).to_le_bytes());
                                }
                            }
                            let r_bv = bviews.len();
                            bviews.push(serde_json::json!({"buffer":0,"byteOffset":r_off,"byteLength":gtrs_list.len()*16}));
                            let r_acc = accessors.len();
                            accessors.push(serde_json::json!({"bufferView":r_bv,"componentType":5126,"count":gtrs_list.len(),"type":"VEC4"}));
                            inst_attrs.insert("ROTATION".into(), serde_json::json!(r_acc));
                        }

                        if any_scale {
                            let s_off = bin.len();
                            for t in &gtrs_list {
                                for c in t.scale {
                                    bin.extend_from_slice(&(c as f32).to_le_bytes());
                                }
                            }
                            let s_bv = bviews.len();
                            bviews.push(serde_json::json!({"buffer":0,"byteOffset":s_off,"byteLength":gtrs_list.len()*12}));
                            let s_acc = accessors.len();
                            accessors.push(serde_json::json!({"bufferView":s_bv,"componentType":5126,"count":gtrs_list.len(),"type":"VEC3"}));
                            inst_attrs.insert("SCALE".into(), serde_json::json!(s_acc));
                        }

                        let base_name = instances[batch[0]].name;
                        let node_name = if multi_cell {
                            format!("{base_name}_cell{cell_i}")
                        } else {
                            format!("{base_name}_instances")
                        };
                        push_child_node(
                            serde_json::json!({
                                "name": node_name,
                                "mesh": mesh_idx,
                                "extensions": {
                                    "EXT_mesh_gpu_instancing": {
                                        "attributes": serde_json::Value::Object(inst_attrs)
                                    }
                                }
                            }),
                            grp_opt,
                            &mut gltf_nodes,
                            &mut root_node_indices,
                            &mut group_node_map,
                            &mut group_children,
                        );
                        used_gpu_instancing = true;
                    }
                }
            }
        }
    }

    // Nest rig children under their parent node with parent-local transforms.
    for (node_idx, parent, world) in pending_children {
        let local = name_to_node.get(parent).and_then(|&(pidx, pworld)| {
            let l = pworld.inverse()?.compose(&world)?;
            Some((pidx, l))
        });
        match local {
            Some((pidx, l)) => {
                let g = l.to_gltf_space(opts.yup, k);
                let node = &mut gltf_nodes[node_idx];
                if let Some(obj) = node.as_object_mut() {
                    obj.remove("translation");
                    obj.remove("rotation");
                    obj.remove("scale");
                }
                if g.has_translation() {
                    node["translation"] = serde_json::json!(g.translation.map(|c| c as f32));
                }
                if g.has_rotation() {
                    node["rotation"] = serde_json::json!(g.rotation.map(|c| c as f32));
                }
                if g.has_scale() {
                    node["scale"] = serde_json::json!(g.scale.map(|c| c as f32));
                }
                group_children.entry(pidx).or_default().push(node_idx);
            }
            None => root_node_indices.push(node_idx),
        }
    }

    // Sockets: empty nodes on the part, the bone or the group they belong to.
    for s in sockets {
        let bone = s.bone_in(nodes);
        let skeleton = bone.and_then(|b| moving.skeletons.iter().find(|k| s.part.as_deref().is_some_and(|p| k.parts.contains(&p))).map(|k| k.first + b.0));
        let part = s.part.as_deref().and_then(|p| name_to_node.get(p).copied());
        let group = s.group.as_deref().and_then(|g| group_node_map.get(g).copied());
        let local = match skeleton {
            Some(_) => s.local(None, bone.map(|b| b.1)),
            None => s.local(part.map(|p| p.1), None),
        };
        let mut node = emit_trs_node(&s.name, 0, local.to_gltf_space(opts.yup, k));
        if let Some(o) = node.as_object_mut() {
            o.remove("mesh");
        }
        node["extras"] = serde_json::json!({"marmor_socket": true});
        match skeleton.or(part.map(|p| p.0)).or(group) {
            Some(p) => group_children.entry(p).or_default().push(gltf_nodes.len()),
            None => root_node_indices.push(gltf_nodes.len()),
        }
        gltf_nodes.push(node);
    }

    for (pidx, children) in group_children {
        // A bone has its child bones already.
        let mut all: Vec<usize> = gltf_nodes[pidx]["children"].as_array().map(|c| c.iter().filter_map(|i| i.as_u64().map(|i| i as usize)).collect()).unwrap_or_default();
        all.extend(children);
        if !all.is_empty() {
            gltf_nodes[pidx]["children"] = serde_json::json!(all);
        }
    }

    if gltf_nodes.is_empty() || root_node_indices.is_empty() {
        return Err("scene had no non-empty meshes to export".into());
    }
    let mut data = crate::animation::GltfData { bin: &mut bin, views: &mut bviews, accessors: &mut accessors };
    let animations = crate::animation::write_gltf(clips, &moving, rig, &gltf_nodes, (opts.yup, k), &mut data);
    while bin.len() % 4 != 0 { bin.push(0); }
    let image_json = images.write(&mut bin, bviews.len()).map(|(views, json)| {
        bviews.extend(views);
        json
    });

    let mut root = serde_json::json!({
        "asset": {"version": "2.0", "generator": WRITER, "extras": {"marmor_yup": opts.yup}},
        "scene": 0,
        "scenes": [{"nodes": root_node_indices}],
        "nodes": gltf_nodes,
        "meshes": gltf_meshes,
        "accessors": accessors,
        "bufferViews": bviews,
        "buffers": [{"byteLength": bin.len()}]
    });
    if let Some(a) = apart {
        root["buffers"][0]["uri"] = a.bin.as_str().into();
        root["asset"]["extras"][crate::gltf_files::MADE] = made_here(&images.files, a);
    }
    if !gltf_materials.is_empty() {
        root["materials"] = serde_json::json!(gltf_materials);
    }
    if let Some([imgs, texs, samplers]) = image_json {
        root["images"] = imgs;
        root["textures"] = texs;
        root["samplers"] = samplers;
    }
    if !animations.is_empty() {
        root["animations"] = serde_json::json!(animations);
    }
    if !gltf_skins.is_empty() {
        root["skins"] = serde_json::json!(gltf_skins);
    }
    if used_gpu_instancing {
        used_extensions.insert("EXT_mesh_gpu_instancing");
        root["extensionsRequired"] = serde_json::json!(["EXT_mesh_gpu_instancing"]);
    }
    if !used_extensions.is_empty() {
        let list: Vec<&str> = used_extensions.into_iter().collect();
        root["extensionsUsed"] = serde_json::json!(list);
    }

    Ok(Gltf { json: root.to_string(), bin, images: images.files() })
}

/// Export a PolyMesh to binary glTF 2.0 (.glb) with flat/smooth normals,
/// optional explicit `TEXCOORD_0` UVs (omitted when no UVs exist so smooth `(POSITION, NORMAL)` vertices weld cleanly),
/// and optional per-face PBR `materials`.
/// Note: `yup = true` emits glTF 2.0 spec-compliant Y-up coordinates (`(x,y,z) -> (x,z,-y)`).
pub fn write_glb(mesh: &PolyMesh, path: &Path, yup: bool) -> Result<(), String> {
    write_glb_with_unit(mesh, path, yup, Unit::Meter)
}

/// Write a `.glb` file, scaling positions from `unit` to glTF metres.
pub fn write_glb_with_unit(mesh: &PolyMesh, path: &Path, yup: bool, unit: Unit) -> Result<(), String> {
    let bytes = write_glb_bytes_with_unit(mesh, yup, unit)?;
    let f = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut w = BufWriter::new(f);
    w.write_all(&bytes).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())
}

/// `.obj` bytes without a material library (see [`write_obj_with_mtl_bytes`]).
pub fn write_obj_bytes(mesh: &PolyMesh) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(mesh.verts.len() * 32 + mesh.faces.len() * 20);
    writeln!(out, "# Exported by {WRITER}").map_err(|e| e.to_string())?;
    write_obj_part(&mut out, mesh, &mut [0, 0, 0], &[]).map_err(|e| e.to_string())?;
    Ok(out)
}

/// `.obj` bytes that use the material library `mtl_file` (`mtllib`, `usemtl` per run of faces),
/// and that library's `.mtl` bytes; `None` (and no `mtllib`) when the part has no materials.
pub fn write_obj_with_mtl_bytes(mesh: &PolyMesh, mtl_file: &str) -> Result<(Vec<u8>, Option<Vec<u8>>), String> {
    write_scene_obj_with_mtl_bytes(&[("", mesh)], mtl_file)
}

/// Multi-object `.obj` (`o <name>` per part, when names are given) with a shared material library,
/// as [`write_obj_with_mtl_bytes`].
pub fn write_scene_obj_with_mtl_bytes(parts: &[(&str, &PolyMesh)], mtl_file: &str) -> Result<(Vec<u8>, Option<Vec<u8>>), String> {
    let meshes: Vec<&PolyMesh> = parts.iter().map(|(_, m)| *m).collect();
    let (lib, slots) = crate::obj_mtl::library(&meshes);
    let mut out = Vec::new();
    let scene = parts.len() > 1 || parts.iter().any(|(n, _)| !n.is_empty());
    let e = |x: std::io::Error| x.to_string();
    writeln!(out, "# Exported by {WRITER}{}", if scene { " (multi-object scene)" } else { "" }).map_err(e)?;
    if !lib.is_empty() {
        writeln!(out, "mtllib {}", mtl_file.replace(char::is_whitespace, "_")).map_err(e)?;
    }
    let mut offsets = [0usize; 3];
    for (k, &(name, mesh)) in parts.iter().enumerate() {
        if mesh.verts.is_empty() || mesh.faces.is_empty() {
            continue;
        }
        if scene {
            let clean: String = name.chars().map(|c| if c.is_whitespace() { '_' } else { c }).collect();
            writeln!(out, "o {}", if clean.is_empty() { "part" } else { &clean }).map_err(e)?;
        }
        write_obj_part(&mut out, mesh, &mut offsets, &slots[k]).map_err(e)?;
    }
    Ok((out, (!lib.is_empty()).then(|| crate::obj_mtl::write_mtl(&lib))))
}

/// Any face carries UVs: only after an explicit UV op (`unwrap`, `uv_project`, ...); plain parts
/// have none, so their `.obj` has no `vt`. Faces a partial map leaves out are written at (0, 0),
/// as the `.glb` exporter writes them.
fn obj_has_uv(mesh: &PolyMesh) -> bool {
    mesh.faces.iter().any(|f| !f.uvs.is_empty() && f.uvs.len() == f.verts.len())
}

/// Shading normals for `.obj`: `Some(corner normals, smooth face flags)` when any corner shades
/// differently from its face (smooth shading, sharp marks or custom normals); `None` when the part
/// shades flat everywhere, so a flat part keeps its plain `v` / `f` file.
fn obj_shading(mesh: &PolyMesh) -> Option<(Vec<Vec<Vec3>>, Vec<bool>)> {
    let normals = mesh.compute_corner_normals();
    let custom = crate::marks::custom_normals_world(mesh).is_some();
    let smooth: Vec<bool> = normals
        .iter()
        .enumerate()
        .map(|(fi, cs)| {
            let n = mesh.face_normal(fi);
            let n = if n.len_sq() > 1e-18 { n.normalized() } else { return true };
            cs.iter().any(|c| (*c - n).len_sq() > 1e-12)
        })
        .collect();
    if custom || smooth.iter().any(|&s| s) {
        Some((normals, smooth))
    } else {
        None
    }
}

/// OBJ body of one part: `v`, `vt` (when any face has UVs; the others at (0, 0)), `vn` (shared, one per distinct
/// corner normal, when the part is not flat everywhere) with `s 1` / `s off` before smooth and
/// flat faces, and `f v`, `v/vt`, `v//vn` or `v/vt/vn`. `offsets` = (v, vt, vn) written before.
/// `mtl` names each material slot for `usemtl` (empty = no materials written).
fn write_obj_part(out: &mut Vec<u8>, mesh: &PolyMesh, offsets: &mut [usize; 3], mtl: &[String]) -> std::io::Result<()> {
    use crate::hash::HashMap;
    let has_uv = obj_has_uv(mesh);
    let shading = obj_shading(mesh);
    for v in &mesh.verts {
        writeln!(out, "v {} {} {}", fixed(v.x, 6), fixed(v.y, 6), fixed(v.z, 6))?;
    }
    if has_uv {
        for f in &mesh.faces {
            let zeros = vec![[0.0f32; 2]; f.verts.len()];
            let uvs: &[[f32; 2]] = if f.uvs.len() == f.verts.len() { &f.uvs } else { &zeros };
            for uv in uvs {
                writeln!(out, "vt {} {}", fixed(f64::from(uv[0]), 6), fixed(f64::from(uv[1]), 6))?;
            }
        }
    }
    // Distinct normals by their written text, so the file stays small and exact.
    let mut vn_index: Vec<Vec<usize>> = Vec::new();
    let mut vn_count = 0usize;
    if let Some((normals, _)) = &shading {
        let mut seen: HashMap<String, usize> = HashMap::default();
        for cs in normals {
            let mut row = Vec::with_capacity(cs.len());
            for n in cs {
                let text = format!("{} {} {}", fixed(n.x, 6), fixed(n.y, 6), fixed(n.z, 6));
                let id = match seen.get(&text) {
                    Some(&i) => i,
                    None => {
                        writeln!(out, "vn {text}")?;
                        seen.insert(text, vn_count);
                        vn_count += 1;
                        vn_count - 1
                    }
                };
                row.push(id);
            }
            vn_index.push(row);
        }
    }
    let mut corner = 0usize;
    let mut cur_smooth: Option<bool> = None;
    let mut cur_mtl: Option<usize> = None;
    for (fi, face) in mesh.faces.iter().enumerate() {
        if !mtl.is_empty() {
            let k = (face.mat_id as usize).min(mtl.len() - 1);
            if cur_mtl != Some(k) {
                writeln!(out, "usemtl {}", mtl[k])?;
                cur_mtl = Some(k);
            }
        }
        if let Some((_, smooth)) = &shading {
            if cur_smooth != Some(smooth[fi]) {
                writeln!(out, "{}", if smooth[fi] { "s 1" } else { "s off" })?;
                cur_smooth = Some(smooth[fi]);
            }
        }
        write!(out, "f")?;
        for (ci, &vi) in face.verts.iter().enumerate() {
            corner += 1;
            let v = offsets[0] + vi + 1;
            match (has_uv, shading.is_some()) {
                (true, true) => write!(out, " {v}/{}/{}", offsets[1] + corner, offsets[2] + vn_index[fi][ci] + 1)?,
                (true, false) => write!(out, " {v}/{}", offsets[1] + corner)?,
                (false, true) => write!(out, " {v}//{}", offsets[2] + vn_index[fi][ci] + 1)?,
                (false, false) => write!(out, " {v}")?,
            }
        }
        writeln!(out)?;
    }
    offsets[0] += mesh.verts.len();
    if has_uv {
        offsets[1] += corner;
    }
    offsets[2] += vn_count;
    Ok(())
}

/// Export a multi-object named scene to Wavefront `.obj` bytes with `o <name>` object groups.
pub fn write_scene_obj_bytes(parts: &[(&str, &PolyMesh)]) -> Result<Vec<u8>, String> {
    if parts.is_empty() {
        return Err("cannot export empty scene to OBJ".into());
    }
    let total_v: usize = parts.iter().map(|(_, m)| m.verts.len()).sum();
    let total_f: usize = parts.iter().map(|(_, m)| m.faces.len()).sum();
    if total_v == 0 || total_f == 0 {
        return Err("scene had no non-empty meshes to export".into());
    }
    let mut out = Vec::with_capacity(total_v * 32 + total_f * 20 + parts.len() * 24);
    writeln!(out, "# Exported by {WRITER} (multi-object scene)").map_err(|e| e.to_string())?;
    // v / vt / vn counts written so far.
    let mut offsets = [0usize; 3];
    for &(name, mesh) in parts {
        if mesh.verts.is_empty() || mesh.faces.is_empty() {
            continue;
        }
        let clean_name: String = name
            .chars()
            .map(|c| if c.is_whitespace() { '_' } else { c })
            .collect();
        writeln!(out, "o {}", if clean_name.is_empty() { "part" } else { &clean_name })
            .map_err(|e| e.to_string())?;
        write_obj_part(&mut out, mesh, &mut offsets, &[]).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Write a `.obj`, and next to it a `.mtl` of the same name when the part has materials.
pub fn write_obj(mesh: &PolyMesh, path: &Path) -> Result<(), String> {
    let mtl_path = path.with_extension("mtl");
    let mtl_file = mtl_path.file_name().and_then(|s| s.to_str()).unwrap_or("materials.mtl").to_string();
    let (bytes, mtl) = write_obj_with_mtl_bytes(mesh, &mtl_file)?;
    if let Some(m) = mtl {
        std::fs::write(&mtl_path, m).map_err(|e| format!("create {}: {e}", mtl_path.display()))?;
    }
    let f = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut w = BufWriter::new(f);
    w.write_all(&bytes).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())
}

pub fn write_stl_binary_bytes(mesh: &PolyMesh) -> Result<Vec<u8>, String> {
    type StlTri = ([f32; 3], [f32; 3], [f32; 3], [f32; 3]);
    let mut tris: Vec<StlTri> = Vec::new();
    let face_tris = mesh.export_triangles()?;
    for (fi, (f, ft)) in mesh.faces.iter().zip(&face_tris).enumerate() {
        let n = mesh.face_normal(fi).to_f32_array();
        let fv = &f.verts;
        for [a, b, c] in ft.iter().map(|t| t.map(|k| fv[k])) {
            tris.push((
                n,
                mesh.verts[a].to_f32_array(),
                mesh.verts[b].to_f32_array(),
                mesh.verts[c].to_f32_array(),
            ));
        }
    }
    let mut out = Vec::with_capacity(84 + tris.len() * 50);
    let mut header = [0u8; 80];
    let msg = format!("{WRITER} binary STL");
    header[..msg.len()].copy_from_slice(msg.as_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for (n, a, b, c) in tris {
        for v in [n, a, b, c] {
            for x in v {
                out.extend_from_slice(&(x + 0.0).to_le_bytes());
            }
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    Ok(out)
}

pub fn write_stl_binary(mesh: &PolyMesh, path: &Path) -> Result<(), String> {
    let bytes = write_stl_binary_bytes(mesh)?;
    let f = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut w = BufWriter::new(f);
    w.write_all(&bytes).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())
}

/// Export a PolyMesh to 3MF bytes, declaring model coordinates as metres.
pub fn write_3mf_bytes(mesh: &PolyMesh) -> Result<Vec<u8>, String> {
    write_3mf_bytes_with_unit(mesh, Unit::Meter)
}

fn xml_escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn package_3mf_zip(model: &str) -> Vec<u8> {
    let content_types = concat!(
        r#"<?xml version="1.0" encoding="UTF-8"?>"#,
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
        r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
        r#"<Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/>"#,
        r#"</Types>"#
    );
    let rels = concat!(
        r#"<?xml version="1.0" encoding="UTF-8"?>"#,
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        r#"<Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>"#,
        r#"</Relationships>"#
    );
    let files: [(&str, &[u8]); 3] = [
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", rels.as_bytes()),
        ("3D/3dmodel.model", model.as_bytes()),
    ];

    // Fixed DOS timestamp 1980-01-01 00:00 (date 0 = "1980-00-00" is not a valid calendar date;
    // a fixed value keeps the archive byte-reproducible).
    const DOS_TIME: u16 = 0;
    const DOS_DATE: u16 = (1 << 5) | 1;
    let mut zip = Vec::with_capacity(model.len() + 1024);
    let mut central = Vec::with_capacity(256);
    for (name, data) in &files {
        let off = zip.len() as u32;
        let crc = zip_crc32(data);
        let len = data.len() as u32;
        let nb = name.as_bytes();
        zip.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&DOS_TIME.to_le_bytes());
        zip.extend_from_slice(&DOS_DATE.to_le_bytes());
        zip.extend_from_slice(&crc.to_le_bytes());
        zip.extend_from_slice(&len.to_le_bytes());
        zip.extend_from_slice(&len.to_le_bytes());
        zip.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(nb);
        zip.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&DOS_TIME.to_le_bytes());
        central.extend_from_slice(&DOS_DATE.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&off.to_le_bytes());
        central.extend_from_slice(nb);
    }
    let cd_off = zip.len() as u32;
    let cd_len = central.len() as u32;
    zip.extend_from_slice(&central);
    zip.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&(files.len() as u16).to_le_bytes());
    zip.extend_from_slice(&(files.len() as u16).to_le_bytes());
    zip.extend_from_slice(&cd_len.to_le_bytes());
    zip.extend_from_slice(&cd_off.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip
}

/// The material slot a face is drawn with: its `mat_id`, clamped to the last material.
fn face_material(mesh: &PolyMesh, fi: usize) -> usize {
    (mesh.faces[fi].mat_id as usize).min(mesh.materials.len().saturating_sub(1))
}

/// `#RRGGBBAA` of a material's display sRGB colour and alpha.
fn hex_rgba(c: [f32; 4]) -> String {
    let b = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}{:02X}", b(c[0]), b(c[1]), b(c[2]), b(c[3]))
}

/// One 3MF `<object>` (with its `<basematerials>` group first when the part has materials:
/// every material by name and display colour, the object's `pid`/`pindex` its first face's
/// material the one most faces use, `pid` + `p1` on the triangles of other materials).
/// Returns the object id.
fn push_3mf_object(model: &mut String, name: Option<&str>, mesh: &PolyMesh, next_id: &mut usize) -> Result<usize, String> {
    let face_tris = mesh.export_triangles()?;
    let mats = !mesh.materials.is_empty();
    let mut pid = String::new();
    let mut default_mat = 0;
    let mut bid = 0;
    if mats {
        bid = *next_id;
        *next_id += 1;
        model.push_str(&format!(r#"<basematerials id="{bid}">"#));
        for m in &mesh.materials {
            model.push_str(&format!(r#"<base name="{}" displaycolor="{}"/>"#, xml_escape_attr(&m.name), hex_rgba(m.color)));
        }
        model.push_str("</basematerials>");
        let mut uses = vec![0usize; mesh.materials.len()];
        for fi in 0..mesh.faces.len() {
            uses[face_material(mesh, fi)] += 1;
        }
        // The most used material (the first on a tie) is the object's; the rest are per triangle.
        default_mat = (0..uses.len()).max_by_key(|&m| (uses[m], std::cmp::Reverse(m))).unwrap_or(0);
        pid = format!(r#" pid="{bid}" pindex="{default_mat}""#);
    }
    let oid = *next_id;
    *next_id += 1;
    let name_attr = name.map(|n| format!(r#" name="{}""#, xml_escape_attr(n))).unwrap_or_default();
    model.push_str(&format!(r#"<object id="{oid}"{name_attr}{pid} type="model"><mesh><vertices>"#));
    for v in &mesh.verts {
        model.push_str(&format!(r#"<vertex x="{}" y="{}" z="{}"/>"#, coord(v.x), coord(v.y), coord(v.z)));
    }
    model.push_str("</vertices><triangles>");
    for (fi, (f, ft)) in mesh.faces.iter().zip(&face_tris).enumerate() {
        let fv = &f.verts;
        // The group is named on the triangle too: readers (lib3mf among them) apply `p1` only
        // with a triangle-level `pid`.
        let p1 = if mats && face_material(mesh, fi) != default_mat { format!(r#" pid="{bid}" p1="{}""#, face_material(mesh, fi)) } else { String::new() };
        for [a, b, c] in ft.iter().map(|t| t.map(|k| fv[k])) {
            model.push_str(&format!(r#"<triangle v1="{a}" v2="{b}" v3="{c}"{p1}/>"#));
        }
    }
    model.push_str("</triangles></mesh></object>");
    Ok(oid)
}

/// Export a PolyMesh to 3MF bytes (3D Manufacturing Format: pure-Rust OPC ZIP + XML, zero crates).
/// Vertices are written in model units and `model/@unit` declares `unit`, so slicers and CAD
/// tools interpret the coordinates at the right physical size. The part's materials are a
/// `<basematerials>` group (name and display colour) and every triangle carries its face's.
pub fn write_3mf_bytes_with_unit(mesh: &PolyMesh, unit: Unit) -> Result<Vec<u8>, String> {
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return Err("cannot export empty mesh to 3MF".into());
    }
    if mesh.surface {
        return Err(crate::surface::needs_solid_msg(".3mf export"));
    }
    let mut model = String::with_capacity(mesh.verts.len() * 48 + mesh.faces.len() * 40 + 512);
    model.push_str(&format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><model unit="{}" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources>"#,
        unit.threemf_name()
    ));
    let mut next_id = 1;
    let oid = push_3mf_object(&mut model, None, mesh, &mut next_id)?;
    model.push_str(&format!(r#"</resources><build><item objectid="{oid}"/></build></model>"#));
    Ok(package_3mf_zip(&model))
}

/// Export a multi-object named scene to 3MF bytes with separate named `<object>` entries.
pub fn write_scene_3mf_bytes_with_unit(parts: &[(&str, &PolyMesh)], unit: Unit) -> Result<Vec<u8>, String> {
    let non_empty: Vec<(&str, &PolyMesh)> = parts
        .iter()
        .copied()
        .filter(|(_, m)| !m.verts.is_empty() && !m.faces.is_empty())
        .collect();
    if non_empty.is_empty() {
        return Err("cannot export empty scene to 3MF".into());
    }
    if let Some((name, _)) = non_empty.iter().find(|(_, m)| m.surface) {
        return Err(crate::surface::needs_solid_msg(&format!(".3mf export of '{name}'")));
    }
    let est_v: usize = non_empty.iter().map(|(_, m)| m.verts.len()).sum();
    let est_f: usize = non_empty.iter().map(|(_, m)| m.faces.len()).sum();
    let mut model = String::with_capacity(est_v * 48 + est_f * 40 + 512 + non_empty.len() * 128);
    model.push_str(&format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><model unit="{}" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources>"#,
        unit.threemf_name()
    ));
    let mut ids: Vec<usize> = Vec::with_capacity(non_empty.len());
    let mut next_id = 1;
    for &(name, mesh) in &non_empty {
        ids.push(push_3mf_object(&mut model, Some(name), mesh, &mut next_id).map_err(|e| format!("'{name}': {e}"))?);
    }
    model.push_str("</resources><build>");
    for oid in ids {
        model.push_str(&format!(r#"<item objectid="{oid}"/>"#));
    }
    model.push_str("</build></model>");
    Ok(package_3mf_zip(&model))
}

/// Export a PolyMesh to 3MF (3D Manufacturing Format: pure-Rust OPC ZIP + XML, zero crates).
pub fn write_3mf(mesh: &PolyMesh, path: &Path) -> Result<(), String> {
    write_3mf_with_unit(mesh, path, Unit::Meter)
}

/// Export a PolyMesh to a 3MF file declaring `unit`.
pub fn write_3mf_with_unit(mesh: &PolyMesh, path: &Path, unit: Unit) -> Result<(), String> {
    let zip = write_3mf_bytes_with_unit(mesh, unit)?;
    let f = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut w = BufWriter::new(f);
    w.write_all(&zip).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())
}

pub(crate) fn zip_crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Export a PolyMesh to faceted ISO 10303-21 STEP (AP214) bytes (watertight planar-face solid;
/// no analytic cylindrical/NURBS surfaces).
pub fn write_step_bytes(mesh: &PolyMesh) -> Result<Vec<u8>, String> {
    write_step_bytes_with_unit(mesh, Unit::Meter)
}

/// STEP `#9` LENGTH_UNIT entity (plus helper entities `#14..#17` for non-SI units such as inches).
/// Metric units use `SI_UNIT` with an SI prefix; imperial units use `CONVERSION_BASED_UNIT`
/// defined against millimetres.
fn step_length_unit_entities(unit: Unit) -> String {
    let si = |prefix: &str| format!("#9=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT({prefix},.METRE.));\n");
    let imperial = |name: &str, mm: &str| {
        format!(
            "#9=(CONVERSION_BASED_UNIT('{name}',#14)LENGTH_UNIT()NAMED_UNIT(#15));\n\
             #14=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE({mm}),#16);\n\
             #15=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);\n\
             #16=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n"
        )
    };
    match unit {
        Unit::Meter => si("$"),
        Unit::Centimeter => si(".CENTI."),
        Unit::Millimeter => si(".MILLI."),
        Unit::Micrometer => si(".MICRO."),
        Unit::Inch => imperial("INCH", "25.4"),
        Unit::Foot => imperial("FOOT", "304.8"),
    }
}

fn step_escape_str(s: &str) -> String {
    s.chars()
        .map(|c| if c == '\'' || c.is_control() { '_' } else { c })
        .collect()
}

/// AP214 presentation of one colour: `COLOUR_RGB` through `PRESENTATION_STYLE_ASSIGNMENT`
/// (surface style, both sides). Returns the style assignment's id.
fn push_step_colour(s: &mut String, next_id: &mut usize, name: &str, c: [f32; 4]) -> usize {
    let id0 = *next_id;
    *next_id += 7;
    let f = |x: f32| fixed(x.clamp(0.0, 1.0) as f64, 6);
    s.push_str(&format!("#{id0}=COLOUR_RGB('{}',{},{},{});\n", step_escape_str(name), f(c[0]), f(c[1]), f(c[2])));
    s.push_str(&format!("#{}=FILL_AREA_STYLE_COLOUR('',#{id0});\n", id0 + 1));
    s.push_str(&format!("#{}=FILL_AREA_STYLE('',(#{}));\n", id0 + 2, id0 + 1));
    s.push_str(&format!("#{}=SURFACE_STYLE_FILL_AREA(#{});\n", id0 + 3, id0 + 2));
    s.push_str(&format!("#{}=SURFACE_SIDE_STYLE('',(#{}));\n", id0 + 4, id0 + 3));
    s.push_str(&format!("#{}=SURFACE_STYLE_USAGE(.BOTH.,#{});\n", id0 + 5, id0 + 4));
    s.push_str(&format!("#{}=PRESENTATION_STYLE_ASSIGNMENT((#{}));\n", id0 + 6, id0 + 5));
    id0 + 6
}

/// One solid; with materials, its colour as `STYLED_ITEM`s pushed to `styled` (one on the solid
/// when every face has the same material, else one per face).
fn append_step_solid(
    mesh: &PolyMesh,
    solid_name: &str,
    s: &mut String,
    next_id: &mut usize,
    styled: &mut Vec<usize>,
) -> Option<usize> {
    let mut alloc = || {
        let id = *next_id;
        *next_id += 1;
        id
    };
    if mesh.verts.is_empty() || mesh.faces.is_empty() {
        return None;
    }

    let mut vp_ids = Vec::with_capacity(mesh.verts.len());
    let mut cp_ids = Vec::with_capacity(mesh.verts.len());
    for v in &mesh.verts {
        let cpid = alloc();
        let vpid = alloc();
        s.push_str(&format!("#{cpid}=CARTESIAN_POINT('',({},{},{}));\n", fixed(v.x, 8), fixed(v.y, 8), fixed(v.z, 8)));
        s.push_str(&format!("#{vpid}=VERTEX_POINT('',#{cpid});\n"));
        cp_ids.push(cpid);
        vp_ids.push(vpid);
    }

    let mut planar_faces: Vec<Vec<usize>> = Vec::with_capacity(mesh.faces.len());
    // The source face of each entry of `planar_faces`.
    let mut pf_src: Vec<usize> = Vec::with_capacity(mesh.faces.len());
    // Warped faces are written as triangles (placeholders here, filled below).
    let mut split: Vec<usize> = Vec::new();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        if n < 3 {
            continue;
        }
        pf_src.push(fi);
        if n == 3 {
            planar_faces.push(f.verts.to_vec());
            continue;
        }
        let fnrm = mesh.face_normal(fi);
        let p0 = mesh.verts[f.verts[0]];
        let max_dev = f.verts[1..]
            .iter()
            .map(|&vi| (mesh.verts[vi] - p0).dot(fnrm).abs())
            .fold(0.0_f64, f64::fmax);
        if fnrm.len_sq() >= 0.5 && max_dev <= 1e-6 {
            planar_faces.push(f.verts.to_vec());
        } else {
            split.push(fi);
            planar_faces.push(Vec::new());
        }
    }
    if !split.is_empty() {
        // The warped faces' triangles, made to agree with each other and the planar faces (no
        // diagonal shared); on a clash that cannot be resolved the per-face split is kept.
        let mut tris: Vec<Option<smallvec::SmallVec<[[usize; 3]; 2]>>> = vec![None; mesh.faces.len()];
        for &fi in &split {
            tris[fi] = Some(mesh.triangulate_face_corners_out(fi).into_iter().collect());
        }
        let _ = crate::triangulate::resolve_clashes(mesh, &mut tris, true);
        let mut next = split.iter();
        let old = std::mem::take(&mut planar_faces);
        let old_src = std::mem::take(&mut pf_src);
        for (fv, src) in old.into_iter().zip(old_src) {
            if !fv.is_empty() {
                planar_faces.push(fv);
                pf_src.push(src);
            } else if let Some(&fi) = next.next() {
                let f = &mesh.faces[fi].verts;
                for t in tris[fi].iter().flatten() {
                    planar_faces.push(t.iter().map(|&k| f[k]).collect());
                    pf_src.push(fi);
                }
            }
        }
    }

    let mut edge_map: std::collections::BTreeMap<(usize, usize), usize> = std::collections::BTreeMap::new();
    for fv in &planar_faces {
        let n = fv.len();
        for i in 0..n {
            let u = fv[i];
            let v = fv[(i + 1) % n];
            if u == v {
                continue;
            }
            let key = if u < v { (u, v) } else { (v, u) };
            edge_map.entry(key).or_insert_with(|| {
                let diff = mesh.verts[key.1] - mesh.verts[key.0];
                let d = if diff.len_sq() > 1e-24 {
                    diff.normalized()
                } else {
                    Vec3::X
                };
                let dir_id = alloc();
                let vec_id = alloc();
                let line_id = alloc();
                let ec_id = alloc();
                s.push_str(&format!("#{dir_id}=DIRECTION('',({},{},{}));\n", fixed(d.x, 8), fixed(d.y, 8), fixed(d.z, 8)));
                s.push_str(&format!("#{vec_id}=VECTOR('',#{dir_id},1.0);\n"));
                s.push_str(&format!("#{line_id}=LINE('',#{},#{vec_id});\n", cp_ids[key.0]));
                s.push_str(&format!(
                    "#{ec_id}=EDGE_CURVE('',#{},#{},#{line_id},.T.);\n",
                    vp_ids[key.0], vp_ids[key.1]
                ));
                ec_id
            });
        }
    }

    let mut face_ids = Vec::with_capacity(planar_faces.len());
    // Material of each written face.
    let mut face_mats = Vec::with_capacity(planar_faces.len());
    for (fv, &src) in planar_faces.iter().zip(&pf_src) {
        let n = fv.len();
        if n < 3 {
            continue;
        }
        let v0 = mesh.verts[fv[0]];
        let mut nsum = Vec3::ZERO;
        for k in 1..(n - 1) {
            nsum += (mesh.verts[fv[k]] - v0).cross(mesh.verts[fv[k + 1]] - v0);
        }
        let fnrm = nsum.normalized();
        if fnrm.len_sq() < 0.5 {
            continue;
        }
        let mut ref_dir = None;
        for i in 0..n {
            let edge = mesh.verts[fv[(i + 1) % n]] - mesh.verts[fv[i]];
            let ortho = edge - fnrm * edge.dot(fnrm);
            if ortho.len_sq() > 1e-20 {
                ref_dir = Some(ortho.normalized());
                break;
            }
        }
        let ref_dir = ref_dir.unwrap_or_else(|| {
            let fallback = if fnrm.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
            fnrm.cross(fallback).normalized()
        });
        let mut oe_ids = Vec::with_capacity(n);
        for i in 0..n {
            let u = fv[i];
            let v = fv[(i + 1) % n];
            if u == v {
                continue;
            }
            let (key, same_sense) = if u < v { ((u, v), ".T.") } else { ((v, u), ".F.") };
            let ec_id = edge_map[&key];
            let oe_id = alloc();
            s.push_str(&format!("#{oe_id}=ORIENTED_EDGE('',*,*,#{ec_id},{same_sense});\n"));
            oe_ids.push(oe_id);
        }
        if oe_ids.len() < 3 {
            continue;
        }
        let el_id = alloc();
        let oe_list: Vec<String> = oe_ids.iter().map(|id| format!("#{id}")).collect();
        s.push_str(&format!("#{el_id}=EDGE_LOOP('',({}));\n", oe_list.join(",")));
        let fb_id = alloc();
        s.push_str(&format!("#{fb_id}=FACE_OUTER_BOUND('',#{el_id},.T.);\n"));
        let n_dir = alloc();
        let r_dir = alloc();
        let ax_id = alloc();
        let pl_id = alloc();
        let af_id = alloc();
        s.push_str(&format!("#{n_dir}=DIRECTION('',({},{},{}));\n", fixed(fnrm.x, 8), fixed(fnrm.y, 8), fixed(fnrm.z, 8)));
        s.push_str(&format!("#{r_dir}=DIRECTION('',({},{},{}));\n", fixed(ref_dir.x, 8), fixed(ref_dir.y, 8), fixed(ref_dir.z, 8)));
        s.push_str(&format!("#{ax_id}=AXIS2_PLACEMENT_3D('',#{},#{n_dir},#{r_dir});\n", cp_ids[fv[0]]));
        s.push_str(&format!("#{pl_id}=PLANE('',#{ax_id});\n"));
        s.push_str(&format!("#{af_id}=ADVANCED_FACE('',(#{fb_id}),#{pl_id},.T.);\n"));
        face_ids.push(af_id);
        face_mats.push(if mesh.materials.is_empty() { 0 } else { face_material(mesh, src) });
    }

    if face_ids.is_empty() {
        return None;
    }
    let sh_id = alloc();
    let msb_id = alloc();
    let f_list: Vec<String> = face_ids.iter().map(|id| format!("#{id}")).collect();
    s.push_str(&format!("#{sh_id}=CLOSED_SHELL('',({}));\n", f_list.join(",")));
    s.push_str(&format!(
        "#{msb_id}=MANIFOLD_SOLID_BREP('{}',#{sh_id});\n",
        step_escape_str(solid_name)
    ));
    if !mesh.materials.is_empty() {
        let mut psa: Vec<Option<usize>> = vec![None; mesh.materials.len()];
        let mut style = |m: usize, s: &mut String, next_id: &mut usize| -> usize {
            *psa[m].get_or_insert_with(|| push_step_colour(s, next_id, &mesh.materials[m].name, mesh.materials[m].color))
        };
        if face_mats.iter().all(|&m| m == face_mats[0]) {
            let p = style(face_mats[0], s, next_id);
            let si = *next_id;
            *next_id += 1;
            s.push_str(&format!("#{si}=STYLED_ITEM('color',(#{p}),#{msb_id});\n"));
            styled.push(si);
        } else {
            for (&af, &m) in face_ids.iter().zip(&face_mats) {
                let p = style(m, s, next_id);
                let si = *next_id;
                *next_id += 1;
                s.push_str(&format!("#{si}=STYLED_ITEM('color',(#{p}),#{af});\n"));
                styled.push(si);
            }
        }
    }
    Some(msb_id)
}

/// Export a multi-solid faceted STEP (AP214) scene declaring `unit`.
pub fn write_scene_step_bytes_with_unit(parts: &[(&str, &PolyMesh)], unit: Unit) -> Result<Vec<u8>, String> {
    let non_empty: Vec<(&str, &PolyMesh)> = parts
        .iter()
        .copied()
        .filter(|(_, m)| !m.verts.is_empty() && !m.faces.is_empty())
        .collect();
    if non_empty.is_empty() {
        return Err("cannot export empty scene to STEP".into());
    }
    if let Some((name, _)) = non_empty.iter().find(|(_, m)| m.surface) {
        return Err(crate::surface::needs_solid_msg(&format!(".step export of '{name}'")));
    }
    let est_v: usize = non_empty.iter().map(|(_, m)| m.verts.len()).sum();
    let est_f: usize = non_empty.iter().map(|(_, m)| m.faces.len()).sum();
    let rep_name = if non_empty.len() == 1 { "marmor_part" } else { "marmor_scene" };
    let mut s = String::with_capacity(est_v * 120 + est_f * 480 + 2048);
    s.push_str(&format!(
        "ISO-10303-21;\n\
         HEADER;\n\
         FILE_DESCRIPTION(('Marmor Pure-Rust Faceted Manifold Solid (Planar Faces)'),'2;1');\n\
         FILE_NAME('{rep_name}.step','2026-12-03T00:00:00',('marmor'),('{WRITER}'),'marmor-core','marmor','');\n\
         FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\n\
         ENDSEC;\n\
         DATA;\n\
         #1=APPLICATION_CONTEXT('automotive design');\n\
         #2=APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#1);\n\
         #3=PRODUCT_CONTEXT('',#1,'mechanical');\n\
         #4=PRODUCT('{rep_name}','{rep_name}','',(#3));\n\
         #5=PRODUCT_DEFINITION_FORMATION('','',#4);\n\
         #6=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');\n\
         #7=PRODUCT_DEFINITION('design','',#5,#6);\n\
         #8=PRODUCT_DEFINITION_SHAPE('','',#7);\n"
    ));
    s.push_str(&step_length_unit_entities(unit));
    s.push_str(&format!(
        "#10=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n\
         #11=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());\n\
         #12=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({:.6E}),#9,'distance_accuracy_value','');\n\
         #13=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#12))GLOBAL_UNIT_ASSIGNED_CONTEXT((#9,#10,#11))REPRESENTATION_CONTEXT('Context3D','3D Context'));\n",
        1e-6 / unit.meters_per_unit()
    ));

    let mut next_id = 20usize;
    let mut msb_ids = Vec::with_capacity(non_empty.len());
    let mut styled: Vec<usize> = Vec::new();
    for &(name, mesh) in &non_empty {
        if let Some(id) = append_step_solid(mesh, name, &mut s, &mut next_id, &mut styled) {
            msb_ids.push(id);
        }
    }
    if msb_ids.is_empty() {
        return Err("cannot export empty scene to STEP".into());
    }
    let rep_id = next_id;
    let sdr_id = next_id + 1;
    let msb_list: Vec<String> = msb_ids.iter().map(|id| format!("#{id}")).collect();
    s.push_str(&format!(
        "#{rep_id}=ADVANCED_BREP_SHAPE_REPRESENTATION('{rep_name}',({}),#13);\n",
        msb_list.join(",")
    ));
    s.push_str(&format!("#{sdr_id}=SHAPE_DEFINITION_REPRESENTATION(#8,#{rep_id});\n"));
    if !styled.is_empty() {
        // The parts' colours (AP214 presentation), read by CAD tools as the solids' / faces' colours.
        let list: Vec<String> = styled.iter().map(|id| format!("#{id}")).collect();
        s.push_str(&format!("#{}=MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',({}),#13);\n", sdr_id + 1, list.join(",")));
    }
    s.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok(s.into_bytes())
}

/// Export a PolyMesh to faceted STEP (AP214). Coordinates are written in model units and the
/// geometric context declares `unit` as its length unit. The 1e-6 m distance accuracy is
/// converted into model units so it stays physically constant.
pub fn write_step_bytes_with_unit(mesh: &PolyMesh, unit: Unit) -> Result<Vec<u8>, String> {
    if mesh.faces.is_empty() || mesh.verts.is_empty() {
        return Err("cannot export empty mesh to STEP".into());
    }
    if mesh.surface {
        return Err(crate::surface::needs_solid_msg(".step export"));
    }
    write_scene_step_bytes_with_unit(&[("marmor_solid", mesh)], unit)
}

/// Export a PolyMesh to faceted ISO 10303-21 STEP (AP214) planar-face manifold solid (`.step` / `.stp`).
pub fn write_step(mesh: &PolyMesh, path: &Path) -> Result<(), String> {
    write_step_with_unit(mesh, path, Unit::Meter)
}

/// Export a PolyMesh to a faceted STEP file declaring `unit`.
pub fn write_step_with_unit(mesh: &PolyMesh, path: &Path, unit: Unit) -> Result<(), String> {
    let bytes = write_step_bytes_with_unit(mesh, unit)?;
    let f = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut w = BufWriter::new(f);
    w.write_all(&bytes).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())
}

/// Export by extension string (`glb`, `obj`, `stl`, `3mf`, `step`, `stp`) into memory bytes,
/// treating model coordinates as metres.
pub fn export_mesh_bytes(mesh: &PolyMesh, ext: &str) -> Result<Vec<u8>, String> {
    export_mesh_bytes_with_unit(mesh, ext, Unit::Meter)
}

/// Export by extension string into memory bytes for a model authored in `unit`.
///
/// - `3mf` / `step` / `stp`: coordinates are kept in model units and the unit is declared in the file.
/// - `glb`: glTF is defined in metres, so positions are scaled from `unit` to metres.
/// - `obj` / `stl`: no unit field exists; coordinates are written in model units (slicers read STL as mm).
pub fn export_mesh_bytes_with_unit(mesh: &PolyMesh, ext: &str, unit: Unit) -> Result<Vec<u8>, String> {
    match ext.trim_start_matches('.').to_lowercase().as_str() {
        "glb" => write_glb_bytes_with_unit(mesh, true, unit),
        "gltf" => Err(crate::gltf_files::NEEDS_FILES.into()),
        "obj" => write_obj_bytes(mesh),
        "stl" => write_stl_binary_bytes(mesh),
        "3mf" => write_3mf_bytes_with_unit(mesh, unit),
        "step" | "stp" => write_step_bytes_with_unit(mesh, unit),
        e if crate::usd::is_usd(e) => crate::usd::to_bytes(e, "model", |f| crate::usd::write_mesh(mesh, "model", unit, f)),
        other => Err(format!(
            "unsupported export extension '.{other}' (supported: .glb, .usdz, .usda, .obj, .stl, .3mf, .step)"
        )),
    }
}

/// Convert glTF 2.0 binary (`.glb`) bytes into a native Blender `.blend` file via Blender CLI.
///
/// Locates Blender via `BLENDER_BIN`, then `blender` on `PATH`, and on macOS falls back to
/// `/Applications/Blender.app/Contents/MacOS/Blender`.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_blend_from_glb_bytes(glb_bytes: &[u8], out: &Path) -> Result<(), String> {
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let abs_out = if out.is_absolute() {
        out.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| format!("resolve current dir: {e}"))?
            .join(out)
    };
    if let Some(parent) = abs_out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create output dir {}: {e}", parent.display()))?;
        }
    }

    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_glb = std::env::temp_dir().join(format!(
        "marmor_blend_bridge_{}_{}.glb",
        std::process::id(),
        seq
    ));
    std::fs::write(&tmp_glb, glb_bytes)
        .map_err(|e| format!("write temp glb {}: {e}", tmp_glb.display()))?;

    let py = format!(
        "import bpy; bpy.ops.wm.read_factory_settings(use_empty=True); \
         bpy.ops.import_scene.gltf(filepath={:?}); \
         bpy.ops.wm.save_as_mainfile(filepath={:?})",
        tmp_glb.to_string_lossy(),
        abs_out.to_string_lossy()
    );

    let candidates: Vec<String> = match std::env::var("BLENDER_BIN") {
        Ok(v) if !v.trim().is_empty() => vec![v],
        _ => {
            #[cfg(target_os = "macos")]
            {
                vec![
                    "blender".to_string(),
                    "/Applications/Blender.app/Contents/MacOS/Blender".to_string(),
                ]
            }
            #[cfg(not(target_os = "macos"))]
            {
                vec!["blender".to_string()]
            }
        }
    };

    let timeout_secs: u64 = std::env::var("BLENDER_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60)
        .clamp(5, 600);
    let timeout = std::time::Duration::from_secs(timeout_secs);

    let mut last_not_found = false;
    let mut result = None;
    for bin in &candidates {
        match Command::new(bin)
            .args(["--background", "--factory-startup", "--python-expr", &py])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
        {
            Ok(mut child) => {
                let start = std::time::Instant::now();
                loop {
                    match child.try_wait() {
                        Ok(Some(_)) => {
                            let output = child.wait_with_output().map_err(|e| {
                                let _ = std::fs::remove_file(&tmp_glb);
                                format!("failed to read Blender bridge output ({bin}): {e}")
                            })?;
                            result = Some((bin.as_str(), output));
                            break;
                        }
                        Ok(None) => {
                            if start.elapsed() >= timeout {
                                let _ = child.kill();
                                let _ = child.wait();
                                let _ = std::fs::remove_file(&tmp_glb);
                                return Err(format!(
                                    "Blender .blend export timed out after {timeout_secs}s ({bin})"
                                ));
                            }
                            std::thread::sleep(std::time::Duration::from_millis(25));
                        }
                        Err(e) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            let _ = std::fs::remove_file(&tmp_glb);
                            return Err(format!("failed waiting on Blender bridge ({bin}): {e}"));
                        }
                    }
                }
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                last_not_found = true;
                continue;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp_glb);
                return Err(format!("failed to invoke Blender bridge ({bin}): {e}"));
            }
        }
    }
    let _ = std::fs::remove_file(&tmp_glb);

    let Some((bin, output)) = result else {
        let tried = candidates.join(", ");
        let hint = if last_not_found {
            "install Blender or set BLENDER_BIN=/path/to/blender"
        } else {
            "set BLENDER_BIN=/path/to/blender"
        };
        return Err(format!(
            "Blender executable not found for .blend export (tried: {tried}; {hint})"
        ));
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() };
        return Err(format!("Blender .blend export failed ({bin}): {detail}"));
    }
    Ok(())
}

/// Export a PolyMesh to a Blender `.blend` file via the optional Blender CLI bridge.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_blend_with_unit(mesh: &PolyMesh, path: &Path, unit: Unit) -> Result<(), String> {
    let glb_bytes = write_glb_bytes_with_unit(mesh, true, unit)?;
    write_blend_from_glb_bytes(&glb_bytes, path)
}

/// Export by extension (.glb, .obj, .stl, .3mf, .step, .stp, and .blend on native),
/// treating model coordinates as metres.
pub fn export_mesh(mesh: &PolyMesh, path: &Path) -> Result<(), String> {
    export_mesh_with_unit(mesh, path, Unit::Meter)
}

/// Export by extension (.glb, .obj, .stl, .3mf, .step, .stp, and .gltf and .blend on native)
/// for a model authored in `unit` (see [`export_mesh_bytes_with_unit`] for per-format behaviour).
pub fn export_mesh_with_unit(mesh: &PolyMesh, path: &Path, unit: Unit) -> Result<(), String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "glb" => write_glb_with_unit(mesh, path, true, unit),
        #[cfg(not(target_arch = "wasm32"))]
        "gltf" => crate::gltf_files::save(path, &Default::default(), |a| mesh_gltf(mesh, true, unit, Some(a))).map(|_| ()),
        #[cfg(target_arch = "wasm32")]
        "gltf" => Err(crate::gltf_files::NEEDS_FILES.into()),
        "obj" => write_obj(mesh, path),
        "stl" => write_stl_binary(mesh, path),
        "3mf" => write_3mf_with_unit(mesh, path, unit),
        "step" | "stp" => write_step_with_unit(mesh, path, unit),
        #[cfg(not(target_arch = "wasm32"))]
        "blend" => write_blend_with_unit(mesh, path, unit),
        #[cfg(not(target_arch = "wasm32"))]
        e if crate::usd::is_usd(e) => crate::usd::save(path, |f| crate::usd::write_mesh(mesh, &crate::usd::stem(path), unit, f)).map(|_| ()),
        _ => {
            #[cfg(not(target_arch = "wasm32"))]
            let supported = ".glb, .gltf, .usdz, .usda, .obj, .stl, .3mf, .step, .blend";
            #[cfg(target_arch = "wasm32")]
            let supported = ".glb, .obj, .stl, .3mf, .step";
            Err(format!("unsupported export extension '.{ext}' (supported: {supported})"))
        }
    }
}
