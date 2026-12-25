//! Deterministic random numbers and procedural textures (parity backlog F5): `random(seed)`,
//! Perlin gradient noise with fBm octaves, Voronoi (Worley) cells, and the Blender-style texture
//! set `displace` samples (`noise`, `clouds`, `voronoi`, `random`, `marble`, `wood`, `blend`).
//!
//! Everything here is bit-for-bit reproducible on every platform (native and WASM): lattice
//! hashing is pure integer arithmetic, and the floating-point code uses only `+ - * /`, `floor`
//! and `sqrt` (all exactly rounded by IEEE 754). There are no calls to the platform maths library
//! (`sin` is a local polynomial), and Rust never fuses multiply-adds on its own.

use crate::math::Vec3;

/// splitmix64 finaliser.
#[inline]
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Top 53 bits of a hash as a number in `[0, 1)`.
#[inline]
fn unit(h: u64) -> f64 {
    (h >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
}

/// A script seed (any finite number) as 64 hash bits: whole numbers map to their integer value
/// (so `1` and `1.0` agree), other values to their bit pattern; `-0` counts as `0`.
pub fn seed_bits(seed: f64) -> u64 {
    if seed == 0.0 {
        return 0;
    }
    if seed.is_finite() && seed.fract() == 0.0 && seed.abs() < 9.0e15 {
        (seed as i64) as u64
    } else {
        seed.to_bits()
    }
}

/// `random(seed)`: a deterministic pseudo-random number in `[0, 1)`.
pub fn random(seed: f64) -> f64 {
    unit(mix(mix(seed_bits(seed) ^ 0x5DEE_CE66_D1CE_4E5B).wrapping_add(0x9E37_79B9_7F4A_7C15)))
}

/// Hash of an integer lattice point.
#[inline]
fn hash3(ix: i64, iy: i64, iz: i64, seed: u64) -> u64 {
    let mut h = mix(seed ^ 0x9E37_79B9_7F4A_7C15);
    h = mix(h ^ (ix as u64).wrapping_mul(0xA24B_AED4_963E_E407));
    h = mix(h ^ (iy as u64).wrapping_mul(0x9FB2_1C65_1E98_DF25));
    mix(h ^ (iz as u64).wrapping_mul(0xC13F_A9A9_02A6_328F))
}

/// Integer lattice cell of a coordinate (saturating for huge values).
#[inline]
fn cell(v: f64) -> i64 {
    v.floor() as i64
}

#[inline]
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Ken Perlin's 12 edge gradients (16 entries, 4 repeated) dotted with the offset.
#[inline]
fn grad(h: u64, x: f64, y: f64, z: f64) -> f64 {
    let h = (h >> 32) & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
}

/// Lattice cells after which noise repeats along x, y and z (0: never).
pub type Period = [i64; 3];

/// Lattice cell `(x, y, z)` within the repeat.
#[inline]
fn wrapped(c: [i64; 3], period: Period) -> [i64; 3] {
    if period == [0; 3] {
        return c;
    }
    std::array::from_fn(|k| if period[k] > 0 { c[k].rem_euclid(period[k]) } else { c[k] })
}

/// Improved Perlin gradient noise, about `-1..1`, zero at every integer lattice point.
pub fn perlin3(p: Vec3, seed: u64) -> f64 {
    perlin3_tiled(p, seed, [0; 3])
}

/// [`perlin3`] that repeats exactly after `period` cells.
#[inline]
pub fn perlin3_tiled(p: Vec3, seed: u64, period: Period) -> f64 {
    if !p.is_finite() {
        return 0.0;
    }
    let (xf, yf, zf) = (p.x.floor(), p.y.floor(), p.z.floor());
    let (ix, iy, iz) = (cell(p.x), cell(p.y), cell(p.z));
    let (x, y, z) = (p.x - xf, p.y - yf, p.z - zf);
    let (u, v, w) = (fade(x), fade(y), fade(z));
    let g = |dx: i64, dy: i64, dz: i64| {
        let [cx, cy, cz] = wrapped([ix.wrapping_add(dx), iy.wrapping_add(dy), iz.wrapping_add(dz)], period);
        grad(
            hash3(cx, cy, cz, seed),
            x - dx as f64,
            y - dy as f64,
            z - dz as f64,
        )
    };
    let x00 = lerp(g(0, 0, 0), g(1, 0, 0), u);
    let x10 = lerp(g(0, 1, 0), g(1, 1, 0), u);
    let x01 = lerp(g(0, 0, 1), g(1, 0, 1), u);
    let x11 = lerp(g(0, 1, 1), g(1, 1, 1), u);
    lerp(lerp(x00, x10, v), lerp(x01, x11, v), w)
}

/// Most fBm octaves.
pub const MAX_OCTAVES: usize = 16;

/// Fractal (fBm) Perlin noise in `0..1` (0.5 on average): `octaves` layers, each at twice the
/// frequency and `roughness` times the amplitude of the one before.
pub fn fbm(p: Vec3, octaves: usize, roughness: f64, seed: u64) -> f64 {
    fbm_tiled(p, octaves, roughness, seed, [0; 3])
}

/// [`fbm`] that repeats exactly after `period` cells of its first octave.
pub fn fbm_tiled(p: Vec3, octaves: usize, roughness: f64, seed: u64, period: Period) -> f64 {
    let octaves = octaves.clamp(1, MAX_OCTAVES);
    let (mut sum, mut norm, mut amp, mut freq) = (0.0, 0.0, 1.0, 1.0);
    for o in 0..octaves {
        sum += amp * perlin3_tiled(p * freq, seed.wrapping_add(o as u64), period.map(|c| c << o));
        norm += amp;
        amp *= roughness;
        freq *= 2.0;
    }
    let v = if norm > 0.0 { sum / norm } else { 0.0 };
    (0.5 + 0.5 * v).clamp(0.0, 1.0)
}

/// What a Voronoi lookup returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoronoiFeature {
    /// Distance to the closest feature point (Blender "F1").
    F1,
    /// Distance to the second closest (Blender "F2").
    F2,
    /// `F2 - F1`: 0 on the cell borders (a cheap "distance to edge").
    Edge,
    /// A random value per cell (Blender's cell colour), flat inside each cell.
    Cell,
}

