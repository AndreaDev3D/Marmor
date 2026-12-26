//! Check the script in the guide, including clearance between the projected vertices.
use marmor_core::scene::Scene;
use marmor_core::spatial::clearance;
use marmor_lang::{eval_script, Dialect};

#[test]
fn curved_trim_keeps_its_depth_and_uvs() {
    let guide = include_str!("../../../docs/reference/language-and-formats.md");
    let (_, section) = guide
        .split_once("### Fit raised trim")
        .expect("trim recipe");
    let src = section
        .split("```")
        .nth(1)
        .expect("example")
        .trim_start_matches("text");
    let mut scene = Scene::new();
    scene.strict_manifold = true;
    // Keep the input and the guide's axial variant before temporary parts are dropped.
    let axial = section
        .split('`')
        .find(|s| s.starts_with("_strip | shrinkwrap"))
        .expect("drape variant");
    let script = format!("{src}\noriginal = _strip\naxial = {axial}\n");
    let obs = eval_script(&mut scene, Dialect::Pipe, &script).expect("trim recipe");
    assert!(obs.ok, "{}", obs.text);
    for mode in ["project", "drape"] {
        let prefix = format!("shrinkwrap({mode}):");
        let mut notes = scene.query_notes.iter().filter(|n| n.starts_with(&prefix));
        let note = notes.next().expect("shrinkwrap report");
        assert!(
            note.split_whitespace().any(|field| field == "missed=0"),
            "{note}"
        );
        assert!(notes.next().is_none(), "multiple {mode} reports");
    }
    let dome = scene.get_part("dome").expect("dome");
    let strip = scene.get_part("original").expect("flat strip");
    let trim = scene.get_part("trim").expect("trim");
    let draped = scene.get_part("axial").expect("draped strip");
    let inv = scene.get_invariants("trim").expect("trim invariants");
    assert!(inv.watertight && inv.consistent_winding && inv.signed_volume > 0.0);
    let gap = clearance(trim, dome);
    assert!(
        !gap.intersecting && (0.30..0.33).contains(&gap.min_distance),
        "{gap:?}"
    );
    assert!(!clearance(draped, dome).intersecting);
    assert_eq!(strip.faces.len(), trim.faces.len());
    for (a, b) in strip.faces.iter().zip(&trim.faces) {
        assert_eq!(a.verts, b.verts);
        assert_eq!(a.uvs.len(), a.verts.len());
        assert_eq!(a.uvs, b.uvs);
    }

    // Sample matching top and bottom points across the strip, including its ends.
    let mut pairs = 0;
    for (i, p) in strip
        .verts
        .iter()
        .enumerate()
        .filter(|(_, p)| (p.z - 55.0).abs() < 1e-5)
    {
        let j = strip
            .verts
            .iter()
            .position(|q| (q.z - 55.8).abs() < 1e-5 && q.x == p.x && q.y == p.y)
            .expect("matching top");
        let edge = trim.verts[j] - trim.verts[i];
        assert!((edge.len() - 0.8).abs() < 0.002, "depth at {p:?}: {edge:?}");
        if p.x.abs() > 13.0 {
            assert!(edge.x * p.x > 1.0, "end should lean outwards: {edge:?}");
        }
        let vertical = draped.verts[j] - draped.verts[i];
        assert!((vertical.z - 0.8).abs() < 1e-5 && vertical.x == 0.0 && vertical.y == 0.0);
        pairs += 1;
    }
    assert_eq!(pairs, 81);
}
