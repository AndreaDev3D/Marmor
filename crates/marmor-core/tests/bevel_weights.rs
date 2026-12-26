//! Per-edge and per-vertex bevel widths (`BevelOptions::edge_scale` / `vertex_scale`) against
//! Blender 5.1's Bevel modifier with Limit Method = Weight on a 2 m cube, width 0.2:
//!
//! - edges: the top edges along x weigh 1 (offset 0.2), along y 0.5 (offset 0.1), the rest 0
//!   (not bevelled); 1 and 3 segments;
//! - vertices: the top vertices at x > 0 weigh 1, at x < 0 0.5, the rest 0; 1 and 3 segments.
//!
//! Vertex positions, counts and volumes must match.

use marmor_core::fmath::Fmath;
use marmor_core::bevel::{bevel_edge_list, BevelOptions};
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::{edge_key, PolyMesh};
use marmor_core::primitives::make_box;
use marmor_core::hash::HashMap;

/// Blender 5.1 Bevel modifier, `bl_e1`: V=12 F=10 vol=7.914000024.
const BL_E1: (usize, usize, f64, &[[f64; 3]]) = (12, 10, 7.914000024, &[
    [-1.0000000, -1.0000000, -1.0000000],
    [-1.0000000, -1.0000000, 0.8500000],
    [-1.0000000, 1.0000000, -1.0000000],
    [-1.0000000, 1.0000000, 0.8500000],
    [-0.9000000, -0.8000000, 1.0000000],
    [-0.9000000, 0.8000000, 1.0000000],
    [0.9000000, -0.8000000, 1.0000000],
    [0.9000000, 0.8000000, 1.0000000],
    [1.0000000, -1.0000000, -1.0000000],
    [1.0000000, -1.0000000, 0.8500000],
    [1.0000000, 1.0000000, -1.0000000],
    [1.0000000, 1.0000000, 0.8500000],
]);

/// Blender 5.1 Bevel modifier, `bl_e3`: V=20 F=18 vol=7.956463975.
const BL_E3: (usize, usize, f64, &[[f64; 3]]) = (20, 18, 7.956463975, &[
    [-1.0000000, -1.0000000, -1.0000000],
    [-1.0000000, -1.0000000, 0.8500000],
    [-1.0000000, 1.0000000, -1.0000000],
    [-1.0000000, 1.0000000, 0.8500000],
    [-0.9866025, -0.9732051, 0.9250000],
    [-0.9866025, 0.9732051, 0.9250000],
    [-0.9500000, -0.9000000, 0.9799038],
    [-0.9500000, 0.9000000, 0.9799038],
    [-0.9000000, -0.8000000, 1.0000000],
    [-0.9000000, 0.8000000, 1.0000000],
    [0.9000000, -0.8000000, 1.0000000],
    [0.9000000, 0.8000000, 1.0000000],
    [0.9500000, -0.9000000, 0.9799038],
    [0.9500000, 0.9000000, 0.9799038],
    [0.9866025, -0.9732051, 0.9250000],
    [0.9866025, 0.9732051, 0.9250000],
    [1.0000000, -1.0000000, -1.0000000],
    [1.0000000, -1.0000000, 0.8500000],
    [1.0000000, 1.0000000, -1.0000000],
    [1.0000000, 1.0000000, 0.8500000],
]);

/// Blender 5.1 Bevel modifier, `bl_v1`: V=16 F=10 vol=7.997000019.
const BL_V1: (usize, usize, f64, &[[f64; 3]]) = (16, 10, 7.997000019, &[
    [-1.0000000, -1.0000000, -1.0000000],
    [-1.0000000, -1.0000000, 0.9000000],
    [-1.0000000, -0.9000000, 1.0000000],
    [-1.0000000, 0.9000000, 1.0000000],
    [-1.0000000, 1.0000000, -1.0000000],
    [-1.0000000, 1.0000000, 0.9000000],
    [-0.9000000, -1.0000000, 1.0000000],
    [-0.9000000, 1.0000000, 1.0000000],
    [0.8000000, -1.0000000, 1.0000000],
    [0.8000000, 1.0000000, 1.0000000],
    [1.0000000, -1.0000000, -1.0000000],
    [1.0000000, -1.0000000, 0.8000000],
    [1.0000000, -0.8000000, 1.0000000],
    [1.0000000, 0.8000000, 1.0000000],
    [1.0000000, 1.0000000, -1.0000000],
    [1.0000000, 1.0000000, 0.8000000],
]);

