//! Many parts against each other: `clearance` by name with a table, the depth of an overlap,
//! `touching()` for overlaps that are meant, and an `intersect` that finds nothing.

use marmor_core::render::MeasuredSpec;
use marmor_core::{LintOptions, Scene};
use marmor_lang::{eval_script, Dialect};
use serde_json::json;

fn eval(code: &str) -> Result<(Scene, String), String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, code)?;
    if obs.ok { Ok((s, obs.text)) } else { Err(obs.text) }
}

fn ok(code: &str) -> (Scene, String) {
    eval(code).unwrap_or_else(|e| panic!("{code}\n{e}"))
}

/// A hull with three mounts sunk 0.1, 0.02 and 0 into it, one that hovers 0.05 over it, and a lamp far off.
const HULL: &str = "
hull = box(8, 4, 1)
mount_a = box(1, 1, 0.4, at=(-3, 0, 0.6))
mount_b = box(1, 1, 0.4, at=(-1, 0, 0.68))
mount_c = box(1, 1, 0.4, at=(1, 0, 0.7))
mount_d = box(1, 1, 0.4, at=(3, 0, 0.75))
lamp = sphere(0.3, at=(0, 0, 5))
";

/// The number after `key` in the line of a report that has both words.
fn number(text: &str, line: [&str; 2], key: &str) -> f64 {
    let l = text.lines().find(|l| line.iter().all(|w| l.contains(w))).unwrap_or_else(|| panic!("no line with {line:?} in {text}"));
    let rest = l.split_once(key).unwrap_or_else(|| panic!("no {key} in {l}")).1;
    rest.split(|c: char| !(c.is_ascii_digit() || c == '.')).next().and_then(|n| n.trim_end_matches('.').parse().ok()).unwrap_or_else(|| panic!("no number after {key} in {l}"))
}

#[test]
fn many_pairs_make_one_table_the_deepest_overlap_on_top() {
    let (_, t) = ok(&format!("{HULL}least = clearance(\"mount_*\", \"hull\")"));
    assert!(t.contains("clearance of 4 pairs: 2 INTERSECTING, 1 CONTACT, 1 CLEAR"), "{t}");
    let at = |w: &str| t.find(&format!("\n  {w} - hull")).unwrap_or_else(|| panic!("no {w} in {t}"));
    assert!(at("mount_a") < at("mount_b") && at("mount_b") < at("mount_c") && at("mount_c") < at("mount_d"), "{t}");
    assert!((number(&t, ["mount_a - hull", ""], "depth=") - 0.1).abs() < 0.006, "{t}");
    assert!((number(&t, ["mount_b - hull", ""], "depth=") - 0.02).abs() < 0.0015, "{t}");
    assert!((number(&t, ["mount_d - hull", ""], "hull: ") - 0.05).abs() < 1e-9, "{t}");
    // One argument: the parts against each other. The value is the smallest distance.
    let (s, t) = ok(&format!("{HULL}between = clearance(\"mount_*\")\nm = box(between, 1, 1)"));
    assert!(t.contains("clearance of 6 pairs: 0 INTERSECTING, 0 CONTACT, 6 CLEAR"), "{t}");
    assert!((s.get_part("m").expect("m").aabb().size().x - 1.0).abs() < 1e-9);
    // Names from a list, helpers and parts mixed; a pair counts once and no part is its own partner.
    let (_, t) = ok(&format!("{HULL}_probe = box(1, 1, 1, at=(0, 0, 4.4))\nfor_all = clearance([\"mount_a\", \"_probe\", lamp], [\"lamp\", \"mount_a\"])"));
    assert!(t.contains("clearance of 3 pairs: 1 INTERSECTING") && t.contains("_probe - lamp: INTERSECTING depth=0.19") && t.contains("mount_a - lamp: 4."), "{t}");
}

#[test]
fn one_pair_by_name_reads_like_one_pair_of_variables() {
    let line = |call: &str| {
        let (_, t) = ok(&format!("{HULL}{call}"));
        t.lines().find(|l| l.contains("query: clearance(")).unwrap_or_else(|| panic!("{t}")).to_string()
    };
    assert_eq!(line("clearance(mount_d, hull)"), line("clearance(\"mount_d\", \"hull\")"));
    assert!(line("clearance(mount_a, hull)").contains("INTERSECTING depth=0.1"), "{}", line("clearance(mount_a, hull)"));
    // A plate that a pin runs through, and a ball wholly inside a box.
    let deep = |code: &str| number(&ok(code).1, ["query: clearance(", ""], "depth=");
    assert!((deep("a = box(4, 4, 4)\nb = sphere(0.5, 32, at=(1, 0, 0))\nclearance(a, b)") - 1.5).abs() < 0.08);
    assert!((deep("a = box(1, 1, 1)\nb = box(1, 1, 1)\nclearance(a, b)") - 0.5).abs() < 0.03, "two parts in the same place");
    for (call, why) in [("clearance(\"mount_x\", \"hull\")", "no part is called 'mount_x'"), ("clearance(\"wing_*\")", "no part fits 'wing_*'"), ("clearance(\"hull\")", "no pair"), ("clearance(hull)", "missing part b"), ("clearance(3, hull)", "its name in quotes")] {
        let e = eval(&format!("{HULL}{call}")).err().unwrap_or_else(|| panic!("{call} passed"));
        assert!(e.contains(why), "{call}: {e}");
    }
}

