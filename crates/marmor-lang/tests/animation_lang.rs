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
fn a_curve_a_hair_beyond_the_limits_stops_there_with_a_warning() {
    let play = |line: &str| {
        let mut s = Scene::new();
        let o = eval_script(&mut s, Dialect::Pipe, &format!("{DOOR}{line}")).expect("a clip");
        (s, o.text)
    };
    let (s, t) = play("animate(\"open\", \"door\", [(0, 0.02), (1, -110.02), (2, -50)])");
    assert!(t.contains("'door' turns from -110 to 0 degrees (the limits of its joint); keys up to 0.02 beyond were set to the limit"), "{t}");
    let keys: Vec<f64> = s.clip("open").expect("the clip").tracks[0].keys.iter().map(|k| k.1[0]).collect();
    assert_eq!(keys, [0.0, -110.0, -50.0]);
    let (s, t) = play("animate(\"lock\", \"bolt\", [(0, 0), (1, 0.0805)])");
    assert!(t.contains("beyond were set to the limit"), "{t}");
    assert_eq!(s.clip("lock").expect("the clip").tracks[0].keys[1].1[0], 0.08);
    // Within the limits nothing is said, and more than a hair is a mistake.
    assert!(!play("animate(\"open\", \"door\", [(0, 0), (1, -110)])").1.contains("beyond"));
    assert!(fails(&format!("{DOOR}animate(\"open\", \"door\", [(0, 0), (1, -112)])")).contains("asks for -112"));
    assert!(fails(&format!("{DOOR}animate(\"lock\", \"bolt\", [(0, 0), (1, 0.09)])")).contains("asks for 0.09"));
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

/// Name of the parent and place in the model (z up) of a node, along the tree of the file.
fn node(g: &Gltf, name: &str) -> (String, Vec3) {
    let nodes = g.json["nodes"].as_array().expect("nodes");
    let of = |n: &str| nodes.iter().position(|x| x["name"] == n).unwrap_or_else(|| panic!("no node {n}"));
    let num = |v: &Value, k: usize, or: f64| v.get(k).and_then(Value::as_f64).unwrap_or(or);
    let up = |i: usize| nodes.iter().position(|x| x["children"].as_array().is_some_and(|c| c.iter().any(|k| k.as_u64() == Some(i as u64))));
    let mut p = Vec3::ZERO;
    let mut at = Some(of(name));
    while let Some(i) = at {
        let (q, t) = (&nodes[i]["rotation"], &nodes[i]["translation"]);
        let m = marmor_core::instancing::quat_to_mat3([num(q, 0, 0.0), num(q, 1, 0.0), num(q, 2, 0.0), num(q, 3, 1.0)]);
        p = p.mul_mat3(&m) + Vec3::new(num(t, 0, 0.0), num(t, 1, 0.0), num(t, 2, 0.0));
        at = up(i);
    }
    let parent = up(of(name)).map_or(String::new(), |i| nodes[i]["name"].as_str().unwrap_or("").to_string());
    (parent, Vec3::new(p.x, -p.z, p.y))
}

#[test]
fn sockets_hang_on_their_part_or_bone_and_move_with_it() {
    let (s, text) = run(&format!(
        "{DOOR}{LIMB}socket(\"grip\", at=(-0.4, -0.18, 0), facing=\"right\", part=\"door\")\nsocket(\"tip\", at=(0.1, 0, 1), bone=\"up\")\nsocket(\"base\", at=(0, 0, -1.1))\n\
         animate(\"go\", \"door\", [(0, 0), (1, -90)])\nanimate(\"go\", \"up\", turn=[(0, (0,0,0)), (1, (0,90,0))])"
    ));
    assert!(text.contains("socket 'grip': on 'door'") && text.contains("bone 'up' of") && text.contains("on the model as a whole"), "{text}");
    let g = Gltf::of(&s);
    for (n, parent, p) in [("grip", "door", Vec3::new(-0.4, -0.18, 0.0)), ("tip", "up", Vec3::new(0.1, 0.0, 1.0)), ("base", "", Vec3::new(0.0, 0.0, -1.1))] {
        let (q, at) = node(&g, n);
        assert!(q == parent && near(at, p, 1e-6), "{n}: {q} {at:?}");
    }
    let nodes = g.json["nodes"].as_array().expect("nodes");
    let grip = nodes.iter().find(|n| n["name"] == "grip").expect("grip");
    assert!(grip.get("mesh").is_none() && grip["extras"]["marmor_socket"] == true && grip["rotation"].is_array());
    // The bones above `up` still hold their children.
    assert_eq!(node(&g, "up").0, "low");
    // In a pose they are where the part is: the door turns about (0.45, -0.13), the limb about its middle.
    let p = s.posed(s.clip("go").expect("a clip"), 1.0);
    let at = |n: &str| p.socket(n).expect("a socket").at();
    assert!(near(at("grip"), Vec3::new(0.4, 0.72, 0.0), 1e-9) && near(at("tip"), Vec3::new(1.0, 0.0, -0.1), 1e-9) && near(at("base"), Vec3::new(0.0, 0.0, -1.1), 1e-12), "{:?} {:?}", at("grip"), at("tip"));
    assert!(near(p.socket("grip").expect("grip").front(), -Vec3::Y, 1e-9));
    let usd = s.usd_files("textures").expect("a layer").layer;
    assert!(usd.contains("def Xform \"grip\"") && usd.contains("def Xform \"tip\"") && usd.contains("userProperties:marmor_socket"));
    // One part alone keeps its own.
    let one = Gltf::read(&s.export_mesh_bytes(s.get_part("cap").expect("cap"), "glb").expect("a .glb"));
    assert_eq!(node(&one, "tip").0, "up");
    assert!(!one.json.to_string().contains("grip"));
}

#[test]
fn attach_puts_a_part_on_a_socket() {
    let (mut s, _) = run(&format!("{DOOR}socket(\"hook\", at=(-0.4, -0.155, 0.3), facing=\"right\", part=\"door\")\nknob = box(0.02, 0.1, 0.04, at=(0, -0.05, 0.02)) | attach(\"hook\")\nloose = box(0.02, 0.1, 0.04, at=(0, -0.05, 0.02)) | attach(\"hook\", hang=false)"));
    // It was made in front of the origin; now it reaches to the right of the socket.
    let bb = s.get_part("knob").expect("knob").aabb();
    assert!(near(bb.min, Vec3::new(-0.4, -0.165, 0.3), 1e-9) && near(bb.max, Vec3::new(-0.3, -0.145, 0.34), 1e-9), "{bb:?}");
    assert_eq!(s.part_rig("knob").and_then(|r| r.parent.as_deref()), Some("door"));
    assert!(s.part_rig("loose").is_none());
    assert_eq!(node(&Gltf::of(&s), "knob").0, "door");
    eval(&mut s, "del(\"hook\")");
    assert!(s.sockets.is_empty());
    eval(&mut s, "undo()");
    assert_eq!(s.sockets.len(), 1);
}

#[test]
fn sockets_survive_game_ready() {
    let script = |engine: &str| {
        run(&format!(
            "{DOOR}socket(\"sign\", at=(0, -0.1, 1), part=\"frame\")\nsocket(\"grip\", at=(-0.4, -0.18, 0), part=\"door\")\n\
             game_ready(target_tris=300, texture_size=64, lods=[1.0, 0.4], name=\"gate\"{engine})"
        ))
        .0
    };
    let g = Gltf::of(&script(""));
    assert_eq!((node(&g, "sign").0.as_str(), node(&g, "grip").0.as_str()), ("gate", "door"));
    let g = Gltf::of(&script(", engine=\"unreal\""));
    assert_eq!((node(&g, "SOCKET_sign").0.as_str(), node(&g, "SOCKET_grip").0.as_str()), ("gate_LOD0", "door"));
    let (s, _) = run(&format!("{LIMB}socket(\"tip\", at=(0.1, 0, 1), bone=\"up\", part=\"limb\")\ngame_ready(target_tris=300, texture_size=64, lods=[1.0, 0.4], name=\"unit\")"));
    let (parent, at) = node(&Gltf::of(&s), "tip");
    assert!(parent == "up" && near(at, Vec3::new(0.1, 0.0, 1.0), 1e-6), "{parent} {at:?}");
    let usd = s.usd_files("textures").expect("a layer").layer;
    assert!(usd.contains("def Xform \"tip\""));
}

#[test]
fn a_wrong_socket_says_what_to_do() {
    for (line, says) in [
        ("socket(\"a\", part=\"door\")", "say where 'a' is"),
        ("socket(\"a\", at=(0,0,0), part=\"dor\")", "write the socket after its part"),
        ("socket(\"a\", bone=\"arm\")", "armature(bones"),
        ("socket(\"door\", at=(0,0,0))", "there is a part 'door'"),
        ("socket(\"a\", at=(0,0,0), facing=\"ahead\")", "not a direction"),
        ("socket(\"a\", at=(0,0,0), facing=\"up\", rot=(0,0,1))", "use one of them"),
        ("x = box(1) | attach(\"a\")", "the scene has none yet"),
    ] {
        let e = fails(&format!("{DOOR}{line}"));
        assert!(e.contains(says), "{line}: {e}");
    }
    let (mut s, text) = run(&format!("{DOOR}socket(\"far\", at=(40, 0, 0), part=\"door\")"));
    assert!(text.contains("check at="), "{text}");
    assert!(eval(&mut s, "del(\"door\")").contains("socket 'far' sits on part 'door'"));
    // A script from before may use the names for itself.
    let (_, text) = run("def socket(d) = cyl(d, 1)\ndef attach(p) = p | move(0, 0, 1)\na = socket(0.2) | attach()");
    assert!(text.contains("takes the place of the built-in"), "{text}");
}

#[test]
fn the_rig_is_drawn_over_a_picture() {
    let (s, _) = run(&format!("{DOOR}{LIMB}socket(\"grip\", at=(-0.4, -0.18, 0), part=\"door\")\nanimate(\"go\", \"door\", [(0, 0), (1, -90)])"));
    let pic = |v: &str| s.render_preview_scene_view_bytes(256, v).map_err(|e| e.to_string());
    let rgba = |v: &str| marmor_core::image::decode_image(&pic(v).expect("a picture")).expect("a picture").rgba;
    let has = |px: &[u8], c: [i32; 3]| px.chunks_exact(4).filter(|p| (0..3).all(|k| (p[k] as i32 - c[k]).abs() < 24)).count();
    let (plain, rig) = (rgba("front"), rgba("front+rig"));
    for c in [[32, 104, 236], [232, 112, 16], [204, 24, 142]] {
        assert!(has(&plain, c) == 0 && has(&rig, c) > 20, "{c:?}: {} {}", has(&plain, c), has(&rig, c));
    }
    assert!(rgba("front+rig@go:1") != rgba("front+rig@go:0") && rgba("top+wire+sockets") != rgba("top+wire"));
    assert!(pic("iso+rig+photo").expect_err("a photo").contains("quick preview"));
    // One part shows its own.
    let one = |v: &str| marmor_core::image::decode_image(&s.render_preview_view_bytes(Some("limb"), 256, v).expect("a picture")).expect("a picture").rgba;
    assert!(has(&one("front+rig"), [32, 104, 236]) > 20 && has(&one("front+rig"), [204, 24, 142]) == 0);
}

/// Two parts with shape keys: `open` is on both, `wide` on one, half of it by a vertex group.
const FACE: &str = "head = sphere(1, segs=24) | smooth() | shape_key(\"open\", offset=\"(0, 0, -0.4*max(0, -z))\") | vgroup(\"half\", expr=\"0.5\") | shape_key(\"wide\", offset=\"(0.4*x, 0, 0)\", vgroup=\"half\")\n\
    brow = box(1, 0.2, 0.2, at=(0, -1, 0.5)) | shape_key(\"open\", offset=\"(0, 0, 0.3)\")\n\
    animate(\"talk\", \"open\", shape=[(0, 0), (0.2, 1), (0.6, 0)], ease=\"linear\")\n\
    animate(\"talk\", \"wide\", shape=[(0, 0), (0.3, 1)], ease=\"step\", part=\"head\")\n";

/// The channel that moves the shape keys of a node: its times and the values, a row per time.
fn weights(g: &Gltf, node: &str) -> Vec<(f64, Vec<f64>)> {
    let i = g.json["nodes"].as_array().expect("nodes").iter().position(|n| n["name"] == node).unwrap_or_else(|| panic!("no node {node}"));
    let a = &g.json["animations"][0];
    let c = a["channels"].as_array().expect("channels").iter().find(|c| c["target"]["node"] == i && c["target"]["path"] == "weights").unwrap_or_else(|| panic!("nothing moves the keys of {node}"));
    let s = &a["samplers"][c["sampler"].as_u64().expect("an index") as usize];
    let times = g.floats(&s["input"]);
    let values: Vec<f64> = g.floats(&s["output"]).concat();
    let wide = values.len() / times.len();
    assert_eq!(wide * times.len(), values.len());
    times.iter().map(|t| t[0]).zip(values.chunks(wide).map(<[f64]>::to_vec)).collect()
}

#[test]
fn a_clip_moves_shape_keys() {
    let (s, text) = run(FACE);
    assert!(text.contains("open 0..1 of its shape, wide 0..1 of its shape"), "{text}");
    let g = Gltf::of(&s);
    let head = weights(&g, "head");
    // Straight between the keys; the jump of `wide` takes half a millisecond.
    let at = |t: f64| &head.iter().find(|x| (x.0 - t).abs() < 1e-6).unwrap_or_else(|| panic!("no value at {t}: {head:?}")).1;
    assert_eq!((at(0.0).as_slice(), at(0.2)[0]), ([0.0, 0.0].as_slice(), 1.0));
    assert!((at(0.3)[0] - 0.75).abs() < 1e-6 && at(0.3)[1] == 1.0 && at(0.2995)[1] == 0.0, "{head:?}");
    assert_eq!(weights(&g, "brow").iter().map(|x| x.1.clone()).collect::<Vec<_>>(), [[0.0], [1.0], [0.0]]);
    // The file holds the whole effect of a key: `wide` counts by half, and turns the normals.
    let mesh = g.json["meshes"].as_array().expect("meshes").iter().find(|m| m["name"] == "head").expect("head");
    let p = &mesh["primitives"][0];
    let (rest, by, turn) = (g.floats(&p["attributes"]["POSITION"]), g.floats(&p["targets"][1]["POSITION"]), g.floats(&p["targets"][1]["NORMAL"]));
    assert!(rest.iter().zip(&by).all(|(p, d)| (d[0] - 0.2 * p[0]).abs() < 1e-6 && d[1] == 0.0 && d[2] == 0.0));
    assert!(turn.iter().any(|n| n[0].abs() > 0.05));
    // A pose has the same shape.
    let posed = s.posed(s.clip("talk").expect("a clip"), 0.4);
    let (h, b) = (posed.get_part("head").expect("head").aabb(), posed.get_part("brow").expect("brow").aabb());
    assert!((h.min.z + 1.2).abs() < 1e-6 && (h.max.x - 1.2).abs() < 1e-6 && (b.max.z - 0.75).abs() < 1e-6, "{h:?} {b:?}");
}

#[test]
fn shape_keys_survive_game_ready() {
    let (s, text) = run(&format!("{FACE}game_ready(target_tris=600, texture_size=128, name=\"bust\")"));
    assert!(text.contains("2 shape key(s) on all levels"), "{text}");
    let g = Gltf::of(&s);
    for level in ["bust_LOD0", "bust_LOD1", "bust_LOD2"] {
        // The keys of one name are one now; `wide` was asked for on the head only, which is in here.
        let w = weights(&g, level);
        assert!(w.iter().any(|x| x.1 == [1.0, 0.0]) && w.iter().any(|x| x.1[1] == 1.0), "{level}: {w:?}");
        let posed = s.posed(s.clip("talk").expect("a clip"), 0.2);
        let bb = posed.get_part(level).expect(level).aabb();
        assert!((bb.min.z + 1.4).abs() < 0.03, "{level}: {bb:?}");
    }
    let (many, _) = run(&format!("{FACE}game_ready(target_tris=600, texture_size=128, name=\"bust\", keep_source=true)"));
    let g = Gltf::of(&many);
    assert_eq!((weights(&g, "head").len(), weights(&g, "bust_LOD0").len()), (weights(&Gltf::of(&run(FACE).0), "head").len(), weights(&g, "bust_LOD2").len()));
}

#[test]
fn touching_lips_keep_their_own_shapes() {
    // Two blocks that touch: the upper one goes up, the lower one down. Their simplified copies
    // must not read the neighbour's movement at the common plane.
    let (s, _) = run("lips = box(2, 1, 1, at=(0, 0, 0.5)) | bevel(vertical, 0.2, 4) | shape_key(\"open\", offset=\"(0, 0, 1)\")\n\
        low = box(2, 1, 1, at=(0, 0, -0.5)) | bevel(vertical, 0.2, 4) | shape_key(\"open\", offset=\"(0, 0, -1)\")\n\
        animate(\"say\", \"open\", shape=[(0, 0), (1, 1)])\ngame_ready(target_tris=200, texture_size=64, lods=[1.0], name=\"mouth\")");
    let m = s.posed(s.clip("say").expect("a clip"), 1.0);
    let m = m.get_part("mouth_LOD0").expect("the asset");
    assert!(m.verts.iter().all(|v| v.z.abs() > 0.999), "{:?}", m.verts.iter().map(|v| v.z).collect::<Vec<_>>());
}

#[test]
fn a_wrong_shape_track_says_what_to_do() {
    let key = "b = box(1,1,1) | shape_key(\"up\", offset=\"(0,0,1)\")\n";
    for (line, says) in [
        ("animate(\"a\", \"upp\", shape=[(0, 0), (1, 1)])", "shape keys: up"),
        ("animate(\"a\", \"up\", shape=[(0, 0), (1, 1.5)])", "goes from 0 to 1"),
        ("animate(\"a\", \"up\", shape=[(0, (0, 0, 0))])", "shape=[(0, 0), (0.1, 1), (0.3, 0)]"),
        ("animate(\"a\", \"up\", [(0, 0), (1, 1)], shape=[(0, 0)])", "two animate() lines"),
        ("animate(\"a\", \"up\", shape=[(0, 0), (1, 1)], loop=true)", "end on the start value"),
        ("animate(\"a\", \"up\", shape=[(0, 0), (1, 1)], part=\"c\")", "c"),
    ] {
        let e = fails(&format!("{key}{line}"));
        assert!(e.contains(says), "{line}: {e}");
    }
    let (_, text) = run(&format!("{key}animate(\"a\", \"up\", shape=[(0, 0), (1, 1)])\nb = box(1, 1, 1)"));
    assert!(text.contains("clip 'a' moves up, which the scene no longer has"), "{text}");
}

/// Width and height of a PNG or a GIF.
fn picture_size(b: &[u8]) -> (u32, u32) {
    if b.starts_with(b"GIF89a") {
        return (u32::from(b[6]) | u32::from(b[7]) << 8, u32::from(b[8]) | u32::from(b[9]) << 8);
    }
    let n = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    (n(16), n(20))
}

#[test]
fn a_camera_sees_the_clip() {
    use marmor_core::render::MeasuredSpec;
    let (s, _) = run(&format!("{DOOR}animate(\"open\", \"door\", [(0, 0), (1, -90)])"));
    let shot = |more: serde_json::Value| {
        let mut cam = serde_json::json!({"eye": [1.5, -3, 1], "look": [0, 0, 0], "size": [96, 64]});
        cam.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        MeasuredSpec::from_json(&cam).and_then(|c| s.render_measured_bytes(None, true, &c).map_err(|e| e.to_string()))
    };
    let clip = s.clips[0].name.clone();
    let (rest, start, later) = (shot(serde_json::json!({})).unwrap(), shot(serde_json::json!({"pose": format!("{clip}:0")})).unwrap(), shot(serde_json::json!({"pose": format!("{clip}:1")})).unwrap());
    assert_eq!((picture_size(&rest), picture_size(&later)), ((96, 64), (96, 64)));
    assert!(rest == start && start != later, "the pose shows");
    let film = shot(serde_json::json!({"pose": clip, "film": true})).unwrap();
    assert!(film.starts_with(b"GIF89a") && picture_size(&film) == (96, 64));
    assert_eq!(picture_size(&shot(serde_json::json!({"film": true, "size": [32, 24]})).unwrap()), (32, 24), "a turn of the model");
    for (more, says) in [
        (serde_json::json!({"pose": clip}), "one moment"),
        (serde_json::json!({"pose": "nothing:0.5"}), "nothing"),
        (serde_json::json!({"pose": format!("{clip}:soon")}), "in seconds"),
        (serde_json::json!({"pose": format!("{clip}:0.5"), "film": true}), "whole clip"),
        (serde_json::json!({"pose": clip, "film": true, "background": "transparent"}), "transparent"),
    ] {
        let e = shot(more).unwrap_err();
        assert!(e.contains(says), "{e}");
    }
    // What the view says and the camera does not goes to the camera.
    let mut cam = serde_json::json!({"mode": "clay"}).as_object().unwrap().clone();
    MeasuredSpec::take_view(&mut cam, "iso+gif+wire@open:0.4");
    assert_eq!(serde_json::Value::Object(cam), serde_json::json!({"mode": "clay", "pose": "open:0.4"}));
    let mut cam = serde_json::Map::new();
    MeasuredSpec::take_view(&mut cam, "front+gif+photo=8+light=sun");
    assert_eq!(serde_json::Value::Object(cam), serde_json::json!({"mode": "photo=8+light=sun"}));
}

#[test]
fn hard_edges_stay_hard_in_a_clip() {
    // The first part is smooth all over; the edges of the box beside it must stay hard.
    let (s, _) = run("ball = sphere(1) | smooth()\nbox1 = box(1, 1, 1, at=(3, 0, 0)) | smooth(30) | joint(\"ball\", \"revolute\", axis=\"z\", pivot=\"center\")\nanimate(\"spin\", \"box1\", [(0, 0), (1, 360)], loop=true)");
    let at = |view: &str| s.render_preview_scene_view_bytes(256, view).unwrap();
    let whole_turn = at("front+clay@spin:1");
    assert_eq!(at("front+clay@spin:0"), whole_turn);
    // The box fills its sides evenly: a blurred edge would shade them from side to side.
    let img = marmor_core::image::decode_image(&whole_turn).unwrap();
    let px = |x: usize, y: usize| i32::from(img.rgba[(y * img.width as usize + x) * 4]);
    let row: Vec<i32> = (0..img.width as usize).map(|x| px(x, img.height as usize / 2)).collect();
    let (from, to) = (row.len() * 4 / 5, row.len() * 17 / 20);
    assert!(row[from..to].windows(2).all(|w| (w[0] - w[1]).abs() <= 2), "{:?}", &row[from..to]);
}

#[test]
fn notes_are_told_once() {
    let (_, text) = run("a = box(1,1,1) | smooth()\nb = box(1,1,1,at=(3,0,0)) | smooth()\n[socket(n, at=(0,0,0), part=\"a\") for n in [\"one\", \"two\", \"three\"]]");
    assert_eq!((text.matches("Shade Smooth").count(), text.matches("(2 times)").count(), text.matches("iso+rig").count()), (1, 1, 1), "{text}");
}
