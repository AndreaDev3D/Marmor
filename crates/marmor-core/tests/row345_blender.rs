//! Row 345 (masks and face sets) against Blender 5.1: Init Face Sets in every mode, Face Set
//! Edit grow / shrink / delete geometry (`marmor_core::face_sets`), Mask From Cavity and Mask
//! From Boundary (`marmor_core::mask_from`).
//!
//! The fixture was made by `bl_row345.py` (kept in the parity handover): three loose parts (a
//! displaced ico sphere of triangles, an open cylinder with an n-gon cap, a wavy open grid)
//! exported as `row345.obj` and read back by Blender; the edge data (seams, sharp edges,
//! creases, bevel weights), materials, face sets and mask set by index; then each operator run
//! in Sculpt Mode. The positions are Blender's floats. Blender works in single precision and the
//! ports do the same arithmetic in the same order, so face sets must be equal and masks equal bit
//! for bit.

use marmor_core::attributes::{self as at, AttrType, Domain, Role};
use marmor_core::face_sets::{self as fs, InitMode};
use marmor_core::mask_from::{self as mfm, BoundaryMode, BoundaryOpts, CavityOpts, MixMode};
use marmor_core::math::Vec3;
use marmor_core::sculpt_pressure::{CurveMap, Handle};
use marmor_core::PolyMesh;
use serde_json::Value;

const OBJ: &str = include_str!("fixtures/row345/row345.obj");
const BLENDER: &str = include_str!("fixtures/row345/bl_row345.json");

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

fn pair(e: &Value) -> (usize, usize) {
    let a = e[0].as_u64().expect("a") as usize;
    let b = e[1].as_u64().expect("b") as usize;
    (a.min(b), a.max(b))
}

/// The fixture mesh with Blender's positions, edge data and materials (and no face sets).
fn setup() -> (PolyMesh, Value) {
    let bl: Value = serde_json::from_str(BLENDER).expect("fixture JSON");
    let mut mesh = marmor_core::import::read_obj_bytes(OBJ.as_bytes()).expect("fixture OBJ");
    let faces: Vec<Vec<usize>> = mesh.faces.iter().map(|f| f.verts.to_vec()).collect();
    assert_eq!(faces, faces_of(&bl["faces"]), "the OBJ reads back with Blender's faces");
    let verts = verts_of(&bl["verts"]);
    assert_eq!(verts.len(), mesh.verts.len());
    mesh.verts = verts;
    for (f, m) in mesh.faces.iter_mut().zip(ints(&bl["material"])) {
        f.mat_id = m as u16;
    }
    mesh.marks.seams = bl["seams"].as_array().expect("seams").iter().map(pair).collect();
    mesh.marks.sharp = bl["sharp"].as_array().expect("sharp").iter().map(pair).collect();
    mesh.marks.topo = marmor_core::marks::topo_hash(&mesh);
    for (name, key) in [(at::CREASE_EDGE, "crease"), (at::BEVEL_WEIGHT_EDGE, "bevel")] {
        let li = at::ensure_layer(&mut mesh, name, Domain::Edge, AttrType::Float, Role::Generic).expect("edge layer");
        let idx = at::edge_index(&at::mesh_edges(&mesh));
        for e in bl[key].as_array().expect("edge values") {
            let w = e[2].as_str().expect("weight").parse::<f32>().expect("number");
            mesh.attrs.layers[li].data[idx[&pair(e)]] = w;
        }
    }
    (mesh, bl)
}

fn with_face_sets(mesh: &PolyMesh, sets: &[i32]) -> PolyMesh {
    let mut m = mesh.clone();
    let li = at::ensure_layer(&mut m, marmor_core::shape_keys::FACE_SET, Domain::Face, AttrType::Int, Role::Generic).expect("face sets");
    m.attrs.layers[li].data = sets.iter().map(|&s| s as f32).collect();
    m
}

fn same_bits(name: &str, got: &[f32], want: &[f32]) {
    assert_eq!(got.len(), want.len(), "{name}: length");
    let bad: Vec<(usize, f32, f32)> = got.iter().zip(want).enumerate().filter(|(_, (g, w))| g.to_bits() != w.to_bits()).map(|(i, (g, w))| (i, *g, *w)).take(5).collect();
    assert!(bad.is_empty(), "{name}: vertices differ from Blender (index, Marmor, Blender): {bad:?}");
}

#[test]
fn init_face_sets_matches_blender_in_every_mode() {
    let (mesh, bl) = setup();
    let fs0 = ints(&bl["fs0"]);
    let mut checked = 0;
    for (mode, th) in [
        ("loose_parts", "0.5"),
        ("materials", "0.5"),
        ("normals", "0.5"),
        ("normals", "0.93"),
        ("uv_seams", "0.5"),
        ("creases", "0.5"),
        ("creases", "0.25"),
        ("sharp_edges", "0.5"),
        ("bevel_weight", "0.5"),
        ("bevel_weight", "0.8"),
        ("face_set_boundaries", "0.5"),
    ] {
        let m = if mode == "face_set_boundaries" { with_face_sets(&mesh, &fs0) } else { mesh.clone() };
        let got = fs::init(&m, InitMode::parse(mode).expect("mode"), th.parse::<f32>().expect("threshold"));
        let want = ints(&bl[format!("init_{mode}_{th}").as_str()]);
        assert_eq!(got, want, "init {mode} threshold {th}");
        checked += 1;
    }
    assert_eq!(checked, 11);
}

