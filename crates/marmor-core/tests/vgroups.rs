//! Vertex groups (parity backlog F3): Blender's weight tools on float point layers.

use marmor_core::attributes as at;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::make_box;
use marmor_core::vgroups::{self as vg, AssignMode};

fn cube() -> PolyMesh {
    make_box(2.0, 2.0, 2.0, 1)
}

fn weights(m: &PolyMesh, name: &str) -> Vec<f64> {
    at::point_weights(m, name).expect("group exists")
}

#[test]
fn assign_modes_and_weight_tools() {
    let mut m = cube();
    let top: Vec<(usize, f64)> = (0..m.verts.len()).filter(|&v| m.verts[v].z > 0.0).map(|v| (v, 0.6)).collect();
    assert_eq!(vg::assign(&mut m, "g", &top, AssignMode::Replace).unwrap(), 4);
    vg::assign(&mut m, "g", &top, AssignMode::Add).unwrap();
    let w = weights(&m, "g");
    for (v, p) in m.verts.iter().enumerate() {
        assert_eq!(w[v], if p.z > 0.0 { 1.0 } else { 0.0 }, "add clamps at 1");
    }
    assert_eq!(at::layer(&m, "g").unwrap().describe(), "g(vgroup)");
    vg::assign(&mut m, "g", &top, AssignMode::Subtract).unwrap();
    let w = weights(&m, "g");
    assert!(w.iter().all(|&x| (x - if x > 0.0 { 0.4 } else { 0.0 }).abs() < 1e-6));
    // Normalize: largest -> 1.
    let max = vg::normalize(&mut m, "g").unwrap();
    assert!((max - 0.4).abs() < 1e-6);
    assert!(weights(&m, "g").iter().all(|&x| x == 0.0 || (x - 1.0).abs() < 1e-6));
    // Invert, levels, clean, quantize.
    vg::invert(&mut m, "g", true, true).unwrap(); // members 1 -> 0 leave, non-members join at 1
    let w = weights(&m, "g");
    for (v, p) in m.verts.iter().enumerate() {
        assert!((w[v] - if p.z > 0.0 { 0.0 } else { 1.0 }).abs() < 1e-6);
    }
    vg::levels(&mut m, "g", -0.25, 0.5).unwrap(); // (w - 0.25) * 0.5: 1 -> 0.375, 0 -> 0 (clamped)
    let w = weights(&m, "g");
    for (v, p) in m.verts.iter().enumerate() {
        assert!((w[v] - if p.z > 0.0 { 0.0 } else { 0.375 }).abs() < 1e-6, "{}", w[v]);
    }
    vg::quantize(&mut m, "g", 4).unwrap(); // 0.375 -> 0.5 (round half away from zero at 1.5/4)
    assert!(weights(&m, "g").iter().all(|&x| x == 0.0 || (x - 0.5).abs() < 1e-6));
    assert_eq!(vg::clean(&mut m, "g", 0.6, false).unwrap(), 4);
    assert!(weights(&m, "g").iter().all(|&x| x == 0.0));
    assert_eq!(m.verts, cube().verts, "weight tools never move vertices");
    assert!(vg::members(&m, "g").unwrap().iter().all(|&x| !x), "clean removed every member");
}

#[test]
fn membership_is_separate_from_weight() {
    // Blender keeps "in the group with weight 0" apart from "not in the group": a weight-0 member
    // is selected by vg:g, keeps its weight through Invert(add=false) and is not re-added.
    let mut m = cube();
    let top: Vec<(usize, f64)> = (0..8).filter(|&v| m.verts[v].z > 0.0).map(|v| (v, 0.0)).collect();
    vg::assign(&mut m, "g", &top, AssignMode::Replace).unwrap();
    let mem = vg::members(&m, "g").unwrap();
    for (v, p) in m.verts.iter().enumerate() {
        assert_eq!(mem[v], p.z > 0.0, "weight-0 assignment makes members");
    }
    assert!(at::layer(&m, &at::members_name("g")).is_some());
    let listed = at::summary(&m).unwrap_or_default();
    assert!(!listed.contains("!m"), "the membership layer is hidden: {listed}");
    // Invert without auto-add / auto-remove: members 0 -> 1, non-members untouched.
    vg::invert(&mut m, "g", false, false).unwrap();
    let w = weights(&m, "g");
    for (v, p) in m.verts.iter().enumerate() {
        assert_eq!(w[v], if p.z > 0.0 { 1.0 } else { 0.0 });
    }
    // Levels only touch members; the hidden layer goes when the group goes.
    vg::levels(&mut m, "g", 0.0, 0.25).unwrap();
    assert!(weights(&m, "g").iter().all(|&x| x == 0.0 || x == 0.25));
    at::remove(&mut m, "g");
    assert!(at::layer(&m, &at::members_name("g")).is_none());
}

#[test]
fn membership_survives_subdivision_with_any_rule() {
    // A new vertex is a member when any vertex it is made from is (Blender's interpolation of
    // deform-vert lists): the ring between top members (w=0) and bottom non-members joins.
    let mut m = cube();
    let top: Vec<(usize, f64)> = (0..8).filter(|&v| m.verts[v].z > 0.0).map(|v| (v, 0.0)).collect();
    vg::assign(&mut m, "g", &top, AssignMode::Replace).unwrap();
    let s = marmor_core::attr_tools::subsurf(&m, 1, None, 1);
    let mem = vg::members(&s, "g").unwrap();
    for (v, p) in s.verts.iter().enumerate() {
        // Layers ride the flat-subdivided positions on the coarse faces: the bottom face's corners,
        // edge midpoints and centre come from bottom vertices only; side vertices touch the top.
        let bottom_only = p.z < -0.3;
        assert_eq!(mem[v], !bottom_only, "v{v} at {p:?}");
    }
}

