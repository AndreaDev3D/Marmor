//! `mesh_tools::cast`: Blender's Cast modifier (sphere, cylinder, cuboid) and To Sphere.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::mesh_tools::{cast, CastShape};
use marmor_core::primitives::{make_box, make_icosphere};

const BUDGET: usize = 1_000_000;

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0, "{inv:?}");
    assert_eq!(inv.components, 1);
    assert!(inv.signed_volume > 0.0);
    assert!(!has_self_intersections(m));
}

#[test]
fn box_to_sphere_puts_every_vertex_on_the_mean_radius() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    let m = cast(&b, CastShape::Sphere, 1.0, 'z', 0.0, 3, BUDGET, 2).unwrap();
    assert_solid(&m);
    let d: Vec<f64> = m.verts.iter().map(|v| v.len()).collect();
    let mean = d.iter().sum::<f64>() / d.len() as f64;
    assert!(d.iter().all(|x| (x - mean).abs() < 1e-12), "all on one sphere");
    // The mean is taken before the cast, over the 3-level subdivided box (386 vertices).
    assert_eq!(m.verts.len(), 386);
    assert!(mean > 0.5 && mean < 0.75f64.sqrt());
    // Explicit radius.
    let m = cast(&b, CastShape::Sphere, 1.0, 'z', 2.0, 2, BUDGET, 2).unwrap();
    assert!(m.verts.iter().all(|v| (v.len() - 2.0).abs() < 1e-12));
    assert_solid(&m);
}

#[test]
fn half_factor_moves_half_way_along_the_ray() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    let m = cast(&b, CastShape::Sphere, 0.5, 'z', 1.0, 0, BUDGET, 2).unwrap();
    // Corners sit at sqrt(3)/2 and move half way to radius 1, keeping their direction.
    let want = 0.5 * (0.75f64.sqrt() + 1.0);
    for v in &m.verts {
        assert!((v.len() - want).abs() < 1e-12);
        assert!((v.x.abs() - v.y.abs()).abs() < 1e-12 && (v.y.abs() - v.z.abs()).abs() < 1e-12);
    }
    assert!((m.signed_volume() - (2.0 * want / 3f64.sqrt()).powi(3)).abs() < 1e-12, "still a cube, scaled");
    let same = cast(&b, CastShape::Sphere, 0.0, 'z', 0.0, 0, BUDGET, 2).unwrap();
    assert_eq!(same.verts, b.verts, "factor 0 leaves the part alone");
}

#[test]
fn cylinder_keeps_the_axis_coordinate() {
    let s = make_icosphere(1.0, 3, 1);
    let m = cast(&s, CastShape::Cylinder, 1.0, 'z', 0.6, 0, BUDGET, 2).unwrap();
    assert_solid(&m);
    let mut on_wall = 0;
    for (v, o) in m.verts.iter().zip(&s.verts) {
        assert!((v.z - o.z).abs() < 1e-12);
        let rxy = (v.x * v.x + v.y * v.y).sqrt();
        // The poles lie on the axis itself: no direction, so they stay put.
        assert!((rxy - 0.6).abs() < 1e-12 || rxy < 1e-12, "{v:?}");
        on_wall += usize::from(rxy > 0.3);
    }
    assert_eq!(on_wall, s.verts.len() - 2);
    // Chordal: inside the r=0.6, h=2 cylinder, outside the r=0.6 double cone that pole fans would give.
    let vol = m.signed_volume();
    assert!(vol < std::f64::consts::PI * 0.36 * 2.0 && vol > 0.8 * std::f64::consts::PI * 0.36 * 2.0, "{vol}");
    let mx = cast(&s, CastShape::Cylinder, 1.0, 'x', 0.6, 0, BUDGET, 2).unwrap();
    assert_solid(&mx);
    assert!((mx.aabb().size().x - 2.0).abs() < 1e-12, "an x cylinder keeps the x extent");
    assert!((mx.aabb().size().y - 1.2).abs() < 1e-9);
}

#[test]
fn sphere_to_cuboid() {
    let s = make_icosphere(1.0, 3, 1);
    let m = cast(&s, CastShape::Cuboid, 1.0, 'z', 0.8, 0, BUDGET, 2).unwrap();
    assert_solid(&m);
    for v in &m.verts {
        let inf = v.x.abs().fmax(v.y.abs()).fmax(v.z.abs());
        assert!((inf - 0.8).abs() < 1e-12, "{v:?}");
    }
    assert!(m.signed_volume() < 1.6f64.powi(3) && m.signed_volume() > 0.9 * 1.6f64.powi(3));
    // Default cuboid: the bounding box of the part.
    let m = cast(&s, CastShape::Cuboid, 1.0, 'z', 0.0, 0, BUDGET, 2).unwrap();
    let bb = s.aabb();
    assert_eq!(m.aabb().size(), bb.size());
}

#[test]
fn bad_input_and_folding_results_are_refused() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    assert!(cast(&b, CastShape::Sphere, f64::NAN, 'z', 0.0, 0, BUDGET, 2).unwrap_err().contains("finite"));
    assert!(cast(&b, CastShape::Sphere, 1.0, 'q', 0.0, 0, BUDGET, 2).unwrap_err().contains("axis"));
    assert!(cast(&b, CastShape::Sphere, 1.0, 'z', -1.0, 0, BUDGET, 2).unwrap_err().contains("radius"));
    assert!(CastShape::parse("cone").unwrap_err().contains("unknown shape"));
    // A factor far past 1 throws every corner through the centre: the cube turns inside out.
    let err = cast(&b, CastShape::Sphere, 3.0, 'z', 0.01, 0, BUDGET, 2).unwrap_err();
    assert!(err.contains("inside out") || err.contains("passes through"), "{err}");
    // A box cap's grid rings all land on the one cylinder rim at factor 1: zero-area faces.
    let err = cast(&b, CastShape::Cylinder, 1.0, 'z', 0.0, 2, BUDGET, 2).unwrap_err();
    assert!(err.contains("collapsed to zero area"), "{err}");
    let ok = cast(&b, CastShape::Cylinder, 0.9, 'z', 0.0, 2, BUDGET, 2).unwrap();
    assert_solid(&ok);
}
