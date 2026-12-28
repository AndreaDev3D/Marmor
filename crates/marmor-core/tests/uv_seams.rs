//! U1: seams (mark, clear, from islands), seam-aware unwrap, marks carried through operations.

use marmor_core::fmath::Fmath;
use crate::uv_common;

use marmor_core::marks::{self, EdgeMark, MarksCarry};
use marmor_core::math::Vec3;
use marmor_core::primitives::{make_box, make_cylinder};
use marmor_core::selector::EdgeSelector;
use marmor_core::uv_unwrap::{unwrap_islands, UnwrapMethod, UnwrapOptions};
use marmor_core::PolyMesh;
use uv_common::*;

fn edges(m: &PolyMesh, sel: &str) -> Vec<(usize, usize)> {
    EdgeSelector::parse_simple(sel).unwrap_or_else(|e| panic!("{sel}: {e}")).select(m)
}

/// One vertical side edge of a z-axis cylinder at +x.
fn side_seam(m: &PolyMesh) -> (usize, usize) {
    let all = edges(m, "all");
    *all.iter()
        .find(|&&(a, b)| {
            let (p, q) = (m.verts[a], m.verts[b]);
            (p.x - q.x).abs() < 1e-9 && (p.y - q.y).abs() < 1e-9 && p.y.abs() < 1e-9 && p.x > 0.0
        })
        .expect("vertical edge at +x")
}

fn cylinder_with_seams() -> PolyMesh {
    let mut m = make_cylinder(1.0, 2.0, 16, 1);
    let mut s = edges(&m, "top_rim");
    s.extend(edges(&m, "bottom_rim"));
    s.push(side_seam(&m));
    let (changed, total) = marks::set_edge_marks(&mut m, EdgeMark::Seam, Some(&s), true);
    assert_eq!(changed, 33);
    assert_eq!(total, 33);
    m
}

#[test]
fn cylinder_seams_give_three_islands_and_split_the_side_seam() {
    let m0 = cylinder_with_seams();
    let mut m = m0.clone();
    let rep = unwrap_islands(&mut m, &UnwrapOptions::default()).unwrap();
    assert_eq!(rep.islands, 3, "{rep:?}");
    assert_eq!(rep.auto_split, 0);
    assert_eq!(rep.flipped, 0);
    assert_uvs_in_unit_square(&m);
    assert_eq!(assert_islands_disjoint(&m), 3);
    assert_eq!(count_flipped(&m), 0);
    assert_same_geometry(&m0, &m);
    // The side band unrolls to a rectangle: angles are kept almost exactly.
    assert!(rep.angle_error_deg < 1.0, "angle error {}", rep.angle_error_deg);
    assert!(rep.area_error < 0.05, "area error {}", rep.area_error);
    // The vertical seam is split in UV space: its two faces disagree at the shared vertices.
    let (a, b) = side_seam(&m);
    let users: Vec<usize> = (0..m.faces.len())
        .filter(|&f| {
            let v = &m.faces[f].verts;
            v.contains(&a) && v.contains(&b)
        })
        .collect();
    assert_eq!(users.len(), 2);
    let uv_at = |f: usize, v: usize| {
        let c = m.faces[f].verts.iter().position(|&x| x == v).unwrap();
        m.faces[f].uvs[c]
    };
    let d = |p: [f32; 2], q: [f32; 2]| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt();
    assert!(d(uv_at(users[0], a), uv_at(users[1], a)) > 0.1, "seam vertex not split");
    assert!(d(uv_at(users[0], b), uv_at(users[1], b)) > 0.1, "seam vertex not split");
    // The side band is a rectangle of aspect 2*pi*r : h = pi : 1 (in its own frame).
    let side: Vec<usize> = (0..m.faces.len()).filter(|&f| m.face_normal(f).z.abs() < 0.5).collect();
    let pts: Vec<[f64; 2]> = side.iter().flat_map(|&f| m.faces[f].uvs.iter().map(|u| [u[0] as f64, u[1] as f64])).collect();
    let (w, h) = {
        let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for p in &pts {
            x0 = x0.fmin(p[0]);
            x1 = x1.fmax(p[0]);
            y0 = y0.fmin(p[1]);
            y1 = y1.fmax(p[1]);
        }
        (x1 - x0, y1 - y0)
    };
    let ratio = w.fmax(h) / w.fmin(h);
    let expect = 16.0 * 2.0 * (std::f64::consts::PI / 16.0).fsin() / 2.0; // polygon perimeter / height
    assert!((ratio - expect).abs() < 0.02 * expect, "side band ratio {ratio} vs {expect}");
}

#[test]
fn every_method_unwraps_the_seamed_cylinder() {
    for method in [UnwrapMethod::Conformal, UnwrapMethod::Angle, UnwrapMethod::MinimumStretch] {
        let mut m = cylinder_with_seams();
        let rep = unwrap_islands(&mut m, &UnwrapOptions { method, ..Default::default() }).unwrap();
        assert_eq!(rep.islands, 3, "{method:?}");
        assert_eq!(rep.flipped, 0, "{method:?}");
        assert_uvs_in_unit_square(&m);
        assert_islands_disjoint(&m);
    }
}

