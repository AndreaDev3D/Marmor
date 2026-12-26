//! Paint layers of a [`crate::mesh::Material`]: an ordered stack that starts from the material's
//! own values and textures and lays masked colour, metal, roughness, emission and height on top.
//!
//! A layer's mask is evaluated at a surface point from its position, normal, distance to sharp
//! edges and occlusion, so painting needs no UVs. [`crate::bake`] turns a stack into textures.
//!
//! Patterns, decals and strokes stick to the surface: each layer names a *paint space*, a stored
//! copy of the corner positions at the moment it was painted ([`ensure_space`]), which every later
//! operation carries along. Moving, bending or cutting a painted part keeps the paint in place.

use crate::attributes::{self as at, AttrType, Domain, Role};
use crate::fmath::Fmath;
use crate::geomask::EdgeField;
use crate::math::{Aabb, Vec3};
use crate::mesh::{Material, PolyMesh};
use crate::noise::{fbm_between, perlin3_tiled, voronoi_tiled, Period, VoronoiFeature};
use crate::texture::Texture;
use std::sync::Arc;

/// Paint spaces one part may hold.
pub const MAX_SPACES: usize = 8;
/// Layers one material may hold.
pub const MAX_LAYERS: usize = 64;

/// The ordered layers of one material, bottom first.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Paint {
    pub layers: Vec<Layer>,
}

/// One paint layer. `None` leaves that channel as it is below.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// Shown in reports; weathering layers of one effect share it (`"wear"`, `"dirt"`, ...).
    pub name: String,
    /// Paint space of the layer's patterns, decals and strokes.
    pub space: u8,
    /// Masks, multiplied together (none: everywhere).
    pub masks: Vec<Mask>,
    pub opacity: f32,
    /// Linear RGB.
    pub color: Option<[f32; 3]>,
    /// Colour (and opacity) from an image instead.
    pub image: Option<(Arc<Texture>, Mapping, f64)>,
    pub metallic: Option<f32>,
    pub roughness: Option<f32>,
    /// Linear RGB, already multiplied by its strength.
    pub emissive: Option<[f32; 3]>,
    /// Raises (or with a negative value lowers) the surface, in model units.
    pub height: f64,
    /// Wear and dirt: a decal added later with `weathered=true` goes below these.
    pub weathering: bool,
    /// Made by a preset: a later explicit op of the same effect replaces it.
    pub preset: bool,
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            name: "paint".into(),
            space: 0,
            masks: Vec::new(),
            opacity: 1.0,
            color: None,
            image: None,
            metallic: None,
            roughness: None,
            emissive: None,
            height: 0.0,
            weathering: false,
            preset: false,
        }
    }
}

/// How a 2D pattern or image is laid on the surface. Sizes are in model units, except `Uv`, where
/// they are in UV units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mapping {
    /// Three axis projections blended by the normal.
    Triplanar,
    /// The projection along the axis the normal is closest to.
    Box,
    /// Around the part's vertical axis.
    Cylindrical,
    /// Triplanar in world coordinates: spans an assembly and stays put when the part moves.
    World,
    /// The part's own UV map.
    Uv,
}

impl Mapping {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "triplanar" | "object" => Ok(Self::Triplanar),
            "box" | "cube" => Ok(Self::Box),
            "cylindrical" | "cylinder" => Ok(Self::Cylindrical),
            "world" => Ok(Self::World),
            "uv" => Ok(Self::Uv),
            o => Err(format!("unknown mapping '{o}' (use \"triplanar\", \"box\", \"cylindrical\", \"world\" or \"uv\")")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternKind {
    Stripes,
    Checker,
    Grid,
    Dots,
    Bricks,
    Hex,
    Weave,
    Planks,
    TreadPlate,
}

pub const PATTERN_NAMES: [&str; 9] = ["stripes", "checker", "grid", "dots", "bricks", "hex", "weave", "planks", "tread"];

impl PatternKind {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "stripes" => Self::Stripes,
            "checker" | "checkerboard" => Self::Checker,
            "grid" => Self::Grid,
            "dots" => Self::Dots,
            "bricks" | "brick" => Self::Bricks,
            "hex" | "honeycomb" => Self::Hex,
            "weave" => Self::Weave,
            "planks" => Self::Planks,
            "tread" | "tread_plate" => Self::TreadPlate,
            o => return Err(format!("unknown pattern '{o}' (use {})", PATTERN_NAMES.join(", "))),
        })
    }
}

/// Noise shapes for [`Mask::Noise`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoiseKind {
    Fbm,
    /// Thin veins where the noise crosses its middle.
    Ridged,
    /// Voronoi cells, each a flat random value.
    Cells,
    /// Borders between Voronoi cells.
    Cracks,
}

/// Where a layer shows, 0..1.
#[derive(Debug, Clone, PartialEq)]
pub enum Mask {
    /// `smoothstep(lo, hi, noise)`; `lo > hi` inverts. `grain`: a direction along which the features
    /// are that many times longer (wood fibres along a branch).
    Noise { kind: NoiseKind, scale: f64, stretch: [f64; 3], grain: Option<(Vec3, f64)>, octaves: u8, lo: f64, hi: f64, world: bool, seed: u64 },
    /// A repeating 2D pattern of period `scale`, turned by `angle` degrees; `width` is its filled share.
    Pattern { kind: PatternKind, scale: f64, angle: f64, width: f64, mapping: Mapping },
    /// Chips along outward (convex) edges, at most `width` wide.
    EdgeWear { width: f64, amount: f64, irregularity: f64, seed: u64 },
    /// Inward (concave) edges and occluded areas within `radius`, plus the lowest part of the item.
    Dirt { radius: f64, amount: f64, cavities: f64, bottom: f64, seed: u64 },
    /// Settles on surfaces facing `up`.
    Dust { up: Vec3, amount: f64, scale: f64, seed: u64 },
    /// Halos of `radius` around points, running `length` along `dir`.
    Streaks { sources: Vec<(Vec3, f64)>, dir: Vec3, length: f64, amount: f64, seed: u64 },
    /// Straight fine scratches: `density` per area of 10 x 10 lengths.
    Scratches { density: f64, length: f64, width: f64, seed: u64 },
    /// A placed image; its alpha is the mask and its colour replaces the layer's.
    Decal(Decal),
    /// Brush strokes: poly paths with a radius per point, see [`Mask::stroke`].
    Stroke { pieces: Vec<StrokePiece>, falloff: f64 },
    /// 0 at `from` to 1 at `to`, measured along `dir` as fractions of the item's extent.
    Gradient { dir: Vec3, from: f64, to: f64 },
    /// Facing `dir`: smoothstep of the cosine between `lo` and `hi`.
    Facing { dir: Vec3, lo: f64, hi: f64 },
    /// Occlusion (1 = fully occluded), from `lo` to `hi`.
    Occlusion { lo: f64, hi: f64 },
    /// The relief of a sculpted surface: where it lies below (`below`) or stands above its own
    /// average over `reach`, from `lo` to `hi` as fractions of `reach`.
    Relief { reach: f64, below: bool, lo: f64, hi: f64 },
    /// Everything the inner mask leaves out.
    Not(Box<Mask>),
}

