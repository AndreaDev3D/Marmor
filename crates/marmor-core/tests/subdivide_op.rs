//! `mesh_tools::subdivide`: flat midpoint subdivision (Blender Subdivide / Simple subsurf).

use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::mesh_tools::subdivide;
use marmor_core::primitives::{make_box, make_cylinder, make_extrude_2d};

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0, "{inv:?}");
    assert_eq!(inv.components, 1);
    assert!(!has_self_intersections(m));
}

#[test]
fn box_levels_follow_the_quad_grid_counts() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    for (n, verts, faces) in [(1, 26, 24), (2, 98, 96), (3, 386, 384)] {
        let m = subdivide(&b, n, 1_000_000, 2).unwrap();
        assert_eq!((m.verts.len(), m.faces.len()), (verts, faces), "level {n}");
        assert!(m.faces.iter().all(|f| f.verts.len() == 4));
        assert!((m.signed_volume() - 1.0).abs() < 1e-12, "flat: no vertex moves");
        assert_eq!(m.aabb().size(), b.aabb().size());
        assert_eq!(m.faces.iter().filter(|f| f.has_tag("top")).count(), 4usize.pow(n as u32));
        assert_solid(&m);
    }
}

#[test]
fn ngons_triangles_and_concave_faces() {
    // Octagon caps stay whole as 16-gons (Blender's Subdivide); side quads -> 4 each.
    let c = make_cylinder(1.0, 1.0, 8, 1);
    let m = subdivide(&c, 1, 1_000_000, 2).unwrap();
    assert_eq!(m.faces.len(), 8 * 4 + 2);
    assert_eq!(m.faces.iter().filter(|f| f.verts.len() == 16).count(), 2);
    assert!((m.signed_volume() - c.signed_volume()).abs() < 1e-12);
    assert_solid(&m);
    // Concave L caps (hexagons) stay whole as 12-gons too.
    let l = make_extrude_2d(&[(0.0, 0.0), (2.0, 0.0), (2.0, 0.5), (0.5, 0.5), (0.5, 2.0), (0.0, 2.0)], 0.0, 1.0, 1).unwrap();
    let m = subdivide(&l, 1, 1_000_000, 2).unwrap();
    assert_eq!(m.faces.len(), 6 * 4 + 2);
    assert!((m.signed_volume() - 1.75).abs() < 1e-12);
    assert_solid(&m);
}

#[test]
fn budget_and_range_errors() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    assert_eq!(subdivide(&b, 0, 10, 2).unwrap().faces.len(), 6);
    let err = subdivide(&b, 3, 100, 2).expect_err("budget");
    assert!(err.contains("face budget"), "{err}");
    let err = subdivide(&b, 7, usize::MAX, 2).expect_err("range");
    assert!(err.contains("0..=6"), "{err}");
}
