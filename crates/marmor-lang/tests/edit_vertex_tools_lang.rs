//! `shear`, `push_pull`, `shrink_fatten`, `merge`, `hook`, `snap` in Marmor-Pipe.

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
fn vertex_tools_in_scripts() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
a = box(2, 2, 1) | shear(verts="all", factor=0.5, axis="x", by="z", pivot=(0, 0, -0.5))
b = box(2, 2, 2) | push_pull(verts="all", d=0.8660254037844386)
c = box(2, 2, 1) | shrink_fatten("top", 0.25)
d = box(2, 2, 1) | shrink_fatten("all", 0.1, even=true)
e = box(1, 1, 1) | merge("top")
f = box(1, 1, 1) | merge(verts="x>0.4 and z>0.4", at="last")
g = box(1, 1, 1) | merge("top", at=(0.5, 0.5, 1))
h = box(2, 2, 1) | hook("top", to=(0, 0, 1.5), strength=0.5)
base = box(4, 4, 1)
k = box(1, 1, 1) | move(0, 0, 2) | snap("bottom", to=base)
m = box(1, 1, 1) | move(0, 0, 2) | snap("bottom", to=base, mode="nearest", offset=0.1)
n = box(2, 2, 2) | subdivide(2) | to_sphere("all")
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let p = |n: &str| Arc::clone(s.get_part(n).expect("part"));
    for n in ["a", "b", "c", "d", "e", "f", "g", "h", "k", "m", "n"] {
        assert_solid(&p(n));
    }
    assert!(close(p("a").signed_volume(), 4.0) && close(p("a").aabb().max.x, 1.5));
    assert!(close(p("b").signed_volume(), 27.0));
    assert!(close(p("c").signed_volume(), 5.0));
    assert!(close(p("d").signed_volume(), 2.2 * 2.2 * 1.2));
    assert!(close(p("e").signed_volume(), 1.0 / 3.0));
    assert!(close(p("f").signed_volume(), 5.0 / 6.0));
    assert!(close(p("g").aabb().max.z, 1.0));
    assert!(close(p("h").aabb().max.z, 1.0) && close(p("h").signed_volume(), 6.0));
    assert!(close(p("k").aabb().min.z, 0.5) && close(p("k").signed_volume(), 2.0));
    assert!(close(p("m").aabb().min.z, 0.6));
    let r: Vec<f64> = p("n").verts.iter().map(|v| v.len()).collect();
    assert!(r.iter().all(|x| (x - r[0]).abs() < 1e-6));
    assert!(obs.text.contains("merge: 4 verts, merged 3"), "{}", obs.text);
}

#[test]
fn vertex_tool_usage_errors() {
    for (src, needle) in [
        ("a = box(1,1,1) | shear(\"top\")", "missing shear factor"),
        ("a = box(1,1,1) | shear(\"top\", 0.5, axis=\"w\")", "unknown axis"),
        ("a = box(1,1,1) | push_pull(\"top\")", "missing distance"),
        ("a = box(1,1,1) | shrink_fatten(edges=\"top_rim\", d=0.1, wobble=1)", "unknown keyword"),
        ("a = box(1,1,1) | merge(\"all\")", "merge"),
        ("a = box(1,1,1) | merge(\"top\", at=\"middle\")", "unknown merge at"),
        ("a = box(1,1,1) | hook(\"top\")", "missing target"),
        ("a = box(1,1,1) | to_sphere(\"all\", 2)", "between 0 and 1"),
        ("a = box(1,1,1) | snap(\"top\")", "missing target part"),
        ("b = box(1,1,1)\na = box(1,1,1) | move(0,0,3) | snap(\"bottom\", to=b, dir=(1,0,0))", "reaches the target"),
        ("b = box(1,1,1)\na = box(1,1,1) | snap(\"bottom\", to=b, mode=\"sideways\")", "unknown snap mode"),
    ] {
        let mut s = strict();
        let err = eval_script(&mut s, Dialect::Pipe, src).expect_err(src);
        assert!(err.contains(needle), "{src}: {err}");
        assert!(s.get_part("a").is_err(), "failed eval rolls back");
    }
}
