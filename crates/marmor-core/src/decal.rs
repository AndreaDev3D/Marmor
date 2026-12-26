//! Images for decals: built-in signs and patterns, and text. Text uses a TrueType font when one is
//! given, or a built-in stroke font (capitals, digits and common punctuation; `"stencil"` or
//! `"plain"`), so labels need no files.

use crate::fmath::Fmath;
use crate::image::RgbaImage;
use crate::texture::Texture;

/// Built-in decal names.
pub const DECAL_NAMES: [&str; 14] = [
    "hazard_stripes", "warning", "high_voltage", "radiation", "arrow", "chevrons", "circle", "ring", "cross", "panel", "frame", "barcode",
    "gauge", "vent",
];

/// Longest side of a built-in decal image in pixels.
const LONG_SIDE: f64 = 1024.0;

fn image_size(size: [f64; 2]) -> (usize, usize) {
    let k = LONG_SIDE / size[0].fmax(size[1]);
    let side = |v: f64| (v * k).round().clamp(8.0, LONG_SIDE) as usize;
    (side(size[0]), side(size[1]))
}

/// Paint an image by asking `f` for the colour at each of 3 x 3 points per pixel: `x` runs
/// `0..width/height`, `y` runs up from 0 to 1. `None` is transparent.
fn draw(w: usize, h: usize, f: impl Fn(f64, f64) -> Option<[u8; 3]>) -> RgbaImage {
    let mut img = RgbaImage::new(w, h, [0; 4]);
    for py in 0..h {
        for px in 0..w {
            let (mut c, mut n) = ([0u32; 3], 0u32);
            for sy in 0..3 {
                for sx in 0..3 {
                    let x = (px as f64 + (sx as f64 + 0.5) / 3.0) / h as f64;
                    let y = 1.0 - (py as f64 + (sy as f64 + 0.5) / 3.0) / h as f64;
                    if let Some(v) = f(x, y) {
                        (0..3).for_each(|k| c[k] += v[k] as u32);
                        n += 1;
                    }
                }
            }
            if n > 0 {
                let o = (py * w + px) * 4;
                (0..3).for_each(|k| img.rgba[o + k] = ((c[k] + n / 2) / n) as u8);
                img.rgba[o + 3] = ((n * 255 + 4) / 9) as u8;
            }
        }
    }
    bleed(&mut img);
    img
}

/// Give transparent pixels the colour of their nearest opaque neighbour in the row, so filtering
/// at the border does not mix in black.
fn bleed(img: &mut RgbaImage) {
    let w = img.width;
    let mut any = None;
    for row in img.rgba.chunks_exact_mut(w * 4) {
        for back in [false, true] {
            let mut last: Option<[u8; 3]> = None;
            for i in 0..w {
                let x = if back { w - 1 - i } else { i };
                let p = &mut row[x * 4..x * 4 + 4];
                if p[3] > 0 {
                    last = Some([p[0], p[1], p[2]]);
                    any = last;
                } else if let Some(c) = last {
                    p[..3].copy_from_slice(&c);
                }
            }
        }
    }
    if let Some(c) = any {
        for p in img.rgba.chunks_exact_mut(4).filter(|p| p[3] == 0 && p[..3] == [0, 0, 0]) {
            p[..3].copy_from_slice(&c);
        }
    }
}

fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).fmax(1e-12)).clamp(0.0, 1.0);
    (p.0 - a.0 - t * dx).fhypot(p.1 - a.1 - t * dy)
}

/// Inside of a closed polygon (even-odd).
fn inside(p: (f64, f64), poly: &[(f64, f64)]) -> bool {
    let mut odd = false;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            odd = !odd;
        }
    }
    odd
}

/// Signed distance to a rounded box centred at `c` (negative inside).
fn round_box(p: (f64, f64), c: (f64, f64), half: (f64, f64), r: f64) -> f64 {
    let (x, y) = ((p.0 - c.0).abs() - half.0 + r, (p.1 - c.1).abs() - half.1 + r);
    x.fmax(0.0).fhypot(y.fmax(0.0)) + x.fmax(y).fmin(0.0) - r
}

