//! Blender's CurveMapping (BKE colortools): a curve through points with Auto, Auto Clamped or
//! Vector handles, tabulated into 257 samples and read back linearly, then clipped to 0..1.
//! Used by the Hook modifier's Custom Curve falloff. Matches Blender 5.1 within float precision
//! (the curve is evaluated in f64 here; Blender works in f32).

/// Handle type of a curve point (Blender's `handle_type`).
use crate::fmath::Fmath;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveHandle {
    Auto,
    AutoClamped,
    Vector,
}

impl CurveHandle {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "auto" => Ok(Self::Auto),
            "auto_clamped" | "clamped" => Ok(Self::AutoClamped),
            "vector" => Ok(Self::Vector),
            other => Err(format!("unknown handle type \"{other}\" (auto, auto_clamped, vector)")),
        }
    }
}

/// One point of the curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvePoint {
    pub x: f64,
    pub y: f64,
    pub handle: CurveHandle,
}

/// Samples in the table (Blender's `CM_TABLE`); the table holds one more.
const TABLE: usize = 256;
/// Points per Bezier segment before resampling (Blender's `CM_RESOL`).
const RESOL: usize = 32;
const FLT_EPS: f64 = 1.192_092_9e-7;

/// A tabulated curve, ready to evaluate.
#[derive(Debug, Clone)]
pub struct CurveMap {
    min: f64,
    inv_step: f64,
    table: Vec<(f64, f64)>,
}

struct Bez {
    p: [f64; 2],
    h1: [f64; 2],
    h2: [f64; 2],
    kind: CurveHandle,
}

/// Blender's `calchandle_curvemap`.
fn calc_handle(b: &mut Bez, prev: Option<[f64; 2]>, next: Option<[f64; 2]>) {
    let p2 = b.p;
    let (p1, p3) = match (prev, next) {
        (Some(a), Some(c)) => (a, c),
        (None, Some(c)) => ([2.0 * p2[0] - c[0], 2.0 * p2[1] - c[1]], c),
        (Some(a), None) => (a, [2.0 * p2[0] - a[0], 2.0 * p2[1] - a[1]]),
        (None, None) => return,
    };
    let da = [p2[0] - p1[0], p2[1] - p1[1]];
    let db = [p3[0] - p2[0], p3[1] - p2[1]];
    let mut la = da[0].fhypot(da[1]);
    let mut lb = db[0].fhypot(db[1]);
    if la == 0.0 {
        la = 1.0;
    }
    if lb == 0.0 {
        lb = 1.0;
    }
    if b.kind != CurveHandle::Vector {
        let t = [db[0] / lb + da[0] / la, db[1] / lb + da[1] / la];
        let len = t[0].fhypot(t[1]) * 2.5614;
        if len != 0.0 {
            let a = la / len;
            b.h1 = [p2[0] - t[0] * a, p2[1] - t[1] * a];
            let c = lb / len;
            b.h2 = [p2[0] + t[0] * c, p2[1] + t[1] * c];
            if b.kind == CurveHandle::AutoClamped {
                if let (Some(pv), Some(nx)) = (prev, next) {
                    let (y1, y2) = (pv[1] - p2[1], nx[1] - p2[1]);
                    if (y1 <= 0.0 && y2 <= 0.0) || (y1 >= 0.0 && y2 >= 0.0) {
                        // An extreme: flat handles.
                        b.h1[1] = p2[1];
                        b.h2[1] = p2[1];
                    } else if y1 <= 0.0 {
                        // Handles do not go beyond the neighbours' heights.
                        b.h1[1] = b.h1[1].fmax(pv[1]);
                        b.h2[1] = b.h2[1].fmin(nx[1]);
                    } else {
                        b.h1[1] = b.h1[1].fmin(pv[1]);
                        b.h2[1] = b.h2[1].fmax(nx[1]);
                    }
                }
            }
        }
    } else {
        b.h1 = [p2[0] - da[0] / 3.0, p2[1] - da[1] / 3.0];
        b.h2 = [p2[0] + db[0] / 3.0, p2[1] + db[1] / 3.0];
    }
}

/// Re-point an end handle at the nearest handle of its neighbour, keeping its length (Blender's
/// first / last handle correction). `toward` is the neighbour's facing handle, `inner` the end
/// point's handle on the curve side, `outer` the other one.
fn correct_end(p: [f64; 2], toward: [f64; 2], inner: &mut [f64; 2], outer: &mut [f64; 2], first: bool) {
    let hlen = (inner[0] - p[0]).fhypot(inner[1] - p[1]);
    let mut v = toward;
    if (first && v[0] < p[0]) || (!first && v[0] > p[0]) {
        v[0] = p[0];
    }
    let v = [v[0] - p[0], v[1] - p[1]];
    let nlen = v[0].fhypot(v[1]);
    if nlen > FLT_EPS {
        let v = [v[0] * hlen / nlen, v[1] * hlen / nlen];
        *inner = [p[0] + v[0], p[1] + v[1]];
        *outer = [p[0] - v[0], p[1] - v[1]];
    }
}

impl CurveMap {
    /// Blender's default curve: (0, 0) to (1, 1), Auto handles (a straight line).
    pub fn linear() -> Self {
        let pts = [CurvePoint { x: 0.0, y: 0.0, handle: CurveHandle::Auto }, CurvePoint { x: 1.0, y: 1.0, handle: CurveHandle::Auto }];
        // Two finite points always tabulate.
        Self::new(&pts).unwrap_or(Self { min: 0.0, inv_step: TABLE as f64, table: vec![(0.0, 0.0); TABLE + 1] })
    }

