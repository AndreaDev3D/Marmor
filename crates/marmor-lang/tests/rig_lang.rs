//! `pivot` / `joint` in Marmor-Pipe.

use marmor_core::math::Vec3;
use marmor_core::rig::JointKind;
use marmor_core::scene::Scene;
use marmor_lang::pipeline::eval_pipe;

#[test]
fn pipe_and_statement_forms_set_pivots_and_joints() {
    let mut s = Scene::new();
    eval_pipe(
        &mut s,
        r#"
knuckle = box(0.2, 0.2, 0.6, at=(1, 0.5, 0.4))
hub = cyl(0.1, 0.3, axis=y, at=(1, 0.7, 0.4)) | joint("knuckle", "revolute", (0, 1, 0), pivot=(1, 0.7, 0.4))
wheel = cyl(0.4, 0.2, axis=y, at=(1, 0.9, 0.4)) | pivot("center") | joint("hub")
pivot("knuckle", (1, 0.5, 0.4))
joint("knuckle", axis="z", limits=(-30, 30))
shock = cyl(0.03, 0.4, at=(0.5, 0, 0)) | joint("knuckle", "prismatic", axis="-z", limits=(-0.05, 0.05))
"#,
    )
    .unwrap();

    let hub = s.part_rig("hub").unwrap();
    assert_eq!(hub.parent.as_deref(), Some("knuckle"));
    assert_eq!(hub.pivot, Some(Vec3::new(1.0, 0.7, 0.4)));
    assert_eq!(hub.joint.unwrap().kind, JointKind::Revolute);

    let wheel = s.part_rig("wheel").unwrap();
    assert_eq!(wheel.parent.as_deref(), Some("hub"));
    assert_eq!(wheel.joint.unwrap().kind, JointKind::Fixed);
    let p = wheel.pivot.unwrap();
    assert!((p - Vec3::new(1.0, 0.9, 0.4)).len() < 1e-9, "center pivot {p:?}");

    let k = s.part_rig("knuckle").unwrap();
    assert_eq!(k.parent, None);
    let j = k.joint.unwrap();
    assert_eq!((j.kind, j.axis, j.limits), (JointKind::Revolute, Vec3::Z, Some((-30.0, 30.0))));

    let shock = s.part_rig("shock").unwrap().joint.unwrap();
    assert_eq!((shock.kind, shock.axis), (JointKind::Prismatic, -Vec3::Z));
}

#[test]
fn joint_errors_are_reported() {
    for (src, needle) in [
        ("a = box(1,1,1) | joint(\"b\", \"spin\")", "needs axis"),
        ("a = box(1,1,1) | joint(\"b\", \"wobble\", \"x\")", "unknown joint type"),
        ("a = box(1,1,1) | joint(\"b\", axis=\"w\")", "unknown axis"),
        ("a = box(1,1,1) | joint(\"b\", axis=\"x\", limits=(1,2,3))", "limits must be"),
        ("a = box(1,1,1) | pivot(\"middle\")", "unknown pivot"),
        ("a = box(1,1,1)\nb = box(1,1,1) | joint(\"a\")\njoint(\"a\", \"b\")", "loop"),
    ] {
        let err = eval_pipe(&mut Scene::new(), src).unwrap_err();
        assert!(err.contains(needle), "{src}: {err}");
    }
}
