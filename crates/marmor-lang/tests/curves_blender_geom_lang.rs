//! Blender 5.1 curve geometry rules: bevelled tubes with Blender's resolution rule
//! (`bevel_resolution=`, `bezier=`, `nurbs=`, `resolution_u=`), Blender's fill modes, text fill
//! modes with the outline bevel and offset, Blender's corners, and the defaults of a Blender Text
//! object. Reference numbers come from Blender meshes built with the same settings; vertex counts
//! are Blender's welded counts.

use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

const ARIAL: &str = "C:/Windows/Fonts/arial.ttf";

/// False (with a message on stderr) where Windows Arial, the font of the Blender references, is
/// missing. Arial cannot be shipped, so its tests are also ignored off Windows.
fn have_arial() -> bool {
    let ok = std::path::Path::new(ARIAL).is_file();
    if !ok {
        eprintln!("SKIPPED: {ARIAL} not found; the Blender reference numbers were measured with Windows Arial");
    }
    ok
}

fn part(src: &str) -> marmor_core::PolyMesh {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, &src.replace("ARIAL", ARIAL)).unwrap_or_else(|e| panic!("eval failed: {e}\n{src}"));
    assert!(obs.ok, "{}", obs.text);
    marmor_core::PolyMesh::clone(s.get_part("t").expect("part t"))
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, &src.replace("ARIAL", ARIAL)) {
        Err(e) => e,
        Ok(o) => {
            assert!(!o.ok, "expected an error for {src}");
            o.text
        }
    }
}

fn used_verts(m: &marmor_core::PolyMesh) -> usize {
    let mut used = vec![false; m.verts.len()];
    for f in &m.faces {
        for &v in &f.verts {
            used[v] = true;
        }
    }
    used.iter().filter(|&&u| u).count()
}

/// Vertex count, bounding box and (for solids) volume against Blender's.
fn check(src: &str, verts: usize, bbox: [f64; 6], volume: Option<f64>) {
    let m = part(src);
    assert_eq!(used_verts(&m), verts, "{src}");
    let b = m.aabb();
    let got = [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z];
    for k in 0..6 {
        assert!((got[k] - bbox[k]).abs() <= 2e-5, "{src}\n marmor {got:?}\n blender {bbox:?}");
    }
    if let Some(v) = volume {
        assert!(!m.surface, "{src}: expected a closed solid");
        assert!((m.signed_volume() - v).abs() <= 2e-5, "{src}: volume {} against Blender's {v}", m.signed_volume());
    } else {
        assert!(m.surface, "{src}: expected an open surface");
    }
}

const P3: &str = "[(0,0,0),(2,0,0),(2,2,1)]";
const NET: &str = "[(0,0,0),(1,0,1),(2,0,0),(3,0,1),(4,0,0)]";

