//! `multires`, `multires_level`, `apply_base`, `rebuild_subdiv`, `unsubdivide`,
//! `multires_apply` (parity backlog G14).

use marmor_core::fmath::Fmath;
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

fn part<'a>(s: &'a Scene, k: &str) -> &'a marmor_core::PolyMesh {
    let m = s.get_part(k).expect("test fixture is valid");
    assert!(MeshInvariants::compute(m).is_valid_solid(), "{k}");
    m
}

#[test]
fn sculpted_detail_survives_a_level_round_trip() {
    let s = run("a = box(2, 2, 2) | multires(3) | displace(0.15, expr=\"exp(-((x-0.85)*(x-0.85)+y*y+z*z)*10)\")\n\
                 low = a | multires_level(1)\n\
                 back = low | multires_level(3)\n\
                 plain = box(2, 2, 2) | subsurf(3, limit_surface=true)\n\
                 flat = box(2, 2, 2) | multires(3)");
    let (a, low, back, plain) = (part(&s, "a"), part(&s, "low"), part(&s, "back"), part(&s, "plain"));
    assert_eq!(low.faces.len(), 24);
    assert_eq!(back.faces.len(), 384);
    // Same vertices as the sculpted top level, to rounding.
    let worst = a.verts.iter().zip(&back.verts).map(|(p, q)| (*p - *q).len()).fold(0.0, f64::fmax);
    assert!(worst < 1e-9, "{worst}");
    assert!(back.signed_volume() > plain.signed_volume() + 0.01);
    // An undisplaced stack shows Blender's limit surface, like subsurf(limit_surface=true).
    assert!((part(&s, "flat").signed_volume() - plain.signed_volume()).abs() < 1e-6);
    // The bump is on the +x side: the brushed area moved out, the opposite side did not.
    let bb = back.aabb();
    assert!(bb.max.x > plain.aabb().max.x + 0.1 && (bb.min.x - plain.aabb().min.x).abs() < 1e-6);
}

#[test]
fn edits_at_lower_levels_and_on_the_cage() {
    let s = run("a = box(2, 2, 2) | multires(2)\n\
                 b = a | multires_level(1) | transform(\"top\", move=(0, 0, 0.3)) | multires_level(2)\n\
                 c = a | multires_level(0) | transform(verts=\"all\", move=(5, 0, 0)) | multires_level(2)\n\
                 d = b | apply_base() | multires_level(0)\n\
                 e = b | multires_apply()");
    let (a, b, c, d, e) = (part(&s, "a"), part(&s, "b"), part(&s, "c"), part(&s, "d"), part(&s, "e"));
    assert!(b.aabb().max.z > a.aabb().max.z + 0.2);
    // The cage moved by 5: every top-level vertex moves by 5.
    assert!(c.verts.iter().zip(&a.verts).all(|(p, q)| ((*p - *q).x - 5.0).abs() < 1e-9));
    // Apply Base raises the cage's top toward the edit.
    assert!(d.aabb().max.z > 1.05, "{}", d.aabb().max.z);
    assert!(e.multires.is_none());
    assert_eq!(e.faces.len(), b.faces.len());
}

#[test]
fn rebuild_and_unsubdivide() {
    let s = run("a = box(2, 1, 1) | subsurf(2) | rebuild_subdiv()\n\
                 b = a | multires_level(0)\n\
                 c = box(2, 2, 2) | subsurf(3) | rebuild_subdiv(1) | unsubdivide() | multires_level(0)");
    assert_eq!(part(&s, "a").faces.len(), 96);
    assert_eq!(part(&s, "b").faces.len(), 6);
    assert_eq!(part(&s, "c").faces.len(), 24);
}

#[test]
fn simple_levels_match_blender() {
    // Blender 5.1 Simple multires: level 1 linear, further levels the Catmull-Clark limit of the
    // level below with the base edges infinitely sharp, so points slide within each flat face.
    // Reference cap vertices exported from Blender (irregular hexagonal prism, level 2); none of
    // them is on the bilinear subdivision (the nearest bilinear point is 0.10-0.13 away).
    let s = run("h = extrude2d([(0,0),(3,0),(3.5,1),(2,2.5),(0.5,2),(-0.3,1)], 0, 1) | multires(2, simple=true)\n\
                 lin = extrude2d([(0,0),(3,0),(3.5,1),(2,2.5),(0.5,2),(-0.3,1)], 0, 1) | subdivide(2)\n\
                 h3 = extrude2d([(0,0),(3,0),(3.5,1),(2,2.5),(0.5,2),(-0.3,1)], 0, 1) | multires(3, simple=true)\n\
                 h31 = h3 | multires_level(1)");
    let (h, lin) = (part(&s, "h"), part(&s, "lin"));
    assert_eq!(h.verts.len(), 146);
    assert!((h.signed_volume() - 6.8).abs() < 1e-9);
    for r in [(2.446875, 0.761719), (0.556945, 0.744358), (2.213368, 1.458333), (0.647656, 1.332899)] {
        let r = marmor_core::math::Vec3::new(r.0, r.1, 1.0);
        let d = h.verts.iter().map(|p| (*p - r).len()).fold(f64::MAX, f64::fmin);
        assert!(d < 1e-5, "Blender vertex {r:?} off by {d}");
        let dl = lin.verts.iter().map(|p| (*p - r).len()).fold(f64::MAX, f64::fmin);
        assert!(dl > 0.05, "{dl}");
    }
    // Showing level 1 of a 3-level stack gives the level-3 values at the level-1 vertices.
    let (h3, h31) = (part(&s, "h3"), part(&s, "h31"));
    assert!(h31.verts.iter().zip(&h3.verts).all(|(a, b)| (*a - *b).len() < 1e-12));
}

#[test]
fn multires_usage_errors() {
    assert!(err("a = box(1, 1, 1) | multires_level(1)").contains("no multires stack"));
    assert!(err("a = box(1, 1, 1) | multires(2) | multires_level(3)").contains("above"));
    assert!(err("a = box(1, 1, 1) | multires(9)").contains("levels"));
    assert!(err("a = box(1, 1, 1) | rebuild_subdiv()").contains("not a subdivided mesh"));
    assert!(err("a = box(1, 1, 1) | multires(2) | subdivide(1) | multires_level(1)").contains("changed its vertices or faces"));
    assert!(err("a = box(1, 1, 1) | multires(2) | multires(1)").contains("multires_level"));
}
