//! Extended selectors in Marmor-Pipe: selector functions with script values, `+` on selector
//! strings, `tag(sel, "name")`, boolean cut tags, and macros that shadow selector names.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_core::selector::FaceSelector;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn part(s: &Scene, name: &str) -> PolyMesh {
    s.get_part(name).expect("part").as_ref().clone()
}

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0, "{inv:?}");
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn selector_functions_take_script_values() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
h = 0.3
r = 0.15
a = box(2, 2, 1) | extrude(in_sphere((0, 0, 0.5), r), h)
b = box(2, 2, 1) | transform(verts=in_box((0.9, 0.9, 0.4), (1.1, 1.1, 0.6)), move=(0, 0, h))
c = cyl(1, 2, segs=16) | inset(ring(nearest((1, 0, 0))), 0.05)
d = box(2, 2, 1) | extrude("sides and " + "x>" + 0.5, h)
e = cyl(1, 2, segs=16) | transform(edges=loop((1, 0.05, 1)), scale=1.2)
f = box(2, 2, 1) | extrude(grow(nearest((0, 0, 0.5)), 0) + " and z>0", 0.1)
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    for n in ["a", "b", "c", "d", "e", "f"] {
        assert_solid(&part(&s, n));
    }
    assert!(close(part(&s, "a").aabb().max.z, 0.8));
    assert!(close(part(&s, "b").aabb().max.z, 0.8));
    assert_eq!(part(&s, "c").faces.iter().filter(|f| f.has_tag("inner")).count(), 16);
    assert!(close(part(&s, "d").aabb().max.x, 1.3));
    assert!(close(part(&s, "e").aabb().max.x, 1.2), "the top rim loop scaled out");
    assert!(close(part(&s, "f").aabb().min.z, -0.5) && close(part(&s, "f").aabb().max.z, 0.6));
}

#[test]
fn tag_names_a_selection_for_later() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
p = box(2, 2, 1) | tag("top and x>-2", "lid") | transform("tag:lid", move=(0, 0, 0.5)) | extrude("tag:lid", 0.25)
q = box(4, 2, 0.4) | cut(cyl(0.5, 1)) | tag("tag:bool:cut", "bore") | color(0.9, 0.2, 0.2, faces="bore")
w = box(2, 2, 2) | intersect(sphere(1.3))
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let p = part(&s, "p");
    assert_solid(&p);
    assert!(close(p.aabb().max.z, 1.25), "{:?}", p.aabb());
    assert!(obs.text.contains("tag: 1 faces tagged 'lid'"), "{}", obs.text);
    let q = part(&s, "q");
    let bore = FaceSelector::parse_simple("tag:bore").expect("parse").select(&q);
    assert!(!bore.is_empty());
    // Every bore face lies on the cylinder r = 0.5.
    for &fi in &bore {
        let c = q.face_centroid(fi);
        assert!(c.x.fhypot(c.y) < 0.5 + 1e-6 && c.x.fhypot(c.y) > 0.45, "{c:?}");
    }
    assert!(obs.text.contains("bool:cut("), "{}", obs.text);
    assert!(obs.text.contains("bool:intersect("), "{}", obs.text);
}

#[test]
fn macros_may_still_use_selector_names_and_errors_are_clear() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        "def ring(r) = torus(r, 0.1)\nt = ring(1)\nu = box(1,1,1) | transform(ring(1) | bisect(), move=(0,0,0))",
    );
    // The macro wins over the selector function; using a part as a selector is an error.
    let err = obs.expect_err("part as selector");
    assert!(err.contains("selection must be a selector string") || err.contains("expected string"), "{err}");
    let mut s = strict();
    let obs = eval_script(&mut s, Dialect::Pipe, "def ring(r) = torus(r, 0.1)\nt = ring(1)").expect("macro");
    assert!(obs.ok);
    for (src, needle) in [
        ("a = box(1,1,1) | extrude(grow(top, step=2), 0.1)", "grow() has no argument 'step' (arguments: sel, steps"),
        ("a = box(1,1,1) | extrude(in_poly((0,0), (1,0), (0,1), z=1), 0.1)", "positional arguments only"),
        ("a = box(1,1,1) | extrude(similar(top, area), 0.1)", "quote the mode: \"area\""),
        ("a = box(1,1,1) | extrude(similar(top, aera), 0.1)", "the mode is a quoted word"),
        ("a = box(1,1,1) | extrude(random(top, ratio=0.5, 1), 0.1)", "given twice"),
        ("a = box(1,1,1) | tag(\"top\")", "missing tag name"),
        ("a = box(1,1,1) | tag(\"top\", \"two words\")", "no spaces"),
        ("a = box(1,1,1) | tag(\"z>5\", \"x\")", "matched nothing"),
        ("a = box(1,1,1) | tag(edges=\"top_rim\", name=\"x\")", "unknown keyword argument 'edges'"),
        ("a = box(1,1,1) | extrude(\"in_sphere((0,0,0))\", 0.1)", "usage: in_sphere"),
    ] {
        let mut s = strict();
        let err = eval_script(&mut s, Dialect::Pipe, src).expect_err(src);
        assert!(err.contains(needle), "{src}: {err}");
    }
}

#[test]
fn selector_keyword_arguments_and_blender_select_traits() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
a = box(2, 2, 1) | vgroup("g", 1, sel="top") | transform(verts="ungrouped", move=(0, 0, -0.2))
b = box(2, 2, 1) | tag(random(all, ratio=0.5, seed=1), "half")
c = box(2, 2, 1) | tag(similar("top", "area", compare="greater"), "big")
d = box(2, 2, 1) | tag(side_of((0, 0, 0), "z", "pos"), "up")
e = box(2, 2, 1) | tag("random(all, 0.5, seed=1)", "same")
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let a = part(&s, "a");
    assert_solid(&a);
    assert!(close(a.aabb().min.z, -0.7) && close(a.aabb().max.z, 0.5), "{:?}", a.aabb());
    assert!(obs.text.contains("tag: 3 faces tagged 'half'"), "{}", obs.text);
    assert!(obs.text.contains("tag: 2 faces tagged 'big'"), "{}", obs.text);
    // Side of Active tests vertices (Blender): only the top has all of them above z=0.
    assert!(obs.text.contains("tag: 1 faces tagged 'up'"), "{}", obs.text);
    let half = FaceSelector::parse_simple("tag:half").unwrap().select(&part(&s, "b"));
    let same = FaceSelector::parse_simple("tag:same").unwrap().select(&part(&s, "e"));
    assert_eq!(half, same, "script keywords and selector-string keywords agree");
}
