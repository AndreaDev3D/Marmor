//! Structural checks of the dualcon (Blender Remesh octree modes) port.

use marmor_core::dualcon::{dualcon, remesh_octree, DualconInput, DualconMode};
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use smallvec::smallvec;
use std::collections::HashMap;

const CUBE_CO: [[f32; 3]; 8] = [
    [-1.0, -1.0, -1.0],
    [1.0, -1.0, -1.0],
    [1.0, 1.0, -1.0],
    [-1.0, 1.0, -1.0],
    [-1.0, -1.0, 1.0],
    [1.0, -1.0, 1.0],
    [1.0, 1.0, 1.0],
    [-1.0, 1.0, 1.0],
];

/// Outward-wound cube quads, split (0,1,2), (0,2,3) as Blender does.
const CUBE_QUADS: [[u32; 4]; 6] =
    [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]];

fn cube_tris() -> Vec<[u32; 3]> {
    CUBE_QUADS.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect()
}

fn run(mode: DualconMode, depth: i32) -> (Vec<[f32; 3]>, Vec<[u32; 4]>) {
    let tris = cube_tris();
    assert_eq!(tris.len(), 12);
    let input = DualconInput { co: &CUBE_CO, tris: &tris, min: [-1.0; 3], max: [1.0; 3] };
    dualcon(&input, true, mode, 1.0, 1.0, 0.9, depth)
}

fn assert_closed(verts: &[[f32; 3]], quads: &[[u32; 4]]) {
    assert!(!verts.is_empty(), "no vertices");
    assert!(!quads.is_empty(), "no quads");
    let mut uses: HashMap<(u32, u32), usize> = HashMap::new();
    for q in quads {
        for k in 0..4 {
            let (a, b) = (q[k], q[(k + 1) % 4]);
            assert!((a as usize) < verts.len() && (b as usize) < verts.len(), "index out of range");
            assert_ne!(a, b, "degenerate edge");
            *uses.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    for (e, n) in &uses {
        assert_eq!(*n, 2, "edge {e:?} used {n} times");
    }
}

#[test]
fn cube_depth3_closed_quads_in_every_mode() {
    for mode in [DualconMode::Centroid, DualconMode::MassPoint, DualconMode::SharpFeatures] {
        let (v, q) = run(mode, 3);
        assert_closed(&v, &q);
        for p in &v {
            assert!(p.iter().all(|c| c.is_finite()), "{mode:?}: non-finite vertex");
        }
    }
}

#[test]
fn cube_depth3_is_deterministic() {
    for mode in [DualconMode::Centroid, DualconMode::MassPoint, DualconMode::SharpFeatures] {
        let a = run(mode, 3);
        let b = run(mode, 3);
        assert_eq!(a.1, b.1, "{mode:?}: quads differ");
        assert_eq!(a.0.len(), b.0.len());
        for (p, q) in a.0.iter().zip(&b.0) {
            assert_eq!(p.map(f32::to_bits), q.map(f32::to_bits), "{mode:?}: vertices differ");
        }
    }
}

#[test]
fn remesh_octree_on_polymesh_cube() {
    let mut m = PolyMesh::new();
    for p in CUBE_CO {
        m.verts.push(Vec3::new(p[0] as f64, p[1] as f64, p[2] as f64));
    }
    for q in CUBE_QUADS {
        m.add_face(smallvec![q[0] as usize, q[1] as usize, q[2] as usize, q[3] as usize], 0, None);
    }
    let out = remesh_octree(&m, DualconMode::SharpFeatures, 3, 0.9, 1.0, 1.0, true, 7).expect("remesh");
    assert!(!out.faces.is_empty());
    assert!(out.faces.iter().all(|f| f.verts.len() == 4));
    assert!(remesh_octree(&m, DualconMode::Centroid, 0, 0.9, 1.0, 1.0, true, 7).is_err());
    assert!(remesh_octree(&m, DualconMode::Centroid, 25, 0.9, 1.0, 1.0, true, 7).is_err());
    assert!(remesh_octree(&PolyMesh::new(), DualconMode::Centroid, 3, 0.9, 1.0, 1.0, true, 7).is_err());
}