/// A short stretch of a brush stroke with the box that holds all it can cover, so that a texel far
/// from it is done with one comparison.
#[derive(Debug, Clone, PartialEq)]
pub struct StrokePiece {
    points: Vec<(Vec3, f64)>,
    lo: Vec3,
    hi: Vec3,
}

/// A flat image placed on the surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Decal {
    pub image: Arc<Texture>,
    pub center: Vec3,
    /// Unit axes of the image (right, up) and the outward direction.
    pub x: Vec3,
    pub y: Vec3,
    pub n: Vec3,
    pub size: [f64; 2],
    /// Reach in front of and behind the image plane.
    pub depth: f64,
    /// Share of the decal worn away by noise.
    pub wear: f64,
    pub seed: u64,
}

fn hash_u64(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// A repeatable value in `0..1` for a lattice cell.
pub(crate) fn cell_rand(x: i64, y: i64, k: u64, seed: u64) -> f64 {
    let h = hash_u64((x as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ hash_u64((y as u64).wrapping_add(k.wrapping_mul(0x5851_f42d_4c95_7f2d)) ^ seed));
    (h >> 11) as f64 / (1u64 << 53) as f64
}

pub(crate) fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    if a == b {
        return if x >= a { 1.0 } else { 0.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `voronoi`/`fbm` reach about 0.25..0.75; stretch the useful range to 0..1.
fn spread(v: f64) -> f64 {
    (0.5 + (v - 0.5) * 1.9).clamp(0.0, 1.0)
}

/// The value before [`spread`].
fn unspread(v: f64) -> f64 {
    0.5 + (v - 0.5) / 1.9
}

/// The whole part of `log2(v)` for `v >= 1`.
fn log2_floor(v: f64) -> usize {
    ((v.to_bits() >> 52) & 0x7ff).saturating_sub(1023) as usize
}

/// `spread(fbm)`, see [`Site::fbm`].
fn fbm_spread(q: Vec3, octaves: usize, roughness: f64, seed: u64, period: Period, lo: f64, hi: f64) -> f64 {
    // Below 0 and above 1 lies nothing to tell apart, but the ends themselves count.
    let lo = if lo >= 0.0 { unspread(lo) } else { f64::NEG_INFINITY };
    let hi = if hi <= 1.0 { unspread(hi) } else { f64::INFINITY };
    spread(fbm_between(q, octaves, roughness, seed, period, lo, hi))
}

/// What a mask sees at one surface point.
pub struct Site<'a> {
    /// Current position and unit normal.
    pub p: Vec3,
    pub n: Vec3,
    /// Position and normal in the layer's paint space.
    pub rest: Vec3,
    pub rest_n: Vec3,
    pub uv: [f32; 2],
    pub item: u32,
    /// Bounds of the item (current positions).
    pub bounds: &'a Aabb,
    pub edges: &'a EdgeField,
    /// 0 = open, 1 = fully occluded.
    pub occlusion: f64,
    /// Size of one sample on the surface: masks blur over it instead of aliasing.
    pub foot: f64,
    /// Length after which the paint repeats along x, y and z, for textures that tile (0: never).
    pub tile: [f64; 3],
    pub relief: Relief<'a>,
}

/// How far the surface stands above its own average round a site, for each reach that the item's
/// paint asks for.
#[derive(Clone, Copy)]
pub struct Relief<'a> {
    pub reaches: &'a [f64],
    /// The triangle's corner values, one entry a reach.
    pub at: &'a [[f32; 3]],
    /// Where in the triangle the site is.
    pub b: [f64; 3],
}

impl Relief<'_> {
    fn get(&self, reach: f64) -> f64 {
        let k = self.reaches.iter().position(|r| *r == reach);
        k.and_then(|k| self.at.get(k)).map_or(0.0, |v| (0..3).map(|c| v[c] as f64 * self.b[c]).sum())
    }
}

/// `size` changed as little as possible so that a whole number of them (times `unit`) fits in
/// `tile`, and that number.
fn fitted(size: f64, tile: f64, unit: f64) -> (f64, i64) {
    if tile <= 0.0 {
        return (size, 0);
    }
    let n = (tile / (size * unit)).round().clamp(1.0, 1e6);
    (tile / (n * unit), n as i64)
}

fn dominant(n: Vec3) -> usize {
    let a = [n.x.abs(), n.y.abs(), n.z.abs()];
    if a[2] >= a[0] && a[2] >= a[1] {
        2
    } else if a[0] >= a[1] {
        0
    } else {
        1
    }
}

/// Coordinates on the plane across `axis`, upright: Z is up on the sides, Y is up on top.
fn plane(p: Vec3, axis: usize) -> [f64; 2] {
    match axis {
        0 => [p.y, p.z],
        1 => [p.x, p.z],
        _ => [p.x, p.y],
    }
}

impl Site<'_> {
    /// `p` in noise cells of `size`, and the repeat in cells.
    fn cells(&self, p: Vec3, size: [f64; 3]) -> (Vec3, Period) {
        if self.tile == [0.0; 3] {
            return (Vec3::new(p.x / size[0], p.y / size[1], p.z / size[2]), [0; 3]);
        }
        let [x, y, z] = std::array::from_fn(|k| fitted(size[k], self.tile[k], 1.0));
        (Vec3::new(p.x / x.0, p.y / y.0, p.z / z.0), [x.1, y.1, z.1])
    }

    /// Fractal noise of the paint space with features of `size`, [`spread`] over 0..1. Up to `lo` and
    /// from `hi` on the caller does not care by how much.
    fn fbm(&self, size: f64, octaves: usize, roughness: f64, seed: u64, lo: f64, hi: f64) -> f64 {
        let (q, period) = if self.tile == [0.0; 3] { (self.rest / size, [0; 3]) } else { self.cells(self.rest, [size; 3]) };
        fbm_spread(q, octaves, roughness, seed, period, lo, hi)
    }

    /// Repeat lengths along the two coordinates [`plane`] gives across `axis`.
    fn plane_tile(&self, axis: usize) -> [f64; 2] {
        match axis {
            0 => [self.tile[1], self.tile[2]],
            1 => [self.tile[0], self.tile[2]],
            _ => [self.tile[0], self.tile[1]],
        }
    }

    /// Weighted average of `f` over the 2D coordinates `mapping` gives this point.
    /// (with the repeat lengths of the two coordinates).
    fn mapped<const K: usize>(&self, mapping: Mapping, mut f: impl FnMut([f64; 2], [f64; 2]) -> [f64; K]) -> [f64; K] {
        let (p, n) = if mapping == Mapping::World { (self.p, self.n) } else { (self.rest, self.rest_n) };
        match mapping {
            Mapping::Uv => f([self.uv[0] as f64, self.uv[1] as f64], [0.0; 2]),
            Mapping::Box => f(plane(p, dominant(n)), self.plane_tile(dominant(n))),
            Mapping::Cylindrical => {
                if n.z.abs() > 0.8 {
                    return f([p.x, p.y], [0.0; 2]);
                }
                let c = self.bounds.center();
                let s = self.bounds.size();
                let r = (s.x + s.y) * 0.25;
                f([(p.y - c.y).fatan2(p.x - c.x) * r, p.z], [0.0; 2])
            }
            Mapping::Triplanar | Mapping::World => {
                let w = [n.x, n.y, n.z].map(|c| {
                    let c = c * c;
                    c * c
                });
                let sum = (w[0] + w[1] + w[2]).fmax(1e-12);
                let mut out = [0.0; K];
                for (axis, wa) in w.iter().enumerate() {
                    let wa = wa / sum;
                    if wa > 0.01 {
                        let v = f(plane(p, axis), self.plane_tile(axis));
                        for k in 0..K {
                            out[k] += v[k] * wa;
                        }
                    }
                }
                out
            }
        }
    }
}

