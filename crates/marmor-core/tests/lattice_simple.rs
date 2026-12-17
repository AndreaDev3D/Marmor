//! Lattices of any resolution (D4) and Simple Deform limits, origin and locks (D6).

use marmor_core::fmath::Fmath;
use marmor_core::deform::deform_simple;
use marmor_core::deformers::{self as df, Influence, Lattice, LatticeInterp, SimpleMode, SimpleOpts};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh_tools::subdivide;
use marmor_core::selection::VertSelector;
use marmor_core::PolyMesh;

const BUDGET: usize = 1_000_000;

fn cube(levels: usize) -> PolyMesh {
    subdivide(&marmor_core::primitives::make_box(2.0, 2.0, 2.0, 1), levels, BUDGET, 1).expect("test fixture is valid")
}

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0 && inv.consistent_winding, "{inv:?}");
    assert!(m.signed_volume() > 0.0);
}

fn lattice(res: [usize; 3], interp: LatticeInterp) -> Lattice {
    Lattice::rest(res, Vec3::splat(-1.0), Vec3::splat(1.0), interp).expect("test fixture is valid")
}

#[test]
fn rest_lattice_changes_nothing() {
    let c = cube(2);
    for interp in [LatticeInterp::Linear, LatticeInterp::BSpline] {
        let out = df::lattice_deform(&c, &lattice([4, 3, 5], interp), 0, &Influence::all(), BUDGET, 2).unwrap();
        for (p, q) in c.verts.iter().zip(&out.verts) {
            assert!((*p - *q).len() < 1e-12, "{interp:?} moved {p:?} to {q:?}");
        }
    }
}

#[test]
fn two_by_two_linear_is_the_trilinear_cage() {
    let mut l = lattice([2, 2, 2], LatticeInterp::Linear);
    let moved = [
        Vec3::new(-1.2, -1.0, -1.0),
        Vec3::new(1.0, -1.3, -1.0),
        Vec3::new(-1.0, 1.0, -0.8),
        Vec3::new(1.1, 1.0, -1.0),
        Vec3::new(-0.5, -0.5, 1.0),
        Vec3::new(0.5, -0.5, 1.2),
        Vec3::new(-0.5, 0.5, 1.0),
        Vec3::new(0.6, 0.4, 1.0),
    ];
    l.points = moved.to_vec();
    for k in 0..50 {
        let p = Vec3::new((k as f64 * 0.37).fract() * 2.0 - 1.0, (k as f64 * 0.61).fract() * 2.0 - 1.0, (k as f64 * 0.83).fract() * 2.0 - 1.0);
        let (u, v, w) = ((p.x + 1.0) / 2.0, (p.y + 1.0) / 2.0, (p.z + 1.0) / 2.0);
        let c00 = moved[0] * (1.0 - u) + moved[1] * u;
        let c10 = moved[2] * (1.0 - u) + moved[3] * u;
        let c01 = moved[4] * (1.0 - u) + moved[5] * u;
        let c11 = moved[6] * (1.0 - u) + moved[7] * u;
        let want = (c00 * (1.0 - v) + c10 * v) * (1.0 - w) + (c01 * (1.0 - v) + c11 * v) * w;
        assert!((p + l.displacement(p) - want).len() < 1e-12);
    }
}

#[test]
fn moving_the_centre_point_of_a_3x3x3_lattice() {
    let c = cube(2);
    for (interp, centre, corner) in [(LatticeInterp::Linear, 1.0, 0.0), (LatticeInterp::BSpline, 8.0 / 27.0, 1.0 / 216.0)] {
        let mut l = lattice([3, 3, 3], interp);
        let mid = l.index(1, 1, 1);
        l.points[mid] += Vec3::new(0.0, 0.0, 1.0);
        // The centre of the cube's top face is at lattice parameter (1, 1, 2): the centre point
        // pulls it by w(1)^2 * w(1 at distance 1) -> linear 0, bspline (2/3)^2 * 1/6.
        let d_mid = l.displacement(Vec3::ZERO);
        assert!((d_mid.z - centre).abs() < 1e-12, "{interp:?}: {d_mid:?}");
        let d_corner = l.displacement(Vec3::splat(1.0));
        assert!((d_corner.z - corner).abs() < 1e-12, "{interp:?}: {d_corner:?}");
        // Pulling up the middle point of the top layer raises the top face only.
        let mut top = lattice([3, 3, 3], interp);
        let ti = top.index(1, 1, 2);
        top.points[ti] += Vec3::new(0.0, 0.0, 0.5);
        let out = df::lattice_deform(&c, &top, 0, &Influence::all(), BUDGET, 2).unwrap();
        assert_solid(&out);
        assert!(out.signed_volume() > 8.0 + 1e-3, "{interp:?}: pulling up the top adds volume");
        assert!((out.aabb().min.z + 1.0).abs() < 1e-12, "{interp:?}: the bottom stays");
    }
}

