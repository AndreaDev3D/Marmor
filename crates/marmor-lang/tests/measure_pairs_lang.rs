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
    // undo() takes it back with the rest, and a script that fails leaves nothing behind.
    let mut s = Scene::new();
    let mut run = |code: &str| eval_script(&mut s, Dialect::Pipe, code).map(|o| o.ok);
    assert_eq!(run(HULL), Ok(true));
    assert!(run("touching(\"mount_*\", \"hull\")\nbad = nothing_here").is_err());
    assert_eq!(s.touching.len(), 0);
    let mut run = |code: &str| eval_script(&mut s, Dialect::Pipe, code).map(|o| o.ok);
    assert_eq!(run("touching(\"mount_*\", \"hull\")\nknob = box(1, 1, 1, at=(0, 0, 9))"), Ok(true));
    assert_eq!(run("undo()"), Ok(true));
    assert_eq!((s.touching.len(), s.get_part("knob").is_ok()), (0, false));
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

#[test]
fn two_single_parts_are_always_measured() {
    // One of them has no name, or both are the same part: that was always an answer.
    for (code, d) in [
        ("b = box(1, 1, 1)\nd = clearance(b, box(1, 1, 1, at=(3, 0, 0)))", 2.0),
        ("a = box(1, 1, 1)\nd = clearance(a | move(0, 0, 3), a)", 2.0),
        ("a = box(1, 1, 1)\nd = clearance(a, a | move(0, 0, 3))", 2.0),
        ("d = clearance(box(1, 1, 1), box(1, 1, 1, at=(4, 0, 0)))", 3.0),
        ("p = box(1, 1, 1)\nd = clearance(p, p)", 0.0),
        ("p = box(1, 1, 1)\nd = clearance(\"p\", \"p\")", 0.0),
    ] {
        let (s, t) = ok(&format!("{code}\nm = box(d + 1, 1, 1)"));
        assert!((s.get_part("m").expect("m").aabb().size().x - 1.0 - d).abs() < 1e-9, "{code}: {t}");
        assert!(t.contains(if d > 0.0 { "CLEAR min_dist=" } else { "INTERSECTING depth=0.5" }), "{code}: {t}");
    }
    // A list measures what has no name too, also beside a part that is called like its place.
    let (_, t) = ok("b = box(1, 1, 1)\nc = box(1, 1, 1, at=(0, 3, 0))\nd = clearance([\"b\", \"c\"], box(1, 1, 1, at=(3, 0, 0)))");
    assert!(t.contains("clearance of 2 pairs"), "{t}");
    // One that stands twice in a list is one part, and its name comes before a helper's.
    for list in ["[\"a_*\", a_1]", "[a_1, a_2, a_1]"] {
        let (_, t) = ok(&format!("a_1 = box(1, 1, 1)\na_2 = box(1, 1, 1, at=(3, 0, 0))\nd = clearance({list})"));
        assert!(t.contains("clearance(a_1, a_2): CLEAR") && !t.contains("INTERSECTING"), "{list}: {t}");
    }
    let (_, t) = ok("_h = box(1, 1, 1)\na = _h\nb = box(1, 1, 1, at=(3, 0, 0))\nd = clearance([a, b], [\"a\", \"b\"])");
    assert!(t.contains("clearance(a, b): CLEAR") && !t.contains("INTERSECTING"), "{t}");
    // Two parts of one shape in one place are two parts.
    let (_, t) = ok("p = box(1, 1, 1)\nq = box(1, 1, 1)\nd = clearance([p, q])");
    assert!(t.contains("clearance(p, q): INTERSECTING depth=0.5"), "{t}");
}

