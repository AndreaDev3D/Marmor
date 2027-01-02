//! `load()` of a `.glb` keeps its bones, their weights and, when asked, its clips.

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};
use serde_json::{json, Value};

const LIMB: &str = "limb = cyl(0.3, 2, 16) | subdivide(3) | vgroup(\"low\", expr=\"clamp(0.5 - z, 0, 1)\") | vgroup(\"up\", expr=\"clamp(0.5 + z, 0, 1)\")\
    | armature(bones=[(\"low\", (0,0,-1), (0,0,0)), (\"up\", (0,0,0), (0,0.2,0.8), \"low\")], weights=\"none\")\n\
    animate(\"nod\", \"up\", turn=[(0, (0,0,0)), (0.5, (20,30,10)), (1, (0,-50,0))], move=[(0, (0,0,0)), (1, (0,0.1,0))])\n\
    animate(\"nod\", \"low\", turn=[(0, (0,0,0)), (1, (0,0,70))], scale=[(0, 1), (1, (1,1,1.5))])\n";

fn run(files: &[(&str, Vec<u8>)], code: &str) -> Result<(Scene, String), String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    for (name, bytes) in files {
        s.insert_asset(*name, bytes.clone());
    }
    match eval_script(&mut s, Dialect::Pipe, code) {
        Ok(o) if o.ok => Ok((s, o.text)),
        Ok(o) => Err(o.text),
        Err(e) => Err(e),
    }
}

fn limb() -> (Scene, Vec<u8>) {
    let (s, _) = run(&[], LIMB).expect("a limb");
    let glb = s.export_scene_glb_bytes(true).expect("a .glb");
    (s, glb)
}

/// The points of a part `t` seconds into the clip.
fn at(s: &Scene, part: &str, t: f64) -> Vec<Vec3> {
    s.posed(s.clip("nod").expect("the clip"), t).get_part(part).expect("the part").verts.clone()
}

/// The largest distance from a point of `a` to the nearest of `b`.
fn apart(a: &[Vec3], b: &[Vec3]) -> f64 {
    a.iter().map(|p| b.iter().map(|q| (*p - *q).len()).fold(f64::MAX, |a, b| a.fmin(b))).fold(0.0f64, |a, b| a.fmax(b))
}

type Quat = [f64; 4];

fn mul(a: Quat, b: Quat) -> Quat {
    let v = |q: Quat| Vec3::new(q[0], q[1], q[2]);
    let u = v(b) * a[3] + v(a) * b[3] + v(a).cross(v(b));
    [u.x, u.y, u.z, a[3] * b[3] - v(a).dot(v(b))]
}

fn back(q: Quat) -> Quat {
    [-q[0], -q[1], -q[2], q[3]]
}

fn turned(q: Quat, p: [f64; 3]) -> [f64; 3] {
    let r = mul(mul(q, [p[0], p[1], p[2], 0.0]), back(q));
    [r[0], r[1], r[2]]
}

