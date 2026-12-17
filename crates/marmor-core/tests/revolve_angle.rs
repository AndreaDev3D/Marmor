//! Partial-turn `revolve` (Blender Spin / Screw without offset) closed with flat end faces.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_revolve, make_revolve_angle};
use std::f64::consts::PI;

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.consistent_winding, "{name}: {inv:?}");
    assert_eq!(inv.non_manifold_edges, 0, "{name}");
    assert_eq!(inv.components, 1, "{name}");
    assert!(inv.signed_volume > 0.0, "{name}: outward winding");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

/// Exact volume of a profile polygon swept through `steps` chords of `dtheta` each. A horizontal
/// section of one step between radii ra and rb is the region between two chords, of area
/// (1/2) sin(dtheta) (rb^2 - ra^2), so the volume is steps * sin(dtheta) * (integral of r dA).
fn chordal_volume(profile: &[(f64, f64)], steps: usize, dtheta: f64) -> f64 {
    // Integral over the profile area of r dr dz, via Green: closed integral of (r^2 / 2) dz.
    let n = profile.len();
    let mut i_r = 0.0;
    for k in 0..n {
        let (r0, z0) = profile[k];
        let (r1, z1) = profile[(k + 1) % n];
        i_r += (r0 * r0 + r0 * r1 + r1 * r1) / 6.0 * (z1 - z0);
    }
    steps as f64 * dtheta.fsin() * i_r.abs()
}

#[test]
fn quarter_ring_matches_the_chordal_volume() {
    let prof = [(1.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0), (1.0, 0.0)];
    let m = make_revolve_angle(&prof, 32, 90.0, 1).expect("revolve");
    assert_solid("quarter", &m);
    // 32 segments per turn -> 8 steps over 90 degrees.
    let want = chordal_volume(&prof[..4], 8, PI / 16.0);
    assert!((m.signed_volume() - want).abs() < 1e-9, "{} vs {want}", m.signed_volume());
    // Smooth limit: theta/2 * (r2^2 - r1^2) * h.
    assert!((want - 0.75 * PI).abs() < 0.01 * 0.75 * PI);
    let bb = m.aabb();
    assert!(bb.min.x.abs() < 1e-9 && bb.min.y.abs() < 1e-9, "starts on +X, ends on +Y: {bb:?}");
    assert!((bb.max.x - 2.0).abs() < 1e-9 && (bb.max.y - 2.0).abs() < 1e-9);
    assert_eq!(m.faces.iter().filter(|f| f.has_tag("end")).count(), 2);
    // (8 + 1) arc vertices for each of the 4 profile corners.
    assert_eq!(m.verts.len(), 36);
}

#[test]
fn open_profile_closes_to_the_axis_and_negative_angles_turn_clockwise() {
    // Open profile: auto-closed to the axis at both ends, so the end faces include the axis.
    let prof = [(1.0, 0.0), (1.0, 0.5), (0.5, 1.0)];
    let half = make_revolve_angle(&prof, 24, 180.0, 1).expect("half");
    assert_solid("half", &half);
    let full = make_revolve(&prof, 24, 1).expect("full");
    // Half of the 24-gon revolve: identical chord wedges.
    assert!((2.0 * half.signed_volume() - full.signed_volume()).abs() < 1e-9);

    let cw = make_revolve_angle(&prof, 24, -90.0, 1).expect("clockwise");
    assert_solid("cw", &cw);
    let bb = cw.aabb();
    assert!(bb.max.y.abs() < 1e-9 && bb.min.y < -0.99, "clockwise quarter lies in -Y: {bb:?}");
    assert!((4.0 * cw.signed_volume() - full.signed_volume()).abs() < 1e-9);
}

#[test]
fn reflex_turn_of_an_off_axis_l_profile() {
    let prof = [(0.5, 0.0), (2.0, 0.0), (2.0, 0.3), (0.8, 0.3), (0.8, 1.5), (0.5, 1.5), (0.5, 0.0)];
    let m = make_revolve_angle(&prof, 48, 270.0, 1).expect("revolve");
    assert_solid("L", &m);
    let want = chordal_volume(&prof[..6], 36, 2.0 * PI / 48.0);
    assert!((m.signed_volume() - want).abs() < 1e-9);
}

#[test]
fn full_turn_and_bad_input() {
    let prof = [(1.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0), (1.0, 0.0)];
    let full = make_revolve(&prof, 32, 1).unwrap();
    let same = make_revolve_angle(&prof, 32, 360.0, 1).unwrap();
    assert_eq!(full.verts, same.verts, "360 degrees is the plain full revolve");
    for (angle, needle) in [(0.0, "non-zero"), (400.0, "-360..=360"), (f64::NAN, "non-zero")] {
        let err = make_revolve_angle(&prof, 32, angle, 1).expect_err("angle");
        assert!(err.contains(needle), "{angle}: {err}");
    }
    let bow = [(1.0, 0.0), (2.0, 1.0), (2.0, 0.0), (1.0, 1.2), (1.0, 0.0)];
    let err = make_revolve_angle(&bow, 32, 90.0, 1).expect_err("crossing");
    assert!(err.contains("crosses itself"), "{err}");
    let line = [(1.0, 0.0), (2.0, 0.0), (1.0, 0.0)];
    assert!(make_revolve_angle(&line, 32, 90.0, 1).is_err());
}
