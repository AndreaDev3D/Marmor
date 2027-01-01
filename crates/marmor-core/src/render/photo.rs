//! A photo of the model: light is followed from the camera through the scene (path tracing), with
//! the glTF material model, soft lights, real shadows, reflections, glass and glowing parts.
//! Written after the view's name like the other styles: `iso+photo`, `iso+photo=256+light=sun`.

use super::overlay::{ViewStyle, Wire};
use super::{collect, polish, project_view_bounds, Framebuffer, MeasuredSpec, OrthoCam, TriTex, ViewSpec};
use crate::bvh::BvhTri;
use crate::bvh_wide::{Hit, Wide};
use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;
use crate::texture::{AlphaMode, Finish, MaterialMaps, Texture};
use std::f64::consts::PI;
use std::sync::{Arc, OnceLock};

type Rgb = [f32; 3];

/// The light a photo is taken in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Light {
    /// Three soft boxes before a light backdrop, as in a product photo.
    #[default]
    Studio,
    /// A bright tent all around: hardly any shadows, every part readable.
    Soft,
    /// Rim lights before a dark backdrop, for shapes and glowing parts.
    Dark,
    Sun,
    Sunset,
    Overcast,
}

impl Light {
    pub const NAMES: &'static str = "studio, soft, dark, sun, sunset, overcast";

    pub(super) fn parse(s: &str) -> Result<Self, String> {
        Ok(match s {
            "studio" => Self::Studio,
            "soft" | "tent" => Self::Soft,
            "dark" | "rim" | "night" => Self::Dark,
            "sun" | "day" | "outdoor" => Self::Sun,
            "sunset" | "dusk" | "golden" => Self::Sunset,
            "overcast" | "cloudy" => Self::Overcast,
            _ => return Err(format!("unknown light '{s}' (use {})", Self::NAMES)),
        })
    }
}

/// Settings of a photo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Photo {
    /// Light paths per pixel.
    pub samples: usize,
    pub light: Light,
    /// Brightness, in photographic stops.
    pub exposure: f64,
}

/// Paths per pixel when none are asked for; the noise filter does the rest.
pub const SAMPLES: usize = 48;
pub const MAX_SAMPLES: usize = 4096;

impl Default for Photo {
    fn default() -> Self {
        Self { samples: SAMPLES, light: Light::Studio, exposure: 0.0 }
    }
}

impl Photo {
    pub(super) fn describe(&self) -> String {
        format!("photo={}+light={}", self.samples, format!("{:?}", self.light).to_lowercase())
    }
}

/// Where a photo is taken from.
enum Shot {
    /// Parallel rays: the picture position of the model's origin and pixels per unit.
    Flat { cam: OrthoCam, off: [f64; 2], scale: [f64; 2] },
    /// `focal` in pixels; `lens` is the radius of the opening and `focus` the sharp distance.
    Eye { cam: OrthoCam, at: Vec3, focal: f64, lens: f64, focus: f64 },
}

impl Shot {
    /// From the direction of `cam`, far enough to show `bounds` whole in `w` x `h` pixels.
    fn around(cam: OrthoCam, verts: &[Vec3], w: usize, h: usize, pad: f64) -> Self {
        // A 70 mm lens on a full-frame camera: close enough for depth, long enough to keep shapes true.
        let focal = h as f64 * 70.0 / 24.0;
        let mid = {
            let mut b = Aabb::empty();
            verts.iter().for_each(|&v| b.include(v));
            (b.min + b.max) * 0.5
        };
        let room = [w as f64 * 0.5 * 0.88 / focal, (h as f64 - pad) * 0.5 * 0.88 / focal];
        // Every point asks for a distance; the farthest wins. Centring moves the points, so repeat.
        let mut shift = [0.0; 2];
        let mut dist = 0.0;
        for _ in 0..6 {
            dist = 0.0;
            for &v in verts {
                let r = v - mid;
                let (x, y, z) = (r.dot(cam.right) - shift[0], r.dot(cam.up) - shift[1], r.dot(cam.fwd));
                dist = dist.fmax(x.abs() / room[0] - z).fmax(y.abs() / room[1] - z);
            }
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for &v in verts {
                let r = v - mid;
                let z = (r.dot(cam.fwd) + dist).fmax(1e-9);
                for (k, a) in [r.dot(cam.right) - shift[0], r.dot(cam.up) - shift[1]].into_iter().enumerate() {
                    lo[k] = lo[k].fmin(a / z);
                    hi[k] = hi[k].fmax(a / z);
                }
            }
            for k in 0..2 {
                shift[k] += (lo[k] + hi[k]) * 0.5 * dist;
            }
        }
        // The label's strip on top stays free.
        let at = mid + cam.right * shift[0] + cam.up * (shift[1] + pad * 0.5 / focal * dist) - cam.fwd * dist;
        Self::Eye { cam, at, focal, lens: 0.0, focus: 1.0 }
    }

    fn cam(&self) -> &OrthoCam {
        match self {
            Self::Flat { cam, .. } | Self::Eye { cam, .. } => cam,
        }
    }

    /// Start, direction, width of a pixel at the start and how much it grows per unit of distance.
    fn ray(&self, size: [usize; 2], x: f64, y: f64, lens_at: [f64; 2], far: f64) -> (Vec3, Vec3, f64, f64) {
        match self {
            Self::Flat { cam, off, scale } => {
                let (u, v) = ((x - off[0]) / scale[0], (off[1] - y) / scale[1]);
                (cam.right * u + cam.up * v + cam.fwd * far, cam.fwd, 1.0 / scale[0], 0.0)
            }
            Self::Eye { cam, at, focal, lens, focus } => {
                let d = cam.fwd + cam.right * ((x - size[0] as f64 * 0.5) / focal) + cam.up * ((size[1] as f64 * 0.5 - y) / focal);
                if *lens <= 0.0 {
                    return (*at, d.normalized(), 0.0, 1.0 / focal);
                }
                let (r, a) = (lens * lens_at[0].sqrt(), lens_at[1] * 2.0 * PI);
                let from = *at + cam.right * (r * a.fcos()) + cam.up * (r * a.fsin());
                (from, (*at + d * *focus - from).normalized(), 0.0, 1.0 / focal)
            }
        }
    }
}

// ---------------------------------------------------------------- numbers

/// Well-spread numbers for one path: a scrambled Sobol sequence, new for every pixel and purpose
/// (Burley 2020). The same on every platform.
struct Draw {
    seed: u32,
    index: u32,
    dim: u32,
}

fn mix_bits(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn scramble(x: u32, seed: u32) -> u32 {
    let mut x = x.reverse_bits().wrapping_add(seed);
    x ^= x.wrapping_mul(0x6c50_b47c);
    x ^= x.wrapping_mul(0xb82f_1e52);
    x ^= x.wrapping_mul(0xc7af_e638);
    x ^= x.wrapping_mul(0x8d22_f6e6);
    x.reverse_bits()
}

impl Draw {
    fn two(&mut self) -> [f64; 2] {
        self.dim += 1;
        let s = mix_bits(self.seed ^ self.dim.wrapping_mul(0x9e37_79b9));
        let mut i = scramble(self.index, s);
        let a = i.reverse_bits();
        let (mut b, mut v) = (0u32, 1u32 << 31);
        while i != 0 {
            if i & 1 != 0 {
                b ^= v;
            }
            i >>= 1;
            v ^= v >> 1;
        }
        let unit = |x: u32| f64::from(x) / 4_294_967_296.0;
        [unit(scramble(a, mix_bits(s ^ 0x5bd1_e995))), unit(scramble(b, mix_bits(s ^ 0x1b87_3593)))]
    }

    fn one(&mut self) -> f64 {
        self.two()[0]
    }
}

// ---------------------------------------------------------------- colours

fn linear(c: f32) -> f32 {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    let t = TABLE.get_or_init(|| {
        (0..=1025)
            .map(|i| {
                let c = i as f32 / 1024.0;
                if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).fpowf(2.4) }
            })
            .collect()
    });
    let x = c.clamp(0.0, 1.0) * 1024.0;
    let i = x as usize;
    t[i] + (t[i + 1] - t[i]) * (x - i as f32)
}

fn lin3(c: [f32; 3]) -> Rgb {
    c.map(linear)
}

fn display(c: f32) -> f32 {
    if c <= 0.003_130_8 { c.fmax(0.0) * 12.92 } else { 1.055 * c.fpowf(1.0 / 2.4) - 0.055 }
}

fn lum(c: Rgb) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn mul(a: Rgb, b: Rgb) -> Rgb {
    std::array::from_fn(|k| a[k] * b[k])
}

fn times(a: Rgb, s: f32) -> Rgb {
    a.map(|v| v * s)
}

fn add(a: &mut Rgb, b: Rgb) {
    for k in 0..3 {
        a[k] += b[k];
    }
}

