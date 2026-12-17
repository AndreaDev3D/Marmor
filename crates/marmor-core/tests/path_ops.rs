//! Curve primitives and path operations (parity backlog C3).

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::path::{
    arc_path, circle_path, fillet_path, is_closed, join_paths, offset_path, path_length, rect_path, resample,
    resample_length, reverse, smooth_path, spiral_path, star_path, subdivide_path, trim,
};
use std::f64::consts::PI;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn area_xy(p: &[Vec3]) -> f64 {
    p.windows(2).map(|w| w[0].x * w[1].y - w[1].x * w[0].y).sum::<f64>() * 0.5
}

#[test]
fn primitives_have_the_analytic_lengths() {
    let c = circle_path(2.0, 48).expect("circle");
    assert!(is_closed(&c) && c.len() == 49);
    assert!(close(path_length(&c), 2.0 * 48.0 * 2.0 * (PI / 48.0).fsin(), 1e-12));
    assert!(close(area_xy(&c), 0.5 * 48.0 * 4.0 * (2.0 * PI / 48.0).fsin(), 1e-12), "CCW");

    let a = arc_path(1.0, 0.0, 90.0, 16).expect("arc");
    assert!((a[0] - v(1.0, 0.0, 0.0)).len() < 1e-12 && (a[16] - v(0.0, 1.0, 0.0)).len() < 1e-12);
    assert!(close(path_length(&a), 16.0 * 2.0 * (PI / 64.0).fsin(), 1e-12));

    let s = spiral_path(1.0, 3.0, 2.0, 0.0, 32).expect("spiral");
    assert_eq!(s.len(), 65);
    assert!(close(s[0].len(), 1.0, 1e-12) && close(s[64].len(), 3.0, 1e-12));
    let helix = spiral_path(1.0, 1.0, 3.0, 6.0, 64).expect("helix");
    let exact = 3.0 * ((2.0 * PI).powi(2) + 4.0).sqrt();
    assert!(close(path_length(&helix), exact, exact * 2e-3), "helix length {}", path_length(&helix));
    assert!(close(helix[helix.len() - 1].z, 6.0, 1e-12));

    let st = star_path(5, 2.0, 1.0).expect("star");
    assert!(is_closed(&st) && st.len() == 11);
    for (i, p) in st[..10].iter().enumerate() {
        assert!(close(p.len(), if i % 2 == 0 { 2.0 } else { 1.0 }, 1e-12));
    }
    assert!(close(st[0].y, 2.0, 1e-12), "first tip on +Y");

    let r = rect_path(4.0, 2.0, 0.5, 8).expect("rect");
    let corners = 4.0 * 8.0 * 2.0 * 0.5 * (PI / 32.0).fsin();
    assert!(close(path_length(&r), 2.0 * (3.0 + 1.0) + corners, 1e-9), "rect length {}", path_length(&r));
    let sharp = rect_path(4.0, 2.0, 0.0, 8).expect("rect");
    assert!(sharp.len() == 5 && close(area_xy(&sharp), 8.0, 1e-12));
    let pill = rect_path(4.0, 2.0, 1.0, 8).expect("pill");
    assert!(close(area_xy(&pill), 2.0 * 2.0 + 0.5 * 32.0 * (2.0 * PI / 32.0).fsin(), 1e-9), "full-round sides");
}

#[test]
fn bad_primitive_arguments_are_refused() {
    assert!(circle_path(0.0, 8).unwrap_err().contains("r must be > 0"));
    assert!(circle_path(1.0, 2).unwrap_err().contains("segs"));
    assert!(arc_path(1.0, 10.0, 10.0, 8).unwrap_err().contains("non-zero"));
    assert!(rect_path(2.0, 1.0, 0.6, 4).unwrap_err().contains("half the shorter side"));
    assert!(star_path(1, 1.0, 0.5).unwrap_err().contains("points"));
}

#[test]
fn resample_trim_reverse_subdivide() {
    let line = vec![v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(10.0, 0.0, 0.0)];
    let r = resample(&line, 11).expect("resample");
    for (i, p) in r.iter().enumerate() {
        assert!((*p - v(i as f64, 0.0, 0.0)).len() < 1e-12);
    }
    let rl = resample_length(&line, 2.5).expect("resample length");
    assert_eq!(rl.len(), 5);
    let c = circle_path(1.0, 64).expect("circle");
    let rc = resample(&c, 10).expect("resample loop");
    assert!(is_closed(&rc) && rc.len() == 11, "a loop stays closed");

    let t = trim(&line, 0.2, 0.7).expect("trim");
    assert!(close(path_length(&t), 5.0, 1e-12) && close(t[0].x, 2.0, 1e-12) && close(t[t.len() - 1].x, 7.0, 1e-12));
    assert!(trim(&line, 0.7, 0.2).unwrap_err().contains("start < end"));

    let rev = reverse(&line);
    assert_eq!(rev[0], line[2]);

    let s = subdivide_path(&line, 3).expect("subdivide");
    assert_eq!(s.len(), 2 * 4 + 1);
    assert!(close(path_length(&s), 10.0, 1e-12));
}

