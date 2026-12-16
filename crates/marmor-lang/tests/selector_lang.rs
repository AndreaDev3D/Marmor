//! Combined selectors and bare `convex` / `concave` in Marmor-Pipe.

use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_core::selector::EdgeSelector;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.components == 1, "{inv:?}");
}

#[test]
fn bare_convex_and_concave_match_the_quoted_forms() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
l = extrude2d([(0,0),(2,0),(2,0.5),(0.5,0.5),(0.5,2),(0,2)], 0, 1)
a = l | fillet(0.1, edges=concave)
b = l | fillet(0.1, edges="concave")
c = l | fillet(0.1, concave)
d = l | fillet(0.05, edges=convex, segs=2)
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    assert_eq!(part(&s, "a").verts, part(&s, "b").verts);
    assert_eq!(part(&s, "a").verts, part(&s, "c").verts);
    for n in ["a", "d"] {
        assert_solid(part(&s, n));
    }
    // A concave round adds material, a convex one removes it.
    let v0 = part(&s, "l").signed_volume();
    assert!(part(&s, "a").signed_volume() > v0);
    assert!(part(&s, "d").signed_volume() < v0);
}

#[test]
fn combined_selectors_drive_extrude_and_fillet() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
p = box(1, 1, 1) | cut(box(1.2, 0.2, 0.4, at=(0, 0, 0.5)))
one = p | extrude("top and y>0.2", 0.2)
both = p | extrude("top and z > 0.4", 0.2)
r = box(1, 1, 1) | fillet(0.1, edges="sharp and not vertical", segs=16)
cube = box(1, 1, 1)
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    // The slot splits the top into two 1 x 0.4 strips; the slot floor (z = 0.3) is excluded by z>0.4.
    let base = part(&s, "p").signed_volume();
    assert!((base - 0.96).abs() < 1e-9, "{base}");
    let one = part(&s, "one").signed_volume();
    let both = part(&s, "both").signed_volume();
    assert!((one - (base + 0.4 * 0.2)).abs() < 1e-9, "one strip: {one}");
    assert!((both - (base + 0.8 * 0.2)).abs() < 1e-9, "two strips: {both}");
    assert_solid(part(&s, "one"));
    assert_solid(part(&s, "both"));
    // The core fillet runs on the pipe's own box (Blender's vertex and face order since 2026-12-12),
    // through the pipe's entry point: on that vertex order the rolling ball leaves slivers and the
    // fillet takes the bevel core.
    let core = marmor_core::bevel::fillet_any(
        part(&s, "cube"),
        &EdgeSelector::parse_simple("sharp and not vertical").unwrap(),
        0.1,
        16,
        2,
    )
    .expect("core fillet");
    let r = part(&s, "r");
    assert_solid(r);
    assert!((r.signed_volume() - core.mesh.signed_volume()).abs() < 1e-9, "{} vs {}", r.signed_volume(), core.mesh.signed_volume());
}

#[test]
fn unquoted_combinators_and_bad_selectors_are_explained() {
    for (src, needle) in [
        ("a = box(1,1,1) | fillet(0.1, edges=sharp and not vertical)", "inside one quoted string"),
        ("a = box(1,1,1) | extrude(top or bottom, 0.1)", "inside one quoted string"),
        ("a = box(1,1,1) | fillet(0.1, edges=\"sharp and\")", "expected a selector after the last operator"),
        ("a = box(1,1,1) | extrude(\"top and normal:(0,0)\", 0.1)", "expected 3 components"),
    ] {
        let err = eval_script(&mut strict(), Dialect::Pipe, src).expect_err(src);
        assert!(err.contains(needle), "{src}\n{err}");
    }
}
