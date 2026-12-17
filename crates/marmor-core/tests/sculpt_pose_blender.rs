//! The Pose brush (`sculpt(..., brush=Pose)`) against Blender 5.1's Pose brush.
//!
//! The fixture was made by `bl_brush.py` (kept in the parity handover, handover\hard\sculpt\bl):
//! Blender builds each mesh from the same vertex and face lists, activates the Essentials Pose
//! brush with a scene-space radius, sets the case's options and runs `sculpt.brush_stroke` with
//! two stroke steps (start on the surface, then the drag end, projected through an orthographic
//! front view); twist cases move the mouse sideways by a number of pixels instead (Blender's roll
//! is 0.02 rad per pixel times the strength). The fixture keeps Blender's positions of the
//! vertices that moved; every other vertex must stay. Cases where Blender returns NaN are listed
//! and only checked for a finite Marmor result.

use marmor_core::fmath::Fmath;
use marmor_core::attributes::{self as at, AttrType, Domain, Role};
use marmor_core::math::Vec3;
use marmor_core::sculpt::{sculpt, Brush, SculptOpts};
use marmor_core::sculpt_pose::{PoseDeform, PoseOrigin};
use marmor_core::shape_keys as sk;
use marmor_core::PolyMesh;
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/sculpt_pose/pose_blender.json");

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
    if let Some(sets) = m["face_sets"].as_array() {
        let li = at::ensure_layer(&mut out, sk::FACE_SET, Domain::Face, AttrType::Int, Role::Generic).expect("layer");
        out.attrs.layers[li].data = sets.iter().map(|x| x.as_f64().expect("set") as f32).collect();
    }
    out
}

fn v3(v: &Value) -> Vec3 {
    let c: Vec<f64> = v.as_array().expect("point").iter().map(|x| x.as_f64().expect("num")).collect();
    Vec3::new(c[0], c[1], c[2])
}

pub fn opts(c: &Value) -> SculptOpts {
    let mut o = SculptOpts { brush: Brush::Pose, radius: c["radius"].as_f64().expect("radius"), ..SculptOpts::default() };
    o.strength = c["strength"].as_f64();
    o.add = c["mode"].as_str() != Some("INVERT");
    let p = &c["props"];
    if let Some(n) = p["pose_ik_segments"].as_u64() {
        o.pose.segments = n as usize;
    }
    if let Some(x) = p["pose_offset"].as_f64() {
        o.pose.offset = x;
    }
    if let Some(n) = p["pose_smooth_iterations"].as_u64() {
        o.pose.smooth_iterations = n as usize;
    }
    if let Some(b) = p["use_pose_ik_anchored"].as_bool() {
        o.pose.anchored = b;
    }
    if let Some(b) = p["use_pose_lock_rotation"].as_bool() {
        o.pose.lock_rotation = b;
    }
    if let Some(d) = p["pose_deform_type"].as_str() {
        o.pose.deform = PoseDeform::parse(d).expect("deform");
    }
    if let Some(d) = p["pose_origin_type"].as_str() {
        o.pose.origin = PoseOrigin::parse(d).expect("origin");
    }
    if let Some(s) = c["symmetry"].as_str() {
        o.symmetry = [s.contains('x'), s.contains('y'), s.contains('z')];
    }
    if let Some(m) = c["mouse"].as_array() {
        // Blender's roll: (x0 - x1) pixels * strength * 0.02 rad.
        let x0 = m[0][0].as_f64().expect("x");
        let x1 = m[1][0].as_f64().expect("x");
        let s = o.strength.unwrap_or(0.5);
        o.angle = Some(((x0 - x1) * s * 0.02).to_degrees());
    }
    o
}

#[test]
fn pose_brush_matches_blender() {
    let fx: Value = serde_json::from_str(FIXTURE).expect("json");
    let mut report = Vec::new();
    let mut worst = 0.0f64;
    let mut failed = Vec::new();
    for c in fx["cases"].as_array().expect("cases") {
        let name = c["name"].as_str().expect("name");
        let m = mesh(&fx["meshes"][c["mesh"].as_str().expect("mesh")]);
        let o = opts(c);
        let pts: Vec<Vec3> = c["points"].as_array().expect("points").iter().map(v3).collect();
        let (out, _) = sculpt(&m, &[pts], &o, None, 1).unwrap_or_else(|e| panic!("{name}: {e}"));
        if c["nan"].as_bool() == Some(true) {
            assert!(out.verts.iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()), "{name}: Marmor must stay finite");
            report.push(format!("{name}: Blender NaN"));
            continue;
        }
        if let Ok(dir) = std::env::var("MARMOR_SCULPT_DUMP") {
            let rows: Vec<String> = out.verts.iter().map(|p| format!("{:.9} {:.9} {:.9}", p.x, p.y, p.z)).collect();
            std::fs::write(format!("{dir}/{name}.txt"), rows.join("\n")).expect("dump");
        }
        let moved = c["moved"].as_object().expect("moved");
        let mut err = 0.0f64;
        let mut at_v = 0;
        for (i, p) in out.verts.iter().enumerate() {
            let want = moved.get(&i.to_string()).map(v3).unwrap_or(m.verts[i]);
            let d = (*p - want).len();
            if d > err {
                err = d;
                at_v = i;
            }
        }
        worst = worst.fmax(err);
        let fm = out.verts.iter().zip(&m.verts).filter(|(a, b)| a != b).count();
        let want = moved.get(&at_v.to_string()).map(v3).unwrap_or(m.verts[at_v]);
        let (o0, f, b) = (m.verts[at_v], out.verts[at_v] - m.verts[at_v], want - m.verts[at_v]);
        report.push(format!(
            "{name}: max {err:.2e} at v{at_v} (moved marmor {fm} blender {}) at ({:.3},{:.3},{:.3}) marmor d=({:.4},{:.4},{:.4}) blender d=({:.4},{:.4},{:.4})",
            moved.len(), o0.x, o0.y, o0.z, f.x, f.y, f.z, b.x, b.y, b.z
        ));
        if err > 1e-5 {
            failed.push(name.to_string());
        }
    }
    println!("{}", report.join("\n"));
    assert!(failed.is_empty(), "cases over 1e-5: {failed:?}\n{}", report.join("\n"));
    assert!(worst <= 1e-5);
}

#[test]
fn pose_brush_is_deterministic() {
    let fx: Value = serde_json::from_str(FIXTURE).expect("json");
    for c in fx["cases"].as_array().expect("cases").iter().take(6) {
        let m = mesh(&fx["meshes"][c["mesh"].as_str().expect("mesh")]);
        let o = opts(c);
        let pts: Vec<Vec3> = c["points"].as_array().expect("points").iter().map(v3).collect();
        let a = sculpt(&m, std::slice::from_ref(&pts), &o, None, 1).expect("a").0;
        let b = sculpt(&m, &[pts], &o, None, 1).expect("b").0;
        let bits = |m: &PolyMesh| m.verts.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect::<Vec<u64>>();
        assert_eq!(bits(&a), bits(&b));
    }
}
