//! Formulas of a point in space, compiled once and evaluated millions of times: the growth of a
//! distance field (`sdf_displace(expr=)`) and the mask of a paint layer (`paint(expr=)`).
//!
//! A formula is one expression, or named steps before it, separated by `;` or line ends:
//! `x = abs(x); stripe = sin(y*3 + 2*mottle(x, y, z)); smoothstep(0.1, 0.4, stripe)`.
//! It reads the point (`x y z`), its normal (`nx ny nz`), `d` (the field below it) and `ao`, the
//! script's numbers, lists, fields and other formulas by name, and it can run over the rows of a
//! list: `max(h * bump(y - at, 0.1) for at, h in PLATES)`.

use crate::box_tree::{BoxTree, WORTH};
use crate::facets::Facets;
use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use crate::sdf::Sdf;
use std::sync::{Arc, OnceLock};

/// Named values one formula may hold at once, the point's own included.
const SLOTS: usize = 96;
/// Nesting of brackets, calls and formulas inside formulas.
const MAX_DEPTH: usize = 48;
/// Terms of one formula, everything it names included.
const MAX_TERMS: usize = 20_000;
/// The values every formula starts with, in slot order.
const POINT: [&str; 8] = ["x", "y", "z", "nx", "ny", "nz", "d", "ao"];

/// Rows of numbers, all of one length.
#[derive(Debug, Clone, PartialEq)]
pub struct Rows {
    pub width: usize,
    pub data: Vec<f64>,
    /// For `near` and `along` over long lists, built when it is asked for the first time.
    tree: OnceLock<Option<BoxTree>>,
    /// For `side_u` and `side_v`: at both ends of every row the way it runs and a direction across it.
    frames: OnceLock<Vec<[(Vec3, Vec3); 2]>>,
}

/// What a formula asks about the nearest limb.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ask {
    Distance,
    Way,
    SideU,
    SideV,
}

/// `u` turned square to `t`, or any direction that is.
fn square_to(t: Vec3, u: Vec3) -> Vec3 {
    let v = u - t * t.dot(u);
    if v.len() > 1e-6 {
        return v.normalized();
    }
    let a = if t.z.abs() < 0.9 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::new(1.0, 0.0, 0.0) };
    (a - t * t.dot(a)).normalized()
}

impl Rows {
    pub fn new(rows: &[Vec<f64>]) -> Result<Self, String> {
        let width = rows.first().map_or(0, Vec::len);
        if width == 0 {
            return Err("the list is empty".into());
        }
        if let Some(i) = rows.iter().position(|r| r.len() != width) {
            return Err(format!("row {i} has {} numbers and row 0 has {width}: every row needs the same", rows[i].len()));
        }
        Ok(Self { width, data: rows.concat(), tree: OnceLock::new(), frames: OnceLock::new() })
    }
    /// The rows of `sdf_cones` with their blend, `(x0,y0,z0,r0, x1,y1,z1,r1, blend)`, in the order of
    /// `near`: the radii behind both ends.
    fn of_cones(&self) -> Self {
        let data = self.iter().flat_map(|r| [r[0], r[1], r[2], r[4], r[5], r[6], r[3], r[7]]).collect();
        Self { width: 8, data, tree: OnceLock::new(), frames: OnceLock::new() }
    }
    pub(crate) fn iter(&self) -> std::slice::ChunksExact<'_, f64> {
        self.data.chunks_exact(self.width)
    }
    pub(crate) fn len(&self) -> usize {
        self.data.len() / self.width
    }
    fn ends(&self, i: usize) -> (Vec3, Vec3) {
        let r = &self.data[i * self.width..];
        (Vec3::new(r[0], r[1], r[2]), Vec3::new(r[3], r[4], r[5]))
    }
    /// The directions of all rows. A row that starts where the one before it ends goes on with its
    /// directions, and both share the one in between, so that nothing jumps at the joint.
    fn limb_frames(&self) -> Vec<[(Vec3, Vec3); 2]> {
        let n = self.len();
        let way: Vec<Vec3> = (0..n).map(|i| self.ends(i)).map(|(a, b)| (b - a).normalized()).collect();
        let joined = |i: usize| i > 0 && i < n && (self.ends(i).0 - self.ends(i - 1).1).len() <= 1e-3 * (self.ends(i).1 - self.ends(i).0).len() && way[i].dot(way[i - 1]) > -0.9;
        let mut out: Vec<[(Vec3, Vec3); 2]> = Vec::with_capacity(n);
        for i in 0..n {
            let start = if joined(i) { out[i - 1][1] } else { (way[i], square_to(way[i], Vec3::ZERO)) };
            let t = if joined(i + 1) { (way[i] + way[i + 1]).normalized() } else { way[i] };
            out.push([start, (t, square_to(t, square_to(way[i], start.1)))]);
        }
        out
    }
    /// Rows that follow one another as one limb: the first and the last row of every chain.
    fn chains(&self) -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = Vec::new();
        for i in 0..self.len() {
            let (a, b) = self.ends(i);
            match out.last_mut() {
                Some(c) if (a - self.ends(i - 1).1).len() <= 1e-3 * (b - a).len() => c.1 = i,
                _ => out.push((i, i)),
            }
        }
        out
    }

    /// Lays corners round and along limbs, for textures that repeat: U runs round the limb in whole
    /// repeats, so that it closes without a seam, V along it. One repeat is about `size` long.
    pub fn limb_wrap(&self, size: f64) -> Result<LimbWrap<'_>, String> {
        if ![6, 8, 10].contains(&self.width) {
            return Err(format!("the rows must be (x0,y0,z0, x1,y1,z1[, r0,r1[, way0,way1]]), not {} numbers", self.width));
        }
        if self.data.iter().any(|v| !v.is_finite()) || !(size.is_finite() && size > 0.0) {
            return Err("size= and every number of the rows must be finite, and size= more than 0".into());
        }
        let chains = self.chains();
        let (mut of, mut way, mut repeats) = (Vec::with_capacity(self.len()), Vec::with_capacity(self.len()), Vec::with_capacity(chains.len()));
        for (k, &(from, to)) in chains.iter().enumerate() {
            let (mut run, mut round, mut long) = (0.0, 0.0, 0.0);
            for i in from..=to {
                let r = &self.data[i * self.width..(i + 1) * self.width];
                let l = (self.ends(i).1 - self.ends(i).0).len();
                of.push(k);
                way.push(if self.width == 10 { [r[8], r[9]] } else { [run, run + l] });
                run += l;
                round += l * if self.width >= 8 { (r[6] + r[7]) * 0.5 } else { 0.0 };
                long += l;
            }
            repeats.push((std::f64::consts::TAU * round / long.fmax(1e-300) / size).round().fmax(1.0));
        }
        Ok(LimbWrap { rows: self, size, chains, of, way, repeats })
    }

    /// How far `p` lies beside the nearest limb, in two directions that run along with it.
    fn sides(&self, p: [f64; 3]) -> (f64, f64) {
        let i = self.limb(p).2;
        if i >= self.len() {
            return (0.0, 0.0);
        }
        let (a, b) = self.ends(i);
        let t = segment(p, &self.data[i * self.width..(i + 1) * self.width]).1;
        let [(t0, u0), (t1, u1)] = self.frames.get_or_init(|| self.limb_frames())[i];
        let along = t0.lerp(t1, t).normalized();
        let u = square_to(along, u0.lerp(u1, t));
        let q = Vec3::new(p[0], p[1], p[2]) - a.lerp(b, t);
        (q.dot(u), q.dot(along.cross(u)))
    }
    /// Rows as limbs: distance to the nearest one (the first of equal ones), the way along it and its row.
    fn limb(&self, p: [f64; 3]) -> (f64, f64, usize) {
        let (mut best, mut way, mut first) = (f64::INFINITY, 0.0, usize::MAX);
        let mut see = |i: usize| {
            let r = &self.data[i * self.width..(i + 1) * self.width];
            let (d2, t) = segment(p, r);
            let d = d2.sqrt() - if self.width >= 8 { r[6] + (r[7] - r[6]) * t } else { 0.0 };
            if d < best || d == best && i < first {
                (best, way, first) = (d, if self.width == 10 { r[8] + (r[9] - r[8]) * t } else { t }, i);
            }
            best
        };
        match self.tree.get_or_init(|| self.limb_tree()) {
            Some(t) => t.nearest(Vec3::new(p[0], p[1], p[2]), see),
            None => (0..self.len()).for_each(|i| {
                see(i);
            }),
        }
        (best, way, first)
    }
    fn limb_tree(&self) -> Option<BoxTree> {
        if self.len() < WORTH || self.data.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let boxes: Vec<Aabb> = self
            .iter()
            .map(|r| {
                let (a, b) = (Vec3::new(r[0], r[1], r[2]), Vec3::new(r[3], r[4], r[5]));
                let w = Vec3::splat(if self.width >= 8 { r[6].fmax(r[7]).fmax(0.0) } else { 0.0 });
                Aabb { min: a.min(b) - w, max: a.max(b) + w }
            })
            .collect();
        Some(BoxTree::new(&boxes))
    }
}

/// See [`Rows::limb_wrap`].
pub struct LimbWrap<'a> {
    rows: &'a Rows,
    size: f64,
    chains: Vec<(usize, usize)>,
    of: Vec<usize>,
    way: Vec<[f64; 2]>,
    repeats: Vec<f64>,
}