/// A built-in decal at `size` (its proportions decide the image's). `color` is the main colour,
/// `second` the other one; defaults depend on the decal.
pub fn builtin(name: &str, size: [f64; 2], color: Option<[u8; 3]>, second: Option<[u8; 3]>, seed: u64) -> Result<Texture, String> {
    let (w, h) = image_size(size);
    let wide = w as f64 / h as f64;
    let (black, yellow, white) = ([24, 24, 24], [242, 183, 5], [236, 236, 230]);
    let mid = (wide * 0.5, 0.5);
    let r = wide.fmin(1.0) * 0.5;
    let sign = |x: f64, y: f64| ((x - mid.0) / (2.0 * r), (y - mid.1) / (2.0 * r));
    let triangle = |x: f64, y: f64, mark: &dyn Fn(f64, f64) -> bool| -> Option<[u8; 3]> {
        let (x, y) = sign(x, y);
        // Signed distance to an upright triangle with rounded corners.
        let y = y + 0.13;
        let d = (0.866_025_4 * x.abs() + 0.5 * y).fmax(-y) - 0.20;
        if d > 0.07 {
            None
        } else if d > 0.025 || mark(x, y) {
            Some(second.unwrap_or(black))
        } else {
            Some(color.unwrap_or(yellow))
        }
    };
    let img = match name.trim().to_ascii_lowercase().as_str() {
        "hazard_stripes" | "hazard" => {
            let n = (wide.fmax(1.0 / wide) * 1.6).round().fmax(2.0);
            let period = wide.fmax(1.0) / n;
            draw(w, h, |x, y| Some(if ((x + y) / period).rem_euclid(1.0) < 0.5 { color.unwrap_or(yellow) } else { second.unwrap_or(black) }))
        }
        "chevrons" => {
            let n = (wide * 1.8).round().fmax(2.0);
            let period = wide / n;
            draw(w, h, |x, y| if ((x + (y - 0.5).abs()) / period).rem_euclid(1.0) < 0.5 { Some(color.unwrap_or(yellow)) } else { second })
        }
        "warning" => draw(w, h, |x, y| triangle(x, y, &|x, y| (x.abs() < 0.028 + 0.05 * (y + 0.02) && (0.0..0.2).contains(&y)) || x.fhypot(y + 0.065) < 0.035)),
        "high_voltage" => {
            let bolt = [(0.05, 0.24), (-0.07, 0.03), (-0.005, 0.03), (-0.045, -0.13), (0.085, 0.085), (0.015, 0.085)];
            draw(w, h, |x, y| triangle(x, y, &|x, y| inside((x, y), &bolt)))
        }
        "radiation" => draw(w, h, |x, y| {
            let (x, y) = sign(x, y);
            let d = x.fhypot(y);
            let a = (y.fatan2(x).to_degrees() + 360.0 + 30.0).rem_euclid(120.0);
            if d > 0.5 {
                None
            } else if !(0.08..=0.465).contains(&d) || ((0.13..0.4).contains(&d) && (60.0..120.0).contains(&a)) {
                Some(second.unwrap_or(black))
            } else {
                Some(color.unwrap_or(yellow))
            }
        }),
        "arrow" => {
            let head = (wide * 0.5).fmin(0.6);
            draw(w, h, |x, y| {
                let tip = wide - x;
                let on = if tip < head { (y - 0.5).abs() < tip / head * 0.5 } else { (y - 0.5).abs() < 0.17 };
                on.then(|| color.unwrap_or(white))
            })
        }
        "circle" => draw(w, h, |x, y| ((x - mid.0).fhypot(y - 0.5) < r).then(|| color.unwrap_or(white))),
        "ring" => draw(w, h, |x, y| {
            let d = (x - mid.0).fhypot(y - 0.5);
            if (r * 0.78..r).contains(&d) { Some(color.unwrap_or(white)) } else { second.filter(|_| d < r) }
        }),
        "cross" => draw(w, h, |x, y| {
            let (x, y) = sign(x, y);
            ((x.abs() < 0.16 && y.abs() < 0.48) || (y.abs() < 0.16 && x.abs() < 0.48)).then(|| color.unwrap_or(white))
        }),
        "panel" => draw(w, h, |x, y| {
            let d = round_box((x, y), mid, (wide * 0.5, 0.5), r * 0.2);
            let rim = second.filter(|_| d > -0.05 * 2.0 * r);
            (d <= 0.0).then(|| rim.or(color).unwrap_or(white))
        }),
        "frame" => draw(w, h, |x, y| {
            let d = round_box((x, y), mid, (wide * 0.5, 0.5), r * 0.2);
            if d > 0.0 { None } else if d > -0.09 * 2.0 * r { Some(color.unwrap_or(white)) } else { second }
        }),
        "barcode" => {
            let n = (wide * 46.0).round().fmax(20.0);
            draw(w, h, |x, y| {
                let i = (x / wide * n).floor();
                let quiet = i < 2.0 || i >= n - 2.0 || !(0.06..0.94).contains(&y);
                let bar = !quiet && (i < 5.0 || i >= n - 5.0 || crate::paint::cell_rand(i as i64, 0, 3, seed) < 0.52);
                Some(if bar { color.unwrap_or(black) } else { second.unwrap_or(white) })
            })
        }
        "gauge" => draw(w, h, |x, y| {
            let (x, y) = sign(x, y);
            let d = x.fhypot(y);
            // 270 degree scale with its gap at the bottom; the needle points to about 70 %.
            let a = 225.0 - y.fatan2(x).to_degrees();
            let a = a.rem_euclid(360.0);
            let needle = seg_dist((x, y), (0.0, 0.0), (0.30 * 36f64.to_radians().fcos(), 0.30 * 36f64.to_radians().fsin()));
            let major = wrap_deg(a, 27.0) < 1.6 && (0.31..0.42).contains(&d);
            let minor = wrap_deg(a, 5.4) < 0.7 && (0.37..0.42).contains(&d);
            if d > 0.5 {
                None
            } else if d > 0.455 || needle < 0.014 || d < 0.04 || (a <= 271.0 && (major || minor)) {
                Some(second.unwrap_or(black))
            } else {
                Some(color.unwrap_or(white))
            }
        }),
        "vent" => {
            let n = (1.0 / wide * 6.0).round().clamp(3.0, 24.0);
            draw(w, h, |x, y| {
                let slot = 1.0 / n;
                let c = ((y / slot).floor() + 0.5) * slot;
                (round_box((x, y), (mid.0, c), (wide * 0.46, slot * 0.28), slot * 0.28) <= 0.0).then(|| color.unwrap_or(black))
            })
        }
        o => return Err(format!("no built-in decal '{o}' (use {}, an image file, or text_decal)", DECAL_NAMES.join(", "))),
    };
    Ok(Texture::from_image(name.trim(), img))
}

