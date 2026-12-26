//! Deterministic random numbers and procedural textures (parity backlog F5): `random(seed)`,
//! Perlin gradient noise with fBm octaves, Voronoi (Worley) cells, and the Blender-style texture
//! set `displace` samples (`noise`, `clouds`, `voronoi`, `random`, `marble`, `wood`, `blend`).
//!
//! Everything here is bit-for-bit reproducible on every platform (native and WASM): lattice
//! hashing is pure integer arithmetic, and the floating-point code uses only `+ - * /`, `floor`
//! and `sqrt` (all exactly rounded by IEEE 754). There are no calls to the platform maths library
//! (`sin` is a local polynomial), and Rust never fuses multiply-adds on its own.

use crate::math::Vec3;
use std::cell::RefCell;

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

// The hash of an integer lattice point, one coordinate at a time: neighbours share the first steps.
#[inline]
fn hash_seed(seed: u64) -> u64 {
    mix(seed ^ 0x9E37_79B9_7F4A_7C15)
}

#[inline]
fn hash_x(h: u64, ix: i64) -> u64 {
    mix(h ^ (ix as u64).wrapping_mul(0xA24B_AED4_963E_E407))
}

#[inline]
fn hash_y(h: u64, iy: i64) -> u64 {
    mix(h ^ (iy as u64).wrapping_mul(0x9FB2_1C65_1E98_DF25))
}

#[inline]
fn hash_z(h: u64, iz: i64) -> u64 {
    mix(h ^ (iz as u64).wrapping_mul(0xC13F_A9A9_02A6_328F))
}

/// `v.floor()` and the lattice cell it names (saturating for huge values). Without SSE4.1 the
/// library's `floor` is a function call, and noise needs it more than anything else.
#[inline]
pub(crate) fn floor_cell(v: f64) -> (f64, i64) {
    if v.abs() < 4.0e15 {
        let i = v as i64;
        let f = i as f64;
        if f > v { (f - 1.0, i - 1) } else { (f, i) }
    } else {
        (v.floor(), v.floor() as i64)
    }
}

#[inline]
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Ken Perlin's 12 edge gradients (16 entries, 4 repeated) for the top bits of a hash.
#[inline]
fn grad(h: u64) -> [f32; 3] {
    let h = (h >> 32) & 15;
    let (u, v) = (if h & 1 == 0 { 1.0 } else { -1.0 }, if h & 2 == 0 { 1.0 } else { -1.0 });
    match h {
        0..=3 => [u, v, 0.0],
        4..=7 => [u, 0.0, v],
        12 | 14 => [v, u, 0.0],
        _ => [0.0, u, v],
    }
}

/// Lattice cells after which noise repeats along x, y and z (0: never).
pub type Period = [i64; 3];

/// Lattice cell `c` within the repeat along its axis.
#[inline]
fn wrapped(c: i64, period: i64) -> i64 {
    if period > 0 { c.rem_euclid(period) } else { c }
}

/// Noise is asked for at one point after the other of a surface, so the next point mostly lies in
/// the same lattice cell. What hashing said about a cell is kept for the next time.
struct Slot<T> {
    seed: u64,
    cell: [i64; 3],
    period: Period,
    data: T,
}

struct Slots<T, const N: usize>(Vec<Slot<T>>);

impl<T: Copy, const N: usize> Slots<T, N> {
    const fn new() -> Self {
        Self(Vec::new())
    }

    #[inline]
    fn get(&mut self, seed: u64, cell: [i64; 3], period: Period, blank: T, make: impl FnOnce() -> T) -> &T {
        if self.0.is_empty() {
            // No repeat is negative, so nothing matches an empty slot.
            self.0.extend((0..N).map(|_| Slot { seed: 0, cell: [0; 3], period: [-1; 3], data: blank }));
        }
        let h = (cell[0] as u64).wrapping_mul(0xA24B_AED4_963E_E407)
            ^ (cell[1] as u64).wrapping_mul(0x9FB2_1C65_1E98_DF25)
            ^ (cell[2] as u64).wrapping_mul(0xC13F_A9A9_02A6_328F)
            ^ seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let s = &mut self.0[(h >> 40) as usize % N];
        if s.seed != seed || s.cell != cell || s.period != period {
            *s = Slot { seed, cell, period, data: make() };
        }
        &s.data
    }
}

/// The gradients at a cell's corners by axis; corner `x + 2 y + 4 z`.
type Corners = [[f32; 8]; 3];

fn corners(seed: u64, cell: [i64; 3], period: Period) -> Corners {
    let ends = |k: usize| [wrapped(cell[k], period[k]), wrapped(cell[k].wrapping_add(1), period[k])];
    let (cx, cy, cz) = (ends(0), ends(1), ends(2));
    let hs = hash_seed(seed);
    let hxy = cx.map(|c| hash_x(hs, c)).map(|h| cy.map(|c| hash_y(h, c)));
    let mut out = [[0.0; 8]; 3];
    for i in 0..8 {
        let g = grad(hash_z(hxy[i & 1][(i >> 1) & 1], cz[i >> 2]));
        (0..3).for_each(|k| out[k][i] = g[k]);
    }
    out
}

type Gradients = Slots<Corners, 512>;

thread_local! {
    static GRADIENTS: RefCell<Gradients> = const { RefCell::new(Slots::new()) };
    static POINTS: RefCell<Slots<Points, 64>> = const { RefCell::new(Slots::new()) };
}

