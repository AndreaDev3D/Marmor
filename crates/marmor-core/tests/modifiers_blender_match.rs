//! Modifier results measured against Blender 5.1: reference vertices and volumes come from Blender
//! runs on the same input mesh (settings in the comments). Volumes are compared loosely because
//! Blender triangulates non-planar quads differently; vertex positions are compared to 1e-5.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh_tools::subdivide;
use marmor_core::primitives::make_box;
use marmor_core::wireframe::{wireframe_with, WireframeOpts};
use marmor_core::PolyMesh;

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn has_vertex(m: &PolyMesh, p: [f64; 3]) -> bool {
    let p = Vec3::new(p[0], p[1], p[2]);
    m.verts.iter().any(|v| (*v - p).len() < 1e-5)
}

#[test]
fn wireframe_matches_blender_offsets_and_options() {
    // Blender: cube size 2, subdivide_edges(cuts=1, grid fill), Wireframe thickness 0.1.
    let cube = subdivide(&make_box(2.0, 2.0, 2.0, 1), 1, 100_000, 1).unwrap();
    let cases: [(f64, bool, f64, [[f64; 3]; 2]); 5] = [
        (-1.0, true, 0.166819, [[-0.971133, 0.921132, 0.921132], [0.05, 0.914645, 0.964645]]),
        (0.5, true, 0.176857, [[-1.014434, 0.964434, 0.964434], [0.05, 0.967678, 1.017678]]),
        (1.0, true, 0.180203, [[-1.028867, 0.978868, 0.978868], [0.05, 0.985355, 1.035355]]),
        (0.0, false, 0.123930, [[-1.0, 0.964645, 0.964645], [0.035355, 0.964645, 1.0]]),
        (-1.0, false, 0.119198, [[-0.971133, 0.935777, 0.935777], [0.035355, 0.929289, 0.964645]]),
    ];
    for (offset, even, bl_vol, pts) in cases {
        let m = wireframe_with(&cube, &WireframeOpts { thickness: 0.1, offset, even, ..Default::default() }, 2).unwrap();
        let inv = MeshInvariants::compute(&m);
        assert!(inv.is_valid_solid(), "{inv:?}");
        assert_eq!((inv.verts, inv.faces), (148, 192));
        assert!(close(inv.volume, bl_vol, bl_vol * 0.01), "offset {offset} even {even}: {} vs Blender {bl_vol}", inv.volume);
        for p in pts {
            assert!(has_vertex(&m, p), "offset {offset} even {even}: no vertex at Blender's {p:?}");
        }
        // The outer ridge reaches offset * t / 2 beyond the cube faces (Blender's bbox).
        assert!(close(inv.bbox_max[0], 1.0 + 0.05 * (1.0 + offset), 1e-6), "{:?}", inv.bbox_max);
    }
}

#[test]
fn wireframe_boundary_matches_blender() {
    // Blender: the same 3x3 grid (2 x 2), thickness 0.06, Boundary on: 80 verts, 96 faces.
    let grid = marmor_core::surface::make_grid(2.0, 2.0, 3, 3, 1).unwrap();
    let cases: [(f64, bool, bool, [[f64; 3]; 2]); 3] = [
        (0.0, true, false, [[-1.03, 0.333333, 0.0], [-0.363333, -0.363333, 0.0]]),
        (0.3, true, true, [[-1.02, 0.333333, 0.006], [-0.353333, -0.353333, 0.006]]),
        (-0.4, false, false, [[-1.03, 0.333333, -0.012], [-0.354546, -0.354546, -0.012]]),
    ];
    for (offset, even, relative, pts) in cases {
        let m = wireframe_with(&grid, &WireframeOpts { thickness: 0.06, offset, even, relative, ..Default::default() }, 2).unwrap();
        let inv = MeshInvariants::compute(&m);
        assert!(inv.is_valid_solid(), "{inv:?}");
        assert_eq!((inv.verts, inv.faces), (80, 96));
        for p in pts {
            assert!(has_vertex(&m, p), "offset {offset}: no vertex at Blender's {p:?}");
        }
    }
    // Boundary off: Blender leaves 24 open edges (68 verts, 72 faces); here an open surface.
    let open = wireframe_with(&grid, &WireframeOpts { thickness: 0.06, boundary: false, ..Default::default() }, 2).unwrap();
    assert!(open.surface);
    let inv = MeshInvariants::compute(&open);
    assert!(inv.is_valid_surface());
    assert_eq!((inv.verts, inv.faces, inv.boundary_edges), (68, 72, 24));
}

