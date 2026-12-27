//! What a picture shows besides the shaded model: the mesh drawn over it, plain clay instead of
//! the materials, bones and joints, or colours for texel density. Written after the view's name (`iso+wire`,
//! `front+clay+tris`, `quad+density=512`) or in a camera's `mode`.

use super::photo::{Light, Photo, MAX_SAMPLES};
use super::{covers, edge_fn, Framebuffer, Marks, RenderTri};
use crate::fmath::Fmath;
use crate::mesh::PolyMesh;
use crate::texel;
use crate::units::Unit;

/// Which mesh lines a picture shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wire {
    #[default]
    None,
    /// The edges of the polygons.
    Edges,
    /// Those and the diagonals: the triangles a game engine draws.
    Triangles,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewStyle {
    pub wire: Wire,
    pub clay: bool,
    /// Colour the surface by texel density; the wanted density in pixels per metre (0: the median).
    pub density: Option<f64>,
    /// Colour the surface by how far its image is magnified on the screen (eye camera only).
    pub blur: bool,
    /// A photo with real light instead of the quick preview.
    pub photo: Option<Photo>,
    /// Draw bones, the axes of joints and sockets over the model.
    pub rig: bool,
    /// Rendered this many times larger and averaged down.
    pub(super) over: usize,
    /// Side of a checker square, in image pixels.
    pub(super) square: f32,
    per_metre: f64,
    assumed: bool,
}

impl Default for ViewStyle {
    fn default() -> Self {
        Self { wire: Wire::None, clay: false, density: None, blur: false, photo: None, rig: false, over: 1, square: 64.0, per_metre: 1.0, assumed: false }
    }
}

/// The overlay of bones, joints and sockets.
pub(super) fn is_rig(word: &str) -> bool {
    matches!(word.to_ascii_lowercase().as_str(), "rig" | "bones" | "joints" | "sockets")
}

pub const STYLE_NAMES: &str = "photo, photo=SAMPLES, light=studio|soft|dark|sun|sunset|overcast, exposure=STOPS, wire, tris, clay, rig, density, density=PX_PER_METRE";

impl ViewStyle {
    /// Split `iso+wire` into the view's name and its style.
    pub fn split(view: &str) -> Result<(String, Self), String> {
        let mut parts = view.split('+').map(str::trim);
        let name = parts.next().unwrap_or_default().to_string();
        let mut style = Self::default();
        for p in parts {
            style.add(p)?;
        }
        if style.blur {
            return Err("+blur needs an eye camera: camera={eye:[x,y,z], look:[x,y,z], size:[w,h], mode:\"blur\"}".into());
        }
        Ok((name, style))
    }

