//! U2 projections (cube / cylinder / sphere / view, UV Project, UV Warp) and U4 (lightmap pack,
//! follow active quads, smart project).

use marmor_core::fmath::Fmath;
use crate::uv_common;

use marmor_core::math::Vec3;
use marmor_core::primitives::{make_box, make_cylinder, make_sphere};
use marmor_core::surface::make_grid;
use marmor_core::uv_project::*;
use marmor_core::PolyMesh;
use uv_common::*;

fn face_with_normal(m: &PolyMesh, n: Vec3) -> usize {
    (0..m.faces.len()).find(|&f| m.face_normal(f).normalized().dot(n) > 0.999).expect("face")
}

fn uv_of(m: &PolyMesh, f: usize, p: Vec3) -> [f32; 2] {
    let k = m.faces[f].verts.iter().position(|&v| (m.verts[v] - p).len() < 1e-9).expect("corner");
    m.faces[f].uvs[k]
}

fn close(a: [f32; 2], b: [f64; 2]) -> bool {
    (a[0] as f64 - b[0]).abs() < 1e-5 && (a[1] as f64 - b[1]).abs() < 1e-5
}

#[test]
fn cube_projection_matches_blender_formula() {
    let src = make_box(2.0, 2.0, 2.0, 0);
    let mut m = src.clone();
    let o = ProjectOptions { kind: Projection::Cube, scale: Some(2.0), ..Default::default() };
    assert_eq!(project(&mut m, &o).unwrap(), 6);
    assert_same_geometry(&src, &m);
    // uv = 0.5 + (p - c) / size on the two axes the normal does not dominate.
    let top = face_with_normal(&m, Vec3::Z);
    assert!(close(uv_of(&m, top, Vec3::new(1.0, 1.0, 1.0)), [1.0, 1.0]));
    assert!(close(uv_of(&m, top, Vec3::new(-1.0, 1.0, 1.0)), [0.0, 1.0]));
    let right = face_with_normal(&m, Vec3::X);
    assert!(close(uv_of(&m, right, Vec3::new(1.0, -1.0, 1.0)), [0.0, 1.0]));
    let front = face_with_normal(&m, -Vec3::Y);
    assert!(close(uv_of(&m, front, Vec3::new(1.0, -1.0, -1.0)), [1.0, 0.0]));
    assert_uvs_in_unit_square(&m);
}

#[test]
fn cylinder_and_sphere_projection() {
    let mut m = make_cylinder(1.0, 2.0, 32, 0);
    let o = ProjectOptions { kind: Projection::Cylinder, ..Default::default() };
    project(&mut m, &o).unwrap();
    let side: Vec<usize> = (0..m.faces.len()).filter(|&f| m.face_normal(f).normalized().z.abs() < 0.1).collect();
    assert_eq!(side.len(), 32);
    for &f in &side {
        for (k, &v) in m.faces[f].verts.iter().enumerate() {
            let p = m.verts[v];
            let uv = m.faces[f].uvs[k];
            // v = (z + 1) / 2 for the unit radius, u = (1 - atan2(x, y) / pi) / 2 (mod the wrap fix).
            assert!((uv[1] as f64 - (p.z + 1.0) / 2.0).abs() < 1e-6);
            let u = (1.0 - p.x.fatan2(p.y) / std::f64::consts::PI) / 2.0;
            let du = (uv[0] as f64 - u).rem_euclid(1.0);
            assert!(!(1e-6..=1.0 - 1e-6).contains(&du), "u {} vs {u}", uv[0]);
        }
        let us: Vec<f32> = m.faces[f].uvs.iter().map(|q| q[0]).collect();
        let span = us.iter().cloned().fold(f32::MIN, f32::fmax) - us.iter().cloned().fold(f32::MAX, f32::fmin);
        assert!(span < 0.05, "a side face spans the seam: {span}");
    }
    // Side faces keep their orientation (the caps collapse to lines, as in Blender).
    for &f in &side {
        let u = &m.faces[f].uvs;
        let a: f64 = (0..u.len()).map(|i| {
            let (p, q) = (u[i], u[(i + 1) % u.len()]);
            p[0] as f64 * q[1] as f64 - q[0] as f64 * p[1] as f64
        }).sum();
        assert!(a > 0.0, "side face {f} flipped");
    }

    let mut s = make_sphere(1.0, 24, 12, 0);
    project(&mut s, &ProjectOptions { kind: Projection::Sphere, ..Default::default() }).unwrap();
    for (f, face) in s.faces.iter().enumerate() {
        for (k, &v) in face.verts.iter().enumerate() {
            let p = s.verts[v];
            let want = 1.0 - (p.z / p.len()).clamp(-1.0, 1.0).facos() / std::f64::consts::PI;
            assert!((s.faces[f].uvs[k][1] as f64 - want).abs() < 1e-6);
        }
    }
    // Blender's seam handling: the seam column spans u 1 - 1/24 .. 1, so the bounds are 0..1.
    let us: Vec<f32> = s.faces.iter().flat_map(|f| f.uvs.iter().map(|q| q[0])).collect();
    let (lo, hi) = (us.iter().cloned().fold(f32::MAX, f32::fmin), us.iter().cloned().fold(f32::MIN, f32::fmax));
    assert!(lo.abs() < 1e-6 && (hi - 1.0).abs() < 1e-6, "u bounds {lo}..{hi}");
    for face in s.faces.iter().filter(|f| f.verts.iter().all(|&v| s.verts[v].x.fhypot(s.verts[v].y) > 1e-9)) {
        let span = face.uvs.iter().map(|q| q[0]).fold(f32::MIN, f32::fmax) - face.uvs.iter().map(|q| q[0]).fold(f32::MAX, f32::fmin);
        assert!(span < 1.0 / 24.0 + 1e-5, "a face spans {span}");
    }
}