fn lerp(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

const KNEE: f32 = 0.8 - 0.04;

/// Khronos' PBR Neutral curve: base colours come out as they were given, only highlights are
/// rolled off.
fn neutral(c: Rgb) -> Rgb {
    let low = c[0].fmin(c[1]).fmin(c[2]).fmax(0.0);
    let off = if low < 0.08 { low - 6.25 * low * low } else { 0.04 };
    let c = c.map(|v| v.fmax(0.0) - off);
    let peak = c[0].fmax(c[1]).fmax(c[2]);
    if peak < KNEE {
        return c;
    }
    let d = 1.0 - KNEE;
    let new = 1.0 - d * d / (peak + d - KNEE);
    let g = 1.0 - 1.0 / (0.15 * (peak - new) + 1.0);
    lerp(c.map(|v| v * new / peak), [new; 3], g)
}

/// The light that [`neutral`] shows as the display colour `c` (a greyish one).
fn before_curve(c: [f32; 3]) -> Rgb {
    let l = lin3(c);
    let peak = l[0].fmax(l[1]).fmax(l[2]).fmin(0.985);
    let low = l[0].fmin(l[1]).fmin(l[2]);
    let k = if peak > KNEE { let d = 1.0 - KNEE; (d * d / (1.0 - peak) - d + KNEE) / peak } else { 1.0 };
    let off = if low >= 0.04 { 0.04 } else { 0.4 * low.fmax(0.0).sqrt() - low };
    l.map(|v| v * k + off)
}

// ---------------------------------------------------------------- the light

struct SoftBox {
    at: Vec3,
    u: Vec3,
    v: Vec3,
    /// Half width and height at distance 1.
    half: [f64; 2],
    glow: Rgb,
}

const SKY_W: usize = 256;
const SKY_H: usize = 64;

/// Everything around the scene: a dome, soft boxes and perhaps a sun. Only the upper half counts,
/// a floor covers the rest.
struct Sky {
    zenith: Rgb,
    horizon: Rgb,
    boxes: Vec<SoftBox>,
    /// Direction, light and cosine of its radius.
    sun: Option<(Vec3, Rgb, f64)>,
    /// Share of the light samples that go to the sun.
    sun_share: f64,
    /// Running sums over the rows and within each row, and the chance of each cell.
    rows: Vec<f64>,
    cells: Vec<f64>,
    chance: Vec<f64>,
    /// Light on a white floor.
    floor_light: Rgb,
    floor: Rgb,
    /// Display colours of the picture's top and bottom.
    backdrop: [[f32; 3]; 2],
}

fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Sky {
    /// `cam` turns the lights with the camera, so every view of a model is lit alike.
    fn new(light: Light, cam: &OrthoCam) -> Self {
        let level = |v: Vec3| { let f = Vec3::new(v.x, v.y, 0.0); if f.len_sq() > 1e-9 { f.normalized() } else { Vec3::Y } };
        let ahead = if cam.fwd.z.abs() < 0.98 { level(cam.fwd) } else { level(cam.up) };
        let side = ahead.cross(Vec3::Z).normalized();
        // Azimuth from behind the camera to its right, and height, in degrees.
        let dir = |turn: f64, height: f64| {
            let (t, h) = (turn.to_radians(), height.to_radians());
            (-ahead * (t.fcos() * h.fcos()) + side * (t.fsin() * h.fcos()) + Vec3::Z * h.fsin()).normalized()
        };
        let soft = |turn: f64, height: f64, w: f64, h: f64, glow: Rgb| {
            let at = dir(turn, height);
            let u = if at.z.abs() < 0.999 { Vec3::Z.cross(at).normalized() } else { side };
            SoftBox { at, u, v: at.cross(u).normalized(), half: [w, h], glow }
        };
        let grey = |v: f32| [v; 3];
        let (zenith, horizon, boxes, sun, floor, backdrop) = match light {
            Light::Studio => (
                grey(0.42),
                grey(0.30),
                vec![soft(48.0, 46.0, 0.55, 0.55, [9.0, 8.8, 8.5]), soft(-62.0, 28.0, 0.35, 0.8, [2.6, 2.7, 2.9]), soft(168.0, 38.0, 1.1, 0.22, [6.0, 6.1, 6.3])],
                None,
                grey(0.62),
                [[0.93, 0.935, 0.945], [0.83, 0.84, 0.855]],
            ),
            Light::Soft => (grey(1.3), grey(0.9), vec![soft(20.0, 60.0, 0.9, 0.7, grey(1.6))], None, grey(0.75), [[0.96, 0.96, 0.965], [0.90, 0.905, 0.915]]),
            Light::Dark => (
                grey(0.035),
                grey(0.02),
                vec![soft(128.0, 32.0, 0.22, 0.9, [9.0, 9.4, 10.0]), soft(-132.0, 30.0, 0.22, 0.9, [7.5, 7.8, 8.4]), soft(35.0, 58.0, 0.45, 0.35, [2.4, 2.3, 2.2])],
                None,
                grey(0.05),
                [[0.13, 0.135, 0.15], [0.055, 0.057, 0.065]],
            ),
            Light::Sun => (
                [0.32, 0.52, 0.95],
                [0.85, 0.95, 1.05],
                vec![],
                Some((dir(52.0, 44.0), [1.0, 0.93, 0.82], 5.2, 0.6)),
                [0.40, 0.38, 0.35],
                [[0.66, 0.78, 0.92], [0.84, 0.83, 0.80]],
            ),
            Light::Sunset => (
                [0.30, 0.34, 0.62],
                [1.10, 0.62, 0.42],
                vec![],
                Some((dir(74.0, 13.0), [1.0, 0.55, 0.24], 5.5, 0.7)),
                [0.36, 0.31, 0.28],
                [[0.48, 0.49, 0.66], [0.87, 0.71, 0.60]],
            ),
            Light::Overcast => (grey(1.25), [0.72, 0.75, 0.80], vec![], None, [0.42, 0.42, 0.41], [[0.80, 0.82, 0.85], [0.74, 0.75, 0.76]]),
        };
        let mut sky = Self {
            zenith,
            horizon,
            boxes,
            sun: None,
            sun_share: 0.0,
            rows: Vec::new(),
            cells: Vec::new(),
            chance: Vec::new(),
            floor_light: [0.0; 3],
            floor,
            backdrop,
        };
        // Brightness: white paper turned towards the light and the camera comes out white.
        let paper = (dir(24.0, 0.0) * 0.8 + Vec3::Z * 0.6).normalized();
        if let Some((at, tint, power, radius)) = sun {
            // `power`: the sun's light over the sky's on a surface that faces it.
            let edge = f64::to_radians(radius).fcos();
            let sky_light = lum(sky.on(paper)) as f64;
            let glow = power * sky_light / (2.0 * PI * (1.0 - edge)) * PI;
            sky.sun = Some((at, times(tint, glow as f32), edge));
        }
        let full = lum(sky.on(paper)) as f64 + sky.sun.map_or(0.0, |(at, glow, edge)| lum(glow) as f64 * 2.0 * (1.0 - edge) * at.dot(paper).fmax(0.0));
        let k = (1.0 / full.fmax(1e-9)) as f32 * if light == Light::Dark { 0.55 } else { 1.0 };
        for c in [&mut sky.zenith, &mut sky.horizon] {
            *c = times(*c, k);
        }
        sky.boxes.iter_mut().for_each(|b| b.glow = times(b.glow, k));
        if let Some(s) = &mut sky.sun {
            s.1 = times(s.1, k);
        }
        sky.tabulate();
        sky.floor_light = sky.on(Vec3::Z);
        if let Some((at, glow, edge)) = sky.sun {
            add(&mut sky.floor_light, times(glow, (2.0 * (1.0 - edge) * at.z) as f32));
            sky.sun_share = 0.5;
        }
        sky
    }

    fn cell_dir(col: f64, row: f64) -> Vec3 {
        let (theta, phi) = (row / SKY_H as f64 * PI * 0.5, col / SKY_W as f64 * 2.0 * PI);
        let (s, c) = theta.fsin_cos();
        Vec3::new(s * phi.fcos(), s * phi.fsin(), c)
    }

    /// Light from the dome and the boxes that a white surface with normal `n` sends on.
    fn on(&self, n: Vec3) -> Rgb {
        let mut sum = [0.0f64; 3];
        for row in 0..SKY_H {
            let sin = ((row as f64 + 0.5) / SKY_H as f64 * PI * 0.5).fsin();
            for col in 0..SKY_W {
                let d = Self::cell_dir(col as f64 + 0.5, row as f64 + 0.5);
                let w = d.dot(n).fmax(0.0) * sin;
                let c = self.dome(d);
                (0..3).for_each(|k| sum[k] += c[k] as f64 * w);
            }
        }
        let cell = (2.0 * PI / SKY_W as f64) * (PI * 0.5 / SKY_H as f64);
        sum.map(|v| (v * cell / PI) as f32)
    }

    fn tabulate(&mut self) {
        let mut cell = vec![0.0; SKY_W * SKY_H];
        for row in 0..SKY_H {
            for col in 0..SKY_W {
                let mut sum = 0.0;
                for (a, b) in [(0.2, 0.2), (0.8, 0.2), (0.5, 0.5), (0.2, 0.8), (0.8, 0.8)] {
                    let r = row as f64 + b;
                    sum += lum(self.dome(Self::cell_dir(col as f64 + a, r))) as f64 * (r / SKY_H as f64 * PI * 0.5).fsin();
                }
                cell[row * SKY_W + col] = sum;
            }
        }
        // Never zero: a box may cross a corner of a cell that no test point saw.
        let mean = cell.iter().sum::<f64>() / cell.len() as f64;
        cell.iter_mut().for_each(|c| *c += mean * 0.05 + 1e-12);
        let total: f64 = cell.iter().sum();
        let mut acc = 0.0;
        for row in cell.chunks_exact(SKY_W) {
            let sum: f64 = row.iter().sum();
            acc += sum / total;
            self.rows.push(acc);
            let mut a = 0.0;
            self.cells.extend(row.iter().map(|c| { a += c / sum; a }));
        }
        self.chance = cell.iter().map(|c| c / total).collect();
    }

    fn dome(&self, d: Vec3) -> Rgb {
        let up = d.z.fmax(0.0).sqrt() as f32;
        let mut c = lerp(self.horizon, self.zenith, up);
        for b in &self.boxes {
            let z = d.dot(b.at);
            if z <= 1e-3 {
                continue;
            }
            let (x, y) = ((d.dot(b.u) / z).abs() / b.half[0], (d.dot(b.v) / z).abs() / b.half[1]);
            if x < 1.0 && y < 1.0 {
                // Cloth over a lamp: a little brighter in the middle, soft at the rim.
                let edge = smooth(1.0, 0.94, x) * smooth(1.0, 0.94, y);
                let hot = 0.75 + 0.35 * (1.0 - (x * x + y * y) * 0.5);
                add(&mut c, times(b.glow, (edge * hot) as f32));
            }
        }
        c
    }

    fn at(&self, d: Vec3) -> Rgb {
        let mut c = self.dome(d);
        if let Some((at, glow, edge)) = self.sun {
            if d.dot(at) > edge {
                add(&mut c, glow);
            }
        }
        c
    }

    /// Chance per solid angle that [`Self::pick`] gives `d`.
    fn pdf(&self, d: Vec3) -> f64 {
        if d.z <= 0.0 {
            return 0.0;
        }
        let theta = d.z.fmin(1.0).facos();
        let phi = d.y.fatan2(d.x);
        let phi = if phi < 0.0 { phi + 2.0 * PI } else { phi };
        let row = ((theta / (PI * 0.5) * SKY_H as f64) as usize).min(SKY_H - 1);
        let col = ((phi / (2.0 * PI) * SKY_W as f64) as usize).min(SKY_W - 1);
        let cell = (SKY_W * SKY_H) as f64 / (PI * PI * theta.fsin().fmax(1e-6));
        let sun = self.sun.map_or(0.0, |(at, _, edge)| if d.dot(at) > edge { self.sun_share / (2.0 * PI * (1.0 - edge)) } else { 0.0 });
        self.chance[row * SKY_W + col] * cell * (1.0 - self.sun_share) + sun
    }

    fn pick(&self, u: [f64; 2]) -> Vec3 {
        let mut u = u;
        if let Some((at, _, edge)) = self.sun {
            if u[0] < self.sun_share {
                let c = 1.0 - u[0] / self.sun_share * (1.0 - edge);
                let (s, a) = ((1.0 - c * c).fmax(0.0).sqrt(), u[1] * 2.0 * PI);
                let (x, y) = frame(at);
                return (x * (s * a.fcos()) + y * (s * a.fsin()) + at * c).normalized();
            }
            u[0] = (u[0] - self.sun_share) / (1.0 - self.sun_share);
        }
        let find = |sums: &[f64], x: f64| {
            let i = sums.partition_point(|&s| s <= x).min(sums.len() - 1);
            let from = if i == 0 { 0.0 } else { sums[i - 1] };
            (i, ((x - from) / (sums[i] - from).fmax(1e-300)).clamp(0.0, 1.0 - 1e-9))
        };
        let (row, fr) = find(&self.rows, u[1]);
        let (col, fc) = find(&self.cells[row * SKY_W..(row + 1) * SKY_W], u[0]);
        Self::cell_dir(col as f64 + fc, row as f64 + fr)
    }
}

/// Two directions square to `n` and each other.
fn frame(n: Vec3) -> (Vec3, Vec3) {
    let s = 1f64.copysign(n.z);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    (Vec3::new(1.0 + s * n.x * n.x * a, s * b, -s * n.x), Vec3::new(b, s + n.y * n.y * a, -n.y))
}

// ---------------------------------------------------------------- surfaces

/// How a surface sends light on, seen from one direction. `v` and `l` below are in the frame of the
/// surface: x and y along it, z up.
struct Skin {
    diffuse: Rgb,
    f0: Rgb,
    ax: f64,
    ay: f64,
    coat: f64,
    coat_a: f64,
    sheen: Rgb,
    sheen_a: f64,
    /// Share of the light that the layers above leave for those below.
    under_coat: f32,
    under_sheen: f32,
    under_shine: Rgb,
    /// Light lost between the bumps of a rough surface and given back.
    regain: Rgb,
    /// Chance of each kind of bounce: coat, shine, diffuse.
    odds: [f64; 3],
}

fn schlick(c: f64) -> f64 {
    let m = (1.0 - c).clamp(0.0, 1.0);
    m * m * m * m * m
}

/// Share of light a rough mirror of `f0` sends on, as `f0 * a + b`: summed up once for a grid of
/// angles and roughnesses, and read between its points.
fn mirror_share(nv: f64, rough: f64) -> (f64, f64) {
    const N: usize = 24;
    static TABLE: OnceLock<Vec<(f64, f64)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = Vec::with_capacity(N * N);
        for r in 0..N {
            let rough = r as f64 / (N - 1) as f64;
            let a = (rough * rough).fmax(1e-3);
            for c in 0..N {
                let nv = (c as f64 / (N - 1) as f64).fmax(0.01);
                let v = Vec3::new((1.0 - nv * nv).sqrt(), 0.0, nv);
                let (mut plain, mut edge) = (0.0, 0.0);
                const M: u32 = 256;
                for index in 0..M {
                    let h = pick_bump(v, a, a, Draw { seed: 1, index, dim: 0 }.two());
                    let vh = v.dot(h);
                    let l = h * (2.0 * vh) - v;
                    if l.z > 0.0 {
                        let (lv, ll) = (masked(v, a, a), masked(l, a, a));
                        let w = (1.0 + lv) / (1.0 + lv + ll) / f64::from(M);
                        let f = schlick(vh);
                        plain += (1.0 - f) * w;
                        edge += f * w;
                    }
                }
                t.push((plain, edge));
            }
        }
        t
    });
    let at = |x: f64| { let x = x.clamp(0.0, 1.0) * (N - 1) as f64; let i = (x as usize).min(N - 2); (i, x - i as f64) };
    let ((r, fr), (c, fc)) = (at(rough), at(nv));
    let read = |k: fn(&(f64, f64)) -> f64| {
        let p = |r: usize, c: usize| k(&table[r * N + c]);
        (p(r, c) * (1.0 - fc) + p(r, c + 1) * fc) * (1.0 - fr) + (p(r + 1, c) * (1.0 - fc) + p(r + 1, c + 1) * fc) * fr
    };
    (read(|p| p.0), read(|p| p.1))
}

