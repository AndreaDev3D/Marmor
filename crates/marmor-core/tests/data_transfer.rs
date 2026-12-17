//! Data Transfer (parity backlog F3): every Blender mapping, the mix rules, max distance, the
//! mask, custom normals, UV islands. Values cross-checked against Blender 5.1 in development
//! (vertex / edge / corner mappings within 2e-6, custom normals within Blender's 16-bit storage).

use marmor_core::fmath::Fmath;
use marmor_core::attributes::{self as at, AttrType, Domain, Role};
use marmor_core::data_transfer::{self as dt, DtData, DtMix, DtOptions, EdgeMap, FaceMap, LoopMap, VertMap};
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::make_sphere;
use marmor_core::vgroups::{self as vg, AssignMode};

fn spheres() -> (PolyMesh, PolyMesh) {
    let src = make_sphere(1.0, 32, 16, 1);
    let mut dst = make_sphere(1.0, 20, 9, 2);
    for v in &mut dst.verts {
        v.z *= 1.05;
    }
    (src, dst)
}

fn weights(m: &PolyMesh, name: &str) -> Vec<f64> {
    at::point_weights(m, name).expect("test fixture has the expected element")
}

fn src_weight(p: Vec3) -> f64 {
    (0.5 + 0.3 * p.z + 0.2 * p.x).clamp(0.0, 1.0)
}

fn opts(vert: VertMap) -> DtOptions {
    DtOptions { vert, ..Default::default() }
}

#[test]
fn vertex_mappings_pick_the_right_sources() {
    let (mut src, dst) = spheres();
    let pairs: Vec<(usize, f64)> = (0..src.verts.len()).map(|v| (v, src_weight(src.verts[v]))).collect();
    vg::assign(&mut src, "g", &pairs, AssignMode::Replace).unwrap();
    let d = DtData { vgroups: true, ..Default::default() };
    // Nearest: exactly the nearest source vertex's weight.
    let mut a = dst.clone();
    dt::transfer(&src, &mut a, &d, &opts(VertMap::Nearest)).unwrap();
    let w = weights(&a, "g");
    for (i, p) in dst.verts.iter().enumerate() {
        let near = (0..src.verts.len()).min_by(|&x, &y| (src.verts[x] - *p).len_sq().total_cmp(&(src.verts[y] - *p).len_sq())).unwrap();
        assert!((w[i] - src_weight(src.verts[near])).abs() < 1e-6, "nearest v{i}");
    }
    // Interpolated on the nearest face: close to the smooth source field everywhere.
    let mut b = dst.clone();
    dt::transfer(&src, &mut b, &d, &opts(VertMap::PolyInterpNearest)).unwrap();
    let w = weights(&b, "g");
    let worst = dst.verts.iter().enumerate().map(|(i, p)| (w[i] - src_weight(p.normalized())).abs()).fold(0.0, f64::fmax);
    assert!(worst < 0.01, "interpolated field off by {worst}");
    // Projected along the normals agrees with the nearest-face interpolation on a sphere.
    let mut c = dst.clone();
    dt::transfer(&src, &mut c, &d, &opts(VertMap::PolyInterpVnorProj)).unwrap();
    let wc = weights(&c, "g");
    assert!(w.iter().zip(&wc).all(|(x, y)| (x - y).abs() < 0.01));
    // Topology needs equal counts.
    let mut t = dst;
    assert!(dt::transfer(&src, &mut t, &d, &opts(VertMap::Topology)).unwrap_err().contains("same number"));
    let mut same = src.clone();
    at::remove(&mut same, "g");
    dt::transfer(&src, &mut same, &d, &opts(VertMap::Topology)).unwrap();
    assert_eq!(weights(&same, "g"), weights(&src, "g"));
}

#[test]
fn edge_interpolated_vertex_mapping_weights_the_two_ends() {
    let (src, _) = spheres();
    // A target point on a source edge's midpoint gets half of each end.
    let (a, b) = at::mesh_edges(&src)[10];
    let mut dst = PolyMesh::new();
    let m = (src.verts[a] + src.verts[b]) * 0.5;
    dst.verts.push(m);
    let map = dt::map_verts(&src, &dst, VertMap::EdgeInterpNearest, f64::INFINITY, 0.0).unwrap();
    let s = map[0].as_ref().unwrap();
    assert_eq!(s.len(), 2);
    assert!(s.iter().all(|&(_, w)| (w - 0.5).abs() < 1e-9));
    assert!(s.iter().any(|x| x.0 == a) && s.iter().any(|x| x.0 == b));
}

