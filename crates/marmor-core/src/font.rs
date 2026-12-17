//! Text from TrueType / OpenType fonts (parity backlog C5): glyph outlines (quadratic and cubic
//! contours, holes), layout with advances, legacy `kern` kerning, several lines and alignment,
//! extruded into a closed solid, optionally bevelled or laid along a path.
//!
//! The built-in block font of [`crate::primitives::make_text_3d`] stays the default; this module
//! is used when a font file is given.

use crate::fmath::Fmath;
use crate::boolean::BoolOp;
use crate::curves::make_extrude_2d_with_holes;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::scene::Scene;
use std::path::Path;

/// Horizontal alignment of each line (Blender's Align X). Justify and Flush need a text box with
/// a width; without one they lay out like Left, as in Blender.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
    Flush,
}

impl Align {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "left" => Ok(Self::Left),
            "center" | "centre" | "middle" => Ok(Self::Center),
            "right" => Ok(Self::Right),
            "justify" => Ok(Self::Justify),
            "flush" => Ok(Self::Flush),
            other => Err(format!("unknown align '{other}' (left, center, right, justify, flush)")),
        }
    }
}

/// Vertical alignment (Blender's Align Y).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignY {
    TopBaseline,
    Top,
    Center,
    BottomBaseline,
    Bottom,
}

impl AlignY {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "top_baseline" | "baseline" => Ok(Self::TopBaseline),
            "top" => Ok(Self::Top),
            "center" | "centre" | "middle" => Ok(Self::Center),
            "bottom_baseline" => Ok(Self::BottomBaseline),
            "bottom" => Ok(Self::Bottom),
            other => Err(format!("unknown align_y '{other}' (top_baseline, top, center, bottom_baseline, bottom)")),
        }
    }
}

/// What happens to text that does not fit the text boxes (Blender's Overflow).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overflow {
    None,
    Scale,
    Truncate,
}

impl Overflow {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "none" | "overflow" => Ok(Self::None),
            "scale" | "scale_to_fit" => Ok(Self::Scale),
            "truncate" => Ok(Self::Truncate),
            other => Err(format!("unknown overflow '{other}' (none, scale, truncate)")),
        }
    }
}

/// A text box in model units (Blender's Text Boxes: x, y of the top-left corner, width, height;
/// width 0 = no wrapping, height 0 = unlimited).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TextBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Per-character formatting (Blender's character Bold / Italic / Underline / Small Caps).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CharStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub small_caps: bool,
}

/// Layout and geometry options. Lengths follow Blender's Text object: `size` is Blender's Size
/// (the font's bounding box, from its lowest descender to its highest ascender, is `size` tall),
/// spacings and the underline are in units of `size`.
#[derive(Debug, Clone)]
pub struct TextOptions {
    /// Font size (Blender's Size).
    pub size: f64,
    /// Extrusion depth along +Z (0 = flat is not allowed: text is a solid).
    pub depth: f64,
    /// Character spacing (Blender's): above 1 adds `(spacing - 1) / 2` of the size after each
    /// character, below 1 scales each advance.
    pub spacing: f64,
    /// Multiplies the advance of spaces (Blender's Word Spacing).
    pub word_spacing: f64,
    /// Baseline-to-baseline distance in units of the size (Blender's Line Spacing).
    pub line_spacing: f64,
    pub align: Align,
    pub align_y: AlignY,
    /// Blender's Offset X / Y (model units).
    pub offset: (f64, f64),
    /// Blender's Shear: x += shear * y in each glyph.
    pub shear: f64,
    /// Text boxes (empty = none); text flows from one to the next.
    pub boxes: Vec<TextBox>,
    pub overflow: Overflow,
    pub small_caps_scale: f64,
    /// Underline position and thickness in units of the size (Blender's defaults 0 and 0.05).
    pub underline_position: f64,
    pub underline_height: f64,
    /// Formatting per character of the text (after `\n` is turned into a newline); characters
    /// past the end use the default style.
    pub styles: Vec<CharStyle>,
    /// Font files for bold / italic / bold-italic characters (the regular font when absent).
    pub bold_font: Option<Vec<u8>>,
    pub italic_font: Option<Vec<u8>>,
    pub bold_italic_font: Option<Vec<u8>>,
    /// Points per curved segment of the outline (Blender's resolution).
    pub segs: usize,
    /// Bevel width on the front and back outline edges (0 = none) and its segments.
    pub bevel: f64,
    pub bevel_segs: usize,
    /// Apply the font's kerning (`kern` table, else GPOS pair adjustments). Blender applies none.
    pub kerning: bool,
    /// With a path: bend the glyph outlines along it (Blender's Curve modifier on the text,
    /// deform axis +X) instead of placing them rigidly (Text on Curve).
    pub bend: bool,
    /// Blender's Geometry settings (extrude, round bevel, offset, fill mode); `None` = Marmor's
    /// extrusion over [0, depth] with the inward `bevel`.
    pub geom: Option<TextGeom>,
}

impl Default for TextOptions {
    fn default() -> Self {
        Self {
            size: 1.0,
            depth: 0.1,
            spacing: 1.0,
            word_spacing: 1.0,
            line_spacing: 1.0,
            align: Align::Left,
            align_y: AlignY::TopBaseline,
            offset: (0.0, 0.0),
            shear: 0.0,
            boxes: Vec::new(),
            overflow: Overflow::None,
            small_caps_scale: 0.75,
            underline_position: 0.0,
            underline_height: 0.05,
            styles: Vec::new(),
            bold_font: None,
            italic_font: None,
            bold_italic_font: None,
            segs: 6,
            bevel: 0.0,
            bevel_segs: 1,
            kerning: false,
            bend: false,
            geom: None,
        }
    }
}

pub const MAX_TEXT_CHARS: usize = 512;
const MAX_FONT_BYTES: u64 = 64 * 1024 * 1024;

/// Read a font file the way `load()` reads meshes: an attached asset first, else the file system
/// when the scene allows it (inside `fs_import_root` when one is set).
pub fn read_font_bytes(scene: &Scene, path_or_key: &str) -> Result<Vec<u8>, String> {
    if let Some(bytes) = scene.assets.get(path_or_key) {
        return Ok(bytes.clone());
    }
    if !scene.allow_fs_import {
        return Err(format!(
            "filesystem import disabled (--no-fs, sandboxed server or WASM); attach the font file as an asset named '{path_or_key}' (request assets, or session.insertAsset(name, bytes) in JavaScript)"
        ));
    }
    let target = Path::new(path_or_key);
    let file = if let Some(root) = &scene.fs_import_root {
        let canon_root = std::fs::canonicalize(root).map_err(|e| format!("invalid filesystem import root '{}': {e}", root.display()))?;
        let canon = std::fs::canonicalize(target).map_err(|e| format!("cannot resolve font path '{path_or_key}': {e}"))?;
        if !canon.starts_with(&canon_root) {
            return Err(format!("font path '{path_or_key}' escapes allowed directory '{}'", root.display()));
        }
        canon
    } else {
        target.to_path_buf()
    };
    let len = std::fs::metadata(&file).map_err(|e| format!("cannot read font '{path_or_key}': {e}"))?.len();
    if len > MAX_FONT_BYTES {
        return Err(format!("font '{path_or_key}' is larger than 64 MB"));
    }
    std::fs::read(&file).map_err(|e| format!("cannot read font '{path_or_key}': {e}"))
}

/// Contours of one glyph in font units, flattened.
struct Flatten {
    segs: usize,
    contours: Vec<Vec<(f64, f64)>>,
    cur: Vec<(f64, f64)>,
}

impl Flatten {
    fn last(&self) -> (f64, f64) {
        self.cur.last().copied().unwrap_or((0.0, 0.0))
    }
    fn finish(&mut self) {
        let mut c = std::mem::take(&mut self.cur);
        while c.len() > 1 && same(c[0], c[c.len() - 1]) {
            c.pop();
        }
        c.dedup_by(|a, b| same(*a, *b));
        if c.len() >= 3 && area(&c).abs() > 1e-9 {
            self.contours.push(c);
        }
    }
}

fn same(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
}

impl ttf_parser::OutlineBuilder for Flatten {
    fn move_to(&mut self, x: f32, y: f32) {
        if !self.cur.is_empty() {
            self.finish();
        }
        self.cur.push((x as f64, y as f64));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.cur.push((x as f64, y as f64));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let p0 = self.last();
        let (c, p) = ((x1 as f64, y1 as f64), (x as f64, y as f64));
        for i in 1..=self.segs {
            let t = i as f64 / self.segs as f64;
            let u = 1.0 - t;
            self.cur.push((u * u * p0.0 + 2.0 * u * t * c.0 + t * t * p.0, u * u * p0.1 + 2.0 * u * t * c.1 + t * t * p.1));
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let p0 = self.last();
        let (c1, c2, p) = ((x1 as f64, y1 as f64), (x2 as f64, y2 as f64), (x as f64, y as f64));
        for i in 1..=self.segs {
            let t = i as f64 / self.segs as f64;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.cur.push((a * p0.0 + b * c1.0 + c * c2.0 + d * p.0, a * p0.1 + b * c1.1 + c * c2.1 + d * p.1));
        }
    }
    fn close(&mut self) {
        self.finish();
    }
}

fn area(c: &[(f64, f64)]) -> f64 {
    let n = c.len();
    (0..n).map(|i| c[i].0 * c[(i + 1) % n].1 - c[(i + 1) % n].0 * c[i].1).sum::<f64>() * 0.5
}

fn inside(p: (f64, f64), poly: &[(f64, f64)]) -> bool {
    let n = poly.len();
    let mut c = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            c = !c;
        }
        j = i;
    }
    c
}

