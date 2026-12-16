//! `convex_hull()` and `convex_hull([(x,y,z), ...])` in Marmor-Pipe.

use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

#[test]
fn hull_of_parts_and_point_lists() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
pair = box(1,1,1) | add(box(1,1,1, at=(3,0,0)))
h = pair | convex_hull()
g = convex_hull(pair)
tet = convex_hull([(0,0,0),(1,0,0),(0,1,0),(0,0,1),(0.1,0.1,0.1)])
helix = convex_hull([(cos(pi*i/3), sin(pi*i/3), 0.2*i) for i in range(6)])
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    // Two unit cubes 3 apart: the hull bridges the gap, a 4 x 1 x 1 box.
    let h = s.get_part("h").unwrap();
    assert_eq!((h.verts.len(), h.faces.len()), (8, 6));
    assert!((h.signed_volume() - 4.0).abs() < 1e-12);
    assert_eq!(s.get_part("g").unwrap().verts.len(), 8);
    let tet = s.get_part("tet").unwrap();
    assert_eq!(tet.verts.len(), 4, "the inner point is dropped");
    assert!((tet.signed_volume() - 1.0 / 6.0).abs() < 1e-12);
    assert_eq!(s.get_part("helix").unwrap().verts.len(), 6);
    for n in ["h", "tet", "helix"] {
        let inv = MeshInvariants::compute(s.get_part(n).unwrap());
        assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.components == 1, "{n}: {inv:?}");
    }
}

#[test]
fn hull_errors_carry_usage() {
    for (src, needle) in [
        ("p = convex_hull([(0,0,0),(1,0,0),(0,1,0),(1,1,0)])", "one plane"),
        ("p = convex_hull([(0,0,0),(1,0,0),(0,1,0)])", "at least 4"),
        ("p = box(1,1,1) | convex_hull(2)", "at most 0 positional"),
        ("p = convex_hull([(0,0,0),(1,0,0),(0,1,0),(0,0,1)], 3)", "at most 1 positional"),
    ] {
        let err = eval_script(&mut strict(), Dialect::Pipe, src).expect_err(src);
        assert!(err.contains(needle), "{src}\n{err}");
        assert!(err.contains("usage: part | convex_hull()"), "{err}");
    }
}
