//! Reference fit: measure a model's orthographic silhouettes against calibrated reference drawings
//! (turnaround sheets, blueprints) and return a geometric-tolerance verdict, without Blender or Python.
//!
//! A calibration (JSON) registers each drawn view to the model: the image, a crop, the image pixel of the model
//! origin, pixels per model unit, and which model axes run image-right and image-up. The reference shape of each
//! view is either traced vector polylines (preferred; model units or image px) or a binary mask image.
//!
//! For every view the model silhouette is rasterized with exactly that camera on an oversampled grid. Contours are
//! taken at pixel cracks (unbiased), distances come from an exact Euclidean distance transform on a half-pixel
//! lattice, and the verdict is a bilateral profile tolerance (GD&T "profile of a line" style): every model contour
//! point must lie within `±tol` of the reference outline and every reference point within `±tol` of the model.

use crate::fmath::Fmath;
use crate::image::{decode_image, RgbaImage};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::render::{axis_label, encode_png_rgba, fmt_num, parse_axis, silhouette_mask, view_axes, MeasuredCamera};
use serde::Serialize;
use serde_json::{json, Value};
use crate::hash::HashMap;
use std::collections::BTreeMap;

/// Default bilateral profile tolerance, in reference-image pixels.
pub const DEFAULT_TOL_PX: f64 = 2.0;
/// Default fit-grid oversampling (fit pixels per reference pixel).
pub const DEFAULT_OVERSAMPLE: usize = 2;
const MAX_LATTICE: usize = 16_000_000;

/// A traced reference polyline in reference-image pixel coordinates (continuous; pixel `i` spans `[i, i+1)`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RefOutline {
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
}

/// One calibrated reference view.
#[derive(Debug, Clone, PartialEq)]
pub struct RefView {
    pub name: String,
    pub image: Option<String>,
    /// `[x0, y0, x1, y1]` in image px (x1/y1 exclusive); `None` = whole image.
    pub crop: Option<[i64; 4]>,
    /// Image pixel (continuous) of the model origin.
    pub origin_px: [f64; 2],
    pub px_per_unit: [f64; 2],
    pub right: Vec3,
    pub up: Vec3,
    pub informational: bool,
    /// Traced outlines, already converted to image px.
    pub outlines: Vec<RefOutline>,
    pub mask: Option<String>,
    pub mask_invert: bool,
    pub mask_threshold: u8,
    pub tol_px: Option<f64>,
    pub parts: Option<Vec<String>>,
    pub grid_px: f64,
    /// Fill the model's silhouette before measuring (`"fill_holes"`): `Some(0)` fills holes the
    /// silhouette encloses (`true`); `Some(w)` also closes slits, slots and holes narrower than `w`
    /// reference px (a morphological closing, which rounds inside corners to radius `w / 2`), for
    /// drawings that show a finned or slotted part as solid. `None` = off.
    pub fill_holes: Option<f64>,
    /// Close only slits, slots and holes narrower than this many reference px (`"fill_slits"`), with
    /// the same closing; wider openings stay open. `None` = off.
    pub fill_slits: Option<f64>,
}

/// A validated reference calibration (several views of one sheet or several sheets).
#[derive(Debug, Clone, PartialEq)]
pub struct RefCalibration {
    pub views: Vec<RefView>,
    pub tol_px: f64,
    pub oversample: usize,
    pub parts: Option<Vec<String>>,
}

fn num(v: &Value, what: &str) -> Result<f64, String> {
    v.as_f64()
        .filter(|f| f.is_finite())
        .ok_or_else(|| format!("{what} must be a finite number"))
}

fn pair(v: &Value, what: &str) -> Result<[f64; 2], String> {
    let a = v.as_array().filter(|a| a.len() == 2).ok_or_else(|| format!("{what} must be [a, b]"))?;
    Ok([num(&a[0], what)?, num(&a[1], what)?])
}

fn str_list(v: &Value, what: &str) -> Result<Vec<String>, String> {
    let a = v.as_array().ok_or_else(|| format!("{what} must be an array of part names"))?;
    a.iter()
        .map(|s| {
            s.as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .ok_or_else(|| format!("{what} entries must be non-empty strings"))
        })
        .collect()
}

fn axis_sign(v: Vec3) -> f64 {
    v.x + v.y + v.z
}

fn axis_name(v: Vec3) -> &'static str {
    if v.x.abs() > 0.5 {
        "x"
    } else if v.y.abs() > 0.5 {
        "y"
    } else {
        "z"
    }
}

/// A parsed polyline (points, closed).
type Polyline = (Vec<[f64; 2]>, bool);

fn parse_outlines(v: &Value, what: &str) -> Result<Vec<Polyline>, String> {
    let arr = v.as_array().ok_or_else(|| format!("{what} must be an array of polylines"))?;
    // A single polyline given directly as [[a,b], ...] is accepted too.
    let single = arr.first().and_then(|p| p.as_array()).is_some_and(|p| p.first().is_some_and(Value::is_number));
    let items: Vec<&Value> = if single { vec![v] } else { arr.iter().collect() };
    let mut out = Vec::new();
    for (k, item) in items.into_iter().enumerate() {
        let (pts_v, closed) = if let Some(obj) = item.as_object() {
            let pts = obj.get("points").ok_or_else(|| format!("{what}[{k}] needs \"points\""))?;
            let closed = obj.get("closed").map_or(Ok(true), |c| {
                c.as_bool().ok_or_else(|| format!("{what}[{k}].closed must be true/false"))
            })?;
            (pts, closed)
        } else {
            (item, true)
        };
        let pts_a = pts_v.as_array().ok_or_else(|| format!("{what}[{k}] must be a list of [a, b] points"))?;
        let pts: Vec<[f64; 2]> = pts_a
            .iter()
            .map(|p| pair(p, &format!("{what}[{k}] point")))
            .collect::<Result<_, _>>()?;
        let need = if closed { 3 } else { 2 };
        if pts.len() < need {
            return Err(format!(
                "{what}[{k}] has {} points; a {} outline needs at least {need}",
                pts.len(),
                if closed { "closed" } else { "open" }
            ));
        }
        out.push((pts, closed));
    }
    Ok(out)
}

impl RefCalibration {
    /// Parse and validate a calibration from JSON text.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("reference calibration JSON: {e}"))?;
        Self::from_value(&v)
    }

    /// Parse and validate a calibration from a JSON value.
    pub fn from_value(v: &Value) -> Result<Self, String> {
        let obj = v.as_object().ok_or("reference calibration must be a JSON object")?;
        for k in obj.keys() {
            if !matches!(k.as_str(), "image" | "tol_px" | "tol" | "oversample" | "parts" | "views" | "note" | "notes") {
                return Err(format!(
                    "unknown calibration key '{k}' (expected image, tol_px, oversample, parts, views, note)"
                ));
            }
        }
        let image = obj.get("image").map(|i| i.as_str().map(str::to_string).ok_or("image must be a path string"));
        let image = image.transpose()?;
        let tol_px = match obj.get("tol_px").or_else(|| obj.get("tol")) {
            Some(t) => num(t, "tol_px")?,
            None => DEFAULT_TOL_PX,
        };
        if tol_px < 0.0 {
            return Err("tol_px must be >= 0".into());
        }
        let oversample = match obj.get("oversample") {
            Some(o) => o.as_u64().filter(|o| (1..=8).contains(o)).ok_or("oversample must be an integer 1..8")? as usize,
            None => DEFAULT_OVERSAMPLE,
        };
        let parts = obj.get("parts").map(|p| str_list(p, "parts")).transpose()?;
        let views_v = obj
            .get("views")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
            .ok_or("calibration needs a non-empty \"views\" array")?;
        let mut views = Vec::with_capacity(views_v.len());
        for (i, vv) in views_v.iter().enumerate() {
            let view = parse_view(vv, i, image.as_deref()).map_err(|e| {
                let name = vv.get("name").and_then(Value::as_str).map_or(format!("#{i}"), |n| format!("'{n}'"));
                format!("view {name}: {e}")
            })?;
            if views.iter().any(|o: &RefView| o.name == view.name) {
                return Err(format!("duplicate view name '{}'", view.name));
            }
            views.push(view);
        }
        Ok(Self { views, tol_px, oversample, parts })
    }

    /// Normalized calibration as JSON (outlines in image px), for echoing back.
    pub fn to_value(&self) -> Value {
        json!({
            "tol_px": self.tol_px,
            "oversample": self.oversample,
            "parts": self.parts,
            "views": self.views.iter().map(|v| json!({
                "name": v.name,
                "image": v.image,
                "crop": v.crop,
                "origin_px": v.origin_px,
                "px_per_unit": v.px_per_unit,
                "right": axis_label(v.right),
                "up": axis_label(v.up),
                "informational": v.informational,
                "mapping": v.mapping(),
                "outline_px": v.outlines,
                "mask": v.mask,
                "mask_invert": v.mask_invert,
                "mask_threshold": v.mask_threshold,
                "tol_px": v.tol_px,
                "parts": v.parts,
                "grid_px": v.grid_px,
                "fill_holes": v.fill_holes.map(|w| if w > 0.0 { json!(w) } else { json!(true) }),
                "fill_slits": v.fill_slits,
            })).collect::<Vec<_>>(),
        })
    }

    /// Compact human/agent echo of the calibration (one line per view).
    pub fn echo_text(&self) -> String {
        let mut s = format!("ref: views={} tol=±{}px oversample={}", self.views.len(), fmt_num(self.tol_px), self.oversample);
        if let Some(p) = &self.parts {
            s.push_str(&format!(" parts={}", p.join(",")));
        }
        for v in &self.views {
            let closed = v.outlines.iter().filter(|o| o.closed).count();
            let open = v.outlines.len() - closed;
            s.push_str(&format!(
                "\n- {}{}: {} crop={} {}; ref: {} closed + {} open outline(s){}{}{}",
                v.name,
                if v.informational { " (info)" } else { "" },
                v.image.as_deref().unwrap_or("(no image)"),
                v.crop.map_or("full".to_string(), |c| format!("[{},{},{},{}]", c[0], c[1], c[2], c[3])),
                v.mapping(),
                closed,
                open,
                v.mask.as_ref().map_or(String::new(), |m| format!(", mask={m}")),
                match v.fill_holes {
                    None => String::new(),
                    Some(w) if w > 0.0 => format!(", model holes/slits < {}px filled", fmt_num(w)),
                    Some(_) => ", enclosed model holes filled".to_string(),
                },
                v.fill_slits.map_or(String::new(), |w| format!(", model slits < {}px filled", fmt_num(w))),
            ));
        }
        s
    }
}

