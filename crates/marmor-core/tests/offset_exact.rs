//! Exact offsets of convex parts (`offset(part, d, join=, segments=)`), round-2 item 6.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::offset_exact::{convex_planes, offset_convex, Join};
use marmor_core::primitives::{make_box, make_cylinder};
use marmor_core::sampling::MeshSampler;
use marmor_core::sdf::{offset_with, OffsetOpts};
use marmor_core::PolyMesh;
use std::f64::consts::{FRAC_PI_2, PI};

fn solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid(), "NM={} B={}", inv.non_manifold_edges, inv.boundary_edges);
}

fn dist_to_cube(p: Vec3) -> f64 {
    let q = Vec3::new((p.x.abs() - 1.0).fmax(0.0), (p.y.abs() - 1.0).fmax(0.0), (p.z.abs() - 1.0).fmax(0.0));
    q.len()
}

/// Largest |distance to the cube - d| over a barycentric grid on every face (a Hausdorff distance
/// to the analytic rounded cube).
fn hausdorff_rounded_cube(m: &PolyMesh, d: f64) -> f64 {
    let mut worst: f64 = 0.0;
    for fi in 0..m.faces.len() {
        for t in m.triangulate_face(fi) {
            let (a, b, c) = (m.verts[t[0]], m.verts[t[1]], m.verts[t[2]]);
            let n = 8;
            for i in 0..=n {
                for j in 0..=(n - i) {
                    let (u, v) = (i as f64 / n as f64, j as f64 / n as f64);
                    let p = a * (1.0 - u - v) + b * u + c * v;
                    worst = worst.fmax((dist_to_cube(p) - d).abs());
                }
            }
        }
    }
    worst
}

#[test]
fn round_offset_of_a_cube_is_on_the_rounded_cube() {
    let cube = make_box(2.0, 2.0, 2.0, 1);
    let d = 0.2;
    let exact = 8.0 + 2.0 * d * 12.0 + PI * d * d * 6.0 + 4.0 / 3.0 * PI * d * d * d;
    for (segs, faces) in [(8, 614), (4, 6 + 48 + 128)] {
        let m = offset_convex(&cube, d, Join::Round, segs, 2).unwrap().unwrap();
        solid(&m);
        assert_eq!(m.faces.len(), faces, "segments {segs}");
        // Every vertex is exactly on the rounded cube; facets stay within the chord sag of a step.
        assert!(m.verts.iter().all(|p| (dist_to_cube(*p) - d).abs() < 1e-12));
        let h = hausdorff_rounded_cube(&m, d);
        let step = FRAC_PI_2 / segs as f64;
        assert!(h <= d * (1.0 - step.fcos()) + 1e-12, "segments {segs}: {h}");
        let v = m.signed_volume();
        assert!(v < exact && v > exact * (1.0 - 2.0 * (1.0 - step.fcos())), "segments {segs}: {v} vs {exact}");
    }
    // Faces parallel to the cube's keep its tags.
    let m = offset_convex(&cube, d, Join::Round, 8, 2).unwrap().unwrap();
    let top: Vec<_> = m.faces.iter().filter(|f| f.tags.iter().any(|t| t == "top")).collect();
    assert_eq!(top.len(), 1);
}

#[test]
fn miter_chamfer_and_shrink_are_exact() {
    let cube = make_box(2.0, 2.0, 2.0, 1);
    let m = offset_convex(&cube, 0.2, Join::Miter, 8, 2).unwrap().unwrap();
    solid(&m);
    assert_eq!((m.verts.len(), m.faces.len()), (8, 6));
    assert!((m.signed_volume() - 2.4f64.powi(3)).abs() < 1e-12);
    let c = offset_convex(&cube, 0.2, Join::Chamfer, 8, 2).unwrap().unwrap();
    solid(&c);
    assert_eq!(c.faces.len(), 26);
    assert!((c.signed_volume() - (8.0 + 4.8 + 24.0 * 0.02 + 8.0 * 0.008 / 6.0)).abs() < 1e-12);
    // Shrinking a convex part is the intersection of its moved face planes, whatever the join.
    for j in [Join::Round, Join::Miter, Join::Chamfer] {
        let s = offset_convex(&cube, -0.2, j, 8, 2).unwrap().unwrap();
        solid(&s);
        assert!((s.signed_volume() - 1.6f64.powi(3)).abs() < 1e-12);
    }
    let e = offset_with(&make_box(1.0, 1.0, 0.2, 1), -0.15, &OffsetOpts::default(), 2).unwrap_err();
    assert!(e.contains("removes the whole part"), "{e}");
}

#[test]
fn cylinders_and_the_distance_field_route() {
    let cyl = make_cylinder(1.0, 2.0, 32, 1);
    assert!(convex_planes(&cyl).is_some());
    let m = offset_with(&cyl, 0.1, &OffsetOpts::default(), 2).unwrap();
    solid(&m);
    let s = MeshSampler::new(&cyl);
    assert!(m.verts.iter().all(|p| (s.closest(*p).unwrap().dist - 0.1).abs() < 1e-9));
    assert!(m.faces.len() < 3000, "{}", m.faces.len());
    // Not convex: the distance field, adaptively simplified by default; miter refuses.
    let l = marmor_core::boolean::boolean_op(&make_box(2.0, 2.0, 2.0, 1), &{
        let mut c = make_box(1.0, 1.0, 3.0, 2);
        c.translate(Vec3::new(0.5, 0.5, 0.0));
        c
    }, marmor_core::boolean::BoolOp::Difference, None, 3)
    .unwrap();
    assert!(convex_planes(&l).is_none());
    let a = offset_with(&l, 0.2, &OffsetOpts::default(), 4).unwrap();
    let b = offset_with(&l, 0.2, &OffsetOpts { adaptivity: Some(0.0), ..OffsetOpts::default() }, 4).unwrap();
    solid(&a);
    assert!(a.faces.len() * 2 < b.faces.len(), "{} vs {}", a.faces.len(), b.faces.len());
    assert!(offset_with(&l, 0.2, &OffsetOpts { join: Some(Join::Miter), ..OffsetOpts::default() }, 4).unwrap_err().contains("convex"));
}
