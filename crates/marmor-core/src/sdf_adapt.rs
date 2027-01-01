//! A mesh that adapts to the shape: large triangles where a body is calm, small ones at thin walls,
//! edges and little details, as the dynamic topology of a sculpting program does it.
//!
//! The field is asked in a tree of cubes. A cube is split while the surface can pass through it and
//! the field bends in it (a wall thinner than the cube, an edge, a hole, a tight curve). The mesh is
//! the dual of the leaves: one vertex for each sheet of the surface in a leaf and one face for each
//! smallest edge of the leaves that the surface crosses. That is closed and manifold for any mix of
//! cube sizes, so nothing has to be stitched where fine meets coarse.

use crate::bake::parallel;
use crate::hash::{map_for, HashMap, HashSet};
use crate::fmath::Fmath;
use crate::math::{Aabb, Vec3};
use crate::mesh::PolyMesh;
use crate::sdf::{Fine, Sdf};

/// So many spots where the mesh crosses itself are eased one after the other.
const EASE: usize = 40;
/// A loose piece smaller than this many of the smallest cubes is a crumb.
const SPECK: f64 = 5.0;
/// How much the field may bend over half a cube before the cube is split (radians, about).
const BEND: f64 = 0.12;
/// Points of the field that are worked out at most.
const MOST: usize = if cfg!(target_arch = "wasm32") { 6_000_000 } else { 16_000_000 };
/// Bits of one axis in a key; two more hold the direction of an edge.
const BITS: u32 = 20;
const NONE: u32 = u32::MAX;

type P = [u32; 3];

fn key(p: P) -> u64 {
    u64::from(p[0]) | u64::from(p[1]) << BITS | u64::from(p[2]) << (2 * BITS)
}

fn unkey(k: u64) -> P {
    let m = (1u64 << BITS) - 1;
    [(k & m) as u32, (k >> BITS & m) as u32, (k >> (2 * BITS) & m) as u32]
}

fn edge_id(p: P, axis: usize) -> u64 {
    key(p) | (axis as u64) << (3 * BITS)
}

/// `p` moved along `axis`; `None` below zero.
fn step(mut p: P, axis: usize, by: i64) -> Option<P> {
    p[axis] = u32::try_from(i64::from(p[axis]) + by).ok()?;
    Some(p)
}

/// `n` jobs in runs of `run`, in order.
fn in_runs<T: Send>(n: usize, run: usize, job: impl Fn(usize) -> T + Sync) -> Vec<T> {
    parallel(n.div_ceil(run), |r| (r * run..((r + 1) * run).min(n)).map(&job).collect::<Vec<T>>()).into_iter().flatten().collect()
}

struct Tree<'a> {
    sdf: &'a Sdf,
    origin: Vec3,
    /// Edge of the smallest cube.
    h: f64,
    /// Points on each axis: `end` is the last one.
    end: P,
    /// The largest cube is `2^top` smallest ones wide.
    top: u32,
    /// Split cubes by the log2 of their width.
    split: Vec<HashSet<u64>>,
    val: HashMap<u64, f64>,
}

