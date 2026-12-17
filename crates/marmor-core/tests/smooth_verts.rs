//! `mesh_tools::smooth_verts`: Blender's Smooth modifier (edge-midpoint relaxation).

use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::mesh_tools::{smooth_verts, subdivide, MAX_SMOOTH_ITERATIONS};
use marmor_core::primitives::{make_box, make_icosphere};

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0, "{inv:?}");
    assert_eq!(inv.components, 1);
    assert!(inv.signed_volume > 0.0);
    assert!(!has_self_intersections(m));
}

#[test]
fn a_cube_corner_moves_to_its_edge_midpoint_average() {
    // Each corner of a unit cube has three edge midpoints averaging to 2/3 of the corner.
    let b = make_box(1.0, 1.0, 1.0, 1);
    let m = smooth_verts(&b, 1.0, 1).unwrap();
    assert_solid(&m);
    assert!((m.signed_volume() - 8.0 / 27.0).abs() < 1e-12, "{}", m.signed_volume());
    // factor 0.5: 5/6 per pass, twice.
    let m = smooth_verts(&b, 0.5, 2).unwrap();
    assert!((m.signed_volume() - (25.0f64 / 36.0).powi(3)).abs() < 1e-12);
    assert_eq!(m.faces.len(), 6, "a cube stays planar: no triangulation");
    assert_eq!(smooth_verts(&b, 0.5, 0).unwrap().verts, b.verts);
}

#[test]
fn a_subdivided_box_rounds_and_stays_a_solid() {
    let b = subdivide(&make_box(2.0, 1.0, 0.6, 1), 3, 1_000_000, 2).unwrap();
    let m = smooth_verts(&b, 0.8, 10).unwrap();
    assert_solid(&m);
    let (v0, v1) = (b.signed_volume(), m.signed_volume());
    assert!(v1 < v0 && v1 > 0.7 * v0, "{v0} -> {v1}");
    // The corners pull in most: the corner vertex is now well inside its old place.
    let far = m.verts.iter().map(|v| v.len()).fold(0.0f64, f64::fmax);
    assert!(far < (1.0f64 + 0.25 + 0.09).sqrt() - 0.05, "{far}");
    // Bent quads stay quads, as in Blender (they used to become triangles).
    assert_eq!(m.faces.len(), b.faces.len());
    assert!(m.faces.iter().all(|f| f.verts.len() == 4));
    assert!(m.faces.iter().all(|f| !f.tags.is_empty()), "tags carried over");
    // An icosphere only shrinks, keeping its round shape (valence-5 and valence-6 vertices
    // shrink slightly differently).
    let s = make_icosphere(1.0, 3, 1);
    let m = smooth_verts(&s, 0.5, 5).unwrap();
    assert_solid(&m);
    let d: Vec<f64> = m.verts.iter().map(|v| v.len()).collect();
    let (lo, hi) = d.iter().fold((f64::MAX, 0.0f64), |(l, h), x| (l.fmin(*x), h.fmax(*x)));
    assert!(hi < 0.96 && lo > 0.93 && hi - lo < 0.02, "{lo} {hi}");
}

#[test]
fn folding_and_bad_input_are_refused() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    let err = smooth_verts(&b, 10.0, 1).unwrap_err();
    assert!(err.contains("inside out"), "{err}");
    assert!(smooth_verts(&b, f64::INFINITY, 1).unwrap_err().contains("finite"));
    assert!(smooth_verts(&b, 0.5, MAX_SMOOTH_ITERATIONS + 1).unwrap_err().contains("iterations"));
}
