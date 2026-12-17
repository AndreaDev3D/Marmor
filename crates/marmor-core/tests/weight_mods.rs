//! Mask, Vertex Weight Edit / Mix / Proximity and Data Transfer (parity backlog F3, G5).

use marmor_core::fmath::Fmath;
use marmor_core::attributes as at;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::make_box;
use marmor_core::vgroups::{self as vg, AssignMode};
use marmor_core::weight_mods::{self as wm, Mapping, MixMode, MixOpts, MixSet, ProximityTarget, WeightCommon, WeightFalloff};

fn cube() -> PolyMesh {
    let b = make_box(2.0, 2.0, 2.0, 1);
    marmor_core::mesh_tools::subdivide(&b, 1, 1_000_000, 1).expect("subdivide")
}

fn assign_linear(m: &mut PolyMesh, name: &str) {
    let pairs: Vec<(usize, f64)> = (0..m.verts.len()).map(|v| (v, 0.5 * m.verts[v].z + 0.5)).collect();
    vg::assign(m, name, &pairs, AssignMode::Replace).expect("test fixture is valid");
}

#[test]
fn mask_drops_faces_with_a_vertex_outside_and_opens_the_solid() {
    let m = cube();
    let keep: Vec<bool> = m.verts.iter().map(|p| p.z > 0.5).collect();
    let (out, n) = wm::mask(&m, &keep).unwrap();
    assert_eq!(n, 24 - 4);
    assert_eq!(out.faces.len(), 4);
    assert_eq!(out.verts.len(), 9, "unused vertices are removed");
    assert!(out.surface);
    let all = vec![true; m.verts.len()];
    assert_eq!(wm::mask(&m, &all).unwrap().1, 0);
    assert!(wm::mask(&m, &vec![false; m.verts.len()]).is_err());
}

#[test]
fn falloff_curves_follow_blender() {
    for (f, x, y) in [
        (WeightFalloff::Linear, 0.3, 0.3),
        (WeightFalloff::Sharp, 0.3, 0.09),
        (WeightFalloff::Smooth, 0.3, 3.0 * 0.09 - 2.0 * 0.027),
        (WeightFalloff::Root, 0.25, 0.5),
        (WeightFalloff::Sphere, 0.5, 0.75f64.sqrt()),
        (WeightFalloff::Step, 0.49, 0.0),
        (WeightFalloff::Step, 0.5, 1.0),
    ] {
        assert!((f.map(x, 0) - y).abs() < 1e-12, "{f:?}({x})");
    }
}

#[test]
fn edit_mix_and_proximity() {
    let mut m = cube();
    assign_linear(&mut m, "a");
    let a0 = at::point_weights(&m, "a").unwrap();
    // Edit: invert the linear map on members (weight-0 members too), mixed at half influence.
    let mut e = m.clone();
    let o = wm::EditOpts { common: WeightCommon { invert_falloff: true, factor: 0.5, ..Default::default() }, ..Default::default() };
    wm::weight_edit(&mut e, "a", &o).unwrap();
    let ea = at::point_weights(&e, "a").unwrap();
    for i in 0..a0.len() {
        let want = 0.5 * a0[i] + 0.5 * (1.0 - a0[i]);
        assert!((ea[i] - want).abs() < 1e-6);
    }
    // Mix: a = max(a, b) on all vertices, b = 1 - a.
    let mut x = m.clone();
    let pairs: Vec<(usize, f64)> = (0..a0.len()).map(|v| (v, 1.0 - a0[v])).collect();
    vg::assign(&mut x, "b", &pairs, AssignMode::Replace).unwrap();
    wm::weight_mix(&mut x, "a", Some("b"), &MixOpts { mode: MixMode::Max, set: MixSet::All, ..Default::default() }).unwrap();
    let xa = at::point_weights(&x, "a").unwrap();
    for i in 0..a0.len() {
        assert!((xa[i] - a0[i].fmax(1.0 - a0[i])).abs() < 1e-6);
    }
    // Proximity to a point: 0 at distance <= 1, 1 at >= 3.
    let mut p = m.clone();
    let c = Vec3::new(0.0, 0.0, -1.0);
    // Only members change (Blender): a group without members stays empty.
    let mut empty = m.clone();
    vg::ensure(&mut empty, "near").unwrap();
    wm::weight_proximity(&mut empty, "near", &ProximityTarget::Point(c), 1.0, 3.0, &WeightCommon::default()).unwrap();
    assert!(vg::members(&empty, "near").unwrap().iter().all(|&x| !x));
    let all: Vec<(usize, f64)> = (0..m.verts.len()).map(|v| (v, 1.0)).collect();
    vg::assign(&mut p, "near", &all, AssignMode::Replace).unwrap();
    wm::weight_proximity(&mut p, "near", &ProximityTarget::Point(c), 1.0, 3.0, &WeightCommon::default()).unwrap();
    let pw = at::point_weights(&p, "near").unwrap();
    for (i, q) in p.verts.iter().enumerate() {
        let want = (((*q - c).len() - 1.0) / 2.0).clamp(0.0, 1.0);
        assert!((pw[i] - want).abs() < 1e-6);
    }
    assert_eq!(p.verts, m.verts, "weight modifiers never move vertices");
}

