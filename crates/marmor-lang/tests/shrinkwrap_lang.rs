//! `shrinkwrap(...)` and `conform(...)` in Marmor-Pipe.

use marmor_core::bvh::TriBvh;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_core::shrinkwrap::{shrinkwrap, subdivide_linear, ShrinkwrapOptions, WrapMode, MAX_WRAP_FACES};
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn assert_watertight(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.components == 1, "{inv:?}");
}

/// The lang op must reproduce the core op exactly, and the boss base must sit on the surface.
fn check_floater(target_src: &str) {
    let mut s = strict();
    let src = format!(
        "target = {target_src}\n\
         raw = cyl(0.3, 0.2, z0=1.1)\n\
         boss = raw | shrinkwrap(target, mode=\"project\", subdivs=3, falloff=0.05)\n"
    );
    let obs = eval_script(&mut s, Dialect::Pipe, &src).expect("eval");
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("shrinkwrap(project): verts="), "{}", obs.text);
    let (raw, target, boss) = (part(&s, "raw"), part(&s, "target"), part(&s, "boss"));
    assert_watertight(boss);

    let opts = ShrinkwrapOptions { subdivs: 3, falloff: 0.05, ..Default::default() };
    let (expect, _) = shrinkwrap(raw, target, &opts, 0).expect("core shrinkwrap");
    assert_eq!(expect.verts, boss.verts, "lang result matches the core op");

    let (pre, _) = subdivide_linear(raw, 3, MAX_WRAP_FACES, 0);
    let bvh = TriBvh::build(target);
    let base: Vec<usize> = (0..pre.verts.len()).filter(|&i| (pre.verts[i].z - 1.1).abs() < 1e-9).collect();
    assert!(base.len() > 100);
    for i in base {
        let d = bvh.surface_distance(boss.verts[i]).expect("faces");
        assert!(d < 1e-6, "base vertex {i} sits {d} off the surface");
    }
}

#[test]
fn boss_on_a_sphere() {
    check_floater("sphere(1)");
}

#[test]
fn boss_on_a_cylinder() {
    check_floater("cyl(1, 4, axis=x)");
}

#[test]
fn functional_form_modes_and_dir_spellings() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
ball = sphere(1)
raw = cyl(0.3, 0.2, z0=1.1)
near = shrinkwrap(raw, ball, "nearest", subdivs=2, falloff=0.05)
axis = raw | shrinkwrap(target=ball, dir="-z", subdivs=2, falloff=0.05)
vec = raw | shrinkwrap(ball, dir=(0, 0, -2), subdivs=2, falloff=0.05)
badge = box(0.6, 0.3, 0.04, z0=1.2) | shrinkwrap(ball, mode="drape", subdivs=3, offset=0.001)
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    assert_eq!(part(&s, "axis").verts, part(&s, "vec").verts, "\"-z\" and (0,0,-2) are the same direction");
    let opts = ShrinkwrapOptions { mode: WrapMode::Nearest, subdivs: 2, falloff: 0.05, ..Default::default() };
    let (expect, _) = shrinkwrap(part(&s, "raw"), part(&s, "ball"), &opts, 0).expect("core");
    assert_eq!(expect.verts, part(&s, "near").verts);
    let badge = part(&s, "badge");
    assert_watertight(badge);
    assert!(badge.aabb().size().z > 0.08, "drape bends the badge: {:?}", badge.aabb());
}

#[test]
fn conform_slides_onto_any_shape() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
ball = sphere(1)
cap = cyl(0.3, 0.2, z0=3) | conform(ball)
side = box(0.2, 0.2, 0.2) | move(4, 0, 0) | conform(ball, dir="-x", gap=0.01)
fn_form = conform(box(0.2, 0.2, 0.2, z0=-3), ball, dir=(0, 0, 1))
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    assert!((part(&s, "cap").aabb().min.z - 1.0).abs() < 1e-9, "cap rests on the pole");
    assert!((part(&s, "side").aabb().min.x - 1.01).abs() < 1e-9, "side stops 0.01 short of the equator");
    assert!((part(&s, "fn_form").aabb().max.z + 1.0).abs() < 1e-9, "pushed up against the south pole");
}

#[test]
fn errors_and_warnings_are_reported() {
    for (src, needle) in [
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=1.1) | shrinkwrap(b, mode=\"wrap\")", "unknown shrinkwrap mode 'wrap'"),
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=1.1) | shrinkwrap(b, dir=\"up\")", "unknown dir 'up'"),
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=1.1) | shrinkwrap(b, falof=0.1)", "did you mean 'falloff'"),
        // mode="project": the default is Blender's nearest surface point since 2026-12-12.
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=1.1) | shrinkwrap(b, mode=\"project\", dir=\"-z\")", "collapsed flat"),
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=1.1) | shrinkwrap(b, subdivs=1.5)", "whole numbers"),
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=1.1) | shrinkwrap()", "missing target"),
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=1.1) | conform(b, dir=\"normal\")", "unknown dir 'normal'"),
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=1.1) | move(5, 0, 0) | conform(b)", "never touches"),
        ("b = sphere(1)\nc = cyl(0.3, 0.2, z0=1.1) | shrinkwrap(b, \"project\", 3)", "at most 2 positional"),
    ] {
        let err = eval_script(&mut strict(), Dialect::Pipe, src).expect_err(src);
        assert!(err.contains(needle), "{src}\n{err}");
    }
    let err = eval_script(&mut strict(), Dialect::Pipe, "b = sphere(1)\nc = box(1,1,0.1) | shrinkwrap(b, mode=\"x\")")
        .expect_err("usage hint");
    assert!(err.contains("(usage: shrinkwrap(part"), "{err}");

    // A plate wider than the ball: its corners miss and the agent is told.
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, "b = sphere(1)\np = box(3, 3, 0.05, z0=1.2) | shrinkwrap(b, mode=\"drape\", subdivs=2)")
        .expect("eval");
    assert!(obs.warnings.iter().any(|w| w.contains("vertices missed the target and stayed put")), "{:?}", obs.warnings);
}
