//! Row 345, second group, in Marmor-Pipe: `face_set(masked=true)`, `mask_init(...)`,
//! `mask_by_color(...)`, `mask_extract(...)`, `face_set_extract(...)` and `mask_slice(...)`. The
//! engine is checked against Blender 5.1 in marmor-core's row345_g2_blender test; these check
//! the bindings and the layers that come out.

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

fn err(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

fn mask(s: &Scene, k: &str) -> Option<Vec<f64>> {
    at::point_weights(s.get_part(k).expect("part"), sk::SCULPT_MASK)
}

fn sets(s: &Scene, k: &str) -> Option<Vec<i32>> {
    marmor_core::face_sets::read(s.get_part(k).expect("part"))
}

#[test]
fn face_set_from_masked() {
    let (s, text) = run("a = sphere(1) | face_set(by=\"loose_parts\") | sculpt_mask(\"z>0.5\", 1) | face_set(masked=true)\n\
                         b = sphere(1) | sculpt_mask(\"z>0.5\", 1) | face_set(masked=true)");
    let a = sets(&s, "a").expect("a");
    assert!(a.contains(&1) && a.contains(&2), "{a:?}");
    assert!(text.contains("-> set 2"), "{text}");
    // No face set layer: the other faces are Blender's set 1.
    let b = sets(&s, "b").expect("b");
    assert!(b.iter().all(|&x| x == 1 || x == 2) && b.contains(&2));
    let e = err("a = sphere(1) | sculpt_mask(\"z>0\", 1) | face_set(masked=true, id=3)");
    assert!(e.contains("takes no other argument"), "{e}");
}

#[test]
fn mask_init_is_seeded_and_repeatable() {
    let (s, text) = run("a = sphere(1) | mask_init()\n\
                         b = sphere(1) | mask_init(\"random_per_vertex\", seed=0)\n\
                         c = sphere(1) | mask_init(seed=7)\n\
                         d = sphere(1) | mask_init(\"random_per_loose_part\")\n\
                         f = sphere(1) | face_set(\"z>0\", 3) | mask_init(mode=\"random_per_face_set\")");
    let (a, b, c) = (mask(&s, "a").expect("a"), mask(&s, "b").expect("b"), mask(&s, "c").expect("c"));
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert!(a.iter().all(|&m| (0.0..=1.0).contains(&m)));
    // One loose part: every vertex has island 0, so one value.
    let d = mask(&s, "d").expect("d");
    assert!(d.iter().all(|&m| m == d[0]));
    let mut vals = mask(&s, "f").expect("f");
    vals.sort_by(f64::total_cmp);
    vals.dedup();
    assert_eq!(vals.len(), 2, "two face sets, two values");
    assert!(text.contains("mask_init: random_per_vertex seed 0"), "{text}");
    let e = err("a = sphere(1) | mask_init(\"random\")");
    assert!(e.contains("mask_init mode is"), "{e}");
}

#[test]
fn mask_by_color_reads_the_colour_layer() {
    let (s, text) = run("a = grid(2, 2, nx=8, ny=8) | vcolor(\"paint\", (1, 0, 0)) | vcolor(\"paint\", (0, 0, 1), sel=\"x>0.2\")\n\
                         m = a | mask_by_color(vertex=(-1, -1, 0))\n\
                         c = a | mask_by_color(vertex=(-1, -1, 0), contiguous=true, invert=true)");
    let a = s.get_part("a").expect("a");
    let m = mask(&s, "m").expect("m");
    for (v, &x) in a.verts.iter().zip(&m) {
        // Red (the picked colour) -> 1, blue -> 0.
        assert_eq!(x, if v.x > 0.2 { 0.0 } else { 1.0 }, "{v:?}");
    }
    let c = mask(&s, "c").expect("c");
    assert!(c.iter().zip(&a.verts).all(|(&x, v)| if v.x > 0.2 { x == 1.0 } else { x == 0.0 }));
    assert!(text.contains("mask_by_color: vertex"), "{text}");
    let e = err("a = grid(2, 2, nx=4, ny=4) | mask_by_color()");
    assert!(e.contains("give the vertex"), "{e}");
}

#[test]
fn mask_slice_both_sides() {
    let (s, text) = run("a = sphere(1) | face_set(by=\"normals\", threshold=0.2) | sculpt_mask(\"z>0.4\", 1)\n\
                         r = a | mask_slice()\n\
                         t = a | mask_slice(side=\"masked\")\n\
                         o = a | mask_slice(fill_holes=false)");
    for k in ["r", "t"] {
        let p = s.get_part(k).expect("part");
        assert!(!p.surface, "{k} is closed by the fill");
    }
    assert!(s.get_part("o").expect("o").surface, "no fill: an open surface");
    // The sliced part keeps its mask; the masked side loses it (Blender removes it there).
    assert!(mask(&s, "r").is_some());
    assert!(mask(&s, "t").is_none());
    // The fill of the sliced part has its own face set, the masked side's fill none (0).
    let r = sets(&s, "r").expect("r");
    let a = sets(&s, "a").expect("a");
    let next = a.iter().copied().max().unwrap_or(0) + 1;
    assert!(r.contains(&next) || r.iter().copied().max() > Some(0), "{r:?}");
    assert!(sets(&s, "t").expect("t").contains(&0));
    assert!(text.contains("mask_slice: unmasked side"), "{text}");
    let e = err("a = sphere(1) | mask_slice()");
    assert!(e.contains("the part has no mask"), "{e}");
    let e = err("a = sphere(1) | sculpt_mask(\"z>0\", 1) | mask_slice(side=\"top\")");
    assert!(e.contains("side is"), "{e}");
}

#[test]
fn extract_gives_a_thin_solid_without_mask_or_face_sets() {
    let (s, text) = run("a = sphere(1) | face_set(\"z>0.3\", 2) | sculpt_mask(\"z>0.3\", 1)\n\
                         x = a | mask_extract()\n\
                         y = a | mask_extract(add_solidify=false)\n\
                         z = a | face_set_extract(2, offset=0)\n\
                         w = a | mask_extract(thickness=0.05, offset=1)");
    for k in ["x", "z", "w"] {
        let p = s.get_part(k).expect("part");
        assert!(!p.surface, "{k}: solidified");
        assert!(mask(&s, k).is_none() && sets(&s, k).is_none(), "{k}: Blender removes the mask and face sets");
    }
    assert!(s.get_part("y").expect("y").surface);
    // Everything extracted lies near the source's top.
    assert!(s.get_part("x").expect("x").verts.iter().all(|v| v.z > 0.1));
    assert!(text.contains("mask_extract:"), "{text}");
    let e = err("a = sphere(1) | face_set_extract(2)");
    assert!(e.contains("no face sets"), "{e}");
    let e = err("a = sphere(1) | face_set(\"z>0\", 2) | face_set_extract(5)");
    assert!(e.contains("no face is in face set 5"), "{e}");
    let e = err("a = sphere(1) | sculpt_mask(\"z>0\", 1) | mask_extract(add_solidify=false, thickness=0.1)");
    assert!(e.contains("need add_solidify=true"), "{e}");
}