#[test]
fn points_outside_follow_the_lattice_edge_and_selection_limits() {
    let l = {
        let mut l = lattice([2, 2, 2], LatticeInterp::Linear);
        for p in &mut l.points {
            *p += Vec3::new(0.0, 0.0, 0.5);
        }
        l
    };
    // Inside: the full offset; outside, Blender clamps to the nearest lattice points, so a
    // vertex beyond the grid follows its edge (it used to fade out).
    assert!((l.displacement(Vec3::ZERO).z - 0.5).abs() < 1e-12);
    assert!((l.displacement(Vec3::new(0.0, 0.0, 5.0)).z - 0.5).abs() < 1e-12);
    let c = cube(2);
    let infl = Influence { sel: Some(VertSelector::parse_simple("x>0.1").unwrap()), ..Default::default() };
    let out = df::lattice_deform(&c, &l, 0, &infl, BUDGET, 2);
    // Moving half the cube up by 0.5 shears it: still a valid solid.
    let out = out.unwrap();
    for (p, q) in c.verts.iter().zip(&out.verts) {
        if p.x > 0.1 {
            assert!((q.z - p.z - 0.5).abs() < 1e-12);
        } else {
            assert_eq!(p, q);
        }
    }
    // Bad grids.
    assert!(Lattice::rest([0, 2, 2], Vec3::ZERO, Vec3::splat(1.0), LatticeInterp::Linear).is_err());
    let mut bad = lattice([3, 3, 3], LatticeInterp::Linear);
    bad.points.pop();
    assert!(df::lattice_deform(&c, &bad, 0, &Influence::all(), BUDGET, 2).unwrap_err().contains("needs 27 points"));
}

#[test]
fn blender_lattice_weights() {
    // Blender 5.1: a 3x3x3 B-spline lattice over the 2-unit cube, its top-centre point moved up
    // 0.6, moves the top-centre vertex by (2/3)^2 * 5/6 * 0.6 = 0.2222 (the old weights gave 0.178).
    let mut l = lattice([3, 3, 3], LatticeInterp::BSpline);
    let top = l.index(1, 1, 2);
    l.points[top] += Vec3::new(0.0, 0.0, 0.6);
    let d = l.displacement(Vec3::new(0.0, 0.0, 1.0));
    assert!((d.z - 0.6 * 4.0 / 9.0 * 5.0 / 6.0).abs() < 1e-12 && (d.z - 0.2222).abs() < 1e-4, "{d:?}");
    // A 2x2x4 B-spline lattice (scale 2.4, points moved at random) on the subdivided cube:
    // vertex positions measured in Blender 5.1 (float precision).
    let moved = [
        (-1.749822, -0.825026, -3.887007),
        (1.248237, -1.435985, -3.892576),
        (-1.156991, 1.148645, -3.800103),
        (1.552825, 1.330759, -4.267542),
        (-1.556511, -1.263916, -0.600135),
        (1.758634, -1.134347, -1.899033),
        (-0.799129, 1.095933, -1.091076),
        (1.499781, 1.390419, -1.226094),
        (-0.607130, -1.364919, 1.044287),
        (1.706738, -1.637086, 0.906886),
        (-0.724766, 0.575118, 1.684241),
        (1.480255, 1.103261, 0.892360),
        (-0.795750, -0.608627, 3.085465),
        (1.168914, -1.129303, 3.596662),
        (-1.443739, 0.701080, 3.723627),
        (1.649025, 0.578524, 3.211228),
    ];
    let mut l = Lattice::rest([2, 2, 4], Vec3::new(-1.2, -1.2, -3.6), Vec3::new(1.2, 1.2, 3.6), LatticeInterp::BSpline).unwrap();
    l.points = moved.iter().map(|&(x, y, z)| Vec3::new(x, y, z)).collect();
    for (rest, want) in [
        ((-1.0, -1.0, -1.0), (-0.956357, -1.060351, -0.873626)),
        ((2.0 / 3.0, 1.0, 1.0), (1.012175, 0.783101, 0.888166)),
        ((-1.0 / 3.0, 0.0, -1.0), (-0.120350, -0.062861, -1.001403)),
        ((1.0, 0.0, -1.0 / 3.0), (1.362613, -0.069712, -0.550169)),
        ((-1.0, 2.0 / 3.0, 2.0 / 3.0), (-0.637105, 0.371790, 0.806909)),
    ] {
        let p = Vec3::new(rest.0, rest.1, rest.2);
        let q = p + l.displacement(p);
        assert!((q - Vec3::new(want.0, want.1, want.2)).len() < 1e-5, "{p:?}: {q:?} vs Blender {want:?}");
    }
}

