//! The Cloth brush (`sculpt(..., brush=Cloth)`) against Blender 5.1's Cloth brush.
//!
//! The fixture was made by `bl_brush.py` and `gen_cloth.py` (kept in the parity handover,
//! handover\hard\sculpt\bl): Blender builds each mesh from the same vertex and face lists,
//! activates the Essentials "Drag Cloth" brush, sets the deform type and options (the values of
//! the Essentials brush for that deform type unless the case changes them), hovers the stroke
//! start and runs `sculpt.brush_stroke` with one step per stroke point through an orthographic
//! front view, the path kept in the view plane through the stroke start. The fixture keeps
//! Blender's positions of the vertices that moved; every other vertex must stay.
//!
//! Options equal to Marmor's per-deform defaults are left unset, so the defaults are checked too.

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::sculpt::{sculpt, Brush, Falloff, SculptOpts};
use marmor_core::sculpt_cloth::{essentials_strength, ClothArea, ClothDeform, ClothForceFalloff, ClothOpts};
use marmor_core::PolyMesh;
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/sculpt_cloth/cloth_blender.json");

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
    // An open grid or tube is a surface (Marmor's grid() and plane() parts are).
    out.surface = marmor_core::invariants::MeshInvariants::compute(&out).boundary_edges > 0;
    out
}

fn v3(v: &Value) -> Vec3 {
    let c: Vec<f64> = v.as_array().expect("point").iter().map(|x| x.as_f64().expect("num")).collect();
    Vec3::new(c[0], c[1], c[2])
}

/// Blender's f32 option value as the f64 Marmor would be given (shortest decimal).
fn num(v: &Value) -> f64 {
    let x = v.as_f64().expect("num");
    format!("{}", x as f32).parse().expect("f32")
}

pub fn opts(c: &Value) -> SculptOpts {
    let mut o = SculptOpts { brush: Brush::Cloth, radius: c["radius"].as_f64().expect("radius"), ..SculptOpts::default() };
    o.add = c["mode"].as_str() != Some("INVERT");
    let p = &c["props"];
    let deform = ClothDeform::parse(p["cloth_deform_type"].as_str().expect("deform")).expect("deform");
    let mut co = ClothOpts { deform, ..ClothOpts::default() };
    let d = co.resolve();
    let ff = ClothForceFalloff::parse(&p["cloth_force_falloff_type"].as_str().expect("ff").to_ascii_lowercase()).expect("ff");
    if ff != d.force_falloff {
        co.force_falloff = Some(ff);
    }
    let area = ClothArea::parse(&p["cloth_simulation_area_type"].as_str().expect("area").to_ascii_lowercase()).expect("area");
    if area != d.area {
        co.area = Some(area);
    }
    let set = |x: f64, def: f64| if (x - def).abs() > 1e-7 { Some(x) } else { None };
    co.sim_limit = set(num(&p["cloth_sim_limit"]), d.sim_limit);
    co.sim_falloff = set(num(&p["cloth_sim_falloff"]), d.sim_falloff);
    co.mass = set(num(&p["cloth_mass"]), d.mass);
    co.damping = set(num(&p["cloth_damping"]), d.damping);
    co.softbody = set(num(&p["cloth_constraint_softbody_strength"]), d.softbody);
    co.pin_boundary = p["use_cloth_pin_simulation_boundary"].as_bool().unwrap_or(false);
    o.cloth = co;
    let (s, sharp) = essentials_strength(deform);
    o.strength = set(c["strength"].as_f64().expect("strength"), s);
    let curve = Falloff::parse(&p["curve_distance_falloff_preset"].as_str().expect("curve").to_ascii_lowercase()).expect("curve");
    if curve != if sharp { Falloff::Sharp } else { Falloff::Smooth } {
        o.falloff = Some(curve);
    }
    if let Some(s) = c["symmetry"].as_str() {
        o.symmetry = [s.contains('x'), s.contains('y'), s.contains('z')];
    }
    // Pen pressure per stroke point, and the brush's pressure toggles when a case sets them.
    if let Some(pr) = c["pressure"].as_array() {
        o.pressure.values = vec![pr.iter().map(num).collect()];
    }
    o.pressure.strength = p["use_pressure_strength"].as_bool();
    o.pressure.size = p["use_pressure_size"].as_bool();
    o
}

#[test]
fn cloth_brush_matches_blender() {
    let fx: Value = serde_json::from_str(FIXTURE).expect("json");
    let mut report = Vec::new();
    let mut failed = Vec::new();
    for c in fx["cases"].as_array().expect("cases") {
        let name = c["name"].as_str().expect("name");
        let m = mesh(&fx["meshes"][c["mesh"].as_str().expect("mesh")]);
        let o = opts(c);
        let pts: Vec<Vec3> = c["points"].as_array().expect("points").iter().map(v3).collect();
        let out = match sculpt(&m, &[pts], &o, None, 1) {
            Ok((out, _)) => out,
            Err(e) => {
                report.push(format!("{name}: ERROR {e}"));
                failed.push(name.to_string());
                continue;
            }
        };
        if let Ok(dir) = std::env::var("MARMOR_SCULPT_DUMP") {
            let rows: Vec<String> = out.verts.iter().map(|p| format!("{:.9} {:.9} {:.9}", p.x, p.y, p.z)).collect();
            std::fs::write(format!("{dir}/{name}.txt"), rows.join("\n")).expect("dump");
        }
        let moved = c["moved"].as_object().expect("moved");
        let (mut err, mut at_v, mut max_move) = (0.0f64, 0, 0.0f64);
        for (i, p) in out.verts.iter().enumerate() {
            let want = moved.get(&i.to_string()).map(v3).unwrap_or(m.verts[i]);
            max_move = max_move.fmax((want - m.verts[i]).len());
            let d = (*p - want).len();
            if d > err {
                err = d;
                at_v = i;
            }
        }
        let want = moved.get(&at_v.to_string()).map(v3).unwrap_or(m.verts[at_v]);
        let (f, b) = (out.verts[at_v] - m.verts[at_v], want - m.verts[at_v]);
        report.push(format!(
            "{name}: max {err:.2e} at v{at_v} (largest Blender move {max_move:.4}) marmor d=({:.5},{:.5},{:.5}) blender d=({:.5},{:.5},{:.5})",
            f.x, f.y, f.z, b.x, b.y, b.z
        ));
        if err > 1e-5 {
            failed.push(name.to_string());
        }
    }
    println!("{}", report.join("\n"));
    assert!(failed.is_empty(), "cases over 1e-5: {failed:?}\n{}", report.join("\n"));
}

#[test]
fn cloth_brush_is_deterministic() {
    let fx: Value = serde_json::from_str(FIXTURE).expect("json");
    for c in fx["cases"].as_array().expect("cases").iter().step_by(4) {
        let m = mesh(&fx["meshes"][c["mesh"].as_str().expect("mesh")]);
        let o = opts(c);
        let pts: Vec<Vec3> = c["points"].as_array().expect("points").iter().map(v3).collect();
        let a = sculpt(&m, std::slice::from_ref(&pts), &o, None, 1).expect("a").0;
        let b = sculpt(&m, &[pts], &o, None, 1).expect("b").0;
        let bits = |m: &PolyMesh| m.verts.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect::<Vec<u64>>();
        assert_eq!(bits(&a), bits(&b));
    }
}
