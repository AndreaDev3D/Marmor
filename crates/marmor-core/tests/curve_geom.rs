//! Curve geometry (parity backlog C2): radius per point, taper, tilt, half fill, ribbons, and the
//! twist closure of sweeps along closed paths.

use marmor_core::fmath::Fmath;
use marmor_core::curve_geom::{make_ribbon, make_sweep_shaped, make_tube_shaped, Along, CurveShape, TubeFill};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::primitives::{make_sweep, TubeCap};
use std::f64::consts::PI;

const FLAT: (TubeCap, TubeCap) = (TubeCap::Flat, TubeCap::Flat);

fn poly_area(r: f64, n: usize) -> f64 {
    0.5 * n as f64 * r * r * (2.0 * PI / n as f64).fsin()
}

fn line(len: f64, n: usize) -> Vec<Vec3> {
    (0..n).map(|i| Vec3::new(0.0, 0.0, len * i as f64 / (n - 1) as f64)).collect()
}

fn solid(m: &marmor_core::PolyMesh) -> MeshInvariants {
    let i = MeshInvariants::compute(m);
    assert!(i.is_valid_solid(), "{i:?}");
    i
}

#[test]
fn radius_per_point_makes_a_frustum_and_a_zero_end_makes_a_cone() {
    let shape = CurveShape { radius: Along::PerPoint(vec![1.0, 2.0]), ..CurveShape::default() };
    let m = make_tube_shaped(&line(3.0, 2), &shape, 24, false, FLAT, TubeFill::Full, 1).expect("frustum");
    let (a1, a2) = (poly_area(1.0, 24), poly_area(2.0, 24));
    let expected = 3.0 / 3.0 * (a1 + a2 + (a1 * a2).sqrt());
    assert!((solid(&m).volume - expected).abs() < 1e-9, "{} vs {expected}", solid(&m).volume);

    // Taper curve over several points: radius 1 x taper (1 -> 0) is a cone ending in a tip.
    let shape = CurveShape { radius: Along::Const(1.0), taper: Along::even(&[1.0, 0.0]), ..CurveShape::default() };
    let m = make_tube_shaped(&line(3.0, 7), &shape, 24, false, FLAT, TubeFill::Full, 1).expect("cone");
    let expected = 3.0 / 3.0 * poly_area(1.0, 24);
    assert!((solid(&m).volume - expected).abs() < 1e-9, "{} vs {expected}", solid(&m).volume);
    assert!(m.verts.iter().filter(|v| (v.z - 3.0).abs() < 1e-12).count() == 1, "one apex vertex");

    let bad = CurveShape { radius: Along::PerPoint(vec![1.0, 0.0, 1.0]), ..CurveShape::default() };
    let err = make_tube_shaped(&line(3.0, 3), &bad, 24, false, FLAT, TubeFill::Full, 1).unwrap_err();
    assert!(err.contains("only the ends"), "{err}");
}

#[test]
fn half_fill_is_a_d_section() {
    let path = vec![Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0)];
    let shape = CurveShape { radius: Along::Const(0.5), ..CurveShape::default() };
    let m = make_tube_shaped(&path, &shape, 24, false, FLAT, TubeFill::Half, 1).expect("half");
    let i = solid(&m);
    // Half of a 24-gon: 12 triangles of the full polygon.
    let expected = 4.0 * 0.5 * poly_area(0.5, 24);
    assert!((i.volume - expected).abs() < 1e-9, "{} vs {expected}", i.volume);
    let bb = m.aabb();
    assert!(bb.min.z.abs() < 1e-9 && (bb.max.z - 0.5).abs() < 1e-9, "flat side down for an XY path: {bb:?}");
}

#[test]
fn sweep_scale_per_point_and_tilt() {
    let sq = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)];
    let shape = CurveShape { radius: Along::PerPoint(vec![1.0, 1.0, 2.0, 2.0]), ..CurveShape::default() };
    let m = make_sweep_shaped(&sq, &line(3.0, 4), false, &shape, 1).expect("sweep");
    // 1x1 for z 0..1, then a frustum 1x1 -> 2x2 over z 1..2, then 2x2 for z 2..3.
    let expected = 1.0 + (1.0 + 4.0 + 2.0) / 3.0 + 4.0;
    assert!((solid(&m).volume - expected).abs() < 1e-9, "{}", solid(&m).volume);

    // Tilt 45 degrees rolls the square about the path: bbox grows to the diagonal.
    let tilt = CurveShape { tilt_deg: Along::Const(45.0), ..CurveShape::default() };
    let m = make_sweep_shaped(&sq, &line(2.0, 2), false, &tilt, 1).expect("tilt");
    let s = m.aabb().size();
    assert!((s.x - 2f64.sqrt()).abs() < 1e-9 && (s.y - 2f64.sqrt()).abs() < 1e-9, "{s:?}");
}

