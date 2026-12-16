//! Primitives whose parameters can make the surface pass through itself must not reach a strict
//! scene as valid solids. A torus whose minor radius reaches the major radius encloses the space
//! near the axis twice while its sheets only touch on the axis, so the face-crossing check has no
//! crossing to find: the torus itself refuses it under strict (an invariant violation, CLI exit 3)
//! and builds it with a warning otherwise, as Blender builds it. Screw, tube, sweep and revolve
//! refuse their self-crossing cases themselves; a shell that really crosses itself off any axis
//! is caught by the strict self-intersection check.

use marmor_core::scene::Scene;
use marmor_lang::{eval_script, is_invariant_violation_err, Dialect};

fn eval(src: &str, strict: bool, dialect: Dialect) -> Result<(bool, String, Vec<String>), String> {
    let mut s = Scene::new();
    s.strict_manifold = strict;
    let obs = eval_script(&mut s, dialect, src)?;
    Ok((obs.ok, obs.text, obs.warnings))
}

fn strict_err(src: &str) -> String {
    match eval(src, true, Dialect::Pipe) {
        Ok((true, text, _)) => panic!("expected a strict refusal for {src}, got {text}"),
        Ok((false, text, _)) => text,
        Err(e) => e,
    }
}

#[test]
fn torus_with_minor_radius_reaching_the_major_radius_is_refused_under_strict() {
    for src in ["a = torus(0.5, 1)", "a = torus(1, 1)", "a = torus(0.9, 1)", "a = torus(0.5, 1, 32, rings=16)", "a = torus(exterior=1, interior=0)"] {
        let e = strict_err(src);
        assert!(is_invariant_violation_err(&e), "{src}: not an invariant violation: {e}");
        assert!(e.contains("minor radius") && e.contains("through the axis"), "{src}: {e}");
    }
    // Compact dialect, same rule.
    let e = match eval("new a tor 0.5 1", true, Dialect::Compact) {
        Ok((ok, text, _)) => {
            assert!(!ok, "{text}");
            text
        }
        Err(e) => e,
    };
    assert!(is_invariant_violation_err(&e), "{e}");
}

#[test]
fn ring_tori_still_build_and_the_self_crossing_one_warns_without_strict() {
    for src in ["a = torus()", "a = torus(1, 0.99)", "a = torus(2, 0.5, 24, rings=8)"] {
        let (ok, text, _) = eval(src, true, Dialect::Pipe).unwrap_or_else(|e| panic!("{src}: {e}"));
        assert!(ok, "{src}: {text}");
    }
    let (_, _, warnings) = eval("a = torus(0.5, 1)", false, Dialect::Pipe).expect("builds without strict");
    assert!(warnings.iter().any(|w| w.contains("self-intersecting torus")), "{warnings:?}");
}

#[test]
fn other_primitives_refuse_their_self_crossing_parameters() {
    for src in [
        // Profile crossing the axis, odd and even step counts.
        "a = screw([(-0.5,-0.3),(1,-0.3),(1,0.3),(-0.5,0.3),(-0.5,-0.3)], steps=15)",
        "a = screw([(-0.5,-0.3),(1,-0.3),(1,0.3),(-0.5,0.3),(-0.5,-0.3)], steps=16)",
        // Turns stacked closer than the profile is tall.
        "a = screw([(0.5,-0.2),(1.5,-0.2),(1.5,0.2),(0.5,0.2),(0.5,-0.2)], screw=0.2, iterations=2)",
        // Tube radius above the bend radius, and paths that come back through the tube.
        "a = tube(spline([(1,0),(0,1),(-1,0),(0,-1)], cyclic=true), r=1.2)",
        "a = tube([(0,0,0),(2,0,0),(2,1,0),(1,1,0),(1,-1,0)], r=0.3)",
        "a = tube([(0,0,0),(1,0,0),(1,0.5,0),(0,0.5,0)], r=0.4)",
        "a = sweep([(-0.5,-0.5),(0.5,-0.5),(0.5,0.5),(-0.5,0.5)], [(0,0,0),(3,0,0),(3,0.3,0)])",
        // Negative radii.
        "a = revolve([(-0.5,0),(1,0),(1,1),(-0.5,1)])",
        "a = cone(-1, 0.5, 2)",
        "a = cyl(-1, 2)",
    ] {
        strict_err(src);
    }
}
