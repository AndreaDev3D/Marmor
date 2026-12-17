//! The part origin (Blender's object origin, 2026-12-15): (0,0,0) for a new part, set by a
//! primitive's at= / center= / z0=, carried by move / rot / scale and by the placements that slide
//! the whole part, kept by every other op (geometry edits, booleans, join, array, mirror) and by
//! separate(); both dialects and the session (checkpoints, rollback, undo, later evals) keep it.
//! Simple Deform, Wave, Cast, Displace (local), Normal Edit and Vertex Weight Proximity work about
//! it, and say so in a note only when it is not (0,0,0).

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn scene(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = false;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n{e}"));
    assert!(obs.ok, "{src}\n{}", obs.text);
    s
}

fn origin(s: &Scene, name: &str) -> Vec3 {
    s.get_part(name).unwrap_or_else(|e| panic!("{name}: {e}")).origin
}

fn near(a: Vec3, b: (f64, f64, f64), what: &str) {
    let b = Vec3::new(b.0, b.1, b.2);
    assert!((a - b).len() < 1e-9, "{what}: origin {a:?}, expected {b:?}");
}

#[test]
fn object_moves_carry_the_origin_and_edits_keep_it() {
    let s = scene(
        r#"
a = box() | move(1, 2, 3)
b = box() | move(1, 0, 0) | rot(0, 0, 90)
c = box() | scale(2) | move(1, 0, 0) | scale(3)
d = box(at=(2, 0, 0))
e = box(z0=0)
f = cyl(at=[(1, 0, 0), (5, 0, 0)])
g = box() | move(1, 0, 0) | bevel(0.1) | subdivide(1) | cut(cyl(0.3, 3)) | transform(verts="all", move=(5, 0, 0))
h = box() | move(1, 0, 0) | add(box() | move(9, 9, 9))
i = box() | move(0, 0, 1) | array(3, (3, 0, 0)) | mirror("x")
j = box() | move(0, 0, 1) | align("z", "min", 5)
k = box() | move(1, 0, 0) | join(box() | move(5, 0, 0))
l = box() | move(1, 0, 0) | smooth_verts(0.5, 2) | deform("twist") | wave()
m = box()
"#,
    );
    near(origin(&s, "a"), (1.0, 2.0, 3.0), "move");
    near(origin(&s, "b"), (0.0, 1.0, 0.0), "rot about the world origin moves the origin's position");
    near(origin(&s, "c"), (3.0, 0.0, 0.0), "scale");
    near(origin(&s, "d"), (2.0, 0.0, 0.0), "at=");
    near(origin(&s, "e"), (0.0, 0.0, 1.0), "z0=");
    near(origin(&s, "f"), (1.0, 0.0, 0.0), "several at= points: the first");
    near(origin(&s, "g"), (1.0, 0.0, 0.0), "geometry edits and cut keep it");
    near(origin(&s, "h"), (1.0, 0.0, 0.0), "add keeps the first operand's");
    near(origin(&s, "i"), (0.0, 0.0, 1.0), "array and mirror keep it");
    near(origin(&s, "j"), (0.0, 0.0, 6.0), "align slides it with the part");
    near(origin(&s, "k"), (1.0, 0.0, 0.0), "join keeps the first part's");
    near(origin(&s, "l"), (1.0, 0.0, 0.0), "deformers keep it");
    near(origin(&s, "m"), (0.0, 0.0, 0.0), "a new part");
}

#[test]
fn separate_keeps_the_origin_for_every_new_part() {
    let s = scene(
        r#"
s = box() | array(2, (3, 0, 0)) | move(0, 1, 0)
separate("s")
t = box() | subdivide(1) | move(0, 0, 2)
separate("t", by="selection", faces="top", prefix="t_top")
"#,
    );
    for n in ["s_1", "s_2", "t_top"] {
        let want = if n == "t_top" { (0.0, 0.0, 2.0) } else { (0.0, 1.0, 0.0) };
        near(origin(&s, n), want, n);
    }
    near(origin(&s, "t"), (0.0, 0.0, 2.0), "t");
}

