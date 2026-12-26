//! The tree behind [`crate::bvh::TriBvh`]'s rays and nearest points: four boxes per node, tested side
//! by side, split where the surface area heuristic expects the fewest tests.
//!
//! Boxes are 32-bit and a little too large, so they never lose a triangle; the triangles themselves
//! are tested in 64 bits. Of two hits at the same distance the triangle that comes first in the mesh
//! wins, so the answer does not depend on the shape of the tree.

use crate::bvh::{closest_pt_on_tri, BvhTri};
use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};

/// Triangles in a leaf.
const LEAF: usize = 4;
const BINS: usize = 16;
const STACK: usize = 192;

/// Child `i` is a node (`count` 0) or `count` leaves from `at` on. Unused children have boxes that
/// nothing hits.
struct Node {
    /// `[low, high][axis][child]`.
    b: [[[f32; 4]; 3]; 2],
    at: [u32; 4],
    count: [u32; 4],
}

struct Leaf {
    v0: Vec3,
    e1: Vec3,
    e2: Vec3,
    tri: u32,
}

pub(crate) struct Wide {
    nodes: Vec<Node>,
    leaves: Vec<Leaf>,
    root: Aabb,
    /// Boxes are stored from here, so that small parts far from the origin keep their precision.
    centre: Vec3,
    /// Half the longest side of the root box.
    half: f64,
}

pub(crate) struct Hit {
    pub t: f64,
    pub u: f64,
    pub v: f64,
    pub tri: u32,
}