/// A point strictly inside the contour, for containment tests (a vertex can lie on another
/// contour of the same glyph).
fn probe(c: &[(f64, f64)]) -> (f64, f64) {
    // Midpoint of the first edge nudged a little to the inside.
    let s = area(c).signum();
    for i in 0..c.len() {
        let (a, b) = (c[i], c[(i + 1) % c.len()]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = dx.fhypot(dy);
        if l < 1e-9 {
            continue;
        }
        let m = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
        let eps = (l * 1e-3).fmin(1e-3);
        let q = (m.0 - s * dy / l * eps, m.1 + s * dx / l * eps);
        if inside(q, c) {
            return q;
        }
    }
    c[0]
}

/// A closed 2D outline.
type Contour = Vec<(f64, f64)>;

/// Outer contours with their holes, by even-odd nesting.
fn nest(contours: Vec<Contour>) -> Vec<(Contour, Vec<Contour>)> {
    let probes: Vec<(f64, f64)> = contours.iter().map(|c| probe(c)).collect();
    let n = contours.len();
    let parents: Vec<Vec<usize>> = (0..n).map(|i| (0..n).filter(|&j| j != i && inside(probes[i], &contours[j])).collect()).collect();
    let depth: Vec<usize> = parents.iter().map(Vec::len).collect();
    let mut groups: Vec<(usize, Vec<usize>)> = (0..n).filter(|&i| depth[i] % 2 == 0).map(|i| (i, Vec::new())).collect();
    for i in (0..n).filter(|&i| depth[i] % 2 == 1) {
        // The hole belongs to the containing outer one level up.
        if let Some(&o) = parents[i].iter().find(|&&j| depth[j] + 1 == depth[i]) {
            if let Some(g) = groups.iter_mut().find(|g| g.0 == o) {
                g.1.push(i);
            }
        }
    }
    groups.into_iter().map(|(o, hs)| (contours[o].clone(), hs.into_iter().map(|h| contours[h].clone()).collect())).collect()
}

fn segs_cross(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let o = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    let (d1, d2, d3, d4) = (o(a, b, c), o(a, b, d), o(c, d, a), o(c, d, b));
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

/// True when contours of a glyph cross each other (overlapping components, as in some accented
/// or variable fonts): nesting cannot describe that, the pieces are unioned instead.
fn contours_cross(cs: &[Vec<(f64, f64)>]) -> bool {
    for i in 0..cs.len() {
        for j in i + 1..cs.len() {
            let (a, b) = (&cs[i], &cs[j]);
            for k in 0..a.len() {
                let (p, q) = (a[k], a[(k + 1) % a.len()]);
                for l in 0..b.len() {
                    if segs_cross(p, q, b[l], b[(l + 1) % b.len()]) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// One placed glyph (or a run of underline): contours in model units (XY), already positioned.
pub struct PlacedGlyph {
    pub ch: char,
    pub contours: Vec<Vec<(f64, f64)>>,
    /// True for an underline run (welded underline quads of neighbouring characters).
    pub underline: bool,
}

/// One font face with Blender's vfont scale: glyph coordinates are font units divided by the
/// height of the font's bounding box (`head` yMin..yMax), so Size 1 makes that box 1 tall.
struct VFont<'a> {
    face: ttf_parser::Face<'a>,
    scale: f64,
    segs: usize,
}

impl<'a> VFont<'a> {
    fn parse(bytes: &'a [u8], segs: usize) -> Result<Self, String> {
        let face = ttf_parser::Face::parse(bytes, 0).map_err(|e| format!("cannot read the font: {e}"))?;
        let bb = face.global_bounding_box();
        let h = bb.y_max as f64 - bb.y_min as f64;
        let scale = if h != 0.0 { 1.0 / h } else { 1.0 / 1000.0 };
        Ok(Self { face, scale, segs })
    }

    /// FreeType's ascender / descender: `hhea`, else OS/2 typographic, else OS/2 Windows.
    fn asc_desc(&self) -> (f64, f64) {
        let h = self.face.tables().hhea;
        if h.ascender != 0 || h.descender != 0 {
            return (h.ascender as f64, h.descender as f64);
        }
        if let Some(os2) = self.face.tables().os2 {
            let (a, d) = (os2.typographic_ascender(), os2.typographic_descender());
            if a != 0 || d != 0 {
                return (a as f64, d as f64);
            }
            return (os2.windows_ascender() as f64, os2.windows_descender() as f64);
        }
        (0.0, 0.0)
    }

    /// Blender's (ascent, descent, em_ratio) in glyph units.
    fn metrics(&self) -> (f64, f64, f64) {
        let (a, d) = self.asc_desc();
        let complete = a != 0.0 && d != 0.0 && a != d;
        let bb = self.face.global_bounding_box();
        let h = bb.y_max as f64 - bb.y_min as f64;
        let (ascend_ratio, em_ratio) = if complete { (a / (a - d), if h != 0.0 { (a - d) / h } else { 1.0 }) } else { (0.8, 1.0) };
        let ascent = ascend_ratio * em_ratio;
        (ascent, em_ratio - ascent, em_ratio)
    }

    fn gid(&self, ch: char) -> Option<ttf_parser::GlyphId> {
        // Control characters read as a space (Blender's vfont data does the same).
        let ch = if (ch as u32) < 32 { ' ' } else { ch };
        self.face.glyph_index(ch)
    }

    /// Advance in glyph units (`None`: the font has no glyph).
    fn width(&self, ch: char) -> Option<f64> {
        self.gid(ch).map(|g| self.face.glyph_hor_advance(g).unwrap_or(0) as f64 * self.scale)
    }

    /// Flattened contours in glyph units.
    fn outline(&self, ch: char) -> Vec<Vec<(f64, f64)>> {
        let Some(g) = self.gid(ch) else { return Vec::new() };
        let mut fl = Flatten { segs: self.segs, contours: Vec::new(), cur: Vec::new() };
        self.face.outline_glyph(g, &mut fl);
        if !fl.cur.is_empty() {
            fl.finish();
        }
        let s = self.scale;
        fl.contours.into_iter().map(|c| c.into_iter().map(|(x, y)| (x * s, y * s)).collect()).collect()
    }

    /// Kerning between two characters in glyph units: the legacy `kern` table, else GPOS pair
    /// adjustments of the default script / language.
    fn kern(&self, a: char, b: char) -> f64 {
        let (Some(ga), Some(gb)) = (self.gid(a), self.gid(b)) else { return 0.0 };
        if let Some(kern) = self.face.tables().kern {
            let adj: i32 = kern
                .subtables
                .into_iter()
                .filter(|s| s.horizontal && !s.variable && !s.has_cross_stream)
                .filter_map(|s| s.glyphs_kerning(ga, gb))
                .map(i32::from)
                .sum();
            if adj != 0 {
                return adj as f64 * self.scale;
            }
        }
        gpos_pair_kern(&self.face, ga, gb).map_or(0.0, |v| v as f64 * self.scale)
    }
}

/// The x advance adjustment of the first glyph of a pair from GPOS pair-adjustment lookups of
/// the `kern` feature (any script), when the font has one.
fn gpos_pair_kern(face: &ttf_parser::Face, a: ttf_parser::GlyphId, b: ttf_parser::GlyphId) -> Option<i16> {
    use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
    let gpos = face.tables().gpos?;
    let mut total: Option<i16> = None;
    let mut seen: Vec<u16> = Vec::new();
    for feature in gpos.features {
        if &feature.tag.to_bytes() != b"kern" {
            continue;
        }
        for li in feature.lookup_indices {
            if seen.contains(&li) {
                continue;
            }
            seen.push(li);
            let Some(lookup) = gpos.lookups.get(li) else { continue };
            for sub in lookup.subtables.into_iter::<PositioningSubtable>() {
                let PositioningSubtable::Pair(pair) = sub else { continue };
                let Some(cov) = pair.coverage().get(a) else { continue };
                let v = match pair {
                    PairAdjustment::Format1 { sets, .. } => {
                        sets.get(cov).and_then(|set| set.get(b)).map(|(v1, _)| v1.x_advance)
                    }
                    PairAdjustment::Format2 { classes, matrix, .. } => {
                        let (c1, c2) = (classes.0.get(a), classes.1.get(b));
                        matrix.get((c1, c2)).map(|(v1, _)| v1.x_advance)
                    }
                };
                if let Some(v) = v {
                    // The first subtable that covers the pair wins (OpenType lookup rule).
                    total = Some(total.unwrap_or(0).saturating_add(v));
                    break;
                }
            }
        }
    }
    total
}

/// Blender's per-character layout record (`CharTrans`), offsets in glyph units.
#[derive(Debug, Clone, Copy, Default)]
struct CharTrans {
    ox: f64,
    oy: f64,
    rot: f64,
    linenr: usize,
    charnr: isize,
    wordnr: usize,
    do_break: bool,
    is_wrap: bool,
    is_overflow: bool,
    is_smallcaps: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct LineInfo {
    x_min: f64,
    x_max: f64,
    char_nr: isize,
    wspace_nr: isize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FitStatus {
    Init,
    Bisect,
    ScaleOnce,
    Done,
}

struct FitIter {
    iteration: i64,
    scale_to_fit: f64,
    bmin: f64,
    bmax: f64,
    word_wrap: bool,
    status: FitStatus,
}

struct Fonts<'a> {
    regular: VFont<'a>,
    bold: Option<VFont<'a>>,
    italic: Option<VFont<'a>>,
    bold_italic: Option<VFont<'a>>,
}

impl Fonts<'_> {
    fn of(&self, s: CharStyle) -> &VFont<'_> {
        let pick = match (s.bold, s.italic) {
            (true, false) => self.bold.as_ref(),
            (false, true) => self.italic.as_ref(),
            (true, true) => self.bold_italic.as_ref(),
            _ => None,
        };
        pick.unwrap_or(&self.regular)
    }
}

struct Ctx<'a> {
    fonts: Fonts<'a>,
    /// The text with a trailing '\0' (Blender lays out the terminator too).
    mem: Vec<char>,
    opts: &'a TextOptions,
    /// Blender's metrics of the regular font: ascent, descent, em ratio.
    metrics: (f64, f64, f64),
}

impl Ctx<'_> {
    fn style(&self, i: usize) -> CharStyle {
        self.opts.styles.get(i).copied().unwrap_or_default()
    }
    /// The character drawn at `i` (upper case for small caps).
    fn code(&self, i: usize) -> (char, bool) {
        let c = self.mem[i];
        if self.style(i).small_caps {
            let up = c.to_uppercase().next().unwrap_or(c);
            return (up, up != c);
        }
        (c, false)
    }
    fn width(&self, i: usize, smallcaps: bool) -> f64 {
        let (c, _) = self.code(i);
        if c == '\n' || c == '\0' {
            return 0.0;
        }
        let w = self.fonts.of(self.style(i)).width(c).unwrap_or(0.5 * self.metrics.2);
        if smallcaps {
            w * self.opts.small_caps_scale
        } else {
            w
        }
    }
}

fn safe_div(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        0.0
    } else {
        a / b
    }
}

fn scaled_box(b: TextBox, s: f64) -> TextBox {
    TextBox { x: b.x * s, y: b.y * s, w: b.w * s, h: b.h * s }
}

/// One pass of Blender's `vfont_to_curve` layout at the current scale-to-fit; returns the
/// character records and the font size used.
fn layout_pass(cx: &Ctx, it: &mut FitIter, path: Option<&BlPath>) -> (Vec<CharTrans>, f64) {
    let o = cx.opts;
    let mem = &cx.mem;
    let slen = mem.len() - 1;
    let font_size = o.size * it.scale_to_fit;
    let (xof_s, yof_s) = (safe_div(o.offset.0, font_size), safe_div(o.offset.1, font_size));
    let boxes: Vec<TextBox> = if o.boxes.is_empty() { vec![TextBox::default()] } else { o.boxes.clone() };
    let totbox = boxes.len();
    let mut i_textbox = vec![0usize; totbox + 1];
    let linedist = o.line_spacing;
    let mut curbox = 0usize;
    let mut tb = scaled_box(boxes[0], safe_div(1.0, font_size));
    let use_textbox = tb.w != 0.0;
    let (mut ox, mut oy) = (xof_s + tb.x, yof_s + tb.y);
    let contract = o.spacing < 1.0;
    let xtrax = if contract { o.spacing - 1.0 } else { 0.5 * o.spacing - 0.5 };
    let xw = |tw: f64| if contract { xtrax * tw } else { xtrax };
    let mut ct = vec![CharTrans::default(); slen + 1];
    let mut lineinfo = vec![LineInfo::default(); 2 * slen + 2];
    let (mut cnr, mut wsnr): (isize, isize) = (0, 0);
    let (mut lnr, mut wnr) = (0usize, 0usize);
    let mut last_line: Option<usize> = None;
    let (mut cur_len, mut longest) = (0.0f64, 0.0f64);
    let mut in_space = true;
    let mut twidth = 0.0;
    let mut i = 0usize;
    while i <= slen {
        let (code, smallcaps) = cx.code(i);
        if smallcaps {
            ct[i].is_smallcaps = true;
        }
        let is_space = matches!(code, ' ' | '\n' | '\r' | '\t');
        if is_space && !in_space {
            wnr += 1;
        }
        in_space = is_space;
        ct[i].wordnr = wnr;
        twidth = cx.width(i, ct[i].is_smallcaps);
        if tb.w != 0.0 && !ct[i].do_break && it.word_wrap {
            let x_available = xof_s + tb.w;
            let x_used = (ox - tb.x) + twidth;
            if x_used > x_available {
                let mut do_break = false;
                let mut j = i;
                while mem[j] != '\n' && !ct[j].do_break {
                    if j == 0 {
                        if i == slen {
                            tb.h = 0.0;
                        }
                        break;
                    }
                    if mem[j] == ' ' || mem[j] == '-' {
                        cnr -= (i - (j - 1)) as isize;
                        if mem[j] == ' ' {
                            wsnr -= 1;
                        }
                        if mem[j] == '-' {
                            wsnr += 1;
                        }
                        i = j - 1;
                        ox = ct[i].ox;
                        wnr = ct[i].wordnr;
                        ct[i + 1].do_break = true;
                        ct[i + 1].is_wrap = true;
                        do_break = true;
                        break;
                    }
                    j -= 1;
                }
                if do_break {
                    if tb.h == 0.0 {
                        ct[i + 1].is_overflow = true;
                    }
                    continue;
                }
            }
        }
        if code == '\n' || code == '\0' || ct[i].do_break {
            ct[i].ox = ox;
            ct[i].oy = oy;
            ct[i].linenr = lnr;
            ct[i].charnr = cnr;
            oy -= linedist;
            lineinfo[lnr] = LineInfo { x_min: (ox - xw(twidth)) - tb.x, x_max: tb.w, char_nr: cnr, wspace_nr: wsnr };
            if tb.h != 0.0 && -(oy - tb.y) > (tb.h - linedist) - yof_s {
                if totbox > curbox + 1 {
                    curbox += 1;
                    i_textbox[curbox] = i + 1;
                    tb = scaled_box(boxes[curbox], 1.0 / font_size);
                    oy = yof_s + tb.y;
                } else if last_line.is_none() {
                    last_line = Some(lnr + 1);
                    ct[i].is_overflow = true;
                }
            }
            cur_len += ox - (xof_s + tb.x);
            if ct[i].do_break {
                cur_len += twidth;
            } else {
                longest = longest.fmax(cur_len);
                cur_len = 0.0;
            }
            ox = xof_s + tb.x;
            lnr += 1;
            cnr = 0;
            wsnr = 0;
        } else if code == '\t' {
            ct[i].ox = ox;
            ct[i].oy = oy;
            ct[i].linenr = lnr;
            ct[i].charnr = cnr;
            cnr += 1;
            let tabfac = ox - (xof_s + tb.x) + 0.01;
            ox = xof_s + tb.x + 2.0 * (tabfac / 2.0).ceil();
        } else {
            ct[i].ox = ox;
            ct[i].oy = oy;
            ct[i].linenr = lnr;
            ct[i].charnr = cnr;
            cnr += 1;
            let wsfac = if code == ' ' {
                wsnr += 1;
                o.word_spacing
            } else {
                1.0
            };
            ox += twidth * wsfac + xw(twidth);
            if o.kerning && i + 1 < slen && !matches!(mem[i + 1], '\n' | '\0') {
                let (next, _) = cx.code(i + 1);
                let f = cx.fonts.of(cx.style(i));
                if std::ptr::eq(f, cx.fonts.of(cx.style(i + 1))) {
                    ox += f.kern(code, next);
                }
            }
        }
        i += 1;
    }
    cur_len += ox + twidth - (xof_s + tb.x);
    longest = longest.fmax(cur_len);

    // Horizontal alignment.
    match o.align {
        Align::Left => {}
        Align::Right | Align::Center => {
            let half = o.align == Align::Center;
            for li in lineinfo.iter_mut().take(lnr) {
                let w = (li.x_max - li.x_min) + xof_s;
                li.x_min = if half { w / 2.0 } else { w };
            }
            for c in ct.iter_mut() {
                c.ox += lineinfo[c.linenr].x_min;
            }
        }
        Align::Flush if use_textbox => {
            for li in lineinfo.iter_mut().take(lnr) {
                li.x_min = (li.x_max - li.x_min) + xof_s;
                if li.char_nr > 1 {
                    li.x_min /= (li.char_nr - 1) as f64;
                }
            }
            for c in ct.iter_mut() {
                c.ox += c.charnr as f64 * lineinfo[c.linenr].x_min;
            }
        }
        Align::Justify if use_textbox => {
            let mut curofs = 0.0;
            for i in 0..=slen {
                let mut j = i;
                while mem[j] != '\0' && mem[j] != '\n' && !ct[j].do_break && j < slen {
                    j += 1;
                }
                if mem[j] != '\n' && ct[j].do_break {
                    if mem[i] == ' ' {
                        let li = lineinfo[ct[i].linenr];
                        if li.wspace_nr != 0 {
                            curofs += ((li.x_max - li.x_min) + xof_s) / li.wspace_nr as f64;
                        }
                    }
                    ct[i].ox += curofs;
                }
                if mem[i] == '\n' || ct[i].do_break {
                    curofs = 0.0;
                }
            }
        }
        _ => {}
    }

    // Vertical alignment.
    let (ascent, descent, em_ratio) = cx.metrics;
    if o.align_y != AlignY::TopBaseline {
        if tb.h != 0.0 {
            for tb_index in 0..totbox {
                let i_tb = i_textbox[tb_index];
                let i_next = i_textbox[tb_index + 1];
                let last_filled = i_next == 0 || i_next == slen + 1;
                let first = i_tb;
                let last = if last_filled { slen } else { i_next - 1 };
                let mut lines = ct[last].linenr as f64 - ct[first].linenr as f64 + 1.0;
                if o.overflow == Overflow::Truncate && tb_index == totbox - 1 {
                    if let Some(ll) = last_line {
                        lines = ll as f64 - ct[first].linenr as f64;
                    }
                }
                tb = scaled_box(boxes[tb_index], 1.0 / font_size);
                let origin = 1.0;
                let yoff = match o.align_y {
                    AlignY::TopBaseline => 0.0,
                    AlignY::Top => origin - ascent,
                    AlignY::Center => ((em_ratio + (lines - 1.0) * linedist) * 0.5 - ascent) - tb.h * 0.5 + origin,
                    AlignY::BottomBaseline => origin + (lines - 1.0) * linedist - tb.h,
                    AlignY::Bottom => origin + (lines - 1.0) * linedist - tb.h + descent,
                };
                for c in &mut ct[first..=last] {
                    c.oy += yoff;
                }
                if last_filled {
                    break;
                }
            }
        } else {
            let l = lnr as f64;
            let yoff = match o.align_y {
                AlignY::TopBaseline => 0.0,
                AlignY::Top => -ascent,
                AlignY::Center => (em_ratio + (l - 1.0) * linedist) * 0.5 - ascent,
                AlignY::BottomBaseline => (l - 1.0) * linedist,
                AlignY::Bottom => (l - 1.0) * linedist + descent,
            };
            for c in ct.iter_mut() {
                c.oy += yoff;
            }
        }
    }

    // Text on a curve: each character's origin on the path, turned to its tangent.
    if let Some(p) = path {
        let sizefac = 1.0 / font_size;
        let minx = ct.iter().map(|c| c.ox).fold(f64::INFINITY, f64::fmin);
        let maxx = ct.iter().map(|c| c.ox).fold(f64::NEG_INFINITY, f64::fmax);
        let size_x = maxx - minx;
        let mut distfac = if size_x != 0.0 {
            let d = sizefac * p.total() / size_x;
            if d > 1.0 {
                1.0 / d
            } else {
                1.0
            }
        } else {
            0.0
        };
        let mut timeofs = 0.0;
        if distfac < 1.0 {
            match o.align {
                Align::Right => timeofs = 1.0 - distfac,
                Align::Center => timeofs = (1.0 - distfac) / 2.0,
                Align::Flush => distfac = 1.0,
                _ => {}
            }
        }
        if size_x != 0.0 {
            distfac /= size_x;
        }
        timeofs += distfac * o.offset.0;
        for (i, ch) in ct.iter_mut().enumerate().take(slen + 1) {
            let tw = cx.width(i, ch.is_smallcaps);
            let dtime = distfac * 0.5 * tw;
            let ctime = (timeofs + distfac * (ch.ox - minx)).clamp(0.0, 1.0);
            let (pos, _) = p.at(ctime);
            let (_, dir) = p.at(ctime + dtime);
            let rot = std::f64::consts::PI - dir.1.fatan2(dir.0);
            let (si, co) = rot.fsin_cos();
            let y = ch.oy;
            ch.ox = pos.0 * sizefac + si * y;
            ch.oy = pos.1 * sizefac + co * y;
            ch.rot = rot;
        }
    }

    // Scale to fit.
    if it.status == FitStatus::ScaleOnce {
        it.status = FitStatus::Done;
    } else if o.overflow != Overflow::Scale || (tb.h == 0.0 && tb.w == 0.0) {
        // Nothing to fit.
    } else if totbox == 1 && (tb.w == 0.0 || tb.h == 0.0) {
        if tb.w == 0.0 {
            if last_line.is_some_and(|ll| lnr > ll) {
                it.scale_to_fit = tb.h / (lnr as f64 * linedist);
                it.status = FitStatus::ScaleOnce;
                it.word_wrap = false;
            }
        } else if tb.h == 0.0 && longest > tb.w {
            it.scale_to_fit = tb.w / longest;
            it.status = FitStatus::ScaleOnce;
            it.word_wrap = false;
        }
    } else if it.status == FitStatus::Init {
        let valid = boxes[..=curbox].iter().all(|b| b.w != 0.0 && b.h != 0.0);
        if valid && last_line.is_some_and(|ll| lnr > ll) {
            it.bmax = 1.0;
            it.bmin = tb.h / (lnr as f64 * linedist);
            it.status = FitStatus::Bisect;
        }
    } else {
        let mut valid = false;
        if last_line.is_some_and(|ll| lnr > ll) {
            it.bmax = it.scale_to_fit;
        } else {
            it.bmin = it.scale_to_fit;
            valid = true;
        }
        it.scale_to_fit = (it.bmax + it.bmin) * 0.5;
        let left = it.iteration;
        it.iteration -= 1;
        if left == 0 || (it.bmax - it.bmin) < o.size * 0.0001 {
            if valid {
                it.status = FitStatus::Done;
            } else {
                it.scale_to_fit = it.bmin;
                it.status = FitStatus::ScaleOnce;
            }
        }
    }
    (ct, font_size)
}

/// A poly path as Blender's text-on-curve reads it (`BKE_where_on_path` on a poly curve):
/// position linear along the arc length, direction from the B-spline tangent of 4 points.
struct BlPath {
    pts: Vec<(f64, f64)>,
    accum: Vec<f64>,
    cyclic: bool,
}

impl BlPath {
    fn new(points: &[Vec3]) -> Result<Self, String> {
        let mut pts: Vec<(f64, f64)> = Vec::with_capacity(points.len());
        for p in points {
            let q = (p.x, p.y);
            if pts.last().is_none_or(|l: &(f64, f64)| (l.0 - q.0).fhypot(l.1 - q.1) > 1e-12) {
                pts.push(q);
            }
        }
        let cyclic = pts.len() > 2 && {
            let (a, b) = (pts[0], pts[pts.len() - 1]);
            (a.0 - b.0).fhypot(a.1 - b.1) <= 1e-12
        };
        if cyclic {
            pts.pop();
        }
        if pts.len() < 2 {
            return Err("path= needs at least 2 distinct points".into());
        }
        let n = pts.len();
        let seg = if cyclic { n } else { n - 1 };
        let mut accum = Vec::with_capacity(seg);
        let mut l = 0.0;
        for i in 0..seg {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            l += (b.0 - a.0).fhypot(b.1 - a.1);
            accum.push(l);
        }
        if l <= 1e-12 {
            return Err("path= has zero length".into());
        }
        Ok(Self { pts, accum, cyclic })
    }

    fn total(&self) -> f64 {
        self.accum[self.accum.len() - 1]
    }

    fn quad(&self, idx: usize) -> [(f64, f64); 4] {
        let (p, n) = (&self.pts, self.pts.len());
        if self.cyclic {
            let at = |k: isize| p[k.rem_euclid(n as isize) as usize];
            let i = idx as isize;
            return [at(i - 1), at(i), at(i + 1), at(i + 2)];
        }
        let p1 = idx;
        let p0 = idx.saturating_sub(1);
        let p2 = (idx + 1).min(n - 1);
        let p3 = (idx + 2).min(n - 1);
        [p[p0], p[p1], p[p2], p[p3]]
    }

    /// (position, direction) at path time `t` (0..1 of the length); the direction is the negated
    /// tangent, as Blender returns it.
    fn at(&self, mut t: f64) -> ((f64, f64), (f64, f64)) {
        if self.cyclic && !(0.0..=1.0).contains(&t) {
            t -= t.floor();
        }
        let seg = self.accum.len();
        let goal = t * self.total();
        let (idx, frac) = if t <= 0.0 || t >= 1.0 {
            let idx = (t.clamp(0.0, 1.0) * (seg - 1) as f64) as usize;
            let f = if idx == 0 { goal / self.accum[0] } else { (goal - self.accum[idx - 1]) / (self.accum[idx] - self.accum[idx - 1]) };
            (idx, f)
        } else {
            let k = self.accum.partition_point(|&a| a <= goal);
            let k = k.min(seg - 1);
            let f = if k == 0 { goal / self.accum[0] } else { (goal - self.accum[k - 1]) / (self.accum[k] - self.accum[k - 1]) };
            (k, f)
        };
        let q = self.quad(idx);
        let t2 = frac * frac;
        let w = [-0.5 * t2 + frac - 0.5, 1.5 * t2 - frac * 2.0, -1.5 * t2 + frac + 0.5, 0.5 * t2];
        let dir = (
            -(w[0] * q[0].0 + w[1] * q[1].0 + w[2] * q[2].0 + w[3] * q[3].0),
            -(w[0] * q[0].1 + w[1] * q[1].1 + w[2] * q[2].1 + w[3] * q[3].1),
        );
        let pos = (q[1].0 + (q[2].0 - q[1].0) * frac, q[1].1 + (q[2].1 - q[1].1) * frac);
        (pos, dir)
    }
}

/// Lay out `text` (lines split at `\n`, also the two characters `\` `n`) like Blender's Text
/// object: glyph outlines and the underline runs in model units, first baseline on y = 0.
pub fn layout(font: &[u8], text: &str, opts: &TextOptions) -> Result<Vec<PlacedGlyph>, String> {
    layout_on(font, text, opts, None)
}

fn other_font<'a>(b: &'a Option<Vec<u8>>, segs: usize, what: &str) -> Result<Option<VFont<'a>>, String> {
    b.as_deref().map(|b| VFont::parse(b, segs).map_err(|e| format!("{what}: {e}"))).transpose()
}

