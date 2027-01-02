//! UV and normals tools in Marmor-Pipe (parity backlog U1-U4, E9).

use marmor_core::fmath::Fmath;
use marmor_core::marks::{self, EdgeMark};
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn run(src: &str) -> (Scene, String) {
    let mut s = strict();
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval: {e}"));
    assert!(obs.ok, "{}", obs.text);
    let text = obs.text;
    (s, text)
}

fn err(src: &str) -> String {
    let mut s = strict();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn uvs_ok(m: &PolyMesh) {
    for f in &m.faces {
        assert_eq!(f.uvs.len(), f.verts.len());
        for uv in &f.uvs {
            assert!((0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1]), "{uv:?}");
        }
    }
}

fn same_geometry(a: &PolyMesh, b: &PolyMesh) {
    assert_eq!(a.verts.len(), b.verts.len());
    for (p, q) in a.verts.iter().zip(&b.verts) {
        assert_eq!(p.to_array(), q.to_array());
    }
    for (f, g) in a.faces.iter().zip(&b.faces) {
        assert_eq!(f.verts, g.verts);
    }
}

// ---------------------------------------------------------------------------------------------
// U1 seams
// ---------------------------------------------------------------------------------------------

#[test]
fn seams_drive_the_unwrap_and_persist() {
    let (s, text) = run(
        r#"
raw = cyl(1, 2, 24)
can = raw | seam("top_rim or bottom_rim") | seam("nearest((1,0,0))")
moved = can | move(2, 0, 0) | rot(0, 0, 30)
flat = moved | unwrap()
once = raw | unwrap(seams="top_rim or bottom_rim or nearest((1,0,0))")
fn_form = seam(raw, edges="top_rim")
"#,
    );
    assert!(text.contains("seam: marked 48 edge(s); 48 seam edge(s)"), "{text}");
    assert!(text.contains("seam: marked 1 edge(s); 49 seam edge(s)"), "{text}");
    assert!(text.contains("islands=3"), "{text}");
    let can = part(&s, "can");
    assert_eq!(marks::edge_marks(can, EdgeMark::Seam).len(), 49);
    // A move and a rotation keep the topology, so the seams stay.
    assert_eq!(marks::edge_marks(part(&s, "moved"), EdgeMark::Seam).len(), 49);
    let flat = part(&s, "flat");
    uvs_ok(flat);
    assert_eq!(marks::uv_islands(flat).len(), 3);
    same_geometry(part(&s, "moved"), flat);
    // Seams for one call give the same islands and are not stored.
    let once = part(&s, "once");
    assert_eq!(marks::uv_islands(once).len(), 3);
    assert!(marks::edge_marks(once, EdgeMark::Seam).is_empty());
    assert_eq!(marks::edge_marks(part(&s, "fn_form"), EdgeMark::Seam).len(), 24);
}

#[test]
fn seams_from_islands_and_clear_seam() {
    let (s, text) = run(
        r#"
a = cyl(1, 2, 16) | unwrap(seams="top_rim or bottom_rim or nearest((1,0,0))") | seams_from_islands()
b = a | clear_seam("top_rim")
c = b | clear_seam()
"#,
    );
    assert!(text.contains("seams_from_islands: 33 island border edge(s) marked"), "{text}");
    assert_eq!(marks::edge_marks(part(&s, "a"), EdgeMark::Seam).len(), 33);
    assert_eq!(marks::edge_marks(part(&s, "b"), EdgeMark::Seam).len(), 17);
    assert!(marks::edge_marks(part(&s, "c"), EdgeMark::Seam).is_empty());
}

#[test]
fn seams_follow_a_boolean_by_position() {
    // Seams on the top rim of a box survive a cut through the bottom.
    let (s, _) = run(
        r#"
b = box(2, 2, 2) | seam("top_rim") | cut(cyl(0.3, 1, at=(0, 0, -1)))
"#,
    );
    let b = part(&s, "b");
    let seams = marks::edge_marks(b, EdgeMark::Seam);
    assert_eq!(seams.len(), 4, "{seams:?}");
    for (a, c) in seams {
        assert!((b.verts[a].z - 1.0).abs() < 1e-9 && (b.verts[c].z - 1.0).abs() < 1e-9);
    }
}

#[test]
fn plain_unwrap_keeps_the_automatic_unwrap() {
    let (s, text) = run("b = box(1, 2, 3) | unwrap(45, 0.02)\nc = box(1, 2, 3)");
    assert!(text.contains("uv: charts="), "{text}");
    let mut expect = part(&s, "c").clone();
    marmor_core::uv::unwrap_lscm(&mut expect, 45.0, 0.02).unwrap();
    for (f, g) in part(&s, "b").faces.iter().zip(&expect.faces) {
        assert_eq!(f.uvs, g.uvs);
    }
}

