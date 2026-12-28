//! `load()` of a `.glb` keeps the shading of the file, reads large files, and takes back what Marmor wrote.

use marmor_core::math::Vec3;
use marmor_core::scene::Scene;
use marmor_core::PolyMesh;
use marmor_lang::{eval_script, Dialect};
use serde_json::Value;

fn run(s: &mut Scene, code: &str) -> Result<String, String> {
    match eval_script(s, Dialect::Pipe, code) {
        Ok(o) if o.ok => Ok(o.text),
        Ok(o) => Err(o.text),
        Err(e) => Err(e),
    }
}

/// The `.glb` of a scene.
fn file_of(code: &str) -> (Scene, Vec<u8>) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    run(&mut s, code).unwrap_or_else(|e| panic!("{e}\n{code}"));
    let glb = s.export_scene_glb_bytes(true).expect("a .glb");
    (s, glb)
}

/// The file with its description changed by `edit` and `more` zero bytes behind its data.
fn changed(glb: &[u8], more: usize, edit: impl Fn(&mut Value)) -> Vec<u8> {
    let n = u32::from_le_bytes(glb[12..16].try_into().expect("four bytes")) as usize;
    let mut j: Value = serde_json::from_slice(&glb[20..20 + n]).expect("JSON");
    edit(&mut j);
    let mut json = serde_json::to_vec(&j).expect("JSON");
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut bin = glb[20 + n + 8..].to_vec();
    bin.resize(bin.len() + more, 0);
    let mut out = Vec::new();
    for w in [0x4654_6C67, 2, (28 + json.len() + bin.len()) as u32, json.len() as u32, 0x4E4F_534A] {
        out.extend(u32::to_le_bytes(w));
    }
    out.extend(json);
    for w in [bin.len() as u32, 0x004E_4942] {
        out.extend(u32::to_le_bytes(w));
    }
    out.extend(bin);
    out
}

fn loaded(glb: Vec<u8>, code: &str) -> Result<(PolyMesh, String), String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s.insert_asset("x.glb", glb);
    let text = run(&mut s, code)?;
    Ok((PolyMesh::clone(s.get_part("p").expect("p")), text))
}

/// Every corner of `m`: its point and its normal.
fn corners(m: &PolyMesh) -> Vec<(Vec3, Vec3)> {
    let n = m.compute_corner_normals();
    m.faces.iter().zip(n).flat_map(|(f, n)| f.verts.iter().map(|&v| m.verts[v]).zip(n).collect::<Vec<_>>()).collect()
}

/// Does each corner of `got` have the normal of a corner of `want` at the same point?
fn same_shading(got: &PolyMesh, want: &[(Vec3, Vec3)]) -> bool {
    corners(got).iter().all(|(p, n)| want.iter().any(|(q, m)| (*p - *q).len() < 1e-4 && n.dot(*m) > 0.9998))
}

fn has_custom(m: &PolyMesh) -> bool {
    marmor_core::marks::custom_normals_world(m).is_some()
}

#[test]
fn the_shading_of_the_file_comes_back() {
    // Marmor's own shadings come back as the setting they were.
    for (shape, angle) in [("sphere(1, segs=10) | smooth()", Some(180.0)), ("cyl(0.5, 1, 12) | rotate(30, 20, 0)", Some(30.0)), ("sphere(1, segs=10) | flat()", None)] {
        let (s, glb) = file_of(&format!("a = {shape}"));
        let (p, _) = loaded(glb, "p = load(\"x.glb\")").expect("a part");
        assert!(!has_custom(&p), "{shape}");
        assert_eq!(p.smooth_angle_deg, angle, "{shape}");
        assert!(same_shading(&p, &corners(s.get_part("a").expect("a"))), "{shape}");
    }
    // Others stay as custom normals, until the part is shaded anew.
    let hard = "a = box(1, 2, 1) | bevel(\"all\", 0.1, 2, harden_normals=true) | rotate(30, 20, 0)";
    let (s, glb) = file_of(hard);
    let (p, _) = loaded(glb.clone(), "p = load(\"x.glb\")").expect("a part");
    assert!(has_custom(&p) && same_shading(&p, &corners(s.get_part("a").expect("a"))));
    let (p, text) = loaded(glb.clone(), "p = load(\"x.glb\") | smooth()").expect("a part");
    assert!(has_custom(&p) && text.contains("keeps its custom normals"), "{text}");
    let (p, text) = loaded(glb, "p = load(\"x.glb\") | flat() | smooth()").expect("a part");
    assert!(!has_custom(&p) && !text.contains("custom normals"), "{text}");
}