fn layout_on(font: &[u8], text: &str, opts: &TextOptions, path: Option<&[Vec3]>) -> Result<Vec<PlacedGlyph>, String> {
    let segs = opts.segs.clamp(1, 64);
    let regular = VFont::parse(font, segs)?;
    if !opts.size.is_finite() || opts.size <= 0.0 {
        return Err(format!("size must be > 0 (got {})", opts.size));
    }
    if !opts.spacing.is_finite() || opts.spacing < 0.0 || !opts.word_spacing.is_finite() || opts.word_spacing < 0.0 {
        return Err("spacing and word_spacing must be >= 0".into());
    }
    if !opts.line_spacing.is_finite() || opts.line_spacing <= 0.0 {
        return Err("line_spacing must be > 0".into());
    }
    for b in &opts.boxes {
        if ![b.x, b.y, b.w, b.h].iter().all(|v| v.is_finite()) || b.w < 0.0 || b.h < 0.0 {
            return Err("text boxes take finite x, y and width, height >= 0".into());
        }
    }
    let text = text.replace("\\n", "\n").replace('\r', "");
    if text.chars().filter(|c| !c.is_whitespace()).count() == 0 {
        return Err("text3d requires non-empty text".into());
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(format!("text3d exceeds {MAX_TEXT_CHARS} characters"));
    }
    let fonts = Fonts {
        bold: other_font(&opts.bold_font, segs, "bold font")?,
        italic: other_font(&opts.italic_font, segs, "italic font")?,
        bold_italic: other_font(&opts.bold_italic_font, segs, "bold italic font")?,
        regular,
    };
    let mut mem: Vec<char> = text.chars().collect();
    mem.push('\0');
    let metrics = fonts.regular.metrics();
    let cx = Ctx { fonts, mem, opts, metrics };
    let mut missing: Vec<char> = Vec::new();
    for i in 0..cx.mem.len() - 1 {
        let (c, _) = cx.code(i);
        if c != '\n' && cx.fonts.of(cx.style(i)).gid(c).is_none() && !missing.contains(&c) {
            missing.push(c);
        }
    }
    if !missing.is_empty() {
        let list: Vec<String> = missing.iter().map(|c| format!("'{}'", c.escape_default())).collect();
        return Err(format!("the font has no glyph for {}", list.join(", ")));
    }
    let bl_path = path.map(BlPath::new).transpose()?;
    let mut it = FitIter {
        iteration: (opts.boxes.len().max(1) * 20) as i64,
        scale_to_fit: 1.0,
        bmin: 0.0,
        bmax: 1.0,
        word_wrap: true,
        status: FitStatus::Init,
    };
    let (ct, fs) = loop {
        let r = layout_pass(&cx, &mut it, bl_path.as_ref());
        if !matches!(it.status, FitStatus::ScaleOnce | FitStatus::Bisect) {
            break r;
        }
    };
    build_glyphs(&cx, &ct, fs)
}

