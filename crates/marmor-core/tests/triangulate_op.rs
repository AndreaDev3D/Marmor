//! `mesh_tools::triangulate`: every face to triangles, concave faces respected.

use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::mesh_tools::triangulate;
use marmor_core::primitives::{make_box, make_cylinder, make_extrude_2d};

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0, "{inv:?}");
    assert!(!has_self_intersections(m));
}

#[test]
fn box_becomes_twelve_triangles_with_tags_and_volume() {
    let b = make_box(1.0, 2.0, 3.0, 1);
    let t = triangulate(&b, 4).unwrap();
    assert_eq!(t.faces.len(), 12);
    assert!(t.faces.iter().all(|f| f.verts.len() == 3));
    assert_eq!(t.verts, b.verts, "vertices are untouched");
    assert_eq!(t.faces.iter().filter(|f| f.has_tag("top")).count(), 2);
    assert!((t.signed_volume() - 6.0).abs() < 1e-12);
    assert_solid(&t);
}

#[test]
fn concave_caps_are_ear_clipped_inside_their_outline() {
    // L-shaped prism: its two caps are concave hexagons.
    let l = make_extrude_2d(&[(0.0, 0.0), (2.0, 0.0), (2.0, 0.5), (0.5, 0.5), (0.5, 2.0), (0.0, 2.0)], 0.0, 1.0, 1).unwrap();
    let t = triangulate(&l, 4).unwrap();
    // 6 side quads -> 12, two hexagonal caps -> 4 each.
    assert_eq!(t.faces.len(), 20);
    assert_solid(&t);
    assert!((t.signed_volume() - l.signed_volume()).abs() < 1e-12);
    // A triangle reaching across the notch would have its centroid outside the L.
    for f in t.faces.iter().filter(|f| f.has_tag("top") || f.has_tag("bottom")) {
        let c = (t.verts[f.verts[0]] + t.verts[f.verts[1]] + t.verts[f.verts[2]]) / 3.0;
        assert!(!(c.x > 0.5 && c.y > 0.5), "triangle centroid {c:?} lies in the notch");
        let n = (t.verts[f.verts[1]] - t.verts[f.verts[0]]).cross(t.verts[f.verts[2]] - t.verts[f.verts[0]]);
        assert!(n.z.abs() > 1e-12, "no zero-area slivers");
    }
}

#[test]
fn min_verts_leaves_smaller_faces_alone() {
    let c = make_cylinder(1.0, 1.0, 8, 1);
    let t = triangulate(&c, 5).unwrap();
    // 8 side quads kept, two octagon caps -> 6 triangles each.
    assert_eq!(t.faces.iter().filter(|f| f.verts.len() == 4).count(), 8);
    assert_eq!(t.faces.len(), 8 + 12);
    assert_solid(&t);
    assert!(triangulate(&c, 3).is_err());
}
