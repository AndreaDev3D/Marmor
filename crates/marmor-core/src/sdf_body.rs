//! Fields that are formulas of the point itself, exact at any place without a grid: bodies of
//! round cones melted into one skin, thin plates (fins, webs, ears), and a mouth that is meshed
//! open and handed over shut, with the weight each vertex needs to open again.

use crate::box_tree::{BoxTree, WORTH};
use crate::fmath::Fmath;
use crate::formula::{polygon, smoothstep, Curve, Rows};
use crate::math::{Aabb, Vec3};
use crate::sdf::Sdf;
use std::sync::Arc;

/// Two balls and the cone that touches both; `cut` takes it away instead of adding it.
#[derive(Debug, Clone, PartialEq)]
pub struct Cone {
    pub a: Vec3,
    pub ra: f64,
    pub b: Vec3,
    pub rb: f64,
    /// How softly it melts into what came before it in the list.
    pub blend: f64,
    /// Width across x as a share of its height.
    pub squash: f64,
    pub cut: bool,
}

/// Cones melted together in order. `mirror`: the list describes the side with x > 0.
#[derive(Debug, Clone, PartialEq)]
pub struct Cones {
    pub list: Vec<Cone>,
    pub mirror: bool,
    blocks: Vec<Block>,
    /// Balls round `BLOCK` neighbouring blocks each, for long lists.
    groups: Vec<Block>,
}

/// Cones that stand next to each other in the list, in one ball.
#[derive(Debug, Clone, PartialEq)]
struct Block {
    mid: Vec3,
    r: f64,
    /// The field grows at least this much for each unit of way.
    slope: f64,
    blend: f64,
    cut: bool,
}

/// Cones in one block.
const BLOCK: usize = 8;

impl Cone {
    /// Signed distance (exact where `squash` is 1).
    fn at(&self, p: Vec3) -> f64 {
        let s = self.squash;
        let q = Vec3::new((p.x - self.a.x) / s, p.y - self.a.y, p.z - self.a.z);
        let b = Vec3::new((self.b.x - self.a.x) / s, self.b.y - self.a.y, self.b.z - self.a.z);
        let (l2, rr) = (b.dot(b), self.ra - self.rb);
        let d = if l2 <= rr * rr + 1e-18 {
            q.len() - self.ra.fmax(self.rb)
        } else {
            let (a2, il) = (l2 - rr * rr, 1.0 / l2);
            let y = q.dot(b);
            let z = y - l2;
            let v = q * l2 - b * y;
            let x2 = v.dot(v);
            let (y2, z2) = (y * y * l2, z * z * l2);
            let k = rr.signum() * rr * rr * x2;
            if z.signum() * a2 * z2 > k {
                (x2 + z2).sqrt() * il - self.rb
            } else if y.signum() * a2 * y2 < k {
                (x2 + y2).sqrt() * il - self.ra
            } else {
                ((x2 * a2 * il).sqrt() + y * rr) * il - self.ra
            }
        };
        d * s.fmin(1.0)
    }
}

/// Smooth maximum: equal values rise by a quarter of `k`.
fn smax(a: f64, b: f64, k: f64) -> f64 {
    let h = (k - (a - b).abs()).fmax(0.0);
    a.fmax(b) + if h > 0.0 { h * h / (4.0 * k) } else { 0.0 }
}

impl Cones {
    pub fn new(list: Vec<Cone>, mirror: bool) -> Self {
        let blocks: Vec<Block> = list
            .chunks(BLOCK)
            .map(|b| {
                let ends = || b.iter().flat_map(|c| [(c.a, c.ra * c.squash.fmax(1.0)), (c.b, c.rb * c.squash.fmax(1.0))]);
                let mid = ends().fold(Vec3::ZERO, |s, (p, _)| s + p) / (2 * b.len()) as f64;
                Block {
                    mid,
                    r: ends().fold(0.0, |m, (p, r)| m.fmax((p - mid).len() + r)),
                    slope: b.iter().fold(1.0, |m, c| m.fmin(c.squash).fmin(1.0 / c.squash)),
                    blend: b.iter().fold(0.0, |m, c| m.fmax(c.blend)),
                    cut: b.iter().any(|c| c.cut),
                }
            })
            .collect();
        let groups = blocks
            .chunks(BLOCK)
            .map(|g: &[Block]| {
                let mid = g.iter().fold(Vec3::ZERO, |s, b| s + b.mid) / g.len() as f64;
                Block {
                    mid,
                    r: g.iter().fold(0.0, |m, b| m.fmax((b.mid - mid).len() + b.r)) * (1.0 + 1e-12),
                    slope: g.iter().fold(1.0, |m, b| m.fmin(b.slope)),
                    blend: g.iter().fold(0.0, |m, b| m.fmax(b.blend)),
                    cut: g.iter().any(|b| b.cut),
                }
            })
            .collect();
        Self { list, mirror, blocks, groups }
    }

