//! Panel-line grooves: several paths in one call (crossings, T-junctions), a groove over an
//! older groove, sharp mitred corners on curved parts, the clean-up after the cut, the shading
//! kept outside the groove, and top-edge bevels with wall / floor tags.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::groove::{groove_paths, GrooveOptions, GrooveProfile, TAG_BEVEL, TAG_FLOOR, TAG_WALL};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder, make_sphere};

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid() && inv.boundary_edges == 0, "{inv:?}");
    assert!(!has_self_intersections(m), "self-intersecting");
}

fn smooth_sphere() -> PolyMesh {
    let mut s = make_sphere(1.0, 48, 24, 0);
    s.smooth_angle_deg = Some(30.0);
    s
}

fn ring(r: f64, n: usize) -> Vec<(f64, f64)> {
    (0..n).map(|i| {
        let a = std::f64::consts::TAU * i as f64 / n as f64;
        (r * a.fcos(), r * a.fsin())
    }).collect()
}

fn opts(w: f64, d: f64, p: GrooveProfile, tag: &str) -> GrooveOptions {
    GrooveOptions::new(w, d, p, tag)
}

#[test]
fn crossing_grooves_in_one_call_and_over_an_older_groove() {
    let s = smooth_sphere();
    let down = -Vec3::Z;
    let line = vec![(-0.9, 0.1), (0.9, 0.12)];
    // One call: ring (closed) and line (open), cut against the original surface.
    let (one, st) = groove_paths(&s, &[ring(0.5, 40), line.clone()], down, &[true, false], &opts(0.04, 0.02, GrooveProfile::U, "groove"), 1).unwrap();
    assert_solid(&one);
    assert_eq!(st.paths, 2);
    // Two calls: the second path ignores the first groove's faces and bridges its gap.
    let (first, s1) = groove_paths(&s, &[ring(0.5, 40)], down, &[true], &opts(0.04, 0.02, GrooveProfile::U, "groove"), 1).unwrap();
    let (two, s2) = groove_paths(&first, std::slice::from_ref(&line), down, &[false], &opts(0.03, 0.015, GrooveProfile::U, "groove"), 2).unwrap();
    assert_solid(&two);
    // The second groove removes about what it removes on the plain sphere, minus the overlap
    // with the first: it did not dive into the first groove.
    let (_, alone) = groove_paths(&s, &[line], down, &[false], &opts(0.03, 0.015, GrooveProfile::U, "groove"), 3).unwrap();
    assert!(s2.removed_volume < alone.removed_volume && s2.removed_volume > 0.9 * alone.removed_volume, "{s2:?} vs {alone:?}");
    assert!(s1.removed_volume > 0.0);
}

#[test]
fn second_groove_on_a_flat_part_keeps_its_depth_across_the_first() {
    let b = make_box(2.0, 2.0, 2.0, 0);
    let (g1, _) = groove_paths(&b, &[vec![(-1.5, 0.0), (1.5, 0.0)]], Vec3::Z, &[false], &opts(0.2, 0.1, GrooveProfile::Square, "g1"), 1).unwrap();
    let (g2, st) = groove_paths(&g1, &[vec![(0.0, -1.5), (0.0, 1.5)]], Vec3::Z, &[false], &opts(0.1, 0.05, GrooveProfile::Square, "g2"), 2).unwrap();
    assert_solid(&g2);
    // Its floor stays at 1 - 0.05 everywhere (the part across the first groove is in the air).
    let floor: Vec<f64> = g2.faces.iter().filter(|f| f.has_tag("g2") && f.has_tag(TAG_FLOOR)).flat_map(|f| f.verts.iter().map(|&v| g2.verts[v].z)).collect();
    assert!(!floor.is_empty());
    assert!(floor.iter().all(|z| (z - 0.95).abs() < 1e-9), "{floor:?}");
    // 0.1 x 0.05 over the length 2, less the 0.2 crossing that lies in the first groove.
    assert!((st.removed_volume - 0.1 * 0.05 * 1.8).abs() < 1e-9, "{st:?}");
}

#[test]
fn panel_grid_and_sharp_corners_on_a_sphere() {
    let s = smooth_sphere();
    let mut grid = Vec::new();
    for k in -1..=1 {
        let c = 0.3 * k as f64;
        grid.push(vec![(-0.6, c), (0.6, c)]);
        grid.push(vec![(c, -0.6), (c, 0.6)]);
    }
    let (g, st) = groove_paths(&s, &grid, Vec3::Z, &[false], &opts(0.03, 0.015, GrooveProfile::V, "panel"), 1).unwrap();
    assert_solid(&g);
    assert_eq!(st.paths, 6);
    // Square outline: 90 degree corners in plan, mitred.
    let sq = vec![(-0.4, -0.4), (0.4, -0.4), (0.4, 0.4), (-0.4, 0.4)];
    let (q, _) = groove_paths(&s, &[sq], Vec3::Z, &[true], &opts(0.08, 0.03, GrooveProfile::Square, "groove"), 1).unwrap();
    assert_solid(&q);
    // An open path with a 30 degree corner.
    let v = vec![(-0.6, -0.3), (0.5, 0.0), (-0.6, 0.3)];
    let (vv, _) = groove_paths(&s, &[v], Vec3::Z, &[false], &opts(0.04, 0.02, GrooveProfile::V, "groove"), 1).unwrap();
    assert_solid(&vv);
    // Much sharper corners are refused with a clear message.
    let spike = vec![(-0.6, -0.05), (0.5, 0.0), (-0.6, 0.05)];
    let e = groove_paths(&s, &[spike], Vec3::Z, &[false], &opts(0.04, 0.02, GrooveProfile::V, "groove"), 1).unwrap_err();
    assert!(e.contains("sharper than"), "{e}");
}

