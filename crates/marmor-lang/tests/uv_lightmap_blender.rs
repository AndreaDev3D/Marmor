//! `lightmap_pack()` is Blender 5.1's Lightmap Pack (`uvcalc_lightmap.py` with
//! `mathutils.geometry.box_pack_2d`, `mathutils.kdtree` and `box_fit_2d`). The anchors are
//! Blender's UVs for the same corner of the same face, with Blender run on the mesh Marmor built
//! (imported from `.obj`, so both have the same face and corner order) and the operator's
//! defaults (margin 0.1, quality 12).

use marmor_core::fmath::Fmath;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval: {e}"));
    assert!(obs.ok, "{}", obs.text);
    s
}

fn packed(src: &str) -> PolyMesh {
    let s = run(src);
    (**s.get_part("a").expect("part a")).clone()
}

/// (face, corner, Blender's UV).
fn check(src: &str, faces: usize, anchors: &[(usize, usize, [f64; 2])]) {
    let m = packed(src);
    assert_eq!(m.faces.len(), faces, "{src}");
    for &(f, c, want) in anchors {
        let got = m.faces[f].uvs[c];
        let d = (f64::from(got[0]) - want[0]).abs().fmax((f64::from(got[1]) - want[1]).abs());
        assert!(d < 2e-6, "{src}: face {f} corner {c}: {got:?} vs Blender {want:?}");
    }
    for f in &m.faces {
        assert_eq!(f.uvs.len(), f.verts.len());
        assert!(f.uvs.iter().all(|p| p[0].is_finite() && p[1].is_finite() && (0.0..=1.0).contains(&p[0]) && (0.0..=1.0).contains(&p[1])));
    }
}

#[test]
fn quads_match_blender() {
    check(
        "a = box() | lightmap_pack()",
        6,
        &[(0, 0, [0.998999, 0.001001]), (3, 2, [0.334334, 0.332332]), (5, 1, [0.001001, 0.667668])],
    );
    // Every face of a 1 x 2 x 3 box rounds to the same power-of-two box, as in Blender.
    check(
        "a = box(1, 2, 3) | lightmap_pack()",
        6,
        &[(0, 0, [0.998999, 0.001001]), (1, 1, [0.001001, 0.001001]), (2, 2, [0.001001, 0.665666]), (3, 3, [0.665666, 0.332332]), (4, 0, [0.665666, 0.334334]), (5, 1, [0.001001, 0.667668])],
    );
}

#[test]
fn ngons_match_blender() {
    // The 32-gon caps: Blender's Newell normal, its half-turn for the bottom cap and the
    // rotating-calipers box fit pick the same of the equal-area turns.
    check(
        "a = cyl() | lightmap_pack()",
        34,
        &[(0, 0, [0.998999, 0.443443]), (33, 0, [0.121956, 0.221221]), (33, 5, [0.025583, 0.181302]), (30, 7, [0.013533, 0.281177])],
    );
}

#[test]
fn triangle_pairs_match_blender() {
    // Triangles are paired by Blender's KD-tree over their sorted edge lengths.
    check(
        "a = sphere() | lightmap_pack()",
        512,
        &[(0, 0, [0.426001, 0.447998]), (1, 2, [0.448999, 0.498999]), (100, 1, [0.226001, 0.251001]), (300, 3, [0.698999, 0.698999]), (511, 2, [0.597998, 0.051001])],
    );
    check("a = icosphere() | lightmap_pack()", 80, &[(0, 0, [0.001001, 0.001001]), (41, 1, [0.001001, 0.855141]), (79, 2, [0.144859, 0.141856])]);
    check(
        "a = sphere(1, segs=48) | scale(3, 1, 1) | lightmap_pack()",
        768,
        &[(0, 0, [0.114637, 0.179816]), (50, 1, [0.137365, 0.137365]), (700, 2, [0.501001, 0.680817]), (767, 0, [0.091910, 0.179816])],
    );
}

#[test]
fn lightmap_pack_is_fast_on_curved_parts() {
    // QA M14: the 768-face hull took 23-30 s before the port (Blender: 0.25 s).
    for src in ["a = sphere(1, segs=48) | scale(3, 1, 1) | lightmap_pack()", "a = sphere(1, segs=64, rings=32) | lightmap_pack()"] {
        let t = std::time::Instant::now();
        let m = packed(src);
        let dt = t.elapsed();
        assert!(m.faces.len() >= 768);
        assert!(dt.as_secs_f64() < 1.0, "{src}: {dt:?}");
    }
}
