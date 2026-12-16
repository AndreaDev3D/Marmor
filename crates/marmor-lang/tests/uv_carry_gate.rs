//! The active UV map survives every pipe op (QA round 4 blocker): `box() | <op>` keeps one UV
//! per face corner, with no NaN, and gives the same UVs on two runs. Blender keeps and
//! interpolates the UV map through all of these; Marmor's primitives carry UVs, so an op that
//! dropped them would silently send `.glb` out without `TEXCOORD_0`.

use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, pipeline, Dialect};

/// Ops that need arguments, with a typical call (tried when `op()` alone is refused).
const WITH_ARGS: &[(&str, &str)] = &[
    ("bevel", "bevel(\"all\", 0.1)"),
    ("fillet", "fillet(0.1)"),
    ("cut", "cut(cyl(0.2, 2))"),
    ("sub", "sub(cyl(0.2, 2))"),
    ("diff", "diff(cyl(0.2, 2))"),
    ("add", "add(cyl(0.2, 2))"),
    ("union", "union(cyl(0.2, 2))"),
    ("intersect", "intersect(sphere(0.6))"),
    ("inset", "inset(\"top\", 0.1)"),
    ("extrude", "extrude(\"top\", 0.3)"),
    ("knife", "knife(normal=(0.3, 0.2, 1), offset=0.1)"),
    ("loop_cut", "loop_cut((0.5, 0.5, 0))"),
    ("solidify", "solidify(0.05)"),
    ("thicken", "thicken(0.05)"),
    ("shell", "shell(0.05)"),
    ("wireframe", "wireframe(0.02)"),
    ("decimate", "decimate(0.5)"),
    ("array", "array(3)"),
    ("subdivide", "subdivide()"),
    ("subsurf", "subsurf(1)"),
    ("multires", "multires(1)"),
];

/// Ops whose result has no UV map in Blender either: `to_mesh` builds a new surface from a
/// volume (Blender's Volume to Mesh has no UVs); `uv_map_remove` removes the map on purpose.
const NO_UV_EXPECTED: &[&str] = &["to_mesh", "uv_map_remove"];

/// The UVs of every part of a run, as bit patterns (faces without a full map are `None`).
type Uvs = Vec<Option<Vec<[u32; 2]>>>;

fn run(src: &str) -> Result<Vec<(String, PolyMesh)>, String> {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, src)?;
    if !obs.ok {
        return Err(obs.text);
    }
    Ok(s.part_names().into_iter().filter_map(|n| s.get_part(&n).ok().map(|m| (n, (**m).clone()))).collect())
}

fn uvs(m: &PolyMesh) -> Uvs {
    m.faces
        .iter()
        .map(|f| (f.uvs.len() == f.verts.len()).then(|| f.uvs.iter().map(|u| [u[0].to_bits(), u[1].to_bits()]).collect()))
        .collect()
}

#[test]
fn every_pipe_op_keeps_the_active_uv_map() {
    let mut checked = Vec::new();
    let mut failures = Vec::new();
    for op in pipeline::known_pipe_ops() {
        if NO_UV_EXPECTED.contains(&op) {
            continue;
        }
        let mut calls = vec![format!("{op}()")];
        if let Some((_, c)) = WITH_ARGS.iter().find(|(n, _)| *n == op) {
            calls.insert(0, (*c).to_string());
        }
        for call in calls {
            let src = format!("p = box(1, 1, 1) | {call}\n");
            let Ok(first) = run(&src) else { continue };
            let Some((_, m)) = first.iter().find(|(n, _)| n == "p") else { break };
            if m.faces.is_empty() {
                break;
            }
            let u = uvs(m);
            let missing = u.iter().filter(|f| f.is_none()).count();
            let nan = m.faces.iter().flat_map(|f| f.uvs.iter()).any(|uv| !uv[0].is_finite() || !uv[1].is_finite());
            if missing > 0 || nan {
                failures.push(format!("{call}: {missing} of {} face(s) without UVs, nan={nan}", m.faces.len()));
            }
            let second = run(&src).unwrap_or_default();
            let again = second.iter().find(|(n, _)| n == "p").map(|(_, m)| uvs(m));
            if again.as_ref() != Some(&u) {
                failures.push(format!("{call}: UVs differ between two runs"));
            }
            checked.push(call);
            break;
        }
    }
    assert!(failures.is_empty(), "{} op(s) lose or change the UV map:\n{}", failures.len(), failures.join("\n"));
    // QA's list: every one of these must have been exercised.
    for (op, _) in WITH_ARGS {
        assert!(checked.iter().any(|c| c.starts_with(&format!("{op}("))), "{op} was not checked");
    }
    for op in ["tris_to_quads", "bisect", "dual_mesh", "symmetrize", "triangulate", "mirror", "poke", "limited_dissolve", "edge_split"] {
        assert!(checked.iter().any(|c| c.starts_with(&format!("{op}("))), "{op} was not checked");
    }
    assert!(checked.len() > 100, "only {} ops ran", checked.len());
}

/// Corner UVs keyed by (corner position, face centre), rounded to 1e-3.
fn keyed(m: &PolyMesh) -> std::collections::BTreeMap<([i64; 3], [i64; 3]), (f64, f64)> {
    let r = |x: f64| (x * 1000.0).round() as i64;
    let mut out = std::collections::BTreeMap::new();
    for (fi, f) in m.faces.iter().enumerate() {
        let c = m.face_centroid(fi);
        for (ci, &v) in f.verts.iter().enumerate() {
            let p = m.verts[v];
            let uv = f.uvs.get(ci).expect("full UV map");
            out.insert(([r(p.x), r(p.y), r(p.z)], [r(c.x), r(c.y), r(c.z)]), (uv[0] as f64, uv[1] as f64));
        }
    }
    out
}