#[test]
fn compact_dialect_keeps_the_origin() {
    let mut s = Scene::new();
    s.strict_manifold = false;
    eval_script(&mut s, Dialect::Compact, "new a box 2 2 2 @ 1 0 0\nmov a 0 2 0\nadd a box 1 1 1 @ 5 5 5\nbev a all 0.1\nz0 a 0").unwrap();
    // @ (1,0,0), mov (0,2,0), add and bevel keep it, z0 lifts the bottom from -1 to 0.
    near(origin(&s, "a"), (1.0, 2.0, 1.0), "compact");
    // The pipe dialect in the same session works about it.
    let obs = eval_script(&mut s, Dialect::Pipe, "b = a | deform(\"twist\")").unwrap();
    assert!(obs.text.contains("deform: about the part origin (1.0000, 2.0000, 1.0000)"), "{}", obs.text);
    near(origin(&s, "b"), (1.0, 2.0, 1.0), "pipe after compact");
}

#[test]
fn the_session_keeps_the_origin() {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, "a = box() | move(2, 0, 0)").unwrap();
    s.checkpoint("v1");
    eval_script(&mut s, Dialect::Pipe, "a = a | move(1, 0, 0)").unwrap();
    near(origin(&s, "a"), (3.0, 0.0, 0.0), "a later eval reads the stored part");
    s.rollback("v1").unwrap();
    near(origin(&s, "a"), (2.0, 0.0, 0.0), "rollback");
    eval_script(&mut s, Dialect::Pipe, "a = a | rot(0, 0, 180)").unwrap();
    near(origin(&s, "a"), (-2.0, 0.0, 0.0), "rot");
    s.undo().unwrap();
    near(origin(&s, "a"), (2.0, 0.0, 0.0), "undo");
}

#[test]
fn origin_note_only_when_used_and_not_zero() {
    let mut s = Scene::new();
    let o = eval_script(&mut s, Dialect::Pipe, "a = box() | deform(\"twist\")\nb = box() | move(1, 0, 0) | bevel(0.1)").unwrap();
    assert!(!o.text.contains("part origin"), "{}", o.text);
    let o = eval_script(&mut s, Dialect::Pipe, "c = box() | move(1, 0, 0) | deform(\"twist\", origin=(0, 0, 0))\nd = box() | move(1, 0, 0) | cast(center=(0, 0, 0))").unwrap();
    assert!(!o.text.contains("part origin"), "overridden: {}", o.text);
    let o = eval_script(&mut s, Dialect::Pipe, "e = box() | subdivide(2) | move(1, 0, 0) | cast()\nf = sphere() | move(0, 1, 0) | wave()").unwrap();
    assert!(o.text.contains("cast: about the part origin (1.0000, 0.0000, 0.0000)"), "{}", o.text);
    assert!(o.text.contains("wave: about the part origin (0.0000, 1.0000, 0.0000)"), "{}", o.text);
}

