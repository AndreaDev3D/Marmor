//! Pen pressure on the sculpt brushes, against Blender 5.1 runs.
//!
//! The fixtures were made in Blender 5.1 (handover\hard\sculpt\bl: gen_pressure.py, bl_brush.py,
//! probe_curves.py): Essentials brushes with their own pressure settings unless a case sets them,
//! one stroke step per point through an orthographic front view, each point with its pressure;
//! custom pressure curves set point by point. `curve_blender.json` holds Blender's
//! `CurveMapping.evaluate` of four curves at x = k/40 with Extend Horizontal and Extrapolated
//! (unclipped; the brushes clip to 0..1, Use Clipping).
//! Blender's scripted stroke has no spacing: Marmor runs these with `spacing` = 2 (100 %), the
//! two-dab strokes have their points two radii apart.

use marmor_core::math::Vec3;
use marmor_core::sculpt::{sculpt, Brush, SculptOpts};
use marmor_core::sculpt_pressure::{CurveMap, Handle};
use marmor_core::PolyMesh;
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/sculpt_pressure/pressure_blender.json");
const CURVES: &str = include_str!("fixtures/sculpt_pressure/curve_blender.json");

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

/// `[[x, y, "AUTO"|"VECTOR"|"AUTO_CLAMPED"], ...]`.
fn curve(v: &Value, extrapolate: bool) -> CurveMap {
    let pts: Vec<(f64, f64, Handle)> = v
        .as_array()
        .expect("curve")
        .iter()
        .map(|p| {
            let p = p.as_array().expect("curve point");
            (p[0].as_f64().expect("x"), p[1].as_f64().expect("y"), Handle::parse(p[2].as_str().expect("handle")).expect("handle"))
        })
        .collect();
    CurveMap::new(&pts, extrapolate).expect("curve")
}

fn opts(c: &Value) -> SculptOpts {
    let brush = Brush::parse(c["marmor_brush"].as_str().expect("brush")).expect("brush name");
    let mut o = SculptOpts { brush, radius: c["radius"].as_f64().expect("radius"), spacing: Some(2.0), ..SculptOpts::default() };
    o.strength = c["strength"].as_f64();
    let pr: Vec<f64> = c["pressure"].as_array().expect("pressure").iter().map(|x| x.as_f64().expect("num")).collect();
    o.pressure.values = vec![pr];
    let f = &c["marmor"];
    o.pressure.strength = f["pressure_strength"].as_bool();
    o.pressure.size = f["pressure_size"].as_bool();
    match &f["pressure_hardness"] {
        Value::Bool(b) => o.pressure.hardness = *b,
        Value::String(s) if s == "invert" => (o.pressure.hardness, o.pressure.hardness_invert) = (true, true),
        _ => {}
    }
    if !f["strength_curve"].is_null() {
        o.pressure.strength_curve = Some(curve(&f["strength_curve"], true));
    }
    if !f["size_curve"].is_null() {
        o.pressure.size_curve = Some(curve(&f["size_curve"], true));
    }
    o
}

/// Cases where the older brush itself (not the pressure) still differs from Blender, with the
/// bound measured on 2026-12-16 and why.
const KNOWN: &[(&str, f64, &str)] = &[
    ("smooth_", 2.5e-2, "the older smooth brush moves about half as far as Blender's"),
    ("draw_two", 3.5e-4, "second dab: the older draw brush's dab differs from Blender's by about 1.4 %"),
    ("draw_size_two", 1e-3, "as draw_two"),
    ("layer_two", 8e-4, "second dab: layer height differs by about 2 %"),
];

fn known(name: &str) -> Option<(f64, &'static str)> {
    KNOWN.iter().filter(|(p, _, _)| name.starts_with(p)).max_by_key(|(p, _, _)| p.len()).map(|(_, t, why)| (*t, *why))
}

#[test]
fn pressure_curves_match_blender() {
    let refs: Value = serde_json::from_str(CURVES).expect("json");
    let defs: [(&str, &str); 4] = [
        ("s3", r#"[[0,0,"AUTO"],[0.5,0.2,"AUTO"],[1,1,"AUTO"]]"#),
        ("s4v", r#"[[0,0.1,"AUTO"],[0.3,0.6,"VECTOR"],[0.7,0.4,"AUTO"],[1,0.9,"AUTO"]]"#),
        ("clamp", r#"[[0,0,"AUTO_CLAMPED"],[0.4,0.8,"AUTO_CLAMPED"],[0.8,0.3,"AUTO_CLAMPED"],[1,1,"AUTO_CLAMPED"]]"#),
        ("partial", r#"[[0.2,0.1,"AUTO"],[0.6,0.9,"AUTO"]]"#),
    ];
    let mut worst = 0.0f64;
    for (name, pts) in defs {
        let pts: Value = serde_json::from_str(pts).expect("points");
        for (ext, extrapolate) in [("HORIZONTAL", false), ("EXTRAPOLATED", true)] {
            let c = curve(&pts, extrapolate);
            let want = refs[format!("{name}_{ext}")].as_array().expect("reference");
            for (k, w) in want.iter().enumerate() {
                let x = k as f64 / 40.0;
                // Python's CurveMap evaluate is unclipped; the brushes clip to 0..1.
                let d = (c.eval(x) - w.as_f64().expect("num").clamp(0.0, 1.0)).abs();
                assert!(d <= 1e-6, "{name} {ext} at {x}: marmor {} blender {}", c.eval(x), w);
                worst = worst.max(d);
            }
        }
    }
    println!("pressure curves: max difference {worst:.2e}");
}

#[test]
fn pressure_matches_blender() {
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
        let moved = c["moved"].as_object().expect("moved");
        let mut err = (0.0f64, 0usize);
        for (i, p) in out.verts.iter().enumerate() {
            let want = moved.get(&i.to_string()).map(v3).unwrap_or(m.verts[i]);
            let d = (*p - want).len();
            if d > err.0 {
                err = (d, i);
            }
        }
        let (e, v) = err;
        let want = moved.get(&v.to_string()).map(v3).unwrap_or(m.verts[v]);
        let (f, b) = (out.verts[v] - m.verts[v], want - m.verts[v]);
        report.push(format!("{name}: max {e:.2e} at v{v} marmor d=({:.5},{:.5},{:.5}) blender d=({:.5},{:.5},{:.5})", f.x, f.y, f.z, b.x, b.y, b.z));
        let (tol, why) = known(name).unwrap_or((1e-5, ""));
        if !why.is_empty() {
            report.push(format!("  known: {why} (bound {tol:.1e})"));
        }
        if e > tol {
            failed.push(name.to_string());
        }
    }
    println!("{}", report.join("\n"));
    assert!(failed.is_empty(), "cases over their bound: {failed:?}\n{}", report.join("\n"));
}
