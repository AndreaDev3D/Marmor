//! `facets(u, v, LIST)` in formulas: bodies with flat broken faces seen from the front, as a height.
//! Walls of rock, rubble, paving, broken masonry. Every body is the lowest of its own planes inside
//! its rectangle; the highest body at a point shows. A grid keeps long lists quick.

use crate::fmath::Fmath;
use crate::formula::Rows;

/// The value where no body stands.
pub(crate) const NOTHING: f64 = -1e6;

pub(crate) struct Facets {
    rows: std::sync::Arc<Rows>,
    period: [f64; 2],
    low: [f64; 2],
    size: [f64; 2],
    n: [usize; 2],
    /// For every field of the grid the bodies over it, moved by whole periods.
    bins: Vec<Vec<(u32, [f64; 2])>>,
}

impl Facets {
    /// Rows `(u0, v0, u1, v1, a, b, c[, a, b, c, ...])`; a period of 0 does not repeat.
    pub(crate) fn new(rows: std::sync::Arc<Rows>, period: [f64; 2]) -> Result<Self, String> {
        if rows.width < 7 || (rows.width - 4) % 3 != 0 {
            return Err(format!("facets() needs rows (u0, v0, u1, v1, a, b, c[, a, b, c, ...]), these have {} numbers", rows.width));
        }
        if rows.iter().any(|r| r.iter().any(|v| !v.is_finite()) || r[2] <= r[0] || r[3] <= r[1]) {
            return Err("facets() needs finite numbers, u1 more than u0 and v1 more than v0".into());
        }
        if period.iter().any(|p| !p.is_finite() || *p < 0.0) {
            return Err("facets() needs periods of 0 (no repeat) or more".into());
        }
        let (mut low, mut high) = ([0.0; 2], period);
        for k in 0..2 {
            if period[k] == 0.0 {
                low[k] = rows.iter().map(|r| r[k]).fold(f64::INFINITY, Fmath::fmin);
                high[k] = rows.iter().map(|r| r[k + 2]).fold(f64::NEG_INFINITY, Fmath::fmax);
            } else if rows.iter().any(|r| r[k + 2] - r[k] > 8.0 * period[k]) {
                return Err("facets() has a body longer than 8 periods".into());
            }
        }
        let n = [((2.0 * rows.len() as f64).sqrt().ceil() as usize).clamp(1, 128); 2];
        let size = [(high[0] - low[0]) / n[0] as f64, (high[1] - low[1]) / n[1] as f64];
        let mut bins = vec![Vec::new(); n[0] * n[1]];
        for (i, r) in rows.iter().enumerate() {
            let shifts = |k: usize| -> Vec<f64> {
                if period[k] == 0.0 {
                    return vec![0.0];
                }
                let first = -(r[k + 2] / period[k]).floor() as i64;
                let last = ((period[k] - r[k]) / period[k]).floor() as i64;
                (first..=last).map(|s| s as f64 * period[k]).collect()
            };
            let span = |k: usize, by: f64| {
                let at = |v: f64| ((v + by - low[k]) / size[k]).floor().clamp(0.0, (n[k] - 1) as f64) as usize;
                at(r[k])..=at(r[k + 2])
            };
            for du in shifts(0) {
                for dv in shifts(1) {
                    for q in span(1, dv) {
                        for p in span(0, du) {
                            bins[q * n[0] + p].push((i as u32, [du, dv]));
                        }
                    }
                }
            }
        }
        Ok(Self { rows, period, low, size, n, bins })
    }

    pub(crate) fn data(&self) -> (&[f64], [f64; 2]) {
        (&self.rows.data, self.period)
    }

    /// Bodies a point has to look at, on average.
    pub(crate) fn load(&self) -> usize {
        self.bins.iter().map(Vec::len).sum::<usize>() / self.bins.len().max(1)
    }