/// Position within a repeat, `-0.5..0.5`.
fn wrap(x: f64) -> f64 {
    x - (x + 0.5).floor()
}

/// Coverage of a line of half-width `half` at distance `d`, softened over `foot`.
fn line(d: f64, half: f64, foot: f64) -> f64 {
    let f = foot.fmax(1e-9);
    ((half - d) / f + 0.5).clamp(0.0, 1.0)
}

/// Sizes after which a pattern repeats, in its own scale.
fn pattern_repeat(kind: PatternKind) -> [f64; 2] {
    match kind {
        PatternKind::Hex => [1.0, 3f64.sqrt()],
        PatternKind::Weave | PatternKind::TreadPlate => [2.0, 2.0],
        PatternKind::Planks => [1.0, 5.0],
        _ => [1.0, 1.0],
    }
}

/// A pattern of period 1 at `(x, y)`; `foot` is the sample size in the same units. `columns`:
/// planks across the repeat of a texture that tiles (0: no repeat).
fn pattern(kind: PatternKind, x: f64, y: f64, width: f64, foot: f64, columns: i64) -> f64 {
    match kind {
        PatternKind::Stripes => line(wrap(x).abs(), width * 0.5, foot),
        PatternKind::Checker => {
            let a = line(wrap(x).abs(), 0.25, foot);
            let b = line(wrap(y).abs(), 0.25, foot);
            a * b + (1.0 - a) * (1.0 - b)
        }
        PatternKind::Grid => line(0.5 - wrap(x).abs(), width * 0.5, foot).fmax(line(0.5 - wrap(y).abs(), width * 0.5, foot)),
        PatternKind::Dots => line(wrap(x).fhypot(wrap(y)), width * 0.5, foot),
        PatternKind::Bricks => {
            // Courses half as tall as a brick is long, every other one shifted; the mask is the mortar.
            let shift = if (y * 2.0).floor().rem_euclid(2.0) == 1.0 { 0.5 } else { 0.0 };
            let up = 0.5 - wrap(x + shift).abs();
            let across = wrap(y * 2.0).abs() * 0.5;
            line(up.fmin(across), width * 0.25, foot)
        }
        PatternKind::Hex => {
            // Distance to the nearest border of a honeycomb with cells 1 wide; the mask is the border.
            let h = 0.866_025_403_784_438_6;
            let a = (x - x.round(), y - 2.0 * h * (y / (2.0 * h)).round());
            let (sx, sy) = (x - 0.5, y - h);
            let b = (sx - sx.round(), sy - 2.0 * h * (sy / (2.0 * h)).round());
            let (u, v) = if a.0 * a.0 + a.1 * a.1 < b.0 * b.0 + b.1 * b.1 { a } else { b };
            let d = u.abs().fmax(u.abs() * 0.5 + v.abs() * h);
            line(0.5 - d, width * 0.25, foot)
        }
        PatternKind::Weave => {
            let over = ((x.floor() + y.floor()).rem_euclid(2.0)) == 0.0;
            let (a, b) = if over { (wrap(x - 0.5), wrap(y - 0.5)) } else { (wrap(y - 0.5), wrap(x - 0.5)) };
            let crown = (1.0 - 4.0 * a * a).fmax(0.0);
            (0.35 + 0.65 * crown) * (1.0 - 2.4 * b * b).fmax(0.0)
        }
        PatternKind::Planks => {
            let col = x.floor();
            let col = if columns > 0 { (col as i64).rem_euclid(columns) } else { col as i64 };
            let off = cell_rand(col, 0, 1, 7);
            line(0.5 - wrap(x + 0.5).abs(), width * 0.25, foot).fmax(line(0.5 - wrap(y * 0.2 + off).abs(), width * 0.05, foot * 0.2))
        }
        PatternKind::TreadPlate => {
            // Raised lozenges in alternating directions.
            let odd = (x.floor() + y.floor()).rem_euclid(2.0) == 1.0;
            let (u, v) = (wrap(x - 0.5), wrap(y - 0.5));
            let s = std::f64::consts::FRAC_1_SQRT_2;
            let (a, b) = if odd { ((u + v) * s, (u - v) * s) } else { ((u - v) * s, (u + v) * s) };
            line((a / 0.46).fhypot(b / (0.46 * width.fmax(0.05))), 1.0, foot / (0.46 * width.fmax(0.05)))
        }
    }
}