impl VoronoiFeature {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "f1" | "distance" => Ok(Self::F1),
            "f2" => Ok(Self::F2),
            "f2_f1" | "f2-f1" | "edge" | "edges" => Ok(Self::Edge),
            "cell" | "cells" | "color" | "colour" => Ok(Self::Cell),
            o => Err(format!("unknown voronoi feature '{o}' (use \"f1\", \"f2\", \"edge\" or \"cell\")")),
        }
    }
}

/// Voronoi (Worley) noise with one jittered feature point per unit cell, Euclidean distance.
/// Distances are in cell units (F1 is usually 0..1).
pub fn voronoi(p: Vec3, feature: VoronoiFeature, seed: u64) -> f64 {
    voronoi_tiled(p, feature, seed, [0; 3])
}

/// [`voronoi`] that repeats exactly after `period` cells.
pub fn voronoi_tiled(p: Vec3, feature: VoronoiFeature, seed: u64, period: Period) -> f64 {
    if !p.is_finite() {
        return 0.0;
    }
    let (ix, iy, iz) = (cell(p.x), cell(p.y), cell(p.z));
    let (mut f1, mut f2, mut id1) = (f64::INFINITY, f64::INFINITY, 0u64);
    for dz in -1..=1i64 {
        for dy in -1..=1i64 {
            for dx in -1..=1i64 {
                let (cx, cy, cz) = (ix.wrapping_add(dx), iy.wrapping_add(dy), iz.wrapping_add(dz));
                let [wx, wy, wz] = wrapped([cx, cy, cz], period);
                let h = hash3(wx, wy, wz, seed ^ 0x7F4A_7C15_9E37_79B9);
                let fp = Vec3::new(cx as f64 + unit(h), cy as f64 + unit(mix(h ^ 1)), cz as f64 + unit(mix(h ^ 2)));
                let d = (p - fp).len_sq();
                if d < f1 {
                    f2 = f1;
                    f1 = d;
                    id1 = h;
                } else if d < f2 {
                    f2 = d;
                }
            }
        }
    }
    match feature {
        VoronoiFeature::F1 => f1.sqrt(),
        VoronoiFeature::F2 => f2.sqrt(),
        VoronoiFeature::Edge => f2.sqrt() - f1.sqrt(),
        VoronoiFeature::Cell => unit(mix(id1 ^ 3)),
    }
}

