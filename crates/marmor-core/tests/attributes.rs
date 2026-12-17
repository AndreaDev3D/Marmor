//! Stored data layers (parity backlog F3): storage, domain conversion, propagation through
//! topology changes, crease-aware subdivision.

use marmor_core::fmath::Fmath;
use marmor_core::attr_tools;
use marmor_core::attributes::{self as at, AttrCarry, AttrType, Domain, Role, CREASE_EDGE};
use marmor_core::boolean::{boolean_op, BoolOp};
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder};

/// A box with the point layer `w = 0.5 * z + 0.5` (0 at the bottom, 1 at the top).
fn box_w() -> PolyMesh {
    let mut m = make_box(2.0, 2.0, 2.0, 1);
    let li = at::ensure_layer(&mut m, "w", Domain::Point, AttrType::Float, Role::Generic).expect("test fixture is valid");
    let vs: Vec<Vec3> = m.verts.clone();
    let all: Vec<usize> = (0..vs.len()).collect();
    at::write(&mut m, li, &all, |i| [(0.5 * vs[i].z + 0.5) as f32, 0.0, 0.0, 0.0]);
    m
}

fn w_of(m: &PolyMesh) -> Vec<f64> {
    at::point_weights(m, "w").expect("layer w carried")
}

#[test]
fn layers_store_and_convert_between_domains() {
    let m = box_w();
    assert!(at::valid(&m));
    let l = at::layer(&m, "w").unwrap();
    // Point -> face: the mean of the corners: top 1, bottom 0, sides 0.5.
    let f = at::adapt(&m, l, Domain::Face);
    for (fi, face) in m.faces.iter().enumerate() {
        let n = m.face_normal(fi).normalized();
        let want = if n.z > 0.5 { 1.0 } else if n.z < -0.5 { 0.0 } else { 0.5 };
        assert!((f[fi] as f64 - want).abs() < 1e-6, "face {fi} {:?}", face.tags);
    }
    // Point -> edge: vertical edges 0.5, top edges 1.
    let edges = at::mesh_edges(&m);
    let e = at::adapt(&m, l, Domain::Edge);
    assert_eq!(e.len(), 12);
    for (i, &(a, b)) in edges.iter().enumerate() {
        let want = 0.5 * (m.verts[a].z + m.verts[b].z) * 0.5 + 0.5;
        assert!((e[i] as f64 - want).abs() < 1e-6);
    }
    // A same-named layer of another kind is refused; a move keeps the layer valid.
    let mut m2 = m.clone();
    assert!(at::ensure_layer(&mut m2, "w", Domain::Face, AttrType::Float, Role::Generic).is_err());
    m2.translate(Vec3::new(5.0, 0.0, 0.0));
    assert!(at::valid(&m2));
    // A topology change without a carry makes the layers stale (ignored, never misread).
    let mut m3 = m.clone();
    m3.faces.pop();
    assert!(!at::valid(&m3));
    assert!(at::layer(&m3, "w").is_none());
}

#[test]
fn boolean_cut_interpolates_point_layers_exactly_on_the_old_surface() {
    let mut a = box_w();
    let mut tool = make_cylinder(0.5, 3.0, 24, 2);
    tool.translate(Vec3::new(0.3, 0.0, 0.0));
    let carry = AttrCarry::prepare(&mut a, &mut [(&mut tool, vec![])]).unwrap();
    let mut out = boolean_op(&a, &tool, BoolOp::Difference, None, 3).unwrap();
    assert!(out.verts.len() > 8);
    carry.finish(&mut out);
    let w = w_of(&out);
    // w is linear on the box, so interpolation inside the old faces reproduces it exactly.
    for (i, p) in out.verts.iter().enumerate() {
        assert!((w[i] - (0.5 * p.z + 0.5)).abs() < 1e-5, "vertex {i} at {p:?}: w={}", w[i]);
    }
    // The lineage stamps are gone.
    assert!(out.faces.iter().all(|f| f.lineage & at::PROV_BIT == 0));
    assert!(a.faces.iter().any(|f| f.lineage & at::PROV_BIT != 0), "the input copy was stamped");
}