/// Blender 5.1 Bevel modifier, `bl_v3`: V=52 F=34 vol=7.999278955.
const BL_V3: (usize, usize, f64, &[[f64; 3]]) = (52, 34, 7.999278955, &[
    [-1.0000000, -1.0000000, -1.0000000],
    [-1.0000000, -1.0000000, 0.9000000],
    [-1.0000000, -0.9851622, 0.9490824],
    [-1.0000000, -0.9490825, 0.9851623],
    [-1.0000000, -0.9000000, 1.0000000],
    [-1.0000000, 0.9000000, 1.0000000],
    [-1.0000000, 0.9490824, 0.9851622],
    [-1.0000000, 0.9851623, 0.9490825],
    [-1.0000000, 1.0000000, -1.0000000],
    [-1.0000000, 1.0000000, 0.9000000],
    [-0.9882711, -0.9882711, 0.9717293],
    [-0.9882711, -0.9717293, 0.9882711],
    [-0.9882711, 0.9717293, 0.9882711],
    [-0.9882711, 0.9882711, 0.9717293],
    [-0.9851623, -1.0000000, 0.9490825],
    [-0.9851623, 0.9490825, 1.0000000],
    [-0.9851622, -0.9490824, 1.0000000],
    [-0.9851622, 1.0000000, 0.9490824],
    [-0.9717293, -0.9882711, 0.9882711],
    [-0.9717293, 0.9882711, 0.9882711],
    [-0.9490825, -0.9851623, 1.0000000],
    [-0.9490825, 1.0000000, 0.9851623],
    [-0.9490824, -1.0000000, 0.9851622],
    [-0.9490824, 0.9851622, 1.0000000],
    [-0.9000000, -1.0000000, 1.0000000],
    [-0.9000000, 1.0000000, 1.0000000],
    [0.8000000, -1.0000000, 1.0000000],
    [0.8000000, 1.0000000, 1.0000000],
    [0.8981649, -1.0000000, 0.9703243],
    [0.8981649, -0.9703243, 1.0000000],
    [0.8981649, 0.9703243, 1.0000000],
    [0.8981649, 1.0000000, 0.9703243],
    [0.9434586, -0.9765423, 0.9765422],
    [0.9434586, 0.9765422, 0.9765423],
    [0.9703243, -1.0000000, 0.8981649],
    [0.9703243, -0.8981649, 1.0000000],
    [0.9703243, 0.8981649, 1.0000000],
    [0.9703243, 1.0000000, 0.8981649],
    [0.9765422, -0.9434586, 0.9765423],
    [0.9765422, 0.9765423, 0.9434586],
    [0.9765423, -0.9765422, 0.9434586],
    [0.9765423, 0.9434586, 0.9765422],
    [1.0000000, -1.0000000, -1.0000000],
    [1.0000000, -1.0000000, 0.8000000],
    [1.0000000, -0.9703243, 0.8981649],
    [1.0000000, -0.8981649, 0.9703243],
    [1.0000000, -0.8000000, 1.0000000],
    [1.0000000, 0.8000000, 1.0000000],
    [1.0000000, 0.8981649, 0.9703243],
    [1.0000000, 0.9703243, 0.8981649],
    [1.0000000, 1.0000000, -1.0000000],
    [1.0000000, 1.0000000, 0.8000000],
]);

fn edges(m: &PolyMesh) -> Vec<(usize, usize)> {
    let mut e: Vec<(usize, usize)> = m
        .faces
        .iter()
        .flat_map(|f| (0..f.verts.len()).map(move |i| edge_key(f.verts[i], f.verts[(i + 1) % f.verts.len()])))
        .collect();
    e.sort_unstable();
    e.dedup();
    e
}

/// Blender's `BM_mesh_calc_volume`: each face fanned from its first corner (a quad's split is
/// Blender's, not Marmor's shorter diagonal, so non-planar patch quads count the same).
fn blender_volume(m: &PolyMesh) -> f64 {
    let mut v6 = 0.0;
    for f in &m.faces {
        let p0 = m.verts[f.verts[0]];
        for k in 1..f.verts.len() - 1 {
            v6 += p0.dot(m.verts[f.verts[k]].cross(m.verts[f.verts[k + 1]]));
        }
    }
    v6 / 6.0
}

/// `tol`: how far a vertex may be from Blender's.
fn check(name: &str, out: &PolyMesh, want: (usize, usize, f64, &[[f64; 3]]), tol: f64) {
    let inv = MeshInvariants::compute(out);
    assert!(inv.is_valid_solid(), "{name}: {inv:?}");
    let (v, f, vol, pts) = want;
    let near = |p: [f64; 3], q: [f64; 3]| (p[0] - q[0]).abs().fmax((p[1] - q[1]).abs()).fmax((p[2] - q[2]).abs());
    let ours: Vec<[f64; 3]> = out.verts.iter().map(|p| [p.x, p.y, p.z]).collect();
    let worst_b = pts.iter().map(|&p| ours.iter().map(|&q| near(p, q)).fold(f64::INFINITY, f64::fmin)).fold(0.0, f64::fmax);
    let worst_f = ours.iter().map(|&q| pts.iter().map(|&p| near(p, q)).fold(f64::INFINITY, f64::fmin)).fold(0.0, f64::fmax);
    eprintln!(
        "{name}: V={} F={} vol={:.9} (Blender V={v} F={f} vol={vol:.9}), vertices off by {worst_b:.2e} / {worst_f:.2e}",
        out.verts.len(),
        out.faces.len(),
        inv.signed_volume
    );
    assert_eq!((out.verts.len(), out.faces.len()), (v, f), "{name}: counts");
    assert!(worst_b < tol && worst_f < tol, "{name}: vertices {worst_b} / {worst_f} from Blender's");
    let bvol = blender_volume(out);
    assert!((bvol - vol).abs() < 2e-6, "{name}: volume {bvol} vs {vol}");
}

