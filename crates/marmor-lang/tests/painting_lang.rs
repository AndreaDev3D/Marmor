//! Painting, baking and game-ready assets, checked by reading baked texels at points on the model.

use marmor_core::bake::{bake, BakeOptions, MaskCache, UvMode};
use marmor_core::bvh::closest_pt_on_tri;
use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::materials::{self, LIBRARY, OTHER_NAMES};
use marmor_core::scene::Scene;
use marmor_core::texture::{MaterialMaps, Texture};
use marmor_core::Observation;
use marmor_lang::{eval_script, Dialect};
use std::sync::Arc;

fn eval_pipe(s: &mut Scene, code: &str) -> Result<Observation, String> {
    eval_script(s, Dialect::Pipe, code)
}

fn run(code: &str) -> Scene {
    let mut s = Scene::new();
    let o = eval_pipe(&mut s, code).unwrap_or_else(|e| panic!("{e}\n{code}"));
    assert!(o.ok, "{}\n{code}", o.text);
    s
}

fn fails(code: &str) -> String {
    eval_pipe(&mut Scene::new(), code).expect_err(code)
}

fn notes(code: &str) -> String {
    eval_pipe(&mut Scene::new(), code).unwrap_or_else(|e| panic!("{e}\n{code}")).text
}

fn maps(m: &PolyMesh) -> &MaterialMaps {
    m.materials.iter().find_map(|x| x.maps.as_deref()).expect("a baked material")
}

/// The image's colour where the surface is nearest to `p` and faces `n`.
fn at(m: &PolyMesh, t: &Texture, p: [f64; 3], n: [f64; 3]) -> [u8; 4] {
    let (p, n) = (Vec3::new(p[0], p[1], p[2]), Vec3::new(n[0], n[1], n[2]));
    let mut best = (f64::INFINITY, [0.0f64; 2]);
    for (fi, f) in m.faces.iter().enumerate() {
        if m.face_normal(fi).dot(n) < 0.7 {
            continue;
        }
        for t in m.triangulate_face_corners(fi) {
            let [a, b, c] = t.map(|i| m.verts[f.verts[i]]);
            let q = closest_pt_on_tri(p, a, b, c);
            let d = (q - p).len();
            if d >= best.0 {
                continue;
            }
            let area = (b - a).cross(c - a).dot(m.face_normal(fi));
            let w = [(b - q).cross(c - q).dot(m.face_normal(fi)) / area, (c - q).cross(a - q).dot(m.face_normal(fi)) / area];
            let w = [w[0], w[1], 1.0 - w[0] - w[1]];
            let uv = [0, 1].map(|k| (0..3).map(|i| w[i] * f64::from(f.uvs[t[i]][k])).sum::<f64>());
            best = (d, uv);
        }
    }
    let i = t.image().expect("a decoded image");
    let px = |v: f64, n: usize| ((v * n as f64) as usize).min(n - 1);
    i.get(px(best.1[0], i.width), px(1.0 - best.1[1], i.height))
}

fn color(m: &PolyMesh, p: [f64; 3], n: [f64; 3]) -> [u8; 4] {
    at(m, maps(m).base_color.as_deref().expect("a colour image"), p, n)
}

fn extra<'a>(m: &'a PolyMesh, kind: &str) -> &'a Arc<Texture> {
    &maps(m).extra.iter().find(|e| e.0 == kind).unwrap_or_else(|| panic!("no {kind} map")).1
}

fn near(a: [u8; 4], b: [u8; 4], tol: i32) -> bool {
    (0..3).all(|k| (i32::from(a[k]) - i32::from(b[k])).abs() <= tol)
}

const FRONT: [f64; 3] = [0.0, -1.0, 0.0];
const RIGHT: [f64; 3] = [1.0, 0.0, 0.0];
const TOP: [f64; 3] = [0.0, 0.0, 1.0];

#[test]
fn every_smart_material_bakes_and_differs_from_the_others() {
    let look = |name: &str| -> Vec<u8> {
        let code = format!("a = box(1,1,1) | bevel(all,0.05,2) | smart_mat(\"{name}\")");
        let bake = format!("{code} | bake(resolution=64, ao_rays=4)");
        let s = run(&code);
        let plain = &s.get_part("a").expect("a").materials[0];
        if marmor_core::bake::is_see_through(plain) {
            assert!(fails(&bake).contains("see-through"), "{name} keeps its own material");
            return format!("{plain:?}").into_bytes();
        }
        let s = run(&bake);
        let m = maps(s.get_part("a").expect("a"));
        // Lamps differ in their light, the rest in colour, shine or relief.
        [&m.base_color, &m.metallic_roughness, &m.normal, &m.emissive].into_iter().flatten().flat_map(|t| t.bytes.clone()).collect()
    };
    let looks: Vec<Vec<u8>> = std::thread::scope(|s| {
        let jobs: Vec<_> = LIBRARY.chunks(LIBRARY.len().div_ceil(6)).map(|part| s.spawn(move || part.iter().map(|m| look(m.name)).collect::<Vec<_>>())).collect();
        jobs.into_iter().flat_map(|j| j.join().expect("a finished thread")).collect()
    });
    for (i, a) in looks.iter().enumerate() {
        for (j, b) in looks.iter().enumerate().take(i) {
            assert!(a != b, "{} looks like {}", LIBRARY[i].name, LIBRARY[j].name);
        }
    }
}

#[test]
fn other_names_of_materials_lead_to_one_that_exists() {
    for (other, name) in OTHER_NAMES {
        assert!(LIBRARY.iter().all(|m| m.name != *other), "{other} is a material itself");
        assert_eq!(materials::find(other).map(|m| m.name), Some(*name), "{other}");
    }
    assert_eq!(materials::find(" Car-Paint ").map(|m| m.name), Some("car_paint"));
}

#[test]
fn every_effect_changes_what_it_is_laid_on() {
    let bytes = |op: &str| {
        let s = run(&format!("a = box(1,1,1) | bevel(all,0.05,2) | mat(\"m\", color=\"#7f6f5f\", roughness=0.6){op} | paint(\"#7f6f5f\", opacity=0) | bake(resolution=128, ao_rays=0)"));
        let m = maps(s.get_part("a").expect("a")).clone();
        [m.base_color, m.metallic_roughness, m.normal].into_iter().flatten().flat_map(|t| t.bytes.clone()).collect::<Vec<u8>>()
    };
    let plain = bytes("");
    let mut seen = vec![plain.clone()];
    for op in ["edge_wear", "dirt", "dust", "rust", "scratches", "wet", "snow", "moss", "stains", "peel", "sun_fade", "soot", "smudges", "frost", "oil", "mud", "cracks"] {
        let b = bytes(&format!(" | {op}({})", if op == "scratches" { "40" } else { "0.8" }));
        assert!(!seen.contains(&b), "{op} shows nothing of its own");
        assert_eq!(bytes(&format!(" | {op}(0)")), plain, "{op}(0) still shows");
        seen.push(b);
    }
}

#[test]
fn snow_falls_from_above_and_mud_splashes_from_below() {
    let s = run("a = box(1,1,1) | mat(\"m\", color=\"#202020\") | snow(0.6) | bake(resolution=256, ao_rays=0)");
    let m = s.get_part("a").expect("a");
    assert!(color(m, [0.0, 0.0, 0.5], TOP)[1] > 200, "snow on top");
    assert!(color(m, [0.0, -0.5, 0.0], FRONT)[1] < 60, "none on a wall");
    let s = run("a = box(1,1,1) | mat(\"m\", color=\"#ffffff\") | mud(1, height=0.4, color=\"#000000\") | bake(resolution=256, ao_rays=0)");
    let m = s.get_part("a").expect("a");
    let mean = |z: f64| (0..20).map(|i| f64::from(color(m, [-0.45 + 0.9 * f64::from(i) / 19.0, -0.5, z], FRONT)[1])).sum::<f64>() / 20.0;
    assert!(mean(-0.45) < 90.0 && mean(0.3) > 240.0, "bottom {} and top {}", mean(-0.45), mean(0.3));
}

#[test]
fn stains_and_soot_run_from_their_source() {
    let dark = |op: &str| {
        let s = run(&format!("a = box(1,0.2,1) | mat(\"m\", color=\"#ffffff\") | {op}(1, source=[(0,-0.1,0)], length=0.4, radius=0.05) | bake(resolution=256, ao_rays=0)"));
        let m = std::sync::Arc::clone(s.get_part("a").expect("a"));
        [0.15, -0.15].map(|z| color(&m, [0.0, -0.1, z], FRONT)[1])
    };
    let [up, down] = dark("stains");
    assert!(up > 240 && down < 225, "stains run down: {up} above, {down} below");
    let [up, down] = dark("oil");
    assert!(up > 240 && down < 200, "oil runs down: {up} above, {down} below");
    let [up, down] = dark("soot");
    assert!(up < 200 && down > 240, "soot rises: {up} above, {down} below");
}

#[test]
fn age_moves_all_the_weathering_and_one_setting_still_overrules_it() {
    let look = |set: &str| {
        let s = run(&format!("a = box(1,1,1) | bevel(all,0.05,2) | smart_mat(\"painted_steel\", color=\"#ffffff\", {set}) | bake(resolution=128, ao_rays=0)"));
        let t = maps(s.get_part("a").expect("a")).base_color.clone().expect("a colour image");
        let i = t.image().expect("decoded");
        let mut dark = 0;
        for y in 0..i.height {
            for x in 0..i.width {
                dark += usize::from(i.get(x, y)[1] < 150);
            }
        }
        dark
    };
    let [new, usual, old] = ["age=0", "age=0.5", "age=1"].map(look);
    assert!(new * 4 < usual && usual * 2 < old, "dark texels: new {new}, usual {usual}, old {old}");
    let clean = look("age=1, wear=0, rust=0, dirt=0, scratches=0, dust=0");
    assert!(clean <= new, "every setting off leaves {clean} dark texels, new has {new}");
}

#[test]
fn layers_blend_flatten_and_varnish() {
    let mid = |ops: &str| {
        let s = run(&format!("a = box(1,1,1) | paint(\"#bcbcbc\"){ops} | bake(resolution=64, ao_rays=0)"));
        color(s.get_part("a").expect("a"), [0.0, -0.5, 0.0], FRONT)
    };
    // #bcbcbc is half the light; red half the light again in green and blue: none.
    assert!(near(mid(" | paint(\"#ff0000\", blend=\"multiply\")"), [188, 0, 0, 255], 2));
    assert!(near(mid(" | paint(\"#bcbcbc\", blend=\"multiply\")"), [137, 137, 137, 255], 2));
    assert!(near(mid(" | paint(\"#bcbcbc\", blend=\"add\")"), [255, 255, 255, 255], 2));
    assert!(near(mid(" | paint(\"#bcbcbc\", blend=\"screen\")"), [235, 235, 235, 255], 2));
    let bent = |ops: &str| {
        let s = run(&format!("a = box(1,1,1) | mat(\"m\", color=\"#808080\") | paint(height=0.02, mask=\"noise\", scale=0.2){ops} | bake(resolution=128, ao_rays=0)"));
        let t = maps(s.get_part("a").expect("a")).normal.clone();
        t.map_or(0, |t| {
            let i = t.image().expect("decoded");
            (0..i.width).filter(|&x| i32::from(i.get(x, i.height / 3)[0]).abs_diff(128) > 6).count()
        })
    };
    assert!(bent("") > 20, "the relief is there");
    assert_eq!(bent(" | paint(\"#ffffff\", flatten=1)"), 0, "thick paint fills it");
    let s = run("a = box(1,1,1) | paint(\"#802020\") | paint(\"#802020\", clearcoat=1, clearcoat_roughness=0.1, faces=\"top\") | bake(resolution=64, ao_rays=0)");
    let m = maps(s.get_part("a").expect("a"));
    assert!(m.clearcoat > 0.99 && m.clearcoat_map.is_some(), "varnish on top only needs an image");
}

#[test]
fn a_pattern_can_pick_some_of_its_pieces() {
    let black = |extra: &str| {
        let s = run(&format!("a = box(1,0.1,1) | mat(\"m\", color=\"#ffffff\") | paint(\"#000000\", pattern=\"checker\", scale=0.1{extra}) | bake(resolution=512, ao_rays=0)"));
        let m = std::sync::Arc::clone(s.get_part("a").expect("a"));
        let mut n = 0;
        for i in 0..19 {
            for j in 0..19 {
                n += usize::from(color(&m, [-0.45 + 0.05 * f64::from(i), -0.05, -0.45 + 0.05 * f64::from(j)], FRONT)[1] < 128);
            }
        }
        n
    };
    let [all, some] = [black(""), black(", pick=0.3")];
    assert!((170..=190).contains(&all), "half the squares are black: {all} of 361");
    assert!((25..=110).contains(&some), "about a third of them stay: {some} of {all}");
}