#[test]
fn data_transfer_interpolates_on_the_source_surface() {
    let mut src = make_box(2.0, 2.0, 2.0, 1);
    assign_linear(&mut src, "g");
    let mut dst = cube();
    let names = wm::data_transfer(&src, &mut dst, &|l| wm::is_vertex_group(l), Mapping::NearestFaceInterpolated).unwrap();
    assert_eq!(names, vec!["g".to_string()]);
    let g = at::point_weights(&dst, "g").unwrap();
    for (i, q) in dst.verts.iter().enumerate() {
        assert!((g[i] - (0.5 * q.z + 0.5)).abs() < 1e-6, "interpolated v{i}");
    }
    assert_eq!(at::layer(&dst, "g").unwrap().role, at::Role::VertexGroup);
    // Nearest vertex: the midpoints of the coarse cube's edges take an end's value (0 or 1).
    let mut near = cube();
    wm::data_transfer(&src, &mut near, &|_| true, Mapping::Nearest).unwrap();
    assert!(at::point_weights(&near, "g").unwrap().iter().all(|&x| x == 0.0 || x == 1.0));
    // Topology needs equal counts.
    let mut other = cube();
    assert!(wm::data_transfer(&src, &mut other, &|_| true, Mapping::Topology).is_err());
}

#[test]
fn solidify_thickness_follows_the_vertex_group_factor() {
    // Blender's Solidify vertex group: thickness * (factor + (1 - factor) * w) per vertex.
    let g = marmor_core::surface::make_grid(2.0, 2.0, 4, 4, 1).unwrap();
    let w: Vec<f64> = g.verts.iter().map(|p| 0.5 * p.x + 0.5).collect();
    let f = 0.25;
    let scale: Vec<f64> = w.iter().map(|x| f + (1.0 - f) * x).collect();
    let plain = marmor_core::deform::solidify_mesh(&g, 0.3, -1.0, false, 1).unwrap();
    let ones = vec![1.0; g.verts.len()];
    let same = marmor_core::deform::solidify_mesh_scaled(&g, 0.3, -1.0, false, Some(&ones), 1).unwrap();
    assert_eq!(plain.verts, same.verts, "factor 1 everywhere = plain solidify");
    let out = marmor_core::deform::solidify_mesh_scaled(&g, 0.3, -1.0, false, Some(&scale), 1).unwrap();
    // Each grid vertex gets a copy at depth -0.3 * scale(x).
    let mut checked = 0;
    for (i, p) in g.verts.iter().enumerate() {
        let want = -0.3 * scale[i];
        let hit = out.verts.iter().any(|q| (q.x - p.x).abs() < 1e-9 && (q.y - p.y).abs() < 1e-9 && (q.z - want).abs() < 1e-9);
        assert!(hit, "vertex {i} at {p:?}: no copy at z={want}");
        checked += 1;
    }
    assert_eq!(checked, 25);
    assert!(out.verts.iter().all(|q| q.z <= 1e-12 && q.z >= -0.3 - 1e-12));
}

