//! Bevel shading options: `harden_normals=true` (custom normals: the faces beside the bevel stay
//! flat and the band starts from their normal) and `mark_sharp=true` (the band's borders marked
//! sharp), as Blender's Bevel offers them.
//!
//! Hardened normals inside the band follow Blender's Harden Normals: on a bevelled box a band
//! point takes the sum of the band faces there (45 degrees across a 2-segment band, also where
//! the band meets a corner patch) and a corner patch's middle point the point's own normal. They
//! once averaged every new face at the point by area, so the band's middle row tilted towards the
//! corner patch at its ends (1.42 deg off Blender; QA r4, with `weighted_normal` after it).

use marmor_core::fmath::Fmath;
use marmor_core::marks::{custom_normals_world, edge_marks, EdgeMark};
use marmor_core::math::Vec3;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    s
}

#[test]
fn harden_normals_keeps_the_faces_beside_the_bevel_flat() {
    let s = run("b = box(2,2,1) | bevel(\"sharp and z>0.4\", 0.1, segs=3, harden_normals=true)\nc = box(2,2,1) | bevel(\"sharp and z>0.4\", 0.1, segs=3, harden_normals=false)\nd = box(2,2,1) | bevel(\"sharp and z>0.4\", 0.1, segs=3)\nf = box(2,2,1) | flat() | bevel(\"sharp and z>0.4\", 0.1, segs=3)");
    let b = s.get_part("b").unwrap();
    let n = custom_normals_world(b).expect("custom normals");
    let mut checked = 0;
    for (fi, f) in b.faces.iter().enumerate() {
        let is_band = f.has_tag("bevel") || f.has_tag("bevel_corner");
        for (ci, &v) in f.verts.iter().enumerate() {
            let p = b.verts[v];
            // On the top face's border (z = 0.5, inside the bevel's reach): straight up, on band
            // and top faces alike.
            if (p.z - 0.5).abs() < 1e-9 && (is_band || f.has_tag("top")) {
                assert!(n[fi][ci].dot(Vec3::new(0.0, 0.0, 1.0)) > 0.9999, "corner {fi}/{ci} at {p:?}: {:?}", n[fi][ci]);
                checked += 1;
            }
        }
    }
    assert!(checked > 0);
    // harden_normals=false (Blender's default): no custom normals.
    assert!(custom_normals_world(s.get_part("c").unwrap()).is_none());
    // Marmor's default hardens on a smooth-shaded part (the same normals as asking for it), not
    // on a flat-shaded one.
    assert_eq!(custom_normals_world(s.get_part("d").unwrap()), custom_normals_world(b));
    assert!(custom_normals_world(s.get_part("f").unwrap()).is_none());
}

#[test]
fn mark_sharp_marks_the_band_borders() {
    let s = run("b = box(2,2,1) | bevel(\"sharp and z>0.4\", 0.1, segs=2, mark_sharp=true)");
    let b = s.get_part("b").unwrap();
    let sharp = edge_marks(b, EdgeMark::Sharp);
    // Four edges bevelled: each band has two borders, plus the corner patches' borders.
    assert!(sharp.len() >= 8, "{} sharp edges", sharp.len());
    for &(a, c) in &sharp {
        let (p, q) = (b.verts[a], b.verts[c]);
        // Every marked edge lies on the top face (z = 0.5) or on a side face below the band.
        assert!(((p.z - 0.5).abs() < 1e-9 && (q.z - 0.5).abs() < 1e-9) || (p.z < 0.5 - 1e-9 && q.z < 0.5 - 1e-9), "{p:?} {q:?}");
    }
}

/// Blender 5.1's Bevel modifier with Harden Normals on the default cube (width 0.2, 2 segments,
/// flat or smooth) gives, within 0.008 deg (its custom-normal encoding): the old face's normal on
/// the band's border, the bisector of the two old faces inside a band (corner patch faces there
/// too), and the diagonal at a corner patch's middle point.
#[test]
fn hardened_band_normals_match_blenders_harden_normals() {
    for src in ["a = box() | bevel(\"all\", 0.2, segs=2)", "a = box() | flat() | bevel(\"all\", 0.2, segs=2, harden_normals=true)"] {
        let s = run(src);
        let m = s.get_part("a").expect("part a");
        let cn = m.compute_corner_normals();
        let sign = |x: f64, on: bool| if on { x.signum() } else { 0.0 };
        let mut worst = 0.0f64;
        for (fi, f) in m.faces.iter().enumerate() {
            for (ci, &v) in f.verts.iter().enumerate() {
                let p = m.verts[v];
                let border = [p.x, p.y, p.z].iter().any(|c| (c.abs() - 1.0).abs() < 1e-9);
                let want = if border {
                    Vec3::new(sign(p.x, (p.x.abs() - 1.0).abs() < 1e-9), sign(p.y, (p.y.abs() - 1.0).abs() < 1e-9), sign(p.z, (p.z.abs() - 1.0).abs() < 1e-9))
                } else {
                    Vec3::new(sign(p.x, p.x.abs() > 0.8 + 1e-9), sign(p.y, p.y.abs() > 0.8 + 1e-9), sign(p.z, p.z.abs() > 0.8 + 1e-9))
                }
                .normalized();
                worst = worst.fmax(cn[fi][ci].dot(want).clamp(-1.0, 1.0).facos().to_degrees());
            }
        }
        assert!(worst < 1e-4, "{src}: a corner normal is {worst:.6} deg off Blender's");
    }
}