impl LimbWrap<'_> {
    /// UVs of a face's corners, all on the limb nearest to the middle of the face. Neighbours on the
    /// same limb agree at their shared corners (apart from whole repeats).
    pub fn face(&self, corners: &[Vec3]) -> Vec<[f32; 2]> {
        let mid = corners.iter().fold(Vec3::ZERO, |a, &b| a + b) * (1.0 / corners.len().max(1) as f64);
        let row = self.rows.limb([mid.x, mid.y, mid.z]).2;
        if row >= self.of.len() {
            return vec![[0.0; 2]; corners.len()];
        }
        let chain = self.of[row];
        let n = self.repeats[chain];
        let near = self.at(chain, mid)[0];
        let uv: Vec<[f64; 2]> = corners
            .iter()
            .map(|&c| {
                let [u, v] = self.at(chain, c);
                [u - ((u - near) / n).round() * n, v]
            })
            .collect();
        // Whole repeats taken away, which keeps the numbers small and changes no texture.
        let base = [near.floor(), uv.first().map_or(0.0, |c| c[1].floor())];
        uv.into_iter().map(|c| [(c[0] - base[0]) as f32, (c[1] - base[1]) as f32]).collect()
    }

    fn at(&self, chain: usize, p: Vec3) -> [f64; 2] {
        let (rows, (from, to)) = (self.rows, self.chains[chain]);
        let (mut best, mut i, mut t) = (f64::INFINITY, from, 0.0);
        for k in from..=to {
            let r = &rows.data[k * rows.width..(k + 1) * rows.width];
            let (d2, at) = segment([p.x, p.y, p.z], r);
            let d = d2.sqrt() - if rows.width >= 8 { r[6] + (r[7] - r[6]) * at } else { 0.0 };
            if d < best {
                (best, i, t) = (d, k, at);
            }
        }
        let (a, b) = rows.ends(i);
        // Past the two ends of the limb the way runs on.
        let free = (p - a).dot(b - a) / (b - a).len_sq().fmax(1e-300);
        let along = if i == from && free < 0.0 || i == to && free > 1.0 { free } else { t };
        let [(t0, u0), (t1, u1)] = rows.frames.get_or_init(|| rows.limb_frames())[i];
        let axis = t0.lerp(t1, t).normalized();
        let u = square_to(axis, u0.lerp(u1, t));
        let q = p - a.lerp(b, t);
        let turn = q.dot(axis.cross(u)).fatan2(q.dot(u)) / std::f64::consts::TAU;
        let [w0, w1] = self.way[i];
        [turn * self.repeats[chain], (w0 + (w1 - w0) * along) / self.size]
    }
}

/// What a name in a formula stands for in the script around it.
pub enum Named {
    Num(f64),
    Rows(Rows),
    Field(Arc<Sdf>),
    /// Another formula, read in place.
    Formula(String),
}

/// The point a formula is asked about.
#[derive(Debug, Clone, Copy)]
pub struct Point {
    pub p: Vec3,
    pub n: Vec3,
    pub d: f64,
    pub ao: f64,
}

