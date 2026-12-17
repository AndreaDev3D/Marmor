//! Metaballs (parity backlog C6): Blender's field, polygonised into closed solids.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::metaball::{make_metaball, MetaElem, MetaShape};
use std::f64::consts::PI;

fn ball(pos: Vec3, radius: f64) -> MetaElem {
    MetaElem { shape: MetaShape::Ball, pos, radius, stiffness: 2.0, negative: false, size: Vec3::ZERO, rot_deg: Vec3::ZERO }
}

/// Radius where one ball's field `s (1 - d^2/R^2)^3` equals the threshold.
fn iso_radius(r: f64, s: f64, t: f64) -> f64 {
    r * (1.0 - (t / s).fcbrt()).sqrt()
}

#[test]
fn single_ball_matches_the_analytic_iso_radius() {
    let m = make_metaball(&[ball(Vec3::ZERO, 2.0)], 0.6, 0.05, 1).expect("ball");
    let i = MeshInvariants::compute(&m);
    assert!(i.is_valid_solid(), "{i:?}");
    assert_eq!(i.genus, 0);
    assert_eq!(i.components, 1);
    let r = iso_radius(2.0, 2.0, 0.6);
    // Vertices lie on grid edges where the linear interpolation of the field crosses the
    // threshold: within a small fraction of a cell of the true sphere.
    let worst = m.verts.iter().map(|p| (p.len() - r).abs()).fold(0.0, f64::fmax);
    assert!(worst < 0.01, "worst radius error {worst} (r = {r})");
    let v = 4.0 / 3.0 * PI * r * r * r;
    assert!((i.volume - v).abs() < 0.01 * v, "volume {} vs {v}", i.volume);
}

#[test]
fn two_balls_merge_and_a_negative_ball_carves() {
    let r = iso_radius(1.0, 2.0, 0.6);
    // Far apart: two separate balls; close: one blob.
    let apart = make_metaball(&[ball(Vec3::ZERO, 1.0), ball(Vec3::new(3.0, 0.0, 0.0), 1.0)], 0.6, 0.05, 1).expect("apart");
    assert_eq!(MeshInvariants::compute(&apart).components, 2);
    let near = make_metaball(&[ball(Vec3::ZERO, 1.0), ball(Vec3::new(1.2, 0.0, 0.0), 1.0)], 0.6, 0.05, 1).expect("near");
    let i = MeshInvariants::compute(&near);
    assert!(i.is_valid_solid() && i.components == 1, "{i:?}");
    // The blob is wider than two touching iso spheres would be at the gap.
    assert!(i.volume > 2.0 * 4.0 / 3.0 * PI * r.powi(3) * 0.9);
    let mut neg = ball(Vec3::new(0.0, 0.0, 1.0), 1.0);
    neg.negative = true;
    let carved = make_metaball(&[ball(Vec3::ZERO, 2.0), neg], 0.6, 0.05, 1).expect("carved");
    let full = make_metaball(&[ball(Vec3::ZERO, 2.0)], 0.6, 0.05, 1).expect("full");
    let (c, f) = (MeshInvariants::compute(&carved), MeshInvariants::compute(&full));
    assert!(c.is_valid_solid(), "{c:?}");
    assert!(c.volume < f.volume - 0.1, "{} vs {}", c.volume, f.volume);
}

#[test]
fn capsule_cube_plane_and_ellipsoid_shapes() {
    let e = |shape, size: Vec3, rot: Vec3| MetaElem { shape, pos: Vec3::ZERO, radius: 1.0, stiffness: 2.0, negative: false, size, rot_deg: rot };
    let r = iso_radius(1.0, 2.0, 0.6);
    // Capsule: a segment of half-length 1 along X rounded by r.
    let cap = make_metaball(&[e(MetaShape::Capsule, Vec3::new(1.0, 0.0, 0.0), Vec3::ZERO)], 0.6, 0.04, 1).expect("capsule");
    let i = MeshInvariants::compute(&cap);
    assert!(i.is_valid_solid(), "{i:?}");
    let bb = cap.aabb();
    assert!((bb.max.x - (1.0 + r)).abs() < 0.02 && (bb.max.y - r).abs() < 0.02, "{bb:?}");
    let want = PI * r * r * 2.0 + 4.0 / 3.0 * PI * r.powi(3);
    assert!((i.volume - want).abs() < 0.02 * want, "capsule {} vs {want}", i.volume);
    // Rotated 90 degrees about Z, the capsule runs along Y.
    let rot = make_metaball(&[e(MetaShape::Capsule, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 90.0))], 0.6, 0.04, 1).expect("rot");
    assert!((rot.aabb().max.y - (1.0 + r)).abs() < 0.02);
    for (shape, size) in [(MetaShape::Cube, Vec3::new(0.5, 0.5, 0.5)), (MetaShape::Plane, Vec3::new(1.0, 0.5, 0.0)), (MetaShape::Ellipsoid, Vec3::new(2.0, 1.0, 0.5))] {
        let m = make_metaball(&[e(shape, size, Vec3::ZERO)], 0.6, 0.05, 1).expect("shape");
        let i = MeshInvariants::compute(&m);
        assert!(i.is_valid_solid() && i.components == 1, "{shape:?}: {i:?}");
    }
    let ell = make_metaball(&[e(MetaShape::Ellipsoid, Vec3::new(2.0, 1.0, 0.5), Vec3::ZERO)], 0.6, 0.03, 1).expect("ell");
    let bb = ell.aabb();
    assert!((bb.max.x - 2.0 * r).abs() < 0.03 && (bb.max.z - 0.5 * r).abs() < 0.03, "{bb:?}");
}

#[test]
fn metaball_errors() {
    assert!(make_metaball(&[], 0.6, 0.0, 1).is_err());
    let mut n = ball(Vec3::ZERO, 1.0);
    n.negative = true;
    assert!(make_metaball(&[n], 0.6, 0.0, 1).is_err());
    let e = make_metaball(&[ball(Vec3::ZERO, 1.0)], 5.0, 0.0, 1).expect_err("too high");
    assert!(e.contains("never reaches"), "{e}");
    assert!(make_metaball(&[ball(Vec3::ZERO, -1.0)], 0.6, 0.0, 1).is_err());
    // Automatic resolution stays within the grid budget for a large spread.
    let far = make_metaball(&[ball(Vec3::ZERO, 0.5), ball(Vec3::new(100.0, 0.0, 0.0), 0.5)], 0.6, 0.0, 1).expect("far");
    assert!(MeshInvariants::compute(&far).is_valid_solid());
}
