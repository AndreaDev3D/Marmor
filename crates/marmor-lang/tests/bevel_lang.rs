//! Language binding of the general bevel: options, curved chains, vertex bevel, fillet fallback,
//! usage errors.

use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, Vec<String>) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    (s, obs.warnings)
}

fn solid(s: &Scene, name: &str) -> f64 {
    let m = s.get_part(name).expect("part");
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid() && inv.components == 1, "{name}: {inv:?}");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
    inv.signed_volume
}

#[test]
fn bevel_options_reach_the_core() {
    let (s, w) = run(
        "a = box(1, 1, 1) | bevel(all, 0.2, segs=1)\n\
         b = box(1, 1, 1) | bevel(all, 0.2, segs=6, profile=0.25)\n\
         c = box(1, 1, 1) | bevel(all, 0.2 * sqrt(2), mode=\"width\")\n\
         d = box(1, 1, 1) | bevel(all, 20, mode=\"percent\", clamp=false)\n\
         e = box(1, 1, 1) | bevel(all, 0.2, segs=4, profile=0.8, angle=10)",
    );
    assert!(w.is_empty(), "{w:?}");
    let a = solid(&s, "a");
    // profile 0.25 = straight: 6 collinear segments give the 1-segment chamfer volume.
    assert!((solid(&s, "b") - a).abs() < 1e-9);
    assert!((solid(&s, "c") - a).abs() < 1e-9);
    assert!((solid(&s, "d") - a).abs() < 1e-9);
    assert!(solid(&s, "e") > a);
}

#[test]
fn bevel_rounds_a_boolean_seam_and_a_pocket_rim() {
    let (s, w) = run(
        "ball = sphere(1, segs=32)\n\
         pocket = ball | cut(cyl(0.3, 1, at=(0, 0, 1.1))) | bevel(\"convex and z>0.75\", 0.05, segs=4)\n\
         boss = ball | add(cyl(0.3, 1, at=(0, 0, 1.2))) | bevel(concave, 0.05, segs=4)",
    );
    assert!(w.is_empty(), "{w:?}");
    let ball = solid(&s, "ball");
    assert!(solid(&s, "pocket") < ball);
    assert!(solid(&s, "boss") > ball);
    let pocket = s.get_part("pocket").unwrap();
    assert!(pocket.faces.iter().any(|f| f.tags.iter().any(|t| t == "bevel")));
}

#[test]
fn vertex_bevel_and_fillet_fallback() {
    let (s, _) = run(
        "v = box(1, 1, 1) | bevel(all, 0.2, affect=\"vertices\")\n\
         f = sphere(1, segs=32) | cut(cyl(0.3, 1, at=(0, 0, 1.1))) | fillet(0.04, edges=\"convex and z>0.75\", segs=4)",
    );
    let v = solid(&s, "v");
    assert!((v - (1.0 - 8.0 * 0.008 / 6.0)).abs() < 1e-9, "{v}");
    solid(&s, "f");
}

#[test]
fn bevel_usage_errors_are_clear() {
    for (src, needle) in [
        ("p = box(1, 1, 1) | bevel(all, 0.1, mode=\"diagonal\")", "unknown bevel mode"),
        ("p = box(1, 1, 1) | bevel(all, 0.1, affect=\"faces\")", "affect must be"),
        ("p = box(1, 1, 1) | bevel(all, 0.1, segs=65)", "segs must be 1..=64"),
        ("p = box(1, 1, 1) | bevel(all, 0.1, profile=2)", "profile must be in 0..1"),
        ("p = box(1, 1, 1) | bevel(all, 0.8, clamp=false)", "largest width that fits"),
        ("p = box(1, 1, 1) | bevel(all, 0.1, shape=2)", "unknown keyword"),
    ] {
        let mut s = Scene::new();
        s.strict_manifold = true;
        let e = eval_script(&mut s, Dialect::Pipe, src).unwrap_err();
        assert!(e.contains(needle), "{src}: {e}");
    }
}

#[test]
fn bevel_topic_documents_the_options() {
    let t = marmor_lang::spec_topic("bevel").unwrap();
    for k in ["profile", "mode", "angle", "clamp", "affect", "fillet"] {
        assert!(t.contains(k), "{k}");
    }
}
