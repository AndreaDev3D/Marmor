//! `warp` (D7) and `wave` (D8).

use marmor_core::fmath::Fmath;
use marmor_core::deformers::{self as df, Influence, WarpFalloff, WarpOpts, WaveMotion, WaveOpts};
use marmor_core::edit::Falloff;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh_tools::subdivide;
use marmor_core::selection::VertSelector;
use marmor_core::PolyMesh;

const BUDGET: usize = 1_000_000;

fn cube(levels: usize) -> PolyMesh {
    subdivide(&marmor_core::primitives::make_box(2.0, 2.0, 2.0, 1), levels, BUDGET, 1).expect("test fixture is valid")
}

fn grid(n: usize) -> PolyMesh {
    marmor_core::surface::make_grid(8.0, 8.0, n, n, 1).expect("test fixture is valid")
}

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0 && inv.consistent_winding, "{inv:?}");
    assert!(m.signed_volume() > 0.0);
}

#[test]
fn warp_without_falloff_moves_rotates_and_scales_everything() {
    let c = cube(1);
    let o = WarpOpts { from: Vec3::ZERO, to: Vec3::new(0.0, 0.0, 0.5), falloff: WarpFalloff::None, ..Default::default() };
    let out = df::warp(&c, &o, BUDGET, 2).unwrap();
    for (p, q) in c.verts.iter().zip(&out.verts) {
        assert!((*q - (*p + Vec3::new(0.0, 0.0, 0.5))).len() < 1e-12);
    }
    let o = WarpOpts { rot_deg: Vec3::new(0.0, 0.0, 90.0), scale: Vec3::splat(2.0), falloff: WarpFalloff::None, ..Default::default() };
    let out = df::warp(&c, &o, BUDGET, 2).unwrap();
    assert_solid(&out);
    assert!((out.signed_volume() - 64.0).abs() < 1e-9);
    let o = WarpOpts { to: Vec3::new(0.0, 0.0, 0.5), falloff: WarpFalloff::None, strength: 0.5, ..Default::default() };
    let out = df::warp(&c, &o, BUDGET, 2).unwrap();
    assert!((out.aabb().max.z - 1.25).abs() < 1e-12);
}

#[test]
fn warp_falloff_pulls_near_the_from_point_only() {
    let g = grid(32);
    let o = WarpOpts {
        from: Vec3::ZERO,
        to: Vec3::new(0.0, 0.0, 1.0),
        radius: 2.0,
        falloff: WarpFalloff::Curve(Falloff::Smooth),
        ..Default::default()
    };
    let out = df::warp(&g, &o, BUDGET, 2).unwrap();
    assert!(out.surface);
    for (p, q) in g.verts.iter().zip(&out.verts) {
        let d = p.len();
        if d >= 2.0 {
            assert_eq!(p, q);
        } else {
            let t = 1.0 - d / 2.0;
            let want = t * t * (3.0 - 2.0 * t);
            assert!((q.z - want).abs() < 1e-12, "at {p:?}: {} vs {want}", q.z);
        }
    }
    // A selection limits it.
    let infl = Influence { sel: Some(VertSelector::parse_simple("x>0").unwrap()), ..Default::default() };
    let half = df::warp(&g, &WarpOpts { influence: infl, ..o.clone() }, BUDGET, 2).unwrap();
    assert!(half.verts.iter().zip(&g.verts).all(|(q, p)| p.x > 0.0 || q == p));
    assert!(df::warp(&g, &WarpOpts { radius: 0.0, ..o }, BUDGET, 2).is_err());
}

#[test]
fn wave_pulse_travels_with_time() {
    let g = grid(64);
    let base = WaveOpts { height: 0.5, width: 1.0, narrowness: 1.5, speed: 1.0, cyclic: false, ..Default::default() };
    let at = |m: &PolyMesh, x: f64, y: f64| {
        m.verts.iter().find(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9).map(|p| p.z).unwrap()
    };
    // Blender's crest: height * (1 - exp(-(narrowness * width)^2)).
    let crest = 0.5 * (1.0 - (-(1.5f64 * 1.0).powi(2)).fexp());
    let w0 = df::wave(&g, &base, BUDGET, 2).unwrap();
    assert!(w0.surface);
    assert!((at(&w0, 0.0, 0.0) - crest).abs() < 1e-6, "crest at the start");
    assert_eq!(at(&w0, 2.0, 0.0), 0.0);
    // At time 2 the ring has moved out to radius 2.
    let w2 = df::wave(&g, &WaveOpts { time: 2.0, ..base.clone() }, BUDGET, 2).unwrap();
    assert!((at(&w2, 2.0, 0.0) - crest).abs() < 1e-6 && (at(&w2, 0.0, 2.0) - crest).abs() < 1e-6);
    assert_eq!(at(&w2, 0.0, 0.0), 0.0);
    // Motion along X only: straight fronts.
    let wx = df::wave(&g, &WaveOpts { time: 2.0, motion: WaveMotion::X, ..base.clone() }, BUDGET, 2).unwrap();
    assert!((at(&wx, 2.0, 3.0) - crest).abs() < 1e-6);
    // Cyclic repeats every 2 * width behind the front; ahead of it the surface is flat.
    let wc = df::wave(&g, &WaveOpts { time: 2.0, cyclic: true, ..base.clone() }, BUDGET, 2).unwrap();
    assert!((at(&wc, 2.0, 0.0) - crest).abs() < 1e-6 && (at(&wc, 0.0, 0.0) - crest).abs() < 1e-6);
    assert_eq!(at(&wc, 4.0, 0.0), 0.0);
    // Falloff fades it out by that distance from the start.
    let wf = df::wave(&g, &WaveOpts { time: 2.0, cyclic: true, falloff: 3.0, ..base.clone() }, BUDGET, 2).unwrap();
    assert!((at(&wf, 2.0, 0.0) - crest / 3.0).abs() < 1e-6);
    assert_eq!(at(&wf, 4.0, 0.0), 0.0);
    assert!(df::wave(&g, &WaveOpts { width: 0.0, ..base }, BUDGET, 2).is_err());
}

#[test]
fn wave_along_normals_on_a_solid() {
    let c = cube(3);
    let o = WaveOpts { normals: true, height: 0.1, width: 0.5, speed: 0.0, ..Default::default() };
    let out = df::wave(&c, &o, BUDGET, 2).unwrap();
    assert_solid(&out);
    assert!(out.signed_volume() > 8.0);
}