impl Tree<'_> {
    fn pos(&self, p: P) -> Vec3 {
        self.origin + Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2])) * self.h
    }

    /// Work out the field at the points that are still missing.
    fn ask(&mut self, mut keys: Vec<u64>) -> Result<(), String> {
        keys.retain(|k| !self.val.contains_key(k));
        keys.sort_unstable();
        keys.dedup();
        if self.val.len() + keys.len() > MOST {
            return Err(format!("the adapting mesh needs more than {MOST} points; use a larger detail or voxel"));
        }
        let eps = 1e-7 * self.h;
        let got = {
            let (t, keys) = (&*self, &keys);
            in_runs(keys.len(), 512, |i| {
                let p = unkey(keys[i]);
                let v = t.sdf.at(t.pos(p));
                let rim = (0..3).any(|a| p[a] == 0 || p[a] >= t.end[a]);
                // Off the points, so that every crossing is a real one; outside on the rim.
                match v {
                    _ if !v.is_finite() => 1e9,
                    _ if rim => v.fmax(eps),
                    _ if v.abs() < eps => eps,
                    _ => v,
                }
            })
        };
        self.val.extend(keys.into_iter().zip(got));
        Ok(())
    }

    fn inside(&self, p: P) -> bool {
        self.val[&key(p)] < 0.0
    }

    /// The leaf that holds the cube `p` of size `s`; `Err` when that cube is split further.
    fn leaf(&self, p: P, s: u32) -> Option<Result<(P, u32), ()>> {
        if (0..3).any(|a| p[a] >= self.end[a]) {
            return None;
        }
        if self.split[s as usize].contains(&key(p)) {
            return Some(Err(()));
        }
        let (mut p, mut s) = (p, s);
        while s < self.top {
            let up = p.map(|v| v >> (s + 1) << (s + 1));
            if self.split[s as usize + 1].contains(&key(up)) {
                break;
            }
            (p, s) = (up, s + 1);
        }
        Some(Ok((p, s)))
    }

    /// The four cubes of size `s` round the edge that starts at `p`, in the order of a face.
    fn round(p: P, axis: usize, s: u32) -> [Option<P>; 4] {
        let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
        let w = 1i64 << s;
        let at = |i: i64, j: i64| step(p, b, -w * i).and_then(|q| step(q, c, -w * j));
        [at(1, 1), at(0, 1), at(0, 0), at(1, 0)]
    }

    /// Is the edge of size `s` at `p` cut in two by a smaller cube?
    fn halved(&self, p: P, axis: usize, s: u32) -> bool {
        s > 0 && Self::round(p, axis, s).into_iter().flatten().any(|q| matches!(self.leaf(q, s), Some(Err(()))))
    }

    /// Split the cubes the surface can pass through down to `calm`, and further where it bends.
    fn grow(&mut self, calm: u32, fine: &[Fine]) -> Result<(), String> {
        let w = 1u32 << self.top;
        let mut now: Vec<u64> = Vec::new();
        for z in (0..self.end[2]).step_by(w as usize) {
            for y in (0..self.end[1]).step_by(w as usize) {
                now.extend((0..self.end[0]).step_by(w as usize).map(|x| key([x, y, z])));
            }
        }
        let steep = if self.sdf.has_mouth() { 4.0 } else { 1.5 };
        let jump = self.sdf.jump();
        for s in (1..=self.top).rev() {
            let (w, m) = (1u32 << s, 1u32 << (s - 1));
            let half = f64::from(m) * self.h;
            let near = steep * half * 3f64.sqrt() + if s > calm { jump } else { 0.0 };
            let mid = |k: u64| unkey(k).map(|v| v + m);
            self.ask(now.iter().map(|&k| key(mid(k))).collect())?;
            now.retain(|&k| self.val[&key(mid(k))].abs() <= near);
            if s <= calm {
                // Corners and middles of the sides: seven lines through the centre.
                let around = |k: u64| {
                    let p = unkey(k);
                    let c = mid(k);
                    let corner = |i: u32| [p[0] + w * (i & 1), p[1] + w * (i >> 1 & 1), p[2] + w * (i >> 2 & 1)];
                    let side = |a: usize, v: u32| {
                        let mut q = c;
                        q[a] = p[a] + v;
                        q
                    };
                    let mut out = [([0; 3], [0; 3], 1.0); 7];
                    (0..3).for_each(|a| out[a] = (side(a, 0), side(a, w), 1.0));
                    (0..4).for_each(|i| out[3 + i as usize] = (corner(i), corner(7 - i), 3f64.sqrt()));
                    out
                };
                self.ask(now.iter().flat_map(|&k| around(k).into_iter().flat_map(|(a, b, _)| [key(a), key(b)])).collect())?;
                let keep: Vec<bool> = {
                    let t = &*self;
                    let now = &now;
                    in_runs(now.len(), 512, |i| {
                        let c = mid(now[i]);
                        let v = t.val[&key(c)];
                        let bend = around(now[i]).into_iter().fold(0.0f64, |m, (a, b, r)| m.fmax((t.val[&key(a)] + t.val[&key(b)] - 2.0 * v).abs() / (r * half)));
                        let p = t.pos(c);
                        let boxed = fine.iter().any(|f| 2.0 * half > 1.01 * f.voxel && {
                            let (lo, hi) = (p + Vec3::splat(half) - f.min, f.max + Vec3::splat(half) - p);
                            lo.x.fmin(lo.y).fmin(lo.z).fmin(hi.x).fmin(hi.y).fmin(hi.z) >= 0.0
                        });
                        bend > BEND || boxed
                    })
                };
                let mut it = keep.into_iter();
                now.retain(|_| it.next().unwrap_or(false));
            }
            self.split[s as usize].extend(now.iter().copied());
            now = now.iter().flat_map(|&k| children(k, s)).filter(|&k| (0..3).all(|a| unkey(k)[a] < self.end[a])).collect();
        }
        // Neighbours differ by one size at most.
        for s in 1..self.top {
            let w = 1i64 << s;
            let mut up: Vec<u64> = Vec::new();
            for &k in &self.split[s as usize] {
                for i in 0..27i64 {
                    let q = [i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1].into_iter().enumerate().try_fold(unkey(k), |q, (a, d)| step(q, a, d * w));
                    if let Some(q) = q.filter(|q| (0..3).all(|a| q[a] < self.end[a])) {
                        up.push(key(q.map(|v| v >> (s + 1) << (s + 1))));
                    }
                }
            }
            self.split[s as usize + 1].extend(up);
        }
        Ok(())
    }

    fn leaves(&self) -> Vec<(P, u32)> {
        let mut out = Vec::new();
        for s in 1..=self.top {
            for &k in &self.split[s as usize] {
                for c in children(k, s) {
                    if !self.split[s as usize - 1].contains(&c) {
                        out.push((unkey(c), s - 1));
                    }
                }
            }
        }
        out.sort_unstable_by_key(|&(p, _)| key(p));
        out
    }

    /// The point on the surface nearest to `p` along the slope of the field, kept in a box.
    fn pull(&self, mut p: Vec3, lo: Vec3, hi: Vec3, steps: usize) -> Vec3 {
        let w = hi.x - lo.x;
        let e = 0.02 * w;
        for _ in 0..steps {
            let v = self.sdf.at(p);
            if v.abs() < 1e-3 * w {
                break;
            }
            let g = Vec3::new(self.sdf.at(p + Vec3::new(e, 0.0, 0.0)) - v, self.sdf.at(p + Vec3::new(0.0, e, 0.0)) - v, self.sdf.at(p + Vec3::new(0.0, 0.0, e)) - v) / e;
            let l = g.len_sq();
            if l.is_nan() || l <= 0.04 {
                break;
            }
            p = (p - g * (v / l)).max(lo).min(hi);
        }
        p
    }
}