fn along(v: Vec3, axis: usize) -> f64 {
    match axis {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

fn area(b: &Aabb) -> f64 {
    let s = b.max - b.min;
    s.x * s.y + s.y * s.z + s.z * s.x
}

fn grow(b: &mut Aabb, o: &Aabb) {
    b.min = b.min.min(o.min);
    b.max = b.max.max(o.max);
}

fn bounds(tris: &[BvhTri], ids: &[u32]) -> Aabb {
    let mut b = Aabb::empty();
    ids.iter().for_each(|&i| grow(&mut b, &tris[i as usize].aabb));
    b
}

/// Sort `ids` into two groups and return the size of the first.
fn split(tris: &[BvhTri], ids: &mut [u32]) -> usize {
    let (mut lo, mut hi) = (Vec3::splat(f64::INFINITY), Vec3::splat(f64::NEG_INFINITY));
    for &i in ids.iter() {
        lo = lo.min(tris[i as usize].centroid);
        hi = hi.max(tris[i as usize].centroid);
    }
    let size = hi - lo;
    let mut best: Option<(f64, usize, usize)> = None;
    for axis in 0..3 {
        let (from, width) = (along(lo, axis), along(size, axis));
        if width <= 0.0 || !width.is_finite() {
            continue;
        }
        let k = BINS as f64 / width;
        let mut bins = [(Aabb::empty(), 0usize); BINS];
        for &i in ids.iter() {
            let t = &tris[i as usize];
            let b = &mut bins[(((along(t.centroid, axis) - from) * k) as usize).min(BINS - 1)];
            grow(&mut b.0, &t.aabb);
            b.1 += 1;
        }
        // Cost of everything from each border on, then the sweep from the other side.
        let mut right = [0.0; BINS];
        let (mut b, mut n) = (Aabb::empty(), 0);
        for i in (1..BINS).rev() {
            grow(&mut b, &bins[i].0);
            n += bins[i].1;
            right[i] = if n > 0 { area(&b) * n as f64 } else { 0.0 };
        }
        let (mut b, mut n) = (Aabb::empty(), 0);
        for i in 1..BINS {
            grow(&mut b, &bins[i - 1].0);
            n += bins[i - 1].1;
            if n == 0 || n == ids.len() {
                continue;
            }
            let cost = area(&b) * n as f64 + right[i];
            if best.is_none_or(|x| cost < x.0) {
                best = Some((cost, axis, i));
            }
        }
    }
    let Some((_, axis, border)) = best else { return ids.len() / 2 };
    let (from, k) = (along(lo, axis), BINS as f64 / along(size, axis));
    let mut n = 0;
    for i in 0..ids.len() {
        if (((along(tris[ids[i] as usize].centroid, axis) - from) * k) as usize).min(BINS - 1) < border {
            ids.swap(i, n);
            n += 1;
        }
    }
    n
}

impl Wide {
    pub(crate) fn build(tris: &[BvhTri]) -> Self {
        let mut ids: Vec<u32> = (0..tris.len() as u32).collect();
        let root = bounds(tris, &ids);
        let size = root.max - root.min;
        let half = size.x.fmax(size.y).fmax(size.z) * 0.5;
        let mut w = Self { nodes: Vec::with_capacity(tris.len() / 3 + 1), leaves: Vec::with_capacity(tris.len()), root, centre: (root.min + root.max) * 0.5, half };
        // Children still to be made: a node, its slot and the range of triangles.
        let mut open = vec![(usize::MAX, 0usize, 0usize, tris.len())];
        while let Some((parent, slot, from, to)) = open.pop() {
            let mut kids = [(from, to, f64::INFINITY); 4];
            let mut n = 1;
            while n < 4 {
                // The child that costs most is split next.
                let pick = (0..n).filter(|&i| kids[i].1 - kids[i].0 > LEAF).fold(None, |b: Option<usize>, i| if b.is_none_or(|b| kids[i].2 > kids[b].2) { Some(i) } else { b });
                let Some(p) = pick else { break };
                let (a, b, _) = kids[p];
                let mid = a + split(tris, &mut ids[a..b]);
                let cost = |a: usize, b: usize| area(&bounds(tris, &ids[a..b])) * (b - a) as f64;
                kids[p] = (a, mid, cost(a, mid));
                kids[n] = (mid, b, cost(mid, b));
                n += 1;
            }
            let me = w.nodes.len();
            if parent != usize::MAX {
                w.nodes[parent].at[slot] = me as u32;
            }
            let mut node = Node { b: [[[f32::INFINITY; 4]; 3], [[f32::NEG_INFINITY; 4]; 3]], at: [0; 4], count: [0; 4] };
            for (i, &(a, b, _)) in kids[..n].iter().enumerate() {
                let bx = bounds(tris, &ids[a..b]);
                // Wide enough for every rounding on the way to a test in 32 bits.
                let pad = half * 1.5e-6 + 1e-7;
                for axis in 0..3 {
                    node.b[0][axis][i] = (along(bx.min - w.centre, axis) - pad) as f32;
                    node.b[1][axis][i] = (along(bx.max - w.centre, axis) + pad) as f32;
                }
                if b - a <= LEAF {
                    node.at[i] = w.leaves.len() as u32;
                    node.count[i] = (b - a) as u32;
                    ids[a..b].sort_unstable();
                    w.leaves.extend(ids[a..b].iter().map(|&t| {
                        let q = &tris[t as usize];
                        Leaf { v0: q.v0, e1: q.v1 - q.v0, e2: q.v2 - q.v0, tri: t }
                    }));
                } else {
                    open.push((me, i, a, b));
                }
            }
            w.nodes.push(node);
        }
        w
    }

    /// The nearest hit with `min_t < t < max_t` along the unit vector `d`.
    pub(crate) fn ray(&self, origin: Vec3, d: Vec3, min_t: f64, max_t: f64, skip: impl Fn(u32) -> bool) -> Option<Hit> {
        // Start where the ray enters the root box: 32 bits are precise there.
        let pad = self.half * 1.5e-6 + 1e-7;
        let (mut enter, mut leave) = (0.0f64, max_t);
        for axis in 0..3 {
            let (o, v) = (along(origin, axis), along(d, axis));
            let (lo, hi) = (along(self.root.min, axis) - pad, along(self.root.max, axis) + pad);
            if v.abs() < 1e-15 {
                if o < lo || o > hi {
                    return None;
                }
                continue;
            }
            let (a, b) = ((lo - o) / v, (hi - o) / v);
            enter = enter.fmax(a.fmin(b));
            leave = leave.fmin(a.fmax(b));
        }
        if enter > leave {
            return None;
        }
        let start = origin + d * enter - self.centre;
        let o = start.to_f32_array();
        let dir = d.to_array();
        let inv = dir.map(|v| (1.0 / if v.abs() < 1e-18 { 1e-18f64.copysign(v) } else { v }) as f32);
        let low = dir.map(|v| usize::from(v.is_sign_negative()));
        // What is left of the ray, rounded up.
        let left = |t: f64| ((t - enter) * (1.0 + 1e-6) + pad) as f32;
        let mut best: Option<Hit> = None;
        let mut best_t = max_t;
        let mut far = left(max_t);
        let mut stack = [(0u32, 0u32, 0.0f32); STACK];
        let mut over: Vec<(u32, u32, f32)> = Vec::new();
        let mut sp = 1;
        loop {
            let (at, count, near) = if let Some(x) = over.pop() {
                x
            } else if sp > 0 {
                sp -= 1;
                stack[sp]
            } else {
                break;
            };
            if near <= far {
                if count > 0 {
                    for l in &self.leaves[at as usize..(at + count) as usize] {
                        let h = d.cross(l.e2);
                        let a = l.e1.dot(h);
                        if a.abs() < 1e-12 {
                            continue;
                        }
                        let f = 1.0 / a;
                        let s = origin - l.v0;
                        let u = f * s.dot(h);
                        if !(-1e-7..=1.0 + 1e-7).contains(&u) {
                            continue;
                        }
                        let q = s.cross(l.e1);
                        let v = f * d.dot(q);
                        if v < -1e-7 || u + v > 1.0 + 1e-7 {
                            continue;
                        }
                        let t = f * l.e2.dot(q);
                        let closer = t < best_t || t == best_t && best.as_ref().is_some_and(|b| l.tri < b.tri);
                        if t > min_t && closer && !skip(l.tri) {
                            best_t = t;
                            far = left(t);
                            best = Some(Hit { t, u: u.clamp(0.0, 1.0), v: v.clamp(0.0, 1.0), tri: l.tri });
                        }
                    }
                } else {
                    let n = &self.nodes[at as usize];
                    let (mut t0, mut t1) = ([0.0f32; 4], [far; 4]);
                    for k in 0..3 {
                        let (a, b) = (&n.b[low[k]][k], &n.b[1 - low[k]][k]);
                        for i in 0..4 {
                            let (x, y) = ((a[i] - o[k]) * inv[k], (b[i] - o[k]) * inv[k]);
                            t0[i] = if x > t0[i] { x } else { t0[i] };
                            t1[i] = if y < t1[i] { y } else { t1[i] };
                        }
                    }
                    // The nearest child goes on last, so it is looked at first.
                    let first = sp;
                    for i in 0..4 {
                        if t0[i] <= t1[i] {
                            let entry = (n.at[i], n.count[i], t0[i]);
                            if sp < STACK {
                                let mut j = sp;
                                while j > first && stack[j - 1].2 < entry.2 {
                                    stack[j] = stack[j - 1];
                                    j -= 1;
                                }
                                stack[j] = entry;
                                sp += 1;
                            } else {
                                over.push(entry);
                            }
                        }
                    }
                }
            }
        }
        best
    }

    /// Can 32 bits tell where `p` is? Not from far outside.
    pub(crate) fn covers(&self, p: Vec3) -> bool {
        let o = p - self.centre;
        o.x.abs().fmax(o.y.abs()).fmax(o.z.abs()) <= self.half * 4.0
    }

    /// `(squared distance, point, triangle)` of the surface point nearest to `p`.
    pub(crate) fn nearest(&self, tris: &[BvhTri], p: Vec3) -> Option<(f64, Vec3, u32)> {
        let o = (p - self.centre).to_f32_array();
        let mut best: Option<(f64, Vec3, u32)> = None;
        let mut best_d = f64::INFINITY;
        let mut far = f32::INFINITY;
        let mut stack = [(0u32, 0u32, 0.0f32); STACK];
        let mut over: Vec<(u32, u32, f32)> = Vec::new();
        let mut sp = 1;
        loop {
            let (at, count, near) = if let Some(x) = over.pop() {
                x
            } else if sp > 0 {
                sp -= 1;
                stack[sp]
            } else {
                break;
            };
            if near <= far {
                if count > 0 {
                    for l in &self.leaves[at as usize..(at + count) as usize] {
                        let t = &tris[l.tri as usize];
                        let c = closest_pt_on_tri(p, t.v0, t.v1, t.v2);
                        let d = (c - p).len_sq();
                        if d < best_d || d == best_d && best.is_some_and(|b| l.tri < b.2) {
                            best_d = d;
                            far = (d * (1.0 + 1e-6)) as f32 + f32::MIN_POSITIVE;
                            best = Some((d, c, l.tri));
                        }
                    }
                } else {
                    let n = &self.nodes[at as usize];
                    let mut d = [0.0f32; 4];
                    for (k, &o) in o.iter().enumerate() {
                        let (a, b) = (&n.b[0][k], &n.b[1][k]);
                        for i in 0..4 {
                            let (x, y) = (a[i] - o, o - b[i]);
                            let e = if x > y { x } else { y };
                            let e = if e > 0.0 { e } else { 0.0 };
                            d[i] += e * e;
                        }
                    }
                    let first = sp;
                    for (i, &d) in d.iter().enumerate() {
                        // Unused children are infinitely far away.
                        if d <= far && d < f32::INFINITY {
                            let entry = (n.at[i], n.count[i], d);
                            if sp < STACK {
                                let mut j = sp;
                                while j > first && stack[j - 1].2 < entry.2 {
                                    stack[j] = stack[j - 1];
                                    j -= 1;
                                }
                                stack[j] = entry;
                                sp += 1;
                            } else {
                                over.push(entry);
                            }
                        }
                    }
                }
            }
        }
        best
    }
}