/// The same file as another program writes it: the axes of every joint are turned by `by`, and no
/// joint says where it ends.
fn foreign(glb: &[u8], by: Quat) -> Vec<u8> {
    let n = u32::from_le_bytes(glb[12..16].try_into().expect("four bytes")) as usize;
    let mut j: Value = serde_json::from_slice(&glb[20..20 + n]).expect("JSON");
    let mut bin = glb[28 + n..].to_vec();
    let joints: Vec<usize> = j["skins"][0]["joints"].as_array().expect("joints").iter().map(|x| x.as_u64().expect("a node") as usize).collect();
    let nodes = j["nodes"].as_array().expect("nodes").clone();
    let above = |n: usize| -> Quat {
        let hangs = joints.iter().any(|p| nodes[*p]["children"].as_array().is_some_and(|c| c.iter().any(|c| c.as_u64() == Some(n as u64))));
        if hangs { by } else { [0.0, 0.0, 0.0, 1.0] }
    };
    let numbers = |v: &Value| -> Vec<f64> { v.as_array().expect("numbers").iter().map(|x| x.as_f64().expect("a number")).collect() };
    for &k in &joints {
        let t = numbers(&nodes[k]["translation"]);
        j["nodes"][k]["translation"] = json!(turned(back(above(k)), [t[0], t[1], t[2]]));
        j["nodes"][k]["rotation"] = json!(mul(back(above(k)), by));
        j["nodes"][k].as_object_mut().expect("a node").remove("extras");
    }
    let mut edit = |accessor: &Value, wide: usize, change: &dyn Fn(&mut [f64])| {
        let a = &j["accessors"][accessor.as_u64().expect("an index") as usize];
        let v = &j["bufferViews"][a["bufferView"].as_u64().expect("a view") as usize];
        let start = (v["byteOffset"].as_u64().unwrap_or(0) + a["byteOffset"].as_u64().unwrap_or(0)) as usize;
        for e in 0..a["count"].as_u64().expect("a count") as usize {
            let place = |c: usize| start + (e * wide + c) * 4;
            let mut x: Vec<f64> = (0..wide).map(|c| f64::from(f32::from_le_bytes(bin[place(c)..place(c) + 4].try_into().expect("four bytes")))).collect();
            change(&mut x);
            for (c, x) in x.iter().enumerate() {
                bin[place(c)..place(c) + 4].copy_from_slice(&(*x as f32).to_le_bytes());
            }
        }
    };
    // Each column of the inverse bind matrix turns back.
    edit(&j["skins"][0]["inverseBindMatrices"], 16, &|m| {
        for c in m.chunks_mut(4) {
            let t = turned(back(by), [c[0], c[1], c[2]]);
            c[..3].copy_from_slice(&t);
        }
    });
    for a in j["animations"].as_array().expect("clips") {
        for c in a["channels"].as_array().expect("channels") {
            let (path, node) = (c["target"]["path"].as_str().expect("a path"), c["target"]["node"].as_u64().expect("a node") as usize);
            let output = &a["samplers"][c["sampler"].as_u64().expect("a sampler") as usize]["output"];
            match path {
                "rotation" => edit(output, 4, &|q| {
                    let r = mul(mul(back(above(node)), [q[0], q[1], q[2], q[3]]), by);
                    q.copy_from_slice(&r);
                }),
                "translation" => edit(output, 3, &|p| {
                    let r = turned(back(above(node)), [p[0], p[1], p[2]]);
                    p.copy_from_slice(&r);
                }),
                // `by` only swaps the axes, so the sizes swap with them.
                _ => edit(output, 3, &|p| {
                    let r = turned(back(by), [p[0], p[1], p[2]]).map(f64::abs);
                    p.copy_from_slice(&r);
                }),
            }
        }
    }
    let mut json = serde_json::to_vec(&j).expect("JSON");
    json.resize(json.len().next_multiple_of(4), b' ');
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

#[test]
fn bones_weights_and_clips_come_back() {
    let (s, glb) = limb();
    let (l, text) = run(&[("x.glb", glb)], "p = load(\"x.glb\", clips=true)").expect("the limb");
    assert!(text.contains("clips nod"), "{text}");
    let (a, b) = (s.get_part("limb").expect("limb"), l.get_part("p").expect("p"));
    assert_eq!(a.attrs.bones.len(), b.attrs.bones.len());
    for (a, b) in a.attrs.bones.iter().zip(&b.attrs.bones) {
        assert!(a.name == b.name && a.parent == b.parent && (a.head - b.head).len() < 1e-5 && (a.tail - b.tail).len() < 1e-5, "{a:?} {b:?}");
    }
    for t in [0.0, 0.25, 0.5, 0.8, 1.0] {
        let d = apart(&at(&s, "limb", t), &at(&l, "p", t));
        assert!(d < 2e-3, "{t} s: {d}");
    }
    // What came in goes out again.
    let again = l.export_scene_glb_bytes(true).expect("a .glb");
    let (m, _) = run(&[("y.glb", again)], "p = load(\"y.glb\", clips=true)").expect("the limb again");
    assert!(apart(&at(&s, "limb", 0.7), &at(&m, "p", 0.7)) < 4e-3);
}

#[test]
fn bones_of_another_program_have_axes_of_their_own() {
    let (s, glb) = limb();
    let (l, _) = run(&[("x.glb", foreign(&glb, [0.5, 0.5, 0.5, 0.5]))], "p = load(\"x.glb\", clips=true)").expect("the limb");
    for t in [0.0, 0.25, 0.5, 0.8, 1.0] {
        let d = apart(&at(&s, "limb", t), &at(&l, "p", t));
        assert!(d < 2e-3, "{t} s: {d}");
    }
    // Without a word about its end, a bone reaches to the next one.
    let low = &l.get_part("p").expect("p").attrs.bones[0];
    assert!((low.tail - Vec3::ZERO).len() < 1e-5, "{low:?}");
}

#[test]
fn clips_come_in_only_when_asked_for() {
    let (_, glb) = limb();
    let files = [("x.glb", glb)];
    let (l, text) = run(&files, "p = load(\"x.glb\")").expect("the limb");
    assert!(l.clip("nod").is_err() && text.contains("clips=true"), "{text}");
    // The bones can be posed, and follow where the part is put.
    let (l, _) = run(&files, "p = load(\"x.glb\", rot=(90, 0, 0), at=(3, 0, 0))\nq = p | pose(\"up\", (0, 40, 0))").expect("a pose");
    let up = &l.get_part("p").expect("p").attrs.bones[1];
    assert!((up.head - Vec3::new(3.0, 0.0, 0.0)).len() < 1e-5 && (up.tail - Vec3::new(3.0, -0.8, 0.2)).len() < 1e-5, "{up:?}");
    let e = run(&files, "p = load(\"x.glb\", clips=true, at=(3, 0, 0))").map(|r| r.1).expect_err("a movement in another place");
    assert!(e.contains("as they stand in the file"), "{e}");
    // The unit of the script: bones and movements in centimetres.
    let (l, _) = run(&files, "units(\"cm\")\np = load(\"x.glb\", clips=true)").expect("the limb in cm");
    let (s, _) = limb();
    let want: Vec<Vec3> = at(&s, "limb", 1.0).iter().map(|p| *p * 100.0).collect();
    assert!(apart(&want, &at(&l, "p", 1.0)) < 0.2);
}
