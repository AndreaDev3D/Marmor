//! `cast(shape, factor=0.5, axis="z", radius=0, subdivs=0)` in Marmor-Pipe.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

#[test]
fn cast_sphere_cuboid_and_cylinder() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        // factor=1: the shapes are checked fully cast (Blender's default factor is 0.5).
        "a = box(1,1,1) | cast(\"sphere\", factor=1, subdivs=3)\n\
         b = cast(icosphere(1,3), shape=\"cuboid\", factor=1, radius=0.8)\n\
         c = icosphere(1,2) | cast(\"cylinder\", 0.5, axis=\"x\", radius=0.5)",
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let a = s.get_part("a").unwrap();
    let d: Vec<f64> = a.verts.iter().map(|v| v.len()).collect();
    let (lo, hi) = d.iter().fold((f64::MAX, 0.0f64), |(l, h), x| (l.fmin(*x), h.fmax(*x)));
    assert!(hi - lo < 1e-12 && lo > 0.5 && hi < 0.75f64.sqrt(), "{lo} {hi}");
    let b = s.get_part("b").unwrap();
    let size = b.aabb().size();
    assert!((size.x - 1.6).abs() < 1e-12 && (size.y - 1.6).abs() < 1e-12 && (size.z - 1.6).abs() < 1e-12, "{size:?}");
    let c = s.get_part("c").unwrap();
    let size = c.aabb().size();
    // Half way from the unit sphere to an r=0.5 cylinder about x: the x extent is kept, the
    // poles (radius 1 from the x axis) land at z = +-0.75.
    let x0 = marmor_core::primitives::make_icosphere(1.0, 2, 1).aabb().size().x;
    assert!((size.x - x0).abs() < 1e-12 && (size.z - 1.5).abs() < 1e-12, "{size:?}");
    for p in [a, b, c] {
        let inv = MeshInvariants::compute(p);
        assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.signed_volume > 0.0, "{inv:?}");
    }
}

#[test]
fn cast_errors_carry_the_usage() {
    let err = eval_script(&mut strict(), Dialect::Pipe, "a = box(1,1,1) | cast(\"cone\")").expect_err("shape");
    assert!(err.contains("unknown shape 'cone'") && err.contains("usage: cast("), "{err}");
    let err = eval_script(&mut strict(), Dialect::Pipe, "a = box(1,1,1) | cast(axis=\"w\")").expect_err("axis");
    assert!(err.contains("axis must be x, y or z"), "{err}");
    let err = eval_script(&mut strict(), Dialect::Pipe, "a = box(1,1,1) | cast(\"sphere\", 3, radius=0.01)").expect_err("flip");
    assert!(err.contains("inside out"), "{err}");
}
