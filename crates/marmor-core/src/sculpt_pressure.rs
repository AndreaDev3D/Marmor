//! Pen pressure for the sculpt brushes (Blender's Stroke > Pressure settings): a stroke point
//! may carry a pressure 0..1 and the brush maps it to strength and size as Blender's
//! `brush_strength`, `brush_dynamic_size_get`, `brush_plane_offset_get`,
//! `area_normal_and_center_get_position_radius`, `cache_paint_invariants_update` (hardness) and the
//! auto-smooth of `do_brush_action` do (`editors/sculpt_paint/sculpt.cc`), through the brush's
//! pressure curves.
//!
//! The curves are Blender's `CurveMapping` (one channel), as the brush pressure curves use it
//! (`blenkernel/intern/colortools.cc`: `calchandle_curvemap`, `curvemap_make_table`,
//! `BKE_curvemap_evaluateF`; `curve.cc`: `BKE_curve_correct_bezpart`,
//! `BKE_curve_forward_diff_bezier`), ported in single precision as Blender computes it.
//!
//! The points are joined by Bézier segments with automatic handles (or vector / auto-clamped
//! handles per point), sampled into a 257-entry table over the points' x range (at least the
//! clip rectangle 0..1) that is read by linear interpolation; outside the points the curve is
//! extended (Extrapolated, the default of a brush curve, or Horizontal). Values are clipped to
//! 0..1 (the brush curves' Use Clipping).

use crate::fmath::Fmath;
use crate::sculpt::Brush;

/// Handle type of a curve point (Blender's point handle_type).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    Auto,
    AutoClamped,
    Vector,
}

impl Handle {
    pub fn parse(s: &str) -> Result<Handle, String> {
        Ok(match s.to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "auto" => Handle::Auto,
            "auto_clamped" | "clamped" => Handle::AutoClamped,
            "vector" => Handle::Vector,
            o => return Err(format!("unknown curve handle \"{o}\" (auto, auto_clamped, vector)")),
        })
    }
}

const CM_RESOL: usize = 32;
const CM_TABLE: usize = 256;

#[derive(Clone, Copy)]
struct Bez {
    /// Left handle, point, right handle.
    vec: [[f32; 2]; 3],
    h: Handle,
}

/// A sampled curve, ready to evaluate.
#[derive(Debug, Clone)]
pub struct CurveMap {
    table: Vec<[f32; 2]>,
    mintable: f32,
    range: f32,
    /// Extend: Extrapolated (true) or Horizontal, with the end handles' unit directions.
    extrapolate: bool,
    ext_in: [f32; 2],
    ext_out: [f32; 2],
}

impl CurveMap {
    /// The straight line (0,0)-(1,1): Blender's default pressure curve.
    pub fn linear() -> CurveMap {
        CurveMap::new(&[(0.0, 0.0, Handle::Auto), (1.0, 1.0, Handle::Auto)], true).expect("two points")
    }

