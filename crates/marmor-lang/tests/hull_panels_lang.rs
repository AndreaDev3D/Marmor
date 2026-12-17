//! Several inset panels on one hull, each bevelled on its own rim. Inputs are auto-smooth shaded
//! (the default). Each `inset` / `extrude` call tags its own faces (`p2_rim`, `inset1_rim`, ...)
//! and the generic `inner` / `rim` mark only the latest call's; a bevel over several chains
//! clamps each chain on its own, and a chain along an earlier band that does not fit stays sharp
//! with a warning instead of slivers.

use marmor_core::fmath::Fmath;
use marmor_core::mesh::PolyMesh;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (PolyMesh, Vec<String>) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    (PolyMesh::clone(s.get_part("h").expect("part h")), obs.warnings)
}

fn tagged(m: &PolyMesh, tag: &str) -> Vec<usize> {
    (0..m.faces.len()).filter(|&f| m.faces[f].has_tag(tag)).collect()
}

/// Smallest corner angle (degrees) over the faces carrying `tag`.
fn min_angle(m: &PolyMesh, tag: &str) -> f64 {
    let mut min_ang = 180.0f64;
    for f in m.faces.iter().filter(|f| f.has_tag(tag)) {
        let k = f.verts.len();
        for i in 0..k {
            let p = m.verts[f.verts[i]];
            let a = m.verts[f.verts[(i + k - 1) % k]] - p;
            let b = m.verts[f.verts[(i + 1) % k]] - p;
            let c = (a.dot(b) / (a.len() * b.len())).clamp(-1.0, 1.0);
            min_ang = min_ang.fmin(c.facos().to_degrees());
        }
    }
    min_ang
}

/// Vertex positions (rounded) of the part's top left quarter, where the first panel sits.
fn first_panel_points(m: &PolyMesh) -> Vec<[i64; 3]> {
    let mut v: Vec<[i64; 3]> = m
        .verts
        .iter()
        .filter(|p| p.x < -0.05 && p.y > 0.0 && p.z > 0.5)
        .map(|p| [(p.x * 1e7).round() as i64, (p.y * 1e7).round() as i64, (p.z * 1e7).round() as i64])
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

const P1: &str = "h = sphere(1, segs=48) | scale(3,1,1) | imprint([(-0.85,0.1),(-0.15,0.1),(-0.15,0.6),(-0.85,0.6)], dir=\"top\", tag=\"p1\") | inset(\"tag:p1\", 0.05, depth=0.03) | bevel(\"boundary(tag:inner)\", 0.01, segs=2)";
const P2: &str = " | imprint([(0.3,-0.7),(1.4,-0.7),(1.4,-0.2),(0.3,-0.2)], dir=\"top\", tag=\"p2\") | inset(\"tag:p2\", 0.04, depth=-0.03)";

#[test]
fn each_inset_tags_its_own_faces() {
    let (m, _) = run(&format!("{P1}{P2}"));
    let (p1, p2, rim) = (tagged(&m, "p1_rim"), tagged(&m, "p2_rim"), tagged(&m, "rim"));
    assert!(!p1.is_empty() && !p2.is_empty());
    assert!(p1.iter().all(|f| !p2.contains(f)), "p1_rim and p2_rim overlap");
    assert_eq!(rim, p2, "the generic rim is the latest inset's");
    assert_eq!(tagged(&m, "inner"), tagged(&m, "p2_inner"));
    // Without names: numbered in call order.
    let (m, _) = run("h = box(4,2,1) | inset(\"top\", 0.2) | inset(\"tag:inner\", 0.1)");
    assert!(!tagged(&m, "inset1_rim").is_empty() && !tagged(&m, "inset2_rim").is_empty());
    assert_eq!(tagged(&m, "rim"), tagged(&m, "inset2_rim"));
    // tag= names the call (extrude too).
    let (m, _) = run("h = box(4,2,1) | extrude(\"top\", 0.2, tag=\"boss\") | extrude(\"tag:cap\", 0.1)");
    assert!(!tagged(&m, "boss_wall").is_empty());
    assert_eq!(tagged(&m, "cap"), tagged(&m, "extrude1_cap"), "the generic cap is the latest extrude's");
    assert!(tagged(&m, "boss_wall").iter().all(|f| !m.faces[*f].has_tag("wall")), "the first extrude's walls kept the generic tag");
}

#[test]
fn second_panel_bevels_cleanly_and_leaves_the_first_alone() {
    let (before, _) = run(&format!("{P1}{P2}"));
    for sel in ["boundary(tag:p2_rim)", "boundary(tag:rim)"] {
        let (m, warnings) = run(&format!("{P1}{P2} | bevel(\"{sel}\", 0.008, segs=2)"));
        assert!(warnings.iter().all(|w| !w.contains("clamp")), "{sel}: {warnings:?}");
        assert_eq!(first_panel_points(&m), first_panel_points(&before), "{sel}: the first panel changed");
        let a = min_angle(&m, "bevel");
        assert!(a > 1.0, "{sel}: bevel faces down to {a} degrees");
    }
}

#[test]
fn both_rims_clamp_per_chain_and_skip_the_one_beside_a_band() {
    let src = format!("{P1}{P2} | bevel(\"boundary(tag:p1_rim) or boundary(tag:p2_rim)\", 0.008, segs=2)");
    let (m, warnings) = run(&src);
    let w = warnings.join("\n");
    assert!(w.contains("left sharp") && w.contains("earlier bevel's band"), "{w}");
    assert!(!w.contains("clamped to 0.003"), "one chain narrowed the others: {w}");
    let a = min_angle(&m, "bevel");
    assert!(a > 0.5, "bevel faces down to {a} degrees");
    let (again, _) = run(&src);
    assert_eq!(m.verts.len(), again.verts.len());
    assert!(m.verts.iter().zip(&again.verts).all(|(a, b)| a.x.to_bits() == b.x.to_bits() && a.y.to_bits() == b.y.to_bits() && a.z.to_bits() == b.z.to_bits()));
}

#[test]
fn three_panels_in_turn() {
    let src = format!(
        "{P1}{P2} | bevel(\"boundary(tag:rim)\", 0.008, segs=2) | imprint([(-2.0,-0.5),(-1.3,-0.5),(-1.3,0.3),(-2.0,0.3)], dir=\"top\", tag=\"p3\") | inset(\"tag:p3\", 0.04, depth=0.02) | bevel(\"boundary(tag:rim)\", 0.008, segs=2)"
    );
    let (m, _) = run(&src);
    for t in ["p1_rim", "p2_rim", "p3_rim", "p3_inner"] {
        assert!(!tagged(&m, t).is_empty(), "{t}");
    }
    assert_eq!(tagged(&m, "rim"), tagged(&m, "p3_rim"));
    let a = min_angle(&m, "bevel");
    assert!(a > 0.5, "bevel faces down to {a} degrees");
}
