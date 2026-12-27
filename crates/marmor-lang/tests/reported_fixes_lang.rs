//! Faults found while writing the topic skills: holes above each other in `extrude2d`, long lists
//! of cutting tools, joining beside a cavity, rims on leaning walls, grooves over a rounded rim,
//! game assets made of holed and bevelled parts, and `axis=` values that were ignored.

use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn scene(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n{e}"));
    assert!(obs.ok, "{}", obs.text);
    s
}

fn error(src: &str) -> String {
    match eval_script(&mut Scene::new(), Dialect::Pipe, src) {
        Ok(obs) if obs.ok => panic!("accepted: {src}"),
        Ok(obs) => obs.text,
        Err(e) => e,
    }
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).unwrap_or_else(|_| panic!("no part {name}"))
}

/// A closed solid that does not pass through itself: its volume and genus.
fn solid(name: &str, m: &PolyMesh) -> (f64, i64) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid() && inv.boundary_edges == 0, "{name}: {inv:?}");
    assert!(!has_self_intersections(m), "{name} passes through itself");
    (inv.volume, inv.genus)
}

#[test]
fn holes_above_each_other_are_joined_in_order() {
    let s = scene(
        "two = extrude2d([(-20,-22),(20,-22),(20,22),(-20,22)], -1.5, 1.5, holes=[[(-8,-15),(8,-15),(0,-4)],[(-8,4),(8,4),(0,15)]])\n\
         many = extrude2d([(0,0),(80,0),(80,80),(0,80)], 0, 2, holes=[[(10*x+4,10*y+4),(10*x+6,10*y+4),(10*x+6,10*y+6),(10*x+4,10*y+6)] for x in range(8) for y in range(8)])",
    );
    let (volume, genus) = solid("two", part(&s, "two"));
    assert_eq!(genus, 2);
    assert!((volume - 3.0 * (40.0 * 44.0 - 2.0 * 88.0)).abs() < 1e-2, "{volume}");
    let (volume, genus) = solid("many", part(&s, "many"));
    assert_eq!(genus, 64);
    assert!((volume - 2.0 * (6400.0 - 64.0 * 4.0)).abs() < 1e-1, "{volume}");
}

#[test]
fn a_long_list_of_tools_cuts_what_single_cuts_would() {
    let s = scene("p = box(200,200,3) | cut(cyl(3,10,segs=6), at=[(20*x-90, 20*y-90, 0) for x in range(10) for y in range(10)])");
    let (volume, genus) = solid("p", part(&s, "p"));
    assert_eq!(genus, 100);
    let hexagon = 1.5 * 3.0f64.sqrt() * 9.0;
    assert!((volume / (3.0 * (40_000.0 - 100.0 * hexagon)) - 1.0).abs() < 1e-5, "{volume}");
}

#[test]
fn a_closed_cavity_is_no_material_to_overlap_with() {
    let s = scene(
        "s = box(4,2,2) | cut(box(3,1,1))\n\
         b = s | add(box(1,1,3,at=(1,0,0)) | join(box(1,1,3,at=(-1,0,0))))",
    );
    let (volume, _) = solid("b", part(&s, "b"));
    // The posts (1 x 1 x 3) fill 2 of the 3 of the cavity and stand out by 0.5 at each end.
    assert!((volume - (16.0 - 3.0 + 2.0 + 2.0)).abs() < 1e-3, "{volume}");
}

#[test]
fn a_rim_on_leaning_walls_is_bevelled() {
    let s = scene(
        "sharp = loft([(0,[(-1,-1),(1,-1),(1,1),(-1,1)]),(1,[(-0.95,-0.95),(0.95,-0.95),(0.95,0.95),(-0.95,0.95)])])\n\
         round = sharp | bevel(top_rim, 0.1, 2)",
    );
    let (before, _) = solid("sharp", part(&s, "sharp"));
    let (after, _) = solid("round", part(&s, "round"));
    assert!(after < before - 0.01, "the bevel took nothing away: {before} -> {after}");
    assert!((part(&s, "round").aabb().max.z - 1.0).abs() < 1e-5);
}

#[test]
fn a_groove_runs_straight_out_over_a_rounded_rim() {
    // Straight out over a rim no larger than the groove; a larger rounding is followed down, which
    // takes a little more.
    for (rim, depth, most) in [(0.01, 0.012, 1.0), (0.01, 0.005, 1.0), (0.03, 0.012, 1.05)] {
        let s = scene(&format!(
            "a = box(2.4,1.6,0.08) | bevel(top_rim,{rim},2)\n\
             b = a | groove([(-0.05,-0.9),(-0.05,0.9)], 0.012, {depth}, profile=\"square\")"
        ));
        let (before, _) = solid("a", part(&s, "a"));
        let (after, genus) = solid("b", part(&s, "b"));
        assert_eq!(genus, 0, "rim {rim}, depth {depth}: a skin is left over the groove");
        let taken = (before - after) / (0.012 * depth * 1.6);
        assert!(taken > 0.93 && taken <= most, "rim {rim}, depth {depth}: {taken} of the groove");
    }
    let s = scene("a = box(2.4,1.6,0.08) | bevel(top_rim,0.01,2) | groove([[(-0.05,-0.9),(-0.05,0.9)],[(-0.1,-0.2),(1.3,-0.2)]], 0.012, 0.012, profile=\"square\")");
    assert_eq!(solid("crossing", part(&s, "a")).1, 0);
}

