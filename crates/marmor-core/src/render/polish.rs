//! Noise filter of photos: every pixel is averaged with its neighbours, except across edges of
//! shape, colour and light (edge-avoiding wavelets steered by the measured noise, after
//! Dammertz 2010 and Schied 2017).

use crate::fmath::Fmath;

/// One pixel and what the filter goes by.
pub(super) struct Spot<'a> {
    pub rgb: &'a mut [f32; 3],
    /// Variance of the pixel's mean brightness, with the surface's own colour taken out.
    pub var: f32,
    pub albedo: [f32; 3],
    pub normal: [f32; 3],
    pub depth: f32,
    /// Share of the pixel this layer of the picture fills; 0: nothing of it is here.
    pub share: f32,
    /// One over the distance in pixels to what casts a shadow here: nearby the shadow is sharp.
    pub close: f32,
}

const PASSES: usize = 5;

fn lum(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// `spots`: the picture row by row, `w` pixels wide.
pub(super) fn clean(spots: &mut [Spot<'_>], w: usize) {
    let h = spots.len() / w.max(1);
    if h == 0 {
        return;
    }
    // The light alone, so that no pattern of the surface is blurred.
    let body = |s: &Spot<'_>| s.albedo.map(|a| a.fmax(0.02));
    let mut light: Vec<[f32; 4]> = spots
        .iter()
        .map(|s| {
            let a = body(s);
            [s.rgb[0] / a[0], s.rgb[1] / a[1], s.rgb[2] / a[2], s.var]
        })
        .collect();
    let guide: Vec<([f32; 3], f32, f32)> = spots.iter().map(|s| (s.normal, s.depth, s.share)).collect();
    // How far to look, in pixels squared.
    let reach: Vec<f32> = spots.iter().map(|s| (0.6 / s.close.fmax(1e-6)).fmax(1.4)).map(|r| r * r).collect();
    // How fast the depth changes across a pixel, from the smoother side.
    let slope: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let z = |x: usize, y: usize| guide[y * w + x].1;
            let c = z(x, y);
            let here = |x: usize, y: usize| (guide[y * w + x].2 > 0.0).then(|| z(x, y));
            let side = |a: Option<f32>, b: Option<f32>| match (a, b) {
                (Some(a), Some(b)) => (a - c).abs().fmin((b - c).abs()),
                (Some(a), None) | (None, Some(a)) => (a - c).abs(),
                (None, None) => 0.0,
            };
            let across = side((x > 0).then(|| here(x - 1, y)).flatten(), (x + 1 < w).then(|| here(x + 1, y)).flatten());
            let down = side((y > 0).then(|| here(x, y - 1)).flatten(), (y + 1 < h).then(|| here(x, y + 1)).flatten());
            across.fmax(down)
        })
        .collect();

    for pass in 0..PASSES {
        let step = 1i64 << pass;
        // The noise is itself measured with noise: look at it over a few pixels.
        let calm: Vec<f32> = crate::par::runs(h, 16, |rows| {
            let mut out = Vec::with_capacity(rows.len() * w);
            for y in rows {
                for x in 0..w {
                    let (mut sum, mut n) = (0.0, 0.0);
                    for (dy, ky) in [(-1i64, 0.25f32), (0, 0.5), (1, 0.25)] {
                        for (dx, kx) in [(-1i64, 0.25f32), (0, 0.5), (1, 0.25)] {
                            let (a, b) = (x as i64 + dx, y as i64 + dy);
                            if a >= 0 && b >= 0 && (a as usize) < w && (b as usize) < h {
                                let j = b as usize * w + a as usize;
                                sum += light[j][3] * kx * ky * guide[j].2;
                                n += kx * ky * guide[j].2;
                            }
                        }
                    }
                    out.push(if n > 0.0 { sum / n } else { 0.0 });
                }
            }
            out
        })
        .into_iter()
        .flatten()
        .collect();
        light = crate::par::runs(h, 8, |rows| {
            let mut out = Vec::with_capacity(rows.len() * w);
            for y in rows {
                for x in 0..w {
                    let i = y * w + x;
                    let c = light[i];
                    let (n, z, share) = guide[i];
                    if share == 0.0 || calm[i] <= 1e-9 {
                        out.push(c);
                        continue;
                    }
                    let near = 1.0 / (3.0 * calm[i].fmax(0.0).sqrt() + 1e-4);
                    let here = lum([c[0], c[1], c[2]]);
                    let (mut sum, mut var, mut all) = ([0.0f32; 3], 0.0f32, 0.0f32);
                    for dy in -2i64..=2 {
                        for dx in -2i64..=2 {
                            let (a, b) = (x as i64 + dx * step, y as i64 + dy * step);
                            if a < 0 || b < 0 || a as usize >= w || b as usize >= h {
                                continue;
                            }
                            const K: [f32; 3] = [3.0 / 8.0, 1.0 / 4.0, 1.0 / 16.0];
                            let j = b as usize * w + a as usize;
                            let k = K[dx.unsigned_abs() as usize] * K[dy.unsigned_abs() as usize];
                            let q = light[j];
                            let (m, zj, other) = guide[j];
                            let mut weight = k * other;
                            if j != i {
                                if other == 0.0 {
                                    continue;
                                }
                                let far = (step as f32) * ((dx * dx + dy * dy) as f32).sqrt();
                                let apart = (z - zj).abs() / (slope[i] * far + z.abs() * 1e-4 + 1e-12);
                                let turn = (n[0] - m[0]) * (n[0] - m[0]) + (n[1] - m[1]) * (n[1] - m[1]) + (n[2] - m[2]) * (n[2] - m[2]);
                                let light_gap = (here - lum([q[0], q[1], q[2]])).abs() * near;
                                let e = apart * 0.5 + turn * 40.0 + light_gap + far * far / reach[i];
                                if e > 12.0 {
                                    continue;
                                }
                                weight *= (-e).fexp();
                            }
                            (0..3).for_each(|c| sum[c] += q[c] * weight);
                            var += q[3] * weight * weight;
                            all += weight;
                        }
                    }
                    out.push([sum[0] / all, sum[1] / all, sum[2] / all, var / (all * all)]);
                }
            }
            out
        })
        .into_iter()
        .flatten()
        .collect();
    }
    for (s, l) in spots.iter_mut().zip(&light) {
        let a = body(s);
        *s.rgb = [l[0] * a[0], l[1] * a[1], l[2] * a[2]];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_goes_and_edges_stay() {
        let (w, h) = (64usize, 32usize);
        let mut state = 12345u32;
        let mut noise = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / 16_777_216.0 - 0.5
        };
        // Bright on the left, dark on the right, one flat wall.
        let mut rgb: Vec<[f32; 3]> = (0..w * h).map(|i| [if i % w < w / 2 { 0.8 } else { 0.2 } + noise() * 0.2; 3]).collect();
        let mut spots: Vec<Spot> = rgb.iter_mut().map(|c| Spot { rgb: c, var: 0.2 * 0.2 / 12.0, albedo: [1.0; 3], normal: [0.0, 0.0, 1.0], depth: 5.0, share: 1.0, close: 0.0 }).collect();
        clean(&mut spots, w);
        for (i, c) in rgb.iter().enumerate() {
            let want = if i % w < w / 2 { 0.8 } else { 0.2 };
            assert!((c[0] - want).abs() < 0.05, "pixel {} {}: {}", i % w, i / w, c[0]);
        }
    }

    #[test]
    fn a_picture_without_noise_is_left_alone() {
        let mut rgb: Vec<[f32; 3]> = (0..100).map(|i| [i as f32 * 0.01; 3]).collect();
        let before = rgb.clone();
        let mut spots: Vec<Spot> = rgb.iter_mut().map(|c| Spot { rgb: c, var: 0.0, albedo: [0.5; 3], normal: [0.0; 3], depth: 1.0, share: 1.0, close: 0.0 }).collect();
        clean(&mut spots, 10);
        for (a, b) in rgb.iter().zip(&before) {
            assert!((a[0] - b[0]).abs() < 1e-6);
        }
    }
}
