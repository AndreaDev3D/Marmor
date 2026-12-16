//! Blender's shading defaults: a new part is auto smoothed at Blender's Shade Auto Smooth angle
//! (30 degrees), `smooth()` is Shade Smooth (every edge smooth, marked sharp edges kept),
//! `smooth(angle)` / `smooth(by_angle=true)` is Shade Smooth by Angle and `flat()` is Shade Flat.

use marmor_core::mesh::{PolyMesh, DEFAULT_SMOOTH_ANGLE_DEG};
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval: {e}"));
    assert!(obs.ok, "{}", obs.text);
    let text = obs.text;
    (s, text)
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

/// Distinct corner normals around each vertex, summed over the part.
fn fans(m: &PolyMesh) -> usize {
    let n = m.compute_corner_normals();
    let mut per_vert: Vec<Vec<[i64; 3]>> = vec![Vec::new(); m.verts.len()];
    for (f, ns) in m.faces.iter().zip(&n) {
        for (&v, c) in f.verts.iter().zip(ns) {
            let k = [(c.x * 1e6).round() as i64, (c.y * 1e6).round() as i64, (c.z * 1e6).round() as i64];
            if !per_vert[v].contains(&k) {
                per_vert[v].push(k);
            }
        }
    }
    per_vert.iter().map(Vec::len).sum()
}

#[test]
fn shading_operators_are_blenders() {
    let (s, text) = run("a = box(1,1,1)\nb = box(1,1,1) | smooth()\nc = box(1,1,1) | smooth(by_angle=true)\nd = box(1,1,1) | smooth(50)\ne = box(1,1,1) | flat()");
    assert_eq!(DEFAULT_SMOOTH_ANGLE_DEG, 30.0);
    assert_eq!(part(&s, "a").smooth_angle_deg, Some(30.0), "new parts: Shade Auto Smooth at 30");
    assert_eq!(part(&s, "b").smooth_angle_deg, Some(180.0), "smooth(): Shade Smooth");
    assert_eq!(part(&s, "c").smooth_angle_deg, Some(30.0), "smooth(by_angle=true): 30");
    assert_eq!(part(&s, "d").smooth_angle_deg, Some(50.0));
    assert_eq!(part(&s, "e").smooth_angle_deg, None, "flat(): Shade Flat");
    // Shade Smooth blends a box's corners into one normal per vertex; auto smooth keeps 3.
    assert_eq!(fans(part(&s, "b")), 8);
    assert_eq!(fans(part(&s, "a")), 24);
    assert!(text.contains("smooth(): Shade Smooth blends every edge"), "{text}");
}

#[test]
fn shade_smooth_hint_only_when_sharp_edges_would_blend() {
    // A sphere has no edge over 30 degrees, and marked edges stay sharp: no hint.
    let (_, text) = run("a = sphere(1) | smooth()\nb = box(1,1,1) | mark_sharp(angle=30) | smooth()");
    assert!(!text.contains("Shade Smooth blends"), "{text}");
    let (s, _) = run("b = box(1,1,1) | mark_sharp(angle=30) | smooth()");
    assert_eq!(fans(part(&s, "b")), 24, "marked sharp edges stay sharp under Shade Smooth");
}

#[test]
fn auto_smooth_splits_at_thirty_degrees() {
    // A 10-sided prism's sides meet at 36 degrees (sharp at 30 and at 35); an 11-sided one at
    // 32.7 degrees: sharp at Blender's 30, smooth at the old 35.
    let (s, _) = run("a = cyl(1, 2, segs=11)\nb = cyl(1, 2, segs=11) | smooth(35)\nc = cyl(1, 2, segs=13)");
    // 11 rim verts on each cap: cap + 2 sides when the sides are sharp, cap + 1 when smooth.
    assert_eq!(fans(part(&s, "a")), 22 * 3);
    assert_eq!(fans(part(&s, "b")), 22 * 2);
    assert_eq!(fans(part(&s, "c")), 26 * 2, "13 sides meet at 27.7 degrees: smooth");
}

#[test]
fn faces_meeting_at_exactly_the_angle_stay_smooth() {
    // A 12-sided prism's sides meet at exactly 30 degrees (Blender's rounding leaves 4 of the 12
    // side edges sharp); a three-segment bevel of a right angle steps by 30 degrees, also after
    // shell. Exactly the angle is not sharper than it, so all of them shade smooth.
    let (s, _) = run("a = cyl(1, 2, segs=12)\nb = cyl(1, 2, segs=12) | mark_sharp(angle=30)");
    assert_eq!(fans(part(&s, "a")), 24 * 2, "each rim vertex: its cap and one smooth side fan");
    assert_eq!(part(&s, "b").marks.sharp.len(), 24, "Set Sharpness by Angle marks only the rims");
    let (s, _) = run("e = box(2.4, 1.6, 1.0, z0=0) | bevel(vertical, 0.15, segs=3, harden_normals=false) | shell(0.15, open_top=true)");
    let (s35, _) = run("e = box(2.4, 1.6, 1.0, z0=0) | bevel(vertical, 0.15, segs=3, harden_normals=false) | shell(0.15, open_top=true) | smooth(35)");
    assert_eq!(fans(part(&s, "e")), fans(part(&s35, "e")), "the bevel bands shade as at 35 degrees");
}
