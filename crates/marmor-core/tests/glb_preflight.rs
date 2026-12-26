use marmor_core::export::write_glb_bytes;
use marmor_core::import::{inspect_glb, read_glb_bytes_opts, read_static_glb_bytes_opts};
use marmor_core::primitives::make_box;
use serde_json::{json, Value};

fn edit_json(update: impl FnOnce(&mut Value)) -> Vec<u8> {
    let source = write_glb_bytes(&make_box(1.0, 2.0, 3.0, 1), true).expect("box GLB");
    let len = u32::from_le_bytes(source[12..16].try_into().expect("JSON length")) as usize;
    let mut doc: Value = serde_json::from_slice(&source[20..20 + len]).expect("JSON");
    update(&mut doc);
    let mut json = serde_json::to_vec(&doc).expect("serialize");
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let mut out = source[..20].to_vec();
    out[12..16].copy_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend(json);
    out.extend_from_slice(&source[20 + len..]);
    let size = out.len() as u32;
    out[8..12].copy_from_slice(&size.to_le_bytes());
    out
}

#[test]
fn static_import_keeps_axis_and_weld_options() {
    let glb = edit_json(|doc| {
        doc["nodes"][0]["extras"] = json!({"weights":[0.3]});
        doc["meshes"][0]["primitives"][0]["attributes"]["_WEIGHTS_MASK"] = json!(0);
    });
    let report = inspect_glb(&glb).expect("preflight");
    assert!(report.normals);
    assert!(report.require_static().is_ok());
    for yup in [None, Some(false)] {
        for weld in [None, Some(1e-5)] {
            let a = read_glb_bytes_opts(&glb, yup, weld).expect("ordinary import");
            let b = read_static_glb_bytes_opts(&glb, yup, weld).expect("static import");
            assert_eq!(a.verts, b.verts);
            assert_eq!(a.faces.len(), b.faces.len());
            for (src, dst) in a.faces.iter().zip(&b.faces) {
                assert_eq!(src.verts, dst.verts);
                assert_eq!(src.uvs, dst.uvs);
            }
        }
    }
}

#[test]
fn report_covers_inactive_meshes_and_secondary_sets() {
    let glb = edit_json(|doc| {
        doc["meshes"].as_array_mut().expect("mesh array").push(json!({
            "primitives":[{},{"attributes":{"WEIGHTS_2":0, "TEXCOORD_0":1, "TEXCOORD_1":2, "TANGENT":3}}]
        }));
    });
    let report = inspect_glb(&glb).expect("report");
    assert!(report.skinning && report.multiple_uv_sets && report.tangents);
    assert!(!report.morph_targets && !report.animations);
    assert!(read_static_glb_bytes_opts(&glb, None, None).is_err());
    assert!(read_glb_bytes_opts(&glb, None, None).is_ok());
}

#[test]
fn each_declaration_blocks_static_import() {
    for (field, kind) in [
        ("/nodes/0/skin", "skinning"),
        ("/nodes/0/weights", "morph targets"),
        ("/meshes/0/weights", "morph targets"),
        ("/meshes/0/primitives/0/targets", "morph targets"),
        ("/meshes/0/primitives/0/attributes/JOINTS_1", "skinning"),
        ("/animations", "animations"),
        ("/skins", "skinning"),
    ] {
        let glb = edit_json(|doc| {
            let (path, name) = field.rsplit_once('/').expect("JSON pointer");
            doc.pointer_mut(path).expect("parent")[name] =
                if name == "skin" { json!(0) } else { json!([]) };
        });
        let err = read_static_glb_bytes_opts(&glb, None, None).expect_err("animated input");
        assert!(err.contains(kind), "{field}: {err}");
    }
}

#[test]
fn combined_diagnostics_precede_geometry_decoding() {
    let glb = edit_json(|doc| {
        doc["skins"] = json!([{"joints":[0]}]);
        doc["animations"] = json!([{}]);
        let prim = &mut doc["meshes"][0]["primitives"][0];
        prim["targets"] = json!([{"POSITION":0}]);
        prim["attributes"]["POSITION"] = json!(9999);
    });
    let message = read_static_glb_bytes_opts(&glb, None, None).expect_err("deformations");
    assert!(message.ends_with("skinning, morph targets, animations"));
    assert!(read_glb_bytes_opts(&glb, None, None)
        .expect_err("bad geometry")
        .contains("POSITION"));
    assert!(inspect_glb(&glb[..glb.len() - 1]).is_err());
    assert!(inspect_glb(b"short").is_err());
}

#[test]
fn ambiguous_chunk_boundaries_fail_preflight() {
    let source = edit_json(|doc| doc["skins"] = json!([]));
    let end = 20 + u32::from_le_bytes(source[12..16].try_into().expect("chunk")) as usize;
    for (extra, message) in [
        (&source[12..end], "duplicate"),
        (&source[end..], "duplicate"),
        (&[0u8; 3][..], "incomplete"),
    ] {
        let mut glb = source.clone();
        glb.extend_from_slice(extra);
        assert!(inspect_glb(&glb).expect_err("size").contains("length"));
        let size = glb.len() as u32;
        glb[8..12].copy_from_slice(&size.to_le_bytes());
        assert!(inspect_glb(&glb).expect_err("chunks").contains(message));
    }
}