#[test]
fn per_edge_widths_match_blender_bevel_weights() {
    let cube = make_box(2.0, 2.0, 2.0, 1);
    let all = edges(&cube);
    let mut scale = HashMap::default();
    for &(a, b) in &all {
        let (p, q) = (cube.verts[a], cube.verts[b]);
        if p.z > 0.5 && q.z > 0.5 {
            scale.insert((a, b), if (p.y - q.y).abs() < 1e-9 { 1.0 } else { 0.5 });
        }
    }
    for (segs, want, name) in [(1, BL_E1, "edges, 1 segment"), (3, BL_E3, "edges, 3 segments")] {
        let opts = BevelOptions { width: 0.2, segments: segs, clamp: false, edge_scale: Some(scale.clone()), ..Default::default() };
        let out = bevel_edge_list(&cube, &all, &opts, 2).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(out.count, 4, "{name}: the four weighted edges");
        check(name, &out.mesh, want, 1e-6);
    }
}

#[test]
fn per_vertex_widths_match_blender_bevel_weights() {
    let cube = make_box(2.0, 2.0, 2.0, 1);
    let all = edges(&cube);
    let w: Vec<f64> = cube.verts.iter().map(|p| if p.z > 0.5 { if p.x > 0.0 { 1.0 } else { 0.5 } } else { 0.0 }).collect();
    // (With 3 segments the corner patch is not yet Blender's vertex mesh, which interpolates its
    // 4-segment corner down to 3: the widths and counts match, the patch points lie within 5e-3.)
    for (segs, want, name, tol) in [(1, BL_V1, "vertices, 1 segment", 1e-6), (3, BL_V3, "vertices, 3 segments", 5e-3)] {
        let opts = BevelOptions { width: 0.2, segments: segs, clamp: false, vertices: true, vertex_scale: Some(w.clone()), ..Default::default() };
        let out = bevel_edge_list(&cube, &all, &opts, 2).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(out.count, 4, "{name}: the four weighted vertices");
        check(name, &out.mesh, want, tol);
    }
}

#[test]
fn width_factors_are_checked_and_zero_means_not_bevelled() {
    let cube = make_box(2.0, 2.0, 2.0, 1);
    let all = edges(&cube);
    let none = BevelOptions { width: 0.2, edge_scale: Some(HashMap::default()), ..Default::default() };
    let e = bevel_edge_list(&cube, &all, &none, 2).expect_err("no edge has a factor");
    assert!(e.contains("width factor above 0"), "{e}");
    let mut bad = HashMap::default();
    bad.insert(all[0], -1.0);
    let e = bevel_edge_list(&cube, &all, &BevelOptions { edge_scale: Some(bad), ..Default::default() }, 2).expect_err("negative");
    assert!(e.contains("finite number >= 0"), "{e}");
    let e = bevel_edge_list(&cube, &all, &BevelOptions { vertex_scale: Some(vec![1.0; 8]), ..Default::default() }, 2).expect_err("wrong mode");
    assert!(e.contains("vertex bevels"), "{e}");
    // All factors 1: the same as no factors.
    let ones: HashMap<(usize, usize), f64> = all.iter().map(|&e| (e, 1.0)).collect();
    let a = bevel_edge_list(&cube, &all, &BevelOptions { width: 0.2, segments: 2, ..Default::default() }, 2).expect("plain");
    let b = bevel_edge_list(&cube, &all, &BevelOptions { width: 0.2, segments: 2, edge_scale: Some(ones), ..Default::default() }, 2).expect("ones");
    assert_eq!(a.mesh.verts, b.mesh.verts);
    // The clamp shrinks every width by one factor.
    let mut half: HashMap<(usize, usize), f64> = all.iter().map(|&e| (e, 1.0)).collect();
    half.insert(all[0], 0.5);
    let c = bevel_edge_list(&cube, &all, &BevelOptions { width: 1.5, segments: 1, clamp: true, edge_scale: Some(half), ..Default::default() }, 2).expect("clamped");
    assert!(c.width_used < 1.5 && c.width_used > 0.9, "clamped to {}", c.width_used);
}
