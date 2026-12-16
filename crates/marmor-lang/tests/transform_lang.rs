//! `transform(selection, move=, rot=, scale=, pivot=, falloff=, falloff_type=, along=)` in Marmor-Pipe.

use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};
use std::sync::Arc;

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0, "{inv:?}");
    assert!(!has_self_intersections(m));
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn transform_faces_edges_and_vertices() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
h = 0.5
a = box(2, 2, 1) | transform("top", move=(0, 0, h))
b = box(2, 2, 1) | transform(top, scale=0.5)
c = box(2, 2, 1) | transform("top", rot=30)
d = box(1, 1, 1) | transform(edges="top_rim and x>0.4", move=(0.3, 0, 0))
e = box(1, 1, 1) | transform(verts="x>0.4 and y>0.4 and z>0.4", move=(0, 0, 0.5))
f = box(2, 2, 1) | transform("right", move=0.25, along="normal")
g = sphere(1) | transform(verts="z>0.9", move=(0, 0, 0.3), falloff=0.6, falloff_type="linear", connected=true)
k = transform(box(2, 2, 1), "top", scale=(1.5, 1.5, 1), pivot=(1, 1, 0.5))
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let p = |n: &str| Arc::clone(s.get_part(n).expect("part"));
    for n in ["a", "b", "c", "d", "e", "f", "g", "k"] {
        assert_solid(&p(n));
    }
    assert!(close(p("a").aabb().max.z, 1.0));
    assert!(close(p("b").signed_volume(), 7.0 / 3.0));
    assert_eq!(p("c").faces.len(), 6, "twisted sides stay quads (they used to be split into triangles)");
    assert!(close(p("d").signed_volume(), 1.15));
    assert!(close(p("e").aabb().max.z, 1.0));
    assert!(close(p("f").aabb().max.x, 1.25));
    assert!(close(p("g").aabb().max.z, 1.3));
    assert!(close(p("k").aabb().min.x, -2.0));
    assert!(obs.text.contains("transform: 4 verts"), "{}", obs.text);
    assert!(obs.text.contains("by falloff"), "{}", obs.text);
}

#[test]
fn transform_usage_errors() {
    for (src, needle) in [
        ("a = box(1,1,1) | transform(move=(0,0,1))", "missing selection"),
        ("a = box(1,1,1) | transform(\"top\")", "nothing to do"),
        ("a = box(1,1,1) | transform(\"top\", edges=\"top_rim\", move=(0,0,1))", "give the selection once"),
        ("a = box(1,1,1) | transform(\"top\", move=0.2)", "needs along=\"normal\""),
        ("a = box(1,1,1) | transform(\"top\", move=(0,0,1), falloff_type=\"smooth\")", "need a falloff= radius"),
        ("a = box(1,1,1) | transform(\"top\", move=(0,0,1), pivot=\"middle\")", "unknown pivot"),
        ("a = box(1,1,1) | transform(\"top\", move=(0,0,1), falloff=1, falloff_type=\"wobbly\")", "unknown falloff_type"),
        ("a = box(1,1,1) | transform(\"top\", move=(0,0,-2))", "inside out"),
        ("a = box(1,1,1) | transform(\"z>3\", move=(0,0,1))", "matched nothing"),
        ("a = box(1,1,1) | transform(\"top\", mvoe=(0,0,1))", "did you mean 'move'"),
    ] {
        let mut s = strict();
        let err = eval_script(&mut s, Dialect::Pipe, src).expect_err(src);
        assert!(err.contains(needle), "{src}: {err}");
        assert!(s.get_part("a").is_err(), "failed eval rolls back");
    }
}
