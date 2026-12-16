//! `random`, `rand`, `noise`, `voronoi` script functions (parity backlog F5).

use marmor_core::math::Vec3;
use marmor_core::noise::{self as nz, VoronoiFeature};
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
fn scalar_functions_match_the_engine() {
    let s = run("a = random(3)\n\
                 b = rand(2, 5, 7)\n\
                 c = noise(0.3, 0.2, 0.1, scale=2, octaves=3)\n\
                 d = voronoi((0.5, 0.2, 0.1), feature=\"f2\", seed=4)\n\
                 e = random()\n\
                 f = noise((1, 2, 3), roughness=0.7, octaves=2, seed=5)");
    assert_eq!(s.get_scalar("a"), Some(nz::random(3.0)));
    let b = s.get_scalar("b").unwrap();
    assert!((2.0..5.0).contains(&b));
    assert_eq!(b, 2.0 + 3.0 * nz::random(7.0));
    assert_eq!(s.get_scalar("c"), Some(nz::fbm(Vec3::new(0.6, 0.4, 0.2), 3, 0.5, 0)));
    assert_eq!(s.get_scalar("d"), Some(nz::voronoi(Vec3::new(0.5, 0.2, 0.1), VoronoiFeature::F2, 4)));
    assert_eq!(s.get_scalar("e"), Some(nz::random(0.0)));
    assert_eq!(s.get_scalar("f"), Some(nz::fbm(Vec3::new(1.0, 2.0, 3.0), 2, 0.7, 5)));
}

#[test]
fn same_script_gives_the_same_values_and_parts() {
    let src = "h = [rand(0.1, 0.3, i) for i in range(5)]\n\
               posts = box(0.2, 0.2, 1) | array(3, (0.5, 0, 0), union=false)\n\
               k = h\n\
               t = noise(0.25, 0.5, 0.75, octaves=4) + voronoi(1.5, 0.5, 0.25)";
    let a = run(src);
    let b = run(src);
    assert_eq!(a.get_scalar("t").map(f64::to_bits), b.get_scalar("t").map(f64::to_bits));
    // Random sizes drive geometry reproducibly.
    let src2 = "p = box(1, 1, rand(0.5, 2, 11))";
    let za = run(src2).get_part("p").unwrap().aabb().size().z;
    let zb = run(src2).get_part("p").unwrap().aabb().size().z;
    assert_eq!(za.to_bits(), zb.to_bits());
    assert!((za - (0.5 + 1.5 * nz::random(11.0))).abs() < 1e-12);
}

#[test]
fn random_selector_still_selects() {
    // random(sel, ratio, seed) with a selection stays the selector function.
    let s = run("p = box(1, 1, 1) | subdivide(1) | tag(random(sides, 0.5, 3), \"r\")");
    let p = s.get_part("p").unwrap();
    let tagged = p.faces.iter().filter(|f| f.tags.iter().any(|t| t == "r")).count();
    assert!(tagged > 0 && tagged < 16, "tagged {tagged}");
}

#[test]
fn bad_arguments_are_refused() {
    assert!(err("a = noise()").contains("needs a point"));
    assert!(err("a = noise(1, 2, 3, octaves=0)").contains("octaves must be 1..="));
    assert!(err("a = voronoi(1, 2, 3, feature=\"f9\")").contains("unknown voronoi feature"));
    assert!(err("a = rand(1, 2, 3, 4)").contains("at most 3 positional"));
    assert!(err("a = noise(1, 2, 3, size=2)").contains("unknown keyword argument 'size'"));
    assert!(err("def noise(a) = a").contains("cannot redefine built-in 'noise'"));
}