#[test]
fn real_size_does_not_grow_with_the_part() {
    // Count the joints a line across a brick wall meets.
    let joints = |wide: f64, scale: &str| {
        let s = run(&format!("a = box({wide},0.2,{wide}) | smart_mat(\"brick_wall\", color=\"#000000\", color2=\"#ffffff\", age=0{scale}) | bake(resolution=1024, ao_rays=0)"));
        let m = std::sync::Arc::clone(s.get_part("a").expect("a"));
        let line: Vec<bool> = (0..400).map(|i| color(&m, [0.05, -0.1, -0.45 * wide + 0.9 * wide * f64::from(i) / 399.0], FRONT)[1] > 128).collect();
        line.windows(2).filter(|w| !w[0] && w[1]).count()
    };
    let [small, large] = [joints(1.0, ", scale=\"real\""), joints(2.0, ", scale=\"real\"")];
    assert!(large >= 2 * small - 2 && large <= 2 * small + 2 && small > 5, "{small} joints in one metre, {large} in two");
    let [small, large] = [joints(1.0, ""), joints(2.0, "")];
    assert!(small.abs_diff(large) <= 1, "without it the bricks grow with the wall: {small} and {large}");
}

#[test]
fn light_effects_survive_a_glb_and_a_bake() {
    let s = run("a = box(1,1,1) | mat(\"m\", color=\"#802020\", sheen=\"#ffffff\", sheen_roughness=0.3, anisotropy=0.5, anisotropy_rotation=30, iridescence=0.7, iridescence_thickness=300, specular=0.4) | dirt(0.4) | bake(resolution=64, ao_rays=4)");
    let part = s.get_part("a").expect("a");
    let f = maps(part).finish;
    assert!(f.anisotropy > 0.49 && f.iridescence > 0.69 && f.sheen[0] > 0.9 && f.specular < 0.41, "{f:?}");
    let glb = marmor_core::export::write_glb_bytes(part, true).expect("a .glb");
    let text = String::from_utf8_lossy(&glb);
    for ext in ["KHR_materials_sheen", "KHR_materials_anisotropy", "KHR_materials_iridescence", "KHR_materials_specular"] {
        assert!(text.contains(ext), "{ext} is missing from the .glb");
    }
    let e = fails("a = box(1,1,1) | mat(\"m\", attenuation_color=\"#ff0000\")");
    assert!(e.contains("thickness"), "{e}");
}

#[test]
fn the_same_script_gives_the_same_pixels_and_a_seed_changes_them() {
    let code = |seed: u32| format!("a = box(1,1,1) | bevel(all,0.05,2) | smart_mat(\"painted_steel\", seed={seed}, wear=0.5, rust=0.4) | bake(resolution=128)");
    let bytes = |c: &str| {
        let s = run(c);
        let m = maps(s.get_part("a").expect("a")).clone();
        [m.base_color, m.normal, m.metallic_roughness].map(|t| t.expect("an image").bytes.clone())
    };
    assert_eq!(bytes(&code(3)), bytes(&code(3)));
    assert_ne!(bytes(&code(3))[0], bytes(&code(4))[0]);
}

#[test]
fn procedural_paint_has_no_seam_where_two_islands_meet() {
    let s = run("a = box(1,1,1) | paint(\"#ffffff\") | paint(\"#000000\", mask=\"noise\", scale=0.4, amount=0.5) | bake(resolution=512, uv=\"unwrap\", ao_rays=0)");
    let m = s.get_part("a").expect("a");
    let mut same = 0;
    for i in 0..40 {
        let z = -0.48 + 0.96 * f64::from(i) / 39.0;
        // Either side of the edge between front and right.
        if near(color(m, [0.4995, -0.5, z], FRONT), color(m, [0.5, -0.4995, z], RIGHT), 40) {
            same += 1;
        }
    }
    assert!(same >= 38, "{same} of 40 points agree across the seam");
}

#[test]
fn wear_reaches_real_edges_only_and_ignores_triangulation() {
    for extra in ["", " | triangulate()", " | subdivide(2)"] {
        let s = run(&format!("a = box(1,1,1){extra} | mat(\"m\", color=\"#205020\") | edge_wear(1.0, width=0.05, irregularity=0, reveal=\"#ffffff\", primer=false) | bake(resolution=256, ao_rays=0)"));
        let m = s.get_part("a").expect("a");
        let green = [0x20, 0x50, 0x20, 255];
        for p in [[0.0, -0.5, 0.0], [0.2, -0.5, 0.2], [-0.2, -0.5, 0.2], [0.25, -0.5, 0.0]] {
            assert!(near(color(m, p, FRONT), green, 4), "{extra}: flat face worn at {p:?}: {:?}", color(m, p, FRONT));
        }
        assert!(near(color(m, [0.495, -0.5, 0.0], FRONT), [255; 4], 12), "{extra}: edge not worn: {:?}", color(m, [0.495, -0.5, 0.0], FRONT));
    }
}

/// A wide mask elsewhere on the part must not turn its faces into chamfers for a narrow one.
#[test]
fn a_wide_dirt_radius_does_not_spread_narrow_edge_wear_over_the_faces() {
    let s = run("a = box(1,0.3,0.3) | mat(\"m\", color=\"#205020\") | dirt(0.001, radius=0.4) | edge_wear(1.0, width=0.02, irregularity=0, reveal=\"#ffffff\", primer=false) | bake(resolution=512, ao_rays=0)");
    let m = s.get_part("a").expect("a");
    for x in [-0.3, 0.0, 0.2] {
        assert!(near(color(m, [x, -0.15, 0.0], FRONT), [0x20, 0x50, 0x20, 255], 6), "worn in the middle of a face: {:?}", color(m, [x, -0.15, 0.0], FRONT));
    }
    assert!(near(color(m, [0.0, -0.15, 0.147], FRONT), [255; 4], 12), "edge not worn: {:?}", color(m, [0.0, -0.15, 0.147], FRONT));
}

#[test]
fn an_inner_corner_collects_dirt_but_does_not_wear() {
    let s = run("a = box(2,2,1) | cut(box(1,1,1), at=(0,0,0.7)) | mat(\"m\", color=\"#c0c0c0\") | bake(resolution=512, maps=[\"curvature\",\"ao\"])");
    let m = s.get_part("a").expect("a");
    let curve = |p, n| at(m, extra(m, "Curvature"), p, n)[0];
    let (flat, floor, rim) = (curve([0.8, 0.8, 0.5], TOP), curve([0.495, 0.0, 0.2], TOP), curve([0.505, 0.0, 0.5], TOP));
    assert!(rim > flat + 20 && floor + 20 < flat, "rim {rim}, flat {flat}, inner corner {floor}");
    let ao = |p, n| at(m, extra(m, "AO"), p, n)[0];
    assert!(ao([0.45, 0.45, 0.2], TOP) + 40 < ao([0.8, 0.8, 0.5], TOP), "the recess is darker");
}

/// A cut leaves inner walls tagged "front" that face the other way; the point still says where the mark goes.
#[test]
fn a_decal_at_a_point_ignores_a_face_that_points_elsewhere() {
    let code = "a = cyl(0.70710678, 1, segs=4) | rotate(0,0,45) | cut(box(0.4,0.4,2)) | mat(\"m\", color=\"#ffffff\") | decal(\"circle\", face=\"front\", color=\"#ff0000\", position=(0.3,-0.5,0.1), size=0.2) | bake(resolution=512, ao_rays=0)";
    let s = run(code);
    assert!(!notes(code).contains("does not touch"));
    assert!(near(color(s.get_part("a").expect("a"), [0.3, -0.5, 0.1], FRONT), [255, 0, 0, 255], 8));
}

#[test]
fn decals_land_where_they_are_put() {
    let s = run("a = box(1,1,1) | mat(\"m\", color=\"#ffffff\") | decal(\"circle\", color=\"#ff0000\", position=(0.2,0.1), size=0.2) | bake(resolution=512, ao_rays=0)\n\
                 b = cyl(0.5, 1, segs=64) | mat(\"m\", color=\"#ffffff\") | decal(\"circle\", color=\"#ff0000\", position=(0.5,0,0.1), size=0.2) | bake(resolution=512, ao_rays=0)");
    let (a, b) = (s.get_part("a").expect("a"), s.get_part("b").expect("b"));
    assert!(near(color(a, [0.2, -0.5, 0.1], FRONT), [255, 0, 0, 255], 8));
    assert!(near(color(a, [-0.2, -0.5, 0.1], FRONT), [255; 4], 4));
    assert!(near(color(b, [0.5, 0.0, 0.1], RIGHT), [255, 0, 0, 255], 8), "on a round part");
    assert!(near(color(b, [0.5, 0.0, -0.2], RIGHT), [255; 4], 4));
    // The back of the part stays clean.
    assert!(near(color(b, [-0.5, 0.0, 0.1], [-1.0, 0.0, 0.0]), [255; 4], 4));
}

#[test]
fn rust_runs_straight_down_from_its_source() {
    let s = run("a = box(1,1,1) | mat(\"m\", color=\"#ffffff\") | rust(1.0, source=[(0,-0.52,0.2)], radius=0.03, length=0.3) | bake(resolution=512, ao_rays=0)");
    let m = s.get_part("a").expect("a");
    let clean = |x: f64, z: f64| near(color(m, [x, -0.5, z], FRONT), [255; 4], 10);
    assert!(!clean(0.0, 0.2) && !clean(0.0, 0.1), "under the source");
    assert!((0..12).all(|i| clean(-0.3 + 0.05 * f64::from(i), -0.14)), "nothing past its length");
    assert!(clean(0.0, 0.32) && clean(0.12, 0.1) && clean(-0.12, 0.1), "nothing above or beside it");
}

#[test]
fn paint_follows_later_moves_and_booleans() {
    let paint = "box(1,1,1) | mat(\"m\", color=\"#ffffff\") | paint(\"#0000ff\", mask=\"noise\", scale=0.3)";
    // Fine enough that it does not matter where the packing lays a pixel on a steep edge of the noise.
    let s = run(&format!(
        "a = {paint} | bake(resolution=1024, ao_rays=0)\nb = {paint} | move(3,0,0) | rot(0,0,90) | cut(box(0.3,0.3,0.3), at=(0,3.5,0.5)) | bake(resolution=1024, ao_rays=0)"
    ));
    let (a, b) = (s.get_part("a").expect("a"), s.get_part("b").expect("b"));
    let mut same = 0;
    for i in 0..30 {
        let z = -0.45 + 0.03 * f64::from(i);
        // Front of `a` is, after the move and turn, the right side of `b`: (x, -0.5) -> (0.5, x + 3).
        if near(color(a, [-0.3, -0.5, z], FRONT), color(b, [0.5, 2.7, z], RIGHT), 40) {
            same += 1;
        }
    }
    assert!(same >= 28, "{same} of 30 points kept their paint");
}

#[test]
fn paint_without_a_bake_is_mentioned() {
    assert!(notes("a = box(1,1,1) | smart_mat(\"rubber\")").contains("not baked yet"));
    assert!(!notes("a = box(1,1,1) | smart_mat(\"rubber\") | bake(64)").contains("not baked yet"));
}

#[test]
fn a_scene_bake_shares_one_texture_without_overlaps() {
    let s = run("a = box(1,1,1) | bevel(all,0.1,2) | smart_mat(\"brick\")\nb = cyl(0.4,1) | move(2,0,0) | smart_mat(\"rubber\")\nc = box(0.3,0.3,0.3) | move(0,2,0)\nbake(resolution=256, ao_rays=4)");
    let parts = ["a", "b", "c"].map(|n| s.get_part(n).expect(n));
    let key = maps(parts[0]).key();
    assert!(parts.iter().all(|m| maps(m).key() == key && m.materials.len() == 1), "one material for all");
    let side = 256usize;
    let mut used = vec![0u8; side * side];
    for m in parts {
        for (fi, f) in m.faces.iter().enumerate() {
            let mut own = std::collections::HashSet::new();
            for t in m.triangulate_face_corners(fi) {
                let q = t.map(|i| f.uvs[i].map(|v| f64::from(v) * side as f64));
                assert!(q.iter().flatten().all(|v| (0.0..=side as f64).contains(v)), "inside the image");
                let area = (q[1][0] - q[0][0]) * (q[2][1] - q[0][1]) - (q[2][0] - q[0][0]) * (q[1][1] - q[0][1]);
                for (y, x) in (0..side).flat_map(|y| (0..side).map(move |x| (y, x))) {
                    let p = [x as f64 + 0.5, y as f64 + 0.5];
                    let e = |a: [f64; 2], b: [f64; 2]| ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) / area;
                    // Strictly inside: neighbours may share an edge.
                    if e(q[0], q[1]) > 1e-4 && e(q[1], q[2]) > 1e-4 && e(q[2], q[0]) > 1e-4 {
                        own.insert(y * side + x);
                    }
                }
            }
            own.into_iter().for_each(|i| used[i] += 1);
        }
    }
    assert!(used.iter().all(|&n| n <= 1), "a texel belongs to one face");
    assert!(used.iter().filter(|&&n| n == 1).count() * 3 > side * side, "a third of the image is used");
}

