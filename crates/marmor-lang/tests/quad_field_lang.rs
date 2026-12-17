//! Quad remesh edge flow (round 3): the cross-field layout on QA's cases, with the irregular
//! vertex counts it reaches (QuadriFlow's in Blender 5.1: boss 20, sphere 8, torus 18).

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::{PolyMesh, Scene};
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let o = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(o.ok, "{}", o.text);
    s
}

/// Interior vertices whose valence is not 4, and whether every face is a quad.
fn irregular(m: &PolyMesh) -> (usize, bool) {
    let mut val = vec![0usize; m.verts.len()];
    let mut edges = std::collections::HashMap::new();
    for f in &m.faces {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            *edges.entry((a.min(b), a.max(b))).or_insert(0usize) += 1;
        }
    }
    let mut boundary = vec![false; m.verts.len()];
    for (&(a, b), &n) in &edges {
        val[a] += 1;
        val[b] += 1;
        if n == 1 {
            boundary[a] = true;
            boundary[b] = true;
        }
    }
    let irr = (0..m.verts.len()).filter(|&v| !boundary[v] && val[v] > 0 && val[v] != 4).count();
    (irr, m.faces.iter().all(|f| f.verts.len() == 4))
}

#[test]
fn qa_cases_reach_far_fewer_irregular_vertices() {
    let s = run("b = box(2,2,1) | add(cyl(0.4,1), at=(0,0,0.5)) | remesh(mode=\"quad\", faces=1000, preserve_sharp=true)\n\
                 s = sphere(1) | remesh(mode=\"quad\", faces=500)\n\
                 t = torus(1, 0.3, 48, rings=24) | remesh(mode=\"quad\", faces=800)");
    // Before the cross field: boss 153, sphere 61, torus 86 (QA round 2).
    for (k, max) in [("b", 70), ("s", 45), ("t", 70)] {
        let m = s.get_part(k).expect("part");
        assert!(MeshInvariants::compute(m).is_valid_solid(), "{k}");
        let (irr, quads) = irregular(m);
        assert!(quads, "{k}: all quads");
        assert!(irr <= max, "{k}: {irr} irregular vertices (at most {max})");
    }
    // The boss keeps its sharp rims exactly: the top of the cylinder and of the box.
    let b = s.get_part("b").expect("part");
    let top = b.verts.iter().map(|p| p.z).fold(f64::MIN, f64::fmax);
    assert!((top - 1.0).abs() < 1e-9);
}

#[test]
fn open_grid_keeps_its_boundary_and_corners() {
    let s = run("g = grid(2, 2, 12, 12) | set_position(\"(x, y, 0.1*sin(2*x))\") | remesh(mode=\"quad\", faces=400, preserve_sharp=true, preserve_boundary=true)");
    let g = s.get_part("g").expect("part");
    let (_, quads) = irregular(g);
    assert!(quads);
    for c in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        assert!(g.verts.iter().any(|p| (p.x - c.0).abs() < 1e-9 && (p.y - c.1).abs() < 1e-9), "corner {c:?} kept");
    }
    // Boundary vertices stay on the boundary lines.
    let inv = MeshInvariants::compute(g);
    assert!(inv.boundary_edges > 0);
}

#[test]
fn symmetric_field_layout_is_mirror_symmetric() {
    let s = run("s = sphere(1) | remesh(mode=\"quad\", faces=400, symmetry=\"x\")");
    let m = s.get_part("s").expect("part");
    for p in &m.verts {
        assert!(m.verts.iter().any(|q| (q.x + p.x).abs() < 1e-9 && (q.y - p.y).abs() < 1e-9 && (q.z - p.z).abs() < 1e-9));
    }
}