#[test]
fn boolean_union_takes_operand_layers_and_zero_where_missing() {
    let mut a = make_box(2.0, 2.0, 2.0, 1);
    let mut b = make_box(1.0, 1.0, 1.0, 2);
    b.translate(Vec3::new(0.0, 0.0, 1.25));
    let li = at::ensure_layer(&mut b, "paint", Domain::Face, AttrType::Float, Role::Generic).unwrap();
    let all: Vec<usize> = (0..b.faces.len()).collect();
    at::write(&mut b, li, &all, |_| [1.0, 0.0, 0.0, 0.0]);
    let carry = AttrCarry::prepare(&mut a, &mut [(&mut b, vec![])]).unwrap();
    let mut out = boolean_op(&a, &b, BoolOp::Union, None, 3).unwrap();
    carry.finish(&mut out);
    let l = at::layer(&out, "paint").expect("operand layer carried");
    for fi in 0..out.faces.len() {
        let c = out.face_centroid(fi);
        let want = if c.z > 1.0 + 1e-6 { 1.0 } else { 0.0 };
        assert_eq!(l.scalar(fi), want, "face {fi} at {c:?}");
    }
}

#[test]
fn edge_layers_survive_splits_and_new_edges_get_zero() {
    let mut a = make_box(2.0, 2.0, 2.0, 1);
    let li = at::ensure_layer(&mut a, CREASE_EDGE, Domain::Edge, AttrType::Float, Role::Generic).unwrap();
    let edges = at::mesh_edges(&a);
    let vs = a.verts.clone();
    let top: Vec<usize> = (0..edges.len()).filter(|&i| vs[edges[i].0].z > 0.9 && vs[edges[i].1].z > 0.9).collect();
    assert_eq!(top.len(), 4);
    at::write(&mut a, li, &top, |_| [0.7, 0.0, 0.0, 0.0]);
    // A cutter through the +x side splits the top rim edge at x=1 into pieces.
    let mut tool = make_box(0.6, 0.6, 4.0, 2);
    tool.translate(Vec3::new(1.0, 0.0, 0.0));
    let carry = AttrCarry::prepare(&mut a, &mut [(&mut tool, vec![])]).unwrap();
    let mut out = boolean_op(&a, &tool, BoolOp::Difference, None, 3).unwrap();
    carry.finish(&mut out);
    let ev = at::edge_values(&out, CREASE_EDGE).unwrap();
    let mut on_rim = 0;
    for (&(u, v), &val) in &ev {
        let (p, q) = (out.verts[u], out.verts[v]);
        let rim = p.z > 0.99 && q.z > 0.99 && {
            let on_side = |r: Vec3| r.x.abs() > 0.999 || r.y.abs() > 0.999;
            on_side(p) && on_side(q) && ((p.x - q.x).abs() < 1e-9 && p.x.abs() > 0.999 || (p.y - q.y).abs() < 1e-9 && p.y.abs() > 0.999)
        };
        if rim {
            on_rim += 1;
            assert!((val - 0.7).abs() < 1e-6, "rim edge {p:?}-{q:?} = {val}");
        } else {
            assert_eq!(val, 0.0, "edge {p:?}-{q:?} should be new or unmarked");
        }
    }
    assert!(on_rim >= 5, "the +x rim edge is split in two ({on_rim} rim edges)");
}

#[test]
fn subsurf_carries_layers_bilinearly_and_keeps_geometry() {
    let m = box_w();
    let plain = marmor_core::ops::subsurf_catmull_clark_creased(&m, 2, None, 2);
    let s = attr_tools::subsurf(&m, 2, None, 2);
    assert_eq!(s.verts.len(), plain.verts.len());
    for (a, b) in s.verts.iter().zip(&plain.verts) {
        assert!((*a - *b).len() < 1e-12, "positions are the plain subsurf's");
    }
    let w = w_of(&s);
    // Level 1: original corners keep their value; face points average (top 1, side 0.5).
    let l1 = attr_tools::subsurf(&m, 1, None, 2);
    let w1 = w_of(&l1);
    for (v, w) in w1.iter().enumerate().take(8) {
        assert!((w - (0.5 * m.verts[v].z + 0.5)).abs() < 1e-6);
    }
    for (fi, _) in m.faces.iter().enumerate() {
        let n = m.face_normal(fi).normalized();
        let want = if n.z > 0.5 { 1.0 } else if n.z < -0.5 { 0.0 } else { 0.5 };
        assert!((w1[8 + fi] - want).abs() < 1e-6);
    }
    assert!(w.iter().all(|x| (0.0..=1.0).contains(x)));
    // Values grow with height (bilinear in the cage, monotone in z).
    let top_avg: f64 = s.verts.iter().zip(&w).filter(|(p, _)| p.z > 0.5).map(|(_, w)| *w).sum::<f64>()
        / s.verts.iter().filter(|p| p.z > 0.5).count() as f64;
    assert!(top_avg > 0.85, "{top_avg}");
}