#[test]
fn mix_rules_follow_blender() {
    use DtMix::*;
    // data_transfer_interp_float_do
    let f = |m, d, s| dt::mix_float(m, d, s, 0.6);
    assert!((f(Replace, 0.2, 0.8) - (0.6 * 0.8 + 0.4 * 0.2)).abs() < 1e-12);
    assert!((f(Mix, 0.2, 0.8) - (0.6 * 0.5 + 0.4 * 0.2)).abs() < 1e-12);
    assert!((f(Add, 0.2, 0.8) - (0.6 * 1.0 + 0.4 * 0.2)).abs() < 1e-12);
    assert!((f(Sub, 0.2, 0.8) - (0.6 * -0.6 + 0.4 * 0.2)).abs() < 1e-12);
    assert!((f(Mul, 0.2, 0.8) - (0.6 * 0.16 + 0.4 * 0.2)).abs() < 1e-12);
    // Thresholds: the factor is the threshold, the source replaces outright.
    assert_eq!(f(AboveThreshold, 0.2, 0.8), 0.2);
    assert_eq!(f(AboveThreshold, 0.7, 0.8), 0.8);
    assert_eq!(f(BelowThreshold, 0.7, 0.8), 0.7);
    assert_eq!(f(BelowThreshold, 0.2, 0.8), 0.8);
    // Colours are pre-multiplied "over" for mix.
    let c = dt::mix_color(Mix, [0.2, 0.6, 0.4, 1.0], [0.5, 0.5, 0.5, 0.8], 1.0);
    assert!((c[0] - (0.2 * 0.2 + 0.5)).abs() < 1e-12 && (c[3] - 1.0).abs() < 1e-12);
    // Normals: add = normalised sum, slerped by the factor.
    let n = dt::mix_normal(Add, Vec3::X, Vec3::Y, 1.0);
    assert!((n - Vec3::new(1.0, 1.0, 0.0).normalized()).len() < 1e-9);
    let h = dt::mix_normal(Replace, Vec3::X, Vec3::Y, 0.5);
    assert!((h - Vec3::new(1.0, 1.0, 0.0).normalized()).len() < 1e-9);
}

#[test]
fn membership_mask_and_max_distance() {
    let (mut src, dst) = spheres();
    // Source group only on the upper half.
    let pairs: Vec<(usize, f64)> = (0..src.verts.len()).filter(|&v| src.verts[v].z > 0.0).map(|v| (v, 0.7)).collect();
    vg::assign(&mut src, "g", &pairs, AssignMode::Replace).unwrap();
    let d = DtData { vgroups: true, ..Default::default() };
    let mut a = dst.clone();
    dt::transfer(&src, &mut a, &d, &opts(VertMap::Nearest)).unwrap();
    let mem = vg::members(&a, "g").unwrap();
    for (i, p) in dst.verts.iter().enumerate() {
        if p.z > 0.2 {
            assert!(mem[i], "upper vertices join");
        }
        if p.z < -0.2 {
            assert!(!mem[i], "no member source: not added");
        }
    }
    // Mask: weight 0 leaves the target alone.
    let mut b = dst.clone();
    let mask: Vec<f64> = dst.verts.iter().map(|p| if p.x > 0.0 { 1.0 } else { 0.0 }).collect();
    let o = DtOptions { vert: VertMap::Nearest, mask: Some(mask), ..Default::default() };
    dt::transfer(&src, &mut b, &d, &o).unwrap();
    let w = weights(&b, "g");
    for (i, p) in dst.verts.iter().enumerate() {
        if p.z > 0.2 && p.x < -0.1 {
            assert_eq!(w[i], 0.0, "masked out");
        }
        if p.z > 0.2 && p.x > 0.1 {
            assert!((w[i] - 0.7).abs() < 1e-6);
        }
    }
    // Max distance: the target poles are 0.05 away, everything else nearer.
    let mut c = dst;
    let o = DtOptions { vert: VertMap::Nearest, max_distance: Some(0.02), ..Default::default() };
    let rep = dt::transfer(&src, &mut c, &d, &o).unwrap();
    let (_, unmapped, total) = rep.unmapped[0];
    assert!(unmapped > 0 && unmapped < total, "{unmapped}/{total}");
}

#[test]
fn custom_normals_and_corner_colours_transfer() {
    let (mut src, mut dst) = spheres();
    src.smooth_angle_deg = Some(180.0);
    dst.smooth_angle_deg = Some(180.0);
    // Source custom normals all point up.
    let up: Vec<Vec<Vec3>> = src.faces.iter().map(|f| vec![Vec3::Z; f.verts.len()]).collect();
    marmor_core::marks::set_custom_normals(&mut src, &up);
    let li = at::ensure_layer(&mut src, "cc", Domain::Corner, AttrType::Color, Role::Generic).unwrap();
    for x in src.attrs.layers[li].data.chunks_mut(4) {
        x.copy_from_slice(&[0.25, 0.5, 0.75, 1.0]);
    }
    let d = DtData { normals: true, colors: true, ..Default::default() };
    for lm in [LoopMap::NearestNormal, LoopMap::NearestPolyNor, LoopMap::NearestPoly, LoopMap::PolyInterpNearest, LoopMap::PolyInterpLnorProj] {
        let mut t = dst.clone();
        let o = DtOptions { corner: lm, ..Default::default() };
        dt::transfer(&src, &mut t, &d, &o).unwrap();
        let n = t.compute_corner_normals();
        assert!(n.iter().flatten().all(|v| v.dot(Vec3::Z) > 0.999), "{lm:?}: normals point up");
        let cc = at::layer(&t, "cc").unwrap();
        assert!(cc.data.chunks(4).all(|c| (c[0] - 0.25).abs() < 1e-6 && (c[2] - 0.75).abs() < 1e-6), "{lm:?}");
        // Geometry untouched.
        assert_eq!(t.verts, dst.verts);
    }
}