#[test]
fn clean_up_merges_fragments_and_keeps_shading() {
    let s = smooth_sphere();
    let (g, st) = groove_paths(&s, &[ring(0.5, 40)], Vec3::Z, &[true], &opts(0.04, 0.02, GrooveProfile::U, "groove"), 1).unwrap();
    assert_solid(&g);
    // The boolean restores polygons itself now; the groove's own pass only adds to that. The
    // result has far fewer faces than the triangles it is made of.
    assert!(st.faces_after <= st.faces_boolean, "{st:?}");
    let tris: usize = g.faces.iter().map(|f| f.verts.len() - 2).sum();
    assert!(st.faces_after * 3 < tris * 2, "{st:?}: {tris} triangles");
    // Faces off the groove: as many as the sphere had, give or take the ones the rim crosses.
    let surface = g.faces.iter().filter(|f| !f.has_tag("groove")).count();
    assert!(surface < s.faces.len() + 200, "{surface} surface faces from {}", s.faces.len());
    // Untouched vertices shade as before (corner normals within 1 degree).
    let old = s.compute_corner_normals();
    let new = g.compute_corner_normals();
    let mut old_at: std::collections::HashMap<[u64; 3], Vec<Vec3>> = Default::default();
    for (fi, f) in s.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            let p = s.verts[v];
            old_at.entry([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).or_default().push(old[fi][ci]);
        }
    }
    let cos1 = 1f64.to_radians().fcos();
    let mut checked = 0;
    for (fi, f) in g.faces.iter().enumerate() {
        if f.has_tag("groove") {
            continue;
        }
        for (ci, &v) in f.verts.iter().enumerate() {
            let p = g.verts[v];
            if let Some(ns) = old_at.get(&[p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]) {
                checked += 1;
                assert!(ns.iter().any(|n| n.dot(new[fi][ci]) >= cos1), "corner normal moved at {p:?}");
            }
        }
    }
    assert!(checked > 3000, "{checked}");
    // A ring around a cylinder (flat-shaded): polygons, not the boolean's triangles.
    let c = make_cylinder(1.0, 2.0, 32, 0);
    let (gc, sc) = groove_paths(&c, &[vec![(-0.7, 0.0), (0.7, 0.0)]], Vec3::Y, &[false], &opts(0.1, 0.05, GrooveProfile::U, "groove"), 1).unwrap();
    assert_solid(&gc);
    assert!(sc.faces_after <= sc.faces_boolean, "{sc:?}");
    let tris: usize = gc.faces.iter().map(|f| f.verts.len() - 2).sum();
    assert!(sc.faces_after * 3 < tris * 2, "{sc:?}: {tris} triangles");
}

#[test]
fn top_edge_bevel_and_wall_floor_tags() {
    let b = make_box(2.0, 2.0, 0.4, 0);
    let path = vec![vec![(-1.5, 0.0), (1.5, 0.0)]];
    let plain = opts(0.12, 0.06, GrooveProfile::Square, "groove");
    let (p, sp) = groove_paths(&b, &path, Vec3::Z, &[false], &plain, 1).unwrap();
    assert_solid(&p);
    let n = |m: &PolyMesh, t: &str| m.faces.iter().filter(|f| f.has_tag(t)).count();
    assert!(n(&p, TAG_FLOOR) >= 1 && n(&p, TAG_WALL) >= 2 && n(&p, TAG_BEVEL) == 0);
    // The floor is at the full depth.
    assert!(p.faces.iter().filter(|f| f.has_tag(TAG_FLOOR)).all(|f| f.verts.iter().all(|&v| (p.verts[v].z - (0.2 - 0.06)).abs() < 1e-9)));
    let mut bev = plain;
    bev.edge_bevel = 0.02;
    bev.edge_segs = 1;
    let (c, sc) = groove_paths(&b, &path, Vec3::Z, &[false], &bev, 1).unwrap();
    assert_solid(&c);
    assert_eq!(n(&c, TAG_BEVEL), 2);
    // Two chamfers of 0.02 x 0.02 / 2 along the length 2.
    assert!((sc.removed_volume - sp.removed_volume - 2.0 * 0.5 * 0.02 * 0.02 * 2.0).abs() < 1e-9, "{sc:?} {sp:?}");
    bev.edge_segs = 4;
    let (r, _) = groove_paths(&b, &path, Vec3::Z, &[false], &bev, 1).unwrap();
    assert_solid(&r);
    assert_eq!(n(&r, TAG_BEVEL), 8);
    // Too wide a bevel for the wall is refused.
    bev.edge_bevel = 0.2;
    assert!(groove_paths(&b, &path, Vec3::Z, &[false], &bev, 1).unwrap_err().contains("edge_bevel"));
}
