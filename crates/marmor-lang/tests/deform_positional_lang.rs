//! Positional arguments of the deformers are never dropped silently: the amount after a Simple
//! Deform mode is used (as a Blender user would write it), and a value given both by position
//! and as a keyword is refused.

use marmor_core::fmath::Fmath;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).expect_err(src)
}

#[test]
fn simple_deform_amount_by_position() {
    let s = run("a = box(0.4, 0.4, 4) | subdivide(3) | deform(\"stretch\", 0.3, axis=\"z\")\n\
                 b = box(0.4, 0.4, 4) | subdivide(3) | deform(\"stretch\", \"z\", 0.3)\n\
                 c = box(0.4, 0.4, 4) | subdivide(3) | deform(\"bend\", 90, along=\"z\")\n\
                 d = box(0.4, 0.4, 4) | subdivide(3) | deform(\"bend\", \"y\", 90)\n\
                 e = box(0.4, 0.4, 4) | subdivide(3) | deform(\"bend\", angle=90, axis=\"y\")");
    // Blender: stretch 0.3 over a 4-long part -> 4.3 long.
    for n in ["a", "b"] {
        assert!((s.get_part(n).unwrap().aabb().size().z - 4.3).abs() < 1e-9, "{n}");
    }
    let e = s.get_part("e").unwrap();
    for n in ["c", "d"] {
        let m = s.get_part(n).unwrap();
        assert_eq!(m.verts.len(), e.verts.len());
        for (p, q) in m.verts.iter().zip(&e.verts) {
            assert!((*p - *q).len() < 1e-12, "{n}");
        }
    }
}

#[test]
fn cast_factor_by_position() {
    let s = run("a = box(1, 1, 1) | subdivide(2) | cast(0.5)\nb = box(1, 1, 1) | subdivide(2) | cast(\"sphere\", 0.5)");
    let (a, b) = (s.get_part("a").unwrap(), s.get_part("b").unwrap());
    assert!((a.signed_volume() - b.signed_volume()).abs() < 1e-12);
}

#[test]
fn values_given_twice_or_extra_are_refused() {
    for (src, want) in [
        ("a = box(1,1,2) | deform(\"bend\", 90, angle=30)", "angle is given twice"),
        ("a = box(1,1,2) | deform(\"taper\", 0.5, factor=0.2)", "factor is given twice"),
        ("a = box(1,1,2) | deform(\"twist\", \"z\", axis=\"x\")", "axis is given twice"),
        ("a = box(1,1,2) | deform(\"twist\", 30, 40)", "at most an axis letter and the angle"),
        ("a = box(1,1,2) | cast(\"sphere\", 0.5, factor=0.2)", "given twice"),
        ("a = box(1,1,2) | cast(0.5, 0.2)", "give the shape first"),
        ("a = grid(4, 4, nx=8) | wave(3, time=2)", "given twice"),
        ("a = box(1,1,1) | laplacian_smooth(1, 5, iterations=2)", "given twice"),
        ("a = box(1,1,1) | smooth_verts(0.5, 3, repeat=2)", "given twice"),
        ("a = box(1,1,1) | warp((0,0,0), (0,0,1), 1, radius=2)", "given twice"),
        (
            "a = box(2,2,2) | deform(\"lattice\", [(-1,-1,-1), (1,-1,-1), (-1,1,-1), (1,1,-1), (-1,-1,1), (1,-1,1), (-1,1,1), (1,1,1)], grid=(2,2,2), points=[(0,0,0)])",
            "given twice",
        ),
    ] {
        let e = err(src);
        assert!(e.contains(want), "{src}\n-> {e}\n(wanted '{want}')");
    }
}

/// A two-segment Bezier spline with tilt and radius per Bezier point: vertices from Blender 5.1's
/// Curve modifier (resolution 8, deform axis +X) on the same mesh.
#[test]
fn curve_bezier_spline_matches_blender() {
    let s = run("b = box(5,0.3,0.4) | move(2,0,0) | subdivide(4) | deform(\"curve\", \
                 bezier=[(0,0,0),(1,0,0),(1.5,0.5,0.2),(2,1,0.4),(2.5,1.5,0.6),(3,1.5,1.2),(3.5,1.2,1.8)], \
                 segs=8, axis=\"x\", tilt=[0,40,-20], radius=[1,1.4,0.7])");
    let v = &s.get_part("b").unwrap().verts;
    assert_eq!(v.len(), 1538);
    for (i, want) in [
        (0, [-0.498827, -0.181781, -0.212713]),
        (377, [3.387147, 1.216745, 1.832085]),
        (760, [1.991930, 1.080151, 0.112422]),
        (1111, [0.404401, 0.189303, 0.085044]),
        (1537, [3.440366, 1.153357, 1.757191]),
    ] {
        // Matched to the nearest vertex: Blender's indices are those of the reference mesh, whose
        // box face order predates Marmor's Blender-order box (2026-12-12).
        let d = v
            .iter()
            .map(|p| ((p.x - want[0]).powi(2) + (p.y - want[1]).powi(2) + (p.z - want[2]).powi(2)).sqrt())
            .fold(f64::MAX, f64::fmin);
        assert!(d < 1e-5, "Blender vertex {i} {want:?}: nearest Marmor vertex at {d}");
    }
}
