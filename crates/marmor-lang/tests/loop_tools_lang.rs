//! Loop tools in Marmor-Pipe: loop_cut, subdivide_edge_ring, offset_edge_loops, edge_slide,
//! vert_slide.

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

#[test]
fn loop_tools_in_scripts() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
b = box(2, 2, 2)
lc = b | loop_cut((1, 0, 0.9), cuts=3)
lf = b | loop_cut(edges="nearest((1, 0, 0.9))", factor=0.5)
fn_form = loop_cut(b, (1, 0, 0.9))
sl = fn_form | edge_slide("loop((1, 0, 0))", 0.5)
off = fn_form | offset_edge_loops("loop((1, 0, 0))", 0.25)
ring = b | subdivide_edge_ring("ring((1, 0, 1))", cuts=2)
vs = b | vert_slide((1, 1, 1), 0.25, dir=(0, 0, -1))
g = grid(2, 2, 4, 4) | loop_cut((-0.75, 0.5, 0))
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("loop_cut: 1 ring(s), 4 faces split, +12 verts"), "{}", obs.text);
    for name in ["lc", "lf", "fn_form", "sl", "off", "ring", "vs"] {
        assert_solid(name, part(&s, name));
    }
    let lc = part(&s, "lc");
    assert_eq!(lc.faces.len(), 18);
    assert!((lc.signed_volume() - 8.0).abs() < 1e-9);
    assert_eq!(part(&s, "lf").verts.iter().filter(|p| (p.y - 0.5).abs() < 1e-12).count(), 4);
    assert_eq!(part(&s, "sl").verts.iter().filter(|p| (p.y - 0.5).abs() < 1e-12).count(), 4);
    assert_eq!(part(&s, "off").verts.len(), 20);
    assert_eq!(part(&s, "ring").verts.len(), 16);
    assert!(part(&s, "vs").verts.iter().any(|p| (p.z - 0.5).abs() < 1e-12 && p.x > 0.99 && p.y > 0.99));
    let g = part(&s, "g");
    assert!(g.surface);
    assert_eq!(g.faces.len(), 20);
}

#[test]
fn loop_tool_errors_are_clear() {
    let cases = [
        ("p = box(2,2,2) | cut(cyl(0.5, 3)) | triangulate() | loop_cut((1, 0, 0.9))", "tris_to_quads"),
        ("p = box(2,2,2) | loop_cut((1, 0, 0.9), cuts=0)", "cuts must be"),
        ("p = box(2,2,2) | edge_slide(\"loop((1,0,1))\", 1.5)", "factor must be between -1 and 1"),
        ("p = box(2,2,2) | vert_slide((1,1,1), 0.5)", "missing dir"),
        ("p = box(2,2,2) | loop_cut((1, 0, 0.9), bogus=1)", "bogus"),
        ("p = box(2,2,2) | loop_cut((1, 0, 0.9), 1, 0, 3)", "at most 3 positional"),
    ];
    for (src, want) in cases {
        let mut s = strict();
        let err = eval_script(&mut s, Dialect::Pipe, src).err().unwrap_or_default();
        assert!(err.contains(want), "{src}: expected '{want}' in: {err}");
    }
}

#[test]
fn topo_topic_documents_the_loop_tools() {
    let t = spec_topic("topo").unwrap();
    for op in ["loop_cut(", "subdivide_edge_ring(", "offset_edge_loops(", "edge_slide(", "vert_slide("] {
        assert!(t.contains(op), "{op} missing from the topo topic");
    }
    assert!(marmor_lang::SPEC_PIPE.contains("topo(loop_cut"));
}