#[test]
fn a_thin_part_deep_inside_another_overlaps() {
    let word = |code: &str| {
        let (_, t) = ok(code);
        ["INTERSECTING", "CONTACT", "CLEAR"].into_iter().find(|w| t.contains(&format!("clearance(a, b): {w}"))).unwrap_or_else(|| panic!("{t}"))
    };
    for (a, b, want) in [
        ("box(20, 20, 1)", "cyl(0.001, 0.5, 8) | move(3, 3, 0.6)", "INTERSECTING"),
        ("box(1, 1, 1)", "box(1, 1, 0.0001) | move(0, 0, 0.45)", "INTERSECTING"),
        ("box(1, 1, 1)", "box(2, 2, 0.0001)", "INTERSECTING"),
        ("box(1, 1, 1)", "cyl(0.00005, 3, 8)", "INTERSECTING"),
        // On it, beside it, in a hole that fits: they only touch.
        ("box(1, 1, 1)", "box(1, 1, 0.0001) | move(0, 0, 0.50005)", "CONTACT"),
        ("box(20, 20, 1)", "cyl(0.001, 0.5, 8) | move(3, 3, 0.75)", "CONTACT"),
        ("box(1, 1, 1) | cut(cyl(0.2, 2, 24))", "cyl(0.2, 2, 24)", "CONTACT"),
        // Sheets that cross along their middles, along their mesh lines, and that only meet.
        ("grid(1, 1)", "grid(1, 1) | rot(90, 0, 0)", "INTERSECTING"),
        ("grid(1, 1, nx=2, ny=2)", "grid(1, 1, nx=2, ny=2) | rot(90, 0, 0)", "INTERSECTING"),
        ("grid(1, 1)", "grid(1, 1) | rot(90, 0, 0) | move(0, 0, 0.5)", "CONTACT"),
        ("grid(1, 1)", "grid(1, 1) | rot(90, 0, 0) | move(0, 0.5, 0.5)", "CONTACT"),
        ("grid(1, 1)", "grid(1, 1) | move(0.5, 0, 0)", "CONTACT"),
        ("grid(1, 1)", "box(1, 1, 1) | move(0, 0, 0.5)", "CONTACT"),
        ("grid(1, 1)", "box(0.5, 0.5, 1)", "INTERSECTING"),
        // A sheet that fits between walls crosses one of them here and the other there.
        ("box(1, 1, 1) | delete(faces=\"top or bottom\")", "grid(1, 1)", "CONTACT"),
        ("box(1, 1, 1) | delete(faces=\"top or bottom\")", "grid(1, 1.1)", "INTERSECTING"),
        ("cyl(0.5, 1, 32) | delete(faces=\"top or bottom\")", "cyl(0.5, 1, 32) | delete(faces=\"not top\") | move(0, 0, -0.5)", "CONTACT"),
        // Panels thinner than the depth that counts as an overlap, and round parts that fit.
        ("box(10, 10, 0.002)", "box(10, 10, 0.002) | rot(90, 0, 0)", "INTERSECTING"),
        ("box(10, 10, 0.0002)", "box(10, 10, 0.0002) | rot(60, 0, 0) | move(1, 1, 1)", "INTERSECTING"),
        ("box(10, 10, 0.002)", "box(10, 10, 0.002) | rot(90, 0, 0) | move(0, 0, 5.001)", "CONTACT"),
        ("box(10, 10, 0.002)", "box(10, 10, 0.002) | move(0, 0, 0.002)", "CONTACT"),
    ] {
        for (a, b) in [(a, b), (b, a)] {
            assert_eq!(word(&format!("a = {a}\nb = {b}\nclearance(a, b)")), want, "{a} and {b}");
        }
    }
}