fn ggx(h: Vec3, ax: f64, ay: f64) -> f64 {
    let e = (h.x / ax) * (h.x / ax) + (h.y / ay) * (h.y / ay) + h.z * h.z;
    1.0 / (PI * ax * ay * e * e)
}

fn masked(v: Vec3, ax: f64, ay: f64) -> f64 {
    let z = (v.z * v.z).fmax(1e-12);
    0.5 * ((1.0 + (ax * ax * v.x * v.x + ay * ay * v.y * v.y) / z).sqrt() - 1.0)
}

/// A bump that `v` sees (Dupuy and Benyoub 2023).
fn pick_bump(v: Vec3, ax: f64, ay: f64, u: [f64; 2]) -> Vec3 {
    let w = Vec3::new(v.x * ax, v.y * ay, v.z).normalized();
    let a = 2.0 * PI * u[0];
    let z = (1.0 - u[1]) * (1.0 + w.z) - w.z;
    let s = (1.0 - z * z).fmax(0.0).sqrt();
    let h = Vec3::new(s * a.fcos() + w.x, s * a.fsin() + w.y, z + w.z);
    Vec3::new(h.x * ax, h.y * ay, h.z.fmax(1e-9)).normalized()
}

impl Skin {
    fn new(s: &Surface, nv: f64) -> Self {
        let nv = nv.clamp(1e-3, 1.0);
        let metal = s.metal;
        let f0 = lerp(s.f0, s.base, metal);
        let f0 = if s.film > 0.0 { lerp(f0, film(f0, nv, s.film_ior, s.film_nm), s.film) } else { f0 };
        let rough = s.rough as f64;
        let a = (rough * rough).fmax(1e-3);
        let (ea, eb) = mirror_share(nv, rough);
        let share: Rgb = f0.map(|f| (f as f64 * ea + eb).clamp(0.0, 1.0) as f32);
        let all = (ea + eb).clamp(0.05, 1.0);
        let coat_f = 0.04 + 0.96 * schlick(nv);
        let sheen_a = (s.sheen_rough as f64 * s.sheen_rough as f64).fmax(0.01);
        let sheen_max = s.sheen[0].fmax(s.sheen[1]).fmax(s.sheen[2]);
        let under_sheen = 1.0 - sheen_max * sheen_share(nv, s.sheen_rough as f64) as f32;
        let under_coat = 1.0 - (s.coat as f64 * coat_f) as f32;
        let under_shine: Rgb = share.map(|e| 1.0 - e);
        let diffuse = times(s.base, 1.0 - metal);
        let w = [
            s.coat as f64 * (0.05 + coat_f),
            (under_coat * under_sheen * lum(share)) as f64 + 0.02,
            (under_coat * (under_sheen * lum(mul(diffuse, under_shine)) + 0.4 * sheen_max)) as f64,
        ];
        let sum = w[0] + w[1] + w[2];
        let stretch = s.stretch as f64 * s.stretch as f64;
        Self {
            diffuse,
            f0,
            ax: a + (1.0 - a) * stretch,
            ay: a,
            coat: s.coat as f64,
            coat_a: (s.coat_rough as f64 * s.coat_rough as f64).fmax(1e-3),
            sheen: s.sheen,
            sheen_a,
            under_coat,
            under_sheen,
            under_shine,
            regain: f0.map(|f| 1.0 + f * ((1.0 - all) / all) as f32),
            odds: w.map(|x| x / sum),
        }
    }

    /// Light sent from `l` to `v` (times the cosine) and the chance that [`Self::pick`] gives `l`.
    fn eval(&self, v: Vec3, l: Vec3) -> (Rgb, f64) {
        if l.z <= 1e-6 || v.z <= 1e-6 {
            return ([0.0; 3], 0.0);
        }
        let h = (v + l).normalized();
        let vh = v.dot(h).fmax(0.0);
        let mut out = [0.0; 3];
        let mut pdf = self.odds[2] * l.z / PI;
        if self.coat > 0.0 {
            let (d, lv, ll) = (ggx(h, self.coat_a, self.coat_a), masked(v, self.coat_a, self.coat_a), masked(l, self.coat_a, self.coat_a));
            let f = self.coat * (0.04 + 0.96 * schlick(vh));
            out = [(f * d / (4.0 * v.z * (1.0 + lv + ll))) as f32; 3];
            pdf += self.odds[0] * d / (4.0 * v.z * (1.0 + lv));
        }
        let (d, lv, ll) = (ggx(h, self.ax, self.ay), masked(v, self.ax, self.ay), masked(l, self.ax, self.ay));
        pdf += self.odds[1] * d / (4.0 * v.z * (1.0 + lv));
        let shine = (d / (4.0 * v.z * (1.0 + lv + ll))) as f32;
        let edge = schlick(vh) as f32;
        let below = std::array::from_fn(|k| {
            let f = self.f0[k] + ((self.f0[k] * 50.0).fmin(1.0) - self.f0[k]) * edge;
            f * shine * self.regain[k] + self.diffuse[k] * self.under_shine[k] * (l.z / PI) as f32
        });
        let mut under = times(below, self.under_sheen);
        if self.sheen != [0.0; 3] {
            let inv = 1.0 / self.sheen_a;
            let d = (2.0 + inv) * (1.0 - h.z * h.z).fmax(1e-7).fpowf(inv * 0.5) / (2.0 * PI);
            let s = d / (4.0 * (l.z + v.z - l.z * v.z)) * l.z;
            add(&mut under, times(self.sheen, s as f32));
        }
        add(&mut out, times(under, self.under_coat));
        (out, pdf)
    }

    /// A direction worth following, and whether it is a blurry one.
    fn pick(&self, v: Vec3, kind: f64, u: [f64; 2]) -> (Vec3, bool) {
        let bounce = |ax: f64, ay: f64| {
            let h = pick_bump(v, ax, ay, u);
            h * (2.0 * v.dot(h)) - v
        };
        if kind < self.odds[0] {
            (bounce(self.coat_a, self.coat_a), self.coat_a > 0.09)
        } else if kind < self.odds[0] + self.odds[1] {
            (bounce(self.ax, self.ay), self.ax.fmin(self.ay) > 0.09)
        } else {
            let (r, a) = (u[0].sqrt(), 2.0 * PI * u[1]);
            (Vec3::new(r * a.fcos(), r * a.fsin(), (1.0 - u[0]).fmax(1e-9).sqrt()), true)
        }
    }
}

/// Share of light that a white sheen layer sends on (three.js' fit).
fn sheen_share(nv: f64, rough: f64) -> f64 {
    let r2 = rough * rough;
    let (a, b, c) = if rough < 0.25 {
        (-339.2 * r2 + 161.4 * rough - 25.9, 44.0 * r2 - 23.7 * rough + 3.26, 0.0)
    } else {
        (-8.48 * r2 + 14.3 * rough - 9.95, 1.97 * r2 - 3.27 * rough + 0.72, 0.1 * (rough - 0.25))
    };
    ((a * nv + b).fexp() + c).clamp(0.0, 1.0)
}

/// Reflection at 0 degrees of a surface under a thin film, as glTF's iridescence extension
/// defines it (Belcour and Barla 2017).
fn film(f0: Rgb, nv: f64, ior: f64, nm: f64) -> Rgb {
    let ior = 1.0 + (ior - 1.0) * smooth(0.0, 0.03, nm);
    let cos2 = 1.0 - (1.0 - nv * nv) / (ior * ior);
    if cos2 < 0.0 {
        return [1.0; 3];
    }
    let cos2 = cos2.sqrt();
    let at_zero = |a: f64, b: f64| { let r = (a - b) / (a + b); r * r };
    let up = |r: f64, c: f64| r + (1.0 - r) * schlick(c);
    let r12 = up(at_zero(ior, 1.0), nv);
    let t121 = 1.0 - r12;
    let path = 2.0 * ior * nm * cos2;
    let mut sum = [0.0f64; 3];
    let (mut wave, mut shift) = ([0.0f64; 3], [0.0f64; 3]);
    let mut root = [0.0f64; 3];
    for k in 0..3 {
        let s = (f0[k] as f64).clamp(0.0, 0.9999).sqrt();
        let base = (1.0 + s) / (1.0 - s);
        let r23 = up(at_zero(base, ior), cos2);
        // The light turns over where it meets a denser body.
        shift[k] = PI + if base < ior { PI } else { 0.0 };
        let r123 = (r12 * r23).clamp(1e-5, 0.9999);
        root[k] = r123.sqrt();
        let rs = t121 * t121 * r23 / (1.0 - r123);
        sum[k] = r12 + rs;
        wave[k] = rs - t121;
    }
    for m in 1..=2 {
        let s = seen(m as f64 * path, shift.map(|x| x * m as f64));
        for k in 0..3 {
            wave[k] *= root[k];
            sum[k] += wave[k] * 2.0 * s[k];
        }
    }
    // Back to the value at 0 degrees that Schlick's rule raises again.
    let e = schlick(nv);
    sum.map(|v| ((v.fmax(0.0) - e) / (1.0 - e).fmax(1e-4)).clamp(0.0, 1.0) as f32)
}

/// What the eye makes of light that ran `path` nanometres further.
fn seen(path: f64, shift: [f64; 3]) -> [f64; 3] {
    let phase = 2.0 * PI * path * 1e-9;
    let bell = |val: f64, pos: f64, var: f64, s: f64| val * (2.0 * PI * var).sqrt() * (pos * phase + s).fcos() * (-phase * phase * var).fexp();
    let xyz = [
        bell(5.4856e-13, 1.6810e6, 4.3278e9, shift[0]) + bell(9.7470e-14, 2.2399e6, 4.5282e9, shift[0]),
        bell(4.4201e-13, 1.7953e6, 9.3046e9, shift[1]),
        bell(5.2481e-13, 2.2084e6, 6.6121e9, shift[2]),
    ]
    .map(|v| v / 1.0685e-7);
    [
        3.240_454_2 * xyz[0] - 1.537_138_5 * xyz[1] - 0.498_531_4 * xyz[2],
        -0.969_266 * xyz[0] + 1.876_010_8 * xyz[1] + 0.041_556 * xyz[2],
        0.055_643_4 * xyz[0] - 0.204_025_9 * xyz[1] + 1.057_225_2 * xyz[2],
    ]
}

