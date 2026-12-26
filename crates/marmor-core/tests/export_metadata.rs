use marmor_core::export::{
    write_glb_bytes_with_unit, write_obj_bytes, write_obj_with_mtl_bytes,
    write_scene_glb_bytes_with_unit, write_step_bytes, write_stl_binary_bytes,
};
use marmor_core::primitives::make_box;
use marmor_core::Unit;
use std::sync::Arc;

const GENERATOR: &str = concat!("marmor-core ", env!("CARGO_PKG_VERSION"));

#[test]
fn glb_records_source_unit_but_still_writes_metres() {
    let mesh = Arc::new(make_box(10.0, 20.0, 30.0, 1));
    for (unit, symbol, width) in [
        (Unit::Meter, "m", 10.0),
        (Unit::Centimeter, "cm", 0.1),
        (Unit::Inch, "in", 0.254),
    ] {
        for yup in [false, true] {
            let single = write_glb_bytes_with_unit(&mesh, yup, unit).expect("mesh GLB");
            let scene = write_scene_glb_bytes_with_unit(&[("box", &mesh, [0.0; 3])], yup, unit)
                .expect("scene GLB");
            for glb in [single, scene] {
                let len = u32::from_le_bytes(glb[12..16].try_into().expect("chunk length"));
                let doc: serde_json::Value =
                    serde_json::from_slice(&glb[20..20 + len as usize]).expect("GLB JSON");
                let asset = &doc["asset"];
                assert_eq!(asset["generator"], GENERATOR);
                assert_eq!(asset["extras"]["marmor_source_unit"], symbol);
                assert_eq!(asset["extras"]["marmor_yup"], yup);
                let idx = doc["meshes"][0]["primitives"][0]["attributes"]["POSITION"]
                    .as_u64()
                    .expect("position accessor");
                let pos = &doc["accessors"][idx as usize];
                let size =
                    pos["max"][0].as_f64().expect("max") - pos["min"][0].as_f64().expect("min");
                assert!((size - width).abs() < 1e-6);
            }
        }
    }
}

#[test]
fn other_export_headers_use_the_same_version() {
    let mut mesh = make_box(1.0, 2.0, 3.0, 1);
    mesh.materials.push(Default::default());
    let obj = write_obj_bytes(&mesh).expect("OBJ");
    let (with_mtl, mtl) = write_obj_with_mtl_bytes(&mesh, "box.mtl").expect("OBJ with MTL");
    let step = write_step_bytes(&mesh).expect("STEP");
    for text in [obj, with_mtl, mtl.expect("MTL"), step] {
        assert!(String::from_utf8_lossy(&text).contains(GENERATOR));
    }
    let stl = write_stl_binary_bytes(&mesh).expect("binary STL");
    assert!(stl[..80].starts_with(GENERATOR.as_bytes()));
}