/// Blender's character build: shear, rotation, small caps, offset, size; underline quads welded
/// with their neighbours into runs.
fn build_glyphs(cx: &Ctx, ct: &[CharTrans], fs: f64) -> Result<Vec<PlacedGlyph>, String> {
    let o = cx.opts;
    let mem = &cx.mem;
    let slen = mem.len() - 1;
    let contract = o.spacing < 1.0;
    let xtrax = if contract { o.spacing - 1.0 } else { 0.5 * o.spacing - 0.5 };
    let xw = |tw: f64| if contract { xtrax * tw } else { xtrax };
    let mut out = Vec::new();
    // Underline runs: each a list of quads [bp0, bp1, bp2, bp3] (lower-left, lower-right,
    // upper-right, upper-left).
    let mut runs: Vec<Vec<[(f64, f64); 4]>> = Vec::new();
    let mut ul_prev: Option<usize> = None;
    for i in 0..slen {
        let c = ct[i];
        if o.overflow == Overflow::Truncate && c.is_overflow {
            break;
        }
        let (code, _) = cx.code(i);
        if code == '\n' {
            continue;
        }
        let style = cx.style(i);
        let font = cx.fonts.of(style);
        let (si, co) = c.rot.fsin_cos();
        let sc = if c.is_smallcaps { o.small_caps_scale } else { 1.0 };
        let contours: Vec<Vec<(f64, f64)>> = font
            .outline(code)
            .into_iter()
            .map(|cn| {
                cn.into_iter()
                    .map(|(mut x, mut y)| {
                        x += o.shear * y;
                        if c.rot != 0.0 {
                            let x0 = x;
                            x = co * x0 + si * y;
                            y = -si * x0 + co * y;
                        }
                        ((x * sc + c.ox) * fs, (y * sc + c.oy) * fs)
                    })
                    .collect()
            })
            .collect();
        if !contours.is_empty() {
            out.push(PlacedGlyph { ch: code, contours, underline: false });
        }
        if style.underline {
            let tw = cx.width(i, c.is_smallcaps);
            let next_ul = cx.style(i + 1).underline;
            let uloverlap =
                if i + 1 < slen && mem[i + 1] != '\n' && (mem[i + 1] != ' ' || next_ul) && !ct[i + 1].is_wrap { xw(tw) } else { 0.0 };
            let ulwidth = tw + uloverlap;
            let (xmin, xmax) = (c.ox, c.ox + ulwidth);
            let (ymin, ymax) = (c.oy, c.oy - o.underline_height);
            let yofs = o.underline_position - 0.05;
            let mut q = [(xmin, ymax + yofs), (xmax, ymax + yofs), (xmax, ymin + yofs), (xmin, ymin + yofs)];
            if c.rot != 0.0 {
                for p in &mut q {
                    let (x, y) = (p.0 - xmin, p.1 - ymin);
                    *p = (co * x + si * y + xmin, -si * x + co * y + ymin);
                }
            }
            for p in &mut q {
                *p = (p.0 * fs, p.1 * fs);
            }
            let weld = ul_prev.is_some_and(|pi| pi + 1 == i && ct[pi].linenr == c.linenr);
            match runs.last_mut().filter(|_| weld) {
                Some(run) => {
                    let prev = run.last_mut().expect("run has a quad");
                    let m1 = ((prev[1].0 + q[0].0) * 0.5, (prev[1].1 + q[0].1) * 0.5);
                    let m2 = ((prev[2].0 + q[3].0) * 0.5, (prev[2].1 + q[3].1) * 0.5);
                    prev[1] = m1;
                    q[0] = m1;
                    prev[2] = m2;
                    q[3] = m2;
                    run.push(q);
                }
                None => runs.push(vec![q]),
            }
            ul_prev = Some(i);
        }
    }
    for run in runs {
        // Outline of the welded strip: the lower edge left to right, the upper edge back.
        let mut l: Vec<(f64, f64)> = vec![run[0][0]];
        l.extend(run.iter().map(|q| q[1]));
        l.extend(run.iter().rev().map(|q| q[2]));
        l.push(run[0][3]);
        l.dedup_by(|a, b| same(*a, *b));
        while l.len() > 1 && same(l[0], l[l.len() - 1]) {
            l.pop();
        }
        if l.len() >= 3 && area(&l).abs() > 1e-15 {
            if area(&l) < 0.0 {
                l.reverse();
            }
            out.push(PlacedGlyph { ch: '_', contours: vec![l], underline: true });
        }
    }
    Ok(out)
}

