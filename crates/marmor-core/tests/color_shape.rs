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
    let num = |v: &serde_json::Value| v.as_u64().expect("test fixture has the expected element") as usize;
    let view = |v: &serde_json::Value| {
        let bv = &json["bufferViews"][num(v)];
        assert_eq!(num(&bv["byteOffset"]) % 4, 0, "views start on four bytes");
        &bin[num(&bv["byteOffset"])..num(&bv["byteOffset"]) + num(&bv["byteLength"])]
    };
    let floats = |b: &[u8]| -> Vec<f32> { b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().expect("test fixture is valid"))).collect() };
    let comps = match a["type"].as_str().expect("test fixture has the expected element") {
        "VEC4" => 4,
        "VEC3" => 3,
        "VEC2" => 2,
        _ => 1,
    };
    assert_eq!(a["componentType"], 5126);
    let mut vals = if a["bufferView"].is_null() { vec![0.0; num(&a["count"]) * comps] } else { floats(view(&a["bufferView"])) };
    assert_eq!(vals.len(), num(&a["count"]) * comps);
    let sparse = &a["sparse"];
    if !sparse.is_null() {
        assert_eq!(sparse["indices"]["componentType"], 5123);
        let at: Vec<usize> = view(&sparse["indices"]["bufferView"]).chunks(2).map(|c| usize::from(u16::from_le_bytes([c[0], c[1]]))).collect();
        let new = floats(view(&sparse["values"]["bufferView"]));
        assert_eq!((at.len(), new.len()), (num(&sparse["count"]), num(&sparse["count"]) * comps));
        assert!(at.windows(2).all(|w| w[0] < w[1]), "the numbers rise");
        for (i, x) in at.iter().zip(new.chunks(comps)) {
            vals[i * comps..(i + 1) * comps].copy_from_slice(x);
        }
    }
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

/// A key that moves a few points holds only those in the file; one that moves all holds all.
#[test]
fn a_key_that_moves_a_few_points_is_written_sparse() {
    let mut m = marmor_core::primitives::make_sphere(1.0, 48, 24, 1);
    m.smooth_angle_deg = Some(180.0);
    let blink: Vec<Vec3> = m.verts.iter().map(|p| if p.z > 0.9 { Vec3::new(0.0, 0.0, -0.25) } else { Vec3::ZERO }).collect();
    let wide: Vec<Vec3> = m.verts.iter().map(|p| Vec3::new(p.x * 0.25 + 0.5, 0.0, 0.0)).collect();
    sk::set_shape_key(&mut m, "blink", &blink).unwrap();
    sk::set_shape_key(&mut m, "wide", &wide).unwrap();
    let still = vec![Vec3::ZERO; m.verts.len()];
    sk::set_shape_key(&mut m, "still", &still).unwrap();
    let (json, bin) = glb_parts(&write_glb_bytes(&m, false).unwrap());
    let prim = &json["meshes"][0]["primitives"][0];
    let acc = |key: usize, what: &str| prim["targets"][key][what].as_u64().unwrap() as usize;
    let count = |key: usize, what: &str| json["accessors"][acc(key, what)]["sparse"]["count"].as_u64();
    let (_, p) = accessor_f32(&json, &bin, prim["attributes"]["POSITION"].as_u64().unwrap() as usize);
    let up = p.chunks(3).filter(|p| p[2] > 0.9).count() as u64;
    assert_eq!(count(0, "POSITION"), Some(up));
    assert!(count(0, "NORMAL").is_some_and(|n| n >= 1 && n < 3 * up), "{:?}", count(0, "NORMAL"));
    assert_eq!((count(1, "POSITION"), count(2, "POSITION"), count(2, "NORMAL")), (None, Some(1), Some(1)));
    let (_, d) = accessor_f32(&json, &bin, acc(0, "POSITION"));
    for (p, d) in p.chunks(3).zip(d.chunks(3)) {
        assert_eq!(d, [0.0, 0.0, if p[2] > 0.9 { -0.25 } else { 0.0 }]);
    }
    let a = &json["accessors"][acc(0, "POSITION")];
    assert_eq!((&a["min"], &a["max"]), (&serde_json::json!([0.0, 0.0, -0.25]), &serde_json::json!([0.0, 0.0, 0.0])));
    let (_, d) = accessor_f32(&json, &bin, acc(2, "NORMAL"));
    assert!(d.iter().all(|&x| x == 0.0));
}
