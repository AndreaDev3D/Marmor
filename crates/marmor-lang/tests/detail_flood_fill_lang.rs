//! `detail_flood_fill(...)`: Blender's Detail Flood Fill (Dynamic Topology, Constant Detail).
//!
//! Blender 5.1 (`bl_flood.py`, kept in the parity handover; triangle counts after the fill, edge
//! lengths min / median / max):
//!
//! | input                     | resolution | Blender tris | edges min / med / max |
//! |---------------------------|-----------:|-------------:|-----------------------|
//! | cube 2 x 2 x 2            |          3 |        1,536 | 0.177 / 0.177 / 0.250 |
//! | cube 2 x 2 x 2            |          6 |        6,144 | 0.088 / 0.088 / 0.125 |
//! | cube 2 x 2 x 2            |         12 |       24,576 | 0.044 / 0.044 / 0.062 |
//! | UV sphere 32 x 16, r 1    |          6 |        2,578 | 0.067 / 0.099 / 0.165 |
//! | UV sphere 32 x 16, r 1    |         20 |       25,810 | 0.020 / 0.034 / 0.050 |
//! | UV sphere 32 x 16, r 1    |          1 |           58 | 0.401 / 0.654 / 0.989 |
//!
//! Blender's poll refuses the fill with Brush or Relative detailing; Manual detailing gives the
//! Constant result. Marmor splits at midpoints longest first and adds Delaunay flips, so its
//! triangles differ from Blender's; the counts and edge lengths are checked against these.

use marmor_core::invariants::MeshInvariants;
use marmor_core::{PolyMesh, Scene};
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let o = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(o.ok, "{}", o.text);
    (s, o.text)
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

fn edges(m: &PolyMesh) -> Vec<f64> {
    let mut l: Vec<f64> = Vec::new();
    for f in &m.faces {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if a < b {
                l.push((m.verts[a] - m.verts[b]).len());
            }
        }
    }
    l.sort_by(f64::total_cmp);
    l
}

fn check(src: &str, res: f64, blender_tris: usize) -> PolyMesh {
    let (s, text) = run(src);
    let m = PolyMesh::clone(s.get_part("a").expect("part"));
    assert!(MeshInvariants::compute(&m).is_valid_solid(), "{text}");
    assert!(m.faces.iter().all(|f| f.verts.len() == 3));
    let l = edges(&m);
    let d = 1.0 / res;
    let (min, max) = (l[0], *l.last().expect("edges"));
    eprintln!("res {res}: {} tris (Blender {blender_tris}), edges {min:.3} / {:.3} / {max:.3}; {text}", m.faces.len(), l[l.len() / 2]);
    assert!(max <= d * (1.0 + 1e-9), "an edge of {max} is longer than the detail size {d}");
    let ratio = m.faces.len() as f64 / blender_tris as f64;
    assert!((0.6..=1.6).contains(&ratio), "{} triangles vs Blender's {blender_tris}", m.faces.len());
    m
}

#[test]
fn a_cube_fills_to_the_detail_size_like_blender() {
    for (res, bl) in [(3.0, 1536), (6.0, 6144), (12.0, 24576)] {
        let m = check(&format!("a = box(2, 2, 2) | detail_flood_fill(resolution={res})"), res, bl);
        let inv = MeshInvariants::compute(&m);
        assert!((inv.volume - 8.0).abs() < 1e-9, "volume {}", inv.volume);
    }
    // An edge length is the same as resolution= 1 / length.
    let (s1, _) = run("a = box(2, 2, 2) | detail_flood_fill(0.25)");
    let (s2, _) = run("a = box(2, 2, 2) | detail_flood_fill(resolution=4)");
    assert_eq!(s1.get_part("a").expect("part").faces.len(), s2.get_part("a").expect("part").faces.len());
}

#[test]
fn a_sphere_refines_and_coarsens_like_blender() {
    check("a = sphere(1, segs=32, rings=16) | detail_flood_fill(resolution=6)", 6.0, 2578);
    check("a = sphere(1, segs=32, rings=16) | detail_flood_fill(resolution=20)", 20.0, 25810);
}

#[test]
fn defaults_tags_and_refusals() {
    let (s, text) = run("a = box(2, 2, 2) | detail_flood_fill()");
    assert!(text.contains("resolution 3, Blender's default"), "{text}");
    let m = s.get_part("a").expect("part");
    assert!(m.faces.iter().any(|f| f.tags.iter().any(|t| t == "top")));
    assert!(run("a = box(2, 2, 2) | detail_flood_fill(0.5, detail=\"manual\")").1.contains("detail_flood_fill"));
    for mode in ["brush", "relative"] {
        assert!(err(&format!("a = box(2, 2, 2) | detail_flood_fill(0.5, detail=\"{mode}\")")).contains("Constant or Manual"));
    }
    assert!(err("a = box(2, 2, 2) | detail_flood_fill(0.5, resolution=2)").contains("not both"));
    assert!(err("a = box(2, 2, 2) | detail_flood_fill(0.0001)").contains("million triangles") || err("a = box(2, 2, 2) | detail_flood_fill(0.0001)").contains("too small"));
}

/// Blender's Refine Method and Manual Detail for strokes (row 342 audit, 2026-12-16).
#[test]
fn refine_method_and_manual_detail_steer_stroke_topology() {
    let faces = |extra: &str| {
        let (s, text) = run(&format!("a = sphere(1) | sculpt([(0, 0, 1), (0.2, 0, 0.98)], brush=\"draw\", radius=0.5{extra})"));
        let m = s.get_part("a").expect("part");
        assert!(MeshInvariants::compute(m).is_valid_solid(), "{extra}: {text}");
        (m.faces.len(), text)
    };
    let (plain, _) = faces("");
    // Coarse detail: nothing to split, short edges to collapse.
    let (sub, _) = faces(", dyntopo=0.5, refine=\"subdivide\"");
    let (col, _) = faces(", dyntopo=0.5, refine=\"collapse\"");
    let (both, _) = faces(", dyntopo=0.5");
    assert!(col < sub, "collapse {col} vs subdivide {sub}");
    assert_eq!(col, both);
    // Fine detail: splits only with subdivide.
    let (sub, _) = faces(", dyntopo=0.04, refine=\"subdivide\"");
    let (col, _) = faces(", dyntopo=0.04, refine=\"collapse\"");
    assert!(sub > col, "subdivide {sub} vs collapse {col}");
    // Manual Detail: the strokes keep the topology.
    let (manual, text) = faces(", dyntopo=0.04, detail=\"manual\"");
    assert_eq!(manual, plain);
    assert!(text.contains("Manual Detail"), "{text}");
    assert!(err("a = sphere(1) | sculpt([(0, 0, 1)], refine=\"collapse\")").contains("give dyntopo="));
    assert!(err("a = sphere(1) | sculpt([(0, 0, 1)], dyntopo=0.1, refine=\"remesh\")").contains("refine method"));
}