#[test]
fn project_from_view_and_bounds() {
    let mut m = make_box(4.0, 2.0, 1.0, 0);
    let o = ProjectOptions { kind: Projection::View, frame: Frame::named("top").unwrap(), ..Default::default() };
    project(&mut m, &o).unwrap();
    // Largest extent (4) spans the UV square; y is 2 wide, so v covers [0.25, 0.75].
    let top = face_with_normal(&m, Vec3::Z);
    assert!(close(uv_of(&m, top, Vec3::new(2.0, 1.0, 0.5)), [1.0, 0.75]));
    assert!(close(uv_of(&m, top, Vec3::new(-2.0, -1.0, 0.5)), [0.0, 0.25]));
    let o2 = ProjectOptions { scale_to_bounds: true, ..o.clone() };
    project(&mut m, &o2).unwrap();
    assert!(close(uv_of(&m, top, Vec3::new(-2.0, -1.0, 0.5)), [0.0, 0.0]));
    assert!(close(uv_of(&m, top, Vec3::new(2.0, 1.0, 0.5)), [1.0, 1.0]));
    // Front view: right = +x, up = +z.
    let o3 = ProjectOptions { kind: Projection::View, frame: Frame::named("front").unwrap(), scale: Some(4.0), ..Default::default() };
    project(&mut m, &o3).unwrap();
    let front = face_with_normal(&m, -Vec3::Y);
    assert!(close(uv_of(&m, front, Vec3::new(2.0, -1.0, 0.5)), [1.0, 0.625]));
}

#[test]
fn uv_project_modifier_picks_the_facing_projector() {
    let mut m = make_box(2.0, 2.0, 2.0, 0);
    let o = ProjectorOptions {
        projectors: vec![Projector::Direction(Vec3::Z), Projector::Direction(-Vec3::Y)],
        fov_deg: None,
        aspect: (1.0, 1.0),
        scale: (1.0, 1.0),
        size: Some(2.0),
        faces: None,
    };
    let counts = project_modifier(&mut m, &o).unwrap();
    // Top and front face their projectors; the other 4 faces tie or lean to one of them.
    assert_eq!(counts.iter().sum::<usize>(), 6);
    assert!(counts[0] >= 1 && counts[1] >= 1);
    let top = face_with_normal(&m, Vec3::Z);
    assert!(close(uv_of(&m, top, Vec3::new(1.0, 1.0, 1.0)), [1.0, 1.0]));
    let front = face_with_normal(&m, -Vec3::Y);
    assert!(close(uv_of(&m, front, Vec3::new(1.0, -1.0, 1.0)), [1.0, 1.0]));
    // A perspective projector at z = 3 looking down: the top face corners (depth 2) land at
    // 0.5 + 0.5 * x / (depth * tan(fov/2)).
    let mut m2 = make_box(2.0, 2.0, 2.0, 0);
    let o2 = ProjectorOptions {
        projectors: vec![Projector::Transform { pos: Vec3::new(0.0, 0.0, 3.0), rot_deg: Vec3::ZERO, scale: 1.0 }],
        fov_deg: Some(90.0),
        faces: None,
        ..o.clone()
    };
    project_modifier(&mut m2, &o2).unwrap();
    let top2 = face_with_normal(&m2, Vec3::Z);
    assert!(close(uv_of(&m2, top2, Vec3::new(1.0, 1.0, 1.0)), [0.75, 0.75]));
}