#[test]
fn a_high_model_bakes_onto_a_low_one() {
    let s = run("high = box(2,0.3,1.4) | mat(\"m\", color=\"#2040a0\") | add(cyl(0.2,0.2,segs=32) | rot(90,0,0) | mat(\"k\", color=\"#ff0000\"), at=(0.5,-0.18,0), material_mode=\"transfer\") | cut(box(0.6,0.1,0.6), at=(-0.4,-0.15,0)) | add(sphere(0.12), at=(0.5,-0.15,0.5))\n\
                 low = box(2,0.3,1.4) | bake(from=high, resolution=512)");
    let m = s.get_part("low").expect("low");
    assert_eq!(m.faces.len(), 6);
    assert!(near(color(m, [0.5, -0.15, 0.0], FRONT), [255, 0, 0, 255], 8), "the boss, which stands proud: {:?}", color(m, [0.5, -0.15, 0.0], FRONT));
    assert!(near(color(m, [-0.4, -0.15, 0.0], FRONT), [0x20, 0x40, 0xa0, 255], 8), "the floor of the recess");
    let n = maps(m).normal.as_deref().expect("a normal image");
    assert!(near(at(m, n, [0.9, -0.15, 0.6], FRONT), [128, 128, 255, 255], 3), "flat stays flat");
    // Either side of a dome the normals lean apart, along whichever way U and V run on this face.
    let lean = |x: f64| at(m, n, [x, -0.15, 0.5], FRONT);
    let (l, r) = (lean(0.44), lean(0.56));
    assert!((0..2).any(|k| (i32::from(l[k]) - 128) * (i32::from(r[k]) - 128) < -900), "{l:?} {r:?}");
}

#[test]
fn game_ready_builds_lods_and_collision_within_budget() {
    let s = run("a = sphere(1) | subsurf(1) | smart_mat(\"painted_steel\")\nb = box(1,1,1) | bevel(all,0.05,3) | move(0,0,1.2) | smart_mat(\"rubber\")\ngame_ready(target_tris=1000, texture_size=512, lods=[1.0,0.4], name=\"prop\", ao_rays=4)");
    assert_eq!(s.part_names(), ["prop_LOD0", "prop_LOD1", "prop_collision"]);
    let tris = |n: &str| s.get_part(n).expect(n).faces.iter().map(|f| f.verts.len() - 2).sum::<usize>();
    assert!((500..=1100).contains(&tris("prop_LOD0")), "{}", tris("prop_LOD0"));
    assert!(tris("prop_LOD1") <= 480, "{}", tris("prop_LOD1"));
    let sizes = ["prop_LOD0", "prop_LOD1"].map(|n| maps(s.get_part(n).expect(n)).base_color.as_ref().and_then(|t| t.size()).expect("a size").0);
    assert!(sizes[0] == 512 && sizes[1] < 512, "{sizes:?}");
    let shell = s.get_part("prop_collision").expect("collision");
    assert!(shell.materials.iter().all(|m| m.maps.is_none()) && shell.faces.len() < 300);
    // A preview or merged export shows the full model, not three on top of each other.
    let all = s.merged_scene_mesh().expect("scene");
    assert_eq!(all.faces.len(), s.get_part("prop_LOD0").expect("LOD0").faces.len());
}

#[test]
fn height_maps_measure_what_the_high_part_adds() {
    // A plate with a raised boss of 4 mm and a pocket of 2 mm, read onto the plain plate.
    let code = "units(\"mm\")\n\
        high = box(100,100,10) | add(box(20,20,8, at=(-25,0,5))) | cut(box(20,20,4, at=(25,0,5)))\n\
        low = box(100,100,10) | bake(from=high, resolution=256, cage=6, ao_rays=0, maps=[\"height\"], uv=\"unwrap\")";
    let s = run(code);
    let t = extra(s.get_part("low").expect("low"), "Height");
    assert_eq!((t.bytes[24], t.bytes[25]), (16, 0), "16 bits, greyscale");
    let img = t.image().expect("decoded");
    let decoded = marmor_core::image::decode_image(&t.bytes).expect("a sound PNG");
    assert_eq!(decoded.rgba, img.rgba);
    let count = |v: u8| img.rgba.chunks_exact(4).filter(|p| p[0].abs_diff(v) <= 1).count();
    // Black to white is 8 mm: +4 is white, 0 the middle, -2 a quarter.
    assert!(count(255) > 100 && count(128) > 2000 && count(64) > 100, "{} {} {}", count(255), count(128), count(64));
    assert!(notes(code).contains("black to white 8 mm"), "{}", notes(code));
}

/// Colour and normal are the same on a step and beside it: only the height tells that a texel on its
/// edge needs all four samples.
#[test]
fn a_height_map_has_soft_steps() {
    let s = run("high = box(100,100,10) | add(box(20,20,8, rot=(0,0,20), at=(0,0,5)))\n\
        low = box(100,100,10) | bake(from=high, resolution=256, cage=6, ao_rays=0, maps=[\"height\"], uv=\"unwrap\")");
    let img = extra(s.get_part("low").expect("low"), "Height").image().expect("decoded");
    let count = |v: u8| img.rgba.chunks_exact(4).filter(|p| p[0].abs_diff(v) <= 1).count();
    assert!(count(160) > 4 && count(223) > 4, "{} {} {}", count(160), count(191), count(223));
}

#[test]
fn a_draft_keeps_the_script_and_shrinks_its_textures() {
    let code = "a = box(1,1,1) | smart_mat(\"steel\")\nb = box(1,1,1,at=(3,0,0)) | smart_mat(\"oak\")\ngame_ready(target_tris=200, texture_size=1024, name=\"crate\")";
    let mut s = Scene::new();
    s.draft = true;
    let o = eval_pipe(&mut s, code).expect("a draft");
    assert!(o.text.contains("LOD0 24 tris, 512x512 px") && o.text.contains("draft: "), "{}", o.text);
    assert_eq!(s.part_names(), ["crate_LOD0", "crate_LOD1", "crate_LOD2", "crate_collision"]);
}

#[test]
fn collision_shapes_have_the_names_their_engine_reads() {
    let parts = "a = box(1,1,1) | smart_mat(\"steel\")\nb = box(1,1,1,at=(3,0,0)) | smart_mat(\"steel\")\n";
    let names = |args: &str| run(&format!("{parts}game_ready(target_tris=200, texture_size=64, name=\"crate\", ao_rays=4, {args})")).part_names();
    assert_eq!(names("engine=\"unreal\""), ["UCX_crate_LOD0_01", "crate_LOD0"]);
    assert_eq!(names("engine=\"unreal\", collision=\"convex_parts\""), ["UCX_crate_LOD0_01", "UCX_crate_LOD0_02", "crate_LOD0"]);
    assert_eq!(names("engine=\"godot\""), ["crate_LOD0", "crate_convcolonly"]);
    assert_eq!(names("engine=\"godot\", collision=\"convex_parts\", lods=[1.0, 0.5]"), ["crate_1_convcolonly", "crate_2_convcolonly", "crate_LOD0", "crate_LOD1"]);
    assert_eq!(names("engine=\"roblox\""), ["crate_LOD0"]);
    assert_eq!(names("engine=\"unity\""), ["crate_LOD0", "crate_LOD1", "crate_LOD2", "crate_collision"]);
    // None of them is drawn over the model.
    let s = run(&format!("{parts}game_ready(target_tris=200, texture_size=64, name=\"crate\", ao_rays=4, engine=\"unreal\", collision=\"convex_parts\")"));
    assert_eq!(s.merged_scene_mesh().expect("scene").faces.len(), s.get_part("crate_LOD0").expect("LOD0").faces.len());
}

/// Unity's glTFast leaves sheen out but would load its pictures; every other engine gets it.
#[test]
fn an_asset_for_unity_brings_no_sheen() {
    let parts = "seat = box(1,1,1) | mat(\"velvet\", color=\"#802020\", sheen=\"#FFCCCC\", sheen_roughness=0.4) | paint(\"#222222\", mask=\"top\")\n\
        frame = box(1,1,1,at=(3,0,0)) | smart_mat(\"steel\")\n\
        dome = sphere(0.5, at=(0, 0, 2)) | mat(\"shade\", color=\"#FFFFFF\", alpha=0.4, sheen=\"#FFFFFF\")\n";
    let files = |args: &str| {
        let s = run(&format!("{parts}game_ready(target_tris=200, texture_size=64, name=\"chair\", ao_rays=4{args})"));
        let glb = String::from_utf8_lossy(&s.export_scene_glb_bytes(true).expect("a .glb")).into_owned();
        let folder = |p| s.texture_files(p).into_iter().map(|f| f.0).filter(|f| f.contains("Sheen")).count();
        (glb.contains("KHR_materials_sheen"), glb.matches("_Sheen").count(), folder(marmor_core::texture::Profile::Unity), folder(marmor_core::texture::Profile::Gltf))
    };
    assert_eq!(files(", engine=\"unity\""), (false, 0, 0, 0));
    for other in ["", ", engine=\"three\"", ", engine=\"unreal\""] {
        let (extension, pictures, unity, gltf) = files(other);
        assert!(extension && pictures > 0 && gltf > 0, "{other}: {pictures} pictures, {gltf} files");
        assert_eq!(unity, 0, "URP Lit has no sheen");
    }
}

#[test]
fn every_part_of_a_preview_keeps_its_own_shading_and_colours() {
    let s = run("a = box(1,1,1)\nb = sphere(1, at=(3,0,0)) | smooth(180) | vcolor(\"c\", (1,0,0))\nc = box(1,1,1,at=(6,0,0)) | bevel(all,0.1,2) | smooth(35) | average_normals()");
    let all = s.merged_scene_mesh().expect("scene");
    let normals = all.compute_corner_normals();
    let colours = marmor_core::shape_keys::corner_colors(&all).expect("colours");
    let (mut face, mut corner) = (0, 0);
    for name in ["a", "b", "c"] {
        let m = s.get_part(name).expect(name);
        for (k, own) in m.compute_corner_normals().iter().enumerate() {
            for (i, n) in own.iter().enumerate() {
                assert!((*n - normals[face + k][i]).len() < 1e-5, "{name} face {k}");
                assert_eq!(colours[corner], if name == "b" { [1.0, 0.0, 0.0, 1.0] } else { [1.0; 4] }, "{name}");
                corner += 1;
            }
        }
        face += m.faces.len();
    }
}

#[test]
fn a_game_asset_keeps_flat_plates_flat_beside_their_bevels() {
    let s = run("a = box(2,1,0.4) | bevel(all,0.03,2) | smart_mat(\"painted_steel\")\ngame_ready(target_tris=1000, texture_size=256, lods=[1.0,0.5], name=\"plate\", collision=\"none\", ao_rays=4)");
    for level in ["plate_LOD0", "plate_LOD1"] {
        let m = s.get_part(level).expect(level);
        let normals = m.compute_corner_normals();
        let mut flat = 0.0;
        for f in (0..m.faces.len()).filter(|&f| m.face_area(f) > 0.1) {
            let n = m.face_normal(f);
            let lean = normals[f].iter().map(|c| c.dot(n).clamp(-1.0, 1.0).facos().to_degrees()).fold(0.0, Fmath::fmax);
            assert!(lean < 4.0, "{level}: a corner of a plate leans {lean:.1} degrees");
            flat += m.face_area(f);
        }
        assert!(flat > 4.0, "{level}: only {flat} of the surface was checked");
    }
}