/// Improved Perlin gradient noise, about `-1..1`, zero at every integer lattice point.
pub fn perlin3(p: Vec3, seed: u64) -> f64 {
    perlin3_tiled(p, seed, [0; 3])
}

/// [`perlin3`] that repeats exactly after `period` cells.
pub fn perlin3_tiled(p: Vec3, seed: u64, period: Period) -> f64 {
    GRADIENTS.with_borrow_mut(|known| perlin(known, p, seed, period))
}

#[inline]
fn perlin(known: &mut Gradients, p: Vec3, seed: u64, period: Period) -> f64 {
    if !p.is_finite() {
        return 0.0;
    }
    let ((xf, ix), (yf, iy), (zf, iz)) = (floor_cell(p.x), floor_cell(p.y), floor_cell(p.z));
    let (x, y, z) = (p.x - xf, p.y - yf, p.z - zf);
    let (u, v, w) = (fade(x), fade(y), fade(z));
    let cell = [ix, iy, iz];
    let [gx, gy, gz] = known.get(seed, cell, period, [[0.0; 8]; 3], || corners(seed, cell, period));
    let mut layer = [0.0; 2];
    for (k, out) in layer.iter_mut().enumerate() {
        let dz = z - k as f64;
        // The four corners of this layer: two along x, for each of two along y.
        let g = |i: usize, dx: f64, dy: f64| gx[4 * k + i] as f64 * dx + gy[4 * k + i] as f64 * dy + gz[4 * k + i] as f64 * dz;
        *out = lerp(lerp(g(0, x, y), g(1, x - 1.0, y), u), lerp(g(2, x, y - 1.0), g(3, x - 1.0, y - 1.0), u), v);
    }
    lerp(layer[0], layer[1], w)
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
    fbm_between(p, octaves, roughness, seed, period, f64::NEG_INFINITY, f64::INFINITY)
}

/// The farthest [`perlin3`] can get from 0.
const PERLIN_MAX: f64 = 1.04;

/// [`fbm_tiled`] for a caller that treats everything up to `lo` alike and everything from `hi` on:
/// the finer octaves are left out once they cannot bring the value back between the two.
pub fn fbm_between(p: Vec3, octaves: usize, roughness: f64, seed: u64, period: Period, lo: f64, hi: f64) -> f64 {
    let octaves = octaves.clamp(1, MAX_OCTAVES);
    let (mut all, mut amp) = (0.0, 1.0);
    for _ in 0..octaves {
        all += amp;
        amp *= roughness;
    }
    // The bounds for the sum, a little wider than they need to be.
    let bound = |v: f64| (2.0 * v - 1.0) * all;
    let (lo, hi) = (bound(lo) - 1e-9, bound(hi) + 1e-9);
    GRADIENTS.with_borrow_mut(|known| {
        let (mut sum, mut norm, mut amp, mut freq) = (0.0, 0.0, 1.0, 1.0);
        for o in 0..octaves {
            sum += amp * perlin(known, p * freq, seed.wrapping_add(o as u64), period.map(|c| c << o));
            norm += amp;
            let rest = (all - norm) * PERLIN_MAX;
            if sum + rest < lo || sum - rest > hi {
                norm = all;
                break;
            }
            amp *= roughness;
            freq *= 2.0;
        }
        let v = if norm > 0.0 { sum / norm } else { 0.0 };
        (0.5 + 0.5 * v).clamp(0.0, 1.0)
    })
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

/// The feature points of a cell and its 26 neighbours, x running fastest, and their hashes.
type Points = ([[f64; 3]; 27], [u64; 27]);

fn points(seed: u64, cell: [i64; 3], period: Period) -> Points {
    let hs = hash_seed(seed ^ 0x7F4A_7C15_9E37_79B9);
    let near = |k: usize| -> [i64; 3] { std::array::from_fn(|i| cell[k].wrapping_add(i as i64 - 1)) };
    let (cx, cy, cz) = (near(0), near(1), near(2));
    let hxy = cx.map(|c| hash_x(hs, wrapped(c, period[0]))).map(|h| cy.map(|c| hash_y(h, wrapped(c, period[1]))));
    let (mut at, mut id) = ([[0.0; 3]; 27], [0; 27]);
    for i in 0..27 {
        let (x, y, z) = (i % 3, i / 3 % 3, i / 9);
        let h = hash_z(hxy[x][y], wrapped(cz[z], period[2]));
        at[i] = [cx[x] as f64 + unit(h), cy[y] as f64 + unit(mix(h ^ 1)), cz[z] as f64 + unit(mix(h ^ 2))];
        id[i] = h;
    }
    (at, id)
}

/// [`voronoi`] that repeats exactly after `period` cells.
pub fn voronoi_tiled(p: Vec3, feature: VoronoiFeature, seed: u64, period: Period) -> f64 {
    if !p.is_finite() {
        return 0.0;
    }
    let cell = [floor_cell(p.x).1, floor_cell(p.y).1, floor_cell(p.z).1];
    let (mut f1, mut f2, mut id1) = (f64::INFINITY, f64::INFINITY, 0u64);
    POINTS.with_borrow_mut(|known| {
        let (at, id) = known.get(seed, cell, period, ([[0.0; 3]; 27], [0; 27]), || points(seed, cell, period));
        for (q, &h) in at.iter().zip(id) {
            let d = (p - Vec3::new(q[0], q[1], q[2])).len_sq();
            if d < f1 {
                f2 = f1;
                f1 = d;
                id1 = h;
            } else if d < f2 {
                f2 = d;
            }
        }
    });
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