/// A closed loop that leaves the plane, so parallel transport comes back rolled.
fn wavy_loop(n: usize) -> Vec<Vec3> {
    (0..n)
        .map(|i| {
            let t = 2.0 * PI * i as f64 / n as f64;
            Vec3::new(3.0 * t.fcos(), 3.0 * t.fsin(), 1.5 * (2.0 * t).fsin())
        })
        .collect()
}

/// Largest roll between consecutive rings of a 4-point profile sweep (radians).
fn max_step_roll(m: &marmor_core::PolyMesh, path: &[Vec3], np: usize) -> f64 {
    let n = path.len();
    let ring = |i: usize| (m.verts[i * np] + m.verts[i * np + 2]) * 0.5;
    let side = |i: usize| (m.verts[i * np] - ring(i)).normalized();
    let mut worst: f64 = 0.0;
    for i in 0..n {
        let j = (i + 1) % n;
        let (a, b) = (side(i), side(j));
        let t = (path[j] - path[i]).normalized();
        // Compare after removing the tangent component.
        let pa = (a - t * a.dot(t)).normalized();
        let pb = (b - t * b.dot(t)).normalized();
        worst = worst.fmax(pa.dot(pb).clamp(-1.0, 1.0).facos());
    }
    worst
}

/// A trefoil knot: parallel transport around it comes back rolled by about 2.2 rad.
fn trefoil(n: usize) -> Vec<Vec3> {
    (0..n)
        .map(|i| {
            let t = 2.0 * PI * i as f64 / n as f64;
            Vec3::new(t.fsin() + 2.0 * (2.0 * t).fsin(), t.fcos() - 2.0 * (2.0 * t).fcos(), -(3.0 * t).fsin())
        })
        .collect()
}

#[test]
fn closed_sweep_spreads_the_twist_instead_of_snapping_at_the_seam() {
    let path = trefoil(64);
    let sq = [(-0.05, -0.05), (0.05, -0.05), (0.05, 0.05), (-0.05, 0.05)];
    let m = make_sweep(&sq, &path, true, 1).expect("closed sweep");
    solid(&m);
    // Without the correction the closing segment rolls by ~2.2 rad; spread out it is ~2.2 / 64.
    let worst = max_step_roll(&m, &path, 4);
    assert!(worst < 0.1, "a ring rolls {worst} rad against its neighbour");
    let shaped = make_sweep_shaped(&sq, &path, true, &CurveShape::default(), 1).expect("shaped closed sweep");
    solid(&shaped);
    assert!(max_step_roll(&shaped, &path, 4) < 0.1);
}

#[test]
fn tight_bends_are_refused_with_a_reason() {
    let path = vec![Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.3, 0.0), Vec3::new(0.0, 0.3, 0.0)];
    let shape = CurveShape { radius: Along::Const(0.5), ..CurveShape::default() };
    let err = make_tube_shaped(&path, &shape, 16, false, FLAT, TubeFill::Full, 1).unwrap_err();
    assert!(err.contains("too short") || err.contains("passes through itself"), "{err}");
}

#[test]
fn ribbons_are_open_surfaces_with_the_right_area() {
    let path = vec![Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(4.0, 0.0, 0.0)];
    let prof = [(0.0, 0.25), (0.0, -0.25)];
    let m = make_ribbon(&prof, &path, false, &CurveShape::default(), 1).expect("ribbon");
    let i = MeshInvariants::compute(&m);
    assert!(m.surface && i.is_valid_surface(), "{i:?}");
    assert!((i.surface_area - 4.0 * 0.5).abs() < 1e-9, "area {}", i.surface_area);
    let bb = m.aabb();
    assert!((bb.size().z - 0.5).abs() < 1e-9, "a flat path's ribbon stands up (Blender extrude)");
    let flat = CurveShape { tilt_deg: Along::Const(90.0), ..CurveShape::default() };
    let f = make_ribbon(&prof, &path, false, &flat, 1).expect("flat ribbon");
    assert!(f.aabb().size().z < 1e-9 && (f.aabb().size().y - 0.5).abs() < 1e-9, "tilt 90 lays it flat");

    let band = make_ribbon(&prof, &wavy_loop(48), true, &CurveShape::default(), 1).expect("band");
    let bi = MeshInvariants::compute(&band);
    assert!(band.surface && bi.is_valid_surface() && bi.boundary_loops == 2, "{bi:?}");
}

