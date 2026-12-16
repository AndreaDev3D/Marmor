//! Vertex edit tools on open surfaces (a plane, a grid, a half sphere, a masked part, a ripped
//! surface): the surface's own open edges are not a tear. An edit is refused only when it adds
//! open or non-manifold edges, folds the surface or makes it pass through itself.

use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn part(s: &Scene, name: &str) -> PolyMesh {
    s.get_part(name).expect("part").as_ref().clone()
}

fn open_counts(m: &PolyMesh) -> (usize, usize) {
    let inv = MeshInvariants::compute(m);
    (inv.boundary_edges, inv.non_manifold_edges)
}

const BASES: [(&str, &str); 5] = [
    ("plane", "plane(2)"),
    ("grid", "grid(2, 2, 4, 4)"),
    ("half", "sphere(1) | delete(\"z<0\")"),
    ("masked", "sphere(1) | vgroup(\"k\", 1, sel=\"z>-0.3\") | mask(vgroup=\"k\")"),
    ("ripped", "grid(2, 2, 4, 4) | rip(edges=\"x>-0.1 and x<0.1 and y>-0.6 and y<0.6\", ends=\"joined\")"),
];

const OPS: [&str; 9] = [
    "transform(verts=\"x>0\", move=(0, 0, 0.3))",
    "transform(\"all\", move=(0, 0, 1))",
    "transform(verts=\"x>0.2\", rot=(0, 0, 20), falloff=0.5)",
    "hook(verts=\"x>0.4\", to=(1.2, 0, 0.5), falloff=0.4)",
    "shrink_fatten(verts=\"x>0\", d=0.1)",
    "push_pull(verts=\"x>0.2\", d=0.1)",
    "shear(verts=\"x>0\", factor=0.2, axis=\"z\", by=\"x\", pivot=(0, 0, 0))",
    "to_sphere(verts=\"x>0.2\", factor=0.5)",
    "snap(verts=\"x>0.4 and z>-0.0001\", to=floor, offset=0.05)",
];

#[test]
fn every_vertex_tool_works_on_open_surfaces() {
    for (bname, base) in BASES {
        for op in OPS {
            let mut s = strict();
            let src = format!("floor = box(6, 6, 0.2) | move(0, 0, -2)\nb = {base}\ne = {base} | {op}\n");
            let obs = eval_script(&mut s, Dialect::Pipe, &src).unwrap_or_else(|e| panic!("{bname}: {op}: {e}"));
            assert!(obs.ok, "{bname}: {op}: {}", obs.text);
            let (b, e) = (part(&s, "b"), part(&s, "e"));
            assert_eq!(open_counts(&e), open_counts(&b), "{bname}: {op}: open / non-manifold edges kept");
            // (To Sphere on the plane's two right corners, already equidistant, moves nothing.)
            if !(bname == "plane" && op.starts_with("to_sphere")) {
                assert!(e.verts.iter().zip(&b.verts).any(|(p, q)| (*p - *q).len() > 1e-6), "{bname}: {op}: something moved");
            }
        }
    }
}

#[test]
fn merge_on_open_surfaces() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        "g = grid(2, 2, 4, 4) | merge(verts=\"x>0.9 and y>0.4\", at=\"center\")\nh = sphere(1) | delete(\"z<0\") | merge(verts=\"z>0.95\", at=\"collapse\")",
    )
    .expect("merge");
    assert!(obs.ok, "{}", obs.text);
    let g = part(&s, "g");
    assert_eq!(open_counts(&g), (15, 0), "one border edge collapsed");
    assert_eq!(g.verts.len(), 24);
    assert_eq!(open_counts(&part(&s, "h")).1, 0);
    // A rip's two sides coincide; moving them together keeps them apart, merging them closes it.
    let mut s = strict();
    let rip = "grid(2, 2, 4, 4) | rip(edges=\"x>-0.1 and x<0.1 and y>-0.6 and y<0.6\", ends=\"joined\")";
    let src = format!("r = {rip} | transform(\"all\", move=(0, 0, 1))\nm = {rip} | merge(verts=\"x>-0.1 and x<0.1 and y>-0.1 and y<0.1\")");
    let obs = eval_script(&mut s, Dialect::Pipe, &src).expect("rip");
    assert!(obs.ok, "{}", obs.text);
    assert_eq!(open_counts(&part(&s, "r")), (20, 0), "the rip stays open");
    assert_eq!(open_counts(&part(&s, "m")), (16, 0), "merged shut");
}

#[test]
fn folds_and_tears_are_still_refused() {
    for (src, needle) in [
        // The right half of a grid turned over onto the left half: its vertices land on the left
        // half's and would weld into a pinched, non-manifold sheet.
        ("g = grid(2, 2, 4, 4) | transform(verts=\"x>0\", rot=(0, 180, 0), pivot=(0, 0, 0))", "tear or pinch"),
        // The right columns of a grid folded back flat over the middle.
        ("g = grid(2, 2, 8, 8) | transform(verts=\"x>0.6\", move=(-0.9, 0, 0))", "fold"),
        // A solid is still checked as before.
        ("b = box(1, 1, 1) | transform(\"top\", move=(0, 0, -2))", "inside out"),
    ] {
        let mut s = strict();
        let err = eval_script(&mut s, Dialect::Pipe, src).expect_err(src);
        assert!(err.contains(needle), "{src}: {err}");
    }
}

/// A grid moved with proportional editing, vertex for vertex against Blender 5.1
/// (`transform.translate(value=(0,0,0.5), use_proportional_edit=True, proportional_size=1,
/// proportional_edit_falloff='SMOOTH')` on the centre vertex of the same 8 x 8 grid).
#[test]
fn moved_grid_matches_blender_vertex_for_vertex() {
    #[rustfmt::skip]
    const BLENDER_Z: [f64; 81] = [
        0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.013628, 0.056606, 0.078125, 0.056606, 0.013628, 0.0, 0.0,
        0.0, 0.013628, 0.103553, 0.205943, 0.25, 0.205943, 0.103553, 0.013628, 0.0,
        0.0, 0.056606, 0.205943, 0.356694, 0.421875, 0.356694, 0.205943, 0.056606, 0.0,
        0.0, 0.078125, 0.25, 0.421875, 0.5, 0.421875, 0.25, 0.078125, 0.0,
        0.0, 0.056606, 0.205943, 0.356694, 0.421875, 0.356694, 0.205943, 0.056606, 0.0,
        0.0, 0.013628, 0.103553, 0.205943, 0.25, 0.205943, 0.103553, 0.013628, 0.0,
        0.0, 0.0, 0.013628, 0.056606, 0.078125, 0.056606, 0.013628, 0.0, 0.0,
        0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
    ];
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        "g0 = grid(2, 2, 8, 8)\ng = grid(2, 2, 8, 8) | transform(verts=\"in_sphere((0, 0, 0), 0.01)\", move=(0, 0, 0.5), falloff=1)",
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    let (g0, g) = (part(&s, "g0"), part(&s, "g"));
    assert_eq!(g.verts.len(), 81);
    for (i, (p, q)) in g.verts.iter().zip(&g0.verts).enumerate() {
        assert!((p.x - q.x).abs() < 1e-9 && (p.y - q.y).abs() < 1e-9, "vertex {i} moved sideways");
        assert!((p.z - BLENDER_Z[i]).abs() < 2e-6, "vertex {i} at ({:.3}, {:.3}): z {} vs Blender {}", p.x, p.y, p.z, BLENDER_Z[i]);
    }
}