/// White noise: a random value per point (the same point always gives the same value).
pub fn white(p: Vec3, seed: u64) -> f64 {
    let b = |v: f64| if v == 0.0 { 0u64 } else { v.to_bits() };
    unit(mix(mix(mix(seed ^ b(p.x)).wrapping_add(b(p.y))).wrapping_add(b(p.z))))
}

/// `sin` from `+ - * /` and `floor` only, so it is identical on every platform (error < 1e-9).
pub fn det_sin(x: f64) -> f64 {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    if !x.is_finite() {
        return 0.0;
    }
    // Reduce to [-pi, pi], then to [-pi/2, pi/2] with sin(pi - r) = sin(r).
    let mut r = x - TAU * (x / TAU + 0.5).floor();
    if r > FRAC_PI_2 {
        r = PI - r;
    } else if r < -FRAC_PI_2 {
        r = -PI - r;
    }
    let r2 = r * r;
    // Taylor series to r^15.
    let mut term = r;
    let mut sum = r;
    let mut k = 1.0;
    for _ in 0..7 {
        term = -term * r2 / ((k + 1.0) * (k + 2.0));
        sum += term;
        k += 2.0;
    }
    sum
}

/// A procedural texture as Blender's Displace modifier samples it: a value in `0..1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Texture {
    /// Perlin fBm (`octaves` layers, `roughness` gain).
    Noise { octaves: usize, roughness: f64 },
    /// Blender "Clouds": the same fBm with more layers by default.
    Clouds { octaves: usize, roughness: f64 },
    Voronoi(VoronoiFeature),
    /// White noise per point (Blender's legacy "Noise" texture).
    Random,
    /// Bands along x+y+z bent by noise (Blender "Marble", soft sine bands).
    Marble { turbulence: f64, octaves: usize },
    /// Rings about the Z axis bent by noise (Blender "Wood", ring noise).
    Wood { turbulence: f64 },
    /// Linear ramp along X from -1 (0) to 1 (1) (Blender "Blend", linear).
    Blend,
}

impl Texture {
    /// Texture names `displace(texture=...)` accepts.
    pub const NAMES: &'static str = "noise, clouds, voronoi, random, marble, wood, blend";

    /// Parse a texture name with its default settings.
    pub fn parse(name: &str) -> Result<Self, String> {
        Ok(match name.trim().to_ascii_lowercase().as_str() {
            "noise" | "perlin" => Self::Noise { octaves: 1, roughness: 0.5 },
            "clouds" | "fbm" | "musgrave" => Self::Clouds { octaves: 4, roughness: 0.5 },
            "voronoi" | "worley" | "cells" => Self::Voronoi(VoronoiFeature::F1),
            "random" | "white" | "white_noise" => Self::Random,
            "marble" => Self::Marble { turbulence: 5.0, octaves: 3 },
            "wood" => Self::Wood { turbulence: 2.0 },
            "blend" | "gradient" | "linear" => Self::Blend,
            o => return Err(format!("unknown texture '{o}' (use {})", Self::NAMES)),
        })
    }

    /// Value at `p` (already scaled to texture space), in `0..1`.
    pub fn sample(&self, p: Vec3, seed: u64) -> f64 {
        let v = match *self {
            Self::Noise { octaves, roughness } | Self::Clouds { octaves, roughness } => fbm(p, octaves, roughness, seed),
            Self::Voronoi(f) => voronoi(p, f, seed),
            Self::Random => white(p, seed),
            Self::Marble { turbulence, octaves } => {
                let n = (fbm(p, octaves, 0.5, seed) - 0.5) * 2.0;
                0.5 + 0.5 * det_sin((p.x + p.y + p.z) * 5.0 + turbulence * n)
            }
            Self::Wood { turbulence } => {
                let n = (fbm(p, 2, 0.5, seed) - 0.5) * 2.0;
                let r = (p.x * p.x + p.y * p.y).sqrt();
                0.5 + 0.5 * det_sin(r * 20.0 + turbulence * n)
            }
            Self::Blend => (p.x + 1.0) * 0.5,
        };
        if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
    }
}