    pub fn at(&self, mut p: Vec3) -> f64 {
        if self.mirror {
            p.x = p.x.abs();
        }
        // No cone of a block is nearer than its ball.
        let ball = |b: &Block| {
            let w = (p - b.mid).len() - b.r;
            if w > 0.0 { w * b.slope } else { w }
        };
        // Cones far behind the nearest one: what a blend passes on is halved by each nearer cone,
        // so after twelve widths nothing is left of them.
        let mut most = f64::INFINITY;
        if self.blocks.len() > 3 && !self.groups.iter().any(|b| b.cut) {
            // The nearest group first, then the others that can still hold a nearer ball.
            let start = self.groups.iter().map(ball).enumerate().fold((0, f64::INFINITY), |m, v| if v.1 < m.1 { v } else { m }).0;
            let mut m = (usize::MAX, f64::INFINITY);
            let mut look = |g: usize| {
                for (i, b) in self.blocks.iter().enumerate().skip(g * BLOCK).take(BLOCK) {
                    let w = ball(b);
                    if w < m.1 || w == m.1 && i < m.0 {
                        m = (i, w);
                    }
                }
                m.1
            };
            let mut best = look(start);
            for (i, g) in self.groups.iter().enumerate() {
                if i != start && ball(g) <= best {
                    best = look(i);
                }
            }
            let near = m.0;
            let first = self.list.iter().skip(near * BLOCK).take(BLOCK).fold(f64::INFINITY, |m, c| m.fmin(c.at(p)));
            most = first + 12.0 * self.groups.iter().fold(0.0, |m, b| m.fmax(b.blend));
        }
        let mut d = 1e9f64;
        let far = |b: &Block, d: f64| {
            let w = ball(b);
            w > most || w > 0.0 && w >= b.blend + if b.cut { d.abs() } else { d }
        };
        for (g, blocks) in self.blocks.chunks(BLOCK).enumerate() {
            if far(&self.groups[g], d) {
                continue;
            }
            for (k, b) in blocks.iter().enumerate() {
                if far(b, d) {
                    continue;
                }
                for c in self.list.iter().skip((g * BLOCK + k) * BLOCK).take(BLOCK) {
                    let e = c.at(p);
                    d = if c.cut { smax(d, -e, c.blend) } else { -smax(-d, -e, c.blend) };
                }
            }
        }
        d
    }

    pub(crate) fn bounds(&self) -> Aabb {
        let mut b = Aabb::empty();
        let mut swell = 0.0f64;
        for c in self.list.iter().filter(|c| !c.cut) {
            for (p, r) in [(c.a, c.ra), (c.b, c.rb)] {
                let r = Vec3::new(r * c.squash, r, r);
                b.include(p - r);
                b.include(p + r);
            }
            swell = swell.fmax(c.blend);
        }
        if self.mirror {
            let w = b.max.x.abs().fmax(b.min.x.abs());
            (b.min.x, b.max.x) = (-w, w);
        }
        Aabb { min: b.min - Vec3::splat(0.5 * swell), max: b.max + Vec3::splat(0.5 * swell) }
    }

    pub(crate) fn thinnest(&self) -> f64 {
        self.list.iter().filter(|c| !c.cut).fold(f64::INFINITY, |m, c| m.fmin(2.0 * c.ra.fmax(c.rb) * c.squash.fmin(1.0)))
    }

    pub(crate) fn blend(&self) -> f64 {
        self.list.iter().fold(0.0, |m, c| m.fmax(c.blend))
    }
}

/// One flat outline in space.
#[derive(Debug, Clone, PartialEq)]
struct Sheet {
    o: Vec3,
    e1: Vec3,
    e2: Vec3,
    n: Vec3,
    corners: Vec<(f64, f64)>,
    b: Aabb,
}

