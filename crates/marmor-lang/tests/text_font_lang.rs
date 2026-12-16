//! Text from font files in Marmor-Pipe (parity backlog C5).

use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

const FONTS: &[&str] = &[
    "C:/Windows/Fonts/arial.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/System/Library/Fonts/Supplemental/Arial.ttf",
];

fn font_path() -> Option<&'static str> {
    FONTS.iter().copied().find(|p| std::path::Path::new(p).exists())
}

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval failed: {e}"));
    assert!(obs.ok, "{}", obs.text);
    s
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).expect_err("script must fail")
}

fn solid(s: &Scene, name: &str) -> MeshInvariants {
    let i = MeshInvariants::compute(s.get_part(name).expect("part"));
    assert!(i.is_valid_solid(), "{name}: {i:?}");
    i
}

#[test]
fn text_with_a_font_file() {
    let Some(f) = font_path() else { return };
    let s = run(&format!(
        r#"
sign = text3d("Hello\nworld", 1, 0.2, font="{f}", align="left")
label = text3d("Marmor", 0.5, 0.05, font="{f}", bevel=0.007, at=(0, -4, 0))
ring = text3d("AROUND", 0.4, 0.1, font="{f}", path=arc_path(3, 180, 0, segs=64), align="left", at=(0, 6, 0))
block = text3d("HI", 0.5, 0.1)
outl = extrude2d(text_path("O8", 1, font="{f}"), 0, 0.1) | move(0, 10, 0)
"#
    ));
    let i = solid(&s, "sign");
    // "Hello world": o, e, o, d have holes.
    assert!(i.genus >= 4, "{i:?}");
    let bb = s.get_part("sign").expect("sign").aabb();
    assert!(bb.min.x >= 0.0 && bb.min.y < -1.0 && (bb.max.z - 0.2).abs() < 1e-12, "{bb:?}");
    solid(&s, "label");
    solid(&s, "ring");
    // Outlines as paths: O has one hole, 8 two.
    assert_eq!(solid(&s, "outl").genus, 3);
    // The built-in block font is unchanged without font=.
    solid(&s, "block");
}

#[test]
fn text_font_errors_and_sandbox() {
    let e = err("x = text3d(\"HI\", align=\"left\")\n");
    assert!(e.contains("needs a font file"), "{e}");
    let e = err("x = text3d(\"HI\", font=\"no/such/font.ttf\")\n");
    assert!(e.contains("cannot"), "{e}");
    let Some(f) = font_path() else { return };
    let mut s = Scene::new();
    s.allow_fs_import = false;
    let e = eval_script(&mut s, Dialect::Pipe, &format!("x = text3d(\"HI\", font=\"{f}\")\n")).expect_err("sandboxed");
    assert!(e.contains("disabled"), "{e}");
    // An attached asset works in the sandbox.
    s.insert_asset("sans.ttf", std::fs::read(f).expect("font"));
    eval_script(&mut s, Dialect::Pipe, "x = text3d(\"HI\", font=\"sans.ttf\")\n").expect("asset font");
    assert!(MeshInvariants::compute(s.get_part("x").expect("x")).is_valid_solid());
}
