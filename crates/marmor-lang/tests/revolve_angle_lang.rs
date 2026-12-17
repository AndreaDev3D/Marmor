//! `revolve(profile, segs=, angle=)` in Marmor-Pipe.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::primitives::make_revolve_angle;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};
use std::f64::consts::PI;

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

#[test]
fn partial_revolve_matches_the_core_and_keeps_placement_kwargs() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
prof = [(1,0),(2,0),(2,1),(1,1),(1,0)]
q = revolve(prof, angle=90)
p = revolve(prof, 32, 90)
h = revolve([(1,0),(1,0.5),(0.5,1)], segs=24, angle=180, z0=2)
f = revolve(prof, angle=360)
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let q = s.get_part("q").unwrap();
    let core = make_revolve_angle(&[(1.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0), (1.0, 0.0)], 32, 90.0, 0).unwrap();
    assert_eq!(q.verts, core.verts);
    assert_eq!(s.get_part("p").unwrap().verts, core.verts, "angle is the third positional argument");
    let inv = MeshInvariants::compute(q);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.components == 1, "{inv:?}");
    // 8 chord steps of pi/16: 8 * sin(pi/16) * (integral of r dA = 1.5).
    let want = 8.0 * (PI / 16.0).fsin() * 1.5;
    assert!((q.signed_volume() - want).abs() < 1e-9, "{}", q.signed_volume());
    let h = s.get_part("h").unwrap();
    assert!((h.aabb().min.z - 2.0).abs() < 1e-9);
    assert!(h.aabb().min.y.abs() < 1e-9, "a half turn stays in +Y");
    // angle=360 is the old full revolve (genus 1 ring, no end faces).
    let f = s.get_part("f").unwrap();
    assert!(f.faces.iter().all(|fc| !fc.has_tag("end")));
    assert_eq!(MeshInvariants::compute(f).genus, 1);
}

#[test]
fn revolve_angle_errors_carry_usage() {
    for (src, needle) in [
        ("a = revolve([(1,0),(2,0),(2,1)], angle=0)", "non-zero"),
        ("a = revolve([(1,0),(2,0),(2,1)], angle=720)", "-360..=360"),
        ("a = revolve([(1,0),(2,1),(2,0),(1,1.2),(1,0)], angle=90)", "crosses itself"),
        ("a = revolve([(1,0),(2,0),(2,1)], angle=\"half\")", "expected number"),
    ] {
        let err = eval_script(&mut strict(), Dialect::Pipe, src).expect_err(src);
        assert!(err.contains(needle), "{src}\n{err}");
        assert!(err.contains("usage: revolve("), "{err}");
    }
}
