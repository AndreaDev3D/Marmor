//! `subdivide_edge_ring` against Blender 5.1 (`bmesh.ops.subdivide_edgering` on a 16-sided
//! cylinder of radius 1 and depth 2 with caps, cuts=3): interpolation linear / path / surface,
//! smoothness, profile shape and factor give the same rings (mean radius and height per ring)
//! and volume.

use marmor_core::fmath::Fmath;
use marmor_lang::{eval_script, Dialect};
use marmor_core::scene::Scene;
use std::collections::BTreeMap;

fn run(src: &str) -> marmor_core::PolyMesh {
    let mut sc = Scene::new();
    sc.strict_manifold = true;
    eval_script(&mut sc, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}: {e}"));
    (**sc.get_part("b").expect("part b")).clone()
}

/// (height, mean radius) per ring of vertices.
fn rings(m: &marmor_core::PolyMesh) -> Vec<(f64, f64)> {
    let mut by: BTreeMap<i64, Vec<f64>> = BTreeMap::new();
    for p in &m.verts {
        by.entry((p.z * 1e4).round() as i64).or_default().push(p.x.fhypot(p.y));
    }
    by.into_iter().map(|(z, r)| (z as f64 * 1e-4, r.iter().sum::<f64>() / r.len() as f64)).collect()
}

fn check(opts: &str, vol: f64, want: &[(f64, f64)]) {
    let m = run(&format!("b = cyl(1, 2, segs=16) | subdivide_edge_ring(\"ring((1,0,0))\", cuts=3, {opts})"));
    let got = rings(&m);
    assert!((m.signed_volume() - vol).abs() < 2e-3, "{opts}: volume {} (Blender {vol})", m.signed_volume());
    assert_eq!(got.len(), want.len(), "{opts}: {got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!((g.0 - w.0).abs() < 2e-4 && (g.1 - w.1).abs() < 2e-4, "{opts}: ring {g:?}, Blender {w:?}");
    }
}

#[test]
fn surface_interpolation_pinches_like_blender() {
    // The QA case: Blender's surface mode follows the caps inward (volume 2.42), it does not bulge.
    check("interpolation=\"surface\", smoothness=1", 2.420562, &[(-1.0, 1.0), (-0.4220, 0.4793), (0.0, 0.3057), (0.4220, 0.4793), (1.0, 1.0)]);
    check("interpolation=\"surface\", smoothness=0.5", 3.7268, &[(-1.0, 1.0), (-0.5548, 0.7396), (0.0, 0.6529), (0.5548, 0.7396), (1.0, 1.0)]);
    check("interpolation=\"surface\", smoothness=-1", 15.5561, &[(-1.0, 1.0), (-0.9529, 1.5207), (0.0, 1.6943), (0.9529, 1.5207), (1.0, 1.0)]);
    check(
        "interpolation=\"surface\", smoothness=1, factor=0.5",
        3.0677,
        &[(-1.0, 1.0), (-0.4084, 0.5991), (0.0, 0.4586), (0.4084, 0.5991), (1.0, 1.0)],
    );
    check(
        "interpolation=\"surface\", smoothness=1, factor=0.5, profile=\"sphere\"",
        3.4610,
        &[(-1.0, 1.0), (-0.3984, 0.6868), (0.0, 0.4586), (0.3984, 0.6868), (1.0, 1.0)],
    );
}