#[test]
fn a_jointed_part_is_swept_through_its_limits() {
    // A door of 1 m on a hinge at the origin, a post in its way and a wall that it only passes.
    let room = "wall = box(0.1, 0.1, 1, at=(0, 1.2, 0))\npost = box(0.1, 0.1, 1, at=(-0.8, 0, 0))\nfloor = box(4, 4, 0.1, at=(0, 0, -0.55))\n\
        door = box(1, 0.02, 0.8, at=(0.5, 0, 0)) | joint(\"floor\", \"revolute\", axis=\"z\", limits=(0, 180), pivot=(0, 0, 0))\n\
        knob = box(0.05, 0.1, 0.05, at=(0.95, 0.06, 0)) | joint(\"door\", \"fixed\")\n";
    let (s, t) = ok(&format!("{room}d = clearance_sweep(\"door\", [\"wall\", \"floor\"])\nm = box(d + 1, 1, 1)"));
    assert!(t.contains("clearance_sweep(door, 0 to 180 deg, 12 steps) against 2 parts: 0 INTERSECTING, 0 CONTACT, 2 CLEAR"), "{t}");
    assert!((s.get_part("m").expect("m").aabb().size().x - 1.1).abs() < 1e-4 && t.contains("door - floor: 0.1000 at"), "{t}");
    // The door hits the post near 180 degrees and stays in it.
    let (_, t) = ok(&format!("{room}clearance_sweep(door, post, steps=6)"));
    let from: f64 = t.split("INTERSECTING from ").nth(1).and_then(|r| r.split(' ').next()).unwrap_or_else(|| panic!("{t}")).parse().expect("an angle");
    assert!(t.contains(" to 180, deepest") && (170.0..180.0).contains(&from), "{t}");
    // Without others all parts count but its own knob; sliding has the unit of the model.
    let (_, t) = ok(&format!("{room}clearance_sweep(\"door\")"));
    assert!(t.contains("against 3 parts") && !t.contains(" - knob"), "{t}");
    let drawer = "case = box(1, 0.1, 1, at=(0, 2, 0))\ndrawer = box(0.5, 0.5, 0.5) | joint(\"case\", \"prismatic\", axis=\"y\"";
    let (_, t) = ok(&format!("{drawer}, limits=(-0.5, 1))\nclearance_sweep(\"drawer\", \"case\")"));
    assert!(t.contains("clearance_sweep(drawer, -0.5 to 1, 12 steps): drawer - case: 0.7000 at 1"), "{t}");
    // A drum may turn a hundred times: one turn says it all.
    let (_, t) = ok("frame = box(1, 1, 0.1)\ndrum = cyl(0.3, 0.5, 24, at=(0, 0, 0.5)) | joint(\"frame\", \"revolute\", axis=\"z\", limits=(-36000, 36000))\nclearance_sweep(\"drum\")");
    assert!(t.contains("clearance_sweep(drum, 0 to 360 deg, 12 steps): drum - frame: 0.2000 at 0"), "{t}");
    for (code, why) in [
        (format!("{drawer})\nclearance_sweep(\"drawer\", \"case\")"), "slides without an end"),
        (format!("{room}clearance_sweep(\"post\")"), "no joint to move on"),
        (format!("{room}clearance_sweep(\"door\", \"knob\")"), "nothing to measure"),
    ] {
        let e = eval(&code).err().unwrap_or_else(|| panic!("{why}"));
        assert!(e.contains(why), "{e}");
    }
}

/// Something thin that the part passes between two steps is found where the gap closes.
#[test]
fn a_sweep_looks_between_its_steps() {
    let (_, t) = ok("pin = cyl(0.01, 1, 12, at=(0.8, 0.8, 0))\nbase = box(0.1, 0.1, 0.1, at=(0, 0, -1))\n\
        arm = box(1.2, 0.02, 0.1, at=(0.6, 0, 0)) | joint(\"base\", \"revolute\", axis=\"z\", limits=(0, 100), pivot=(0, 0, 0))\nclearance_sweep(\"arm\", \"pin\", steps=4)");
    let from: f64 = t.split(" from ").nth(1).and_then(|r| r.split(' ').next()).unwrap_or_else(|| panic!("{t}")).parse().expect("an angle");
    assert!((43.0..45.0).contains(&from) && t.contains("INTERSECTING"), "{t}");
}

#[test]
fn a_finished_asset_is_measured_without_its_copies() {
    let asset = "wall = box(2, 0.1, 1) | move(0, 1, 0)\narm = box(1, 0.1, 0.1, at=(0.5, 0, 0)) | joint(\"wall\", \"revolute\", axis=\"z\", limits=(0, 45), pivot=(0, 0, 0))\ngame_ready(name=\"k\", texture_size=64, ao_rays=1, samples=1)\n";
    let (_, t) = ok(&format!("{asset}clearance_sweep(\"arm\")"));
    assert!(t.contains("k_LOD0") && !["k_LOD1", "k_LOD2", "k_collision", "arm_LOD1"].iter().any(|n| t.contains(&format!("arm - {n}"))), "{t}");
    let (_, t) = ok(&format!("{asset}clearance(\"*\", \"k_LOD0\")"));
    let table = t.split("clearance").nth(1).unwrap_or_default();
    assert!(!table.contains("_LOD1") && !table.contains("_collision"), "{t}");
}