impl Mask {
    /// Brush strokes along `lines`, each point with its own radius.
    pub fn stroke(lines: &[Vec<(Vec3, f64)>], falloff: f64) -> Mask {
        const SEGMENTS: usize = 8;
        let piece = |points: &[(Vec3, f64)]| {
            let r = points.iter().fold(0.0f64, |r, p| r.fmax(p.1));
            let mut b = Aabb::empty();
            points.iter().for_each(|p| b.include(p.0));
            StrokePiece { points: points.to_vec(), lo: b.min - Vec3::new(r, r, r), hi: b.max + Vec3::new(r, r, r) }
        };
        let mut pieces = Vec::new();
        for l in lines.iter().filter(|l| !l.is_empty()) {
            let mut i = 0;
            loop {
                let end = (i + SEGMENTS).min(l.len() - 1);
                pieces.push(piece(&l[i..=end]));
                i = end;
                if i + 1 >= l.len() {
                    break;
                }
            }
        }
        Mask::Stroke { pieces, falloff }
    }

    /// `(coverage, colour override)` at a site. `below`: the coverage so far; masks that need noise
    /// skip it when nothing is left to cover.
    fn eval(&self, s: &Site<'_>) -> (f64, Option<[f32; 3]>) {
        let plain = |v: f64| (v.clamp(0.0, 1.0), None);
        match self {
            Mask::Noise { kind, scale, stretch, grain, octaves, lo, hi, world, seed } => {
                let mut p = if *world { s.p } else { s.rest };
                let mut stretch = *stretch;
                if let Some((d, k)) = grain {
                    if s.tile == [0.0; 3] {
                        p += *d * (p.dot(*d) * (1.0 / k - 1.0));
                    } else {
                        // A texture that repeats can only be longer along one of its own axes.
                        stretch[dominant(*d)] *= k;
                    }
                }
                let (q, period) = s.cells(p, stretch.map(|k| scale * k));
                // Whole factors between octaves are what lets them repeat together.
                let step = |k: f64| if period == [0; 3] { k } else { 2.0 };
                let twice = period.map(|c| c * 2);
                let v = match kind {
                    // Octaves finer than a sample only add noise to the bake.
                    NoiseKind::Fbm => {
                        let min = stretch.iter().fold(f64::INFINITY, |a, b| a.fmin(*b));
                        let fine = log2_floor((scale * min / s.foot.fmax(1e-12)).fmax(1.0)) + 1;
                        fbm_spread(q, (*octaves as usize).min(fine), 0.55, *seed, period, lo.fmin(*hi), lo.fmax(*hi))
                    }
                    NoiseKind::Ridged => 1.0 - (perlin3_tiled(q, *seed, period) + 0.4 * perlin3_tiled(q * step(2.1), seed ^ 5, twice)).abs() * 1.6,
                    NoiseKind::Cells => voronoi_tiled(q, VoronoiFeature::Cell, *seed, period),
                    NoiseKind::Cracks => 1.0 - voronoi_tiled(q + warp(q * step(1.7), *seed, twice) * 0.35, VoronoiFeature::Edge, *seed, period),
                };
                plain(if lo <= hi { smoothstep(*lo, *hi, v) } else { 1.0 - smoothstep(*hi, *lo, v) })
            }
            Mask::Pattern { kind, scale, angle, width, mapping } => {
                let (sin, cos) = if *angle == 0.0 { (0.0, 1.0) } else { angle.to_radians().fsin_cos() };
                let foot = if *mapping == Mapping::Uv { 0.0 } else { s.foot / scale };
                // Turned by a quarter, x and y change places; other angles cannot repeat.
                let quarter = (angle / 90.0).round();
                let square = (angle - quarter * 90.0).abs() < 1e-6;
                let [v] = s.mapped(*mapping, |[x, y], tile| {
                    let tile = if !square { [0.0; 2] } else if quarter.rem_euclid(2.0) == 1.0 { [tile[1], tile[0]] } else { tile };
                    let unit = pattern_repeat(*kind);
                    let ((sx, columns), (sy, _)) = (fitted(*scale, tile[0], unit[0]), fitted(*scale, tile[1], unit[1]));
                    [pattern(*kind, (x * cos + y * sin) / sx, (y * cos - x * sin) / sy, *width, foot, columns)]
                });
                plain(v)
            }
            Mask::EdgeWear { width, amount, irregularity, seed } => {
                if *amount <= 0.0 {
                    return plain(0.0);
                }
                let (d, strength) = s.edges.convex(s.p, s.n, s.item, *width);
                if d >= *width || strength <= 0.0 {
                    return plain(0.0);
                }
                let cut = 0.95 - 0.95 * amount;
                let soft = (s.foot / width).clamp(0.03, 0.5);
                // Long stretches wear more than others; within them, chips with ragged borders.
                let v = 0.55 * strength * (1.0 - d / width) + 0.02;
                let most = irregularity.abs();
                if v + most < cut - soft {
                    return plain(0.0);
                }
                let v = v + irregularity * 0.9 * (s.fbm(width * 9.0, 2, 0.5, *seed, -1.0, 2.0) - 0.5);
                if v + most * 0.55 < cut - soft {
                    return plain(0.0);
                }
                // The chips that make no difference any more: all of it bare, or none.
                let (lo, hi) = if *irregularity > 1e-9 { ((cut - soft - v) / (irregularity * 1.1) + 0.5, (cut + soft - v) / (irregularity * 1.1) + 0.5) } else { (-1.0, 2.0) };
                let v = v + irregularity * 1.1 * (s.fbm(width * 1.3, 4, 0.6, seed ^ 0x51, lo, hi) - 0.5);
                plain(smoothstep(cut - soft, cut + soft, v) * smoothstep(*width, width * 0.8, d))
            }
            Mask::Dirt { radius, amount, cavities, bottom, seed } => {
                let (d, strength) = s.edges.concave(s.p, s.n, s.item, *radius);
                let edge = strength * (1.0 - d / radius).clamp(0.0, 1.0);
                let occ = smoothstep(0.12, 0.8, s.occlusion);
                let size = s.bounds.size().z.fmax(1e-9);
                let low = (1.0 - (s.p.z - s.bounds.min.z) / (size * 0.3)).clamp(0.0, 1.0);
                let v = cavities * (edge * 0.9).fmax(occ) + bottom * low * low * 0.8;
                if v <= 0.01 {
                    return plain(0.0);
                }
                let grime = s.fbm(radius * 1.6, 5, 0.6, *seed, -1.0, 2.0);
                plain((v * (0.35 + 1.3 * grime) * amount * 1.8).clamp(0.0, 0.96))
            }
            Mask::Dust { up, amount, scale, seed } => {
                let f = smoothstep(0.35, 0.95, s.n.dot(*up)) * (1.0 - 0.5 * s.occlusion);
                if f <= 0.0 {
                    return plain(0.0);
                }
                let v = s.fbm(*scale, 4, 0.55, *seed, -1.0, 2.0);
                plain(f * amount * (0.45 + 0.9 * v))
            }
            Mask::Streaks { sources, dir, length, amount, seed } => {
                // Run down the surface: the part of `dir` that lies in it.
                let down = *dir - s.n * s.n.dot(*dir);
                let flow = down.len();
                let mut v = 0.0f64;
                for (c, r) in sources {
                    // A source just above or below the surface still marks it; one on the far side doesn't.
                    let o = s.p - *c;
                    let off = o.dot(s.n);
                    let o = o - s.n * off;
                    let near = o.len();
                    if off.abs() > r * 4.0 || near > length + r * 2.0 {
                        continue;
                    }
                    let along = o.dot(*dir);
                    let halo = 1.0 - near / (r * 1.9);
                    let side = (o - *dir * along).len() / r;
                    let run = if along > 0.0 && along < *length && flow > 0.2 {
                        let fade = 1.0 - along / length;
                        // Each streak wanders a little and has its own reach.
                        fade * (1.0 - side / (0.55 + 0.45 * fade)).fmax(0.0) * 1.2
                    } else {
                        0.0
                    };
                    v = v.fmax(halo).fmax(run);
                }
                if v <= 0.0 {
                    return plain(0.0);
                }
                let r = sources.first().map_or(1.0, |s| s.1);
                let across = s.rest - *dir * (s.rest.dot(*dir) * 0.9);
                let (q, period) = s.cells(across, [r * 0.35; 3]);
                let n = fbm_spread(q, 4, 0.6, *seed, period, -1.0, 2.0);
                plain(smoothstep(0.0, 0.7, v * (0.4 + 1.2 * n)) * amount)
            }
            Mask::Scratches { density, length, width, seed } => {
                let axis = dominant(s.rest_n);
                let tile = s.plane_tile(axis).map(|t| fitted(*length, t, 1.0));
                let [x, y] = plane(s.rest, axis);
                let (x, y) = (x / tile[0].0, y / tile[1].0);
                let cell = |v: i64, n: i64| if n > 0 { v.rem_euclid(n) } else { v };
                let (cx, cy) = (x.floor() as i64, y.floor() as i64);
                let half = 0.5 * width / length;
                let foot = s.foot / length;
                let per_cell = density / 100.0;
                let mut v = 0.0f64;
                for j in cy - 1..=cy + 1 {
                    for i in cx - 1..=cx + 1 {
                        let (wi, wj) = (cell(i, tile[0].1), cell(j, tile[1].1));
                        let count = per_cell.floor() as u64 + u64::from(cell_rand(wi, wj, 90 + axis as u64, *seed) < per_cell.fract());
                        for k in 0..count.min(8) {
                            let r = |q: u64| cell_rand(wi, wj, q + 7 * k + 100 * axis as u64, *seed);
                            let (ox, oy) = (i as f64 + r(1), j as f64 + r(2));
                            // Mostly along one direction, as from handling, some across.
                            let a = (r(3) - 0.5) * if r(4) < 0.7 { 0.9 } else { std::f64::consts::PI } + 0.6;
                            let (sin, cos) = a.fsin_cos();
                            let (dx, dy) = (x - ox, y - oy);
                            let along = dx * cos + dy * sin;
                            let len = 0.5 * (0.35 + 0.65 * r(5));
                            if along.abs() > len {
                                continue;
                            }
                            // A slight bow keeps them from looking ruled.
                            let across = dy * cos - dx * sin + (r(6) - 0.5) * 0.25 * along * along;
                            let taper = 1.0 - (along / len) * (along / len);
                            let depth = 0.35 + 0.65 * r(0);
                            // Thinner than a sample: fade instead of aliasing.
                            let w = half * taper;
                            let cover = line(across.abs(), w.fmax(foot * 0.5), foot) * (2.0 * w / foot.fmax(1e-9)).fmin(1.0);
                            v = v.fmax(cover * depth);
                        }
                    }
                }
                plain(v)
            }
            Mask::Decal(d) => {
                let o = s.rest - d.center;
                if s.rest_n.dot(d.n) < 0.3 || o.dot(d.n).abs() > d.depth {
                    return plain(0.0);
                }
                let (u, v) = (o.dot(d.x) / d.size[0] + 0.5, o.dot(d.y) / d.size[1] + 0.5);
                if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                    return plain(0.0);
                }
                let c = d.image.sample_clamped([u as f32, v as f32], texel_lod(&d.image, d.size, s.foot));
                let mut a = c[3] as f64;
                if a <= 0.0 {
                    return plain(0.0);
                }
                if d.wear > 0.0 {
                    let g = d.size[0].fmin(d.size[1]) * 0.35;
                    let cut = d.wear * 0.95;
                    let k = s.fbm(g, 5, 0.65, d.seed, cut - 0.06, cut + 0.06);
                    a *= smoothstep(cut - 0.06, cut + 0.06, k);
                }
                (a, Some([c[0], c[1], c[2]].map(crate::export::srgb_to_linear)))
            }
            Mask::Stroke { pieces, falloff } => {
                let mut v = 0.0f64;
                let at = |d: f64, r: f64| {
                    if r <= 0.0 { 0.0 } else { 1.0 - smoothstep(1.0 - falloff.clamp(0.01, 1.0), 1.0, d / r) }
                };
                let p = s.rest;
                for StrokePiece { points, lo, hi } in pieces {
                    if p.x < lo.x || p.y < lo.y || p.z < lo.z || p.x > hi.x || p.y > hi.y || p.z > hi.z {
                        continue;
                    }
                    if let [(p, r)] = points.as_slice() {
                        v = v.fmax(at((s.rest - *p).len(), *r));
                    }
                    for w in points.windows(2) {
                        let ((a, ra), (b, rb)) = (w[0], w[1]);
                        let ab = b - a;
                        let t = ((s.rest - a).dot(ab) / ab.len_sq().fmax(1e-300)).clamp(0.0, 1.0);
                        v = v.fmax(at((s.rest - a - ab * t).len(), ra + (rb - ra) * t));
                    }
                }
                plain(v)
            }
            Mask::Gradient { dir, from, to } => {
                let (c, h) = (s.bounds.center(), s.bounds.size() * 0.5);
                let reach = (h.x * dir.x).abs() + (h.y * dir.y).abs() + (h.z * dir.z).abs();
                let t = 0.5 + 0.5 * (s.p - c).dot(*dir) / reach.fmax(1e-12);
                plain(if from <= to { smoothstep(*from, *to, t) } else { 1.0 - smoothstep(*to, *from, t) })
            }
            Mask::Facing { dir, lo, hi } => plain(smoothstep(*lo, *hi, s.n.dot(*dir))),
            Mask::Occlusion { lo, hi } => plain(smoothstep(*lo, *hi, s.occlusion)),
            Mask::Relief { reach, below, lo, hi } => {
                let v = s.relief.get(*reach);
                plain(smoothstep(*lo, *hi, if *below { -v } else { v }))
            }
            Mask::Not(m) => plain(1.0 - m.eval(s).0),
        }
    }

    /// How long the mask takes: 0 a comparison or two, 1 a lookup, 2 noise.
    fn effort(&self) -> u8 {
        match self {
            Mask::Stroke { .. } | Mask::Gradient { .. } | Mask::Facing { .. } | Mask::Occlusion { .. } | Mask::Relief { .. } => 0,
            Mask::Pattern { .. } | Mask::EdgeWear { .. } | Mask::Dust { .. } | Mask::Decal(_) => 1,
            Mask::Noise { .. } | Mask::Dirt { .. } | Mask::Streaks { .. } | Mask::Scratches { .. } => 2,
            Mask::Not(m) => m.effort(),
        }
    }

    fn relief_reach(&self) -> Option<f64> {
        match self {
            Mask::Relief { reach, .. } => Some(*reach),
            Mask::Not(m) => m.relief_reach(),
            _ => None,
        }
    }

    /// The `(reach, outward)` this mask looks for edges with.
    fn edge_reach(&self) -> Option<(f64, bool)> {
        match self {
            Mask::EdgeWear { width, .. } => Some((*width, true)),
            Mask::Dirt { radius, .. } => Some((*radius, false)),
            Mask::Not(m) => m.edge_reach(),
            _ => None,
        }
    }

    fn needs_occlusion(&self) -> bool {
        match self {
            Mask::Dirt { .. } | Mask::Dust { .. } | Mask::Occlusion { .. } => true,
            Mask::Not(m) => m.needs_occlusion(),
            _ => false,
        }
    }
}

