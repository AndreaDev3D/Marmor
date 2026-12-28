//! `ao_alone=`: parts that move against the rest leave no shade on it.

use marmor_core::math::Vec3;
use marmor_core::scene::Scene;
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

/// The occlusion image at the point `(x, y)` of the face that looks up at height `z`: 1 is open sky.
fn light(m: &PolyMesh, x: f64, y: f64, z: f64) -> f32 {
    let p = Vec3::new(x, y, z);
    for (fi, f) in m.faces.iter().enumerate().filter(|(fi, _)| m.face_normal(*fi).normalized().z > 0.9) {
        for t in m.triangulate_face_corners(fi) {
            let q = t.map(|c| m.verts[f.verts[c]]);
            let g = (q[1] - q[0]).cross(q[2] - q[0]);
            let v = (p - q[0]).cross(q[2] - q[0]).dot(g) / g.len_sq();
            let w = (q[1] - q[0]).cross(p - q[0]).dot(g) / g.len_sq();
            if (q[0].z - z).abs() > 0.02 || v < -1e-9 || w < -1e-9 || v + w > 1.0 + 1e-9 {
                continue;
            }
            let uv = std::array::from_fn(|k| f.uvs[t[0]][k] * (1.0 - v - w) as f32 + f.uvs[t[1]][k] * v as f32 + f.uvs[t[2]][k] * w as f32);
            return m.materials[f.mat_id as usize].maps.as_ref().expect("maps").occlusion.as_ref().expect("occlusion").sample(uv, 0)[0];
        }
    }
    panic!("no face at {p:?}")
}

const SLAB: &str = "slab = box(4, 4, 0.2) | mat(\"cloth\", color=\"#888888\")\n";
const PAD: &str = "pad_l = box(1.2, 1.2, 0.1) | move(0, 0, 0.3) | mat(\"armour\", color=\"#444444\")\npad_rivet = cyl(0.1, 0.1) | move(0.3, 0, 0.42) | mat(\"steel\", color=\"#cccccc\")\n";

#[test]
fn a_loose_plate_leaves_no_shade_on_what_lies_under_it() {
    let bake = "bake(256, ao_distance=1)";
    let s = run(&format!("{SLAB}{PAD}{bake}")).expect("a bake");
    let slab = |s: &Scene, x: f64| light(s.get_part("slab").expect("slab"), x, 0.0, 0.1);
    assert!(slab(&s, 0.0) < 0.35 && slab(&s, 1.7) > 0.9, "{} {}", slab(&s, 0.0), slab(&s, 1.7));
    let s = run(&format!("{SLAB}{PAD}{}", bake.replace(")", ", ao_alone=[\"pad_*\"])"))).expect("a bake");
    assert!(slab(&s, 0.0) > 0.97, "{}", slab(&s, 0.0));
    // The parts of one entry still shade each other: the plate beside its rivet is not in open sky.
    let pad = |s: &Scene, x: f64| light(s.get_part("pad_l").expect("pad_l"), x, 0.0, 0.35);
    assert!(pad(&s, 0.18) < 0.93 && pad(&s, -0.4) > 0.95, "{} {}", pad(&s, 0.18), pad(&s, -0.4));
    // The same with the part left out of the bake, and in a pose.
    let s = run(&format!("{SLAB}{PAD}{}", bake.replace(")", ", parts=[\"slab\"], ao_alone=[\"pad_*\"])"))).expect("a bake");
    assert!(slab(&s, 0.0) > 0.97, "{}", slab(&s, 0.0));
    let key = "slab = slab | shape_key(\"up\", offset=\"(0, 0, 0.05)\")\n";
    let s = run(&format!("{SLAB}{PAD}{key}{}", bake.replace(")", ", ao_pose=\"up\", ao_alone=[\"pad_*\"])"))).expect("a bake");
    assert!(slab(&s, 0.0) > 0.97, "{}", slab(&s, 0.0));
}

#[test]
fn game_ready_takes_loose_parts_too_also_across_groups() {
    let asset = |more: &str| run(&format!("{SLAB}{PAD}game_ready(target_tris=400, texture_size=256, lods=[1.0], ao_distance=1, name=\"a\"{more})")).expect("an asset");
    let slab = |s: &Scene, part: &str| light(s.get_part(part).expect(part), 0.0, 0.0, 0.1);
    let dark = slab(&asset(""), "a_LOD0");
    assert!(dark < 0.35, "{dark}");
    let open = slab(&asset(", ao_alone=[\"pad_*\"]"), "a_LOD0");
    assert!(open > 0.97, "{open}");
    // The main mesh shades the groups, but not with its loose parts.
    let groups = ", groups=[(\"cloth\", [\"slab\"], 256)]";
    let dark = slab(&asset(groups), "a_cloth_LOD0");
    assert!(dark < 0.35, "{dark}");
    let open = slab(&asset(&format!("{groups}, ao_alone=[\"pad_*\"]")), "a_cloth_LOD0");
    assert!(open > 0.97, "{open}");
}

#[test]
fn a_name_that_fits_nothing_is_refused() {
    for call in ["bake(64, ao_alone=[\"pat_*\"])", "game_ready(ao_alone=[\"pat_*\"])"] {
        let e = run(&format!("{SLAB}{PAD}{call}")).map(|_| ()).expect_err(call);
        assert!(e.contains("ao_alone: no part fits 'pat_*'") && e.contains("pad_l, pad_rivet, slab") || e.contains("slab, pad_l"), "{e}");
    }
    let e = run(&format!("{}| bake(64, ao_alone=[\"slab\"])", SLAB.trim_end())).map(|_| ()).expect_err("a part");
    assert!(e.contains("as a statement on the whole scene"), "{e}");
}