#[test]
fn dense_sheets_that_cross_at_a_shallow_angle_overlap() {
    let said = |s: &str, t: &str| ok(&format!("s = {s}\nt = {t}\nclearance(\"s\", \"t\")")).1;
    let flat = |n: usize| format!("grid(2,2,{n},{n})");
    let turned = |n: usize, z: &str| format!("grid(2,2,{n},{n}) | rotate(0,0,13) | set_position(\"(x, y, {z})\")");
    let soft = "set_position(\"(x, y, z + 0.1*sin(2*x)*cos(2*y))\")";
    let layers = format!("{0} | join({0} | move(0, 0, 0.2))", flat(10));
    let waves = |n: usize, z: &str| format!("grid(1.6,1,{n},4) | set_position(\"(x, y, {z})\")");
    for (s, t) in [
        (flat(40), turned(40, "0.02*(x+0.333)")),
        (flat(100), turned(100, "0.02*(x+0.333)")),
        (flat(100), turned(100, "0.004*(x+0.333)")),
        // Neither side is a matter of who comes first.
        (flat(1), turned(100, "0.02*(x+0.133)")),
        (turned(100, "0.02*(x+0.133)"), flat(1)),
        // One of two layers.
        (layers.clone(), turned(100, "0.02*(x+0.333)")),
        (turned(100, "0.2 + 0.02*(x+0.333)"), layers.clone()),
        (waves(64, "0.21*abs(2*(x*2.5 - floor(x*2.5+0.5)))"), layers.clone()),
    ] {
        let text = said(&s, &t);
        assert!(text.contains("INTERSECTING"), "{s} and {t}: {text}");
    }
    for (s, t) in [
        // Lying on each other, on each other in a line, lifting off, and the same soft form twice.
        (flat(100), turned(100, "0")),
        (flat(100), turned(100, "0.3*x*x")),
        (flat(100), turned(100, "0.3*max(x,0)*max(x,0)")),
        (format!("{} | {soft}", flat(30)), format!("grid(1.3,1.1,111,97) | rotate(0,0,31) | {soft}")),
        // It fits between two layers, and touches both.
        (layers.clone(), waves(24, "0.2*abs(2*(x*2.5 - floor(x*2.5+0.5)))")),
        (waves(24, "0.2*abs(2*(x*2.5 - floor(x*2.5+0.5)))"), layers.clone()),
        (layers, waves(80, "0.2*min((x*2.5 - floor(x*2.5))/0.3, (1 - x*2.5 + floor(x*2.5))/0.7)")),
        // It lies on the other and goes down behind its edge.
        ("grid(1,1,50,50)".into(), "grid(3,1,151,50) | set_position(\"(x, y, 0.1*max(0.2-x,0) - 0.4*max(x-0.51,0))\")".into()),
    ] {
        let text = said(&s, &t);
        assert!(text.contains("CONTACT"), "{s} and {t}: {text}");
    }
}

#[test]
fn the_lint_sees_panels_that_cross_along_their_own_edges() {
    let panel = |n: usize| format!("box(2, 2, 0.002) | subdivide({n})");
    let slotted = "box(2, 2, 0.002) | cut(box(1, 0.002, 1))".to_string();
    for (a, b, cross) in [
        (panel(1), format!("{} | rot(90, 0, 0)", panel(1)), true),
        (panel(5), format!("{} | rot(90, 0, 0)", panel(5)), true),
        (panel(1), format!("{} | rot(60, 0, 0) | move(0.1, 0, 0)", panel(1)), true),
        // One stands on the other, ends just under its skin, or goes through a slot that fits.
        (panel(1), format!("{} | rot(90, 0, 0) | move(0, 0, 1.001)", panel(1)), false),
        (panel(1), format!("{} | rot(90, 0, 0) | move(0, 0, 1.0008)", panel(1)), false),
        (slotted, "box(1, 1, 0.002) | subdivide(1) | rot(90, 0, 0)".to_string(), false),
    ] {
        for (a, b) in [(&a, &b), (&b, &a)] {
            let s = ok(&format!("a = {a}\nb = {b}")).0;
            let found = s.lint(LintOptions::default()).findings.iter().any(|f| f.code == "PART_INTERSECTION");
            assert_eq!(found, cross, "{a} and {b}");
        }
    }
}