fn union_all(parts: Vec<PolyMesh>, op_id: u32) -> Result<PolyMesh, String> {
    let mut out = PolyMesh::new();
    let mut boxes: Vec<crate::math::Aabb> = Vec::new();
    for m in parts {
        let bb = m.aabb();
        if out.faces.is_empty() {
            out = m;
        } else if !boxes.iter().any(|b| b.overlaps(&bb, 1e-9)) {
            out.append_mesh(&m);
        } else {
            out = crate::gen_uvs::boolean_keep_uvs(&out, &m, BoolOp::Union, op_id)?;
        }
        boxes.push(bb);
    }
    Ok(out)
}

/// Blender's cap index of every vertex of one ring of a glyph's loops (`ids[loop][point]`,
/// Marmor's order, reversed from Blender's), and the count: the loops in turn. A vertex shared
/// by several points (merged by an inset) keeps its first index.
fn cap_indices(ids: &[Vec<usize>]) -> (std::collections::HashMap<usize, usize>, usize) {
    let mut idx = std::collections::HashMap::new();
    let mut total = 0;
    for l in ids {
        let n = l.len();
        for (k, &v) in l.iter().enumerate() {
            idx.entry(v).or_insert(total + n - 1 - k);
        }
        total += n;
    }
    (idx, total)
}

