//! Colour attributes and shape keys (parity backlog F3): storage, mixing, and the `.glb` export
//! as `COLOR_0` and morph targets, read back from the written bytes.

use marmor_core::fmath::Fmath;
use marmor_core::attributes::{self as at, AttrType, Domain, Role};
use marmor_core::export::write_glb_bytes;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::make_box;
use marmor_core::shape_keys as sk;

fn glb_parts(bytes: &[u8]) -> (serde_json::Value, Vec<u8>) {
    let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().expect("test fixture is valid")) as usize;
    let jlen = u32_at(12);
    let json: serde_json::Value = serde_json::from_slice(&bytes[20..20 + jlen]).expect("test fixture is valid");
    let blen = u32_at(20 + jlen);
    let bin = bytes[28 + jlen..28 + jlen + blen].to_vec();
    (json, bin)
}

fn accessor_f32(json: &serde_json::Value, bin: &[u8], acc: usize) -> (usize, Vec<f32>) {
    let a = &json["accessors"][acc];
    let bv = &json["bufferViews"][a["bufferView"].as_u64().expect("test fixture has the expected element") as usize];
    let off = bv["byteOffset"].as_u64().expect("test fixture has the expected element") as usize;
    let len = bv["byteLength"].as_u64().expect("test fixture has the expected element") as usize;
    let comps = match a["type"].as_str().expect("test fixture has the expected element") {
        "VEC4" => 4,
        "VEC3" => 3,
        "VEC2" => 2,
        _ => 1,
    };
    assert_eq!(a["componentType"], 5126);
    let vals: Vec<f32> = bin[off..off + len].chunks(4).map(|c| f32::from_le_bytes(c.try_into().expect("test fixture is valid"))).collect();
    assert_eq!(vals.len(), a["count"].as_u64().expect("test fixture has the expected element") as usize * comps);
    (comps, vals)
}

fn colored_box() -> PolyMesh {
    let mut m = make_box(2.0, 2.0, 2.0, 1);
    let li = at::ensure_layer(&mut m, "paint", Domain::Point, AttrType::Color, Role::Generic).expect("test fixture is valid");
    let top: Vec<usize> = (0..m.verts.len()).collect();
    let zs: Vec<f64> = m.verts.iter().map(|p| p.z).collect();
    at::write(&mut m, li, &top, |v| if zs[v] > 0.0 { [1.0, 0.5, 0.0, 1.0] } else { [0.0, 0.0, 1.0, 1.0] });
    m
}

#[test]
fn colours_are_exported_as_linear_color_0() {
    let m = colored_box();
    assert_eq!(sk::corner_colors(&m).unwrap().len(), 24);
    let (json, bin) = glb_parts(&write_glb_bytes(&m, false).unwrap());
    let prim = &json["meshes"][0]["primitives"][0];
    let col = prim["attributes"]["COLOR_0"].as_u64().expect("COLOR_0") as usize;
    let pos = prim["attributes"]["POSITION"].as_u64().unwrap() as usize;
    let (_, c) = accessor_f32(&json, &bin, col);
    let (_, p) = accessor_f32(&json, &bin, pos);
    let half = 0.5f32;
    let lin = if half <= 0.04045 { half / 12.92 } else { ((half + 0.055) / 1.055).fpowf(2.4) };
    for (ci, pi) in c.chunks(4).zip(p.chunks(3)) {
        if pi[2] > 0.0 {
            assert!((ci[0] - 1.0).abs() < 1e-6 && (ci[1] - lin).abs() < 1e-4 && ci[2].abs() < 1e-6, "{ci:?}");
        } else {
            assert_eq!(ci, [0.0, 0.0, 1.0, 1.0]);
        }
    }
}

#[test]
fn shape_keys_mix_and_export_as_morph_targets() {
    let mut m = make_box(2.0, 2.0, 2.0, 1);
    let up: Vec<Vec3> = m.verts.iter().map(|p| if p.z > 0.0 { Vec3::new(0.0, 0.0, 0.5) } else { Vec3::ZERO }).collect();
    let wide: Vec<Vec3> = m.verts.iter().map(|p| Vec3::new(p.x * 0.25, 0.0, 0.0)).collect();
    sk::set_shape_key(&mut m, "up", &up).unwrap();
    sk::set_shape_key(&mut m, "wide", &wide).unwrap();
    assert_eq!(at::layer(&m, "up").unwrap().describe(), "up(shape key)");
    let mixed = sk::mix(&m, &[("up".into(), 0.5), ("wide".into(), 1.0)]).unwrap();
    for (a, b) in m.verts.iter().zip(&mixed.verts) {
        assert!((b.z - a.z - if a.z > 0.0 { 0.25 } else { 0.0 }).abs() < 1e-12);
        assert!((b.x - a.x * 1.25).abs() < 1e-12);
    }
    assert!((mixed.signed_volume() - 2.5 * 2.0 * 2.25).abs() < 1e-9);
    assert!(sk::mix(&m, &[("nope".into(), 1.0)]).is_err());

    let (json, bin) = glb_parts(&write_glb_bytes(&m, false).unwrap());
    let mesh = &json["meshes"][0];
    assert_eq!(mesh["extras"]["targetNames"], serde_json::json!(["up", "wide"]));
    assert_eq!(mesh["weights"], serde_json::json!([0.0, 0.0]));
    let prim = &mesh["primitives"][0];
    let targets = prim["targets"].as_array().expect("targets");
    assert_eq!(targets.len(), 2);
    let (_, p) = accessor_f32(&json, &bin, prim["attributes"]["POSITION"].as_u64().unwrap() as usize);
    let (_, d_up) = accessor_f32(&json, &bin, targets[0]["POSITION"].as_u64().unwrap() as usize);
    let (_, d_wide) = accessor_f32(&json, &bin, targets[1]["POSITION"].as_u64().unwrap() as usize);
    assert_eq!(d_up.len(), p.len());
    for ((pi, u), w) in p.chunks(3).zip(d_up.chunks(3)).zip(d_wide.chunks(3)) {
        assert_eq!(u, [0.0, 0.0, if pi[2] > 0.0 { 0.5 } else { 0.0 }]);
        assert!((w[0] - pi[0] * 0.25).abs() < 1e-6 && w[1] == 0.0 && w[2] == 0.0);
    }
    assert!(json["accessors"][targets[0]["POSITION"].as_u64().unwrap() as usize]["max"].is_array(), "morph accessors carry min/max");
}
