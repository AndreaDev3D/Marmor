//! `deform("stretch")`: Blender's Simple Deform stretch. Blender divides the factor by the part's
//! length along the axis (`f = factor / L`) and works about the centre: along the axis every
//! point scales by `1 + f`, across it by `1 - f + f t^2` (`t` = signed distance from the centre).
//! (Before 2026-12-11 Marmor scaled the length by `1 + factor` and normalised `t` to -1..1; a
//! 0.3 stretch of a 4-long column gave 1.3x where Blender gives 1.075x.)

use marmor_core::boolean::has_self_intersections;
use marmor_core::deform::deform_simple;
use marmor_core::invariants::MeshInvariants;
use marmor_core::primitives::make_box;

/// Blender's stretch of a point `p` about the origin along Z for `f = factor / L`.
fn blender_stretch_z(x: f64, y: f64, z: f64, f: f64) -> (f64, f64, f64) {
    let sc = 1.0 - f + f * z * z;
    (x * sc, y * sc, z * (1.0 + f))
}

#[test]
fn stretch_follows_blenders_formula() {
    // The QA case: a 0.4 x 0.4 x 4 column cut into 8 along each edge, factor 0.3.
    let b = marmor_core::mesh_tools::subdivide(&make_box(0.4, 0.4, 4.0, 1), 3, 1_000_000, 1).unwrap();
    let m = deform_simple(&b, "stretch", 'z', 0.0, 0.3, 0, 2).expect("stretch");
    assert_eq!(m.faces.len(), b.faces.len(), "faces kept");
    let inv = MeshInvariants::compute(&m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.components == 1, "{inv:?}");
    assert!(!has_self_intersections(&m));
    let f = 0.3 / 4.0;
    for (p, q) in b.verts.iter().zip(&m.verts) {
        let (x, y, z) = blender_stretch_z(p.x, p.y, p.z, f);
        assert!((q.x - x).abs() < 1e-12 && (q.y - y).abs() < 1e-12 && (q.z - z).abs() < 1e-12, "{p:?} -> {q:?}");
    }
    // Blender 5.1 on the same mesh: 1.075x longer (4.3), the ends 0.49 wide, volume 0.732747.
    let bb = m.aabb();
    assert!((bb.size().z - 4.3).abs() < 1e-9, "{bb:?}");
    assert!((bb.size().x - 0.49).abs() < 1e-9, "{bb:?}");
    assert!((m.signed_volume() - 0.732747).abs() < 1e-5, "Blender's volume: {}", m.signed_volume());
}

#[test]
fn negative_stretch_squashes_and_swells_along_x() {
    let b = make_box(2.0, 1.0, 1.0, 1);
    let m = deform_simple(&b, "stretch", 'x', 0.0, -0.4, 0, 2).expect("squash");
    let f: f64 = -0.4 / 2.0;
    let bb = m.aabb();
    assert!((bb.size().x - 2.0 * (1.0 + f)).abs() < 1e-9, "{bb:?}");
    assert!((bb.size().y - (1.0 - f)).abs() < 1e-9, "the middle swells by 1 - f: {bb:?}");
    let inv = MeshInvariants::compute(&m);
    assert!(inv.watertight && inv.signed_volume > 0.0, "{inv:?}");
}

#[test]
fn a_collapsing_stretch_is_refused() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    // f = 1.2: the cross-section scale 1 - f + f t^2 crosses zero at t = 0.41, inside the part.
    let err = deform_simple(&b, "stretch", 'z', 0.0, 1.2, 0, 2).expect_err("collapse");
    assert!(err.contains("deform(\"stretch\")"), "{err}");
    assert!(deform_simple(&b, "stretch", 'z', 0.0, f64::NAN, 0, 2).is_err());
}