fn signed_volume(m: &PolyMesh) -> f64 {
    let mut s = 0.0;
    for f in &m.faces {
        let p0 = m.verts[f.verts[0]];
        for i in 1..f.verts.len() - 1 {
            s += p0.dot(m.verts[f.verts[i]].cross(m.verts[f.verts[i + 1]]));
        }
    }
    s / 6.0
}

#[test]
fn screw_open_profiles_face_outward_like_blender_calc_order() {
    use marmor_core::screw::{screw, ScrewOpts};
    let p = |pts: &[(f64, f64)]| pts.iter().map(|&(x, z)| Vec3::new(x, 0.0, z)).collect::<Vec<_>>();
    // Blender 5.1 Screw, 24 steps, Calc Order on: signed volume +3.93405 (full turn) and +2.96537
    // (270 degrees) for every profile direction and angle sign; Flip negates it.
    let vase = p(&[(0.0, 0.0), (1.0, 0.0), (1.2, 0.5), (0.6, 1.5), (0.8, 2.0)]);
    let band = p(&[(1.0, 0.0), (1.2, 0.5), (0.6, 1.5), (0.8, 2.0)]);
    for prof in [vase, band] {
        for reversed in [false, true] {
            let mut pts = prof.clone();
            if reversed {
                pts.reverse();
            }
            for (angle, vol) in [(360.0, 3.93405), (-360.0, 3.93405), (270.0, 2.96537), (-270.0, 2.96537)] {
                for flip in [false, true] {
                    let m = screw(&pts, &ScrewOpts { angle_deg: angle, steps: 24, flip, ..Default::default() }, 1).unwrap();
                    let want = if flip { -vol } else { vol };
                    assert!(close(signed_volume(&m), want, 1e-4), "reversed {reversed} angle {angle} flip {flip}: {}", signed_volume(&m));
                }
            }
        }
    }
    // A flat disc faces +axis in Blender whichever way it is drawn and turned.
    for pts in [p(&[(0.0, 0.0), (1.0, 0.0)]), p(&[(1.0, 0.0), (0.0, 0.0)])] {
        for angle in [360.0, -360.0] {
            let m = screw(&pts, &ScrewOpts { angle_deg: angle, steps: 24, ..Default::default() }, 1).unwrap();
            let nz: f64 = (0..m.faces.len()).map(|fi| m.face_normal(fi).z).sum();
            assert!(nz > 0.0, "{pts:?} {angle}");
        }
    }
}

#[test]
fn subsurf_limit_surface_matches_blender() {
    use marmor_core::subsurf_limit::subsurf_limit;
    // Blender 5.1 Subdivision Surface on a 2 x 2 x 2 cube, Use Limit Surface on.
    let cube = make_box(2.0, 2.0, 2.0, 1);
    for levels in [1, 2] {
        let m = subsurf_limit(&cube, levels, None, 2).unwrap();
        assert_eq!(m.verts.len(), [26, 98][levels - 1]);
        for p in [[0.5, 0.5, 0.5], [0.0, 0.0, 0.839506], [-0.5, -0.5, -0.5]] {
            assert!(has_vertex(&m, p), "level {levels}: no vertex at Blender's {p:?}");
        }
    }
    // Plain subsurf keeps its positions (corner of level 1 at 5/9).
    let plain = marmor_core::ops::subsurf_catmull_clark_creased(&cube, 1, None, 2);
    assert!(has_vertex(&plain, [0.555556, 0.555556, 0.555556]));
}

