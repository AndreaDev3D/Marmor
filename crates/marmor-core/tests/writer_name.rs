//! Exported files name the program and the version that wrote them.

use marmor_core::export::{export_mesh_bytes, WRITER};
use marmor_core::math::Vec3;
use marmor_core::mesh::Material;
use marmor_core::primitives::make_box;
use marmor_core::Scene;

#[test]
fn every_file_names_the_version_that_wrote_it() {
    assert_eq!(WRITER, format!("Marmor {}", env!("CARGO_PKG_VERSION")));
    let mut s = Scene::new();
    let one = make_box(1.0, 1.0, 1.0, 1);
    for (name, x) in [("a", 0.0), ("b", 3.0)] {
        let mut m = one.clone();
        m.translate(Vec3::new(x, 0.0, 0.0));
        m.materials = vec![Material { name: name.into(), color: [0.8, 0.1, 0.1, 1.0], ..Material::default() }];
        s.set_part(name, m).expect("a part");
    }
    let names_us = |what: &str, bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes);
        assert!(text.contains(WRITER) && !text.contains("marmor-core 0."), "{what}: {}", text.chars().take(300).collect::<String>());
    };
    for ext in ["glb", "obj", "stl", "step"] {
        names_us(&format!("a part as .{ext}"), &export_mesh_bytes(&one, ext).expect("a file"));
        names_us(&format!("a scene as .{ext}"), &s.export_scene_bytes(ext).expect("a file"));
    }
    let dir = std::env::temp_dir().join(format!("marmor_writer_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    s.export_scene_path(&dir.join("two.obj")).expect("a file");
    names_us(".obj", &std::fs::read(dir.join("two.obj")).expect("the .obj"));
    names_us(".mtl", &std::fs::read(dir.join("two.mtl")).expect("the .mtl"));
    std::fs::remove_dir_all(&dir).ok();
}