#[test]
fn normals_follow_the_node_and_a_file_without_them_shades_as_before() {
    let (s, glb) = file_of("a = box(1, 2, 1) | bevel(\"all\", 0.1, 2, harden_normals=true) | move(1, 0, 0)");
    let want = corners(s.get_part("a").expect("a"));
    // A node that mirrors and stretches: a normal turns by the inverse of the stretch.
    let node = |j: &mut Value| j["nodes"].as_array_mut().expect("nodes").iter_mut().filter(|n| n.get("mesh").is_some()).for_each(|n| n["scale"] = serde_json::json!([-2.0, 1.0, 1.0]));
    let (p, _) = loaded(changed(&glb, 0, node), "p = load(\"x.glb\")").expect("a part");
    let moved: Vec<(Vec3, Vec3)> = want.iter().map(|(q, n)| (Vec3::new(-2.0 * q.x, q.y, q.z), Vec3::new(-0.5 * n.x, n.y, n.z).normalized())).collect();
    assert!(has_custom(&p) && same_shading(&p, &moved));
    let none = |j: &mut Value| {
        for m in j["meshes"].as_array_mut().expect("meshes") {
            for p in m["primitives"].as_array_mut().expect("primitives") {
                p["attributes"].as_object_mut().expect("attributes").remove("NORMAL");
            }
        }
    };
    let (p, _) = loaded(changed(&glb, 0, none), "p = load(\"x.glb\")").expect("a part");
    assert!(!has_custom(&p) && p.smooth_angle_deg == Some(30.0));
}

#[test]
fn a_large_file_and_shells_in_each_other_come_back_in() {
    let (_, glb) = file_of("a = box(1, 1, 1)\nb = sphere(0.7, segs=12) | move(0.4, 0, 0)");
    // More than 32 MB of data, as large images make it.
    let (p, _) = loaded(changed(&glb, 34 << 20, |_| ()), "p = load(\"x.glb\") | move(0, 0, 1)").expect("our own file");
    assert!(p.signed_volume() > 2.0 && p.attrs.touching);
    // Still no part to build on, and a file from elsewhere is refused as before.
    let cut = loaded(glb.clone(), "p = load(\"x.glb\") | cut(box(0.1, 0.1, 9))").map(|r| r.1).expect_err("overlapping shells");
    assert!(cut.contains("overlap") || cut.contains("self-intersect") || cut.contains("non-manifold"), "{cut}");
    let other = loaded(changed(&glb, 0, |j| j["asset"]["generator"] = "another tool".into()), "p = load(\"x.glb\", yup=true)").map(|r| r.1).expect_err("overlapping shells");
    assert!(other.contains("overlap in volume"), "{other}");
    // A clean file of ours is an ordinary part.
    let (_, glb) = file_of("a = box(1, 1, 1)");
    assert!(!loaded(glb, "p = load(\"x.glb\")").expect("a part").0.attrs.touching);
}

#[test]
fn a_game_asset_loads_as_what_one_sees_close_up() {
    let (s, glb) = file_of("crate = box(1, 1, 1) | bevel(all, 0.06, 3) | mat(color=\"#885522\")\nlid = box(1, 1, 0.1, at=(0,0,0.6)) | joint(type=\"revolute\", pivot=(0,0.5,0.55), axis=\"x\") | mat(color=\"#335577\")\n\
        game_ready(target_tris=400, texture_size=64, lods=[1.0, 0.4], name=\"kit\", ao_rays=4)");
    let names = s.part_names();
    assert!(names.iter().any(|n| n.ends_with("_LOD1")) && names.len() > 3, "{names:?}");
    let tris = |m: &PolyMesh| m.faces.iter().map(|f| f.verts.len() - 2).sum::<usize>();
    let of = |f: &dyn Fn(&str) -> bool| names.iter().filter(|n| f(n)).map(|n| tris(s.get_part(n).expect("a part"))).sum::<usize>();
    let far = |n: &str| n.contains("_LOD1") || n.starts_with("UCX") || n.contains("-convcol") || n.contains("_collision");
    let (all, text) = loaded(glb.clone(), "p = load(\"x.glb\")").expect("the near level");
    assert_eq!(tris(&all), of(&|n| !far(n)), "{names:?}");
    assert!(text.contains("lower level(s) and collision shape(s)"), "{text}");
    // By name, a lower level alone, and a name that does not exist.
    let (low, text) = loaded(glb.clone(), "p = load(\"x.glb\", parts=[\"*_LOD1\"])").expect("the far level");
    assert_eq!(tris(&low), of(&|n| n.ends_with("_LOD1")));
    assert!(!text.contains("left out"), "{text}");
    let e = loaded(glb, "p = load(\"x.glb\", parts=\"wheel\")").expect_err("no such part");
    assert!(e.contains("no part of the file fits 'wheel'") && e.contains("LOD1"), "{e}");
}

