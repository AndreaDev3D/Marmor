//! Exact boolean on operands whose surfaces touch exactly: a vertex of the tool lying in a face of
//! the part, a tool edge lying in a part face, edges meeting edges, collinear edge runs, a tool
//! ring lying in a flat end cap. The exact kernel must cut these where they touch (nothing moved:
//! the "contact" attempt, or the plain one when its tie-breaking happens to be consistent), never
//! on a shifted tool, and the volume must be the exact one.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::{boolean_op, exact_boolean_for_tests, BoolOp};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder, make_loft_exact};

fn boxed(x0: f64, y0: f64, z0: f64, x1: f64, y1: f64, z1: f64) -> PolyMesh {
    let mut m = make_box(x1 - x0, y1 - y0, z1 - z0, 0);
    m.translate(Vec3::new(0.5 * (x0 + x1), 0.5 * (y0 + y1), 0.5 * (z0 + z1)));
    m
}

fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(f64, f64)> {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

/// Closed oriented 2-manifold with no pinched vertex.
fn assert_solid(m: &PolyMesh, what: &str) {
    let inv = MeshInvariants::compute(m);
    assert!(
        inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0 && inv.non_manifold_verts == 0 && inv.boundary_edges == 0,
        "{what}: not a closed solid (WT={} wind={} NM={} NMV={} B={})",
        inv.watertight,
        inv.consistent_winding,
        inv.non_manifold_edges,
        inv.non_manifold_verts,
        inv.boundary_edges
    );
}

/// Cuts with the exact kernel alone: it must close without moving the tool, with volume `vol`;
/// the full boolean (fast kernel first) must agree.
fn check_cut(part: &PolyMesh, tool: &PolyMesh, vol: f64, what: &str) -> &'static str {
    let (m, stage, why) = exact_boolean_for_tests(part, tool, BoolOp::Difference);
    let m = m.unwrap_or_else(|| panic!("{what}: the exact kernel gave up ({why})"));
    assert_ne!(stage, "moved", "{what}: cut on a moved tool");
    assert_solid(&m, what);
    let v = m.signed_volume();
    assert!((v - vol).abs() < 1e-9 * vol.abs().fmax(1.0), "{what}: exact kernel volume {v} vs {vol}");
    let full = boolean_op(part, tool, BoolOp::Difference, None, 1).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_solid(&full, what);
    let v = full.signed_volume();
    assert!((v - vol).abs() < 1e-9 * vol.abs().fmax(1.0), "{what}: boolean_op volume {v} vs {vol}");
    // Repeated runs are byte-identical.
    let (again, _, _) = exact_boolean_for_tests(part, tool, BoolOp::Difference);
    assert_eq!(format!("{:?}", again.map(|x| (x.verts, x.faces.iter().map(|f| f.verts.clone()).collect::<Vec<_>>()))), format!("{:?}", Some((m.verts.clone(), m.faces.iter().map(|f| f.verts.clone()).collect::<Vec<_>>()))), "{what}: not deterministic");
    stage
}

#[test]
fn tool_ring_lying_in_the_top_face() {
    let part = boxed(0.0, 0.0, 0.0, 2.0, 2.0, 2.0);
    let tool = make_loft_exact(&[(1.5, square(0.6, 0.6, 1.4, 1.4)), (2.0, square(0.5, 0.5, 1.5, 1.5)), (2.5, square(0.4, 0.4, 1.6, 1.6))], 0).expect("loft");
    // Frustum between the 0.8 and 1.0 squares, 0.5 deep.
    let pocket = 0.5 / 3.0 * (0.64 + 1.0 + 0.8);
    check_cut(&part, &tool, 8.0 - pocket, "ring in top face");
}

#[test]
fn tool_ring_edge_running_along_the_outline() {
    let part = boxed(0.0, 0.0, 0.0, 2.0, 2.0, 2.0);
    let tool = make_loft_exact(&[(1.5, square(-0.2, 0.6, 1.0, 1.4)), (2.0, square(0.0, 0.5, 1.2, 1.5)), (2.5, square(0.2, 0.4, 1.4, 1.6))], 0).expect("loft");
    // Inside the part: x from 0 to 1 + 0.4 t, y width 0.8 + 0.4 t, t = z - 1.5 in 0..0.5.
    let pocket = 0.4 + 0.36 * 0.25 + 0.16 * 0.125 / 3.0;
    check_cut(&part, &tool, 8.0 - pocket, "collinear run");
}

#[test]
fn octahedron_with_its_equator_in_the_top_face() {
    let part = boxed(0.0, 0.0, 0.0, 2.0, 2.0, 2.0);
    let (c, r) = (Vec3::new(1.0, 1.0, 2.0), 0.5);
    let mut tool = PolyMesh::new();
    let p = [Vec3::new(r, 0.0, 0.0), Vec3::new(0.0, r, 0.0), Vec3::new(-r, 0.0, 0.0), Vec3::new(0.0, -r, 0.0), Vec3::new(0.0, 0.0, r), Vec3::new(0.0, 0.0, -r)];
    for q in p {
        tool.add_vert(c + q);
    }
    for k in 0..4 {
        let (i, j) = (k, (k + 1) % 4);
        tool.add_face(vec![i, j, 4], 0, None);
        tool.add_face(vec![j, i, 5], 0, None);
    }
    assert!(tool.signed_volume() > 0.0);
    check_cut(&part, &tool, 8.0 - 2.0 / 3.0 * r * r * r, "octahedron equator in face");
}

#[test]
fn diamond_prism_with_edges_in_a_side_face() {
    // Vertical edges of the tool lie in the face x = 2 and cross the top edge (x = 2, z = 2).
    let part = boxed(0.0, 0.0, 0.0, 2.0, 2.0, 2.0);
    let ring = vec![(1.5, 1.0), (2.0, 0.5), (2.5, 1.0), (2.0, 1.5)];
    let tool = make_loft_exact(&[(0.5, ring.clone()), (3.0, ring)], 0).expect("prism");
    check_cut(&part, &tool, 8.0 - 0.25 * 1.5, "diamond in side face");
}

#[test]
fn cylinder_edge_lying_in_a_face_is_cut_or_refused_soundly() {
    // A vertex column of the cylinder lies exactly in the face y = 44 (tangent along a line): the
    // true result is not a manifold there. Whatever the kernels return must be a closed solid.
    let part = boxed(-60.0, -50.0, 0.0, 60.0, 44.0, 20.0);
    let mut tool = make_cylinder(44.0, 40.0, 64, 0);
    tool.translate(Vec3::new(0.0, 0.0, 10.0));
    if let (Some(m), _, _) = exact_boolean_for_tests(&part, &tool, BoolOp::Difference) {
        assert_solid(&m, "tangent cylinder");
    }
    if let Ok(m) = boolean_op(&part, &tool, BoolOp::Difference, None, 1) {
        assert_solid(&m, "tangent cylinder (boolean_op)");
    }
}