/// Distance in degrees from the nearest multiple of `step`.
fn wrap_deg(a: f64, step: f64) -> f64 {
    let r = a.rem_euclid(step);
    r.fmin(step - r)
}

// ---------------------------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------------------------

/// Strokes of a glyph on a grid 4 wide and 6 tall (cap height), as `x y` digit pairs; strokes are
/// separated by spaces. `None`: not in the font.
fn glyph(c: char) -> Option<&'static str> {
    Some(match c.to_ascii_uppercase() {
        'A' => "0004264440 0242",
        'B' => "000636454433 0333 3342413000",
        'C' => "4536160501103041",
        'D' => "00063645413000",
        'E' => "46060040 0333",
        'F' => "460600 0333",
        'G' => "45361605011030414323",
        'H' => "0006 4046 0343",
        'I' => "2026 1030 1636",
        'J' => "4641301001",
        'K' => "0006 4602 1340",
        'L' => "060040",
        'M' => "0006234640",
        'N' => "00064046",
        'O' => "103041453616050110",
        'P' => "00063645443303",
        'Q' => "103041453616050110 2240",
        'R' => "00063645443303 2340",
        'S' => "453616050413334241301001",
        'T' => "0646 2026",
        'U' => "060110304146",
        'V' => "062046",
        'W' => "0610233046",
        'X' => "0046 0640",
        'Y' => "062346 2320",
        'Z' => "06460040",
        '0' => "103041453616050110",
        '1' => "052620 1030",
        '2' => "0516364544010040",
        '3' => "0516364544334241301001 1333",
        '4' => "360242 3630",
        '5' => "460603334241301001",
        '6' => "4536160501103041423303",
        '7' => "064610",
        '8' => "130405163645443313 1302011030414233",
        '9' => "0110304145361605041343",
        '-' => "0333",
        '+' => "0343 2125",
        '/' => "0046",
        '.' => "2020",
        ',' => "2110",
        ':' => "2121 2424",
        '\'' => "2624",
        '!' => "2622 2020",
        '?' => "05163645442322 2020",
        '(' => "36252130",
        ')' => "16252110",
        '#' => "1016 3036 0242 0444",
        '%' => "0046 0505 4141",
        '&' => "40051636340201102042",
        '=' => "0242 0444",
        '_' => "0040",
        '*' => "2125 0244 0442",
        ' ' => "",
        _ => return None,
    })
}

/// Letters whose closed shapes a stencil has to bridge.
const BRIDGED: &str = "ABDOPQR04689";

/// Text for a decal: the image and its width for a cap height of 1.
pub struct TextImage {
    pub texture: Texture,
    pub aspect: f64,
}

/// `text` in the built-in font (`"plain"` / `"stencil"`), or in a TrueType font. Lines are split
/// at `\n` and centred. `aspect` is the image's width over its height.
pub fn text(text: &str, font: Result<&[u8], bool>, color: [u8; 3]) -> Result<TextImage, String> {
    let clean = text.replace("\\n", "\n");
    if clean.trim().is_empty() {
        return Err("the text is empty".into());
    }
    if clean.chars().count() > 200 {
        return Err("decal text is limited to 200 characters".into());
    }
    match font {
        Err(stencil) => stroke_text(&clean, stencil, color),
        Ok(ttf) => outline_text(&clean, ttf, color),
    }
}