/// Thin plates, each a flat outline.
#[derive(Debug, Clone, PartialEq)]
pub struct Plates {
    sheets: Vec<Sheet>,
    /// Half the thickness at the rim, and how much it grows with each unit inwards.
    half: f64,
    taper: f64,
    mirror: bool,
    tree: Option<BoxTree>,
}

impl Plates {
    pub fn new(outlines: &[Vec<Vec3>], thickness: f64, taper: f64, mirror: bool) -> Result<Self, String> {
        let mut sheets = Vec::new();
        for (i, c) in outlines.iter().enumerate() {
            if c.len() < 3 {
                return Err(format!("outline {i} has {} corners, a plate needs three", c.len()));
            }
            // Newell's normal is right for outlines with inward corners too.
            let mut n = Vec3::ZERO;
            for (k, a) in c.iter().enumerate() {
                let b = c[(k + 1) % c.len()];
                n += Vec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
            }
            let mut b = Aabb::empty();
            c.iter().for_each(|p| b.include(*p));
            let size = b.size().len();
            if n.len() <= 1e-9 * size * size {
                return Err(format!("the corners of outline {i} lie on one line"));
            }
            let n = n.normalized();
            let off = c.iter().fold(0.0f64, |m, p| m.fmax((*p - c[0]).dot(n).abs()));
            if off > 0.05 * size {
                return Err(format!("outline {i} is not flat: a corner stands {off:.3} off its plane"));
            }
            let far = c.iter().map(|p| *p - c[0]).max_by(|a, b| a.len_sq().total_cmp(&b.len_sq())).unwrap_or(Vec3::X);
            let e1 = (far - n * far.dot(n)).normalized();
            let e2 = n.cross(e1);
            let corners = c.iter().map(|p| ((*p - c[0]).dot(e1), (*p - c[0]).dot(e2))).collect();
            let most = 0.5 * thickness + taper * 0.5 * size + off;
            sheets.push(Sheet { o: c[0], e1, e2, n, corners, b: Aabb { min: b.min - Vec3::splat(most), max: b.max + Vec3::splat(most) } });
        }
        if sheets.is_empty() {
            return Err("needs at least one outline".into());
        }
        let tree = (sheets.len() >= WORTH).then(|| BoxTree::new(&sheets.iter().map(|s| s.b).collect::<Vec<_>>()));
        Ok(Self { sheets, half: 0.5 * thickness, taper, mirror, tree })
    }

    pub fn at(&self, mut p: Vec3) -> f64 {
        if self.mirror {
            p.x = p.x.abs();
        }
        let mut d = 1e9f64;
        let mut see = |i: usize| {
            let s = &self.sheets[i];
            // The box is never further away than the plate in it.
            let o = (s.b.min - p).max(p - s.b.max).max(Vec3::ZERO).len();
            if o > 0.0 && o >= d {
                return d;
            }
            let q = p - s.o;
            let e = polygon(q.dot(s.e1), q.dot(s.e2), s.corners.len(), |i| s.corners[i]);
            let w = q.dot(s.n).abs() - self.half - self.taper * (-e).fmax(0.0);
            // Outside a corner of the rim the way is round, not square.
            let v = if e > 0.0 && w > 0.0 { e.fhypot(w) } else { e.fmax(w) };
            d = d.fmin(v);
            d
        };
        match &self.tree {
            Some(t) => t.nearest(p, see),
            None => (0..self.sheets.len()).for_each(|i| {
                see(i);
            }),
        }
        d
    }

    pub(crate) fn bounds(&self) -> Aabb {
        let mut b = Aabb::empty();
        for s in &self.sheets {
            b.include(s.b.min);
            b.include(s.b.max);
        }
        if self.mirror {
            let w = b.max.x.abs().fmax(b.min.x.abs());
            (b.min.x, b.max.x) = (-w, w);
        }
        b
    }

    pub(crate) fn thinnest(&self) -> f64 {
        2.0 * self.half
    }
}

