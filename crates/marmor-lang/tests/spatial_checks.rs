use marmor_core::Scene;
use marmor_lang::{eval_script, is_invariant_violation_err, Dialect, SPEC_PIPE_GBNF};

fn run(scene: &mut Scene, source: &str) -> Result<String, String> {
    eval_script(scene, Dialect::Pipe, source).map(|obs| obs.text)
}

#[test]
fn assert_compares_expressions_and_leaves_existing_names_alone() {
    let mut scene = Scene::new();
    run(
        &mut scene,
        r#"
        assert = 3
        part = box(2, 1, 1)
        assert true
        assert volume(part) + 1 == assert
        assert (1 + 2) * 2 != 7
        assert 1<2
        assert 1 <= 1
        assert 2>=1
        assert 4 > 3, "positive gap"
    "#,
    )
    .expect("all conditions hold");
    run(&mut scene, "def assert(x) = x + 1\nassert(4)").expect("existing macro call");
    assert!(SPEC_PIPE_GBNF.contains("assert-stmt"));
    let err = run(&mut scene, "a = box() | delete(z > 0)").expect_err("quote selectors");
    assert!(err.contains("coordinate selectors"), "{err}");
}

#[test]
fn failure_reverts_the_entire_eval_in_both_modes() {
    for strict in [false, true] {
        let mut scene = Scene::new();
        scene.strict_manifold = strict;
        run(&mut scene, "a = box(1)\nn = 5").expect("initial state");
        let revision = scene.revision();
        let units = scene.unit;
        let err = run(
            &mut scene,
            "units('mm'); a = box(4); b = box(1); n = 6\n\
            checkpoint('bad')\nassert n < 4, 'too large'",
        )
        .expect_err("n is 6");
        assert!(is_invariant_violation_err(&err), "{err}");
        for expected in ["line 3", "too large", "6 < 4", "left minus right = 2"] {
            assert!(err.contains(expected), "{err}");
        }
        assert_eq!(scene.revision(), revision);
        assert_eq!(scene.unit, units);
        assert_eq!(scene.scalars().get("n"), Some(&5.0));
        assert!(scene.get_part("b").is_err());
        assert_eq!(scene.get_part("a").expect("restored").aabb().size().x, 1.0);
        assert!(run(&mut scene, "rollback('bad')").is_err());
        run(&mut scene, "undo()").expect("undo initial state");
        assert!(scene.get_part("a").is_err());
    }
}

#[test]
fn assertions_do_not_coerce_non_numbers_or_accept_trailing_tokens() {
    for invalid in [
        "assert",
        "assert true extra",
        "assert 2",
        "assert 1 == 1 < 3",
        "assert 'x' == 'x'",
        "assert true, 1",
        "assert 3 < 1e400",
        "assert 0 == true",
        "assert 1e400 != 2",
        "assert 1 == 1 <",
    ] {
        let err = run(&mut Scene::new(), invalid).expect_err(invalid);
        assert!(!is_invariant_violation_err(&err), "{invalid}: {err}");
    }
    for invalid in [
        "assert false",
        "assert 2 == 3",
        "assert 3 != 3",
        "assert 2 < 2",
        "assert 2 > 2",
        "assert 3 <= 2",
        "assert 2 >= 3",
    ] {
        let err = run(&mut Scene::new(), invalid).expect_err(invalid);
        assert!(is_invariant_violation_err(&err), "{invalid}: {err}");
    }
}

#[test]
fn batch_sections_retain_order_duplicates_and_single_query_semantics() {
    let mut scene = Scene::new();
    let text = run(
        &mut scene,
        r#"
        b = box(2, 3, 4)
        a = section(b, [3,0,3,-1])
        assert len(a) == 4
        assert pick(a, 0) == 0
        assert pick(a, 1) == section(b)
        assert pick(a, 2) == 0
        assert pick(a, 3) == 6
        n = section_loops(part=b, z=[i for i in range(-1,4)])
        assert sum(n) == 4
        assert section_loops(pipe(2,1,3), 0) == 2
    "#,
    )
    .expect("ordered measurements");
    assert!(text.contains("section(b, z=3.000)"), "{text}");
    for query in ["section(plane(), [0])", "section_loops(plane(), 0)"] {
        run(&mut scene, query).expect_err("open chains do not measure a solid");
    }
    for invalid in [
        "[]",
        "[1, 'bad']",
        "[1e400]",
        "1e400",
        &format!("[{}]", "0,".repeat(513)),
    ] {
        assert!(run(&mut scene, &format!("section(b, {invalid})")).is_err());
    }
}

