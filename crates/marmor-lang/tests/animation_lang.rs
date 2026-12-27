//! Animation clips: the keys and their errors, the movement between them, what the `.glb` and USD
//! files hold, poses to look at, and clips after `game_ready`.

use marmor_core::animation::{quat_mul, Curve, Motion};
use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};
use serde_json::Value;

fn eval(s: &mut Scene, code: &str) -> String {
    let o = eval_script(s, Dialect::Pipe, code).unwrap_or_else(|e| panic!("{e}\n{code}"));
    assert!(o.ok, "{}\n{code}", o.text);
    o.text
}

fn run(code: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let t = eval(&mut s, code);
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

/// A door on a hinge, a bolt that slides on the door, a fan without limits.
const DOOR: &str = "frame = box(1.2, 0.2, 2.2)\n\
    door = box(0.9, 0.05, 2, at=(0, -0.13, 0)) | joint(\"frame\", \"revolute\", axis=\"z\", limits=(-110, 0), pivot=(0.45, -0.13, 0))\n\
    bolt = box(0.1, 0.03, 0.04, at=(-0.35, -0.17, 0)) | joint(\"door\", \"prismatic\", axis=\"x\", limits=(0, 0.08), pivot=\"center\")\n\
    fan = box(0.5, 0.02, 0.08, at=(0, 0.12, 0.6)) | joint(\"frame\", \"revolute\", axis=\"y\", pivot=\"center\")\n";

/// A column of two bones and a cap that follows the upper one.
const LIMB: &str = "def rig(p) = p | armature(bones=[(\"low\", (0,0,-1), (0,0,0)), (\"up\", (0,0,0), (0,0,1), \"low\")], weights=\"none\")\n\
    limb = cyl(0.3, 2, 16) | subdivide(3) | vgroup(\"low\", expr=\"clamp(0.5 - z, 0, 1)\") | vgroup(\"up\", expr=\"clamp(0.5 + z, 0, 1)\") | rig()\n\
    cap = box(0.2, 0.2, 0.2, at=(0, 0, 1.2)) | vgroup(\"up\") | rig()\n";

fn at(s: &Scene, clip: &str, target: &str, motion: Motion, t: f64) -> [f64; 3] {
    let c = s.clip(clip).expect("a clip");
    Curve::new(c, c.tracks.iter().find(|k| k.target == target && k.motion == motion).expect("a track")).at(t)
}

fn near(a: Vec3, b: Vec3, by: f64) -> bool {
    (a - b).len() < by
}

struct Gltf {
    json: Value,
    bin: Vec<u8>,
}

impl Gltf {
    fn of(s: &Scene) -> Self {
        Self::read(&s.export_scene_glb_bytes(true).expect("a .glb"))
    }

    fn read(glb: &[u8]) -> Self {
        let n = u32::from_le_bytes(glb[12..16].try_into().expect("four bytes")) as usize;
        Self { json: serde_json::from_slice(&glb[20..20 + n]).expect("the glTF part"), bin: glb[28 + n..].to_vec() }
    }

    fn floats(&self, accessor: &Value) -> Vec<Vec<f64>> {
        let a = &self.json["accessors"][accessor.as_u64().expect("an index") as usize];
        let v = &self.json["bufferViews"][a["bufferView"].as_u64().expect("a view") as usize];
        let wide = match a["type"].as_str() { Some("SCALAR") => 1, Some("VEC3") => 3, _ => 4 };
        let start = v["byteOffset"].as_u64().expect("a place") as usize;
        let data = &self.bin[start..start + v["byteLength"].as_u64().expect("a length") as usize];
        let all: Vec<f64> = data.chunks(4).map(|b| f32::from_le_bytes(b.try_into().expect("four bytes")) as f64).collect();
        assert_eq!(all.len(), wide * a["count"].as_u64().expect("a count") as usize);
        all.chunks(wide).map(<[f64]>::to_vec).collect()
    }

    fn clip(&self, name: &str) -> &Value {
        self.json["animations"].as_array().expect("animations").iter().find(|a| a["name"] == name).unwrap_or_else(|| panic!("no {name}"))
    }

    /// (times, values, interpolation) of the channel for a node.
    fn channel(&self, clip: &str, node: &str, path: &str) -> (Vec<f64>, Vec<Vec<f64>>, String) {
        let a = self.clip(clip);
        let c = a["channels"].as_array().expect("channels").iter().find(|c| c["target"]["path"] == path && self.json["nodes"][c["target"]["node"].as_u64().expect("a node") as usize]["name"] == node);
        let s = &a["samplers"][c.unwrap_or_else(|| panic!("no {path} of {node}"))["sampler"].as_u64().expect("a sampler") as usize];
        (self.floats(&s["input"]).concat(), self.floats(&s["output"]), s["interpolation"].as_str().expect("a kind").to_string())
    }
}

#[test]
fn a_door_opens_in_every_file() {
    let (s, text) = run(&format!("{DOOR}animate(\"open\", \"bolt\", [(0, 0), (0.3, 0.08)], ease=\"linear\")\nanimate(\"open\", \"door\", [(0.3, 0), (1.5, -100)])\nanimate(\"spin\", \"fan\", [(0, 0), (1, 360)], ease=\"linear\", loop=true)"));
    assert!(text.contains("animate 'open': 1.5 s, bolt 0..0.08 m, door -100..0 deg") && text.contains("animate 'spin': 1 s loop, fan 0..360 deg"), "{text}");
    assert_eq!(text.matches("animate 'open'").count(), 1, "one line per clip");
    let g = Gltf::of(&s);
    let (t, q, how) = g.channel("open", "door", "rotation");
    assert!(how == "LINEAR" && t[0] as f32 == 0.3 && t[t.len() - 1] == 1.5 && t.len() == q.len());
    // Half way through the smooth turn it has turned half way: about +Y in glTF.
    let mid = &q[q.len() / 2];
    let (sin, cos) = (-50f64.to_radians() / 2.0).fsin_cos();
    assert!(mid[0].abs() < 1e-6 && (mid[1] - sin).abs() < 1e-6 && (mid[3] - cos).abs() < 1e-6, "{mid:?}");
    // The bolt slides from its own place on the door.
    let (t, p, _) = g.channel("open", "bolt", "translation");
    assert!(t.len() == 2 && (p[1][0] - p[0][0] - 0.08).abs() < 1e-6 && p[0][1] == p[1][1] && (p[0][0] + 0.8).abs() < 1e-6, "{p:?}");
    // A full turn needs keys in between, none more than 30 degrees apart.
    let (_, q, _) = g.channel("spin", "fan", "rotation");
    assert_eq!(q.len(), 13);
    assert!(q.windows(2).all(|w| (0..4).map(|i| w[0][i] * w[1][i]).sum::<f64>() > 0.96));
    let input = &g.json["accessors"][g.clip("spin")["samplers"][0]["input"].as_u64().expect("an index") as usize];
    assert!(input["min"][0] == 0.0 && input["max"][0] == 1.0 && g.clip("spin")["extras"]["marmor_loop"] == true);

    let usd = s.usd_files("textures").expect("a layer").layer;
    assert!(usd.contains("variants = { string Clip = \"open\" }") && usd.contains("endTimeCode = 36\n") && usd.contains("timeCodesPerSecond = 24"));
    assert!(usd.contains("uniform token[] xformOpOrder = [\"xformOp:translate\", \"xformOp:orient:joint\"]"));
    let open = &usd[usd.find("\"open\" {").expect("a variant")..usd.find("\"spin\" {").expect("another")];
    assert!(open.contains("over \"door\"") && open.contains("quatf xformOp:orient:joint.timeSamples = {\n7.2: (1,0,0,0),"), "{open}");
    // The fan rests while the door opens.
    assert!(open.contains("quatf xformOp:orient:joint = (1,0,0,0)"));
    assert_eq!(usd.matches('{').count(), usd.matches('}').count());
    // Dictionaries open on their own line, or readers refuse the file.
    assert!(usd.contains("    customLayerData = {\n") && usd.contains("dictionary clips = {\n"));
}

#[test]
fn a_pose_moves_what_hangs_on_a_part() {
    let (s, _) = run(&format!("{DOOR}animate(\"open\", \"bolt\", [(0, 0), (0.3, 0.08)])\nanimate(\"open\", \"door\", [(0.3, 0), (1.5, -90)])"));
    let c = s.clip("open").expect("a clip");
    let (rest, end) = (s.posed(c, 0.0), s.posed(c, 1.5));
    for n in ["frame", "door", "bolt"] {
        assert_eq!(rest.get_part(n).expect(n).verts, s.get_part(n).expect(n).verts, "{n} starts at rest");
    }
    // The bolt slides 0.08 along x, then turns with the door by -90 degrees about its hinge.
    let hinge = Vec3::new(0.45, -0.13, 0.0);
    let (a, b) = (s.get_part("bolt").expect("bolt"), end.get_part("bolt").expect("bolt"));
    for (p, q) in a.verts.iter().zip(&b.verts) {
        let d = *p + Vec3::new(0.08, 0.0, 0.0) - hinge;
        assert!(near(*q, hinge + Vec3::new(d.y, -d.x, d.z), 1e-9), "{p:?} -> {q:?}");
    }
    assert_eq!(end.get_part("frame").expect("frame").verts, s.get_part("frame").expect("frame").verts);
}

#[test]
fn bones_bend_like_pose_and_move_all_their_parts() {
    let (s, _) = run(&format!("{LIMB}animate(\"nod\", \"up\", turn=[(0, (0,0,0)), (0.5, (20,30,10))], move=[(0, (0,0,0)), (1, (0,0.1,0))])\nanimate(\"grow\", \"up\", scale=[(0, 1), (1, (1,1,2))], ease=\"linear\", part=\"cap\")"));
    let c = s.clip("nod").expect("a clip");
    // Same bend as the pose operation, then half of the move.
    let (posed, _) = run(&format!("{LIMB}limb = limb | pose(\"up\", (20, 30, 10))\ncap = cap | pose(\"up\", (20, 30, 10))"));
    for n in ["limb", "cap"] {
        let (a, b, p) = (s.posed(c, 0.5), s.get_part(n).expect(n), posed.get_part(n).expect(n));
        let a = a.get_part(n).expect(n);
        for i in 0..b.verts.len() {
            let w = if n == "cap" { 1.0 } else { (0.5 + b.verts[i].z).clamp(0.0, 1.0) };
            assert!(near(a.verts[i], p.verts[i] + Vec3::new(0.0, 0.05 * w, 0.0), 1e-6), "{n} {i}: {:?} {:?}", a.verts[i], p.verts[i]);
        }
    }
    // The parts share one skeleton, so the part named first moves both.
    let g = s.posed(s.clip("grow").expect("a clip"), 1.0);
    assert!((g.get_part("cap").expect("cap").aabb().max.z - 2.6).abs() < 1e-6 && (g.get_part("limb").expect("limb").aabb().max.z - 2.0).abs() < 1e-6);
    let f = Gltf::of(&s);
    let (_, q, _) = f.channel("nod", "up", "rotation");
    let last = &q[q.len() - 1];
    let turn = |axis: usize, deg: f64| { let (s, c) = (deg.to_radians() / 2.0).fsin_cos(); let mut q = [0.0, 0.0, 0.0, c]; q[axis] = s; q };
    let want = quat_mul(turn(2, 10.0), quat_mul(turn(1, 30.0), turn(0, 20.0)));
    assert!((last[0] - want[0]).abs() < 1e-6 && (last[1] - want[2]).abs() < 1e-6 && (last[2] + want[1]).abs() < 1e-6 && (last[3] - want[3]).abs() < 1e-6, "{last:?} {want:?}");
    let (_, sizes, _) = f.channel("grow", "up", "scale");
    assert_eq!(sizes[sizes.len() - 1], [1.0, 2.0, 1.0], "y is up in glTF");
    let usd = s.usd_files("textures").expect("a layer").layer;
    assert!(usd.contains("def SkelAnimation \"Motion\"") && usd.contains("rel skel:animationSource = </Root/cap/Motion>"));
}

#[test]
fn easing_stays_between_the_keys_and_loops_close() {
    let (s, _) = run(&format!(
        "{DOOR}animate(\"a\", \"door\", [(0, 0), (1, -40), (2, -50), (3, -20)])\nanimate(\"b\", \"door\", [(0, 0), (1, -40)], ease=\"step\")\n\
         animate(\"c\", \"door\", [(0, -10), (0.5, -60)], length=1, loop=true)\nanimate(\"d\", \"fan\", [(0, 0), (1, 270)], length=1.5, loop=true)\n\
         animate(\"e\", \"fan\", [(0, 0), (1, 180), (2, 360)], loop=true)"
    ));
    let door = |clip: &str, t: f64| at(&s, clip, "door", Motion::Joint, t)[0];
    for i in 0..=300 {
        let (t, v) = (i as f64 / 100.0, door("a", i as f64 / 100.0));
        let (lo, hi) = if t <= 1.0 { (-40.0, 0.0) } else if t <= 2.0 { (-50.0, -40.0) } else { (-50.0, -20.0) };
        assert!((lo - 1e-9..=hi + 1e-9).contains(&v), "{t}: {v}");
    }
    assert!((door("a", 1.0) + 40.0).abs() < 1e-9 && door("b", 0.999) == 0.0 && door("b", 1.0) == -40.0 && door("b", 5.0) == -40.0);
    // The loop goes back to its start in the time that is left, and round again.
    assert!((door("c", 1.0) + 10.0).abs() < 1e-9 && (door("c", 0.75) + 35.0).abs() < 1e-9 && (door("c", 1.5) + 60.0).abs() < 1e-9);
    // 270 degrees go on to 360, not back; an even turn keeps its speed across the seam.
    let fan = |clip: &str, t: f64| at(&s, clip, "fan", Motion::Joint, t)[0];
    assert!((fan("d", 1.5) - 360.0).abs() < 1e-9 && fan("d", 1.25) > 270.0);
    assert!((0..=20).all(|i| (fan("e", i as f64 / 10.0) - 18.0 * i as f64).abs() < 1e-9));
    let (t, _, how) = Gltf::of(&s).channel("b", "door", "rotation");
    assert!(how == "STEP" && t == [0.0, 1.0]);
}

#[test]
fn channels_with_the_same_times_share_them() {
    let (s, _) = run(&format!("{LIMB}animate(\"w\", \"up\", turn=[(0, (0,0,0)), (1, (0,40,0))])\nanimate(\"w\", \"low\", turn=[(0, (0,0,0)), (1, (9,4,0))], move=[(0, (0,0,0)), (1, (0,0,1))])"));
    let g = Gltf::of(&s);
    let samplers = g.clip("w")["samplers"].as_array().expect("samplers").clone();
    assert!(samplers.len() == 3 && samplers.iter().all(|x| x["input"] == samplers[0]["input"]), "{samplers:?}");
}

#[test]
fn wrong_clips_say_what_to_write() {
    let door = |line: &str| fails(&format!("{DOOR}{line}"));
    let limb = |line: &str| fails(&format!("{LIMB}{line}"));
    for (e, want) in [
        (door("animate(\"open\", \"door\", [(0, 0), (1, 80)])"), "'door' turns from -110 to 0 degrees (the limits of its joint), but the key at 1 s asks for 80"),
        (door("animate(\"open\", \"bolt\", [(0, 0), (1, 2)])"), "'bolt' slides from 0 to 0.08 m"),
        (door("animate(\"open\", \"frame\", [(0, 0), (1, 80)])"), "'frame' has no joint: give it one first"),
        (door("animate(\"open\", \"gate\", [(0, 0), (1, 80)])"), "there is no part 'gate' (parts on a joint: bolt, door, fan)"),
        (door("animate(\"open\", \"door\", [(0, 0), (0, -80)])"), "the keys' times must go up"),
        (door("animate(\"open\", \"door\", [0, -80])"), "keys are (seconds, value) pairs, as in [(0, 0), (1.5, 80)]"),
        (door("animate(\"open\", \"door\", [(0, 0), (1, -80)], loop=true)"), "loops, but 'door' starts at 0 and ends at -80: end on the start value, or give a length= after the last key"),
        (door("animate(\"open\", \"door\", [(0, 0), (1, -80)], length=0.5)"), "is 0.5 s long, but 'door' has a key at 1 s"),
        (door("animate(\"open\", \"door\", [(0, 0), (1, -80)], ease=\"bounce\")"), "unknown ease 'bounce' (valid: smooth, linear, step)"),
        (door("animate(\"open\", \"door\", turn=[(0, (0,0,0))])"), "'door' is a part and moves on its joint"),
        (door("animate(\"open\", \"door\")"), "'door' has no keys"),
        (door("animate(\"open\", \"fan\", [(0, 0), (1, 1000000)])"), "write one turn with loop=true"),
        (limb("animate(\"nod\", \"up\", [(0, 0), (1, 80)])"), "'up' is a bone, which has no axis of its own: write turn="),
        (limb("animate(\"nod\", \"neck\", turn=[(0, (0,0,0))])"), "there is no bone 'neck' (bones: low, up)"),
        (limb("animate(\"nod\", \"up\", turn=[(0, 0), (1, 80)])"), "as in turn=[(0, (0, 0, 0)), (0.5, (0, 40, 0))]"),
        (limb("animate(\"nod\", \"up\", scale=[(0, 0)])"), "must be above 0"),
    ] {
        assert!(e.contains(want), "{want}\n in {e}");
    }
}

#[test]
fn clips_follow_undo_and_del_and_warn_when_a_part_goes() {
    let (mut s, _) = run(&format!("{DOOR}animate(\"open\", \"door\", [(0, 0), (1, -80)])"));
    assert!(eval_script(&mut s, Dialect::Pipe, "animate(\"shut\", \"door\", [(0, -80), (1, 0)])\nanimate(\"shut\", \"door\", [(0, 5)])").map_or(true, |o| !o.ok));
    assert_eq!(s.clips.len(), 1, "a failed script changes nothing");
    eval(&mut s, "animate(\"shut\", \"door\", [(0, -80), (1, 0)])");
    assert_eq!(s.clips.len(), 2);
    s.undo().expect("a step back");
    assert_eq!(s.clips.len(), 1);
    let t = eval(&mut s, "del(\"bolt\")\ndel(\"door\")");
    assert!(t.contains("clip 'open' moves door, which the scene no longer has"), "{t}");
    assert!(Gltf::of(&s).json.get("animations").is_none());
    eval(&mut s, "del(\"open\")");
    assert!(s.clips.is_empty());
}

#[test]
fn a_view_shows_a_moment_or_four() {
    let (s, _) = run(&format!("{DOOR}animate(\"open\", \"door\", [(0, 0), (1, -80)])"));
    let pic = |view: &str| s.render_preview_scene_view_bytes(256, view).map_err(|e| e.to_string());
    let decode = |b: Vec<u8>| marmor_core::image::decode_image(&b).expect("a picture");
    let (start, end, four) = (decode(pic("iso@open:0").expect("start")), decode(pic("iso@open:1s").expect("end")), decode(pic("iso@open").expect("four")));
    assert!(start.width == 256 && four.width == 256 && four.height == 256 && start.rgba != end.rgba);
    // The first and last of the four are the start and the end at half size.
    let half = |v: &str| decode(s.render_preview_scene_view_bytes(128, v).expect("half"));
    let (a, b) = (half("iso@open:0"), half("iso@open:1"));
    for y in 0..128 {
        for x in 0..128 {
            let px = |i: &marmor_core::image::RgbaImage, x: usize, y: usize| i.rgba[(y * i.width + x) * 4..][..3].to_vec();
            assert!(px(&four, x, y) == px(&a, x, y) && px(&four, x + 128, y + 128) == px(&b, x, y), "{x} {y}");
        }
    }
    assert!(pic("iso@shut").expect_err("no such clip").contains("no clip 'shut' (clips: open)"));
    assert!(pic("iso@open:3").expect_err("too late").contains("is 1 s long"));
    assert!(pic("quad@open").expect_err("too small").contains("iso@open"));
    assert!(pic("iso+wire@open:0.5").is_ok());
}

/// Side, pictures, pause after the last one in hundredths of a second.
fn film(b: &[u8]) -> (usize, usize, u16) {
    assert!(b.starts_with(b"GIF89a") && b.ends_with(&[0x3B]) && b.windows(11).any(|w| w == b"NETSCAPE2.0"), "a film that repeats");
    let marks: Vec<usize> = (0..b.len() - 8).filter(|&i| b[i..].starts_with(&[0x21, 0xF9, 4]) && b[i + 7] == 0 && b[i + 8] == 0x2C).collect();
    let last = marks.last().expect("pictures");
    (u16::from_le_bytes([b[6], b[7]]).into(), marks.len(), u16::from_le_bytes([b[last + 4], b[last + 5]]))
}

#[test]
fn a_gif_plays_the_clip_or_turns_the_model() {
    use marmor_core::render::view_for;
    let (s, _) = run(&format!("{DOOR}animate(\"open\", \"door\", [(0, 0), (1, -80)])\nanimate(\"swing\", \"door\", [(0, 0), (0.4, -80), (0.8, 0)], loop=true)"));
    let pic = |view: &str| s.render_preview_scene_view_bytes(128, view).map_err(|e| e.to_string());
    assert_eq!((view_for("gif", "iso+wire@open"), view_for("GIF", "iso"), view_for("png", "iso@open")), ("iso+wire+gif@open".into(), "iso+gif".into(), "iso@open".into()));
    assert_eq!(film(&pic("iso+gif@open").expect("a clip")), (128, 26, 100), "rests on its last pose");
    assert_eq!(film(&pic("iso+gif@swing").expect("a loop")), (128, 20, 4), "no picture twice");
    assert_eq!(film(&pic("iso+gif").expect("a turn")).1, 72);
    assert_eq!(pic("iso+gif@open").expect("once"), pic("iso+gif@open").expect("twice"));
    let decode = |v: &str| marmor_core::image::decode_image(&pic(v).expect("a picture")).expect("a picture").rgba;
    assert!(decode("iso@turntable:0") != decode("iso@turntable:1.26"));
    assert!(pic("iso+gif@open:0.5").expect_err("a moment is no film").contains("write iso@open without a time"));
    // The extension alone asks for the film.
    let at = std::env::temp_dir().join(format!("marmor-film-{}.gif", std::process::id()));
    s.render_preview_scene_view(&at, 128, "iso@open").expect("written");
    let b = std::fs::read(&at).expect("read");
    std::fs::remove_file(&at).expect("removed");
    assert_eq!(film(&b).1, 26);
}

#[test]
fn clips_survive_game_ready() {
    let (s, text) = run(&format!(
        "{DOOR}{LIMB}animate(\"go\", \"door\", [(0, 0), (1, -80)])\nanimate(\"go\", \"up\", turn=[(0, (0,0,0)), (1, (0,40,0))], part=\"cap\")\n\
         del(\"frame\")\ndoor = door | joint(\"limb\", \"revolute\", axis=\"z\", limits=(-110, 0), pivot=(0.45, -0.13, 0))\nfan = fan | joint(\"limb\", \"revolute\", axis=\"y\", pivot=\"center\")\n\
         game_ready(target_tris=600, texture_size=64, lods=[1.0, 0.4], name=\"unit\")"
    ));
    assert!(!text.contains("no longer has"), "{text}");
    let g = Gltf::of(&s);
    let (_, q, _) = g.channel("go", "door", "rotation");
    assert!(q.len() > 4);
    assert!(g.channel("go", "up", "rotation").0.len() > 4);
    let c = s.clip("go").expect("a clip");
    let (rest, end) = (s.get_part("unit_LOD1").expect("a level").aabb(), s.posed(c, 1.0).get_part("unit_LOD1").expect("a level").aabb());
    assert!((rest.max.x - end.max.x).abs() > 0.3, "lower levels bend too: {rest:?} {end:?}");
    let usd = s.usd_files("textures").expect("a layer").layer;
    assert!(usd.contains("def SkelAnimation \"Motion\"") && usd.contains("quatf xformOp:orient:joint.timeSamples"));
}

#[test]
fn one_part_alone_keeps_the_clips_of_its_bones() {
    let (s, _) = run(&format!("{LIMB}animate(\"nod\", \"up\", turn=[(0, (0,0,0)), (1, (0,40,0))])"));
    let g = Gltf::read(&s.export_mesh_bytes(s.get_part("limb").expect("limb"), "glb").expect("a .glb"));
    assert!(g.channel("nod", "up", "rotation").0.len() > 4);
}

#[test]
fn bones_of_a_part_with_a_pivot_stay_in_place() {
    let (s, _) = run(&format!("{LIMB}del(\"cap\")\npivot(\"limb\", (0, 0, 1))"));
    let g = Gltf::of(&s);
    let nodes = g.json["nodes"].as_array().expect("nodes");
    let up = |n: &str| nodes.iter().find(|x| x["name"] == n).expect("a node")["translation"][1].as_f64().unwrap_or(0.0);
    assert!((up("limb_armature") - 1.0).abs() < 1e-6 && (up("low") + 2.0).abs() < 1e-6, "{} {}", up("limb_armature"), up("low"));
}

#[test]
fn the_same_clips_give_the_same_bytes() {
    let code = format!("{DOOR}{LIMB}animate(\"go\", \"door\", [(0, 0), (1, -80)])\nanimate(\"go\", \"up\", turn=[(0, (0,0,0)), (1, (10,40,0))], loop=true, length=2)");
    let files = || {
        let (s, _) = run(&code.replace("[(0, 0), (1, -80)]", "[(0, 0), (1, -80), (2, 0)]"));
        (s.export_scene_glb_bytes(true).expect("a .glb"), s.export_usd_bytes("usdz").expect("a .usdz"))
    };
    assert!(files() == files());
}