/// The measures of a mouth, lengths in model units.
#[derive(Debug, Clone, PartialEq)]
pub struct MouthShape {
    /// Joint of the jaw, and where the shut lips end in front.
    pub hinge: Vec3,
    pub front: Vec3,
    pub up: Vec3,
    /// How far it is open while it is meshed, in degrees.
    pub open: f64,
    /// From the joint to the corner of the mouth.
    pub corner: f64,
    /// Roundness of the lips and of the corner.
    pub lip: f64,
    pub round: f64,
    /// Thickness of lips and cheeks round the hollow.
    pub wall: f64,
    /// Height of the hollow over the line of the lips, its depth below, and how round both are.
    pub roof: f64,
    pub floor: f64,
    pub bowl: f64,
    /// Soft zone round the joint, where skin stretches.
    pub soft: f64,
    /// Outlines of both lips when shut, as points in space (none: a straight line).
    pub upper: Vec<Vec3>,
    pub lower: Vec<Vec3>,
    /// Skin stretched in the corner: how far it reaches in front of the corner, how deep under
    /// the cheek it lies, its thickness.
    pub skin: Option<(f64, f64, f64)>,
    /// Where the jaw ends below: down to the first depth under its lip all moves with it, from
    /// there to the second one nothing does (a neck and legs that hang below the head).
    pub neck: Option<(f64, f64)>,
    /// The same sideways from the middle of the head: wings and front legs beside it stay still.
    pub side: Option<(f64, f64)>,
}

/// A head with a mouth. `plain`: the head without what grows on it, which the hollow follows.
#[derive(Clone)]
pub struct Mouth {
    pub head: Arc<Sdf>,
    pub plain: Arc<Sdf>,
    pub shape: MouthShape,
    f: Vec3,
    u: Vec3,
    s: Vec3,
    len: f64,
    open: f64,
    lips: Option<[Curve; 2]>,
}

impl Mouth {
    pub fn new(head: Arc<Sdf>, plain: Arc<Sdf>, shape: MouthShape) -> Result<Self, String> {
        head.at_ok()?;
        plain.at_ok()?;
        let way = shape.front - shape.hinge;
        let len = way.len();
        if len <= 0.0 {
            return Err("hinge and front are the same point".into());
        }
        let f = way / len;
        let s = f.cross(shape.up);
        if s.len() < 1e-6 {
            return Err("the way from hinge to front runs along up".into());
        }
        let s = s.normalized();
        let u = s.cross(f);
        if !(1.0..=80.0).contains(&shape.open) {
            return Err(format!("open must be 1 to 80 degrees (got {})", shape.open));
        }
        if !(shape.corner > 0.0 && shape.corner < 0.95 * len) {
            return Err(format!("corner must lie between hinge and front, 0 to {:.3} (got {})", 0.95 * len, shape.corner));
        }
        let line = |pts: &[Vec3], what: &str| -> Result<Curve, String> {
            let rows: Vec<Vec<f64>> = pts.iter().map(|p| vec![(*p - shape.hinge).dot(f), (*p - shape.hinge).dot(u)]).collect();
            Curve::new(&Rows::new(&rows)?).map_err(|_| format!("{what} must run from the joint to the front without turning back"))
        };
        let lips = match (shape.upper.is_empty(), shape.lower.is_empty()) {
            (true, true) => None,
            (false, false) => Some([line(&shape.upper, "upper")?, line(&shape.lower, "lower")?]),
            _ => return Err("give both upper and lower lip, or neither".into()),
        };
        Ok(Self { open: shape.open.to_radians(), head, plain, shape, f, u, s, len, lips })
    }

    /// Way in front of the joint, height over the line to the front, and sideways.
    fn local(&self, p: Vec3) -> (f64, f64, f64) {
        let q = p - self.shape.hinge;
        (q.dot(self.f), q.dot(self.u), q.dot(self.s))
    }
    fn world(&self, (a, b, c): (f64, f64, f64)) -> Vec3 {
        self.shape.hinge + self.f * a + self.u * b + self.s * c
    }

    /// How far a point of the open mouth turns about the joint to shut it.
    fn turn(&self, a: f64, b: f64, c: f64) -> f64 {
        let (r, k) = (a.fhypot(b), self.shape.soft);
        let mut t = self.open * (-b.fatan2(a) / self.open).clamp(0.0, 1.0) * smoothstep(0.02 * k, k, r) * smoothstep(-0.8 * k, k, a);
        if let Some((from, to)) = self.shape.side {
            t *= smoothstep(to, from, c.abs());
        }
        let Some((from, to)) = self.shape.neck else { return t };
        let depth = -(a * self.open.fsin() + b * self.open.fcos());
        t * smoothstep(to, from, depth)
    }