impl RefView {
    /// Mapping formulas, e.g. `x = (1035 - px)/4.66, z = (380 - py)/4.66`.
    pub fn mapping(&self) -> String {
        let f = |sign: f64, o: f64, s: f64, img: &str, flip: bool| -> String {
            // model = sign * (img - o) / s   (x)   or  sign * (o - img) / s  (y, flip)
            let pos = (sign > 0.0) != flip;
            if pos {
                format!("({img} - {})/{}", fmt_num(o), fmt_num(s))
            } else {
                format!("({} - {img})/{}", fmt_num(o), fmt_num(s))
            }
        };
        format!(
            "{} = {}, {} = {}",
            axis_name(self.right),
            f(axis_sign(self.right), self.origin_px[0], self.px_per_unit[0], "px", false),
            axis_name(self.up),
            f(axis_sign(self.up), self.origin_px[1], self.px_per_unit[1], "py", true),
        )
    }

    /// Image px of a model in-plane point given as (value along |right| axis, value along |up| axis).
    pub fn model_to_px(&self, a: f64, b: f64) -> [f64; 2] {
        let u = a * axis_sign(self.right);
        let v = b * axis_sign(self.up);
        [self.origin_px[0] + u * self.px_per_unit[0], self.origin_px[1] - v * self.px_per_unit[1]]
    }

    /// Model in-plane coordinates (along |right|, |up| axes) of an image position.
    pub fn px_to_model(&self, px: f64, py: f64) -> (f64, f64) {
        let u = (px - self.origin_px[0]) / self.px_per_unit[0];
        let v = (self.origin_px[1] - py) / self.px_per_unit[1];
        (u * axis_sign(self.right), v * axis_sign(self.up))
    }

    fn mean_scale(&self) -> f64 {
        0.5 * (self.px_per_unit[0] + self.px_per_unit[1])
    }
}

fn parse_view(v: &Value, idx: usize, default_image: Option<&str>) -> Result<RefView, String> {
    let obj = v.as_object().ok_or("each view must be an object")?;
    const KEYS: [&str; 22] = [
        "name", "image", "crop", "origin_px", "px_per_unit", "scale", "view", "right", "up", "informational",
        "outline", "outline_px", "mask", "mask_invert", "mask_threshold", "tol_px", "tol", "parts", "grid_px", "note",
        "fill_holes",
        "fill_slits",
    ];
    for k in obj.keys() {
        if !KEYS.contains(&k.as_str()) {
            return Err(format!("unknown view key '{k}' (expected one of {})", KEYS.join(", ")));
        }
    }
    let name = obj.get("name").and_then(Value::as_str).map_or(format!("view{idx}"), str::to_string);
    let image = match obj.get("image") {
        Some(i) => Some(i.as_str().ok_or("image must be a path string")?.to_string()),
        None => default_image.map(str::to_string),
    };
    let crop = match obj.get("crop") {
        Some(c) => {
            let a = c.as_array().filter(|a| a.len() == 4).ok_or("crop must be [x0, y0, x1, y1] in image px")?;
            let mut r = [0i64; 4];
            for (d, s) in r.iter_mut().zip(a) {
                let f = num(s, "crop")?;
                if f.fract() != 0.0 {
                    return Err("crop must be whole pixels".into());
                }
                *d = f as i64;
            }
            if r[2] <= r[0] || r[3] <= r[1] || r[0] < 0 || r[1] < 0 {
                return Err(format!("crop {r:?} is empty or negative (need x0 < x1, y0 < y1, all >= 0)"));
            }
            Some(r)
        }
        None => None,
    };
    let origin_px = pair(obj.get("origin_px").ok_or("missing origin_px (image px of the model origin)")?, "origin_px")?;
    let ppu_v = obj
        .get("px_per_unit")
        .or_else(|| obj.get("scale"))
        .ok_or("missing px_per_unit (image px per model unit)")?;
    let px_per_unit = if ppu_v.is_array() {
        pair(ppu_v, "px_per_unit")?
    } else {
        let s = num(ppu_v, "px_per_unit")?;
        [s, s]
    };
    if !(px_per_unit[0] > 0.0 && px_per_unit[1] > 0.0) {
        return Err("px_per_unit must be positive".into());
    }
    let (right, up) = match (obj.get("right"), obj.get("up"), obj.get("view")) {
        (Some(r), Some(u), _) => (
            parse_axis(r.as_str().ok_or("right must be an axis like \"-x\"")?)?,
            parse_axis(u.as_str().ok_or("up must be an axis like \"+z\"")?)?,
        ),
        (None, None, Some(vn)) => view_axes(vn.as_str().ok_or("view must be a name")?)?,
        _ => return Err("give both \"right\" and \"up\" axes (e.g. \"-x\", \"+z\") or a \"view\" name".into()),
    };
    if right.dot(up).abs() > 1e-9 {
        return Err(format!("right ({}) and up ({}) must be different axes", axis_label(right), axis_label(up)));
    }
    let informational = match obj.get("informational") {
        Some(b) => b.as_bool().ok_or("informational must be true/false")?,
        None => false,
    };
    let mask = obj.get("mask").map(|m| m.as_str().map(str::to_string).ok_or("mask must be a path string")).transpose()?;
    let mask_invert = obj.get("mask_invert").and_then(Value::as_bool).unwrap_or(false);
    let mask_threshold = match obj.get("mask_threshold") {
        Some(t) => t.as_u64().filter(|t| *t <= 255).ok_or("mask_threshold must be 0..255")? as u8,
        None => 128,
    };
    let tol_px = obj.get("tol_px").or_else(|| obj.get("tol")).map(|t| num(t, "tol_px")).transpose()?;
    if tol_px.is_some_and(|t| t < 0.0) {
        return Err("tol_px must be >= 0".into());
    }
    let parts = obj.get("parts").map(|p| str_list(p, "parts")).transpose()?;
    let grid_px = match obj.get("grid_px") {
        Some(g) => num(g, "grid_px")?.fmax(0.0),
        None => 50.0,
    };
    let fill_holes = match obj.get("fill_holes") {
        None | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(0.0),
        Some(w) => {
            let w = num(w, "fill_holes").map_err(|_| "fill_holes must be true/false or a width in reference px".to_string())?;
            if w <= 0.0 {
                return Err("fill_holes width must be > 0 reference px (or true for enclosed holes only)".into());
            }
            Some(w)
        }
    };
    let fill_slits = match obj.get("fill_slits") {
        None | Some(Value::Bool(false)) => None,
        Some(w) => Some(w.as_f64().filter(|w| w.is_finite() && *w > 0.0).ok_or("fill_slits must be a width above 0 in reference px")?),
    };
    let mut view = RefView {
        name,
        image,
        crop,
        origin_px,
        px_per_unit,
        right,
        up,
        informational,
        outlines: Vec::new(),
        mask,
        mask_invert,
        mask_threshold,
        tol_px,
        parts,
        grid_px,
        fill_holes,
        fill_slits,
    };
    if let Some(o) = obj.get("outline_px") {
        for (pts, closed) in parse_outlines(o, "outline_px")? {
            view.outlines.push(RefOutline { points: pts, closed });
        }
    }
    if let Some(o) = obj.get("outline") {
        for (pts, closed) in parse_outlines(o, "outline")? {
            let points = pts.iter().map(|p| view.model_to_px(p[0], p[1])).collect();
            view.outlines.push(RefOutline { points, closed });
        }
    }
    if view.image.is_none() && view.crop.is_none() {
        return Err("needs an image or an explicit crop (the crop defines the measuring grid)".into());
    }
    Ok(view)
}

