//! Mesh to curve in Marmor-Pipe (parity backlog C7): `section_path`, `boundary_paths`,
//! `edge_path`, and their paths fed back into `extrude2d`, `tube` and `loft`.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};
use std::f64::consts::PI;

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval failed: {e}"));
    assert!(obs.ok, "{}", obs.text);
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).expect_err("script must fail")
}

fn solid(s: &Scene, name: &str) -> MeshInvariants {
    let i = MeshInvariants::compute(s.get_part(name).expect("part"));
    assert!(i.is_valid_solid(), "{name}: {i:?}");
    i
}

fn ngon(n: f64, r: f64) -> f64 {
    0.5 * n * r * r * (2.0 * PI / n).fsin()
}

#[test]
fn section_outline_extrudes_back_with_its_hole() {
    let s = run(r#"
_p = pipe(2, 1, 4, segs=32)
ring = extrude2d(section_path(_p, 1.5), 0, 0.5)
L = path_length(pick(section_path(_p, 1.5), 0))
H = path_length(pick(section_path(_p, 1.5), 1))
"#);
    let want = (ngon(32.0, 2.0) - ngon(32.0, 1.0)) * 0.5;
    let i = solid(&s, "ring");
    assert!((i.volume - want).abs() < 1e-9, "ring {} vs {want}", i.volume);
    assert_eq!(i.genus, 1);
    let l = s.get_scalar("L").expect("L");
    assert!((l - 64.0 * 2.0 * (PI / 32.0).fsin()).abs() < 1e-9, "outer length {l}");
    let h = s.get_scalar("H").expect("H");
    assert!((h - 64.0 * (PI / 32.0).fsin()).abs() < 1e-9, "hole length {h}");
}

#[test]
fn boundary_and_edge_paths_feed_tubes() {
    let s = run(r#"
_g = grid(4, 2, 4, 2)
frame = tube(boundary_paths(_g), r=0.05, segs=8)
_c = cyl(1, 2, segs=24)
rim = tube(edge_path(_c, "top_rim"), r=0.05, segs=8)
posts = tube(edge_path(box(1, 1, 3), "vertical"), r=0.05, segs=8)
"#);
    // A closed rectangular loop with mitred corners: a ring with genus 1.
    assert_eq!(solid(&s, "frame").genus, 1);
    let bb = s.get_part("rim").expect("rim").aabb();
    assert_eq!(solid(&s, "rim").genus, 1);
    assert!((bb.max.z - 1.05).abs() < 1e-9 && (bb.min.z - 0.95).abs() < 1e-9, "rim bbox {bb:?}");
    // Four separate vertical edges: four disjoint posts.
    let i = solid(&s, "posts");
    assert_eq!(i.components, 4);
}

#[test]
fn section_paths_loft_between_two_heights() {
    let s = run(r#"
_a = cyl(1, 1, segs=32)
_b = cyl(0.5, 1, segs=32)
cone = loft([(0, pick(section_path(_a, 0), 0)), (2, pick(section_path(_b, 0.5), 0))], segs=32)
tilted = loft([pick(section_path(_a, 0.25), 0), pick(section_path(_b, 0.5), 0) | move(0, 0, 1.5)])
"#);
    let i = solid(&s, "cone");
    let bb = s.get_part("cone").expect("cone").aabb();
    assert!((bb.max.z - 2.0).abs() < 1e-9 && bb.min.z.abs() < 1e-9, "cone bbox {bb:?}");
    // Matching 32-gons joined vertex to vertex: an n-gon frustum.
    let k = ngon(32.0, 1.0);
    let want = 2.0 / 3.0 * k * (1.0 + 0.5 + 0.25);
    assert!((i.volume - want).abs() < 1e-9, "cone {} vs {want}", i.volume);
    let bb = s.get_part("tilted").expect("tilted").aabb();
    solid(&s, "tilted");
    assert!((bb.min.z - 0.25).abs() < 1e-9 && (bb.max.z - 2.0).abs() < 1e-9, "tilted bbox {bb:?}");
}

#[test]
fn mesh_to_curve_usage_errors() {
    let e = err("x = boundary_paths(box(1,1,1))\n");
    assert!(e.contains("no open boundary"), "{e}");
    let e = err("x = section_path(box(1,1,1), 5)\n");
    assert!(e.contains("does not cut"), "{e}");
    let e = err("x = edge_path(box(1,1,1), \"z>10\")\n");
    assert!(e.contains("picks no edges"), "{e}");
    let e = err("x = section_path([(0,0,0),(1,0,0)], 0)\n");
    assert!(e.contains("must be a part"), "{e}");
    let e = err("x = section_path(box(1,1,1), 0, normal=(0,0,0))\n");
    assert!(e.contains("non-zero normal"), "{e}");
}