fn children(k: u64, s: u32) -> [u64; 8] {
    let (p, m) = (unkey(k), 1u32 << (s - 1));
    std::array::from_fn(|i| {
        let i = i as u32;
        key([p[0] + m * (i & 1), p[1] + m * (i >> 1 & 1), p[2] + m * (i >> 2 & 1)])
    })
}

/// A vertex of the mesh and the cube it stays in.
#[derive(Clone, Copy)]
struct Corner {
    p: Vec3,
    lo: Vec3,
    hi: Vec3,
    /// Above 0: a vertex without a cube, in the middle of its neighbours; the way between them.
    free: f64,
}

impl Corner {
    fn between(p: Vec3, free: f64) -> Self {
        Corner { p, lo: p, hi: p, free: free.fmax(1e-12) }
    }
}

/// Two crossed edges that the surface joins on the face between the leaves `a` and `b`.
struct Seg {
    a: u32,
    b: u32,
    e: [u64; 2],
}

/// Mesh the zero level: cubes of `voxel` where the body is calm, down to `detail` where it bends.
pub(crate) fn mesh(sdf: &Sdf, bb: Aabb, voxel: f64, detail: f64, crumbs: f64, fine: &[Fine], op_id: u32) -> Result<PolyMesh, String> {
    if !(detail.is_finite() && detail > 0.0 && detail <= voxel) {
        return Err(format!("detail must be above 0 and at most voxel={voxel:.4} (got {detail})"));
    }
    if let Some(f) = fine.iter().find(|f| !(f.voxel.is_finite() && f.voxel > 0.0 && f.voxel <= voxel)) {
        return Err(format!("the voxel of fine= must be above 0 and at most voxel={voxel:.4} (got {})", f.voxel));
    }
    let least = fine.iter().fold(detail, |m, f| m.fmin(f.voxel));
    let calm = (0..BITS).find(|k| voxel / f64::from(1u32 << k) <= least * 1.000_001).unwrap_or(BITS);
    let h = voxel / f64::from(1u32 << calm.min(BITS));
    let top = calm + 3;
    let origin = bb.min - Vec3::splat(2.0 * voxel);
    let span = bb.size() + Vec3::splat(4.0 * voxel);
    let big = h * f64::from(1u32 << top.min(BITS));
    let end = [span.x, span.y, span.z].map(|v| (v / big).ceil() * f64::from(1u32 << top.min(BITS)));
    if top >= BITS || end.iter().any(|&v| v >= f64::from(1u32 << BITS)) {
        return Err(format!("detail {detail:.4} is too small for a body of this size; use a larger one"));
    }
    let mut t = Tree { sdf, origin, h, end: end.map(|v| v as u32), top, split: vec![HashSet::default(); top as usize + 1], val: HashMap::default() };
    t.grow(calm, fine)?;
    let leaves = t.leaves();
    t.ask(leaves.iter().flat_map(|&(p, s)| (0..8u32).map(move |i| key([p[0] + ((i & 1) << s), p[1] + ((i >> 1 & 1) << s), p[2] + ((i >> 2 & 1) << s)]))).collect())?;
    let t = &t;
    // Only leaves with a crossing count from here on.
    let mut id: HashMap<u64, u32> = map_for(leaves.len());
    leaves.iter().enumerate().for_each(|(i, (p, _))| {
        id.insert(key(*p), i as u32);
    });
    let (leaves, id) = (&leaves, &id);

    // Where the surface crosses the faces between leaves.
    let segs: Vec<(Vec<Seg>, bool)> = in_runs(leaves.len(), 256, |i| {
        let (p, s) = leaves[i];
        let w = 1i64 << s;
        let mut out = Vec::new();
        let mut open = false;
        for axis in 0..3 {
            for up in [false, true] {
                let Some(q) = step(p, axis, if up { w } else { -w }) else { continue };
                let Some(Ok((q, qs))) = t.leaf(q, s) else { continue };
                // One of the two owns the face: the smaller one, or the lower of equals.
                if qs == s && !up {
                    continue;
                }
                let base = if up { step(p, axis, w).unwrap_or(p) } else { p };
                let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
                let go = |q: P, a: usize| step(q, a, w).unwrap_or(q);
                let ring = [(base, b, false), (go(base, b), c, false), (go(base, c), b, true), (base, c, true)];
                // The points round the face: corner, then the middle of the side if it is cut in two.
                let mut pts: Vec<(P, usize, bool)> = Vec::with_capacity(8);
                for (from, a, back) in ring {
                    if t.halved(from, a, s) {
                        let half = step(from, a, w / 2).unwrap_or(from);
                        pts.extend(if back { [(half, a, back), (from, a, back)] } else { [(from, a, back), (half, a, back)] });
                    } else {
                        pts.push((from, a, back));
                    }
                }
                // A side is named after its lower point; walking back, the walk begins at its other end.
                let cross: Vec<(u64, bool)> = pts
                    .iter()
                    .filter_map(|&(low, a, back)| {
                        let long = if t.halved(ring_start(low, a, s), a, s) { w / 2 } else { w };
                        let (x, y) = (t.inside(low), t.inside(step(low, a, long).unwrap_or(low)));
                        // Inside after the crossing?
                        (x != y).then_some((edge_id(low, a), if back { x } else { y }))
                    })
                    .collect();
                if cross.len() < 2 || cross.len() % 2 == 1 {
                    open |= !cross.is_empty();
                    continue;
                }
                let mid = [base, go(base, b), go(base, c), go(go(base, b), c)].iter().map(|q| t.val[&key(*q)]).sum::<f64>() < 0.0;
                // Each run that differs from the middle is cut off by one line.
                let n = cross.len();
                let first = if n == 2 { 0 } else { (0..n).find(|&k| cross[k].1 != mid).unwrap_or(0) };
                let other = id[&key(q)];
                for k in (0..n).step_by(2) {
                    let (x, y) = (cross[(first + k) % n].0, cross[(first + k + 1) % n].0);
                    out.push(Seg { a: i as u32, b: other, e: [x, y] });
                }
            }
        }
        (out, open)
    });
    if segs.iter().any(|(_, open)| *open) {
        return Err("the adapting mesh found a face it could not close; use another voxel or detail".into());
    }
    let segs: Vec<Seg> = segs.into_iter().flat_map(|(s, _)| s).collect();
    if segs.is_empty() {
        return Err(format!("the result is empty or thinner than detail ({h:.4}); use a smaller detail"));
    }

    // Sheets of the surface in each leaf: crossed edges that hang together.
    let mut count = vec![0u32; leaves.len() + 1];
    for s in &segs {
        count[s.a as usize + 1] += 1;
        count[s.b as usize + 1] += 1;
    }
    (0..leaves.len()).for_each(|i| count[i + 1] += count[i]);
    let mut fill = count.clone();
    let mut of = vec![0u32; 2 * segs.len()];
    for (i, s) in segs.iter().enumerate() {
        for c in [s.a, s.b] {
            of[fill[c as usize] as usize] = i as u32;
            fill[c as usize] += 1;
        }
    }
    drop(fill);
    let sheets: Vec<Vec<(u64, u32)>> = in_runs(leaves.len(), 1024, |i| {
        let mut got: Vec<(u64, u32)> = Vec::new();
        for &k in &of[count[i] as usize..count[i + 1] as usize] {
            let [x, y] = segs[k as usize].e.map(|e| {
                got.iter().position(|g| g.0 == e).unwrap_or_else(|| {
                    got.push((e, got.len() as u32));
                    got.len() - 1
                })
            });
            let (lo, hi) = (got[x].1.min(got[y].1), got[x].1.max(got[y].1));
            got.iter_mut().filter(|g| g.1 == hi).for_each(|g| g.1 = lo);
        }
        let mut names: Vec<u32> = got.iter().map(|g| g.1).collect();
        names.sort_unstable();
        names.dedup();
        got.iter_mut().for_each(|g| g.1 = names.iter().position(|n| *n == g.1).unwrap_or(0) as u32);
        got
    });
    let mut first = vec![0u32; leaves.len() + 1];
    for (i, s) in sheets.iter().enumerate() {
        first[i + 1] = first[i] + s.iter().map(|g| g.1 + 1).max().unwrap_or(0);
    }
    let vert = |c: u32, e: u64| sheets[c as usize].iter().find(|g| g.0 == e).map_or(NONE, |g| first[c as usize] + g.1);
    let crossing = |e: u64| {
        let (p, a) = (unkey(e), (e >> (3 * BITS)) as usize);
        // The far end is the next point of the tree on this line.
        let mut long = 1i64;
        let v = t.val[&key(p)];
        let q = loop {
            let q = step(p, a, long).unwrap_or(p);
            match t.val.get(&key(q)) {
                Some(o) if (*o < 0.0) != (v < 0.0) => break q,
                _ if long > 1i64 << t.top => break q,
                _ => long *= 2,
            }
        };
        let o = t.val.get(&key(q)).copied().unwrap_or(-v);
        let (x, y) = (t.pos(p), t.pos(q));
        x + (y - x) * (v / (v - o)).clamp(0.0, 1.0)
    };
    let mut at: Vec<Corner> = in_runs(leaves.len(), 256, |i| {
        let (p, s) = leaves[i];
        let lo = t.pos(p);
        let hi = lo + Vec3::splat(h * f64::from(1u32 << s));
        (first[i]..first[i + 1])
            .map(|v| {
                let mine: Vec<Vec3> = sheets[i].iter().filter(|g| first[i] + g.1 == v).map(|g| crossing(g.0)).collect();
                Corner { p: mine.iter().fold(Vec3::ZERO, |s, q| s + *q) / mine.len().max(1) as f64, lo, hi, free: 0.0 }
            })
            .collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect();

    // Two lines between the same two sheets would be one edge with four faces: the second one gets
    // a vertex of its own in the middle.
    let mut extra: HashMap<(u64, u32, u32), u32> = HashMap::default();
    for i in 1..segs.len() {
        let s = &segs[i];
        let twin = |o: &Seg| (o.a, o.b) == (s.a, s.b) && vert(o.a, o.e[0]) == vert(s.a, s.e[0]) && vert(o.b, o.e[0]) == vert(s.b, s.e[0]);
        if (1..=3).any(|k| i >= k && twin(&segs[i - k])) {
            let (x, y) = (crossing(s.e[0]), crossing(s.e[1]));
            s.e.iter().for_each(|e| {
                extra.insert((*e, s.a.min(s.b), s.a.max(s.b)), at.len() as u32);
            });
            at.push(Corner::between((x + y) * 0.5, (x - y).len()));
        }
    }

    // One face for each smallest crossed edge.
    let mut faces: Vec<Vec<u32>> = in_runs(leaves.len(), 256, |i| {
        let mut out: Vec<Vec<u32>> = Vec::new();
        if sheets[i].is_empty() {
            return out;
        }
        let (p, s) = leaves[i];
        for &(e, _) in &sheets[i] {
            let (q, axis) = (unkey(e), (e >> (3 * BITS)) as usize);
            // The smallest leaf round the edge writes the face, the first one of equals.
            let mine = Tree::round(q, axis, s);
            if !mine.contains(&Some(p)) || t.halved(q, axis, s) {
                continue;
            }
            let round: Vec<u32> = mine.iter().filter_map(|c| c.and_then(|c| t.leaf(c, s)).and_then(Result::ok)).map(|(c, _)| id[&key(c)]).collect();
            let owner = mine.iter().flatten().find(|c| matches!(t.leaf(**c, s), Some(Ok((_, cs))) if cs == s));
            if round.len() < 4 || owner != Some(&p) {
                continue;
            }
            let mut f: Vec<u32> = Vec::with_capacity(5);
            for k in 0..4 {
                let (a, b) = (round[k], round[(k + 1) % 4]);
                if a == b {
                    continue;
                }
                f.push(vert(a, e));
                f.extend(extra.get(&(e, a.min(b), a.max(b))));
            }
            if !t.inside(q) {
                f.reverse();
            }
            out.push(f);
        }
        out
    })
    .into_iter()
    .flatten()
    .collect();
    if faces.iter().flatten().any(|v| *v == NONE) {
        return Err("the adapting mesh lost a corner; use another voxel or detail".into());
    }

    fan(&mut faces, &mut at);
    specks(&mut faces, &mut at, crumbs.fmax(SPECK * h));
    let faces = faces;

    // Even out: towards the middle of the neighbours, never out of the own cube.
    let build = |at: &[Corner]| {
        let mut m = PolyMesh::new();
        at.iter().for_each(|v| {
            m.add_vert(v.p);
        });
        faces.iter().for_each(|f| {
            m.add_face(f.iter().map(|&v| v as usize).collect::<smallvec::SmallVec<[usize; 4]>>(), op_id, Some("sdf"));
        });
        m
    };
    let plain = at.clone();
    for steps in [1, 3] {
        let mut sum = vec![(Vec3::ZERO, 0.0f64); at.len()];
        for f in &faces {
            for k in 0..f.len() {
                let (a, b) = (f[k] as usize, f[(k + 1) % f.len()] as usize);
                sum[a] = (sum[a].0 + at[b].p, sum[a].1 + 1.0);
                sum[b] = (sum[b].0 + at[a].p, sum[b].1 + 1.0);
            }
        }
        let (old, sum) = (&at, &sum);
        at = in_runs(old.len(), 256, |i| {
            let c = old[i];
            let mean = sum[i].0 / sum[i].1.fmax(1.0);
            if c.free > 0.0 {
                let r = Vec3::splat(0.2 * c.free);
                return Corner { p: t.pull(mean, mean - r, mean + r, steps), ..c };
            }
            let inner = (c.hi - c.lo) * 0.02;
            let (lo, hi) = (c.lo + inner, c.hi - inner);
            Corner { p: t.pull((c.p + (mean - c.p) * 0.6).max(lo).min(hi), lo, hi, steps), ..c }
        });
    }
    let mut last = Err(String::new());
    // Rarely two sheets close together touch after evening out: first ease the spot, then try without.
    for at in [&at, &plain] {
        let mut m = build(at);
        last = untangle(&mut m, &faces, h).and_then(|()| crate::sdf::sound(&m, h)).map(|()| m);
        if last.is_ok() {
            break;
        }
    }
    last
}

/// Where the mesh passes through itself in a spot of a few cubes, the points there move towards the
/// middle of their neighbours until the fold is gone. The shape changes by less than a small cube.
fn untangle(m: &mut PolyMesh, faces: &[Vec<u32>], h: f64) -> Result<(), String> {
    use crate::boolean::{check_self_intersections_with_witness, self_intersection_budget, OverlapCheck};
    let mut seen: Vec<Vec3> = Vec::new();
    for _ in 0..EASE {
        let (OverlapCheck::Overlap, Some(p)) = check_self_intersections_with_witness(m, self_intersection_budget(m)) else { return Ok(()) };
        // The same spot again: a wider ring.
        let again = seen.iter().filter(|q| (**q - p).len() < 6.0 * h).count();
        seen.push(p);
        let r = h * (2.5 + 1.5 * again.min(6) as f64);
        let near: Vec<&Vec<u32>> = faces.iter().filter(|f| f.iter().any(|v| (m.verts[*v as usize] - p).len() < r)).collect();
        for _ in 0..4 {
            let mut sum: HashMap<u64, (Vec3, f64)> = HashMap::default();
            for f in &near {
                for k in 0..f.len() {
                    let (a, b) = (f[k], f[(k + 1) % f.len()]);
                    for (v, w) in [(a, b), (b, a)] {
                        let e = sum.entry(u64::from(v)).or_insert((Vec3::ZERO, 0.0));
                        *e = (e.0 + m.verts[w as usize], e.1 + 1.0);
                    }
                }
            }
            for (v, (s, n)) in sum {
                let c = m.verts[v as usize];
                if (c - p).len() < r {
                    m.verts[v as usize] = c + (s / n - c) * 0.6;
                }
            }
        }
    }
    Ok(())
}

/// A mesh of an even grid without its loose crumbs: see [`specks`].
pub(crate) fn without_specks(mesh: &PolyMesh, least: f64, op_id: u32) -> PolyMesh {
    let mut faces: Vec<Vec<u32>> = mesh.faces.iter().map(|f| f.verts.iter().map(|v| *v as u32).collect()).collect();
    let mut at: Vec<Corner> = mesh.verts.iter().map(|p| Corner { p: *p, lo: *p, hi: *p, free: 0.0 }).collect();
    let before = at.len();
    specks(&mut faces, &mut at, least);
    if at.len() == before {
        return mesh.clone();
    }
    let mut m = PolyMesh::new();
    at.iter().for_each(|c| {
        m.add_vert(c.p);
    });
    faces.iter().for_each(|f| {
        m.add_face(f.iter().map(|&v| v as usize).collect::<smallvec::SmallVec<[usize; 4]>>(), op_id, Some("sdf"));
    });
    m
}

/// Drops loose crumbs and bubbles smaller than `least` in every direction: relief leaves them beside
/// thin rims, and each one would cost triangles and a place in the texture. A sealed cavity counts by
/// its volume: the slits left between blocks can be long, but nobody ever sees them.
fn specks(faces: &mut Vec<Vec<u32>>, at: &mut Vec<Corner>, least: f64) {
    fn root(up: &mut [u32], mut v: u32) -> u32 {
        while up[v as usize] != v {
            up[v as usize] = up[up[v as usize] as usize];
            v = up[v as usize];
        }
        v
    }
    let mut up: Vec<u32> = (0..at.len() as u32).collect();
    for w in faces.iter().flat_map(|f| f.windows(2)) {
        let (a, b) = (root(&mut up, w[0]), root(&mut up, w[1]));
        up[a.max(b) as usize] = a.min(b);
    }
    let of: Vec<u32> = (0..at.len() as u32).map(|v| root(&mut up, v)).collect();
    let mut size: HashMap<u64, (Vec3, Vec3)> = HashMap::default();
    for (c, r) in at.iter().zip(&of) {
        let e = size.entry(u64::from(*r)).or_insert((c.p, c.p));
        *e = (e.0.min(c.p), e.1.max(c.p));
    }
    let mut volume: HashMap<u64, f64> = HashMap::default();
    for f in faces.iter() {
        let p = |k: usize| at[f[k] as usize].p;
        let v: f64 = (1..f.len() - 1).map(|k| p(0).dot(p(k).cross(p(k + 1)))).sum();
        *volume.entry(u64::from(of[f[0] as usize])).or_insert(0.0) += v / 6.0;
    }
    let large = |r: u32| {
        size.get(&u64::from(r)).is_some_and(|(lo, hi)| {
            let d = *hi - *lo;
            let v = volume.get(&u64::from(r)).copied().unwrap_or(0.0);
            d.x.fmax(d.y).fmax(d.z) >= least && (v >= 0.0 || -v >= least * least * least)
        })
    };
    // A body that is nothing but specks stays as it is.
    if size.len() < 2 || !of.iter().any(|r| large(*r)) {
        return;
    }
    let mut new = vec![NONE; at.len()];
    let mut kept = Vec::with_capacity(at.len());
    for (v, c) in at.iter().enumerate().filter(|(v, _)| large(of[*v])) {
        new[v] = kept.len() as u32;
        kept.push(*c);
    }
    faces.retain(|f| new[f[0] as usize] != NONE);
    faces.iter_mut().flatten().for_each(|v| *v = new[*v as usize]);
    *at = kept;
}

/// A face whose diagonal is an edge or a diagonal elsewhere has no triangles of its own: it gets a
/// vertex in its middle. So does a face with more than four corners.
fn fan(faces: &mut Vec<Vec<u32>>, at: &mut Vec<Corner>) {
    let pair = |a: u32, b: u32| u64::from(a.min(b)) << 32 | u64::from(a.max(b));
    let across = |f: &[u32]| if f.len() == 4 { vec![pair(f[0], f[2]), pair(f[1], f[3])] } else { Vec::new() };
    let mut lines: Vec<u64> = faces.iter().flat_map(|f| across(f)).collect();
    lines.sort_unstable();
    let mut taken: HashSet<u64> = lines.windows(2).filter(|w| w[0] == w[1]).map(|w| w[0]).collect();
    for f in faces.iter() {
        for k in 0..f.len() {
            let e = pair(f[k], f[(k + 1) % f.len()]);
            if lines.binary_search(&e).is_ok() {
                taken.insert(e);
            }
        }
    }
    let mut more = Vec::new();
    faces.retain(|f| {
        if f.len() < 4 || f.len() == 4 && !across(f).iter().any(|e| taken.contains(e)) {
            return true;
        }
        let mid = f.iter().fold(Vec3::ZERO, |s, &v| s + at[v as usize].p) / f.len() as f64;
        let m = at.len() as u32;
        at.push(Corner::between(mid, (at[f[0] as usize].p - at[f[2] as usize].p).len()));
        more.extend((0..f.len()).map(|k| vec![f[k], f[(k + 1) % f.len()], m]));
        false
    });
    faces.extend(more);
}

/// Start of the whole side of size `s` that the point `p` lies on.
fn ring_start(mut p: P, axis: usize, s: u32) -> P {
    p[axis] = p[axis] >> s << s;
    p
}

#[cfg(test)]
#[path = "sdf_adapt_tests.rs"]
mod tests;
