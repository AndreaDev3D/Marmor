//! Part rigging (pivots, parent links, joints) in glTF scene export, and the z-fight lint.

use marmor_core::invariants::LintOptions;
use marmor_core::math::Vec3;
use marmor_core::rig::{Joint, JointKind, PivotSpec};
use marmor_core::scene::Scene;

fn glb_json(bytes: &[u8]) -> serde_json::Value {
    let n = u32::from_le_bytes(bytes[12..16].try_into().expect("4-byte json length")) as usize;
    serde_json::from_slice(&bytes[20..20 + n]).expect("glb json")
}

fn node<'a>(json: &'a serde_json::Value, name: &str) -> (usize, &'a serde_json::Value) {
    json["nodes"]
        .as_array()
        .expect("nodes array")
        .iter()
        .enumerate()
        .find(|(_, n)| n["name"] == name)
        .unwrap_or_else(|| panic!("node {name} missing"))
}

fn vec3(v: &serde_json::Value) -> [f64; 3] {
    match v.as_array() {
        Some(a) => [a[0].as_f64().expect("number"), a[1].as_f64().expect("number"), a[2].as_f64().expect("number")],
        None => [0.0; 3],
    }
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
}

fn revolute(axis: Vec3) -> Option<Joint> {
    Some(Joint { kind: JointKind::Revolute, axis, limits: None })
}

/// knuckle -> hub (spins about Y) -> wheel (fixed). The wheel is the same cylinder shape as the
/// hub at a larger size, which must not be deduplicated into a scaled hub instance.
fn wheel_scene() -> Scene {
    let mut s = Scene::new();
    s.add_box("knuckle", 0.2, 0.2, 0.6, Vec3::new(1.0, 0.5, 0.4)).expect("scene setup");
    s.add_cyl("hub", 0.1, 0.3, 24, Vec3::new(1.0, 0.7, 0.4), 'y').expect("scene setup");
    s.add_cyl("wheel", 0.4, 0.2, 24, Vec3::new(1.0, 0.9, 0.4), 'y').expect("scene setup");
    s.set_part_pivot("knuckle", PivotSpec::Point(Vec3::new(1.0, 0.5, 0.4))).expect("scene setup");
    s.set_part_pivot("hub", PivotSpec::Point(Vec3::new(1.0, 0.7, 0.4))).expect("scene setup");
    s.set_part_pivot("wheel", PivotSpec::Center).expect("scene setup");
    s.set_part_joint("hub", Some("knuckle"), revolute(Vec3::new(0.0, 2.0, 0.0))).expect("scene setup");
    s.set_part_joint("wheel", Some("hub"), Some(Joint { kind: JointKind::Fixed, axis: Vec3::Z, limits: None }))
        .expect("scene setup");
    s
}

#[test]
fn pivoted_parts_nest_with_parent_local_transforms() {
    let s = wheel_scene();
    let json = glb_json(&s.export_scene_glb_bytes(false).unwrap());

    let (ki, knuckle) = node(&json, "knuckle");
    let (hi, hub) = node(&json, "hub");
    let (wi, wheel) = node(&json, "wheel");
    assert_eq!(json["scenes"][0]["nodes"].as_array().unwrap(), &vec![serde_json::json!(ki)]);
    assert_eq!(knuckle["children"].as_array().unwrap(), &vec![serde_json::json!(hi)]);
    assert_eq!(hub["children"].as_array().unwrap(), &vec![serde_json::json!(wi)]);

    assert!(close(vec3(&knuckle["translation"]), [1.0, 0.5, 0.4]));
    assert!(close(vec3(&hub["translation"]), [0.0, 0.2, 0.0]), "hub local = pivot - knuckle pivot");
    assert!(close(vec3(&wheel["translation"]), [0.0, 0.2, 0.0]));
    for n in [knuckle, hub, wheel] {
        assert!(n.get("rotation").is_none() && n.get("scale").is_none(), "rigged node got {n}");
    }

    // Vertices are written relative to the pivot: the wheel mesh is centred on its node origin.
    let acc = &json["meshes"][wheel["mesh"].as_u64().unwrap() as usize]["primitives"][0]["attributes"]["POSITION"];
    let acc = &json["accessors"][acc.as_u64().unwrap() as usize];
    let (mn, mx) = (vec3(&acc["min"]), vec3(&acc["max"]));
    for k in 0..3 {
        assert!((mn[k] + mx[k]).abs() < 1e-4, "wheel mesh not centred on pivot: {mn:?}..{mx:?}");
    }

    let j = &hub["extras"]["marmor_joint"];
    assert_eq!(j["type"], "revolute");
    assert_eq!(j["parent"], "knuckle");
    assert!(close(vec3(&j["axis"]), [0.0, 1.0, 0.0]), "axis normalised: {j}");
    assert_eq!(wheel["extras"]["marmor_joint"]["type"], "fixed");
}