#[test]
fn a_game_asset_keeps_its_moving_parts_on_their_pivots() {
    let s = run("body = box(2,4,1,at=(0,0,1)) | smart_mat(\"painted_steel\")\nseat = box(0.5,0.5,0.5,at=(0,0,1.7))\nhub = box(0.2,0.2,0.2,at=(1.2,-1,0.5))\nwheel = cyl(0.5,0.3,axis=x,at=(1.5,-1,0.5))\nglass = box(1,0.02,0.5,at=(0,-1,1.8)) | mat(\"glass\", color=(1,1,1,0.3))\njoint(\"hub\", \"body\", \"revolute\", axis=\"z\", limits=(-30,30), pivot=(1.5,-1,0.5))\njoint(\"wheel\", \"hub\", \"revolute\", axis=\"x\", pivot=(1.5,-1,0.5))\ngame_ready(target_tris=1000, texture_size=256, lods=[1.0,0.5], name=\"car\", ao_rays=4)");
    let glb = s.export_scene_glb_bytes(true).expect("glb");
    let len = u32::from_le_bytes(glb[12..16].try_into().expect("length")) as usize;
    let j: serde_json::Value = serde_json::from_slice(&glb[20..20 + len]).expect("json");
    let nodes = j["nodes"].as_array().expect("nodes");
    let find = |n: &str| nodes.iter().position(|x| x["name"] == n).unwrap_or_else(|| panic!("no node {n}"));
    let children = |n: &str| -> Vec<String> {
        let mut v: Vec<String> = nodes[find(n)]["children"].as_array().map_or(vec![], |c| c.iter().map(|i| nodes[i.as_u64().expect("index") as usize]["name"].as_str().expect("name").to_string()).collect());
        v.sort();
        v
    };
    // One root, standing on the origin, holds everything; the wheel stays on its hub.
    assert_eq!(j["scenes"][0]["nodes"], serde_json::json!([find("car")]));
    assert_eq!(children("car"), ["car_LOD0", "car_LOD1", "car_collision", "glass", "hub"]);
    // A moving part is a node without a mesh that holds its levels, so hiding one level of the
    // hub leaves the wheel on it alone.
    assert_eq!(children("hub"), ["hub_LOD0", "hub_LOD1", "wheel"]);
    assert_eq!(children("wheel"), ["wheel_LOD0", "wheel_LOD1"]);
    for n in ["hub", "wheel"] {
        assert!(nodes[find(n)].get("mesh").is_none(), "{n}");
        for l in [0, 1] {
            let level = &nodes[find(&format!("{n}_LOD{l}"))];
            assert!(level.get("mesh").is_some() && ["translation", "rotation", "scale", "extras"].iter().all(|k| level.get(k).is_none()), "{level}");
        }
    }
    assert_eq!(nodes[find("hub")]["translation"], serde_json::json!([1.5, 0.5, 1.0]), "Y-up");
    assert!(nodes[find("wheel")].get("translation").is_none(), "the wheel turns about its hub's own point");
    assert_eq!(nodes[find("hub")]["extras"]["marmor_joint"]["parent"], "car");
    // The wheel sticks out sideways and has a collider of its own; the shape is the body's.
    let b = s.get_part("car_collision").expect("collision").aabb();
    assert!((b.max.x - 1.0).abs() < 1e-6 && (b.min.z - 0.5).abs() < 1e-6, "{b:?}");
}

#[test]
fn moving_parts_get_lower_levels_that_share_the_levels_textures() {
    let code = |more: &str| format!("body = box(2,4,1,at=(0,0,1)) | bevel(all,0.1,4) | smart_mat(\"painted_steel\")\nwheel = cyl(0.5,0.3,segs=96,axis=x,at=(1.5,-1,0.5)) | bevel(all,0.04,4) | smart_mat(\"rubber\")\nneedle = box(0.02,0.02,0.3,at=(0,-2.1,1)) | mat(\"r\", color=\"#ff0000\")\njoint(\"wheel\", \"body\", \"revolute\", axis=\"x\", pivot=(1.5,-1,0.5))\njoint(\"needle\", \"wheel\", \"revolute\", axis=\"y\", pivot=(0,-2.1,0.9))\ngame_ready(target_tris=1200, texture_size=512, lods=[1.0,0.4,0.15], name=\"car\", ao_rays=4{more})");
    let s = run(&code(""));
    let part = |n: &str| s.get_part(n).unwrap_or_else(|e| panic!("{n}: {e}"));
    let tris = |n: &str| part(n).faces.iter().map(|f| f.verts.len() - 2).sum::<usize>();
    assert!(tris("wheel") > tris("wheel_LOD1") && tris("wheel_LOD1") > tris("wheel_LOD2"), "{} {} {}", tris("wheel"), tris("wheel_LOD1"), tris("wheel_LOD2"));
    // The whole car keeps to each level's share, wheels included.
    assert!(["car_LOD2", "wheel_LOD2", "needle_LOD2"].map(tris).iter().sum::<usize>() <= 220);
    for l in [1, 2] {
        let key = |n: &str| maps(part(&format!("{n}_LOD{l}"))).base_color.as_ref().expect("colour").key();
        assert!(key("wheel") == key("car") && key("needle") == key("car"), "one texture set per level");
        assert!(key("wheel") != maps(part("wheel")).base_color.as_ref().expect("colour").key());
        // It lies where the full level lies.
        let (a, b) = (part("wheel").aabb(), part(&format!("wheel_LOD{l}")).aabb());
        assert!((a.min - b.min).len() < 0.05 && (a.max - b.max).len() < 0.05, "{a:?} {b:?}");
    }
    // Previews show the full level only, and the check for parts in each other skips the others.
    let all = s.merged_scene_mesh().expect("scene");
    assert_eq!(all.faces.len(), ["car_LOD0", "wheel", "needle"].map(|n| part(n).faces.len()).iter().sum::<usize>());
    assert!(!format!("{:?}", s.lint(Default::default())).contains("_LOD1"));
    let seen = s.observe(0.0, None).text;
    assert!(seen.contains("lower levels of moving parts: 4") && !seen.contains("wheel_LOD1"), "{seen}");

    // Next to the originals, the copies move on their own.
    let s = run(&code(", keep_source=true"));
    let rig = |n: &str| s.part_rig(n).unwrap_or_else(|| panic!("no rig on {n}"));
    assert_eq!(rig("car_needle").parent.as_deref(), Some("car_wheel"));
    assert_eq!(rig("car_wheel").pivot, rig("wheel").pivot);
    assert!(rig("car_wheel").joint.is_some() && rig("car_wheel").parent.is_none());
    assert_eq!(rig("car_wheel_LOD2").parent.as_deref(), Some("car_wheel"));
    assert_eq!(rig("needle").parent.as_deref(), Some("wheel"), "the originals are left alone");
}

#[test]
fn a_model_under_the_budget_still_gets_lighter_levels() {
    let s = run("a = sphere(1) | subsurf(1) | mat(\"m\")\ngame_ready(target_tris=500000, texture_size=256, lods=[1.0,0.4], name=\"p\", ao_rays=4)");
    let tris = |n: &str| s.get_part(n).expect(n).faces.iter().map(|f| f.verts.len() - 2).sum::<usize>();
    assert!(tris("p_LOD1") * 2 < tris("p_LOD0"), "{} {}", tris("p_LOD0"), tris("p_LOD1"));
}

#[test]
fn an_asset_of_moving_parts_only_has_levels_too() {
    let s = run("a = box(1,1,1) | bevel(all,0.1,4) | pivot(0,0,0)\nb = sphere(0.4) | move(0,0,1) | joint(\"a\", \"revolute\", axis=\"z\", pivot=(0,0,1))\ngame_ready(target_tris=600, texture_size=256, lods=[1.0,0.4], collision=\"none\", name=\"a\", ao_rays=4)");
    assert_eq!(s.part_names(), ["a", "a_LOD1", "b", "b_LOD1"]);
    let glb = s.export_scene_glb_bytes(true).expect("glb");
    let len = u32::from_le_bytes(glb[12..16].try_into().expect("length")) as usize;
    let j: serde_json::Value = serde_json::from_slice(&glb[20..20 + len]).expect("json");
    // Every node has one parent, and the root is the asset's own node.
    let nodes = j["nodes"].as_array().expect("nodes");
    let mut held: Vec<u64> = nodes.iter().filter_map(|n| n["children"].as_array()).flatten().chain(j["scenes"][0]["nodes"].as_array().expect("roots")).map(|i| i.as_u64().expect("index")).collect();
    held.sort_unstable();
    assert_eq!(held, (0..nodes.len() as u64).collect::<Vec<_>>());
    let moved = nodes.iter().find(|n| n["name"] == "b").expect("b");
    assert_eq!(moved["translation"], serde_json::json!([0.0, 1.0, 0.0]));
}

#[test]
fn surfaces_that_lie_over_each_other_get_texels_of_their_own() {
    // A scoop standing on a plate, its sides gentle enough to unwrap in one piece with it: seen
    // from above it covers the part of the plate that is still there under it.
    let row = |y: f64| format!("[(-0.5,{y},0.03),(-0.3,{y},0.15),(0.3,{y},0.15),(0.5,{y},0.03)]");
    let s = run(&format!("p = box(2,2,0.1) | add(sheet([{},{}], t=0.01)) | mat(\"w\", color=\"#ffffff\") | bake(resolution=256, uv=\"unwrap\")", row(-0.6), row(0.6)));
    let m = s.get_part("p").expect("p");
    let (over, _) = marmor_core::uv_tools::overlaps(m, None);
    assert!(over.is_empty(), "{} faces share texels", over.len());
}

#[test]
fn slivers_thinner_than_a_texel_keep_their_own_colour() {
    // Dark hair-thin bars beside glowing red blocks: the bars used to pick up the red.
    let bars: String = (0..60).map(|i| format!("b{i} = box(1.9,0.0004,0.0004,at=(0,{},0)) | mat(\"d\", color=\"#000000\")\nr{i} = box(0.05,0.05,0.05,at=({},0,1)) | mat(\"r\", color=\"#ff0000\", emissive=\"#ff0000\")\n", f64::from(i) * 0.01, f64::from(i) * 0.1)).collect();
    let s = run(&format!("{bars}bake(resolution=256, ao_rays=0)"));
    for i in 0..60 {
        let m = s.get_part(&format!("b{i}")).expect("bar");
        let t = maps(m).base_color.as_ref().expect("colour").image().expect("image");
        for f in &m.faces {
            let mid = |k: usize| f.uvs.iter().map(|u| f64::from(u[k])).sum::<f64>() / f.uvs.len() as f64;
            let c = t.get((mid(0) * 256.0) as usize, ((1.0 - mid(1)) * 256.0) as usize);
            assert!(c[0] < 40, "b{i} is {c:?}");
        }
    }
}

#[test]
fn texture_folders_are_packed_for_the_engine_they_name() {
    let dir = std::env::temp_dir().join(format!("marmor_textures_{}", std::process::id()));
    let s = run("a = box(1,1,1) | bevel(all,0.1,2) | smart_mat(\"painted_steel\", wear=0.8) | bake(resolution=64, name=\"crate\")");
    let list = |profile: &str| {
        let mut v = s.write_texture_folder(&dir.join(format!("{profile}.textures"))).unwrap_or_else(|e| panic!("{profile}: {e}")).0;
        v.sort();
        v
    };
    assert_eq!(list("unity"), ["crate_BaseColor.png", "crate_MetallicSmoothness.png", "crate_Normal.png", "crate_Occlusion.png"]);
    assert_eq!(list("unreal"), ["crate_BaseColor.png", "crate_Normal.png", "crate_ORM.png"]);
    assert_eq!(list("separate"), ["crate_AO.png", "crate_BaseColor.png", "crate_Metallic.png", "crate_Normal.png", "crate_Roughness.png"]);
    let read = |p: &str| std::fs::read(dir.join(p)).expect(p);
    let green = |b: &[u8]| marmor_core::image::decode_image(b).expect("png").get(20, 20)[1];
    assert_eq!(i32::from(green(&read("unreal.textures/crate_Normal.png"))), 255 - i32::from(green(&read("separate.textures/crate_Normal.png"))));
    assert!(s.write_texture_folder(&dir.join("doom.textures")).expect_err("unknown").to_string().contains("unity"));
    assert!(run("a = box(1,1,1)").write_texture_folder(&dir.join("unity.textures")).is_err(), "nothing to write");
    std::fs::remove_dir_all(&dir).expect("clean up");
}

