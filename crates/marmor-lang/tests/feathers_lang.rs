//! Feathers: single ones for a cut-out strip, and rows of cards that wear them on a wing.

use marmor_core::attributes::point_weights;
use marmor_core::fmath::Fmath;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn eval(src: &str) -> Result<Scene, String> {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).map(|_| s)
}

const SHEET: &str = "_long = feather(0.55, (0.04, 0.08), splits=2) | move(0.02, 0, 0) | mat(\"quill\", color=\"#7A6A58\")
_short = feather(0.3, 0.12, tip=0.9) | move(0.62, 0, 0) | mat(\"quill\", color=\"#507A80\")
_strip = join([_long, _short])
trim_sheet(\"plumes\", [\"_strip\"], size=1, resolution=256, cutout=true)
";

#[test]
fn a_wing_wears_its_strip_and_follows_its_bones() {
    let s = eval(&format!("{SHEET}wing = feather_row([(0,0,0, 0.2,1,0, 0.3,0.1), (0.5,0,0, 1,0.6,0, 0.5,0.1)], 6, sheet=\"plumes\", strip=[(\"strip\",0.02,0.57), (\"strip\",0.62,0.92)], under=(\"strip\",0.02,0.57), bones=[\"arm\",\"hand\"], vary=0)")).expect("wing");
    let m = s.get_part("wing").expect("part");
    assert_eq!(m.faces.len(), 6 * 5 * 2 * 2);
    assert!(m.surface && !m.materials[0].double_sided);
    let span = |f: usize| m.faces[f..f + 10].iter().flat_map(|f| &f.uvs).fold((9.0f32, -9.0f32), |a, q| (a.0.fmin(q[0]), a.1.fmax(q[0])));
    assert!((span(0).0 - 0.02).abs() < 1e-5 && (span(0).1 - 0.57).abs() < 1e-5, "{:?}", span(0));
    assert!((span(20).0 - 0.62).abs() < 1e-5 && (span(20).1 - 0.92).abs() < 1e-5, "{:?}", span(20));
    let (a, h) = (point_weights(m, "arm").expect("arm"), point_weights(m, "hand").expect("hand"));
    assert!((a[0] - 1.0).abs() < 1e-6 && (h[m.verts.len() - 1] - 1.0).abs() < 1e-6);
    assert!(a.iter().zip(&h).all(|(a, h)| (a + h - 1.0).abs() < 1e-6));
}

#[test]
fn wings_in_a_list_keep_their_own_bones() {
    let row = |bone: &str| format!("feather_row([(0,0,0, 0,1,0, 0.3,0.1), (0.5,0,0, 0,1,0, 0.5,0.1)], 4, sheet=\"plumes\", strip=\"strip\", bones=[\"{bone}\"])");
    let s = eval(&format!("{SHEET}wings = [{}, {} | scale(-1,1,1), {} | move(0,2,0)] | move(0,0,1)", row("arm_L"), row("arm_R"), row("tail"))).expect("wings");
    let m = s.get_part("wings").expect("part");
    let third = m.verts.len() / 3;
    for (k, bone) in ["arm_L", "arm_R", "tail"].iter().enumerate() {
        let w = point_weights(m, bone).unwrap_or_default();
        assert!(w.iter().enumerate().all(|(i, w)| (*w > 0.99) == (i / third == k)), "{bone}");
    }
}

#[test]
fn what_does_not_fit_is_named() {
    let e = |t: &str| eval(&format!("{SHEET}{t}")).err().unwrap_or_default();
    assert!(e("w = feather_row([(0,0,0, 0,1,0, 1,0.1)], 2, sheet=\"plumes\", strip=\"tail\")").contains("no strip 'tail'"));
    assert!(e("w = feather_row([(0,0,0, 0,0,1, 1,0.1)], 2, sheet=\"plumes\", strip=\"strip\")").contains("along up"));
    assert!(e("w = feather_row([(0,0,0, 0,1,0, 1,0.1)], 2, sheet=\"plumes\", strip=\"strip\", up=[(0,0,1),(1,0,0)])").contains("one for each of the 1 keys"));
    assert!(eval(&format!("{SHEET}w = feather_row([(0,0,0, 0,1,0, 1,0.1), (1,0,0, 0,1,0, 1,0.1)], 3, sheet=\"plumes\", strip=\"strip\", up=[(0,0,1),(1,0,0)])")).is_ok());
    assert!(e("w = feather_row([(0,0,0)], 2, sheet=\"plumes\", strip=\"strip\")").contains("dx,dy,dz"));
    let far = eval("_f = feather(0.5) | move(0.7,0,0)\ntrim_sheet(\"p\", [\"_f\"], size=1, resolution=128, cutout=true)").expect_err("error");
    assert!(far.contains("between x=0 and size=1"), "{far}");
}

#[test]
fn a_few_feathers_become_one_mesh_with_levels_when_a_group_asks_for_them() {
    let three = format!("{SHEET}stick = cyl(0.02, 0.2, 12)\nplume_1 = feather_row([(0,0,0, 0.2,1,0, 0.3,0.1), (0.5,0,0, 1,0.6,0, 0.5,0.1)], 2, sheet=\"plumes\", strip=(\"strip\",0.02,0.57), vary=0)\nplume_2 = plume_1 | move(0, 0, 0.1)\n");
    let ready = |groups: &str| eval(&format!("{three}game_ready(target_tris=200, texture_size=64, lods=[1, 0.5], name=\"tuft\", collision=\"none\", ao_rays=1{groups})")).expect("an asset");
    let s = ready(", groups=[(\"plumes\", [\"plume_*\"])]");
    assert!(["tuft_LOD0", "tuft_plumes_LOD0", "tuft_plumes_LOD1"].iter().all(|n| s.get_part(n).is_ok()) && s.get_part("plume_1").is_err());
    assert_eq!(s.get_part("tuft_plumes_LOD0").expect("near").faces.len(), s.get_part("tuft_plumes_LOD1").expect("far").faces.len());
    assert!(ready("").get_part("plume_1").is_ok());
}
