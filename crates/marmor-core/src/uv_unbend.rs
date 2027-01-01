//! Long bent UV islands made straight before they are packed. A limb, a root or a tail unwraps as
//! a banana: the box around it is mostly empty, and the whole picture gets coarser for it.
//! The island is laid along its own middle line, so widths and lengths stay nearly as they are.

use crate::fmath::Fmath;

/// Less than this share of the old box, or the island stays as it is: for the first pass, and for
/// the finer ones after it, which start from a nearly straight island and find its middle better.
const GAIN: [f64; 3] = [0.85, 0.97, 0.97];
/// How many times its own width the island must be high, or it counts as straight already.
const BENT: [f64; 3] = [1.2, 1.05, 1.05];
/// The least and the most a face may change its area against the whole island.
const AREA: (f64, f64) = (0.5, 2.0);

type P2 = [f64; 2];

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn mix(a: P2, b: P2, t: f64) -> P2 {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}
fn unit(a: P2) -> P2 {
    let l = dot(a, a).sqrt().fmax(1e-300);
    [a[0] / l, a[1] / l]
}
fn area(p: &[P2]) -> f64 {
    (0..p.len()).map(|i| (p[i], p[(i + 1) % p.len()])).map(|(a, b)| a[0] * b[1] - a[1] * b[0]).sum::<f64>() * 0.5
}
fn size(p: &[P2]) -> P2 {
    let r = |k: usize| p.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), q| (l.fmin(q[k]), h.fmax(q[k])));
    let (x, y) = (r(0), r(1));
    [x.1 - x.0, y.1 - y.0]
}

/// The direction in which the points spread most.
fn long_axis(p: &[P2]) -> P2 {
    let n = p.len() as f64;
    let m = p.iter().fold([0.0; 2], |s, q| [s[0] + q[0] / n, s[1] + q[1] / n]);
    let (mut a, mut b, mut c) = (0.0, 0.0, 0.0);
    for q in p {
        let d = sub(*q, m);
        (a, b, c) = (a + d[0] * d[0], b + d[0] * d[1], c + d[1] * d[1]);
    }
    let half = (a - c) * 0.5;
    let top = (a + c) * 0.5 + (half * half + b * b).sqrt();
    if b.abs() > 1e-12 * (a + c) { unit([b, top - a]) } else if a >= c { [1.0, 0.0] } else { [0.0, 1.0] }
}

/// The middle line: `n + 1` points from end to end, and the mean width.
fn middle(p: &[P2], faces: &[std::ops::Range<usize>], lo: f64, len: f64, n: usize) -> Option<(Vec<P2>, f64)> {
    let mut span = vec![(f64::INFINITY, f64::NEG_INFINITY); n];
    for f in faces {
        let f = &p[f.clone()];
        for i in 0..f.len() {
            let (a, b) = (f[i], f[(i + 1) % f.len()]);
            let steps = ((b[0] - a[0]).abs() / len * n as f64 * 2.0).ceil().fmax(1.0) as usize;
            for s in 0..=steps {
                let q = mix(a, b, s as f64 / steps as f64);
                let k = (((q[0] - lo) / len * n as f64) as usize).min(n - 1);
                span[k] = (span[k].0.fmin(q[1]), span[k].1.fmax(q[1]));
            }
        }
    }
    if span.iter().any(|s| s.0 > s.1) {
        return None;
    }
    let width = span.iter().map(|s| s.1 - s.0).sum::<f64>() / n as f64;
    let mut c: Vec<f64> = span.iter().map(|s| (s.0 + s.1) * 0.5).collect();
    for _ in 0..4 {
        let old = c.clone();
        for i in 0..n {
            let (a, b) = (old[i.saturating_sub(1)], old[(i + 1).min(n - 1)]);
            c[i] = if i == 0 || i == n - 1 { old[i] } else { (a + 2.0 * old[i] + b) * 0.25 };
        }
    }
    let step = len / n as f64;
    let mut line: Vec<P2> = c.iter().enumerate().map(|(i, &y)| [lo + (i as f64 + 0.5) * step, y]).collect();
    let ends = (sub(line[0], line[1]), sub(line[n - 1], line[n - 2]));
    line.insert(0, [line[0][0] + ends.0[0] * 0.5, line[0][1] + ends.0[1] * 0.5]);
    let last = line[n];
    line.push([last[0] + ends.1[0] * 0.5, last[1] + ends.1[1] * 0.5]);
    Some((line, width))
}

/// Where a point lies along the line and beside it. The direction turns evenly from point to
/// point of the line, so that neighbours stay neighbours.
fn along(line: &[P2], tan: &[P2], way: &[f64], p: P2) -> Option<P2> {
    let last = line.len() - 2;
    let g = |k: usize, t: f64| dot(sub(p, mix(line[k], line[k + 1], t)), unit(mix(tan[k], tan[k + 1], t)));
    let mut k = (0..=last)
        .map(|k| {
            let m = mix(line[k], line[k + 1], 0.5);
            (dot(sub(p, m), sub(p, m)), k)
        })
        .fold((f64::INFINITY, 0), |a, b| if b.0 < a.0 { b } else { a })
        .1;
    for _ in 0..=last {
        if g(k, 0.0) < 0.0 && k > 0 {
            k -= 1;
        } else if g(k, 1.0) > 0.0 && k < last {
            k += 1;
        } else {
            break;
        }
    }
    let (g0, g1) = (g(k, 0.0), g(k, 1.0));
    let (at, t, dir) = if k == 0 && g0 < 0.0 {
        (way[0] + g0, 0.0, tan[0])
    } else if k == last && g1 > 0.0 {
        (way[last + 1] + g1, 1.0, tan[last + 1])
    } else if g0 < 0.0 || g1 > 0.0 {
        return None;
    } else {
        let (mut a, mut b) = (0.0, 1.0);
        for _ in 0..40 {
            let m = (a + b) * 0.5;
            if g(k, m) > 0.0 { a = m } else { b = m }
        }
        (way[k] + (way[k + 1] - way[k]) * a, a, unit(mix(tan[k], tan[k + 1], a)))
    };
    let d = sub(p, mix(line[k], line[k + 1], t));
    Some([at, dir[0] * d[1] - dir[1] * d[0]])
}