#[test]
fn smoothing_keeps_open_ends_and_shrinks_a_loop() {
    let zig = vec![v(0.0, 0.0, 0.0), v(1.0, 1.0, 0.0), v(2.0, 0.0, 0.0), v(3.0, 1.0, 0.0)];
    let s = smooth_path(&zig, 0.5, 3).expect("smooth");
    assert_eq!(s[0], zig[0]);
    assert_eq!(s[3], zig[3]);
    assert!(path_length(&s) < path_length(&zig));
    let sq = rect_path(2.0, 2.0, 0.0, 1).expect("square");
    let ss = smooth_path(&sq, 0.5, 1).expect("smooth loop");
    // Each corner moves halfway to its neighbours' midpoint (the centre): half the size.
    assert!(is_closed(&ss) && close(area_xy(&ss), 1.0, 1e-12));
}

#[test]
fn fillet_rounds_corners_with_true_arcs() {
    let l = vec![v(0.0, 0.0, 0.0), v(2.0, 0.0, 0.0), v(2.0, 2.0, 0.0)];
    let (f, reduced) = fillet_path(&l, 0.5, 16).expect("fillet");
    assert_eq!(reduced, 0);
    let centre = v(1.5, 0.5, 0.0);
    let arc: Vec<&Vec3> = f.iter().filter(|p| p.x > 1.5 - 1e-12 && p.y < 0.5 + 1e-12).collect();
    assert_eq!(arc.len(), 17);
    for p in arc {
        assert!(close((*p - centre).len(), 0.5, 1e-12), "arc point {p:?}");
    }
    let expected = 2.0 * 1.5 + 16.0 * 2.0 * 0.5 * (PI / 64.0).fsin();
    assert!(close(path_length(&f), expected, 1e-12), "length {}", path_length(&f));

    // A radius too large for the segments is reduced to what fits, and reported.
    let (g, reduced) = fillet_path(&l, 5.0, 8).expect("fillet");
    assert_eq!(reduced, 1);
    assert!(close(g[0].x, 0.0, 1e-12) && close(g[g.len() - 1].y, 2.0, 1e-12));

    // A closed square: every corner rounded, still closed, area = square minus corner cut-offs.
    let sq = rect_path(2.0, 2.0, 0.0, 1).expect("square");
    let (fs, _) = fillet_path(&sq, 0.25, 64).expect("fillet loop");
    assert!(is_closed(&fs));
    let exact = 4.0 - (4.0 - PI) * 0.25 * 0.25;
    assert!(close(area_xy(&fs), exact, 1e-4), "area {}", area_xy(&fs));
}

#[test]
fn offset_moves_loops_outward_and_refuses_folds() {
    let sq = rect_path(2.0, 2.0, 0.0, 1).expect("square");
    let out = offset_path(&sq, 0.5).expect("offset");
    assert!(is_closed(&out) && close(area_xy(&out), 9.0, 1e-12), "area {}", area_xy(&out));
    let inn = offset_path(&reverse(&sq), -0.5).expect("inset");
    assert!(close(area_xy(&inn).abs(), 1.0, 1e-12), "winding does not matter: {}", area_xy(&inn));
    assert!(offset_path(&sq, -1.5).unwrap_err().contains("flip over"));

    let line = vec![v(0.0, 0.0, 1.0), v(4.0, 0.0, 1.0)];
    let left = offset_path(&line, 0.3).expect("offset line");
    assert!((left[0] - v(0.0, 0.3, 1.0)).len() < 1e-12, "left of the direction, z kept");

    let c = circle_path(1.0, 64).expect("circle");
    let big = offset_path(&c, 0.5).expect("offset circle");
    // Edges move out by d, so the circumradius grows by d / cos(pi / n).
    assert!(close(path_length(&big) / path_length(&c), 1.0 + 0.5 / (PI / 64.0).fcos(), 1e-9));
}

#[test]
fn join_merges_shared_ends() {
    let a = vec![v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0)];
    let b = vec![v(1.0, 0.0, 0.0), v(1.0, 1.0, 0.0)];
    let c = vec![v(3.0, 1.0, 0.0), v(4.0, 1.0, 0.0)];
    let j = join_paths(&[a, b, c]).expect("join");
    assert_eq!(j.len(), 5, "shared point kept once, gap bridged by a segment");
    assert!(close(path_length(&j), 1.0 + 1.0 + 2.0 + 1.0, 1e-12));
}