#[test]
fn an_open_skin_of_a_game_asset_comes_back_as_a_surface() {
    let (_, glb) = file_of("body = box(1, 1, 1) | mat(color=\"#885522\")\npad = grid(0.4, 0.4, nx=2, ny=2, at=(0,0,0.51)) | mat(color=\"#335577\")\ngame_ready(target_tris=400, texture_size=64, lods=[1.0], name=\"kit\", ao_rays=0)");
    let (p, text) = loaded(glb.clone(), "p = load(\"x.glb\") | move(0, 0, 1)").expect("our own file");
    assert!(p.surface && text.contains("kind=surface"), "{text}");
    // A solid with a hole from another tool is still a mistake.
    let other = loaded(changed(&glb, 0, |j| j["asset"]["generator"] = "another tool".into()), "p = load(\"x.glb\")");
    assert!(other.is_err());
}

#[test]
fn parts_that_lie_flush_come_back_as_two_bodies() {
    // Four boxes round one edge: their points lie on each other, and welded they would share edges.
    let scene = "a = box(1,1,1)\nb = box(1,1,1,at=(1,0,0))\nc = box(1,1,1,at=(1,1,0))\nd = box(1,1,1,at=(0,1,0))";
    let (s, glb) = file_of(scene);
    let (p, _) = loaded(glb.clone(), "p = load(\"x.glb\")").expect("the scene");
    assert_eq!((p.verts.len(), marmor_core::separate::shell_ids(&p).1), (32, 4));
    // Each by itself, with its name.
    let parts = marmor_core::import::read_glb_parts(&glb, &Default::default()).expect("the parts");
    assert_eq!(parts.iter().map(|p| (p.0.as_str(), p.1.verts.len())).collect::<Vec<_>>(), [("a", 8), ("b", 8), ("c", 8), ("d", 8)]);
    let names = ["a", "b", "c", "d"];
    let all: Vec<(&str, &PolyMesh)> = names.iter().map(|n| (*n, &**s.get_part(n).expect(n))).collect();
    let obj = marmor_core::export::write_scene_obj_bytes(&all).expect("an .obj");
    let mut next = Scene::new();
    next.strict_manifold = true;
    next.insert_asset("x.obj", obj);
    run(&mut next, "p = load(\"x.obj\")").expect("the .obj");
    assert_eq!(next.get_part("p").expect("p").verts.len(), 32);
    // An .stl holds one mesh, and its shells may share walls as well.
    let mut whole = PolyMesh::clone(all[0].1);
    all[1..].iter().for_each(|p| whole.append_mesh(p.1));
    let stl = marmor_core::export::write_stl_binary_bytes(&whole).expect("an .stl");
    let mut next = Scene::new();
    next.strict_manifold = true;
    next.insert_asset("x.stl", stl);
    run(&mut next, "p = load(\"x.stl\")").expect("the .stl");
    assert_eq!(next.get_part("p").expect("p").verts.len(), 32);
    // A file of another program is one skin: its points are welded.
    let other = changed(&glb, 0, |j| j["asset"]["generator"] = "x".into());
    let mut next = Scene::new();
    next.insert_asset("x.glb", other);
    let said = run(&mut next, "p = load(\"x.glb\")").expect_err("not a solid");
    assert!(said.contains("V=18") && said.contains("WT=BAD"), "{said}");
}

/// `game_ready` puts all parts into one mesh, and those that share corners are welded there.
#[test]
fn parts_that_share_corners_in_one_mesh_come_apart_again() {
    let (_, glb) = file_of("body = box(1,1,1) | mat(\"steel\")\nplate = box(1,1,0.1,at=(0,0,0.55)) | mat(\"gold\")\npeg = box(0.2,0.2,0.2,at=(0.6,0.6,0))\n\
        game_ready(target_tris=600, texture_size=64, name=\"k\", collision=\"none\", ao_rays=2)");
    let (p, text) = loaded(glb, "p = load(\"x.glb\")").expect("a file of ours");
    assert_eq!(marmor_core::separate::shell_ids(&p).1, 3, "{text}");
    assert!((p.signed_volume() - 1.108).abs() < 1e-5, "{text}");
}

#[test]
fn bones_do_not_count_as_parts() {
    let (_, glb) = file_of("a = box(1, 1, 1)");
    // 20,000 nodes without a mesh, under the first one.
    let many = changed(&glb, 0, |j| {
        let nodes = j["nodes"].as_array_mut().expect("nodes");
        let n = nodes.len();
        nodes.extend((0..20_000).map(|_| serde_json::json!({"name": "bone"})));
        nodes[0]["children"] = (n..n + 20_000).collect::<Vec<_>>().into();
    });
    loaded(many, "p = load(\"x.glb\")").expect("bones");
    // Under itself, forty times or once, and two under each other.
    type Edit = fn(&mut Vec<Value>);
    let rings: [Edit; 3] = [
        |n| n[0]["children"] = vec![0; 40].into(),
        |n| n[0]["children"] = vec![0].into(),
        |n| {
            n[0]["children"] = vec![n.len()].into();
            n.push(serde_json::json!({"name": "back", "children": [0]}));
        },
    ];
    for ring in rings {
        let e = loaded(changed(&glb, 0, |j| ring(j["nodes"].as_array_mut().expect("nodes"))), "p = load(\"x.glb\")").expect_err("a node under itself");
        assert!(e.contains("not a tree"), "{e}");
    }
}

