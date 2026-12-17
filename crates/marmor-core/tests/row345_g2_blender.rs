//! Row 345 (masks and face sets), second group, against Blender 5.1: Face Set from Masked
//! (`marmor_core::face_sets::create_masked`), Init Mask and Mask by Color
//! (`marmor_core::mask_gen`), Mask Extract and Mask Slice (`marmor_core::mask_extract`).
//!
//! The fixture was made by `bl_row345_g2.py` (kept in the parity handover) on the mesh of the
//! first group (`row345.obj`, read back by Blender): a mask over a patch of each loose part, the
//! face sets of the first group, and colours set as sRGB on a point and a corner colour layer.
//! Init Mask seeds its hash with Blender's clock (whole seconds); the script records the clock
//! around each call and the test takes its whole seconds as the seed.
//!
//! Face sets, Init Mask and the slices must be equal. Mask by Color reads the colours in scene
//! linear: the sRGB conversion may differ from Blender's in the last bit, so the masks are
//! compared to 1e-5. Extract smooths in Blender's single precision but sums the neighbours in
//! another order, and the shrinkwrap and solidify that follow are compared as positions: within
//! 1e-5 (the measured difference is printed). In one extract case Blender's solidified shell
//! passes through itself; Marmor refuses that shell, and the test accepts the refusal only there.

use marmor_core::face_sets as fs;
use marmor_core::fmath::Fmath;
use marmor_core::mask_extract::{self as mx, ExtractOpts};
use marmor_core::mask_gen::{self as mg, ColorOpts, InitMode};
use marmor_core::math::Vec3;
use marmor_core::PolyMesh;
use serde_json::Value;
use std::collections::HashMap;

const OBJ: &str = include_str!("fixtures/row345/row345.obj");
const BLENDER: &str = include_str!("fixtures/row345/bl_row345_g2.json");

fn floats(v: &Value) -> Vec<f32> {
    v.as_array().expect("array").iter().map(|x| x.as_str().expect("string").parse::<f32>().expect("number")).collect()
}

fn ints(v: &Value) -> Vec<i32> {
    v.as_array().expect("array").iter().map(|x| x.as_i64().expect("int") as i32).collect()
}

fn faces_of(v: &Value) -> Vec<Vec<usize>> {
    v.as_array().expect("faces").iter().map(|f| f.as_array().expect("face").iter().map(|i| i.as_u64().expect("index") as usize).collect()).collect()
}

fn verts_of(v: &Value) -> Vec<Vec3> {
    v.as_array()
        .expect("verts")
        .iter()
        .map(|p| {
            let c = floats(p);
            Vec3::new(f64::from(c[0]), f64::from(c[1]), f64::from(c[2]))
        })
        .collect()
}

fn setup() -> (PolyMesh, Value) {
    let bl: Value = serde_json::from_str(BLENDER).expect("fixture JSON");
    let mut mesh = marmor_core::import::read_obj_bytes(OBJ.as_bytes()).expect("fixture OBJ");
    let faces: Vec<Vec<usize>> = mesh.faces.iter().map(|f| f.verts.to_vec()).collect();
    assert_eq!(faces, faces_of(&bl["faces"]), "the OBJ reads back with Blender's faces");
    mesh.verts = verts_of(&bl["verts"]);
    (mesh, bl)
}

/// A face as a cycle starting at its smallest vertex (winding kept).
fn canon(f: &[usize]) -> Vec<usize> {
    let i = (0..f.len()).min_by_key(|&i| f[i]).unwrap_or(0);
    f[i..].iter().chain(&f[..i]).copied().collect()
}

fn face_set_of(faces: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut v: Vec<Vec<usize>> = faces.iter().map(|f| canon(f)).collect();
    v.sort();
    v
}

#[test]
fn face_set_from_masked_matches_blender() {
    let (mesh, bl) = setup();
    let fs0 = ints(&bl["fs0"]);
    let mask = floats(&bl["maskA"]);
    let (got, n) = fs::create_masked(&mesh, Some(&fs0), &mask);
    assert_eq!(got, ints(&bl["create_masked_fs0"]), "with face sets");
    assert!(n > 0);
    let (got, _) = fs::create_masked(&mesh, None, &mask);
    assert_eq!(got, ints(&bl["create_masked_none"]), "without a face set layer");
}

