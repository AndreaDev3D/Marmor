//! E9: sharp marks honoured by smooth shading, custom split normals, Weighted Normal, Normal Edit,
//! and custom normals in `.glb` / `.obj`.

use marmor_core::fmath::Fmath;
use crate::uv_common;

use marmor_core::marks::{self, EdgeMark, FaceStrength};
use marmor_core::math::Vec3;
use marmor_core::normals::*;
use marmor_core::primitives::{make_box, make_cylinder};
use marmor_core::selector::{EdgeSelector, FaceSelector};
use marmor_core::PolyMesh;
use uv_common::assert_same_geometry;

fn near(a: Vec3, b: Vec3, tol: f64) -> bool {
    (a - b).len() < tol
}

fn corner_of(m: &PolyMesh, f: usize, p: Vec3) -> usize {
    m.faces[f].verts.iter().position(|&v| (m.verts[v] - p).len() < 1e-9).expect("corner")
}

fn face_up(m: &PolyMesh, n: Vec3) -> usize {
    (0..m.faces.len()).find(|&f| m.face_normal(f).normalized().dot(n) > 0.999).expect("face")
}

#[test]
fn sharp_marks_split_smooth_shading() {
    let mut m = make_cylinder(1.0, 2.0, 32, 0);
    m.smooth_angle_deg = Some(180.0);
    let top = face_up(&m, Vec3::Z);
    let soft = m.compute_corner_normals();
    assert!(soft[top][0].z < 0.9999, "fully smooth: the rim normals lean out ({:?})", soft[top][0]);
    let rim = EdgeSelector::parse_simple("top_rim").unwrap().select(&m);
    assert_eq!(marks::set_edge_marks(&mut m, EdgeMark::Sharp, Some(&rim), true), (32, 32));
    let hard = m.compute_corner_normals();
    for n in &hard[top] {
        assert!(near(*n, Vec3::Z, 1e-6), "{n:?}");
    }
    // Side corners on the top rim are horizontal now (the rim no longer blends with the cap);
    // the bottom rim is still smooth.
    let side = (0..m.faces.len()).find(|&f| m.face_normal(f).z.abs() < 0.1).unwrap();
    for (k, &v) in m.faces[side].verts.iter().enumerate() {
        if m.verts[v].z > 0.9 {
            assert!(hard[side][k].z.abs() < 1e-9);
        } else {
            assert!(hard[side][k].z < -0.1);
        }
    }
    // Flat shading ignores the marks; edges_sharper_than picks the 90-degree box edges.
    let b = make_box(1.0, 1.0, 1.0, 0);
    assert_eq!(edges_sharper_than(&b, 30.0).len(), 12);
    assert_eq!(edges_sharper_than(&b, 90.0).len(), 0);
}

