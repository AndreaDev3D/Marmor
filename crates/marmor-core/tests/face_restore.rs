//! `marmor_core::face_restore`: booleans give back the operands' polygons (untouched faces with
//! the same vertex loop, cut faces as one polygon per flat piece), keep tags and materials, and
//! fall back to the kernel's triangles when merging would change the solid.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::{boolean_op, has_self_intersections, BoolOp};
use marmor_core::face_restore::{restore_polygons, FaceSource, KeepTriangles};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::{Material, PolyMesh};
use marmor_core::primitives::{make_box, make_cylinder, make_sphere};
use std::collections::HashMap;
use std::time::Instant;

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid() && inv.boundary_edges == 0, "{name}: {inv:?}");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

fn loop_key(m: &PolyMesh, fi: usize) -> Vec<[u64; 3]> {
    let mut k: Vec<[u64; 3]> = m.faces[fi].verts.iter().map(|&v| {
        let p = m.verts[v];
        [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]
    }).collect();
    let s = (0..k.len()).min_by_key(|&i| k[i]).unwrap_or(0);
    k.rotate_left(s);
    k
}

fn kept(before: &PolyMesh, after: &PolyMesh) -> usize {
    let idx: HashMap<Vec<[u64; 3]>, usize> = (0..after.faces.len()).map(|f| (loop_key(after, f), f)).collect();
    (0..before.faces.len()).filter(|&f| idx.contains_key(&loop_key(before, f))).count()
}

#[test]
fn corner_cut_restores_untouched_faces_exactly() {
    let b = make_box(2.0, 2.0, 2.0, 1);
    let mut c = make_box(1.0, 1.0, 1.0, 2);
    c.translate(Vec3::new(1.0, 1.0, 1.0));
    let out = boolean_op(&b, &c, BoolOp::Difference, Some("notch"), 3).expect("cut");
    assert_solid("notch", &out);
    // Three untouched sides, three L-shaped hexagons, three notch walls: 9 faces, no triangles.
    assert_eq!(out.faces.len(), 9);
    assert!(out.faces.iter().all(|f| f.verts.len() >= 4));
    assert_eq!(kept(&b, &out), 3);
    let v = out.signed_volume();
    assert!((v - 7.875).abs() < 1e-9, "{v}"); // 8 less the 0.5-cube corner
    // The notch walls come from the cutter: its tag, faces turned inward.
    assert_eq!(out.faces.iter().filter(|f| f.has_tag("bool:notch")).count(), 3);
}

#[test]
fn plate_caps_are_four_polygons_and_materials_survive() {
    let b = make_box(2.0, 2.0, 0.4, 1);
    let mut c = make_cylinder(0.4, 1.0, 32, 2);
    let red = Material { name: "red".into(), ..Default::default() };
    c.assign_material(red, None);
    let out = boolean_op(&b, &c, BoolOp::Difference, None, 3).expect("cut");
    assert_solid("plate", &out);
    assert_eq!((out.verts.len(), out.faces.len()), (72, 44));
    // Each cap with the hole is split by the four diagonal cuts (plate corner to the hole's 45
    // degree points, all of one length): four 11-gons per side, symmetric like the part. (Before
    // the cuts were chosen by length alone: two polygons per cap, split where the vertex order
    // fell.)
    let caps: Vec<usize> = (0..out.faces.len()).filter(|&f| out.face_normal(f).z.abs() > 0.99).collect();
    assert_eq!(caps.len(), 8);
    assert!(caps.iter().all(|&f| out.faces[f].verts.len() == 11));
    // Hole wall: the cylinder's 32 quads cut to the plate, in the cutter's material.
    let red_id = out.materials.iter().position(|m| m.name == "red").expect("material kept") as u16;
    let wall: Vec<&marmor_core::mesh::Face> = out.faces.iter().filter(|f| f.mat_id == red_id).collect();
    assert_eq!(wall.len(), 32);
    assert!(wall.iter().all(|f| f.verts.len() == 4));
}

