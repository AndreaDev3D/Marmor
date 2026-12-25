//! `sdf(...)` values, the `sdf_*` operations, `to_mesh` and `offset` (parity backlog N3).

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};
use std::f64::consts::PI;

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).expect_err(src)
}

fn vol(s: &Scene, k: &str) -> f64 {
    let m = s.get_part(k).expect("test fixture is valid");
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid(), "{k}: NM={} B={}", inv.non_manifold_edges, inv.boundary_edges);
    m.signed_volume()
}

#[test]
fn offset_as_pipe_op_and_function() {
    let s = run("a = box(1, 0.6, 0.4) | offset(0.15)\n\
                 b = offset(box(1, 1, 1), -0.2)\n\
                 c = box(1, 0.6, 0.4) | offset(0.15, voxel=0.02)");
    let (a, b, c, d) = (1.0, 0.6, 0.4, 0.15);
    let exact = a * b * c + 2.0 * d * (a * b + b * c + c * a) + PI * d * d * (a + b + c) + 4.0 / 3.0 * PI * d * d * d;
    assert!((vol(&s, "a") / exact - 1.0).abs() < 0.01);
    assert!((vol(&s, "c") / exact - 1.0).abs() < 0.015);
    assert!((vol(&s, "b") - 0.216).abs() < 0.005);
}

#[test]
fn offset_joins_segments_and_adaptivity() {
    let s = run("r = box(2, 2, 2) | offset(0.2)\n\
                 r16 = box(2, 2, 2) | offset(0.2, segments=16)\n\
                 m = box(2, 2, 2) | offset(0.2, join=\"miter\")\n\
                 ch = offset(box(2, 2, 2), 0.2, join=\"chamfer\")\n\
                 l = box(2, 2, 2) | cut(box(1, 1, 3), at=(0.5, 0.5, 0)) | offset(0.2)\n\
                 l0 = box(2, 2, 2) | cut(box(1, 1, 3), at=(0.5, 0.5, 0)) | offset(0.2, adaptivity=0)");
    let faces = |k: &str| s.get_part(k).unwrap().faces.len();
    // Convex part: exact. Round: 6 faces + 12 strips of 8 + 8 corners of 64 triangles.
    assert_eq!(faces("r"), 614);
    assert_eq!(faces("r16"), 6 + 12 * 16 + 8 * 256);
    let rounded = 8.0 + 0.4 * 12.0 + PI * 0.04 * 6.0 + 4.0 / 3.0 * PI * 0.008;
    assert!(vol(&s, "r") < rounded && vol(&s, "r") > rounded * 0.999, "{}", vol(&s, "r"));
    assert!(vol(&s, "r16") > vol(&s, "r"));
    assert_eq!(faces("m"), 6);
    assert!((vol(&s, "m") - 2.4f64.powi(3)).abs() < 1e-9);
    assert_eq!(faces("ch"), 26);
    assert!((vol(&s, "ch") - (8.0 + 4.8 + 24.0 * 0.02 + 8.0 * 0.008 / 6.0)).abs() < 1e-9);
    // Not convex: the distance field, simplified in flat regions by default.
    assert!(faces("l") < faces("l0") / 2, "{} vs {}", faces("l"), faces("l0"));
    assert!((vol(&s, "l") - vol(&s, "l0")).abs() < 0.01 * vol(&s, "l0"));
    assert!(err("a = box(2,2,2) | cut(box(1,1,3), at=(0.5,0.5,0)) | offset(0.2, join=\"miter\")").contains("convex"));
    assert!(err("a = box(1,1,1) | offset(0.2, join=\"wavy\")").contains("join"));
    assert!(err("a = box(1,1,1) | offset(0.2, segments=0)").contains("segments"));
    assert!(err("a = box(1,1,1) | offset(0.2, adaptivity=2)").contains("adaptivity"));
}

#[test]
fn sdf_values_combine_and_mesh() {
    let s = run("_a = sphere(1, segs=48)\n\
                 _b = sphere(0.8, segs=48, at=(1, 0, 0))\n\
                 sharp = to_mesh(sdf_union(_a, _b), voxel=0.04, threshold=0)\n\
                 soft = sdf(_a) | sdf_union(_b, blend=0.3) | to_mesh(voxel=0.04, threshold=0)\n\
                 bite = sdf(_a) | sdf_cut(_b, blend=0.1) | to_mesh(voxel=0.04, threshold=0)\n\
                 lens = to_mesh(sdf_intersect(_a, _b), voxel=0.04, threshold=0)\n\
                 hollow = sdf(_a) | sdf_shell(0.2) | to_mesh(voxel=0.04, threshold=0)\n\
                 rough = sdf(_a) | sdf_displace(0.1, \"noise\", scale=3, seed=2) | to_mesh(voxel=0.05, threshold=0)\n\
                 ripple = sdf(_a) | sdf_displace(expr=\"0.05*sin(8*z)\", bound=0.05) | to_mesh(voxel=0.04, threshold=0)\n\
                 soft2 = sdf(box(1, 1, 1)) | sdf_smooth(0.2) | to_mesh(voxel=0.03, threshold=0)\n\
                 grown = sdf(_a) | sdf_offset(0.1) | to_mesh(voxel=0.04, threshold=0, adaptivity=0.5)");
    let sharp = vol(&s, "sharp");
    assert!(vol(&s, "soft") > sharp * 1.005);
    assert!(vol(&s, "bite") < vol(&s, "lens") * 10.0 && vol(&s, "bite") > 0.0);
    assert!(vol(&s, "lens") < sharp);
    let h = vol(&s, "hollow");
    assert!(h > 1.5 && h < 2.5, "{h}");
    assert!(vol(&s, "rough") > 3.0);
    assert!((vol(&s, "ripple") / vol(&s, "sharp") - 1.0).abs() < 0.9);
    assert!(vol(&s, "soft2") < 1.0);
    assert!(vol(&s, "grown") > 4.5);
    // The sdf value itself is not a part.
    assert!(s.get_part("_a").is_err());
}

