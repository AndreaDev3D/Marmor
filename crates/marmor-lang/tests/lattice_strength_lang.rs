//! Blender's Lattice modifier Strength as `deform("lattice", ..., strength=)`: vertices against
//! Blender 5.1 (3 x 3 x 3 lattice object at (1, 1, 0.5) scaled (2, 2, 1), so spanning -1..3 x
//! -1..3 x -0.5..1.5 as the lattice is 2 units across, three points moved) on
//! the same L prism, for B-spline, linear and Catmull-Rom interpolation and a negative strength.

use marmor_core::fmath::Fmath;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

const L_PRISM: &str = "v 0.000000 0.000000 0.000000\nv 0.000000 0.000000 1.000000\nv 2.000000 0.000000 0.000000\nv 2.000000 0.000000 1.000000\nv 2.000000 0.600000 0.000000\nv 2.000000 0.600000 1.000000\nv 0.600000 0.600000 0.000000\nv 0.600000 0.600000 1.000000\nv 0.600000 2.000000 0.000000\nv 0.600000 2.000000 1.000000\nv 0.000000 2.000000 0.000000\nv 0.000000 2.000000 1.000000\nf 1 3 4 2\nf 3 5 6 4\nf 5 7 8 6\nf 7 9 10 8\nf 9 11 12 10\nf 11 1 2 12\nf 11 9 7 5 3 1\nf 2 4 6 8 10 12\n";

const L_S05: [[f64; 3]; 12] = [
    [0.012500, 0.000749, 0.016253],
    [0.000521, 0.000031, 1.016492],
    [2.000521, 0.017969, 0.010513],
    [2.000022, 0.000749, 1.016253],
    [2.000296, 0.623650, 0.013837],
    [2.000012, 0.600985, 1.021392],
    [0.604033, 0.604036, 0.027242],
    [0.600168, 0.600168, 1.028532],
    [0.600296, 2.003067, 0.020698],
    [0.600012, 2.000128, 1.021678],
    [0.000521, 2.000749, 0.016253],
    [0.000022, 2.000031, 1.016492],
];

const L_S1: [[f64; 3]; 12] = [
    [0.025000, 0.001497, 0.032506],
    [0.001042, 0.000062, 1.032984],
    [2.001042, 0.035938, 0.021026],
    [2.000043, 0.001497, 1.032506],
    [2.000592, 0.647300, 0.027674],
    [2.000025, 0.601971, 1.042783],
    [0.608066, 0.608073, 0.054484],
    [0.600336, 0.600336, 1.057063],
    [0.600592, 2.006133, 0.041396],
    [0.600025, 2.000256, 1.043355],
    [0.001042, 2.001498, 0.032506],
    [0.000043, 2.000062, 1.032984],
];

const L_S03_LIN: [[f64; 3]; 12] = [
    [0.007500, 0.000000, 0.011250],
    [0.000000, 0.000000, 1.011250],
    [2.000000, 0.011250, 0.007500],
    [2.000000, 0.000000, 1.011250],
    [2.000000, 0.618000, 0.012000],
    [2.000000, 0.600000, 1.018000],
    [0.601200, 0.600000, 0.028800],
    [0.600000, 0.600000, 1.028800],
    [0.600000, 2.000000, 0.018000],
    [0.600000, 2.000000, 1.018000],
    [0.000000, 2.000000, 0.011250],
    [0.000000, 2.000000, 1.011250],
];

const L_NEG: [[f64; 3]; 12] = [
    [-0.010000, 0.002109, -0.022061],
    [0.001250, -0.000264, 0.978730],
    [2.001250, -0.016875, -0.015732],
    [1.999844, 0.002109, 0.977939],
    [2.000380, 0.572640, -0.025508],
    [1.999953, 0.603420, 0.964233],
    [0.599076, 0.603502, -0.057310],
    [0.600116, 0.599562, 0.944003],
    [0.600380, 2.002160, -0.035348],
    [0.599953, 1.999730, 0.965463],
    [0.001250, 2.002109, -0.022061],
    [-0.000156, 1.999736, 0.978730],
];

fn lattice(strength: f64, interp: &str) -> Vec<marmor_core::math::Vec3> {
    let path = std::env::temp_dir().join(format!("marmor_lattice_strength_{}.obj", std::process::id()));
    std::fs::write(&path, L_PRISM).expect("write obj");
    let src = format!(
        "x = load(\"{}\") | deform(\"lattice\", grid=(3,3,3), interp=\"{interp}\", bounds=((-1,-1,-0.5),(3,3,1.5)), \
         offsets=[((1,1,1),(0,0,0.3)), ((0,0,0),(0.2,0,0)), ((2,1,0),(0,0.3,-0.1))], strength={strength})",
        path.display().to_string().replace('\\', "/")
    );
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, &src).unwrap_or_else(|e| panic!("eval: {e}"));
    std::fs::remove_file(&path).ok();
    assert!(obs.ok, "{}", obs.text);
    s.get_part("x").expect("x").verts.clone()
}

#[test]
fn lattice_strength_matches_blender() {
    for (strength, interp, want) in [
        (0.5, "bspline", &L_S05),
        (1.0, "bspline", &L_S1),
        (0.3, "linear", &L_S03_LIN),
        (-0.4, "catmull_rom", &L_NEG),
    ] {
        let got = lattice(strength, interp);
        assert_eq!(got.len(), 12);
        // load() keeps the vertices but not the file's order: matched to the nearest vertex.
        for (i, w) in want.iter().enumerate() {
            let d = got.iter().map(|v| ((v.x - w[0]).powi(2) + (v.y - w[1]).powi(2) + (v.z - w[2]).powi(2)).sqrt()).fold(f64::MAX, f64::fmin);
            assert!(d < 2e-6, "strength {strength} {interp}: Blender vertex {i} {w:?} has no Marmor vertex within 2e-6 ({d})");
        }
    }
}

#[test]
fn strength_is_lattice_only() {
    let mut s = Scene::new();
    let e = eval_script(&mut s, Dialect::Pipe, "a = box(1,1,1) | deform(\"twist\", \"z\", 30, strength=0.5)").unwrap_err();
    assert!(e.contains("strength= does not apply"), "{e}");
}
