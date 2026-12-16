//! The compact dialect builds the same primitives as the pipe dialect (coordinator decision
//! 2026-12-13): same vertices in the same order (round ones starting on +Y), same faces with the
//! same first corners, the same UVs and tags.

use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn part(dialect: Dialect, src: &str) -> PolyMesh {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, dialect, src).unwrap_or_else(|e| panic!("{src}\n{e}"));
    assert!(obs.ok, "{src}\n{}", obs.text);
    s.get_part("p").unwrap_or_else(|e| panic!("{src}: no part p: {e}")).as_ref().clone()
}

#[test]
fn compact_primitives_equal_pipe_primitives() {
    let cases = [
        ("new p box 1 2 3", "p = box(1, 2, 3)"),
        ("new p cyl 0.5 2", "p = cyl(0.5, 2)"),
        ("new p cyl 0.5 2 6 x", "p = cyl(0.5, 2, 6, axis=\"x\")"),
        ("new p cyl 0.3 1 7 ax y", "p = cyl(0.3, 1, 7, axis=\"y\")"),
        ("new p cone 1 0 2", "p = cone(1, 0, 2)"),
        ("new p cone 1 0.5 2 12", "p = cone(1, 0.5, 2, 12)"),
        ("new p cone 0 0.5 1 9", "p = cone(0, 0.5, 1, 9)"),
        ("new p sph 1", "p = sphere(1)"),
        ("new p sph 0.5 8", "p = sphere(0.5, 8)"),
        ("new p tor 1 0.25", "p = torus(1, 0.25)"),
    ];
    for (compact, pipe) in cases {
        let a = part(Dialect::Compact, compact);
        let b = part(Dialect::Pipe, pipe);
        assert_eq!(a.verts.len(), b.verts.len(), "{compact} vs {pipe}: vertex count");
        for (i, (p, q)) in a.verts.iter().zip(&b.verts).enumerate() {
            assert!((*p - *q).len() <= 1e-12, "{compact} vs {pipe}: vertex {i} {p:?} vs {q:?}");
        }
        assert_eq!(a.faces.len(), b.faces.len(), "{compact} vs {pipe}: face count");
        for (i, (f, g)) in a.faces.iter().zip(&b.faces).enumerate() {
            assert_eq!(f.verts, g.verts, "{compact} vs {pipe}: face {i} corners");
            assert_eq!(f.uvs, g.uvs, "{compact} vs {pipe}: face {i} UVs");
            assert_eq!(f.tags, g.tags, "{compact} vs {pipe}: face {i} tags");
        }
        assert!(a.faces.iter().all(|f| f.uvs.len() == f.verts.len()), "{compact}: every corner has a UV");
    }
}

#[test]
fn compact_round_primitives_start_on_plus_y() {
    let m = part(Dialect::Compact, "new p cyl 1 2 6");
    let v = m.verts[0];
    assert!(v.x.abs() < 1e-12 && (v.y - 1.0).abs() < 1e-12, "first vertex {v:?}");
}
