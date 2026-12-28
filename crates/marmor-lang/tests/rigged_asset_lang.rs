//! Characters: a cage laid by hand with `polyhedron`, bones on several parts, and one skeleton for
//! every level of the exported asset.

use marmor_core::attributes as at;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};
use serde_json::Value;

fn run(code: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let o = eval_script(&mut s, Dialect::Pipe, code).unwrap_or_else(|e| panic!("{e}\n{code}"));
    assert!(o.ok, "{}\n{code}", o.text);
    let t = o.text;
    (s, t)
}

fn fails(code: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, code) {
        Ok(o) if o.ok => panic!("expected an error for {code}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

const CUBE: &str = "polyhedron([(0,0,0),(1,0,0),(0,1,0),(1,1,0),(0,0,1),(1,0,1),(0,1,1),(1,1,1)], [[0,2,3,1],[4,5,7,6],[0,1,5,4],[2,6,7,3],[0,4,6,2],[1,3,7,5]]";

/// A limb of two bones, a plate that follows the upper one, and a stone without bones.
const LIMB: &str = "def rig(p) = p | armature(bones=[(\"lower\", (0,0,-1), (0,0,0)), (\"upper\", (0,0,0), (0,0,1), \"lower\")], weights=\"none\")\n\
    limb = cyl(0.3, 2, 24) | subdivide(3) | vgroup(\"lower\", expr=\"clamp(0.5 - z, 0, 1)\") | vgroup(\"upper\", expr=\"clamp(0.5 + z, 0, 1)\") | rig()\n\
    plate = box(0.2, 0.5, 0.6) | move(0.45, 0, 0.5) | subdivide(2) | vgroup(\"upper\") | rig()\n";

#[test]
fn a_cage_takes_tags_weights_and_subdivision() {
    let (s, text) = run(&format!(
        "a = {CUBE}, tags=[(\"lid\", [1])], weights=[(\"low\", [(0,1),(1,1),(2,1),(3,1)]), (\"high\", [(4,1),(5,1),(6,1),(7,1)])]) | subsurf(1)\n\
         b = {CUBE}, at=(5, 0, 0))\n\
         c = polyhedron([(0,0,0),(1,0,0),(1,1,0),(0,1,0)], [[0,1,2,3]], at=(9, 0, 0))"
    ));
    assert!(text.contains("polyhedron: 6 faces, 6 quads, solid") && text.contains("1 quads, open surface, 4 open edges"), "{text}");
    let a = s.get_part("a").unwrap();
    assert_eq!((a.faces.len(), a.faces.iter().filter(|f| f.has_tag("lid")).count()), (24, 4));
    // Subdividing spreads the weights: they still add up to one everywhere.
    let (lo, hi) = (at::point_weights(a, "low").unwrap(), at::point_weights(a, "high").unwrap());
    assert!(lo.iter().zip(&hi).all(|(x, y)| (x + y - 1.0).abs() < 1e-9) && lo.iter().any(|x| (x - 0.5).abs() < 1e-9));
    assert!(s.get_part("b").unwrap().verts.iter().all(|v| v.x > 4.4));
    assert!(s.get_part("c").unwrap().surface);
}

#[test]
fn a_wrong_cage_says_how_to_write_it() {
    assert!(fails("a = polyhedron([(0,0,0),(1,0,0),(0,1,0)])").contains("write polyhedron([(x, y, z), ...], [[0, 1, 2, 3], ...])"));
    assert!(fails(&format!("a = {CUBE}, tags=[\"lid\"])")).contains("tags is a list of (\"name\", [face, ...])"));
    assert!(fails(&format!("a = {CUBE}, weights=[(\"low\", [0, 1])])")).contains("a weight is a (point, weight) pair"));
}

fn gltf(s: &Scene) -> Value {
    let glb = s.export_scene_glb_bytes(true).expect("a .glb");
    let n = u32::from_le_bytes(glb[12..16].try_into().expect("four bytes")) as usize;
    serde_json::from_slice(&glb[20..20 + n]).expect("the glTF part")
}

#[test]
fn every_level_of_a_rigged_asset_bends_on_one_skeleton() {
    let (s, text) = run(&format!("{LIMB}stone = box(0.3) | move(0, 0.8, 0)\ngame_ready(target_tris=600, texture_size=256, name=\"arm\")"));
    assert!(text.contains("skeleton of 2 bones, shared by all levels (without bones of their own, so they follow 'lower': stone)"), "{text}");
    for l in 0..3 {
        let m = s.get_part(&format!("arm_LOD{l}")).unwrap_or_else(|_| panic!("level {l}"));
        assert_eq!(at::bones(m).iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["lower", "upper"], "level {l}");
        let (lo, up) = (at::point_weights(m, "lower").unwrap(), at::point_weights(m, "upper").unwrap());
        for (i, v) in m.verts.iter().enumerate() {
            let w = (0.5 + v.z).clamp(0.0, 1.0);
            let want = if v.y > 0.6 { [1.0, 0.0] } else if v.x > 0.34 { [0.0, 1.0] } else { [1.0 - w, w] };
            assert!((lo[i] - want[0]).abs() < 0.06 && (up[i] - want[1]).abs() < 0.06, "level {l} at {v:?}: {} {}", lo[i], up[i]);
        }
    }
    let j = gltf(&s);
    assert_eq!(j["skins"].as_array().unwrap().len(), 1, "one skeleton");
    let nodes = j["nodes"].as_array().unwrap();
    let skinned: Vec<&str> = nodes.iter().filter(|n| n["skin"] == 0).map(|n| n["name"].as_str().unwrap()).collect();
    assert_eq!(skinned, ["arm_LOD0", "arm_LOD1", "arm_LOD2"]);
    assert_eq!(nodes.iter().filter(|n| n["name"] == "upper").count(), 1);
    assert!(nodes.iter().any(|n| n["name"] == "arm_armature"));
}

#[test]
fn parts_with_the_same_bones_share_them_and_others_keep_their_own() {
    let (s, _) = run(&format!("{LIMB}other = box(0.4, 0.4, 2) | subdivide(1) | move(3, 0, 0) | armature(bones=[(\"solo\", (3,0,-1), (3,0,1))])"));
    let j = gltf(&s);
    assert_eq!(j["skins"].as_array().unwrap().len(), 2);
    let by = |n: &str| j["nodes"].as_array().unwrap().iter().find(|x| x["name"] == n).unwrap()["skin"].clone();
    assert_eq!(by("limb"), by("plate"));
    assert_ne!(by("limb"), by("other"));
}

#[test]
fn the_same_bone_in_two_places_is_an_error() {
    let e = fails("a = box(1) | armature(bones=[(\"b\", (0,0,-1), (0,0,1))])\nb = box(1) | move(3,0,0) | armature(bones=[(\"b\", (3,0,-1), (3,0,1))])\ngame_ready(target_tris=100, texture_size=64)");
    assert!(e.contains("part 'b' has a bone 'b' that sits elsewhere"), "{e}");
}

#[test]
fn simplified_open_shells_stay_surfaces() {
    let (s, text) = run("shell = sphere(1, 24) | mask(sel=\"z>-0.2\") | subdivide(1)\ngame_ready(target_tris=9000, texture_size=64, collision=\"box\", name=\"cap\")");
    assert!(!text.contains("invalid solid"), "{text}");
    for l in 0..3 {
        assert!(s.get_part(&format!("cap_LOD{l}")).unwrap().surface, "level {l}");
    }
}

#[test]
fn a_simplified_limb_keeps_edges_where_it_bends() {
    // A straight arm needs no edge between its ends, until it bends.
    let arm = "arm = tube([(0, 0, -1.5 + i*0.05) for i in range(61)], r=0.3, segs=24) | smooth() | mat(\"m\") | armature(bones=[(\"low\", (0,0,-1.5), (0,0.1,0)), (\"up\", (0,0.1,0), (0,0,1.5), \"low\")])\n\
        high = arm | pose(\"up\", (100, 0, 0))\n";
    let bent = |extra: &str| {
        let (s, _) = run(&format!("{arm}{extra}game_ready(target_tris=90, texture_size=64, lods=[1.0], parts=[\"arm\"], collision=\"none\", name=\"a\")\nbent = a_LOD0 | pose(\"up\", (100, 0, 0), contact=true)"));
        let volume = |n: &str| s.get_part(n).expect(n).signed_volume();
        assert!(s.get_part("bent").expect("bent").faces.len() <= 100);
        volume("bent") / volume("high")
    };
    for extra in ["", "animate(\"lift\", \"up\", turn=[(0, (0, 0, 0)), (1, (110, 0, 0))])\n"] {
        let kept = bent(extra);
        assert!(kept > 0.8, "{extra}: {kept}");
    }
}

/// A body that only knows one bone, an arm, a head with a shape key and an eye, a helmet over it and a box on the belt.
const HERO: &str = "def rig(p) = p | armature(bones=[(\"hips\", (0,0,0.9), (0,0,1.2)), (\"head\", (0,0,1.55), (0,0,1.9), \"hips\"), (\"arm\", (0.2,0,1.5), (0.7,0,1.5), \"hips\")], weights=\"none\")\n\
    body = cyl(0.2, 0.7, 24, at=(0,0,1.2)) | vgroup(\"hips\") | armature(bones=[(\"hips\", (0,0,0.9), (0,0,1.2))], weights=\"none\")\n\
    body_arm = cyl(0.06, 0.5, 16, axis=x, at=(0.45,0,1.5)) | vgroup(\"arm\") | rig()\n\
    head_skull = sphere(0.13, segs=24, at=(0,0,1.7)) | shape_key(\"open\", offset=\"(0, 0, -max(0, 1.7 - z))\") | vgroup(\"head\") | rig()\n\
    head_eye = sphere(0.03, segs=12, at=(0.05,-0.11,1.72)) | vgroup(\"head\") | rig()\n";
const HELMET: &str = "helmet = cyl(0.17, 0.1, 24, at=(0,0,1.8)) | cut(cyl(0.15, 0.2, 24, at=(0,0,1.7))) | vgroup(\"head\") | rig()\n";

#[test]
fn groups_are_meshes_of_their_own_on_one_skeleton() {
    let (s, text) = run(&format!(
        "{HERO}{HELMET}animate(\"nod\", \"head\", turn=[(0, (0,0,0)), (1, (20,0,0))], part=\"head_eye\")\nanimate(\"talk\", \"open\", shape=[(0, 0), (1, 1)], part=\"head_skull\")\n\
         socket(\"grip\", at=(0.7,0,1.5), bone=\"arm\", part=\"body_arm\")\nsocket(\"lamp\", at=(0,-0.17,1.8), bone=\"head\", part=\"helmet\")\n\
         game_ready(target_tris=600, texture_size=128, lods=[1.0, 0.5], name=\"hero\", engine=\"unity\", ao_rays=4, groups=[(\"head\", [\"head_*\"], 256), (\"helmet\", \"helmet\", 64, 0.1)])"
    ));
    assert_eq!(s.part_names(), ["hero_LOD0", "hero_LOD1", "hero_collision", "hero_head_LOD0", "hero_head_LOD1", "hero_helmet_LOD0", "hero_helmet_LOD1"]);
    assert!(text.contains("3 meshes with textures of their own: hero (2 part(s)), hero_head (2 part(s), 1 shape key(s)), hero_helmet (1 part(s))"), "{text}");
    let tris = |n: &str| s.get_part(n).expect(n).faces.len();
    assert!(tris("hero_helmet_LOD0") <= 66 && tris("hero_LOD0") + tris("hero_head_LOD0") + tris("hero_helmet_LOD0") <= 630, "{text}");
    let side = |n: &str| s.get_part(n).expect(n).materials[0].maps.as_ref().and_then(|m| m.base_color.as_ref()).and_then(|t| t.size()).expect("an image").0;
    assert_eq!(["hero_LOD0", "hero_head_LOD0", "hero_helmet_LOD0"].map(side), [128, 256, 64]);

    let j = gltf(&s);
    assert_eq!(j["skins"].as_array().unwrap().len(), 1, "one skeleton");
    let nodes = j["nodes"].as_array().unwrap();
    for bone in ["hips", "head", "arm", "hero_armature"] {
        assert_eq!(nodes.iter().filter(|n| n["name"] == bone).count(), 1, "{bone}");
    }
    assert_eq!(j["skins"][0]["joints"].as_array().unwrap().len(), 3);
    let keyed = |n: &&Value| j["meshes"][n["mesh"].as_u64().unwrap() as usize]["primitives"][0]["targets"].is_array();
    let skinned: Vec<&Value> = nodes.iter().filter(|n| n["skin"] == 0).collect();
    assert_eq!(skinned.len(), 6);
    assert_eq!(skinned.iter().copied().filter(keyed).map(|n| n["name"].as_str().unwrap()).collect::<Vec<_>>(), ["hero_head_LOD0", "hero_head_LOD1"]);
    let under = |bone: &str, child: &str| nodes.iter().find(|n| n["name"] == bone).unwrap()["children"].as_array().unwrap().iter().any(|c| nodes[c.as_u64().unwrap() as usize]["name"] == child);
    assert!(under("arm", "grip") && under("head", "lamp"));
    // A clip that was meant for one part moves the skeleton, and with it every piece.
    let posed = s.posed(s.clip("nod").expect("a clip"), 1.0);
    for n in ["hero_head_LOD0", "hero_helmet_LOD1"] {
        assert_ne!(posed.get_part(n).expect(n).verts, s.get_part(n).expect(n).verts, "{n}");
    }
    assert_eq!(j["animations"].as_array().unwrap().iter().find(|a| a["name"] == "nod").unwrap()["channels"].as_array().unwrap().len(), 1);
    // USD: one skeleton, and one switch for the levels of all pieces.
    let usd = s.usd_files("textures").expect("a layer").layer;
    assert_eq!((usd.matches("def Skeleton ").count(), usd.matches("variantSet \"LOD\"").count()), (1, 1));
}

#[test]
fn a_helmet_that_comes_off_leaves_no_shade() {
    let picture = |helmet: &str, group: &str| {
        let (s, _) = run(&format!("{HERO}{helmet}game_ready(target_tris=90000, texture_size=128, lods=[1.0], name=\"hero\", collision=\"none\", ao_distance=0.2, remove_hidden=true, groups=[(\"head\", [\"head_*\"]){group}])"));
        s.get_part("hero_head_LOD0").expect("the head").materials[0].maps.as_ref().and_then(|m| m.occlusion.clone()).expect("an image").bytes.clone()
    };
    let bare = picture("", "");
    assert!(picture(HELMET, ", (\"helmet\", [\"helmet\"])") == bare);
    assert!(picture(HELMET, "") != bare, "the main mesh stays, so it does shade the head");
}

#[test]
fn an_asset_may_consist_of_groups_only() {
    let (s, text) = run(&format!(
        "{HERO}visor = box(0.2, 0.02, 0.05, at=(0,-0.18,1.7)) | joint(\"head_skull\", \"revolute\", axis=\"x\", pivot=(0,0,1.75))\nsocket(\"grip\", at=(0.7,0,1.5), bone=\"arm\", part=\"body_arm\")\n\
         game_ready(target_tris=300, texture_size=64, lods=[1.0, 0.5], name=\"hero\", ao_rays=4, groups=[(\"head\", [\"head_*\", \"visor\"]), (\"body\", \"body*\", 0.5)])"
    ));
    assert_eq!(s.part_names(), ["hero_body_LOD0", "hero_body_LOD1", "hero_collision", "hero_head_LOD0", "hero_head_LOD1", "visor", "visor_LOD1"]);
    assert!(text.contains("hero_head (3 part(s), 1 shape key(s)), hero_body (2 part(s))"), "{text}");
    // Pictures leave out the shape, although there is no hero_LOD0.
    assert!(s.is_secondary("hero_collision") && s.is_secondary("hero_body_LOD1") && !s.is_secondary("hero_body_LOD0"));
    let j = gltf(&s);
    assert_eq!(j["skins"].as_array().unwrap().len(), 1);
    let nodes = j["nodes"].as_array().unwrap();
    assert!(nodes.iter().any(|n| n["name"] == "hero_armature"));
    let arm = nodes.iter().find(|n| n["name"] == "arm").unwrap()["children"].as_array().expect("the socket").len();
    assert_eq!(arm, 1);
    assert_eq!(s.get_part("visor").expect("visor").materials[0].name, "hero_head");
}

#[test]
fn a_part_named_like_the_collision_shape_of_a_shorter_name_is_a_part() {
    let (s, _) = run("lamp = box(0.2)\ngame_ready(name=\"wall_lamp\", target_tris=100, texture_size=64, lods=[1.0, 0.5], ao_rays=2)\nwall_collision = box(3, 0.2, 2)");
    assert!(s.is_secondary("wall_lamp_collision") && s.is_secondary("wall_lamp_LOD1") && !s.is_secondary("wall_collision"));
    let back = marmor_core::import::read_glb_parts(&s.export_scene_glb_bytes(true).expect("a file"), &Default::default()).expect("its parts");
    let names: Vec<&str> = back.iter().map(|p| p.0.as_str()).collect();
    assert_eq!(names, ["wall_collision", "wall_lamp_LOD0"]);
    // The same names given by hand, without a node above.
    let (s, _) = run("wall_lamp_LOD0 = box(0.2)\nwall_collision = box(3, 0.2, 2, at=(0,1,0))");
    assert!(!s.is_secondary("wall_collision"));
    let back = marmor_core::import::read_glb_parts(&s.export_scene_glb_bytes(true).expect("a file"), &Default::default()).expect("its parts");
    assert_eq!(back.len(), 2);
}

#[test]
fn a_wrong_group_says_what_to_do() {
    for (groups, says) in [
        ("\"head\"", "groups is a list of (\"name\", [\"part\", \"start_*\"])"),
        ("[(\"head\", [\"hed_*\"])]", "no part fits 'hed_*' of group 'head' (parts: body, body_arm, head_eye, head_skull)"),
        ("[(\"head\", [\"head_*\"]), (\"eye\", [\"head_eye\"])]", "no part is left for 'eye'"),
        ("[(\"LOD1\", [\"head_*\"])]", "cannot name a group"),
        ("[(\"a\", [\"head_*\"]), (\"a\", [\"body\"])]", "two groups 'a'"),
        ("[(\"head\", [\"head_*\"], 0.4), (\"body\", [\"body\"], 0.6)]", "leaves nothing for the other parts"),
        ("[(\"head\", [\"head_*\"], 100.5)]", "one texture size from 16"),
    ] {
        let e = fails(&format!("{HERO}game_ready(target_tris=300, texture_size=64, name=\"hero\", groups={groups})"));
        assert!(e.contains(says), "{groups}: {e}");
    }
}