// ------------------------------------------------------------------------------------------------ report types

/// Statistics of one directed contour distance set.
#[derive(Debug, Clone, Serialize)]
pub struct DirStats {
    /// Number of contour samples.
    pub samples: usize,
    pub mean_px: f64,
    /// Largest distance where the model is outside the reference.
    pub max_outside_px: f64,
    /// Largest distance where the model is inside the reference (reference uncovered).
    pub max_inside_px: f64,
}

/// A connected run of contour deviating from the reference.
#[derive(Debug, Clone, Serialize)]
pub struct Deviation {
    pub rank: usize,
    /// `outside` (model beyond the reference) or `inside` (model short of it).
    pub side: String,
    pub max_px: f64,
    pub max_units: f64,
    pub mean_px: f64,
    /// Approximate contour length of the run, in image px.
    pub length_px: f64,
    /// Image-px box `[x0, y0, x1, y1]` (sheet coordinates).
    pub px_box: [f64; 4],
    /// Model axes of the two ranges, e.g. `["x", "z"]`.
    pub axes: [String; 2],
    pub range_a: [f64; 2],
    pub range_b: [f64; 2],
    pub within_tol: bool,
    pub text: String,
}

/// Fit result for one view.
#[derive(Debug, Clone, Serialize)]
pub struct ViewFit {
    pub name: String,
    pub informational: bool,
    pub camera: String,
    pub mapping: String,
    pub iou: Option<f64>,
    pub area_model: f64,
    pub area_ref: Option<f64>,
    pub model_to_ref: Option<DirStats>,
    pub ref_to_model: Option<DirStats>,
    pub hausdorff_px: Option<f64>,
    pub hausdorff_units: Option<f64>,
    pub mean_px: Option<f64>,
    pub mean_units: Option<f64>,
    pub within_tol_pct: Option<f64>,
    pub tol_px: f64,
    pub tol_units: f64,
    pub pass: Option<bool>,
    pub worst: Vec<Deviation>,
    pub notes: Vec<String>,
}

/// Whole fit report.
#[derive(Debug, Clone, Serialize)]
pub struct FitReport {
    /// All non-informational views with a verdict passed.
    pub pass: bool,
    pub unit: String,
    pub views: Vec<ViewFit>,
    pub elapsed_ms: f64,
    pub calibration: Value,
    pub text: String,
}

/// Fit options.
#[derive(Debug, Clone)]
pub struct FitOptions {
    /// Overrides every view's tolerance (image px).
    pub tol_px: Option<f64>,
    /// Produce the diff overlay PNG.
    pub overlay: bool,
    /// Overlay pixels per reference pixel.
    pub overlay_scale: usize,
    /// Model unit symbol for reports (e.g. `mm`).
    pub unit: String,
    /// Number of worst-deviation runs reported per view.
    pub max_worst: usize,
}

impl Default for FitOptions {
    fn default() -> Self {
        Self { tol_px: None, overlay: true, overlay_scale: 2, unit: "u".into(), max_worst: 5 }
    }
}

/// Fit report plus optional overlay PNG.
#[derive(Debug, Clone)]
pub struct FitOutput {
    pub report: FitReport,
    pub overlay_png: Option<Vec<u8>>,
}

// ------------------------------------------------------------------------------------------------ geometry helpers

/// Exact squared Euclidean distance transform (Felzenszwalb & Huttenlocher) of a seed grid, in lattice units.
fn edt_sq(seeds: &[bool], w: usize, h: usize) -> Vec<f64> {
    const INF: f64 = 1e30;
    let mut g: Vec<f64> = seeds.iter().map(|&s| if s { 0.0 } else { INF }).collect();
    let n = w.max(h);
    let mut f = vec![0f64; n];
    let mut d = vec![0f64; n];
    let mut v = vec![0usize; n];
    let mut z = vec![0f64; n + 1];
    let mut pass = |f: &[f64], d: &mut [f64]| {
        let len = f.len();
        let mut k = 0usize;
        v[0] = 0;
        z[0] = -INF;
        z[1] = INF;
        for q in 1..len {
            let fq = f[q] + (q * q) as f64;
            let mut s;
            loop {
                let p = v[k];
                s = (fq - (f[p] + (p * p) as f64)) / (2.0 * (q as f64 - p as f64));
                if s <= z[k] && k > 0 {
                    k -= 1;
                } else {
                    break;
                }
            }
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = INF;
        }
        k = 0;
        for (q, dq) in d.iter_mut().enumerate() {
            while z[k + 1] < q as f64 {
                k += 1;
            }
            let p = v[k];
            let dx = q as f64 - p as f64;
            *dq = dx * dx + f[p];
        }
    };
    for x in 0..w {
        for y in 0..h {
            f[y] = g[y * w + x];
        }
        pass(&f[..h], &mut d[..h]);
        for y in 0..h {
            g[y * w + x] = d[y];
        }
    }
    for y in 0..h {
        f[..w].copy_from_slice(&g[y * w..y * w + w]);
        pass(&f[..w], &mut d[..w]);
        g[y * w..y * w + w].copy_from_slice(&d[..w]);
    }
    g
}

/// Close what is narrower than `2r` in a silhouette mask (`w` x `h` grid px): a morphological closing
/// by a disc of radius `r` grid px. Inside corners round to radius `r`; the grid is padded so that
/// the crop border does not erode the shape.
fn close_narrow(m: &mut [u8], w: usize, h: usize, r: f64) {
    if r > 0.0 {
        let pad = r.ceil() as usize + 1;
        let (pw, ph) = (w + 2 * pad, h + 2 * pad);
        let mut seed = vec![false; pw * ph];
        for y in 0..h {
            for x in 0..w {
                seed[(y + pad) * pw + x + pad] = m[y * w + x] != 0;
            }
        }
        if seed.iter().any(|&s| s) {
            let r2 = r * r + 1e-9;
            let d = edt_sq(&seed, pw, ph);
            // Dilated set; its complement seeds the erosion.
            let outside: Vec<bool> = d.iter().map(|&v| v > r2).collect();
            let e = edt_sq(&outside, pw, ph);
            for y in 0..h {
                for x in 0..w {
                    if e[(y + pad) * pw + x + pad] > r2 {
                        m[y * w + x] = 1;
                    }
                }
            }
        }
    }
}

/// Fill the background that the mask encloses: what is not 4-connected to the grid border.
fn fill_enclosed(m: &mut [u8], w: usize, h: usize) {
    let mut reach = vec![false; w * h];
    let mut stack: Vec<usize> = Vec::new();
    let push = |i: usize, reach: &mut [bool], stack: &mut Vec<usize>| {
        if m[i] == 0 && !reach[i] {
            reach[i] = true;
            stack.push(i);
        }
    };
    for x in 0..w {
        push(x, &mut reach, &mut stack);
        push((h - 1) * w + x, &mut reach, &mut stack);
    }
    for y in 0..h {
        push(y * w, &mut reach, &mut stack);
        push(y * w + w - 1, &mut reach, &mut stack);
    }
    while let Some(i) = stack.pop() {
        let (x, y) = (i % w, i / w);
        if x > 0 {
            push(i - 1, &mut reach, &mut stack);
        }
        if x + 1 < w {
            push(i + 1, &mut reach, &mut stack);
        }
        if y > 0 {
            push(i - w, &mut reach, &mut stack);
        }
        if y + 1 < h {
            push(i + w, &mut reach, &mut stack);
        }
    }
    for (v, &r) in m.iter_mut().zip(&reach) {
        if *v == 0 && !r {
            *v = 1;
        }
    }
}