#[test]
fn wireframe_vertex_group_factor_matches_blender() {
    // Blender: subdivided 2 x 2 x 2 cube, thickness 0.1, vertex group weight (z + 1) / 2, Factor 0.3.
    let cube = subdivide(&make_box(2.0, 2.0, 2.0, 1), 1, 100_000, 1).unwrap();
    let vf: Vec<f64> = cube.verts.iter().map(|v| 0.3 + 0.7 * (v.z + 1.0) / 2.0).collect();
    let m = wireframe_with(&cube, &WireframeOpts { thickness: 0.1, vertex_factor: Some(vf), ..Default::default() }, 2).unwrap();
    let inv = MeshInvariants::compute(&m);
    assert!(inv.is_valid_solid() && (inv.verts, inv.faces) == (148, 192), "{inv:?}");
    for p in [[1.028867, 1.028867, 1.028867], [-1.00866, -1.00866, -1.00866], [1.0325, 0.0, 0.0]] {
        assert!(has_vertex(&m, p), "no vertex at Blender's {p:?}");
    }
    assert!(close(inv.volume, 0.086018, 0.01 * 0.086018), "{}", inv.volume);
}

#[test]
fn triangulate_quad_methods_match_blender() {
    use marmor_core::tri_methods::{split_13, QuadMethod};
    // A 4 x 4 grid of skewed, non-planar quads; Blender 5.1 Triangulate picks, per quad, the 0-2 (0)
    // or 1-3 (1) diagonal.
    let n = 4;
    let mut m = PolyMesh::new();
    for j in 0..n {
        for i in 0..n {
            let (fi, fj) = (i as f64, j as f64);
            m.add_vert(Vec3::new(fi + 0.35 * (1.7 * fi + 2.3 * fj).fsin(), fj + 0.3 * (2.1 * fi - 1.3 * fj).fcos(), 0.25 * (1.1 * fi * fj + 0.5).fsin()));
        }
    }
    let quads: Vec<[usize; 4]> = (0..3).flat_map(|j| (0..3).map(move |i| [j * 4 + i, j * 4 + i + 1, j * 4 + i + 5, j * 4 + i + 4])).collect();
    for (method, want) in [
        (QuadMethod::Beauty, [0, 0, 1, 1, 1, 0, 1, 1, 0]),
        (QuadMethod::ShortestDiagonal, [0, 0, 1, 1, 1, 1, 1, 0, 0]),
        (QuadMethod::LongestDiagonal, [1, 1, 0, 0, 0, 0, 0, 1, 1]),
        (QuadMethod::Fixed, [0; 9]),
        (QuadMethod::FixedAlternate, [1; 9]),
    ] {
        let got: Vec<usize> = quads.iter().map(|&q| split_13(&m, q, method) as usize).collect();
        assert_eq!(got, want, "{method:?}");
    }
}

#[test]
fn solidify_simple_matches_blender() {
    use marmor_core::solidify_simple::{solidify, SolidifyOpts};
    // Blender 5.1 Solidify (Simple) of an icosahedron (subdivs=1, r=1), thickness 0.2: volume of the
    // hollow result per (offset, even).
    let ico = marmor_core::primitives::make_icosphere(1.0, 1, 1);
    for (offset, even, vol) in [(-1.0, false, 1.23764), (0.0, false, 1.52676), (1.0, false, 1.84632), (-1.0, true, 1.47339), (1.0, true, 2.43729)] {
        let m = solidify(&ico, &SolidifyOpts { thickness: 0.2, offset, even, ..Default::default() }, 2).unwrap();
        let inv = MeshInvariants::compute(&m);
        assert!(inv.is_valid_solid() && (inv.verts, inv.faces) == (24, 40), "{inv:?}");
        assert!(close(inv.volume, vol, 1e-4), "offset {offset} even {even}: {} vs {vol}", inv.volume);
    }
}
