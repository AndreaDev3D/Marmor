//! Sculpt Expand (`marmor_core::sculpt_expand`) against Blender 5.1's `sculpt.expand`.
//!
//! The fixture was made by `bl_expand.py` (kept in the parity handover): Blender opens each mesh
//! (a 16 x 16 UV sphere, an open 10 x 10 grid, a subdivided cube with face sets), starts Expand
//! with the Shift+A keymap item (its properties set per case) at one vertex, moves the cursor to
//! a second vertex and clicks; the mask or face sets are then read back. Symmetry is off. The
//! meshes are read here in the OBJ's own vertex and face order, which is Blender's.

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::sculpt_expand::{self as ex, Falloff, Opts, Target};
use marmor_core::PolyMesh;

const BLENDER: &str = include_str!("fixtures/expand/bl_expand.json");

fn obj(name: &str) -> PolyMesh {
    let text = match name {
        "sphere" => include_str!("fixtures/expand/sphere.obj"),
        "grid" => include_str!("fixtures/expand/grid.obj"),
        "cube" => include_str!("fixtures/expand/cube.obj"),
        o => panic!("no fixture {o}"),
    };
    let mut m = PolyMesh::new();
    for l in text.lines() {
        let t: Vec<&str> = l.split_whitespace().collect();
        match t.first() {
            Some(&"v") => {
                let c: Vec<f64> = t[1..4].iter().map(|x| x.parse::<f64>().expect("number")).collect();
                m.add_vert(Vec3::new(c[0], c[1], c[2]));
            }
            Some(&"f") => {
                let f: Vec<usize> = t[1..].iter().map(|x| x.split('/').next().expect("index").parse::<usize>().expect("index") - 1).collect();
                m.add_face(f, 0, None);
            }
            _ => {}
        }
    }
    m
}

/// Blender's face under the cursor at the start: the cases look along +y (front view), so the
/// face of the start vertex that faces -y most.
fn face_under(m: &PolyMesh, v: usize) -> usize {
    let mut best = (f64::MAX, usize::MAX);
    for (fi, f) in m.faces.iter().enumerate() {
        if !f.verts.contains(&v) {
            continue;
        }
        let k = f.verts.len();
        let mut n = Vec3::ZERO;
        for i in 0..k {
            n += m.verts[f.verts[i]].cross(m.verts[f.verts[(i + 1) % k]]);
        }
        let y = n.y / n.len();
        if y < 0.0 && y < best.0 {
            best = (y, fi);
        }
    }
    best.1
}

fn flag(kw: &serde_json::Value, k: &str) -> bool {
    kw.get(k).and_then(|v| v.as_bool()).unwrap_or(false)
}

#[test]
fn every_case_matches_blender() {
    let bl: serde_json::Value = serde_json::from_str(BLENDER).expect("json");
    let cases = bl["cases"].as_object().expect("cases");
    assert_eq!(cases.len(), 18);
    for (name, c) in cases {
        let m = obj(c["file"].as_str().expect("file"));
        let (start, end) = (c["start"].as_u64().expect("start") as usize, c["end"].as_u64().expect("end") as usize);
        let kw = &c["kw"];
        let mut o = Opts { falloff: Falloff::parse(kw["falloff_type"].as_str().expect("falloff")).expect("falloff"), ..Opts::default() };
        o.target = if kw.get("target").and_then(|t| t.as_str()) == Some("FACE_SETS") { Target::FaceSets } else { Target::Mask };
        o.invert = flag(kw, "invert");
        o.preserve = flag(kw, "use_mask_preserve");
        o.gradient = flag(kw, "use_falloff_gradient");
        o.modify_active = flag(kw, "use_modify_active");
        let floats = |v: &serde_json::Value| -> Option<Vec<f32>> { v.as_array().map(|a| a.iter().map(|x| x.as_f64().expect("float") as f32).collect()) };
        let ints = |v: &serde_json::Value| -> Option<Vec<i32>> { v.as_array().map(|a| a.iter().map(|x| x.as_i64().expect("int") as i32).collect()) };
        let mut mask = floats(&c["mask0"]).unwrap_or_else(|| vec![0.0; m.verts.len()]);
        let mut sets = ints(&c["face_sets0"]).unwrap_or_else(|| vec![1; m.faces.len()]);
        let rep = ex::expand(&m, &mut mask, &mut sets, start, Some(end), Some(face_under(&m, start)), &o).expect("expand");
        // Blender enables nothing in cube_afs (the end lies in the active set, which Active Face Set
        // leaves out); every other case enables something.
        assert_eq!(rep.enabled == 0, name == "cube_afs", "{name}: {} enabled", rep.enabled);
        match o.target {
            Target::Mask => {
                let want = floats(&c["mask"]).expect("mask");
                let mut worst = 0f32;
                for (v, w) in want.iter().enumerate() {
                    assert_eq!(mask[v] > 0.0, *w > 0.0, "{name}: vertex {v} is {} in Marmor, {w} in Blender", mask[v]);
                    worst = worst.fmax((mask[v] - w).abs());
                }
                // The gradient divides in single precision; Blender's operation order differs by
                // a rounding step.
                let tol = if o.gradient { 5e-7 } else { 0.0 };
                assert!(worst <= tol, "{name}: mask differs from Blender's by {worst}");
            }
            Target::FaceSets => {
                let want = ints(&c["face_sets"]).expect("face sets");
                let bad: Vec<usize> = (0..want.len()).filter(|&f| sets[f] != want[f]).collect();
                assert!(bad.is_empty(), "{name}: faces {bad:?} differ from Blender ({} of {})", bad.len(), want.len());
            }
        }
    }
}

#[test]
fn a_start_on_an_open_boundary_uses_boundary_topology_as_blender() {
    let m = obj("grid");
    let mut mask = vec![0.0; m.verts.len()];
    let mut sets = vec![1; m.faces.len()];
    let rep = ex::expand(&m, &mut mask, &mut sets, 55, Some(71), None, &Opts::default()).expect("expand");
    assert_eq!(rep.falloff, Some(Falloff::BoundaryTopology));
}

#[test]
fn no_end_enables_everything_and_invert_nothing() {
    let m = obj("sphere");
    let n = m.verts.len();
    let (mut mask, mut sets) = (vec![0.0; n], vec![1; m.faces.len()]);
    ex::expand(&m, &mut mask, &mut sets, 136, None, None, &Opts::default()).expect("expand");
    assert!(mask.iter().all(|&x| x == 1.0));
    let o = Opts { invert: true, ..Opts::default() };
    ex::expand(&m, &mut mask, &mut sets, 136, None, None, &o).expect("expand");
    assert!(mask.iter().all(|&x| x == 0.0));
    let o = Opts { target: Target::FaceSets, ..Opts::default() };
    let rep = ex::expand(&m, &mut mask, &mut sets, 136, None, None, &o).expect("expand");
    assert_eq!(rep.face_set, Some(2));
    assert!(sets.iter().all(|&s| s == 2));
}

#[test]
fn falloff_names_and_errors() {
    for (s, f) in [("geodesic", Falloff::Geodesic), ("Topology Diagonals", Falloff::TopologyDiagonals), ("active-face-set", Falloff::ActiveFaceSet)] {
        assert_eq!(Falloff::parse(s).expect("name"), f);
    }
    assert!(Falloff::parse("radial").expect_err("bad").contains("geodesic, topology"));
}