/// Even-odd fill of closed polygons (grid px coordinates) at pixel centres.
fn fill_polygons(polys: &[Vec<[f64; 2]>], w: usize, h: usize) -> Vec<u8> {
    let mut m = vec![0u8; w * h];
    let mut xs: Vec<f64> = Vec::new();
    for y in 0..h {
        let py = y as f64 + 0.5;
        xs.clear();
        for poly in polys {
            let n = poly.len();
            for i in 0..n {
                let p = poly[i];
                let q = poly[(i + 1) % n];
                if (p[1] <= py) != (q[1] <= py) {
                    xs.push(p[0] + (py - p[1]) * (q[0] - p[0]) / (q[1] - p[1]));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        for pr in xs.chunks_exact(2) {
            let xa = (pr[0] - 0.5).ceil().fmax(0.0) as i64;
            let xb = ((pr[1] - 0.5).ceil() as i64).min(w as i64);
            for x in xa..xb {
                m[y * w + x as usize] = 1;
            }
        }
    }
    m
}

/// Interior crack points of a mask on the half-pixel lattice `(2w+1) x (2h+1)`.
/// Returns `(lattice index, inside pixel, outside pixel)` and whether the mask touches the grid border.
fn crack_points(m: &[u8], w: usize, h: usize) -> (Vec<(usize, usize, usize)>, bool) {
    let lw = 2 * w + 1;
    let mut out = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let a = m[y * w + x];
            if x + 1 < w {
                let b = m[y * w + x + 1];
                if a != b {
                    let (i, o) = if a != 0 { (y * w + x, y * w + x + 1) } else { (y * w + x + 1, y * w + x) };
                    out.push(((2 * y + 1) * lw + 2 * x + 2, i, o));
                }
            }
            if y + 1 < h {
                let b = m[(y + 1) * w + x];
                if a != b {
                    let (i, o) = if a != 0 { (y * w + x, (y + 1) * w + x) } else { ((y + 1) * w + x, y * w + x) };
                    out.push(((2 * y + 2) * lw + 2 * x + 1, i, o));
                }
            }
        }
    }
    let border = (0..w).any(|x| m[x] != 0 || m[(h - 1) * w + x] != 0) || (0..h).any(|y| m[y * w] != 0 || m[y * w + w - 1] != 0);
    (out, border)
}

/// Interior pixel-grid vertices `(2x, 2y)` on the lattice where a mask's surrounding pixels differ (contour corners).
fn corner_points(m: &[u8], w: usize, h: usize) -> Vec<usize> {
    let lw = 2 * w + 1;
    let mut out = Vec::new();
    for y in 1..h {
        for x in 1..w {
            let a = m[(y - 1) * w + x - 1];
            let b = m[(y - 1) * w + x];
            let c = m[y * w + x - 1];
            let d = m[y * w + x];
            if !(a == b && b == c && c == d) {
                out.push(2 * y * lw + 2 * x);
            }
        }
    }
    out
}

/// Membership of a lattice point in a pixel mask: `Some(true)` all touching pixels in, `Some(false)` none, `None` mixed.
fn lattice_membership(m: &[u8], w: usize, h: usize, li: usize, lj: usize) -> Option<bool> {
    let span = |l: usize| -> ([i64; 2], usize) {
        if l % 2 == 1 {
            ([(l as i64 - 1) / 2, 0], 1)
        } else {
            ([l as i64 / 2 - 1, l as i64 / 2], 2)
        }
    };
    let (xs, nx) = span(li);
    let (ys, ny) = span(lj);
    let (mut any_in, mut any_out) = (false, false);
    for &y in &ys[..ny] {
        for &x in &xs[..nx] {
            let inside = x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && m[y as usize * w + x as usize] != 0;
            if inside {
                any_in = true;
            } else {
                any_out = true;
            }
        }
    }
    match (any_in, any_out) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// One signed contour sample on the lattice.
#[derive(Clone, Copy)]
struct Sample {
    li: usize,
    lj: usize,
    /// signed distance in image px (+ = model outside the reference)
    d: f64,
    from_model: bool,
}

// ------------------------------------------------------------------------------------------------ overlay canvas

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Canvas {
    fn new(w: usize, h: usize, c: [u8; 4]) -> Self {
        let img = RgbaImage::new(w, h, c);
        Self { w, h, px: img.rgba }
    }
    #[inline]
    fn set(&mut self, x: i64, y: i64, c: [u8; 3]) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let i = (y as usize * self.w + x as usize) * 4;
            self.px[i..i + 3].copy_from_slice(&c);
            self.px[i + 3] = 255;
        }
    }
    #[inline]
    fn blend(&mut self, x: i64, y: i64, c: [u8; 3], a: f32) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let i = (y as usize * self.w + x as usize) * 4;
            for (k, &ck) in c.iter().enumerate() {
                self.px[i + k] = (self.px[i + k] as f32 * (1.0 - a) + ck as f32 * a).round() as u8;
            }
        }
    }
    fn rect(&mut self, x0: i64, y0: i64, x1: i64, y1: i64, c: [u8; 3]) {
        for x in x0..=x1 {
            self.set(x, y0, c);
            self.set(x, y1, c);
        }
        for y in y0..=y1 {
            self.set(x0, y, c);
            self.set(x1, y, c);
        }
    }
    fn fill(&mut self, x0: i64, y0: i64, x1: i64, y1: i64, c: [u8; 3]) {
        for y in y0..y1 {
            for x in x0..x1 {
                self.set(x, y, c);
            }
        }
    }
    fn text(&mut self, x: i64, y: i64, s: &str, c: [u8; 3], scale: i64) {
        let mut cx = x;
        for ch in s.chars() {
            let g = glyph(ch);
            for (row, bits) in g.iter().enumerate() {
                for col in 0..3 {
                    if (bits >> (2 - col)) & 1 != 0 {
                        for dy in 0..scale {
                            for dx in 0..scale {
                                self.set(cx + col * scale + dx, y + row as i64 * scale + dy, c);
                            }
                        }
                    }
                }
            }
            cx += 4 * scale;
        }
    }
}

fn text_width(s: &str, scale: i64) -> i64 {
    s.chars().count() as i64 * 4 * scale
}

fn glyph(c: char) -> [u8; 5] {
    match c.to_ascii_uppercase() {
        '0' => [7, 5, 5, 5, 7],
        '1' => [2, 6, 2, 2, 7],
        '2' => [7, 1, 7, 4, 7],
        '3' => [7, 1, 3, 1, 7],
        '4' => [5, 5, 7, 1, 1],
        '5' => [7, 4, 7, 1, 7],
        '6' => [7, 4, 7, 5, 7],
        '7' => [7, 1, 2, 2, 2],
        '8' => [7, 5, 7, 5, 7],
        '9' => [7, 5, 7, 1, 7],
        'A' => [2, 5, 7, 5, 5],
        'B' => [6, 5, 6, 5, 6],
        'C' => [3, 4, 4, 4, 3],
        'D' => [6, 5, 5, 5, 6],
        'E' => [7, 4, 6, 4, 7],
        'F' => [7, 4, 6, 4, 4],
        'G' => [3, 4, 5, 5, 3],
        'H' => [5, 5, 7, 5, 5],
        'I' => [7, 2, 2, 2, 7],
        'J' => [1, 1, 1, 5, 2],
        'K' => [5, 5, 6, 5, 5],
        'L' => [4, 4, 4, 4, 7],
        'M' => [5, 7, 7, 5, 5],
        'N' => [6, 5, 5, 5, 5],
        'O' => [2, 5, 5, 5, 2],
        'P' => [6, 5, 6, 4, 4],
        'Q' => [2, 5, 5, 6, 3],
        'R' => [6, 5, 6, 5, 5],
        'S' => [3, 4, 2, 1, 6],
        'T' => [7, 2, 2, 2, 2],
        'U' => [5, 5, 5, 5, 7],
        'V' => [5, 5, 5, 5, 2],
        'W' => [5, 5, 7, 7, 5],
        'X' => [5, 5, 2, 5, 5],
        'Y' => [5, 5, 2, 2, 2],
        'Z' => [7, 1, 2, 4, 7],
        '.' => [0, 0, 0, 0, 2],
        ',' => [0, 0, 0, 2, 4],
        '-' => [0, 0, 7, 0, 0],
        '+' => [0, 2, 7, 2, 0],
        '=' => [0, 7, 0, 7, 0],
        ':' => [0, 2, 0, 2, 0],
        '%' => [5, 1, 2, 4, 5],
        '/' => [1, 1, 2, 4, 4],
        '(' => [2, 4, 4, 4, 2],
        ')' => [2, 1, 1, 1, 2],
        '#' => [5, 7, 5, 7, 5],
        '_' => [0, 0, 0, 0, 7],
        '<' => [1, 2, 4, 2, 1],
        '>' => [4, 2, 1, 2, 4],
        '±' => [2, 7, 2, 0, 7],
        _ => [0; 5],
    }
}

const RED: [u8; 3] = [222, 24, 24];
const BLUE: [u8; 3] = [24, 84, 235];
const GREEN: [u8; 3] = [0, 140, 60];
const BAND: [u8; 3] = [70, 205, 110];
const REF_LINE: [u8; 3] = [20, 20, 20];
const MAGENTA: [u8; 3] = [200, 0, 200];
const LEGEND: [([u8; 3], &str); 5] = [
    (RED, "MODEL OUTSIDE REF"),
    (BLUE, "MODEL INSIDE / REF UNCOVERED"),
    (GREEN, "CONTOUR IN BAND"),
    (BAND, "TOL BAND"),
    (REF_LINE, "REF OUTLINE"),
];

// ------------------------------------------------------------------------------------------------ the fit

struct ViewWork {
    fit: ViewFit,
    panel: Option<Canvas>,
}

/// Supplies the mesh to measure for an optional part list (`None` = the whole scene).
pub type MeshFor<'a> = dyn Fn(Option<&[String]>) -> Result<PolyMesh, String> + 'a;