/// Pixel size of a text image `wide` times as wide as tall.
fn text_pixels(wide: f64, lines: usize) -> (usize, usize) {
    let h = (160.0 * lines as f64).fmin(2048.0 / wide).clamp(16.0, 1024.0);
    (((h * wide).round() as usize).clamp(16, 2048), h.round() as usize)
}

fn stroke_text(text: &str, stencil: bool, color: [u8; 3]) -> Result<TextImage, String> {
    type Pt = (f64, f64);
    // Grid units: 4 x 6 glyphs, 1.9 apart, lines 9 apart; strokes 1.1 thick.
    let (advance, leading, half) = (5.9, 9.0, 0.55);
    let lines: Vec<&str> = text.split('\n').collect();
    let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(1).max(1);
    let (pad, width) = (half + 0.1, longest as f64 * advance - (advance - 4.0));
    let height = lines.len() as f64 * leading - (leading - 6.0);
    let mut segs: Vec<(Pt, Pt)> = Vec::new();
    let mut gaps: Vec<(f64, f64)> = Vec::new();
    for (li, line) in lines.iter().enumerate() {
        let n = line.chars().count() as f64;
        let x0 = (width - (n * advance - (advance - 4.0))) * 0.5;
        let y0 = height - 6.0 - li as f64 * leading;
        for (ci, c) in line.chars().enumerate() {
            let strokes = glyph(c).ok_or_else(|| format!("the built-in font has no '{c}'; pass font=\"file.ttf\""))?;
            let ox = x0 + ci as f64 * advance;
            for st in strokes.split(' ').filter(|s| !s.is_empty()) {
                let pts: Vec<Pt> = st.as_bytes().chunks_exact(2).map(|d| (ox + (d[0] - b'0') as f64, y0 + (d[1] - b'0') as f64)).collect();
                segs.extend(pts.windows(2).map(|w| (w[0], w[1])));
            }
            if stencil && BRIDGED.contains(c.to_ascii_uppercase()) {
                gaps.push((ox + 2.0, y0));
            }
        }
    }
    let (tw, th) = (width + 2.0 * pad, height + 2.0 * pad);
    let (w, h) = text_pixels(tw / th, lines.len());
    // Only the segments near a column are looked at.
    let bins: Vec<Vec<usize>> = (0..=tw as usize)
        .map(|b| (0..segs.len()).filter(|&i| {
            let (a, c) = segs[i];
            a.0.fmin(c.0) - 1.0 - half <= b as f64 + 1.0 - pad && a.0.fmax(c.0) + 1.0 + half >= b as f64 - pad
        }).collect())
        .collect();
    let img = draw(w, h, |x, y| {
        let p = (x * th - pad, y * th - pad);
        let near = bins.get((p.0 + pad).fmax(0.0) as usize)?;
        if gaps.iter().any(|g| (p.0 - g.0).abs() < 0.3 && p.1 > g.1 - 1.0 && p.1 < g.1 + 7.0) {
            return None;
        }
        near.iter().any(|&i| seg_dist(p, segs[i].0, segs[i].1) < half).then_some(color)
    });
    Ok(TextImage { texture: Texture::from_image("text", img), aspect: w as f64 / h as f64 })
}

fn outline_text(text: &str, ttf: &[u8], color: [u8; 3]) -> Result<TextImage, String> {
    let opts = crate::font::TextOptions { size: 1.0, align: crate::font::Align::Center, ..Default::default() };
    let loops = crate::font::text_outlines(ttf, text, &opts)?;
    let mut lo = (f64::INFINITY, f64::INFINITY);
    let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in loops.iter().flatten() {
        lo = (lo.0.fmin(p.0), lo.1.fmin(p.1));
        hi = (hi.0.fmax(p.0), hi.1.fmax(p.1));
    }
    if !(hi.0 > lo.0 && hi.1 > lo.1) {
        return Err("the text has no visible characters in this font".into());
    }
    let pad = (hi.1 - lo.1) * 0.04;
    let (tw, th) = (hi.0 - lo.0 + 2.0 * pad, hi.1 - lo.1 + 2.0 * pad);
    let (w, h) = text_pixels(tw / th, text.split('\n').count());
    let boxes: Vec<(f64, f64, f64, f64)> = loops
        .iter()
        .map(|l| l.iter().fold((f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY), |b, p| (b.0.fmin(p.0), b.1.fmin(p.1), b.2.fmax(p.0), b.3.fmax(p.1))))
        .collect();
    let img = draw(w, h, |x, y| {
        let p = (x * th + lo.0 - pad, y * th + lo.1 - pad);
        let odd = loops.iter().zip(&boxes).filter(|(l, b)| p.0 >= b.0 && p.0 <= b.2 && p.1 >= b.1 && p.1 <= b.3 && inside(p, l)).count() % 2 == 1;
        odd.then_some(color)
    });
    Ok(TextImage { texture: Texture::from_image("text", img), aspect: w as f64 / h as f64 })
}
