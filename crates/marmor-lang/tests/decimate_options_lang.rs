//! Decimate's Blender options against Blender 5.1 counts: collapse with Triangulate off (default)
//! and on, Planar with Delimit (none by default) and All Boundaries, angle 0, and the Limited
//! Dissolve anchors that must not move (it shares the planar engine).

use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

/// (vertices, faces, triangles, quads) of part `p` built by `src`.
fn counts(src: &str) -> (usize, usize, usize, usize) {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, &format!("p = {src}")).unwrap_or_else(|e| panic!("{src}: {e}"));
    assert!(obs.ok, "{src}: {}", obs.text);
    let m = s.get_part("p").unwrap_or_else(|e| panic!("{e}"));
    let n = |k: usize| m.faces.iter().filter(|f| f.verts.len() == k).count();
    (m.verts.len(), m.faces.len(), n(3), n(4))
}

const TWO_MAT_GRID: &str = "grid(2, 2, nx=6) | mat(\"a\") | mat(\"b\", faces=\"x>0\")";
const TWO_MAT_BOX: &str = "box(2, 2, 0.1) | knife(normal=(1,0,0), offset=0) | mat(\"a\") | mat(\"b\", faces=\"x>0\")";
const BENT: &str = "grid(2, 2, nx=6) | shape_key(\"k\", expr=\"(x, y, 0.3*x*x)\") | shape_mix(\"k\", 1)";

#[test]
fn planar_matches_blender_counts() {
    let cases: [(String, (usize, usize)); 9] = [
        ("grid(2, 2, nx=6) | decimate(mode=\"planar\", angle=5)".into(), (4, 1)),
        ("grid(2, 2, nx=6) | decimate(mode=\"planar\", angle=0)".into(), (49, 36)),
        ("grid(2, 2, nx=6) | decimate(mode=\"planar\", angle=0, all_boundaries=true)".into(), (49, 36)),
        (format!("{TWO_MAT_GRID} | decimate(mode=\"planar\", angle=5)"), (4, 1)),
        (format!("{TWO_MAT_GRID} | decimate(mode=\"planar\", angle=5, delimit=\"material\")"), (6, 2)),
        (format!("{TWO_MAT_BOX} | decimate(mode=\"planar\", angle=5)"), (8, 6)),
        (format!("{TWO_MAT_BOX} | decimate(mode=\"planar\", angle=5, delimit=[\"material\"])"), (12, 10)),
        (format!("{BENT} | decimate(mode=\"planar\", angle=5)"), (14, 6)),
        ("cyl(1, 2, segs=32) | decimate(mode=\"planar\", angle=5)".into(), (64, 34)),
    ];
    for (src, want) in &cases {
        let (v, f, _, _) = counts(src);
        assert_eq!((v, f), *want, "{src}");
    }
}

#[test]
fn all_boundaries_never_removes_a_face() {
    // Blender: 2 V / 0 F and 9 V / 4 F (faces collapsed away); Marmor stops at a triangle.
    assert_eq!(counts("grid(2, 2, nx=6) | decimate(mode=\"planar\", angle=5, all_boundaries=true)").0, 3);
    let (v, f, t, _) = counts(&format!("{BENT} | decimate(mode=\"planar\", angle=5, all_boundaries=true)"));
    assert_eq!((v, f, t), (12, 6, 2));
}

#[test]
fn limited_dissolve_unchanged() {
    // Blender: 451/422 and 413/372, set by its own rounding noise among tied edges (see
    // qa_r4_topo.rs, limited_dissolve_matches_blender_counts).
    assert_eq!(counts("sphere() | limited_dissolve()").0, 450);
    assert_eq!(counts("sphere() | limited_dissolve()").1, 424);
    let (v, f, _, _) = counts("sphere(1, segs=48) | scale(3,1,1) | limited_dissolve()");
    assert_eq!((v, f), (406, 372));
}

#[test]
fn collapse_triangulate_option() {
    // Blender 5.1 on its 32x16 UV sphere at ratio 0.3: 146 V; Triangulate on gives 288 triangles.
    let (v, f, t, _) = counts("sphere(1, segs=32) | decimate(0.3, triangulate=true)");
    assert_eq!((v, f, t), (146, 288, 288));
    // Triangulate off (the default) joins triangles back into quads where they still share a
    // source face's diagonal. Blender 5.1 on this same mesh: 146 V / 248 faces, 40 of them quads
    // (on its own UV sphere primitive, whose elements come in another order, 255 / 33).
    let (v, f, _, q) = counts("sphere(1, segs=32) | decimate(0.3)");
    assert_eq!((v, f, q), (146, 248, 40));
}

#[test]
fn delimit_names_are_checked() {
    let mut s = Scene::new();
    let r = eval_script(&mut s, Dialect::Pipe, "p = grid(2, 2, nx=6) | decimate(mode=\"planar\", delimit=\"colour\")");
    let text = match r {
        Ok(o) => o.text,
        Err(e) => e,
    };
    assert!(text.contains("unknown delimit"), "{text}");
}

/// QA r5p2 M1: Symmetry X with a vertex group on a 24x12 sphere. A collapse next to the mirror plane
/// changed the topology around its mirror edge, whose collapse then doubled an edge (Blender 5.1
/// does the same on this sphere written as exact single-precision text: one edge on four faces).
/// The mirror now waits as an invalid edge; the result is closed at every ratio.
#[test]
fn symmetric_vgroup_collapse_stays_closed() {
    for r in ["0.2", "0.3", "0.5"] {
        for tri in ["false", "true"] {
            let src = format!("sphere(1, 24, rings=12) | vgroup(\"g\", sel=\"z>0.3\") | decimate({r}, vgroup=\"g\", symmetry=\"x\", triangulate={tri})");
            let (v, f, _, _) = counts(&src);
            assert_eq!((v, f), if tri == "true" { (174, 344) } else { (174, 196) }, "{src}");
        }
    }
}
