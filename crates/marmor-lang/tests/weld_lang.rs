//! `weld(...)` and `add(..., blend=r)` (SDF smooth union) in Marmor-Pipe.

use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_core::weld::weld;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn assert_watertight(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.components == 1, "{inv:?}");
}

#[test]
fn weld_and_add_blend_match_the_core_op() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
plate = box(2, 2, 0.2)
raw = cyl(0.3, 0.5, z0=0.0)
a = raw | weld(plate, 0.1)
b = plate | add(raw, blend=0.1)
c = weld(raw, plate, r=0.1, segs=4)
plain = plate | add(raw, blend=0)
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("weld(r=0.1): moved="), "{}", obs.text);
    let (expect, _) = weld(part(&s, "raw"), part(&s, "plate"), 0.1, 4, 0).expect("core weld");
    assert_eq!(expect.verts, part(&s, "a").verts);
    assert_eq!(expect.verts, part(&s, "c").verts);
    assert_watertight(part(&s, "a"));
    assert_watertight(part(&s, "b"));
    // add(blend=) welds the other way round: same solid, so the same volume.
    let (va, vb) = (part(&s, "a").signed_volume(), part(&s, "b").signed_volume());
    assert!((va - vb).abs() < 1e-3 * va, "a={va} b={vb}");
    assert!(va > part(&s, "plain").signed_volume(), "the blend adds a fillet");
}

#[test]
fn boss_welded_onto_a_sphere_with_blend() {
    let mut s = strict();
    let obs = eval_script(&mut s, Dialect::Pipe, "ball = sphere(1)\nknob = ball | add(cyl(0.3, 0.4, z0=0.85), blend=0.08)")
        .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let knob = part(&s, "knob");
    assert_watertight(knob);
    assert!(knob.faces.iter().any(|f| f.has_tag("weld")));
}

#[test]
fn weld_errors_are_reported() {
    for (src, needle) in [
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=1.5) | weld(b, 0.1)", "do not overlap"),
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=0.9) | weld(b)", "missing blend radius"),
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=0.9) | weld(b, -0.1)", "r must be"),
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=0.9) | weld(b, 0.1, segs=0)", "segs"),
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=0.9) | cut(b, blend=0.1)", "unknown keyword argument 'blend'"),
    ] {
        let err = eval_script(&mut strict(), Dialect::Pipe, src).expect_err(src);
        assert!(err.contains(needle), "{src}\n{err}");
    }
    let err = eval_script(&mut strict(), Dialect::Pipe, "b = sphere(1)\nc = cyl(0.3, 0.2, z0=0.9) | weld(b)").expect_err("hint");
    assert!(err.contains("(usage: weld(part, r"), "{err}");
}
