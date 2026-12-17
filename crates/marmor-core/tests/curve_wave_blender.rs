//! Blender's Curve and Wave modifiers: vertex positions measured in Blender 5.1 on the same
//! meshes (float precision), reproduced to 1e-5.

use marmor_core::fmath::Fmath;
use marmor_core::deformers::{self as df, CurveAxis, CurveDeformOpts, WaveOpts};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh_tools::subdivide;
use marmor_core::PolyMesh;

const BUDGET: usize = 1_000_000;

fn bar(size: Vec3, at: Vec3, levels: usize) -> PolyMesh {
    let mut b = marmor_core::primitives::make_box(size.x, size.y, size.z, 1);
    for v in &mut b.verts {
        *v += at;
    }
    subdivide(&b, levels, BUDGET, 1).expect("test fixture is valid")
}

fn v(p: (f64, f64, f64)) -> Vec3 {
    Vec3::new(p.0, p.1, p.2)
}

/// (rest position, expected deformed position) pairs.
type RefPair = ((f64, f64, f64), (f64, f64, f64));

fn check(rest: &PolyMesh, out: &PolyMesh, refs: &[RefPair], name: &str) {
    assert_eq!(rest.faces.len(), out.faces.len(), "{name}: faces kept");
    let inv = MeshInvariants::compute(out);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0, "{name}: {inv:?}");
    for &(r, want) in refs {
        let i = rest.verts.iter().position(|p| (*p - v(r)).len() < 1e-9).unwrap_or_else(|| panic!("{name}: no vertex at {r:?}"));
        let got = out.verts[i];
        assert!((got - v(want)).len() < 1e-5, "{name}: {r:?} -> {got:?}, Blender {want:?}");
    }
}

