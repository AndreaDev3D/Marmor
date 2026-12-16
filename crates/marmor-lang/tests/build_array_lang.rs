//! Build with random order against Blender 5.1: a 6 x 6 grid of size 2 with Build (start 1,
//! length 100, Randomize, seed as given) at a frame that keeps the same fraction of faces. The
//! face centres below are Blender's, in its output order (rounded to 1e-6).

use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn eval(src: &str) -> Result<PolyMesh, String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, &format!("p = {src}"))?;
    if !obs.ok {
        return Err(obs.text);
    }
    s.get_part("p").map(|m| m.as_ref().clone()).map_err(|e| e.to_string())
}

const B_S0: &[[f64; 3]] = &[
    [0.833333, 0.5, 0.0],
    [0.166667, 0.5, 0.0],
    [-0.5, -0.833333, 0.0],
    [0.5, 0.166667, 0.0],
    [-0.166667, 0.166667, 0.0],
    [-0.833333, -0.833333, 0.0],
    [-0.5, 0.166667, 0.0],
    [0.833333, -0.833333, 0.0],
    [0.833333, -0.5, 0.0],
    [0.5, -0.833333, 0.0],
    [-0.166667, 0.5, 0.0],
    [0.166667, 0.833333, 0.0],
    [0.5, -0.5, 0.0],
    [0.166667, -0.5, 0.0],
];
const B_S7: &[[f64; 3]] = &[
    [-0.5, -0.833333, 0.0],
    [0.5, -0.166667, 0.0],
    [-0.5, 0.833333, 0.0],
    [-0.5, 0.166667, 0.0],
    [0.166667, -0.166667, 0.0],
    [0.5, -0.833333, 0.0],
    [0.5, 0.5, 0.0],
    [0.5, 0.166667, 0.0],
    [0.833333, -0.5, 0.0],
    [0.166667, 0.5, 0.0],
    [-0.833333, 0.166667, 0.0],
    [-0.5, -0.166667, 0.0],
    [0.166667, 0.833333, 0.0],
    [0.166667, -0.833333, 0.0],
];
const B_S123_REV: &[[f64; 3]] = &[
    [-0.833333, -0.166667, 0.0],
    [0.833333, -0.5, 0.0],
    [0.166667, -0.833333, 0.0],
    [-0.5, -0.166667, 0.0],
    [0.166667, 0.166667, 0.0],
    [-0.5, -0.833333, 0.0],
    [-0.166667, 0.833333, 0.0],
    [-0.166667, -0.5, 0.0],
    [0.166667, 0.833333, 0.0],
    [-0.166667, -0.166667, 0.0],
    [-0.5, -0.5, 0.0],
    [0.166667, -0.5, 0.0],
    [-0.166667, 0.166667, 0.0],
    [0.166667, 0.5, 0.0],
    [0.833333, 0.833333, 0.0],
    [-0.166667, 0.5, 0.0],
    [0.5, 0.833333, 0.0],
    [0.833333, 0.166667, 0.0],
    [-0.833333, 0.166667, 0.0],
    [0.5, 0.5, 0.0],
    [0.833333, -0.166667, 0.0],
    [-0.833333, 0.5, 0.0],
    [0.166667, -0.166667, 0.0],
    [-0.5, 0.5, 0.0],
    [0.5, -0.833333, 0.0],
];

fn centres(src: &str) -> Vec<[f64; 3]> {
    let m = eval(src).unwrap_or_else(|e| panic!("{src}: {e}"));
    m.faces
        .iter()
        .map(|f| {
            let n = f.verts.len() as f64;
            let c = f.verts.iter().fold([0.0; 3], |a, &v| {
                let p = m.verts[v];
                [a[0] + p.x, a[1] + p.y, a[2] + p.z]
            });
            [c[0] / n, c[1] / n, c[2] / n]
        })
        .collect()
}

#[test]
fn random_build_order_matches_blender() {
    for (src, want) in [
        ("grid(2, nx=6) | build(0.4, random=true)", B_S0),
        ("grid(2, nx=6) | build(0.4, random=true, seed=7)", B_S7),
        ("grid(2, nx=6) | build(0.3, random=true, seed=123, reverse=true)", B_S123_REV),
    ] {
        let got = centres(src);
        assert_eq!(got.len(), want.len(), "{src}: face count");
        for (i, (g, w)) in got.iter().zip(want).enumerate() {
            for k in 0..3 {
                assert!((g[k] - w[k]).abs() < 2e-6, "{src}: face {i} centre {g:?}, Blender {w:?}");
            }
        }
    }
}

#[test]
fn array_merge_first_last_closes_a_ring_like_blender() {
    // Blender 5.1: four 90-degree copies of a wedge with Merge on give 20 vertices and 21 faces;
    // with First Last they give 16 vertices and 20 faces. Marmor drops the faces the merge
    // glues together, so the ring is a closed solid.
    let ring = "extrude2d([(0.5,0),(1.5,0),(0,1.5),(0,0.5)], 0, 0.5) | array(4, step=(0,0,0), rot=(0,0,90), merge=0.001";
    let m = eval(&format!("{ring}, merge_first_last=true)")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(m.verts.len(), 16);
    let open = eval(&format!("{ring})")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(open.verts.len(), 20);
}