/// Run a reference fit.
///
/// `mesh_for(parts)` returns the mesh to measure (`None` = the whole scene); `load(path)` returns the bytes of an
/// image named in the calibration.
pub fn fit_reference(
    cal: &RefCalibration,
    mesh_for: &MeshFor<'_>,
    load: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    opts: &FitOptions,
) -> Result<FitOutput, String> {
    let t0 = std::time::Instant::now();
    let mut images: HashMap<String, RgbaImage> = HashMap::default();
    let mut get_image = |path: &str| -> Result<RgbaImage, String> {
        if let Some(img) = images.get(path) {
            return Ok(img.clone());
        }
        let bytes = load(path).map_err(|e| format!("cannot read image '{path}': {e}"))?;
        let img = decode_image(&bytes).map_err(|e| format!("cannot decode image '{path}': {e}"))?;
        images.insert(path.to_string(), img.clone());
        Ok(img)
    };
    let mut meshes: BTreeMap<Vec<String>, PolyMesh> = BTreeMap::new();
    let mut works: Vec<ViewWork> = Vec::with_capacity(cal.views.len());
    for view in &cal.views {
        let parts = view.parts.as_ref().or(cal.parts.as_ref());
        let key = parts.cloned().unwrap_or_default();
        if !meshes.contains_key(&key) {
            let m = mesh_for(parts.map(Vec::as_slice))?;
            meshes.insert(key.clone(), m);
        }
        let mesh = &meshes[&key];
        let img = view.image.as_deref().map(&mut get_image).transpose()?;
        let mask_img = view.mask.as_deref().map(&mut get_image).transpose()?;
        let tol = opts.tol_px.or(view.tol_px).unwrap_or(cal.tol_px);
        let w = fit_view(view, mesh, img.as_ref(), mask_img.as_ref(), tol, cal.oversample, opts)
            .map_err(|e| format!("view '{}': {e}", view.name))?;
        works.push(w);
    }
    let gated: Vec<&ViewFit> = works.iter().map(|w| &w.fit).filter(|f| !f.informational).collect();
    let pass = !gated.is_empty() && gated.iter().all(|f| f.pass == Some(true));
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let mut text = format!(
        "FIT {} [{elapsed_ms:.1}ms] views={}{} unit={}",
        if pass { "PASS" } else { "FAIL" },
        works.len(),
        {
            let info = works.iter().filter(|w| w.fit.informational).count();
            if info > 0 {
                format!(" ({info} info)")
            } else {
                String::new()
            }
        },
        opts.unit
    );
    for w in &works {
        text.push('\n');
        text.push_str(&view_text(&w.fit, &opts.unit));
    }

    let overlay_png = if opts.overlay {
        let panels: Vec<(&ViewFit, &Canvas)> = works.iter().filter_map(|w| w.panel.as_ref().map(|p| (&w.fit, p))).collect();
        Some(compose_overlay(&panels, pass))
    } else {
        None
    };
    Ok(FitOutput {
        report: FitReport {
            pass,
            unit: opts.unit.clone(),
            views: works.into_iter().map(|w| w.fit).collect(),
            elapsed_ms,
            calibration: cal.to_value(),
            text,
        },
        overlay_png,
    })
}

fn f1(v: f64) -> String {
    format!("{v:.1}")
}

fn view_text(f: &ViewFit, unit: &str) -> String {
    let mut s = format!("- {}{}:", f.name, if f.informational { " (info)" } else { "" });
    if let Some(iou) = f.iou {
        s.push_str(&format!(" IoU={iou:.3}"));
    }
    match (f.hausdorff_px, f.hausdorff_units) {
        (Some(hp), Some(hu)) => s.push_str(&format!(" H={}px ({}{unit})", f1(hp), fmt_num((hu * 100.0).round() / 100.0))),
        _ => s.push_str(" H=n/a"),
    }
    if let Some(m) = f.mean_px {
        s.push_str(&format!(" mean={}px", f1(m)));
    }
    if let Some(p) = f.within_tol_pct {
        // Rounded down, so a view with a point out of band never reads 100.0%.
        s.push_str(&format!(" in-band={:.1}%", (p * 10.0).floor() / 10.0));
    }
    s.push_str(&format!(" tol=±{}px (±{}{unit})", fmt_num(f.tol_px), fmt_num((f.tol_units * 1000.0).round() / 1000.0)));
    s.push_str(match f.pass {
        Some(true) => " PASS",
        Some(false) => " FAIL",
        None => " (no verdict)",
    });
    for d in &f.worst {
        s.push_str("\n  ");
        s.push_str(&d.text);
    }
    for n in &f.notes {
        s.push_str("\n  note: ");
        s.push_str(n);
    }
    s
}

