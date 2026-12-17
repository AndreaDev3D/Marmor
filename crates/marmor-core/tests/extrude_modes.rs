//! Extrude family (`marmor_core::extrude`): along normals with even thickness on curved regions,
//! region translation, individual faces, and manifold (inward) extrusion.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::extrude::{extrude_selected, ExtrudeMode};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder, make_sphere};
use marmor_core::selector::FaceSelector;
use std::f64::consts::PI;

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid(), "{name}: not a valid solid: {inv:?}");
    assert_eq!(inv.components, 1, "{name}: expected one shell");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

fn faces(m: &PolyMesh, s: &str) -> Vec<usize> {
    FaceSelector::parse_simple(s).expect("selector").select(m)
}

fn ext(m: &PolyMesh, sel: &str, d: f64, mode: ExtrudeMode) -> PolyMesh {
    let out = extrude_selected(m, &faces(m, sel), d, mode, None, 2).unwrap_or_else(|e| panic!("{sel} {d} {mode:?}: {e}"));
    assert_solid(&format!("{sel} {d} {mode:?}"), &out);
    out
}

#[test]
fn flat_region_translates_exactly() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    for mode in [ExtrudeMode::Normals, ExtrudeMode::Region, ExtrudeMode::Individual] {
        let out = ext(&b, "top", 0.5, mode);
        assert!((out.signed_volume() - 6.0).abs() < 1e-9, "{mode:?}");
        assert!((out.aabb().max.z - 1.0).abs() < 1e-12);
        assert!(out.faces.iter().any(|f| f.tags.iter().any(|t| t == "cap")));
        assert_eq!(out.faces.iter().filter(|f| f.tags.iter().any(|t| t == "wall")).count(), 4);
    }
}

#[test]
fn cylinder_side_along_normals_keeps_even_thickness() {
    // The whole side of a 32-gon cylinder: each facet moves out by exactly d (even thickness).
    let (r, h, n, d) = (1.0, 1.0, 32usize, 0.1);
    let c = make_cylinder(r, h, n, 1);
    let out = ext(&c, "side", d, ExtrudeMode::Normals);
    // The moved side is the 32-gon with apothem r cos(pi/n) + d; the caps stay, joined by flat
    // annular walls, so the part is that bigger prism.
    let apothem = r * (PI / n as f64).fcos() + d;
    let want = n as f64 * apothem * apothem * (PI / n as f64).ftan() * h;
    assert!((out.signed_volume() - want).abs() < 1e-9, "{} vs {want}", out.signed_volume());
    // Every moved facet lies at distance apothem from the axis.
    for f in out.faces.iter().filter(|f| f.tags.iter().any(|t| t == "cap")) {
        let c = f.verts.iter().fold(Vec3::ZERO, |s, &v| s + out.verts[v]) / f.verts.len() as f64;
        assert!(((c.x * c.x + c.y * c.y).sqrt() - apothem).abs() < 1e-9);
    }
}

#[test]
fn sphere_cap_extrudes_along_normals_both_ways() {
    let s = make_sphere(1.0, 32, 16, 1);
    let v0 = s.signed_volume();
    let up = ext(&s, "z>0.6", 0.15, ExtrudeMode::Normals);
    assert!(up.signed_volume() > v0);
    assert!(up.aabb().max.z > 1.14 && up.aabb().max.z < 1.16, "{}", up.aabb().max.z);
    // Inward along normals: a pocket of even depth (Extrude Manifold).
    let down = ext(&s, "z>0.6", -0.15, ExtrudeMode::Normals);
    assert!(down.signed_volume() < v0);
    assert!((down.aabb().max.z - s.aabb().max.z).abs() > 0.1);
    // Region mode on the same cap translates straight up instead.
    let region = ext(&s, "z>0.6", 0.15, ExtrudeMode::Region);
    assert!((region.aabb().max.z - (s.aabb().max.z + 0.15)).abs() < 1e-9);
}

#[test]
fn individual_faces_each_move_along_their_own_normal() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    // All four sides individually: four separate blocks on the sides (corner gaps stay open).
    let out = ext(&b, "sides", 0.2, ExtrudeMode::Individual);
    assert!((out.signed_volume() - (1.0 + 4.0 * 0.2)).abs() < 1e-9, "{}", out.signed_volume());
    // Region along normals on the same faces closes the corners with mitred walls.
    let region = ext(&b, "sides", 0.2, ExtrudeMode::Normals);
    assert!((region.signed_volume() - 1.4 * 1.4).abs() < 1e-9, "{}", region.signed_volume());
    // Individual faces of a sphere cap: one prism per face, V-gaps between them.
    let s = make_sphere(1.0, 24, 12, 1);
    let cap = ext(&s, "z>0.7", 0.1, ExtrudeMode::Individual);
    assert!(cap.signed_volume() > s.signed_volume());
}

#[test]
fn inward_extrude_stays_a_valid_solid() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    let pocket = ext(&b, "top", -0.25, ExtrudeMode::Normals);
    assert!((pocket.signed_volume() - 3.0).abs() < 1e-9);
    // Pushing every side of a box in: the shrunken core (Extrude Manifold).
    let core = ext(&b, "sides", -0.25, ExtrudeMode::Normals);
    assert!((core.signed_volume() - 1.5 * 1.5 * 1.0).abs() < 1e-6, "{}", core.signed_volume());
    // Through the whole part: refused with a clear message.
    let e = extrude_selected(&b, &faces(&b, "top"), -2.0, ExtrudeMode::Normals, None, 2).unwrap_err();
    assert!(e.contains("through the whole part"), "{e}");
}

#[test]
fn concave_region_pushed_out_is_added_as_a_volume() {
    // The inner faces of an L-shaped notch pushed outward fold over each other; the swept volume
    // is added with the boolean instead (still a valid solid).
    let l = [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0), (1.0, 2.0), (0.0, 2.0)];
    let m = marmor_core::primitives::make_extrude_2d(&l, 0.0, 1.0, 1).expect("L");
    let sel: Vec<usize> = (0..m.faces.len())
        .filter(|&f| {
            let c = m.face_centroid(f);
            let n = m.face_normal(f);
            n.z.abs() < 0.5 && ((c.x - 1.0).abs() < 1e-9 && c.y > 1.0 || (c.y - 1.0).abs() < 1e-9 && c.x > 1.0)
        })
        .collect();
    assert_eq!(sel.len(), 2);
    let out = extrude_selected(&m, &sel, 0.3, ExtrudeMode::Individual, None, 2).expect("concave individual");
    assert_solid("concave individual", &out);
    assert!(out.signed_volume() > m.signed_volume());
}

#[test]
fn bad_arguments_are_refused() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    assert!(extrude_selected(&b, &[], 0.1, ExtrudeMode::Normals, None, 2).unwrap_err().contains("0 faces"));
    assert!(extrude_selected(&b, &faces(&b, "top"), 0.0, ExtrudeMode::Normals, None, 2).unwrap_err().contains("non-zero"));
    assert!(extrude_selected(&b, &faces(&b, "top"), f64::NAN, ExtrudeMode::Normals, None, 2).is_err());
    let all = faces(&b, "all");
    assert!(extrude_selected(&b, &all, 0.1, ExtrudeMode::Region, None, 2).unwrap_err().contains("zero average normal"));
    assert!(ExtrudeMode::parse("sideways").unwrap_err().contains("unknown mode"));
}