fn warp(p: Vec3, seed: u64, period: Period) -> Vec3 {
    Vec3::new(perlin3_tiled(p, seed ^ 11, period), perlin3_tiled(p, seed ^ 12, period), perlin3_tiled(p, seed ^ 13, period))
}

/// The image reduction at which one texel is about one sample.
fn texel_lod(t: &Texture, size: [f64; 2], foot: f64) -> usize {
    let Some((w, h)) = t.size() else { return 0 };
    let texels = foot * (w as f64 / size[0].fmax(1e-12)).fmin(h as f64 / size[1].fmax(1e-12));
    let mut lod = 0;
    let mut k = texels;
    while k > 1.6 && lod < 14 {
        k *= 0.5;
        lod += 1;
    }
    lod
}

/// The painted surface at one point (linear colour).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub color: [f32; 3],
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: [f32; 3],
    pub height: f64,
}

impl Layer {
    /// Coverage and colour override of the layer at a site.
    fn cover(&self, s: &Site<'_>) -> (f64, Option<[f32; 3]>) {
        let mut a = self.opacity as f64;
        let mut tint = None;
        // What is quick to look at comes first: where it leaves nothing, the noise is not needed.
        for turn in 0..if self.masks.len() > 1 { 3 } else { 1 } {
            for m in self.masks.iter().filter(|m| self.masks.len() == 1 || m.effort() == turn) {
                if a <= 1e-4 {
                    return (0.0, None);
                }
                let (v, c) = m.eval(s);
                a *= v;
                tint = c.or(tint);
            }
        }
        if let Some((t, mapping, scale)) = &self.image {
            if a > 1e-4 {
                let lod = if *mapping == Mapping::Uv { 0 } else { texel_lod(t, [*scale; 2], s.foot) };
                let aspect = t.size().map_or(1.0, |(w, h)| h as f64 / w as f64);
                let c = s.mapped(*mapping, |[x, y], tile| {
                    let (w, h) = (fitted(*scale, tile[0], 1.0).0, fitted(*scale * aspect, tile[1], 1.0).0);
                    t.sample([(x / w) as f32, (y / h) as f32], lod).map(f64::from)
                });
                a *= c[3];
                tint = Some([c[0], c[1], c[2]].map(|v| crate::export::srgb_to_linear(v as f32)));
            }
        }
        (a, tint)
    }
}

