//! 3D convex hull of a mesh or point list.

use marmor_core::boolean::has_self_intersections;
use marmor_core::hull::{convex_hull, convex_hull_ex, convex_hull_points};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_extrude_2d, make_icosphere, make_torus};

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0, "{inv:?}");
    assert_eq!((inv.components, inv.genus), (1, 0));
    assert!(inv.signed_volume > 0.0);
    assert!(!has_self_intersections(m));
}

/// Every point lies on or behind every hull face plane, and every face is convex.
fn assert_contains(hull: &PolyMesh, pts: &[Vec3]) {
    for fi in 0..hull.faces.len() {
        let n = hull.face_normal(fi);
        let p0 = hull.verts[hull.faces[fi].verts[0]];
        for p in pts {
            assert!((*p - p0).dot(n) <= 1e-9, "point {p:?} outside face {fi}");
        }
        let fv = &hull.faces[fi].verts;
        let k = fv.len();
        for i in 0..k {
            let (a, b, c) = (hull.verts[fv[i]], hull.verts[fv[(i + 1) % k]], hull.verts[fv[(i + 2) % k]]);
            assert!((b - a).cross(c - b).dot(n) >= -1e-12, "face {fi} is not convex");
        }
    }
}

#[test]
fn box_hull_is_the_box_with_quads_joined() {
    let b = make_box(1.0, 2.0, 3.0, 1);
    let h = convex_hull(&b, 2).unwrap();
    assert_eq!((h.verts.len(), h.faces.len()), (8, 6));
    assert!(h.faces.iter().all(|f| f.verts.len() == 4 && f.has_tag("hull")));
    assert!((h.signed_volume() - 6.0).abs() < 1e-12);
    assert_solid(&h);
}

#[test]
fn concave_l_prism_fills_its_notch() {
    let l = make_extrude_2d(&[(0.0, 0.0), (2.0, 0.0), (2.0, 0.5), (0.5, 0.5), (0.5, 2.0), (0.0, 2.0)], 0.0, 1.0, 1).unwrap();
    let h = convex_hull(&l, 2).unwrap();
    // Pentagon (0,0) (2,0) (2,0.5) (0.5,2) (0,2): area 4 - 1.5^2/2; the inner corner drops out.
    assert!((h.signed_volume() - 2.875).abs() < 1e-12, "{}", h.signed_volume());
    // Blender's join: each pentagon cap is a quad and a triangle; planar=true keeps it whole.
    assert_eq!((h.verts.len(), h.faces.len()), (10, 9));
    assert_solid(&h);
    assert_contains(&h, &l.verts);
    let p = convex_hull_ex(&l, 2, true).unwrap();
    assert_eq!((p.verts.len(), p.faces.len()), (10, 7));
    assert_solid(&p);
}

#[test]
fn hull_of_a_convex_solid_keeps_its_volume_and_a_torus_gets_capped() {
    let ico = make_icosphere(1.0, 3, 1);
    let h = convex_hull(&ico, 2).unwrap();
    assert_eq!(h.verts.len(), ico.verts.len());
    assert!((h.signed_volume() - ico.signed_volume()).abs() < 1e-9);
    assert_solid(&h);
    let t = make_torus(2.0, 0.5, 32, 16, 1);
    let h = convex_hull(&t, 2).unwrap();
    assert_solid(&h);
    assert_contains(&h, &t.verts);
    assert!(h.signed_volume() > t.signed_volume());
    // The hole is gone: the flat caps are triangles (their slivers make no good quads), the
    // sides quads, as Blender; planar=true makes each cap one polygon.
    assert!(h.faces.iter().all(|f| f.verts.len() <= 4));
    assert!(h.faces.iter().filter(|f| f.verts.len() == 3).count() >= 2 * 28);
    let p = convex_hull_ex(&t, 2, true).unwrap();
    assert_eq!(p.faces.iter().filter(|f| f.verts.len() >= 32).count(), 2);
    assert_solid(&p);
}

#[test]
fn random_cloud_hull_contains_every_point() {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut rnd = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
    };
    let pts: Vec<Vec3> = (0..2000).map(|_| Vec3::new(rnd(), rnd() * 0.5, rnd() * 3.0)).collect();
    let h = convex_hull_points(&pts, 1).unwrap();
    assert_solid(&h);
    assert_contains(&h, &pts);
    let again = convex_hull(&h, 2).unwrap();
    assert!((again.signed_volume() - h.signed_volume()).abs() < 1e-9, "the hull of a hull is itself");
}

#[test]
fn degenerate_inputs_are_named_errors() {
    let flat = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)];
    assert!(convex_hull_points(&flat, 1).unwrap_err().contains("one plane"));
    let line: Vec<Vec3> = (0..5).map(|i| Vec3::new(i as f64, 0.0, 0.0)).collect();
    assert!(convex_hull_points(&line, 1).unwrap_err().contains("one line"));
    assert!(convex_hull_points(&[Vec3::ZERO; 5], 1).unwrap_err().contains("coincide"));
    assert!(convex_hull_points(&flat[..3], 1).unwrap_err().contains("at least 4"));
    let bad = [Vec3::new(f64::NAN, 0.0, 0.0), Vec3::X, Vec3::Y, Vec3::Z];
    assert!(convex_hull_points(&bad, 1).unwrap_err().contains("not finite"));
}
