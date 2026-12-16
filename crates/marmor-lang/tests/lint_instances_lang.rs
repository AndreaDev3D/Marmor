//! Lint on `inst()` copies, the needle-only aspect rule and the `+N more` tails:
//! - every copy of an instance set is placed and tested against the parts and the other copies
//!   (bolts through a rib are an interpenetration whether they are parts or instances), with one
//!   finding per set pair naming how many copies;
//! - EXTREME_ASPECT fires for needles and rods (longest side over the middle one), not for flat
//!   plates (thin plates are THIN_WALL's finding);
//! - the `tags:` line of the observation says how many names it leaves out.
//!
//! Inputs are grid-exact (integer and half-integer sizes) and include flush, coplanar contacts.

use marmor_core::{LintOptions, Scene};
use marmor_lang::{eval_script, Dialect};

fn scene(code: &str) -> (Scene, String) {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, code).expect("script failed");
    assert!(obs.ok, "script not ok:\n{}", obs.text);
    (s, obs.text)
}

fn codes(s: &Scene) -> Vec<(String, String, String)> {
    s.lint(LintOptions::default()).findings.into_iter().map(|f| (f.code, f.part, f.message)).collect()
}

#[test]
fn instance_copies_through_a_part_are_found() {
    // Four bolts placed with inst() straight through a rib, one clear of it.
    let (s, _) = scene(
        "rib = box(8, 1, 2, z0=0)\n\
         _bolt = cyl(0.2, 3, segs=12)\n\
         inst(_bolt, at=[(-3, 0, 1), (-1, 0, 1), (1, 0, 1), (3, 0, 1), (6, 0, 1)], name=\"bolt\")",
    );
    let f = codes(&s);
    let hits: Vec<_> = f.iter().filter(|x| x.0 == "PART_INTERSECTION").collect();
    assert_eq!(hits.len(), 1, "one grouped finding: {f:?}");
    assert_eq!(hits[0].1, "rib<->bolt", "{f:?}");
    assert!(hits[0].2.contains("(4 pairs: rib<->bolt_0, rib<->bolt_1, rib<->bolt_2, rib<->bolt_3)"), "{f:?}");
    let rep = s.lint(LintOptions::default());
    assert_eq!(rep.contacts.iter().filter(|c| c.b.starts_with("bolt_")).count(), 4, "{:?}", rep.contacts);
    assert!(!rep.contacts.iter().any(|c| c.b == "bolt_4" || c.a == "bolt_4"));
}

#[test]
fn a_single_copy_is_named_and_flush_copies_are_clean() {
    let (s, _) = scene(
        "rib = box(8, 1, 2, z0=0)\n\
         _bolt = cyl(0.2, 3, segs=12)\n\
         inst(_bolt, at=[(0, 0, 1)], name=\"bolt\")",
    );
    let f = codes(&s);
    assert!(f.iter().any(|x| x.0 == "PART_INTERSECTION" && x.1 == "rib<->bolt"), "{f:?}");
    // Tiles of one set sitting flush side by side and flush on a base: no finding.
    let (s, _) = scene(
        "base = box(4, 1, 1, z0=-1)\n\
         _tile = box(1, 1, 0.5, z0=0)\n\
         inst(_tile, at=[(-1.5, 0, 0), (-0.5, 0, 0), (0.5, 0, 0), (1.5, 0, 0)], name=\"tile\")",
    );
    let f = codes(&s);
    assert!(f.is_empty(), "{f:?}");
    // Two copies of one set overlapping each other are found too.
    let (s, _) = scene("_tile = box(1, 1, 1)\ninst(_tile, at=[(0, 0, 0), (0.5, 0, 0)], name=\"tile\")");
    let f = codes(&s);
    assert!(f.iter().any(|x| x.0 == "PART_INTERSECTION" && x.1 == "tile_0<->tile_1"), "{f:?}");
}

#[test]
fn instance_shapes_are_linted_once_per_set() {
    // A needle prototype placed three times: one EXTREME_ASPECT finding, under the set name.
    let (s, _) = scene("_pin = box(25, 0.5, 0.5)\ninst(_pin, at=[(0, 0, 0), (0, 2, 0), (0, 4, 0)], name=\"pin\")");
    let f = codes(&s);
    let a: Vec<_> = f.iter().filter(|x| x.0 == "EXTREME_ASPECT").collect();
    assert_eq!(a.len(), 1, "{f:?}");
    assert_eq!(a[0].1, "pin");
}

#[test]
fn flat_plates_are_not_extreme_aspect_but_needles_are() {
    // Plates like the test models' panels, belts and PCBs: two long sides, one short.
    for src in [
        "p = box(300, 200, 2)",
        "p = box(565, 4.5, 336.5)",
        "p = box(1230, 20.5, 89)",
        "p = box(10, 10, 0.25)",
        "p = cyl(50, 1, segs=32)",
    ] {
        let (s, _) = scene(src);
        let f = codes(&s);
        assert!(!f.iter().any(|x| x.0 == "EXTREME_ASPECT"), "{src}: {f:?}");
    }
    // Needles and rods, and a long thin strip: longest side over 20 x the middle one.
    for src in ["p = box(25, 0.5, 0.5)", "p = cyl(0.5, 30, segs=12)", "p = box(200, 4, 1)"] {
        let (s, _) = scene(src);
        let f = codes(&s);
        assert!(f.iter().any(|x| x.0 == "EXTREME_ASPECT" && x.2.contains("needle/rod")), "{src}: {f:?}");
    }
    // A paper-thin sheet is still reported, as THIN_WALL.
    let (s, _) = scene("sheet = box(10, 10, 0.02)");
    let f = codes(&s);
    assert!(f.iter().any(|x| x.0 == "THIN_WALL") && !f.iter().any(|x| x.0 == "EXTREME_ASPECT"), "{f:?}");
}

#[test]
fn tags_line_counts_the_names_it_leaves_out() {
    // A box has 6 face tags; 4 more named tags make 10: 8 shown, "+2 more".
    let (_, text) = scene(
        "p = box(2, 2, 2) | tag(\"top\", \"t1\") | tag(\"bottom\", \"t2\") | tag(\"left\", \"t3\") | tag(\"right\", \"t4\")",
    );
    let line = text.lines().find(|l| l.trim_start().starts_with("tags:")).expect("tags line");
    assert_eq!(line.split_whitespace().filter(|w| w.contains('(')).count(), 8, "{line}");
    assert!(line.trim_end().ends_with("+2 more"), "{line}");
    // Eight or fewer: no tail.
    let (_, text) = scene("p = box(2, 2, 2)");
    let line = text.lines().find(|l| l.trim_start().starts_with("tags:")).expect("tags line");
    assert!(!line.contains("more"), "{line}");
}