#[test]
fn closed_part_without_seams_is_split_automatically() {
    let mut m = make_box(1.0, 1.0, 1.0, 1);
    let rep = unwrap_islands(&mut m, &UnwrapOptions::default()).unwrap();
    assert_eq!(rep.auto_split, 1);
    assert_eq!(rep.islands, 6, "{rep:?}");
    assert_uvs_in_unit_square(&m);
    assert_eq!(assert_islands_disjoint(&m), 6);
}

#[test]
fn box_cross_unfold_with_seams_is_one_island() {
    // A cross: the side band is cut at one vertical edge, the top and bottom stay attached to
    // the back face (12 edges - 5 joins = 7 seams).
    let mut m = make_box(1.0, 1.0, 1.0, 1);
    let mut s = edges(&m, "top_rim and not y>0.4");
    s.extend(edges(&m, "bottom_rim and not y>0.4"));
    s.extend(edges(&m, "vertical and x>0.4 and y>0.4"));
    assert_eq!(s.len(), 3 + 3 + 1);
    marks::set_edge_marks(&mut m, EdgeMark::Seam, Some(&s), true);
    let rep = unwrap_islands(&mut m, &UnwrapOptions::default()).unwrap();
    assert_eq!(rep.islands, 1, "{rep:?}");
    assert_eq!(rep.flipped, 0);
    assert!(rep.angle_error_deg < 0.5, "a box unfolds without distortion: {}", rep.angle_error_deg);
    assert!(rep.area_error < 0.01, "{}", rep.area_error);
    assert_uvs_in_unit_square(&m);
}

#[test]
fn extra_seams_for_one_call_are_not_stored() {
    let mut m = make_cylinder(1.0, 2.0, 16, 1);
    let mut s = edges(&m, "top_rim");
    s.extend(edges(&m, "bottom_rim"));
    s.push(side_seam(&m));
    let rep = unwrap_islands(&mut m, &UnwrapOptions { extra_seams: s, ..Default::default() }).unwrap();
    assert_eq!(rep.islands, 3);
    assert!(marks::edge_marks(&m, EdgeMark::Seam).is_empty());
}

#[test]
fn clear_and_seams_from_islands() {
    let m0 = cylinder_with_seams();
    let mut m = m0;
    unwrap_islands(&mut m, &UnwrapOptions::default()).unwrap();
    let marked = marks::edge_marks(&m, EdgeMark::Seam);
    // Clear one, then all.
    let one = *marked.iter().next().unwrap();
    let (changed, total) = marks::set_edge_marks(&mut m, EdgeMark::Seam, Some(&[one]), false);
    assert_eq!((changed, total), (1, 32));
    marks::set_edge_marks(&mut m, EdgeMark::Seam, None, false);
    assert!(marks::edge_marks(&m, EdgeMark::Seam).is_empty());
    // Island borders of the layout are exactly the original seams.
    let n = marks::seams_from_islands(&mut m, true, false).unwrap();
    assert_eq!(n, 33);
    assert_eq!(marks::edge_marks(&m, EdgeMark::Seam), marked);
    assert!(marks::edge_marks(&m, EdgeMark::Sharp).is_empty());
}

#[test]
fn seams_survive_moves_and_are_refound_after_topology_changes() {
    let m0 = cylinder_with_seams();
    // Same topology (a move): kept as they are.
    let carry = MarksCarry::take(&m0).unwrap();
    let mut moved = m0.clone();
    moved.marks = Default::default();
    moved.translate(Vec3::new(3.0, 0.0, 0.0));
    assert!(carry.apply(&mut moved).is_none());
    assert_eq!(marks::edge_marks(&moved, EdgeMark::Seam).len(), 33);
    // Subdivide: every seam edge is split in two; both halves keep the mark.
    let mut sub = marmor_core::mesh_tools::subdivide(&m0, 1, 1_000_000, 2).unwrap();
    sub.marks = Default::default();
    let note = carry.apply(&mut sub);
    assert!(note.is_none(), "{note:?}");
    assert_eq!(marks::edge_marks(&sub, EdgeMark::Seam).len(), 66);
    let rep = unwrap_islands(&mut sub, &UnwrapOptions::default()).unwrap();
    assert_eq!(rep.islands, 3);
}

#[test]
fn face_selection_limits_the_unwrap() {
    let mut m = make_box(1.0, 1.0, 1.0, 1);
    let top = marmor_core::selector::FaceSelector::parse_simple("top").unwrap().select(&m);
    let rep = unwrap_islands(&mut m, &UnwrapOptions { faces: Some(top.clone()), ..Default::default() }).unwrap();
    assert_eq!(rep.islands, 1);
    for (fi, f) in m.faces.iter().enumerate() {
        assert_eq!(f.uvs.is_empty(), !top.contains(&fi));
    }
    // The single square fills the unit square up to the margin.
    let u: Vec<f32> = m.faces[top[0]].uvs.iter().map(|p| p[0]).collect();
    let span = u.iter().cloned().fold(f32::MIN, f32::fmax) - u.iter().cloned().fold(f32::MAX, f32::fmin);
    assert!(span > 0.95, "span {span}");
}