#[test]
fn blender_simple_deform_taper_and_stretch() {
    // Blender 5.1, 0.4 x 0.4 x 4 column: taper 0.5 gives half-widths 0.15 / 0.20 / 0.25 at
    // z = -2 / 0 / 2 (the factor is divided by the length, about the centre); stretch 0.3 makes
    // it 1.075x longer.
    let b = subdivide(&marmor_core::primitives::make_box(0.4, 0.4, 4.0, 1), 3, BUDGET, 1).unwrap();
    let t = df::deform_simple_ext(&b, SimpleMode::Taper, 'z', 0.0, 0.5, &SimpleOpts::default(), 2).unwrap();
    for (z, half) in [(-2.0, 0.15), (0.0, 0.2), (2.0, 0.25)] {
        let w = t.verts.iter().filter(|v| (v.z - z).abs() < 1e-9).map(|v| v.x.abs()).fold(0.0, f64::fmax);
        assert!((w - half).abs() < 1e-12, "z={z}: {w}");
    }
    assert!((t.signed_volume() - 0.653333).abs() < 1e-5);
    let s = df::deform_simple_ext(&b, SimpleMode::Stretch, 'z', 0.0, 0.3, &SimpleOpts::default(), 2).unwrap();
    assert!((s.aabb().size().z - 4.3).abs() < 1e-12);
}

#[test]
fn bend_axis_is_blenders_and_along_keeps_the_old_meaning() {
    // A Z column: Blender's Y bend (rotation about Y) curves it toward +X, as Marmor's original
    // deform_simple("bend", 'z') did; X bends it toward +Y.
    let b = subdivide(&marmor_core::primitives::make_box(0.4, 0.4, 4.0, 1), 3, BUDGET, 1).unwrap();
    let old = deform_simple(&b, "bend", 'z', 90.0, 0.0, 0, 2).unwrap();
    let y = df::deform_simple_ext(&b, SimpleMode::Bend, 'y', 90.0, 0.0, &SimpleOpts::default(), 2).unwrap();
    for (p, q) in old.verts.iter().zip(&y.verts) {
        assert!((*p - *q).len() < 1e-12);
    }
    assert!(y.aabb().max.x > 0.8, "{:?}", y.aabb());
    let x = df::deform_simple_ext(&b, SimpleMode::Bend, 'x', 90.0, 0.0, &SimpleOpts::default(), 2).unwrap();
    assert!(x.aabb().max.y > 0.8 && x.aabb().max.x < 0.2 + 1e-9, "{:?}", x.aabb());
    // An X bar bent in the XY plane: rotation about Z (Blender's default along X).
    let bar = subdivide(&marmor_core::primitives::make_box(4.0, 0.4, 0.4, 1), 3, BUDGET, 1).unwrap();
    let z = df::deform_simple_ext(&bar, SimpleMode::Bend, 'z', 90.0, 0.0, &SimpleOpts::default(), 2).unwrap();
    assert!(z.aabb().max.y > 0.8 && (z.aabb().size().z - 0.4).abs() < 1e-9, "{:?}", z.aabb());
    // ... and in the XZ plane with along= (about Y).
    let opts = SimpleOpts { along: Some('x'), ..Default::default() };
    let xz = df::deform_simple_ext(&bar, SimpleMode::Bend, 'y', 90.0, 0.0, &opts, 2).unwrap();
    assert!(xz.aabb().max.z > 0.8 && (xz.aabb().size().y - 0.4).abs() < 1e-9, "{:?}", xz.aabb());
    // along= must differ from the rotation axis and only applies to bend.
    let bad = SimpleOpts { along: Some('y'), ..Default::default() };
    assert!(df::deform_simple_ext(&bar, SimpleMode::Bend, 'y', 90.0, 0.0, &bad, 2).unwrap_err().contains("along="));
    assert!(df::deform_simple_ext(&bar, SimpleMode::Twist, 'x', 90.0, 0.0, &opts, 2).unwrap_err().contains("only applies to bend"));
}