/// Extrude one glyph's contours into solids (holes by nesting; crossing contours unioned).
fn glyph_solids(contours: &[Vec<(f64, f64)>], ch: char, opts: &TextOptions, op_id: u32) -> Result<Vec<PolyMesh>, String> {
    let depth = opts.depth;
    if contours.is_empty() {
        return Ok(Vec::new());
    }
    if contours_cross(contours) {
        if opts.bevel > 0.0 {
            return Err(format!("bevel: the glyph '{}' has overlapping outlines, which the bevel does not handle", ch.escape_default()));
        }
        // Overlapping contours (nonzero fill): each outer-oriented contour as a solid, unioned;
        // contours wound the other way are cut out.
        let s = area(&contours[0]).signum();
        let mut solids = Vec::new();
        let mut holes = Vec::new();
        for c in contours {
            let m = make_extrude_2d_with_holes(c, &[], 0.0, depth, op_id)?;
            if area(c).signum() == s {
                solids.push(m);
            } else {
                holes.push(m);
            }
        }
        let mut m = union_all(solids, op_id)?;
        for h in holes {
            m = crate::gen_uvs::boolean_keep_uvs(&m, &h, BoolOp::Difference, op_id)?;
        }
        return Ok(vec![m]);
    }
    nest(contours.to_vec())
        .into_iter()
        .map(|(outer, holes)| {
            if opts.bevel > 0.0 {
                bevelled_solid(&outer, &holes, ch, opts, op_id)
            } else {
                make_extrude_2d_with_holes(&outer, &holes, 0.0, depth, op_id)
            }
        })
        .collect()
}

/// `pts` moved `d` towards the left of its direction of travel (into the material for a CCW
/// outer loop or a CW hole). Every edge moves along its normal; a vertex sits where its two
/// edges' offset lines meet. Edges that the offset turns around (shorter than the corners eat)
/// collapse, and their vertices merge at the meeting point of the neighbouring edges, so the
/// result keeps one point per input vertex (merged ones repeat) and never folds over locally.
/// `None` when the whole loop collapses.
fn inset_loop(pts: &[(f64, f64)], d: f64) -> Option<Vec<(f64, f64)>> {
    let n = pts.len();
    if d <= 0.0 {
        return Some(pts.to_vec());
    }
    // Edge e runs from vertex e to e + 1: unit direction and a point on its offset line.
    let mut dir = Vec::with_capacity(n);
    let mut base = Vec::with_capacity(n);
    for e in 0..n {
        let (a, b) = (pts[e], pts[(e + 1) % n]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = dx.fhypot(dy).fmax(1e-300);
        let t = (dx / l, dy / l);
        dir.push(t);
        base.push((a.0 - t.1 * d, a.1 + t.0 * d));
    }
    let meet = |ea: usize, eb: usize, v: usize| -> (f64, f64) {
        let (p, t) = (base[ea], dir[ea]);
        let (q, u) = (base[eb], dir[eb]);
        let den = t.0 * u.1 - t.1 * u.0;
        let c = pts[v];
        // Mitre point capped at 4 d from the vertex (very sharp or parallel edges).
        let cap = |x: (f64, f64)| {
            let (dx, dy) = (x.0 - c.0, x.1 - c.1);
            let l = dx.fhypot(dy);
            if l > 4.0 * d { (c.0 + dx / l * 4.0 * d, c.1 + dy / l * 4.0 * d) } else { x }
        };
        if den.abs() < 1e-12 {
            return cap((c.0 - t.1 * d, c.1 + t.0 * d));
        }
        let s = ((q.0 - p.0) * u.1 - (q.1 - p.1) * u.0) / den;
        cap((p.0 + t.0 * s, p.1 + t.1 * s))
    };
    let mut alive = vec![true; n];
    for _ in 0..n {
        let live: Vec<usize> = (0..n).filter(|&e| alive[e]).collect();
        if live.len() < 3 {
            return None;
        }
        // Position of the vertex starting each live edge.
        let k = live.len();
        let start: Vec<(f64, f64)> = (0..k).map(|i| meet(live[(i + k - 1) % k], live[i], live[i])).collect();
        let mut changed = false;
        for i in 0..k {
            let (a, b) = (start[i], start[(i + 1) % k]);
            let t = dir[live[i]];
            if (b.0 - a.0) * t.0 + (b.1 - a.1) * t.1 <= 0.0 {
                alive[live[i]] = false;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let live: Vec<usize> = (0..n).filter(|&e| alive[e]).collect();
    if live.len() < 3 {
        return None;
    }
    // Vertex v ends edge v - 1 and starts edge v: the nearest live edges before and after it.
    let out = (0..n)
        .map(|v| {
            let after = (0..n).map(|s| (v + s) % n).find(|&e| alive[e]).unwrap_or(v);
            let before = (1..=n).map(|s| (v + n - s) % n).find(|&e| alive[e]).unwrap_or(v);
            meet(before, after, after)
        })
        .collect();
    Some(out)
}

/// The distinct points of an inset loop (merged vertices once), in order.
fn distinct(l: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut v: Vec<(f64, f64)> = Vec::with_capacity(l.len());
    for &p in l {
        if v.last().is_none_or(|&q| !same(p, q)) {
            v.push(p);
        }
    }
    while v.len() > 1 && same(v[0], v[v.len() - 1]) {
        v.pop();
    }
    v
}

fn loops_valid(loops: &[Vec<(f64, f64)>], signs: &[f64]) -> bool {
    let loops: Vec<Vec<(f64, f64)>> = loops.iter().map(|l| distinct(l)).collect();
    for (l, &s) in loops.iter().zip(signs) {
        if l.len() < 3 || area(l) * s <= 0.0 {
            return false;
        }
        let n = l.len();
        for i in 0..n {
            for j in i + 2..n {
                if i == 0 && j == n - 1 {
                    continue;
                }
                if segs_cross(l[i], l[(i + 1) % n], l[j], l[(j + 1) % n]) {
                    return false;
                }
            }
        }
    }
    !contours_cross(&loops)
}

/// A glyph region extruded over [0, depth] with its front and back outline edges rounded by
/// `opts.bevel` in `opts.bevel_segs` steps (1 = a chamfer). The bevel cuts into the glyph.
fn bevelled_solid(outer: &[(f64, f64)], holes: &[Vec<(f64, f64)>], ch: char, opts: &TextOptions, op_id: u32) -> Result<PolyMesh, String> {
    let (b, depth) = (opts.bevel, opts.depth);
    if !b.is_finite() || 2.0 * b >= depth {
        return Err(format!("bevel ({b}) must be less than half the depth ({depth})"));
    }
    let mut loops: Vec<Vec<(f64, f64)>> = Vec::with_capacity(1 + holes.len());
    let mut o = outer.to_vec();
    if area(&o) < 0.0 {
        o.reverse();
    }
    loops.push(o);
    for h in holes {
        let mut h = h.clone();
        if area(&h) > 0.0 {
            h.reverse();
        }
        loops.push(h);
    }
    let signs: Vec<f64> = loops.iter().map(|l| area(l).signum()).collect();
    let full: Option<Vec<Vec<(f64, f64)>>> = loops.iter().map(|l| inset_loop(l, b)).collect();
    if !full.is_some_and(|f| loops_valid(&f, &signs)) {
        return Err(format!(
            "bevel {b} is too wide for the outline of '{}' (strokes or gaps narrower than twice the bevel); use a smaller bevel",
            ch.escape_default()
        ));
    }
    let segs = opts.bevel_segs.clamp(1, 16);
    // Rings from the front (z = 0) to the back (z = depth): (inset, z).
    let mut rings: Vec<(f64, f64)> = Vec::with_capacity(2 * segs + 2);
    for k in 0..=segs {
        let t = std::f64::consts::FRAC_PI_2 * k as f64 / segs as f64;
        rings.push((b * (1.0 - t.fsin()), b * (1.0 - t.fcos())));
    }
    for k in (0..=segs).rev() {
        let t = std::f64::consts::FRAC_PI_2 * k as f64 / segs as f64;
        rings.push((b * (1.0 - t.fsin()), depth - b * (1.0 - t.fcos())));
    }
    let mut m = PolyMesh::new();
    // ids[ring][loop][i]: one id per input vertex, shared by vertices the inset merged.
    let mut ids: Vec<Vec<Vec<usize>>> = Vec::with_capacity(rings.len());
    let mut ring_pts: Vec<Vec<Vec<(f64, f64)>>> = Vec::with_capacity(rings.len());
    for &(d, z) in &rings {
        let mut per = Vec::with_capacity(loops.len());
        let mut per_pts = Vec::with_capacity(loops.len());
        for l in &loops {
            let pts = inset_loop(l, d).ok_or_else(|| format!("bevel {b} is too wide for the outline of '{}'", ch.escape_default()))?;
            let mut lid: Vec<usize> = Vec::with_capacity(pts.len());
            for (i, &(x, y)) in pts.iter().enumerate() {
                let reuse = i > 0 && same(pts[i - 1], (x, y));
                lid.push(if reuse { lid[i - 1] } else { m.add_vert(Vec3::new(x, y, z)) });
            }
            // Wrap-around merge: trailing points equal to the first one take its id.
            let first = lid[0];
            for i in (1..pts.len()).rev() {
                if same(pts[i], pts[0]) {
                    lid[i] = first;
                } else {
                    break;
                }
            }
            per.push(lid);
            per_pts.push(pts);
        }
        ids.push(per);
        ring_pts.push(per_pts);
    }
    // Blender's Text UVs: U = point / points round each loop in Blender's order (Marmor's
    // reversed), V = ring / (rings - 1) from the front to the back; caps by Blender's cap rule.
    let last_ring = rings.len() - 1;
    for r in 0..rings.len() - 1 {
        for (li, (lo, hi)) in ids[r].iter().zip(&ids[r + 1]).enumerate().take(loops.len()) {
            let n = lo.len();
            let tag = if r != segs { "bevel" } else if li == 0 { "side" } else { "hole" };
            for i in 0..n {
                let j = (i + 1) % n;
                let (ai, aj) = crate::gen_uvs::reversed_pair(i, n);
                let uv = |a: usize, q: usize| crate::gen_uvs::surf(a, n, q, last_ring);
                crate::gen_uvs::add_face(&mut m, &[lo[i], lo[j], hi[j], hi[i]], &[uv(ai, r), uv(aj, r), uv(aj, r + 1), uv(ai, r + 1)], op_id, Some(tag));
            }
        }
    }
    let cap_map = |ring: usize| cap_indices(&ids[ring]);
    // Caps from the inset front and back rings (merged vertices once).
    let cap = |ring: usize, m: &mut PolyMesh, flip: bool, tag: &str| {
        let uniq = |li: usize| -> (Vec<(f64, f64)>, Vec<usize>) {
            let (pts, lid) = (&ring_pts[ring][li], &ids[ring][li]);
            let mut p: Vec<(f64, f64)> = Vec::new();
            let mut q: Vec<usize> = Vec::new();
            for (k, &id) in lid.iter().enumerate() {
                if q.last() != Some(&id) && q.first() != Some(&id) {
                    q.push(id);
                    p.push(pts[k]);
                }
            }
            (p, q)
        };
        let (op, oi) = uniq(0);
        let hole_loops: Vec<crate::curves::HoleLoop2d> = (1..loops.len()).map(uniq).collect();
        let (idx, total) = cap_map(ring);
        for t in crate::curves::triangulate_polygon_with_holes_2d(&op, &oi, &hole_loops) {
            let tri = if flip { [t[0], t[2], t[1]] } else { t };
            let fi = m.add_face(smallvec::SmallVec::<[usize; 4]>::from_slice(&tri), op_id, Some(tag));
            crate::gen_uvs::set(m, fi, tri.iter().map(|v| crate::gen_uvs::cap(idx[v], total)).collect());
        }
    };
    cap(0, &mut m, true, "bottom");
    cap(rings.len() - 1, &mut m, false, "top");
    m.ensure_outward_winding();
    Ok(m)
}

/// Blender's Fill Mode of a Text object (a 2D curve): which caps an extruded or bevelled text
/// gets. `None` leaves only the walls; a flat text (no extrude, no bevel) is a filled face in
/// every mode but `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFill {
    Both,
    Front,
    Back,
    None,
}

impl TextFill {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "both" | "full" => Ok(Self::Both),
            "front" => Ok(Self::Front),
            "back" => Ok(Self::Back),
            "none" => Ok(Self::None),
            o => Err(format!("fill must be \"both\", \"front\", \"back\" or \"none\" (got '{o}')")),
        }
    }
}

/// Blender's Geometry panel of a Text object: Extrude, round Bevel Depth and Resolution,
/// Offset and Fill Mode. The text spans z in [-(extrude + bevel_depth), extrude + bevel_depth];
/// the bevel and the offset grow the outline outwards like Blender's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextGeom {
    pub extrude: f64,
    pub bevel_depth: f64,
    pub bevel_resolution: usize,
    pub offset: f64,
    pub fill: TextFill,
}

