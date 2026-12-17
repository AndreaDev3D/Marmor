//! Blender 5.1's grid vertex mesh (`adj_vmesh`: cube corner, pipe, subdivided control mesh) and
//! its miters (outer sharp / patch / arc, inner sharp / arc, spread), corner by corner against
//! Blender's own output on the same parts.

use marmor_core::fmath::Fmath;
use marmor_core::mesh::PolyMesh;
use marmor_core::math::Vec3;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

const PYRAMID: &str = "convex_hull([(-1, -1, 0), (1, -1, 0), (1, 1, 0), (-1, 1, 0), (0, 0, 1.2)])";
const L: &str = "loft([(0,[(0,0),(2,0),(2,1),(1,1),(1,2),(0,2)]),(1,[(0,0),(2,0),(2,1),(1,1),(1,2),(0,2)])], exact=true)";

fn part(src: &str) -> PolyMesh {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    s.get_part("r").map(|m| (**m).clone()).expect("part r")
}

/// The part's vertices within `r` of `c` against Blender's: same count, every point within 2e-6.
fn corner(src: &str, c: (f64, f64, f64), r: f64, bl: &[(f64, f64, f64)]) {
    let m = part(src);
    let c = Vec3::new(c.0, c.1, c.2);
    let got: Vec<Vec3> = m.verts.iter().copied().filter(|p| (*p - c).len() < r).collect();
    let bl: Vec<Vec3> = bl.iter().map(|&(x, y, z)| Vec3::new(x, y, z)).collect();
    let one = |x: &[Vec3], y: &[Vec3]| x.iter().map(|p| y.iter().map(|q| (*p - *q).len()).fold(f64::INFINITY, f64::fmin)).fold(0.0, f64::fmax);
    let d = one(&got, &bl).fmax(one(&bl, &got));
    assert!(got.len() == bl.len() && d < 2e-6, "{src}: {} vs {} vertices, {d:.2e} off Blender", got.len(), bl.len());
}

#[test]
fn grid_corners_match_blender() {
    corner("r = box(2,2,2) | bevel(\"all\", 0.2, segs=3)", (1.0, 1.0, 1.0), 0.5, CUBE_S3);
    corner("r = box(2,2,2) | bevel(\"all\", 0.2, segs=5, profile=0.7)", (1.0, 1.0, 1.0), 0.5, CUBE_S5_P70);
    corner(&format!("r = {PYRAMID} | bevel(\"all\", 0.15, segs=3)"), (0.0, 0.0, 1.2), 0.375, PYRAMID_APEX_S3);
    corner(&format!("r = {PYRAMID} | bevel(\"all\", 0.15, segs=3, profile=0.7)"), (1.0, 1.0, 0.0), 0.375, PYRAMID_BASE_S3_P70);
    corner(&format!("r = {PYRAMID} | bevel(\"all\", 0.15)"), (0.0, 0.0, 1.2), 0.375, PYRAMID_S1);
    corner("r = box(2,2,2) | bevel(\"all\", 0.2, segs=3, affect=\"vertices\")", (1.0, 1.0, 1.0), 0.5, CUBE_VERTEX_S3);
    // One segment: the apex is a single polygon through Blender's four points (z = 0.986), as Blender's.
    let m = part(&format!("r = {PYRAMID} | bevel(\"all\", 0.15)"));
    assert!(m.faces.iter().any(|f| f.verts.len() == 4 && f.verts.iter().all(|&i| m.verts[i].z > 0.98)), "apex polygon");
}

#[test]
fn miters_match_blender() {
    corner(&format!("r = {L} | bevel(\"all\", 0.2, segs=2, angle=0, miter_outer=\"patch\", miter_inner=\"arc\")"), (1.0, 1.0, 1.0), 0.45, L_PATCH_ARC_S2);
    corner(&format!("r = {L} | bevel(\"all\", 0.2, segs=3, angle=0, miter_outer=\"arc\", miter_inner=\"arc\")"), (1.0, 1.0, 0.0), 0.45, L_ARC_ARC_S3);
    corner(&format!("r = {L} | bevel(\"all\", 0.2, segs=2, angle=0, miter_outer=\"patch\", miter_inner=\"arc\", spread=0.05)"), (1.0, 1.0, 1.0), 0.45, L_PATCH_SPREAD_S2);
    corner(&format!("r = {L} | bevel(\"z>0.9 and not vertical\", 0.2, segs=2, angle=0, miter_inner=\"arc\")"), (1.0, 1.0, 1.0), 0.45, L_TOP_ARC_S2);
}

#[test]
fn folding_miter_patches_are_refused() {
    // Blender's own arc patch at the top loop's concave corner turns its faces back on each other
    // at three segments (and with a spread at two): Marmor refuses with the reason.
    for kw in ["segs=3, miter_inner=\"arc\"", "segs=2, miter_inner=\"arc\", spread=0.05"] {
        let src = format!("r = {L} | bevel(\"z>0.9 and not vertical\", 0.2, angle=0, {kw})");
        let mut s = Scene::new();
        s.strict_manifold = true;
        let err = eval_script(&mut s, Dialect::Pipe, &src).err().unwrap_or_default();
        assert!(err.contains("miter's patch folds"), "{src}: {err}");
    }
    // Bad option values are refused by name.
    let mut s = Scene::new();
    let err = eval_script(&mut s, Dialect::Pipe, "r = box(2,2,2) | bevel(\"all\", 0.2, miter_inner=\"patch\")").err().unwrap_or_default();
    assert!(err.contains("miter_inner"), "{err}");
}

