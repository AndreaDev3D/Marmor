//! Parts that bring a UV layout of their own keep it through `bake()` and `game_ready()`.

use marmor_core::fmath::Fmath;
use marmor_core::scene::Scene;
use marmor_core::PolyMesh;
use marmor_lang::{eval_script, Dialect};

fn run(code: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let o = eval_script(&mut s, Dialect::Pipe, code).unwrap_or_else(|e| panic!("{e}\n{code}"));
    assert!(o.ok, "{}\n{code}", o.text);
    (s, o.text)
}

fn fails(code: &str) -> String {
    match eval_script(&mut Scene::new(), Dialect::Pipe, code) {
        Ok(o) if o.ok => panic!("expected an error for {code}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

/// A sleeve: its side is one rectangle across the image, the caps are two discs below it.
const SLEEVE: &str = "sleeve = cyl(0.3, 2, 24) | subdivide(2) | uv_project(kind=\"cylinder\", faces=\"side\", scale_to_bounds=true) | uv_transform(scale=(1, 0.75), offset=(0,0.12), faces=\"side\") \
    | uv_project(\"view\", axis=\"z\", faces=\"top\", scale_to_bounds=true) | uv_transform(scale=(0.2, 0.2), offset=(-0.35,-0.38), faces=\"top\") \
    | uv_project(\"view\", axis=\"z\", faces=\"bottom\", scale_to_bounds=true) | uv_transform(scale=(0.2, 0.2), offset=(0.35,-0.38), faces=\"bottom\") | smart_mat(\"fabric\")\n";
const OTHERS: &str = "hat = cone(0.3, 0.0, 0.5, 16) | smart_mat(\"painted_steel\") | move(0, 0, 1.4)\nfoot = box(0.5, 0.8, 0.2) | smart_mat(\"cast_iron\") | move(0, 0, -1.2)\n";

/// UVs of every mesh in the `.glb` by its name, sorted.
fn in_file(s: &Scene, name: &str) -> Vec<[u32; 2]> {
    let glb = s.export_scene_glb_bytes(true).expect("a .glb");
    let n = u32::from_le_bytes(glb[12..16].try_into().expect("four bytes")) as usize;
    let j: serde_json::Value = serde_json::from_slice(&glb[20..20 + n]).expect("JSON");
    let bin = &glb[20 + n + 8..];
    let mesh = j["meshes"].as_array().expect("meshes").iter().find(|m| m["name"] == name).unwrap_or_else(|| panic!("no {name}"));
    let mut out: Vec<[u32; 2]> = Vec::new();
    for p in mesh["primitives"].as_array().expect("primitives") {
        let a = &j["accessors"][p["attributes"]["TEXCOORD_0"].as_u64().expect("UVs") as usize];
        let v = &j["bufferViews"][a["bufferView"].as_u64().expect("a view") as usize];
        let at = (v["byteOffset"].as_u64().unwrap_or(0) + a["byteOffset"].as_u64().unwrap_or(0)) as usize;
        let stride = v["byteStride"].as_u64().unwrap_or(8) as usize;
        let get = |o: usize| u32::from_le_bytes(bin[o..o + 4].try_into().expect("four bytes"));
        out.extend((0..a["count"].as_u64().expect("a count") as usize).map(|i| [get(at + i * stride), get(at + i * stride + 4)]));
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn color(m: &PolyMesh) -> Vec<u8> {
    let maps = m.materials[m.faces[0].mat_id as usize].maps.as_ref().expect("maps");
    maps.base_color.as_ref().expect("an image").image().expect("pixels").rgba.clone()
}

/// The occlusion image, without the roughness and metal in it.
fn shade(m: &PolyMesh) -> Vec<u8> {
    let maps = m.materials[m.faces[0].mat_id as usize].maps.as_ref().expect("maps");
    maps.occlusion.as_ref().expect("shade").image().expect("pixels").rgba.chunks(4).flat_map(|p| [p[0], 0, 0, 0]).collect()
}

/// How many texels with their middle on the part differ between two of its images.
fn moved_texels(m: &PolyMesh, a: &[u8], b: &[u8]) -> usize {
    let side = ((a.len() / 4) as f64).sqrt() as usize;
    let on = |i: usize| {
        let p = [((i % side) as f32 + 0.5) / side as f32, 1.0 - ((i / side) as f32 + 0.5) / side as f32];
        m.faces.iter().any(|f| {
            let n = f.uvs.len();
            let mut turns = (0..n).map(|k| (f.uvs[k], f.uvs[(k + 1) % n])).map(|(a, b)| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]));
            let first = turns.next().unwrap_or(0.0);
            turns.all(|x| x * first >= 0.0)
        })
    };
    assert_eq!(a.len(), b.len());
    a.chunks(4).zip(b.chunks(4)).enumerate().filter(|(i, (p, q))| p != q && on(*i)).count()
}

#[test]
fn a_layout_alone_in_its_group_stays_and_so_do_its_texels() {
    let alone = format!("{SLEEVE}sleeve = sleeve | bake(128, ao_rays=4)\n{OTHERS}");
    let (before, t) = run(&alone);
    assert!(t.contains("3 islands (own UVs kept)"), "{t}");
    let (after, t) = run(&format!("{alone}game_ready(target_tris=4000, texture_size=64, name=\"t\", ao_rays=4, collision=\"none\", groups=[(\"arm\", [\"sleeve\"], 128)])"));
    assert!(t.contains("3 islands covering 82 %, own UVs kept") && t.contains("tris, own UVs and the textures of LOD0"), "{t}");
    assert_eq!(in_file(&before, "sleeve"), in_file(&after, "t_arm_LOD0"));
    let (old, new) = (before.get_part("sleeve").unwrap(), after.get_part("t_arm_LOD0").unwrap());
    assert_eq!(moved_texels(old, &color(old), &color(new)), 0, "the colours are copied, not sampled");
    // The other levels wear the very same images.
    let low = after.get_part("t_arm_LOD2").unwrap();
    assert!(std::sync::Arc::ptr_eq(new.materials[0].maps.as_ref().unwrap(), low.materials[0].maps.as_ref().unwrap()));

    // On the sleeve u is the angle and v the height, on every level.
    let side = |m: &PolyMesh| -> Vec<Vec<[f64; 4]>> {
        m.faces
            .iter()
            .filter(|f| f.verts.iter().any(|&v| m.verts[v].z.abs() < 0.98) || f.verts.iter().any(|&a| f.verts.iter().any(|&b| m.verts[a].z * m.verts[b].z < 0.0)))
            .map(|f| f.verts.iter().zip(&f.uvs).map(|(&v, uv)| { let p = m.verts[v]; [p.y.fatan2(p.x) / std::f64::consts::TAU, p.z, f64::from(uv[0]), f64::from(uv[1])] }).collect())
            .collect()
    };
    let round = |x: f64| x - x.round();
    let first = side(old)[0].clone();
    let turn = if (round(first[0][2] - first[0][0]) - round(first[1][2] - first[1][0])).abs() < 1e-3 && (round(first[0][2] - first[0][0]) - round(first[2][2] - first[2][0])).abs() < 1e-3 { 1.0 } else { -1.0 };
    let (u0, v0) = (first[0][2] - turn * first[0][0], first[0][3] - first[0][1] * 0.375);
    for level in ["t_arm_LOD0", "t_arm_LOD1", "t_arm_LOD2"] {
        let faces = side(after.get_part(level).unwrap());
        assert!(faces.len() > 40, "{level}: {}", faces.len());
        for f in faces {
            let us = f.iter().map(|c| c[2]);
            assert!(us.clone().fold(f64::MIN, Fmath::fmax) - us.fold(f64::MAX, Fmath::fmin) < 0.5, "{level}: a face runs across the seam: {f:?}");
            for [angle, z, u, v] in f {
                assert!(round(u - turn * angle - u0).abs() < 0.012 && (v - z * 0.375 - v0).abs() < 0.006, "{level}: {angle} {z} has {u} {v}");
            }
        }
    }
}

#[test]
fn beside_other_parts_a_layout_is_packed_as_one_block() {
    let (before, _) = run(SLEEVE);
    let (after, t) = run(&format!("{SLEEVE}{OTHERS}bake(256, ao_rays=4)"));
    assert!(t.contains("own UVs kept, packed as one block each: sleeve"), "{t}");
    let (old, new) = (before.get_part("sleeve").unwrap(), after.get_part("sleeve").unwrap());
    let pairs: Vec<([f64; 2], [f64; 2])> = old.faces.iter().zip(&new.faces).flat_map(|(a, b)| a.uvs.iter().zip(&b.uvs).map(|(p, q)| (p.map(f64::from), q.map(f64::from)))).collect();
    // One size, one place, perhaps a quarter turn for the whole of it.
    let far = pairs.iter().max_by(|a, b| (a.0[0] + a.0[1]).total_cmp(&(b.0[0] + b.0[1]))).unwrap();
    let near = pairs.iter().min_by(|a, b| (a.0[0] + a.0[1]).total_cmp(&(b.0[0] + b.0[1]))).unwrap();
    let d = [far.0[0] - near.0[0], far.0[1] - near.0[1], far.1[0] - near.1[0], far.1[1] - near.1[1]];
    let size = d[2].fhypot(d[3]) / d[0].fhypot(d[1]);
    let turned = d[2] * d[3] < 0.0;
    for (p, q) in &pairs {
        let (x, y) = ((p[0] - near.0[0]) * size, (p[1] - near.0[1]) * size);
        let (x, y) = if turned { (y, -x) } else { (x, y) };
        assert!((q[0] - near.1[0] - x).abs() < 1e-5 && (q[1] - near.1[1] - y).abs() < 1e-5, "{p:?} went to {q:?}");
    }
    let mut all = PolyMesh::new();
    ["sleeve", "hat", "foot"].iter().for_each(|n| all.append_mesh(after.get_part(n).unwrap()));
    assert!(marmor_core::uv_tools::overlaps(&all, None).0.is_empty());
    // The same in a game asset, on every level.
    let (_, t) = run(&format!("{SLEEVE}{OTHERS}game_ready(target_tris=900, texture_size=128, name=\"t\", ao_rays=4, collision=\"none\")"));
    assert_eq!(t.matches("own UVs kept, packed as one block each: sleeve").count(), 3, "{t}");
}

#[test]
fn layouts_that_share_the_square_stay_and_others_say_why_not() {
    let half = |n: &str, x: f64, u: f64| format!("{n} = box(1, 1, 1) | unwrap() | uv_transform(scale=(0.48, 0.96), pivot=(0, 0), offset=({u}, 0.02)) | smart_mat(\"oak\") | move({x}, 0, 0)\n");
    let two = format!("{}{}", half("a", 0.0, 0.01), half("b", 2.0, 0.51));
    let (before, _) = run(&two);
    for end in ["bake(128, ao_rays=4)", "bake(128, ao_rays=4, uv=\"keep\")"] {
        let (s, t) = run(&format!("{two}{end}"));
        assert!(t.contains("(own UVs kept)"), "{t}");
        assert!(["a", "b"].iter().all(|n| in_file(&s, n) == in_file(&before, n)));
    }
    let (_, t) = run(&format!("{two}game_ready(target_tris=300, texture_size=64, lods=[1.0], name=\"t\", ao_rays=4)"));
    assert!(t.contains("own UVs kept,") || t.contains("own UVs kept\n") || t.contains("own UVs kept"), "{t}");
    let (_, t) = run(&format!("{two}game_ready(target_tris=300, texture_size=64, lods=[1.0], name=\"t\", ao_rays=4, uv=\"unwrap\")"));
    assert!(!t.contains("own UVs"), "{t}");

    // Two layouts that both fill the square; a mirrored one that lies on itself; a tiling one.
    let over = "a = box(1, 1, 1) | unwrap() | smart_mat(\"oak\")\nb = box(1, 1, 1) | unwrap() | smart_mat(\"oak\") | move(2, 0, 0)\n";
    assert!(fails(&format!("{over}bake(128, uv=\"keep\")")).contains("lie over each other"));
    let (_, t) = run(&format!("{over}bake(128, ao_rays=4)"));
    assert!(t.contains("own UVs kept, packed as one block each: a, b"), "{t}");
    let folded = "a = box(1, 1, 1) | uv_project(\"view\", axis=\"z\") | smart_mat(\"oak\")\nb = box(1, 1, 1) | unwrap() | uv_transform(scale=(3, 3)) | smart_mat(\"oak\") | move(2, 0, 0)\nc = box(1, 1, 1) | smart_mat(\"oak\") | move(4, 0, 0)\n";
    let (_, t) = run(&format!("{folded}bake(128, ao_rays=4)"));
    assert!(t.contains("own UVs of a repacked because some faces have no area in the UV map") && t.contains("own UVs of b repacked because some UVs are outside the unit square"), "{t}");
    assert!(fails(&format!("{folded}game_ready(uv=\"keep\")")).contains("parts that bring a UV layout keep it"));
    // A picture laid on a face with uv_fit is a layout too, and it is told that it cannot stay.
    let fitted = "a = box(1, 1, 1) | uv_fit(\"front\") | smart_mat(\"oak\")\nb = sphere(0.5) | smart_mat(\"oak\") | move(2, 0, 0)\nbake(128, ao_rays=4)";
    let (_, t) = run(fitted);
    assert!(t.contains("own UVs of a repacked because"), "{t}");
    // The usual UVs of a primitive are no layout of its own.
    let (_, t) = run("a = box(1, 1, 1) | smart_mat(\"oak\")\nb = sphere(1) | smart_mat(\"oak\") | move(3, 0, 0)\nbake(128, ao_rays=4)");
    assert!(!t.contains("own UVs"), "{t}");
}

#[test]
fn a_loaded_part_keeps_its_layout_and_its_baked_shade() {
    let (s, _) = run(&format!("{SLEEVE}lid = cyl(0.8, 0.1, 24) | smart_mat(\"oak\") | move(0, 0, 1.1)\nbake(64, ao_rays=16, ao_distance=3, atlas=false)"));
    let mut next = Scene::new();
    let mut alone = Scene::new();
    alone.set_part("sleeve", s.get_part("sleeve").unwrap().as_ref().clone()).unwrap();
    next.assets.insert("sleeve.glb".into(), alone.export_scene_glb_bytes(true).expect("a .glb"));
    let o = eval_script(&mut next, Dialect::Pipe, &format!("sleeve = load(\"sleeve.glb\")\n{OTHERS}game_ready(target_tris=9000, texture_size=64, lods=[1.0], name=\"t\", ao_rays=0, groups=[(\"arm\", [\"sleeve\"])])")).expect("runs");
    assert!(o.ok && o.text.contains("own UVs kept"), "{}", o.text);
    assert_eq!(in_file(&alone, "sleeve"), in_file(&next, "t_arm_LOD0"));
    let (old, new) = (alone.get_part("sleeve").unwrap(), next.get_part("t_arm_LOD0").unwrap());
    assert!(shade(old).chunks(4).any(|p| p[0] < 250));
    assert_eq!(moved_texels(old, &shade(old), &shade(new)), 0);
    // Without rays the others have none.
    assert!(next.get_part("t_LOD0").unwrap().materials[0].maps.as_ref().unwrap().occlusion.is_none());
}

/// The share of the area whose texture shows more of the other half's colour: red above, blue below.
fn wrong_half(m: &PolyMesh) -> f64 {
    let (mut all, mut wrong) = (0.0, 0.0);
    for (fi, f) in m.faces.iter().enumerate() {
        let maps = m.materials[f.mat_id as usize].maps.as_ref().expect("maps");
        let image = maps.base_color.as_ref().expect("an image").image().expect("pixels");
        let n = f.uvs.len() as f32;
        let uv = f.uvs.iter().fold([0.0; 2], |s, q| [s[0] + q[0] / n, s[1] + q[1] / n]);
        let x = ((uv[0] * image.width as f32) as usize).min(image.width as usize - 1);
        let y = (((1.0 - uv[1]) * image.height as f32) as usize).min(image.height as usize - 1);
        let px = &image.rgba[(y * image.width as usize + x) * 4..][..3];
        let z = m.face_centroid(fi).z;
        all += m.face_area(fi);
        if (px[0] > px[2]) != (z > 0.0) && z.abs() > 0.02 {
            wrong += m.face_area(fi);
        }
    }
    wrong / all
}

#[test]
fn a_level_that_cannot_hold_the_seams_gets_a_texture_of_its_own() {
    let asset = |part: &str, tris: usize| run(&format!("{part} | mat(\"m\", color=\"#2020ff\") | mat(\"r\", color=\"#ff2020\", faces=\"z>0\")\ngame_ready(target_tris={tris}, texture_size=512, name=\"as\", lods=[1.0, 0.5, 0.2], collision=\"none\", ao_rays=1)"));
    for (part, tris) in [("ball = sphere(0.5, segs=48) | unwrap(angle=10)", 400), ("ring = torus(0.5, 0.2) | unwrap(angle=15)", 300)] {
        let (s, t) = asset(part, tris);
        for li in 0..3 {
            let bad = wrong_half(s.get_part(&format!("as_LOD{li}")).expect("a level"));
            assert!(bad < 0.02, "{part}: LOD{li} shows {:.1} % of the other half's colour\n{t}", bad * 100.0);
        }
        assert!(t.contains("repacked because its seams hold more triangles than this level allows"), "{t}");
    }
}
