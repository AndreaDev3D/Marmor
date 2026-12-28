//! Hair as cards in `game_ready(groups=...)`: one mesh per level, whole cards left out from far away.

use marmor_core::attributes as at;
use marmor_core::fmath::Fmath;
use marmor_core::scene::Scene;
use marmor_core::PolyMesh;
use marmor_lang::{eval_script, Dialect};

fn run(code: &str) -> Result<(Scene, String), String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    match eval_script(&mut s, Dialect::Pipe, code) {
        Ok(o) if o.ok => Ok((s, o.text)),
        Ok(o) => Err(o.text),
        Err(e) => Err(e),
    }
}

/// Three layers of ten cards that cross each other, ten hairs of a brow with a shape key, and a visor.
const HEAD: &str = "def rig(p) = p | armature(bones=[(\"hips\", (0,0,-0.5), (0,0,0)), (\"head\", (0,0,0), (0,0,1), \"hips\")], weights=\"none\")\n\
    def row(w) = grid(w, 0.6, nx=1, ny=4) | array(10, (0.25,0,0)) | move(-1.1, 0, 0.7) | mat(\"strands\", color=\"#553311\", alpha_mode=\"mask\")\n\
    head_skull = sphere(0.5, segs=24) | vgroup(\"head\") | rig()\n\
    head_hair_1 = row(0.2) | vgroup(\"head\") | rig()\n\
    head_hair_2 = row(0.16) | rotate(20, 0, 60) | vgroup(\"head\") | rig()\n\
    head_hair_3 = row(0.2) | rotate(-20, 0, 120) | vgroup(\"head\") | rig()\n\
    head_brows = row(0.02) | scale(0.1) | move(0,-0.6,0.2) | shape_key(\"up\", offset=\"(0,0,0.02)\") | vgroup(\"head\") | rig()\n\
    helmet_shell = cyl(0.7, 0.2, 24, at=(0,0,1.4)) | vgroup(\"head\") | rig()\n\
    helmet_visor = box(0.6, 0.02, 0.2, at=(0,-0.8,0.3)) | mat(\"visor\", color=\"#88aaff\", alpha=0.3) | vgroup(\"head\") | rig()\n";

fn ready(groups: &str) -> Result<(Scene, String), String> {
    run(&format!("{HEAD}game_ready(target_tris=900, texture_size=64, lods=[1.0, 0.5, 0.2], name=\"hero\", collision=\"none\", ao_rays=4{groups})"))
}

fn area(m: &PolyMesh) -> f64 {
    (0..m.faces.len()).map(|f| m.face_area(f)).sum()
}

#[test]
fn cards_of_one_material_become_one_mesh_for_each_level() {
    let (s, text) = ready(", groups=[(\"head\", [\"head_*\"]), (\"helmet\", [\"helmet_*\"])]").expect("an asset");
    let level = |l: usize| PolyMesh::clone(s.get_part(&format!("hero_head_strands_LOD{l}")).expect("the hair"));
    let names = s.part_names();
    assert!(!names.iter().any(|n| n.starts_with("head_")) && names.contains(&"helmet_visor".to_string()) && names.len() == 10, "{names:?}");
    assert!(text.contains("2 see-through draw call(s) among them") && text.contains("hero_head_strands (4 part(s)) 320/160/64 tris"), "{text}");
    // Whole cards of eight triangles go. What stays keeps its picture, its bones and its key.
    let full = level(0);
    let brows = |m: &PolyMesh| marmor_core::shape_keys::shape_keys(m)[0].1.iter().filter(|d| d.z > 0.01).count();
    for (l, (faces, hairs)) in [(160, 10), (80, 5), (32, 2)].into_iter().enumerate() {
        let m = level(l);
        assert_eq!((m.faces.len(), brows(&m), m.materials.len(), m.surface), (faces, hairs * 10, 1, true), "level {l}");
        assert!(at::point_weights(&m, "head").expect("weights").iter().all(|w| *w == 1.0));
        for f in &m.faces {
            let long = (0..4).map(|c| (m.verts[f.verts[c]] - m.verts[f.verts[(c + 1) % 4]]).len()).fold(0.0, Fmath::fmax);
            assert!(f.uvs.iter().any(|q| q[0] == 0.0) && f.uvs.iter().any(|q| q[0] == 1.0), "{:?}", f.uvs);
            assert!(m.materials[0].name == "strands" && long < 0.61);
        }
    }
    // The cards that stay get wider for those that go, up to three times.
    let (a, b, c) = (area(&full), area(&level(1)), area(&level(2)));
    assert!(b / a > 0.8 && b / a < 1.1 && c / a > 0.45 && c / a <= 0.6, "{a} {b} {c}");
    let b = level(1).aabb();
    let a = full.aabb();
    assert!((a.max - b.max).len() < 0.4 && (a.min - b.min).len() < 0.4, "spread over the whole head: {a:?} {b:?}");
}

#[test]
fn a_group_may_be_hair_alone_and_without_groups_nothing_changes() {
    let (s, _) = ready(", groups=[(\"hair\", [\"head_hair_*\"]), (\"head\", [\"head_*\"])]").expect("an asset");
    let names = s.part_names();
    for n in ["hero_hair_LOD0", "hero_hair_LOD2", "hero_head_LOD0", "hero_head_brows_LOD1", "helmet_visor"] {
        assert!(names.iter().any(|x| x == n), "{n}: {names:?}");
    }
    let (s, text) = ready("").expect("an asset");
    assert!(["head_hair_1", "head_hair_2", "head_hair_3", "head_brows", "helmet_visor"].iter().all(|n| s.get_part(n).is_ok()));
    assert!(text.contains("see-through part(s) kept as they are: head_brows, head_hair_1"), "{text}");
    let e = ready(", groups=[(\"glass\", [\"helmet_visor\"])]").map(|r| r.1).expect_err("a visor is no set of cards");
    assert!(e.contains("no part is left for 'glass'") && e.contains("no set of cards"), "{e}");
}

/// Under many layers every card costs next to nothing, and one on the rim lies over fewer places:
/// the outer columns must not go before the crown is thinned.
#[test]
fn deep_layers_keep_their_rim() {
    let (s, _) = run("hair_1 = grid(0.02, 0.3, nx=1, ny=8) | array(40, (0.025,0,0)) | array(20, (0,0,0.001)) | mat(\"strands\", color=\"#553311\", alpha_mode=\"mask\")\n\
        skull = sphere(0.1) | move(0,0,-1)\n\
        game_ready(target_tris=9000, texture_size=64, lods=[1.0,0.5], name=\"hero\", collision=\"none\", ao_rays=1, samples=1, groups=[(\"hair\",[\"hair_*\"])])")
    .expect("an asset");
    let level = |k: usize| {
        let m = s.get_part(&format!("hero_hair_LOD{k}")).expect("a level");
        let cards = marmor_core::separate::split_shells(m);
        // How many cards are left of each column.
        let mut columns = [0; 40];
        cards.iter().for_each(|c| columns[(c.aabb().center().x / 0.025).round() as usize] += 1);
        (m.aabb().size().x, columns)
    };
    let ((full, _), (half, columns)) = (level(0), level(1));
    assert!((full - half).abs() < 0.01, "{half} m wide instead of {full}");
    let (least, most) = (columns.iter().min().expect("columns"), columns.iter().max().expect("columns"));
    assert!(*least > 0 && *most <= 3 * least, "{columns:?}");
}
