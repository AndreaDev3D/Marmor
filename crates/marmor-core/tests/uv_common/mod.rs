//! Shared checks for the UV tool tests.
#![allow(dead_code, reason = "each test crate uses a different subset of these helpers")]

use marmor_core::fmath::Fmath;
use marmor_core::marks;
use marmor_core::PolyMesh;

/// Every face has UVs, all inside [0, 1].
pub fn assert_uvs_in_unit_square(m: &PolyMesh) {
    for (fi, f) in m.faces.iter().enumerate() {
        assert_eq!(f.uvs.len(), f.verts.len(), "face {fi} has no UVs");
        for uv in &f.uvs {
            assert!(uv[0] >= -1e-6 && uv[0] <= 1.0 + 1e-6 && uv[1] >= -1e-6 && uv[1] <= 1.0 + 1e-6, "face {fi} uv {uv:?} outside [0,1]");
        }
    }
}

fn tris_of(m: &PolyMesh, faces: &[usize]) -> Vec<[[f64; 2]; 3]> {
    let mut out = Vec::new();
    for &f in faces {
        let uv = &m.faces[f].uvs;
        for [a, b, c] in m.triangulate_face_corners(f) {
            out.push([uv[a], uv[b], uv[c]].map(|p| [p[0] as f64, p[1] as f64]));
        }
    }
    out
}

fn overlap_area_positive(a: &[[f64; 2]; 3], b: &[[f64; 2]; 3], eps: f64) -> bool {
    // Separating axis test with a tolerance: touching or barely-overlapping counts as clear.
    let axes = |t: &[[f64; 2]; 3]| -> Vec<[f64; 2]> {
        (0..3)
            .map(|i| {
                let p = t[i];
                let q = t[(i + 1) % 3];
                let n = [-(q[1] - p[1]), q[0] - p[0]];
                let l = (n[0] * n[0] + n[1] * n[1]).sqrt().fmax(1e-300);
                [n[0] / l, n[1] / l]
            })
            .collect()
    };
    for ax in axes(a).into_iter().chain(axes(b)) {
        let pr = |t: &[[f64; 2]; 3]| {
            let v: Vec<f64> = t.iter().map(|p| p[0] * ax[0] + p[1] * ax[1]).collect();
            (v.iter().cloned().fold(f64::INFINITY, f64::fmin), v.iter().cloned().fold(f64::NEG_INFINITY, f64::fmax))
        };
        let (a0, a1) = pr(a);
        let (b0, b1) = pr(b);
        if a1 <= b0 + eps || b1 <= a0 + eps {
            return false;
        }
    }
    true
}

/// No triangle of one UV island overlaps a triangle of another island.
pub fn assert_islands_disjoint(m: &PolyMesh) -> usize {
    let isl = marks::uv_islands(m);
    let tris: Vec<Vec<[[f64; 2]; 3]>> = isl.iter().map(|f| tris_of(m, f)).collect();
    for i in 0..tris.len() {
        for j in i + 1..tris.len() {
            for a in &tris[i] {
                for b in &tris[j] {
                    assert!(!overlap_area_positive(a, b, 1e-7), "islands {i} and {j} overlap: {a:?} vs {b:?}");
                }
            }
        }
    }
    isl.len()
}

/// No UV triangle is flipped or collapsed.
pub fn count_flipped(m: &PolyMesh) -> usize {
    let mut n = 0;
    for f in 0..m.faces.len() {
        for t in tris_of(m, &[f]) {
            let a = (t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]);
            if a <= 0.0 {
                n += 1;
            }
        }
    }
    n
}

/// Positions and faces equal.
pub fn assert_same_geometry(a: &PolyMesh, b: &PolyMesh) {
    assert_eq!(a.verts.len(), b.verts.len());
    assert_eq!(a.faces.len(), b.faces.len());
    for (p, q) in a.verts.iter().zip(&b.verts) {
        assert_eq!(p.to_array(), q.to_array());
    }
    for (f, g) in a.faces.iter().zip(&b.faces) {
        assert_eq!(f.verts, g.verts);
    }
}
