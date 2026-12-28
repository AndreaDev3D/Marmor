//! `ao_pose=[...]`: shade stays only where it is dark in every pose.

use marmor_core::math::Vec3;
use marmor_core::scene::Scene;
use marmor_core::texture::Texture;
use marmor_core::PolyMesh;
use marmor_lang::{eval_script, Dialect};

fn run(code: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    match eval_script(&mut s, Dialect::Pipe, code) {
        Ok(o) if o.ok => Ok(s),
        Ok(o) => Err(o.text),
        Err(e) => Err(e),
    }
}

fn shade(m: &PolyMesh) -> &Texture {
    m.materials.iter().find_map(|m| m.maps.as_ref()?.occlusion.as_deref()).expect("an occlusion image")
}

/// The occlusion image where the upper side of the floor is at `(x, 0)`: 1 is open sky.
fn light(m: &PolyMesh, x: f64) -> f32 {
    let p = Vec3::new(x, 0.0, 0.1);
    for (fi, f) in m.faces.iter().enumerate().filter(|(fi, _)| m.face_normal(*fi).normalized().z > 0.9) {
        for t in m.triangulate_face_corners(fi) {
            let q = t.map(|c| m.verts[f.verts[c]]);
            let g = (q[1] - q[0]).cross(q[2] - q[0]);
            let v = (p - q[0]).cross(q[2] - q[0]).dot(g) / g.len_sq();
            let w = (q[1] - q[0]).cross(p - q[0]).dot(g) / g.len_sq();
            if (q[0].z - p.z).abs() > 0.02 || v < -1e-9 || w < -1e-9 || v + w > 1.0 + 1e-9 {
                continue;
            }
            let uv = std::array::from_fn(|k| f.uvs[t[0]][k] * (1.0 - v - w) as f32 + f.uvs[t[1]][k] * v as f32 + f.uvs[t[2]][k] * w as f32);
            return shade(m).sample(uv, 0)[0];
        }
    }
    panic!("no floor at {x}")
}

/// A flap that lies over the left half of a floor, and over the right half once it is turned.
const FLAP: &str = "floor = box(4, 2, 0.2) | mat(\"cloth\")\n\
    flap = box(1.6, 1.8, 0.1, at=(-1, 0, 0.3)) | mat(\"strap\") | joint(\"floor\", \"revolute\", axis=\"y\", limits=(0, 180), pivot=(0, 0, 0.3))\n\
    animate(\"open\", \"flap\", [(0, 0), (1, 180)])\n";

#[test]
fn shade_stays_only_where_every_pose_is_dark() {
    let floor = |call: &str, part: &str| {
        let s = run(&format!("{FLAP}{call}")).expect(call);
        let m = s.get_part(part).expect(part);
        [light(m, -1.0), light(m, 1.0)]
    };
    let game = |more: &str| format!("game_ready(target_tris=200, texture_size=128, lods=[1.0, 0.5], collision=\"none\", ao_distance=1, name=\"a\"{more}, ");
    for (call, parts) in [
        ("bake(resolution=128, ao_distance=1, ".to_string(), &["floor"][..]),
        (game(""), &["a_LOD0", "a_LOD1"]),
        (game(", groups=[(\"cloth\", [\"floor\"], 128)]"), &["a_cloth_LOD0", "a_cloth_LOD1"]),
    ] {
        for part in parts {
            let at = |poses: &str| floor(&format!("{call}ao_pose={poses})"), part);
            let ([a, b], [c, d]) = (at("\"rest\""), at("\"open:1\""));
            assert!(a < 0.5 && b > 0.9, "{part} at rest: {a} {b}");
            assert!(c > 0.9 && d < 0.5, "{part} turned: {c} {d}");
            let [e, f] = at("[\"rest\", \"open:1\"]");
            assert!(e > 0.9 && f > 0.9, "{part} in both: {e} {f}");
            // What stays dark in both poses stays dark.
            let [g, h] = at("[\"rest\", \"open:0\"]");
            assert!(g < 0.5 && h > 0.9, "{part}, the same pose twice: {g} {h}");
        }
    }
}

#[test]
fn a_list_of_one_is_the_pose_itself_and_the_order_does_not_count() {
    let image = |poses: &str| {
        let s = run(&format!("{FLAP}bake(resolution=128, ao_distance=1{poses})")).expect(poses);
        ["floor", "flap"].map(|n| shade(s.get_part(n).expect(n)).bytes.clone())
    };
    let rest = image("");
    assert!(rest == image(", ao_pose=\"rest\"") && rest == image(", ao_pose=[\"rest\"]"));
    let open = image(", ao_pose=\"open:1\"");
    assert!(open == image(", ao_pose=[\"open:1\"]") && open != rest);
    let both = image(", ao_pose=[\"rest\", \"open:1\"]");
    assert!(both == image(", ao_pose=[\"rest\", \"open:1\"]") && both == image(", ao_pose=[\"open:1\", \"rest\"]"));
    assert!(both != rest && both != open);
}

#[test]
fn loose_parts_stay_loose_in_each_pose() {
    let s = run(&format!("{FLAP}bake(resolution=128, ao_distance=1, ao_pose=[\"rest\", \"rest\"], ao_alone=[\"flap\"])")).expect("a bake");
    assert!(light(s.get_part("floor").expect("floor"), -1.0) > 0.97);
}

#[test]
fn shape_keys_and_mistakes() {
    // One part has no clips, but its own keys: shut the bottom of the cup is dark, open it is not.
    let cup = "floor = box(4, 2, 0.2) | add(box(0.1, 1.8, 0.2, at=(-1.75, 0, 0.18))) | add(box(1.6, 1.8, 0.1, at=(-1, 0, 0.3))) | mat(\"m\") \
        | shape_key(\"lift\", offset=\"(0, 0, 3*clamp((z - 0.2)*100, 0, 1))\")";
    let at = |poses: &str| light(run(&format!("{cup} | bake(128, ao_distance=1, ao_pose={poses})")).expect(poses).get_part("floor").expect("floor"), -0.8);
    let (rest, both) = (at("\"rest\""), at("[\"rest\", \"lift\"]"));
    assert!(rest < 0.5 && both > 0.8, "{rest} {both}");
    // A shape key that is called "rest" is meant before the model at rest.
    let own = cup.replace("\"lift\"", "\"rest\"");
    let s = run(&format!("{own} | bake(128, ao_distance=1, ao_pose=\"rest\")")).expect("a key of that name");
    assert!(light(s.get_part("floor").expect("floor"), -0.8) > 0.8);
    for (poses, says) in [("[\"rest\", \"shut:1\"]", "no clip or shape key is called 'shut'"), ("3", "a pose or a list of them"), ("[\"rest\", 3]", "a pose or a list of them")] {
        let e = run(&format!("{FLAP}bake(64, ao_pose={poses})")).map(|_| ()).expect_err(poses);
        assert!(e.contains(says), "{e}");
    }
    let nine = format!("[{}]", ["\"rest\""; 9].join(", "));
    let e = run(&format!("{FLAP}bake(64, ao_pose={nine})")).map(|_| ()).expect_err("nine");
    assert!(e.contains("at most 8 poses (got 9)"), "{e}");
}