/// Share of light mirrored where two clear bodies meet; `eta` is the index ahead over the one
/// behind. All of it past the critical angle.
fn fresnel(c: f64, eta: f64) -> f64 {
    let g = eta * eta - 1.0 + c * c;
    if g <= 0.0 {
        return 1.0;
    }
    let g = g.sqrt();
    let a = (g - c) / (g + c);
    let b = (c * (g + c) - 1.0) / (c * (g - c) + 1.0);
    (0.5 * a * a * (1.0 + b * b)).clamp(0.0, 1.0)
}

// ---------------------------------------------------------------- the scene

/// The values of one material, in linear colours.
struct Mat {
    maps: Option<Arc<MaterialMaps>>,
    metal: f32,
    rough: f32,
    emissive: Rgb,
    alpha: f32,
    trans: f32,
    ior: f64,
    finish: Finish,
    coat: f32,
    coat_rough: f32,
    /// Loss per unit of length inside the body.
    absorb: Rgb,
    /// A single sheet: light goes straight through.
    sheet: bool,
    /// Light always stops here.
    solid: bool,
}

struct Tri {
    p: [Vec3; 3],
    n: [Vec3; 3],
    face_n: Vec3,
    base: Rgb,
    mat: usize,
    tex: Option<TriTex>,
    /// Image area (in the 0..1 square) per unit of surface, for the picture and the second UV map.
    uv_area: [f32; 2],
    round: bool,
    sides: u8,
}

/// A point on the model with all its values.
struct Surface {
    p: Vec3,
    /// The face's own normal and the shading normal, both on the side the ray came from.
    face_n: Vec3,
    n: Vec3,
    t: Vec3,
    b: Vec3,
    /// The ray came from outside.
    outside: bool,
    base: Rgb,
    metal: f32,
    rough: f32,
    f0: Rgb,
    coat: f32,
    coat_rough: f32,
    sheen: Rgb,
    sheen_rough: f32,
    stretch: f32,
    film: f32,
    film_ior: f64,
    film_nm: f64,
    emit: Rgb,
}

struct Lamp {
    tri: usize,
    glow: Rgb,
    area: f64,
}

struct Scene<'a> {
    tris: Vec<Tri>,
    mats: Vec<Mat>,
    tree: Wide,
    sky: Sky,
    lamps: Vec<Lamp>,
    /// Running sum of the lamps' strengths, up to 1, and the lamp of each triangle.
    lamp_sums: Vec<f64>,
    lamp_of: crate::hash::HashMap<usize, usize>,
    floor_z: f64,
    /// Smallest step off a surface.
    eps: f64,
    style: &'a ViewStyle,
}

/// What the noise filter goes by, taken where the camera's ray first lands.
#[derive(Clone, Copy, Default)]
struct Seen {
    albedo: Rgb,
    normal: [f32; 3],
    depth: f32,
    /// Cover by a mesh line.
    line: f32,
    /// 1 on the model, 0 to 1 for the shadow on the floor.
    cover: f32,
    /// The background shows: nothing here, or a shadow on it.
    open: bool,
    /// For a floor in shadow: one over the distance in pixels to what casts it, 0 in the open.
    close: f32,
    /// The surface is see-through: the share of light it lets by, and the ray that goes on.
    past: Option<(f32, Ray)>,
}

impl Seen {
    /// Take in another surface of the same pixel, which makes up `w` of what was seen so far.
    fn mix(&mut self, other: &Seen, w: f32) {
        let l = |a: f32, b: f32| a + (b - a) * w;
        self.albedo = lerp(self.albedo, other.albedo, w);
        self.normal = lerp(self.normal, other.normal, w);
        (self.depth, self.close) = (l(self.depth, other.depth), l(self.close, other.close));
    }
}

#[derive(Clone, Copy)]
struct Ray {
    o: Vec3,
    d: Vec3,
    width: f64,
    spread: f64,
}

/// What a path has met before the ray that [`Scene::follow`] takes up.
#[derive(Clone, Copy)]
enum Before {
    /// Straight from the camera. `true`: stop to tell the caller about a see-through surface
    /// ([`Seen::past`]) and give the light of that surface alone.
    Camera(bool),
    /// A bounce on something dull with this chance, whose light from lamps was counted.
    Dull(f64),
    /// So many mirrors or sides of glass, the last one inside a body that absorbs this.
    Clear(usize, Option<Rgb>),
}

/// So many see-through surfaces, one behind the other, are told apart in a photo without chance.
const VEILS: usize = 6;

/// Light of a path that bounced off something dull is cut here: rare bright paths are noise.
const BOUNCE_LIMIT: f32 = 6.0;

fn capped(c: Rgb, limit: f32) -> Rgb {
    let m = c[0].fmax(c[1]).fmax(c[2]);
    if m > limit { times(c, limit / m) } else if m.is_finite() { c } else { [0.0; 3] }
}

/// The chance of the first of two ways to find a light, against both.
fn share(a: f64, b: f64) -> f32 {
    let (a, b) = (a * a, b * b);
    if a + b > 0.0 { (a / (a + b)) as f32 } else { 0.0 }
}

impl<'a> Scene<'a> {
    fn new(mesh: &PolyMesh, style: &'a ViewStyle, sky: Sky, floor: bool) -> Self {
        let plain = style.clay || style.density.is_some();
        let (found, _) = collect(mesh, style);
        let mut mats: Vec<Mat> = mesh
            .materials
            .iter()
            .map(|m| {
                let maps = m.maps.clone();
                let finish = maps.as_ref().map_or_else(Finish::default, |x| x.finish);
                let alpha = if maps.as_ref().is_some_and(|x| x.has_textures() && x.alpha == AlphaMode::Opaque) { 1.0 } else { m.color[3].clamp(0.0, 1.0) };
                let absorb = if finish.tint_distance > 0.0 { finish.tint.map(|c| -c.clamp(1e-4, 1.0).fln() / finish.tint_distance) } else { [0.0; 3] };
                let cut = maps.as_ref().is_some_and(|x| x.has_textures() && x.alpha != AlphaMode::Opaque);
                Mat {
                    metal: m.metallic.clamp(0.0, 1.0),
                    rough: m.roughness.clamp(0.0, 1.0),
                    emissive: times(lin3(m.emissive), m.emissive_strength.fmax(0.0)),
                    alpha,
                    trans: m.transmission.clamp(0.0, 1.0),
                    ior: (m.ior as f64).clamp(1.0, 3.0),
                    coat: maps.as_ref().map_or(0.0, |x| x.clearcoat),
                    coat_rough: maps.as_ref().map_or(0.0, |x| x.clearcoat_roughness),
                    finish,
                    absorb,
                    sheet: m.double_sided,
                    solid: alpha >= 0.999 && m.transmission <= 1e-3 && !cut,
                    maps: maps.filter(|x| x.has_textures()),
                }
            })
            .collect();
        // Faces without a material, and everything under clay.
        let bare = mats.len();
        mats.push(Mat { maps: None, metal: 0.0, rough: 0.55, emissive: [0.0; 3], alpha: 1.0, trans: 0.0, ior: 1.5, finish: Finish::default(), coat: 0.0, coat_rough: 0.0, absorb: [0.0; 3], sheet: false, solid: true });
        let mut tris = Vec::with_capacity(found.len());
        let mut shapes = Vec::with_capacity(found.len());
        for t in found {
            let p = t.verts.map(|v| mesh.verts[v]);
            let cross = (p[1] - p[0]).cross(p[2] - p[0]);
            let twice = cross.len();
            if !twice.is_finite() || twice <= 1e-18 {
                continue;
            }
            let mut aabb = Aabb::empty();
            p.iter().for_each(|&q| aabb.include(q));
            shapes.push(BvhTri { face_idx: t.face, v0: p[0], v1: p[1], v2: p[2], normal: cross / twice, aabb, centroid: (p[0] + p[1] + p[2]) * (1.0 / 3.0) });
            let area = |c: [[f32; 2]; 3]| ((c[1][0] - c[0][0]) * (c[2][1] - c[0][1]) - (c[2][0] - c[0][0]) * (c[1][1] - c[0][1])).abs() / twice as f32;
            let tex = t.tex.filter(|_| !plain);
            tris.push(Tri {
                p,
                n: t.corner_n,
                face_n: t.face_n,
                base: match (&t.checker, style.clay) {
                    (Some(_), _) | (_, true) => lin3(t.base),
                    _ => lin3(t.base),
                },
                mat: Some(mesh.faces[t.face].mat_id as usize).filter(|&m| m < bare && !plain).unwrap_or(bare),
                uv_area: tex.as_ref().map_or([0.0; 2], |x| [area(x.uv), x.detail.map_or(0.0, |d| area(d.0))]),
                tex,
                round: t.is_smooth,
                sides: if style.wire == Wire::Triangles { 7 } else { t.sides },
            });
        }
        let tree = Wide::build(&shapes);
        let size = mesh.aabb().size().len();
        let mut s = Self {
            tris,
            mats,
            tree,
            sky,
            lamps: Vec::new(),
            lamp_sums: Vec::new(),
            lamp_of: Default::default(),
            floor_z: if floor { mesh.aabb().min.z - size * 1e-6 } else { f64::NEG_INFINITY },
            eps: size * 2e-7,
            style,
        };
        s.find_lamps();
        s
    }

