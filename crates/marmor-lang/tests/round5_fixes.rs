//! QA round 3 fixes: bend without auto-slicing, slices that never triangulate, edit tools with a
//! keyword selection and a positional amount, `.obj` materials through `.mtl`, `.glb` UVs as documented.

use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn scene(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n{e}"));
    assert!(obs.ok, "{}", obs.text);
    s
}

fn sides(s: &Scene, n: &str) -> (usize, usize, usize) {
    let m = s.get_part(n).expect("test fixture is valid");
    (m.verts.len(), m.faces.len(), m.faces.iter().filter(|f| f.verts.len() == 3).count())
}

#[test]
fn bend_moves_the_part_as_it_is_and_slices_never_triangulate() {
    let s = scene(
        "flat = grid(2,2,8,8) | deform(\"bend\", 45, axis=\"x\")\n\
         bar = box(4,0.5,0.5) | deform(\"bend\", \"z\", 90, subdivs=8)\n\
         tw = box(0.5,0.5,4) | deform(\"twist\", \"z\", 90)\n\
         many = box(4,0.5,0.5) | subdivide(3) | deform(\"bend\", \"z\", 60, subdivs=4)",
    );
    // Blender: 81 vertices, 64 quads (the old auto-slicing made 16,641 vertices of triangles).
    assert_eq!(sides(&s, "flat"), (81, 64, 0));
    // Slices split faces across the axis: quads, no triangles.
    let (v, f, t) = sides(&s, "bar");
    assert!(v > 8 && f > 6 && t == 0, "bar: V={v} F={f} tris={t}");
    let (v, f, t) = sides(&s, "tw");
    assert!(v > 8 && f > 6 && t == 0, "tw: V={v} F={f} tris={t}");
    // Already enough levels along the axis: nothing is cut.
    let many = s.get_part("many").unwrap();
    let plain = scene("m = box(4,0.5,0.5) | subdivide(3)");
    assert_eq!(many.verts.len(), plain.get_part("m").unwrap().verts.len());
}

#[test]
fn bend_of_a_bare_part_says_how_to_slice_it() {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, "b = box(4,0.5,0.5) | deform(\"bend\", \"z\", 90)").unwrap();
    assert!(obs.text.contains("subdivs="), "{}", obs.text);
}

#[test]
fn edit_tools_take_a_keyword_selection_and_a_positional_amount() {
    let s = scene(
        "a = box(1,1,1) | shrink_fatten(verts=\"all\", 0.1)\n\
         b = box(1,1,1) | push_pull(faces=\"top\", 0.2)\n\
         c = box(1,1,1) | to_sphere(verts=\"all\", 0.5)",
    );
    let a = s.get_part("a").unwrap().aabb().size();
    assert!(a.x > 1.05 && a.x < 1.25, "{a:?}");
    let b = s.get_part("b").unwrap().aabb().size();
    // Push/Pull moves the top corners 0.2 away from their median (Blender): 1 + 0.4 / sqrt(2).
    assert!((b.x - (1.0 + 0.4 / 2f64.sqrt())).abs() < 1e-9, "{b:?}");
    // Two selections are still refused.
    let e = eval_script(&mut Scene::new(), Dialect::Pipe, "a = box(1,1,1) | shrink_fatten(\"top\", 0.1, verts=\"all\")").unwrap_err();
    assert!(e.contains("give the selection once"), "{e}");
}

#[test]
fn obj_round_trips_materials_through_mtl() {
    let dir = std::env::temp_dir().join(format!("marmor_obj_mtl_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let s = scene(
        "p = box(1,1,1) | mat(\"steel\", color=(0.5,0.6,0.7), metallic=0.9, roughness=0.3)\n\
         | mat(\"glow lamp\", color=(1,0.8,0.2,0.5), emissive=(1,0.5,0), faces=\"top\")",
    );
    let path = dir.join("part.obj");
    s.export(&path, Some("p")).unwrap();
    let obj = std::fs::read_to_string(&path).unwrap();
    let mtl = std::fs::read_to_string(dir.join("part.mtl")).unwrap();
    assert!(obj.contains("mtllib part.mtl") && obj.contains("usemtl steel") && obj.contains("usemtl glow_lamp"), "{obj}");
    assert!(mtl.contains("newmtl steel") && mtl.contains("Pm 0.9") && mtl.contains("Pr 0.3") && mtl.contains("d 0.5"), "{mtl}");
    let back = marmor_core::import::import_mesh(&path).unwrap();
    assert_eq!(back.materials.len(), 2);
    let steel = back.materials.iter().find(|m| m.name == "steel").unwrap();
    assert!((steel.metallic - 0.9).abs() < 1e-5 && (steel.roughness - 0.3).abs() < 1e-5);
    assert!((steel.color[0] - 0.5).abs() < 1e-4 && (steel.color[2] - 0.7).abs() < 1e-4, "{steel:?}");
    let lamp = back.materials.iter().find(|m| m.name == "glow_lamp").unwrap();
    assert!((lamp.color[3] - 0.5).abs() < 1e-6 && lamp.emissive[0] > 0.99, "{lamp:?}");
    assert_eq!(back.faces.iter().filter(|f| back.materials[f.mat_id as usize].name == "glow_lamp").count(), 1);
    // No materials: no library, no mtllib.
    let plain = scene("q = box(1,1,1)");
    let qp = dir.join("plain.obj");
    plain.export(&qp, Some("q")).unwrap();
    assert!(!std::fs::read_to_string(&qp).unwrap().contains("mtllib") && !dir.join("plain.mtl").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn glb_writes_uvs_only_with_a_uv_map() {
    // Docs and behaviour agree: no TEXCOORD_0 without a UV map (smooth vertices stay welded), one
    // after unwrap(). Since 2026-12-12 primitives carry Blender's Generate UVs map by default, so
    // the part without a map is made with calc_uvs=false; the default primitive has TEXCOORD_0.
    let s = scene("p = cyl(0.5, 1, segs=12, calc_uvs=false)\nq = cyl(0.5, 1, segs=12, calc_uvs=false) | unwrap()\nr = cyl(0.5, 1, segs=12)");
    let json = |n: &str| {
        let bytes = marmor_core::export::write_glb_bytes(s.get_part(n).unwrap(), true).unwrap();
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        String::from_utf8(bytes[20..20 + len].to_vec()).unwrap()
    };
    assert!(!json("p").contains("TEXCOORD_0"));
    assert!(json("q").contains("TEXCOORD_0"));
    assert!(json("r").contains("TEXCOORD_0"));
}