#[test]
fn joint_axis_and_limits_convert_to_yup() {
    let mut s = wheel_scene();
    s.set_part_joint("knuckle", None, Some(Joint { kind: JointKind::Revolute, axis: Vec3::Z, limits: Some((-30.0, 30.0)) }))
        .unwrap();
    let json = glb_json(&s.export_scene_glb_bytes(true).unwrap());
    let (_, knuckle) = node(&json, "knuckle");
    let j = &knuckle["extras"]["marmor_joint"];
    assert!(close(vec3(&j["axis"]), [0.0, 1.0, 0.0]), "Z-up +Z is glTF +Y: {j}");
    assert_eq!(j["limits"], serde_json::json!([-30.0, 30.0]));
    assert_eq!(j["limit_unit"], "deg");
    assert!(close(vec3(&knuckle["translation"]), [1.0, 0.4, -0.5]));
    let (_, hub) = node(&json, "hub");
    assert!(close(vec3(&hub["extras"]["marmor_joint"]["axis"]), [0.0, 0.0, -1.0]), "Z-up +Y is glTF -Z");
}

/// A model built in metres needs no scaling, and its sliding limits are still lengths.
#[test]
fn sliding_limits_are_metres_whatever_the_model_unit() {
    for (unit, limits, metres) in [("m", (-0.08, 0.06), [-0.08, 0.06]), ("mm", (-80.0, 60.0), [-0.08, 0.06])] {
        let mut s = wheel_scene();
        s.unit = marmor_core::Unit::parse(unit).unwrap();
        s.set_part_joint("knuckle", None, Some(Joint { kind: JointKind::Prismatic, axis: Vec3::Z, limits: Some(limits) })).unwrap();
        let json = glb_json(&s.export_scene_glb_bytes(true).unwrap());
        let j = &node(&json, "knuckle").1["extras"]["marmor_joint"];
        assert_eq!(j["limit_unit"], "m", "{unit}: {j}");
        for (k, want) in metres.iter().enumerate() {
            assert!((j["limits"][k].as_f64().unwrap() - want).abs() < 1e-9, "{unit}: {j}");
        }
    }
}

#[test]
fn joint_rejects_loops_zero_axis_and_bad_limits() {
    let mut s = wheel_scene();
    assert!(s.set_part_joint("knuckle", Some("wheel"), None).is_err(), "wheel -> hub -> knuckle loop");
    assert!(s.set_part_joint("knuckle", Some("knuckle"), None).is_err(), "self parent");
    assert!(s.set_part_joint("hub", Some("knuckle"), revolute(Vec3::ZERO)).is_err());
    let bad = Joint { kind: JointKind::Revolute, axis: Vec3::Z, limits: Some((10.0, -10.0)) };
    assert!(s.set_part_joint("hub", Some("knuckle"), Some(bad)).is_err());
    assert!(s.set_part_joint("nope", Some("knuckle"), None).is_err());
}

#[test]
fn rig_survives_rollback_and_clears_on_remove() {
    let mut s = wheel_scene();
    s.checkpoint("rigged");
    s.set_part_joint("hub", None, None).unwrap();
    s.set_part_pivot("hub", PivotSpec::Origin).unwrap();
    assert!(s.part_rig("hub").is_none());
    s.rollback("rigged").unwrap();
    assert_eq!(s.part_rig("hub").unwrap().parent.as_deref(), Some("knuckle"));
    s.remove_part("wheel").unwrap();
    assert!(s.part_rig("wheel").is_none());
}

#[test]
fn missing_parent_is_linted_and_exported_at_root() {
    let mut s = Scene::new();
    s.add_box("arm", 1.0, 0.1, 0.1, Vec3::ZERO).unwrap();
    s.set_part_joint("arm", Some("frame"), revolute(Vec3::X)).unwrap();
    let report = s.lint(LintOptions::default());
    assert!(report.findings.iter().any(|f| f.code == "RIG_MISSING_PARENT" && f.part == "arm"));
    let json = glb_json(&s.export_scene_glb_bytes(false).unwrap());
    let (ai, _) = node(&json, "arm");
    assert!(json["scenes"][0]["nodes"].as_array().unwrap().contains(&serde_json::json!(ai)));
}

#[test]
fn zfight_lint_flags_shared_same_facing_faces_only() {
    // A badge sunk into a panel with its top face flush with the panel's top face: z-fighting.
    let mut s = Scene::new();
    s.add_box("panel", 2.0, 1.0, 0.2, Vec3::new(0.0, 0.0, 0.1)).unwrap();
    s.add_box("badge", 0.4, 0.2, 0.1, Vec3::new(0.0, 0.0, 0.15)).unwrap();
    let report = s.lint(LintOptions::default());
    let zf: Vec<_> = report.findings.iter().filter(|f| f.code == "Z_FIGHT").collect();
    assert_eq!(zf.len(), 1, "{:?}", report.findings);
    assert_eq!(zf[0].part, "badge<->panel");
    assert!(zf[0].message.contains("area=0.08"), "{}", zf[0].message);

    // The same badge raised to sit on top of the panel only touches face-to-face: no z-fight.
    s.add_box("badge", 0.4, 0.2, 0.1, Vec3::new(0.0, 0.0, 0.25)).unwrap();
    let report = s.lint(LintOptions::default());
    assert!(!report.findings.iter().any(|f| f.code == "Z_FIGHT"), "{:?}", report.findings);

    // Proud by 2 mm on a 2 m panel: far enough apart for the depth buffer.
    s.add_box("badge", 0.4, 0.2, 0.1, Vec3::new(0.0, 0.0, 0.152)).unwrap();
    let report = s.lint(LintOptions::default());
    assert!(!report.findings.iter().any(|f| f.code == "Z_FIGHT"), "{:?}", report.findings);
}
