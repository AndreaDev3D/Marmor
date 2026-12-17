//! `remesh(mode="blocks"|"smooth"|"sharp")` is Blender 5.1's Remesh modifier octree modes (a port
//! of intern/dualcon; marmor-core tests/dualcon_blender.rs compares 61 cases quad by quad). Here:
//! the pipe options reach it, and Blender's counts on its default cube (= `box(2,2,2)`).

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n{e}"));
    assert!(obs.ok, "{}", obs.text);
    (s, obs.text)
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) => {
            assert!(!o.ok, "expected an error: {src}");
            o.text
        }
        Err(e) => e,
    }
}

fn inv(s: &Scene, name: &str) -> MeshInvariants {
    let i = MeshInvariants::compute(s.get_part(name).expect("part"));
    assert!(i.is_valid_solid(), "{name}: {i:?}");
    i
}

#[test]
fn cube_counts_equal_blender() {
    // Blender 5.1, default cube, scale 0.9: depth 3 -> 296 V / 294 F, depth 4 -> 1352 / 1350, in all
    // three modes.
    for mode in ["blocks", "smooth", "sharp"] {
        let (s, text) = run(&format!("a = box(2,2,2) | remesh(mode=\"{mode}\", depth=3)\nb = box(2,2,2) | remesh(mode=\"{mode}\", depth=4)"));
        let (a, b) = (inv(&s, "a"), inv(&s, "b"));
        assert_eq!((a.verts, a.faces, b.verts, b.faces), (296, 294, 1352, 1350), "{mode}");
        assert!(text.contains(&format!("remesh {mode}: depth 4, 1352 vertices, 1350 faces")), "{text}");
    }
    // Blocks: cell centres at +-(1 - 1/36) (the 8-cell grid spans 2/0.9).
    let (s, _) = run("a = box(2,2,2) | remesh(mode=\"blocks\", depth=3)");
    let m = s.get_part("a").unwrap();
    let max = m.verts.iter().fold(0.0f64, |a, v| a.fmax(v.x.abs()));
    assert!((max - (1.0 - 1.0 / 36.0)).abs() < 1e-6, "{max}");
}

#[test]
fn options_reach_dualcon() {
    // Remove Disconnected and Threshold (Blender: 728 / 726 with the ball dropped, 812 / 808 kept).
    let (s, _) = run(
        "a = box(1,1,1) | add(sphere(0.2, at=(2,0,0))) | remesh(mode=\"smooth\", depth=5)\n\
         b = box(1,1,1) | add(sphere(0.2, at=(2,0,0))) | remesh(mode=\"smooth\", depth=5, remove_disconnected=false)",
    );
    assert_eq!((inv(&s, "a").components, inv(&s, "b").components), (1, 2));
    // Scale: a smaller scale leaves more margin, so fewer cells on the part.
    let (s, _) = run("a = box(2,2,2) | remesh(mode=\"blocks\", depth=4, scale=0.5)\nb = box(2,2,2) | remesh(mode=\"blocks\", depth=4)");
    assert!(inv(&s, "a").faces < inv(&s, "b").faces);
    assert!(err("a = box(2,2,2) | remesh(mode=\"sharp\", scale=0)").contains("scale"));
    assert!(err("a = box(2,2,2) | remesh(mode=\"sharp\", scale=1)").contains("scale"));
    assert!(err("a = box(2,2,2) | remesh(mode=\"sharp\", depth=0)").contains("depth"));
    assert!(err("a = box(2,2,2) | remesh(mode=\"sharp\", depth=11)").contains("max_faces_per_part"));
    assert!(err("a = box(2,2,2) | remesh(mode=\"sharp\", threshold=2)").contains("threshold"));
}

/// Blender's output joins two cells that touch only along an edge (4 quads on one edge: its
/// rotated cube at depth 5). Marmor gives each piece its own copy of those vertices: Blender's
/// faces and positions, a valid solid.
#[test]
fn edge_touching_cells_are_split() {
    let (s, _) = run("a = box(2,2,2) | rot(30, 20, 10) | remesh(mode=\"smooth\", depth=5)");
    let a = inv(&s, "a");
    assert!(a.faces > 2700, "{a:?}");
}
