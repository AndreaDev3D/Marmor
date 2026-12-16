//! `icosphere(r, subdivs=2)` in Marmor-Pipe.

use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

#[test]
fn icosphere_default_and_placement() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        "a = icosphere(1)\nb = icosphere(0.5, subdivs=3, at=(2, 0, 0))\nc = ico_sphere(r=1, subdivisions=1, z0=0)",
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let a = s.get_part("a").unwrap();
    assert_eq!((a.verts.len(), a.faces.len()), (42, 80), "Blender's default: 2 subdivisions");
    let b = s.get_part("b").unwrap();
    assert_eq!(b.faces.len(), 320);
    assert!((b.aabb().center().x - 2.0).abs() < 1e-9);
    let c = s.get_part("c").unwrap();
    assert_eq!(c.faces.len(), 20);
    assert!(c.aabb().min.z.abs() < 1e-12);
    for p in [a, b, c] {
        let inv = MeshInvariants::compute(p);
        assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.components == 1, "{inv:?}");
    }
}

#[test]
fn icosphere_warnings_and_errors() {
    let mut s = strict();
    let obs = eval_script(&mut s, Dialect::Pipe, "a = icosphere(1, subdivs=9)").expect("eval");
    assert!(obs.warnings.iter().any(|w| w.contains("icosphere: subdivs=9 clamped to 7")), "{:?}", obs.warnings);
    assert_eq!(s.get_part("a").unwrap().faces.len(), 20 * 4usize.pow(6));
    for (src, needle) in [
        ("a = icosphere(0)", "positive radius"),
        ("a = icosphere(1, subdivs=1.5)", "whole numbers"),
        ("a = icosphere(1, segs=3)", "unknown keyword argument 'segs'"),
    ] {
        let err = eval_script(&mut strict(), Dialect::Pipe, src).expect_err(src);
        assert!(err.contains(needle), "{src}\n{err}");
    }
}
