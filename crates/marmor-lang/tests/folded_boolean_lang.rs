//! A boolean whose fast result is folded and whose exact rebuild fails hands the fast result back
//! (every edge is closed, so the invariants alone may not show the fold): the op that asked for it
//! says so and names the place, and strict refuses it. The record is the op's own: it is not
//! pinned on a later op or part, and it does not leak into the next script.

use marmor_core::boolean::{boolean_op, force_kernel_failure_for_tests, BoolOp};
use marmor_core::primitives::{make_box, make_cylinder};
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

/// The next `n` booleans on this thread fail in both kernels; off again when dropped.
struct BothKernelsFail;
impl BothKernelsFail {
    fn next(n: u32) -> Self {
        force_kernel_failure_for_tests(n);
        Self
    }
}
impl Drop for BothKernelsFail {
    fn drop(&mut self) {
        force_kernel_failure_for_tests(0);
    }
}

const CODE: &str = "p = box(2, 2, 2) | cut(cyl(0.5, 4))";
const TWO_PARTS: &str = "a = box(2, 2, 2) | cut(cyl(0.5, 4))\nb = box(2, 2, 2) | move(5, 0, 0) | cut(cyl(0.5, 4, at=(5, 0, 0)))";
const SAYS: &str = "boolean result has faces that pass through each other near (";

fn run(dialect: Dialect, code: &str, strict: bool) -> Result<String, String> {
    let mut scene = Scene::new();
    scene.strict_manifold = strict;
    match eval_script(&mut scene, dialect, code) {
        Ok(obs) if obs.ok => Ok(obs.text),
        Ok(obs) => Err(obs.text),
        Err(e) => Err(e),
    }
}

#[test]
fn a_folded_boolean_result_warns_naming_the_op() {
    let text = {
        let _fail = BothKernelsFail::next(u32::MAX);
        run(Dialect::Pipe, CODE, false).expect("without strict the result is kept")
    };
    assert!(text.contains(SAYS) && text.contains("line 1: | cut()"), "no warning naming the cut:\n{text}");
}

#[test]
fn strict_refuses_a_folded_boolean_result() {
    let err = {
        let _fail = BothKernelsFail::next(u32::MAX);
        run(Dialect::Pipe, CODE, true).expect_err("strict must refuse a result it knows is folded")
    };
    assert!(err.contains(SAYS) && err.contains("refused under strict"), "{err}");
}

#[test]
fn a_clean_boolean_says_nothing() {
    let text = run(Dialect::Pipe, CODE, true).expect("clean cut");
    assert!(!text.contains(SAYS), "{text}");
}

#[test]
fn only_the_part_whose_cut_folded_is_named() {
    // Only the first boolean of the script (part a's cut, line 1) fails.
    let text = {
        let _fail = BothKernelsFail::next(1);
        run(Dialect::Pipe, TWO_PARTS, false).expect("without strict the result is kept")
    };
    assert_eq!(text.matches(SAYS).count(), 1, "one warning expected:\n{text}");
    assert!(text.contains("line 1: | cut()") && !text.contains("line 2: | cut()"), "{text}");
    // Under strict the script stops at line 1.
    let err = {
        let _fail = BothKernelsFail::next(1);
        run(Dialect::Pipe, TWO_PARTS, true).expect_err("strict refuses part a's cut")
    };
    assert!(err.contains("line 1: | cut()") && err.contains("refused under strict"), "{err}");
}

#[test]
fn a_record_made_outside_a_script_does_not_leak_into_it() {
    {
        let _fail = BothKernelsFail::next(1);
        boolean_op(&make_box(2.0, 2.0, 2.0, 1), &make_cylinder(0.5, 4.0, 32, 2), BoolOp::Difference, None, 3)
            .expect("the folded result is still returned");
    }
    let text = run(Dialect::Pipe, CODE, true).expect("a clean script is not blamed for an earlier fold");
    assert!(!text.contains(SAYS), "{text}");
}

#[test]
fn a_folded_boolean_outside_a_pipe_op_is_reported_too() {
    // The compact dialect runs its booleans directly, not through a pipe op.
    let code = "new p box 2 2 2\nsub p cyl 0.5 4";
    let text = {
        let _fail = BothKernelsFail::next(u32::MAX);
        run(Dialect::Compact, code, false).expect("without strict the result is kept")
    };
    assert!(text.contains(SAYS), "no warning:\n{text}");
    let err = {
        let _fail = BothKernelsFail::next(u32::MAX);
        run(Dialect::Compact, code, true).expect_err("strict refuses")
    };
    assert!(err.contains(SAYS) && err.contains("refused under strict"), "{err}");
}

#[test]
fn a_real_cut_along_an_exact_contact_is_cut_exactly() {
    // No forcing: the tool's section rings lie exactly in both flat end caps of the skirt and run
    // along the caps' outlines. The exact kernel used to build it on a shifted tool, whose shared
    // collinear edges left slivers that folded (refused under strict, naming the contact). It now
    // cuts the contact exactly (one point per geometric point, nothing moved): the cut is clean
    // under strict, and the cut and the intersection add up to the whole skirt.
    let code = include_str!("fixtures/folded_contact_cut.marmor");
    let text = run(Dialect::Pipe, code, true).expect("the cut builds cleanly under strict");
    assert!(!text.contains(SAYS), "{text}");
    let mut scene = Scene::new();
    let check = format!("{code}\nwhole = _skirt\ninside = _skirt | intersect(_near22)\n");
    eval_script(&mut scene, Dialect::Pipe, &check).expect("cut");
    let inv = |name: &str| marmor_core::invariants::MeshInvariants::compute(scene.get_part(name).expect("part"));
    let (cut, inside, whole) = (inv("skirt"), inv("inside"), inv("whole"));
    assert!(cut.watertight && cut.consistent_winding && cut.non_manifold_edges == 0, "the cut must be a closed manifold");
    assert!((cut.volume + inside.volume - whole.volume).abs() < 1e-6 * whole.volume, "cut {} + intersection {} != whole {}", cut.volume, inside.volume, whole.volume);
    // 20.561 of 38.497 is left (measured 2026-12-16): the tool takes the middle of the strip.
    assert!((cut.volume - 20.561).abs() < 1e-3, "volume {}", cut.volume);
}

#[test]
fn a_tool_ring_lying_in_a_flat_face_of_the_part_cuts_cleanly() {
    // No forcing: on this pair the fast kernel leaves open edges, and a section ring of the tool
    // lies exactly in a flat face of the skirt. The exact kernel's plain snap meets that tie; it
    // used to retry with each tool vertex moved on its own, which zig-zagged the ring across the
    // face and folded the result. It now cuts the contact exactly (the ring's points on the face,
    // nothing moved): the cut is clean under strict.
    let code = include_str!("fixtures/folded_exact_cut.marmor");
    let text = run(Dialect::Pipe, code, true).expect("the cut builds cleanly under strict");
    assert!(!text.contains(SAYS), "{text}");
    let mut scene = Scene::new();
    eval_script(&mut scene, Dialect::Pipe, code).expect("cut");
    let inv = marmor_core::invariants::MeshInvariants::compute(scene.get_part("skirt").expect("skirt"));
    assert!(inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0, "the cut must be a closed manifold");
    // The skirt keeps 592.399 of volume (measured 2026-12-14; the fast kernel's open result and
    // the folded rebuild had the same volume, the fold was in the faces, not the amount).
    assert!((inv.volume - 592.399).abs() < 1e-3, "volume {}", inv.volume);
}