    /// Points sorted by x (as Blender keeps them); at least two, coordinates in 0..1.
    /// `extrapolate`: Blender's Extend (Extrapolated, the default of a new curve, or Horizontal).
    pub fn new(points: &[(f64, f64, Handle)], extrapolate: bool) -> Result<CurveMap, String> {
        if points.len() < 2 {
            return Err("a curve needs at least two points".into());
        }
        for &(x, y, _) in points {
            if !(x.is_finite() && y.is_finite() && (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)) {
                return Err(format!("curve points must be (x, y) with both in 0..1 (got ({x}, {y}))"));
            }
        }
        let mut pts: Vec<(f32, f32, Handle)> = points.iter().map(|&(x, y, h)| (x as f32, y as f32, h)).collect();
        // Blender sorts the points by x (stable for equal x).
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let n = pts.len();
        let (mut mintable, mut maxtable) = (0.0f32, 1.0f32);
        let mut bezt: Vec<Bez> = pts
            .iter()
            .map(|&(x, y, h)| {
                mintable = mintable.fmin(x);
                maxtable = maxtable.fmax(x);
                Bez { vec: [[0.0; 2], [x, y], [0.0; 2]], h }
            })
            .collect();
        for a in 0..n {
            let prev = if a > 0 { Some(bezt[a - 1]) } else { None };
            let next = if a + 1 < n { Some(bezt[a + 1]) } else { None };
            calchandle(&mut bezt[a], prev.as_ref(), next.as_ref());
        }
        // The first and last handles point to the closest handle instead of the next point.
        if n > 2 {
            if bezt[0].h == Handle::Auto {
                let hlen = dist(bezt[0].vec[1], bezt[0].vec[2]);
                let mut v = bezt[1].vec[0];
                v[0] = v[0].fmax(bezt[0].vec[1][0]);
                let v = [v[0] - bezt[0].vec[1][0], v[1] - bezt[0].vec[1][1]];
                let nlen = (v[0] * v[0] + v[1] * v[1]).sqrt();
                if nlen > f32::EPSILON {
                    let v = [v[0] * (hlen / nlen), v[1] * (hlen / nlen)];
                    let p = bezt[0].vec[1];
                    bezt[0].vec[2] = [v[0] + p[0], v[1] + p[1]];
                    bezt[0].vec[0] = [p[0] - v[0], p[1] - v[1]];
                }
            }
            let a = n - 1;
            if bezt[a].h == Handle::Auto {
                let hlen = dist(bezt[a].vec[1], bezt[a].vec[0]);
                let mut v = bezt[a - 1].vec[2];
                v[0] = v[0].fmin(bezt[a].vec[1][0]);
                let v = [v[0] - bezt[a].vec[1][0], v[1] - bezt[a].vec[1][1]];
                let nlen = (v[0] * v[0] + v[1] * v[1]).sqrt();
                if nlen > f32::EPSILON {
                    let v = [v[0] * (hlen / nlen), v[1] * (hlen / nlen)];
                    let p = bezt[a].vec[1];
                    bezt[a].vec[0] = [v[0] + p[0], v[1] + p[1]];
                    bezt[a].vec[2] = [p[0] - v[0], p[1] - v[1]];
                }
            }
        }
        // The Bézier segments, CM_RESOL points each.
        let mut all: Vec<[f32; 2]> = Vec::with_capacity((n - 1) * CM_RESOL);
        for a in 0..n - 1 {
            let (mut s, mut e) = (bezt[a], bezt[a + 1]);
            let (v1, v4) = (s.vec[1], e.vec[1]);
            correct_bezpart(v1, &mut s.vec[2], &mut e.vec[0], v4);
            bezt[a].vec[2] = s.vec[2];
            bezt[a + 1].vec[0] = e.vec[0];
            let xs = forward_diff(s.vec[1][0], s.vec[2][0], e.vec[0][0], e.vec[1][0], CM_RESOL - 1);
            let ys = forward_diff(s.vec[1][1], s.vec[2][1], e.vec[0][1], e.vec[1][1], CM_RESOL - 1);
            all.extend(xs.iter().zip(&ys).map(|(&x, &y)| [x, y]));
        }
        let unit = |v: [f32; 2]| {
            let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
            [v[0] / l, v[1] / l]
        };
        let ext_in = unit([bezt[0].vec[0][0] - bezt[0].vec[1][0], bezt[0].vec[0][1] - bezt[0].vec[1][1]]);
        let ext_out = unit([bezt[n - 1].vec[1][0] - bezt[n - 1].vec[2][0], bezt[n - 1].vec[1][1] - bezt[n - 1].vec[2][1]]);
        let extend = |x: f32, first: [f32; 2], last: [f32; 2]| -> f32 { calc_extend(extrapolate, ext_in, ext_out, x, first, last) };
        let table_range = maxtable - mintable;
        let range = (1.0f32 / 256.0) * table_range;
        let first = all[0];
        let last = *all.last().expect("segments");
        let lasti = all.len() - 1;
        let mut table = Vec::with_capacity(CM_TABLE + 1);
        let mut pi = 0usize;
        for a in 0..=CM_TABLE {
            let cur_x = mintable + range * a as f32;
            while cur_x >= all[pi][0] && pi != lasti {
                pi += 1;
            }
            let y = if pi == 0 || (pi == lasti && cur_x >= all[pi][0]) {
                if (cur_x - all[pi][0]).abs() <= 1e-6 {
                    all[pi][1]
                } else {
                    extend(cur_x, first, last)
                }
            } else {
                let mut fac1 = all[pi][0] - all[pi - 1][0];
                let fac2 = all[pi][0] - cur_x;
                fac1 = if fac1 > f32::EPSILON { fac2 / fac1 } else { 0.0 };
                fac1 * all[pi - 1][1] + (1.0 - fac1) * all[pi][1]
            };
            table.push([cur_x, y]);
        }
        Ok(CurveMap { table, mintable, range: 1.0 / range, extrapolate, ext_in, ext_out })
    }