#[test]
fn point_average_merge_split_and_from_faces() {
    let src = make_box(2.0, 2.0, 2.0, 0);
    let mut m = src.clone();
    let target = Vec3::new(0.0, 0.0, 5.0);
    let rep = point_normals(&mut m, target, None, false, false, 1.0).unwrap();
    assert_eq!(rep.corners, 24);
    assert_same_geometry(&src, &m);
    let n = m.compute_corner_normals();
    for (fi, f) in m.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            assert!(near(n[fi][ci], (target - m.verts[v]).normalized(), 1e-3));
        }
    }
    // Align: every selected vertex points from the selection centre (here: one direction).
    let mut a = src.clone();
    point_normals(&mut a, target, None, true, true, 1.0).unwrap();
    assert!(a.compute_corner_normals().iter().flatten().all(|n| near(*n, -Vec3::Z, 1e-3)));

    // Average by face area, per smooth fan: on an auto-smoothed box every corner is its own fan
    // (nothing changes); Shade Smooth makes one fan per vertex, (+-1, +-1, +-1) / sqrt(3).
    let mut flat_fans = src.clone();
    assert_eq!(average_normals(&mut flat_fans, AverageMode::FaceArea, 50.0, 0.01, None).unwrap().corners, 0);
    let mut c = src.clone();
    c.smooth_angle_deg = Some(180.0);
    average_normals(&mut c, AverageMode::FaceArea, 50.0, 0.01, None).unwrap();
    let nc = c.compute_corner_normals();
    for (fi, f) in c.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            let p = c.verts[v];
            assert!(near(nc[fi][ci], Vec3::new(p.x.signum(), p.y.signum(), p.z.signum()).normalized(), 1e-3));
        }
    }
    // Split back to face normals on the top vertices, then merge again.
    let top_verts: Vec<usize> = (0..c.verts.len()).filter(|&v| c.verts[v].z > 0.9).collect();
    split_normals(&mut c, Some(&top_verts)).unwrap();
    let ns = c.compute_corner_normals();
    let top = face_up(&c, Vec3::Z);
    assert!(ns[top].iter().all(|n| near(*n, Vec3::Z, 1e-3)));
    let bottom = face_up(&c, -Vec3::Z);
    assert!(ns[bottom].iter().all(|n| n.z < -0.5 && n.x.abs() > 0.5), "bottom untouched");
    merge_normals(&mut c, Some(&top_verts)).unwrap();
    let nm = c.compute_corner_normals();
    let p = Vec3::new(1.0, 1.0, 1.0);
    let mean = (Vec3::Z + Vec3::X + Vec3::Y).normalized();
    for (fi, f) in c.faces.iter().enumerate() {
        if let Some(ci) = f.verts.iter().position(|&v| (c.verts[v] - p).len() < 1e-9) {
            assert!(near(nm[fi][ci], mean, 1e-3), "{:?}", nm[fi][ci]);
        }
    }

    // From faces: the top face's normal on every corner of its vertices.
    let mut d = src;
    let dtop = face_up(&d, Vec3::Z);
    set_normals_from_faces(&mut d, &[dtop], false).unwrap();
    let nd = d.compute_corner_normals();
    for (fi, f) in d.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            if d.verts[v].z > 0.9 {
                assert!(near(nd[fi][ci], Vec3::Z, 1e-3));
            }
        }
    }
    assert!(set_normals_from_faces(&mut d, &[], false).is_err());
}

#[test]
fn weighted_normal_matches_blender_weighting() {
    // Corner (2, 1, 0.5) of a 4 x 2 x 1 box: face areas x=2, y=4, z=8.
    let src = make_box(4.0, 2.0, 1.0, 0);
    let p = Vec3::new(2.0, 1.0, 0.5);
    let at = |m: &PolyMesh| {
        let n = m.compute_corner_normals();
        let top = face_up(m, Vec3::Z);
        n[top][corner_of(m, top, p)]
    };
    let mut m = src.clone();
    weighted_normal(&mut m, &WeightedOptions::default()).unwrap();
    assert!(near(at(&m), Vec3::new(2.0, 4.0, 8.0).normalized(), 1e-6));
    // Blender's weight mapping: 75 -> (1.5 - 1) * 25 = 12.5 per step down -> 8, 4/12.5, 2/12.5^2;
    // 100 -> 32767, so only the largest face counts.
    let mut w = src.clone();
    weighted_normal(&mut w, &WeightedOptions { weight: 75.0, ..Default::default() }).unwrap();
    assert!(near(at(&w), Vec3::new(2.0 / 156.25, 4.0 / 12.5, 8.0).normalized(), 1e-6));
    let mut w = src.clone();
    weighted_normal(&mut w, &WeightedOptions { weight: 100.0, ..Default::default() }).unwrap();
    assert!(near(at(&w), Vec3::Z, 1e-4));
    // Corner angle mode: all corners are 90 degrees, so the plain mean.
    let mut a = src.clone();
    weighted_normal(&mut a, &WeightedOptions { mode: AverageMode::CornerAngle, ..Default::default() }).unwrap();
    assert!(near(at(&a), Vec3::new(1.0, 1.0, 1.0).normalized(), 1e-6));
    // Keep sharp: the box edges are sharper than the 30-degree auto smooth, so face normals stay.
    let mut k = src;
    weighted_normal(&mut k, &WeightedOptions { keep_sharp: true, ..Default::default() }).unwrap();
    assert!(near(at(&k), Vec3::Z, 1e-6));
    // Face strength: only the strongest faces around a vertex count.
    let mut s = make_box(2.0, 2.0, 2.0, 0);
    let top = face_up(&s, Vec3::Z);
    marks::set_face_strength(&mut s, &[top], FaceStrength::Strong);
    weighted_normal(&mut s, &WeightedOptions { face_influence: true, ..Default::default() }).unwrap();
    let ns = s.compute_corner_normals();
    for (fi, f) in s.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            if s.verts[v].z > 0.9 {
                assert!(near(ns[fi][ci], Vec3::Z, 1e-6));
            }
        }
    }
    assert_same_geometry(&make_box(2.0, 2.0, 2.0, 0), &s);
    assert!(weighted_normal(&mut s, &WeightedOptions { weight: 0.0, ..Default::default() }).is_err());
}

