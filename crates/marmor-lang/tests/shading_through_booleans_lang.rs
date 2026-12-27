//! Each side of a boolean keeps its own shading, as in Blender: a flat piece welded to a smooth
//! one stays crisp and the smooth one stays smooth, whichever comes first.

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(code: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, code).unwrap_or_else(|e| panic!("{code}: {e}"));
    s
}

/// How far the shading of the part leans away from its faces, at most, inside a box: 0 is flat.
fn lean(code: &str, part: &str, inside: impl Fn(Vec3) -> bool) -> f64 {
    let s = run(code);
    let m = s.get_part(part).expect("part");
    let normals = m.compute_corner_normals();
    let mut worst = 0.0f64;
    for (fi, f) in m.faces.iter().enumerate() {
        if !f.verts.iter().all(|&v| inside(m.verts[v])) {
            continue;
        }
        let n = m.face_normal(fi);
        for c in &normals[fi] {
            worst = worst.fmax(c.dot(n).clamp(-1.0, 1.0).facos().to_degrees());
        }
    }
    worst
}

const BALL: &str = "sphere(1, segs=24)";
const BAR: &str = "cyl(0.4, 6, axis=x, segs=32)";

fn on_ball(v: Vec3) -> bool {
    v.y.fhypot(v.z) < 1.01 && v.x.abs() < 0.8
}

fn on_bar(v: Vec3) -> bool {
    v.x.abs() > 0.8 && (v.y.fhypot(v.z) - 0.4).abs() < 0.01
}

#[test]
fn a_flat_piece_stays_flat_in_a_weld() {
    for code in [format!("p = {BAR} | add({BALL} | flat())"), format!("p = {BALL} | flat() | add({BAR})")] {
        assert!(lean(&code, "p", on_ball) < 0.1, "{code}: the ball lost its flat faces");
        assert!(lean(&code, "p", on_bar) > 3.0, "{code}: the bar lost its smooth side");
    }
}

#[test]
fn it_survives_more_welds_and_cuts() {
    let code = format!("p = {BAR} | add({BALL} | flat()) | add(box(0.3, 3, 0.3)) | cut(cyl(0.2, 9, axis=x)) | rot(0, 0, 90)");
    assert!(lean(&code, "p", |v| v.x.fhypot(v.z) > 0.7 && v.y.abs() < 0.7 && v.x.abs() < 1.01 && v.z.abs() > 0.2) < 0.1);
}

#[test]
fn every_placement_of_a_tool_keeps_it() {
    let code = format!("p = box(9, 3, 0.4) | add({BALL} | flat(), at=[(-3, 0, 0), (3, 0, 0)])");
    assert!(lean(&code, "p", |v| v.z.abs() > 0.25) < 0.1);
}

#[test]
fn a_crisper_angle_is_kept_too() {
    // Faces of an 8-sided bar meet at 45 degrees: sharp at 30, smooth at 60.
    let (a, b) = ("cyl(0.5, 4, axis=x, segs=8)", "cyl(0.4, 4, axis=y, segs=8) | smooth(60)");
    let far_x = |v: Vec3| (v.y.fhypot(v.z) - 0.5).abs() < 0.01 && v.x.abs() > 0.05;
    let far_y = |v: Vec3| (v.x.fhypot(v.z) - 0.4).abs() < 0.01 && v.y.abs() > 0.05;
    for code in [format!("p = {a} | add({b})"), format!("p = {b} | add({a})")] {
        assert!(lean(&code, "p", far_x) < 0.1, "{code}");
        assert!(lean(&code, "p", far_y) > 10.0, "{code}");
    }
}

#[test]
fn pieces_that_agree_get_no_marks() {
    let s = run(&format!("p = {BAR} | add({BALL})\nq = {BAR} | flat() | add({BALL} | flat())"));
    assert!(s.get_part("p").unwrap().marks.is_empty());
    let q = s.get_part("q").unwrap();
    assert!(q.marks.is_empty() && q.smooth_angle_deg.is_none());
}
