//! `deform("stretch", axis=, factor=)` in Marmor-Pipe.

use marmor_core::deform::deform_simple;
use marmor_core::invariants::MeshInvariants;
use marmor_core::primitives::make_cylinder;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

#[test]
fn stretch_matches_the_core_deformer() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        "a = cyl(0.5, 2, segs=16) | deform(\"stretch\", axis=\"z\", factor=0.3)\nb = cyl(0.5, 2, segs=16) | deform(\"stretch\", z, factor=-0.3)",
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let core = deform_simple(&make_cylinder(0.5, 2.0, 16, 0), "stretch", 'z', 45.0, 0.3, 0, 0).unwrap();
    let a = s.get_part("a").unwrap();
    assert_eq!(a.verts.len(), core.verts.len());
    assert!((a.signed_volume() - core.signed_volume()).abs() < 1e-9);
    // Blender divides the factor by the length (2): 1.15x longer.
    assert!((a.aabb().size().z - 2.3).abs() < 1e-9);
    let b = s.get_part("b").unwrap();
    assert!((b.aabb().size().z - 1.7).abs() < 1e-9);
    assert!(b.aabb().size().x > 1.0 + 0.14, "the middle swells for a negative factor");
    for p in [a, b] {
        let inv = MeshInvariants::compute(p);
        assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    }
}

#[test]
fn stretch_rejects_a_collapsing_factor_with_usage() {
    let err = eval_script(&mut strict(), Dialect::Pipe, "a = box(1,1,1) | deform(\"stretch\", factor=1)").expect_err("factor");
    assert!(err.contains("deform(\"stretch\")"), "{err}");
    assert!(err.contains("usage: deform("), "{err}");
}
