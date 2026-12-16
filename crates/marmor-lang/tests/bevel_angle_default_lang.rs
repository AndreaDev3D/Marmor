//! `bevel`'s default angle limit: 30 degrees only for the broad selectors (`all`, `sharp`,
//! `convex`, `concave`); an explicit selection is bevelled whole, as Blender's Bevel tool does.

use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, Vec<String>) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    let warnings = obs.warnings;
    (s, warnings)
}

fn faces(src: &str) -> (usize, Vec<String>) {
    let (s, w) = run(src);
    (s.get_part("a").expect("part a").faces.len(), w)
}

#[test]
fn explicit_selection_bevels_every_selected_edge() {
    // A 14-sided cylinder: the vertical seams bend 25.7 degrees, under the broad default of 30.
    // `z>-0.6`: every edge (explicit). All 14 seams and both rims are bevelled, no warning: the
    // same as `all` with angle=0.
    let (explicit, w) = faces("a = cyl(1, 1, segs=14) | bevel(\"z>-0.6\", 0.02)");
    let (all0, _) = faces("a = cyl(1, 1, segs=14) | bevel(\"all\", 0.02, angle=0)");
    assert_eq!(explicit, all0, "{w:?}");
    assert!(w.iter().all(|x| !x.contains("flatter than")), "{w:?}");
    // The same selection with angle=30 given leaves the seams sharp.
    let (limited, w) = faces("a = cyl(1, 1, segs=14) | bevel(\"z>-0.6\", 0.02, angle=30)");
    // 16 faces + 28 rim strips.
    assert_eq!(limited, 16 + 28, "{w:?}");
    assert!(explicit > limited);
    assert!(w.iter().any(|x| x.contains("14 selected edge(s) flatter than angle=30")), "{w:?}");
}

#[test]
fn broad_selectors_keep_the_30_degree_limit() {
    for sel in ["all", "all and z>-0.6", "convex"] {
        let (n, w) = faces(&format!("a = cyl(1, 1, segs=14) | bevel(\"{sel}\", 0.02)"));
        assert_eq!(n, 16 + 28, "{sel}: {w:?}");
    }
}

fn counts(src: &str) -> (usize, usize) {
    let (s, w) = run(src);
    let p = s.get_part("a").expect("part a");
    // `all` selects every edge and reports those under the angle; a bare `sharp` / `convex`
    // selects at the angle, so it has none to report.
    if !src.contains("\"all\"") {
        assert!(w.iter().all(|x| !x.contains("flatter than")), "{src}: {w:?}");
    }
    (p.verts.len(), p.faces.len())
}

#[test]
fn bare_broad_selectors_follow_the_bevel_angle_as_blender() {
    // Blender 5.1's Bevel modifier, limit method Angle 30, width 0.05, 1 segment, on n-sided
    // prisms (the sides bend 360/n degrees): n=11 every edge (66 V, 68 F); n=12, sides at exactly
    // 30 degrees, the rims only (48 V, 38 F; an edge bevels when dot < cos(angle + 1.75e-7)); n=13
    // the rims only (52 V, 41 F); angle 29.99 on n=12 every edge (72 V, 74 F). A bare `sharp`,
    // `convex` or `all` takes the bevel's angle, not the selector's own 35 degrees.
    for sel in ["all", "sharp", "convex"] {
        assert_eq!(counts(&format!("a = cyl(1, 2, segs=11) | bevel(\"{sel}\", 0.05)")), (66, 68), "{sel} n11");
        assert_eq!(counts(&format!("a = cyl(1, 2, segs=12) | bevel(\"{sel}\", 0.05)")), (48, 38), "{sel} n12");
        assert_eq!(counts(&format!("a = cyl(1, 2, segs=13) | bevel(\"{sel}\", 0.05)")), (52, 41), "{sel} n13");
        assert_eq!(counts(&format!("a = cyl(1, 2, segs=12) | bevel(\"{sel}\", 0.05, angle=29.99)")), (72, 74), "{sel} n12 29.99");
    }
    // A selector with its own number keeps it: convex:35 leaves the 32.7-degree sides sharp.
    assert_eq!(counts("a = cyl(1, 2, segs=11) | bevel(\"convex:35\", 0.05)"), (44, 35));
}
