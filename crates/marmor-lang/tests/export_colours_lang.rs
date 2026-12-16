//! Materials and colours in `.3mf` and `.step` exports from a script (as `marmor eval --scene
//! --out`): 3MF `<basematerials>` with each material's name and display colour, the object's
//! default material and `p1` on triangles of other materials; STEP AP214 `STYLED_ITEM`s with
//! `COLOUR_RGB` on the solid (one material) or on each face (several), gathered in a
//! `MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION`. Parts without a material are
//! written as before. Inputs include grid-exact boxes and coplanar faces with different
//! materials (a flat top split in two).

use marmor_lang::{eval_script, Dialect};
use marmor_core::Scene;
use std::collections::HashSet;

fn scene(src: &str) -> Scene {
    let mut s = Scene::new();
    let o = eval_script(&mut s, Dialect::Pipe, src).expect("script");
    assert!(o.ok, "{}", o.text);
    s
}

/// The 3MF model XML (stored ZIP entries: searchable verbatim).
fn model_xml(bytes: &[u8]) -> String {
    let t = String::from_utf8_lossy(bytes).into_owned();
    let a = t.find("<model").expect("model");
    let b = t.find("</model>").expect("end of model") + 8;
    t[a..b].to_string()
}

/// Every `#n` used in the STEP DATA section is defined, and ids are unique.
fn step_refs_resolve(step: &str) {
    let mut defined = HashSet::new();
    for line in step.lines().filter(|l| l.starts_with('#')) {
        let id: usize = line[1..line.find('=').expect("=")].parse().expect("id");
        assert!(defined.insert(id), "#{id} defined twice");
    }
    for line in step.lines().filter(|l| l.starts_with('#')) {
        let body = &line[line.find('=').expect("=")..];
        for part in body.split('#').skip(1) {
            let n: String = part.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(id) = n.parse::<usize>() {
                assert!(defined.contains(&id), "#{id} used but not defined: {line}");
            }
        }
    }
}

const SRC: &str = r#"
red = box(2, 2, 2) | mat("red", color=(1, 0, 0))
two = box(2, 2, 2, at=(4, 0, 0)) | subdivide(1) | mat("steel", color=(0.5, 0.5, 0.5)) | mat("paint", color=(0, 0.25, 1, 0.5), faces="z > 0.9 and x > 4")
plain = box(1, 1, 1, at=(8, 0, 0))
"#;

#[test]
fn threemf_carries_materials_per_object_and_triangle() {
    let s = scene(SRC);
    let x = model_xml(&s.export_scene_bytes("3mf").expect("3mf"));
    // red: one group, one material, no p1.
    assert!(x.contains(r##"<base name="red" displaycolor="#FF0000FF"/>"##), "{x}");
    assert!(x.contains(r##"<base name="steel" displaycolor="#808080FF"/>"##), "{x}");
    assert!(x.contains(r##"<base name="paint" displaycolor="#0040FF80"/>"##), "{x}");
    let obj = |name: &str| -> String {
        let a = x.find(&format!(r#"name="{name}""#)).expect("object");
        let b = a + x[a..].find("</object>").expect("end");
        x[a..b].to_string()
    };
    let red = obj("red");
    assert!(red.contains(r#"pindex="0""#) && !red.contains("p1="), "{red}");
    // two: the painted half of the top (2 of the 4 top quads = 4 triangles) carries p1 = paint.
    let two = obj("two");
    assert!(two.contains(r#"pindex="0""#), "{two}");
    assert_eq!(two.matches(r#" p1="1""#).count(), 4, "{two}");
    // The triangle names the group too (lib3mf applies p1 only with a triangle pid).
    let gid: String = two[two.find(" pid=\"").expect("pid") + 6..].chars().take_while(char::is_ascii_digit).collect();
    assert_eq!(two.matches(&format!(r#" pid="{gid}" p1="1""#)).count(), 4, "{two}");
    // plain: no material group, no pid.
    let plain = obj("plain");
    assert!(!plain.contains("pid="), "{plain}");
    assert_eq!(x.matches("<basematerials").count(), 2);
    // Every pid names a basematerials group defined before it.
    for (i, _) in x.match_indices(" pid=\"") {
        let id: String = x[i + 6..].chars().take_while(char::is_ascii_digit).collect();
        assert!(x[..i].contains(&format!(r#"<basematerials id="{id}">"#)), "pid {id}");
    }
}

#[test]
fn step_carries_colours_per_solid_and_face() {
    let s = scene(SRC);
    let st = String::from_utf8(s.export_scene_bytes("step").expect("step")).expect("utf8");
    step_refs_resolve(&st);
    assert!(st.contains("COLOUR_RGB('red',1.000000,0.000000,0.000000)"), "red");
    assert!(st.contains("COLOUR_RGB('paint',0.000000,0.250000,1.000000)"), "paint");
    // red: one STYLED_ITEM on its solid; two: one per face (6 sides x 4 quads); plain: none.
    let items = st.matches("=STYLED_ITEM(").count();
    assert_eq!(items, 1 + 24, "styled items");
    assert_eq!(st.matches("MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION").count(), 1);
    let red_solid = st.lines().find(|l| l.contains("MANIFOLD_SOLID_BREP('red'")).expect("red solid");
    let rid = &red_solid[..red_solid.find('=').expect("=")];
    assert!(st.lines().any(|l| l.contains("STYLED_ITEM(") && l.ends_with(&format!(",{rid});"))), "red solid styled");
    // A part without materials writes no presentation at all (as before).
    let p = scene("p = box(1, 1, 1)");
    let st = String::from_utf8(p.export_scene_bytes("step").expect("step")).expect("utf8");
    assert!(!st.contains("STYLED_ITEM") && !st.contains("COLOUR_RGB"));
    let x = model_xml(&p.export_scene_bytes("3mf").expect("3mf"));
    assert!(!x.contains("basematerials") && !x.contains("pid="));
}

#[test]
fn single_part_exports_carry_their_materials() {
    let s = scene(SRC);
    let two = s.get_part("two").expect("two");
    let x = model_xml(&marmor_core::export::write_3mf_bytes(two).expect("3mf"));
    assert!(x.contains("<basematerials id=\"1\">") && x.contains(r#"<object id="2" pid="1" pindex="0""#), "{x}");
    let st = String::from_utf8(marmor_core::export::write_step_bytes(two).expect("step")).expect("utf8");
    step_refs_resolve(&st);
    assert_eq!(st.matches("=STYLED_ITEM(").count(), 24);
}