/// Blender's per-point bevel direction of a 2D curve (`calc_bevel_sin_cos` with the mitre
/// factor), turned to point away from the material for Marmor's loops (outer CCW, holes CW).
fn blender_mitre(prev: (f64, f64), cur: (f64, f64), next: (f64, f64)) -> (f64, f64) {
    let (mut x1, mut y1) = (cur.0 - prev.0, cur.1 - prev.1);
    let (mut x2, mut y2) = (cur.0 - next.0, cur.1 - next.1);
    let t01 = x1.fhypot(y1);
    let t01 = if t01 == 0.0 { 1.0 } else { t01 };
    let t02 = x2.fhypot(y2);
    let t02 = if t02 == 0.0 { 1.0 } else { t02 };
    x1 /= t01;
    y1 /= t01;
    x2 /= t02;
    y2 /= t02;
    let d = x1 * x2 + y1 * y2;
    let half = if d.abs() >= 1.0 { std::f64::consts::FRAC_PI_2 } else { d.facos() / 2.0 };
    let s = half.fsin();
    let s = if s == 0.0 { 1.0 } else { s };
    let (mut x3, mut y3) = (x1 - x2, y1 - y2);
    if x3 == 0.0 && y3 == 0.0 {
        x3 = y1;
        y3 = -x1;
    } else {
        let l = x3.fhypot(y3);
        x3 /= l;
        y3 /= l;
    }
    // Blender's (sina, cosa) is the left normal of travel over sin(half angle); Blender's
    // glyph loops run the other way round, so Marmor's outward direction is its negation.
    (y3 / s, -x3 / s)
}

/// The (outward, z) section of a bevelled text outline and whether it closes on itself, plus
/// which caps it gets (back at the first section point, front at the last).
fn text_section(g: &TextGeom) -> (Vec<(f64, f64)>, bool, bool, bool) {
    let (e, bd) = (g.extrude, g.bevel_depth);
    let back = matches!(g.fill, TextFill::Both | TextFill::Back);
    let front = matches!(g.fill, TextFill::Both | TextFill::Front);
    if bd == 0.0 {
        let s = if e == 0.0 { vec![(0.0, 0.0)] } else { vec![(0.0, -e), (0.0, e)] };
        return (s, false, back, front);
    }
    let fill = match g.fill {
        TextFill::Both => crate::curve_geom::BlenderFill::Half,
        TextFill::Front => crate::curve_geom::BlenderFill::Front,
        TextFill::Back => crate::curve_geom::BlenderFill::Back,
        TextFill::None => crate::curve_geom::BlenderFill::Full,
    };
    let (s, closed) = crate::curve_geom::blender_section(bd, e, g.bevel_resolution, fill);
    (s, closed, back && !closed, front && !closed)
}

/// One glyph region (outer loop and holes) with Blender's text geometry. A closed solid when
/// both caps are filled (or the section is a closed loop), else an open surface.
fn blender_glyph_mesh(outer: &[(f64, f64)], holes: &[Vec<(f64, f64)>], ch: char, g: &TextGeom, op_id: u32) -> Result<PolyMesh, String> {
    let mut loops: Vec<Vec<(f64, f64)>> = Vec::with_capacity(1 + holes.len());
    let mut o = outer.to_vec();
    if area(&o) < 0.0 {
        o.reverse();
    }
    loops.push(o);
    for h in holes {
        let mut h = h.clone();
        if area(&h) > 0.0 {
            h.reverse();
        }
        loops.push(h);
    }
    let signs: Vec<f64> = loops.iter().map(|l| area(l).signum()).collect();
    let mitres: Vec<Vec<(f64, f64)>> = loops
        .iter()
        .map(|l| {
            let n = l.len();
            (0..n).map(|i| blender_mitre(l[(i + n - 1) % n], l[i], l[(i + 1) % n])).collect()
        })
        .collect();
    let (section, closed, back, front) = text_section(g);
    let mut m = PolyMesh::new();
    let mut ids: Vec<Vec<Vec<usize>>> = Vec::with_capacity(section.len());
    let mut ring_pts: Vec<Vec<Vec<(f64, f64)>>> = Vec::with_capacity(section.len());
    for &(a, z) in &section {
        let w = g.offset + a;
        let pts: Vec<Vec<(f64, f64)>> = loops
            .iter()
            .zip(&mitres)
            .map(|(l, mt)| l.iter().zip(mt).map(|(&(x, y), &(mx, my))| (x + mx * w, y + my * w)).collect())
            .collect();
        if w != 0.0 && !loops_valid(&pts, &signs) {
            return Err(format!(
                "the bevel and offset ({w}) fold the outline of '{}' over itself (strokes or gaps narrower than the bevel); use a smaller bevel_depth or offset",
                ch.escape_default()
            ));
        }
        ids.push(pts.iter().map(|l| l.iter().map(|&(x, y)| m.add_vert(Vec3::new(x, y, z))).collect()).collect());
        ring_pts.push(pts);
    }
    let nr = section.len();
    let bands = if closed { nr } else { nr - 1 };
    // Blender's Text UVs: U = point / points round each loop in Blender's order (Marmor's
    // reversed), V = section point / (points - 1) (a closed section: / points), the seams
    // taking 1; the caps take Blender's cap rule over the glyph's loops in turn.
    let v_den = if closed { nr } else { nr - 1 };
    for r in 0..bands {
        let r1 = (r + 1) % nr;
        for (li, (lo, hi)) in ids[r].iter().zip(&ids[r1]).enumerate().take(loops.len()) {
            let n = lo.len();
            let tag = if li == 0 { "side" } else { "hole" };
            for i in 0..n {
                let j = (i + 1) % n;
                let fi = m.add_face(smallvec::SmallVec::<[usize; 4]>::from_slice(&[lo[i], lo[j], hi[j], hi[i]]), op_id, Some(tag));
                let (ai, aj) = crate::gen_uvs::reversed_pair(i, n);
                let uv = |a: usize, q: usize| crate::gen_uvs::surf(a, n, q, v_den);
                crate::gen_uvs::set(&mut m, fi, vec![uv(ai, r), uv(aj, r), uv(aj, r + 1), uv(ai, r + 1)]);
            }
        }
    }
    let cap = |ring: usize, m: &mut PolyMesh, flip: bool, tag: &str| {
        let hole_loops: Vec<crate::curves::HoleLoop2d> = (1..loops.len()).map(|li| (ring_pts[ring][li].clone(), ids[ring][li].clone())).collect();
        let (idx, total) = cap_indices(&ids[ring]);
        for t in crate::curves::triangulate_polygon_with_holes_2d(&ring_pts[ring][0], &ids[ring][0], &hole_loops) {
            let tri = if flip { [t[0], t[2], t[1]] } else { t };
            let fi = m.add_face(smallvec::SmallVec::<[usize; 4]>::from_slice(&tri), op_id, Some(tag));
            crate::gen_uvs::set(m, fi, tri.iter().map(|v| crate::gen_uvs::cap(idx[v], total)).collect());
        }
    };
    if nr == 1 {
        // Flat text: one filled face looking up, in every fill mode but none.
        if back || front {
            cap(0, &mut m, false, "top");
        }
    } else {
        if back {
            cap(0, &mut m, true, "bottom");
        }
        if front {
            cap(nr - 1, &mut m, false, "top");
        }
    }
    if closed || (back && front && nr > 1) {
        m.ensure_outward_winding();
    } else {
        crate::surface::mark_surface(&mut m);
    }
    Ok(m)
}

