//! `dual_mesh`, `scale_elements`, `flip_faces`, `split_edges` (parity backlog N4).

use marmor_core::invariants::MeshInvariants;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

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
fn dual_mesh_as_pipe_and_function() {
    let s = run("a = box(2, 2, 2) | dual_mesh()\nb = dual_mesh(a)");
    assert!((vol(&s, "a") - 4.0 / 3.0).abs() < 1e-9);
    assert_eq!(s.get_part("a").unwrap().faces.len(), 8);
    assert_eq!(s.get_part("b").unwrap().faces.len(), 6);
    assert!((vol(&s, "b") - 8.0 / 27.0).abs() < 1e-9);
}

#[test]
fn scale_elements_faces_edges_and_axis() {
    let s = run("a = box(2, 2, 1) | scale_elements(\"top\", 0.5)\n\
                 b = box(2, 2, 1) | scale_elements(\"top\", 0.5, axis=\"x\")\n\
                 c = box(2, 2, 1) | scale_elements(\"top_rim\", 1.2, domain=\"edges\")\n\
                 d = scale_elements(box(2, 2, 1), sel=\"top\", factor=0.5)");
    assert!((vol(&s, "a") - 7.0 / 3.0).abs() < 1e-9);
    assert!((vol(&s, "b") - 3.0).abs() < 1e-9);
    let (a1, a2) = (4.0, 2.4f64 * 2.4);
    assert!((vol(&s, "c") - (a1 + a2 + (a1 * a2).sqrt()) / 3.0).abs() < 1e-9);
    assert!((vol(&s, "d") - 7.0 / 3.0).abs() < 1e-9);
}

#[test]
fn flip_faces_and_split_edges() {
    let s = run("p = plane(2) | flip_faces()\nq = box(2, 2, 2) | split_edges(\"top_rim\")");
    let p = s.get_part("p").unwrap();
    assert!(p.face_normal(0).z < -0.99);
    let q = s.get_part("q").unwrap();
    let inv = MeshInvariants::compute(q);
    assert!(q.surface && inv.is_valid_surface());
    assert_eq!(q.verts.len(), 12, "the top face's 4 corners are duplicated");
    let area: f64 = (0..q.faces.len()).map(|f| q.face_area(f)).sum();
    assert!((area - 24.0).abs() < 1e-9);
}

#[test]
fn usage_errors() {
    assert!(err("a = box(1, 1, 1) | flip_faces()").contains("open surfaces"));
    assert!(err("a = box(1, 1, 1) | scale_elements(\"top\", 0)").contains("factor must be > 0"));
    assert!(err("a = box(1, 1, 1) | split_edges()").contains("needs the edges"));
    assert!(err("a = dual_mesh(3)").contains("needs a part"));
    assert!(err("a = box(1, 1, 1) | scale_elements(\"top\", 0.5, domain=\"verts\")").contains("domain="));
}