const P5: [(f64, f64, f64); 5] = [(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (2.0, 0.3, 0.0), (3.0, 1.0, 0.0), (3.5, 2.0, 0.0)];
const P3D: [(f64, f64, f64); 5] = [(0.0, 0.0, 0.0), (1.0, 0.2, 0.3), (2.0, 1.0, 0.6), (2.5, 2.0, 1.5), (2.2, 3.0, 2.5)];

#[test]
fn curve_keeps_the_part_length_like_blender() {
    // QA case D_curve_poly_x: a 3-long bar on a 4.38-long path keeps its length (volume 0.477
    // as in Blender; the old stretch-to-fit gave 0.695).
    let rest = bar(Vec3::new(3.0, 0.4, 0.4), Vec3::new(1.5, 0.0, 0.0), 3);
    let path: Vec<Vec3> = P5.iter().map(|&p| v(p)).collect();
    let out = df::curve_deform(&rest, &path, &CurveDeformOpts::default(), 2).unwrap();
    check(
        &rest,
        &out,
        &[
            ((0.0, -0.2, -0.2), (0.0, -0.2, -0.2)),
            ((1.5, 0.2, -0.2), (1.421345, 0.335210, -0.2)),
            ((3.0, 0.2, 0.2), (2.643862, 0.991725, 0.2)),
        ],
        "poly_x",
    );
    assert!((out.signed_volume() - 0.477294).abs() < 2e-3, "{}", out.signed_volume());
}

#[test]
fn closed_path_tilt_radius_and_negative_axis() {
    let oct = [(2.0, 0.0, 0.0), (1.4, 1.4, 0.3), (0.0, 2.0, 0.0), (-1.4, 1.4, -0.3), (-2.0, 0.0, 0.0), (-1.4, -1.4, 0.3), (0.0, -2.0, 0.0), (1.4, -1.4, -0.3)];
    let rest = bar(Vec3::new(9.0, 0.3, 0.4), Vec3::new(4.5, 0.0, 0.0), 4);
    let path: Vec<Vec3> = oct.iter().map(|&p| v(p)).collect();
    let out = df::curve_deform(&rest, &path, &CurveDeformOpts { cyclic: true, ..Default::default() }, 2).unwrap();
    check(
        &rest,
        &out,
        &[
            ((0.0, -0.15, -0.2), (2.166943, 0.038992, -0.181961)),
            ((4.5, 0.15, -0.15), (-1.158126, 1.349158, -0.419708)),
            ((9.0, 0.15, 0.2), (-0.224624, -1.713139, 0.238801)),
        ],
        "closed",
    );
    let rest = bar(Vec3::new(0.4, 3.0, 0.3), Vec3::new(0.0, -1.5, 0.0), 3);
    let path: Vec<Vec3> = P3D.iter().map(|&p| v(p)).collect();
    let opts = CurveDeformOpts {
        axis: CurveAxis::NegY,
        tilt: [0.0f64, 30.0, 60.0, 90.0, 45.0].iter().map(|d| d.to_radians()).collect(),
        radius: vec![1.0, 1.2, 0.8, 1.0, 1.5],
        ..Default::default()
    };
    let out = df::curve_deform(&rest, &path, &opts, 2).unwrap();
    check(
        &rest,
        &out,
        &[
            ((-0.2, -3.0, -0.15), (2.162337, 1.324475, 1.175254)),
            ((0.15, -1.5, -0.15), (1.443351, 0.273188, 0.442106)),
            ((0.2, 0.0, 0.15), (0.080734, -0.187814, -0.143903)),
        ],
        "negy_tilt_radius",
    );
}

#[test]
fn bezier_ends_follow_the_handles() {
    // Blender: a Bezier spline (0,0,0) -> (3,1,1) with handles (1,0,0) and (2,1,0.5),
    // resolution 12.
    let ctrl = [v((0.0, 0.0, 0.0)), v((1.0, 0.0, 0.0)), v((2.0, 1.0, 0.5)), v((3.0, 1.0, 1.0))];
    let path = marmor_core::curves::eval_bezier_3d(&ctrl, 12).unwrap();
    let rest = bar(Vec3::new(3.0, 0.3, 0.3), Vec3::new(1.5, 0.0, 0.0), 3);
    let opts = CurveDeformOpts { end_dirs: Some((ctrl[1] - ctrl[0], ctrl[3] - ctrl[2])), ..Default::default() };
    let out = df::curve_deform(&rest, &path, &opts, 2).unwrap();
    check(
        &rest,
        &out,
        &[
            ((0.0, -0.15, -0.15), (0.0, -0.15, -0.15)),
            ((1.5, 0.15, -0.15), (1.368266, 0.591801, 0.121577)),
            ((3.0, 0.15, 0.15), (2.576682, 1.090115, 0.977762)),
        ],
        "bezier",
    );
}

#[test]
fn wave_matches_blender_profile_and_front() {
    // QA case wave_grid: 8 x 8 grid, height 0.2, width 1, time 3 (speed 0.25): the front is at
    // r = 0.75 + width = 1.75; beyond it the grid stays flat (the old version had 0.199-high
    // rings out to the edge). The crest is height * (1 - exp(-(width * narrowness)^2)).
    let g = marmor_core::surface::make_grid(8.0, 8.0, 80, 80, 1).unwrap();
    let o = WaveOpts { time: 3.0, height: 0.2, width: 1.0, ..Default::default() };
    let out = df::wave(&g, &o, BUDGET, 2).unwrap();
    let minfac = (-(1.5f64 * 1.5)).fexp();
    for (p, q) in g.verts.iter().zip(&out.verts) {
        let r = (p.x * p.x + p.y * p.y).sqrt();
        if r > 1.75 + 1e-9 {
            assert_eq!(q.z, p.z, "flat ahead of the front at r = {r}");
        }
        let s = r - 0.75;
        let s = (s - 1.0) % 2.0 + 1.0;
        let want = if s > -1.0 && s < 1.0 { 0.2 * ((-(s * 1.5) * (s * 1.5)).fexp() - minfac) } else { 0.0 };
        assert!((q.z - want).abs() < 1e-12, "r = {r}: {} vs {want}", q.z);
    }
    let top = out.verts.iter().map(|p| p.z).fold(0.0, f64::fmax);
    assert!((top - 0.2 * (1.0 - minfac)).abs() < 1e-3, "{top}");
    // After the lifetime the wave dies down over the damping time.
    let life = WaveOpts { time: 9.0, time_offset: 2.0, lifetime: 4.0, damping: 6.0, height: 0.3, ..Default::default() };
    let full = WaveOpts { lifetime: 0.0, ..life.clone() };
    let (a, b) = (df::wave(&g, &life, BUDGET, 2).unwrap(), df::wave(&g, &full, BUDGET, 2).unwrap());
    let k = 1.0 - (3.0f64 / 6.0).sqrt();
    for (p, q) in a.verts.iter().zip(&b.verts) {
        assert!((p.z - q.z * k).abs() < 1e-12);
    }
}
