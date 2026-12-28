//! What agents write when they meet the language for the first time (bench/eval_agent_sessions.py,
//! December 2026): each of these cost them an error and a turn before.

use marmor_core::Scene;
use marmor_lang::{eval_script, spec_topic, Dialect};

fn eval(script: &str) -> Result<(Scene, String), String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, script)?;
    Ok((s, obs.text))
}

fn ok(script: &str) -> (Scene, String) {
    eval(script).unwrap_or_else(|e| panic!("{script}\n{e}"))
}

fn size(s: &Scene, part: &str) -> [f64; 3] {
    let v = s.get_part(part).expect("a part of that name").aabb().size();
    [v.x, v.y, v.z]
}

#[test]
fn two_slashes_start_a_comment_where_no_division_can_stand() {
    let (s, _) = ok("// A box, 2.5 m wide: by hand\nw = 7 // 2\n  // and a pipe over a comment\na = box(w, 1, 1)\n// between\n  | move(0, 0, // up\n 1)\n");
    assert_eq!(size(&s, "a"), [3.0, 1.0, 1.0], "7 // 2 is still 3");
    assert!((s.get_part("a").unwrap().aabb().min.z - 0.5).abs() < 1e-12);
}

#[test]
fn slices_are_those_of_python() {
    // Each list is laid along x as its sum of digit * 10^place, so order and content both count.
    let digits = |slice: &str| {
        let (s, _) = ok(&format!("_l = [1,2,3,4,5]\n_t = _l{slice}\nn = sum([v * 10**i for i, v in enumerate(_t)])\na = box(n, 1, 1)"));
        size(&s, "a")[0]
    };
    for (slice, want) in [
        ("[1:]", 5432.0),
        ("[:2]", 21.0),
        ("[1:-1]", 432.0),
        ("[::-1]", 12345.0),
        ("[1:-1][::-1]", 234.0),
        ("[::2]", 531.0),
        ("[-2:]", 54.0),
        ("[3:0:-1]", 234.0),
        ("[-99:99]", 54321.0),
        ("[:]", 54321.0),
    ] {
        assert!((digits(slice) - want).abs() < 1e-6, "{slice}: {} instead of {want}", digits(slice));
    }
    assert!(eval("a = box(1,1,1)\nl = [1,2]\nb = l[::0]").unwrap_err().contains("step of 0"));
    assert!(eval("l = [1,2]\nb = l[]").unwrap_err().contains("which entry"));
}

#[test]
fn a_look_piped_into_inst_goes_onto_the_copies() {
    let (s, _) = ok("def iron(p) = p | mat(\"iron\", color=(0.1,0.1,0.1), metallic=0.8)\n_l = sphere(r=0.2)\ninst(_l, at=[(0,0,0),(1,0,0)], name=\"a\") | smooth() | mat(\"gold\", metallic=1)\ninst(_l, at=[(0,1,0),(1,1,0),(2,1,0)], name=\"b\") | iron()");
    let (gold, places, _) = s.instance_set("a").unwrap();
    assert_eq!((gold.materials[0].name.as_str(), places.len()), ("gold", 2));
    let (iron, places, _) = s.instance_set("b").unwrap();
    assert_eq!((iron.materials[0].name.as_str(), places.len()), ("iron", 3));

    let e = eval("_l = sphere(r=0.2)\ninst(_l, at=[(0,0,0),(1,0,0)]) | move(0,0,1)").unwrap_err();
    assert!(e.contains("before inst()"), "{e}");
    // A number that is not the result of inst() right there is still no part.
    let e = eval("_l = sphere(r=0.2)\nn = inst(_l, at=[(0,0,0),(1,0,0)])\nb = n | mat(\"gold\")").unwrap_err();
    assert!(e.contains("expected mesh"), "{e}");
}

#[test]
fn a_chain_link_with_all_but_round_ends_is_a_chain_link() {
    let (s, text) = ok("a = tube(rect_path(0.03, 0.06, r=0.0149, segs=8), r=0.004)");
    assert!(text.contains("now one point"), "{text}");
    let [x, y, z] = size(&s, "a");
    assert!((x - 0.038).abs() < 2e-4 && (y - 0.068).abs() < 2e-4 && (z - 0.008).abs() < 2e-4, "{x} {y} {z}");
    // A bend that is really too tight is still refused.
    assert!(eval("a = tube([(0,0,0),(1,0,0),(1,0.1,0),(0,0.1,0)], r=0.2)").unwrap_err().contains("too short for the miter"));
}

#[test]
fn the_report_counts_every_triangle_an_engine_draws() {
    // A box has 12 triangles; an agent had to guess the sum and went a third over its budget.
    let (_, text) = ok("a = box(1,1,1)\n_b = box(1,1,1)\ninst(_b, at=[(2*i,0,0) for i in range(1,11)], name=\"row\")");
    assert!(text.lines().next().unwrap().contains("parts=1 insts=10 tris=132"), "{text}");
}

#[test]
fn the_name_of_an_op_is_a_topic() {
    for (op, part) in [("revolve", "revolve([(r,z)"), ("rect_path", "r=0"), ("inst", "inst("), ("tube", "cap=")] {
        let text = spec_topic(op).unwrap();
        assert!(text.contains(part) && text.lines().count() == 1, "{op}: {text}");
    }
    assert!(spec_topic("no_such_op").unwrap_err().contains("or the name of an op"));
}
