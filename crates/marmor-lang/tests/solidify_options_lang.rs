//! `solidify(...)` options of Blender's Simple Solidify in Marmor-Pipe: Angle Clamp, Material
//! Offset, the creases, Bevel Convex and the Shell / Rim vertex groups. Counts are Blender 5.1's on
//! the same open cup (positions per option are checked against Blender in
//! marmor-core/tests/solidify_options.rs).

use marmor_core::fmath::Fmath;
use marmor_core::scene::Scene;
use marmor_core::PolyMesh;
use marmor_lang::pipeline::eval_pipe;

const CUP: &str = "cyl(1, 2, segs=12) | mat(\"m0\") | mat(\"m1\", faces=\"bottom\") | mat(\"m2\", faces=\"top\") | delete(\"top\")";

fn run(code: &str) -> Scene {
    let mut s = Scene::new();
    if let Err(e) = eval_pipe(&mut s, code) {
        panic!("{code}: {e}");
    }
    s
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).ok().unwrap_or_else(|| panic!("no part {name}"))
}

fn nonzero(m: &PolyMesh, layer: &str) -> usize {
    marmor_core::attributes::edge_values(m, layer).map_or(0, |v| v.values().filter(|&&x| x > 0.0).count())
}

#[test]
fn solidify_options_in_scripts() {
    let s = run(&format!(
        "a = {CUP} | solidify(0.3, material_offset=1, material_offset_rim=2, crease_inner=0.3, crease_outer=0.6, crease_rim=0.9, shell_vgroup=\"shell\", rim_vgroup=\"rim\")\n\
         b = {CUP} | solidify(0.3, bevel_convex=0.5)\n\
         c = {CUP} | solidify(0.4, offset=0, clamp=2, angle_clamp=true)\n\
         d = {CUP} | solidify(0.4, offset=0, clamp=2)"
    ));
    let a = part(&s, "a");
    assert_eq!((a.verts.len(), a.faces.len()), (48, 38));
    // Blender: sides 0, bottom 1, their copies 1 and 2, the rim 2 (0 + 2).
    let mut mats: Vec<(usize, u16)> = a.faces.iter().map(|f| (f.verts.len(), f.mat_id)).collect();
    mats.sort_unstable();
    mats.dedup();
    assert_eq!(mats, vec![(4, 0), (4, 1), (4, 2), (12, 1), (12, 2)]);
    assert_eq!(nonzero(a, "crease_edge"), 36);
    let crease = marmor_core::attributes::edge_values(a, "crease_edge").expect("crease layer");
    let mut vals: Vec<f64> = crease.values().copied().filter(|&x| x > 0.0).map(|x| (x * 10.0).round() / 10.0).collect();
    vals.sort_by(f64::total_cmp);
    vals.dedup();
    assert_eq!(vals, vec![0.3, 0.6, 0.9]);
    for g in ["shell", "rim"] {
        let m = marmor_core::vgroups::members(a, g).unwrap_or_else(|| panic!("no group {g}"));
        assert_eq!(m.iter().filter(|&&x| x).count(), 24, "{g}");
    }
    // Every original edge of the cup is convex: Blender gives 24 edges weight 0.5.
    assert_eq!(nonzero(part(&s, "b"), "bevel_weight_edge"), 24);
    // The bottom corners: Angle Clamp lets them go further than the plain clamp (Blender 5.1).
    let (c, d) = (part(&s, "c"), part(&s, "d"));
    let lowest = |m: &PolyMesh| m.verts.iter().map(|v| v.z).fold(f64::INFINITY, f64::fmin);
    assert!((lowest(c) + 1.1306453).abs() < 1e-5, "angle clamp: {}", lowest(c));
    assert!((lowest(d) + 1.0845337).abs() < 1e-5, "clamp: {}", lowest(d));
}

#[test]
fn solidify_option_errors() {
    for (code, want) in [
        ("x = box() | solidify(0.1, crease_inner=2)", "crease_inner"),
        ("x = box() | solidify(0.1, bevel_convex=-3)", "bevel_convex"),
        ("x = box() | solidify(0.1, material_offset=0.5)", "whole number"),
        ("x = box() | solidify(0.1, shell_vgroup=\"a b\")", "shell_vgroup"),
    ] {
        let mut s = Scene::new();
        let e = eval_pipe(&mut s, code).expect_err(code);
        assert!(e.contains(want), "{code}: {e}");
    }
}
