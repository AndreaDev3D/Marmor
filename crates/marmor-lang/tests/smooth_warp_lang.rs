//! `laplacian_smooth`, `corrective_smooth`, `smooth_verts(sel=)`, `inflate`, `relax`, `sharpen`
//! (D5, S1) and `warp`, `wave` (D7, D8) in scripts.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).expect_err(src)
}

fn assert_solid(s: &Scene, name: &str) {
    let m = s.get_part(name).expect("test fixture is valid");
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.boundary_edges == 0 && inv.non_manifold_edges == 0 && inv.consistent_winding, "{name}: {inv:?}");
}

#[test]
fn smoothing_ops() {
    let s = run("base = box(2, 2, 2) | subdivide(3)\n\
                 blob = base | laplacian_smooth(1, 5, method=\"uniform\")\n\
                 shrunk = base | laplacian_smooth(lambda=1, iterations=5, preserve_volume=false, method=\"uniform\")\n\
                 top = base | smooth_verts(0.5, 5, sel=\"z>0.5\")\n\
                 plain = base | smooth_verts(0.5, 5)\n\
                 bent = base | deform(\"lattice\", grid=(2,2,2), offsets=[((1,1,1), (0.4,0,0))])\n\
                 fixed = bent | corrective_smooth(base, iterations=8)");
    for name in ["blob", "shrunk", "top", "plain", "bent", "fixed"] {
        assert_solid(&s, name);
    }
    let vol = |n: &str| s.get_part(n).unwrap().signed_volume();
    // Blender's preserved measure (faces fanned from their first corner); 8.004417 in Blender.
    assert!((vol("blob") - 8.004417).abs() < 1e-3, "{}", vol("blob"));
    assert!(vol("shrunk") < 7.9);
    let top = s.get_part("top").unwrap();
    assert!((top.aabb().min.z + 1.0).abs() < 1e-12, "bottom untouched");
    assert!(vol("top") > vol("plain"));
    // The corrected part keeps the deformation's overall shape (same vertices, small moves).
    let (b, f) = (s.get_part("bent").unwrap(), s.get_part("fixed").unwrap());
    assert_eq!(b.verts.len(), f.verts.len());
    let moved = b.verts.iter().zip(&f.verts).map(|(p, q)| (*p - *q).len()).fold(0.0, f64::fmax);
    assert!(moved > 1e-6 && moved < 0.2, "{moved}");
    assert!((f.signed_volume() / b.signed_volume() - 1.0).abs() < 0.05);
}

#[test]
fn filters_and_warp_and_wave() {
    let s = run("base = box(2, 2, 2) | subdivide(2)\n\
                 fat = base | inflate(0.1)\n\
                 lid = base | inflate(0.1, sel=\"top\", falloff=0.5)\n\
                 even = base | relax(3)\n\
                 sharp = base | sharpen(0.2)\n\
                 pulled = base | warp(from=(0, 0, 1), to=(0, 0, 1.5), radius=1.5, subdivs=1)\n\
                 sea = grid(8, 8, nx=64) | wave(time=2, height=0.3, width=1, speed=1, cyclic=false)\n\
                 ripple = grid(8, 8, nx=64) | wave(0, 0.2, axis=\"x\", start=(1, 0))");
    for name in ["fat", "lid", "even", "sharp", "pulled"] {
        assert_solid(&s, name);
    }
    let p = |n: &str| s.get_part(n).unwrap();
    assert!((p("fat").aabb().max.z - 1.1).abs() < 1e-12);
    assert!((p("lid").aabb().min.z + 1.0).abs() < 1e-12 && p("lid").aabb().max.z > 1.05);
    assert!((p("pulled").aabb().max.z - 1.5).abs() < 1e-12, "{:?}", p("pulled").aabb());
    // Blender's crest: height * (1 - exp(-(narrowness * width)^2)), narrowness 1.5, width 1.
    let k = 1.0 - (-2.25f64).fexp();
    let sea = p("sea");
    assert!(sea.surface && (sea.aabb().max.z - 0.3 * k).abs() < 1e-6);
    let crest = sea.verts.iter().find(|v| (v.x - 2.0).abs() < 1e-9 && v.y.abs() < 1e-9).unwrap();
    assert!((crest.z - 0.3 * k).abs() < 1e-6);
    let ripple = p("ripple");
    let at_start = ripple.verts.iter().find(|v| (v.x - 1.0).abs() < 1e-9 && (v.y - 2.0).abs() < 1e-9).unwrap();
    // Default width 1.5: the crest is 0.2 * (1 - exp(-(1.5 * 1.5)^2)).
    assert!((at_start.z - 0.2 * (1.0 - (-5.0625f64).fexp())).abs() < 1e-6);
}

