//! Tube end caps: flat (default), round (hemisphere) and rounded-rim fillet ends.
use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_tube, make_tube_capped, TubeCap};
use std::f64::consts::PI;

const R: f64 = 0.5;
const L: f64 = 4.0;

fn straight(caps: (TubeCap, TubeCap), segs: usize) -> PolyMesh {
    make_tube_capped(&[Vec3::new(0.0, 0.0, 0.0), Vec3::new(L, 0.0, 0.0)], R, segs, false, caps, 1)
        .expect("straight capped tube builds")
}

fn x_range(m: &PolyMesh) -> (f64, f64) {
    m.verts.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.fmin(p.x), hi.fmax(p.x)))
}

fn assert_watertight(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.components == 1, "not a clean solid: {inv:?}");
    assert!(!has_self_intersections(m), "self-intersecting");
    assert!(m.signed_volume() > 0.0, "inverted or empty: vol={}", m.signed_volume());
}

#[test]
fn flat_caps_are_unchanged() {
    let pts = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(L, 0.0, 0.0)];
    let a = make_tube(&pts, R, 16, false, 1).expect("flat tube");
    let b = straight((TubeCap::Flat, TubeCap::Flat), 16);
    assert_eq!(a.verts.len(), b.verts.len());
    assert_eq!(a.faces.len(), b.faces.len());
    assert_eq!(x_range(&b), (0.0, L));
}

#[test]
fn round_caps_make_a_capsule() {
    let m = straight((TubeCap::Round, TubeCap::Round), 32);
    assert_watertight(&m);
    let (lo, hi) = x_range(&m);
    assert!((lo + R).abs() < 1e-9 && (hi - L - R).abs() < 1e-9, "round ends reach r past the path: {lo}..{hi}");
    // A polygonal capsule is a little smaller than the smooth one, never larger.
    let ideal = PI * R * R * L + 4.0 / 3.0 * PI * R.powi(3);
    let vol = m.signed_volume();
    assert!(vol < ideal && vol > 0.93 * ideal, "capsule volume {vol} vs ideal {ideal}");
}

#[test]
fn fillet_caps_round_the_rim_and_keep_a_flat_face() {
    let f = 0.15;
    let m = straight((TubeCap::Fillet(f), TubeCap::Flat), 24);
    assert_watertight(&m);
    let (lo, hi) = x_range(&m);
    assert!((lo + f).abs() < 1e-9 && (hi - L).abs() < 1e-9, "fillet start grows by f, flat end stays: {lo}..{hi}");
    // The end face is a flat disc of radius r - f.
    let face: Vec<&Vec3> = m.verts.iter().filter(|p| (p.x + f).abs() < 1e-9).collect();
    assert!(!face.is_empty());
    for p in face {
        let rad = (p.y * p.y + p.z * p.z).sqrt();
        assert!((rad - (R - f)).abs() < 1e-9, "end-face rim at radius {rad}");
    }
    // A fillet as big as the tube radius is a round cap.
    let big = straight((TubeCap::Fillet(R * 2.0), TubeCap::Fillet(R * 2.0)), 24);
    let round = straight((TubeCap::Round, TubeCap::Round), 24);
    assert!((big.signed_volume() - round.signed_volume()).abs() < 1e-9);
}

#[test]
fn caps_follow_a_bent_path_and_reject_bad_radii() {
    let pts = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 2.0)];
    let m = make_tube_capped(&pts, 0.2, 12, false, (TubeCap::Round, TubeCap::Round), 1).expect("bent capsule");
    assert_watertight(&m);
    let top = m.verts.iter().fold(f64::MIN, |a, p| a.fmax(p.z));
    assert!((top - 2.2).abs() < 1e-9, "end dome points along the last segment: top={top}");
    // Closed loops have no ends: caps are ignored.
    let ring = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 0.0)];
    let a = make_tube_capped(&ring, 0.2, 12, true, (TubeCap::Round, TubeCap::Round), 1).expect("loop");
    let b = make_tube(&ring, 0.2, 12, true, 1).expect("loop");
    assert_eq!(a.verts.len(), b.verts.len());
    for bad in [0.0, -1.0, f64::NAN] {
        assert!(make_tube_capped(&pts, 0.2, 12, false, (TubeCap::Fillet(bad), TubeCap::Flat), 1).is_err());
    }
    assert_eq!(TubeCap::parse("Round"), Ok(TubeCap::Round));
    assert!(TubeCap::parse("spiky").is_err());
}