#[test]
fn mistakes_are_explained() {
    for (code, want) in [
        ("a = box(1,1,1) | smart_mat(\"cheese\")", "painted_steel"),
        ("a = box(1,1,1) | paint(\"#fff000\", mask=\"nope\")", "noise, cells"),
        ("a = box(1,1,1) | paint()", "nothing to paint"),
        ("a = cyl(1,1) | decal(\"warning\", face=\"side\")", "position=(x, y, z)"),
        ("a = box(1,1,1) | bake(resolution=9)", "resolution"),
        ("a = box(1,1,1) | dirt(0.5, amount=0.2)", "given twice"),
        ("a = box(1,1,1) | rust(length=2)", "source="),
        ("a = box(1,1,1)\ngame_ready(lods=[0.5,1.0])", "falling"),
        ("a = box(1,1,1) | edge_wear(width=-1)", "width"),
        ("a = box(1,1,1) | smart_mat(\"oak wood\")", "no material 'oak wood'"),
        ("a = box(1,1,1) | smart_mat(\"chrome\", grain=\"x\")", "no grain"),
        ("a = box(1,1,1) | smart_mat(\"steel\", color2=\"#ff0000\")", "color2="),
        ("a = box(1,1,1) | smart_mat(\"brick_wall\", scale=\"tiny\")", "\"real\""),
        ("a = box(1,1,1) | smart_mat(\"glass\", wet=0.5)", "see-through"),
        ("a = box(1,1,1) | paint(height=0.1, blend=\"multiply\")", "color="),
        ("a = box(1,1,1) | paint(\"#ffffff\", clearcoat_roughness=0.1)", "clearcoat="),
        ("a = box(1,1,1) | stains(0.4, length=1)", "source="),
    ] {
        let e = fails(code);
        assert!(e.contains(want), "{code}\n  gave: {e}\n  want: {want}");
    }
}

#[test]
fn a_shared_server_caps_the_texture_size() {
    let mut s = Scene::new();
    s.allow_fs_import = false;
    let e = eval_pipe(&mut s, "a = box(1,1,1) | bake(resolution=4096)").expect_err("too large");
    assert!(e.contains("2048"), "{e}");
}

#[test]
fn a_macro_can_follow_a_pipe_and_glow_takes_a_hex_colour() {
    let s = run("def worn(p, c=\"#ff0000\") = p | mat(\"m\", color=c, emissive=\"#00ff00\") | move(1,0,0)\na = box(1,1,1) | worn() | bevel(all, 0.1)\nb = worn(box(1,1,1), \"#0000ff\")\nc = box(1,1,1) | worn(c=\"#0000ff\")");
    let mat = |n: &str| s.get_part(n).expect(n).materials[0].clone();
    assert_eq!(mat("a").emissive, [0.0, 1.0, 0.0]);
    assert_eq!((mat("b").color, mat("b").color), (mat("c").color, [0.0, 0.0, 1.0, 1.0]));
    assert!((s.get_part("a").expect("a").aabb().min.x - 0.5).abs() < 1e-9);
    // Built-in operations cannot be taken over.
    assert!(fails("def move(p, x) = p").contains("redefine"));
    assert!(fails("def worn(p) = p | mat(\"m\")\na = box(1,1,1) | worn(1, 2)").contains("at most 1"));
}

#[test]
fn glass_casts_no_occlusion_on_what_it_holds() {
    let ao = |shell: &str| {
        let s = run(&format!("core = box(0.4,0.4,0.4) | mat(\"c\", color=\"#C0C0C0\")\nshell = box(0.5,0.5,0.5) | {shell}\nbake(resolution=128)"));
        let m = s.get_part("core").expect("core");
        at(m, maps(m).occlusion.as_deref().expect("ao"), [0.2, 0.0, 0.0], [1.0, 0.0, 0.0])[0]
    };
    let (clear, solid) = (ao("mat(\"glass\", color=(0.8,0.9,1.0,0.3))"), ao("mat(\"steel\")"));
    assert!(clear > 240 && solid < 110, "behind glass {clear}, behind steel {solid}");
}

#[test]
fn shade_can_be_measured_with_the_lid_open() {
    // A lid that lies on a pan: shut, the bottom of the pan is dark.
    let parts = "pan = box(1,1,0.3) | cut(box(0.8,0.8,0.3), at=(0,0,0.1)) | mat(\"m\")\n\
        lid = box(1,1,0.05, at=(0,0,0.18)) | mat(\"m\") | shape_key(\"lift\", offset=\"(0,0,3)\") | joint(\"pan\", \"prismatic\", axis=\"z\", limits=(0,3))\n\
        animate(\"open\", \"lid\", [(0,0),(1,3)])\n";
    let shade = |last: &str, part: &str| {
        let s = run(&format!("{parts}{last}"));
        let m = s.get_part(part).expect(part);
        assert!(m.verts.iter().all(|v| v.z < 0.3), "nothing moved");
        let map = maps(m);
        f64::from(at(m, map.occlusion.as_deref().or(map.metallic_roughness.as_deref()).expect("ao"), [0.0, 0.0, -0.05], [0.0, 0.0, 1.0])[0])
    };
    let shut = shade("bake(resolution=128, ao_distance=1)", "pan");
    for pose in ["open:1", "lift", "lift:0.9"] {
        let open = shade(&format!("bake(resolution=128, ao_distance=1, ao_pose=\"{pose}\")"), "pan");
        assert!(open > shut + 90.0, "{pose}: {shut} -> {open}");
    }
    let game = "game_ready(target_tris=200, texture_size=128, lods=[1.0], collision=\"none\", ao_distance=1, name=\"a\"";
    let (shut, open) = (shade(&format!("{game})"), "a_LOD0"), shade(&format!("{game}, ao_pose=\"open:1\")"), "a_LOD0"));
    assert!(open > shut + 90.0, "{shut} -> {open}");
    for (pose, says) in [("open", "say when"), ("open:9", "1 s long"), ("shut:1", "no clip or shape key is called 'shut' (clips: open; shape keys: lift)")] {
        let e = fails(&format!("{parts}bake(ao_pose=\"{pose}\")"));
        assert!(e.contains(says), "{e}");
    }
    // One part has no clips, but its own keys.
    let s = run("m = box(1,1,1) | cut(box(0.8,0.8,0.8), at=(0,0,0.2)) | shape_key(\"flat\", offset=\"(0,0,-0.9*max(0,z))\") | bake(128, ao_pose=\"flat\")");
    assert!(maps(s.get_part("m").expect("m")).occlusion.is_some());
}

#[test]
fn a_simplified_part_holds_up_in_its_shapes() {
    // A dense tube whose upper half folds over by 100 degrees: its few triangles must fold too.
    let tube = "def turn(z) = 1.75*clamp((z + 0.3)/0.6, 0, 1)\n\
        t = tube([(0, 0, -1.5 + i*0.05) for i in range(61)], r=0.3, segs=32) | smooth() | mat(\"m\") | shape_key(\"fold\", \
        offset=\"(0, y*cos(turn(z)) - (z - clamp(z, -0.3, 0.3))*sin(turn(z)) - 0.343*(1 - cos(turn(z))) - y, \
        y*sin(turn(z)) + (z - clamp(z, -0.3, 0.3))*cos(turn(z)) + 0.343*sin(turn(z)) - 0.3 - z)\")\n";
    let high = run(tube);
    let high = high.get_part("t").expect("t");
    let folded = marmor_core::shape_keys::in_shape(high, "fold").expect("the key");
    let around = marmor_core::bvh::TriBvh::build(&folded);
    // Faces that look into the tube once it is folded.
    let turned = |low: &PolyMesh| {
        let m = marmor_core::shape_keys::in_shape(low, "fold").expect("the key");
        (0..m.faces.len()).filter(|&f| {
            let v = &m.faces[f].verts;
            let c = (m.verts[v[0]] + m.verts[v[1]] + m.verts[v[2]]) * (1.0 / 3.0);
            around.closest_point(c).expect("a surface").normal.dot(m.face_normal(f)) < 0.0
        }).count()
    };
    assert_eq!(turned(high), 0);
    let s = run(&format!("{tube}game_ready(target_tris=160, texture_size=128, lods=[1.0, 0.5], collision=\"none\", name=\"a\")"));
    for level in ["a_LOD0", "a_LOD1"] {
        let m = s.get_part(level).expect(level);
        assert!(m.faces.len() <= 160, "{level}: {} triangles", m.faces.len());
        assert_eq!(turned(m), 0, "{level}");
        // The fold keeps its edges: the bent tube is as long and as thick as it was.
        let (a, b) = (marmor_core::shape_keys::in_shape(m, "fold").expect("the key").signed_volume(), folded.signed_volume());
        assert!((a / b - 1.0).abs() < 0.12, "{level}: {a} of {b}");
    }
}

#[test]
fn a_detail_layer_keeps_small_triangles_in_one_place_of_a_part() {
    let half = |detail: &str| {
        let s = run(&format!("a = sphere(1, segs=96) {detail} | mat(\"m\", \"#808080\", 0, 0.5)\ngame_ready(target_tris=1200, texture_size=64, lods=[1], collision=\"none\", name=\"t\")"));
        let m = s.get_part("t_LOD0").expect("made").clone();
        let up = m.verts.iter().filter(|v| v.z > 0.3).count();
        let low = m.verts.iter().filter(|v| v.z < -0.3).count();
        (up as f64 / low as f64, m.faces.len())
    };
    let (plain, fine) = (half(""), half("| attr(\"detail\", expr=\"2.5 if z > 0 else 1\")"));
    assert!((plain.0 - 1.0).abs() < 0.3, "{plain:?}");
    assert!(fine.0 > 3.0 && fine.1 <= 1300, "{fine:?}");
}

#[test]
fn focus_tris_gives_small_parts_more_triangles() {
    let eye = |extra: &str| {
        let s = run(&format!("skin = sphere(1, segs=96)\neye = sphere(0.1, segs=48, at=(0,-1.3,0))\ngame_ready(target_tris=2000, texture_size=128, lods=[1, 0.5], collision=\"none\", name=\"a\"{extra})"));
        ["a_LOD0", "a_LOD1"].map(|n| {
            let m = s.get_part(n).expect(n);
            m.faces.iter().filter(|f| f.verts.iter().all(|&v| m.verts[v].y < -1.1)).count()
        })
    };
    let (plain, more) = (eye(", focus=\"eye\""), eye(", focus=\"eye\", focus_tris=4"));
    assert!((0..2).all(|i| more[i] > 2 * plain[i]), "{plain:?} -> {more:?}");
    assert!(fails("a = box(1,1,1)\ngame_ready(focus_tris=2)").contains("needs focus="));
}

#[test]
fn near_only_leaves_small_parts_out_of_the_far_levels() {
    let build = |extra: &str| run(&format!("skin = sphere(1, segs=96)\nthorns = sphere(0.1, segs=48, at=(0,-1.3,0))\nlid = box(0.3,0.3,0.1, at=(0,0,1.4))\ngame_ready(target_tris=3000, texture_size=128, lods=[1, 0.5, 0.2], collision=\"none\", name=\"a\"{extra})"));
    let thorns = |s: &marmor_core::Scene| {
        ["a_LOD0", "a_LOD1", "a_LOD2"].map(|n| {
            let m = s.get_part(n).expect(n);
            m.faces.iter().filter(|f| f.verts.iter().all(|&v| m.verts[v].y < -1.1)).count()
        })
    };
    let total = |s: &marmor_core::Scene, n: &str| s.get_part(n).expect(n).triangulated().faces.len();
    let (all, one, two) = (build(""), build(", near_only=[\"thorn*\"]"), build(", near_only=\"thorns\", near_levels=2"));
    assert!(thorns(&all).iter().all(|&n| n > 0), "{:?}", thorns(&all));
    let (a, b) = (thorns(&one), thorns(&two));
    assert!(a[0] > 0 && a[1] == 0 && a[2] == 0, "{a:?}");
    assert!(b[0] > 0 && b[1] > 0 && b[2] == 0, "{b:?}");
    // The others take over the triangles.
    assert!(total(&one, "a_LOD2") * 10 >= total(&all, "a_LOD2") * 9, "{} of {}", total(&one, "a_LOD2"), total(&all, "a_LOD2"));
    assert!(fails("a = box(1,1,1)\ngame_ready(near_only=[\"b\"])").contains("near_only: 'b'"));
    assert!(fails("a = box(1,1,1)\ngame_ready(near_only=[\"a\"])").contains("every baked part"));
    assert!(fails("a = box(1,1,1)\ngame_ready(near_levels=2)").contains("needs near_only="));
}

#[test]
fn near_only_takes_moving_parts_and_whole_groups_along() {
    let s = run("body = box(2,2,2)\nlid = box(1,1,0.2, at=(0,0,1.2))\nscrews = sphere(0.1, at=(0.9,0,1.1))\nbadge = box(0.2,0.1,0.2, at=(0,-1.1,0))\njoint(\"lid\", \"body\", \"revolute\", axis=\"x\", limits=(0,90), pivot=(0,0.5,1.1))\ngame_ready(target_tris=500, texture_size=128, lods=[1, 0.5], collision=\"none\", name=\"a\", groups=[(\"badge\", [\"badge\"])], near_only=[\"lid\", \"badge\", \"screws\"])");
    assert!(s.get_part("lid").is_ok() && s.get_part("a_badge_LOD0").is_ok() && s.get_part("a_LOD1").is_ok());
    assert!(s.get_part("lid_LOD1").is_err() && s.get_part("a_badge_LOD1").is_err());
}

