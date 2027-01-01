//! Formulas in quotes: `round` and `sign`, a hint that lists what works there, and moves that say where the
//! part passes through itself.

use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn eval(code: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    match eval_script(&mut s, Dialect::Pipe, code) {
        Ok(o) if o.ok => Ok(s),
        Ok(o) => Err(o.text),
        Err(e) => Err(e),
    }
}

fn fails(code: &str) -> String {
    eval(code).map(|_| ()).expect_err(code)
}

#[test]
fn round_and_sign_work_in_scripts_and_formulas() {
    let s = eval("a = round(2.5)\nb = round(-2.5)\nc = round(0.49)\nd = round(-0.3)\ne = sign(-3)\nf = sign(0)\ng = sign(0.001)\nh = sign(-0.0)").expect("numbers");
    let of = |n: &str| s.scalars()[n];
    assert_eq!(["a", "b", "c", "d", "e", "f", "g", "h"].map(of), [3.0, -3.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0]);
    assert!(of("d").is_sign_positive() && of("h").is_sign_positive());
    // Vertices put on a grid of 0.5; the ones on the left go left.
    let s = eval("p = box(1.1, 1.1, 1.1) | set_position(\"(round(2*x)/2 + sign(x), round(2*y)/2, round(2*z)/2)\")").expect("a box");
    let bb = s.get_part("p").expect("p").aabb();
    assert_eq!((bb.min.x, bb.max.x, bb.min.y, bb.max.z), (-1.5, 1.5, -0.5, 0.5));
    // A script's own `round` stays its own.
    let s = eval("def round(x) = x * 10\na = round(2)").expect("a number");
    assert_eq!(s.scalars()["a"], 20.0);
}

#[test]
fn an_unknown_function_in_a_formula_lists_what_works_there() {
    let e = fails("def wave_at(x) = x\np = box(1, 1, 1) | attr(\"a\", expr=\"rouns(x)\")");
    assert!(e.contains("unknown function 'rouns' in a formula") && e.contains("did you mean 'round'") && e.contains("wave_at, abs, acos"), "{e}");
    assert!(!e.contains("bevel") && e.len() < 700, "{} characters: {e}", e.len());
    // Outside a formula every op is listed, as before.
    assert!(fails("p = bx(1, 1, 1)").contains("bevel"));
    // What the hint lists does work.
    for f in [
        "abs(x)", "acos(0.5)", "area(ball)", "asin(0.5)", "atan(x)", "atan2(y, x)", "pick(bbox(ball, get=\"min\"), 0)", "ceil(x)", "pick(centroid(ball), 0)", "clamp(x, 0, 1)",
        "cos(x)", "deg(x)", "dist_to(ball)", "exp(x)", "floor(x)", "hypot(x, y)", "len([1, 2])", "log(2)", "max(x, y)", "min(x, y)", "noise(x, y, z)", "pick([1, 2], 0)", "pow(2, x)",
        "proximity(ball, get=\"dist\")", "rad(x)", "rand(0, 1, index)", "random(index)", "raycast(ball, (0, 0, 9), (0, 0, -1), get=\"dist\")", "round(x)",
        "pick(sample_surface(ball, (x, y, z), get=\"point\"), 0)", "sign(x)", "sin(x)", "smoothstep(0, 1, x)", "sqrt(2)", "sum([1, 2])", "tan(x)", "volume(ball)", "voronoi(x, y, z)",
    ] {
        if let Err(e) = eval(&format!("ball = sphere(1, segs=8)\np = box(1, 1, 1) | attr(\"a\", expr='{f}')")) {
            panic!("{f}: {e}");
        }
    }
}

#[test]
fn hypot_in_a_shape_reads_like_hypot_in_paint() {
    let s = eval("a = hypot(3, 4)\nb = hypot(2, 3, 6)").expect("numbers");
    assert_eq!(["a", "b"].map(|n| s.scalars()[n]), [5.0, 7.0]);
    eval("p = box(4, 4, 1) | subdivide(2) | vcolor(\"wind\", expr=\"(1, 1, 1, smoothstep(1, 3, hypot(x, y)))\")").expect("a colour by distance");
    assert!(fails("a = hypot(3)").contains("needs two or three numbers"));
}

#[test]
fn smoothstep_in_a_shape_reads_like_smoothstep_in_paint() {
    let s = eval("a = smoothstep(-1, 1, -2)\nb = smoothstep(-1, 1, -0.5)\nc = smoothstep(-1, 1, 0)\nd = smoothstep(-1, 1, 2)").expect("numbers");
    assert_eq!(["a", "b", "c", "d"].map(|n| s.scalars()[n]), [0.0, 0.15625, 0.5, 1.0]);
    // From the larger to the smaller number it falls: the bar is lifted on the left only.
    let s = eval("p = box(4, 1, 1) | subdivide(3) | set_position(\"(x, y, z + smoothstep(1, -1, x))\")").expect("a bar");
    let bb = s.get_part("p").expect("p").aabb();
    assert_eq!((bb.min.z, bb.max.z), (-0.5, 1.5));
    assert!(fails("p = box(1, 1, 1) | set_position(\"(x, y, z*smoothstep(1, 1, x))\")").contains("to differ"));
}

#[test]
fn a_move_that_folds_the_part_says_where() {
    // The top of a box pushed through its floor, on the right only.
    let e = fails("p = box(4, 1, 1) | subdivide(3) | set_position(\"(x, y, z - (3 if x > 1.2 and z > 0.45 and abs(y) < 0.3 else 0))\")");
    let at = e.split("passes through itself near (").nth(1).unwrap_or_else(|| panic!("{e}"));
    let x: f64 = at.split(',').next().and_then(|x| x.parse().ok()).expect("a number");
    assert!((1.0..=2.0).contains(&x), "{e}");
    // A shape key that turns the end of a bar over.
    let e = fails("p = box(4, 1, 1) | subdivide(3) | shape_key(\"k\", offset=\"(-2.9 if x > 1.2 else 0, 0, 0)\") | shape_mix(\"k\", 1)");
    assert!(e.contains("shape_mix: the result passes through itself near ("), "{e}");
    // Points that land on each other are named too.
    let e = fails("p = box(4, 1, 1) | subdivide(3) | set_position(\"(2, y, z) if x > 1.4 else (x, y, z)\")");
    assert!(e.contains(" near ("), "{e}");
}
