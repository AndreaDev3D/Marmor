//! Text with a font file against Blender 5.1 Text objects using the same font (Arial) and
//! settings. The reference numbers are the bounds of Blender's converted mesh. Arial cannot be
//! shipped, so the tests are ignored off Windows and skip with a message where the file is missing.

use marmor_core::fmath::Fmath;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

const ARIAL: &str = "C:/Windows/Fonts/arial.ttf";

/// False (with a message on stderr) where Windows Arial is missing.
fn have_arial() -> bool {
    let ok = std::path::Path::new(ARIAL).is_file();
    if !ok {
        eprintln!("SKIPPED: {ARIAL} not found; the Blender reference numbers were measured with Windows Arial");
    }
    ok
}

fn bbox(src: &str) -> [f64; 6] {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, &src.replace("ARIAL", ARIAL)).unwrap_or_else(|e| panic!("eval failed: {e}"));
    assert!(obs.ok, "{}", obs.text);
    let b = s.get_part("t").expect("part t").aabb();
    [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]
}

fn check(src: &str, blender: [f64; 6], tol: f64) {
    let b = bbox(src);
    for k in 0..6 {
        assert!((b[k] - blender[k]).abs() <= tol, "{src}\n marmor {b:?}\n blender {blender:?}");
    }
}

