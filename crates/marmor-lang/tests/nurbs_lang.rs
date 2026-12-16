//! NURBS knot modes, cyclic curves and surface presets in Marmor-Pipe (parity backlog C4).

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

#[test]
fn knot_modes_and_cyclic_curves() {
    let s = run(r#"
net = [(0,0,0), (1,2,0), (2,0,0), (3,2,0), (4,0,0), (5,2,0), (6,0,0)]
a = path_length(nurbs(net, segs=60))
b = path_length(nurbs(net, segs=60, knots="endpoint"))
u = path_length(nurbs(net, segs=60, knots="uniform"))
z = path_length(nurbs(net, segs=60, knots="bezier"))
_ring = nurbs([(1,0), (0,1), (-1,0), (0,-1)], cyclic=true, segs=64)
ring = extrude2d(_ring, 0, 1)
"#);
    let g = |k: &str| s.get_scalar(k).expect("scalar");
    // knots="endpoint" is the default clamped curve.
    assert!((g("a") - g("b")).abs() < 1e-9, "{} vs {}", g("a"), g("b"));
    // Uniform knots stop short of the end points: a shorter curve.
    assert!(g("u") < g("a") - 0.5, "uniform {} vs {}", g("u"), g("a"));
    assert!(g("z") > 0.0);
    // The cyclic cubic through a unit diamond lies between radius 0.5 and 2/3.
    let i = MeshInvariants::compute(s.get_part("ring").expect("ring"));
    assert!(i.is_valid_solid(), "{i:?}");
    assert!(i.volume > PI * 0.25 && i.volume < PI * 4.0 / 9.0, "ring {}", i.volume);
}

#[test]
fn nurbs_presets_build_exact_shapes() {
    let s = run(r#"
ball = nurbs_sphere(1, segs=32)
donut = nurbs_torus(2, 0.5, segs=32, at=(5,0,0))
tube_s = nurbs_cylinder(1, 2, segs=24)
hoop = tube(nurbs_circle(3, segs=48), r=0.1)
"#);
    let ball = s.get_part("ball").expect("ball");
    let i = MeshInvariants::compute(ball);
    assert!(i.is_valid_solid(), "{i:?}");
    assert!(ball.verts.iter().all(|p| (p.len() - 1.0).abs() < 1e-12));
    let i = MeshInvariants::compute(s.get_part("donut").expect("donut"));
    assert!(i.is_valid_solid() && i.genus == 1, "{i:?}");
    let bb = s.get_part("donut").expect("donut").aabb();
    assert!((bb.min.x - 2.5).abs() < 1e-9 && (bb.max.x - 7.5).abs() < 1e-9, "donut {bb:?}");
    let i = MeshInvariants::compute(s.get_part("tube_s").expect("tube_s"));
    assert!(i.is_valid_surface() && i.boundary_loops == 2, "{i:?}");
    let i = MeshInvariants::compute(s.get_part("hoop").expect("hoop"));
    assert!(i.is_valid_solid() && i.genus == 1, "{i:?}");
}

#[test]
fn nurbs_usage_errors() {
    let e = err("x = nurbs([(0,0,0),(1,1,0),(2,0,0),(3,1,0),(4,0,0)], knots=\"bezier\")\n");
    assert!(e.contains("1 + 3*k"), "{e}");
    let e = err("x = nurbs([(0,0,0),(1,1,0),(2,0,0)], knots=\"open\")\n");
    assert!(e.contains("unknown knot mode"), "{e}");
    let e = err("x = nurbs_torus(1, 2)\n");
    assert!(e.contains("smaller than R"), "{e}");
    let e = err("x = nurbs_sphere(0)\n");
    assert!(e.contains("must be > 0"), "{e}");
}
