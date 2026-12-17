//! `vgroup=` on the smoothers as Blender 5.1 applies it (2026-12-15): Smooth weights the move of
//! every pass, Smooth Laplacian scales each vertex's lambda inside the solve. Before, the weight
//! blended the finished result (0.0036 off after 3 Smooth passes, 0.07 off after 3 Laplacian ones).
//!
//! Blender data: the default cube, edit-mode Subdivide (1 cut) twice, vertex group
//! `g = clamp(0.5 + z, 0, 1)`, then the Smooth modifier (factor 0.5, repeat 3) or the Smooth
//! Laplacian modifier (lambda 0.5, 3 iterations), applied. The points are the four vertices that
//! move most (the top corners); the cube is symmetric, so all four must be found.

use marmor_core::fmath::Fmath;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = false;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n{e}"));
    assert!(obs.ok, "{src}\n{}", obs.text);
    s
}

fn has_points(src: &str, corner: (f64, f64), tol: f64, vol: f64, vol_tol: f64) {
    let s = run(src);
    let m = s.get_part("a").expect("part a");
    for (sx, sy) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
        let p = marmor_core::math::Vec3::new(sx * corner.0, sy * corner.0, corner.1);
        let d = m.verts.iter().map(|v| (*v - p).len()).fold(f64::INFINITY, f64::fmin);
        assert!(d <= tol, "{src}: Blender's vertex {p:?} is {d} from the nearest Marmor vertex (tol {tol})");
    }
    let v = marmor_core::invariants::MeshInvariants::compute(m).volume;
    assert!((v - vol).abs() <= vol_tol, "{src}: volume {v} vs Blender {vol}");
}

#[test]
fn smooth_verts_weights_every_pass() {
    has_points(
        "a = box() | subdivide(2) | vgroup(\"g\", expr=\"max(0, min(1, 0.5 + z))\") | smooth_verts(0.5, 3, vgroup=\"g\")",
        (0.889730, 0.889648),
        2e-6,
        7.514874,
        2e-5,
    );
}

#[test]
fn laplacian_smooth_weights_lambda_in_the_solve() {
    // 1.3e-4: Preserve Volume measures the volume over the bent quads from each face's first
    // corner, and Marmor's subdivide starts some faces at another corner than Blender's; without
    // Preserve Volume the same solve is within 7e-7 of Blender.
    has_points(
        "a = box() | subdivide(2) | vgroup(\"g\", expr=\"max(0, min(1, 0.5 + z))\") | laplacian_smooth(0.5, 3, vgroup=\"g\")",
        (0.861700, 0.859860),
        2e-4,
        7.989917,
        3e-3,
    );
}