    fn find_lamps(&mut self) {
        let mut sum = 0.0;
        for (i, t) in self.tris.iter().enumerate() {
            let m = &self.mats[t.mat];
            if m.emissive == [0.0; 3] {
                continue;
            }
            let mut glow = m.emissive;
            if let (Some(map), Some(tex)) = (m.maps.as_ref().and_then(|x| x.emissive.as_ref()), &t.tex) {
                // The mean of a few points; images are mostly dark.
                let mut mean = [0.0; 3];
                for b in [[0.34, 0.33, 0.33], [0.7, 0.15, 0.15], [0.15, 0.7, 0.15], [0.15, 0.15, 0.7]] {
                    let uv: [f32; 2] = std::array::from_fn(|k| (0..3).map(|c| tex.uv[c][k] * b[c]).sum());
                    let c = map.sample(uv, 2);
                    add(&mut mean, times(lin3([c[0], c[1], c[2]]), 0.25));
                }
                glow = mul(glow, mean);
            }
            let area = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).len() * 0.5;
            let power = lum(glow) as f64 * area;
            if power > 0.0 {
                sum += power;
                self.lamp_of.insert(i, self.lamps.len());
                self.lamps.push(Lamp { tri: i, glow, area });
                self.lamp_sums.push(sum);
            }
        }
        self.lamp_sums.iter_mut().for_each(|s| *s /= sum);
    }

    /// Share of the light samples that go to the model's own lamps.
    fn lamp_share(&self) -> f64 {
        if self.lamps.is_empty() { 0.0 } else { 0.5 }
    }

    fn lamp_chance(&self, i: usize) -> f64 {
        self.lamp_sums[i] - if i == 0 { 0.0 } else { self.lamp_sums[i - 1] }
    }

    fn cast(&self, o: Vec3, d: Vec3, far: f64) -> Option<Hit> {
        self.tree.ray(o, d, self.eps, far, |_| false)
    }

    fn bary(h: &Hit) -> [f32; 3] {
        [(1.0 - h.u - h.v) as f32, h.u as f32, h.v as f32]
    }

    /// Opacity, see-through share and colour of a hit: all that a shadow needs.
    fn openness(&self, t: &Tri, b: [f32; 3]) -> (f32, f32, Rgb) {
        let m = &self.mats[t.mat];
        let (mut alpha, mut base, mut trans) = (m.alpha, t.base, m.trans);
        if let (Some(maps), Some(tex)) = (&m.maps, &t.tex) {
            let uv: [f32; 2] = std::array::from_fn(|k| tex.uv[0][k] * b[0] + tex.uv[1][k] * b[1] + tex.uv[2][k] * b[2]);
            if let Some(img) = &maps.transmission_map {
                trans *= img.sample(uv, 1)[0];
            }
            if let Some(img) = &maps.base_color {
                let c = img.sample(uv, 1);
                alpha *= c[3];
                base = mul(base, lin3([c[0], c[1], c[2]]));
            }
            match maps.alpha {
                AlphaMode::Opaque => alpha = 1.0,
                AlphaMode::Mask(cut) => alpha = f32::from(u8::from(alpha >= cut)),
                AlphaMode::Blend => {}
            }
        }
        (alpha, trans * (1.0 - m.metal), base)
    }

    /// What is left of light on its way from `o` along `d`, through glass and cut-outs.
    fn clear(&self, o: Vec3, d: Vec3, far: f64) -> Rgb {
        let mut left = [1.0; 3];
        let (mut o, mut far) = (o, far);
        // Way since the last surface that was entered: what fills the body colours the light.
        let mut way = 0.0;
        for _ in 0..24 {
            let Some(h) = self.cast(o, d, far) else { return left };
            way += h.t;
            let t = &self.tris[h.tri as usize];
            if self.mats[t.mat].solid {
                return [0.0; 3];
            }
            let (alpha, trans, base) = self.openness(t, Self::bary(&h));
            let pass = self.pane(trans, base, d.dot(t.face_n).abs(), self.mats[t.mat].ior);
            left = mul(left, pass.map(|p| 1.0 - alpha + alpha * p));
            if d.dot(t.face_n) < 0.0 {
                way = 0.0;
            } else {
                left = mul(left, self.mats[t.mat].absorb.map(|a| (-a * way as f32).fexp()));
            }
            if lum(left) < 1e-3 {
                return [0.0; 3];
            }
            o += d * h.t;
            far -= h.t;
        }
        [0.0; 3]
    }

    /// Light that goes straight on through one side of a clear body.
    fn pane(&self, trans: f32, base: Rgb, c: f64, ior: f64) -> Rgb {
        let f = fresnel(c, ior) as f32;
        base.map(|v| v.fmax(0.0).sqrt() * (1.0 - f) * trans)
    }

    fn surface(&self, h: &Hit, d: Vec3, o: Vec3, width: f64) -> Surface {
        let t = &self.tris[h.tri as usize];
        let m = &self.mats[t.mat];
        let b = Self::bary(h);
        let outside = d.dot(t.face_n) < 0.0;
        let flip = if outside { 1.0 } else { -1.0 };
        let mut n = if t.round { (t.n[0] * b[0] as f64 + t.n[1] * b[1] as f64 + t.n[2] * b[2] as f64).normalized() } else { t.face_n };
        let f = &m.finish;
        let mut s = Surface {
            p: o + d * h.t,
            face_n: t.face_n * flip,
            n,
            t: Vec3::ZERO,
            b: Vec3::ZERO,
            outside,
            base: t.base,
            metal: m.metal,
            rough: m.rough,
            f0: [0.0; 3],
            coat: m.coat,
            coat_rough: m.coat_rough,
            sheen: f.sheen,
            sheen_rough: f.sheen_roughness,
            stretch: f.anisotropy,
            film: f.iridescence,
            film_ior: f.iridescence_ior as f64,
            film_nm: f.iridescence_thickness as f64,
            emit: m.emissive,
        };
        if let (Some(maps), Some(tex)) = (&m.maps, &t.tex) {
            let at = |uv: &[[f32; 2]; 3]| -> [f32; 2] { std::array::from_fn(|k| uv[0][k] * b[0] + uv[1][k] * b[1] + uv[2][k] * b[2]) };
            let uv = at(&tex.uv);
            let slant = d.dot(t.face_n).abs().fmax(0.25);
            let patch = (width * width / slant) as f32 * t.uv_area[0];
            let read = |img: &Option<Arc<Texture>>| img.as_ref().map(|i| i.sample_patch(uv, patch));
            if let Some(c) = read(&maps.base_color) {
                s.base = mul(s.base, lin3([c[0], c[1], c[2]]));
            }
            if let Some(c) = read(&maps.metallic_roughness) {
                s.metal *= c[2];
                s.rough *= c[1];
            }
            if s.emit != [0.0; 3] {
                if let Some(c) = read(&maps.emissive) {
                    s.emit = mul(s.emit, lin3([c[0], c[1], c[2]]));
                }
            }
            if let Some(c) = read(&maps.clearcoat_map) {
                s.coat *= c[0];
            }
            if let Some(c) = read(&maps.clearcoat_roughness_map) {
                s.coat_rough *= c[1];
            }
            if let Some(c) = read(&maps.sheen_map) {
                s.sheen = mul(s.sheen, lin3([c[0], c[1], c[2]]));
            }
            if let Some(c) = read(&maps.iridescence_map) {
                s.film *= c[0];
            }
            if let Some(c) = read(&maps.normal) {
                let k = 2.0 * maps.normal_strength as f64;
                let (x, y, z) = ((c[0] as f64 - 0.5) * k, (c[1] as f64 - 0.5) * k, c[2] as f64 * 2.0 - 1.0);
                let (u, v) = tex.axes(b, n);
                n = (u * x + v * y + n * z.fmax(1e-3)).normalized();
            }
            if let Some((uv, u, v)) = &tex.detail {
                let (uv, patch) = (at(uv), (width * width / slant) as f32 * t.uv_area[1]);
                let under = read(&maps.base_color).unwrap_or([1.0; 4]);
                let (under, baked, smooth) = ([under[0], under[1], under[2]], s.base, n);
                for l in &maps.detail {
                    if let Some(p) = l.patch {
                        let read = |img: &Option<Arc<Texture>>, uv: [f32; 2]| img.as_ref().map(|i| i.sample_patch(uv, patch));
                        let c = read(&l.surface, uv).unwrap_or([1.0, 0.5, 0.5, 1.0]);
                        let (k, shadow, rim) = p.at(l.over, under, c[2]);
                        s.base = s.base.map(|b| b * shadow);
                        if k > 0.0 {
                            let tint = p.tint(l.over, under, baked);
                            let own = read(&l.color, uv).unwrap_or([0.5; 4]);
                            s.base = std::array::from_fn(|i| s.base[i] * (1.0 - k) + k * (tint[i] * 2.0 * own[i] * c[0]).clamp(0.0, 1.0));
                            s.rough = (s.rough * (1.0 - k) + k * 1.8 * c[1]).clamp(0.02, 1.0);
                            s.metal *= 1.0 - k;
                            let t = read(&l.normal, uv).unwrap_or([0.5, 0.5, 1.0, 1.0]);
                            const D: f32 = 1.0 / 512.0;
                            let by = |to: [f32; 2]| read(&l.surface, to).map_or(0.0, |h| (h[2] - c[2]) / D);
                            let x = f64::from((2.0 * t[0] - 1.0) * l.strength + p.slope(rim, by([uv[0] + D, uv[1]])));
                            let y = f64::from((2.0 * t[1] - 1.0) * l.strength + p.slope(rim, by([uv[0], uv[1] + D])));
                            let own = (*u * x + *v * y + smooth * f64::from(2.0 * t[2] - 1.0).fmax(1e-3)).normalized();
                            n = (n * f64::from(1.0 - k) + own * f64::from(k)).normalized();
                        }
                        continue;
                    }
                    let k = l.over.weight(under) * l.strength;
                    let read = |img: &Option<Arc<Texture>>| img.as_ref().filter(|_| k > 0.0).map(|i| i.sample_patch(uv, patch));
                    if let Some(c) = read(&l.color) {
                        s.base = std::array::from_fn(|i| (s.base[i] * (1.0 + k * (2.0 * c[i] - 1.0))).clamp(0.0, 1.0));
                    }
                    if let Some(c) = read(&l.surface) {
                        s.base = s.base.map(|b| b * (1.0 + k * (c[0] - 1.0)));
                        s.rough = (s.rough * (1.0 + k * (2.0 * c[1] - 1.0))).clamp(0.02, 1.0);
                    }
                    if let Some(c) = read(&l.normal) {
                        let (x, y, z) = (f64::from((2.0 * c[0] - 1.0) * k), f64::from((2.0 * c[1] - 1.0) * k), f64::from(2.0 * c[2] - 1.0));
                        n = (*u * x + *v * y + n * z.fmax(1e-3)).normalized();
                    }
                }
            }
            s.t = tex.tangent;
        }
        let r = ((m.ior - 1.0) / (m.ior + 1.0)) as f32;
        s.f0 = f.specular_color.map(|c| (r * r * f.specular * c).fmin(1.0));
        // A shading normal that looks away from the camera is bent back until it does not.
        n = n * flip;
        let nv = -d.dot(n);
        if nv < 0.02 {
            n = (n - d * (0.02 - nv)).normalized();
        }
        s.n = n;
        let along = s.t - n * s.t.dot(n);
        s.t = if along.len_sq() > 1e-8 { along.normalized() } else { frame(n).0 };
        s.b = n.cross(s.t);
        if s.stretch > 0.0 && f.anisotropy_turn != 0.0 {
            let (sin, cos) = (f.anisotropy_turn as f64).to_radians().fsin_cos();
            (s.t, s.b) = (s.t * cos + s.b * sin, s.b * cos - s.t * sin);
        }
        s
    }

    /// Start of the rays that leave `s`: on a rounded triangle a little above the flat, so its
    /// facets do not shade each other (Hanika 2021).
    fn leave(&self, s: &Surface, h: &Hit) -> Vec3 {
        let t = &self.tris[h.tri as usize];
        let mut p = s.p;
        if t.round {
            let b = Self::bary(h);
            let flip = if s.outside { 1.0 } else { -1.0 };
            let mut up = Vec3::ZERO;
            for ((n, q), share) in t.n.iter().zip(&t.p).zip(b) {
                let n = *n * flip;
                up += n * ((s.p - *q).dot(n).fmin(0.0) * -(share as f64));
            }
            p += up;
        }
        p + s.face_n * (self.eps * 4.0)
    }

    /// Light that arrives straight from the sky or a lamp and is sent on to the viewer.
    fn direct(&self, from: Vec3, draw: &mut Draw, face_n: Vec3, eval: impl Fn(Vec3) -> (Rgb, f64)) -> Rgb {
        let q = self.lamp_share();
        let (kind, u) = (draw.one(), draw.two());
        if kind < q {
            let pick = kind / q;
            let i = self.lamp_sums.partition_point(|&s| s <= pick).min(self.lamps.len() - 1);
            let lamp = &self.lamps[i];
            let t = &self.tris[lamp.tri];
            let r = u[0].sqrt();
            let p = t.p[0] * (1.0 - r) + t.p[1] * (r * (1.0 - u[1])) + t.p[2] * (r * u[1]);
            let way = p - from;
            let dist = way.len();
            let l = way / dist.fmax(1e-12);
            let c = l.dot(t.face_n).abs();
            if l.dot(face_n) <= 0.0 || c < 1e-6 || dist < self.eps {
                return [0.0; 3];
            }
            let chance = q * self.lamp_chance(i) / lamp.area * dist * dist / c;
            let (f, pdf) = eval(l);
            if f == [0.0; 3] {
                return f;
            }
            let glow = times(mul(f, lamp.glow), share(chance, pdf) / chance as f32);
            return mul(glow, self.clear(from, l, dist * (1.0 - 1e-6) - self.eps));
        }
        let l = self.sky.pick(u);
        if l.dot(face_n) <= 0.0 {
            return [0.0; 3];
        }
        let chance = (1.0 - q) * self.sky.pdf(l);
        let (f, pdf) = eval(l);
        if f == [0.0; 3] || chance <= 0.0 {
            return [0.0; 3];
        }
        mul(times(mul(f, self.sky.at(l)), share(chance, pdf) / chance as f32), self.clear(from, l, f64::INFINITY))
    }

    /// The brightness of the backdrop where the floor stands: 1 in the open, less in the model's
    /// shadow, more beside its lamps. Also one over the distance to the model on a random path.
    fn floor_shade(&self, p: Vec3, draw: &mut Draw) -> (Rgb, f64) {
        let from = p + Vec3::Z * (self.eps * 4.0);
        let q = self.lamp_share();
        let mut lost = [0.0; 3];
        // Only what the model takes away is summed up, so the open floor has no noise at all.
        // Shadows are what is seen of the light here, so look twice.
        for _ in 0..2 {
            let l = self.sky.pick(draw.two());
            let (chance, pdf) = (self.sky.pdf(l), l.z / PI);
            if l.z > 0.0 && chance > 0.0 {
                let c = times(self.sky.at(l), 0.5 * (l.z / PI) as f32 * share(chance, pdf) / chance as f32);
                let left = self.clear(from, l, f64::INFINITY);
                add(&mut lost, std::array::from_fn(|k| c[k] * (1.0 - left[k])));
            }
        }
        let u = draw.two();
        let (r, a) = (u[0].sqrt(), 2.0 * PI * u[1]);
        let d = Vec3::new(r * a.fcos(), r * a.fsin(), (1.0 - u[0]).fmax(1e-9).sqrt());
        let hit = self.cast(from, d, f64::INFINITY);
        if hit.is_some() {
            let open = times(self.sky.at(d), share(d.z / PI, self.sky.pdf(d)));
            // The sky seen past the model on this path is weighed by `share` as well.
            let got = self.follow(Ray { o: from, d, width: 0.0, spread: 0.1 }, draw, Before::Dull(d.z / PI), [0.0; 3], None);
            add(&mut lost, std::array::from_fn(|k| open[k] - got[k]));
        }
        if q > 0.0 {
            // Lamps only add.
            let lit = self.lamp_light(from, draw);
            add(&mut lost, lit.map(|v| -v));
        }
        (std::array::from_fn(|k| 1.0 - lost[k] / self.sky.floor_light[k].fmax(1e-6)), hit.map_or(0.0, |h| 1.0 / h.t.fmax(1e-12)))
    }

    /// Light of the model's lamps on a white floor at `from`.
    fn lamp_light(&self, from: Vec3, draw: &mut Draw) -> Rgb {
        let (pick, u) = (draw.one(), draw.two());
        let i = self.lamp_sums.partition_point(|&s| s <= pick).min(self.lamps.len() - 1);
        let lamp = &self.lamps[i];
        let t = &self.tris[lamp.tri];
        let r = u[0].sqrt();
        let p = t.p[0] * (1.0 - r) + t.p[1] * (r * (1.0 - u[1])) + t.p[2] * (r * u[1]);
        let way = p - from;
        let dist = way.len();
        let l = way / dist.fmax(1e-12);
        if l.z <= 0.0 || dist < self.eps {
            return [0.0; 3];
        }
        let c = l.dot(t.face_n).abs();
        let w = l.z / PI * c / (dist * dist) * lamp.area / self.lamp_chance(i);
        capped(mul(times(lamp.glow, w as f32), self.clear(from, l, dist * (1.0 - 1e-6) - self.eps)), BOUNCE_LIMIT)
    }

    /// Light that comes back along `ray`. `behind`: light of the backdrop.
    fn follow(&self, ray: Ray, draw: &mut Draw, before: Before, behind: Rgb, mut seen: Option<&mut Seen>) -> Rgb {
        let Ray { mut o, mut d, mut width, mut spread } = ray;
        let first = d;
        // `None`: straight from the camera, a mirror or glass, which no light sample can stand for.
        let mut pdf = if let Before::Dull(p) = before { Some(p) } else { None };
        let mut dull = pdf.is_some();
        let skip_lamps = dull;
        let mut direct_view = matches!(before, Before::Camera(_));
        let mut past = None;
        let mut left: Rgb = [1.0; 3];
        let mut out: Rgb = [0.0; 3];
        let (mut bounces, mut inside) = if let Before::Clear(n, a) = before { (n, a) } else { (0, None) };
        for step in 0..40 {
            let hit = self.cast(o, d, f64::INFINITY);
            let floor = if d.z < 0.0 && o.z > self.floor_z { (self.floor_z - o.z) / d.z } else { f64::INFINITY };
            let limit = if dull { BOUNCE_LIMIT } else { 60.0 };
            if hit.as_ref().is_none_or(|h| h.t > floor) {
                if floor.is_finite() {
                    let p = o + d * floor;
                    if direct_view {
                        let (shade, close) = self.floor_shade(p, draw);
                        add(&mut out, mul(left, mul(behind, shade)));
                        if let Some(s) = seen.as_deref_mut().filter(|s| s.depth == 0.0) {
                            *s = Seen { albedo: [1.0; 3], normal: [0.0, 0.0, 1.0], depth: floor as f32, line: 0.0, cover: (1.0 - lum(shade)).clamp(0.0, 1.0), open: true, close: (close * (width + spread * floor)).fmin(4.0) as f32, past: None };
                        }
                        return out;
                    }
                    // Deep in a path the floor is plain dull ground.
                    let from = p + Vec3::Z * (self.eps * 4.0);
                    left = mul(left, self.sky.floor);
                    let lit = self.direct(from, draw, Vec3::Z, |l| if l.z > 0.0 { ([(l.z / PI) as f32; 3], l.z / PI) } else { ([0.0; 3], 0.0) });
                    add(&mut out, capped(mul(left, lit), BOUNCE_LIMIT));
                    bounces += 1;
                    if bounces > 5 || !self.goes_on(&mut left, bounces, draw) {
                        return out;
                    }
                    let u = draw.two();
                    let (r, a) = (u[0].sqrt(), 2.0 * PI * u[1]);
                    d = Vec3::new(r * a.fcos(), r * a.fsin(), (1.0 - u[0]).fmax(1e-9).sqrt());
                    (o, pdf, dull) = (from, Some(d.z / PI), true);
                    (width, spread) = (width + floor * spread, spread.fmax(0.2));
                    continue;
                }
                let sky = if direct_view {
                    // Behind glass the backdrop shows, and the studio where the glass bends the view far.
                    let turn = smooth(0.94, 0.55, d.dot(first)) as f32;
                    lerp(behind, self.sky.at(d), turn)
                } else {
                    let w = pdf.map_or(1.0, |p| share(p, (1.0 - self.lamp_share()) * self.sky.pdf(d)));
                    times(self.sky.at(d), w)
                };
                add(&mut out, capped(mul(left, sky), limit));
                return out;
            }
            let h = hit.expect("a hit nearer than the floor");
            width += h.t * spread;
            if let Some(a) = inside {
                left = std::array::from_fn(|k| left[k] * (-a[k] * h.t as f32).fexp());
            }
            let t = &self.tris[h.tri as usize];
            let m = &self.mats[t.mat];
            let mut clear_part = 0.0;
            if !m.solid {
                let (alpha, trans, base) = self.openness(t, Self::bary(&h));
                let unseen = seen.as_deref().is_some_and(|s| s.depth == 0.0);
                if unseen && alpha > 0.0 && alpha < 1.0 && matches!(before, Before::Camera(true)) {
                    past = Some((1.0 - alpha, Ray { o: o + d * h.t, d, width, spread }));
                } else if alpha < 1.0 && draw.one() as f32 >= alpha {
                    o += d * h.t;
                    continue;
                }
                clear_part = trans;
                if trans > 0.0 && dull {
                    // Past a dull bounce glass is only a filter, as it is for shadows.
                    if (draw.one() as f32) < trans {
                        left = mul(left, self.pane(1.0, base, d.dot(t.face_n).abs(), m.ior));
                        o += d * h.t;
                        if step > 30 {
                            return out;
                        }
                        continue;
                    }
                    clear_part = 0.0;
                }
            }
            let s = self.surface(&h, d, o, width);
            let v = Vec3::new(-d.dot(s.t), -d.dot(s.b), -d.dot(s.n));
            if s.emit != [0.0; 3] && !(skip_lamps && bounces == 0) {
                let w = match pdf {
                    None => 1.0,
                    Some(p) => self.lamp_of.get(&(h.tri as usize)).map_or(1.0, |&i| {
                        let chance = self.lamp_share() * self.lamp_chance(i) / self.lamps[i].area * h.t * h.t / d.dot(t.face_n).abs().fmax(1e-6);
                        share(p, chance)
                    }),
                };
                add(&mut out, capped(mul(left, times(s.emit, w)), limit));
            }
            if let Some(q) = seen.as_deref_mut().filter(|q| q.depth == 0.0) {
                let shine = lerp(s.f0, s.base, s.metal);
                let albedo = if clear_part > 0.5 { [1.0; 3] } else { std::array::from_fn(|k| (s.base[k] * (1.0 - s.metal) + shine[k]).clamp(0.02, 1.0)) };
                *q = Seen { albedo, normal: s.n.to_f32_array(), depth: h.t as f32, line: self.line(t, &h, width), cover: 1.0, open: false, close: 0.0, past };
            }

            if clear_part > 0.0 && (draw.one() as f32) < clear_part {
                // Glass: mirror or go through, picked by how much light goes each way.
                let a = (s.rough as f64 * s.rough as f64).fmax(1e-4);
                let bump = if a > 2e-3 { pick_bump(v, a, a, draw.two()) } else { Vec3::Z };
                let c = v.dot(bump).clamp(0.0, 1.0);
                let outside = s.outside || m.sheet;
                let eta = if outside { m.ior } else { 1.0 / m.ior };
                let f = fresnel(c, eta);
                let world = |l: Vec3| (s.t * l.x + s.b * l.y + s.n * l.z).normalized();
                pdf = None;
                // Both sides of the first pane are followed. To pick one would leave a bright
                // window in the glass as a scatter of white dots.
                let both = bounces < 2 && f < 1.0;
                if both {
                    let l = bump * (2.0 * c) - v;
                    let share = times(left, f as f32);
                    if l.z > 0.0 && lum(share) > 1e-3 {
                        let ray = Ray { o: s.p + s.face_n * (self.eps * 4.0), d: world(l), width, spread: spread.fmax(a) };
                        add(&mut out, capped(mul(share, self.follow(ray, draw, Before::Clear(bounces + 1, inside), behind, None)), limit));
                    }
                    left = times(left, (1.0 - f) as f32);
                }
                if !both && draw.one() < f {
                    let l = bump * (2.0 * c) - v;
                    if l.z <= 0.0 {
                        return out;
                    }
                    d = world(l);
                    o = s.p + s.face_n * (self.eps * 4.0);
                    direct_view = false;
                } else {
                    left = std::array::from_fn(|k| left[k] * s.base[k].fmax(0.0).sqrt());
                    if m.sheet {
                        // A thin sheet does not bend light, a rough one spreads it.
                        let l = v * -1.0 + (bump - Vec3::Z) * 2.0;
                        d = world(Vec3::new(l.x, l.y, l.z.fmin(-1e-3)));
                    } else {
                        let k = 1.0 / eta;
                        let c2 = (1.0 - k * k * (1.0 - c * c)).fmax(0.0).sqrt();
                        d = world(bump * (k * c - c2) - v * k);
                        inside = s.outside.then_some(m.absorb);
                    }
                    o = s.p - s.face_n * (self.eps * 4.0);
                }
                spread = spread.fmax(a);
                bounces += 1;
                if bounces > 14 || bounces > 6 && !self.goes_on(&mut left, bounces, draw) {
                    return out;
                }
                continue;
            }

            let skin = Skin::new(&s, v.z);
            let from = self.leave(&s, &h);
            let local = |l: Vec3| Vec3::new(l.dot(s.t), l.dot(s.b), l.dot(s.n));
            let lit = self.direct(from, draw, s.face_n, |l| skin.eval(v, local(l)));
            add(&mut out, capped(mul(left, lit), if bounces == 0 || !dull { 60.0 } else { BOUNCE_LIMIT }));
            bounces += 1;
            if bounces > 6 {
                return out;
            }
            let (l, blurry) = skin.pick(v, draw.one(), draw.two());
            let (f, p) = skin.eval(v, l);
            d = (s.t * l.x + s.b * l.y + s.n * l.z).normalized();
            if p <= 0.0 || d.dot(s.face_n) <= 0.0 {
                return out;
            }
            left = mul(left, times(f, (1.0 / p) as f32));
            if !self.goes_on(&mut left, bounces, draw) {
                return out;
            }
            (o, pdf) = (from, Some(p));
            dull |= blurry;
            direct_view = false;
            spread = spread.fmax(if blurry { 0.2 } else { skin.ay * 0.5 });
        }
        out
    }

    /// End paths that carry little light, by chance; the rest carry more to make up for it.
    fn goes_on(&self, left: &mut Rgb, bounces: usize, draw: &mut Draw) -> bool {
        let m = left[0].fmax(left[1]).fmax(left[2]);
        if m <= 1e-4 || !m.is_finite() {
            return false;
        }
        if bounces < 3 {
            return true;
        }
        let keep = m.clamp(0.05, 0.95);
        if draw.one() as f32 >= keep {
            return false;
        }
        *left = times(*left, 1.0 / keep);
        true
    }

    /// How much of a pixel `width` wide a mesh line covers at this hit.
    fn line(&self, t: &Tri, h: &Hit, width: f64) -> f32 {
        if self.style.wire == Wire::None {
            return 0.0;
        }
        let b = [1.0 - h.u - h.v, h.u, h.v];
        let twice = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).len();
        let mut near = f64::INFINITY;
        for k in 0..3 {
            if t.sides >> k & 1 != 0 {
                let side = (t.p[(k + 1) % 3] - t.p[k]).len();
                near = near.fmin(b[(k + 2) % 3] * twice / side.fmax(1e-300));
            }
        }
        f32::from(u8::from(near < width * 0.55))
    }
}