#[test]
fn usage_errors() {
    for (src, want) in [
        ("p = box(1,1,1) | laplacian_smooth(-1, method=\"uniform\")", "lambda must be >= 0"),
        ("p = box(1,1,1) | laplacian_smooth(method=\"cot\")", "method="),
        ("p = box(1,1,1) | laplacian_smooth(normalized=true, method=\"uniform\")", "normalized="),
        ("p = box(1,1,1) | laplacian_smooth(0.5, 300)", "iterations must be"),
        ("p = box(1,1,1) | laplacian_smooth(normalized=true, method=\"edit\")", "normalized="),
        ("p = box(1,1,1) | corrective_smooth(3)", "rest must be a part"),
        ("p = box(1,1,1) | corrective_smooth(sphere(1))", "same vertices"),
        ("p = box(1,1,1) | inflate(0.1, falloff=0.3)", "falloff= needs a selection"),
        ("p = box(1,1,1) | smooth_verts(0.5, sel=\"nope(\")", "sel"),
        ("p = box(1,1,1) | warp(to=(0,0,1))", "missing from="),
        ("p = box(1,1,1) | warp(from=(0,0,0), to=(0,0,1), falloff_type=\"wobbly\")", "or none"),
        ("p = box(1,1,1) | warp(from=(0,0,0), to=(0,0,1), radius=0)", "radius must be > 0"),
        ("p = grid(2,2) | wave(axis=\"z\")", "unknown wave axis"),
        ("p = grid(2,2) | wave(width=0)", "width and narrowness"),
        ("p = grid(2,2) | wave(bogus=1)", "bogus"),
    ] {
        let e = err(src);
        assert!(e.contains(want), "{src}\n-> {e}\n(wanted '{want}')");
    }
}

/// `method="edit"` is Blender's edit-mode Vertex > Smooth Laplacian (bmo_smooth_laplacian.cc):
/// weights rebuilt each repeat, border vertices only scaled by 1 / (1 + 2 lambda_border), volume
/// kept about the origin; measured against Blender 5.1 (sphere, cylinder, L prism, open sheet,
/// partial selections) within 1.2e-6.
#[test]
fn laplacian_smooth_edit_mode_like_blender() {
    let s = run("a = sphere(1) | laplacian_smooth(method=\"edit\")\n\
                 l = box(2,1,1) | add(box(1,2,1) | move(-0.5,0.5,0)) | laplacian_smooth(method=\"edit\")\n\
                 g = grid(2,2,2,2) | laplacian_smooth(lambda_border=0.5, preserve_volume=false, method=\"edit\")\n\
                 h = grid(2,2,2,2) | laplacian_smooth(lambda_border=0.5, preserve_volume=false, sel=\"x>0.5\", method=\"edit\")");
    // Blender 5.1, defaults (lambda 1, border 5e-5, Preserve Volume): the sphere's pole and an L
    // prism corner.
    let a = s.get_part("a").unwrap();
    let pole = a.verts.iter().min_by(|p, q| p.z.total_cmp(&q.z)).unwrap();
    assert!(pole.x.abs() < 1e-9 && pole.y.abs() < 1e-9 && (pole.z + 1.0086900).abs() < 2e-6, "{pole:?}");
    let l = s.get_part("l").unwrap();
    let c = l.verts.iter().min_by(|p, q| (p.x + p.y + p.z).total_cmp(&(q.x + q.y + q.z))).unwrap();
    assert!((c.x + 1.0020984).abs() < 2e-6 && (c.y + 0.4829030).abs() < 2e-6 && (c.z + 0.4760498).abs() < 2e-6, "{c:?}");
    // Open sheet: every vertex on the open edge is a border vertex, scaled by 1 / (1 + 2 * 0.5).
    let g = s.get_part("g").unwrap();
    assert!(g.verts.iter().any(|p| (p.x - 0.5).abs() < 1e-12 && (p.y - 0.5).abs() < 1e-12));
    assert!(g.verts.iter().any(|p| p.x.abs() < 1e-12 && p.y.abs() < 1e-12));
    // Only the selection moves, as in Blender 5.1: a selected column with no selected face keeps
    // its middle vertex, and Blender's least-squares solve pulls the ends next to an unselected
    // open edge to a fifth: (0.2, +-0.2).
    let h = s.get_part("h").unwrap();
    assert_eq!(h.verts.iter().filter(|p| (p.x + 1.0).abs() < 1e-12).count(), 3);
    assert!(h.verts.iter().any(|p| (p.x - 1.0).abs() < 1e-12 && p.y.abs() < 1e-12));
    assert_eq!(h.verts.iter().filter(|p| (p.x - 0.2).abs() < 1e-9 && (p.y.abs() - 0.2).abs() < 1e-9).count(), 2);
}

