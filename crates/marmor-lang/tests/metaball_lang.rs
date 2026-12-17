//! Metaballs in Marmor-Pipe (parity backlog C6).

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};
use std::f64::consts::PI;

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval failed: {e}"));
    assert!(obs.ok, "{}", obs.text);
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).expect_err("script must fail")
}

fn solid(s: &Scene, name: &str) -> MeshInvariants {
    let i = MeshInvariants::compute(s.get_part(name).expect("part"));
    assert!(i.is_valid_solid(), "{name}: {i:?}");
    i
}

#[test]
fn metaballs_in_the_language() {
    let s = run(r#"
blob = metaball([("ball", (0,0,0), 2), ("ball", (1.5,0,0), 1.5), ("capsule", (0,0,1.5), 1, 2, false, 1, (0,0,90))], resolution=0.08)
one = metaball(("ball", (0,0,0), 2), threshold=0.6, resolution=0.05, at=(10,0,0))
dent = metaball([("ball", (0,0,0), 2), ("ball", (0,0,1.2), 1, 2, true)], resolution=0.08)
"#);
    let i = solid(&s, "blob");
    assert_eq!(i.components, 1);
    let r = 2.0 * (1.0 - (0.3f64).fcbrt()).sqrt();
    let v = solid(&s, "one").volume;
    let want = 4.0 / 3.0 * PI * r.powi(3);
    assert!((v - want).abs() < 0.01 * want, "{v} vs {want}");
    let bb = s.get_part("one").expect("one").aabb();
    assert!((bb.min.x + bb.max.x - 20.0).abs() < 0.01, "{bb:?}");
    assert!(solid(&s, "dent").volume < want);
    let e = err("x = metaball([(\"blob\", (0,0,0), 1)])\n");
    assert!(e.contains("unknown metaball shape"), "{e}");
    let e = err("x = metaball([(\"ball\", (0,0,0))])\n");
    assert!(e.contains("element 0 must be"), "{e}");
    let e = err("x = metaball([(\"ball\", (0,0,0), 1)], threshold=9)\n");
    assert!(e.contains("never reaches"), "{e}");
}
