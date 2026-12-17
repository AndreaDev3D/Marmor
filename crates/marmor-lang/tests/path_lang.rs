//! Curve primitives and path operations in Marmor-Pipe (parity backlog C3).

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

fn vol(s: &Scene, name: &str) -> f64 {
    let m = s.get_part(name).expect("part");
    let i = MeshInvariants::compute(m);
    assert!(i.is_valid_solid(), "{name}: {i:?}");
    i.volume
}

fn scalar(s: &Scene, name: &str) -> f64 {
    s.get_scalar(name).expect("scalar")
}

#[test]
fn primitives_extrude_to_their_analytic_areas() {
    let s = run(r#"
plate = extrude2d(rect_path(4, 2, r=0.5, segs=16), 0, 1)
ring_len = path_length(circle_path(1, segs=64))
sq = extrude2d(rect_path(2, 2), 0, 0.5)
star = extrude2d(star_path(6, 1, 0.5), 0, 1)
"#);
    let corners = 0.5 * 64.0 * 0.25 * (2.0 * PI / 64.0).fsin();
    assert!((vol(&s, "plate") - (8.0 - 4.0 * 0.25 + corners)).abs() < 1e-9, "plate {}", vol(&s, "plate"));
    assert!((scalar(&s, "ring_len") - 128.0 * (PI / 64.0).fsin()).abs() < 1e-12);
    assert!((vol(&s, "sq") - 2.0).abs() < 1e-12);
    // Star: 12 triangles centre-tip-notch, each 0.5 * 1 * 0.5 * sin(30 deg).
    assert!((vol(&s, "star") - 12.0 * 0.5 * 0.5 * 0.5).abs() < 1e-9, "star {}", vol(&s, "star"));
}

#[test]
fn paths_pipe_through_transforms_and_path_ops() {
    let s = run(r#"
p = rect_path(2, 2) | offset_path(0.5) | move(10, 0, 0)
block = extrude2d(p, 0, 1)
L = path_length(arc_path(2, 0, 90, segs=32) | scale(2))
T = path_length(circle_path(1, 32) | trim(0.25, 0.75))
R = path_length(circle_path(1, 8) | resample(length=0.5))
u = tube(arc_path(1, 0, 180) | rot(90, 0, 0) | move(0, 0, 1), r=0.1)
"#);
    assert!((vol(&s, "block") - 9.0).abs() < 1e-12, "offset square 2 -> 3");
    let bb = s.get_part("block").expect("block").aabb();
    assert!((bb.min.x - 8.5).abs() < 1e-12 && (bb.max.x - 11.5).abs() < 1e-12);
    assert!((scalar(&s, "L") - 2.0 * 64.0 * (PI / 128.0).fsin() * 2.0).abs() < 1e-9);
    assert!((scalar(&s, "T") - 0.5 * 64.0 * (PI / 32.0).fsin()).abs() < 1e-9);
    let ub = s.get_part("u").expect("u").aabb();
    assert!(ub.max.z > 1.95 && ub.min.y > -0.11 && ub.max.y < 0.11, "arc stood up in XZ: {ub:?}");
    let _ = scalar(&s, "R");
}

#[test]
fn fillet_join_reverse_subdivide_smooth_and_pick() {
    let s = run(r#"
corner = fillet_path([(0,0),(2,0),(2,2)], 0.5, segs=32)
F = path_length(corner)
J = path_length(join_paths([(0,0),(1,0)], [(1,0),(1,1)], [(3,1),(4,1)]))
S = path_length(subdivide_path([(0,0,0),(3,0,0)], 2))
first = pick(reverse([(0,0,0),(1,0,0),(5,0,0)]), 0)
X = path_length([first, (5,3,0)])
Z = path_length(smooth_path([(0,0),(1,1),(2,0),(3,1)], 0.5, 4))
curve = [circle_path(1), rect_path(1, 1) | move(5, 0, 0)]
two = extrude2d(curve | offset_path(0.1), 0, 1)
"#);
    let arc = 32.0 * 2.0 * 0.5 * (PI / 128.0).fsin();
    assert!((scalar(&s, "F") - (3.0 + arc)).abs() < 1e-9);
    assert!((scalar(&s, "J") - 5.0).abs() < 1e-12);
    assert!((scalar(&s, "S") - 3.0).abs() < 1e-12);
    assert!((scalar(&s, "X") - 3.0).abs() < 1e-12, "pick(reverse(p), 0) is the old last point");
    assert!(scalar(&s, "Z") < 3.0 * 2f64.sqrt());
    let m = s.get_part("two").expect("two");
    assert_eq!(MeshInvariants::compute(m).components, 2, "a list of paths maps the op over each path");
    let c = 1.0 + 0.1 / (PI / 32.0).fcos();
    let expected = 0.5 * 32.0 * c * c * (2.0 * PI / 32.0).fsin() + 1.2 * 1.2;
    assert!((vol(&s, "two") - expected).abs() < 1e-9, "two {} vs {expected}", vol(&s, "two"));
}

#[test]
fn path_usage_errors() {
    assert!(err("x = circle_path(0)").contains("r must be > 0"));
    assert!(err("x = rect_path(2, 1, r=0.8)").contains("half the shorter side"));
    assert!(err("x = circle_path(1) | bevel(all, 0.1)").contains("the value piped in is a path"));
    assert!(err("x = trim([(0,0),(1,0)], 0.5, 0.2)").contains("start < end"));
    assert!(err("x = offset_path(rect_path(2,2), -1.5)").contains("flip over"));
    assert!(err("x = pick([1, 2], 5)").contains("out of range"));
    assert!(err("x = resample([(0,0),(1,0)])").contains("missing argument 'n'"));
    assert!(err("x = fillet_path([(0,0),(1,0),(2,0)] , 0.1, foo=1)").contains("unknown keyword argument 'foo'"));
}
