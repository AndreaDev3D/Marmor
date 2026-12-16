//! Rolling-ball fillets: exact volumes on simple solids, watertight results on post-boolean meshes.

use marmor_core::boolean::{boolean_op, has_self_intersections, BoolOp};
use marmor_core::fillet::fillet_edges;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder, make_extrude_2d};
use marmor_core::selector::EdgeSelector;
use std::f64::consts::PI;

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight, "{name}: not watertight: {inv:?}");
    assert_eq!(inv.non_manifold_edges, 0, "{name}: non-manifold edges");
    assert_eq!(inv.components, 1, "{name}: expected one shell");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

/// Volume of an a*b*c box with every edge rounded by r (exact, smooth).
fn rounded_box_volume(a: f64, b: f64, c: f64, r: f64) -> f64 {
    let (x, y, z) = (a - 2.0 * r, b - 2.0 * r, c - 2.0 * r);
    x * y * z + 2.0 * r * (x * y + y * z + x * z) + PI * r * r * (x + y + z) + 4.0 / 3.0 * PI * r.powi(3)
}

#[test]
fn box_all_edges_matches_rounded_box_volume() {
    let m = make_box(1.0, 0.8, 0.6, 1);
    let res = fillet_edges(&m, &EdgeSelector::Sharp { min_deg: 30.0 }, 0.1, 16, 2).expect("fillet");
    assert_eq!(res.segments, 12);
    assert_solid("box", &res.mesh);
    // Corners are three-cylinder blends: each keeps (2 - sqrt 2 - pi/6) r^3 more than a ball corner.
    let want = rounded_box_volume(1.0, 0.8, 0.6, 0.1) + 8.0 * (2.0 - 2f64.sqrt() - PI / 6.0) * 0.1f64.powi(3);
    let got = res.mesh.signed_volume();
    // Polygonal arcs/spheres are inscribed, so slightly under; 16 segs keeps it within 0.2%.
    assert!((got - want).abs() / want < 2e-3, "volume {got} vs exact {want}");
    let bb = res.mesh.aabb();
    assert!((bb.max.x - bb.min.x - 1.0).abs() < 1e-6, "fillet must not change the overall size");
}

#[test]
fn concave_edge_gets_a_weld_bead() {
    // L-profile extruded along z: one concave edge (inner corner) of length 1.
    let l = make_extrude_2d(&[(0.0, 0.0), (2.0, 0.0), (2.0, 0.5), (0.5, 0.5), (0.5, 2.0), (0.0, 2.0)], 0.0, 1.0, 1)
        .expect("extrude");
    let v0 = l.signed_volume();
    // Only the vertical edges; of those only the inner corner is concave.
    let res = fillet_edges(&l, &EdgeSelector::Vertical, 0.2, 16, 2).expect("fillet");
    assert_solid("L", &res.mesh);
    // Convex verticals (5 of them) lose (1 - pi/4) r^2 each per unit length; the concave one gains it.
    let quarter = (1.0 - PI / 4.0) * 0.2 * 0.2;
    let want = v0 - 5.0 * quarter + quarter;
    let got = res.mesh.signed_volume();
    assert!((got - want).abs() < 2e-3 * v0, "volume {got} vs {want}");
}

#[test]
fn convex_and_concave_selectors_split_sharp_edges() {
    let l = make_extrude_2d(&[(0.0, 0.0), (2.0, 0.0), (2.0, 0.5), (0.5, 0.5), (0.5, 2.0), (0.0, 2.0)], 0.0, 1.0, 1)
        .expect("extrude");
    let concave = EdgeSelector::parse_simple("concave").unwrap().select(&l);
    let convex = EdgeSelector::parse_simple("convex").unwrap().select(&l);
    let sharp = EdgeSelector::parse_simple("sharp").unwrap().select(&l);
    // The L's only inside corner is the vertical edge at (0.5, 0.5); cap edges and the other
    // five verticals are outside corners. (Cap triangulation diagonals are flat: none of these.)
    assert_eq!(concave.len(), 1, "{concave:?}");
    let (u, v) = concave[0];
    for p in [l.verts[u], l.verts[v]] {
        assert!((p.x - 0.5).abs() < 1e-9 && (p.y - 0.5).abs() < 1e-9, "concave edge at {p:?}");
    }
    assert_eq!(convex.len() + concave.len(), sharp.len());
    // Weld beads only: the concave selector leaves every outside edge sharp.
    let res = fillet_edges(&l, &EdgeSelector::parse_simple("concave").unwrap(), 0.2, 16, 2).expect("fillet");
    assert_solid("L weld", &res.mesh);
    let want = l.signed_volume() + (1.0 - PI / 4.0) * 0.2 * 0.2;
    assert!((res.mesh.signed_volume() - want).abs() < 1e-3, "bead volume");
}

#[test]
fn post_boolean_part_rounds_cleanly() {
    // Plate with a through-slot and a boss: triangulated, T-junction-rich faces after booleans.
    let mut plate = make_box(2.0, 1.0, 0.3, 1);
    plate.translate(Vec3::new(0.0, 0.0, 0.15));
    let mut slot = make_box(0.8, 0.3, 1.0, 2);
    slot.translate(Vec3::new(-0.4, 0.0, 0.0));
    let mut boss = make_cylinder(0.25, 0.5, 32, 3);
    boss.translate(Vec3::new(0.6, 0.0, 0.25));
    let m = boolean_op(&plate, &slot, BoolOp::Difference, None, 4).expect("slot");
    let m = boolean_op(&m, &boss, BoolOp::Union, None, 5).expect("boss");
    assert_solid("input", &m);
    let res = fillet_edges(&m, &EdgeSelector::Sharp { min_deg: 60.0 }, 0.04, 8, 6).expect("fillet");
    assert_solid("filleted", &res.mesh);
    assert!(res.mesh.signed_volume() < m.signed_volume());
}

#[test]
fn every_edge_of_an_l_profile() {
    // All sharp edges: convex rims plus the inner corner, whose bead ends get rounded with the rims.
    let l = make_extrude_2d(&[(0.0, 0.0), (2.0, 0.0), (2.0, 0.5), (0.5, 0.5), (0.5, 2.0), (0.0, 2.0)], 0.0, 1.0, 1)
        .expect("extrude");
    let res = fillet_edges(&l, &EdgeSelector::Sharp { min_deg: 30.0 }, 0.1, 8, 2).expect("fillet");
    assert_solid("L all", &res.mesh);
    let bb = res.mesh.aabb();
    assert!((bb.max.z - bb.min.z - 1.0).abs() < 1e-6, "bbox {:?}..{:?}", bb.min, bb.max);
}