    /// `BKE_curvemapping_evaluateF` with clipping to 0..1.
    pub fn eval(&self, value: f64) -> f64 {
        let value = value as f32;
        let fi = (value - self.mintable) * self.range;
        let i = fi as i32;
        let v = if !(0.0..=CM_TABLE as f32).contains(&fi) {
            calc_extend(self.extrapolate, self.ext_in, self.ext_out, value, self.table[0], self.table[CM_TABLE])
        } else if i < 0 {
            self.table[0][1]
        } else if i as usize >= CM_TABLE {
            self.table[CM_TABLE][1]
        } else {
            let f = fi - i as f32;
            (1.0 - f) * self.table[i as usize][1] + f * self.table[i as usize + 1][1]
        };
        v.clamp(0.0, 1.0) as f64
    }
}

/// `curvemap_calc_extend`: `x` outside `first`..`last`.
fn calc_extend(extrapolate: bool, ext_in: [f32; 2], ext_out: [f32; 2], x: f32, first: [f32; 2], last: [f32; 2]) -> f32 {
    if x <= first[0] {
        if !extrapolate {
            return first[1];
        }
        if ext_in[0] == 0.0 {
            return first[1] + ext_in[1] * 10000.0;
        }
        return first[1] + ext_in[1] * (x - first[0]) / ext_in[0];
    }
    if x >= last[0] {
        if !extrapolate {
            return last[1];
        }
        if ext_out[0] == 0.0 {
            return last[1] - ext_out[1] * 10000.0;
        }
        return last[1] + ext_out[1] * (x - last[0]) / ext_out[0];
    }
    0.0
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1])).sqrt()
}

/// `calchandle_curvemap` (no wrapping).
fn calchandle(b: &mut Bez, prev: Option<&Bez>, next: Option<&Bez>) {
    let p2 = b.vec[1];
    let p1 = match prev {
        Some(p) => p.vec[1],
        None => {
            let p3 = next.expect("two points").vec[1];
            [2.0 * p2[0] - p3[0], 2.0 * p2[1] - p3[1]]
        }
    };
    let p3 = match next {
        Some(n) => n.vec[1],
        None => {
            let p1 = prev.expect("two points").vec[1];
            [2.0 * p2[0] - p1[0], 2.0 * p2[1] - p1[1]]
        }
    };
    let da = [p2[0] - p1[0], p2[1] - p1[1]];
    let db = [p3[0] - p2[0], p3[1] - p2[1]];
    let mut len_a = (da[0] * da[0] + da[1] * da[1]).sqrt();
    let mut len_b = (db[0] * db[0] + db[1] * db[1]).sqrt();
    if len_a == 0.0 {
        len_a = 1.0;
    }
    if len_b == 0.0 {
        len_b = 1.0;
    }
    if matches!(b.h, Handle::Auto | Handle::AutoClamped) {
        let t = [db[0] / len_b + da[0] / len_a, db[1] / len_b + da[1] / len_a];
        let len = (t[0] * t[0] + t[1] * t[1]).sqrt() * 2.5614;
        if len != 0.0 {
            let la = len_a / len;
            b.vec[0] = [p2[0] - t[0] * la, p2[1] - t[1] * la];
            let lb = len_b / len;
            b.vec[2] = [p2[0] + t[0] * lb, p2[1] + t[1] * lb];
            if b.h == Handle::AutoClamped {
                if let (Some(pv), Some(nx)) = (prev, next) {
                    let yd1 = pv.vec[1][1] - p2[1];
                    let yd2 = nx.vec[1][1] - p2[1];
                    if (yd1 <= 0.0 && yd2 <= 0.0) || (yd1 >= 0.0 && yd2 >= 0.0) {
                        b.vec[0][1] = p2[1];
                        b.vec[2][1] = p2[1];
                    } else if yd1 <= 0.0 {
                        b.vec[0][1] = pv.vec[1][1].fmax(b.vec[0][1]);
                        b.vec[2][1] = nx.vec[1][1].fmin(b.vec[2][1]);
                    } else {
                        b.vec[0][1] = pv.vec[1][1].fmin(b.vec[0][1]);
                        b.vec[2][1] = nx.vec[1][1].fmax(b.vec[2][1]);
                    }
                }
            }
        }
    }
    if b.h == Handle::Vector {
        b.vec[0] = [p2[0] - da[0] / 3.0, p2[1] - da[1] / 3.0];
        b.vec[2] = [p2[0] + db[0] / 3.0, p2[1] + db[1] / 3.0];
    }
}