#[test]
fn edge_crease_weights_match_blender_subdivision() {
    // Blender 5.1, default cube (size 2), every edge crease c, Subdivision Surface level 2
    // without limit surface: max x of the result.
    for (c, blender_max_x) in [(0.0, 0.878472), (0.1, 0.890625), (0.2, 0.927083), (0.3, 0.987847), (0.5, 1.0)] {
        let mut m = make_box(2.0, 2.0, 2.0, 1);
        let li = at::ensure_layer(&mut m, CREASE_EDGE, Domain::Edge, AttrType::Float, Role::Generic).unwrap();
        let n = at::domain_len(&m, Domain::Edge);
        let all: Vec<usize> = (0..n).collect();
        at::write(&mut m, li, &all, |_| [c as f32, 0.0, 0.0, 0.0]);
        let s = attr_tools::subsurf(&m, 2, None, 2);
        let mx = s.verts.iter().map(|p| p.x).fold(f64::MIN, f64::fmax);
        assert!((mx - blender_max_x).abs() < 2e-6, "crease {c}: {mx} vs Blender {blender_max_x}");
    }
    // A fully creased cube keeps its volume; an uncreased one shrinks.
    let vol = |c: f32| {
        let mut m = make_box(2.0, 2.0, 2.0, 1);
        let li = at::ensure_layer(&mut m, CREASE_EDGE, Domain::Edge, AttrType::Float, Role::Generic).unwrap();
        let all: Vec<usize> = (0..12).collect();
        at::write(&mut m, li, &all, |_| [c, 0.0, 0.0, 0.0]);
        attr_tools::subsurf(&m, 3, None, 2).signed_volume()
    };
    assert!((vol(1.0) - 8.0).abs() < 1e-9);
    assert!(vol(0.0) < 3.0);
    // Vertex crease pins the corner.
    let mut m = make_box(2.0, 2.0, 2.0, 1);
    let li = at::ensure_layer(&mut m, at::CREASE_VERT, Domain::Point, AttrType::Float, Role::Generic).unwrap();
    let corner = (0..8).find(|&v| m.verts[v].x > 0.0 && m.verts[v].y > 0.0 && m.verts[v].z > 0.0).unwrap();
    at::write(&mut m, li, &[corner], |_| [1.0, 0.0, 0.0, 0.0]);
    let s = attr_tools::subsurf(&m, 2, None, 2);
    assert!(s.verts.iter().any(|p| (*p - Vec3::new(1.0, 1.0, 1.0)).len() < 1e-12));
}

#[test]
fn flip_winding_keeps_corner_layers_matched() {
    let mut m = make_box(2.0, 2.0, 2.0, 1);
    let li = at::ensure_layer(&mut m, "cz", Domain::Corner, AttrType::Float, Role::Generic).unwrap();
    let n = at::domain_len(&m, Domain::Corner);
    let mut vals = Vec::new();
    for f in &m.faces {
        for &v in &f.verts {
            vals.push(m.verts[v].x as f32 + 10.0 * m.verts[v].y as f32);
        }
    }
    let all: Vec<usize> = (0..n).collect();
    at::write(&mut m, li, &all, |i| [vals[i], 0.0, 0.0, 0.0]);
    m.scale(Vec3::new(-1.0, 1.0, 1.0));
    assert!(at::valid(&m));
    let l = at::layer(&m, "cz").unwrap();
    let off = at::corner_offsets(&m);
    for (fi, f) in m.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            let want = -m.verts[v].x as f32 + 10.0 * m.verts[v].y as f32;
            assert_eq!(l.scalar(off[fi] + ci), want);
        }
    }
}
