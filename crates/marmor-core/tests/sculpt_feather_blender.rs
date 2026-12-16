//! Blender's symmetry feather on the older brushes, against Blender 5.1 runs.
//!
//! Sculpt's Symmetry Feather (on by default) divides a symmetric stroke's strength by how much
//! the mirrored dabs overlap (`calc_symmetry_feather` in sculpt.cc). The fixture was made by
//! `bl_brush.py` (handover\hard\sculpt\bl, gen_feather.py): Essentials Draw, Layer,
//! Inflate/Deflate, Smooth and Grab, one dab (grab: one drag) with and without X symmetry at
//! three distances from the mirror plane, one step per stroke point through an orthographic front
//! view. Blender's scripted stroke has no spacing (overlap factor 1): Marmor runs these with
//! `spacing` = 2 (100 %), where Space Attenuation is 1 too.

use marmor_core::math::Vec3;
use marmor_core::sculpt::{sculpt, Brush, SculptOpts};
use marmor_core::PolyMesh;
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/sculpt_feather/feather_blender.json");

fn mesh(m: &Value) -> PolyMesh {
    let mut out = PolyMesh::new();
    for v in m["verts"].as_array().expect("verts") {
        let c: Vec<f64> = v.as_array().expect("vert").iter().map(|x| x.as_f64().expect("num")).collect();
        out.add_vert(Vec3::new(c[0], c[1], c[2]));
    }
    for f in m["faces"].as_array().expect("faces") {
        let f: Vec<usize> = f.as_array().expect("face").iter().map(|x| x.as_u64().expect("index") as usize).collect();
        out.add_face(f, 0, None);
    }
    out.surface = true;
    out
}

fn v3(v: &Value) -> Vec3 {
    let c: Vec<f64> = v.as_array().expect("point").iter().map(|x| x.as_f64().expect("num")).collect();
    Vec3::new(c[0], c[1], c[2])
}

fn opts(c: &Value) -> SculptOpts {
    let brush = Brush::parse(c["marmor_brush"].as_str().expect("brush")).expect("brush name");
    let mut o = SculptOpts { brush, radius: c["radius"].as_f64().expect("radius"), spacing: Some(2.0), ..SculptOpts::default() };
    if let Some(s) = c["symmetry"].as_str() {
        o.symmetry = [s.contains('x'), s.contains('y'), s.contains('z')];
    }
    o
}

/// Cases where the older brush itself (not the feather) still differs from Blender, with the
/// bound measured on 2026-12-16 (the same with and without symmetry) and why. The symmetric cases
/// of these brushes moved from 1.2e-2..4.3e-2 (no feather) to within these bounds.
const KNOWN: &[(&str, f64, &str)] = &[
    ("draw_path_", 7.5e-4, "second dab: the older draw brush's dab differs from Blender's by about 1.4 %"),
    ("layer_path_", 8.0e-4, "second dab: layer height differs by about 2 %"),
    ("inflate_path_", 2.0e-4, "second dab differs by about 1.5 %"),
    ("inflate_near", 2.0e-3, "inflate's mirrored pass uses normals of the first pass's result (Blender: stroke-start normals)"),
    ("inflate_path_near", 2.0e-3, "as inflate_near"),
    ("inflate_mid", 2.0e-4, "as inflate_near"),
    ("smooth_", 2.5e-2, "the older smooth brush moves about half as far as Blender's"),
];

fn known(name: &str) -> Option<(f64, &'static str)> {
    // The longest matching prefix wins.
    KNOWN.iter().filter(|(p, _, _)| name.starts_with(p)).max_by_key(|(p, _, _)| p.len()).map(|(_, t, why)| (*t, *why))
}

/// Largest distance from Blender's positions, and where.
fn compare(c: &Value, m: &PolyMesh, out: &PolyMesh) -> (f64, usize) {
    let moved = c["moved"].as_object().expect("moved");
    let mut err = (0.0f64, 0usize);
    for (i, p) in out.verts.iter().enumerate() {
        let want = moved.get(&i.to_string()).map(v3).unwrap_or(m.verts[i]);
        let d = (*p - want).len();
        if d > err.0 {
            err = (d, i);
        }
    }
    err
}

#[test]
fn symmetry_feather_matches_blender() {
    let fx: Value = serde_json::from_str(FIXTURE).expect("json");
    let mut report = Vec::new();
    let mut failed = Vec::new();
    for c in fx["cases"].as_array().expect("cases") {
        let name = c["name"].as_str().expect("name");
        let m = mesh(&fx["meshes"][c["mesh"].as_str().expect("mesh")]);
        let pts: Vec<Vec3> = c["points"].as_array().expect("points").iter().map(v3).collect();
        let out = match sculpt(&m, &[pts], &opts(c), None, 1) {
            Ok((out, _)) => out,
            Err(e) => {
                report.push(format!("{name}: ERROR {e}"));
                failed.push(name.to_string());
                continue;
            }
        };
        let (err, v) = compare(c, &m, &out);
        let moved = c["moved"].as_object().expect("moved");
        let want = moved.get(&v.to_string()).map(v3).unwrap_or(m.verts[v]);
        let (f, b) = (out.verts[v] - m.verts[v], want - m.verts[v]);
        report.push(format!(
            "{name}: max {err:.2e} at v{v} marmor d=({:.5},{:.5},{:.5}) blender d=({:.5},{:.5},{:.5})",
            f.x, f.y, f.z, b.x, b.y, b.z
        ));
        let (tol, why) = known(name).unwrap_or((1e-5, ""));
        if !why.is_empty() {
            report.push(format!("  known: {why} (bound {tol:.1e})"));
        }
        if err > tol {
            failed.push(name.to_string());
        }
    }
    println!("{}", report.join("\n"));
    assert!(failed.is_empty(), "cases over their bound: {failed:?}\n{}", report.join("\n"));
}