#[test]
fn uv_warp_offset_scale_rotate_and_transforms() {
    let mut m = make_box(2.0, 2.0, 2.0, 0);
    project(&mut m, &ProjectOptions { kind: Projection::Cube, scale: Some(2.0), ..Default::default() }).unwrap();
    let before = m.clone();
    let o = WarpOptions { offset: (0.1, 0.0), scale: (2.0, 1.0), rotate_deg: 90.0, ..Default::default() };
    assert_eq!(uv_warp(&mut m, &o).unwrap(), 6);
    for (fa, fb) in before.faces.iter().zip(&m.faces) {
        for (a, b) in fa.uvs.iter().zip(&fb.uvs) {
            // Blender's order: offset, rotate 90 deg about the centre, then scale (2, 1).
            let (du, dv) = (a[0] as f64 + 0.1 - 0.5, a[1] as f64 - 0.5);
            let want = [0.5 - 2.0 * dv, 0.5 + du];
            assert!(close(*b, want), "{b:?} vs {want:?}");
        }
    }
    // From an object at the origin to one moved by +0.25 in x and scaled by 2, about the centre
    // (0.5, 0.5) as Blender applies it: (uv - c) / 2 - (0.125, 0) + c.
    let mut m2 = before.clone();
    let from = Xform { pos: Vec3::ZERO, rot_deg: Vec3::ZERO, scale: 1.0 };
    let to = Xform { pos: Vec3::new(0.25, 0.0, 0.0), rot_deg: Vec3::ZERO, scale: 2.0 };
    uv_warp(&mut m2, &WarpOptions { from_to: Some((from, to)), ..Default::default() }).unwrap();
    for (fa, fb) in before.faces.iter().zip(&m2.faces) {
        for (a, b) in fa.uvs.iter().zip(&fb.uvs) {
            let want = [a[0] as f64 / 2.0 + 0.125, a[1] as f64 / 2.0 + 0.25];
            assert!(close(*b, want), "{b:?} vs {want:?}");
        }
    }
    let mut bare = make_box(1.0, 1.0, 1.0, 0);
    assert!(uv_warp(&mut bare, &WarpOptions::default()).is_err());
}

#[test]
fn lightmap_pack_gives_every_face_its_own_island() {
    let mut m = make_box(1.0, 2.0, 3.0, 0);
    let (n, util) = lightmap_pack(&mut m, 0.02, 12, None).unwrap();
    assert_eq!(n, 6);
    assert!(util > 0.4, "util {util}");
    assert_uvs_in_unit_square(&m);
    assert_eq!(assert_islands_disjoint(&m), 6);
    // Blender's power-of-two sizes: the 1 x 2, 1 x 3 and 2 x 3 sides all round to the same box
    // (as in Blender, see marmor-lang's uv_lightmap_blender test), each inset by the margin.
    for f in &m.faces {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in &f.uvs {
            lo = [lo[0].fmin(p[0]), lo[1].fmin(p[1])];
            hi = [hi[0].fmax(p[0]), hi[1].fmax(p[1])];
        }
        assert!((hi[0] - lo[0] - (1.0 / 3.0 - 0.04)).abs() < 1e-4, "{lo:?}..{hi:?}");
        assert!((hi[1] - lo[1] - (1.0 / 3.0 - 0.04)).abs() < 1e-4, "{lo:?}..{hi:?}");
    }
}