/// The glyphs with Blender's text geometry: solids are unioned, open surfaces kept side by side.
fn blender_text_mesh(glyphs: &[PlacedGlyph], g: &TextGeom, op_id: u32) -> Result<PolyMesh, String> {
    for (k, v) in [("extrude", g.extrude), ("bevel_depth", g.bevel_depth), ("offset", g.offset)] {
        if !v.is_finite() || (k != "offset" && v < 0.0) {
            return Err(format!("{k} must be a finite number{} (got {v})", if k == "offset" { "" } else { " >= 0" }));
        }
    }
    if g.bevel_resolution > 32 {
        return Err(format!("bevel_resolution is 0..=32 (Blender's limit; got {})", g.bevel_resolution));
    }
    if g.fill == TextFill::None && g.extrude == 0.0 && g.bevel_depth == 0.0 {
        return Err("fill=\"none\" on flat text leaves nothing to build: give extrude= or bevel_depth=".into());
    }
    let mut parts = Vec::new();
    for gl in glyphs {
        if gl.contours.is_empty() {
            continue;
        }
        if contours_cross(&gl.contours) {
            return Err(format!(
                "the glyph '{}' has overlapping outlines, which fill=, bevel_depth= and offset= do not handle",
                gl.ch.escape_default()
            ));
        }
        for (outer, holes) in nest(gl.contours.clone()) {
            parts.push(blender_glyph_mesh(&outer, &holes, gl.ch, g, op_id)?);
        }
    }
    if parts.is_empty() {
        return Err("text3d: the text has no visible glyphs".into());
    }
    let mut m = if parts.iter().all(|p| !p.surface) {
        union_all(parts, op_id)?
    } else {
        let mut acc = PolyMesh::new();
        for p in &parts {
            acc.append_mesh(p);
        }
        crate::surface::mark_surface(&mut acc);
        acc
    };
    for f in &mut m.faces {
        f.op_id = op_id;
    }
    Ok(m)
}

/// Text as a closed solid: glyphs extruded over z in [0, depth], the first baseline on y = 0.
/// With `path` (an XY poly path), the text follows it like Blender's Text on Curve: each
/// character's origin sits on the path at its layout position (the text squeezed to the path
/// when longer, placed by the alignment when shorter), turned to the path's direction.
pub fn make_text_font(font: &[u8], text: &str, opts: &TextOptions, path: Option<&[Vec3]>, op_id: u32) -> Result<PolyMesh, String> {
    if opts.geom.is_none() && (!opts.depth.is_finite() || opts.depth <= 1e-6) {
        return Err(format!("depth must be > 0 (got {})", opts.depth));
    }
    let mut glyphs = match (path, opts.bend) {
        (Some(p), true) => {
            let mut g = layout_on(font, text, opts, None)?;
            bend_outlines(&mut g, p, op_id)?;
            g
        }
        _ => layout_on(font, text, opts, path)?,
    };
    if opts.bend && path.is_none() {
        return Err("bend=true needs path=".into());
    }
    glyphs.retain(|g| !g.contours.is_empty());
    if let Some(g) = &opts.geom {
        return blender_text_mesh(&glyphs, g, op_id);
    }
    let mut parts = Vec::new();
    for g in &glyphs {
        if g.underline {
            parts.push(make_extrude_2d_with_holes(&g.contours[0], &[], 0.0, opts.depth, op_id)?);
            continue;
        }
        parts.extend(glyph_solids(&g.contours, g.ch, opts, op_id)?);
    }
    if parts.is_empty() {
        return Err("text3d: the text has no visible glyphs".into());
    }
    let mut m = union_all(parts, op_id)?;
    for f in &mut m.faces {
        f.op_id = op_id;
    }
    m.ensure_outward_winding();
    Ok(m)
}

/// Bend laid-out outlines along an XY path like Blender's Curve modifier (deform axis +X, x
/// measured along the path from its start, y across it). The outline points are moved by
/// [`crate::deformers::curve_deform`] on a wall mesh of the outlines; the caps are filled after
/// bending, so long thin cap triangles cannot fold.
fn bend_outlines(glyphs: &mut [PlacedGlyph], path: &[Vec3], op_id: u32) -> Result<(), String> {
    use crate::deformers::{curve_deform, CurveAxis, CurveDeformOpts, Influence};
    if path.len() < 2 {
        return Err("path= needs at least 2 points".into());
    }
    if path.iter().any(|p| (p.z - path[0].z).abs() > 1e-9) {
        return Err("bend=true needs a flat path (all points at the same z)".into());
    }
    let mut m = PolyMesh::new();
    let mut index: Vec<Vec<Vec<usize>>> = Vec::with_capacity(glyphs.len());
    for g in glyphs.iter() {
        let mut gi = Vec::with_capacity(g.contours.len());
        for c in &g.contours {
            let ids: Vec<usize> = c.iter().map(|&(x, y)| m.add_vert(Vec3::new(x, y, 0.0))).collect();
            let top: Vec<usize> = c.iter().map(|&(x, y)| m.add_vert(Vec3::new(x, y, 1.0))).collect();
            let n = ids.len();
            for k in 0..n {
                let j = (k + 1) % n;
                m.add_face(smallvec::SmallVec::<[usize; 4]>::from_slice(&[ids[k], ids[j], top[j], top[k]]), op_id, None);
            }
            gi.push(ids);
        }
        index.push(gi);
    }
    m.surface = true;
    let cyclic = path.len() > 2 && (path[0] - path[path.len() - 1]).len() < 1e-9;
    let opts = CurveDeformOpts { axis: CurveAxis::PosX, cyclic, tilt: Vec::new(), radius: Vec::new(), end_dirs: None, influence: Influence::all() };
    let flat: Vec<Vec3> = path.iter().map(|p| Vec3::new(p.x, p.y, 0.0)).collect();
    let moved = curve_deform(&m, &flat, &opts, op_id).map_err(|e| format!("bend: {e}"))?;
    for (g, gi) in glyphs.iter_mut().zip(&index) {
        let crossed = contours_cross(&g.contours);
        for (c, ids) in g.contours.iter_mut().zip(gi) {
            for (p, &v) in c.iter_mut().zip(ids) {
                let q = moved.verts[v];
                *p = (q.x, q.y);
            }
        }
        let self_cross = |c: &[(f64, f64)]| {
            let n = c.len();
            (0..n).any(|i| (i + 2..n).any(|j| !(i == 0 && j == n - 1) && segs_cross(c[i], c[(i + 1) % n], c[j], c[(j + 1) % n])))
        };
        if g.contours.iter().any(|c| area(c).abs() < 1e-15 || self_cross(c)) || (!crossed && contours_cross(&g.contours)) {
            return Err(format!(
                "bend: the outline of '{}' folds over itself on this path (a bend tighter than the text height); use a gentler path or smaller text",
                g.ch.escape_default()
            ));
        }
    }
    Ok(())
}

/// The laid-out glyph outlines as closed 2D loops (no extrusion): outer loops counter-clockwise,
/// holes clockwise, each loop without its closing point repeated.
pub fn text_outlines(font: &[u8], text: &str, opts: &TextOptions) -> Result<Vec<Vec<(f64, f64)>>, String> {
    text_outlines_on(font, text, opts, None)
}

/// [`text_outlines`] along an XY poly path (Blender's Text on Curve).
pub fn text_outlines_on(font: &[u8], text: &str, opts: &TextOptions, path: Option<&[Vec3]>) -> Result<Vec<Vec<(f64, f64)>>, String> {
    let mut out = Vec::new();
    for g in layout_on(font, text, opts, path)? {
        for (outer, holes) in nest(g.contours) {
            let mut o = outer;
            if area(&o) < 0.0 {
                o.reverse();
            }
            out.push(o);
            for mut h in holes {
                if area(&h) > 0.0 {
                    h.reverse();
                }
                out.push(h);
            }
        }
    }
    Ok(out)
}