#[test]
fn solid_queries_reject_open_imports_even_in_inline_expressions() {
    // A single face intersects z=0 in an open segment. Import leaves the surface flag unset.
    let triangle = b"v 0 0 -1\nv 1 0 1\nv 0 1 1\nf 1 2 3\n";
    for strict in [false, true] {
        let mut scene = Scene::new();
        scene.strict_manifold = strict;
        scene.insert_asset("open.obj", triangle.to_vec());
        run(&mut scene, "section(load('open.obj'), 0)").expect("legacy scalar section");
        for call in [
            "section(load('open.obj'), [0])",
            "section_loops(load('open.obj'), 0)",
            "slide_clear(load('open.obj'), box(1), dir=(1,0,0), dist=1)",
            "swing_clear(box(1), load('open.obj'), origin=(0,0,0), axis=(0,0,1), deg=90)",
        ] {
            let err = run(&mut scene, call).expect_err(call);
            assert!(err.contains("closed solid"), "{call}: {err}");
        }
    }
}

#[test]
fn slide_reports_interior_contact_and_checks_both_travel_extremes() {
    let mut scene = Scene::new();
    run(&mut scene, "a = box(1); b = box(1, at=(3,0,0))").expect("parts");
    let text = run(
        &mut scene,
        r#"
        assert slide_clear(a,b,dir=(2,0,0),dist=1,steps=1) == 1
        assert slide_clear(a,b,dir=(1,0,0),dist=1,tol=1) == 0
        assert slide_clear(a,b,dir=(1,0,0),dist=-1,tol=2) == 0
        assert slide_clear(b,a,dir=(1,0,0),dist=-6,steps=2) == 0
    "#,
    )
    .expect("travel extremes");
    assert!(text.contains("dist=-3"), "{text}");
    let err = run(
        &mut scene,
        "assert slide_clear(a,b,dir=(1,0,0),dist=6,steps=2) > 0",
    )
    .expect_err("middle pose intersects");
    assert!(err.contains("dist=3") && err.contains("3 samples"), "{err}");
    assert_eq!(
        scene
            .get_part("a")
            .expect("original pose")
            .aabb()
            .center()
            .x,
        0.0
    );
    assert!(scene.query_notes.is_empty());
}

#[test]
fn slide_distinguishes_small_gaps_flush_contact_and_overlap() {
    let mut scene = Scene::new();
    run(&mut scene, "a = box(1); b = box(1, at=(3,0,0))").expect("parts");
    for (dist, class) in [("1", "DISJOINT"), ("1.9999", "NEAR_GAP"), ("2", "CONTACT")] {
        let query = format!("slide_clear(a,b,dir=(1,0,0),dist={dist},steps=1)");
        let text = run(&mut scene, &query).expect("sampled translation");
        assert!(
            text.contains(&format!("dist={dist}, class={class}")),
            "{text}"
        );
    }
    // At 2 the faces touch, at 2.5 and 3 they overlap, at 4 they touch again.
    let text = run(
        &mut scene,
        "assert slide_clear(a,b,dir=(1,0,0),dist=4,steps=8) == 0",
    )
    .expect("overlap takes priority");
    assert!(
        text.contains("minimum gap 0 at dist=2.5, class=INTERSECTING"),
        "{text}"
    );
    let err = run(
        &mut scene,
        "assert slide_clear(a,b,dir=(1,0,0),dist=2,steps=1,tol=0.5) > 0",
    )
    .expect_err("overtravel goes beyond the touching pose");
    assert!(err.contains("dist=2.5, class=INTERSECTING"), "{err}");
}