/// Blender 5.1, `box(2,2,2)`, width 0.2, 3 segments: the corner at (1, 1, 1). (12 vertices)
const CUBE_S3: &[(f64, f64, f64)] = &[
    (1.0000000, 0.8000000, 0.8000000), (0.8000000, 1.0000000, 0.8000000), (0.8000000, 0.8000000, 1.0000000),
    (0.9732807, 0.8998687, 0.8000000), (0.9732807, 0.8000000, 0.8998687), (0.9473264, 0.8956423, 0.8956423),
    (0.8000000, 0.9732807, 0.8998687), (0.8998687, 0.9732807, 0.8000000), (0.8956423, 0.9473264, 0.8956423),
    (0.8998687, 0.8000000, 0.9732807), (0.8000000, 0.8998687, 0.9732807), (0.8956423, 0.8956423, 0.9473264),
];

/// The same at 5 segments, profile 0.7. (27 vertices)
const CUBE_S5_P70: &[(f64, f64, f64)] = &[
    (1.0000000, 0.8000000, 0.8000000), (0.8000000, 1.0000000, 0.8000000), (0.8000000, 0.8000000, 1.0000000),
    (0.9991321, 0.8698488, 0.8000000), (0.9864531, 0.9383299, 0.8000000), (0.9991321, 0.8000000, 0.8698488),
    (0.9979814, 0.8725672, 0.8723512), (0.9841717, 0.9407245, 0.8722504), (0.9864530, 0.8000000, 0.9383299),
    (0.9840450, 0.8724341, 0.9409721), (0.9717945, 0.9359545, 0.9359546), (0.8000000, 0.9991321, 0.8698488),
    (0.8000000, 0.9864531, 0.9383299), (0.8698488, 0.9991321, 0.8000000), (0.8723512, 0.9979815, 0.8725672),
    (0.8722504, 0.9841717, 0.9407245), (0.9383299, 0.9864531, 0.8000000), (0.9409721, 0.9840451, 0.8724341),
    (0.9359546, 0.9717945, 0.9359545), (0.8698488, 0.8000000, 0.9991321), (0.9383299, 0.8000000, 0.9864530),
    (0.8000000, 0.8698488, 0.9991321), (0.8725672, 0.8723512, 0.9979814), (0.9407245, 0.8722504, 0.9841717),
    (0.8000000, 0.9383299, 0.9864531), (0.8724341, 0.9409721, 0.9840451), (0.9359545, 0.9359545, 0.9717945),
];

/// Blender 5.1, the pyramid, width 0.15, 3 segments: the four-edge apex. (16 vertices)
const PYRAMID_APEX_S3: &[(f64, f64, f64)] = &[
    (-0.1781048, 0.0000000, 0.9862742), (-0.0000000, -0.1781048, 0.9862742), (0.1781048, -0.0000000, 0.9862742),
    (0.0000000, 0.1781048, 0.9862742), (-0.1342074, -0.0693815, 1.0075110), (-0.1342074, 0.0693815, 1.0075110),
    (-0.0679480, 0.0000000, 1.0494263), (0.0693815, -0.1342074, 1.0075110), (-0.0693815, -0.1342074, 1.0075110),
    (-0.0000000, -0.0679480, 1.0494263), (0.1342074, 0.0693815, 1.0075110), (0.1342074, -0.0693815, 1.0075110),
    (0.0679480, -0.0000000, 1.0494263), (-0.0693815, 0.1342074, 1.0075110), (0.0693815, 0.1342074, 1.0075110),
    (0.0000000, 0.0679480, 1.0494263),
];

/// The pyramid at 3 segments, profile 0.7: the base corner at (1, 1, 0) (the general patch). (12 vertices)
const PYRAMID_BASE_S3_P70: &[(f64, f64, f64)] = &[
    (0.7258675, 0.9039723, 0.1152332), (0.9039723, 0.7258675, 0.1152332), (0.8500000, 0.8500000, 0.0000000),
    (0.7989014, 0.8680989, 0.1462003), (0.7667841, 0.9501400, 0.0472937), (0.8768163, 0.9369134, 0.0544434),
    (0.9501400, 0.7667841, 0.0472937), (0.8680989, 0.7989014, 0.1462003), (0.9369134, 0.8768163, 0.0544434),
    (0.8090836, 0.9317484, 0.0080268), (0.9317484, 0.8090835, 0.0080268), (0.9183395, 0.9183395, 0.0151383),
];

/// The pyramid at 1 segment: the apex is one polygon. (4 vertices)
const PYRAMID_S1: &[(f64, f64, f64)] = &[
    (-0.1781048, 0.0000000, 0.9862742), (-0.0000000, -0.1781048, 0.9862742), (0.1781048, -0.0000000, 0.9862742),
    (0.0000000, 0.1781048, 0.9862742),
];

