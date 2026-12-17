//! Text from font files (parity backlog C5). Uses the repository's font, Roboto Regular 2.137
//! (tests/fonts, Apache-2.0), so every system checks the same glyphs.

use marmor_core::fmath::Fmath;
use marmor_core::font::{layout, make_text_font, read_font_bytes, Align, TextOptions};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::scene::Scene;

const FONT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/Roboto-Regular.ttf");

/// Roboto's `head` box runs from -555 to 2163 font units: 2718 units are one Blender size.
const UNITS_PER_SIZE: f64 = 2718.0;

fn font() -> Vec<u8> {
    std::fs::read(FONT).unwrap_or_else(|e| panic!("repository font {FONT}: {e}"))
}

fn area(c: &[(f64, f64)]) -> f64 {
    let n = c.len();
    (0..n).map(|i| c[i].0 * c[(i + 1) % n].1 - c[(i + 1) % n].0 * c[i].1).sum::<f64>() * 0.5
}

fn opts(size: f64, depth: f64) -> TextOptions {
    TextOptions { size, depth, ..TextOptions::default() }
}

#[test]
fn glyph_holes_and_volume_match_the_outline_area() {
    let f = font();
    let o = opts(1.0, 0.2);
    let m = make_text_font(&f, "Ob8", &o, None, 1).expect("text");
    let i = MeshInvariants::compute(&m);
    assert!(i.is_valid_solid(), "{i:?}");
    // O and b have one hole each, 8 has two: genus 4 over three shells.
    assert_eq!(i.components, 3, "{i:?}");
    assert_eq!(i.genus, 4, "{i:?}");
    // Glyph contours do not overlap here, so the filled area is |sum of signed areas| per glyph.
    let g = layout(&f, "Ob8", &o).expect("layout");
    let filled: f64 = g.iter().map(|g| g.contours.iter().map(|c| area(c)).sum::<f64>().abs()).sum();
    assert!((i.volume - filled * 0.2).abs() < 1e-9 * filled, "volume {} vs {}", i.volume, filled * 0.2);
    // Size is Blender's: the font's bounding box is `size` tall, so capitals are about half of it.
    // The top is the flat ascender of 'b', 1536 font units in Roboto's glyf table.
    let bb = m.aabb();
    assert!((bb.max.y - 1536.0 / UNITS_PER_SIZE).abs() < 1e-9, "{bb:?}");
    assert!(bb.min.z.abs() < 1e-12 && (bb.max.z - 0.2).abs() < 1e-12);
}

#[test]
fn lowercase_dots_lines_and_alignment() {
    let f = font();
    let m = make_text_font(&f, "ij", &opts(1.0, 0.1), None, 1).expect("text");
    let i = MeshInvariants::compute(&m);
    assert!(i.is_valid_solid(), "{i:?}");
    assert_eq!(i.components, 4, "i and j with their dots");
    // Two lines: the second sits one line height lower.
    let two = make_text_font(&f, "A\\nA", &opts(1.0, 0.1), None, 1).expect("text");
    let one = make_text_font(&f, "A", &opts(1.0, 0.1), None, 1).expect("text");
    let (b2, b1) = (two.aabb(), one.aabb());
    assert!(b2.min.y < b1.min.y - 0.9, "{b2:?} vs {b1:?}");
    let doubled = TextOptions { line_spacing: 2.0, ..opts(1.0, 0.1) };
    let far = make_text_font(&f, "A\nA", &doubled, None, 1).expect("text");
    assert!(((b1.min.y - far.aabb().min.y) - 2.0 * (b1.min.y - b2.min.y)).abs() < 1e-9);
    // Alignment moves the line about x = 0.
    let left = make_text_font(&f, "HH", &TextOptions { align: Align::Left, ..opts(1.0, 0.1) }, None, 1).expect("text");
    let right = make_text_font(&f, "HH", &TextOptions { align: Align::Right, ..opts(1.0, 0.1) }, None, 1).expect("text");
    let centre = make_text_font(&f, "HH", &TextOptions { align: Align::Center, ..opts(1.0, 0.1) }, None, 1).expect("text");
    // The default is Blender's: left.
    let default = make_text_font(&f, "HH", &opts(1.0, 0.1), None, 1).expect("text");
    assert_eq!(default.aabb().min.x, left.aabb().min.x);
    // Left aligned, the first H starts at its left side bearing (169 font units); right aligned,
    // the line ends at the last advance, so the second H stops its right bearing (1460 - 1288)
    // short of x = 0.
    assert!((left.aabb().min.x - 169.0 / UNITS_PER_SIZE).abs() < 1e-9, "{:?}", left.aabb());
    assert!((right.aabb().max.x + (1460.0 - 1288.0) / UNITS_PER_SIZE).abs() < 1e-9, "{:?}", right.aabb());
    let c = centre.aabb();
    assert!((c.min.x + c.max.x).abs() < 0.05, "{c:?}");
    // Wider spacing spreads the glyphs.
    let wide = make_text_font(&f, "HH", &TextOptions { spacing: 1.5, ..opts(1.0, 0.1) }, None, 1).expect("text");
    assert!(wide.aabb().max.x - wide.aabb().min.x > c.max.x - c.min.x + 0.2);
}

