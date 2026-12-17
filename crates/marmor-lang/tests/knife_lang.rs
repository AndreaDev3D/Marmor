//! `imprint(...)` (knife project / intersect knife) and `knife(...)` (plane knife) in Marmor-Pipe.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(
        inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0 && inv.boundary_edges == 0 && inv.components == 1,
        "{name}: {inv:?}"
    );
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

fn tag_area(m: &PolyMesh, tag: &str) -> f64 {
    (0..m.faces.len()).filter(|&fi| m.faces[fi].has_tag(tag)).map(|fi| m.face_area(fi)).sum()
}

#[test]
fn imprint_tags_a_panel_that_inset_extrude_and_mat_can_use() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
base = box(2, 2, 1)
p = base | imprint([(-0.5,-0.4),(0.5,-0.4),(0.5,0.4),(-0.5,0.4)])
f = imprint(base, [(-0.5,-0.4),(0.5,-0.4),(0.5,0.4),(-0.5,0.4)], dir="top", tag="hatch")
raised = p | extrude("tag:panel", 0.1)
painted = p | mat("red", color=(1,0,0), tag="panel")
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("imprint: faces"), "note expected: {}", obs.text);
    let base = part(&s, "base").clone();
    for name in ["p", "f", "raised", "painted"] {
        assert_solid(name, part(&s, name));
    }
    let p = part(&s, "p");
    assert!((p.signed_volume() - base.signed_volume()).abs() < 1e-12);
    assert!((tag_area(p, "panel") - 0.8).abs() < 1e-12);
    assert!((tag_area(part(&s, "f"), "hatch") - 0.8).abs() < 1e-12);
    let raised = part(&s, "raised");
    assert!((raised.signed_volume() - (4.0 + 0.08)).abs() < 1e-9, "extruded panel volume {}", raised.signed_volume());
    let painted = part(&s, "painted");
    let red = painted.materials.iter().position(|m| m.name == "red").expect("red material") as u16;
    let red_area: f64 = (0..painted.faces.len()).filter(|&fi| painted.faces[fi].mat_id == red).map(|fi| painted.face_area(fi)).sum();
    assert!((red_area - 0.8).abs() < 1e-12, "only the panel is red: {red_area}");
}

#[test]
fn imprint_on_curved_hulls_views_lists_and_through() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
ball = sphere(1, segs=48)
a = ball | imprint([(0.4*cos(2*pi*i/24), 0.4*sin(2*pi*i/24)) for i in range(24)])
b = ball | imprint([[(-0.5,-0.2),(-0.1,-0.2),(-0.1,0.2),(-0.5,0.2)], [(0.1,-0.2),(0.5,-0.2),(0.5,0.2),(0.1,0.2)]], dir="front", tag="vent")
c = ball | imprint([(-0.3,-0.3),(0.3,-0.3),(0.3,0.3),(-0.3,0.3)], dir=(1,1,0), through=true)
hull = loft([(0, [(0.3*cos(2*pi*i/32), 0.2*sin(2*pi*i/32)) for i in range(32)]), (2, [(0.6*cos(2*pi*i/32), 0.4*sin(2*pi*i/32)) for i in range(32)]), (4, [(0.2*cos(2*pi*i/32), 0.15*sin(2*pi*i/32)) for i in range(32)])], segs=16) | rot(0, 90, 0)
h = hull | imprint([(1.2,-0.15),(2.8,-0.15),(2.8,0.1),(1.2,0.1)], dir="front")
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let ball = part(&s, "ball").clone();
    for name in ["a", "b", "c"] {
        let m = part(&s, name);
        assert_solid(name, m);
        assert!((m.signed_volume() - ball.signed_volume()).abs() < 1e-9 * ball.signed_volume(), "{name} volume");
    }
    let a = part(&s, "a");
    assert!(a.faces.iter().enumerate().filter(|(_, f)| f.has_tag("panel")).all(|(fi, _)| a.face_centroid(fi).z > 0.8));
    let b = part(&s, "b");
    assert!(tag_area(b, "vent") > 0.3, "two vents on the front");
    assert!(b.faces.iter().enumerate().filter(|(_, f)| f.has_tag("vent")).all(|(fi, _)| b.face_centroid(fi).y < -0.5));
    let c = part(&s, "c");
    let (mut fwd, mut back) = (0, 0);
    for (fi, f) in c.faces.iter().enumerate() {
        if f.has_tag("panel") {
            let p = c.face_centroid(fi);
            if p.x + p.y > 0.0 { fwd += 1 } else { back += 1 }
        }
    }
    assert!(fwd > 0 && back > 0, "through=true tags both sides: {fwd} {back}");
    let hull = part(&s, "hull").clone();
    let h = part(&s, "h");
    assert_solid("h", h);
    assert!((h.signed_volume() - hull.signed_volume()).abs() < 1e-9 * hull.signed_volume());
    assert!(tag_area(h, "panel") > 0.4, "hatch area {}", tag_area(h, "panel"));
}

