//! Mask Filter (`marmor_core::mask_filter`) against Blender 5.1's `sculpt.mask_filter`.
//!
//! The fixture was made by `bl_mask_filter.py` (kept in the parity handover): a 16 x 8 UV sphere
//! exported as `sphere16.obj`, read back by Blender, a mask set per vertex, then each filter run
//! with Auto Iteration Count off (1 and 3 iterations) and once with it on. Blender's masks are
//! single precision; the port does the same arithmetic in the same order, so they must agree
//! bit for bit.

use marmor_core::fmath::Fmath;
use marmor_core::mask_filter::{self, MaskFilter};

const OBJ: &str = include_str!("fixtures/mask_filter/sphere16.obj");
const BLENDER: &str = include_str!("fixtures/mask_filter/bl_mask_filter.json");

fn floats(v: &serde_json::Value) -> Vec<f32> {
    v.as_array().expect("array").iter().map(|x| x.as_str().expect("string").parse::<f64>().expect("number") as f32).collect()
}

/// Marmor's mesh and, per Blender vertex, the Marmor vertex at the same position.
fn setup() -> (marmor_core::PolyMesh, serde_json::Value, Vec<usize>) {
    let mesh = marmor_core::import::read_obj_bytes(OBJ.as_bytes()).expect("fixture OBJ");
    let bl: serde_json::Value = serde_json::from_str(BLENDER).expect("fixture JSON");
    let verts: Vec<[f64; 3]> = bl["verts"]
        .as_array()
        .expect("verts")
        .iter()
        .map(|p| {
            let c = floats(p);
            [c[0] as f64, c[1] as f64, c[2] as f64]
        })
        .collect();
    assert_eq!(verts.len(), mesh.verts.len());
    let map: Vec<usize> = verts
        .iter()
        .map(|b| {
            let d = |i: usize| {
                let v = mesh.verts[i];
                (v.x - b[0]).powi(2) + (v.y - b[1]).powi(2) + (v.z - b[2]).powi(2)
            };
            let j = (0..mesh.verts.len()).min_by(|&i, &k| d(i).total_cmp(&d(k))).expect("a vertex");
            assert!(d(j) < 1e-10, "no Marmor vertex at Blender's {b:?}");
            j
        })
        .collect();
    (mesh, bl, map)
}

#[test]
fn every_filter_matches_blender_bit_for_bit() {
    let (mesh, bl, map) = setup();
    let n = mesh.verts.len();
    let mut start = vec![0f32; n];
    for (b, m) in floats(&bl["mask0"]).into_iter().enumerate() {
        start[map[b]] = m;
    }
    let mut checked = 0;
    for kind in ["smooth", "sharpen", "grow", "shrink", "contrast_increase", "contrast_decrease"] {
        for it in [1usize, 3] {
            let want = floats(&bl[format!("{kind}_{it}").as_str()]);
            let mut got = start.clone();
            mask_filter::apply(&mesh, &mut got, MaskFilter::parse(kind).expect("filter"), it);
            let mut moved = 0f32;
            for (b, w) in want.iter().enumerate() {
                let g = got[map[b]];
                assert_eq!(g.to_bits(), w.to_bits(), "{kind} x{it}: vertex {b} is {g}, Blender {w}");
                moved = moved.fmax((w - start[map[b]]).abs());
            }
            assert!(moved > 0.04, "{kind} x{it} should change the mask (moved {moved})");
            checked += 1;
        }
    }
    assert_eq!(checked, 12);
}

#[test]
fn auto_iteration_count_is_one_per_50000_vertices_plus_one() {
    let (mesh, bl, map) = setup();
    // Blender's default: iterations=5 is ignored, 114 vertices -> 1 iteration.
    assert_eq!(mask_filter::auto_iterations(mesh.verts.len()), 1);
    assert_eq!(mask_filter::auto_iterations(49_999), 1);
    assert_eq!(mask_filter::auto_iterations(50_000), 2);
    assert_eq!(mask_filter::auto_iterations(120_000), 3);
    let mut got = vec![0f32; mesh.verts.len()];
    for (b, m) in floats(&bl["mask0"]).into_iter().enumerate() {
        got[map[b]] = m;
    }
    mask_filter::apply(&mesh, &mut got, MaskFilter::Smooth, mask_filter::auto_iterations(mesh.verts.len()));
    for (b, w) in floats(&bl["smooth_auto5"]).iter().enumerate() {
        assert_eq!(got[map[b]].to_bits(), w.to_bits());
    }
}

#[test]
fn filter_names_and_errors() {
    for (s, k) in [("smooth", MaskFilter::Smooth), ("Increase Contrast", MaskFilter::ContrastIncrease), ("contrast-decrease", MaskFilter::ContrastDecrease)] {
        assert_eq!(MaskFilter::parse(s).expect("filter"), k);
    }
    assert!(MaskFilter::parse("blur").expect_err("unknown filter").contains("smooth, sharpen, grow, shrink"));
}