#[test]
#[expect(clippy::approx_constant, reason = "Blender's measured coordinates, printed to 6 places")]
fn vertex_warp_like_blender() {
    // Blender 5.1 `transform.vertex_warp` (angles in degrees here, radians there; `viewmat` from
    // the named view's quaternion): every vertex within 2e-6, as a set. The 360-degree default
    // on the grid closes it into a disc (its first and last columns meet).
    type Case = (&'static str, &'static [(f64, f64, f64)]);
    let cases: [Case; 8] = [
        ("grid(2, 2, 8, 4) | vertex_warp()", &[(-0.000000, 1.000000, 0.000000), (0.707107, 0.707107, 0.000000), (1.000000, 0.000000, 0.000000), (0.707107, -0.707107, 0.000000), (0.000000, -1.000000, 0.000000), (-0.707107, -0.707107, 0.000000), (-1.000000, 0.000000, 0.000000), (-0.707107, 0.707107, 0.000000), (0.000000, 1.000000, 0.000000), (-0.000000, 0.500000, 0.000000), (0.353553, 0.353553, 0.000000), (0.500000, 0.000000, 0.000000), (0.353553, -0.353553, 0.000000), (0.000000, -0.500000, 0.000000), (-0.353553, -0.353553, 0.000000), (-0.500000, 0.000000, 0.000000), (-0.353553, 0.353553, 0.000000), (0.000000, 0.500000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, -0.500000, 0.000000), (-0.353553, -0.353553, 0.000000), (-0.500000, -0.000000, 0.000000), (-0.353553, 0.353553, 0.000000), (0.000000, 0.500000, 0.000000), (0.353553, 0.353553, 0.000000), (0.500000, -0.000000, 0.000000), (0.353553, -0.353553, 0.000000), (-0.000000, -0.500000, 0.000000), (0.000000, -1.000000, 0.000000), (-0.707107, -0.707107, 0.000000), (-1.000000, -0.000000, 0.000000), (-0.707107, 0.707107, 0.000000), (0.000000, 1.000000, 0.000000), (0.707107, 0.707107, 0.000000), (1.000000, -0.000000, 0.000000), (0.707107, -0.707107, 0.000000), (-0.000000, -1.000000, 0.000000)]),
        ("grid(2, 2, 8, 4) | vertex_warp(180)", &[(1.000000, 0.000000, 0.000000), (0.923880, -0.382683, 0.000000), (0.707107, -0.707107, 0.000000), (0.382683, -0.923880, 0.000000), (0.000000, -1.000000, 0.000000), (-0.382683, -0.923880, 0.000000), (-0.707107, -0.707107, 0.000000), (-0.923880, -0.382683, 0.000000), (-1.000000, 0.000000, 0.000000), (0.500000, 0.000000, 0.000000), (0.461940, -0.191342, 0.000000), (0.353553, -0.353553, 0.000000), (0.191342, -0.461940, 0.000000), (0.000000, -0.500000, 0.000000), (-0.191342, -0.461940, 0.000000), (-0.353553, -0.353553, 0.000000), (-0.461940, -0.191342, 0.000000), (-0.500000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (-0.500000, -0.000000, 0.000000), (-0.461940, 0.191342, 0.000000), (-0.353553, 0.353553, 0.000000), (-0.191342, 0.461940, 0.000000), (0.000000, 0.500000, 0.000000), (0.191342, 0.461940, 0.000000), (0.353553, 0.353553, 0.000000), (0.461940, 0.191342, 0.000000), (0.500000, -0.000000, 0.000000), (-1.000000, -0.000000, 0.000000), (-0.923880, 0.382683, 0.000000), (-0.707107, 0.707107, 0.000000), (-0.382683, 0.923880, 0.000000), (0.000000, 1.000000, 0.000000), (0.382683, 0.923880, 0.000000), (0.707107, 0.707107, 0.000000), (0.923880, 0.382683, 0.000000), (1.000000, -0.000000, 0.000000)]),
        ("grid(2, 2, 8, 4) | vertex_warp(120, offset_angle=30, center=(0, -1.5, 0))", &[(-0.016118, -1.565019, 0.000000), (0.023070, -1.446772, 0.000000), (0.099521, -1.346412, 0.000000), (0.207900, -1.272735, 0.000000), (0.341040, -1.233182, 0.000000), (0.490257, -1.233492, 0.000000), (0.645726, -1.277416, 0.000000), (0.796909, -1.366506, 0.000000), (0.933013, -1.500000, 0.000000), (0.018788, -1.134457, 0.000000), (0.105875, -1.020525, 0.000000), (0.230384, -0.928676, 0.000000), (0.386866, -0.867977, 0.000000), (0.567944, -0.846212, 0.000000), (0.764594, -0.869502, 0.000000), (0.966506, -0.941987, 0.000000), (1.162507, -1.065579, 0.000000), (1.341015, -1.239800, 0.000000), (-0.111736, -0.708813, 0.000000), (0.023723, -0.576266, 0.000000), (0.199820, -0.470169, 0.000000), (0.410972, -0.400242, 0.000000), (0.649519, -0.375000, 0.000000), (0.905984, -0.401329, 0.000000), (1.169415, -0.484132, 0.000000), (1.427793, -0.626036, 0.000000), (1.668491, -0.827189, 0.000000), (-0.401508, -0.335208, 0.000000), (-0.224203, -0.161598, 0.000000), (0.000000, -0.017949, 0.000000), (0.265506, 0.084966, 0.000000), (0.564450, 0.137497, 0.000000), (0.886930, 0.131562, 0.000000), (1.221321, 0.061058, 0.000000), (1.554675, -0.077801, 0.000000), (1.873179, -0.286224, 0.000000), (-0.832532, -0.058013, 0.000000), (-0.626612, 0.176808, 0.000000), (-0.364780, 0.380001, 0.000000), (-0.052375, 0.539391, 0.000000), (0.302758, 0.643790, 0.000000), (0.690468, 0.683493, 0.000000), (1.098583, 0.650732, 0.000000), (1.513286, 0.540070, 0.000000), (1.919571, 0.348732, 0.000000)]),
        ("grid(2, 2, 8, 4) | vertex_warp(90, center=(0, -2, 0), min=-0.5, max=0.25)", &[(-1.060660, -1.646447, 0.000000), (-0.883883, -1.469670, 0.000000), (-0.707107, -1.292893, 0.000000), (-0.258819, -1.034074, 0.000000), (0.258819, -1.034074, 0.000000), (0.707107, -1.292893, 0.000000), (0.883883, -1.469670, 0.000000), (1.060660, -1.646447, 0.000000), (1.237437, -1.823223, 0.000000), (-1.414214, -1.292893, 0.000000), (-1.237437, -1.116117, 0.000000), (-1.060660, -0.939340, 0.000000), (-0.388229, -0.551111, 0.000000), (0.388229, -0.551111, 0.000000), (1.060660, -0.939340, 0.000000), (1.237437, -1.116117, 0.000000), (1.414214, -1.292893, 0.000000), (1.590990, -1.469670, 0.000000), (-1.767767, -0.939340, 0.000000), (-1.590990, -0.762563, 0.000000), (-1.414214, -0.585786, 0.000000), (-0.517638, -0.068148, 0.000000), (0.517638, -0.068148, 0.000000), (1.414214, -0.585786, 0.000000), (1.590990, -0.762563, 0.000000), (1.767767, -0.939340, 0.000000), (1.944544, -1.116117, 0.000000), (-2.121320, -0.585786, 0.000000), (-1.944544, -0.409010, 0.000000), (-1.767767, -0.232233, 0.000000), (-0.647048, 0.414814, 0.000000), (0.647048, 0.414814, 0.000000), (1.767767, -0.232233, 0.000000), (1.944544, -0.409010, 0.000000), (2.121320, -0.585786, 0.000000), (2.298097, -0.762563, 0.000000), (-2.474874, -0.232233, 0.000000), (-2.298097, -0.055456, 0.000000), (-2.121320, 0.121320, 0.000000), (-0.776457, 0.897778, 0.000000), (0.776457, 0.897778, 0.000000), (2.121320, 0.121320, 0.000000), (2.298097, -0.055456, 0.000000), (2.474874, -0.232233, 0.000000), (2.651650, -0.409010, 0.000000)]),
        ("grid(2, 2, 8, 4) | vertex_warp(200, center=(0, -1, 0), sel=\"x>0\")", &[(-1.000000, -1.000000, 0.000000), (-0.750000, -1.000000, 0.000000), (-0.500000, -1.000000, 0.000000), (-0.250000, -1.000000, 0.000000), (0.000000, -1.000000, 0.000000), (0.000000, -1.000000, 0.000000), (0.000000, -1.000000, 0.000000), (0.000000, -1.000000, 0.000000), (0.000000, -1.000000, 0.000000), (-1.000000, -0.500000, 0.000000), (-0.750000, -0.500000, 0.000000), (-0.500000, -0.500000, 0.000000), (-0.250000, -0.500000, 0.000000), (0.000000, -0.500000, 0.000000), (-0.492404, -1.086824, 0.000000), (-0.274754, -0.582256, 0.000000), (0.274754, -0.582256, 0.000000), (0.492404, -1.086824, 0.000000), (-1.000000, 0.000000, 0.000000), (-0.750000, 0.000000, 0.000000), (-0.500000, 0.000000, 0.000000), (-0.250000, 0.000000, 0.000000), (0.000000, 0.000000, 0.000000), (-0.984808, -1.173648, 0.000000), (-0.549509, -0.164512, 0.000000), (0.549509, -0.164512, 0.000000), (0.984808, -1.173648, 0.000000), (-1.000000, 0.500000, 0.000000), (-0.750000, 0.500000, 0.000000), (-0.500000, 0.500000, 0.000000), (-0.250000, 0.500000, 0.000000), (0.000000, 0.500000, 0.000000), (-1.477212, -1.260472, 0.000000), (-0.824263, 0.253232, 0.000000), (0.824263, 0.253232, 0.000000), (1.477212, -1.260472, 0.000000), (-1.000000, 1.000000, 0.000000), (-0.750000, 1.000000, 0.000000), (-0.500000, 1.000000, 0.000000), (-0.250000, 1.000000, 0.000000), (0.000000, 1.000000, 0.000000), (-1.969615, -1.347296, 0.000000), (-1.099018, 0.670976, 0.000000), (1.099018, 0.670976, 0.000000), (1.969615, -1.347296, 0.000000)]),
        ("box(2, 2, 2) | vertex_warp(270, center=(0.1, 0.2, -2), view=\"back\")", &[(-0.607107, -1.000000, -2.707107), (-2.021321, -1.000000, -4.121321), (-0.607107, 1.000000, -2.707107), (-2.021321, 1.000000, -4.121321), (0.807107, -1.000000, -2.707107), (2.221320, -1.000000, -4.121321), (0.807107, 1.000000, -2.707107), (2.221320, 1.000000, -4.121321)]),
        ("box(2, 2, 2) | vertex_warp(60, center=(0, 0, -2), view=\"left\", sel=\"z>0\")", &[(-1.000000, -1.000000, -1.000000), (-1.000000, -1.500000, 0.598076), (-1.000000, 1.000000, -1.000000), (-1.000000, 1.500000, 0.598076), (1.000000, -1.000000, -1.000000), (1.000000, -1.500000, 0.598076), (1.000000, 1.000000, -1.000000), (1.000000, 1.500000, 0.598076)]),
        ("box(2, 2, 2) | vertex_warp(80, center=(0, 1, 2), view=\"bottom\")", &[(-1.285575, -0.532089, -1.000000), (-1.285575, -0.532089, 1.000000), (0.000000, 1.000000, -1.000000), (0.000000, 1.000000, 1.000000), (1.285575, -0.532089, -1.000000), (1.285575, -0.532089, 1.000000), (0.000000, 1.000000, -1.000000), (0.000000, 1.000000, 1.000000)]),
    ];
    for (src, want) in cases {
        let mut s = Scene::new();
        eval_script(&mut s, Dialect::Pipe, &format!("p = {src}")).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
        let got = &s.get_part("p").expect("part").verts;
        assert_eq!(got.len(), want.len(), "{src}");
        for &(x, y, z) in want {
            let d = got.iter().map(|g| ((g.x - x).powi(2) + (g.y - y).powi(2) + (g.z - z).powi(2)).sqrt()).fold(f64::INFINITY, f64::fmin);
            assert!(d < 2e-6, "{src}: Blender's ({x}, {y}, {z}) is {d} from the nearest vertex");
        }
    }
    assert!(err("box(2, 2, 2) | vertex_warp(view=\"side\")").contains("view="));
}
