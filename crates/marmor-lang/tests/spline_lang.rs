//! `spline()` in Marmor-Pipe (parity backlog C1): knots with handles, cyclic splines, several
//! splines per curve consumed by `tube`, `sweep` and `extrude2d`.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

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
    let m = s.get_part(name).expect("part");
    let i = MeshInvariants::compute(m);
    assert!(!m.surface && i.is_valid_solid(), "{name}: {i:?}");
    i
}

#[test]
fn vector_knots_make_an_exact_square_and_a_2d_path_extrudes() {
    let s = run(r#"
sq = spline([((0,0),"vector"), ((2,0),"vector"), ((2,1),"vector"), ((0,1),"vector")], cyclic=true, segs=1)
block = extrude2d(sq, 0, 3)
"#);
    let i = solid(&s, "block");
    assert!((i.volume - 6.0).abs() < 1e-9, "vol={}", i.volume);
    // The repeated closing point does not leave a sliver wall: 4 sides + 2 caps.
    assert_eq!(s.get_part("block").expect("part").faces.len(), 6);
}

#[test]
fn free_and_aligned_handles_shape_the_curve() {
    // One free-handle segment equals the cubic Bezier through the same four points.
    let s = run(r#"
a = tube(spline([((0,0,0),(-1,0,0),(1,2,0)), ((4,0,0),(3,2,0),(5,0,0))], segs=24), r=0.05)
b = tube(bezier([(0,0,0),(1,2,0),(3,2,0),(4,0,0)], segs=24), r=0.05)
c = tube(spline([(0,0,0), ((1,1,0),(0,1,0),(1,3,0),"aligned"), (2,0,0)]), r=0.05)
"#);
    let (ia, ib) = (solid(&s, "a"), solid(&s, "b"));
    assert!((ia.volume - ib.volume).abs() < 1e-9, "{} vs {}", ia.volume, ib.volume);
    let ba = s.get_part("a").expect("a").aabb();
    let bb = s.get_part("b").expect("b").aabb();
    assert!((ba.max - bb.max).len() < 1e-9 && (ba.min - bb.min).len() < 1e-9);
    solid(&s, "c");
}

#[test]
fn cyclic_auto_spline_is_a_round_loop() {
    let s = run(r#"
loop = spline([(2,0,0),(0,2,0),(-2,0,0),(0,-2,0)], cyclic=true, segs=16)
ring = tube(loop, r=0.1, segs=16)
"#);
    let i = solid(&s, "ring");
    assert_eq!(i.genus, 1, "a closed loop makes a ring");
    // Torus volume 2 pi^2 R r^2, reduced by the 16-gon cross-section (area factor sin(2pi/16)*16/(2pi)).
    let poly = 16.0 * (2.0 * std::f64::consts::PI / 16.0).fsin() / (2.0 * std::f64::consts::PI);
    let expected = 2.0 * std::f64::consts::PI.powi(2) * 2.0 * 0.01 * poly;
    assert!((i.volume - expected).abs() / expected < 0.01, "vol={} expected {expected}", i.volume);
}

#[test]
fn several_splines_in_one_curve() {
    let s = run(r#"
outer = spline([(2,0),(0,2),(-2,0),(0,-2)], cyclic=true, segs=16)
hole = spline([(1,0),(0,1),(-1,0),(0,-1)], cyclic=true, segs=16)
island = spline([(0.5,0),(0,0.5),(-0.5,0),(0,-0.5)], cyclic=true, segs=16)
far = spline([((5,0),"vector"),((6,0),"vector"),((6,1),"vector"),((5,1),"vector")], cyclic=true)
plate = extrude2d([outer, hole, island, far], 0, 0.5)
rails = tube([spline([(0,0,0),(1,1,0),(2,0,0)]), spline([(0,3,0),(1,4,0),(2,3,0)])], r=0.1)
frame = sweep([(-0.1,-0.1),(0.1,-0.1),(0.1,0.1),(-0.1,0.1)], [outer, spline([(0,0,3),(1,0,4)])])
"#);
    let i = solid(&s, "plate");
    // Disc r=2 minus disc r=1 plus disc r=0.5 (all near-circles), plus a 1x1 square.
    let pi = std::f64::consts::PI;
    let expected = 0.5 * (pi * (4.0 - 1.0 + 0.25) + 1.0);
    assert!((i.volume - expected).abs() / expected < 0.01, "vol={} expected {expected}", i.volume);
    assert_eq!(i.genus, 1, "one hole through the plate");
    let r = solid(&s, "rails");
    assert_eq!(r.components, 2, "two separate tubes");
    let f = solid(&s, "frame");
    assert_eq!(f.components, 2);
}

#[test]
fn spline_usage_errors() {
    assert!(err("x = spline([(0,0,0)])").contains("at least 2 knots"));
    assert!(err("x = spline([((0,0,0),\"free\"), (1,1,1)])").contains("free left handle"));
    assert!(err("x = spline([((0,0,0),\"curly\"), (1,1,1)])").contains("unknown handle type 'curly'"));
    assert!(err("x = spline([(0,0,0),(1,0,0)], bend=2)").contains("unknown keyword argument 'bend'"));
    assert!(err("x = spline([(0,0,0), ((1,0,0), 2)])").contains("knot 1 must be"));
}
