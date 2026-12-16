//! Blender's QuadriFlow Remesh operator options on `remesh(mode="quad")`: the Faces / Ratio /
//! Edge Length target modes, the seed and Smooth Normals.

use marmor_core::invariants::MeshInvariants;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let o = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(o.ok, "{}", o.text);
    s
}

fn fails(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) => {
            assert!(!o.ok, "should fail: {src}\n{}", o.text);
            o.text
        }
        Err(e) => e,
    }
}

fn faces(s: &Scene, k: &str) -> usize {
    let m = s.get_part(k).expect("part");
    assert!(MeshInvariants::compute(m).is_valid_solid(), "{k}");
    assert!(m.faces.iter().all(|f| f.verts.len() == 4), "{k}: all quads");
    m.faces.len()
}

#[test]
fn ratio_and_edge_length_set_the_target_as_blender_does() {
    // Ratio: the current face count times the ratio (box subdivided twice: 96 faces).
    let s = run("a = box(2,2,2) | subdivide(2) | remesh(mode=\"quad\", ratio=4)\n\
                 b = box(2,2,2) | subdivide(2) | remesh(mode=\"quad\", faces=384)");
    assert_eq!(faces(&s, "a"), faces(&s, "b"), "ratio=4 of 96 faces is faces=384");
    // Edge length: the mesh area over the squared length (box area 24, edge 0.25: 384 faces).
    let s = run("c = box(2,2,2) | remesh(mode=\"quad\", edge_length=0.25)\n\
                 d = box(2,2,2) | remesh(mode=\"quad\", faces=384)");
    assert_eq!(faces(&s, "c"), faces(&s, "d"), "edge_length=0.25 on area 24 is faces=384");
}

#[test]
fn target_modes_are_exclusive_and_checked() {
    let e = fails("a = box(2,2,2) | remesh(mode=\"quad\", faces=300, ratio=2)");
    assert!(e.contains("one of faces=, ratio= and edge_length="), "{e}");
    let e = fails("a = box(2,2,2) | remesh(mode=\"quad\", ratio=0)");
    assert!(e.contains("ratio= must be above 0"), "{e}");
    let e = fails("a = box(2,2,2) | remesh(mode=\"quad\", edge_length=5)");
    assert!(e.contains("from 6 to 200000 faces (edge_length= gives 0)"), "{e}");
    let e = fails("a = box(2,2,2) | remesh(mode=\"quad\", seed=-1)");
    assert!(e.contains("seed= must be a whole number"), "{e}");
    let e = fails("a = box(2,2,2) | remesh(seed=2)");
    assert!(e.contains("seed= is a quad remesh option"), "{e}");
}

#[test]
fn seeds_give_valid_layouts_and_repeat_exactly() {
    let src = "a = sphere(1) | remesh(mode=\"quad\", faces=400, seed=3)\n\
               b = sphere(1) | remesh(mode=\"quad\", faces=400, seed=3)\n\
               c = sphere(1) | remesh(mode=\"quad\", faces=400, seed=0)\n\
               d = sphere(1) | remesh(mode=\"quad\", faces=400)";
    let s = run(src);
    for k in ["a", "b", "c", "d"] {
        faces(&s, k);
    }
    let (a, b) = (s.get_part("a").expect("a"), s.get_part("b").expect("b"));
    assert_eq!(a.verts, b.verts, "the same seed gives the same mesh");
    let (c, d) = (s.get_part("c").expect("c"), s.get_part("d").expect("d"));
    assert_eq!(c.verts, d.verts, "seed=0 is the default");
}

#[test]
fn smooth_normals_shades_the_result_smooth() {
    let s = run("a = box(2,2,2) | remesh(mode=\"quad\", faces=200, smooth_normals=true)\n\
                 b = box(2,2,2) | remesh(mode=\"quad\", faces=200)");
    assert_eq!(s.get_part("a").expect("a").smooth_angle_deg, Some(180.0));
    assert_ne!(s.get_part("b").expect("b").smooth_angle_deg, Some(180.0));
}
