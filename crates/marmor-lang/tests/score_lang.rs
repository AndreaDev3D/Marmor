//! Open cut lines in Marmor-Pipe: imprint(closed=false), connect, groove.

use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, spec_topic, Dialect};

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
    assert!(inv.is_valid_solid() && inv.boundary_edges == 0, "{name}: {inv:?}");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

fn count_tag(m: &PolyMesh, tag: &str) -> usize {
    m.faces.iter().filter(|f| f.has_tag(tag)).count()
}

#[test]
fn scored_lines_connect_and_grooves_in_scripts() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
a = box(2, 2, 2) | imprint([(-2, 0), (2, 0)], closed=false)
b = box(2, 2, 2) | imprint([(-0.5, 0.3), (0.5, 0.3)], closed=false, tag="slit", dir="top")
c = box(2, 2, 2) | connect([(-0.5, 0, 1), (0.5, 0, 1), (1, 0, 0.5)], tag="path")
d = box(2, 2, 2) | connect(verts="nearest((1, 1, 1)) or nearest((-1, -1, 1))")
e = box(2, 2, 2) | groove([(-1.5, 0), (1.5, 0)], 0.2, 0.1, closed=false)
f = box(2, 2, 2) | groove([(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)], 0.1, 0.05, profile="square", tag="channel")
g = cyl(1, 2, segs=32) | loop_cut((1, 0, 0)) | groove("loop((1, 0.05, 0))", 0.1, 0.05, profile="u")
h = a | bevel("tag:score_l and tag:score_r", 0.05)
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    for name in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        assert_solid(name, part(&s, name));
    }
    assert!(obs.text.contains("imprint: faces 6->7 (+2 verts), 1 scored edge(s)"), "{}", obs.text);
    assert!(obs.text.contains("2 end link(s)"), "{}", obs.text);
    assert!(obs.text.contains("connect: 1 new edge(s) between selected vertices"), "{}", obs.text);
    let a = part(&s, "a");
    assert_eq!((count_tag(a, "score_l"), count_tag(a, "score_r")), (1, 1));
    assert!((a.signed_volume() - 8.0).abs() < 1e-9);
    assert_eq!(count_tag(part(&s, "b"), "slit_l"), 1);
    assert_eq!(part(&s, "d").faces.len(), 7);
    assert!((part(&s, "e").signed_volume() - (8.0 - 0.02)).abs() < 1e-9);
    assert!((part(&s, "f").signed_volume() - (8.0 - 0.02)).abs() < 1e-9);
    assert!(count_tag(part(&s, "f"), "channel") > 0);
    assert!(count_tag(part(&s, "g"), "groove") > 0);
    // The bevel ran along the scored edge.
    assert!(count_tag(part(&s, "h"), "bevel") > 0);
}

#[test]
fn open_line_errors() {
    for (src, want) in [
        ("box(2,2,2) | imprint([(3, 3), (4, 3)], closed=false)", "misses the part"),
        ("box(2,2,2) | imprint([(0, 0)], closed=false)", "at least 2 distinct points"),
        ("box(2,2,2) | imprint(sphere(0.5), closed=false)", "not to a part"),
        ("box(2,2,2) | connect([(0, 0, 3), (0, 1, 1)])", "away from the surface"),
        ("box(2,2,2) | connect(verts=\"nearest((1,1,1))\")", "at least two"),
        ("box(2,2,2) | connect()", "missing path"),
        ("box(2,2,2) | groove([(-1.5, 0), (1.5, 0)], 0.2)", "missing argument 'depth'"),
        ("box(2,2,2) | groove([(-1.5, 0), (1.5, 0)], 0.2, 0.1, profile=\"w\")", "unknown groove profile"),
        ("box(2,2,2) | groove(\"top\", 0.2, 0.1, dir=\"top\")", "dir= and closed= apply to outlines"),
        ("box(2,2,2) | groove([(-1.5, 0), (1.5, 0)], 0.2, 0.1, bogus=1)", "bogus"),
    ] {
        let mut s = strict();
        let r = eval_script(&mut s, Dialect::Pipe, &format!("x = {src}"));
        let text = match r {
            Ok(o) => {
                assert!(!o.ok, "{src} should fail");
                o.text
            }
            Err(e) => e,
        };
        assert!(text.contains(want), "{src}: expected '{want}' in {text}");
    }
}

#[test]
fn topo_topic_lists_open_cuts() {
    let t = spec_topic("topo").unwrap();
    for w in ["closed=false", "connect(", "groove(", "score_l"] {
        assert!(t.contains(w), "topic lacks {w}");
    }
}