#[test]
fn billboard_crosses_see_through_pictures() {
    let s = run("tree = [cylinder(0.1, 2, at=(3,1,1)) | mat(\"bark\", color=\"#6b4a2f\"), sphere(0.8, at=(3,1,2.4)) | mat(\"leaf\", color=\"#3f7a35\")]\nfar = tree | billboard(sides=3, resolution=128)");
    let far = s.get_part("far").expect("far");
    assert_eq!(far.triangulated().faces.len(), 6);
    let a = far.aabb();
    assert!(a.min.z.abs() < 0.02 && (a.max.z - 3.2).abs() < 0.02 && ((a.min.x + a.max.x) * 0.5 - 3.0).abs() < 0.02, "{a:?}");
    let m = &far.materials[0];
    assert!(m.double_sided && far.faces.iter().all(|f| f.uvs.len() == 4));
    // Beside the trunk the picture is empty, on the crown it is not.
    let open = |m: &marmor_core::PolyMesh| {
        let t = m.materials[0].maps.as_ref().and_then(|x| x.base_color.clone()).expect("picture");
        let n = 32;
        let empty = (0..n * n).filter(|i| t.sample([(i % n) as f32 / n as f32 + 0.01, (i / n) as f32 / n as f32 + 0.01], 0)[3] < 0.5).count();
        empty as f64 / f64::from(n * n)
    };
    assert!((0.2..0.9).contains(&open(far)), "{}", open(far));
    // One looks through the holes of a leaf that is drawn on a card, and sees its back too.
    let s = run("_bars = [box(2.4, 0.1, 0.05, at=(0,-0.6+0.25*i,0)) | mat(\"bar\", color=\"#557733\") for i in range(6)] | move(0,0,0)\ntile_sheet(\"net\", \"_bars\", size=1, resolution=128, cutout=true)\ncard = grid(2, 2) | uv_tile(\"net\") | rot(90, 0, 0)\nback = card | rot(0, 0, 180)\na = card | billboard(sides=1, resolution=128)\nb = back | billboard(sides=1, resolution=128)");
    for part in ["a", "b"] {
        let share = open(s.get_part(part).expect(part));
        assert!((0.3..0.8).contains(&share), "{part}: {share}");
    }
    assert!(fails("a = box(1,1,1) | billboard(sides=9)").contains("between 1 and 8"));
}

#[test]
fn a_list_of_open_surfaces_is_one_part() {
    let s = run("leaves = [grid(1, 0.2, nx=1, ny=1) | rot(0, 20, 0) | move(0, i, 0) for i in range(6)] | mat(\"leaf\", color=\"#3f7a35\")");
    assert_eq!(s.get_part("leaves").expect("leaves").faces.len(), 6);
}

#[test]
fn focus_gives_a_part_more_texels() {
    let area = |extra: &str| {
        let s = run(&format!("wall = box(2,0.1,2)\nscreen = box(0.2,0.1,0.2, at=(0,-0.2,0))\n{extra}"));
        let m = s.get_part("screen").or_else(|_| s.get_part("a_LOD0")).expect("part");
        m.faces.iter().filter(|f| f.verts.iter().all(|&v| m.verts[v].y < -0.1)).map(|f| {
            let n = f.uvs.len();
            (0..n).map(|i| (f.uvs[i], f.uvs[(i + 1) % n])).map(|(p, q)| f64::from(p[0] * q[1] - q[0] * p[1])).sum::<f64>().abs() * 0.5
        }).sum::<f64>()
    };
    let plain = area("bake(resolution=256, ao_rays=0)");
    let more = area("bake(resolution=256, ao_rays=0, focus=[\"screen\"], focus_scale=4)");
    assert!(more > plain * 9.0, "{plain} -> {more}");
    let plain = area("game_ready(target_tris=100, texture_size=256, lods=[1.0], name=\"a\")");
    let more = area("game_ready(target_tris=100, texture_size=256, lods=[1.0], name=\"a\", focus=\"screen\")");
    assert!(more > plain * 5.0, "{plain} -> {more}");
    for (named, star) in [("bake(resolution=256, ao_rays=0, focus=[\"screen\"], focus_scale=4)", "bake(resolution=256, ao_rays=0, focus=[\"scr*\"], focus_scale=4)"), ("game_ready(target_tris=100, texture_size=256, lods=[1.0], name=\"a\", focus=\"screen\")", "game_ready(target_tris=100, texture_size=256, lods=[1.0], name=\"a\", focus=\"*een\")")] {
        assert_eq!(area(named), area(star), "a star stands for any text");
    }
    assert!(fails("a = box(1,1,1)\nbake(focus=[\"b*\"])").contains("not one of the baked parts (a)"));
    assert!(fails("a = box(1,1,1)\nbake(focus=[\"b\"])").contains("not one of the baked parts (a)"));
    assert!(fails("a = box(1,1,1)\nbake(focus_scale=2)").contains("needs focus="));
    assert!(fails("a = box(1,1,1) | bake(256, focus=[\"a\"])").contains("statement"));
    assert!(fails("a = box(1,1,1)\nbake(focus=[\"a\"], atlas=false)").contains("atlas=false"));
}

#[test]
fn lettering_that_runs_off_its_face_is_reported() {
    assert!(notes("a = box(1,1,0.3) | text_decal(\"MARMOR\", size=0.25)").contains("runs off its face"));
    assert!(notes("a = box(1,1,0.3) | text_decal(\"MARMOR\", size=0.1, position=(0.4,0))").contains("runs off its face"));
    assert!(!notes("a = box(1,1,0.3) | text_decal(\"MARMOR\", size=0.08)").contains("runs off its face"));
}

#[test]
fn shade_does_not_leak_between_uv_islands() {
    // Two floor tiles side by side in the texture, 8 px apart: one in the open, one under a lid.
    let mut m = PolyMesh::new();
    let mut tile = |x: f64, z: f64, up: bool, uv: [f32; 4]| {
        let v = m.verts.len();
        let y = if up { 1.0 } else { -1.0 };
        m.verts.extend([(0.0, -y), (1.0, -y), (1.0, y), (0.0, y)].map(|(u, w)| Vec3::new(x + u, w, z)));
        m.add_face(vec![v, v + 1, v + 2, v + 3], 0, None);
        let [u0, v0, u1, v1] = uv;
        m.faces.last_mut().expect("tile").uvs = vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
    };
    let px = |v: f32| v / 2048.0;
    tile(0.0, 0.0, true, [px(8.0), px(8.0), px(200.0), px(900.0)]);
    tile(50.0, 0.0, true, [px(208.0), px(8.0), px(1000.0), px(900.0)]);
    tile(50.0, 0.01, false, [px(8.0), px(1000.0), px(1000.0), px(1900.0)]);
    let o = BakeOptions { resolution: 2048, samples: 1, uv: UvMode::Keep, ..BakeOptions::default() };
    let out = bake(&[&m], None, &[], &[], &o, &mut MaskCache::default()).expect("bake");
    let ao = out.material.maps.as_ref().and_then(|x| x.occlusion.clone()).expect("ao");
    let img = ao.image().expect("a decoded image");
    let row = 2048 - 450;
    assert!(img.get(600, row)[0] < 60, "under the lid");
    let darkest = (9..199).map(|x| img.get(x, row)[0]).min();
    assert_eq!(darkest, Some(255), "the open tile, up to its edge");
}

#[test]
fn see_through_surfaces_blend_farthest_first_at_every_pixel() {
    // The red pane leans back: at its left end it is in front of the small blue one, though its
    // middle is farther away.
    let s = run("red = box(4,0.01,1) | rot(0,0,30) | mat(\"r\", color=(1,0,0,0.5))\nblue = box(0.3,0.01,0.3, at=(-1.4,-0.5,0)) | mat(\"b\", color=(0,0,1,0.5))");
    let png = marmor_core::render::render_view_png_bytes(&s.merged_scene_mesh().expect("mesh"), 256, "front").expect("png");
    let img = marmor_core::image::decode_image(&png).expect("png");
    let y = 128 + 6;
    let c = (20..80).map(|x| img.get(x, y)).find(|c| c[2] < 200 && c[1] < 100).unwrap_or_else(|| panic!("{:?}", (20..80).map(|x| img.get(x, y)).collect::<Vec<_>>()));
    assert!(c[0] > c[2], "red is in front: {c:?}");
}

