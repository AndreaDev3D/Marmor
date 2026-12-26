//! GLB colour import, independent of the exporter's choice of component type.
use marmor_core::attributes::{self as at, AttrType, Domain, Role};
use marmor_core::export::write_glb_bytes;
use marmor_core::import::{read_glb_bytes, read_glb_bytes_opts};
use marmor_core::primitives::make_box;
use marmor_core::shape_keys::{active_color, corner_colors};
use serde_json::{json, Value};

fn glb(doc: &Value, bin: &[u8]) -> Vec<u8> {
    let mut json = serde_json::to_vec(doc).expect("fixture JSON");
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((28 + json.len() + bin.len()) as u32).to_le_bytes());
    out.extend((json.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(json);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}

// Interleaved float positions and byte RGB. The fourth byte is padding, not alpha.
fn triangle() -> (Value, Vec<u8>) {
    let mut bin = Vec::new();
    for (p, rgb) in [
        ([0.0_f32, 0.0, 0.0], [255, 0, 0]),
        ([1.0, 0.0, 0.0], [0, 128, 0]),
        ([0.0, 1.0, 0.0], [0, 0, 255]),
    ] {
        bin.extend(p.into_iter().flat_map(f32::to_le_bytes));
        bin.extend(rgb);
        bin.push(17);
    }
    let doc = json!({
        "asset": {"version":"2.0"},
        "buffers": [{"byteLength":48}],
        "bufferViews": [{"buffer":0, "byteLength":48, "byteStride":16}],
        "accessors": [
            {"bufferView":0, "componentType":5126, "type":"VEC3", "count":3, "min":[0,0,0], "max":[1,1,0]},
            {"bufferView":0, "componentType":5121, "type":"VEC3", "count":3, "normalized":true, "byteOffset":12}
        ],
        "meshes": [{"primitives":[{"attributes":{"POSITION":0, "COLOR_0":1}}]}],
        "nodes": [{"mesh":0, "scale":[-1,1,1]}],
        "scenes": [{"nodes":[0]}]
    });
    (doc, bin)
}

fn close(a: [f32; 4], b: [f32; 4]) {
    for (x, y) in a.into_iter().zip(b) {
        assert!((x - y).abs() < 1e-6, "{a:?} != {b:?}");
    }
}

#[test]
fn mirrored_rgb_respects_welded_seams_and_uncoloured_primitives() {
    let (mut doc, bin) = triangle();
    let plain = json!({"attributes":{"POSITION":0}});
    let prims = &mut doc["meshes"][0]["primitives"];
    *prims = json!([plain, prims[0], plain]);
    let mesh = read_glb_bytes(&glb(&doc, &bin)).expect("mixed primitives");
    assert_eq!(mesh.verts.len(), 3);
    assert_eq!(active_color(&mesh).expect("colour").domain, Domain::Corner);
    let c = corner_colors(&mesh).expect("corner colours");
    assert_eq!(c.len(), 9);
    assert_eq!(c[..3], [[1.0; 4]; 3]);
    close(c[3], [1.0, 0.0, 0.0, 1.0]);
    close(c[4], [0.0, 0.0, 1.0, 1.0]);
    close(c[5], [0.0, 0.736647, 0.0, 1.0]);
    assert_eq!(c[6..], [[1.0; 4]; 3]);
    let split = read_glb_bytes_opts(&glb(&doc, &bin), None, None).expect("no weld");
    assert_eq!(split.verts.len(), 9);
    assert_eq!(corner_colors(&split).as_ref(), Some(&c));
    let written = write_glb_bytes(&mesh, true).expect("re-export");
    let again = read_glb_bytes(&written).expect("reload");
    let c2 = corner_colors(&again).expect("reloaded colours");
    assert_eq!(c2.len(), c.len());
    for (a, b) in c.into_iter().zip(c2) {
        close(a, b);
    }
    doc["meshes"][0]["primitives"] = json!([plain]);
    let unpainted = read_glb_bytes(&glb(&doc, &bin)).expect("plain");
    assert!(active_color(&unpainted).is_none());
}

#[test]
fn normalized_shorts_keep_alpha_precision_and_follow_indices() {
    let (mut doc, mut bin) = triangle();
    let alpha = [1u16, 30001, 65534];
    for a in alpha {
        bin.extend([0, 32768, 65535, a].into_iter().flat_map(u16::to_le_bytes));
    }
    // The first face collapses, the second is reflected by the node.
    bin.extend([0, 0, 1, 2, 0, 1, 0, 0]);
    doc["buffers"][0]["byteLength"] = json!(78);
    doc["bufferViews"].as_array_mut().expect("views").extend([
        json!({"buffer":0, "byteOffset":48, "byteLength":24}),
        json!({"buffer":0, "byteOffset":72, "byteLength":6}),
    ]);
    doc["accessors"][1] = json!({"bufferView":1,"componentType":5123,"type":"VEC4","count":3,"normalized":true});
    doc["accessors"].as_array_mut().expect("accessors").push(json!({"bufferView":2,"componentType":5121,"type":"SCALAR","count":6}));
    doc["meshes"][0]["primitives"][0]["indices"] = json!(2);
    let mesh = read_glb_bytes(&glb(&doc, &bin)).expect("RGBA16");
    let colors = corner_colors(&mesh).expect("colours");
    assert_eq!(colors.len(), 3);
    for (c, i) in colors.into_iter().zip([2, 1, 0]) {
        close(c, [0.0, 0.735362, 1.0, alpha[i] as f32 / 65535.0]);
    }
}

#[test]
fn floating_point_rgba_survives_closed_winding_repair() {
    let mut source = make_box(2.0, 2.0, 2.0, 0);
    source.flip_winding();
    let li = at::ensure_layer(&mut source, "paint", Domain::Point, AttrType::Color, Role::Generic).expect("paint");
    let color = |x: f64| if x < 0.0 { [0.02, 0.4, 0.9, 0.123456] } else { [0.7, 0.1, 0.5, 0.0] };
    for (p, rgba) in source.verts.iter().zip(source.attrs.layers[li].data.chunks_exact_mut(4)) {
        rgba.copy_from_slice(&color(p.x));
    }
    let bytes = write_glb_bytes(&source, true).expect("painted box");
    let mesh = read_glb_bytes(&bytes).expect("inward box");
    assert!(mesh.signed_volume() > 0.0);
    let colors = corner_colors(&mesh).expect("colours");
    assert_eq!(colors.len(), 36);
    for (&vi, c) in mesh.faces.iter().flat_map(|f| &f.verts).zip(colors) {
        close(c, color(mesh.verts[vi].x));
    }
}

#[test]
fn sparse_colours_override_interleaved_or_implicit_values() {
    let (mut doc, mut bin) = triangle();
    doc["buffers"][0]["byteLength"] = json!(64);
    doc["bufferViews"].as_array_mut().expect("views").extend([
        json!({"buffer":0, "byteOffset":48, "byteLength":8}),
        json!({"buffer":0, "byteOffset":56, "byteLength":8}),
    ]);
    bin.extend([0; 8]);
    bin.extend([255, 255, 0, 0, 255, 255, 0, 51]);
    for (component, size) in [(5121, 1), (5123, 2), (5125, 4)] {
        // Replace colours 0 and 2, using an aligned offset for the shorter indices.
        bin[48..56].fill(0);
        bin[56 - size] = 2;
        doc["accessors"][1]["sparse"] = json!({
            "count":2,
            "indices":{"bufferView":1,"byteOffset":8 - 2*size,"componentType":component},
            "values":{"bufferView":2}
        });
        let mesh = read_glb_bytes(&glb(&doc, &bin)).expect("sparse overrides");
        let c = corner_colors(&mesh).expect("RGB");
        close(c[0], [1.0, 1.0, 0.0, 1.0]);
        close(c[1], [0.0, 1.0, 1.0, 1.0]);
        close(c[2], [0.0, 0.736647, 0.0, 1.0]);
    }

    let acc = doc["accessors"][1].as_object_mut().expect("accessor");
    acc.remove("bufferView");
    acc.remove("byteOffset");
    for (kind, alpha) in [("VEC3", 1.0), ("VEC4", 0.0)] {
        doc["accessors"][1]["type"] = json!(kind);
        let mesh = read_glb_bytes(&glb(&doc, &bin)).expect("sparse only");
        let c = corner_colors(&mesh).expect("sparse colours");
        close(c[2], [0.0, 0.0, 0.0, alpha]);
        if kind == "VEC4" {
            close(c[1], [1.0, 1.0, 0.0, 0.2]);
        }
    }

    for (a, b) in [(0, 0), (2, 1), (0, 3)] {
        bin[48] = a;
        bin[52] = b;
        let err = read_glb_bytes(&glb(&doc, &bin)).expect_err("invalid sparse indices");
        assert!(err.contains("sparse indices"), "{err}");
    }
}

#[test]
fn absent_buffer_view_starts_at_zero_even_without_sparse_overrides() {
    let (mut doc, bin) = triangle();
    for (kind, alpha) in [("VEC3", 1.0), ("VEC4", 0.0)] {
        doc["accessors"][1] = json!({"componentType":5126,"type":kind,"count":3});
        let mesh = read_glb_bytes(&glb(&doc, &bin)).expect("implicit zero colours");
        let colors = corner_colors(&mesh).expect("corner colours");
        assert_eq!(colors, [[0.0, 0.0, 0.0, alpha]; 3]);
    }
    doc["accessors"][1]["byteOffset"] = json!(0);
    let err = read_glb_bytes(&glb(&doc, &bin)).expect_err("offset without a buffer view");
    assert!(err.contains("COLOR_0"), "{err}");
}

#[test]
fn dense_integer_rgb_needs_padding_between_vertices() {
    let (mut doc, mut bin) = triangle();
    bin.extend([0; 24]);
    doc["buffers"][0]["byteLength"] = json!(72);
    doc["bufferViews"].as_array_mut().expect("views").push(
        json!({"buffer":0, "byteOffset":48, "byteLength":24}),
    );
    for (component, stride) in [(5121, 4), (5123, 8)] {
        doc["accessors"][1] = json!({"bufferView":1,"componentType":component,"type":"VEC3","count":3,"normalized":true});
        let err = read_glb_bytes(&glb(&doc, &bin)).expect_err("unaligned dense RGB");
        assert!(err.contains("stride"), "{err}");
        doc["bufferViews"][1]["byteStride"] = json!(stride);
        read_glb_bytes(&glb(&doc, &bin)).expect("padded dense RGB");
        doc["bufferViews"][1].as_object_mut().expect("view").remove("byteStride");
    }
}

#[test]
fn rejects_malformed_and_unsupported_color_accessors() {
    let (base, bin) = triangle();
    for (field, invalid) in [
        ("/accessors/1/type", json!("VEC2")),
        ("/accessors/1/componentType", json!(5122)),
        ("/accessors/1/normalized", json!(false)),
        ("/accessors/1/count", json!(2)),
        ("/accessors/1/byteOffset", json!(10)),
        ("/accessors/1/byteOffset", json!(u64::MAX)),
        ("/accessors/1/bufferView", json!(99)),
        ("/bufferViews/0/byteLength", json!(46)),
        ("/bufferViews/0/buffer", json!(1)),
        ("/buffers/0/byteLength", json!(47)),
        ("/meshes/0/primitives/0/attributes/COLOR_0", json!(-1)),
    ] {
        let mut doc = base.clone();
        *doc.pointer_mut(field).expect("fixture field") = invalid;
        let err = read_glb_bytes(&glb(&doc, &bin)).expect_err(field);
        assert!(err.contains("COLOR_0"), "{field}: {err}");
    }
    let mut doc = base;
    doc["accessors"][1]["sparse"] = json!({});
    assert!(read_glb_bytes(&glb(&doc, &bin)).expect_err("sparse").contains("COLOR_0"));
    doc["accessors"][1] = json!({"bufferView":1,"componentType":5126,"type":"VEC3","count":3});
    doc["bufferViews"].as_array_mut().expect("views").push(json!({"buffer":0,"byteLength":48}));
    for stride in [0, 4, 13, 256] {
        doc["bufferViews"][1]["byteStride"] = json!(stride);
        assert!(read_glb_bytes(&glb(&doc, &bin)).expect_err("invalid stride").contains("COLOR_0"));
    }
    doc["bufferViews"][1]["byteStride"] = json!(16);
    for bad in [f32::NAN, f32::INFINITY, -0.5, 1.01] {
        let mut bad_bin = bin.clone();
        bad_bin[12..16].copy_from_slice(&bad.to_le_bytes());
        doc["accessors"][1]["byteOffset"] = json!(4);
        assert!(read_glb_bytes(&glb(&doc, &bad_bin)).expect_err("invalid channel").contains("COLOR_0"));
    }
}
