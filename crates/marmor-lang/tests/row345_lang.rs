//! Row 345 in Marmor-Pipe: `face_set(by=...)` (Init Face Sets), `face_set_edit(...)` (Face Set
//! Edit), `mask_from_cavity(...)` and `mask_from_boundary(...)`. The engine is checked against
//! Blender 5.1 in marmor-core's row345_blender test; these check the bindings.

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

fn mask(s: &Scene, k: &str) -> Vec<f64> {
    at::point_weights(s.get_part(k).expect("part"), sk::SCULPT_MASK).expect("mask layer")
}

fn sets(s: &Scene, k: &str) -> Vec<i32> {
    marmor_core::face_sets::read(s.get_part(k).expect("part")).expect("face sets")
}

#[test]
fn init_by_normals_gives_a_box_one_set_per_side() {
    let (s, text) = run("b = box(1, 1, 1) | face_set(by=\"normals\")\n\
                         c = box(1, 1, 1) | face_set(by=\"normals\", threshold=1)");
    let mut b = sets(&s, "b");
    b.sort_unstable();
    b.dedup();
    assert_eq!(b, (1..=6).collect::<Vec<_>>());
    assert!(text.contains("face_set: 6 sets by normals"), "{text}");
    // |n_a . n_b| > 1 never holds: every face is its own set.
    let n = s.get_part("c").expect("c").faces.len() as i32;
    assert_eq!(sets(&s, "c").into_iter().max(), Some(n));
}

#[test]
fn init_by_face_set_boundaries_and_the_old_spellings() {
    let (s, _) = run("a = sphere(1) | face_set(\"z>0.3\", 7) | face_set(by=\"face_set_boundaries\")\n\
                      m = box(1, 1, 1) | face_set(by=\"material\")\n\
                      l = box(1, 1, 1) | face_set(by=\"loose\")");
    let a = sets(&s, "a");
    assert!(a.iter().all(|&x| x == 1 || x == 2), "{a:?}");
    assert!(a.contains(&1) && a.contains(&2));
    assert!(sets(&s, "m").iter().all(|&x| x == 1));
    assert!(sets(&s, "l").iter().all(|&x| x == 1));
}

#[test]
fn init_rejects_a_threshold_its_mode_does_not_read() {
    let e = err("b = box(1, 1, 1) | face_set(by=\"loose_parts\", threshold=0.3)");
    assert!(e.contains("threshold= is read by normals, creases and bevel_weight only"), "{e}");
    let e = err("b = box(1, 1, 1) | face_set(by=\"normals\", threshold=1.5)");
    assert!(e.contains("threshold is in 0..1"), "{e}");
    let e = err("b = box(1, 1, 1) | face_set(by=\"curvature\")");
    assert!(e.contains("face set init mode is"), "{e}");
}

#[test]
fn grow_shrink_and_delete_geometry() {
    let (s, text) = run("a = sphere(1) | face_set(\"z>0.5\", 2)\n\
                         g = a | face_set_edit(\"grow\", 2)\n\
                         h = a | face_set_edit(\"shrink\", active_face_set=2)\n\
                         d = a | face_set_edit(\"delete_geometry\", id=2)");
    let count = |k: &str| sets(&s, k).iter().filter(|&&x| x == 2).count();
    let (a, g, h) = (count("a"), count("g"), count("h"));
    assert!(h < a && a < g, "{h} {a} {g}");
    let fa = s.get_part("a").expect("a").faces.len();
    let d = s.get_part("d").expect("d");
    assert_eq!(d.faces.len(), fa - a);
    assert!(d.surface, "deleting faces of a solid leaves an open surface");
    assert!(sets(&s, "d").iter().all(|&x| x == 0), "the faces left keep their set");
    assert!(text.contains(&format!("face_set_edit: delete_geometry set 2: {a} faces removed")), "{text}");
}

#[test]
fn face_set_edit_does_nothing_where_blender_cancels() {
    let (s, text) = run("a = sphere(1)\n\
                         g = a | face_set_edit(\"grow\", 1)\n\
                         d = sphere(1) | face_set(\"all\", 3) | face_set_edit(\"delete_geometry\", 3)");
    assert!(text.contains("the part has no face sets, nothing changed"), "{text}");
    assert!(text.contains("the part has one face set or none, nothing deleted"), "{text}");
    assert_eq!(s.get_part("g").expect("g").faces.len(), s.get_part("a").expect("a").faces.len());
    assert_eq!(s.get_part("d").expect("d").faces.len(), s.get_part("a").expect("a").faces.len());
    let e = err("a = sphere(1) | face_set(\"z>0\", 2) | face_set_edit(\"fair_positions\", 2)");
    assert!(e.contains("is not available yet"), "{e}");
}

