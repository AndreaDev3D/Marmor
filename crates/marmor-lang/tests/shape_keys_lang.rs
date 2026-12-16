//! `shape_key(relative_to=, frame=)` and `shape_mix(time=)` in Marmor-Pipe.

use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval: {e}"));
    assert!(obs.ok, "{}", obs.text);
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

fn top(s: &Scene, n: &str) -> f64 {
    s.get_part(n).expect("test fixture is valid").aabb().max.z
}

#[test]
fn relative_to_and_absolute_time() {
    let s = run(
        "b = box(2, 2, 2) | subdivide(1) | shape_key(\"A\", offset=\"(0, 0, 1)\") | shape_key(\"B\", offset=\"(0, 0, 3)\", relative_to=\"A\")\n\
         r = b | shape_mix(\"B\", 0.5)\n\
         r2 = b | shape_mix(\"A\", 1, \"B\", 0.5)\n\
         t15 = b | shape_mix(time=15)\n\
         t5 = b | shape_mix(time=5)\n\
         c = b | shape_key(\"B\", relative_to=\"basis\", frame=5) | subdivide(1) | shape_mix(time=7.5)\n\
         m = b | move(3, 0, 0) | mirror(x, union=false) | shape_mix(\"B\", 0.5)\n",
    );
    assert!((top(&s, "r") - 2.0).abs() < 1e-6, "B rel A 0.5: {}", top(&s, "r"));
    assert!((top(&s, "r2") - 3.0).abs() < 1e-6);
    assert!((top(&s, "t15") - 3.0).abs() < 1e-6, "{}", top(&s, "t15"));
    assert!((top(&s, "t5") - 1.5).abs() < 1e-6);
    // Settings follow the part through subdivide: B moved to frame 5, A keeps its default 10,
    // so time 7.5 lies halfway between B (+3) and A (+1).
    assert!((top(&s, "c") - 3.0).abs() < 1e-6, "{}", top(&s, "c"));
    assert!((top(&s, "m") - 2.0).abs() < 1e-6, "mirror keeps Relative To: {}", top(&s, "m"));
    // The geometry is untouched until shape_mix.
    assert!((top(&s, "b") - 1.0).abs() < 1e-12);
    assert!(err("b = box(1, 1, 1) | shape_key(\"A\", offset=\"(0,0,1)\") | shape_key(\"A\", relative_to=\"A\")").contains("cycle"));
    assert!(err("b = box(1, 1, 1) | shape_key(\"A\", relative_to=\"basis\")").contains("no shape key"));
    assert!(err("b = box(1, 1, 1) | shape_key(\"A\", offset=\"(0,0,1)\") | shape_mix(\"A\", 1, time=3)").contains("time="));
}