#[test]
fn uvs_respect_source_seam_islands() {
    // A flat 2x1 strip in two UV islands split by a seam down x = 0: the left island has u near
    // 0, the right near 10. A target corner on the seam takes one island, never a blend.
    let mut src = marmor_core::surface::make_grid(2.0, 1.0, 2, 1, 1).unwrap();
    for f in &mut src.faces {
        let left = f.verts.iter().map(|&v| src.verts[v].x).sum::<f64>() < 0.0;
        f.uvs = f.verts.iter().map(|&v| [src.verts[v].x as f32 + if left { 0.0 } else { 10.0 }, src.verts[v].y as f32]).collect();
    }
    let seam: Vec<(usize, usize)> = at::mesh_edges(&src).into_iter().filter(|&(a, b)| src.verts[a].x.abs() < 1e-9 && src.verts[b].x.abs() < 1e-9).collect();
    assert_eq!(seam.len(), 1);
    marmor_core::marks::set_edge_marks(&mut src, marmor_core::marks::EdgeMark::Seam, Some(&seam), true);
    let mut dst = marmor_core::surface::make_grid(1.0, 0.5, 2, 2, 2).unwrap();
    for v in &mut dst.verts {
        v.x += 0.3;
        v.z = 0.01;
    }
    let d = DtData { uvs: true, ..Default::default() };
    let o = DtOptions { corner: LoopMap::PolyInterpNearest, ..Default::default() };
    dt::transfer(&src, &mut dst, &d, &o).unwrap();
    for f in &dst.faces {
        let us: Vec<f32> = f.uvs.iter().map(|u| u[0]).collect();
        let right = us.iter().any(|&u| u > 5.0);
        let left = us.iter().any(|&u| u < 5.0);
        assert!(!(right && left), "a face mixes islands: {us:?}");
        for (k, &v) in f.verts.iter().enumerate() {
            // A face straddling the seam takes one island; its corners beyond the seam take
            // that island's border (Blender's island choice).
            let x = dst.verts[v].x as f32;
            let want = if right { x.fmax(0.0) + 10.0 } else { x.fmin(0.0) };
            assert!((f.uvs[k][0] - want).abs() < 1e-4, "u {} want {want}", f.uvs[k][0]);
        }
    }
}

#[test]
fn edge_and_face_mappings() {
    let (mut src, _) = spheres();
    let dst = src.clone();
    let li = at::ensure_layer(&mut src, at::CREASE_EDGE, Domain::Edge, AttrType::Float, Role::Generic).unwrap();
    let edges = at::mesh_edges(&src);
    for (i, &(a, b)) in edges.iter().enumerate() {
        src.attrs.layers[li].data[i] = (0.5 + 0.5 * (src.verts[a].z + src.verts[b].z) * 0.5) as f32;
    }
    let fi = at::ensure_layer(&mut src, "fs", Domain::Face, AttrType::Int, Role::Generic).unwrap();
    for f in 0..src.faces.len() {
        src.attrs.layers[fi].data[f] = (f % 7) as f32;
    }
    let d = DtData { edge_data: true, attrs: true, ..Default::default() };
    for em in [EdgeMap::Topology, EdgeMap::VertNearest, EdgeMap::Nearest, EdgeMap::PolyNearest] {
        for fm in [FaceMap::Topology, FaceMap::Nearest, FaceMap::Normal, FaceMap::PolyInterpPnorProj] {
            let mut t = dst.clone();
            let o = DtOptions { edge: em, face: fm, ..Default::default() };
            dt::transfer(&src, &mut t, &d, &o).unwrap();
            assert_eq!(at::layer(&t, at::CREASE_EDGE).unwrap().data, src.attrs.layers[li].data, "{em:?}: same mesh = same edges");
            assert_eq!(at::layer(&t, "fs").unwrap().data, src.attrs.layers[fi].data, "{fm:?}: same mesh = same faces");
        }
    }
    // Projected edges with a zero ray radius practically never hit an edge (Blender): no source.
    let mut t = dst.clone();
    let o = DtOptions { edge: EdgeMap::EdgeInterpVnorProj, ..Default::default() };
    let rep = dt::transfer(&src, &mut t, &DtData { edge_data: true, ..Default::default() }, &o).unwrap();
    assert!(rep.unmapped.iter().any(|u| u.0 == "edge" && u.1 > 0));
    let o = DtOptions { edge: EdgeMap::EdgeInterpVnorProj, ray_radius: 0.05, ..Default::default() };
    let mut t = dst;
    dt::transfer(&src, &mut t, &DtData { edge_data: true, ..Default::default() }, &o).unwrap();
    let got = &at::layer(&t, at::CREASE_EDGE).unwrap().data;
    let worst = got.iter().zip(&src.attrs.layers[li].data).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::fmax);
    assert!(worst < 0.1, "projected edges {worst}");
}