#[test]
fn seam_usage_errors() {
    assert!(err("a = box(1,1,1) | seam()").contains("missing edge selection"));
    assert!(err("a = box(1,1,1) | seam(\"z>5\")").contains("matches no edges"));
    assert!(err("a = box(1,1,1) | unwrap(method=\"bogus\")").contains("unknown unwrap method"));
    // calc_uvs=false: primitives carry Blender's UV map by default since 2026-12-12.
    assert!(err("a = box(1,1,1, calc_uvs=false) | seams_from_islands()").contains("no UVs"));
    assert!(err("a = box(1,1,1) | seam(\"top_rim\", bogus=1)").contains("bogus"));
}

#[test]
fn several_uv_maps_and_layout_export() {
    let (s, text) = run("b = box(1, 1, 1) | unwrap() | uv_map(\"lightmap\") | pack_islands(margin=0.1, rotate=false)");
    assert!(text.contains("uv_map"), "{text}");
    let m = part(&s, "b");
    assert_eq!(marks::uv_map_names(m).0, vec!["UVMap".to_string(), "lightmap".to_string()]);
    let dir = std::env::temp_dir().join(format!("marmor_uv_lang_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let glb = dir.join("b.glb");
    s.export(&glb, Some("b")).unwrap();
    let bytes = std::fs::read(&glb).unwrap();
    let jlen = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let json = std::str::from_utf8(&bytes[20..20 + jlen]).unwrap();
    assert!(json.contains("\"TEXCOORD_0\"") && json.contains("\"TEXCOORD_1\""), "{json}");
    assert!(!json.contains("\"TEXCOORD_2\""));
    let svg = dir.join("b.uv.svg");
    s.export(&svg, Some("b")).unwrap();
    let text = std::fs::read_to_string(&svg).unwrap();
    assert_eq!(text.matches("<polygon").count(), 6);
    let png = dir.join("scene.uv.png");
    let n = s.export_scene_path(&png).unwrap();
    assert!(n > 100 && std::fs::read(&png).unwrap()[1..4] == *b"PNG");
    let _ = std::fs::remove_dir_all(&dir);
}

fn uv_at(m: &PolyMesh, f: usize, p: (f64, f64, f64)) -> [f32; 2] {
    let k = m.faces[f]
        .verts
        .iter()
        .position(|&v| (m.verts[v] - marmor_core::math::Vec3::new(p.0, p.1, p.2)).len() < 1e-9)
        .expect("corner");
    m.faces[f].uvs[k]
}

fn face_up(m: &PolyMesh, n: (f64, f64, f64)) -> usize {
    let n = marmor_core::math::Vec3::new(n.0, n.1, n.2);
    (0..m.faces.len()).find(|&f| m.face_normal(f).normalized().dot(n) > 0.999).expect("face")
}

#[test]
fn projections_and_warp() {
    let (s, text) = run(
        "a = box(2, 2, 2) | uv_project(\"cube\", scale=2)\n\
         b = box(2, 2, 2) | uv_project(\"view\", dir=\"front\", scale=4)\n\
         c = cyl(1, 2, 32) | uv_project(\"cylinder\")\n\
         d = box(2, 2, 2) | uv_project(projectors=[\"top\", \"front\"], size=2)\n\
         e = a | uv_warp(offset=(0.25, 0), rotate=0)\n\
         f = a | uv_warp(from=((0,0,0),(0,0,0)), to=((0.25,0,0),(0,0,0),2))",
    );
    assert!(text.contains("uv_project[cube]: 6 face(s)"), "{text}");
    assert!(text.contains("uv_project[projectors]: faces per projector"), "{text}");
    let a = part(&s, "a");
    // Against the pipe's own box (Blender's vertex order since 2026-12-12).
    let (plain, _) = run("x = box(2, 2, 2)");
    assert_eq!(a.verts, part(&plain, "x").verts, "projection never moves a vertex");
    let top = face_up(a, (0.0, 0.0, 1.0));
    assert_eq!(uv_at(a, top, (1.0, 1.0, 1.0)), [1.0, 1.0]);
    assert_eq!(uv_at(a, top, (-1.0, -1.0, 1.0)), [0.0, 0.0]);
    let b = part(&s, "b");
    let front = face_up(b, (0.0, -1.0, 0.0));
    assert_eq!(uv_at(b, front, (1.0, -1.0, 1.0)), [0.75, 0.75]);
    let c = part(&s, "c");
    let side = (0..c.faces.len()).find(|&f| c.face_normal(f).z.abs() < 0.1).unwrap();
    assert!(c.faces[side].uvs.iter().all(|q| q[1] == 0.0 || q[1] == 1.0));
    let d = part(&s, "d");
    let dtop = face_up(d, (0.0, 0.0, 1.0));
    assert_eq!(uv_at(d, dtop, (1.0, 1.0, 1.0)), [1.0, 1.0]);
    let e = part(&s, "e");
    assert_eq!(uv_at(e, top, (1.0, 1.0, 1.0)), [1.25, 1.0]);
    let f = part(&s, "f");
    // Blender applies the object warp about the centre (0.5, 0.5): (uv - c) / 2 - (0.125, 0) + c.
    assert_eq!(uv_at(f, top, (1.0, 1.0, 1.0)), [0.625, 0.75]);
    assert!(err("a = box(1,1,1) | uv_project(\"bogus\")").contains("unknown projection"));
    assert!(err("a = box(1,1,1) | uv_project(\"cube\") | uv_warp(from=((0,0,0),(0,0,0)))").contains("both from= and to="));
    // calc_uvs=false: primitives carry Blender's UV map by default since 2026-12-12.
    assert!(err("a = box(1,1,1, calc_uvs=false) | uv_warp(offset=(1,0))").contains("no UVs"));
}

#[test]
fn lightmap_follow_quads_and_smart_project() {
    let (s, text) = run(
        "a = box(1, 2, 3) | unwrap() | lightmap_pack(margin=0.02, map=\"lightmap\")\n\
         g = grid(4, 2, nx=8, ny=4) | follow_active_quads(\"nearest((0,0,0))\", mode=\"even\")\n\
         b = box(1, 2, 3) | smart_project(66, margin=0.02)",
    );
    assert!(text.contains("lightmap_pack: 6 face(s)"), "{text}");
    assert!(text.contains("follow_active_quads: 32 quad(s)"), "{text}");
    assert!(text.contains("smart_project: 6 direction(s), 6 island(s)"), "{text}");
    let a = part(&s, "a");
    assert_eq!(marks::uv_map_names(a), (vec!["UVMap".to_string(), "lightmap".to_string()], 1));
    uvs_ok(a);
    let g = part(&s, "g");
    for f in &g.faces {
        let us: Vec<f32> = f.uvs.iter().map(|q| q[0]).collect();
        let w = us.iter().cloned().fold(f32::MIN, f32::fmax) - us.iter().cloned().fold(f32::MAX, f32::fmin);
        assert!((w - 0.125).abs() < 1e-5, "even quads: {w}");
    }
    uvs_ok(part(&s, "b"));
    assert!(err("a = cyl(1, 1, 3) | follow_active_quads(\"top\")").contains("no quad"));
    assert!(err("a = box(1,1,1) | smart_project(95)").contains("angle must be"));
    assert!(err("a = box(1,1,1) | lightmap_pack(quality=0)").contains("quality"));
}

#[test]
fn normals_tools_in_scripts() {
    let (s, text) = run(
        "a = cyl(1, 2, 32) | smooth(180) | mark_sharp(\"top_rim\")\n\
         b = box(2, 2, 2) | point_normals(to=(0, 0, 5)) | rot(0, 0, 90)\n\
         c = box(4, 2, 1) | weighted_normal(weight=100)\n\
         d = box(2, 2, 2) | face_strength(\"top\", \"strong\") | weighted_normal(face_influence=true)\n\
         e = box(4, 2, 2) | normal_edit(\"radial\")\n\
         f = e | flat()\n\
         g = box(2, 2, 2) | mark_sharp(angle=30) | clear_sharp(\"top_rim\")\n\
         h = box(2, 2, 2) | average_normals(mode=\"face_area\") | clear_custom_normals()",
    );
    assert!(text.contains("mark_sharp: marked 32 edge(s); 32 sharp edge(s)"), "{text}");
    assert!(text.contains("weighted_normal: "), "{text}");
    assert!(text.contains("clear_sharp: cleared 4 edge(s); 8 sharp edge(s)"), "{text}");
    let v = |x: f64, y: f64, z: f64| marmor_core::math::Vec3::new(x, y, z);
    let a = part(&s, "a");
    let top = face_up(a, (0.0, 0.0, 1.0));
    assert!(a.compute_corner_normals()[top].iter().all(|n| (*n - v(0.0, 0.0, 1.0)).len() < 1e-9));
    // b: normals pointed at (0,0,5) before the turn; the turn about z keeps that target.
    let b = part(&s, "b");
    for (fi, f) in b.faces.iter().enumerate() {
        for (ci, &vi) in f.verts.iter().enumerate() {
            let want = (v(0.0, 0.0, 5.0) - b.verts[vi]).normalized();
            // Within Blender's 16-bit custom normal encoding.
            assert!((b.compute_corner_normals()[fi][ci] - want).len() < 1e-3);
        }
    }
    let c = part(&s, "c");
    let ctop = face_up(c, (0.0, 0.0, 1.0));
    let k = c.faces[ctop].verts.iter().position(|&i| (c.verts[i] - v(2.0, 1.0, 0.5)).len() < 1e-9).unwrap();
    // Blender maps weight 100 to 32767 per step: only the largest face (the top) counts.
    assert!((c.compute_corner_normals()[ctop][k] - v(0.0, 0.0, 1.0)).len() < 1e-4);
    let d = part(&s, "d");
    let dn = d.compute_corner_normals();
    for (fi, f) in d.faces.iter().enumerate() {
        for (ci, &vi) in f.verts.iter().enumerate() {
            if d.verts[vi].z > 0.9 {
                assert!((dn[fi][ci] - v(0.0, 0.0, 1.0)).len() < 1e-6);
            }
        }
    }
    let e = part(&s, "e");
    let etop = face_up(e, (0.0, 0.0, 1.0));
    let k = e.faces[etop].verts.iter().position(|&i| (e.verts[i] - v(2.0, 1.0, 1.0)).len() < 1e-9).unwrap();
    assert!((e.compute_corner_normals()[etop][k] - v(0.5, 1.0, 1.0).normalized()).len() < 1e-6);
    assert!(marks::custom_normals_world(e).is_some());
    assert!(marks::custom_normals_world(part(&s, "f")).is_none(), "flat() drops custom normals");
    assert!(marks::custom_normals_world(part(&s, "h")).is_none());
    assert_eq!(marks::edge_marks(part(&s, "g"), EdgeMark::Sharp).len(), 8);
    // Geometry is never changed.
    // Against the pipe's own box (Blender's vertex order since 2026-12-12).
    let (plain, _) = run("x = box(4, 2, 1)");
    assert_eq!(part(&s, "c").verts, part(&plain, "x").verts);
    assert!(err("a = box(1,1,1) | mark_sharp()").contains("missing edge selection"));
    assert!(err("a = box(1,1,1) | weighted_normal(mode=\"bogus\")").contains("unknown mode"));
    assert!(err("a = box(1,1,1) | normal_edit(\"directional\")").contains("target"));
    assert!(err("a = box(1,1,1) | face_strength(\"top\", \"huge\")").to_lowercase().contains("strength"));
}

const TRUNK: &str = "LIMB = [(0,0,0, 0,0,4, 1,1)]\ntrunk = cyl(1, 4, 24, at=(0,0,2)) | unwrap()";

#[test]
fn uv_along_lays_a_second_map_and_leaves_the_first() {
    let (plain, _) = run(TRUNK);
    let (s, _) = run(&format!("{TRUNK} | uv_along(LIMB, size=2, map=\"detail\")"));
    let m = part(&s, "trunk");
    let first = |m: &PolyMesh| m.faces.iter().map(|f| f.uvs.clone()).collect::<Vec<_>>();
    assert_eq!(first(m), first(part(&plain, "trunk")));
    assert_eq!(marks::uv_map_names(m), (vec!["UVMap".to_string(), "detail".to_string()], 0));
    let second = marks::second_uvs(m).expect("second map");
    // 2 pi / 2 = 3 repeats round the trunk, 4 / 2 along it.
    let side: f32 = m
        .faces
        .iter()
        .zip(second)
        .filter(|(f, _)| f.verts.len() == 4)
        .map(|(_, uv)| {
            let wide = |k: usize| uv.iter().map(|c| c[k]).fold(f32::MIN, Fmath::fmax) - uv.iter().map(|c| c[k]).fold(f32::MAX, Fmath::fmin);
            assert!((wide(1) - 2.0).abs() < 1e-4, "{uv:?}");
            wide(0)
        })
        .sum();
    assert!((side - 3.0).abs() < 1e-3, "{side}");
}

#[test]
fn uv_along_and_detail_layer_explain_mistakes() {
    assert!(err("a = box(1,1,1) | uv_along(3)").contains("list of limbs"));
    assert!(err("L = [(0,0,0, 1,0)]\na = box(1,1,1) | uv_along(L)").contains("not 5 numbers"));
    assert!(err("a = box(1,1,1) | detail_layer(color=\"x.png\")").contains("no second UV map"));
    let two = "L = [(0,0,0, 0,0,1, 1,1)]\na = box(1,1,1) | uv_along(L, map=\"detail\")";
    assert!(err(&format!("{two} | detail_layer()")).contains("at least one of"));
    assert!(err(&format!("{two} | detail_layer(lift=0.1)")).contains("belongs to patch="));
    assert!(err(&format!("{two} | detail_layer(patch=\"moss\")")).contains("detail_layer"));
}