    /// Share of the jaw bone at a point of the open mouth.
    pub fn jaw(&self, p: Vec3) -> f64 {
        let (a, b, c) = self.local(p);
        self.turn(a, b, c) / self.open
    }

    fn shut_local(&self, a: f64, b: f64, c: f64) -> (f64, f64) {
        let mut t = self.turn(a, b, c);
        let up = t < 0.5 * self.open;
        if self.shape.skin.is_some() {
            // Stretched skin keeps a tiny fold: folded to nothing it would have no side to light.
            t += 0.03 * self.open * (std::f64::consts::TAU * t / self.open).fsin();
        }
        let (sin, cos) = t.fsin_cos();
        let (a, b) = (a * cos - b * sin, a * sin + b * cos);
        (a, b + self.lips.as_ref().map_or(0.0, |l| l[usize::from(!up)].at(a)))
    }

    /// A point of the open mouth where it lies when the mouth is shut.
    pub fn shut(&self, p: Vec3) -> Vec3 {
        let (a, b, c) = self.local(p);
        let (a, b) = self.shut_local(a, b, c);
        self.world((a, b, c))
    }

    /// The field of the open mouth.
    pub(crate) fn at(&self, p: Vec3) -> f64 {
        let (a, b, c) = self.local(p);
        let m = &self.shape;
        let q = self.shut(p);
        let head = self.head.at(q);
        if a < -0.1 * self.len || b.abs() > 1.2 * self.len || m.side.is_some_and(|s| c.abs() > s.1) {
            return head;
        }
        let (r, ph, k) = (a.fhypot(b), b.fatan2(a), m.lip);
        // The gap between the jaws.
        let wedge = b.fmax(-r * (ph + self.open).clamp(-1.5, 1.5).fsin());
        let slot = smax(wedge, m.corner - r, m.round).fmax(-a);
        let mut o = smax(head, -slot, k);
        // The hollow behind the lips.
        let (sin, cos) = self.turn(a, b, c).fsin_cos();
        let (ca, cb) = (a * cos - b * sin, a * sin + b * cos);
        let height = (cb - m.roof).fmax(-cb - m.floor);
        let inner = self.plain.at(q) + m.wall;
        let hollow = if m.bowl > 0.0 { smax(inner, height, m.bowl) } else { inner.fmax(height) };
        o = smax(o, -hollow.fmax(0.62 * m.corner - ca), 0.4 * k);
        if let Some((reach, deep, thick)) = m.skin {
            let t = (-ph / self.open).clamp(0.0, 1.0);
            let soft = 1.3 * thick;
            let wall = smax((head + deep).abs() - 0.5 * thick, r - (m.corner + reach - 0.38 * reach * (std::f64::consts::PI * t).fsin()), soft);
            let wall = wall.fmax(0.25 * m.corner - a).fmax((ph - 0.08).fmax(-ph - self.open - 0.08) * r);
            o = -smax(-o, -wall, soft);
        }
        o
    }

    pub(crate) fn bounds(&self) -> Option<Aabb> {
        let mut b = self.head.bounds()?;
        // Where the lower jaw swings to.
        let side = b.size().len();
        let (sin, cos) = (-self.open).fsin_cos();
        let mut low = Aabb::empty();
        for a in [0.0, 1.15 * self.len] {
            for h in [0.0, -0.6 * self.len] {
                low.include(self.world((a * cos - h * sin, a * sin + h * cos, 0.0)));
            }
        }
        // Sideways the jaw is no wider than the head.
        let across = Vec3::new(self.s.x.abs(), self.s.y.abs(), self.s.z.abs()) * side;
        let wide = Aabb { min: low.min - across, max: low.max + across };
        let keep = |lo: f64, hi: f64, s: f64, l: f64, h: f64| if s > 0.5 { (l, h) } else { (lo, hi) };
        let x = keep(wide.min.x, wide.max.x, self.s.x.abs(), b.min.x, b.max.x);
        let y = keep(wide.min.y, wide.max.y, self.s.y.abs(), b.min.y, b.max.y);
        let z = keep(wide.min.z, wide.max.z, self.s.z.abs(), b.min.z, b.max.z);
        b.include(Vec3::new(x.0, y.0, z.0));
        b.include(Vec3::new(x.1, y.1, z.1));
        Some(b)
    }

    pub(crate) fn thinnest(&self) -> f64 {
        self.shape.skin.map_or(self.shape.wall, |s| s.2.fmin(self.shape.wall))
    }
}