impl Default for Point {
    fn default() -> Self {
        Self { p: Vec3::ZERO, n: Vec3::ZERO, d: 0.0, ao: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fun {
    Abs, Sqrt, Sin, Cos, Tan, Asin, Acos, Atan, Exp, Log, Floor, Ceil, Round, Sign, Fract,
    Atan2, Pow, Min, Max, Hypot, Clamp, Mix, Smoothstep, Bump, Noise, Mottle, Folds, Cells, CellId, Ridges, Tiled,
}

/// Name, function, fewest and most arguments, how it is written.
const FUNS: &[(&str, Fun, usize, usize, &str)] = &[
    ("abs", Fun::Abs, 1, 1, "abs(v)"),
    ("sqrt", Fun::Sqrt, 1, 1, "sqrt(v)"),
    ("sin", Fun::Sin, 1, 1, "sin(radians)"),
    ("cos", Fun::Cos, 1, 1, "cos(radians)"),
    ("tan", Fun::Tan, 1, 1, "tan(radians)"),
    ("asin", Fun::Asin, 1, 1, "asin(v)"),
    ("acos", Fun::Acos, 1, 1, "acos(v)"),
    ("atan", Fun::Atan, 1, 1, "atan(v)"),
    ("exp", Fun::Exp, 1, 1, "exp(v)"),
    ("log", Fun::Log, 1, 1, "log(v)"),
    ("floor", Fun::Floor, 1, 1, "floor(v)"),
    ("ceil", Fun::Ceil, 1, 1, "ceil(v)"),
    ("round", Fun::Round, 1, 1, "round(v)"),
    ("sign", Fun::Sign, 1, 1, "sign(v)"),
    ("fract", Fun::Fract, 1, 1, "fract(v)"),
    ("atan2", Fun::Atan2, 2, 2, "atan2(y, x)"),
    ("pow", Fun::Pow, 2, 2, "pow(v, e)"),
    ("min", Fun::Min, 1, 16, "min(a, b, ...) or min(v for a, b in LIST)"),
    ("max", Fun::Max, 1, 16, "max(a, b, ...) or max(v for a, b in LIST)"),
    ("hypot", Fun::Hypot, 2, 3, "hypot(a, b[, c])"),
    ("clamp", Fun::Clamp, 1, 3, "clamp(v[, lo, hi])"),
    ("mix", Fun::Mix, 3, 3, "mix(a, b, share)"),
    ("smoothstep", Fun::Smoothstep, 3, 3, "smoothstep(from, to, v)"),
    ("bump", Fun::Bump, 2, 2, "bump(v, width)"),
    ("noise", Fun::Noise, 3, 3, "noise(x, y, z)"),
    ("mottle", Fun::Mottle, 3, 5, "mottle(x, y, z[, seed[, octaves]])"),
    ("folds", Fun::Folds, 3, 4, "folds(x, y, z[, seed])"),
    ("cells", Fun::Cells, 3, 4, "cells(x, y, z[, seed])"),
    ("cell_id", Fun::CellId, 3, 4, "cell_id(x, y, z[, seed])"),
    ("ridges", Fun::Ridges, 2, 6, "ridges(u, v[, pu, pv[, seed[, bend]]])"),
    ("tiled", Fun::Tiled, 2, 6, "tiled(u, v[, pu, pv[, seed[, octaves]]])"),
];

/// Functions that read a list or a field of the script.
const LIST_FUNS: &[(&str, &str)] = &[
    ("table", "table(v, LIST) with rows (v, value)"),
    ("polygon", "polygon(u, v, LIST) with corners (u, v)"),
    ("facets", "facets(u, v, LIST[, pu, pv]) with rows (u0, v0, u1, v1, a, b, c[, a, b, c, ...])"),
    ("facet_id", "facet_id(u, v, LIST[, pu, pv]) with rows (u0, v0, u1, v1, a, b, c[, a, b, c, ...])"),
    ("near", "near(LIST) with rows (x0,y0,z0, x1,y1,z1[, r0, r1[, way0, way1]])"),
    ("along", "along(LIST) with rows (x0,y0,z0, x1,y1,z1[, r0, r1[, way0, way1]])"),
    ("side_u", "side_u(LIST) with rows (x0,y0,z0, x1,y1,z1[, r0, r1[, way0, way1]])"),
    ("side_v", "side_v(LIST) with rows (x0,y0,z0, x1,y1,z1[, r0, r1[, way0, way1]])"),
    ("strokes", "strokes(LIST) with rows (x0,y0,z0, x1,y1,z1, radius, amount)"),
    ("at", "at(FIELD) or at(FIELD, x, y, z)"),
    ("sum", "sum(v for a, b in LIST)"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fold {
    Sum,
    Min,
    Max,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Bin {
    Add, Sub, Mul, Div, Rem, FloorDiv, Pow, Lt, Le, Gt, Ge, Eq, Ne, And, Or,
}

type Slots3 = [usize; 3];

#[derive(Clone)]
enum Term {
    Num(f64),
    Slot(usize),
    Neg(Box<Term>),
    Not(Box<Term>),
    Bin(Bin, Box<Term>, Box<Term>),
    If(Box<Term>, Box<Term>, Box<Term>),
    Call(Fun, Vec<Term>),
    Table(Arc<Curve>, Box<Term>),
    Polygon(Arc<Rows>, Box<Term>, Box<Term>),
    /// Bodies with flat faces: the height of the topmost one, or its number.
    Facets(Arc<Facets>, Box<Term>, Box<Term>, bool),
    Near(Arc<Rows>, Slots3, Ask),
    Strokes(Arc<Rows>, Slots3),
    /// The field, a fingerprint of it and where it is asked.
    Field(Arc<Sdf>, u64, Box<[Term; 3]>),
    Fold(Fold, Arc<Rows>, usize, Box<Term>),
    Block(Vec<(usize, Term)>, Box<Term>),
    /// A value worth remembering: other places and other formulas ask for it at the same point.
    Keep(u64, Box<Term>),
}

/// A compiled formula.
#[derive(Clone)]
pub struct Formula {
    root: Term,
    /// As it was written, for reports, and a fingerprint of everything it names.
    src: String,
    print: u64,
    normal: bool,
    ao: bool,
}

impl std::fmt::Debug for Formula {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "\"{}\"#{:x}", self.src, self.print)
    }
}

impl PartialEq for Formula {
    fn eq(&self, o: &Self) -> bool {
        self.print == o.print && self.src == o.src
    }
}

/// A smooth curve through points that never swings past them (monotone cubic).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Curve {
    x: Vec<f64>,
    y: Vec<f64>,
    slope: Vec<f64>,
}

impl Curve {
    pub(crate) fn new(rows: &Rows) -> Result<Self, String> {
        if rows.width != 2 {
            return Err(format!("table() needs rows (v, value), these have {} numbers", rows.width));
        }
        let mut p: Vec<(f64, f64)> = rows.iter().map(|r| (r[0], r[1])).collect();
        p.sort_by(|a, b| a.0.total_cmp(&b.0));
        if p.windows(2).any(|w| w[1].0 - w[0].0 <= 0.0) {
            return Err("table() needs rows with different first numbers".into());
        }
        let (x, y): (Vec<f64>, Vec<f64>) = p.into_iter().unzip();
        let n = x.len();
        let mut slope = vec![0.0; n];
        if n > 1 {
            let rise = |i: usize| (y[i + 1] - y[i]) / (x[i + 1] - x[i]);
            slope[0] = rise(0);
            slope[n - 1] = rise(n - 2);
            for i in 1..n - 1 {
                let (a, b) = (rise(i - 1), rise(i));
                if a * b > 0.0 {
                    let (h0, h1) = (x[i] - x[i - 1], x[i + 1] - x[i]);
                    let (w0, w1) = (2.0 * h1 + h0, h1 + 2.0 * h0);
                    slope[i] = (w0 + w1) / (w0 / a + w1 / b);
                }
            }
        }
        Ok(Self { x, y, slope })
    }

    /// Level before the first and after the last point.
    pub(crate) fn at(&self, v: f64) -> f64 {
        let n = self.x.len();
        if n == 1 || v <= self.x[0] {
            return self.y[0];
        }
        if v >= self.x[n - 1] {
            return self.y[n - 1];
        }
        let i = self.x.partition_point(|x| *x <= v) - 1;
        let h = self.x[i + 1] - self.x[i];
        let t = (v - self.x[i]) / h;
        let (t2, t3) = (t * t, t * t * t);
        self.y[i] * (2.0 * t3 - 3.0 * t2 + 1.0) + self.slope[i] * h * (t3 - 2.0 * t2 + t) + self.y[i + 1] * (3.0 * t2 - 2.0 * t3) + self.slope[i + 1] * h * (t3 - t2)
    }
}

pub(crate) fn smoothstep(a: f64, b: f64, v: f64) -> f64 {
    if a == b {
        return if v < a { 0.0 } else { 1.0 };
    }
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hash3(i: i64, j: i64, k: i64, seed: i64) -> u64 {
    let mut h = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (j as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f) ^ (k as u64).wrapping_mul(0x1656_67b1_9e37_79f9) ^ (seed as u64).wrapping_mul(0x27d4_eb2f_1656_67c5);
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

/// A smooth random value 0..1 that changes over a length of about 1.
fn value_noise(p: [f64; 3], seed: i64) -> f64 {
    let f = p.map(f64::floor);
    let t = [p[0] - f[0], p[1] - f[1], p[2] - f[2]].map(|t| t * t * (3.0 - 2.0 * t));
    let c = f.map(|v| v as i64);
    let mut out = 0.0;
    for m in 0..8i64 {
        let b = [m & 1, m >> 1 & 1, m >> 2 & 1];
        let w = (0..3).fold(1.0, |w, a| w * if b[a] == 1 { t[a] } else { 1.0 - t[a] });
        out += w * ((hash3(c[0] + b[0], c[1] + b[1], c[2] + b[2], seed) >> 40) as f64 / 16_777_215.0);
    }
    out
}

/// Round cells about 1 wide: how far the nearest border is (0 in the groove, up to about 0.6 in
/// the middle), and a random number 0..1 of the cell.
fn cell(p: [f64; 3], seed: i64) -> (f64, f64) {
    let c = p.map(|v| v.floor() as i64);
    let (mut f1, mut f2, mut id) = (f64::INFINITY, f64::INFINITY, 0u64);
    for i in -1..=1i64 {
        for j in -1..=1i64 {
            for k in -1..=1i64 {
                let h = hash3(c[0] + i, c[1] + j, c[2] + k, seed);
                let r = |s: u32| (h >> s & 0xffff) as f64 / 65_535.0;
                let d = [(c[0] + i) as f64 + r(0) - p[0], (c[1] + j) as f64 + r(16) - p[1], (c[2] + k) as f64 + r(32) - p[2]];
                let d = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                if d < f1 {
                    (f2, f1, id) = (f1, d, h);
                } else if d < f2 {
                    f2 = d;
                }
            }
        }
    }
    (f2.sqrt() - f1.sqrt(), (id >> 48) as f64 / 65_535.0)
}

/// How long the piece of a ridge is that one wave of [`ridges`] makes, in widths of a ridge.
const RIDGE_LONG: f64 = 3.0;

/// Ridges about 1 wide that run along v, 0 in the furrow and 1 on the crest. They fork, join and
/// run out, as bark, wrinkled skin and wind ripples do: short waves of about the same direction
/// are laid over each other and only the phase of their sum counts. `bend` is how far the
/// direction of a wave may turn (radians), `period` after which u and v repeat (0: never).
fn ridges(q: [f64; 2], period: [f64; 2], seed: i64, bend: f64) -> f64 {
    // Whole cells in the period, each about 1 by RIDGE_LONG.
    let whole = [0, 1].map(|a| {
        let size = if a == 0 { 1.0 } else { RIDGE_LONG };
        let n = if period[a] > 0.0 { (period[a] / size).round().fmax(1.0) } else { 0.0 };
        (n as i64, if n > 0.0 { period[a] / n } else { size })
    });
    let c = [0, 1].map(|a| (q[a] / whole[a].1).floor() as i64);
    let (mut re, mut im) = (0.0, 0.0);
    for i in -2..=2i64 {
        for j in -2..=2i64 {
            let at = [c[0].saturating_add(i), c[1].saturating_add(j)];
            let id = [0, 1].map(|a| if whole[a].0 > 0 { at[a].rem_euclid(whole[a].0) } else { at[a] });
            for k in 0..2 {
                let h = hash3(id[0], id[1], k, seed);
                let r = |s: u32| (h >> s & 0xffff) as f64 / 65_536.0;
                let d = [0, 1].map(|a| q[a] - (at[a] as f64 + r(16 * a as u32)) * whole[a].1);
                let far = (d[0] * d[0] + d[1] * d[1] / (RIDGE_LONG * RIDGE_LONG)) / 4.0;
                if far < 1.0 {
                    let w = (1.0 - far) * (1.0 - far);
                    let (s, c) = ((2.0 * r(32) - 1.0) * bend).fsin_cos();
                    let (s, c) = (std::f64::consts::TAU * (c * d[0] + s * d[1] + r(48))).fsin_cos();
                    (re, im) = (re + w * w * c, im + w * w * s);
                }
            }
        }
    }
    let all = re.fhypot(im);
    if all > 0.0 { 0.5 + 0.5 * re / all } else { 0.0 }
}

/// The noise of the script in a plane, 0..1, that repeats after the whole numbers `period` (0: never).
fn tiled(q: [f64; 2], period: [f64; 2], seed: i64, octaves: f64) -> f64 {
    let [pu, pv] = period.map(|p| p.fmax(0.0).round() as i64);
    crate::noise::fbm_tiled(Vec3::new(q[0], q[1], 0.37), octaves.fmax(1.0).fmin(8.0) as usize, 0.5, seed as u64, [pu, pv, 0])
}

/// Signed distance to a closed outline, negative inside.
pub(crate) fn polygon(u: f64, v: f64, n: usize, at: impl Fn(usize) -> (f64, f64)) -> f64 {
    let (mut best, mut inside) = (f64::INFINITY, false);
    let mut b = at(n - 1);
    for i in 0..n {
        let a = at(i);
        let (ex, ey, wx, wy) = (b.0 - a.0, b.1 - a.1, u - a.0, v - a.1);
        let t = ((wx * ex + wy * ey) / (ex * ex + ey * ey).fmax(1e-300)).clamp(0.0, 1.0);
        let (dx, dy) = (wx - ex * t, wy - ey * t);
        best = best.fmin(dx * dx + dy * dy);
        if (a.1 > v) != (b.1 > v) && u < ex * wy / ey + a.0 {
            inside = !inside;
        }
        b = a;
    }
    if inside { -best.sqrt() } else { best.sqrt() }
}

/// Squared distance to a segment and how far along it.
fn segment(p: [f64; 3], r: &[f64]) -> (f64, f64) {
    let b = [r[3] - r[0], r[4] - r[1], r[5] - r[2]];
    let q = [p[0] - r[0], p[1] - r[1], p[2] - r[2]];
    let t = ((q[0] * b[0] + q[1] * b[1] + q[2] * b[2]) / (b[0] * b[0] + b[1] * b[1] + b[2] * b[2]).fmax(1e-300)).clamp(0.0, 1.0);
    let e = [q[0] - t * b[0], q[1] - t * b[1], q[2] - t * b[2]];
    (e[0] * e[0] + e[1] * e[1] + e[2] * e[2], t)
}

/// Soft strokes `(x0,y0,z0, x1,y1,z1, radius, amount)` added up: muscles, folds, brows.
fn strokes(rows: &Rows, p: [f64; 3]) -> f64 {
    let mut out = 0.0;
    for r in rows.iter() {
        let (d, r2) = (segment(p, r).0, r[6] * r[6]);
        if d < 9.0 * r2 {
            out += r[7] * (-d / r2).fexp();
        }
    }
    out
}

/// Values of one point that several terms ask for, of all formulas asked about it in turn: thirty
/// layers of paint that read one field ask it once. A full table forgets, which only costs time.
struct Memo {
    point: [u64; 8],
    turn: u32,
    cells: Vec<(u64, u32, f64)>,
}

const MEMO: usize = 1024;

impl Memo {
    fn new() -> Self {
        Self { point: [0; 8], turn: 0, cells: vec![(0, 0, 0.0); MEMO] }
    }
    fn go_to(&mut self, q: &[f64]) {
        let bits: [u64; 8] = std::array::from_fn(|i| q[i].to_bits());
        if self.turn == 0 || bits != self.point {
            self.point = bits;
            self.turn = self.turn.wrapping_add(1);
            if self.turn == 0 {
                self.cells.fill((0, 0, 0.0));
                self.turn = 1;
            }
        }
    }
}

std::thread_local! {
    /// One table per formula that is being worked out: a field in a formula may hold a formula.
    static MEMOS: std::cell::RefCell<Vec<Memo>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct State {
    slots: [f64; SLOTS],
    memo: Memo,
}

impl std::ops::Index<usize> for State {
    type Output = f64;
    fn index(&self, i: usize) -> &f64 {
        &self.slots[i]
    }
}

fn mixed(h: u64, v: u64) -> u64 {
    let h = (h ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (h ^ (h >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9) ^ (h >> 32)
}

/// What a term is worth: a fingerprint of its value as a function of the point (none when it
/// changes with the row of a loop round it), and about how long it takes.
type Worth = (Option<u64>, u32);

/// Takes longer than remembering it.
const COSTLY: u32 = 12;

impl Term {
    /// Wraps what is worth remembering; `env` holds the fingerprints of the named values.
    fn remember(self, env: &mut [Option<u64>; SLOTS]) -> (Term, Worth) {
        fn all(tag: u64, parts: &[Worth]) -> Worth {
            let key = parts.iter().try_fold(mixed(0x51, tag), |h, w| Some(mixed(h, w.0?)));
            (key, parts.iter().map(|w| w.1).fold(1, u32::saturating_add))
        }
        let one = |t: Box<Term>, env: &mut _| {
            let (t, w) = t.remember(env);
            (Box::new(t), w)
        };
        let data = |r: &[f64]| r.iter().fold(r.len() as u64, |h, v| mixed(h, v.to_bits()));
        let (t, w, dear) = match self {
            Term::Num(v) => (Term::Num(v), (Some(mixed(1, v.to_bits())), 0), false),
            Term::Slot(i) => (Term::Slot(i), (env[i], 0), false),
            Term::Neg(a) => {
                let (a, w) = one(a, env);
                (Term::Neg(a), all(2, &[w]), false)
            }
            Term::Not(a) => {
                let (a, w) = one(a, env);
                (Term::Not(a), all(3, &[w]), false)
            }
            Term::Bin(op, a, b) => {
                let ((a, v), (b, w)) = (one(a, env), one(b, env));
                (Term::Bin(op, a, b), all(100 + op as u64, &[v, w]), false)
            }
            Term::If(c, a, b) => {
                let ((c, u), (a, v), (b, w)) = (one(c, env), one(a, env), one(b, env));
                (Term::If(c, a, b), all(4, &[u, v, w]), false)
            }
            Term::Call(f, args) => {
                let (args, w): (Vec<Term>, Vec<Worth>) = args.into_iter().map(|a| a.remember(env)).unzip();
                let mut w = all(200 + f as u64, &w);
                let noise = matches!(f, Fun::Noise | Fun::Mottle | Fun::Folds | Fun::Cells | Fun::CellId | Fun::Ridges | Fun::Tiled);
                w.1 = w.1.saturating_add(if noise { 2 * COSTLY } else { 2 });
                (Term::Call(f, args), w, noise)
            }
            Term::Table(c, v) => {
                let (v, w) = one(v, env);
                let print = mixed(data(&c.x), data(&c.y));
                (Term::Table(c, v), all(5, &[w, (Some(print), 4)]), false)
            }
            Term::Polygon(r, u, v) => {
                let ((u, a), (v, b)) = (one(u, env), one(v, env));
                let own = (Some(data(&r.data)), r.len() as u32);
                (Term::Polygon(r, u, v), all(6, &[a, b, own]), true)
            }
            Term::Facets(f, u, v, id) => {
                let ((u, a), (v, b)) = (one(u, env), one(v, env));
                let (rows, period) = f.data();
                let own = (Some(mixed(data(rows), data(&period))), 8 + 2 * f.load() as u32);
                (Term::Facets(f, u, v, id), all(23 + u64::from(id), &[a, b, own]), true)
            }
            Term::Near(r, at, ask) => {
                let own = (Some(data(&r.data)), 2 * r.len() as u32);
                let w = all(match ask { Ask::Distance => 7, Ask::Way => 8, Ask::SideU => 21, Ask::SideV => 22 }, &[own, (env[at[0]], 0), (env[at[1]], 0), (env[at[2]], 0)]);
                (Term::Near(r, at, ask), w, true)
            }
            Term::Strokes(r, at) => {
                let own = (Some(data(&r.data)), 2 * r.len() as u32);
                (Term::Strokes(r, at), all(9, &[own, (env[at[0]], 0), (env[at[1]], 0), (env[at[2]], 0)]), true)
            }
            Term::Field(f, print, at) => {
                let mut ws = vec![(Some(print), 100 * COSTLY)];
                let at = at.map(|t| {
                    let (t, w) = t.remember(env);
                    ws.push(w);
                    t
                });
                (Term::Field(f, print, Box::new(at)), all(10, &ws), true)
            }
            Term::Fold(kind, rows, first, body) => {
                let cols = first..first + rows.width;
                let before = env[cols.clone()].to_vec();
                env[cols.clone()].fill(None);
                let (body, mut w) = one(body, env);
                // The same loop over the same rows has the same value: read the columns as such.
                if w.0.is_none() {
                    for (k, c) in cols.clone().enumerate() {
                        env[c] = Some(mixed(0xc01, k as u64));
                    }
                    w.0 = body.print(env);
                }
                env[cols].copy_from_slice(&before);
                let own = (Some(mixed(data(&rows.data), rows.width as u64)), 0);
                let mut all = all(20 + kind as u64, &[w, own]);
                all.1 = all.1.saturating_mul(rows.len() as u32);
                (Term::Fold(kind, rows, first, body), all, true)
            }
            Term::Block(steps, last) => {
                let mut cost = 0u32;
                let steps = steps
                    .into_iter()
                    .map(|(i, t)| {
                        let (t, w) = t.remember(env);
                        env[i] = w.0;
                        cost = cost.saturating_add(w.1);
                        (i, t)
                    })
                    .collect();
                let (last, w) = one(last, env);
                (Term::Block(steps, last), (w.0, cost.saturating_add(w.1)), true)
            }
            // The place of a formula read inside this one.
            Term::Keep(_, t) => {
                let (t, w) = one(t, env);
                if let Term::Keep(..) = *t {
                    return (*t, w);
                }
                (*t, w, true)
            }
        };
        match w {
            (Some(k), cost) if dear && cost >= COSTLY => (Term::Keep(k, Box::new(t)), (Some(k), 1)),
            _ => (t, w),
        }
    }

    /// The fingerprint alone, of a term that is ready.
    fn print(&self, env: &mut [Option<u64>; SLOTS]) -> Option<u64> {
        self.clone().remember(env).1 .0
    }

    fn eval(&self, s: &mut State) -> f64 {
        match self {
            Term::Num(v) => *v,
            Term::Slot(i) => s[*i],
            Term::Neg(a) => -a.eval(s),
            Term::Not(a) => f64::from(a.eval(s) == 0.0),
            Term::Bin(op, a, b) => {
                let a = a.eval(s);
                match op {
                    Bin::And if a == 0.0 => return 0.0,
                    Bin::Or if a != 0.0 => return 1.0,
                    // Most of a mask is empty: nothing times anything needs no second half.
                    Bin::Mul if a == 0.0 => return 0.0,
                    _ => {}
                }
                let b = b.eval(s);
                match op {
                    Bin::Add => a + b,
                    Bin::Sub => a - b,
                    Bin::Mul => a * b,
                    Bin::Div => a / b,
                    Bin::Rem => a - b * (a / b).floor(),
                    Bin::FloorDiv => (a / b).floor(),
                    Bin::Pow => power(a, b),
                    Bin::Lt => f64::from(a < b),
                    Bin::Le => f64::from(a <= b),
                    Bin::Gt => f64::from(a > b),
                    Bin::Ge => f64::from(a >= b),
                    Bin::Eq => f64::from(a == b),
                    Bin::Ne => f64::from(a != b),
                    Bin::And | Bin::Or => f64::from(b != 0.0),
                }
            }
            Term::If(c, a, b) => if c.eval(s) != 0.0 { a.eval(s) } else { b.eval(s) },
            Term::Call(f, a) => call(*f, a, s),
            Term::Table(c, v) => c.at(v.eval(s)),
            Term::Polygon(r, u, v) => {
                let (u, v) = (u.eval(s), v.eval(s));
                polygon(u, v, r.len(), |i| (r.data[2 * i], r.data[2 * i + 1]))
            }
            Term::Facets(f, u, v, id) => {
                let q = [u.eval(s), v.eval(s)];
                if *id { f.id(q) } else { f.at(q).0 }
            }
            Term::Near(rows, at, ask) => {
                let p = at.map(|i| s[i]);
                match ask {
                    Ask::Distance => rows.limb(p).0,
                    Ask::Way => rows.limb(p).1,
                    Ask::SideU => rows.sides(p).0,
                    Ask::SideV => rows.sides(p).1,
                }
            }
            Term::Strokes(rows, at) => strokes(rows, at.map(|i| s[i])),
            Term::Field(f, _, at) => {
                let p = Vec3::new(at[0].eval(s), at[1].eval(s), at[2].eval(s));
                f.at(p)
            }
            Term::Fold(kind, rows, first, body) => {
                let mut out = match kind {
                    Fold::Sum => 0.0,
                    Fold::Min => f64::INFINITY,
                    Fold::Max => f64::NEG_INFINITY,
                };
                for r in rows.iter() {
                    s.slots[*first..first + r.len()].copy_from_slice(r);
                    let v = body.eval(s);
                    out = match kind {
                        Fold::Sum => out + v,
                        Fold::Min => out.fmin(v),
                        Fold::Max => out.fmax(v),
                    };
                }
                out
            }
            Term::Block(steps, last) => {
                for (i, t) in steps {
                    s.slots[*i] = t.eval(s);
                }
                last.eval(s)
            }
            Term::Keep(key, t) => {
                let (home, turn) = (*key as usize % MEMO, s.memo.turn);
                for k in 0..4 {
                    let c = s.memo.cells[(home + k) % MEMO];
                    if c.1 != turn {
                        break;
                    }
                    if c.0 == *key {
                        return c.2;
                    }
                }
                let v = t.eval(s);
                let free = (0..4).map(|k| (home + k) % MEMO).find(|i| s.memo.cells[*i].1 != turn).unwrap_or(home);
                s.memo.cells[free] = (*key, turn, v);
                v
            }
        }
    }
}

fn power(a: f64, e: f64) -> f64 {
    if e == 2.0 {
        a * a
    } else if e == 3.0 {
        a * a * a
    } else if e == 0.5 {
        a.sqrt()
    } else {
        a.fpowf(e)
    }
}

fn call(f: Fun, a: &[Term], s: &mut State) -> f64 {
    let v = a[0].eval(s);
    let mut or = |i: usize, d: f64| a.get(i).map_or(d, |t| t.eval(s));
    match f {
        Fun::Abs => v.abs(),
        Fun::Sqrt => v.fmax(0.0).sqrt(),
        Fun::Sin => v.fsin(),
        Fun::Cos => v.fcos(),
        Fun::Tan => v.ftan(),
        Fun::Asin => v.clamp(-1.0, 1.0).fasin(),
        Fun::Acos => v.clamp(-1.0, 1.0).facos(),
        Fun::Atan => v.fatan(),
        Fun::Exp => v.fexp(),
        Fun::Log => v.fln(),
        Fun::Floor => v.floor(),
        Fun::Ceil => v.ceil(),
        Fun::Round => v.round(),
        Fun::Sign => if v > 0.0 { 1.0 } else if v < 0.0 { -1.0 } else { 0.0 },
        Fun::Fract => v - v.floor(),
        Fun::Atan2 => v.fatan2(or(1, 0.0)),
        Fun::Pow => power(v, or(1, 1.0)),
        Fun::Min => (1..a.len()).fold(v, |m, i| m.fmin(or(i, m))),
        Fun::Max => (1..a.len()).fold(v, |m, i| m.fmax(or(i, m))),
        Fun::Hypot => {
            let (b, c) = (or(1, 0.0), or(2, 0.0));
            (v * v + b * b + c * c).sqrt()
        }
        Fun::Clamp => {
            let (lo, hi) = (or(1, 0.0), or(2, 1.0));
            v.fmax(lo).fmin(hi)
        }
        Fun::Mix => {
            let (b, t) = (or(1, 0.0), or(2, 0.0));
            v + (b - v) * t
        }
        Fun::Smoothstep => {
            let (b, x) = (or(1, 1.0), or(2, 0.0));
            smoothstep(v, b, x)
        }
        Fun::Bump => {
            let t = v / or(1, 1.0);
            if t.abs() > 6.0 { 0.0 } else { (-t * t).fexp() }
        }
        Fun::Ridges | Fun::Tiled => {
            let (q, period, seed) = ([v, or(1, 0.0)], [or(2, 0.0), or(3, 0.0)], or(4, 0.0) as i64);
            if !q.iter().chain(&period).all(|c| c.is_finite()) {
                return 0.0;
            }
            if f == Fun::Ridges {
                return ridges(q, period, seed, or(5, 0.25));
            }
            tiled(q, period, seed, or(5, 1.0))
        }
        Fun::Noise | Fun::Folds | Fun::Mottle | Fun::Cells | Fun::CellId => {
            let p = [v, or(1, 0.0), or(2, 0.0)];
            if !p.iter().all(|c| c.is_finite()) {
                return 0.0;
            }
            let seed = or(3, 0.0) as i64;
            match f {
                // The noise of the script itself, 0..1.
                Fun::Noise => crate::noise::fbm(Vec3::new(p[0], p[1], p[2]), 1, 0.5, 0),
                Fun::Folds => 1.0 - (2.0 * value_noise(p, seed) - 1.0).abs(),
                Fun::Cells => cell(p, seed).0,
                Fun::CellId => cell(p, seed).1,
                _ => {
                    let n = or(4, 1.0).fmax(1.0).fmin(8.0) as i64;
                    let (mut sum, mut all, mut w, mut k) = (0.0, 0.0, 1.0, 1.0);
                    for o in 0..n {
                        sum += w * value_noise(p.map(|c| c * k), seed + 101 * o);
                        all += w;
                        w *= 0.5;
                        k *= 2.03;
                    }
                    sum / all
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Name(String),
    Op(&'static str),
    Step,
    End,
}

const OPS: [&str; 20] = ["**", "//", "<=", ">=", "==", "!=", "+", "-", "*", "/", "%", "<", ">", "(", ")", ",", "=", "[", "]", ":"];

fn tokens(src: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = src.chars().collect();
    let (mut i, mut depth, mut out) = (0, 0i32, Vec::new());
    while i < c.len() {
        let ch = c[i];
        if ch == ';' || (ch == '\n' && depth == 0) {
            out.push(Tok::Step);
            i += 1;
        } else if ch.is_whitespace() {
            i += 1;
        } else if ch == '#' {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let from = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.' || (matches!(c[i], 'e' | 'E') && c.get(i + 1).is_some_and(|d| d.is_ascii_digit() || matches!(d, '+' | '-')))) {
                i += if matches!(c[i], 'e' | 'E') { 2 } else { 1 };
            }
            let t: String = c[from..i.min(c.len())].iter().collect();
            out.push(Tok::Num(t.parse().map_err(|_| format!("'{t}' is not a number"))?));
        } else if ch.is_alphabetic() || ch == '_' {
            let from = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push(Tok::Name(c[from..i].iter().collect()));
        } else {
            let two: String = c[i..(i + 2).min(c.len())].iter().collect();
            let op = OPS.iter().find(|o| **o == two).or_else(|| OPS.iter().find(|o| o.len() == 1 && o.starts_with(ch)));
            let op = op.ok_or_else(|| format!("unexpected '{ch}'"))?;
            depth += i32::from(*op == "(") - i32::from(*op == ")");
            i += op.len();
            out.push(Tok::Op(op));
        }
    }
    out.push(Tok::End);
    Ok(out)
}

struct Reader<'a> {
    toks: Vec<Tok>,
    pos: usize,
    names: Vec<(String, usize)>,
    free: usize,
    depth: usize,
    terms: usize,
    print: u64,
    normal: bool,
    ao: bool,
    /// Fingerprints of the fields read so far, by address.
    fields: Vec<(*const Sdf, u64)>,
    /// The formulas of the script that are being read, outermost first.
    open: Vec<String>,
    find: &'a mut dyn FnMut(&str) -> Option<Named>,
}

impl Formula {
    /// `find` looks a name up in the script; names of the point and of steps come first.
    pub fn parse(src: &str, find: &mut dyn FnMut(&str) -> Option<Named>) -> Result<Self, String> {
        let names = POINT.iter().enumerate().map(|(i, n)| (n.to_string(), i)).collect();
        let mut r = Reader { toks: tokens(src)?, pos: 0, names, free: POINT.len(), depth: 0, terms: 0, print: 0, normal: false, ao: false, fields: Vec::new(), open: Vec::new(), find };
        let root = r.block()?;
        let mut env = [None; SLOTS];
        for (i, e) in env.iter_mut().enumerate().take(POINT.len()) {
            *e = Some(mixed(0x9017, i as u64));
        }
        let root = root.remember(&mut env).0;
        Ok(Self { root, src: src.to_string(), print: r.print, normal: r.normal, ao: r.ao })
    }

    pub fn eval(&self, q: &Point) -> f64 {
        let q = [q.p.x, q.p.y, q.p.z, q.n.x, q.n.y, q.n.z, q.d, q.ao];
        let mut s = State { slots: [0.0; SLOTS], memo: MEMOS.with_borrow_mut(Vec::pop).unwrap_or_else(Memo::new) };
        s.slots[..8].copy_from_slice(&q);
        s.memo.go_to(&q);
        let v = self.root.eval(&mut s);
        MEMOS.with_borrow_mut(|m| m.push(s.memo));
        v
    }

    /// Does it ask for the normal of the surface?
    pub fn uses_normal(&self) -> bool {
        self.normal
    }

    /// Does it ask how hidden the place is?
    pub fn uses_ao(&self) -> bool {
        self.ao
    }

    pub fn source(&self) -> &str {
        &self.src
    }
}

impl Reader<'_> {
    fn peek(&self) -> &Tok {
        &self.toks[self.pos]
    }
    fn next(&mut self) -> Tok {
        let t = self.toks[self.pos].clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }
    fn is(&self, op: &str) -> bool {
        matches!(self.peek(), Tok::Op(o) if *o == op)
    }
    fn word(&self, w: &str) -> bool {
        matches!(self.peek(), Tok::Name(n) if n == w)
    }
    fn take(&mut self, op: &str) -> bool {
        let yes = self.is(op);
        if yes {
            self.next();
        }
        yes
    }
    fn want(&mut self, op: &str) -> Result<(), String> {
        if self.take(op) {
            Ok(())
        } else {
            Err(format!("expected '{op}', found {}", shown(self.peek())))
        }
    }
    fn mark(&mut self, v: u64) {
        self.print = (self.print ^ v).wrapping_mul(0x0000_0100_0000_01b3).rotate_left(17);
    }
    fn slot(&mut self, name: &str) -> Result<usize, String> {
        if self.free >= SLOTS || self.names.len() > 4 * SLOTS {
            return Err(format!("too many named values (at most {})", SLOTS - POINT.len()));
        }
        self.free += 1;
        self.names.push((name.to_string(), self.free - 1));
        Ok(self.free - 1)
    }
    fn look(&self, name: &str) -> Option<usize> {
        self.names.iter().rev().find(|(n, _)| n == name).map(|n| n.1)
    }
    fn point(&self) -> Slots3 {
        ["x", "y", "z"].map(|n| self.look(n).unwrap_or(0))
    }

    /// `name = value` steps and the value of the last line; the names end with the block.
    fn block(&mut self) -> Result<Term, String> {
        let outer = self.names.len();
        let mut steps = Vec::new();
        loop {
            while *self.peek() == Tok::Step {
                self.next();
            }
            let step = match (self.peek(), self.toks.get(self.pos + 1)) {
                (Tok::Name(n), Some(Tok::Op("="))) => Some(n.clone()),
                _ => None,
            };
            let Some(name) = step else { break };
            self.pos += 2;
            // The value reads the names as they were: `x = abs(x)`.
            let v = self.value()?;
            let i = self.slot(&name)?;
            steps.push((i, v));
            if !matches!(self.peek(), Tok::Step | Tok::End) {
                return Err(format!("expected ';' or a new line after {name} = ..., found {}", shown(self.peek())));
            }
        }
        if *self.peek() == Tok::End {
            return Err(if steps.is_empty() { "the formula is empty".into() } else { "the last line must be a value, not name = value".into() });
        }
        let last = self.value()?;
        while *self.peek() == Tok::Step {
            self.next();
        }
        if *self.peek() != Tok::End {
            return Err(format!("unexpected {} after the value", shown(self.peek())));
        }
        self.names.truncate(outer);
        Ok(if steps.is_empty() { last } else { Term::Block(steps, Box::new(last)) })
    }

    fn value(&mut self) -> Result<Term, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("nested too deeply".into());
        }
        let a = self.level(0)?;
        let out = if self.word("if") {
            self.next();
            let c = self.level(0)?;
            if !self.word("else") {
                return Err(format!("expected 'else', found {}", shown(self.peek())));
            }
            self.next();
            Term::If(Box::new(c), Box::new(a), Box::new(self.value()?))
        } else {
            a
        };
        self.depth -= 1;
        Ok(out)
    }

    /// Two-sided operators, weakest first.
    fn level(&mut self, l: usize) -> Result<Term, String> {
        const LEVELS: [&[(&str, Bin)]; 5] = [
            &[("or", Bin::Or)],
            &[("and", Bin::And)],
            &[("<=", Bin::Le), (">=", Bin::Ge), ("==", Bin::Eq), ("!=", Bin::Ne), ("<", Bin::Lt), (">", Bin::Gt)],
            &[("+", Bin::Add), ("-", Bin::Sub)],
            &[("*", Bin::Mul), ("//", Bin::FloorDiv), ("/", Bin::Div), ("%", Bin::Rem)],
        ];
        if l == LEVELS.len() {
            return self.unary();
        }
        if l == 2 && self.word("not") {
            self.next();
            return Ok(Term::Not(Box::new(self.level(2)?)));
        }
        let mut a = self.level(l + 1)?;
        let mut chain: Option<Term> = None;
        while let Some((_, op)) = LEVELS[l].iter().find(|(o, _)| self.is(o) || (l < 2 && self.word(o))) {
            self.next();
            self.count()?;
            let b = self.level(l + 1)?;
            let pair = Term::Bin(*op, Box::new(a.clone()), Box::new(b.clone()));
            if l == 2 {
                // `1 < x < 2` holds when both do.
                chain = Some(match chain {
                    Some(c) => Term::Bin(Bin::And, Box::new(c), Box::new(pair)),
                    None => pair,
                });
                a = b;
            } else {
                a = pair;
            }
        }
        Ok(chain.unwrap_or(a))
    }

    fn unary(&mut self) -> Result<Term, String> {
        if self.take("-") {
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return Err("nested too deeply".into());
            }
            let v = self.unary()?;
            self.depth -= 1;
            return Ok(if let Term::Num(n) = v { Term::Num(-n) } else { Term::Neg(Box::new(v)) });
        }
        if self.take("+") {
            return self.unary();
        }
        let a = self.atom()?;
        if self.take("**") {
            let e = self.unary()?;
            return Ok(Term::Bin(Bin::Pow, Box::new(a), Box::new(e)));
        }
        Ok(a)
    }

    fn count(&mut self) -> Result<(), String> {
        self.terms += 1;
        if self.terms > MAX_TERMS {
            return Err(format!("longer than {MAX_TERMS} terms"));
        }
        Ok(())
    }

    fn atom(&mut self) -> Result<Term, String> {
        self.count()?;
        match self.next() {
            Tok::Num(v) => Ok(Term::Num(v)),
            Tok::Op("(") => {
                let v = self.value()?;
                self.want(")")?;
                Ok(v)
            }
            Tok::Name(n) if self.is("(") => {
                self.next();
                self.function(&n)
            }
            Tok::Name(n) => {
                if let Some(i) = self.look(&n) {
                    self.normal |= (3..6).contains(&i);
                    self.ao |= i == 7;
                    return Ok(Term::Slot(i));
                }
                match (self.find)(&n) {
                    Some(Named::Num(v)) => {
                        self.mark(v.to_bits());
                        Ok(Term::Num(v))
                    }
                    Some(Named::Formula(src)) => self.inside(&n, &src),
                    Some(Named::Rows(_)) => Err(format!("{n} is a list: read it with table(v, {n}), near({n}), strokes({n}) or sum(... for a, b in {n})")),
                    Some(Named::Field(_)) => Err(format!("{n} is a distance field: read it with at({n})")),
                    None if n == "pi" => Ok(Term::Num(std::f64::consts::PI)),
                    None if n == "true" => Ok(Term::Num(1.0)),
                    None if n == "false" => Ok(Term::Num(0.0)),
                    None => Err(format!("unknown name '{n}' (the point is x y z, its normal nx ny nz, the field d; or a variable of the script)")),
                }
            }
            t => Err(format!("expected a value, found {}", shown(&t))),
        }
    }

    /// Another formula of the script, read as if it stood in brackets here.
    fn inside(&mut self, name: &str, src: &str) -> Result<Term, String> {
        if self.open.iter().any(|n| n == name) {
            return Err(format!("formula {name} names itself"));
        }
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("nested too deeply".into());
        }
        self.open.push(name.to_string());
        src.bytes().for_each(|b| self.mark(u64::from(b)));
        let toks = tokens(src).map_err(|e| format!("in {name}: {e}"))?;
        let (outer, pos, free) = (std::mem::replace(&mut self.toks, toks), std::mem::take(&mut self.pos), self.free);
        let v = self.block().map_err(|e| format!("in {name}: {e}"))?;
        // Its named values are done with once it has given its own.
        (self.toks, self.pos, self.free) = (outer, pos, free);
        self.open.pop();
        self.depth -= 1;
        Ok(Term::Keep(0, Box::new(v)))
    }

    fn list(&mut self, what: &str) -> Result<Arc<Rows>, String> {
        match self.next() {
            Tok::Name(n) => match (self.find)(&n) {
                Some(Named::Rows(r)) => {
                    r.data.iter().for_each(|v| self.mark(v.to_bits()));
                    Ok(Arc::new(r))
                }
                _ => Err(format!("{what} needs the name of a list of rows of numbers, {n} is not one")),
            },
            t => Err(format!("{what} needs the name of a list, found {}", shown(&t))),
        }
    }

    fn function(&mut self, name: &str) -> Result<Term, String> {
        let usage = |f: &str| LIST_FUNS.iter().find(|u| u.0 == f).map_or("", |u| u.1);
        match name {
            "table" => {
                let v = self.value()?;
                self.want(",")?;
                let r = self.list("table()")?;
                self.want(")")?;
                return Ok(Term::Table(Arc::new(Curve::new(&r)?), Box::new(v)));
            }
            "polygon" => {
                let u = self.value()?;
                self.want(",")?;
                let v = self.value()?;
                self.want(",")?;
                let r = self.list("polygon()")?;
                self.want(")")?;
                if r.width != 2 || r.len() < 3 {
                    return Err("polygon() needs at least three corners (u, v)".into());
                }
                return Ok(Term::Polygon(r, Box::new(u), Box::new(v)));
            }
            "facets" | "facet_id" => {
                let u = self.value()?;
                self.want(",")?;
                let v = self.value()?;
                self.want(",")?;
                let r = self.list(&format!("{name}()"))?;
                let mut period = [0.0; 2];
                if self.take(",") {
                    for (k, p) in period.iter_mut().enumerate() {
                        if k == 1 {
                            self.want(",")?;
                        }
                        let Term::Num(n) = self.value()? else {
                            return Err(format!("{name}() needs plain numbers as periods"));
                        };
                        *p = n;
                    }
                }
                self.want(")")?;
                return Ok(Term::Facets(Arc::new(Facets::new(r, period)?), Box::new(u), Box::new(v), name == "facet_id"));
            }
            "near" | "along" | "side_u" | "side_v" | "strokes" => {
                let mut r = self.list(&format!("{name}()"))?;
                self.want(")")?;
                if name != "strokes" && r.width == 9 {
                    r = Arc::new(r.of_cones());
                }
                let ok = if name == "strokes" { r.width == 8 } else { matches!(r.width, 6 | 8 | 10) };
                if !ok {
                    return Err(format!("{}, these rows have {} numbers", usage(name), r.width));
                }
                let at = self.point();
                return Ok(if name == "strokes" { Term::Strokes(r, at) } else { Term::Near(r, at, match name { "along" => Ask::Way, "side_u" => Ask::SideU, "side_v" => Ask::SideV, _ => Ask::Distance }) });
            }
            "at" => {
                let (f, print) = match self.next() {
                    Tok::Name(n) => match (self.find)(&n) {
                        Some(Named::Field(f)) => {
                            f.at_ok().map_err(|e| format!("at({n}): {e}"))?;
                            let at = Arc::as_ptr(&f);
                            let print = self.fields.iter().find(|x| x.0 == at).map(|x| x.1).unwrap_or_else(|| {
                                let h = f.describe().bytes().fold(0x000f_1e1d, |h, b| mixed(h, u64::from(b)));
                                self.fields.push((at, h));
                                h
                            });
                            self.mark(print);
                            (f, print)
                        }
                        _ => return Err(format!("at() needs the name of a distance field, {n} is not one")),
                    },
                    t => return Err(format!("at() needs the name of a distance field, found {}", shown(&t))),
                };
                let mut p = self.point().map(Term::Slot);
                if self.take(",") {
                    p[0] = self.value()?;
                    self.want(",")?;
                    p[1] = self.value()?;
                    self.want(",")?;
                    p[2] = self.value()?;
                }
                self.want(")")?;
                return Ok(Term::Field(f, print, Box::new(p)));
            }
            _ => {}
        }
        if let ("sum" | "min" | "max", Some(at)) = (name, self.row_loop()) {
            return self.fold(name, at);
        }
        let Some((_, f, least, most, how)) = FUNS.iter().find(|f| f.0 == name) else {
            let all: Vec<&str> = FUNS.iter().map(|f| f.0).chain(LIST_FUNS.iter().map(|f| f.0)).collect();
            return Err(if name == "sum" { usage("sum").to_string() } else { format!("unknown function '{name}' (there are {})", all.join(", ")) });
        };
        let mut args = vec![self.value()?];
        while self.take(",") {
            args.push(self.value()?);
        }
        self.want(")")?;
        if args.len() < *least || args.len() > *most {
            return Err(format!("{how}: got {} values", args.len()));
        }
        Ok(Term::Call(*f, args))
    }

    /// Where the `for` of this bracket stands, if it has one.
    fn row_loop(&self) -> Option<usize> {
        let mut depth = 0;
        for (i, t) in self.toks.iter().enumerate().skip(self.pos) {
            match t {
                Tok::Op("(") => depth += 1,
                Tok::Op(")") if depth == 0 => return None,
                Tok::Op(")") => depth -= 1,
                Tok::Name(n) if depth == 0 && n == "for" => return Some(i),
                _ => {}
            }
        }
        None
    }

    /// `sum(value for a, b in LIST)`: the names and the list are read before the value.
    fn fold(&mut self, name: &str, at: usize) -> Result<Term, String> {
        let body = std::mem::replace(&mut self.pos, at + 1);
        let mut cols = Vec::new();
        loop {
            match self.next() {
                Tok::Name(n) if n != "in" => cols.push(n),
                t => return Err(format!("{name}(... for a, b in LIST): expected a name, found {}", shown(&t))),
            }
            if !self.take(",") {
                break;
            }
        }
        if !self.word("in") {
            return Err(format!("{name}(... for {} in LIST): expected 'in', found {}", cols.join(", "), shown(self.peek())));
        }
        self.next();
        let rows = self.list(&format!("{name}(... in LIST)"))?;
        if rows.width != cols.len() {
            return Err(format!("{name}(... for {} in LIST): the rows have {} numbers, not {}", cols.join(", "), rows.width, cols.len()));
        }
        self.want(")")?;
        let end = std::mem::replace(&mut self.pos, body);
        let (outer, first) = (self.names.len(), self.free);
        for c in &cols {
            self.slot(c)?;
        }
        let v = self.value()?;
        if self.pos != at {
            return Err(format!("unexpected {} before 'for'", shown(self.peek())));
        }
        self.names.truncate(outer);
        (self.pos, self.free) = (end, first);
        let kind = match name {
            "sum" => Fold::Sum,
            "min" => Fold::Min,
            _ => Fold::Max,
        };
        Ok(Term::Fold(kind, rows, first, Box::new(v)))
    }
}

fn shown(t: &Tok) -> String {
    match t {
        Tok::Num(v) => format!("'{v}'"),
        Tok::Name(n) => format!("'{n}'"),
        Tok::Op(o) => format!("'{o}'"),
        Tok::Step => "';'".into(),
        Tok::End => "the end".into(),
    }
}

/// Every function with how it is written, for the reference.
pub fn functions() -> Vec<&'static str> {
    FUNS.iter().map(|f| f.4).chain(LIST_FUNS.iter().map(|f| f.1)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A limb 4 long and 1 thick in two rows that meet, and a thin one far away.
    fn limbs() -> Rows {
        Rows::new(&[vec![0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 1.0, 1.0], vec![0.0, 0.0, 2.0, 0.0, 0.0, 4.0, 1.0, 1.0], vec![9.0, 0.0, 0.0, 9.0, 0.0, 4.0, 0.05, 0.05]]).unwrap()
    }

    #[test]
    fn a_texture_closes_round_a_limb_and_runs_on_over_its_joints() {
        let rows = limbs();
        let wrap = rows.limb_wrap(0.5).unwrap();
        // 2 pi / 0.5 = 12.6 repeats, made whole; a thin limb still gets one.
        assert_eq!(wrap.repeats, [13.0, 1.0]);
        let (k, mut round) = (24, 0.0);
        for i in 0..k {
            let at = |i: usize, z: f64| {
                let a = std::f64::consts::TAU * i as f64 / k as f64;
                Vec3::new(a.fcos(), a.fsin(), z)
            };
            let uv = wrap.face(&[at(i, 1.9), at(i + 1, 1.9), at(i + 1, 2.1), at(i, 2.1)]);
            let (wide, high) = (uv[1][0] - uv[0][0], uv[3][1] - uv[0][1]);
            assert!((wide - 13.0 / k as f32).abs() < 1e-4, "{uv:?}");
            assert!((high - 0.4).abs() < 1e-4, "{uv:?}");
            round += wide;
        }
        assert!((round - 13.0).abs() < 1e-3);
    }

    #[test]
    fn neighbours_agree_at_their_shared_corners() {
        // The second row turns aside, so the two faces lie beside different rows.
        let rows = Rows::new(&[vec![0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.5, 0.5], vec![0.0, 0.0, 2.0, 1.0, 0.0, 3.5, 0.5, 0.4]]).unwrap();
        let wrap = rows.limb_wrap(1.0).unwrap();
        let (a, b) = (Vec3::new(0.0, -0.5, 2.0), Vec3::new(0.3, -0.4, 2.0));
        let low = wrap.face(&[a, b, Vec3::new(0.3, -0.4, 1.0), Vec3::new(0.0, -0.5, 1.0)]);
        let high = wrap.face(&[a, b, Vec3::new(1.0, -0.4, 3.3), Vec3::new(0.8, -0.5, 3.3)]);
        for c in 0..2 {
            for d in 0..2 {
                let gap = low[c][d] - high[c][d];
                assert!((gap - gap.round()).abs() < 1e-4, "{low:?} {high:?}");
            }
        }
    }

    #[test]
    fn limb_wrap_says_what_it_needs() {
        assert!(Rows::new(&[vec![0.0; 7]]).unwrap().limb_wrap(1.0).is_err());
        assert!(limbs().limb_wrap(0.0).is_err());
    }

    fn at(src: &str, p: [f64; 3]) -> Result<f64, String> {
        let mut find = |n: &str| match n {
            "K" => Some(Named::Num(3.0)),
            "LINE" => Some(Named::Rows(Rows::new(&[vec![0.0, 0.0], vec![1.0, 2.0], vec![2.0, 2.0]]).unwrap())),
            "TRI" => Some(Named::Rows(Rows::new(&[vec![0.0, 0.0], vec![4.0, 0.0], vec![0.0, 4.0]]).unwrap())),
            "BONES" => Some(Named::Rows(Rows::new(&[vec![0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.5, 0.5]]).unwrap())),
            "CHAIN" => Some(Named::Rows(Rows::new(&[vec![0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 5.0, 7.0], vec![0.0, 0.0, 2.0, 0.0, 0.0, 4.0, 0.0, 0.0, 7.0, 9.0]]).unwrap())),
            "WALL" => Some(Named::Rows(Rows::new(&[vec![0.0, 0.0, 2.0, 2.0, 0.0, 0.0, 0.75, 1.0, 0.0, 1.0]]).unwrap())),
            "FAR" => Some(Named::Formula("r = hypot(x, y); r + K".into())),
            "LOOP" => Some(Named::Formula("LOOP + 1".into())),
            _ => None,
        };
        let f = Formula::parse(src, &mut find)?;
        Ok(f.eval(&Point { p: Vec3::new(p[0], p[1], p[2]), ..Default::default() }))
    }

    #[test]
    fn near_and_along_over_a_long_list_find_the_first_nearest_row() {
        let at = |i: usize| (i as f64 * 0.37).fsin() * 3.0;
        let data: Vec<Vec<f64>> = (0..400)
            .map(|i| vec![at(i), at(i + 50), at(i + 90), at(i + 1), at(i + 51), at(i + 91), 0.1, 0.2, i as f64, i as f64 + 1.0])
            .collect();
        let rows = Rows::new(&data).unwrap();
        for k in 0..3000 {
            let p = [at(3 * k) * 1.3, at(5 * k + 7), at(7 * k + 1)];
            let (mut best, mut way) = (f64::INFINITY, 0.0);
            for r in rows.iter() {
                let (d2, t) = segment(p, r);
                let d = d2.sqrt() - (r[6] + (r[7] - r[6]) * t);
                if d < best {
                    (best, way) = (d, r[8] + (r[9] - r[8]) * t);
                }
            }
            let got = rows.limb(p);
            assert_eq!((got.0, got.1), (best, way), "{p:?}");
        }
    }

    /// The list that built a body with `sdf_cones` paints it too: nine numbers a row are in its order.
    #[test]
    fn near_reads_the_rows_of_cones_with_their_blend() {
        let cones = Rows::new(&[vec![0.0, 0.0, 0.0, 0.3, 0.0, 0.0, 2.0, 0.1, 0.05]]).unwrap().of_cones();
        let limb = Rows::new(&[vec![0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.3, 0.1]]).unwrap();
        assert_eq!((cones.width, &cones.data), (limb.width, &limb.data));
        let (d, way, ..) = cones.limb([1.0, 0.0, 1.0]);
        assert!((d - 0.8).abs() < 1e-9 && (way - 0.5).abs() < 1e-9, "{d} {way}");
    }

    /// Around a limb that bends in space the two sides give the distance to its axis, and walking on
    /// beside it they never jump, not even where two rows meet.
    #[test]
    fn sides_run_along_a_bent_limb_without_a_jump() {
        let on = |t: f64| Vec3::new(3.0 * (t * 0.5).fsin(), 3.0 * (t * 0.5).fcos(), 0.8 * t);
        let data: Vec<Vec<f64>> = (0..40).map(|i| (on(i as f64 * 0.3), on(i as f64 * 0.3 + 0.3))).map(|(a, b)| vec![a.x, a.y, a.z, b.x, b.y, b.z]).collect();
        let rows = Rows::new(&data).unwrap();
        let mut last: Option<(f64, f64)> = None;
        for k in 30..1170 {
            let c = on(k as f64 * 0.01);
            let p = (c + Vec3::new(0.0, 0.0, 0.3)).to_array();
            let (u, v) = rows.sides(p);
            assert!(u.fhypot(v) <= rows.limb(p).0 + 1e-9 && u.fhypot(v) > 0.2, "{k}: {u} {v}");
            if let Some((a, b)) = last {
                assert!((u - a).fhypot(v - b) < 0.02, "{k}: from {a} {b} to {u} {v}");
            }
            last = Some((u, v));
        }
    }

    #[test]
    fn reads_like_python() {
        let p = [3.0, -4.0, 1.0];
        for (src, want) in [
            ("1 + 2*3 - 4/2", 5.0),
            ("-2**2", -4.0),
            ("-7 % 3", 2.0),
            ("along(CHAIN)", 6.0),
            ("hypot(side_u(CHAIN), side_v(CHAIN))", 5.0),
            ("x if y > 0 else z", 1.0),
            ("0 < x < 5 and not y > 0", 1.0),
            ("x = abs(y); x + 1", 5.0),
            ("a = x*2\nb = a + 1\nb*K", 21.0),
            ("FAR + 1", 9.0),
            ("smoothstep(1, 0, 0.25)", 0.84375),
            ("table(0.5, LINE) > 0.9", 1.0),
            ("table(9, LINE)", 2.0),
            ("polygon(1, 1, TRI)", -1.0),
            ("near(BONES)", 4.5),
            ("facets(x - 2, 1, WALL)", 0.75),
            ("facets(x - 2 + 4*6, 1, WALL, 6, 0) - facets(x - 2, 1, WALL)", 0.0),
            ("facet_id(x, y, WALL)", -1.0),
            ("sum(a*b for a, b in LINE)", 6.0),
            ("max(b - a for a, b in LINE)", 1.0),
            ("min(x, y, z)", -4.0),
        ] {
            let got = at(src, p).unwrap_or_else(|e| panic!("{src}: {e}"));
            assert!((got - want).abs() < 1e-9, "{src} = {got}, not {want}");
        }
    }

    /// What is remembered between terms, loops and formulas never changes a value.
    #[test]
    fn remembering_changes_nothing() {
        const TEXTS: [(&str, &str); 2] = [("ONE", "mottle(x/w, y, z, 3) * a"), ("SUM", "x = abs(x); sum(ONE for a, w in LIST)")];
        let rows = || Rows::new(&[vec![0.5, 2.0], vec![-1.5, 3.0]]).unwrap();
        let mut find = |n: &str| match n {
            "LIST" => Some(Named::Rows(rows())),
            _ => TEXTS.iter().find(|t| t.0 == n).map(|t| Named::Formula(t.1.into())),
        };
        let mut f = |s: &str| Formula::parse(s, &mut find).unwrap_or_else(|e| panic!("{s}: {e}"));
        let (sum, moved, twice) = (f("SUM"), f("y = y + 1; SUM"), f("a = SUM; x = x + 5; a - SUM"));
        for i in 0..200 {
            let t = i as f64 * 0.31 - 20.0;
            let q = |x: f64, y: f64| Point { p: Vec3::new(x, y, t * 0.7), ..Default::default() };
            let plain = |x: f64, y: f64| {
                let m = |a: f64, w: f64| value_noise([x.abs() / w, y, t * 0.7], 3) * a;
                m(0.5, 2.0) + m(-1.5, 3.0)
            };
            let here = q(t, t * 0.4);
            assert!((sum.eval(&here) - plain(t, t * 0.4)).abs() < 1e-12);
            assert!((moved.eval(&here) - plain(t, t * 0.4 + 1.0)).abs() < 1e-12);
            assert!((twice.eval(&here) - plain(t, t * 0.4) + plain(t + 5.0, t * 0.4)).abs() < 1e-12);
            assert!((sum.eval(&q(t + 1.0, 0.0)) - plain(t + 1.0, 0.0)).abs() < 1e-12);
        }
    }

    #[test]
    fn says_what_is_wrong() {
        for (src, says) in [
            ("", "empty"),
            ("a = 1", "last line must be a value"),
            ("q + 1", "unknown name 'q'"),
            ("LINE + 1", "is a list"),
            ("foo(1)", "unknown function 'foo'"),
            ("sum(a for a in LINE)", "2 numbers, not 1"),
            ("LOOP", "names itself"),
            ("1 2", "after the value"),
            ("smoothstep(1, 2)", "got 2 values"),
        ] {
            let e = at(src, [0.0; 3]).expect_err(src);
            assert!(e.contains(says), "{src}: {e}");
        }
    }

    #[test]
    fn ridges_run_along_v_and_repeat_after_their_period() {
        let crests = |step: [f64; 2]| {
            let mut n = 0;
            for line in 0..40 {
                let at = |i: usize| ridges([3.7 * line as f64 * step[1] + i as f64 * 0.02 * step[0], 3.7 * line as f64 * step[0] + i as f64 * 0.02 * step[1]], [0.0; 2], 5, 0.25);
                n += (1..2000).filter(|i| at(i - 1) < 0.5 && at(*i) >= 0.5).count();
            }
            n as f64 / (40.0 * 40.0)
        };
        let (across, along) = (crests([1.0, 0.0]), crests([0.0, 1.0]));
        assert!((across - 1.0).abs() < 0.12 && along < 0.35, "{across} ridges across, {along} along");
        for i in 0..500 {
            let q = [i as f64 * 0.313, i as f64 * 0.171];
            let v = ridges(q, [13.0, 8.0], 2, 0.3);
            assert!((0.0..=1.0).contains(&v));
            assert!((v - ridges([q[0] + 13.0, q[1] - 16.0], [13.0, 8.0], 2, 0.3)).abs() < 1e-9);
            let t = |q: [f64; 2]| tiled(q, [7.0, 4.0], 1, 3.0);
            assert!((t(q) - t([q[0] + 14.0, q[1] - 4.0])).abs() < 1e-9);
        }
    }

    #[test]
    fn noise_stays_in_range_and_cells_have_borders() {
        let (mut lo, mut hi, mut groove) = (1.0f64, 0.0f64, 1.0f64);
        for i in 0..4000 {
            let t = i as f64 * 0.037;
            let q = [t, t * 0.61, t * 0.37];
            let n = value_noise(q, 3);
            (lo, hi) = (lo.fmin(n), hi.fmax(n));
            groove = groove.fmin(cell(q, 1).0);
        }
        assert!(lo >= 0.0 && hi <= 1.0 && lo < 0.15 && hi > 0.85, "{lo} {hi}");
        assert!(groove < 0.02, "{groove}");
    }
}