#[test]
fn normal_edit_radial_directional_and_mix() {
    let src = make_box(4.0, 2.0, 2.0, 0);
    let p = Vec3::new(2.0, 1.0, 1.0);
    let at = |m: &PolyMesh| {
        let n = m.compute_corner_normals();
        let top = face_up(m, Vec3::Z);
        n[top][corner_of(m, top, p)]
    };
    let base = NormalEditOptions { mix_factor: 1.0, mix_limit_deg: 180.0, ..Default::default() };
    // Ellipsoid through the box corners: normal (x / a^2, y / b^2, z / c^2) with a, b, c = 2, 1, 1.
    let mut r = src.clone();
    normal_edit(&mut r, &base).unwrap();
    assert!(near(at(&r), Vec3::new(0.5, 1.0, 1.0).normalized(), 1e-6));
    let t = Vec3::new(0.0, 0.0, 10.0);
    let mut d = src.clone();
    normal_edit(&mut d, &NormalEditOptions { mode: EditMode::Directional, target: Some(t), ..base.clone() }).unwrap();
    // Blender measures the vertex from the target, then points from there to the target.
    assert!(near(at(&d), (t * 2.0 - p).normalized(), 1e-6));
    let mut par = src.clone();
    normal_edit(&mut par, &NormalEditOptions { mode: EditMode::Directional, target: Some(t), parallel: true, ..base.clone() }).unwrap();
    assert!(par.compute_corner_normals().iter().flatten().all(|n| near(*n, Vec3::Z, 1e-6)));
    // Mix limit: no corner turns more than 10 degrees from its face normal.
    let mut lim = src;
    let before = lim.compute_corner_normals();
    normal_edit(&mut lim, &NormalEditOptions { mix_limit_deg: 10.0, ..base.clone() }).unwrap();
    let after = lim.compute_corner_normals();
    for (a, b) in before.iter().flatten().zip(after.iter().flatten()) {
        assert!(a.dot(*b).clamp(-1.0, 1.0).facos().to_degrees() < 10.0 + 1e-6);
    }
    assert!(normal_edit(&mut lim, &NormalEditOptions { mode: EditMode::Directional, ..base.clone() }).is_err());
}