#[test]
fn union_of_touching_boxes_and_sphere_cut() {
    let a = make_box(1.0, 1.0, 1.0, 1);
    let mut b = make_box(1.0, 1.0, 1.0, 2);
    b.translate(Vec3::new(1.0, 0.0, 0.0));
    let u = boolean_op(&a, &b, BoolOp::Union, None, 3).expect("union");
    assert_solid("union", &u);
    assert_eq!((u.verts.len(), u.faces.len()), (12, 10));
    // A sphere cut at a corner: the quads away from the cutter are the sphere's own.
    let s = make_sphere(1.0, 48, 24, 1);
    let mut k = make_box(1.0, 1.0, 1.0, 2);
    k.translate(Vec3::new(0.7, 0.7, 0.7));
    let out = boolean_op(&s, &k, BoolOp::Difference, None, 3).expect("cut");
    assert_solid("sphere", &out);
    assert!(kept(&s, &out) >= 1060, "{}", kept(&s, &out));
    assert!(out.faces.len() < s.faces.len());
}

#[test]
fn restore_contract_nothing_to_merge_and_keep_triangles() {
    // Every face from a different source: nothing to merge.
    let b = make_box(1.0, 1.0, 1.0, 1);
    let prov: Vec<Option<FaceSource>> = (0..b.faces.len()).map(|f| Some(FaceSource { src: 0, face: f as u32 })).collect();
    assert!(restore_polygons(&b, &prov, &[&b]).is_none());
    // A triangulated box with its sources: the quads come back exactly.
    let t = b.triangulated();
    let prov: Vec<Option<FaceSource>> = (0..t.faces.len()).map(|f| Some(FaceSource { src: 0, face: (f / 2) as u32 })).collect();
    let (r, st) = restore_polygons(&t, &prov, &[&b]).expect("restored");
    assert_eq!((st.whole, r.faces.len()), (6, 6));
    assert_eq!(kept(&b, &r), 6);
    // While a KeepTriangles guard lives, booleans keep the kernel's triangles.
    let mut c = make_box(1.0, 1.0, 1.0, 2);
    c.translate(Vec3::new(0.5, 0.5, 0.5));
    let tri = {
        let _g = KeepTriangles::new();
        boolean_op(&b, &c, BoolOp::Difference, None, 3).expect("cut")
    };
    assert!(tri.faces.iter().all(|f| f.verts.len() == 3));
    let poly = boolean_op(&b, &c, BoolOp::Difference, None, 3).expect("cut");
    assert_eq!(poly.faces.len(), 9);
    assert!((tri.signed_volume() - poly.signed_volume()).abs() < 1e-12);
}

/// Cost of the restore on a ~10k-face operand (run with `--ignored --nocapture`).
#[test]
#[ignore]
fn restore_cost_on_ten_thousand_faces() {
    let s = marmor_core::mesh_tools::subdivide(&make_sphere(1.0, 72, 36, 1), 1, 1_000_000, 1).expect("subdivide");
    let mut k = make_box(1.0, 1.0, 1.0, 2);
    k.translate(Vec3::new(0.7, 0.7, 0.7));
    let c = make_cylinder(0.3, 3.0, 64, 3);
    for (name, tool) in [("box", &k), ("cyl", &c)] {
        let time = |keep: bool| {
            let mut best = f64::INFINITY;
            let mut faces = 0;
            for _ in 0..15 {
                let t0 = Instant::now();
                let out = if keep {
                    let _g = KeepTriangles::new();
                    boolean_op(&s, tool, BoolOp::Difference, None, 4).expect("cut")
                } else {
                    boolean_op(&s, tool, BoolOp::Difference, None, 4).expect("cut")
                };
                best = best.fmin(t0.elapsed().as_secs_f64());
                faces = out.faces.len();
            }
            (best, faces)
        };
        let (raw, fr) = time(true);
        let (full, ff) = time(false);
        let out = boolean_op(&s, tool, BoolOp::Difference, None, 4).expect("cut");
        eprintln!("{name}: {} faces in; triangles {raw:.4}s ({fr} faces), restored {full:.4}s ({ff} faces, {} kept), x{:.2}", s.faces.len(), kept(&s, &out), full / raw);
    }
}
