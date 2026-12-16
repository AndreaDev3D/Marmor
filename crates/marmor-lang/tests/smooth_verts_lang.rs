//! `smooth_verts(factor=0.5, iterations=1)` in Marmor-Pipe.

use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

#[test]
fn smooth_verts_relaxes_and_feeds_later_ops() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        "a = box(1,1,1) | smooth_verts(1.0)\n\
         b = smooth_verts(box(1,1,1), factor=0.5, repeat=2)\n\
         c = box(2,1,0.6) | subdivide(3) | smooth_verts(0.8, iterations=10) | cut(cyl(0.2, 1))",
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let a = s.get_part("a").unwrap();
    assert!((a.signed_volume() - 8.0 / 27.0).abs() < 1e-12);
    let b = s.get_part("b").unwrap();
    assert!((b.signed_volume() - (25.0f64 / 36.0).powi(3)).abs() < 1e-12);
    let c = s.get_part("c").unwrap();
    assert!(c.signed_volume() < 1.2 - std::f64::consts::PI * 0.04 * 0.6 + 1e-9 && c.signed_volume() > 0.7);
    for p in [a, b, c] {
        let inv = MeshInvariants::compute(p);
        assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.signed_volume > 0.0, "{inv:?}");
    }
    assert_eq!(MeshInvariants::compute(c).genus, 1, "the hole goes through");
}

#[test]
fn smooth_verts_errors_carry_the_usage() {
    let err = eval_script(&mut strict(), Dialect::Pipe, "a = box(1,1,1) | smooth_verts(10)").expect_err("flip");
    assert!(err.contains("inside out") && err.contains("usage: smooth_verts("), "{err}");
    let err = eval_script(&mut strict(), Dialect::Pipe, "a = box(1,1,1) | smooth_verts(0.5, 500)").expect_err("iters");
    assert!(err.contains("iterations must be 0..=200"), "{err}");
}