    /// The height of the topmost body and its row.
    pub(crate) fn at(&self, q: [f64; 2]) -> (f64, Option<u32>) {
        let (mut p, mut f) = (q, [0usize; 2]);
        for k in 0..2 {
            if self.period[k] > 0.0 {
                p[k] = q[k].rem_euclid(self.period[k]);
            }
            let t = (p[k] - self.low[k]) / self.size[k];
            if !(0.0..=self.n[k] as f64).contains(&t) {
                return (NOTHING, None);
            }
            f[k] = (t as usize).min(self.n[k] - 1);
        }
        let mut best = (NOTHING, None);
        for (i, by) in &self.bins[f[1] * self.n[0] + f[0]] {
            let r = &self.rows.data[*i as usize * self.rows.width..(*i as usize + 1) * self.rows.width];
            let (u, v) = (p[0] - by[0], p[1] - by[1]);
            if u < r[0] || u > r[2] || v < r[1] || v > r[3] {
                continue;
            }
            let (du, dv) = (u - 0.5 * (r[0] + r[2]), v - 0.5 * (r[1] + r[3]));
            let h = r[4..].chunks_exact(3).fold(f64::INFINITY, |h, c| h.fmin(c[2] + c[0] * du + c[1] * dv));
            if h > best.0 {
                best = (h, Some(*i));
            }
        }
        best
    }

    /// A number 0 to 1 for the topmost body, -1 where none stands.
    pub(crate) fn id(&self, q: [f64; 2]) -> f64 {
        self.at(q).1.map_or(-1.0, |i| {
            let mut h = (u64::from(i) + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            (h >> 40) as f64 / (1u64 << 24) as f64
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn body(u0: f64, v0: f64, u1: f64, v1: f64, c: f64) -> Vec<f64> {
        vec![u0, v0, u1, v1, 0.0, 0.0, c, -1.0, 0.5, c]
    }

    fn many(k: usize) -> Vec<Vec<f64>> {
        (0..k).map(|i| { let t = i as f64; let (u, v) = ((t * 0.73).fsin() * 5.0, (t * 1.31).fcos() * 4.0); body(u, v, u + 0.3 + (t * 0.3).fsin().abs(), v + 0.5, (t * 2.1).fsin()) }).collect()
    }

    #[test]
    fn a_body_is_the_lowest_of_its_planes_and_the_highest_body_shows() {
        let f = Facets::new(Arc::new(Rows::new(&[body(0.0, 0.0, 2.0, 2.0, 1.0), body(1.0, 0.0, 4.0, 2.0, 0.4)]).unwrap()), [0.0; 2]).unwrap();
        assert_eq!(f.at([0.5, 1.0]), (1.0, Some(0)));
        assert_eq!(f.at([1.8, 1.0]), (0.4, Some(1)));
        assert!((f.at([1.5, 1.0]).0 - 0.5).abs() < 1e-12);
        assert_eq!(f.at([9.0, 1.0]), (NOTHING, None));
        assert_eq!((f.id([9.0, 1.0]), f.id([0.5, 1.0]) == f.id([1.8, 1.0])), (-1.0, false));
    }

    #[test]
    fn the_grid_finds_what_a_look_at_every_body_finds_and_repeats() {
        let list = many(300);
        for period in [[0.0, 0.0], [6.0, 5.0], [6.0, 0.0]] {
            let f = Facets::new(Arc::new(Rows::new(&list).unwrap()), period).unwrap();
            for i in 0..4000 {
                let q = [(i as f64 * 0.377).fsin() * 9.0, (i as f64 * 0.611).fcos() * 9.0];
                let mut want = NOTHING;
                for r in &list {
                    for a in -4..=4 {
                        for b in -4..=4 {
                            if a != 0 && period[0] == 0.0 || b != 0 && period[1] == 0.0 {
                                continue;
                            }
                            let (u, v) = (q[0] + a as f64 * period[0], q[1] + b as f64 * period[1]);
                            if u >= r[0] && u <= r[2] && v >= r[1] && v <= r[3] {
                                let (du, dv) = (u - 0.5 * (r[0] + r[2]), v - 0.5 * (r[1] + r[3]));
                                want = want.fmax((r[6] + r[4] * du + r[5] * dv).fmin(r[9] + r[7] * du + r[8] * dv));
                            }
                        }
                    }
                }
                assert!((f.at(q).0 - want).abs() < 1e-9, "{period:?} {q:?}: {} instead of {want}", f.at(q).0);
            }
        }
    }

    #[test]
    fn says_what_is_wrong_with_the_rows() {
        let new = |r: Vec<f64>| Facets::new(Arc::new(Rows::new(&[r]).unwrap()), [0.0; 2]).err().unwrap_or_default();
        assert!(new(vec![0.0; 8]).contains("8 numbers"));
        assert!(new(vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]).contains("u1 more than u0"));
    }
}