#[test]
fn bend_limits_keep_the_rest_straight() {
    let b = marmor_core::primitives::make_box(0.4, 0.4, 4.0, 1);
    // Bend does not slice by default (Blender); subdivs= gives the part levels to curve through.
    let opts = SimpleOpts { limits: Some((0.5, 1.0)), subdivs: 8, ..Default::default() };
    let out = df::deform_simple_ext(&b, SimpleMode::Bend, 'y', 90.0, 0.0, &opts, 2).unwrap();
    assert_solid(&out);
    // The lower half (z <= 0, below the lower limit at the centre) does not move.
    let base = marmor_core::deform_slice::slice_for_deform(&b, 2, 8, 2).0;
    let mut lower = 0;
    for (p, q) in base.verts.iter().zip(&out.verts) {
        if p.z <= 1e-9 {
            assert!((*p - *q).len() < 1e-9, "{p:?} -> {q:?}");
            lower += 1;
        }
    }
    assert!(lower > 10);
    // The upper half turns by 90 degrees: the top ends up lying along +X.
    let bb = out.aabb();
    assert!(bb.max.x > 1.0, "{bb:?}");
    assert!(bb.max.z < 1.6, "{bb:?}");
}

#[test]
fn twist_about_an_origin_and_locks() {
    let b = marmor_core::primitives::make_box(1.0, 0.2, 2.0, 1);
    // Origin at the bottom: the bottom stays, the top turns by the full angle over the height.
    let opts = SimpleOpts { origin: Some(Vec3::new(0.0, 0.0, -1.0)), ..Default::default() };
    let out = df::deform_simple_ext(&b, SimpleMode::Twist, 'z', 90.0, 0.0, &opts, 2).unwrap();
    assert_solid(&out);
    let top: Vec<&Vec3> = out.verts.iter().filter(|p| p.z > 0.999).collect();
    assert!(top.iter().all(|p| p.x.abs() < 0.1 + 1e-9), "top turned 90 degrees");
    assert!(top.iter().any(|p| p.y.abs() > 0.5 - 1e-9), "top turned 90 degrees");
    let bottom: Vec<&Vec3> = out.verts.iter().filter(|p| p.z < -0.999).collect();
    assert!(bottom.iter().all(|p| p.y.abs() < 0.1 + 1e-9), "bottom unturned");
    // Taper with x locked: only y scales.
    let lock = SimpleOpts { lock: [true, false, false], ..Default::default() };
    let t = df::deform_simple_ext(&b, SimpleMode::Taper, 'z', 0.0, 1.0, &lock, 2).unwrap();
    let bb = t.aabb();
    assert!((bb.size().x - 1.0).abs() < 1e-9 && bb.size().y > 0.3, "{bb:?}");
    // Errors.
    let bad = SimpleOpts { lock: [false, false, true], ..Default::default() };
    assert!(df::deform_simple_ext(&b, SimpleMode::Taper, 'z', 0.0, 1.0, &bad, 2).unwrap_err().contains("deform axis"));
    let bad = SimpleOpts { limits: Some((0.7, 0.2)), ..Default::default() };
    assert!(df::deform_simple_ext(&b, SimpleMode::Bend, 'z', 30.0, 0.0, &bad, 2).unwrap_err().contains("limits"));
}