#[test]
fn game_assets_of_holed_and_bevelled_parts_stay_closed() {
    let s = scene(
        "units(\"cm\")\n\
         def pin(r, w) = cyl(r, w, segs=24) | rotate(0, 90, 0)\n\
         foot = pin(2.7, 4) | add(box(3.6, 4.6, 6) | move(0, 0, -3.4)) | cut(pin(1.3, 14)) | add(box(9, 22, 2.4) | bevel(vertical, 2.5, 3) | move(0, -5, -6.8)) | bevel(sharp, 0.2, 1)\n\
         game_ready(target_tris=2000, texture_size=64, ao_rays=4, collision=\"none\", name=\"f\")",
    );
    for level in ["f_LOD0", "f_LOD1", "f_LOD2"] {
        let inv = MeshInvariants::compute(part(&s, level));
        assert!(inv.non_manifold_edges == 0 && inv.boundary_edges == 0, "{level}: {inv:?}");
        assert!(!has_self_intersections(part(&s, level)), "{level} passes through itself");
    }
}

#[test]
fn an_axis_is_a_letter_or_an_error() {
    for call in ["cyl(1,2,axis=\"w\")", "cone(1,2,axis=\"up\")", "pipe(2,1,0.5,axis=\"xy\")", "box(1,1,1) | deform(\"twist\",30,axis=\"q\")"] {
        let e = error(&format!("a = {call}"));
        assert!(e.contains("axis"), "{call}: {e}");
    }
    let s = scene("a = cyl(1,4,axis=\"x\")\nb = cyl(1,4,axis=\"Y\")");
    assert!((part(&s, "a").aabb().max.x - 2.0).abs() < 1e-5);
    assert!((part(&s, "b").aabb().max.y - 2.0).abs() < 1e-5);
}

/// Among many bevels the warning says which part it is about.
#[test]
fn the_bevel_warning_names_its_part() {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, "def pad(w) = box(1, 1, 0.2) | bevel(all, w)\nok = pad(0.02)\nboot_sole = pad(0.8)").expect("a scene");
    let clamped: Vec<&String> = obs.warnings.iter().filter(|w| w.contains("clamped to")).collect();
    assert_eq!(clamped.len(), 1, "{:?}", obs.warnings);
    assert!(clamped[0].contains("part 'boot_sole'"), "{clamped:?}");
}

/// A generated character calls its macros some thousands of times; a script that runs away stops.
#[test]
fn a_long_script_may_call_thousands_of_macros() {
    let lines: String = (0..3000).map(|i| format!("x{} = twice({i})\n", i % 7)).collect();
    let s = scene(&format!("def twice(a) = a * 2\n{lines}b = box(x3, 1, 1)"));
    let wide = part(&s, "b").aabb().size().x;
    assert!((wide - 2.0 * f64::from((0..3000).filter(|i| i % 7 == 3).max().expect("one"))).abs() < 1e-9, "{wide}");
    let macros: String = (1..7).map(|i| format!("def m{i}(a) = m{0}(a) + m{0}(a) + m{0}(a) + m{0}(a) + m{0}(a)\n", i - 1)).collect();
    let text = error(&format!("def m0(a) = a\n{macros}b = box(m6(1), 1, 1)"));
    assert!(text.contains("total macro calls exceed limit"), "{text}");
}

/// A bright lamp has its colour in a preview, not white.
#[test]
fn a_glowing_part_keeps_its_colour_in_a_preview() {
    let s = scene("lamp = box(1, 1, 1) | mat(\"lamp\", color=(1, 0.3, 0.1), emissive=(1, 0.3, 0.1), emissive_strength=6)");
    let png = marmor_core::render::render_view_png_bytes(part(&s, "lamp"), 128, "front").expect("a picture");
    let pic = marmor_core::image::decode_image(&png).expect("a picture");
    let at = (pic.width as usize * (pic.height as usize / 2) + pic.width as usize / 2) * 4;
    let [r, g, b] = [pic.rgba[at], pic.rgba[at + 1], pic.rgba[at + 2]];
    assert!(r > 240 && g < 200 && b < 160 && g > b, "{:?}", [r, g, b]);
}