#[test]
fn follow_active_quads_lays_out_a_grid() {
    let mut m = make_grid(4.0, 2.0, 8, 4, 0).unwrap();
    m.faces.iter_mut().for_each(|f| f.uvs.clear());
    let seed = 0;
    assert_eq!(follow_active_quads(&mut m, seed, FollowMode::Length, None).unwrap(), 32);
    assert_uvs_in_unit_square(&m);
    assert_eq!(count_flipped(&m), 0);
    // Every quad is an axis-aligned 0.125 x 0.125 square in a 4 x 2 layout scaled to width 1.
    for f in &m.faces {
        let us: Vec<f64> = f.uvs.iter().map(|q| q[0] as f64).collect();
        let vs: Vec<f64> = f.uvs.iter().map(|q| q[1] as f64).collect();
        let w = us.iter().cloned().fold(f64::MIN, f64::fmax) - us.iter().cloned().fold(f64::MAX, f64::fmin);
        let h = vs.iter().cloned().fold(f64::MIN, f64::fmax) - vs.iter().cloned().fold(f64::MAX, f64::fmin);
        assert!((w - 0.125).abs() < 1e-5 && (h - 0.125).abs() < 1e-5, "{w} {h}");
    }
    // With UVs on the active face, the layout follows them: stretch the seed 2x in U.
    let mut g = make_grid(2.0, 2.0, 2, 2, 0).unwrap();
    g.faces.iter_mut().for_each(|f| f.uvs.clear());
    let s0 = g.faces[0].verts.clone();
    let p0 = g.verts[s0[0]];
    g.faces[0].uvs = s0.iter().map(|&v| { let d = g.verts[v] - p0; [(d.x * 0.5) as f32, (d.y * 0.25) as f32] }).collect();
    assert_eq!(follow_active_quads(&mut g, 0, FollowMode::Length, None).unwrap(), 4);
    for f in &g.faces {
        for (k, &v) in f.verts.iter().enumerate() {
            let d = g.verts[v] - p0;
            assert!(close(f.uvs[k], [d.x * 0.5, d.y * 0.25]), "{:?} at {d:?}", f.uvs[k]);
        }
    }
    let mut even = make_grid(4.0, 1.0, 4, 4, 0).unwrap();
    even.faces.iter_mut().for_each(|f| f.uvs.clear());
    follow_active_quads(&mut even, 0, FollowMode::Even, None).unwrap();
    for f in &even.faces {
        let us: Vec<f64> = f.uvs.iter().map(|q| q[0] as f64).collect();
        let w = us.iter().cloned().fold(f64::MIN, f64::fmax) - us.iter().cloned().fold(f64::MAX, f64::fmin);
        assert!((w - 0.25).abs() < 1e-5, "even mode makes the quads square: {w}");
    }
    let mut tri_box = make_cylinder(1.0, 1.0, 3, 0);
    let top = face_with_normal(&tri_box, Vec3::Z);
    assert!(follow_active_quads(&mut tri_box, top, FollowMode::Even, None).is_err());
}

#[test]
fn smart_project_box_and_cylinder() {
    let mut b = make_box(1.0, 2.0, 3.0, 0);
    let (dirs, islands, ang, _) = smart_project(&mut b, &SmartOptions { margin: 0.02, ..Default::default() }).unwrap();
    assert_eq!((dirs, islands), (6, 6));
    assert!(ang < 1e-3, "flat faces project without distortion: {ang}");
    assert_uvs_in_unit_square(&b);
    assert_eq!(assert_islands_disjoint(&b), 6);
    let mut c = make_cylinder(1.0, 2.0, 32, 0);
    let (dirs, islands, ang, _) = smart_project(&mut c, &SmartOptions::default()).unwrap();
    assert!((4..=10).contains(&dirs), "dirs {dirs}");
    assert!(islands >= dirs);
    assert!(ang < 15.0, "angle error {ang}");
    assert_uvs_in_unit_square(&c);
    assert_eq!(count_flipped(&c), 0);
    assert!(smart_project(&mut c, &SmartOptions { angle_deg: 0.0, ..Default::default() }).is_err());
}
