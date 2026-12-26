//! Warn when a static GLB import drops rig data.

use marmor_core::export::write_glb_bytes;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn fixture(ops: &str) -> Vec<u8> {
    let mut scene = Scene::new();
    let script = format!("p = box(1,2,3) {ops}");
    eval_script(&mut scene, Dialect::Pipe, &script).expect("fixture");
    write_glb_bytes(scene.get_part("p").expect("part"), true).expect("export")
}

#[test]
fn load_warns_once_for_skin_and_morph_and_keeps_static_geometry() {
    let glb = fixture(
        r#"| shape_key("up", offset="(0,0,0.1)") | armature(bones=[("root",(0,0,0),(0,0,1))])"#,
    );
    let mut scene = Scene::new();
    scene.allow_fs_import = false;
    scene.strict_manifold = true;
    scene.insert_asset("rig", glb);
    let obs = eval_script(&mut scene, Dialect::Pipe, r#"a = load("rig")"#).expect("load");
    assert!(obs.ok, "{}", obs.text);
    assert_eq!(obs.warnings.len(), 1);
    let warning = &obs.warnings[0];
    assert!(warning.contains("skinning") && warning.contains("morph targets"));
    assert!(!warning.contains("animations"));
    assert!(obs.text.contains(warning));
    let mesh = scene.get_part("a").expect("imported mesh");
    assert_eq!(mesh.verts.len(), 8);
    assert!(mesh.attrs.bones.is_empty());
    assert!(marmor_core::shape_keys::shape_keys(mesh).is_empty());

    scene.insert_asset("static.glb", fixture(""));
    let obs =
        eval_script(&mut scene, Dialect::Pipe, r#"b = import("static.glb")"#).expect("import");
    assert!(obs.warnings.is_empty(), "{}", obs.text);
}

#[test]
fn animation_metadata_is_reported_even_without_a_skin() {
    // An empty clip is enough to trigger the warning.
    let mut bytes = fixture("");
    let field = br#""animations":[{}],  "#;
    assert_eq!(field.len() % 4, 0);
    assert_eq!(bytes[20], b'{');
    bytes.splice(21..21, field.iter().copied());
    for offset in [8, 12] {
        let length =
            u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("chunk length"));
        bytes[offset..offset + 4].copy_from_slice(&(length + field.len() as u32).to_le_bytes());
    }
    let mut scene = Scene::new();
    scene.insert_asset("clip.GLB", bytes);
    let obs = eval_script(&mut scene, Dialect::Pipe, r#"a = load("clip.GLB")"#).expect("load");
    assert_eq!(obs.warnings.len(), 1);
    assert!(obs.warnings[0].contains("omits animations"));
}

#[test]
fn malformed_glb_fails_without_a_partial_import() {
    let mut scene = Scene::new();
    let mut bytes = fixture(r#"| armature(bones=[("root",(0,0,0),(0,0,1))])"#);
    bytes.pop();
    scene.insert_asset("broken.glb", bytes);
    let err = eval_script(&mut scene, Dialect::Pipe, r#"a = load("broken.glb")"#)
        .expect_err("truncated binary chunk");
    assert!(err.contains("GLB chunk length"), "{err}");
    assert!(scene.get_part("a").is_err());
    assert!(scene.take_warnings().is_empty());
}