// ---------------------------------------------------------------- the picture

/// Photos of the named `views` side by side in one `size` x `size` picture.
pub(super) fn named(mesh: &PolyMesh, size: usize, views: &[ViewSpec<'_>], photo: &Photo, style: &ViewStyle) -> Result<Vec<u8>, String> {
    let mut fb = Framebuffer { w: size, h: size, rgb: vec![0; size * size * 3], zbuf: Vec::new(), frags: Vec::new() };
    for (label, cam, vp) in views {
        let (w, h) = ((vp.2 - vp.0) as usize, (vp.3 - vp.1) as usize);
        let pad = if views.len() > 1 { 22f64.fmin(h as f64 * 0.12) } else { 0.0 };
        let cam = OrthoCam { ..*cam };
        let shot = if cam.fwd.x != 0.0 && cam.fwd.y != 0.0 {
            Shot::around(cam, &mesh.verts, w, h, pad)
        } else {
            // The straight views stay free of perspective, to be compared with a drawing.
            let (u0, u1, v0, v1, _, _) = project_view_bounds(&mesh.verts, &cam);
            let scale = (0.86 * w as f64 / (u1 - u0).fmax(1e-9)).fmin(0.86 * (h as f64 - pad) / (v1 - v0).fmax(1e-9));
            let off = [w as f64 * 0.5 - (u0 + u1) * 0.5 * scale, (h as f64 + pad) * 0.5 + (v0 + v1) * 0.5 * scale];
            Shot::Flat { cam, off, scale: [scale; 2] }
        };
        let pic = take(mesh, &shot, [w, h], photo, style, false, false)?;
        for (y, row) in pic.chunks_exact(w * 4).enumerate() {
            for (x, p) in row.chunks_exact(4).enumerate() {
                fb.set_px(vp.0 + x as i32, vp.1 + y as i32, p[0], p[1], p[2]);
            }
        }
        if views.len() > 1 {
            let ink = if photo.light == Light::Dark { [190, 196, 208] } else { [70, 82, 102] };
            fb.draw_text(vp.0 + 8, vp.1 + 8, label, 2, ink);
        }
    }
    Ok(fb.rgb)
}

/// A photo with a measured or an eye camera: width, height and RGBA (opaque unless asked).
pub(super) fn measured(mesh: &PolyMesh, spec: &MeasuredSpec, photo: &Photo, unit: crate::units::Unit) -> Result<(usize, usize, Vec<u8>), String> {
    let (shot, w, h, room) = if let Some(c) = &spec.eye {
        c.validate()?;
        let fwd = (c.look - c.eye).normalized();
        let right = if fwd.cross(Vec3::Z).len_sq() > 1e-12 { fwd.cross(Vec3::Z).normalized() } else { Vec3::X };
        let half = (c.fov_deg.to_radians() * 0.5).ftan();
        // The opening of a lens on a full-frame camera, whose picture is 24 mm high.
        let lens = c.fstop.map_or(0.0, |f| 0.012 / half / (2.0 * f) / unit.meters_per_unit());
        let b = mesh.aabb();
        let e = c.eye;
        let inside = e.x > b.min.x && e.x < b.max.x && e.y > b.min.y && e.y < b.max.y && e.z > b.min.z && e.z < b.max.z;
        let cam = OrthoCam { right, up: right.cross(fwd).normalized(), fwd };
        (Shot::Eye { cam, at: c.eye, focal: c.height as f64 * 0.5 / half, lens, focus: (c.look - c.eye).len() }, c.width, c.height, inside)
    } else {
        let c = &spec.camera;
        c.validate()?;
        (Shot::Flat { cam: OrthoCam { right: c.right, up: c.up, fwd: c.forward() }, off: c.origin_px, scale: c.px_per_unit }, c.width, c.height, false)
    };
    let mut pic = take(mesh, &shot, [w, h], photo, &spec.style, room, spec.transparent)?;
    if !spec.transparent {
        pic.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    }
    Ok((w, h, pic))
}

/// The model's part of a pixel, or the backdrop's.
#[derive(Clone, Copy, Default)]
struct Half {
    rgb: Rgb,
    /// Mean and mean square of the brightness, then the spread of the mean.
    mean: f64,
    sq: f64,
    var: f32,
    /// How much of the pixel's samples landed here, then their share.
    share: f32,
    /// How many samples landed here at all.
    hits: f64,
    seen: Seen,
}

impl Half {
    /// Count one sample, of which `w` landed here with light `c`.
    fn add(&mut self, c: Rgb, seen: &Seen, w: f32) {
        add(&mut self.rgb, times(c, w));
        let l = (lum(c) / lum(seen.albedo).fmax(0.02)) as f64;
        self.mean += l * w as f64;
        self.sq += l * l * w as f64;
        self.share += w;
        self.hits += 1.0;
        let s = &mut self.seen;
        add(&mut s.albedo, times(seen.albedo, w));
        add(&mut s.normal, times(seen.normal, w));
        s.depth += seen.depth.fmin(1e30) * w;
        s.close += seen.close * w;
    }

    /// From sums to means over the samples that landed here.
    fn settle(&mut self, samples: usize) {
        let (n, hits) = (self.share as f64, self.hits);
        if n == 0.0 {
            return;
        }
        let k = 1.0 / self.share;
        self.rgb = times(self.rgb, k);
        self.seen = Seen { albedo: times(self.seen.albedo, k), normal: times(self.seen.normal, k), depth: self.seen.depth * k, close: self.seen.close * k, ..self.seen };
        let mean = self.mean / n;
        self.var = if hits > 1.0 { ((self.sq / n - mean * mean).fmax(0.0) / (hits - 1.0)) as f32 } else { 1.0 };
        self.share /= samples as f32;
    }

    fn spot(&mut self) -> polish::Spot<'_> {
        polish::Spot { rgb: &mut self.rgb, var: self.var, albedo: self.seen.albedo, normal: self.seen.normal, depth: self.seen.depth, share: self.share, close: self.seen.close }
    }
}