/// Blender 5.1: an extruded poly curve along (0,0,0) (2,0,0) (4,1,0), Extrude 0.2, has the same
/// six vertices and its faces point to the left of the direction of travel (signed volume
/// -0.266667).
#[test]
fn ribbon_faces_point_like_blenders_extruded_curve() {
    let path = vec![Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(4.0, 1.0, 0.0)];
    // Profile from bottom to top, as Blender extrudes (profile y points up).
    let m = make_ribbon(&[(0.0, -0.2), (0.0, 0.2)], &path, false, &CurveShape::default(), 1).expect("ribbon");
    let mut vol = 0.0;
    for f in &m.faces {
        let p: Vec<Vec3> = f.verts.iter().map(|&v| m.verts[v]).collect();
        for k in 1..p.len() - 1 {
            vol += p[0].dot(p[k].cross(p[k + 1])) / 6.0;
        }
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        let d = p[1] - p[0];
        let along = if d.z.abs() > 1e-9 { p[2] - p[1] } else { d };
        assert!(Vec3::Z.cross(along).dot(n) > 0.0, "face normal {n:?} must point left of the travel");
    }
    assert!((vol + 0.266667).abs() < 1e-6, "signed volume {vol}");
}

/// A sweep profile's y points up (+Z on a path along +X) and its x to the right of travel (-Y),
/// as Blender maps a bevel object.
#[test]
fn sweep_profile_y_points_up_like_blenders_bevel_object() {
    let path = vec![Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0)];
    let prof = [(0.0, 0.0), (0.1, 0.0), (0.1, 0.3), (0.0, 0.3)];
    for m in [make_sweep(&prof, &path, false, 1).expect("sweep"), make_sweep_shaped(&prof, &path, false, &CurveShape::default(), 1).expect("shaped")] {
        let bb = m.aabb();
        assert!((bb.min.z - 0.0).abs() < 1e-12 && (bb.max.z - 0.3).abs() < 1e-12, "z {:?}..{:?}", bb.min.z, bb.max.z);
        assert!((bb.min.y + 0.1).abs() < 1e-12 && bb.max.y.abs() < 1e-12, "y {:?}..{:?}", bb.min.y, bb.max.y);
    }
}

/// `Corners::Blender` places the unscaled section in Blender's minimum-twist frames: a ribbon
/// tilted 45 degrees has Blender 5.1's six vertices; the default mitre keeps the width at the turn.
#[test]
fn blender_corners_reproduce_blenders_vertices() {
    use marmor_core::curve_geom::Corners;
    let path = vec![Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(4.0, 1.0, 0.0)];
    let shape = CurveShape { tilt_deg: Along::Const(45.0), corners: Corners::Blender, ..CurveShape::default() };
    let m = make_ribbon(&[(0.0, -0.2), (0.0, 0.2)], &path, false, &shape, 1).expect("ribbon");
    let blender = [
        (0.0, 0.1414214, -0.1414213),
        (0.0, -0.1414214, 0.1414213),
        (1.9675081, 0.1376382, -0.1414213),
        (2.0324919, -0.1376382, 0.1414213),
        (3.9367545, 1.1264912, -0.1414213),
        (4.0632458, 0.8735089, 0.1414213),
    ];
    assert_eq!(m.verts.len(), 6);
    for b in blender {
        let b = Vec3::new(b.0, b.1, b.2);
        let d = m.verts.iter().map(|v| (*v - b).len()).fold(f64::INFINITY, f64::fmin);
        assert!(d < 1e-6, "Blender vertex {b:?} is {d} from the nearest Marmor vertex");
    }
    // The default mitre stretches the section at the turn instead (wider than 0.4 there).
    let tilted = CurveShape { tilt_deg: Along::Const(45.0), ..CurveShape::default() };
    let mitre = make_ribbon(&[(0.0, -0.2), (0.0, 0.2)], &path, false, &tilted, 1).expect("mitre");
    let (a, b) = (mitre.verts[2], mitre.verts[3]);
    assert!((a - b).len() > 0.4 + 1e-3, "mitre width {}", (a - b).len());
}
