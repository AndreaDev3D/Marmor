//! `mask_filter(...)`: Blender's Mask Filter on the `sculpt_mask` layer in Marmor-Pipe (the
//! engine is checked bit for bit against Blender 5.1 in marmor-core's mask_filter_blender test).

use marmor_core::attributes as at;
use marmor_core::shape_keys as sk;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let o = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(o.ok, "{}", o.text);
    (s, o.text)
}

fn mask(s: &Scene, k: &str) -> Vec<f64> {
    at::point_weights(s.get_part(k).expect("part"), sk::SCULPT_MASK).expect("mask layer")
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

#[test]
fn grow_and_shrink_move_the_mask_border_by_one_ring_per_iteration() {
    let (s, _) = run("a = sphere(1) | sculpt_mask(\"z>0.3\", 1)\n\
                      g1 = a | mask_filter(\"grow\", auto_iteration_count=false)\n\
                      g2 = a | mask_filter(\"grow\", 2, auto_iteration_count=false)\n\
                      s1 = g2 | mask_filter(\"shrink\", iterations=2, auto_iteration_count=false)");
    let count = |k: &str| mask(&s, k).iter().filter(|&&m| m == 1.0).count();
    let (a, g1, g2) = (count("a"), count("g1"), count("g2"));
    assert!(a < g1 && g1 < g2, "{a} {g1} {g2}");
    // Shrinking by as many rings as were grown gives the start back on a closed sphere.
    assert_eq!(mask(&s, "s1"), mask(&s, "a"));
    // The shape does not change.
    assert_eq!(s.get_part("a").expect("a").verts, s.get_part("g2").expect("g2").verts);
}

#[test]
fn smooth_softens_a_hard_border_and_stays_in_range() {
    let (s, _) = run("a = sphere(1) | sculpt_mask(\"z>0\", 1)\n\
                      b = a | mask_filter(\"smooth\", 3, auto_iteration_count=false)\n\
                      c = a | mask_filter(\"sharpen\") | mask_filter(\"contrast_increase\") | mask_filter(\"contrast_decrease\")");
    let b = mask(&s, "b");
    assert!(b.iter().any(|&m| m > 0.05 && m < 0.95));
    assert!(b.iter().chain(mask(&s, "c").iter()).all(|&m| (0.0..=1.0).contains(&m)));
}

#[test]
fn auto_iteration_count_is_blenders_default_and_says_it_ignores_iterations() {
    let (s, text) = run("a = sphere(1) | sculpt_mask(\"z>0\", 1)\n\
                         b = a | mask_filter(\"grow\", iterations=3)\n\
                         c = a | mask_filter(\"grow\", auto_iteration_count=false)");
    // A sphere has far fewer than 50,000 vertices: one iteration, as with iterations=1.
    assert_eq!(mask(&s, "b"), mask(&s, "c"));
    assert!(text.contains("iterations=3 ignored"), "{text}");
}

#[test]
fn a_part_without_a_mask_starts_at_zero_and_bad_arguments_are_refused() {
    let (s, text) = run("a = box(1, 1, 1) | mask_filter(\"grow\")");
    assert!(mask(&s, "a").iter().all(|&m| m == 0.0));
    assert!(text.contains("had no mask"), "{text}");
    assert!(err("a = box(1, 1, 1) | mask_filter(\"blur\")").contains("smooth, sharpen, grow"));
    assert!(err("a = box(1, 1, 1) | mask_filter(\"grow\", 0, auto_iteration_count=false)").contains("1..100"));
}