impl Paint {
    /// Lay every layer over `look`. `site(space)` gives the point as seen by a paint space.
    pub fn apply<'a>(&self, look: &mut Look, mut site: impl FnMut(u8) -> Site<'a>) {
        let mut cur: Option<(u8, Site<'a>)> = None;
        for l in &self.layers {
            if cur.as_ref().is_none_or(|c| c.0 != l.space) {
                cur = Some((l.space, site(l.space)));
            }
            let Some((_, s)) = &cur else { continue };
            let (a, tint) = l.cover(s);
            if a <= 1e-4 {
                continue;
            }
            let k = a as f32;
            let mix = |x: f32, y: f32| x + (y - x) * k;
            if let Some(c) = tint.filter(|_| l.color.is_none()).or(l.color) {
                look.color = std::array::from_fn(|i| mix(look.color[i], c[i]));
            }
            if let Some(m) = l.metallic {
                look.metallic = mix(look.metallic, m);
            }
            if let Some(r) = l.roughness {
                look.roughness = mix(look.roughness, r);
            }
            if let Some(e) = l.emissive {
                look.emissive = std::array::from_fn(|i| mix(look.emissive[i], e[i]));
            }
            look.height += l.height * a;
        }
    }

    /// Height only (for normals): the sum of `height * coverage`.
    pub fn height<'a>(&self, mut site: impl FnMut(u8) -> Site<'a>) -> f64 {
        let mut cur: Option<(u8, Site<'a>)> = None;
        let mut sum = 0.0;
        for l in self.layers.iter().filter(|l| l.height != 0.0) {
            let s = match cur.take() {
                Some((k, s)) if k == l.space => s,
                _ => site(l.space),
            };
            sum += l.height * l.cover(&s).0;
            cur = Some((l.space, s));
        }
        sum
    }

    pub fn has_height(&self) -> bool {
        self.layers.iter().any(|l| l.height != 0.0)
    }

    /// Every `(reach, outward)` with which a mask looks for edges.
    pub fn edge_reaches(&self) -> impl Iterator<Item = (f64, bool)> + '_ {
        self.layers.iter().flat_map(|l| &l.masks).filter_map(|m| m.edge_reach())
    }

    /// Every reach over which a mask measures the relief.
    pub fn relief_reaches(&self) -> impl Iterator<Item = f64> + '_ {
        self.layers.iter().flat_map(|l| &l.masks).filter_map(|m| m.relief_reach())
    }

    pub fn needs_occlusion(&self) -> bool {
        self.layers.iter().flat_map(|l| &l.masks).any(|m| m.needs_occlusion())
    }

    /// Add layers of one effect. Weathering replaces the same effect made by a preset (in its
    /// place); anything else goes on top, or below all weathering when `under` is set.
    pub fn add(&mut self, layers: Vec<Layer>, under: bool) -> Result<(), String> {
        let Some(first) = layers.first() else { return Ok(()) };
        let mut pos = self.layers.len();
        if first.weathering && !first.preset {
            if let Some(i) = self.layers.iter().position(|l| l.preset && l.name == first.name) {
                pos = i;
                let name = first.name.clone();
                self.layers.retain(|l| !(l.preset && l.name == name));
            }
        } else if under {
            pos = self.layers.iter().position(|l| l.weathering).unwrap_or(pos);
        }
        self.layers.splice(pos..pos, layers);
        if self.layers.len() > MAX_LAYERS {
            return Err(format!("a material may hold at most {MAX_LAYERS} paint layers"));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Paint spaces
// ---------------------------------------------------------------------------------------------

fn space_name(k: usize) -> String {
    format!("!paint{k}")
}

fn valid_name(k: usize) -> String {
    format!("!paint{k}on")
}

/// The paint space holding the part's present corner positions, stored first if none does.
pub fn ensure_space(mesh: &mut PolyMesh) -> Result<u8, String> {
    at::refresh(mesh);
    let here: Vec<f32> = mesh.faces.iter().flat_map(|f| f.verts.iter().flat_map(|&v| mesh.verts[v].to_f32_array())).collect();
    let mut k = 0;
    while let Some(l) = mesh.attrs.layers.iter().find(|l| l.name == space_name(k)) {
        let on = mesh.attrs.layers.iter().find(|l| l.name == valid_name(k));
        if l.data == here && on.is_some_and(|o| o.data.iter().all(|x| *x > 0.999)) {
            return Ok(k as u8);
        }
        k += 1;
    }
    if k >= MAX_SPACES {
        return Err(format!("painted in more than {MAX_SPACES} different positions; paint a part before (or after) moving it, not in between"));
    }
    let n = here.len() / 3;
    let li = at::ensure_layer(mesh, &space_name(k), Domain::Corner, AttrType::Vec3, Role::Paint)?;
    mesh.attrs.layers[li].data = here;
    let li = at::ensure_layer(mesh, &valid_name(k), Domain::Corner, AttrType::Float, Role::Paint)?;
    mesh.attrs.layers[li].data = vec![1.0; n];
    Ok(k as u8)
}

/// Remove the stored positions once nothing is painted on them.
pub fn drop_spaces(mesh: &mut PolyMesh) {
    if mesh.attrs.layers.iter().any(|l| l.role == Role::Paint) {
        at::refresh(mesh);
        mesh.attrs.layers.retain(|l| l.role != Role::Paint);
    }
}

/// Corner positions of paint space `k`, per face corner. Corners an operation could not trace back
/// (an operand added later) get the position the rest of the part implies. `None`: not stored.
pub fn space_positions(mesh: &PolyMesh, k: u8) -> Option<Vec<Vec3>> {
    let l = at::layer(mesh, &space_name(k as usize))?;
    let on = at::layer(mesh, &valid_name(k as usize));
    let here: Vec<Vec3> = mesh.faces.iter().flat_map(|f| f.verts.iter().map(|&v| mesh.verts[v])).collect();
    let mut out: Vec<Option<Vec3>> = (0..here.len())
        .map(|i| {
            let w = on.map_or(1.0, |o| o.scalar(i)) as f64;
            let v = l.get(i);
            // The carry blends a missing source as zeros: divide them back out.
            (w > 0.5).then(|| Vec3::new(v[0] as f64, v[1] as f64, v[2] as f64) * (1.0 / w))
        })
        .collect();
    if out.iter().any(|p| p.is_none()) {
        let pairs: Vec<(Vec3, Vec3)> = here.iter().zip(&out).filter_map(|(h, o)| o.map(|o| (*h, o))).collect();
        let fit = Affine::fit(&pairs);
        for (h, o) in here.iter().zip(out.iter_mut()) {
            if o.is_none() {
                *o = Some(fit.apply(*h));
            }
        }
    }
    Some(out.into_iter().flatten().collect())
}

/// Least-squares affine map between two point sets (a translation when they are flat or few).
struct Affine {
    m: [Vec3; 3],
    from: Vec3,
    to: Vec3,
}

impl Affine {
    fn fit(pairs: &[(Vec3, Vec3)]) -> Self {
        let id = [Vec3::X, Vec3::Y, Vec3::Z];
        if pairs.is_empty() {
            return Self { m: id, from: Vec3::ZERO, to: Vec3::ZERO };
        }
        let k = 1.0 / pairs.len() as f64;
        let (from, to) = pairs.iter().fold((Vec3::ZERO, Vec3::ZERO), |(a, b), p| (a + p.0 * k, b + p.1 * k));
        // Normal equations: M * (X X^T) = Y X^T.
        let mut xx = [Vec3::ZERO; 3];
        let mut yx = [Vec3::ZERO; 3];
        for (h, o) in pairs {
            let (x, y) = (*h - from, *o - to);
            for (r, c) in [x.x, x.y, x.z].into_iter().enumerate() {
                xx[r] += x * c;
            }
            for (r, c) in [y.x, y.y, y.z].into_iter().enumerate() {
                yx[r] += x * c;
            }
        }
        let c = [xx[1].cross(xx[2]), xx[2].cross(xx[0]), xx[0].cross(xx[1])];
        let det = xx[0].dot(c[0]);
        let tr = (xx[0].x + xx[1].y + xx[2].z) / 3.0;
        if det.abs() <= tr * tr * tr * 1e-7 {
            return Self { m: id, from, to };
        }
        // xx is symmetric, so its inverse has rows c / det.
        let m = yx.map(|r| (c[0] * r.x + c[1] * r.y + c[2] * r.z) * (1.0 / det));
        Self { m, from, to }
    }

    fn apply(&self, p: Vec3) -> Vec3 {
        let d = p - self.from;
        self.to + Vec3::new(self.m[0].dot(d), self.m[1].dot(d), self.m[2].dot(d))
    }
}

/// Give the materials of `faces` (all faces when `None`) a changed paint stack: `edit` runs once
/// per material, and faces outside the selection keep their own.
pub fn repaint(mesh: &mut PolyMesh, faces: Option<&[usize]>, mut edit: impl FnMut(&mut Material) -> Result<(), String>) -> Result<(), String> {
    if mesh.materials.is_empty() {
        mesh.materials.push(Material::default());
    }
    let last = mesh.materials.len() - 1;
    let all: Vec<usize>;
    let faces = match faces {
        Some(f) => f,
        None => {
            all = (0..mesh.faces.len()).collect();
            &all
        }
    };
    let mut chosen = vec![false; mesh.faces.len()];
    faces.iter().for_each(|&f| chosen[f] = true);
    let used_outside: Vec<bool> = (0..=last).map(|m| mesh.faces.iter().zip(&chosen).any(|(f, c)| !c && (f.mat_id as usize).min(last) == m)).collect();
    let mut new_id: Vec<Option<u16>> = vec![None; last + 1];
    for &fi in faces {
        let old = (mesh.faces[fi].mat_id as usize).min(last);
        let id = match new_id[old] {
            Some(id) => id,
            None => {
                let mut m = mesh.materials[old].clone();
                edit(&mut m)?;
                let id = if used_outside[old] {
                    mesh.add_material(m)
                } else {
                    mesh.materials[old] = m;
                    old as u16
                };
                new_id[old] = Some(id);
                id
            }
        };
        mesh.faces[fi].mat_id = id;
    }
    Ok(())
}

/// Is anything on the part painted but not baked?
pub fn is_painted(mesh: &PolyMesh) -> bool {
    mesh.materials.iter().any(|m| m.paint.is_some())
}