/// `BKE_curve_correct_bezpart`.
fn correct_bezpart(v1: [f32; 2], v2: &mut [f32; 2], v3: &mut [f32; 2], v4: [f32; 2]) {
    let h1 = [v1[0] - v2[0], v1[1] - v2[1]];
    let h2 = [v4[0] - v3[0], v4[1] - v3[1]];
    let len = v4[0] - v1[0];
    let (len1, len2) = (h1[0].abs(), h2[0].abs());
    if len1 + len2 == 0.0 {
        return;
    }
    if len1 + len2 > len {
        let fac = len / (len1 + len2);
        *v2 = [v1[0] - fac * h1[0], v1[1] - fac * h1[1]];
        *v3 = [v4[0] - fac * h2[0], v4[1] - fac * h2[1]];
    }
}

/// `BKE_curve_forward_diff_bezier`: `it + 1` points.
fn forward_diff(q0: f32, q1: f32, q2: f32, q3: f32, it: usize) -> Vec<f32> {
    let mut f = it as f32;
    let rt0 = q0;
    let rt1 = 3.0 * (q1 - q0) / f;
    f *= f;
    let rt2 = 3.0 * (q0 - 2.0 * q1 + q2) / f;
    f *= it as f32;
    let rt3 = (q3 - q0 + 3.0 * (q1 - q2)) / f;
    let (mut a, mut b, mut c, d) = (rt0, rt1 + rt2 + rt3, 2.0 * rt2 + 6.0 * rt3, 6.0 * rt3);
    let mut out = Vec::with_capacity(it + 1);
    for _ in 0..=it {
        out.push(a);
        a += b;
        b += c;
        c += d;
    }
    out
}


/// Pressure settings of a sculpt call (Blender's brush Stroke > Pressure toggles and curves).
/// `None` = Blender's Essentials brush.
#[derive(Debug, Clone, Default)]
pub struct PressureOpts {
    /// Pen pressure per stroke point, one list per stroke (Blender's stroke item `pressure`);
    /// empty: 1 everywhere.
    pub values: Vec<Vec<f64>>,
    /// Strength Pressure (`use_pressure_strength`; on for most Essentials brushes).
    pub strength: Option<bool>,
    /// Size Pressure (`use_pressure_size`; on for Clay Thumb only).
    pub size: Option<bool>,
    /// Strength pressure curve (`curve_strength`; `None`: the straight line).
    pub strength_curve: Option<CurveMap>,
    /// Size pressure curve (`curve_size`; `None`: the straight line).
    pub size_curve: Option<CurveMap>,
    /// Plane Offset Pressure (`use_offset_pressure`).
    pub offset: bool,
    /// Area Radius Pressure (`use_pressure_area_radius`, plane brushes).
    pub area_radius: bool,
    /// Hardness Pressure (`use_hardness_pressure`); `hardness_invert`: Invert Hardness Pressure.
    pub hardness: bool,
    pub hardness_invert: bool,
    /// Inverse Smooth Pressure (`use_inverse_smooth_pressure`: auto-smooth times `1 - pressure`;
    /// on for Clay).
    pub inverse_smooth: Option<bool>,
}

/// Blender's grab tools (`is_grab_tool` in brush.cc): no size, strength, hardness or auto-smooth
/// pressure; their pressure is the first step's.
pub fn is_grab_tool(brush: Brush, cloth_grab: bool) -> bool {
    matches!(brush, Brush::Grab | Brush::SnakeHook | Brush::ElasticDeform | Brush::Pose | Brush::Boundary | Brush::Thumb | Brush::Rotate) || (brush == Brush::Cloth && cloth_grab)
}

/// The pressure settings resolved for one brush.
pub(crate) struct Pressure<'a> {
    o: &'a PressureOpts,
    brush: Brush,
    grab: bool,
    alpha: bool,
    size: bool,
    inverse_smooth: bool,
}