#[test]
fn overlaps_that_are_meant_are_not_findings() {
    let overlaps = |extra: &str| {
        let r = ok(&format!("{HULL}{extra}")).0.lint(LintOptions::default());
        let found: Vec<(String, String)> = r.findings.iter().filter(|f| f.code == "PART_INTERSECTION").map(|f| (f.part.clone(), f.message.clone())).collect();
        (found, r.allowed, r.full_text())
    };
    let (found, allowed, text) = overlaps("");
    assert_eq!((found.len(), allowed), (2, 0), "{found:?}");
    assert!(found[0].0.contains("mount_a") && found[0].1.contains("depth=0.1") && found[1].0.contains("mount_b"), "the deepest first: {found:?}");
    assert!(text.contains("INTERSECTING(depth 0."), "{text}");
    let (found, allowed, text) = overlaps("touching(\"mount_*\", \"hull\")");
    assert_eq!((found.len(), allowed), (0, 2), "{found:?}");
    assert!(text.contains("allowed by touching(): 2 overlapping pair(s)"), "{text}");
    // The order does not matter, and what lies deeper than `depth` is still told.
    let (found, allowed, _) = overlaps("touching(\"hull\", \"mount_*\", depth=0.05)");
    assert_eq!((found.len(), allowed), (1, 1), "{found:?}");
    assert!(found[0].0.contains("mount_a"));
    assert_eq!(overlaps("touching(\"mount_a\")").1, 1, "one name: with any part");
    // undo() takes it back with the rest.
    let mut s = Scene::new();
    let mut run = |code: &str| eval_script(&mut s, Dialect::Pipe, code).map(|o| o.ok);
    assert_eq!(run(HULL), Ok(true));
    assert!(run("touching(\"mount_*\", \"hull\")\nbad = nothing_here").is_err());
    assert_eq!(s.touching.len(), 0, "a script that fails leaves nothing behind");
}

#[test]
fn nothing_in_common_is_said_as_it_is() {
    // The middle of a face shaped like a U lies in the opening, where the peg stands.
    let peg = "mount = box(2.7, 7, 5.6) | cut(box(3.7, 4.7, 5.6, at=(1.8, 0, 1.2)))\npeg = cyl(1.2, 9, 12, axis=x, at=(4.6, 0, 0.5))\n";
    for call in ["x = peg | intersect(mount)", "x = mount | intersect(peg)"] {
        let e = eval(&format!("{peg}{call}")).err().unwrap_or_else(|| panic!("{call} found something"));
        assert!(e.contains("do not overlap") && e.contains("clearance(a, b)"), "{call}: {e}");
    }
    let (s, t) = ok(&format!("{peg}y = peg | cut(mount)\nclearance(peg, mount)"));
    assert!(t.contains("CLEAR min_dist="), "{t}");
    assert!((s.get_part("y").expect("y").signed_volume() - s.get_part("peg").expect("peg").signed_volume()).abs() < 1e-9);
}

#[test]
fn a_camera_in_the_wrong_unit_says_so() {
    let (s, _) = ok("car = box(1.8, 4.2, 1.3)");
    let note = |eye: [f64; 3], look: [f64; 3]| s.camera_note(&MeasuredSpec::from_json(&json!({"eye": eye, "look": look, "size": [64, 64]})).expect("a camera"));
    let far = note([300.0, 400.0, 160.0], [0.0, 40.0, 70.0]).expect("centimetres on a model in metres");
    assert!(far.contains("units(\"cm\")") && far.contains(" m across"), "{far}");
    assert!(note([0.03, 0.04, 0.016], [0.0, 0.004, 0.007]).is_none(), "a close-up");
    assert!(note([0.003, 0.004, 0.0016], [0.0, 0.0004, 0.0007]).is_some(), "metres on a model in millimetres");
    assert!(note([4.0, 5.0, 1.6], [0.0, 0.0, 0.7]).is_none());
    assert!(note([40.0, 50.0, 16.0], [0.0, 0.0, 0.7]).is_none(), "a long lens still looks at the car");
}