    /// Add one overlay by name.
    pub fn add(&mut self, word: &str) -> Result<(), String> {
        let word = word.to_ascii_lowercase();
        let (key, value) = word.split_once('=').map_or((word.as_str(), None), |(k, v)| (k.trim(), Some(v.trim())));
        match (key, value) {
            ("wire" | "wireframe" | "edges", None) => self.wire = Wire::Edges,
            ("tris" | "triangles", None) => self.wire = Wire::Triangles,
            ("clay", None) => self.clay = true,
            ("blur", None) => self.blur = true,
            (w, None) if is_rig(w) => self.rig = true,
            ("density" | "texels", None) => self.density = Some(0.0),
            ("density" | "texels", Some(v)) => {
                self.density = Some(v.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0).ok_or_else(|| format!("overlay density={v}: expected pixels per metre, e.g. density=512"))?);
            }
            ("photo" | "render" | "beauty", None) => {
                self.photo.get_or_insert_with(Photo::default);
            }
            ("photo" | "samples", Some(v)) => {
                let n = v.parse::<usize>().ok().filter(|n| (1..=MAX_SAMPLES).contains(n)).ok_or_else(|| format!("overlay {key}={v}: expected 1 to {MAX_SAMPLES} light paths per pixel, e.g. photo=256"))?;
                self.photo.get_or_insert_with(Photo::default).samples = n;
            }
            ("light", Some(v)) => self.photo.get_or_insert_with(Photo::default).light = Light::parse(v)?,
            ("exposure", Some(v)) => {
                let stops = v.parse::<f64>().ok().filter(|v| (-10.0..=10.0).contains(v)).ok_or_else(|| format!("overlay exposure={v}: expected -10 to 10 stops, e.g. exposure=0.5"))?;
                self.photo.get_or_insert_with(Photo::default).exposure = stops;
            }
            _ => return Err(format!("unknown overlay '{word}' (use {STYLE_NAMES}, e.g. \"iso+wire\")")),
        }
        if self.clay && (self.density.is_some() || self.blur) {
            return Err("clay hides the images that density and blur show; use one of them".into());
        }
        if self.photo.is_some() && (self.density.is_some() || self.blur || self.rig) {
            return Err("density, blur and rig are drawn in the quick preview; leave out photo, light and exposure".into());
        }
        Ok(())
    }

    pub fn is_plain(&self) -> bool {
        self.wire == Wire::None && !self.clay && self.density.is_none() && !self.blur && self.photo.is_none() && !self.rig
    }

    pub fn describe(&self) -> String {
        let mut out = self.photo.map_or_else(|| String::from("shaded"), |p| p.describe());
        match self.wire {
            Wire::None => {}
            Wire::Edges => out.push_str("+wire"),
            Wire::Triangles => out.push_str("+tris"),
        }
        if self.clay {
            out.push_str("+clay");
        }
        if self.density.is_some() {
            out.push_str("+density");
        }
        if self.blur {
            out.push_str("+blur");
        }
        if self.rig {
            out.push_str("+rig");
        }
        out
    }

    /// Settle what depends on the model: smoother lines by averaging, and the wanted density.
    pub(super) fn prepare(&mut self, mesh: &PolyMesh, unit: Unit) {
        self.over = 2;
        self.per_metre = 1.0 / unit.meters_per_unit();
        if self.density.is_some() || self.blur {
            let d = texel::measure([(mesh, None)], texel::ASSUMED_SIDE);
            self.assumed = d.as_ref().is_some_and(|d| d.assumed);
            if self.density == Some(0.0) {
                self.density = Some(d.map_or(1.0, |d| d.median) * self.per_metre);
            }
        }
    }

    /// Pick the checker so that about fifty squares fit across a picture of `px` pixels.
    pub(super) fn fit_square(&mut self, mesh: &PolyMesh, px: usize) {
        // A picture smaller than 512 px gets fewer, larger squares.
        self.fit_square_for(mesh.aabb().size().len() * (512.0 / px.max(1) as f64).fmax(1.0));
    }

    /// The same for a picture `span` model units wide.
    pub(super) fn fit_square_for(&mut self, span: f64) {
        let Some(want) = self.density else { return };
        let across = span / 45.0;
        let texels = (want / self.per_metre * across).fmax(1.0);
        self.square = 2f64.fpowf((texels.fln() / std::f64::consts::LN_2).round().clamp(3.0, 13.0)) as f32;
    }

    /// Colour of a face with `density` pixels per model unit.
    fn tone(&self, density: f64) -> [f32; 3] {
        texel::heat(density * self.per_metre / self.density.unwrap_or(1.0).fmax(1e-9))
    }
}

const CLAY: [f32; 3] = [0.74, 0.73, 0.71];
/// Surface without an image position.
const BARE: [f32; 3] = [0.55, 0.55, 0.57];

/// Replace the materials of `tris` by clay or by density colours.
pub(super) fn repaint(mesh: &PolyMesh, tris: &mut [RenderTri], style: &ViewStyle) {
    let mut last = (usize::MAX, BARE, None);
    for t in tris {
        t.tex = None;
        t.emissive = [0.0; 3];
        t.gloss = [0.0, 0.7];
        if style.clay {
            t.base = CLAY;
            continue;
        }
        if t.face != last.0 {
            let texels = texel::corner_texels(mesh, t.face, texel::ASSUMED_SIDE);
            let tone = texel::face_texels(mesh, t.face, texel::ASSUMED_SIDE).map_or(BARE, |f| style.tone(f.density));
            last = (t.face, tone, texels);
        }
        t.base = last.1;
        t.checker = last.2.as_ref().map(|px| t.corners.map(|c| [px[c][0] as f32, px[c][1] as f32]));
    }
}

/// How strongly squares of `side` image pixels show when a screen pixel covers `per_px` of them:
/// too small to see, they fade out instead of flickering.
pub(super) fn checker_contrast(side: f32, per_px: f32) -> f32 {
    0.34 * ((side / per_px.fmax(1e-6) - 2.0) / 4.0).clamp(0.0, 1.0)
}

/// Brightness of the checker at an image position.
pub(super) fn checker_tone(at: [f32; 2], side: f32, contrast: f32) -> f32 {
    let odd = ((at[0] / side).floor() as i64 + (at[1] / side).floor() as i64) & 1;
    1.0 + if odd == 0 { contrast * 0.4 } else { -contrast }
}

