//! `tube(..., cap=)` in Marmor-Pipe.

use marmor_core::fmath::Fmath;
use marmor_core::scene::Scene;
use marmor_lang::pipeline::eval_pipe;

fn x_extent(s: &Scene, name: &str) -> (f64, f64) {
    let m = s.get_part(name).expect("part exists");
    m.verts.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.fmin(p.x), hi.fmax(p.x)))
}

#[test]
fn cap_keywords_pick_each_end() {
    let mut s = Scene::new();
    eval_pipe(
        &mut s,
        r#"
flat = tube([(0, 0, 0), (2, 0, 0)], r=0.1)
both = tube([(0, 0, 1), (2, 0, 1)], r=0.1, cap="round")
mixed = tube([(0, 0, 2), (2, 0, 2)], r=0.1, cap=("round", 0.02))
over = tube([(0, 0, 3), (2, 0, 3)], r=0.1, cap="round", cap_end="flat")
"#,
    )
    .unwrap();
    let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
    assert!(close(x_extent(&s, "flat"), (0.0, 2.0)));
    assert!(close(x_extent(&s, "both"), (-0.1, 2.1)));
    assert!(close(x_extent(&s, "mixed"), (-0.1, 2.02)));
    assert!(close(x_extent(&s, "over"), (-0.1, 2.0)));
}

#[test]
fn bad_caps_are_reported() {
    for (src, needle) in [
        (r#"t = tube([(0, 0, 0), (1, 0, 0)], r=0.1, cap="spiky")"#, "unknown tube cap 'spiky'"),
        (r#"t = tube([(0, 0, 0), (1, 0, 0)], r=0.1, cap=-0.1)"#, "fillet radius must be > 0"),
    ] {
        let err = eval_pipe(&mut Scene::new(), src).unwrap_err();
        assert!(err.contains(needle), "{src}: {err}");
    }
}
