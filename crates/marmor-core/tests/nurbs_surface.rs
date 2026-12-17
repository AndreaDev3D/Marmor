//! Tensor-product NURBS surfaces: `eval_nurbs_surface` (+ `make_sheet` to make a solid of the patch).

use marmor_core::fmath::Fmath;
use marmor_core::curves::eval_nurbs_surface;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::primitives::make_sheet;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).len() < 1e-9
}

/// 4x4 net over [0,3]^2 with a raised middle (a hood-like bump).
fn bump_net() -> Vec<Vec<Vec3>> {
    (0..4)
        .map(|r| (0..4).map(|c| v(c as f64, r as f64, if (1..3).contains(&r) && (1..3).contains(&c) { 1.0 } else { 0.0 })).collect())
        .collect()
}

#[test]
fn clamped_patch_interpolates_its_corners_and_border() {
    let net = bump_net();
    let g = eval_nurbs_surface(&net, None, (3, 3), (12, 10), false).expect("surface");
    assert_eq!(g.len(), 11, "segs_v + 1 rows");
    assert!(g.iter().all(|row| row.len() == 13), "segs_u + 1 columns");
    assert!(close(g[0][0], net[0][0]) && close(g[0][12], net[0][3]));
    assert!(close(g[10][0], net[3][0]) && close(g[10][12], net[3][3]));
    // the border rows of the net are flat (z = 0), so is the surface's border
    assert!(g[0].iter().chain(g[10].iter()).all(|p| p.z.abs() < 1e-12));
    // the middle rises but stays inside the net's convex hull
    let mid = g[5][6];
    assert!(mid.z > 0.3 && mid.z < 1.0, "mid {mid:?}");
}

#[test]
fn weights_make_an_exact_quarter_cylinder() {
    // rational quadratic arc in u (weights 1, sqrt(2)/2, 1), straight in v
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let net = vec![
        vec![v(1.0, 0.0, 0.0), v(1.0, 1.0, 0.0), v(0.0, 1.0, 0.0)],
        vec![v(1.0, 0.0, 2.0), v(1.0, 1.0, 2.0), v(0.0, 1.0, 2.0)],
    ];
    let weights = vec![vec![1.0, w, 1.0], vec![1.0, w, 1.0]];
    let g = eval_nurbs_surface(&net, Some(&weights), (2, 1), (16, 4), false).expect("surface");
    for row in &g {
        for p in row {
            assert!((p.x.fhypot(p.y) - 1.0).abs() < 1e-12, "off the unit cylinder: {p:?}");
        }
    }
    // a non-rational net of the same points is not round
    let plain = eval_nurbs_surface(&net, None, (2, 1), (16, 4), false).expect("surface");
    assert!(plain[0].iter().any(|p| (p.x.fhypot(p.y) - 1.0).abs() > 1e-3));
}

#[test]
fn closed_rows_are_periodic_loops_without_a_seam() {
    // 8 control points on a square-ish ring, extruded in z
    let ring: Vec<(f64, f64)> = (0..8).map(|i| {
        let a = std::f64::consts::TAU * i as f64 / 8.0;
        (2.0 * a.fcos(), 2.0 * a.fsin())
    }).collect();
    let net: Vec<Vec<Vec3>> = [0.0, 1.0, 2.0].iter().map(|&z| ring.iter().map(|&(x, y)| v(x, y, z)).collect()).collect();
    let g = eval_nurbs_surface(&net, None, (3, 2), (32, 6), true).expect("surface");
    assert!(g.iter().all(|row| row.len() == 32), "closed rows do not repeat the seam sample");
    // symmetric control ring -> every sample at the same radius phase repeats every 4 samples (8-fold symmetry)
    let r: Vec<f64> = g[3].iter().map(|p| p.x.fhypot(p.y)).collect();
    for i in 0..32 {
        assert!((r[i] - r[(i + 4) % 32]).abs() < 1e-9, "not periodic at {i}");
        assert!(r[i] > 1.6 && r[i] < 2.0, "radius {}", r[i]);
    }
    // the seam step equals the regular step: no kink between the last and first sample
    let step = |a: Vec3, b: Vec3| (a - b).len();
    assert!((step(g[3][31], g[3][0]) - step(g[3][0], g[3][1])).abs() < 1e-9);
}

#[test]
fn thickened_patch_is_a_watertight_solid() {
    let g = eval_nurbs_surface(&bump_net(), None, (3, 3), (16, 16), false).expect("surface");
    let m = make_sheet(&g, 0.05, false, 1).expect("sheet");
    let inv = MeshInvariants::compute(&m);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    assert!(m.signed_volume() > 0.0);
}

#[test]
fn bad_nets_are_rejected() {
    let ragged = vec![vec![v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0)], vec![v(0.0, 1.0, 0.0)]];
    assert!(eval_nurbs_surface(&ragged, None, (1, 1), (4, 4), false).unwrap_err().contains("expected 2"));
    let net = bump_net();
    let bad_w = vec![vec![1.0; 4]; 3];
    assert!(eval_nurbs_surface(&net, Some(&bad_w), (3, 3), (4, 4), false).unwrap_err().contains("shape"));
    let neg_w = vec![vec![1.0, 1.0, -1.0, 1.0]; 4];
    assert!(eval_nurbs_surface(&net, Some(&neg_w), (3, 3), (4, 4), false).unwrap_err().contains("> 0"));
    assert!(eval_nurbs_surface(&net[..1], None, (3, 3), (4, 4), false).is_err());
}