#[test]
fn crevices_and_ridges_follow_sculpted_relief() {
    // A groove and a ridge drawn on a smooth ball: neither has a sharp edge.
    let line = |y: f64| format!("[{}]", (0..9).map(|i| format!("({},{y},{})", -0.4 + 0.1 * f64::from(i), 1.0)).collect::<Vec<_>>().join(","));
    let s = run(&format!(
        "a = icosphere(1, subdivs=6) | sculpt([{}], brush=\"draw\", direction=\"subtract\", radius=0.12, strength=0.7) | sculpt([{}], brush=\"draw\", radius=0.12, strength=0.7)
         | mat(\"m\", color=(1,1,1)) | paint((0,0,0), mask=\"crevices\", width=0.12, amount=0.9) | paint((1,0,0), mask=\"ridges\", width=0.12, amount=0.9)\nbake(resolution=512)",
        line(-0.3),
        line(0.3)
    ));
    let m = s.get_part("a").unwrap();
    let img = maps(m).base_color.as_ref().unwrap();
    let on = |y: f64| {
        let y = y / (1.0f64 + y * y).sqrt();
        let z = (1.0 - y * y).sqrt();
        at(m, img, [0.0, y, z], [0.0, y, z])
    };
    let (groove, ridge, plain) = (on(-0.3), on(0.3), on(0.0));
    assert!(groove[0] < 60, "{groove:?}");
    assert!(ridge[0] > 200 && ridge[1] < 60, "{ridge:?}");
    assert!(plain[0] > 220 && plain[1] > 220, "{plain:?}");
}

#[test]
fn softness_sets_how_gradually_noise_fades() {
    // How many texels lie between the two colours, for a hard, the usual and a soft edge.
    let between = |soft: &str| {
        let s = run(&format!("a = box(4,4,0.1) | mat(\"m\", color=(0,0,0)) | paint((1,1,1), mask=\"noise\", amount=0.5, scale=0.8{soft})\nbake(resolution=512)"));
        let m = s.get_part("a").unwrap();
        let mut n = 0;
        for i in 0..60 {
            for k in 0..60 {
                let c = color(m, [-1.9 + 3.8 * i as f64 / 59.0, -1.9 + 3.8 * k as f64 / 59.0, 0.05], [0.0, 0.0, 1.0])[0];
                n += u32::from((60..200).contains(&c));
            }
        }
        n
    };
    let (hard, usual, soft) = (between(", softness=0"), between(""), between(", softness=0.5"));
    assert!(hard * 2 < usual && usual * 2 < soft, "{hard} {usual} {soft}");
    assert_eq!(usual, between(", softness=0.1375"), "the default edge");
    assert!(fails("a = box(1,1,1) | paint(\"#FFFFFF\", mask=\"up\", softness=0.5)").contains("softness= sets the edge of mask=\"noise\""));
}

#[test]
fn stretched_noise_runs_along_its_grain() {
    let s = run("a = box(4,4,0.1) | mat(\"m\", color=(0,0,0)) | paint((1,1,1), mask=\"noise\", amount=0.5, scale=0.15, stretch=(8,8,0))\nbake(resolution=1024)");
    let m = s.get_part("a").unwrap();
    let img = maps(m).base_color.as_ref().unwrap();
    // Changes between light and dark on the way along the grain and across it.
    let changes = |dy: f64| {
        let v: Vec<bool> = (0..120).map(|i| { let t = -1.2 + 0.02 * f64::from(i); at(m, img, [t, t * dy, 0.05], [0.0, 0.0, 1.0])[0] > 128 }).collect();
        v.windows(2).filter(|w| w[0] != w[1]).count()
    };
    let (along, across) = (changes(1.0), changes(-1.0));
    assert!(across > 8 && along * 3 < across, "{along} along, {across} across");
    assert!(fails("a = box(1,1,1) | paint(\"#FFFFFF\", mask=\"noise\", stretch=(0,0,0.5))").contains("along the grain"));
}

#[test]
fn one_paint_layer_takes_several_strokes() {
    let s = run("a = box(4,4,0.1) | mat(\"m\", color=(0,0,0)) | paint((1,1,1), stroke=[[(-1,-1,0.05),(1,-1,0.05)],[(-1,1,0.05),(1,1,0.05)],[(0,0,0.05)]], radius=0.2)\nbake(resolution=512)");
    let m = s.get_part("a").unwrap();
    let img = maps(m).base_color.as_ref().unwrap();
    let on = |x: f64, y: f64| at(m, img, [x, y, 0.05], [0.0, 0.0, 1.0])[0] > 128;
    assert!(on(0.5, -1.0) && on(0.5, 1.0) && on(0.0, 0.0));
    // The strokes are not joined to each other.
    assert!(!on(0.0, 0.5) && !on(1.0, 0.0) && !on(0.0, -0.5));
}

#[test]
fn what_hangs_over_a_surface_is_not_baked_onto_it() {
    // A red sleeve hangs 0.1 above a white bar: closer than the bake looks for the sculpt. The
    // sculpted sleeve reaches a little further than the simple one.
    let both = |end: f64, level: &str| {
        format!(
            "cyl(0.5, 4) | mat(\"m\", color=(1,1,1)) | add(revolve([(0.6,-0.5),(0.8,-0.5),(0.8,{end}),(0.6,{end}),(0.6,-0.5)], segs=32) | mat(\"m2\", color=(1,0,0)), material_mode=\"transfer\"){level}"
        )
    };
    let s = run(&format!("_high = {}\nlow = {} | bake(from=_high, resolution=1024, cage=0.5)", both(0.53, " | triangulate()"), both(0.5, "")));
    let m = s.get_part("low").unwrap();
    let c = |x: f64, z: f64| at(m, maps(m).base_color.as_ref().unwrap(), [x, 0.0, z], [1.0, 0.0, 0.0]);
    assert!(c(0.8, 0.2)[1] < 40, "the sleeve is red: {:?}", c(0.8, 0.2));
    for z in [-0.3, 0.2, 0.45, 0.515, 0.6, 1.5] {
        assert!(c(0.5, z)[1] > 200, "the bar is white at {z}: {:?}", c(0.5, z));
    }
}

#[test]
fn a_snapped_stroke_lies_on_the_surface() {
    // The straight line between the two ends runs well inside the ball.
    let ball = |more: &str| run(&format!("a = sphere(1) | subsurf(1) | mat(\"m\", color=(0,0,0)) | paint((1,1,1), stroke=[(1.2,0,0),(0,0,1.2)], radius=0.1{more})\nbake(resolution=512)"));
    let on = |s: &Scene, d: [f64; 3]| {
        let m = s.get_part("a").unwrap();
        let k = 0.5f64.sqrt();
        let p = if d[0] * d[2] != 0.0 { [k, 0.0, k] } else { d };
        at(m, maps(m).base_color.as_ref().unwrap(), p, p)[0] > 128
    };
    let (plain, snapped) = (ball(""), ball(", snap=true"));
    assert!(!on(&plain, [1.0, 0.0, 1.0]) && !on(&plain, [1.0, 0.0, 0.0]));
    assert!(on(&snapped, [1.0, 0.0, 1.0]) && on(&snapped, [1.0, 0.0, 0.0]) && on(&snapped, [0.0, 0.0, 1.0]));
    assert!(!on(&snapped, [0.0, 1.0, 0.0]) && !on(&snapped, [-1.0, 0.0, 0.0]));
    assert!(fails("a = box(1,1,1) | paint(\"#FFFFFF\", snap=true)").contains("stroke="));
}

#[test]
fn a_stroke_that_misses_the_surface_is_a_warning() {
    let told = |code: &str| notes(&format!("head = sphere(1, segs=32) | mat(color=\"#808080\") | paint(\"#AAAAAA\", mask=\"noise\") | {code}"));
    let under = "paint(\"#FF0000\", stroke=[(0.9,0,0.2), (0.8,0.4,0), (0,0.9,0)], radius=0.1";
    let text = told(&format!("{under})"));
    assert!(text.contains("part 'head', layer 2: ") && text.contains("% of the stroke's points") && text.contains("radius 0.1") && text.contains("snap=true"), "{text}");
    let over = told("paint(\"#FF0000\", stroke=[(2,0,0), (2,1,0)], radius=0.1)");
    assert!(over.contains("the stroke does not reach the surface: it passes 1 away"), "{over}");
    // Laid on the surface, wide enough, off it only at one end, or on its way to another part.
    for ok in [format!("{under}, snap=true)"), under.replace("radius=0.1", "radius=0.9)"), "paint(\"#FF0000\", stroke=[(1,0,0), (0.924,0,0.383), (0.707,0,0.707), (0.75,0,0.9)], radius=0.1)".into(), "paint(\"#FF0000\", stroke=[(0,0,1), (0.383,0,0.924), (3,0,1), (6,0,1)], radius=0.1)".into()] {
        let text = told(&ok);
        assert!(!text.contains("of the stroke's points"), "{ok}: {text}");
    }
    // Half of the paint shows up to the middle of the soft edge.
    for (d, falloff, miss) in [(0.08, 0.2, false), (0.095, 0.2, true), (0.045, 1.0, false), (0.06, 1.0, true)] {
        let text = notes(&format!("a = box(2) | paint(\"#FF0000\", stroke=[(-0.5, {0}, 0), (0.5, {0}, 0)], radius=0.1, falloff={falloff})", d - 1.0));
        assert_eq!(text.contains("of the stroke's points"), miss, "{d} deep, falloff {falloff}: {text}");
    }
}

#[test]
fn strokes_at_several_depths_are_judged_together() {
    // Rows of short strokes along the front of a wall, each so deep in it, and one on its back.
    let rows = |depths: &[f64], columns: usize| {
        let stroke = |x: f64, y: f64| format!("[({x},{y},0),({},{y},0)]", x + 0.15);
        let front = (0..columns).flat_map(|i| depths.iter().map(move |d| stroke(-1.8 + 0.3 * i as f64, d - 0.5)));
        format!("paint(\"#C00000\", radius=0.05, stroke=[{}])", front.chain([stroke(0.0, 0.5)]).collect::<Vec<_>>().join(","))
    };
    let told = |paint: &str| notes(&format!("wall = box(4,1,1) | mat(color=\"#808080\") | {paint}"));
    for columns in [7, 10, 11, 12] {
        // One stroke of each column lies on the surface and shows, however deep the others are.
        let text = told(&rows(&[-0.24, -0.12, 0.0, 0.12, 0.24, 0.36], columns));
        assert!(!text.contains("stroke's points"), "{columns}: {text}");
        // Without it nothing shows at the front, whatever the number of strokes.
        let text = told(&rows(&[-0.24, -0.12, 0.12, 0.2, 0.24, 0.36], columns));
        assert!(text.contains("% of the stroke's points"), "{columns}: {text}");
    }
    // Several layers of one part make one warning.
    let (deep, shown) = (rows(&[0.2], 12), rows(&[0.0], 12));
    let text = told(&format!("{deep} | {shown} | {deep}"));
    assert!(text.contains("layer 1: ") && text.contains("; layer 3: ") && !text.contains("layer 2: ") && text.matches("snap=true").count() == 1, "{text}");
}

#[test]
fn a_picture_on_a_sheet_follows_its_own_uvs() {
    let grid = "[[(-1,-1,0),(0,-1,0.2),(1,-1,0)],[(-1,0,0),(0,0,0.4),(1,0,0)],[(-1,1,0),(0,1,0.2),(1,1,0)]]";
    let s = run(&format!("a = sheet({grid}, t=0.05, uv=true)"));
    let m = s.get_part("a").unwrap();
    // Across the sheet is U and along it is V, corner to corner of the picture.
    let front: Vec<usize> = (0..m.faces.len()).filter(|&f| m.face_normal(f).z > 0.5).collect();
    assert_eq!(front.len(), 4);
    for f in front {
        for (v, uv) in m.faces[f].verts.iter().zip(&m.faces[f].uvs) {
            let p = m.verts[*v];
            assert!((f64::from(uv[0]) - (p.x + 1.0) / 2.0).abs() < 0.06 && (f64::from(uv[1]) - (p.y + 1.0) / 2.0).abs() < 0.06, "{p:?} {uv:?}");
        }
    }
    assert!(fails("a = sphere(1, calc_uvs=false) | paint(\"#FFFFFF\", pattern=\"grid\", mapping=\"uv\")").contains("UV"));
}

#[test]
fn a_pattern_along_a_tube_has_one_size_round_and_along() {
    use marmor_core::paint::{along, PatternKind};
    // 0.628 round and 4 along: the map of the side is as wide as it is high.
    let s = run("a = cyl(0.1, 4, 48)");
    let m = s.get_part("a").expect("a");
    let side: Vec<usize> = (0..m.faces.len()).filter(|&f| m.face_normal(f).z.abs() < 0.5).collect();
    let (u, tall) = along(m, Some(&side), PatternKind::Checker, 0.05, 0.0).expect("UVs");
    let high = side.iter().flat_map(|&f| m.faces[f].uvs.iter().map(|q| f64::from(q[1]))).fold([9.0f64, -9.0], |b, v| [b[0].fmin(v), b[1].fmax(v)]);
    let (round, long) = (u * 2.0 * std::f64::consts::PI * 0.1, u * tall * 4.0 / (high[1] - high[0]));
    assert!((round - 0.05).abs() < 0.005 && (long - 0.05).abs() < 0.001, "{round} {long}");
    assert!((1.0 / u).fract().fmin(1.0 - (1.0 / u).fract()) < 1e-6, "{} repeats do not close", 1.0 / u);
    // The same by hand, and in one word.
    let part = |how: &str| run(&format!("a = cyl(0.1, 4, 48) | mat(color=\"#FFFFFF\") | paint(\"#000000\", pattern=\"checker\", {how}, faces=\"side\")\nbake(resolution=256)"));
    let img = |s: &Scene| maps(s.get_part("a").expect("a")).base_color.as_ref().expect("a picture").image().expect("decoded").rgba.clone();
    let (a, b) = (img(&part("mapping=\"along\", scale=0.05")), img(&part(&format!("mapping=\"uv\", scale=({u}, {})", u * tall))));
    assert!(a == b && a.chunks(4).any(|p| p[0] < 40) && a.chunks(4).any(|p| p[0] > 200));
    assert_eq!(img(&part("mapping=\"uv\", scale=0.05")), img(&part("mapping=\"uv\", scale=(0.05, 0.05)")));
    for (code, say) in [
        ("a = box(1,1,1) | paint(\"#000000\", pattern=\"dots\", scale=(0.1, 0.2))", "mapping=\"uv\""),
        ("a = box(1,1,1,calc_uvs=false) | paint(\"#000000\", pattern=\"dots\", scale=0.1, mapping=\"along\")", "sheet(uv=true) bring some"),
        ("a = box(1,1,1) | paint(\"#000000\", pattern=\"dots\", scale=0.1, mapping=\"round\")", "\"along\""),
    ] {
        let e = fails(code);
        assert!(e.contains(say), "{e}");
    }
}

const DUSTY: &str = "v = sphere(1, 24, rings=12) | mat(\"tint\", color=\"#1F2D33\", roughness=0.06, alpha=0.72) | paint(\"#A08060\", roughness=0.8, opacity=0.9, stroke=[(0,-1,0.1),(0,-1,-0.1)], radius=0.5)\n\
    w = sphere(1, 24, rings=12) | move(4,0,0) | mat(\"clean\", color=\"#1F2D33\", roughness=0.05, transmission=0.4, alpha=0.62)\n\
    k = box(3, 3, 0.4, at=(0,0,-3)) | mat(\"base\", color=\"#808080\") | paint(\"#224488\", mask=\"noise\", scale=0.5)\n";

#[test]
fn glass_shows_the_paint_that_lies_on_it() {
    let s = run(&format!("{DUSTY}bake(resolution=512)"));
    let (v, w) = (s.get_part("v").expect("v"), s.get_part("w").expect("w"));
    let m = &v.materials[v.faces[0].mat_id as usize];
    let x = m.maps.as_deref().expect("pictures");
    assert_eq!((x.alpha, m.name.as_str(), m.transmission), (marmor_core::texture::AlphaMode::Blend, "atlas_glass", 0.0));
    let img = |k: &Option<Arc<Texture>>| Arc::clone(k.as_ref().expect("an image"));
    let color = img(&x.base_color);
    // 0.72 where nothing lies on it, and 1 - 0.28 * 0.1 under the dust, in the colour of the dust.
    let (dust, bare) = (at(v, &color, [0.0, -1.0, 0.0], [0.0, -1.0, 0.0]), at(v, &color, [0.0, 1.0, 0.0], [0.0, 1.0, 0.0]));
    assert!(near(dust, [0x97, 0x79, 0x5C, 248], 6) && near(bare, [0x1F, 0x2D, 0x33, 184], 2), "{dust:?} {bare:?}");
    let rough = img(&x.metallic_roughness);
    let (a, b) = (at(v, &rough, [0.0, -1.0, 0.0], [0.0, -1.0, 0.0])[1], at(v, &rough, [0.0, 1.0, 0.0], [0.0, 1.0, 0.0])[1]);
    assert!(a.abs_diff(185) < 6 && b.abs_diff(15) < 3, "{a} {b}");
    // Glass without paint is what it was, to the last byte.
    let plain = run("w = sphere(1, 24, rings=12) | move(4,0,0) | mat(\"clean\", color=\"#1F2D33\", roughness=0.05, transmission=0.4, alpha=0.62)");
    let plain = plain.get_part("w").expect("w");
    assert!(w.materials.iter().any(|m| *m == plain.materials[0]) && w.faces.iter().zip(&plain.faces).all(|(a, b)| a.uvs == b.uvs));
    // The file blends it, and an engine's folder has the opacity beside the colour.
    let glb = String::from_utf8_lossy(&s.export_scene_glb_bytes(true).expect("a .glb")).into_owned();
    assert_eq!(glb.matches("\"alphaMode\":\"BLEND\"").count(), 2);
    for p in ["unity", "unreal", "godot", "three"] {
        let files = s.texture_files(marmor_core::texture::Profile::parse(p).expect(p));
        let f = files.iter().find(|f| f.0 == "atlas_glass_BaseColor.png").unwrap_or_else(|| panic!("{p}: {:?}", files.iter().map(|f| &f.0).collect::<Vec<_>>()));
        assert_eq!(f.1, color.bytes);
    }
    let text = notes(&format!("{DUSTY}bake(resolution=512)"));
    assert!(text.contains("paint on 288 see-through face(s) -> 512x512 px with its opacity, 288 see-through face(s) keep their material"), "{text}");
}

#[test]
fn glass_lets_no_light_through_its_paint() {
    let pane = "box(1, 0.02, 1) | mat(\"pane\", color=\"#FFFFFF\", roughness=0.02, transmission=0.9, ior=1.4)";
    let s = run(&format!("a = {pane} | paint(\"#806040\", stroke=[(0,-0.01,0)], radius=0.3) | bake(256)"));
    let a = s.get_part("a").expect("a");
    let (m, x) = (&a.materials[0], maps(a));
    let (clear, color) = (x.transmission_map.as_ref().expect("a map"), x.base_color.as_ref().expect("a picture"));
    assert_eq!((a.materials.len(), m.transmission, m.ior, m.name.as_str()), (1, 0.9, 1.4, "baked"));
    let front = |t: &Texture, x: f64| at(a, t, [x, -0.01, 0.0], [0.0, -1.0, 0.0]);
    assert!(front(clear, 0.0)[0] < 3 && front(clear, 0.45)[0] > 252 && near(front(color, 0.0), [0x80, 0x60, 0x40, 255], 3));
    // It comes back from a .glb.
    let mut back = Scene::new();
    back.insert_asset("a.glb", s.export_scene_glb_bytes(true).expect("a .glb"));
    let o = eval_pipe(&mut back, "a = load(\"a.glb\")").expect("it loads");
    assert!(o.ok, "{}", o.text);
    assert_eq!(maps(back.get_part("a").expect("a")).transmission_map.as_ref().map(|t| &t.bytes), Some(&clear.bytes));
    // USD has no transmission: there the image is less opaque where light passes, down to a tenth.
    let files = s.usd_files("textures").expect("USD");
    let alphas = |t: &Texture| t.image().map(|i| i.rgba.chunks(4).map(|p| p[3]).collect::<Vec<u8>>());
    let picture = files.textures.iter().filter_map(|f| alphas(&f.1)).find(|a| a.iter().any(|v| *v < 255)).expect("a picture with opacity");
    assert_eq!((picture.iter().min(), picture.iter().max()), (Some(&26), Some(&255)));
    // A film over the glass tints it, and hides nothing.
    let s = run(&format!("a = {pane} | paint(\"#FF8800\", blend=\"multiply\") | bake(64)"));
    let x = maps(s.get_part("a").expect("a")).clone();
    let first = |t: &Option<Arc<Texture>>| t.as_ref().expect("an image").image().expect("decoded").rgba[..4].to_vec();
    assert_eq!((first(&x.transmission_map)[0], first(&x.base_color)), (255, vec![255, 0x88, 0, 255]));
    // Dirt that a ready-made glass is asked for.
    assert!(run("a = box(1,1,1) | smart_mat(\"glass\")").get_part("a").expect("a").materials.iter().all(|m| m.paint.is_none()));
    let s = run("a = box(1,1,1) | smart_mat(\"glass\", dust=0.6) | bake(64)");
    assert!(maps(s.get_part("a").expect("a")).transmission_map.is_some());
}

#[test]
fn glass_of_a_game_asset_keeps_its_paint_on_one_mesh() {
    let code = "body = box(2, 2, 1) | bevel(all, 0.05, 2) | mat(\"m\", color=\"#607040\")\nhelmet_shell = sphere(0.6, 24, rings=12) | move(0, 0, 1.2) | mat(\"h\", color=\"#DDDDDD\")\n\
        helmet_visor = box(0.8, 0.02, 0.5, at=(0, -0.7, 1.2)) | mat(\"visor\", color=\"#223344\", alpha=0.5) | dust(0.6, direction=(0,-1,0))\n\
        game_ready(target_tris=600, texture_size=128, lods=[1.0, 0.4], name=\"hero\", collision=\"none\", ao_rays=4, groups=[(\"helmet\", [\"helmet_*\"], 256)])";
    let (s, text) = (run(code), notes(code));
    let v = s.get_part("helmet_visor").expect("the visor");
    let x = maps(v);
    assert_eq!((v.materials[0].name.as_str(), x.alpha), ("hero_helmet_glass", marmor_core::texture::AlphaMode::Blend));
    let alphas: Vec<u8> = x.base_color.as_ref().expect("a picture").image().expect("decoded").rgba.chunks(4).map(|p| p[3]).collect();
    assert!(alphas.iter().all(|a| *a >= 127) && alphas.iter().any(|a| *a > 200), "{:?}", alphas.iter().max());
    assert!(text.contains("paint on see-through parts, with its opacity: 128x128 px for helmet_visor"), "{text}");
    // Cards share their picture: the paint stays off, and the log says so.
    let text = notes("c = grid(1, 1, nx=1, ny=1) | array(3, (2,0,0)) | mat(\"strands\", color=\"#553311\", alpha_mode=\"mask\") | paint(\"#FFFFFF\")\nb = box(1,1,1) | move(0,0,3)\nbake(resolution=64)");
    assert!(text.contains("the paint on c is not shown"), "{text}");
}

#[test]
fn a_collision_shape_of_many_parts_keeps_to_its_budget() {
    let parts: String = (0..12).map(|i| format!("p{i} = cyl(0.2, 1, 32) | move({}, {}, 0) | mat(\"m\")\n", (i % 4) as f64 * 0.5, (i / 4) as f64 * 4.0)).collect();
    let tris = |more: &str| {
        let s = run(&format!("{parts}game_ready(target_tris=1500, texture_size=64, lods=[1.0], ao_rays=0, collision=\"convex_parts\"{more})"));
        let m = s.get_part("asset_collision").expect("a shape");
        (m.faces.len(), marmor_core::shell_contact::shells(m).1, m.signed_volume())
    };
    let (all, few, one) = (tris(""), tris(", collision_tris=90"), tris(", collision_tris=30"));
    assert_eq!((all.1, few.1, one.1), (12, 3, 1), "{all:?} {few:?} {one:?}");
    // The three rows stay apart, so the shapes hold little more than the parts and the gaps in a row.
    assert!(all.0 > 600 && few.0 <= 90 && one.0 <= 30 && few.2 < all.2 * 1.9, "{all:?} {few:?} {one:?}");
}

#[test]
fn a_joined_part_that_loses_its_paint_says_so() {
    let tube = "t = cyl(0.1, 2, 24) | mat(\"m\") | paint(\"#000000\", pattern=\"weave\", mapping=\"along\", scale=0.05)\n";
    let lost = "add(..., material_mode=\"transfer\") keeps it";
    assert!(notes(&format!("{tube}a = box(1, 1, 0.2) | add(t)")).contains(lost));
    assert!(!notes(&format!("{tube}a = box(1, 1, 0.2) | add(t, material_mode=\"transfer\")")).contains(lost));
    assert!(!notes(&format!("{tube}a = t | add(box(1, 1, 0.2))")).contains(lost));
}

/// A groove belongs into the textures: the levels are made from the same block without it.
#[test]
fn a_calm_part_stands_in_for_a_cracked_one() {
    let code = |stand: &str| {
        format!(
            "slab = box(2, 1, 0.4) | cut(box(0.1, 3, 0.4), at=(0.3, 0, 0.3)) | mat(\"stone\", color=\"#808080\")\nplain = box(2, 1, 0.4)\n\
             game_ready(target_tris=200, texture_size=128, lods=[1.0, 0.5], name=\"s\", stand_in=[{stand}])"
        )
    };
    let s = run(&code("(\"slab\", \"plain\")"));
    let names = s.part_names();
    assert!(!names.iter().any(|n| n == "plain" || n == "slab"), "{names:?}");
    for l in ["s_LOD0", "s_LOD1"] {
        let m = s.get_part(l).unwrap_or_else(|e| panic!("{l}: {e}"));
        assert!(m.verts.iter().all(|v| v.z.abs() > 0.19), "{l} follows the groove");
        assert!(m.materials[0].maps.as_ref().is_some_and(|t| t.has_textures()), "{l} wears the bake");
    }
    let wrong = |stand: &str| fails(&code(stand));
    assert!(wrong("(\"slat\", \"plain\")").contains("'slat' is not one of the baked parts"));
    assert!(wrong("\"slab\"").contains("stand_in is a list"));
}

/// Bolts and a handle on a door become one mesh with it, what is bolted to the frame becomes part of
/// the frame, and a lever that turns on the handle now hangs on the door.
#[test]
fn parts_on_fixed_joints_join_what_carries_them() {
    let code = |more: &str| format!("frame = box(2,0.4,2,at=(0,0,1)) | mat(\"steel\", color=\"#808080\")\nsign = box(0.4,0.05,0.2,at=(0,0.3,1.5)) | mat(\"steel\") | joint(\"frame\", \"fixed\")\ndoor = box(0.9,0.1,1.8,at=(0,-0.4,1)) | mat(\"steel\") | joint(\"frame\", \"revolute\", axis=\"z\", pivot=(0.45,-0.4,1))\nhandle = box(0.1,0.1,0.3,at=(-0.3,-0.55,1)) | mat(\"steel\") | joint(\"door\", \"fixed\")\nbolt = box(0.05,0.05,0.05,at=(-0.3,-0.65,1.1)) | mat(\"steel\") | joint(\"handle\", \"fixed\")\nlever = box(0.3,0.05,0.05,at=(-0.2,-0.7,0.9)) | mat(\"steel\") | joint(\"handle\", \"continuous\", axis=\"y\", pivot=(-0.3,-0.7,0.9))\ngame_ready(target_tris=400, texture_size=128, samples=1, lods=[1,0.5], collision=\"none\", name=\"gate\"{more})");
    let s = run(&code(", join_fixed=true"));
    let mut names = s.part_names();
    names.sort();
    assert_eq!(names, ["door", "door_LOD1", "gate_LOD0", "gate_LOD1", "lever", "lever_LOD1"]);
    let rig = |n: &str| s.part_rig(n).unwrap_or_else(|| panic!("no rig on {n}"));
    assert_eq!(rig("lever").parent.as_deref(), Some("door"));
    let part = |n: &str| s.get_part(n).unwrap_or_else(|e| panic!("{n}: {e}")).aabb();
    for l in ["door", "door_LOD1"] {
        assert!((part(l).min.y + 0.675).abs() < 0.03 && (part(l).max.z - 1.9).abs() < 0.03, "{l}: {:?}", part(l));
    }
    assert!((part("gate_LOD0").max.y - 0.325).abs() < 0.01, "the sign stands still with the frame");
    let log = s.observe(0.0, None).text;
    assert!(log.contains("2 part(s) on a fixed joint joined"), "{log}");
    // Without the switch they stay apart, and the log says what that costs.
    let s = run(&code(""));
    assert!(s.get_part("bolt").is_ok() && s.get_part("sign").is_ok());
    let log = s.observe(0.0, None).text;
    assert!(log.contains("2 of them only hang on another one"), "{log}");
}
