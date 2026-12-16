//! `make_loft_exact`: ruled loft that keeps each section's vertices (sharp corners, warped faces OK).

use marmor_core::invariants::MeshInvariants;
use marmor_core::primitives::{make_loft, make_loft_exact};

fn rect(w: f64, h: f64) -> Vec<(f64, f64)> {
    vec![(-w, -h), (w, -h), (w, h), (-w, h)]
}

#[test]
fn frustum_keeps_corners_and_volume() {
    // square 2x2 at z=0 tapering to 1x1 at z=1: V = h/3 (A1 + A2 + sqrt(A1 A2)) = (4 + 1 + 2) / 3
    let m = make_loft_exact(&[(0.0, rect(1.0, 1.0)), (1.0, rect(0.5, 0.5))], 1).expect("loft");
    assert_eq!(m.verts.len(), 8, "no resampling: 4 + 4 vertices");
    let inv = MeshInvariants::compute(&m);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    assert!((m.signed_volume() - 7.0 / 3.0).abs() < 1e-9, "volume {}", m.signed_volume());
    // the corners are exact (the resampled loft cuts them unless a sample lands on them)
    assert!(m.verts.iter().any(|v| (v.x - 1.0).abs() < 1e-12 && (v.y - 1.0).abs() < 1e-12 && v.z == 0.0));
}

#[test]
fn warped_sides_split_into_triangles_and_stay_closed() {
    // a roof whose ridge twists between the sections: the side quads are not planar
    let a = vec![(-2.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.5, 2.0), (-0.5, 2.0), (-2.0, 1.0)];
    let b = vec![(-2.0, 0.0), (2.0, 0.0), (2.0, 0.2), (0.9, 2.5), (-0.9, 2.5), (-2.0, 0.2)];
    let m = make_loft_exact(&[(0.0, a.clone()), (3.0, b), (5.0, a)], 2).expect("loft");
    assert_eq!(m.verts.len(), 18);
    let inv = MeshInvariants::compute(&m);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    assert!(m.signed_volume() > 0.0);
    assert!(m.faces.iter().any(|f| f.verts.len() == 3), "warped quads are triangulated");
}

#[test]
fn clockwise_sections_keep_their_correspondence() {
    let ccw = rect(1.0, 0.5);
    let cw: Vec<_> = ccw.iter().rev().copied().collect();
    let m = make_loft_exact(&[(0.0, cw.clone()), (2.0, cw)], 3).expect("loft");
    let inv = MeshInvariants::compute(&m);
    assert!(inv.watertight, "{inv:?}");
    assert!((m.signed_volume() - 4.0).abs() < 1e-9);
}

#[test]
fn bad_sections_are_rejected() {
    let tri = vec![(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)];
    let err = make_loft_exact(&[(0.0, tri.clone()), (1.0, rect(1.0, 1.0))], 1).unwrap_err();
    assert!(err.contains("same number of points"), "{err}");
    let err = make_loft_exact(&[(1.0, tri.clone()), (1.0, tri.clone())], 1).unwrap_err();
    assert!(err.contains("same z"), "{err}");
    assert!(make_loft_exact(&[(0.0, tri)], 1).is_err());
}

#[test]
fn default_loft_still_resamples() {
    let m = make_loft(&[(0.0, rect(1.0, 1.0)), (1.0, rect(0.5, 0.5))], 24, 1).expect("loft");
    assert_eq!(m.verts.len(), 48);
}