    /// Tabulate a curve over the clip rectangle 0..1 (widened to the points), as Blender's
    /// `curvemap_make_table`. Points are sorted by x.
    pub fn new(points: &[CurvePoint]) -> Result<Self, String> {
        if points.len() < 2 {
            return Err("a curve needs at least 2 points".into());
        }
        if points.iter().any(|p| !(p.x.is_finite() && p.y.is_finite())) {
            return Err("curve points must be finite".into());
        }
        let mut pts = points.to_vec();
        pts.sort_by(|a, b| a.x.total_cmp(&b.x));
        let min = pts.iter().map(|p| p.x).fold(0.0_f64, f64::fmin);
        let max = pts.iter().map(|p| p.x).fold(1.0_f64, f64::fmax);
        let mut bz: Vec<Bez> = pts.iter().map(|p| Bez { p: [p.x, p.y], h1: [p.x, p.y], h2: [p.x, p.y], kind: p.handle }).collect();
        let n = bz.len();
        for i in 0..n {
            let prev = (i > 0).then(|| bz[i - 1].p);
            let next = (i + 1 < n).then(|| bz[i + 1].p);
            calc_handle(&mut bz[i], prev, next);
        }
        if n > 2 {
            if bz[0].kind == CurveHandle::Auto {
                let toward = bz[1].h1;
                let b = &mut bz[0];
                correct_end(b.p, toward, &mut b.h2, &mut b.h1, true);
            }
            if bz[n - 1].kind == CurveHandle::Auto {
                let toward = bz[n - 2].h2;
                let b = &mut bz[n - 1];
                correct_end(b.p, toward, &mut b.h1, &mut b.h2, false);
            }
        }
        // The Bezier segments, RESOL points each.
        let mut all: Vec<(f64, f64)> = Vec::with_capacity((n - 1) * RESOL);
        for w in bz.windows(2) {
            let (v1, v4) = (w[0].p, w[1].p);
            let (mut v2, mut v3) = (w[0].h2, w[1].h1);
            // Blender's correct_bezpart: handles may not reach past the next key in x.
            let h1 = [v1[0] - v2[0], v1[1] - v2[1]];
            let h2 = [v4[0] - v3[0], v4[1] - v3[1]];
            let (len, l1, l2) = (v4[0] - v1[0], h1[0].abs(), h2[0].abs());
            if l1 + l2 != 0.0 && l1 + l2 > len {
                let f = len / (l1 + l2);
                v2 = [v1[0] - f * h1[0], v1[1] - f * h1[1]];
                v3 = [v4[0] - f * h2[0], v4[1] - f * h2[1]];
            }
            for k in 0..RESOL {
                let t = k as f64 / (RESOL - 1) as f64;
                let s = 1.0 - t;
                let (a, b, c, d) = (s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
                all.push((a * v1[0] + b * v2[0] + c * v3[0] + d * v4[0], a * v1[1] + b * v2[1] + c * v3[1] + d * v4[1]));
            }
        }
        // Resample at TABLE + 1 equal x steps; outside the points the ends extend flat.
        let step = (max - min) / TABLE as f64;
        let last = all.len() - 1;
        let mut j = 0usize;
        let mut table = Vec::with_capacity(TABLE + 1);
        for a in 0..=TABLE {
            let x = min + step * a as f64;
            while x >= all[j].0 && j != last {
                j += 1;
            }
            let y = if j == 0 || (x >= all[j].0 && j == last) {
                if x <= all[0].0 {
                    all[0].1
                } else {
                    all[last].1
                }
            } else {
                let span = all[j].0 - all[j - 1].0;
                let f = if span > FLT_EPS { (all[j].0 - x) / span } else { 0.0 };
                f * all[j - 1].1 + (1.0 - f) * all[j].1
            };
            table.push((x, y));
        }
        Ok(Self { min, inv_step: 1.0 / step, table })
    }

    /// The curve at `x`, clipped to 0..1 (Blender's `BKE_curvemapping_evaluateF` with clipping on).
    pub fn eval(&self, x: f64) -> f64 {
        let fi = (x - self.min) * self.inv_step;
        let y = if !(0.0..=TABLE as f64).contains(&fi) {
            if x <= self.table[0].0 {
                self.table[0].1
            } else {
                self.table[TABLE].1
            }
        } else {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "fi is checked to lie in 0..=TABLE")]
            let i = fi as usize;
            if i >= TABLE {
                self.table[TABLE].1
            } else {
                let f = fi - i as f64;
                (1.0 - f) * self.table[i].1 + f * self.table[i + 1].1
            }
        };
        y.clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_curve_is_the_identity() {
        let c = CurveMap::linear();
        for k in 0..=20 {
            let x = k as f64 / 20.0;
            assert!((c.eval(x) - x).abs() < 1e-9, "{x}: {}", c.eval(x));
        }
    }

    #[test]
    fn vector_handles_give_straight_segments() {
        let v = CurveHandle::Vector;
        let c = CurveMap::new(&[CurvePoint { x: 0.0, y: 0.0, handle: v }, CurvePoint { x: 0.5, y: 1.0, handle: v }, CurvePoint { x: 1.0, y: 0.0, handle: v }])
            .expect("curve");
        assert!((c.eval(0.25) - 0.5).abs() < 1e-9 && (c.eval(0.75) - 0.5).abs() < 1e-9);
    }
}
