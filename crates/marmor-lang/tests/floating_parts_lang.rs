//! FLOATING_PART: loose pieces that touch nothing though they belong to a larger object, with the way
//! back to it. In the agent sessions of December 2026 three gold balls hung a hand's width above a
//! throne, and nothing said so (bench/results/agent_sessions/throne_marmor_2.marmor).

use marmor_core::{LintFinding, Scene};
use marmor_lang::{eval_script, Dialect};

fn floating(code: &str) -> Vec<LintFinding> {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, code).expect("script failed");
    assert!(obs.ok, "script not ok:\n{}", obs.text);
    let rep = s.lint_floating();
    assert!(rep.findings.iter().all(|f| f.code == "FLOATING_PART"));
    // The full lint tells the same.
    let all = s.lint(marmor_core::LintOptions::default()).findings;
    assert_eq!(all.iter().filter(|f| f.code == "FLOATING_PART").count(), rep.findings.len());
    rep.findings
}

const POST: &str = "post = box(0.1, 0.1, 2, z0=0)\n";

#[test]
fn a_ball_above_its_post_is_named_with_the_way_back() {
    let f = floating(&format!("{POST}ball = sphere(r=0.04) | move(0, 0, 2.1)"));
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].part, "ball");
    assert!(f[0].message.contains("post is nearest, 0.0600 away: move(0.0000, 0.0000, -0.0600)"), "{}", f[0].message);
    // Moved as told, it touches; and one sunk into the post always did.
    assert!(floating(&format!("{POST}ball = sphere(r=0.04) | move(0, 0, 2.1) | move(0, 0, -0.06)")).is_empty());
    assert!(floating(&format!("{POST}ball = sphere(r=0.04) | move(0, 0, 2.02)")).is_empty());
}

#[test]
fn copies_and_loose_pieces_of_one_part_are_counted() {
    // Six studs beside a drum: four stand off it, whether they are copies or one part.
    let at = "[(0.5 + (0.05 if i < 4 else 0.0), 0, 0.5 + 0.1 * i) for i in range(6)]";
    let drum = "drum = cyl(0.5, 3, z0=0)\n_stud = box(0.04, 0.04, 0.04)\n";
    for (code, name) in [(format!("{drum}inst(_stud, at={at}, name=\"studs\")"), "studs"), (format!("{drum}studs = join([_stud | move(p[0], p[1], p[2]) for p in {at}])"), "studs")] {
        let f = floating(&code);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].part, name);
        assert!(f[0].message.contains("4 pieces touch nothing; drum is nearest"), "{}", f[0].message);
    }
    // A gem in its setting floats as one group.
    let f = floating(&format!("{POST}gem = box(0.05, 0.02, 0.05) | move(0, -0.1, 1)\nrim = box(0.07, 0.02, 0.07) | move(0, -0.08, 1)"));
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].part, "gem+rim");
}

#[test]
fn what_is_held_stands_alone_or_hangs_on_a_joint_is_no_finding() {
    for (what, code) in [
        ("a pin in a bore with clearance", "block = box(3, 3, 1) | cut(cyl(0.55, 2, segs=24))\npin = cyl(0.50, 1.4, segs=24)"),
        ("a chain of links with play", "_link = tube(rect_path(0.03, 0.06, r=0.014, segs=6), r=0.004) | rot(90, 0, 0)\ninst(_link, at=[(0, 0, 0.05*i) for i in range(8)], rot=[(0, 0, 90*(i % 2)) for i in range(8)], name=\"chain\")\nhook = box(0.5, 0.5, 0.1, z0=0.385)"),
        ("a second object on the ground", "table = box(2, 1, 1, z0=0)\nstool = cyl(0.2, 0.4, z0=0) | move(2, 0, 0)"),
        ("a part on a joint", "body = box(2, 1, 1, z0=0)\nrotor = cyl(0.3, 0.02) | move(0, 0, 1.2) | joint(\"body\", \"revolute\", axis=\"z\", pivot=\"center\")"),
        ("objects of the same size", "a = box(1, 1, 1)\nb = box(1, 1, 1) | move(0, 0, 3)"),
        ("a part far away", "a = box(1, 1, 1)\nmoon = sphere(r=0.1) | move(0, 0, 3)"),
        ("one part alone", "a = box(1, 1, 1)"),
    ] {
        let f = floating(code);
        assert!(f.is_empty(), "{what}: {f:?}");
    }
}

#[test]
fn a_build_shows_a_few_findings_of_each_kind_and_counts_the_rest() {
    let mut s = Scene::new();
    let parts: String = (0..9).map(|i| format!("p{i} = box(1, 1, 1) | move({}, 0, 0)\n", 0.5 * f64::from(i))).collect();
    eval_script(&mut s, Dialect::Pipe, &parts).expect("script failed");
    let rep = s.lint(marmor_core::LintOptions::default());
    let n = rep.findings.iter().filter(|f| f.code == "PART_INTERSECTION").count();
    assert!(n >= 8, "{n}");
    let text = rep.critique_text().unwrap();
    assert_eq!(text.matches("|PART_INTERSECTION]").count(), 4, "{text}");
    assert!(text.contains(&format!("+{} PART_INTERSECTION", n - 4)), "{text}");
    assert_eq!(rep.full_text().matches("|PART_INTERSECTION]").count(), n);
}