#[test]
fn swing_prefers_an_intersection_over_initial_contact() {
    let mut scene = Scene::new();
    run(
        &mut scene,
        "a = box(1,at=(1,0,0)); b = box(1,at=(0,0.25,0))",
    )
    .expect("parts");
    let query = "swing_clear(a,b,origin=(0.5,-0.5,0),axis=(0,0,1),steps=1";
    let touch = run(&mut scene, &format!("assert {query},deg=-90) == 0")).expect("initial contact");
    assert!(touch.contains("deg=0, class=CONTACT"), "{touch}");
    let hit = run(&mut scene, &format!("assert {query},deg=90) == 0")).expect("sampled overlap");
    assert!(hit.contains("deg=90, class=INTERSECTING"), "{hit}");
}

#[test]
fn swing_uses_world_origin_degrees_and_signed_arc() {
    let mut scene = Scene::new();
    run(
        &mut scene,
        r#"
        a = box(0.25, at=(3,0,0))
        b = box(0.25, at=(1,2,0))
        assert swing_clear(a,b,origin=(1,0,0),axis=(0,0,2),deg=180,steps=2) == 0
        assert swing_clear(a,b,origin=(1,0,0),axis=(0,0,1),deg=-180,steps=2) > 2
        assert swing_clear(a,b,origin=(1,0,0),axis=(0,0,1),deg=70,steps=2,tol=20) == 0
        assert clearance(a,b) > 2
    "#,
    )
    .expect("poses do not accumulate");
}

#[test]
fn repeated_measurement_arguments_cannot_silently_change_a_check() {
    let mut scene = Scene::new();
    run(&mut scene, "a = box(1); b = box(1, at=(3,0,0))").expect("parts");
    for (call, key) in [
        (
            "slide_clear(a,b,dir=(1,0,0),dist=3,steps=6,steps=1)",
            "steps",
        ),
        (
            "swing_clear(a,b,axis=(0,0,1),origin=(0,0,0),deg=90,tol=3,tol=0)",
            "tol",
        ),
        ("section(a,0,z=2)", "z"),
        ("section(part=a,z=0,z=[2])", "z"),
        ("section_loops(a,part=b,z=0)", "part"),
        ("section(p=a,part=b)", "part"),
        ("section_loops(a,p=b)", "part"),
        ("clearance(a,b,a=b)", "a"),
        ("clearance(a,b,b=a)", "b"),
        ("clearance(a=a,b=b,b=a)", "b"),
    ] {
        let err = run(&mut scene, call).expect_err(call);
        assert!(
            err.contains(&format!("duplicate argument '{key}'")),
            "{call}: {err}"
        );
    }
    run(
        &mut scene,
        "assert section(p=a,z=0) == 1\nassert clearance(a,b=b) == 2",
    )
    .expect("distinct arguments");
}

#[test]
fn invalid_sweeps_cannot_report_success() {
    let mut scene = Scene::new();
    run(&mut scene, "a = box(1); b = box(1, at=(3,0,0))").expect("parts");
    for call in [
        "slide_clear(a,b,dir=(0,0,0),dist=1)",
        "slide_clear(a,b,dir=(1,0,0),dist=1,steps=0)",
        "slide_clear(a,b,dir=(1,0,0),dist=1,steps=1.5)",
        "slide_clear(a,b,dir=(1,0,0),dist=1,steps=257)",
        "slide_clear(a,b,dir=(1,0,0),dist=1,tol=-1)",
        "slide_clear(a,b,dir=(1,0,0),dist=1e400)",
        "swing_clear(a,b,axis=(0,0,1),deg=90)",
        "swing_clear(a,b,axis=(0,0,0),deg=90,origin=(0,0,0))",
        "slide_clear(plane(),b,dir=(1,0,0),dist=1)",
        "slide_clear(a,b,dir=(1,0,0),dist=1,step=5)",
    ] {
        run(&mut scene, call).expect_err(call);
    }
    let err = run(
        &mut scene,
        "m = [slide_clear(a,b,dir=(1,0,0),dist=1,steps=16) for i in range(512)]",
    )
    .expect_err("total query budget");
    assert!(err.contains("8192"), "{err}");
}
