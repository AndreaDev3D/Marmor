//! `icosphere(r, subdivs=)`: Blender-numbered geodesic sphere.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::primitives::make_icosphere;
use std::f64::consts::PI;

#[test]
fn level_one_is_blenders_icosahedron() {
    let m = make_icosphere(1.0, 1, 1);
    assert_eq!((m.verts.len(), m.faces.len()), (12, 20));
    // Blender's table (radius 200, five digits): the upper ring starts on +X.
    let first = Vec3::new(178.885, 0.0, 89.443) * (1.0 / 200.0);
    assert!(m.verts.iter().any(|v| (*v - first).len() < 1e-12));
    // Close to the exact icosahedron with circumradius 1, volume (5/12)(3 + sqrt 5) a^3.
    let a = 4.0 / (10.0 + 2.0 * 5f64.sqrt()).sqrt();
    let want = 5.0 / 12.0 * (3.0 + 5f64.sqrt()) * a.powi(3);
    assert!((m.signed_volume() / want - 1.0).abs() < 1e-4, "{} vs {want}", m.signed_volume());
    assert!((m.aabb().max.z - 1.0).abs() < 1e-12, "a vertex at each pole");
}

#[test]
fn levels_are_the_icosahedrons_flat_grid_on_the_sphere() {
    // Blender subdivides each icosahedron edge into 2^(n-1) steps in one pass and pushes the
    // flat grid onto the sphere; repeated midpoints would put the inner points elsewhere.
    let base = make_icosphere(1.0, 1, 1);
    let f = &base.faces[0].verts;
    let (a, b, c) = (base.verts[f[0]], base.verts[f[1]], base.verts[f[2]]);
    for (n, (i, j, l)) in [(3usize, (1.0, 1.0, 2.0)), (4, (2.0, 3.0, 3.0)), (5, (5.0, 3.0, 8.0))] {
        let m = make_icosphere(1.0, n, 1);
        let k = (1u32 << (n - 1)) as f64;
        assert!((i + j + l - k).abs() < 1e-12);
        let want = ((a * i + b * j + c * l) * (1.0 / k)).normalized();
        let near = m.verts.iter().map(|v| (*v - want).len()).fold(f64::INFINITY, f64::fmin);
        assert!(near < 1e-12, "subdivs={n}: grid point missing ({near:e})");
    }
}

#[test]
fn counts_radius_and_invariants_per_level() {
    for s in 1..=5 {
        let m = make_icosphere(2.5, s, 1);
        let k = 4usize.pow(s as u32 - 1);
        assert_eq!(m.faces.len(), 20 * k, "faces at subdivs={s}");
        assert_eq!(m.verts.len(), 10 * k + 2, "verts at subdivs={s}");
        // Level 1 keeps Blender's five-digit corners; every finer level is on the sphere.
        let tol = if s == 1 { 2.5 * 2e-5 } else { 1e-9 };
        assert!(m.verts.iter().all(|v| (v.len() - 2.5).abs() < tol));
        let inv = MeshInvariants::compute(&m);
        assert!(inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0, "{inv:?}");
        assert_eq!((inv.components, inv.genus), (1, 0));
        assert!(inv.signed_volume > 0.0);
    }
    let fine = make_icosphere(1.0, 5, 1);
    let ball = 4.0 / 3.0 * PI;
    assert!(fine.signed_volume() < ball && fine.signed_volume() > 0.995 * ball);
    assert!(!has_self_intersections(&make_icosphere(1.0, 3, 1)));
}

#[test]
fn levels_are_clamped_and_bad_radius_is_empty() {
    assert_eq!(make_icosphere(1.0, 0, 1).faces.len(), 20);
    assert!(make_icosphere(0.0, 2, 1).faces.is_empty());
    assert!(make_icosphere(f64::NAN, 2, 1).faces.is_empty());
}