#[test]
fn mask_init_matches_blender_bit_for_bit() {
    let (mesh, bl) = setup();
    let fs0 = ints(&bl["fs0"]);
    for (key, mode, sets) in [
        ("init_random_per_vertex_none", InitMode::RandomPerVertex, None),
        ("init_random_per_face_set_fs0", InitMode::RandomPerFaceSet, Some(&fs0[..])),
        ("init_random_per_face_set_none", InitMode::RandomPerFaceSet, None),
        ("init_random_per_loose_part_none", InitMode::RandomPerLoosePart, None),
    ] {
        let rec = &bl[key];
        let t0 = rec["t"][0].as_f64().expect("clock");
        let t1 = rec["t"][1].as_f64().expect("clock");
        let want = floats(&rec["mask"]);
        // Blender's seed is the clock's whole seconds during the call.
        let seeds: Vec<i32> = ((t0 as i32)..=(t1 as i32)).collect();
        let ok = seeds.iter().any(|&s| {
            let got = mg::mask_init(&mesh, mode, s, sets);
            got.iter().zip(&want).all(|(a, b)| a.to_bits() == b.to_bits())
        });
        assert!(ok, "{key}: no seed in {seeds:?} gives Blender's mask");
    }
}

fn srgb_rows(v: &Value) -> Vec<f32> {
    v.as_array().expect("colours").iter().flat_map(floats).collect()
}

#[test]
fn mask_by_color_matches_blender() {
    let (mesh, bl) = setup();
    let mask0 = floats(&bl["maskA"]);
    let pcol = mg::linear_point_colors(&mesh, &srgb_rows(&bl["pcol"]), false);
    let ccol = mg::linear_point_colors(&mesh, &srgb_rows(&bl["ccol"]), true);
    let picks: Vec<usize> = bl["picks"].as_array().expect("picks").iter().map(|x| x.as_u64().expect("index") as usize).collect();
    let mut worst = 0.0f32;
    let mut n = 0;
    for (pi, &v) in picks.iter().enumerate() {
        for (dname, cols) in [("p", &pcol), ("c", &ccol)] {
            for (cname, o) in [
                ("full", ColorOpts::default()),
                ("cont", ColorOpts { contiguous: true, ..Default::default() }),
                ("inv", ColorOpts { invert: true, threshold: 0.5, ..Default::default() }),
                ("pres", ColorOpts { preserve_previous_mask: true, threshold: 0.2, ..Default::default() }),
                ("cont_inv_pres", ColorOpts { contiguous: true, invert: true, preserve_previous_mask: true, ..Default::default() }),
            ] {
                let key = format!("mbc_{pi}_{dname}_{cname}");
                let want = floats(&bl[key.as_str()]);
                let mut got = mask0.clone();
                mg::mask_by_color(&mesh, &mut got, cols, v, &o);
                for (i, (a, b)) in got.iter().zip(&want).enumerate() {
                    let d = (a - b).abs();
                    assert!(d <= 1e-5, "{key}: vertex {i}: Marmor {a}, Blender {b}");
                    worst = worst.fmax(d);
                }
                n += 1;
            }
        }
    }
    assert_eq!(n, 20);
    println!("mask_by_color: largest difference {worst:e}");
}

fn mesh_faces(m: &PolyMesh) -> Vec<Vec<usize>> {
    m.faces.iter().map(|f| f.verts.to_vec()).collect()
}

#[test]
fn mask_slice_matches_blender() {
    let (mesh, bl) = setup();
    let fs0 = ints(&bl["fs0"]);
    let mask = floats(&bl["maskA"]);
    for (key, th, fill) in [("slice_fill", 0.5f32, true), ("slice_nofill", 0.5, false), ("slice_th03", 0.3, true)] {
        let rec = &bl[key];
        for (side, masked) in [("main", false), ("new", true)] {
            let s = mx::mask_slice(&mesh, &mask, th, fill, masked, 1).expect("slice");
            assert_eq!(s.mesh.verts, verts_of(&rec[side]["verts"]), "{key} {side}: vertices");
            // Blender writes the faces back in its memory-pool order; Marmor follows it.
            assert_eq!(mesh_faces(&s.mesh), faces_of(&rec[side]["faces"]), "{key} {side}: faces, order and winding");
            // Face sets: kept faces keep theirs; the fill faces get the next id on the sliced part
            // and none (0) on the new part.
            let sets: Vec<i32> = s.old_faces.iter().map(|o| o.map_or(0, |f| fs0[f])).collect();
            let want_sets = ints(&rec[format!("{side}_fs").as_str()]);
            // find_next_available_id: one above the largest left (the reduction starts at 1).
            let next = sets.iter().fold(1, |m, &s| m.max(s)) + 1;
            let mut got: HashMap<Vec<usize>, i32> = HashMap::new();
            for (f, &st) in s.mesh.faces.iter().zip(&sets) {
                let st = if st == 0 && !masked { next } else { st };
                got.insert(canon(&f.verts), st);
            }
            for (f, w) in faces_of(&rec[side]["faces"]).iter().zip(&want_sets) {
                assert_eq!(got.get(&canon(f)), Some(w), "{key} {side}: face set of {f:?}");
            }
        }
    }
}

