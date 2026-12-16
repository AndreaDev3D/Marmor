//! `triangulate(min_verts=4)` in Marmor-Pipe.

use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

#[test]
fn triangulate_pipe_and_call_forms() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
l = extrude2d([(0,0),(2,0),(2,0.5),(0.5,0.5),(0.5,2),(0,2)], 0, 1)
t = l | triangulate()
u = triangulate(cyl(1, 1, segs=8), min_verts=5)
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let t = s.get_part("t").unwrap();
    assert_eq!(t.faces.len(), 20);
    assert!(t.faces.iter().all(|f| f.verts.len() == 3));
    assert!((t.signed_volume() - 1.75).abs() < 1e-12);
    let u = s.get_part("u").unwrap();
    assert_eq!(u.faces.len(), 20);
    for p in [t, u] {
        let inv = MeshInvariants::compute(p);
        assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    }
}

#[test]
fn triangulate_errors_carry_usage() {
    let err = eval_script(&mut strict(), Dialect::Pipe, "a = box(1,1,1) | triangulate(min_verts=3)").expect_err("min");
    assert!(err.contains("min_verts must be 4"), "{err}");
    assert!(err.contains("usage: triangulate("), "{err}");
    let err = eval_script(&mut strict(), Dialect::Pipe, "a = box(1,1,1) | triangulate(quads=1)").expect_err("kw");
    assert!(err.contains("unknown keyword argument 'quads'"), "{err}");
}