pub(super) fn draw_checker(fb: &mut Framebuffer, p: [[f32; 3]; 3], vp: (i32, i32, i32, i32), texels: &[[f32; 2]; 3], side: f32, shade: impl Fn([f32; 3]) -> [f32; 3]) {
    let area = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs();
    let screen = area([p[0][0], p[0][1]], [p[1][0], p[1][1]], [p[2][0], p[2][1]]);
    let contrast = checker_contrast(side, (area(texels[0], texels[1], texels[2]) / screen.fmax(1e-6)).sqrt());
    fb.raster_tri_shaded(p, vp, true, |b1, b2| {
        let b = [1.0 - b1 - b2, b1, b2];
        let at = std::array::from_fn(|k| texels[0][k] * b[0] + texels[1][k] * b[1] + texels[2][k] * b[2]);
        let k = checker_tone(at, side, contrast);
        let c = shade(b);
        Some([c[0] * k, c[1] * k, c[2] * k, 1.0])
    });
}

/// Draw the marked sides (`bits`) of screen triangles over the picture. Each triangle inks its own
/// pixels near its sides, so lines behind the surface stay hidden whatever the scale of the model.
/// `reach(z)` is the largest depth that still counts as the surface at depth `z`.
pub(super) fn draw_mesh_lines(fb: &mut Framebuffer, tris: impl Iterator<Item = ([[f32; 3]; 3], u8)>, vp: (i32, i32, i32, i32), over: f32, reach: impl Fn(f32) -> f32) {
    let (w, h) = ((vp.2 - vp.0).max(0) as usize, (vp.3 - vp.1).max(0) as usize);
    if w * h == 0 {
        return;
    }
    let mut ink = vec![0.0f32; w * h];
    let half = 0.55 * over;
    for (p, bits) in tris {
        if bits == 0 {
            continue;
        }
        let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        if area.abs() < 1e-4 {
            continue;
        }
        let (lo, hi) = ([0, 1].map(|k| p[0][k].fmin(p[1][k]).fmin(p[2][k]).floor() as i32), [0, 1].map(|k| p[0][k].fmax(p[1][k]).fmax(p[2][k]).ceil() as i32));
        let (sign, inv) = (area.signum(), 1.0 / area);
        let long: [f32; 3] = std::array::from_fn(|k| { let q = p[(k + 1) % 3]; (q[0] - p[k][0]).fhypot(q[1] - p[k][1]).fmax(1e-6) });
        for y in lo[1].max(vp.1)..=hi[1].min(vp.3 - 1) {
            for x in lo[0].max(vp.0)..=hi[0].min(vp.2 - 1) {
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                if !covers(p[0], p[1], p[2], sign, cx, cy) {
                    continue;
                }
                let e = [edge_fn(p[0], p[1], cx, cy), edge_fn(p[1], p[2], cx, cy), edge_fn(p[2], p[0], cx, cy)];
                let near = (0..3).filter(|k| bits >> k & 1 != 0).fold(f32::MAX, |m, k| m.fmin(e[k].abs() / long[k]));
                let cover = (half + 0.5 - near).clamp(0.0, 1.0);
                if cover <= 0.0 {
                    continue;
                }
                let z = p[0][2] + e[2] * inv * (p[1][2] - p[0][2]) + e[0] * inv * (p[2][2] - p[0][2]);
                if z > reach(fb.zbuf[y as usize * fb.w + x as usize]) {
                    continue;
                }
                let i = (y - vp.1) as usize * w + (x - vp.0) as usize;
                ink[i] = ink[i].fmax(cover);
            }
        }
    }
    // Light lines on a dark model, dark ones otherwise; on very dark spots always light.
    let lum = |c: &[u8]| (0.30 * c[0] as f32 + 0.59 * c[1] as f32 + 0.11 * c[2] as f32) / 255.0;
    let (mut shown, mut bright, mut inked) = (0.0f32, 0.0f32, 0.0f32);
    for (i, k) in ink.iter().enumerate() {
        let j = (i / w + vp.1 as usize) * fb.w + i % w + vp.0 as usize;
        if fb.zbuf[j] < 1.5 || *k > 0.0 {
            shown += 1.0;
            bright += lum(&fb.rgb[j * 3..j * 3 + 3]);
            inked += k;
        }
    }
    let dark_model = bright / shown.fmax(1.0) < 0.36;
    // A dense mesh would drown the picture: the more of it is line, the fainter the lines.
    let strength = 0.88 * (0.30 / (inked / shown.fmax(1.0)).fmax(1e-6)).clamp(0.28, 1.0);
    for (i, k) in ink.iter().enumerate().filter(|(_, k)| **k > 0.0) {
        let j = ((i / w + vp.1 as usize) * fb.w + i % w + vp.0 as usize) * 3;
        let px = &mut fb.rgb[j..j + 3];
        let line = if dark_model || lum(px) < 0.17 { [226.0, 236.0, 246.0] } else { [16.0, 22.0, 32.0] };
        for (c, l) in px.iter_mut().zip(line) {
            *c = (*c as f32 + (l - *c as f32) * k * strength).round() as u8;
        }
    }
}

