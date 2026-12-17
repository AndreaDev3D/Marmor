//! NURBS knot modes, cyclic curves and surface presets (parity backlog C4).

use marmor_core::fmath::Fmath;
use marmor_core::curves::eval_nurbs_3d;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::nurbs::{eval_nurbs_curve, make_nurbs_cylinder, make_nurbs_sphere, make_nurbs_torus, nurbs_circle_path, KnotMode};
use marmor_core::path::is_closed;
use std::f64::consts::PI;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn net() -> Vec<Vec3> {
    vec![v(0.0, 0.0, 0.0), v(1.0, 2.0, 0.0), v(3.0, 2.0, 1.0), v(4.0, 0.0, 0.0), v(6.0, 1.0, 0.0)]
}

#[test]
fn endpoint_mode_matches_the_clamped_curve() {
    let a = eval_nurbs_curve(&net(), None, 3, 40, false, KnotMode::Endpoint).expect("curve");
    let b = eval_nurbs_3d(&net(), None, 3, 40).expect("curve");
    assert_eq!(a.len(), b.len());
    for (p, q) in a.iter().zip(&b) {
        assert!((*p - *q).len() < 1e-9, "{p:?} vs {q:?}");
    }
}

#[test]
fn uniform_mode_starts_inside_the_net() {
    let c = net();
    let a = eval_nurbs_curve(&c, None, 3, 40, false, KnotMode::Uniform).expect("curve");
    // A uniform cubic B-spline starts at (P0 + 4 P1 + P2) / 6.
    let start = (c[0] + c[1] * 4.0 + c[2]) / 6.0;
    assert!((a[0] - start).len() < 1e-12, "{:?} vs {start:?}", a[0]);
    let end = (c[2] + c[3] * 4.0 + c[4]) / 6.0;
    assert!((a[40] - end).len() < 1e-12);
}

#[test]
fn bezier_mode_passes_through_every_third_point() {
    let c: Vec<Vec3> = (0..7).map(|i| v(i as f64, ((i * 7) % 3) as f64, 0.0)).collect();
    let a = eval_nurbs_curve(&c, None, 3, 40, false, KnotMode::Bezier).expect("curve");
    // Two cubic Bezier segments: the middle sample is the shared point P3.
    assert!((a[20] - c[3]).len() < 1e-12, "{:?}", a[20]);
    assert!((a[0] - c[0]).len() < 1e-12 && (a[40] - c[6]).len() < 1e-12);
    // First segment midpoint = Bezier at t = 0.5.
    let mid = (c[0] + c[1] * 3.0 + c[2] * 3.0 + c[3]) / 8.0;
    assert!((a[10] - mid).len() < 1e-12);
    assert!(eval_nurbs_curve(&c[..6], None, 3, 40, false, KnotMode::Bezier).is_err());
}

#[test]
fn cyclic_curve_is_closed_and_symmetric() {
    // A square net, cyclic cubic: a closed curve with 4-fold symmetry, at (2/3) of the way
    // from the centre to each net point at the knots.
    let sq = vec![v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(-1.0, 0.0, 0.0), v(0.0, -1.0, 0.0)];
    let a = eval_nurbs_curve(&sq, None, 3, 32, true, KnotMode::Endpoint).expect("curve");
    assert_eq!(a.len(), 33);
    assert!(is_closed(&a));
    // At a knot: (P_{i-1} + 4 P_i + P_{i+1}) / 6 = 2/3 P_i.
    let r0 = a.iter().take(32).map(|p| p.len()).fold(f64::INFINITY, f64::fmin);
    let r1 = a.iter().take(32).map(|p| p.len()).fold(0.0, f64::fmax);
    assert!((r1 - 2.0 / 3.0).abs() < 1e-12, "max radius {r1}");
    assert!(r0 > 0.5 && r0 < r1);
    for k in 0..32 {
        let p = a[k];
        let q = a[(k + 8) % 32];
        assert!((v(-p.y, p.x, 0.0) - q).len() < 1e-12, "not 4-fold symmetric at {k}");
    }
}

#[test]
fn nurbs_circle_is_exact() {
    let c = nurbs_circle_path(2.0, 24).expect("circle");
    assert_eq!(c.len(), 25);
    assert!(is_closed(&c));
    assert!(c.iter().all(|p| (p.len() - 2.0).abs() < 1e-12 && p.z == 0.0));
}

#[test]
fn surface_presets_are_exact_and_valid() {
    let s = make_nurbs_sphere(1.5, 32, 1).expect("sphere");
    let i = MeshInvariants::compute(&s);
    assert!(i.is_valid_solid(), "{i:?}");
    assert_eq!(i.genus, 0);
    assert!(s.verts.iter().all(|p| (p.len() - 1.5).abs() < 1e-12));
    let ball = 4.0 / 3.0 * PI * 1.5f64.powi(3);
    assert!(i.volume < ball && i.volume > 0.97 * ball, "sphere {}", i.volume);

    let t = make_nurbs_torus(2.0, 0.5, 32, 1).expect("torus");
    let i = MeshInvariants::compute(&t);
    assert!(i.is_valid_solid(), "{i:?}");
    assert_eq!(i.genus, 1);
    for p in &t.verts {
        let d = ((p.x * p.x + p.y * p.y).sqrt() - 2.0).fhypot(p.z);
        assert!((d - 0.5).abs() < 1e-12);
    }
    let torus = 2.0 * PI * PI * 2.0 * 0.25;
    assert!(i.volume < torus && i.volume > 0.95 * torus, "torus {}", i.volume);

    let c = make_nurbs_cylinder(1.0, 3.0, 24, 1).expect("cylinder");
    let i = MeshInvariants::compute(&c);
    assert!(i.is_valid_surface(), "{i:?}");
    assert_eq!(i.boundary_loops, 2);
    // Sides are chords of the exact circle (spaced by the NURBS parameter, as in Blender).
    let ring: Vec<Vec3> = c.verts.iter().copied().filter(|p| (p.z - 1.5).abs() < 1e-12).collect();
    assert_eq!(ring.len(), 24);
    let side = 2.0 * PI * 3.0;
    assert!(i.surface_area < side && i.surface_area > 0.98 * side, "cylinder area {}", i.surface_area);

    assert!(make_nurbs_torus(1.0, 1.0, 32, 1).is_err());
    assert!(make_nurbs_sphere(-1.0, 32, 1).is_err());
}