/// A pixel in two layers, so that an outline stays clean: the noise filter never mixes the model
/// with what lies behind it.
#[derive(Clone, Copy, Default)]
struct Pixel {
    model: Half,
    back: Half,
    line: f32,
    cover: f32,
}

impl Pixel {
    fn rgb(&self) -> Rgb {
        let (m, b) = (&self.model, &self.back);
        std::array::from_fn(|k| m.rgb[k] * m.share + b.rgb[k] * b.share)
    }
}

/// Take a photo of `mesh` in `w` x `h` pixels: RGBA over the backdrop, where alpha tells how much
/// the model and its shadow cover. `room`: the camera stands within the bounds of the model, perhaps in a room. `clear`: leave the
/// backdrop out, so the picture can be laid over another.
fn take(mesh: &PolyMesh, shot: &Shot, [w, h]: [usize; 2], photo: &Photo, style: &ViewStyle, room: bool, clear: bool) -> Result<Vec<u8>, String> {
    let sky = Sky::new(photo.light, shot.cam());
    let backdrop = sky.backdrop;
    let scene = Scene::new(mesh, style, sky, true);
    if scene.tris.is_empty() {
        return Err("cannot take a photo of an empty mesh".into());
    }
    let samples = photo.samples.clamp(1, MAX_SAMPLES);
    let bounds = mesh.aabb();
    let size = bounds.size().len();
    // A room has a ceiling: outdoors, among trees on their ground, one sees the sky above.
    let room = room && match shot {
        Shot::Eye { at, .. } => {
            let up = |x: f64, y: f64| scene.cast(*at, Vec3::new(x, y, 1.0).normalized(), f64::INFINITY).is_some();
            [(0.0, 0.0), (0.9, 0.1), (-0.9, -0.1), (0.1, -0.9), (-0.1, 0.9), (0.4, 0.5), (-0.4, 0.5), (0.4, -0.5), (-0.4, -0.5)].iter().filter(|(x, y)| up(*x, *y)).count() >= 7
        }
        Shot::Flat { .. } => false,
    };
    let fwd = shot.cam().fwd;
    // Parallel rays start before the model.
    let far = [bounds.min, bounds.max].iter().map(|p| p.dot(fwd)).fold(f64::INFINITY, |a, b| a.fmin(b)) - size * 2.0;
    let behind = |y: usize| { let t = (y as f32 + 0.5) / h as f32; before_curve(std::array::from_fn(|k| backdrop[0][k] + (backdrop[1][k] - backdrop[0][k]) * t)) };
    let rows = crate::par::runs(h, 4, |rows| {
        let mut out = Vec::with_capacity(rows.len() * w);
        for y in rows {
            let behind = behind(y);
            for x in 0..w {
                let seed = mix_bits((y as u32).wrapping_mul(0x1f12_3bb5) ^ mix_bits(x as u32 ^ 0x2545_f491));
                let mut px = Pixel::default();
                for index in 0..samples as u32 {
                    let mut draw = Draw { seed, index, dim: 0 };
                    // A pixel is a soft spot a little wider than itself (tent filter).
                    let j = draw.two().map(|u| if u < 0.5 { (2.0 * u).sqrt() - 1.0 } else { 1.0 - (2.0 - 2.0 * u).sqrt() });
                    let lens = draw.two();
                    let (o, d, width, spread) = shot.ray([w, h], x as f64 + 0.5 + j[0] * 0.75, y as f64 + 0.5 + j[1] * 0.75, lens, far);
                    let (mut ray, mut left) = (Ray { o, d, width, spread }, 1.0);
                    // Light, guide and share of the model in this sample, see-through layers and all.
                    let (mut light, mut guide, mut part) = ([0.0; 3], Seen::default(), 0.0);
                    for layer in 0..=VEILS {
                        let mut seen = Seen::default();
                        let c = capped(scene.follow(ray, &mut draw, Before::Camera(layer < VEILS), behind, Some(&mut seen)), 24.0);
                        if seen.depth == 0.0 {
                            seen = Seen { albedo: [1.0; 3], depth: 1e30, open: true, ..seen };
                        }
                        let past = seen.past.take();
                        let w = past.map_or(left, |(p, _)| left * (1.0 - p));
                        px.line += seen.line * w / samples as f32;
                        px.cover += seen.cover * w / samples as f32;
                        if seen.open {
                            px.back.add(c, &seen, w);
                        } else if part == 0.0 {
                            (light, guide, part) = (c, seen, w);
                        } else {
                            part += w;
                            seen.depth += (ray.o - o).len() as f32;
                            light = lerp(light, c, w / part);
                            guide.mix(&seen, w / part);
                        }
                        let Some((p, on)) = past else { break };
                        left *= p;
                        ray = on;
                    }
                    if part > 0.0 {
                        px.model.add(light, &guide, part);
                    }
                }
                px.model.settle(samples);
                px.back.settle(samples);
                out.push(px);
            }
        }
        out
    });
    let mut pixels: Vec<Pixel> = rows.into_iter().flatten().collect();
    polish::clean(&mut pixels.iter_mut().map(|p| p.model.spot()).collect::<Vec<_>>(), w);
    polish::clean(&mut pixels.iter_mut().map(|p| p.back.spot()).collect::<Vec<_>>(), w);

    let mut gain = 2f64.fpowf(photo.exposure) as f32;
    if room {
        // Indoors the lamps decide how bright it is, so expose for the picture, as a camera does.
        let mut logs: Vec<f32> = pixels.iter().map(|p| lum(p.rgb()).fmax(1e-6)).collect();
        logs.sort_unstable_by(f32::total_cmp);
        let mid = logs[logs.len() / 2].fmax(logs[logs.len() * 9 / 10] * 0.2);
        gain *= (0.22 / mid).clamp(0.25, 64.0);
    }
    let ink = 0.10f32;
    let mut pic = Vec::with_capacity(w * h * 4);
    for (i, p) in pixels.iter().enumerate() {
        let (mut light, mut cover) = (p.rgb(), p.cover);
        if clear {
            let back = behind(i / w);
            // Beside the model there is only its shadow: read it off the cleaned picture.
            cover = p.model.share + p.back.share * (1.0 - lum(p.back.rgb) / lum(back)).clamp(0.0, 1.0);
            light = std::array::from_fn(|k| ((light[k] - back[k] * (1.0 - cover)) / cover.fmax(1e-3)).fmax(0.0));
        }
        let c = neutral(times(light, gain)).map(display);
        let line = p.line * 0.8;
        pic.extend(c.map(|v| ((v + (ink - v) * line) * 255.0 + 0.5).clamp(0.0, 255.0) as u8));
        pic.push((cover * 255.0 + 0.5).clamp(0.0, 255.0) as u8);
    }
    Ok(pic)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam() -> OrthoCam {
        OrthoCam::from_dir(Vec3::new(-1.0, 1.0, -0.78), Vec3::Z)
    }

    #[test]
    fn numbers_are_spread_evenly() {
        // Any power of two of the first points falls evenly into the halves and quarters.
        for dim in [0, 7] {
            let mut n = [0; 4];
            for index in 0..64 {
                let [a, b] = Draw { seed: 99, index, dim }.two();
                assert!((0.0..1.0).contains(&a) && (0.0..1.0).contains(&b));
                n[usize::from(a >= 0.5) + 2 * usize::from(b >= 0.5)] += 1;
            }
            assert_eq!(n, [16; 4]);
        }
    }

    #[test]
    fn sky_samples_match_their_chance() {
        for light in [Light::Studio, Light::Sun, Light::Dark, Light::Overcast] {
            let sky = Sky::new(light, &cam());
            // The mean of light over chance is the light on a floor, whichever way it is summed.
            let mut sum = [0.0f64; 3];
            let n = 20_000;
            for index in 0..n {
                let l = sky.pick(Draw { seed: 5, index, dim: 0 }.two());
                assert!((l.len() - 1.0).abs() < 1e-9 && l.z >= 0.0);
                let c = sky.at(l);
                (0..3).for_each(|k| sum[k] += c[k] as f64 * l.z / PI / sky.pdf(l) / n as f64);
            }
            for k in 0..3 {
                let want = sky.floor_light[k] as f64;
                assert!((sum[k] - want).abs() < 0.02 * want, "{light:?}: {sum:?} {:?}", sky.floor_light);
            }
        }
    }

    fn surface(base: Rgb, metal: f32, rough: f32) -> Surface {
        Surface {
            p: Vec3::ZERO,
            face_n: Vec3::Z,
            n: Vec3::Z,
            t: Vec3::X,
            b: Vec3::Y,
            outside: true,
            base,
            metal,
            rough,
            f0: [0.04; 3],
            coat: 0.0,
            coat_rough: 0.0,
            sheen: [0.0; 3],
            sheen_rough: 0.0,
            stretch: 0.0,
            film: 0.0,
            film_ior: 1.3,
            film_nm: 400.0,
            emit: [0.0; 3],
        }
    }

    /// Share of white light from everywhere that `s` sends to `v`, and the sum of the chances.
    fn furnace(s: &Surface, nv: f64) -> (f64, f64) {
        let v = Vec3::new((1.0 - nv * nv).sqrt(), 0.0, nv);
        let skin = Skin::new(s, nv);
        let n = 30_000;
        let (mut sum, mut whole) = (0.0, 0.0);
        for index in 0..n {
            let mut d = Draw { seed: 3, index, dim: 0 };
            let (l, _) = skin.pick(v, d.one(), d.two());
            let (f, p) = skin.eval(v, l);
            if p > 0.0 {
                sum += lum(f) as f64 / p / n as f64;
            }
            // Even directions over the half sphere.
            let u = d.two();
            let r = (1.0 - u[0] * u[0]).sqrt();
            let l = Vec3::new(r * (2.0 * PI * u[1]).fcos(), r * (2.0 * PI * u[1]).fsin(), u[0]);
            whole += skin.eval(v, l).1 * 2.0 * PI / n as f64;
        }
        (sum, whole)
    }

    #[test]
    fn surfaces_neither_make_nor_lose_much_light() {
        for nv in [0.25, 0.6, 1.0] {
            for rough in [0.3, 0.6, 1.0] {
                for metal in [0.0, 1.0] {
                    let mut s = surface([1.0; 3], metal, rough);
                    let (white, whole) = furnace(&s, nv);
                    assert!((0.85..1.06).contains(&white), "nv={nv} rough={rough} metal={metal}: {white}");
                    assert!(whole < 1.03, "chances add up to {whole}");
                    s.coat = 1.0;
                    s.coat_rough = 0.2;
                    let (white, _) = furnace(&s, nv);
                    assert!((0.80..1.08).contains(&white), "coated nv={nv} rough={rough} metal={metal}: {white}");
                }
            }
            let mut cloth = surface([0.0; 3], 0.0, 1.0);
            cloth.f0 = [0.0; 3];
            cloth.sheen = [1.0; 3];
            cloth.sheen_rough = 0.5;
            assert!(furnace(&cloth, nv).0 < 1.05);
        }
    }

    #[test]
    fn glass_mirrors_all_light_past_the_critical_angle() {
        assert!((fresnel(1.0, 1.5) - 0.04).abs() < 1e-9 && (fresnel(1.0, 1.0 / 1.5) - 0.04).abs() < 1e-9);
        assert_eq!(fresnel(0.5, 1.0 / 1.5), 1.0);
        assert!(fresnel(1e-4, 1.5) > 0.99);
    }

    #[test]
    fn a_film_colours_the_reflection_and_no_film_does_not() {
        let c = film([0.04; 3], 0.8, 1.33, 380.0);
        let spread = c[0].fmax(c[1]).fmax(c[2]) - c[0].fmin(c[1]).fmin(c[2]);
        assert!(spread > 0.02, "{c:?}");
        assert!(film([0.04; 3], 0.8, 1.33, 0.0).iter().all(|v| (v - 0.04).abs() < 0.01));
    }

    #[test]
    fn the_curve_keeps_colours_and_can_be_undone() {
        for c in [[0.93, 0.935, 0.945], [0.5, 0.5, 0.5], [0.13, 0.135, 0.15]] {
            let back = neutral(before_curve(c)).map(display);
            for k in 0..3 {
                assert!((back[k] - c[k]).abs() < 0.02, "{c:?} -> {back:?}");
            }
        }
        assert!(neutral([50.0, 40.0, 30.0]).iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn a_photo_shows_the_model_its_colour_and_its_shadow() {
        let mut m = crate::primitives::make_box(1.0, 1.0, 1.0, 1);
        m.materials = vec![crate::mesh::Material { color: [0.8, 0.1, 0.1, 1.0], roughness: 0.6, ..Default::default() }];
        let (w, h) = (96, 96);
        let shot = Shot::around(cam(), &m.verts, w, h, 0.0);
        let photo = Photo { samples: 16, ..Default::default() };
        let pic = take(&m, &shot, [w, h], &photo, &ViewStyle::default(), false, false).unwrap();
        let at = |x: usize, y: usize| { let i = (y * w + x) * 4; [pic[i], pic[i + 1], pic[i + 2]].map(i32::from) };
        let mid = at(48, 48);
        assert!(mid[0] > mid[1] + 60, "red cube: {mid:?}");
        assert!(at(2, 2).iter().all(|&v| v > 220), "bright backdrop: {:?}", at(2, 2));
        let alpha = |i: usize| pic[i * 4 + 3];
        assert!(alpha(2 * w + 2) == 0 && alpha(48 * w + 48) == 255);
        // Somewhere beside the cube the floor is darker than the backdrop.
        let dark = (0..w * h).filter(|&i| alpha(i) > 40 && alpha(i) < 230 && pic[i * 4 + 1] < 190).count();
        assert!(dark > 30, "{dark} pixels in shadow");
        // The same picture again, to the last bit.
        assert!(take(&m, &shot, [w, h], &photo, &ViewStyle::default(), false, false).unwrap() == pic);
    }

    #[test]
    fn only_a_ceiling_makes_a_room() {
        // Ground and a tall post: the camera stands within the bounds, but under the open sky.
        let slab = |x: f64, y: f64, z: f64, up: f64| { let mut m = crate::primitives::make_box(x, y, z, 1); m.translate(Vec3::new(0.0, 0.0, up)); m };
        let mut yard = slab(20.0, 20.0, 0.1, -0.05);
        yard.append_mesh(&slab(0.2, 0.2, 4.0, 2.0));
        let mut hall = yard.clone();
        hall.append_mesh(&slab(20.0, 20.0, 0.1, 4.05));
        let shot = Shot::Eye { cam: cam(), at: Vec3::new(3.0, -3.0, 1.6), focal: 40.0, lens: 0.0, focus: 4.0 };
        let photo = Photo { samples: 4, light: Light::Sun, ..Default::default() };
        let pic = |m: &PolyMesh, room: bool| take(m, &shot, [48, 32], &photo, &ViewStyle::default(), room, false).unwrap();
        assert!(pic(&yard, true) == pic(&yard, false), "outdoors it is the same photo");
        assert!(pic(&hall, true) != pic(&hall, false), "under a ceiling it is not");
    }

    #[test]
    fn a_see_through_pane_has_no_grain() {
        let mut m = crate::primitives::make_box(1.0, 0.02, 1.0, 1);
        m.materials = vec![crate::mesh::Material { color: [0.16, 0.24, 0.27, 0.34], roughness: 0.04, ..Default::default() }];
        let (w, h) = (96, 96);
        let shot = Shot::around(cam(), &m.verts, w, h, 0.0);
        let photo = Photo { samples: 8, ..Default::default() };
        let pic = take(&m, &shot, [w, h], &photo, &ViewStyle::default(), false, true).unwrap();
        let at = |x: usize, y: usize, k: usize| f64::from(pic[(y * w + x) * 4 + k]);
        // Two sides of glass, each lets 66 % by, so the pane covers 56 % of what is behind it. How
        // much must not hang on chance, or every pixel of the pane has another brightness.
        for k in [1, 3] {
            let all: Vec<f64> = (40..56).flat_map(|y| (40..56).map(move |x| (x, y))).map(|(x, y)| at(x, y, k)).collect();
            let mean = all.iter().sum::<f64>() / all.len() as f64;
            let off = (all.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / all.len() as f64).sqrt();
            assert!(off < 3.0, "channel {k}: {off:.1} levels of grain around {mean:.0}");
            assert!(k == 1 || (mean / 255.0 - 0.564).abs() < 0.03, "cover {:.3}", mean / 255.0);
        }
    }
}