/// Lay a long bent island straight. `faces` are the runs of `pts` that belong to one face each.
/// Nothing changes when it would gain little or fold or stretch a face.
pub(crate) fn unbend(pts: &mut [P2], faces: &[std::ops::Range<usize>]) -> bool {
    let done = GAIN.iter().zip(BENT).take_while(|&(&gain, bent)| pass(pts, faces, gain, bent)).count();
    done > 0
}

fn pass(pts: &mut [P2], faces: &[std::ops::Range<usize>], gain: f64, bent: f64) -> bool {
    if pts.len() < 12 {
        return false;
    }
    let e = long_axis(pts);
    let turned: Vec<P2> = pts.iter().map(|p| [p[0] * e[0] + p[1] * e[1], p[1] * e[0] - p[0] * e[1]]).collect();
    let box0 = size(&turned);
    let lo = turned.iter().fold(f64::INFINITY, |l, p| l.fmin(p[0]));
    // A first look for the width, then points about half a width apart.
    let Some((_, rough)) = middle(&turned, faces, lo, box0[0], 8) else { return false };
    if box0[0] < 3.0 * rough || box0[1] < bent * rough {
        return false;
    }
    let n = ((box0[0] / rough * 1.5) as usize).clamp(6, 48);
    let Some((line, _)) = middle(&turned, faces, lo, box0[0], n) else { return false };
    let m = line.len();
    let tan: Vec<P2> = (0..m).map(|i| unit(sub(line[(i + 1).min(m - 1)], line[i.saturating_sub(1)]))).collect();
    let mut way = vec![0.0; m];
    for i in 1..m {
        let d = sub(line[i], line[i - 1]);
        way[i] = way[i - 1] + dot(d, d).sqrt();
    }
    let Some(new) = turned.iter().map(|&p| along(&line, &tan, &way, p)).collect::<Option<Vec<P2>>>() else { return false };
    let box1 = size(&new);
    if box1[0] * box1[1] > gain * box0[0] * box0[1] {
        return false;
    }
    let all = |p: &[P2]| faces.iter().map(|f| area(&p[f.clone()]).abs()).sum::<f64>();
    let (a0, a1) = (all(&turned), all(&new));
    if !(a0 > 0.0 && a1 > 0.0) {
        return false;
    }
    for f in faces {
        let (a, b) = (area(&turned[f.clone()]) / a0, area(&new[f.clone()]) / a1);
        // Slivers may round to nothing on both sides.
        if a.abs() > 1e-7 && !(AREA.0..=AREA.1).contains(&(b / a)) {
            return false;
        }
    }
    let k = (a0 / a1).sqrt();
    pts.iter_mut().zip(&new).for_each(|(p, q)| *p = [q[0] * k, q[1] * k]);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A strip of `n` squares bent by `turn` radians in all.
    fn strip(n: usize, turn: f64, wave: f64) -> (Vec<P2>, Vec<std::ops::Range<usize>>) {
        let r = n as f64 / turn;
        let at = |i: usize, v: f64| {
            let a = i as f64 / n as f64 * turn;
            let q = r + v + wave * (a * 3.0).fsin();
            [q * a.fsin(), q * a.fcos()]
        };
        let (mut p, mut f) = (Vec::new(), Vec::new());
        for i in 0..n {
            let s = p.len();
            p.extend([at(i, 0.0), at(i, 1.0), at(i + 1, 1.0), at(i + 1, 0.0)]);
            f.push(s..s + 4);
        }
        (p, f)
    }

    #[test]
    fn a_bent_limb_comes_out_straight_and_keeps_its_size() {
        let (mut p, f) = strip(20, 1.6, 0.0);
        let before = size(&p);
        assert!(unbend(&mut p, &f));
        let s = size(&p);
        assert!(s[1] < 1.35 && (18.0..22.0).contains(&s[0]), "{before:?} -> {s:?}");
        let a: Vec<f64> = f.iter().map(|r| area(&p[r.clone()])).collect();
        assert!(a.iter().all(|v| v.abs() > 0.6 && v.abs() < 1.5 && v.signum() == a[0].signum()), "{a:?}");
    }

    #[test]
    fn straight_short_and_curled_islands_stay_as_they_are() {
        for (n, turn, wave) in [(20, 0.01, 0.0), (2, 0.8, 0.0), (30, 6.0, 0.0)] {
            let (mut p, f) = strip(n, turn, wave);
            let old = p.clone();
            let done = unbend(&mut p, &f);
            assert!(!done && p == old, "{n} {turn}");
        }
    }
}