#[test]
fn smooth_averages_neighbours() {
    let mut m = cube();
    let v0 = (0..8).find(|&v| m.verts[v].x > 0.0 && m.verts[v].y > 0.0 && m.verts[v].z > 0.0).unwrap();
    vg::assign(&mut m, "g", &[(v0, 1.0)], AssignMode::Replace).unwrap();
    vg::smooth(&mut m, "g", 0.5, 1, 0.0).unwrap();
    let w = weights(&m, "g");
    // v0: 1 + 0.5 * (0 - 1) = 0.5; its three edge neighbours: 0 + 0.5 * (1/3) = 1/6; the rest 0.
    let adj = marmor_core::deformers::neighbours(&m);
    for (v, &wv) in w.iter().enumerate().take(8) {
        let want = if v == v0 {
            0.5
        } else if adj[v0].contains(&v) {
            1.0 / 6.0
        } else {
            0.0
        };
        assert!((wv - want).abs() < 1e-6, "v{v}: {wv} vs {want}");
    }
}

#[test]
fn normalize_all_and_limit_total() {
    let mut m = cube();
    let all: Vec<usize> = (0..8).collect();
    for (name, w) in [("a", 0.6), ("b", 0.3), ("c", 0.1)] {
        let pairs: Vec<(usize, f64)> = all.iter().map(|&v| (v, w)).collect();
        vg::assign(&mut m, name, &pairs, AssignMode::Replace).unwrap();
    }
    assert_eq!(vg::limit_total(&mut m, 2).unwrap(), 8, "the smallest of three goes on every vertex");
    assert!(weights(&m, "c").iter().all(|&x| x == 0.0));
    assert_eq!(vg::normalize_all(&mut m, None).unwrap(), 8);
    let (a, b) = (weights(&m, "a"), weights(&m, "b"));
    for v in 0..8 {
        assert!((a[v] - 2.0 / 3.0).abs() < 1e-6 && (b[v] - 1.0 / 3.0).abs() < 1e-6);
    }
}

#[test]
fn mirror_swaps_left_and_right_groups() {
    let mut m = cube();
    let left: Vec<(usize, f64)> = (0..8).filter(|&v| m.verts[v].x < 0.0).map(|v| (v, 0.25 + 0.5 * (m.verts[v].z > 0.0) as u8 as f64)).collect();
    vg::assign(&mut m, "arm.L", &left, AssignMode::Replace).unwrap();
    vg::ensure(&mut m, "arm.R").unwrap();
    assert_eq!(vg::flip_name("arm.L").as_deref(), Some("arm.R"));
    assert_eq!(vg::flip_name("LeftHand").as_deref(), Some("RightHand"));
    assert_eq!(vg::mirror(&mut m, "arm.L", 0, true, false).unwrap(), 4, "four mirror pairs");
    let (l, r) = (weights(&m, "arm.L"), weights(&m, "arm.R"));
    for (v, p) in m.verts.iter().enumerate() {
        let want_r = if p.x > 0.0 { 0.25 + 0.5 * (p.z > 0.0) as u8 as f64 } else { 0.0 };
        assert!((r[v] - want_r).abs() < 1e-6, "arm.R v{v}");
        assert_eq!(l[v], 0.0, "arm.L took arm.R's (empty) mirror");
    }
    // Without a counterpart the group mirrors onto itself.
    let mut m2 = cube();
    vg::assign(&mut m2, "solo", &left, AssignMode::Replace).unwrap();
    vg::mirror(&mut m2, "solo", 0, true, false).unwrap();
    let s = weights(&m2, "solo");
    for (v, p) in m2.verts.iter().enumerate() {
        let want = if p.x > 0.0 { 0.25 + 0.5 * (p.z > 0.0) as u8 as f64 } else { 0.0 };
        assert!((s[v] - want).abs() < 1e-6);
    }
}

#[test]
fn blend_deform_scales_each_move_by_its_weight() {
    let m = cube();
    let mut moved = m.clone();
    for p in &mut moved.verts {
        p.z += 1.0;
    }
    let w: Vec<f64> = m.verts.iter().map(|p| if p.z > 0.0 { 0.5 } else { 0.0 }).collect();
    let out = vg::blend_deform(&m, &moved, &w, "test").unwrap();
    for (a, b) in m.verts.iter().zip(&out.verts) {
        let dz = if a.z > 0.0 { 0.5 } else { 0.0 };
        assert!((b.z - a.z - dz).abs() < 1e-9 && (b.x - a.x).abs() < 1e-12);
    }
    assert!((out.signed_volume() - 4.0 * 2.5).abs() < 1e-9);
}

#[test]
fn group_weights_survive_subdivision() {
    let mut m = cube();
    let pairs: Vec<(usize, f64)> = (0..8).map(|v| (v, 0.5 * m.verts[v].z + 0.5)).collect();
    vg::assign(&mut m, "g", &pairs, AssignMode::Replace).unwrap();
    let s = marmor_core::attr_tools::subsurf(&m, 2, None, 1);
    let w = weights(&s, "g");
    assert_eq!(at::layer(&s, "g").unwrap().role, at::Role::VertexGroup);
    // Bilinear carry of a linear field: every new vertex gets the value of its flat-subdivided
    // position, which lies in 0..1 and is symmetric in z.
    let total: f64 = w.iter().sum();
    assert!((total / w.len() as f64 - 0.5).abs() < 1e-6, "mean weight stays 0.5");
    assert!(w.iter().all(|&x| (0.0..=1.0).contains(&x)));
}