/// Blender 5.1 on moved objects (location set, then the modifier, applied; world coordinates):
/// the bounding box and three vertices of each result. Before the part origin these were 0.33
/// (twist), 0.49 (wave), 0.89 (cast) and 0.5 (displace) off.
#[test]
fn modifiers_on_moved_parts_match_blender() {
    type P = (f64, f64, f64);
    let cases: [(&str, P, P, [P; 3]); 4] = [
        (
            // Cube, subdivided once, array (3,0,0), location (0,2,1), Simple Deform defaults.
            "a = box() | subdivide(1) | array(2, (3, 0, 0)) | move(0, 2, 1) | deform(\"twist\")",
            (-1.0, 0.603198, -0.396802),
            (4.0, 3.396802, 2.396802),
            [(4.0, 2.221232, 2.396802), (4.0, 1.778768, -0.396802), (-1.0, 1.168746, 2.144123)],
        ),
        (
            // UV sphere at (2,1,0), its vertices moved (0.5,0,0) in edit mode, Wave defaults.
            "a = sphere() | move(2, 1, 0) | transform(verts=\"all\", move=(0.5, 0, 0)) | wave()",
            (1.500001, 0.000001, -0.723891),
            (3.5, 2.0, 1.47424),
            [(2.30491, 1.0, 1.47424), (2.882683, 1.0, -0.723891), (3.0, 1.5, 0.795711)],
        ),
        (
            // Cube subdivided twice, array (3,0,0), location (0,1,0), Cast defaults.
            "a = box() | subdivide(2) | array(2, (3, 0, 0)) | move(0, 1, 0) | cast()",
            (-1.62926, -0.62926, -1.62926),
            (3.12926, 2.62926, 1.62926),
            [(0.0, 1.0, 1.62926), (0.0, 1.0, -1.62926), (3.064677, 1.766169, 0.766169)],
        ),
        (
            // 17x17 grid at (1,1,0), vertices moved (0.5,0,0), Blend texture, Local coordinates.
            "a = grid(2, 2, nx=16) | move(1, 1, 0) | transform(verts=\"all\", move=(0.5, 0, 0)) | displace(1, \"blend\", direction=\"z\")",
            (0.5, 0.0, -0.25),
            (2.5, 2.0, 0.75),
            [(2.5, 0.0, 0.75), (0.5, 0.0, -0.25), (2.5, 2.0, 0.75)],
        ),
    ];
    for (src, lo, hi, pts) in cases {
        let s = scene(src);
        let m = s.get_part("a").expect("part a");
        let bb = m.aabb();
        for (got, want, what) in [(bb.min, lo, "min"), (bb.max, hi, "max")] {
            let want = Vec3::new(want.0, want.1, want.2);
            assert!((got - want).len() < 2e-5, "{src}: bbox {what} {got:?}, Blender {want:?}");
        }
        for p in pts {
            let p = Vec3::new(p.0, p.1, p.2);
            let d = m.verts.iter().map(|v| (*v - p).len()).fold(f64::INFINITY, f64::fmin);
            assert!(d < 2e-5, "{src}: Blender's vertex {p:?} is {d} from the nearest Marmor vertex");
        }
    }
}

/// Vertex Weight Proximity between moved parts (handover\hard\r5\m2\bl_prox_moved.py): a 2-cube
/// at (2,0,0), the target a 1-cube at (5,1,0) whose vertices sit 3 above it, min 0, max 10.
/// Object Distance is between the origins (sqrt(10) / 10 on every vertex); Geometry Distance to
/// the target's vertices does not depend on the origins.
#[test]
fn proximity_between_moved_parts_matches_blender() {
    let s = scene(
        "b = box() | move(2, 0, 0) | vgroup(\"p\", 1)\n\
         t = box(1) | move(5, 1, 0) | transform(verts=\"all\", move=(0, 0, 3))\n\
         po = b | vweight_proximity(\"p\", target=t, min=0, max=10)\n\
         pg = b | vweight_proximity(\"p\", target=t, mode=\"geometry\", min=0, max=10)",
    );
    let po = marmor_core::attributes::point_weights(s.get_part("po").unwrap(), "p").unwrap();
    assert!(po.iter().all(|w| (w - 0.316228).abs() < 1e-6), "{po:?}");
    // Blender's geometry weights by vertex position.
    let bl = [
        ((1.0, -1.0, -1.0), 0.517204),
        ((1.0, -1.0, 1.0), 0.409268),
        ((1.0, 1.0, -1.0), 0.497494),
        ((1.0, 1.0, 1.0), 0.384057),
        ((3.0, -1.0, -1.0), 0.409268),
        ((3.0, -1.0, 1.0), 0.259808),
        ((3.0, 1.0, -1.0), 0.384057),
        ((3.0, 1.0, 1.0), 0.217945),
    ];
    let pg_m = s.get_part("pg").unwrap();
    let pg = marmor_core::attributes::point_weights(pg_m, "p").unwrap();
    for ((x, y, z), want) in bl {
        let i = pg_m.verts.iter().position(|v| (*v - Vec3::new(x, y, z)).len() < 1e-9).expect("vertex");
        assert!((pg[i] - want).abs() < 1e-6, "geometry v({x},{y},{z}) {} vs Blender {want}", pg[i]);
    }
}