/// Blender 5.1, `box(2,2,2)` vertex bevel 0.2, 3 segments: the corner at (1, 1, 1). (12 vertices)
const CUBE_VERTEX_S3: &[(f64, f64, f64)] = &[
    (1.0000000, 0.8000000, 1.0000000), (1.0000000, 1.0000000, 0.8000000), (0.8000000, 1.0000000, 1.0000000),
    (1.0000000, 0.8981649, 0.9703243), (0.9703243, 0.8981649, 1.0000000), (0.9765423, 0.9434586, 0.9765422),
    (0.9703243, 1.0000000, 0.8981649), (1.0000000, 0.9703243, 0.8981649), (0.9765422, 0.9765423, 0.9434586),
    (0.8981649, 0.9703243, 1.0000000), (0.8981649, 1.0000000, 0.9703243), (0.9434586, 0.9765422, 0.9765423),
];

/// Blender 5.1, the L prism, all edges 0.2, 2 segments, outer miter patch, inner arc: the corner at (1, 1, 1). (15 vertices)
const L_PATCH_ARC_S2: &[(f64, f64, f64)] = &[
    (1.3000001, 1.0000000, 0.8000000), (1.2000000, 1.0000000, 0.7000000), (1.0000000, 1.2000000, 0.7000000),
    (1.0000000, 1.3000001, 0.8000000), (0.8000000, 1.3000001, 1.0000000), (0.8000000, 0.8000000, 1.0000000),
    (1.3000001, 0.8000000, 1.0000000), (1.2292893, 1.0000000, 0.7707107), (1.0296264, 1.0296265, 0.9285776),
    (1.0585786, 1.0585786, 0.7000000), (1.0000000, 1.2292893, 0.7707107), (0.9414213, 1.3000001, 0.9414213),
    (0.8000000, 1.0500001, 1.0000000), (1.0500001, 0.8000000, 1.0000000), (1.3000001, 0.9414213, 0.9414213),
];

/// The L prism at 3 segments, outer and inner arc: the corner at (1, 1, 0). (24 vertices)
const L_ARC_ARC_S3: &[(f64, f64, f64)] = &[
    (1.0000000, 1.3000001, 0.2000000), (1.0000000, 1.2000000, 0.3000000), (1.2000000, 1.0000000, 0.3000000),
    (1.3000001, 1.0000000, 0.2000000), (1.3000001, 0.8000000, 0.0000000), (0.8000000, 1.3000001, 0.0000000),
    (1.0000000, 1.2509176, 0.2148378), (0.9703244, 1.3000001, 0.1018351), (1.0021424, 1.1716893, 0.1170048),
    (1.0296757, 1.1018351, 0.3000000), (1.0000000, 1.2148378, 0.2509176), (1.0294212, 1.1066182, 0.1863880),
    (1.2148378, 1.0000000, 0.2509176), (1.1018351, 1.0296756, 0.3000000), (1.1066182, 1.0294213, 0.1863880),
    (1.3000001, 0.9703243, 0.1018351), (1.2509176, 1.0000000, 0.2148378), (1.1716893, 1.0021425, 0.1170048),
    (1.0545878, 0.8741892, 0.0000000), (1.3000001, 0.8981649, 0.0296756), (1.1045235, 0.9677292, 0.0410517),
    (0.8981649, 1.3000001, 0.0296756), (0.8741891, 1.0545880, 0.0000000), (0.9677292, 1.1045235, 0.0410517),
];

/// The L prism at 2 segments, patch / arc with spread 0.05: the corner at (1, 1, 1). (15 vertices)
const L_PATCH_SPREAD_S2: &[(f64, f64, f64)] = &[
    (1.2500000, 1.0000000, 0.8000000), (1.2000000, 1.0000000, 0.7500000), (1.0000000, 1.2000000, 0.7500000),
    (1.0000000, 1.2500000, 0.8000000), (0.8000000, 1.2500000, 1.0000000), (0.8000000, 0.8000000, 1.0000000),
    (1.2500000, 0.8000000, 1.0000000), (1.2146447, 1.0000000, 0.7853553), (1.0224090, 1.0224088, 0.9354175),
    (1.0585786, 1.0585786, 0.7500000), (1.0000000, 1.2146447, 0.7853553), (0.9414213, 1.2500000, 0.9414213),
    (0.8000000, 1.0250000, 1.0000000), (1.0250000, 0.8000000, 1.0000000), (1.2500000, 0.9414213, 0.9414213),
];

/// The L prism's top loop at 2 segments, inner arc: the concave corner at (1, 1, 1). (7 vertices)
const L_TOP_ARC_S2: &[(f64, f64, f64)] = &[
    (1.1000000, 1.0000000, 0.8000000), (1.0000000, 1.1000000, 0.8000000), (0.8000000, 0.8000000, 1.0000000),
    (1.0292892, 1.0292892, 0.8000000), (0.9788681, 0.9788681, 0.9154724), (0.9414213, 0.9500000, 0.9414213),
    (0.9500000, 0.9414213, 0.9414213),
];