impl<'a> Pressure<'a> {
    pub(crate) fn new(brush: Brush, cloth_grab: bool, o: &'a PressureOpts) -> Pressure<'a> {
        let grab = is_grab_tool(brush, cloth_grab);
        // Essentials: Strength Pressure off for Grab, Thumb, Elastic Grab, Pose, Boundary, Smear,
        // Smear Multires Displacement, Draw Face Sets and Grab Cloth.
        let essentials_alpha =
            !(matches!(brush, Brush::Grab | Brush::Thumb | Brush::ElasticDeform | Brush::Pose | Brush::Boundary | Brush::Smear | Brush::DisplacementSmear | Brush::DrawFaceSets)
                || (brush == Brush::Cloth && cloth_grab));
        Pressure {
            o,
            brush,
            grab,
            alpha: o.strength.unwrap_or(essentials_alpha),
            size: o.size.unwrap_or(brush == Brush::ClayThumb) && !grab,
            inverse_smooth: o.inverse_smooth.unwrap_or(brush == Brush::Clay) && !grab,
        }
    }

    /// Stroke point pressures of stroke `si` (1 when none are given).
    pub(crate) fn of_stroke(&self, si: usize, n: usize) -> Vec<f64> {
        self.o.values.get(si).cloned().unwrap_or_else(|| vec![1.0; n])
    }

    fn eval(curve: &Option<CurveMap>, p: f64) -> f64 {
        match curve {
            Some(c) => c.eval(p),
            None => p.clamp(0.0, 1.0),
        }
    }

    /// The pressure term of Blender's `brush_strength` (multiplies the pressure-free strength).
    pub(crate) fn strength(&self, p: f64) -> f64 {
        let pc = if self.alpha { Self::eval(&self.o.strength_curve, p) } else { 1.0 };
        match self.brush {
            Brush::Clay => pc.powi(4),
            Brush::ClayStrips => pc.fpowf(1.5),
            Brush::ClayThumb | Brush::Paint => pc * pc,
            Brush::Grab | Brush::SnakeHook | Brush::ElasticDeform | Brush::Pose | Brush::Boundary | Brush::Simplify => 1.0,
            Brush::Cloth if self.grab => 1.0,
            _ => pc,
        }
    }

    /// `brush_dynamic_size_get`: the radius at pressure `p` (`stabilized`: Clay Thumb's
    /// stabilized pressure).
    pub(crate) fn radius(&self, r: f64, p: f64, stabilized: f64) -> f64 {
        if !self.size {
            return r;
        }
        let pe = Self::eval(&self.o.size_curve, p);
        match self.brush {
            Brush::Clay => (r * 0.2).fmax(r * pe * pe * pe),
            Brush::ClayStrips => (r * 0.3).fmax(r * pe.fpowf(1.5)),
            Brush::ClayThumb => r * Self::eval(&self.o.size_curve, stabilized),
            _ => r * pe,
        }
    }

    /// `brush_plane_offset_get`.
    pub(crate) fn plane_offset(&self, offset: f64, p: f64) -> f64 {
        if self.o.offset {
            offset * p
        } else {
            offset
        }
    }

    /// The plane brushes' area radius factor (`BRUSH_AREA_RADIUS_PRESSURE`).
    pub(crate) fn area_radius(&self, factor: f64, p: f64) -> f64 {
        if self.o.area_radius {
            factor * p
        } else {
            factor
        }
    }

    /// `cache_paint_invariants_update`: hardness at pressure `p`.
    pub(crate) fn hardness(&self, h: f64, p: f64) -> f64 {
        if self.o.hardness && !self.grab {
            h * if self.o.hardness_invert { 1.0 - p } else { p }
        } else {
            h
        }
    }

    /// Auto-smooth strength at pressure `p` (Inverse Smooth Pressure).
    pub(crate) fn autosmooth(&self, a: f64, p: f64) -> f64 {
        if self.inverse_smooth {
            a * (1.0 - p)
        } else {
            a
        }
    }
}

/// Clay Thumb's pressure stabilizer (`clay_thumb_brush.pressure_stabilizer`): the mean of the last
/// 10 steps' pressures; the first step of a stroke clears it and adds nothing.
#[derive(Default)]
pub(crate) struct Stabilizer {
    buf: [f64; 10],
    idx: usize,
}

impl Stabilizer {
    /// Updates for one step and returns the stabilized pressure.
    pub(crate) fn step(&mut self, first: bool, p: f64) -> f64 {
        if first {
            self.buf = [0.0; 10];
            self.idx = 0;
        } else {
            self.buf[self.idx] = p;
            self.idx = (self.idx + 1) % self.buf.len();
        }
        self.buf.iter().sum::<f64>() / self.buf.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_curve_is_the_identity() {
        let c = CurveMap::linear();
        for k in 0..=20 {
            let x = k as f64 / 20.0;
            assert!((c.eval(x) - x).abs() < 1e-6, "{x} -> {}", c.eval(x));
        }
    }

    #[test]
    fn stabilizer_ramps_over_ten_steps() {
        let mut s = Stabilizer::default();
        assert_eq!(s.step(true, 1.0), 0.0);
        assert!((s.step(false, 1.0) - 0.1).abs() < 1e-12);
        for _ in 0..20 {
            s.step(false, 0.5);
        }
        assert!((s.step(false, 0.5) - 0.5).abs() < 1e-12);
    }
}
