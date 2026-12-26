use marmor_core::export::write_glb_bytes;
use marmor_core::import::{
    inspect_glb, read_glb_bytes_opts, read_glb_bytes_with_losses, read_static_glb_bytes_opts,
    GlbLossReason, GlbPrimitiveLoss,
};
use marmor_core::marks::{second_uvs, set_second_uvs};
use marmor_core::mesh::Material;
use marmor_core::primitives::make_box;
use marmor_core::texture::{MaterialMaps, Texture};
use serde_json::{json, Value};
use std::sync::Arc;

fn edit_json(update: impl FnOnce(&mut Value)) -> Vec<u8> {
    let source = write_glb_bytes(&make_box(1.0, 2.0, 3.0, 1), true).expect("box GLB");
    edit_source(&source, update)
}

fn edit_source(source: &[u8], update: impl FnOnce(&mut Value)) -> Vec<u8> {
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

#[test]
fn losses_follow_emitted_primitives_once_across_instances() {
    let glb = edit_json(|doc| {
        let mut prim = doc["meshes"][0]["primitives"][0].clone();
        prim["attributes"]["TANGENT"] = json!(1);
        prim["attributes"]["JOINTS_1"] = json!(2);
        prim["attributes"]["WEIGHTS_1"] = json!(3);
        prim["targets"] = json!([{"POSITION":0}, {"NORMAL":1}]);
        let mut lines = prim.clone();
        lines["mode"] = json!(1);
        doc["meshes"]
            .as_array_mut()
            .expect("meshes")
            .push(json!({"primitives":[lines, prim]}));
        doc["nodes"] = json!([{"mesh":0}, {"mesh":1}, {"mesh":1}]);
        doc["scenes"] = json!([{"nodes":[0]}, {"nodes":[1,2]}]);
        doc["scene"] = json!(1);
    });
    let (mesh, losses) = read_glb_bytes_with_losses(&glb, Some(false), None).expect("mesh");
    let ordinary = read_glb_bytes_opts(&glb, Some(false), None).expect("ordinary import");
    assert_eq!(mesh.verts, ordinary.verts);
    assert_eq!(mesh.faces.len(), ordinary.faces.len());
    let expected = [
        GlbLossReason::AuthoredNormals,
        GlbLossReason::AuthoredTangents,
        GlbLossReason::SkinJoints { set: 1 },
        GlbLossReason::SkinWeights { set: 1 },
        GlbLossReason::MorphTargets { count: 2 },
    ];
    assert_eq!(losses.len(), expected.len());
    for reason in expected {
        assert!(losses.contains(&GlbPrimitiveLoss {
            mesh: 1,
            primitive: 1,
            reason
        }));
    }
}

#[test]
fn declarations_outside_kept_triangles_only_affect_preflight() {
    let glb = edit_json(|doc| {
        let prim = &mut doc["meshes"][0]["primitives"][0];
        prim["attributes"]
            .as_object_mut()
            .expect("attributes")
            .remove("NORMAL");
        let mut empty = prim.clone();
        empty["attributes"]["WEIGHTS_0"] = json!(0);
        let index = empty["indices"].as_u64().expect("indices") as usize;
        let mut acc = doc["accessors"][index].clone();
        acc["count"] = json!(2);
        let accessors = doc["accessors"].as_array_mut().expect("accessors");
        empty["indices"] = json!(accessors.len());
        accessors.push(acc);
        doc["meshes"][0]["primitives"]
            .as_array_mut()
            .expect("primitives")
            .push(empty);
        doc["meshes"]
            .as_array_mut()
            .expect("meshes")
            .push(json!({"primitives":[{"targets":[{"POSITION":0}]}]}));
        doc["animations"] = json!([{}]);
    });
    let report = inspect_glb(&glb).expect("preflight");
    assert!(report.skinning && report.morph_targets && report.animations);
    assert!(read_static_glb_bytes_opts(&glb, None, None).is_err());
    let (_, losses) = read_glb_bytes_with_losses(&glb, None, None).expect("mesh");
    assert!(losses.is_empty(), "{losses:?}");
}

fn textured_box() -> Vec<u8> {
    let mut mesh = make_box(1.0, 2.0, 3.0, 1);
    for face in &mut mesh.faces {
        face.uvs = vec![[0.25, 0.5]; face.verts.len()];
    }
    let second = mesh
        .faces
        .iter()
        .map(|f| vec![[0.75, 0.5]; f.verts.len()])
        .collect();
    set_second_uvs(&mut mesh, "occlusion", second);
    let map = Arc::new(Texture::from_grey("sample", 1, 1, &[128]));
    mesh.materials = vec![Material {
        maps: Some(Arc::new(MaterialMaps {
            base_color: Some(Arc::clone(&map)),
            occlusion: Some(map),
            occlusion_uv2: true,
            ..Default::default()
        })),
        ..Default::default()
    }];
    write_glb_bytes(&mesh, true).expect("textured box")
}

#[test]
fn uv_losses_follow_the_material_and_separate_occlusion_map() {
    let glb = textured_box();
    assert!(inspect_glb(&glb).expect("preflight").multiple_uv_sets);
    let (mesh, losses) = read_glb_bytes_with_losses(&glb, None, None).expect("mesh");
    assert_eq!(mesh.faces[0].uvs[0], [0.25, 0.5]);
    assert_eq!(second_uvs(&mesh).expect("AO")[0][0], [0.75, 0.5]);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].reason, GlbLossReason::AuthoredNormals);

    let shared = edit_source(&glb, |doc| {
        doc["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]["texCoord"] = json!(1);
    });
    let (mesh, losses) = read_glb_bytes_with_losses(&shared, None, None).expect("mesh");
    assert_eq!(mesh.faces[0].uvs[0], [0.75, 0.5]);
    assert!(second_uvs(&mesh).is_none());
    assert_eq!(losses.len(), 2);
    assert!(losses
        .iter()
        .any(|l| l.reason == GlbLossReason::UvNotSelected { set: 0 }));
}

#[test]
fn selected_uv_losses_include_unreadable_data_and_ignored_sparse_overrides() {
    let glb = edit_source(&textured_box(), |doc| {
        let attrs = &mut doc["meshes"][0]["primitives"][0]["attributes"];
        attrs["TEXCOORD_1"] = json!(9999);
        let uv = attrs["TEXCOORD_0"].as_u64().expect("primary") as usize;
        doc["accessors"][uv]["sparse"] = json!({"count":1});
    });
    let (mesh, losses) = read_glb_bytes_with_losses(&glb, None, None).expect("mesh");
    assert_eq!(mesh.faces[0].uvs[0], [0.25, 0.5]);
    assert!(second_uvs(&mesh).is_none());
    assert_eq!(losses.len(), 3);
    assert!(losses
        .iter()
        .any(|l| l.reason == GlbLossReason::UvSparseOverrides { set: 0 }));
    assert!(losses
        .iter()
        .any(|l| l.reason == GlbLossReason::UvDecodeFailed { set: 1 }));
}