#[test]
fn path_and_linear_profile_like_blender() {
    check("interpolation=\"path\", smoothness=1", 6.1229, &[(-1.0, 1.0), (-0.4766, 1.0), (0.0, 1.0), (0.4766, 1.0), (1.0, 1.0)]);
    check("interpolation=\"path\", smoothness=0", 6.1229, &[(-1.0, 1.0), (-0.6875, 1.0), (0.0, 1.0), (0.6875, 1.0), (1.0, 1.0)]);
    check("interpolation=\"linear\", factor=0.5", 9.6946, &[(-1.0, 1.0), (-0.5, 1.25), (0.0, 1.5), (0.5, 1.25), (1.0, 1.0)]);
    check("interpolation=\"linear\", factor=-0.5", 3.5717, &[(-1.0, 1.0), (-0.5, 0.75), (0.0, 0.5), (0.5, 0.75), (1.0, 1.0)]);
    check("interpolation=\"linear\", factor=1, profile=\"sphere\"", 17.9220, &[(-1.0, 1.0), (-0.5, 1.8660), (0.0, 2.0), (0.5, 1.8660), (1.0, 1.0)]);
    check("interpolation=\"linear\", factor=1, profile=\"linear\"", 14.2868, &[(-1.0, 1.0), (-0.5, 1.5), (0.0, 2.0), (0.5, 1.5), (1.0, 1.0)]);
}

/// No options: Blender's Subdivide Edge Ring defaults (10 cuts, Path, smoothness 1), measured with
/// `bpy.ops.mesh.subdivide_edgering()` on the cylinder's 16 side edges
/// (handover\\hard\\r5\\bl_ring_default.py): 192 V, volume 6.122934.
#[test]
fn defaults_are_blenders() {
    let m = run("b = cyl(1, 2, segs=16) | subdivide_edge_ring(\"ring((1,0,0))\")");
    assert_eq!(m.verts.len(), 192);
    assert!((m.signed_volume() - 6.122934).abs() < 2e-3, "{}", m.signed_volume());
    let want = [
        (-1.0, 1.0), (-0.8013, 1.0), (-0.6127, 1.0), (-0.432, 1.0), (-0.2569, 1.0), (-0.0853, 1.0),
        (0.0853, 1.0), (0.2569, 1.0), (0.432, 1.0), (0.6127, 1.0), (0.8013, 1.0), (1.0, 1.0),
    ];
    let got = rings(&m);
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (g, w) in got.iter().zip(&want) {
        assert!((g.0 - w.0).abs() < 2e-4 && (g.1 - w.1).abs() < 2e-4, "ring {g:?}, Blender {w:?}");
    }
}

#[test]
fn surface_on_a_cone_and_a_middle_band() {
    let m = run("b = cone(1, 0.5, 2, segs=16) | subdivide_edge_ring(\"ring((0.75,0,0))\", cuts=3, interpolation=\"surface\")");
    assert!((m.signed_volume() - 1.0435).abs() < 2e-3, "{}", m.signed_volume());
    let want = [(-1.0, 1.0), (-0.4803, 0.3559), (-0.0859, 0.0391), (0.3515, 0.0778), (1.0, 0.5)];
    for (g, w) in rings(&m).iter().zip(&want) {
        assert!((g.0 - w.0).abs() < 2e-4 && (g.1 - w.1).abs() < 2e-4, "cone ring {g:?}, Blender {w:?}");
    }
    // A band between two other bands: the surface handles run along the side (Blender: 0.1588).
    let m = run("b = cyl(1, 2, segs=16) | subdivide_edge_ring(\"ring((1,0,0))\", cuts=2, interpolation=\"linear\") | subdivide_edge_ring(\"ring((1,0,0))\", cuts=3, interpolation=\"surface\")");
    let z: Vec<f64> = rings(&m).iter().map(|r| r.0).collect();
    assert!(z.iter().any(|&z| (z + 0.1588).abs() < 3e-4), "{z:?}");
}

#[test]
fn old_smoothness_bulge_is_now_factor() {
    let mut sc = Scene::new();
    let e = eval_script(&mut sc, Dialect::Pipe, "b = cyl(1, 2) | subdivide_edge_ring(\"ring((1,0,0))\", interpolation=\"linear\", smoothness=1)").unwrap_err();
    assert!(e.contains("factor="), "{e}");
}