#[test]
fn bevelled_tubes_follow_blenders_rules() {
    // Poly path, round bevel with 6 resolution steps (16 points around), caps filled.
    check(&format!("t = tube({P3}, r=0.2, bevel_resolution=6)"), 48, [0.0, -0.2, -0.2, 2.1995, 2.08922, 1.17844], Some(0.44278));
    // Blender's half / front fill: open quarter or half sections on the left of travel.
    check(
        &format!(r#"t = tube({P3}, r=0.2, bevel_resolution=3, fill="half", fill_caps=false)"#),
        27,
        [0.0, -0.02343, -0.2, 2.08944, 2.08922, 1.16],
        None,
    );
    check(
        &format!(r#"t = tube({P3}, r=0.2, bevel_resolution=3, fill="front", fill_caps=false)"#),
        15,
        [0.0, -0.02343, -0.02343, 1.93675, 2.04, 1.16],
        None,
    );
    // Bezier control points sampled with Blender's resolution_u per segment, ends along the handles.
    check(
        "t = tube(bezier=[(0,0,0),(0.3,0,0.4),(1.0,0.3,1.2),(1.5,0.5,1),(2.0,0.7,0.8),(2.8,-0.2,0.5),(3,0,0)], resolution_u=12, r=0.2, bevel_resolution=4)",
        300,
        [-0.16, -0.22328, -0.12, 3.18585, 0.72632, 1.22335],
        Some(0.4717),
    );
    // NURBS: resolution_u x (points - 1) samples, ends along the first and last control legs.
    check(&format!("t = tube(nurbs={NET}, degree=3, resolution_u=12, r=0.15, bevel_resolution=6)"), 768, [-0.10607, -0.15, -0.10607, 4.10607, 0.15, 0.77482], Some(0.30319));
    check(
        &format!(r#"t = tube(nurbs={NET}, degree=3, knots="uniform", resolution_u=5, r=0.15, bevel_resolution=3)"#),
        200,
        [0.89913, -0.15, 0.19395, 3.10088, 0.15, 0.79677],
        Some(0.13787),
    );
    // A cyclic NURBS path from nurbs(resolution_u=): resolution_u x points samples around.
    check(
        &format!("t = tube(nurbs({NET}, degree=3, cyclic=true, resolution_u=6), r=0.05, bevel_resolution=2)"),
        240,
        [0.531, -0.05, -0.00833, 3.469, 0.05, 0.71667],
        Some(0.04395),
    );
    let e = err(&format!(r#"t = tube(bezier={NET}, nurbs={NET}, bevel_resolution=2)"#));
    assert!(e.contains("not both"), "{e}");
}

#[test]
#[cfg_attr(not(windows), ignore = "needs Windows Arial (C:/Windows/Fonts/arial.ttf), the font of the Blender references")]
fn text_fill_modes_bevel_and_offset_like_blender() {
    if !have_arial() {
        return;
    }
    let t = |kw: &str| format!(r#"t = text3d("{}", 1, font="ARIAL", resolution=12, {kw})"#, if kw.contains("Hi") { "Hi" } else { "O" });
    // Round bevel of depth 0.02 with 3 steps: the outline grows by the depth.
    check(&t("extrude=0.1, bevel_depth=0.02, bevel_resolution=3"), 2400, [0.01543, -0.02895, -0.12, 0.55723, 0.55401, 0.12], Some(0.0364));
    // Offset alone moves the outline out.
    check(&t("extrude=0.1, offset=0.02"), 480, [0.01543, -0.02895, -0.1, 0.55723, 0.55401, 0.1], Some(0.03079));
    // Front fill: walls and the front cap only (an open surface).
    let i = part(r#"t = text3d("I", 1, font="ARIAL", extrude=0.1, fill="front")"#);
    assert!(i.surface && i.faces.len() == 6, "front fill: 4 walls and the front cap (2 triangles), got {} faces", i.faces.len());
    let b = i.aabb();
    assert!((b.min.x - 0.06836).abs() < 2e-5 && (b.max.y - 0.5247).abs() < 2e-5);
    // No fill with a bevel and no extrude: a round tube around each outline (Blender's full
    // circle), a closed solid.
    let hi = |kw: &str| format!(r#"t = text3d("Hi", 1, font="ARIAL", resolution=12, {kw})"#);
    check(&hi(r#"fill="none", bevel_depth=0.01, bevel_resolution=2"#), 160, [0.0487, -0.01, -0.01, 0.65245, 0.5347, 0.01], Some(0.00112));
    check(
        &hi(r#"extrude=0.05, fill="front", bevel_depth=0.01, bevel_resolution=2, offset=0.005"#),
        100,
        [0.0437, -0.015, -0.05, 0.65745, 0.5397, 0.06],
        None,
    );
    assert!(err(r#"t = text3d("I", 1, font="ARIAL", fill="none")"#).contains("nothing to build"));
    assert!(err(r#"t = text3d("I", 1, font="ARIAL", extrude=0.1, bevel=0.01, bevel_depth=0.01)"#).contains("does not combine"));
}

#[test]
#[cfg_attr(not(windows), ignore = "needs Windows Arial (C:/Windows/Fonts/arial.ttf), the font of the Blender references")]
fn defaults_follow_a_blender_text_object() {
    if !have_arial() {
        return;
    }
    // Align X Left, Align Y Top Base-Line: "Hello" starts at its left side bearing.
    let m = part(r#"t = text3d("Hello", 1, font="ARIAL", extrude=0.1)"#);
    assert!((m.aabb().min.x - 0.0587).abs() < 1e-4, "default alignment is left: min x {}", m.aabb().min.x);
    // A box as (width, height) is the box at (0, 0).
    let a = part(r#"t = text3d("wrap these words", 1, font="ARIAL", extrude=0.1, box=(3, 0))"#).aabb();
    let b = part(r#"t = text3d("wrap these words", 1, font="ARIAL", extrude=0.1, box=(0, 0, 3, 0))"#).aabb();
    assert!((a.min - b.min).len() < 1e-12 && (a.max - b.max).len() < 1e-12);
    let e = err(r#"t = text3d("x", 1, font="ARIAL", box=(1, 2, 3))"#);
    assert!(e.contains("box=(0, 0, 3, 0) or box=(3, 0)"), "{e}");
}

#[test]
fn sweep_profiles_point_up_and_blender_corners_match_blender() {
    // The profile's y is up (+Z on a path along +X), x to the right of travel: Blender's mapping.
    let m = part("t = ribbon([(0,0,0),(2,0,0),(4,1,0)], profile=[(0.1,0.2),(0.3,0.0),(0.0,-0.2)], corners=\"blender\")");
    let b = m.aabb();
    let blender = [0.0, -0.3, -0.2, 4.13416, 1.0, 0.2];
    let got = [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z];
    for k in 0..6 {
        assert!((got[k] - blender[k]).abs() < 2e-5, "marmor {got:?} blender {blender:?}");
    }
    let s = part("t = sweep([(-0.1,-0.1),(0.2,-0.1),(0.2,0.1),(-0.1,0.15)], [(0,0,0),(2,0,0),(4,1,0)], corners=\"blender\")");
    let b = s.aabb();
    let blender = [0.0, -0.2, -0.1, 4.08944, 1.08944, 0.15];
    let got = [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z];
    for k in 0..6 {
        assert!((got[k] - blender[k]).abs() < 2e-5, "marmor {got:?} blender {blender:?}");
    }
    assert!(err("t = sweep([(0,0),(1,0),(0,1)], [(0,0,0),(1,0,0)], corners=\"round\")").contains("mitre"));
}