#[test]
#[cfg_attr(not(windows), ignore = "needs Windows Arial (C:/Windows/Fonts/arial.ttf), the font of the Blender references")]
fn size_spacing_and_alignment_match_blender() {
    if !have_arial() {
        return;
    }
    // Blender: Size 1, Extrude 0.1 (z -0.1..0.1), Align X Left.
    check(r#"t = text3d("Hello", 1, font="ARIAL", extrude=0.1, align="left")"#, [0.0587, -0.00859, -0.1, 1.64316, 0.5247, 0.1], 1e-4);
    // Character spacing 1.5, right aligned: no trailing gap after the last character.
    check(
        r#"t = text3d("Hi 42", 1, font="ARIAL", extrude=0.1, align="right", spacing=1.5)"#,
        [-2.65247, 0.0, -0.1, -0.03865, 0.52684, 0.1],
        1e-4,
    );
    check(
        r#"t = text3d("Hi 42", 1, font="ARIAL", extrude=0.1, align="center", spacing=1.5)"#,
        [-1.29689, 0.0, -0.1, 1.31693, 0.52684, 0.1],
        1e-4,
    );
    // Spacing below 1 scales the advances.
    check(
        r#"t = text3d("Hi 42", 1, font="ARIAL", extrude=0.1, align="right", spacing=0.7)"#,
        [-1.13912, 0.0, -0.1, 0.08364, 0.52684, 0.1],
        1e-4,
    );
    // Line spacing is in units of the size.
    check(
        r#"t = text3d("Ab\ncd", 1, font="ARIAL", extrude=0.1, align="center", line_spacing=1.2)"#,
        [-0.44936, -1.20859, -0.1, 0.41822, 0.5247, 0.1],
        1e-4,
    );
    check(r#"t = text3d("a b  c", 1, font="ARIAL", extrude=0.1, align="left", word_spacing=2)"#, [0.02649, -0.00859, -0.1, 2.39692, 0.5247, 0.1], 1e-4);
    check(r#"t = text3d("Wq%", 0.5, font="ARIAL", extrude=0.1, align="right")"#, [-0.87115, -0.07283, -0.1, -0.02255, 0.26682, 0.1], 1e-4);
    check(
        r#"t = text3d("Ty", 1, font="ARIAL", extrude=0.1, align="right", offset_x=0.3, offset_y=-0.2)"#,
        [-0.49707, -0.35426, -0.1, 0.29356, 0.3247, 0.1],
        1e-4,
    );
    check(r#"t = text3d("Hd", 1, font="ARIAL", extrude=0.1, align="left", shear=0.3)"#, [0.0587, -0.00859, -0.1, 1.04145, 0.5247, 0.1], 1e-4);
    check(r#"t = text3d("Mi,j", 2, font="ARIAL", extrude=0.3, align="left", spacing=3)"#, [0.1088, -0.30852, -0.3, 8.17896, 1.04939, 0.3], 2e-4);
}

#[test]
#[cfg_attr(not(windows), ignore = "needs Windows Arial (C:/Windows/Fonts/arial.ttf), the font of the Blender references")]
fn vertical_alignment_and_tabs_match_blender() {
    if !have_arial() {
        return;
    }
    let src = |ay: &str| format!(r#"t = text3d("Ab\ncd\nef", 1, font="ARIAL", extrude=0.1, align="left", align_y="{ay}", line_spacing=1.1)"#);
    check(&src("top"), [-0.00107, -2.87215, -0.1, 0.8665, -0.13887, 0.1], 1e-4);
    check(&src("center"), [-0.00107, -1.36271, -0.1, 0.8665, 1.37058, 0.1], 1e-4);
    check(&src("bottom"), [-0.00107, 0.14674, -0.1, 0.8665, 2.88003, 0.1], 1e-4);
    check(&src("bottom_baseline"), [-0.00107, -0.00859, -0.1, 0.8665, 2.7247, 0.1], 1e-4);
    // A tab advances to the next multiple of 2 (in units of the size).
    check("t = text3d(\"a\tb\", 1, font=\"ARIAL\", extrude=0.1, align=\"left\")", [0.02649, -0.00859, -0.1, 2.37759, 0.5247, 0.1], 1e-4);
}

#[test]
#[cfg_attr(not(windows), ignore = "needs Windows Arial (C:/Windows/Fonts/arial.ttf), the font of the Blender references")]
fn kerning_is_off_like_blender_and_optional() {
    if !have_arial() {
        return;
    }
    // Blender applies no kerning: "AVAVTo" is 2.784 wide at Size 1.
    check(r#"t = text3d("AVAVTo", 1, font="ARIAL", extrude=0.1, align="left")"#, [-0.00107, -0.00859, -0.1, 2.78382, 0.5247, 0.1], 1e-4);
    let k = bbox(r#"t = text3d("AVAVTo", 1, font="ARIAL", extrude=0.1, align="left", kerning=true)"#);
    assert!(k[3] < 2.6, "the kern table tightens AV / VA / To: {k:?}");
}

const FOX: &str = "The quick brown fox jumps over the lazy dog";

#[test]
#[cfg_attr(not(windows), ignore = "needs Windows Arial (C:/Windows/Fonts/arial.ttf), the font of the Blender references")]
fn text_boxes_wrap_align_and_overflow_like_blender() {
    if !have_arial() {
        return;
    }
    let t = |kw: &str| format!(r#"t = text3d("{FOX}", 1, font="ARIAL", extrude=0.1, align="left", {kw})"#);
    check(&t("box=(0,0,3,0)"), [-0.03364, -6.15426, -0.1, 2.6811, 0.5247, 0.1], 1e-4);
    check(&t(r#"box=(0,0,3,0), align="justify""#), [-0.03364, -6.15426, -0.1, 2.96958, 0.5247, 0.1], 1e-4);
    check(&t(r#"box=(0,0,3,0), align="flush""#), [-0.03364, -6.15426, -0.1, 2.99714, 0.5247, 0.1], 1e-4);
    check(&t(r#"box=(0,0,3,1.5), overflow="truncate""#), [0.01718, -0.00859, -0.1, 1.23264, 0.5247, 0.1], 1e-4);
    check(&t(r#"box=(0,0,3,1.5), overflow="scale""#), [0.0034, -1.07694, -0.1, 2.97872, 0.2623, 0.1], 1e-4);
    check(&t("boxes=[(0,0,3,1.1), (4,0.5,2.5,3)]"), [0.01718, -6.65426, -0.1, 5.94596, 1.0247, 0.1], 1e-4);
    check(&t(r#"box=(0,0,3,4), align_y="center""#), [-0.03364, -4.40838, -0.1, 2.6811, 2.27058, 0.1], 1e-4);
    check(
        r#"t = text3d("Hello world", 1, font="ARIAL", extrude=0.1, align="left", box=(0,0,2,0), overflow="scale")"#,
        [0.03238, -0.00474, -0.1, 1.97078, 0.28944, 0.1],
        1e-4,
    );
}

#[test]
#[cfg_attr(not(windows), ignore = "needs Windows Arial (C:/Windows/Fonts/arial.ttf), the font of the Blender references")]
fn character_styles_like_blender() {
    if !have_arial() {
        return;
    }
    check(
        r#"t = text3d("Small Caps q", 1, font="ARIAL", extrude=0.1, align="left", small_caps=true)"#,
        [0.03293, -0.0306, -0.1, 4.36918, 0.53364, 0.1],
        1e-4,
    );
    check(
        r#"t = text3d("Hug jp", 1, font="ARIAL", extrude=0.1, align="left", underline=[(0,3)], underline_position=0.1, underline_height=0.08, spacing=1.3)"#,
        [0.0, -0.15426, -0.1, 2.83948, 0.5247, 0.1],
        1e-4,
    );
    let fonts = ["arialbd.ttf", "ariali.ttf", "arialbi.ttf"].map(|f| format!("C:/Windows/Fonts/{f}"));
    if fonts.iter().all(|f| std::path::Path::new(f).exists()) {
        check(
            &format!(r#"t = text3d("Bold text", 1, font="ARIAL", extrude=0.1, align="left", bold=[(0,4)], bold_font="{}")"#, fonts[0]),
            [0.05114, -0.00859, -0.1, 2.93105, 0.51288, 0.1],
            1e-4,
        );
        check(
            &format!(
                r#"t = text3d("It Bo", 1, font="ARIAL", extrude=0.1, align="left", italic=true, bold=[(3,5)], italic_font="{}", bold_italic_font="{}")"#,
                fonts[1], fonts[2]
            ),
            [0.04321, -0.00876, -0.1, 1.57817, 0.54136, 0.1],
            1e-4,
        );
    } else {
        eprintln!("SKIPPED: the bold and italic cases need Windows Arial Bold, Italic and Bold Italic ({fonts:?})");
    }
}

#[test]
#[cfg_attr(not(windows), ignore = "needs Windows Arial (C:/Windows/Fonts/arial.ttf), the font of the Blender references")]
fn text_on_a_curve_like_blender() {
    if !have_arial() {
        return;
    }
    // Blender: Text on Curve (follow_curve) with a poly curve; glyphs stay rigid.
    let arc: Vec<String> = (0..=32)
        .map(|i| {
            let a = std::f64::consts::PI * (1.0 - i as f64 / 32.0);
            format!("({:.6},{:.6},0)", 3.0 * a.fcos(), 3.0 * a.fsin())
        })
        .collect();
    check(
        &format!(r#"t = text3d("AROUND", 0.4, font="ARIAL", extrude=0.1, align="center", path=[{}])"#, arc.join(",")),
        [-0.63078, 2.93099, -0.1, 0.63614, 3.20893, 0.1],
        4e-4,
    );
    check(
        r#"t = text3d("Corner", 0.5, font="ARIAL", extrude=0.1, align="left", path=[(0,0,0),(1.5,0,0),(1.5,1.5,0)])"#,
        [0.01736, -0.00352, -0.1, 1.0569, 0.26777, 0.1],
        4e-4,
    );
}

#[test]
#[cfg_attr(not(windows), ignore = "needs Windows Arial (C:/Windows/Fonts/arial.ttf), the font of the Blender references")]
fn text_bent_along_a_curve_like_blenders_curve_modifier() {
    if !have_arial() {
        return;
    }
    // Blender: the text object with a Curve modifier (deform axis +X) on a poly half circle of
    // radius 3 starting at the origin, Resolution 12.
    let arc: Vec<String> = (0..=32)
        .map(|i| {
            let a = std::f64::consts::PI * (1.0 - i as f64 / 32.0);
            format!("({:.6},{:.6},0)", 3.0 * a.fcos() + 3.0, 3.0 * a.fsin())
        })
        .collect();
    check(
        &format!(r#"t = text3d("Bend me", 0.5, font="ARIAL", extrude=0.1, align="left", resolution=12, path=[{}], bend=true)"#, arc.join(",")),
        [-0.26065, 0.02681, -0.1, 0.32349, 1.45485, 0.1],
        1e-4,
    );
}