#[test]
fn face_set_edit_grow_shrink_and_delete_match_blender() {
    let (mesh, bl) = setup();
    let fs0 = ints(&bl["fs0"]);
    for id in [2, 3] {
        assert_eq!(fs::grow(&mesh, &fs0, id), ints(&bl[format!("edit_grow_{id}").as_str()]), "grow {id}");
        assert_eq!(fs::shrink(&mesh, &fs0, id), ints(&bl[format!("edit_shrink_{id}").as_str()]), "shrink {id}");
    }
    assert!(!fs::single_face_set(Some(&fs0)));
    let (out, removed) = fs::delete_geometry(&mesh, &fs0, 2);
    let want = &bl["delete_2"];
    assert_eq!(removed, fs0.iter().filter(|&&s| s == 2).count());
    let faces: Vec<Vec<usize>> = out.faces.iter().map(|f| f.verts.to_vec()).collect();
    assert_eq!(faces, faces_of(&want["faces"]), "faces after delete");
    assert_eq!(out.verts, verts_of(&want["verts"]), "vertices after delete");
    let kept: Vec<i32> = fs0.iter().copied().filter(|&s| s != 2).collect();
    assert_eq!(kept, ints(&want["fs"]), "face sets after delete");
}

#[test]
fn mask_from_cavity_matches_blender_bit_for_bit() {
    let (mesh, bl) = setup();
    let mask0 = floats(&bl["mask0"]);
    let linear = || CurveMap::new(&[(0.0, 0.0, Handle::Auto), (1.0, 1.0, Handle::Auto)], false).expect("curve");
    let custom = || {
        let pts: Vec<(f64, f64, Handle)> = bl["curve_points"]
            .as_array()
            .expect("points")
            .iter()
            .map(|p| (p[0].as_f64().expect("x"), p[1].as_f64().expect("y"), Handle::parse(p[2].as_str().expect("handle")).expect("handle")))
            .collect();
        CurveMap::new(&pts, false).expect("curve")
    };
    let d = CavityOpts::default();
    let cases: Vec<(&str, CavityOpts)> = vec![
        ("cav_default", d.clone()),
        ("cav_f13_b0", CavityOpts { factor: 1.3, blur_steps: 0, ..d.clone() }),
        ("cav_b5_inv", CavityOpts { blur_steps: 5, invert: true, ..d.clone() }),
        ("cav_f02_b1", CavityOpts { factor: 0.2, blur_steps: 1, ..d.clone() }),
        ("cav_mul", CavityOpts { mix_mode: MixMode::Multiply, mix_factor: 0.7, ..d.clone() }),
        ("cav_div", CavityOpts { mix_mode: MixMode::Divide, ..d.clone() }),
        ("cav_add", CavityOpts { mix_mode: MixMode::Add, mix_factor: 2.5, ..d.clone() }),
        ("cav_sub", CavityOpts { mix_mode: MixMode::Subtract, mix_factor: 0.3, ..d.clone() }),
        ("cav_curve_default", CavityOpts { curve: Some(linear()), ..d.clone() }),
        ("cav_curve", CavityOpts { curve: Some(custom()), ..d.clone() }),
        ("cav_curve_inv", CavityOpts { curve: Some(custom()), invert: true, factor: 0.9, ..d }),
    ];
    for (name, o) in cases {
        let mut m = mask0.clone();
        mfm::mask_from_cavity(&mesh, &mut m, &o);
        same_bits(name, &m, &floats(&bl[name]));
    }
}

#[test]
fn mask_from_boundary_matches_blender_bit_for_bit() {
    let (mesh, bl) = setup();
    let mask0 = floats(&bl["mask0"]);
    let fs0 = ints(&bl["fs0"]);
    let d = BoundaryOpts::default();
    let cases: Vec<(&str, BoundaryOpts, bool)> = vec![
        ("bnd_mesh_1", d, false),
        ("bnd_mesh_3", BoundaryOpts { propagation_steps: 3, ..d }, false),
        ("bnd_fs_1", BoundaryOpts { mode: BoundaryMode::FaceSets, ..d }, true),
        ("bnd_fs_4_mul", BoundaryOpts { mode: BoundaryMode::FaceSets, propagation_steps: 4, mix_mode: MixMode::Multiply, mix_factor: 0.6 }, true),
        ("bnd_fs_none", BoundaryOpts { mode: BoundaryMode::FaceSets, ..d }, false),
        ("bnd_mesh_2_sub", BoundaryOpts { propagation_steps: 2, mix_mode: MixMode::Subtract, ..d }, false),
    ];
    for (name, o, sets) in cases {
        let mut m = mask0.clone();
        mfm::mask_from_boundary(&mesh, &mut m, &o, if sets { Some(&fs0) } else { None });
        same_bits(name, &m, &floats(&bl[name]));
    }
}