/// For every point of `a`, the distance to the nearest point of `b`: the largest.
fn one_way(a: &[Vec3], b: &[Vec3]) -> f64 {
    a.iter().map(|p| b.iter().map(|q| (*p - *q).len()).fold(f64::INFINITY, |m, d| m.fmin(d))).fold(0.0, |m, d| m.fmax(d))
}

/// Positions within 1e-5 both ways, and the faces (winding included) through the nearest-vertex
/// map. Returns the largest position difference.
fn same_mesh(key: &str, got: &PolyMesh, want: &Value) -> f64 {
    let wv = verts_of(&want["verts"]);
    let wf = faces_of(&want["faces"]);
    assert_eq!(got.verts.len(), wv.len(), "{key}: vertex count");
    assert_eq!(got.faces.len(), wf.len(), "{key}: face count");
    let d = one_way(&got.verts, &wv).fmax(one_way(&wv, &got.verts));
    assert!(d <= 1e-5, "{key}: positions differ from Blender's by {d:e}");
    let map: Vec<usize> = wv
        .iter()
        .map(|p| (0..got.verts.len()).min_by(|&i, &j| (got.verts[i] - *p).len().total_cmp(&(got.verts[j] - *p).len())).expect("vertex"))
        .collect();
    let mapped: Vec<Vec<usize>> = wf.iter().map(|f| f.iter().map(|&v| map[v]).collect()).collect();
    assert_eq!(face_set_of(&mesh_faces(got)), face_set_of(&mapped), "{key}: faces and winding");
    d
}

#[test]
fn mask_extract_matches_blender() {
    let (mesh, bl) = setup();
    let mask = floats(&bl["maskA"]);
    let mut worst = 0.0f64;
    let mut refused = 0;
    for (key, th, o) in [
        ("ext_noshrink", 0.5f32, ExtractOpts { apply_shrinkwrap: false, add_solidify: false, ..Default::default() }),
        ("ext_nosolid", 0.5, ExtractOpts { add_solidify: false, ..Default::default() }),
        ("ext_plain", 0.5, ExtractOpts { add_boundary_loop: false, smooth_iterations: 0, ..Default::default() }),
        ("ext_default", 0.5, ExtractOpts::default()),
        ("ext_th03_s2", 0.3, ExtractOpts { smooth_iterations: 2, ..Default::default() }),
    ] {
        let rec = &bl[key];
        // The new object's own mesh: before Blender's Solidify modifier.
        let open = mx::mask_extract(&mesh, &mask, th, &ExtractOpts { add_solidify: false, ..o }, 1).expect("extract");
        worst = worst.fmax(same_mesh(&format!("{key} (mesh)"), &open, &rec["mesh"]));
        if !o.add_solidify {
            continue;
        }
        match mx::mask_extract(&mesh, &mask, th, &o, 1) {
            Ok(got) => worst = worst.fmax(same_mesh(&format!("{key} (solidified)"), &got, &rec["eval"])),
            Err(e) => {
                // Marmor's Solidify refuses shells that pass through each other; Blender keeps them.
                assert!(e.contains("pass through each other"), "{key}: {e}");
                let want = &rec["eval"];
                let mut m = PolyMesh::new();
                m.verts = verts_of(&want["verts"]);
                for f in faces_of(&want["faces"]) {
                    m.add_face(smallvec::SmallVec::from_slice(&f), 1, None);
                }
                let (c, _) = marmor_core::boolean::check_self_intersections_with_witness(&m, marmor_core::boolean::SELF_INTERSECTION_BUDGET);
                assert!(matches!(c, marmor_core::boolean::OverlapCheck::Overlap), "{key}: Marmor refused a shell Blender makes without crossings");
                refused += 1;
            }
        }
    }
    assert_eq!(refused, 1, "the plain extract of the fixture (no boundary loop) is the one Blender lets cross itself");
    println!("mask_extract: largest position difference {worst:e}");
}
