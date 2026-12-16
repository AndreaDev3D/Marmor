//! `subdivide(n=1)` in Marmor-Pipe.

use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

#[test]
fn subdivide_is_flat_and_feeds_later_ops() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        "a = box(1,1,1) | subdivide()\nb = subdivide(box(1,1,1), n=2)\nc = box(2,2,0.2) | subdivide(2) | extrude(\"top and x>0.5 and y>0.5\", 0.1)",
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let a = s.get_part("a").unwrap();
    assert_eq!((a.verts.len(), a.faces.len()), (26, 24));
    assert!((a.signed_volume() - 1.0).abs() < 1e-12);
    assert_eq!(s.get_part("b").unwrap().faces.len(), 96);
    // 2 levels on a 2x2 top: 16 cells of 0.5x0.5; the x>0.5, y>0.5 corner holds 1 cell.
    let c = s.get_part("c").unwrap();
    assert!((c.signed_volume() - (0.8 + 0.25 * 0.1)).abs() < 1e-9, "{}", c.signed_volume());
    for p in [a, c] {
        let inv = MeshInvariants::compute(p);
        assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    }
}

#[test]
fn subdivide_errors() {
    let mut s = strict();
    s.max_faces_per_part = 500;
    let err = eval_script(&mut s, Dialect::Pipe, "a = box(1,1,1) | subdivide(4)").expect_err("budget");
    assert!(err.contains("face budget (500"), "{err}");
    assert!(err.contains("usage: subdivide("), "{err}");
    let err = eval_script(&mut strict(), Dialect::Pipe, "a = box(1,1,1) | subdivide(1.5)").expect_err("whole");
    assert!(err.contains("whole numbers"), "{err}");
}