/// Blender 5.1's loop and ring Delimit switches (`select_edge_loop_multi` /
/// `select_edge_ring_multi`, measured): selected edge counts per switch set on an open 4 x 4
/// grid, the same grid without its +x+y corner quad, the grid with two border quads dissolved
/// into a hexagon, and an 8-sided capped cylinder.
#[test]
fn loop_and_ring_delimit_switches_like_blender() {
    let mut sc = Scene::new();
    eval_script(
        &mut sc,
        Dialect::Pipe,
        "g = grid(2,2,4,4)\nl = g | delete(\"x>0.5 and y>0.5\")\nn = g | dissolve(faces=\"y<-0.5 and x>-0.5 and x<0.5\")\nc = cyl(1, 2, 8)",
    )
    .expect("eval");
    let count = |part: &str, sel: &str| -> usize {
        let m = sc.get_part(part).expect("part");
        marmor_core::selector::EdgeSelector::parse_simple(sel).unwrap_or_else(|e| panic!("{sel}: {e}")).select(m).len()
    };
    for (part, seed, delimit, want) in [
        ("g", "(0.25,-1,0)", None, 4),
        ("g", "(0.25,-1,0)", Some("none"), 16),
        ("g", "(0.25,-1,0)", Some("inner_corners"), 16),
        ("l", "(-0.25,1,0)", None, 3),
        ("l", "(-0.25,1,0)", Some("none"), 16),
        ("l", "(-0.25,1,0)", Some("inner_corners"), 16),
        ("l", "(-0.25,1,0)", Some("inner_corners+outer_corners"), 3),
        ("l", "(0.25,0.5,0)", Some("none"), 3),
        ("n", "(-0.75,-1,0)", None, 1),
        ("n", "(-0.75,-1,0)", Some("none"), 16),
        ("n", "(-0.75,-1,0)", Some("ngons"), 14),
        ("n", "(-0.75,-1,0)", Some("outer_corners"), 4),
        ("n", "(0.25,-1,0)", None, 2),
        ("n", "(0.25,-1,0)", Some("none"), 16),
        ("n", "(0.25,-1,0)", Some("ngons"), 2),
        ("n", "(0.25,-1,0)", Some("outer_corners"), 4),
    ] {
        let sel = match delimit {
            None => format!("loop({seed})"),
            Some(d) => format!("loop({seed}, delimit=\"{d}\")"),
        };
        assert_eq!(count(part, &sel), want, "{part}: {sel}");
    }
    // Ring from a top rim edge: N-Gons (default) stops at the caps; without it the ring crosses
    // the 8-sided cap to the far side.
    let c = sc.get_part("c").expect("c");
    let top = c.verts.iter().filter(|p| p.z > 0.99).copied().collect::<Vec<_>>();
    let mid = (top[0] + top[1]) * 0.5;
    let seed = format!("({},{},{})", mid.x, mid.y, mid.z);
    assert_eq!(count("c", &format!("ring({seed})")), 2);
    assert_eq!(count("c", &format!("ring({seed}, delimit=\"ngons\")")), 2);
    assert_eq!(count("c", &format!("ring({seed}, delimit=\"none\")")), 4);
}

fn faces_of(m: &marmor_core::PolyMesh, sel: &str) -> Vec<usize> {
    marmor_core::selector::FaceSelector::parse_simple(sel).unwrap_or_else(|e| panic!("{sel}: {e}")).select(m)
}

fn part(src: &str) -> marmor_core::PolyMesh {
    let mut sc = Scene::new();
    eval_script(&mut sc, Dialect::Pipe, &format!("m = {src}")).unwrap_or_else(|e| panic!("{src}: {e}"));
    (**sc.get_part("m").expect("part m")).clone()
}