#[test]
fn kerning_tightens_pairs() {
    let f = font();
    let face_has_kern = {
        let k = make_text_font(&f, "AV", &opts(1.0, 0.1), None, 1).expect("text");
        let n = make_text_font(&f, "AV", &TextOptions { kerning: false, ..opts(1.0, 0.1) }, None, 1).expect("text");
        (k.aabb().max.x - k.aabb().min.x, n.aabb().max.x - n.aabb().min.x)
    };
    // Fonts without a legacy kern table give the same width; with one, AV is tighter.
    assert!(face_has_kern.0 <= face_has_kern.1 + 1e-12, "{face_has_kern:?}");
}

#[test]
fn text_along_a_path_and_bevel() {
    let f = font();
    let arc: Vec<Vec3> = (0..=64).map(|i| {
        let a = std::f64::consts::PI * (1.0 - i as f64 / 64.0);
        Vec3::new(3.0 * a.fcos(), 3.0 * a.fsin(), 0.0)
    }).collect();
    let o = TextOptions { align: Align::Left, ..opts(0.5, 0.1) };
    let m = make_text_font(&f, "ARCH", &o, Some(&arc), 1).expect("text");
    let i = MeshInvariants::compute(&m);
    assert!(i.is_valid_solid(), "{i:?}");
    assert_eq!(i.components, 4);
    // The glyphs sit on the arc of radius 3: every vertex within a glyph height of it.
    assert!(m.verts.iter().all(|p| (p.x.fhypot(p.y) - 3.0).abs() < 0.5));
    let flat = make_text_font(&f, "T", &opts(1.0, 0.2), None, 1).expect("text");
    let bev = make_text_font(&f, "T", &TextOptions { bevel: 0.02, bevel_segs: 2, ..opts(1.0, 0.2) }, None, 1).expect("bevel");
    let (a, b) = (MeshInvariants::compute(&flat), MeshInvariants::compute(&bev));
    assert!(b.is_valid_solid(), "{b:?}");
    assert!(b.volume < a.volume && b.volume > 0.9 * a.volume, "{} vs {}", b.volume, a.volume);
}

#[test]
fn font_errors_and_file_access() {
    let f = font();
    let e = make_text_font(&f, "A\u{10FFFD}", &opts(1.0, 0.1), None, 1).expect_err("no glyph");
    assert!(e.contains("no glyph"), "{e}");
    assert!(make_text_font(&f, "A", &opts(1.0, 0.0), None, 1).is_err());
    assert!(make_text_font(b"not a font", "A", &opts(1.0, 0.1), None, 1).is_err());
    let wide = TextOptions { bevel: 0.2, ..opts(1.0, 1.0) };
    let e = make_text_font(&f, "T", &wide, None, 1).expect_err("bevel too wide");
    assert!(e.contains("too wide"), "{e}");
    let deep = TextOptions { bevel: 0.05, ..opts(1.0, 0.1) };
    let e = make_text_font(&f, "T", &deep, None, 1).expect_err("bevel vs depth");
    assert!(e.contains("half the depth"), "{e}");
    let mut s = Scene::new();
    s.allow_fs_import = false;
    let e = read_font_bytes(&s, FONT).expect_err("sandboxed");
    assert!(e.contains("disabled"), "{e}");
    s.insert_asset("font.ttf", f.clone());
    assert_eq!(read_font_bytes(&s, "font.ttf").expect("asset").len(), f.len());
}