#[test]
fn imprint_of_a_part_and_plane_knife() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
_tool = cyl(0.4, 3, segs=24, at=(0.6, 0.2, 0))
plate = box(2, 2, 0.5)
d = plate | imprint(_tool, tag="bore")
k = sphere(1, segs=32) | knife(normal=(0,0,1), offset=0.25, above="cap", below="body")
k2 = knife(box(1,1,1), (1,1,0), 0.1)
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let d = part(&s, "d");
    assert_solid("d", d);
    assert!((d.signed_volume() - 2.0).abs() < 1e-12);
    // The cylinder crosses the top and bottom faces (two 24-gon discs) and the box side x=1 (a strip).
    let disc = 0.5 * 24.0 * 0.16 * (2.0 * std::f64::consts::PI / 24.0).fsin();
    let a = tag_area(d, "bore");
    assert!(a > 2.0 * disc * 0.6 && a < 2.0 * disc + 0.5, "bore area {a}");
    let k = part(&s, "k");
    assert_solid("k", k);
    assert!(k.faces.iter().all(|f| f.has_tag("cap") ^ f.has_tag("body")));
    assert!(k.faces.iter().enumerate().filter(|(_, f)| f.has_tag("cap")).all(|(fi, _)| k.face_centroid(fi).z > 0.25));
    let k2 = part(&s, "k2");
    assert_solid("k2", k2);
    assert!(k2.faces.len() > 6);
}

#[test]
fn usage_errors() {
    let mut s = strict();
    for (src, needle) in [
        ("a = box(1,1,1) | imprint()", "usage: imprint("),
        ("a = box(1,1,1) | imprint([(0,0),(1,0)])", "at least 3"),
        ("a = box(1,1,1) | imprint([(0,0),(0.3,0.3),(0.3,0),(0,0.3)])", "crosses itself"),
        ("a = box(1,1,1) | imprint([(0,0),(0.3,0),(0.3,0.3)], dir=\"sideways\")", "unknown dir"),
        ("a = box(1,1,1) | imprint([(0,0),(0.3,0),(0.3,0.3)], tag=\"\")", "tag must not be empty"),
        ("a = box(1,1,1) | imprint(box(0.5,0.5,0.5), dir=\"top\")", "apply to outlines"),
        ("a = box(1,1,1) | imprint(3)", "expected an outline"),
        ("a = box(1,1,1) | knife(normal=(0,0,0))", "usage: knife("),
        ("a = box(1,1,1) | knife(normal=(0,0,1), side=2)", "unknown keyword"),
    ] {
        let e = eval_script(&mut s, Dialect::Pipe, src).unwrap_err();
        assert!(e.contains(needle), "{src}: {e}");
    }
    // A miss is not an error, only a warning.
    let obs = eval_script(&mut s, Dialect::Pipe, "a = box(1,1,1) | imprint([(5,5),(6,5),(6,6)])").expect("miss");
    assert!(obs.warnings.iter().any(|w| w.contains("no face was tagged")), "{:?}", obs.warnings);
}