fn fit_view(
    view: &RefView,
    mesh: &PolyMesh,
    img: Option<&RgbaImage>,
    mask_img: Option<&RgbaImage>,
    tol_px: f64,
    oversample: usize,
    opts: &FitOptions,
) -> Result<ViewWork, String> {
    let mut notes: Vec<String> = Vec::new();
    // ---- crop / grid
    let crop = match (view.crop, img) {
        (Some(c), Some(im)) => {
            if c[2] as usize > im.width || c[3] as usize > im.height {
                return Err(format!(
                    "crop [{},{},{},{}] exceeds the {}x{} image",
                    c[0], c[1], c[2], c[3], im.width, im.height
                ));
            }
            c
        }
        (Some(c), None) => c,
        (None, Some(im)) => [0, 0, im.width as i64, im.height as i64],
        (None, None) => return Err("no image and no crop".into()),
    };
    let (cw, ch) = ((crop[2] - crop[0]) as usize, (crop[3] - crop[1]) as usize);
    let mut os = oversample.max(1);
    while os > 1 && (2 * cw * os + 1) * (2 * ch * os + 1) > MAX_LATTICE {
        os -= 1;
    }
    if os != oversample {
        notes.push(format!("oversample reduced to {os} for a {cw}x{ch} crop"));
    }
    let k = os as f64;
    let (gw, gh) = (cw * os, ch * os);
    let base_cam = MeasuredCamera {
        right: view.right,
        up: view.up,
        origin_px: [view.origin_px[0] - crop[0] as f64, view.origin_px[1] - crop[1] as f64],
        px_per_unit: view.px_per_unit,
        width: cw,
        height: ch,
    };
    base_cam.validate()?;
    let cam = base_cam.oversampled(os);
    let to_grid = |p: [f64; 2]| -> [f64; 2] { [(p[0] - crop[0] as f64) * k, (p[1] - crop[1] as f64) * k] };
    let scale_mean = view.mean_scale();
    let px_area_units = 1.0 / (k * k * view.px_per_unit[0] * view.px_per_unit[1]);

    // ---- masks
    let mut model = silhouette_mask(mesh, &cam);
    for (key, what, w, holes) in [("fill_holes", "holes/slits", view.fill_holes, true), ("fill_slits", "slits", view.fill_slits, false)] {
        let Some(w) = w else { continue };
        let before = model.iter().filter(|&&m| m != 0).count();
        close_narrow(&mut model, gw, gh, 0.5 * w * k);
        if holes {
            fill_enclosed(&mut model, gw, gh);
        }
        let added = model.iter().filter(|&&m| m != 0).count() - before;
        if added > 0 {
            notes.push(format!("{key}: {:.0} px² of model {what} filled before measuring", added as f64 / (k * k)));
        }
    }
    let model_px = model.iter().filter(|&&m| m != 0).count();
    if model_px == 0 {
        notes.push("model silhouette does not reach the crop (check origin_px / px_per_unit / axes)".into());
    }
    let closed: Vec<Vec<[f64; 2]>> = view
        .outlines
        .iter()
        .filter(|o| o.closed)
        .map(|o| o.points.iter().map(|&p| to_grid(p)).collect())
        .collect();
    let open: Vec<Vec<[f64; 2]>> = view
        .outlines
        .iter()
        .filter(|o| !o.closed)
        .map(|o| o.points.iter().map(|&p| to_grid(p)).collect())
        .collect();
    let mut reference: Option<Vec<u8>> = None;
    if !closed.is_empty() {
        reference = Some(fill_polygons(&closed, gw, gh));
        if view.mask.is_some() {
            notes.push("closed outlines given: mask image ignored for measuring".into());
        }
    } else if let Some(mi) = mask_img {
        let (ox, oy) = if mi.width == cw && mi.height == ch {
            (0usize, 0usize)
        } else if mi.width >= crop[2] as usize && mi.height >= crop[3] as usize {
            (crop[0] as usize, crop[1] as usize)
        } else {
            return Err(format!(
                "mask is {}x{}: it must match the crop ({cw}x{ch}) or cover the crop in image coordinates",
                mi.width, mi.height
            ));
        };
        let use_alpha = mi.has_transparency();
        let mut m = vec![0u8; gw * gh];
        for gy in 0..gh {
            for gx in 0..gw {
                let (sx, sy) = (ox + gx / os, oy + gy / os);
                let inside = if use_alpha {
                    mi.get(sx, sy)[3] >= 128
                } else {
                    mi.luma(sx, sy) < view.mask_threshold
                };
                m[gy * gw + gx] = u8::from(inside != view.mask_invert);
            }
        }
        reference = Some(m);
    }
    let lw = 2 * gw + 1;
    let lh = 2 * gh + 1;

    // ---- reference contour points on the lattice
    let mut ref_seed = vec![false; lw * lh];
    let mut ref_pts: Vec<usize> = Vec::new();
    let push_ref = |x: f64, y: f64, seed: &mut [bool], pts: &mut Vec<usize>| {
        let li = (2.0 * x).round();
        let lj = (2.0 * y).round();
        if li >= 0.0 && lj >= 0.0 && (li as usize) < lw && (lj as usize) < lh {
            let idx = lj as usize * lw + li as usize;
            if !seed[idx] {
                seed[idx] = true;
                pts.push(idx);
            }
        }
    };
    let sample_poly = |poly: &[[f64; 2]], closed: bool, f: &mut dyn FnMut(f64, f64)| {
        let n = poly.len();
        let segs = if closed { n } else { n - 1 };
        for i in 0..segs {
            let (p, q) = (poly[i], poly[(i + 1) % n]);
            let len = (q[0] - p[0]).fhypot(q[1] - p[1]);
            let steps = (len / 0.25).ceil().fmax(1.0) as usize;
            for s in 0..=steps {
                let t = s as f64 / steps as f64;
                f(p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t);
            }
        }
    };
    let mut ref_border = false;
    let mut ref_corners: Vec<usize> = Vec::new();
    if !closed.is_empty() {
        for poly in &closed {
            sample_poly(poly, true, &mut |x, y| push_ref(x, y, &mut ref_seed, &mut ref_pts));
        }
    } else if let Some(r) = &reference {
        let (cracks, border) = crack_points(r, gw, gh);
        ref_border = border;
        for (idx, _, _) in cracks {
            if !ref_seed[idx] {
                ref_seed[idx] = true;
                ref_pts.push(idx);
            }
        }
        ref_corners = corner_points(r, gw, gh);
        for &idx in &ref_corners {
            ref_seed[idx] = true;
        }
    }
    let n_closed_ref = ref_pts.len();
    for poly in &open {
        sample_poly(poly, false, &mut |x, y| push_ref(x, y, &mut ref_seed, &mut ref_pts));
    }
    if ref_border {
        notes.push("reference mask touches the crop border; border edges are not measured".into());
    }

    // ---- model contour
    let (model_cracks, model_border) = crack_points(&model, gw, gh);
    if model_border {
        notes.push("model silhouette is cut by the crop border; border edges are not measured".into());
    }
    let mut model_seed = vec![false; lw * lh];
    for &(idx, _, _) in &model_cracks {
        model_seed[idx] = true;
    }
    for idx in corner_points(&model, gw, gh) {
        model_seed[idx] = true;
    }

    let has_ref_geom = !ref_pts.is_empty();
    let lattice_to_img = 1.0 / (2.0 * k); // lattice unit -> image px
    let mut samples: Vec<Sample> = Vec::new();
    let mut m2r: Option<DirStats> = None;
    let mut r2m: Option<DirStats> = None;
    if has_ref_geom && !model_cracks.is_empty() {
        // model -> reference (only against closed references: open traces cover part of the contour)
        if n_closed_ref > 0 {
            let mut closed_seed = vec![false; lw * lh];
            for &idx in &ref_pts[..n_closed_ref] {
                closed_seed[idx] = true;
            }
            for &idx in &ref_corners {
                closed_seed[idx] = true;
            }
            let dt = edt_sq(&closed_seed, lw, lh);
            let r = reference.as_ref();
            for &(idx, ip, op) in &model_cracks {
                let dist = dt[idx].sqrt() * lattice_to_img;
                let sign = match r {
                    Some(r) if r[ip] != 0 && r[op] != 0 => -1.0,
                    _ => 1.0,
                };
                samples.push(Sample { li: idx % lw, lj: idx / lw, d: sign * dist, from_model: true });
            }
            m2r = Some(dir_stats(samples.iter().filter(|s| s.from_model)));
        }
        // reference -> model
        let dt = edt_sq(&model_seed, lw, lh);
        for &idx in &ref_pts {
            let (li, lj) = (idx % lw, idx / lw);
            let dist = dt[idx].sqrt() * lattice_to_img;
            let sign = match lattice_membership(&model, gw, gh, li, lj) {
                Some(false) => -1.0,
                _ => 1.0,
            };
            samples.push(Sample { li, lj, d: sign * dist, from_model: false });
        }
        r2m = Some(dir_stats(samples.iter().filter(|s| !s.from_model)));
    } else if !has_ref_geom {
        notes.push("no reference outline or mask: overlay only, no verdict".into());
    } else {
        notes.push("model has no contour in this view".into());
    }

    // ---- metrics
    let iou = reference.as_ref().map(|r| {
        let (mut inter, mut uni) = (0usize, 0usize);
        for (&a, &b) in model.iter().zip(r) {
            inter += usize::from(a != 0 && b != 0);
            uni += usize::from(a != 0 || b != 0);
        }
        if uni == 0 {
            0.0
        } else {
            inter as f64 / uni as f64
        }
    });
    let area_ref = reference.as_ref().map(|r| r.iter().filter(|&&m| m != 0).count() as f64 * px_area_units);
    let tol_units = tol_px / scale_mean;
    // Distances are measured between points of a lattice with a step of 1/(2k) image px, so a
    // contour lying exactly at the tolerance can measure up to half a step beyond it (sqrt(65)/4 =
    // 2.016 px for 2 px at oversample 2). At the tolerance is inside: the band is `tol` plus half
    // a lattice step.
    let band = tol_px + 0.25 / k + 1e-9;
    let (hausdorff_px, mean_px, within_pct) = if samples.is_empty() {
        (None, None, None)
    } else {
        let hmax = samples.iter().map(|s| s.d.abs()).fold(0.0, f64::fmax);
        let mean = samples.iter().map(|s| s.d.abs()).sum::<f64>() / samples.len() as f64;
        let within = samples.iter().filter(|s| s.d.abs() <= band).count() as f64 / samples.len() as f64;
        (Some(hmax), Some(mean), Some(100.0 * within))
    };
    let pass = if samples.is_empty() {
        if has_ref_geom {
            Some(false)
        } else {
            None
        }
    } else {
        hausdorff_px.map(|h| h <= band)
    };

    // ---- worst-deviation runs
    let worst = cluster_deviations(&samples, view, crop, k, band, opts);

    let fit = ViewFit {
        name: view.name.clone(),
        informational: view.informational,
        camera: base_cam.describe(),
        mapping: view.mapping(),
        iou,
        area_model: model_px as f64 * px_area_units,
        area_ref,
        model_to_ref: m2r,
        ref_to_model: r2m,
        hausdorff_px,
        hausdorff_units: hausdorff_px.map(|h| h / scale_mean),
        mean_px,
        mean_units: mean_px.map(|m| m / scale_mean),
        within_tol_pct: within_pct,
        tol_px,
        tol_units,
        pass,
        worst,
        notes,
    };

    // ---- overlay panel
    let panel = if opts.overlay {
        let ov = opts.overlay_scale.clamp(1, 8);
        let (pw, ph) = (cw * ov, ch * ov);
        let mut cv = Canvas::new(pw, ph, [255, 255, 255, 255]);
        let band_l = tol_px * 2.0 * k;
        let band_sq = band_l * band_l;
        let ref_dt = if has_ref_geom { Some(edt_sq(&ref_seed, lw, lh)) } else { None };
        for y in 0..ph {
            for x in 0..pw {
                // reference crop, lightened
                let (ix, iy) = (crop[0] as usize + x / ov, crop[1] as usize + y / ov);
                let base = img.map_or([255, 255, 255], |im| {
                    let p = im.get(ix.min(im.width - 1), iy.min(im.height - 1));
                    [p[0], p[1], p[2]]
                });
                let c = base.map(|b| (b as f32 * 0.6 + 255.0 * 0.4).round() as u8);
                cv.set(x as i64, y as i64, c);
                let gx = ((x as f64 + 0.5) * k / ov as f64) as usize;
                let gy = ((y as f64 + 0.5) * k / ov as f64) as usize;
                let (gx, gy) = (gx.min(gw - 1), gy.min(gh - 1));
                if let Some(dt) = &ref_dt {
                    if dt[(2 * gy + 1) * lw + 2 * gx + 1] <= band_sq {
                        cv.blend(x as i64, y as i64, BAND, 0.28);
                    }
                }
                let m = model[gy * gw + gx] != 0;
                match &reference {
                    Some(r) => {
                        let rr = r[gy * gw + gx] != 0;
                        if m && !rr {
                            cv.blend(x as i64, y as i64, RED, 0.38);
                        } else if rr && !m {
                            cv.blend(x as i64, y as i64, BLUE, 0.38);
                        }
                    }
                    None => {
                        if m {
                            cv.blend(x as i64, y as i64, RED, 0.16);
                        }
                    }
                }
            }
        }
        let to_ov = |li: usize, lj: usize| -> (i64, i64) {
            let s = ov as f64 / (2.0 * k);
            ((li as f64 * s).floor() as i64, (lj as f64 * s).floor() as i64)
        };
        // grid lines (sheet px) with labels
        if view.grid_px > 0.0 {
            let gp = view.grid_px;
            let mut gx = (crop[0] as f64 / gp).ceil() * gp;
            while gx <= crop[2] as f64 {
                let x = ((gx - crop[0] as f64) * ov as f64) as i64;
                for y in 0..ph as i64 {
                    cv.blend(x, y, [60, 90, 200], 0.35);
                }
                cv.text(x + 2, 2, &fmt_num(gx), [40, 70, 190], 1);
                gx += gp;
            }
            let mut gy = (crop[1] as f64 / gp).ceil() * gp;
            while gy <= crop[3] as f64 {
                let y = ((gy - crop[1] as f64) * ov as f64) as i64;
                for x in 0..pw as i64 {
                    cv.blend(x, y, [60, 90, 200], 0.35);
                }
                cv.text(2, y + 2, &fmt_num(gy), [40, 70, 190], 1);
                gy += gp;
            }
        }
        // reference outline
        for &idx in &ref_pts {
            let (x, y) = to_ov(idx % lw, idx / lw);
            cv.set(x, y, REF_LINE);
        }
        // contour samples coloured by deviation (model contour drawn 2 px wide)
        if samples.iter().any(|s| s.from_model) {
            for s in samples.iter().filter(|s| s.from_model) {
                let c = dev_color(s.d, band);
                let (x, y) = to_ov(s.li, s.lj);
                cv.set(x, y, c);
                cv.set(x + 1, y, c);
                cv.set(x, y + 1, c);
                cv.set(x + 1, y + 1, c);
            }
        } else {
            for &(idx, _, _) in &model_cracks {
                let (x, y) = to_ov(idx % lw, idx / lw);
                cv.set(x, y, RED);
                cv.set(x + 1, y + 1, RED);
            }
        }
        for s in samples.iter().filter(|s| !s.from_model && s.d.abs() > band) {
            let (x, y) = to_ov(s.li, s.lj);
            cv.set(x, y, dev_color(s.d, band));
        }
        // worst-run markers
        for d in &fit.worst {
            let x0 = ((d.px_box[0] - crop[0] as f64) * ov as f64).floor() as i64 - 4;
            let y0 = ((d.px_box[1] - crop[1] as f64) * ov as f64).floor() as i64 - 4;
            let x1 = ((d.px_box[2] - crop[0] as f64) * ov as f64).ceil() as i64 + 4;
            let y1 = ((d.px_box[3] - crop[1] as f64) * ov as f64).ceil() as i64 + 4;
            cv.rect(x0, y0, x1, y1, MAGENTA);
            let label = format!("{}", d.rank);
            cv.fill(x0, y0 - 12, x0 + text_width(&label, 2) + 2, y0, [255, 255, 255]);
            cv.text(x0 + 1, y0 - 11, &label, MAGENTA, 2);
        }
        Some(cv)
    } else {
        None
    };
    Ok(ViewWork { fit, panel })
}