#[test]
fn custom_normals_follow_rigid_moves_and_reach_glb_and_obj() {
    // Shade Smooth: one smooth fan per vertex, so its corners share one stored normal (Blender's
    // encoding gives corners of different fans slightly different normals).
    let mut m = make_box(2.0, 2.0, 2.0, 0);
    m.smooth_angle_deg = Some(180.0);
    point_normals(&mut m, Vec3::new(0.0, 0.0, 5.0), None, false, false, 1.0).unwrap();
    // Stored in face frames: a 90-degree turn about z turns the normals with the faces.
    let before = m.compute_corner_normals();
    let carry = marks::MarksCarry::take(&m);
    let mut r = m.clone();
    for v in r.verts.iter_mut() {
        *v = Vec3::new(-v.y, v.x, v.z);
    }
    if let Some(c) = carry {
        c.apply(&mut r);
    }
    let after = r.compute_corner_normals();
    for (a, b) in before.iter().flatten().zip(after.iter().flatten()) {
        assert!(near(Vec3::new(-a.y, a.x, a.z), *b, 1e-6));
    }
    // .obj: one vn per distinct normal (here one per vertex) and f v//vn.
    let obj = String::from_utf8(marmor_core::export::write_obj_bytes(&m).unwrap()).unwrap();
    assert_eq!(obj.lines().filter(|l| l.starts_with("vn ")).count(), 8);
    assert!(obj.lines().any(|l| l.starts_with("f ") && l.contains("//")));
    let top = face_up(&m, Vec3::Z);
    let n = m.compute_corner_normals()[top][0];
    assert!(obj.contains(&format!("vn {:.6} {:.6} {:.6}", n.x, n.y, n.z)));
    // .glb: the NORMAL accessor holds the custom normals (Y-up: (x, z, -y)).
    let glb = marmor_core::export::write_glb_bytes(&m, true).unwrap();
    let jlen = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let json: serde_json::Value = serde_json::from_slice(&glb[20..20 + jlen]).unwrap();
    let bin = &glb[20 + jlen + 8..];
    let acc = &json["accessors"][json["meshes"][0]["primitives"][0]["attributes"]["NORMAL"].as_u64().unwrap() as usize];
    let off = json["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize]["byteOffset"].as_u64().unwrap() as usize;
    let cnt = acc["count"].as_u64().unwrap() as usize;
    let normals: Vec<Vec3> = (0..cnt)
        .map(|i| {
            let r = |k: usize| f32::from_le_bytes(bin[off + i * 12 + k * 4..off + i * 12 + k * 4 + 4].try_into().unwrap()) as f64;
            Vec3::new(r(0), -r(2), r(1))
        })
        .collect();
    for want in m.compute_corner_normals().iter().flatten() {
        assert!(normals.iter().any(|g| near(*g, *want, 1e-5)), "{want:?} missing from the glb");
    }
    // Plain parts keep the old OBJ (no vn).
    let plain = String::from_utf8(marmor_core::export::write_obj_bytes(&make_box(1.0, 1.0, 1.0, 0)).unwrap()).unwrap();
    assert!(!plain.contains("vn "));
    let _ = FaceSelector::parse_simple("top");
}

/// Corner normals of `m` keyed by (vertex position, face normal), both rounded.
fn keyed_normals(m: &PolyMesh) -> Vec<([i64; 6], Vec3)> {
    let n = m.compute_corner_normals();
    let r = |x: f64, s: f64| (x * s).round() as i64;
    let mut out = Vec::new();
    for (fi, f) in m.faces.iter().enumerate() {
        let fnm = m.face_normal(fi).normalized();
        for (ci, &v) in f.verts.iter().enumerate() {
            let p = m.verts[v];
            out.push(([r(p.x, 1e4), r(p.y, 1e4), r(p.z, 1e4), r(fnm.x, 1e2), r(fnm.y, 1e2), r(fnm.z, 1e2)], n[fi][ci]));
        }
    }
    out.sort_by_key(|a| a.0);
    out
}

#[test]
fn obj_round_trip_keeps_smooth_shading_and_custom_normals() {
    use marmor_core::export::write_obj_bytes;
    use marmor_core::import::read_obj_bytes;
    let mut smooth = make_cylinder(1.0, 2.0, 16, 0);
    smooth.smooth_angle_deg = Some(180.0);
    let mut auto = make_cylinder(1.0, 2.0, 16, 0);
    auto.smooth_angle_deg = Some(30.0);
    let mut sharp = make_cylinder(1.0, 2.0, 16, 0);
    sharp.smooth_angle_deg = Some(180.0);
    let rim: Vec<(usize, usize)> = marmor_core::normals::edges_sharper_than(&sharp, 40.0);
    marks::set_edge_marks(&mut sharp, EdgeMark::Sharp, Some(&rim), true);
    let mut custom = make_box(2.0, 2.0, 2.0, 0);
    point_normals(&mut custom, Vec3::new(0.0, 0.0, 5.0), None, false, false, 1.0).unwrap();
    for (name, m) in [("smooth", &smooth), ("auto", &auto), ("sharp", &sharp), ("custom", &custom)] {
        let bytes = write_obj_bytes(m).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.lines().any(|l| l.starts_with("vn ")), "{name}: no vn");
        assert!(text.lines().any(|l| l.starts_with("s ")), "{name}: no s");
        let back = read_obj_bytes(&bytes).unwrap();
        let (a, b) = (keyed_normals(m), keyed_normals(&back));
        assert_eq!(a.len(), b.len(), "{name}");
        for ((ka, na), (kb, nb)) in a.iter().zip(&b) {
            assert_eq!(ka, kb, "{name}");
            assert!(near(*na, *nb, 1e-5), "{name}: {na:?} vs {nb:?}");
        }
    }
    // A flat part writes neither vn nor s lines; reading it back shades it flat (a file without
    // `s` lines keeps the import default, whose smoothing angle leaves the 90-degree box faceted).
    let flat = write_obj_bytes(&make_box(1.0, 1.0, 1.0, 0)).unwrap();
    let text = String::from_utf8(flat.clone()).unwrap();
    assert!(!text.contains("vn ") && !text.lines().any(|l| l.starts_with("s ")));
    let back = read_obj_bytes(&flat).unwrap();
    let n = back.compute_corner_normals();
    for (fi, f) in back.faces.iter().enumerate() {
        for &nc in &n[fi][..f.verts.len()] {
            assert!(near(nc, back.face_normal(fi).normalized(), 1e-9));
        }
    }
}