fn part(src: &str) -> PolyMesh {
    run(src).expect("runs").into_iter().next().expect("one part").1
}

/// Blender's Multires subdivides UVs as Subdivision Surface does (measured: `box() | subsurf()`
/// UVs equal Blender 5.1's Multires UVs on the default cube corner by corner; the position carry
/// used before was 0.0625 off).
#[test]
fn multires_subdivides_uvs_like_subsurf() {
    let a = keyed(&part("a = box() | multires()"));
    let b = keyed(&part("a = box() | subsurf()"));
    assert_eq!(a.len(), 96);
    assert_eq!(a.len(), b.len());
    for (k, ua) in &a {
        let ub = b.get(k).expect("same corners");
        assert!((ua.0 - ub.0).abs() < 1e-6 && (ua.1 - ub.1).abs() < 1e-6, "{k:?}: multires {ua:?} subsurf {ub:?}");
    }
    // Blender 5.1 anchors (Multires, Subdivide once, applied): corners on the -X side.
    for (k, want) in [
        (([-840, 0, 0], [-640, -277, -277]), (0.5, 0.125)),
        (([-610, 0, 610], [-640, -277, 277]), (0.625, 0.125)),
        (([-610, -610, 0], [-640, -277, -277]), (0.5, 0.0)),
    ] {
        let got = a.get(&k).expect("anchor corner");
        assert!((got.0 - want.0).abs() < 1e-6 && (got.1 - want.1).abs() < 1e-6, "{k:?}: {got:?} want {want:?}");
    }
    // Two levels keep a full map too.
    assert_eq!(keyed(&part("a = box() | multires(2)")).len(), 384);
}

/// Symmetrize copies the kept half's UVs onto the mirrored half, as Blender copies its loops
/// (QA DEF_symmetrize: `box() | move(0.3, 0, 0) | symmetrize()` matches Blender 5.1 per corner).
#[test]
fn symmetrize_mirrors_the_kept_halfs_uvs() {
    let m = keyed(&part("a = box() | move(0.3, 0, 0) | symmetrize()"));
    let mut mirrored = 0;
    for ((p, c), uv) in &m {
        if p[0] > 0 {
            let q = ([-p[0], p[1], p[2]], [-c[0], c[1], c[2]]);
            let src = m.get(&q).expect("mirror corner");
            assert!((uv.0 - src.0).abs() < 1e-6 && (uv.1 - src.1).abs() < 1e-6, "{p:?}: {uv:?} vs kept {src:?}");
            mirrored += 1;
        }
    }
    assert!(mirrored >= 12, "{mirrored}");
}

/// Blender's `bm_extrude_copy_face_loop_attributes`: each wall of an extruded region copies the
/// face data (material) and the base corners of the side face across its base edge, to its
/// base and top corners. Anchors: Blender 5.1, default cube, top face extruded by 1.
#[test]
fn extrude_walls_copy_the_side_face_and_keep_their_tags() {
    let m = part("a = box() | extrude(\"top\", 1, tag=\"boss\")");
    let k = keyed(&m);
    let anchors = [
        ([1.0, 1.0, 2.0], [1.0, 0.0, 1.5], (0.625, 0.5)),
        ([1.0, 1.0, 2.0], [0.0, 1.0, 1.5], (0.625, 0.5)),
        ([1.0, -1.0, 2.0], [1.0, 0.0, 1.5], (0.625, 0.75)),
        ([1.0, -1.0, 2.0], [0.0, -1.0, 1.5], (0.625, 0.75)),
        ([-1.0, 1.0, 2.0], [0.0, 1.0, 1.5], (0.625, 0.25)),
        ([-1.0, 1.0, 2.0], [-1.0, 0.0, 1.5], (0.625, 0.25)),
        ([-1.0, -1.0, 2.0], [0.0, -1.0, 1.5], (0.625, 1.0)),
        ([-1.0, -1.0, 2.0], [-1.0, 0.0, 1.5], (0.625, 0.0)),
    ];
    let r = |x: f64| (x * 1000.0).round() as i64;
    for (p, c, want) in anchors {
        let got = k[&([r(p[0]), r(p[1]), r(p[2])], [r(c[0]), r(c[1]), r(c[2])])];
        assert!((got.0 - want.0).abs() < 1e-6 && (got.1 - want.1).abs() < 1e-6, "{p:?} on {c:?}: {got:?} vs Blender {want:?}");
    }
    // Tags are Marmor's own and stay as they were: four walls, each `wall` and `boss_wall`.
    let walls: Vec<usize> = (0..m.faces.len()).filter(|&f| m.faces[f].has_tag("wall")).collect();
    assert_eq!(walls.len(), 4);
    assert!(walls.iter().all(|&f| m.faces[f].has_tag("boss_wall")));
    assert_eq!((0..m.faces.len()).filter(|&f| m.faces[f].has_tag("boss_wall")).count(), 4);
    // Material: the walls take the side faces' material, not the extruded region's.
    let m = part("a = box() | mat(\"red\", faces=\"top\") | extrude(\"top\", 1)");
    let top_mat = m.faces.iter().find(|f| f.has_tag("cap")).expect("cap").mat_id;
    let side_mat = m.faces.iter().find(|f| f.has_tag("bottom")).expect("bottom").mat_id;
    assert_ne!(top_mat, side_mat);
    for f in m.faces.iter().filter(|f| f.has_tag("wall")) {
        assert_eq!(f.mat_id, side_mat, "a wall took the region's material");
    }
}