#[test]
fn decimate_never_collapses_weight_zero_vertices() {
    // Blender's Decimate (collapse) vertex group: an edge touching a weight-0 vertex never
    // collapses; low weights are collapsed last.
    let s = marmor_core::primitives::make_sphere(1.0, 32, 16, 1);
    let w: Vec<f64> = s.verts.iter().map(|p| (0.5 - p.z).clamp(0.0, 1.0)).collect();
    let frozen: Vec<Vec3> = s.verts.iter().zip(&w).filter(|(_, w)| **w == 0.0).map(|(p, _)| *p).collect();
    assert!(frozen.len() > 100);
    // Positions come back in single precision, as Blender's.
    let kept = |m: &PolyMesh| frozen.iter().filter(|p| m.verts.iter().any(|q| (**p - *q).len() < 1e-6)).count();
    let plain = marmor_core::ops::decimate_mesh(&s, 0.3, None, 1).unwrap();
    let none = marmor_core::ops::decimate_mesh_weighted(&s, 0.3, None, None, 1).unwrap();
    assert_eq!(plain.verts, none.verts, "no weights = plain decimate");
    assert!(kept(&plain) < frozen.len() / 2, "plain decimate collapses the top too");
    let out = marmor_core::ops::decimate_mesh_weighted(&s, 0.3, None, Some((&w, 1.0)), 1).unwrap();
    assert_eq!(kept(&out), frozen.len(), "every weight-0 vertex survives in place");
    assert!(out.faces.len() < s.faces.len(), "the weighted region is still decimated");
    // Low (non-zero) weights keep more detail than high ones.
    let w2: Vec<f64> = s.verts.iter().map(|p| 0.05 + 0.95 * (-2.0 * p.z).clamp(0.0, 1.0)).collect();
    let out2 = marmor_core::ops::decimate_mesh_weighted(&s, 0.3, None, Some((&w2, 1.0)), 1).unwrap();
    let upper = |m: &PolyMesh| m.verts.iter().filter(|p| p.z > 0.05).count();
    assert!(upper(&out2) > upper(&plain) + 15, "upper {} vs plain {}", upper(&out2), upper(&plain));
}

#[test]
fn decimate_places_collapsed_vertices_as_blender() {
    // The top half (weight 1) collapses into one apex while the bottom (non-members, weight 0)
    // is frozen. Blender 5.1 puts the apex at its quadric optimum, z = 1.294, outside the sphere;
    // unweighted, the chord bulge of a coarse patch reaches radius 1.0101 at 0.3 and 1.0321 at 0.1.
    let s = marmor_core::primitives::make_sphere(1.0, 32, 16, 1);
    let w: Vec<f64> = s.verts.iter().map(|p| if p.z > 0.0 { 1.0 } else { 0.0 }).collect();
    for ratio in [0.3, 0.1] {
        let out = marmor_core::ops::decimate_mesh_weighted(&s, ratio, None, None, 1).unwrap();
        let r = out.verts.iter().map(|p| p.len()).fold(0.0f64, f64::fmax);
        eprintln!("ratio {ratio}: radius {r}");
        assert!(r <= if ratio > 0.2 { 1.011 } else { 1.035 }, "ratio {ratio}: a vertex at radius {r}");
        assert!(marmor_core::invariants::MeshInvariants::compute(&out).watertight);
    }
    let out = marmor_core::ops::decimate_mesh_weighted(&s, 0.3, None, Some((&w, 1.0)), 1).unwrap();
    assert!(marmor_core::invariants::MeshInvariants::compute(&out).watertight);
    assert_eq!(out.verts.len(), 258, "same vertex count as Blender");
    let top: Vec<Vec3> = out.verts.iter().copied().filter(|p| p.z > 0.01).collect();
    assert_eq!(top.len(), 1, "the top half collapses into one apex (as in Blender)");
    eprintln!("apex {:?}", top[0]);
    assert!((top[0].z - 1.294).abs() < 1e-3, "apex at Blender's z = 1.294: {:?}", top[0]);
}