/// Colour of a deviation `d` against the band (tolerance plus measuring slack, see `fit_view`).
fn dev_color(d: f64, band: f64) -> [u8; 3] {
    if d > band {
        RED
    } else if d < -band {
        BLUE
    } else {
        GREEN
    }
}

fn dir_stats<'a>(it: impl Iterator<Item = &'a Sample>) -> DirStats {
    let (mut n, mut sum, mut mo, mut mi) = (0usize, 0.0, 0.0f64, 0.0f64);
    for s in it {
        n += 1;
        sum += s.d.abs();
        if s.d > 0.0 {
            mo = mo.fmax(s.d);
        } else {
            mi = mi.fmax(-s.d);
        }
    }
    DirStats { samples: n, mean_px: if n > 0 { sum / n as f64 } else { 0.0 }, max_outside_px: mo, max_inside_px: mi }
}

/// Group out-of-band (or, when everything is in band, the largest) deviations into connected contour runs.
fn cluster_deviations(
    samples: &[Sample],
    view: &RefView,
    crop: [i64; 4],
    k: f64,
    band: f64,
    opts: &FitOptions,
) -> Vec<Deviation> {
    if samples.is_empty() || opts.max_worst == 0 {
        return Vec::new();
    }
    let max_abs = samples.iter().map(|s| s.d.abs()).fold(0.0, f64::fmax);
    if max_abs < 1e-9 {
        return Vec::new();
    }
    let any_out = max_abs > band;
    let thr = if any_out { band } else { 0.6 * max_abs };
    let cand: Vec<&Sample> = samples.iter().filter(|s| s.d.abs() > thr + 1e-12 && s.d.abs() > 0.0).collect();
    // link radius: 2 image px on the lattice
    let r = (4.0 * k).ceil() as i64;
    let mut cells: HashMap<(i64, i64, bool), Vec<usize>> = HashMap::default();
    for (i, s) in cand.iter().enumerate() {
        cells
            .entry((s.li as i64 / r, s.lj as i64 / r, s.d > 0.0))
            .or_default()
            .push(i);
    }
    let mut label = vec![usize::MAX; cand.len()];
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for start in 0..cand.len() {
        if label[start] != usize::MAX {
            continue;
        }
        let gid = groups.len();
        let mut stack = vec![start];
        label[start] = gid;
        let mut members = Vec::new();
        while let Some(i) = stack.pop() {
            members.push(i);
            let s = cand[i];
            let (cx, cy, pos) = (s.li as i64 / r, s.lj as i64 / r, s.d > 0.0);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if let Some(list) = cells.get(&(cx + dx, cy + dy, pos)) {
                        for &j in list {
                            if label[j] == usize::MAX {
                                let t = cand[j];
                                if (t.li as i64 - s.li as i64).abs() <= r && (t.lj as i64 - s.lj as i64).abs() <= r {
                                    label[j] = gid;
                                    stack.push(j);
                                }
                            }
                        }
                    }
                }
            }
        }
        groups.push(members);
    }
    // Merge runs of the same sign that describe one feature from both sides (model contour vs reference trace,
    // which sit |d| apart): boxes closer than the smaller run's deviation + 1 px.
    let lat_per_px = 2.0 * k;
    let gbox = |g: &[usize]| -> (f64, f64, f64, f64, f64, bool) {
        let (mut x0, mut y0, mut x1, mut y1, mut md) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN, 0.0f64);
        for &i in g {
            let s = cand[i];
            x0 = x0.fmin(s.li as f64);
            x1 = x1.fmax(s.li as f64);
            y0 = y0.fmin(s.lj as f64);
            y1 = y1.fmax(s.lj as f64);
            md = md.fmax(s.d.abs());
        }
        (x0, y0, x1, y1, md, cand[g[0]].d > 0.0)
    };
    let mut boxes: Vec<_> = groups.iter().map(|g| gbox(g)).collect();
    let mut merged = true;
    while merged {
        merged = false;
        'outer: for a in 0..groups.len() {
            for b in a + 1..groups.len() {
                let (ax0, ay0, ax1, ay1, amd, apos) = boxes[a];
                let (bx0, by0, bx1, by1, bmd, bpos) = boxes[b];
                if apos != bpos {
                    continue;
                }
                let gap_x = (bx0 - ax1).fmax(ax0 - bx1).fmax(0.0);
                let gap_y = (by0 - ay1).fmax(ay0 - by1).fmax(0.0);
                if gap_x.fhypot(gap_y) <= (amd.fmin(bmd) + 1.0) * lat_per_px {
                    let mut taken = groups.remove(b);
                    boxes.remove(b);
                    groups[a].append(&mut taken);
                    boxes[a] = gbox(&groups[a]);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }
    let lat_to_img = |l: usize, o: i64| -> f64 { o as f64 + l as f64 / (2.0 * k) };
    let mut devs: Vec<Deviation> = groups
        .iter()
        .map(|g| {
            let mut maxd: f64 = 0.0;
            let mut sum = 0.0;
            let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            let mut model_n = 0usize;
            let mut ref_n = 0usize;
            for &i in g {
                let s = cand[i];
                maxd = maxd.fmax(s.d.abs());
                sum += s.d.abs();
                let (px, py) = (lat_to_img(s.li, crop[0]), lat_to_img(s.lj, crop[1]));
                x0 = x0.fmin(px);
                x1 = x1.fmax(px);
                y0 = y0.fmin(py);
                y1 = y1.fmax(py);
                if s.from_model {
                    model_n += 1;
                } else {
                    ref_n += 1;
                }
            }
            let outside = cand[g[0]].d > 0.0;
            let (a0, b0) = view.px_to_model(x0, y1);
            let (a1, b1) = view.px_to_model(x1, y0);
            let range_a = [a0.fmin(a1), a0.fmax(a1)];
            let range_b = [b0.fmin(b1), b0.fmax(b1)];
            // crack points are 1 grid px of contour each; reference samples are 0.5 lattice apart (~0.125 px at os=2)
            let length_px = if model_n > 0 { model_n as f64 / k } else { ref_n as f64 * 0.25 / k };
            Deviation {
                rank: 0,
                side: if outside { "outside" } else { "inside" }.into(),
                max_px: maxd,
                max_units: maxd / view.mean_scale(),
                mean_px: sum / g.len() as f64,
                length_px,
                px_box: [x0, y0, x1, y1],
                axes: [axis_name(view.right).to_string(), axis_name(view.up).to_string()],
                range_a,
                range_b,
                within_tol: maxd <= band,
                text: String::new(),
            }
        })
        .collect();
    devs.sort_by(|a, b| b.max_px.total_cmp(&a.max_px).then(b.length_px.total_cmp(&a.length_px)));
    devs.truncate(opts.max_worst);
    for (i, d) in devs.iter_mut().enumerate() {
        d.rank = i + 1;
        let sgn = if d.side == "outside" { '+' } else { '-' };
        let rng = |r: [f64; 2]| -> String {
            if (r[1] - r[0]).abs() < 0.05 {
                fmt_num((r[0] * 10.0).round() / 10.0)
            } else {
                format!("{}..{}", fmt_num((r[0] * 10.0).round() / 10.0), fmt_num((r[1] * 10.0).round() / 10.0))
            }
        };
        d.text = format!(
            "#{} model {sgn}{}px ({sgn}{}{}) {} at {}={}, {}={} (sheet px {}..{}, {}..{}; run {}px){}",
            d.rank,
            f1(d.max_px),
            fmt_num((d.max_units * 100.0).round() / 100.0),
            opts.unit,
            if d.side == "outside" { "outside" } else { "inside" },
            d.axes[0],
            rng(d.range_a),
            d.axes[1],
            rng(d.range_b),
            d.px_box[0].round(),
            d.px_box[2].round(),
            d.px_box[1].round(),
            d.px_box[3].round(),
            d.length_px.round(),
            if d.within_tol { " within tol" } else { "" }
        );
    }
    devs
}

fn compose_overlay(panels: &[(&ViewFit, &Canvas)], pass: bool) -> Vec<u8> {
    const HEAD: i64 = 30;
    const FOOT: i64 = 22;
    const GAP: i64 = 12;
    if panels.is_empty() {
        let mut cv = Canvas::new(320, 40, [240, 240, 240, 255]);
        cv.text(6, 14, "NO VIEWS", REF_LINE, 2);
        return encode_png_rgba(cv.w as u32, cv.h as u32, &cv.px);
    }
    let width: i64 = panels.iter().map(|(_, c)| c.w as i64).sum::<i64>() + GAP * (panels.len() as i64 + 1);
    let height: i64 = panels.iter().map(|(_, c)| c.h as i64).max().unwrap_or(0) + HEAD + FOOT + GAP;
    let legend_w: i64 = LEGEND.iter().map(|(_, l)| 16 + text_width(l, 2) + 18).sum::<i64>() + 2 * GAP + text_width("FIT FAIL", 2);
    let mut cv = Canvas::new(width.max(legend_w) as usize, height as usize, [236, 238, 242, 255]);
    let mut x = GAP;
    for (fit, p) in panels {
        let verdict = match fit.pass {
            Some(true) => "PASS",
            Some(false) => "FAIL",
            None => "-",
        };
        let mut l1 = format!("{}{} {verdict}", fit.name, if fit.informational { " (INFO)" } else { "" });
        if let Some(iou) = fit.iou {
            l1.push_str(&format!("  IOU {iou:.3}"));
        }
        let mut l2 = String::new();
        if let Some(h) = fit.hausdorff_px {
            l2.push_str(&format!("H {}PX", f1(h)));
        }
        if let Some(m) = fit.mean_px {
            l2.push_str(&format!("  MEAN {}PX", f1(m)));
        }
        l2.push_str(&format!("  TOL ±{}PX", fmt_num(fit.tol_px)));
        let vc = match fit.pass {
            Some(true) => GREEN,
            Some(false) => RED,
            None => [90, 90, 90],
        };
        cv.text(x, 3, &l1, vc, 2);
        cv.text(x, 17, &l2, REF_LINE, 2);
        for yy in 0..p.h {
            let src = &p.px[yy * p.w * 4..(yy + 1) * p.w * 4];
            let dy = (HEAD + yy as i64) as usize;
            let off = (dy * cv.w + x as usize) * 4;
            cv.px[off..off + src.len()].copy_from_slice(src);
        }
        cv.rect(x - 1, HEAD - 1, x + p.w as i64, HEAD + p.h as i64, [150, 150, 160]);
        x += p.w as i64 + GAP;
    }
    // legend
    let ly = height - FOOT + 4;
    let mut lx = GAP;
    for &(c, label) in &LEGEND {
        cv.fill(lx, ly, lx + 12, ly + 10, c);
        cv.text(lx + 16, ly, label, REF_LINE, 2);
        lx += 16 + text_width(label, 2) + 18;
    }
    let verdict = if pass { "FIT PASS" } else { "FIT FAIL" };
    let vw = text_width(verdict, 2);
    cv.text(cv.w as i64 - vw - GAP, ly, verdict, if pass { GREEN } else { RED }, 2);
    encode_png_rgba(cv.w as u32, cv.h as u32, &cv.px)
}

/// Load and decode every image a calibration names and check each crop lies inside its image.
/// Returns one line per image (`path WxH`) for echoing.
pub fn check_images(cal: &RefCalibration, load: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<Vec<String>, String> {
    let mut seen: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for v in &cal.views {
        for p in v.image.iter().chain(v.mask.iter()) {
            if !seen.contains_key(p) {
                let bytes = load(p).map_err(|e| format!("view '{}': cannot read image '{p}': {e}", v.name))?;
                let img = decode_image(&bytes).map_err(|e| format!("view '{}': cannot decode '{p}': {e}", v.name))?;
                seen.insert(p.clone(), (img.width, img.height));
            }
        }
        if let (Some(c), Some(im)) = (v.crop, v.image.as_ref()) {
            let (w, h) = seen[im];
            if c[2] as usize > w || c[3] as usize > h {
                return Err(format!(
                    "view '{}': crop [{},{},{},{}] exceeds the {w}x{h} image '{im}'",
                    v.name, c[0], c[1], c[2], c[3]
                ));
            }
        }
    }
    Ok(seen.into_iter().map(|(p, (w, h))| format!("{p} {w}x{h}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edt_matches_brute_force() {
        let (w, h) = (23usize, 17usize);
        let mut seeds = vec![false; w * h];
        for &(x, y) in &[(3usize, 4usize), (20, 1), (11, 15), (0, 16)] {
            seeds[y * w + x] = true;
        }
        let dt = edt_sq(&seeds, w, h);
        for y in 0..h {
            for x in 0..w {
                let mut best = f64::MAX;
                for sy in 0..h {
                    for sx in 0..w {
                        if seeds[sy * w + sx] {
                            let d = (x as f64 - sx as f64).powi(2) + (y as f64 - sy as f64).powi(2);
                            best = best.fmin(d);
                        }
                    }
                }
                assert!((dt[y * w + x] as f64 - best).abs() < 1e-3, "({x},{y}) {} vs {best}", dt[y * w + x]);
            }
        }
    }

    #[test]
    fn polygon_fill_pixel_centres() {
        let sq = vec![[[2.0, 2.0], [6.0, 2.0], [6.0, 5.0], [2.0, 5.0]].to_vec()];
        let m = fill_polygons(&sq, 10, 8);
        assert_eq!(m.iter().filter(|&&v| v != 0).count(), 12);
        assert_eq!(m[2 * 10 + 2], 1);
        assert_eq!(m[2 * 10 + 6], 0);
    }

    #[test]
    fn calibration_mapping_text() {
        let cal = RefCalibration::from_json(
            r#"{"views":[{"name":"side","crop":[720,120,1280,390],"origin_px":[1035,380],"px_per_unit":4.66,"right":"-x","up":"+z"}]}"#,
        )
        .expect("parse");
        assert_eq!(cal.views[0].mapping(), "x = (1035 - px)/4.66, z = (380 - py)/4.66");
        let p = cal.views[0].model_to_px(10.0, 20.0);
        assert!((p[0] - (1035.0 - 46.6)).abs() < 1e-9 && (p[1] - (380.0 - 93.2)).abs() < 1e-9);
    }
}