/// Average blocks of `k` x `k` pixels.
pub(super) fn shrink(rgb: &[u8], w: usize, h: usize, k: usize) -> Vec<u8> {
    if k <= 1 {
        return rgb.to_vec();
    }
    let (ow, oh) = (w / k, h / k);
    let mut out = Vec::with_capacity(ow * oh * 3);
    for y in 0..oh {
        for x in 0..ow {
            for c in 0..3 {
                let sum: u32 = (0..k * k).map(|i| rgb[((y * k + i / k) * w + x * k + i % k) * 3 + c] as u32).sum();
                out.push(((sum + (k * k / 2) as u32) / (k * k) as u32) as u8);
            }
        }
    }
    out
}

/// Three figures at most: 47.3, 512, 2048.
fn short(v: f64) -> String {
    if v < 10.0 { format!("{v:.1}") } else { format!("{v:.0}") }
}

/// Explain the colours of a density or blur picture in its lower left corner. `sharp`: share of
/// the picture that is not magnified (blur only).
pub(super) fn draw_legend(rgb: &mut Vec<u8>, w: usize, h: usize, style: &ViewStyle, sharp: Option<f64>, marks: &Marks) {
    let mut rows = legend_rows(style, sharp).unwrap_or_default();
    if style.rig {
        rows.extend(marks.legend());
    }
    if rows.is_empty() {
        return;
    }
    let px = (h.min(w) / 400).clamp(2, 4) as i32;
    let mut fb = Framebuffer { w, h, rgb: std::mem::take(rgb), zbuf: Vec::new(), frags: Vec::new() };
    let mut y = h as i32 - 6 * px - rows.len() as i32 * 7 * px;
    let wide = rows.iter().map(|r| r.1.len() as i32 * 4 + 8).max().unwrap_or(0) * px;
    for dy in 0..(rows.len() as i32 * 7 + 3) * px {
        for dx in 0..wide + 2 * px {
            fb.set_px(4 * px + dx, y - 3 * px + dy, 250, 251, 253);
        }
    }
    for (swatch, text) in rows {
        let mut x = 6 * px;
        if let Some(c) = swatch {
            let c = c.map(|v| (v * 235.0) as u8);
            for dy in 0..5 * px {
                for dx in 0..6 * px {
                    fb.set_px(x + dx, y + dy, c[0], c[1], c[2]);
                }
            }
            x += 8 * px;
        }
        fb.draw_text(x, y, &text, px, [44, 52, 68]);
        y += 7 * px;
    }
    *rgb = fb.rgb;
}

type LegendRow = (Option<[f32; 3]>, String);

fn legend_rows(style: &ViewStyle, sharp: Option<f64>) -> Option<Vec<LegendRow>> {
    let mut rows: Vec<LegendRow> = Vec::new();
    if style.blur {
        let s = (sharp.unwrap_or(1.0) * 100.0).round();
        rows.push((None, format!("SHARP {s:.0} PCT  BLURRED {:.0} PCT", 100.0 - s)));
        for (k, t) in [(1.0, "1 IMAGE PX OR MORE PER SCREEN PX"), (0.5, "1 IMAGE PX = 2 X 2 SCREEN PX"), (0.25, "1 IMAGE PX = 4 X 4 OR MORE")] {
            rows.push((Some(texel::heat(k)), t.into()));
        }
    } else {
        let want = style.density?;
        for (k, note) in [(0.25, " OR LESS"), (0.5, ""), (1.0, " PX/M"), (2.0, ""), (4.0, " OR MORE")] {
            rows.push((Some(texel::heat(k)), format!("{}{note}", short(want * k))));
        }
        rows.push((None, format!("SQUARE = {:.0} PX", style.square)));
    }
    if style.assumed {
        rows.push((None, format!("NO IMAGE YET = {} PX TAKEN", texel::ASSUMED_SIDE)));
    }
    Some(rows)
}