#[test]
fn mask_from_cavity_marks_the_hollows_of_a_wavy_sheet() {
    let (s, text) = run("w = grid(4, 4, nx=24, ny=24) | displace(1, expr=\"0.3*sin(3*x)*cos(3*y)\", direction=\"z\") | thicken(0.2)\n\
                         c = w | mask_from_cavity()\n\
                         i = w | mask_from_cavity(invert=true, blur_steps=0, factor=1.5)\n\
                         k = w | mask_from_cavity(curve=[(0, 0.2), (1, 0.8)])\n\
                         m = w | sculpt_mask(\"all\", 0.5) | mask_from_cavity(mix_mode=\"multiply\", mix_factor=0.5)");
    let c = mask(&s, "c");
    assert!(c.iter().all(|&m| (0.0..=1.0).contains(&m)));
    assert!(c.iter().any(|&m| m > 0.9) && c.iter().any(|&m| m < 0.1), "a cavity mask spans 0..1");
    assert!(mask(&s, "k").iter().all(|&m| (0.2 - 1e-6..=0.8 + 1e-6).contains(&m)), "the curve maps into 0.2..0.8");
    // Multiply at half strength from 0.5: 0.5 + (0.5 c - 0.5) * 0.5, never above 0.5.
    assert!(mask(&s, "m").iter().all(|&m| m <= 0.5 + 1e-7));
    assert!(text.contains("mask_from_cavity: mix factor=0.5 blur_steps=2; the part had no mask, so it started at 0"), "{text}");
    assert!(text.contains("mask_from_cavity: mix factor=0.5 blur_steps=2 curve"), "{text}");
    let _ = mask(&s, "i");
}

#[test]
fn mask_from_cavity_checks_its_settings() {
    let e = err("a = sphere(1) | mask_from_cavity(factor=6)");
    assert!(e.contains("factor is in 0..5"), "{e}");
    let e = err("a = sphere(1) | mask_from_cavity(blur_steps=1.5)");
    assert!(e.contains("blur_steps is a whole number"), "{e}");
    let e = err("a = sphere(1) | mask_from_cavity(use_curve=false, curve=[(0, 0), (1, 1)])");
    assert!(e.contains("read only with use_curve=true"), "{e}");
    let e = err("a = sphere(1) | mask_from_cavity(mix_mode=\"screen\")");
    assert!(e.contains("mix_mode is mix, multiply, divide, add or subtract"), "{e}");
}

#[test]
fn mask_from_boundary_masks_the_open_border_and_face_set_borders() {
    let (s, text) = run("p = grid(2, 2, nx=4, ny=4)\n\
                         b = p | mask_from_boundary()\n\
                         b3 = p | mask_from_boundary(propagation_steps=2)\n\
                         f = sphere(1) | face_set(\"z>0\", 2) | mask_from_boundary(boundary_mode=\"face_sets\")\n\
                         n = sphere(1) | mask_from_boundary(boundary_mode=\"face_sets\")");
    let p = s.get_part("p").expect("p");
    let b = mask(&s, "b");
    for (v, m) in p.verts.iter().zip(&b) {
        let border = v.x.abs() > 0.999 || v.y.abs() > 0.999;
        assert_eq!(*m, if border { 1.0 } else { 0.0 }, "{v:?}");
    }
    // Two steps: the next ring gets (1 - 1/2)^2 = 0.25.
    assert!(mask(&s, "b3").contains(&0.25));
    let f = mask(&s, "f");
    assert!(f.iter().filter(|&&m| m == 1.0).count() > 4 && f.contains(&0.0));
    assert!(mask(&s, "n").iter().all(|&m| m == 0.0));
    assert!(text.contains("the part has no face sets, so no vertex is on a face set boundary"), "{text}");
}

#[test]
fn an_attr_expression_inverts_the_mask_as_mask_flood_fill_does() {
    let (s, _) = run("a = sphere(1) | sculpt_mask(\"z>0.2\", 0.75)\n\
                      b = a | attr(\"sculpt_mask\", expr=\"1 - sculpt_mask\")");
    let (a, b) = (mask(&s, "a"), mask(&s, "b"));
    for (x, y) in a.iter().zip(&b) {
        assert_eq!((1.0f32 - *x as f32) as f64, *y);
    }
    // Fill with a value (VALUE) and with its inverse (VALUE_INVERSE).
    let (s, _) = run("a = sphere(1) | sculpt_mask(\"z>0.2\", 0.75)\n\
                      f = a | sculpt_mask(\"all\", 0.3)\n\
                      g = a | sculpt_mask(\"all\", 1 - 0.3)");
    assert!(mask(&s, "f").iter().all(|&m| m == f64::from(0.3f32)));
    assert!(mask(&s, "g").iter().all(|&m| m == f64::from(1.0f32 - 0.3f32)));
}
