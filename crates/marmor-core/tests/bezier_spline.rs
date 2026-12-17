//! Bezier splines with handles (parity backlog C1): handle types, cyclic splines, evaluation.

use marmor_core::fmath::Fmath;
use marmor_core::curves::eval_bezier_3d;
use marmor_core::math::Vec3;
use marmor_core::path::{bezier_handles, eval_bezier_spline, is_closed, path_length, BezierKnot, HandleType};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

#[test]
fn two_free_knots_are_one_cubic_bezier() {
    let a = BezierKnot::free(v(0.0, 0.0, 0.0), v(-1.0, 0.0, 0.0), v(1.0, 2.0, 0.0));
    let b = BezierKnot::free(v(4.0, 0.0, 1.0), v(3.0, 2.0, 1.0), v(5.0, 0.0, 1.0));
    let path = eval_bezier_spline(&[a, b], false, 16).expect("spline");
    let reference = eval_bezier_3d(&[a.p, v(1.0, 2.0, 0.0), v(3.0, 2.0, 1.0), b.p], 16).expect("bezier");
    assert_eq!(path.len(), 17);
    for (p, q) in path.iter().zip(&reference) {
        assert!((*p - *q).len() < 1e-12, "{p:?} vs {q:?}");
    }
}

#[test]
fn vector_handles_give_straight_segments() {
    let pts = [v(0.0, 0.0, 0.0), v(3.0, 0.0, 0.0), v(3.0, 4.0, 0.0), v(0.0, 4.0, 2.0)];
    let knots: Vec<BezierKnot> = pts
        .iter()
        .map(|&p| BezierKnot { p, left: None, right: None, left_type: HandleType::Vector, right_type: HandleType::Vector })
        .collect();
    let path = eval_bezier_spline(&knots, false, 8).expect("spline");
    let polyline = 3.0 + 4.0 + (9.0f64 + 4.0).sqrt();
    assert!((path_length(&path) - polyline).abs() < 1e-9, "length {}", path_length(&path));
    // Vector handles sit a third of the way to the neighbour knot.
    let h = bezier_handles(&knots, false).expect("handles");
    assert!((h[1].0 - v(2.0, 0.0, 0.0)).len() < 1e-12 && (h[1].1 - v(3.0, 4.0 / 3.0, 0.0)).len() < 1e-12);
}

#[test]
fn auto_handles_make_a_near_circle_and_close_cyclic_splines() {
    let knots: Vec<BezierKnot> = (0..4)
        .map(|i| {
            let a = std::f64::consts::FRAC_PI_2 * i as f64;
            BezierKnot::auto(v(2.0 * a.fcos(), 2.0 * a.fsin(), 0.0))
        })
        .collect();
    let path = eval_bezier_spline(&knots, true, 24).expect("spline");
    assert!(is_closed(&path), "cyclic spline repeats its first point");
    assert_eq!(path.len(), 4 * 24 + 1);
    // Blender's 2.5614 factor gives handle length 0.5521 r (ideal circle 0.5523 r).
    let h = bezier_handles(&knots, true).expect("handles");
    assert!(((h[0].1 - knots[0].p).len() / 2.0 - 0.5521).abs() < 1e-3);
    for p in &path {
        assert!((p.len() - 2.0).abs() < 2.0 * 3e-4, "radius {}", p.len());
    }
    let circumference = 2.0 * std::f64::consts::PI * 2.0;
    assert!((path_length(&path) - circumference).abs() < 0.01, "length {}", path_length(&path));
}

#[test]
fn open_ends_use_a_mirrored_neighbour() {
    let knots = [BezierKnot::auto(v(0.0, 0.0, 0.0)), BezierKnot::auto(v(2.0, 0.0, 0.0))];
    let h = bezier_handles(&knots, false).expect("handles");
    // Straight two-knot auto spline: handles on the chord, 2 / 5.1228 of its length.
    assert!((h[0].1 - v(4.0 / 5.1228, 0.0, 0.0)).len() < 1e-9, "{:?}", h[0].1);
    assert!((h[1].0 - v(2.0 - 4.0 / 5.1228, 0.0, 0.0)).len() < 1e-9, "{:?}", h[1].0);
    let path = eval_bezier_spline(&knots, false, 10).expect("spline");
    assert!(path.iter().all(|p| p.y.abs() < 1e-12 && p.z.abs() < 1e-12));
    assert!((path_length(&path) - 2.0).abs() < 1e-12);
}

#[test]
fn aligned_handles_line_up_and_keep_their_lengths() {
    let p = v(1.0, 1.0, 0.0);
    let k = BezierKnot {
        p,
        left: Some(v(0.0, 1.0, 0.0)),
        right: Some(v(1.0, 3.0, 0.0)),
        left_type: HandleType::Aligned,
        right_type: HandleType::Aligned,
    };
    let knots = [BezierKnot::auto(v(0.0, 0.0, 0.0)), k, BezierKnot::auto(v(2.0, 0.0, 0.0))];
    let h = bezier_handles(&knots, false).expect("handles");
    let (l, r) = (h[1].0 - p, h[1].1 - p);
    assert!((l.len() - 1.0).abs() < 1e-12 && (r.len() - 2.0).abs() < 1e-12, "lengths kept");
    assert!(l.cross(r).len() < 1e-12 && l.dot(r) < 0.0, "collinear and opposite");
    // One aligned handle turns to face away from the free one.
    let k2 = BezierKnot { left_type: HandleType::Free, ..k };
    let h2 = bezier_handles(&[knots[0], k2, knots[2]], false).expect("handles");
    let r2 = h2[1].1 - p;
    assert!((r2 - v(2.0, 0.0, 0.0)).len() < 1e-12, "{r2:?}");
}

#[test]
fn bad_input_is_refused_with_a_reason() {
    assert!(eval_bezier_spline(&[BezierKnot::auto(Vec3::ZERO)], false, 12).unwrap_err().contains("at least 2 knots"));
    let free_without_handles =
        BezierKnot { p: Vec3::ZERO, left: None, right: None, left_type: HandleType::Free, right_type: HandleType::Free };
    let err = eval_bezier_spline(&[free_without_handles, BezierKnot::auto(Vec3::X)], false, 12).unwrap_err();
    assert!(err.contains("free left handle"), "{err}");
    let nan = BezierKnot::auto(v(f64::NAN, 0.0, 0.0));
    assert!(eval_bezier_spline(&[nan, BezierKnot::auto(Vec3::X)], false, 12).unwrap_err().contains("not finite"));
    assert!(eval_bezier_spline(&[BezierKnot::auto(Vec3::X), BezierKnot::auto(Vec3::X)], false, 12).is_err());
}