#[test]
fn sdf_usage_errors() {
    assert!(err("a = plane(1, 1) | offset(0.1)").contains("closed solid"));
    assert!(err("a = box(1, 1, 0.2) | offset(-0.15)").contains("removes the whole part"));
    assert!(err("a = offset(3, 0.1)").contains("closed part"));
    assert!(err("a = sdf(box(1,1,1)) | move(1, 0, 0)").contains("sdf value only takes"));
    assert!(err("a = sdf(box(1,1,1)) | sdf_displace(expr=\"0.1\")").contains("bound="));
    assert!(err("a = sdf_union(box(1,1,1), 3)").contains("sdf(...) value or a part"));
    assert!(err("a = sdf(box(1,1,1)) | sdf_shell(-1)").contains("> 0"));
    assert!(err("a = sdf(box(1,1,1)) | to_mesh(adaptivity=2)").contains("0..1"));
    assert!(err("a = sdf(box(1,1,1)) | to_mesh(voxel=0.0001)").contains("voxel"));
    assert!(err("a = sdf(box(1,1,1))\nb = a | bevel(\"all\", 0.1)").contains("sdf value only takes"));
}

#[test]
fn sdf_points_is_a_union_of_balls() {
    let s = run("two = sdf_points([(0, 0, 0), (0.3, 0, 0)], 0.2) | to_mesh(voxel=0.01, threshold=0)\n\
                 _b = box(2, 2, 0.2)\n\
                 blobs = sdf_points(scatter(_b, 20, mode=\"poisson\", seed=3), radius=0.15) | sdf_union(_b, blend=0.05) | to_mesh(voxel=0.04, threshold=0)");
    // Two balls of radius 0.2 whose centres are 0.3 apart: 2 * 4/3 pi r^3 minus the lens.
    let (r, d) = (0.2f64, 0.3f64);
    let exact = 2.0 * 4.0 / 3.0 * PI * r.powi(3) - PI * (4.0 * r + d) * (2.0 * r - d).powi(2) / 12.0;
    assert!((vol(&s, "two") / exact - 1.0).abs() < 0.01, "{} vs {exact}", vol(&s, "two"));
    assert!(vol(&s, "blobs") > 0.8);
    assert!(err("a = sdf_points([(0,0,0)], 0) | to_mesh()").contains("> 0"));
    assert!(err("a = sdf_points(3, 0.1)").contains("needs points"));
}

/// A thin rod across the grid stays round: where two sides of it share a voxel, the surface gains
/// no corner of the voxel.
#[test]
fn thin_slanted_rods_have_no_warts() {
    let s = run("a = sdf(tube([(0,0,0),(3,1.7,2.3)], r=0.13)) | sdf_union(tube([(0,0,0),(-2.2,2.6,1.1)], r=0.12), blend=0.1) | to_mesh(voxel=0.09, threshold=0)");
    let m = s.get_part("a").expect("test fixture is valid");
    let off = |p: marmor_core::math::Vec3, q: marmor_core::math::Vec3| {
        let t = (p.dot(q) / q.dot(q)).clamp(0.0, 1.0);
        (p - q * t).len()
    };
    let v = marmor_core::math::Vec3::new;
    let far = m.verts.iter().map(|p| off(*p, v(3.0, 1.7, 2.3)).fmin(off(*p, v(-2.2, 2.6, 1.1)))).fold(0.0, f64::fmax);
    // The rod's radius and less than half a voxel, plus the blend's fillet at the joint.
    assert!(far < 0.13 + 0.045 + 0.05, "{far}");
    assert!(vol(&s, "a") > 0.0);
}

/// Each shape is measured only near itself; the surface is the same as when a far shape is there.
#[test]
fn far_shapes_do_not_change_the_surface() {
    let near = "sdf(sphere(0.5)) | sdf_union(box(1.4,0.3,0.3), blend=0.15)";
    let s = run(&format!("a = {near} | to_mesh(voxel=0.05, threshold=0)\nb = {near} | sdf_union(sphere(0.2, at=(3,0,0))) | to_mesh(voxel=0.05, threshold=0)\nc = sdf(sphere(0.2, at=(3,0,0))) | to_mesh(voxel=0.05, threshold=0)"));
    let ball = vol(&s, "c");
    assert!((vol(&s, "b") - ball - vol(&s, "a")).abs() < 0.0015, "{} {}", vol(&s, "a"), vol(&s, "b") - ball);
}