#[test]
fn obj_smoothing_groups_import_as_sharp_edges() {
    use marmor_core::import::read_obj_bytes;
    // A cube: top and bottom in group 1, the sides in group 2, no vn. Edges between the groups
    // are sharp; edges inside a group are smooth.
    let obj = "v -1 -1 -1\nv 1 -1 -1\nv 1 1 -1\nv -1 1 -1\nv -1 -1 1\nv 1 -1 1\nv 1 1 1\nv -1 1 1\n\
s 1\nf 1 4 3 2\nf 5 6 7 8\ns 2\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";
    let m = read_obj_bytes(obj.as_bytes()).unwrap();
    assert_eq!(m.smooth_angle_deg, Some(180.0));
    let sharp = marks::edge_marks(&m, EdgeMark::Sharp);
    // 8 cap edges sharp, the 4 vertical side edges smooth.
    assert_eq!(sharp.len(), 8, "{sharp:?}");
    let n = m.compute_corner_normals();
    for (fi, f) in m.faces.iter().enumerate() {
        let fnm = m.face_normal(fi).normalized();
        for &nc in &n[fi][..f.verts.len()] {
            if fnm.z.abs() > 0.9 {
                assert!(near(nc, fnm, 1e-9));
            } else {
                assert!(nc.z.abs() < 1e-9 && (nc.x.abs() - nc.y.abs()).abs() < 1e-9);
            }
        }
    }
    // `s off` everywhere: flat.
    let flat = obj.replace("s 1", "s off").replace("s 2", "s off");
    assert!(read_obj_bytes(flat.as_bytes()).unwrap().smooth_angle_deg.is_none());
}
