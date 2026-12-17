//! SDF weld (smooth union): a floater blended into its base with a soft fillet.
use marmor_core::fmath::Fmath;
use marmor_core::boolean::{boolean_op, has_self_intersections, BoolOp};
use marmor_core::bvh::TriBvh;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder, make_sphere};
use marmor_core::weld::weld;
use std::f64::consts::PI;

fn assert_clean_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(
        inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0 && inv.components == 1,
        "not a clean solid: {inv:?}"
    );
    assert!(!has_self_intersections(m), "self-intersecting");
    assert!(m.signed_volume() > 0.0);
}

fn boss(r: f64, h: f64, z0: f64) -> PolyMesh {
    let mut b = make_cylinder(r, h, 48, 1);
    let bb = b.aabb();
    b.translate(Vec3::new(0.0, 0.0, z0 - bb.min.z));
    b
}

fn radius(p: Vec3) -> f64 {
    p.x.fhypot(p.y)
}

/// Vertices of `out` that left the exact union's surface (they moved onto the blend).
fn blend_verts(out: &PolyMesh, exact: &PolyMesh) -> Vec<Vec3> {
    let bvh = TriBvh::build(exact);
    out.verts.iter().copied().filter(|p| bvh.surface_distance(*p).is_some_and(|d| d > 1e-9)).collect()
}

#[test]
fn boss_welded_into_a_plate() {
    let r = 0.1;
    let plate = make_box(2.0, 2.0, 0.2, 1); // top face at z = 0.1
    let b = boss(0.3, 0.5, 0.0); // sunk 0.1 into the plate, top at z = 0.5
    let union = boolean_op(&plate, &b, BoolOp::Union, None, 1).expect("union");
    let (out, stats) = weld(&plate, &b, r, 6, 2).expect("weld");
    assert_clean_solid(&out);
    assert_eq!(stats.unconverged, 0, "{stats:?}");
    assert!(stats.moved > 200, "{stats:?}");

    // The fillet fills the corner: material is added, about a circular fillet's worth.
    let added = out.signed_volume() - union.signed_volume();
    let ring = 2.0 * PI * 0.3;
    assert!(added > 0.1 * r * r * ring && added < 0.5 * r * r * (ring + 2.0 * PI * r), "added={added}");

    // It reaches about r up the boss and r out along the plate, and no further.
    let blend = blend_verts(&out, &union);
    let top = blend.iter().map(|p| p.z).fold(f64::MIN, f64::fmax);
    assert!(top > 0.1 + 0.8 * r && top < 0.1 + r + 1e-9, "blend top z={top}");
    let reach = blend.iter().map(|p| radius(*p)).fold(f64::MIN, f64::fmax);
    assert!(reach > 0.3 + 0.8 * r && reach < 0.3 + r + 1e-9, "blend reach r={reach}");
    // The corner itself moved out diagonally (fillet bulge ~0.35 r for a 90 deg seam).
    let bulge = blend
        .iter()
        .map(|p| ((radius(*p) - 0.3).fmax(0.0)).fmin((p.z - 0.1).fmax(0.0)))
        .fold(0.0, f64::fmax);
    assert!(bulge > 0.2 * r, "corner bulge {bulge}");

    // Geometry away from the seam is exact: same bounding box, flat boss top, sharp plate edges.
    let (bu, bo) = (union.aabb(), out.aabb());
    assert!((bu.min - bo.min).len() < 1e-12 && (bu.max - bo.max).len() < 1e-12);
    let top_cap = out.verts.iter().filter(|p| (p.z - 0.5).abs() < 1e-12).count();
    assert!(top_cap >= 48, "boss top cap kept: {top_cap}");
    assert!(out.faces.iter().any(|f| f.has_tag("weld")));
    // Deterministic: the same inputs give the same mesh, vertex for vertex.
    let (again, _) = weld(&plate, &b, r, 6, 2).expect("weld again");
    assert_eq!(again.verts, out.verts);
}

#[test]
fn boss_welded_into_a_sphere() {
    let r = 0.08;
    let ball = make_sphere(1.0, 48, 24, 1);
    let b = boss(0.3, 0.4, 0.85); // seam near z = sqrt(1 - 0.09) = 0.954
    let union = boolean_op(&ball, &b, BoolOp::Union, None, 1).expect("union");
    let (out, stats) = weld(&ball, &b, r, 6, 2).expect("weld");
    assert_clean_solid(&out);
    assert_eq!(stats.unconverged, 0, "{stats:?}");
    assert!(out.signed_volume() > union.signed_volume());
    let blend = blend_verts(&out, &union);
    let seam = (1.0f64 - 0.09).sqrt();
    let top = blend.iter().map(|p| p.z).fold(f64::MIN, f64::fmax);
    assert!(top > seam + 0.6 * r && top < seam + r + 0.01, "blend top z={top} (seam {seam})");
    let reach = blend.iter().map(|p| radius(*p)).fold(f64::MIN, f64::fmax);
    assert!(reach > 0.3 + 0.6 * r && reach < 0.3 + 1.2 * r, "blend reach r={reach}");
    assert!((out.aabb().max.z - 1.25).abs() < 1e-12, "boss top untouched");
}

#[test]
fn thin_base_underside_is_not_blended() {
    // The boss's buried cap sits 0.06 above the plate's underside (< r): a plain SDF smooth union
    // would bulge the underside, a weld only blends the visible seam.
    let r = 0.1;
    let plate = make_box(0.9, 0.9, 0.12, 1);
    let b = boss(0.3, 0.3, 0.0);
    let (out, _) = weld(&plate, &b, r, 4, 2).expect("weld");
    assert_clean_solid(&out);
    for (fi, f) in out.faces.iter().enumerate() {
        if f.has_tag("bottom") {
            assert!(!f.has_tag("weld"), "underside face {fi} was blended");
            assert!(out.face_normal(fi).z < -0.999999);
        }
    }
    assert!((out.aabb().min.z + 0.06).abs() < 1e-12);
    assert!(out.faces.iter().any(|f| f.has_tag("weld")), "the seam still blends");
}

#[test]
fn weld_refuses_parts_that_do_not_overlap_and_bad_radii() {
    let ball = make_sphere(1.0, 32, 16, 1);
    let far = boss(0.3, 0.4, 1.5);
    let err = weld(&ball, &far, 0.1, 6, 2).expect_err("no overlap");
    assert!(err.contains("do not overlap"), "{err}");
    let b = boss(0.3, 0.4, 0.85);
    for (r, segs, needle) in [(0.0, 6, "r must be"), (f64::NAN, 6, "r must be"), (0.1, 0, "segs"), (0.1, 99, "segs")] {
        let err = weld(&ball, &b, r, segs, 2).expect_err("bad args");
        assert!(err.contains(needle), "{err}");
    }
}