/// Images of one file read several times are there once, and the limit is that of the scene.
#[test]
fn the_same_image_is_held_once_and_all_images_count() {
    let (_, glb) = file_of("a = box(1,1,1) | smart_mat(\"steel\")\nbake(resolution=64, ao_rays=2)");
    let mut s = Scene::new();
    s.insert_asset("x.glb", glb);
    run(&mut s, "p = load(\"x.glb\")\nq = load(\"x.glb\") | move(3, 0, 0)").expect("two of them");
    run(&mut s, "r = load(\"x.glb\") | move(6, 0, 0)").expect("a third");
    let colour = |n: &str| s.get_part(n).expect(n).materials.iter().find_map(|m| m.maps.as_ref()?.base_color.clone()).expect("a colour image");
    assert!(std::sync::Arc::ptr_eq(&colour("p"), &colour("q")) && std::sync::Arc::ptr_eq(&colour("p"), &colour("r")));
    assert!(colour("p").image().is_some());
}

/// A scene that is full of the images of loaded models still takes a texture and one more model.
#[test]
fn images_of_loaded_models_leave_room_for_mat_and_for_the_next_model() {
    let grey = |side: usize, k: u8| marmor_core::texture::Texture::from_grey("grey", side, side, &vec![k; side * side]).bytes;
    let textured = |n: &str, image: &str| format!("{n} = box(1, 1, 1) | unwrap() | mat(\"{n}\", color_map=\"{image}\")\n");
    let model = |side: usize, k: u8| {
        let mut s = Scene::new();
        s.insert_asset("x.png", grey(side, k));
        run(&mut s, &textured("m", "x.png")).expect("a model");
        s.export_scene_glb_bytes(true).expect("a .glb")
    };
    // Images of 16 megapixels, where a server decodes 32.
    let mut s = Scene::new();
    for (name, bytes) in [("a.glb", model(4096, 1)), ("b.glb", model(4096, 2)), ("c.glb", model(4096, 3)), ("small.glb", model(64, 4)), ("wood.png", grey(64, 5))] {
        s.insert_asset(name, bytes);
    }
    let shown = |s: &Scene, n: &str| s.get_part(n).expect(n).materials.iter().find_map(|m| m.maps.as_ref()?.base_color.as_ref()?.image()).is_some();
    run(&mut s, "a = load(\"a.glb\")\nb = load(\"b.glb\")").expect("a full scene");
    run(&mut s, &textured("w", "wood.png")).expect("a texture in a full scene");
    run(&mut s, "d = load(\"small.glb\")\nc = load(\"c.glb\")").expect("more models");
    assert!(["a", "b", "w", "d", "c"].iter().all(|n| shown(&s, n)), "a model lost its colours");
}

/// Of a file with more images than may be decoded the colours come first, so that no part is white.
#[test]
fn colours_are_read_before_other_images_and_what_is_left_out_is_named() {
    let (_, glb) = file_of("a = box(1,1,1) | smart_mat(\"steel\")\nb = box(1,1,1,at=(3,0,0)) | smart_mat(\"oak\")\nbake(resolution=64, atlas=false, ao_rays=2)");
    let read = |pixels: usize| {
        let opts = marmor_core::import::ImportOptions { pixels, ..Default::default() };
        let p = marmor_core::import::read_glb_bytes_opts(&glb, &opts).expect("the scene");
        let maps: Vec<_> = p.materials.iter().filter_map(|m| m.maps.clone()).collect();
        assert_eq!(maps.len(), 2);
        let decoded = |t: &Option<std::sync::Arc<marmor_core::texture::Texture>>| t.as_ref().is_some_and(|t| t.image().is_some());
        (maps.iter().filter(|m| decoded(&m.base_color)).count(), maps.iter().filter(|m| decoded(&m.metallic_roughness)).count(), marmor_core::import::unseen_images())
    };
    assert_eq!(read(1 << 20), (2, 2, None));
    let (colours, others, told) = read(2 * 64 * 64);
    let told = told.expect("a warning");
    assert!((colours, others) == (2, 0) && told.contains("_ORM") && !told.contains("BaseColor"), "{told}");
}
