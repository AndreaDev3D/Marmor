//! `fillet` on the seam of pipe tees over a range of radii and widths. Every result is a valid
//! solid; the round keeps its width unless that width comes up to the smaller pipe's radius, and
//! a clamp never collapses to a near no-op: a width that fails for a reason a narrower one does
//! not share (an exact cut the boolean could not make) must not send the clamp search down to
//! nothing while wider and narrower widths both fit.

use marmor_core::mesh::PolyMesh;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (PolyMesh, Vec<String>) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    (PolyMesh::clone(s.get_part("t").expect("part t")), obs.warnings)
}

/// The width a `clamped to X` warning names, if any.
fn clamped_to(warnings: &[String]) -> Option<f64> {
    warnings.iter().find_map(|w| {
        let rest = &w[w.find("clamped to ")? + "clamped to ".len()..];
        rest.split(|c: char| !(c.is_ascii_digit() || c == '.')).next()?.parse().ok()
    })
}

fn sweep(big: f64, small: f64) {
    let mut bad = Vec::new();
    for i in 2..=20 {
        let w = f64::from(i) / 100.0;
        let src = format!("t = cyl({big},3,axis=\"x\") | add(cyl({small},1.5)|move(0,0,0.75)) | fillet({w}, edges=\"concave\")");
        let (m, warnings) = run(&src);
        let inv = marmor_core::invariants::MeshInvariants::compute(&m);
        if !inv.is_valid_solid() {
            bad.push(format!("w={w}: not a valid solid {inv:?}"));
            continue;
        }
        match clamped_to(&warnings) {
            None => {}
            // At the smaller radius the round may have to narrow, but only a little.
            Some(c) if w >= 0.9 * small && c >= 0.85 * w => {}
            Some(c) => bad.push(format!("w={w}: clamped to {c}")),
        }
    }
    assert!(bad.is_empty(), "tee {big}/{small}: {bad:?}");
}

#[test]
fn unequal_tee_half() {
    sweep(0.5, 0.25);
}

#[test]
fn unequal_tee_three_fifths() {
    sweep(0.5, 0.3);
}

#[test]
fn unequal_tee_small() {
    sweep(0.4, 0.2);
}

#[test]
fn unequal_tee_thin_branch() {
    sweep(1.0, 0.3);
}

#[test]
fn equal_tee() {
    sweep(0.3, 0.3);
}