#[test]
fn similar_region_like_blender() {
    // Blender 5.1 `mesh.select_similar_region` on the same parts (exported from Marmor, loaded
    // with the same face order, faces selected through bmesh): faces selected before and after.
    let m = part(
        "join(box(1,1,1), box(1,1,1) | move(3,0,0), box(1,1,1) | move(6,0,0), cyl(0.5, 1, 8) | move(9,0,0), \
         grid(2,2,2,2) | move(0,4,0), grid(2,2,2,2) | move(3,4,0), grid(3,3,3,3) | move(7,4,0), sphere(1) | move(0,8,0), \
         sphere(1) | move(3,8,0))",
    );
    assert_eq!(m.faces.len(), 1069);
    type Case = (&'static str, &'static str, usize, usize, &'static [usize]);
    let cases: [Case; 6] = [
        ("cube_all", "in_box((-0.6,-0.6,-1),(0.6,0.6,1))", 6, 18, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17]),
        ("cube_two", "in_box((-0.6,-0.6,0.4),(0.6,0.6,1)) or in_box((0.4,-0.6,-1),(0.6,0.6,1))", 2, 2, &[2, 5]),
        ("cube_five", "in_box((-0.6,-0.6,-0.4),(0.6,0.6,1))", 5, 5, &[0, 1, 2, 3, 5]),
        ("grid2_two", "in_box((-1.1,2.9,-1),(1.1,4,1))", 2, 2, &[28, 29]),
        ("sph_cap", "in_box((-1.1,7,0.8),(1.1,9.1,2))", 96, 384, &[]),
        ("sph_band", "in_box((0,8,-0.15),(1.1,9.1,0.15))", 16, 16, &[293, 294, 295, 296, 297, 298, 299, 300, 325, 326, 327, 328, 329, 330, 331, 332]),
    ];
    for (name, sel, before, after, faces) in cases {
        assert_eq!(faces_of(&m, sel).len(), before, "{name}: selection before");
        let got = faces_of(&m, &format!("similar_region({sel})"));
        assert_eq!(got.len(), after, "{name} (Blender {after})");
        if !faces.is_empty() {
            assert_eq!(got, faces, "{name}");
        }
    }
    // A whole 2x2 grid: Blender 271 faces, Marmor the same plus face 36. Overlapping 2x2 blocks of
    // the 3x3 grid are claimed in edge order, and Blender's edge order is its edge hash.
    let grid = faces_of(&m, "similar_region(in_box((-1.1,2.9,-1),(1.1,5.1,1)))");
    assert_eq!(grid.len(), 272);
    assert!(grid.contains(&36) && grid.iter().all(|&f| f != 44), "{grid:?}");
    // One face: Blender reports "No face regions selected" and keeps the selection.
    assert_eq!(faces_of(&m, "similar_region(nearest((0,0,0.5)))").len(), 1);
    // A closed cube or a 2x2 grid next to other shapes (Blender's counts after).
    let cube = "in_box((-0.6,-0.6,-0.6),(0.6,0.6,0.6))";
    let g2 = "in_box((-1.1,-1.1,-0.1),(1.1,1.1,0.1))";
    for (src, sel, want) in [
        ("join(box(1,1,1), sphere(1) | move(3,0,0))", cube, 6),
        ("join(box(1,1,1), grid(3,3,3,3) | move(3,0,0))", cube, 6),
        ("join(box(1,1,1), cyl(0.5, 1, 8) | move(3,0,0))", cube, 6),
        ("join(box(1,1,1), box(1,1,1) | move(3,0,0))", cube, 12),
        ("join(box(1,1,1), torus(1, 0.25) | move(4,0,0))", cube, 6),
        ("join(box(1,1,1), icosphere(1) | move(4,0,0))", cube, 6),
        ("join(grid(2,2,2,2), grid(2,2,2,2) | move(3,0,0), grid(3,3,3,3) | move(7,0,0))", "in_box((-1.1,-1.1,-1),(1.1,1.1,1))", 16),
        ("join(grid(2,2,2,2), sphere(1) | move(3,0,0))", g2, 132),
        ("join(grid(2,2,2,2), cyl(0.5,1,8) | move(3,0,0))", g2, 4),
    ] {
        let p = part(src);
        assert_eq!(faces_of(&p, &format!("similar_region({sel})")).len(), want, "{src}");
    }
}
