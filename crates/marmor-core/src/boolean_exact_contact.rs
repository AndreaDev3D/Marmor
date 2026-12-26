//! Exact contacts for the exact boolean: the arrangement built where the operands' surfaces touch
//! exactly (a vertex of one lying in a face of the other, an edge lying in a face, edges meeting
//! edges, collinear edge runs), without moving either operand.
//!
//! The plain attempt breaks every exact zero of its orientation tests the same way ("just above
//! the plane") and keys each crossing point by (edge, triangle). Where the surfaces touch, one
//! geometric point then gets several ids and the seam chains break. Here, as in Blender's
//! `mesh_intersect.cc`, a zero is a zero:
//! 1. Every intersection point gets one id from its minimal supports: an input vertex, an edge of
//!    one operand through the interior of a triangle of the other (`Ef`), or an edge of each
//!    meeting at one point (`Ee`). Snapped vertices at one grid point are one vertex. All tests are
//!    `i128` orientation tests on the 2^30 grid; parameters along edges are exact rationals.
//! 2. Two triangles meet in the segment between the points found on both (0, 1 or 2 ids). A
//!    segment that runs along an edge of a triangle does not split it; it only bounds patches.
//! 3. Each fragment next to a seam segment is classified exactly, as `mesh_boolean.cc` sorts the
//!    triangles around an edge: inside the other operand when it leaves the segment below the
//!    other's triangle there, or into the other's wedge where the segment lies along one of its
//!    edges (convex wedge: below both faces; reflex: below either). A patch whose fragments
//!    disagree, triangles overlapping in one plane, or a seam point the chain splitter cannot
//!    take declines (the caller goes on to the moved tool).

use crate::fmath::Fmath;
use super::{
    bridge_hole, build_side, ear_clip, ekey, find, finish, give_up, orient3d, point_in_poly, poly_area2, push_kept, Region, Seg, Side, Sub,
    TagTable, GRID, MAX_POLY, Q,
};
use super::super::{BoolOp, TriBvh};
use crate::math::Vec3;
use crate::mesh::{Material, PolyMesh};
use smallvec::SmallVec;
use std::cmp::Ordering;
use crate::hash::{HashMap, HashSet};

type R<T> = Result<T, &'static str>;

/// Where a point lies on one operand: a vertex, the interior of an edge, the interior of a triangle.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sup {
    None,
    V(u32),
    E(u64),
    F(u32),
}

/// Key of a point that is not an input vertex.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    /// (side of the edge, edge, triangle of the other side)
    Ef(u8, u64, u32),
    /// (edge of A, edge of B)
    Ee(u64, u64),
}

/// Exact parameter `num / den` (`den > 0`) along an edge, from its lower-id end.
#[derive(Clone, Copy)]
struct Par {
    num: i128,
    den: i128,
}

impl Par {
    fn new(num: i128, den: i128) -> Self {
        if den < 0 {
            Self { num: -num, den: -den }
        } else {
            Self { num, den }
        }
    }
    fn f(self) -> f64 {
        (self.num as f64 / self.den as f64).clamp(0.0, 1.0)
    }
}

/// 128 x 128 -> 256-bit unsigned product as (high, low).
fn umul(a: u128, b: u128) -> (u128, u128) {
    const M: u128 = u64::MAX as u128;
    let (a1, a0) = (a >> 64, a & M);
    let (b1, b0) = (b >> 64, b & M);
    let (p00, p01, p10, p11) = (a0 * b0, a0 * b1, a1 * b0, a1 * b1);
    let mid = (p00 >> 64) + (p01 & M) + (p10 & M);
    let lo = (p00 & M) | (mid << 64);
    let hi = p11 + (p01 >> 64) + (p10 >> 64) + (mid >> 64);
    (hi, lo)
}

/// Exact comparison of `a * b` with `c * d`.
fn cmp_prod(a: i128, b: i128, c: i128, d: i128) -> Ordering {
    let s1 = a.signum() * b.signum();
    let s2 = c.signum() * d.signum();
    if s1 != s2 {
        return s1.cmp(&s2);
    }
    let o = umul(a.unsigned_abs(), b.unsigned_abs()).cmp(&umul(c.unsigned_abs(), d.unsigned_abs()));
    if s1 >= 0 {
        o
    } else {
        o.reverse()
    }
}

fn cmp_par(x: Par, y: Par) -> Ordering {
    cmp_prod(x.num, y.den, y.num, x.den)
}

fn sub3(a: &Q, b: &Q) -> [i128; 3] {
    [(a[0] - b[0]) as i128, (a[1] - b[1]) as i128, (a[2] - b[2]) as i128]
}

fn cross3(u: [i128; 3], v: [i128; 3]) -> [i128; 3] {
    [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
}

fn dominant(n: &[i128; 3]) -> usize {
    let a = n.map(i128::unsigned_abs);
    if a[0] >= a[1] && a[0] >= a[2] {
        0
    } else if a[1] >= a[2] {
        1
    } else {
        2
    }
}

/// 2D orientation of `a, b, c` in the plane dropping axis `k` (equals that component of the 3D cross).
fn orient2(a: &Q, b: &Q, c: &Q, k: usize) -> i128 {
    let (i, j) = ((k + 1) % 3, (k + 2) % 3);
    let (bx, by) = ((b[i] - a[i]) as i128, (b[j] - a[j]) as i128);
    let (cx, cy) = ((c[i] - a[i]) as i128, (c[j] - a[j]) as i128);
    bx * cy - by * cx
}

/// Where a point lies relative to a triangle: edge `k` runs from corner `k` to corner `k + 1`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Loc {
    Out,
    In,
    Edge(usize),
    Vert(usize),
}

/// Reads the three edge signs of an inside test (`all_same`: any common sign means inside).
fn loc_from(o: [i128; 3], all_same: bool) -> Loc {
    let neg = o.iter().any(|&x| x < 0);
    let pos = o.iter().any(|&x| x > 0);
    if (neg && pos) || (!all_same && neg) {
        return Loc::Out;
    }
    let zeros: SmallVec<[usize; 3]> = (0..3).filter(|&k| o[k] == 0).collect();
    match zeros.len() {
        0 => Loc::In,
        1 => Loc::Edge(zeros[0]),
        2 => {
            let nz = (0..3).find(|&k| o[k] != 0).unwrap_or(0);
            Loc::Vert((nz + 2) % 3)
        }
        _ => Loc::Out,
    }
}

/// Point `p` lying exactly in the plane of triangle `t` (normal `n`): inside, on an edge, at a corner?
fn locate_in_plane(p: &Q, t: [&Q; 3], n: &[i128; 3]) -> Loc {
    let k = dominant(n);
    let s = n[k].signum();
    let o = [0, 1, 2].map(|e| orient2(t[e], t[(e + 1) % 3], p, k) * s);
    loc_from(o, false)
}

/// Where the line `p -> q` (crossing the plane of `t`) meets triangle `t`.
fn line_vs_tri(p: &Q, q: &Q, t: [&Q; 3]) -> Loc {
    let o = [0, 1, 2].map(|e| orient3d(p, q, t[e], t[(e + 1) % 3]));
    loc_from(o, true)
}

/// Do two triangles lying in one plane overlap with positive area?
fn coplanar_overlap(a: [&Q; 3], b: [&Q; 3], n: &[i128; 3]) -> bool {
    let k = dominant(n);
    for (p, q) in [(a, b), (b, a)] {
        for e in 0..3 {
            let own = orient2(p[e], p[(e + 1) % 3], p[(e + 2) % 3], k).signum();
            if own == 0 {
                continue;
            }
            if q.iter().all(|v| orient2(p[e], p[(e + 1) % 3], v, k).signum() * own <= 0) {
                return false;
            }
        }
    }
    true
}

struct Ctx<'s> {
    sides: [&'s Side; 2],
    /// Exact (unnormalised) normal of every triangle, per side.
    nrm: [Vec<[i128; 3]>; 2],
    /// Global id of each side's input vertices (B's vertices at A's grid points are A's).
    gid: [Vec<u32>; 2],
    gpos: Vec<Vec3>,
    /// Per global point: support on A, support on B.
    sup: Vec<[Sup; 2]>,
    keys: HashMap<Key, u32>,
    /// Per side: points inside each edge, with their parameter from the lower-id end.
    rim: [HashMap<u64, Vec<(Par, u32)>>; 2],
    /// Per side: seam segments in each triangle (endpoints, triangle of the other side).
    segs: [HashMap<u32, Vec<Seg>>; 2],
    edge_tris: [HashMap<u64, SmallVec<[u32; 2]>>; 2],
    /// Some triangle pair touches (meets in at least one point).
    touched: bool,
}

impl<'s> Ctx<'s> {
    fn q(&self, s: usize, v: u32) -> &'s Q {
        let side: &'s Side = self.sides[s];
        &side.q[v as usize]
    }

    fn tri_q(&self, s: usize, t: u32) -> [&'s Q; 3] {
        let i = self.sides[s].idx[t as usize];
        [self.q(s, i[0]), self.q(s, i[1]), self.q(s, i[2])]
    }

    fn sup_of(&self, o: usize, t: u32, loc: Loc) -> Sup {
        let i = self.sides[o].idx[t as usize];
        match loc {
            Loc::In => Sup::F(t),
            Loc::Edge(k) => Sup::E(ekey(i[k], i[(k + 1) % 3])),
            Loc::Vert(k) => Sup::V(i[k]),
            Loc::Out => Sup::None,
        }
    }

    /// Parameter of grid point `p` (lying on the edge) along edge `e` of side `s`.
    fn vertex_par(&self, s: usize, e: u64, p: &Q) -> Par {
        let (lo, hi) = ((e >> 32) as u32, (e & 0xffff_ffff) as u32);
        let (ql, qh) = (self.q(s, lo), self.q(s, hi));
        let d = sub3(qh, ql);
        let w = sub3(p, ql);
        Par::new(w[0] * d[0] + w[1] * d[1] + w[2] * d[2], d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
    }

    fn edge_pos(&self, s: usize, e: u64, t: Par) -> Vec3 {
        let (lo, hi) = ((e >> 32) as usize, (e & 0xffff_ffff) as usize);
        self.sides[s].pos[lo].lerp(self.sides[s].pos[hi], t.f())
    }

    /// Input vertex `v` of side `s` found lying on the other side at `sup_o`.
    fn vertex_point(&mut self, s: usize, v: u32, sup_o: Sup) -> R<u32> {
        let g = self.gid[s][v as usize];
        let o = 1 - s;
        match self.sup[g as usize][o] {
            Sup::None => {
                self.sup[g as usize][o] = sup_o;
                if let Sup::E(e) = sup_o {
                    let p = *self.q(s, v);
                    let par = self.vertex_par(o, e, &p);
                    self.rim[o].entry(e).or_default().push((par, g));
                }
            }
            cur if cur != sup_o => return Err("a contact point with two places on the other operand"),
            _ => {}
        }
        Ok(g)
    }

    fn new_point(&mut self, key: Key, pos: Vec3, sup: [Sup; 2]) -> (u32, bool) {
        if let Some(&id) = self.keys.get(&key) {
            return (id, false);
        }
        let id = self.gpos.len() as u32;
        self.gpos.push(pos);
        self.sup.push(sup);
        self.keys.insert(key, id);
        (id, true)
    }

    /// Edge `lo -> hi` of side `s` crossing the plane of triangle `t` of the other side, at `loc`.
    fn edge_point(&mut self, s: usize, lo: u32, hi: u32, t: u32, loc: Loc) -> R<Option<u32>> {
        let o = 1 - s;
        let e = ekey(lo, hi);
        match loc {
            Loc::Out => Ok(None),
            Loc::In => {
                let tq = self.tri_q(o, t);
                let dl = orient3d(tq[0], tq[1], tq[2], self.q(s, lo));
                let dh = orient3d(tq[0], tq[1], tq[2], self.q(s, hi));
                let par = Par::new(dl, dl - dh);
                let pos = self.edge_pos(s, e, par);
                let mut sup = [Sup::None; 2];
                sup[s] = Sup::E(e);
                sup[o] = Sup::F(t);
                let (id, fresh) = self.new_point(Key::Ef(s as u8, e, t), pos, sup);
                if fresh {
                    self.rim[s].entry(e).or_default().push((par, id));
                }
                Ok(Some(id))
            }
            Loc::Edge(k) => {
                let ti = self.sides[o].idx[t as usize];
                let eo = ekey(ti[k], ti[(k + 1) % 3]);
                let (ea, eb) = if s == 0 { (e, eo) } else { (eo, e) };
                let key = Key::Ee(ea, eb);
                if let Some(&id) = self.keys.get(&key) {
                    return Ok(Some(id));
                }
                let (pa, pb) = self.edge_edge_pars(ea, eb).ok_or("edges meeting along a line")?;
                let pos = self.edge_pos(0, ea, pa);
                let (id, _) = self.new_point(key, pos, [Sup::E(ea), Sup::E(eb)]);
                self.rim[0].entry(ea).or_default().push((pa, id));
                self.rim[1].entry(eb).or_default().push((pb, id));
                Ok(Some(id))
            }
            Loc::Vert(k) => {
                let ti = self.sides[o].idx[t as usize];
                self.vertex_point(o, ti[k], Sup::E(e)).map(Some)
            }
        }
    }

    /// Parameters along edge `ea` of A and `eb` of B of the point where they cross (they meet).
    fn edge_edge_pars(&self, ea: u64, eb: u64) -> Option<(Par, Par)> {
        let (a0, a1) = (self.q(0, (ea >> 32) as u32), self.q(0, (ea & 0xffff_ffff) as u32));
        let (b0, b1) = (self.q(1, (eb >> 32) as u32), self.q(1, (eb & 0xffff_ffff) as u32));
        let (da, db, w) = (sub3(a1, a0), sub3(b1, b0), sub3(b0, a0));
        let c = cross3(da, db);
        if c == [0; 3] {
            return None;
        }
        let k = dominant(&c);
        let (i, j) = ((k + 1) % 3, (k + 2) % 3);
        let cr = |u: [i128; 3], v: [i128; 3]| u[i] * v[j] - u[j] * v[i];
        let den = cr(da, db);
        Some((Par::new(cr(w, db), den), Par::new(cr(w, da), den)))
    }

    fn pair(&mut self, ia: u32, ib: u32) -> R<()> {
        let (na, nb) = (self.nrm[0][ia as usize], self.nrm[1][ib as usize]);
        if na == [0; 3] || nb == [0; 3] {
            // A zero-area triangle crosses nothing; its patch carries it through.
            return Ok(());
        }
        let (qa, qb) = (self.tri_q(0, ia), self.tri_q(1, ib));
        let da = [0, 1, 2].map(|i| orient3d(qb[0], qb[1], qb[2], qa[i]).signum());
        if da.iter().all(|&s| s > 0) || da.iter().all(|&s| s < 0) {
            return Ok(());
        }
        if da == [0; 3] {
            return if coplanar_overlap(qa, qb, &na) { Err("coplanar overlapping triangles") } else { Ok(()) };
        }
        let db = [0, 1, 2].map(|i| orient3d(qa[0], qa[1], qa[2], qb[i]).signum());
        if db.iter().all(|&s| s > 0) || db.iter().all(|&s| s < 0) || db == [0; 3] {
            return Ok(());
        }
        let mut hit: SmallVec<[u32; 4]> = SmallVec::new();
        for (s, t, other, d, n_other) in [(0usize, ia, ib, da, nb), (1usize, ib, ia, db, na)] {
            let o = 1 - s;
            let ti = self.sides[s].idx[t as usize];
            let to = self.tri_q(o, other);
            for i in 0..3 {
                if d[i] == 0 {
                    let p = *self.q(s, ti[i]);
                    let loc = locate_in_plane(&p, to, &n_other);
                    if loc != Loc::Out {
                        let sup = self.sup_of(o, other, loc);
                        let id = self.vertex_point(s, ti[i], sup)?;
                        if !hit.contains(&id) {
                            hit.push(id);
                        }
                    }
                }
            }
            for e in 0..3 {
                let f = (e + 1) % 3;
                if d[e] * d[f] < 0 {
                    let (lo, hi) = if ti[e] < ti[f] { (ti[e], ti[f]) } else { (ti[f], ti[e]) };
                    let loc = line_vs_tri(self.q(s, lo), self.q(s, hi), to);
                    if let Some(id) = self.edge_point(s, lo, hi, other, loc)? {
                        if !hit.contains(&id) {
                            hit.push(id);
                        }
                    }
                }
            }
        }
        self.touched |= !hit.is_empty();
        match hit.len() {
            0 | 1 => Ok(()),
            2 => {
                self.segs[0].entry(ia).or_default().push((hit[0], hit[1], ib));
                self.segs[1].entry(ib).or_default().push((hit[0], hit[1], ia));
                Ok(())
            }
            _ => Err("triangle pair meeting in more than two points"),
        }
    }

    /// Is global point `g` on edge `k` of triangle `t` of side `s` (its ends included)?
    fn on_edge(&self, s: usize, t: &[u32; 3], k: usize, g: u32) -> bool {
        let (u, w) = (t[k], t[(k + 1) % 3]);
        match self.sup[g as usize][s] {
            Sup::V(v) => v == u || v == w,
            Sup::E(e) => e == ekey(u, w),
            _ => false,
        }
    }

    /// The other side's edge a segment runs along, if it does (both ends on it).
    fn along_other_edge(&self, o: usize, other_tri: u32, p: u32, q: u32) -> Option<u64> {
        let t = self.sides[o].idx[other_tri as usize];
        (0..3).find(|&k| self.on_edge(o, &t, k, p) && self.on_edge(o, &t, k, q)).map(|k| ekey(t[k], t[(k + 1) % 3]))
    }

    /// Does the surface of side `s`'s triangle `t` on the left of `u -> w` (a piece of the segment
    /// `rec`, seen against the triangle's normal) go into the other operand?
    fn inside_left(&self, s: usize, t: u32, u: u32, w: u32, rec: &Seg) -> R<bool> {
        let o = 1 - s;
        let side = self.sides[s];
        let ti = side.idx[t as usize];
        // The triangle corner farthest from the segment's line stands for its side of it: all of
        // that half of the triangle lies on one side of each plane through the line.
        let d = self.gpos[w as usize] - self.gpos[u as usize];
        let left = side.tris[t as usize].normal.cross(d);
        // The corner farthest on the left decides the left half-plane directly: every point of
        // that open half-plane lies on the same side of any plane through the seam line, so no
        // inversion is needed (inverting a right-side answer is wrong where the other surface
        // only touches the line, a kiss). Only a seam on the triangle's own rim has no corner on
        // its left; there the right side is inverted.
        let mut best = (0.0f64, 0usize);
        let mut worst = (0.0f64, 0usize);
        for (k, &c) in ti.iter().enumerate() {
            let v = left.dot(side.pos[c as usize] - self.gpos[u as usize]);
            if v > best.0 {
                best = (v, k);
            }
            if v < worst.0 {
                worst = (v, k);
            }
        }
        if best.0 == 0.0 {
            best = worst;
        }
        if best.0 == 0.0 {
            return Err("a seam segment with no side");
        }
        let corner = self.q(s, ti[best.1]);
        let side_sign = |tri: u32| -> i128 {
            let tq = self.tri_q(o, tri);
            orient3d(tq[0], tq[1], tq[2], corner).signum()
        };
        let inside = match self.along_other_edge(o, rec.2, rec.0, rec.1) {
            None => match side_sign(rec.2) {
                0 => return Err("a seam segment in the plane of the other triangle"),
                x => x < 0,
            },
            Some(e) => {
                let ts = self.edge_tris[o].get(&e).ok_or("a seam edge with no faces")?;
                if ts.len() != 2 {
                    return Err("a seam along an edge without two faces");
                }
                let (t1, t2) = (ts[0], ts[1]);
                let i2 = self.sides[o].idx[t2 as usize];
                let (lo, hi) = ((e >> 32) as u32, (e & 0xffff_ffff) as u32);
                let far = *i2.iter().find(|&&v| v != lo && v != hi).ok_or("a degenerate face on a seam edge")?;
                let tq1 = self.tri_q(o, t1);
                let r = orient3d(tq1[0], tq1[1], tq1[2], self.q(o, far)).signum();
                let (o1, o2) = (side_sign(t1), side_sign(t2));
                if r == 0 {
                    if o1 == 0 {
                        return Err("a seam segment in the plane of the other triangle");
                    }
                    o1 < 0
                } else {
                    let reflex = r > 0;
                    if o1 == 0 || o2 == 0 {
                        reflex
                    } else if reflex {
                        o1 < 0 || o2 < 0
                    } else {
                        o1 < 0 && o2 < 0
                    }
                }
            }
        };
        Ok(if best.0 > 0.0 { inside } else { !inside })
    }

    /// Cuts every triangle of side `s` along its seam; returns the fragments, each with the class
    /// its seam segments give it (`None`: no segment on its rim), and the seam edges.
    fn split(&self, s: usize, constraints: &mut HashSet<u64>) -> R<(Vec<Sub>, Vec<Option<bool>>)> {
        let side = self.sides[s];
        let g = &self.gid[s];
        let mut subs: Vec<Sub> = Vec::with_capacity(side.tris.len() + self.segs[s].len() * 4);
        let mut cls: Vec<Option<bool>> = Vec::with_capacity(subs.capacity());
        let none: Vec<Seg> = Vec::new();
        let mut pieces: Vec<[u32; 3]> = Vec::new();
        for (ti, t) in side.idx.iter().enumerate() {
            let tsegs = self.segs[s].get(&(ti as u32)).unwrap_or(&none);
            let lists: [Option<&Vec<(Par, u32)>>; 3] = [0, 1, 2].map(|k| self.rim[s].get(&ekey(t[k], t[(k + 1) % 3])));
            let corners = [g[t[0] as usize], g[t[1] as usize], g[t[2] as usize]];
            if tsegs.is_empty() && lists.iter().all(Option::is_none) {
                subs.push(Sub { v: corners, src: ti as u32 });
                cls.push(None);
                continue;
            }
            // Rim runs: corner k, the points inside edge k in order, corner k + 1.
            let runs: [Vec<u32>; 3] = [0, 1, 2].map(|k| {
                let mut r = vec![corners[k]];
                if let Some(l) = lists[k] {
                    if t[k] < t[(k + 1) % 3] {
                        r.extend(l.iter().map(|&(_, id)| id));
                    } else {
                        r.extend(l.iter().rev().map(|&(_, id)| id));
                    }
                }
                r.push(corners[(k + 1) % 3]);
                r
            });
            let boundary: Vec<u32> = runs.iter().flat_map(|r| r[..r.len() - 1].iter().copied()).collect();
            let mut inner: Vec<Seg> = Vec::new();
            let mut seam: HashMap<u64, SmallVec<[Seg; 2]>> = HashMap::default();
            for rec in tsegs {
                let (p, q) = (rec.0, rec.1);
                match (0..3).find(|&k| self.on_edge(s, t, k, p) && self.on_edge(s, t, k, q)) {
                    Some(k) => {
                        let r = &runs[k];
                        let (Some(i), Some(j)) = (r.iter().position(|&x| x == p), r.iter().position(|&x| x == q)) else {
                            return Err("a rim segment off its edge");
                        };
                        for m in i.min(j)..i.max(j) {
                            seam.entry(ekey(r[m], r[m + 1])).or_default().push(*rec);
                        }
                    }
                    None => {
                        inner.push(*rec);
                        seam.entry(ekey(p, q)).or_default().push(*rec);
                    }
                }
            }
            prune_dangling(&mut inner, &boundary);
            pieces.clear();
            subdivide_contact(&boundary, &inner, side.tris[ti].normal, &self.gpos, &mut pieces)?;
            for pc in &pieces {
                let mut c: Option<bool> = None;
                for k in 0..3 {
                    let (u, w) = (pc[k], pc[(k + 1) % 3]);
                    let Some(recs) = seam.get(&ekey(u, w)) else { continue };
                    for rec in recs {
                        let v = self.inside_left(s, ti as u32, u, w, rec)?;
                        if c.is_some_and(|x| x != v) {
                            return Err("a fragment both inside and outside at its seam");
                        }
                        c = Some(v);
                    }
                }
                subs.push(Sub { v: *pc, src: ti as u32 });
                cls.push(c);
            }
            constraints.extend(seam.keys().copied());
        }
        Ok((subs, cls))
    }
}

/// Cuts one triangle along its seam segments and triangulates the pieces, like the plain
/// attempt's `subdivide`, plus what exact contacts add: a seam loop that touches the rim at one
/// point (the other operand's face meets this edge at a single point) closes a region of its own
/// and pinches the region around it at that point.
fn subdivide_contact(boundary: &[u32], segs: &[Seg], normal: Vec3, gpos: &[Vec3], out: &mut Vec<[u32; 3]>) -> R<()> {
    let mut gids: Vec<u32> = boundary.to_vec();
    let mut local: HashMap<u32, u32> = crate::hash::map_for(boundary.len() + segs.len() * 2);
    for (i, &g) in boundary.iter().enumerate() {
        if local.insert(g, i as u32).is_some() {
            return Err("a rim point listed twice");
        }
    }
    let nb = boundary.len() as u32;
    for &(p, q, _) in segs {
        for g in [p, q] {
            local.entry(g).or_insert_with(|| {
                gids.push(g);
                (gids.len() - 1) as u32
            });
        }
    }
    let (ax, ay, az) = (normal.x.abs(), normal.y.abs(), normal.z.abs());
    let proj = |p: Vec3| -> [f64; 2] {
        if ax >= ay && ax >= az {
            if normal.x > 0.0 { [p.y, p.z] } else { [p.z, p.y] }
        } else if ay >= az {
            if normal.y > 0.0 { [p.z, p.x] } else { [p.x, p.z] }
        } else if normal.z > 0.0 {
            [p.x, p.y]
        } else {
            [p.y, p.x]
        }
    };
    let p2: Vec<[f64; 2]> = gids.iter().map(|&g| proj(gpos[g as usize])).collect();
    let n = gids.len();
    let mut adj: Vec<SmallVec<[u32; 2]>> = vec![SmallVec::new(); n];
    for &(p, q, _) in segs {
        let (lp, lq) = (local[&p], local[&q]);
        if lp == lq || adj[lp as usize].contains(&lq) {
            continue;
        }
        adj[lp as usize].push(lq);
        adj[lq as usize].push(lp);
    }
    for (i, a) in adj.iter().enumerate() {
        let on_rim = (i as u32) < nb;
        if (on_rim && a.len() > 2) || (!on_rim && a.len() != 2) {
            if std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
                eprintln!("  contact point {} at {:?} rim={on_rim} segs={}", gids[i], gpos[gids[i] as usize], a.len());
            }
            return Err("seam point with a wrong number of segments");
        }
    }
    let mut regions: Vec<Region> = vec![Region { outer: (0..nb).collect(), holes: Vec::new() }];
    let mut visited = vec![false; n];
    // Segments walked, by their rim end: a rim point may end several chains.
    let mut used: HashSet<(u32, u32)> = HashSet::default();
    for s in 0..nb {
        visited[s as usize] = true;
        let starts: SmallVec<[u32; 2]> = adj[s as usize].clone();
        for &first in &starts {
            if used.contains(&(s, first)) {
                continue;
            }
            used.insert((s, first));
            let mut chain: Vec<u32> = vec![s];
            let (mut prev, mut cur) = (s, first);
            loop {
                if cur == s {
                    break;
                }
                if cur < nb {
                    used.insert((cur, prev));
                    chain.push(cur);
                    break;
                }
                if visited[cur as usize] || chain.len() > n {
                    return Err("seam chain revisits a point");
                }
                visited[cur as usize] = true;
                chain.push(cur);
                let a = &adj[cur as usize];
                let next = if a[0] == prev { a[1] } else { a[0] };
                if next == prev {
                    return Err("seam chain doubles back");
                }
                prev = cur;
                cur = next;
            }
            if cur == s {
                // A loop through one rim point: its own region, pinched into the one around it.
                used.insert((s, prev));
                let mut lp: Vec<u32> = chain.clone();
                let area = poly_area2(&lp, &p2);
                if area < 0.0 {
                    lp.reverse();
                    lp.rotate_right(1);
                }
                let Some((ri, i)) = regions.iter().enumerate().find_map(|(ri, r)| r.outer.iter().position(|&x| x == s).map(|i| (ri, i))) else {
                    return Err("seam loop off every region");
                };
                // The region around goes once round the loop the other way, from s back to s.
                let mut around: Vec<u32> = lp[1..].iter().rev().copied().collect();
                around.push(s);
                let outer = &mut regions[ri].outer;
                outer.splice(i + 1..i + 1, around);
                regions.push(Region { outer: lp, holes: Vec::new() });
                continue;
            }
            let t = cur;
            // A rim point with two seams is shared by the two regions the first one made; the
            // second seam's other end lies on the rim of only one of them.
            let found: SmallVec<[(usize, usize, usize); 2]> = regions
                .iter()
                .enumerate()
                .filter_map(|(ri, r)| {
                    let i = r.outer.iter().position(|&x| x == s)?;
                    let j = r.outer.iter().position(|&x| x == t)?;
                    Some((ri, i, j))
                })
                .collect();
            // Two chains between the same rim points (a lens): the second lies in the region that
            // holds the middle of its first segment.
            let lens = found.len() > 1;
            let pick: SmallVec<[(usize, usize, usize); 2]> = if lens {
                let (a, b) = (p2[chain[0] as usize], p2[chain[1] as usize]);
                let mid = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
                found.iter().copied().filter(|&(ri, _, _)| point_in_poly(mid, &regions[ri].outer, &p2)).collect()
            } else {
                found
            };
            let &[(ri, i, j)] = pick.as_slice() else {
                return Err(if lens { "two seams between the same rim points" } else { "seam chain ends in two different regions" });
            };
            if i == j {
                return Err("seam chain starts and ends at one rim point");
            }
            let outer = std::mem::take(&mut regions[ri].outer);
            let walk = |from: usize, to: usize| -> Vec<u32> {
                let mut w = Vec::new();
                let mut k = from;
                loop {
                    w.push(outer[k]);
                    if k == to {
                        break;
                    }
                    k = (k + 1) % outer.len();
                }
                w
            };
            let inner = &chain[1..chain.len() - 1];
            let mut p1 = walk(i, j);
            p1.extend(inner.iter().rev());
            let mut p2_ = walk(j, i);
            p2_.extend(inner.iter());
            regions[ri].outer = p1;
            regions.push(Region { outer: p2_, holes: Vec::new() });
        }
    }
    let mut loops: Vec<(f64, Vec<u32>)> = Vec::new();
    for s in nb..n as u32 {
        if visited[s as usize] {
            continue;
        }
        let mut lp: Vec<u32> = vec![s];
        visited[s as usize] = true;
        let (mut prev, mut cur) = (s, adj[s as usize][0]);
        while cur != s {
            if visited[cur as usize] || cur < nb || lp.len() > n {
                return Err("broken seam loop");
            }
            visited[cur as usize] = true;
            lp.push(cur);
            let a = &adj[cur as usize];
            let next = if a[0] == prev { a[1] } else { a[0] };
            prev = cur;
            cur = next;
        }
        if lp.len() < 3 {
            return Err("seam loop of fewer than 3 points");
        }
        let mut area = poly_area2(&lp, &p2);
        if area < 0.0 {
            lp.reverse();
            area = -area;
        }
        loops.push((area, lp));
    }
    loops.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, lp) in loops {
        let probe = p2[lp[0] as usize];
        let mut best: Option<(f64, usize)> = None;
        for (ri, r) in regions.iter().enumerate() {
            if r.outer.len() >= 3 && point_in_poly(probe, &r.outer, &p2) {
                let ar = poly_area2(&r.outer, &p2).abs();
                if best.is_none_or(|(ba, _)| ar < ba) {
                    best = Some((ar, ri));
                }
            }
        }
        let Some((_, ri)) = best else {
            return Err("seam loop outside every region");
        };
        let mut hole = lp.clone();
        hole.reverse();
        regions[ri].holes.push(hole);
        regions.push(Region { outer: lp, holes: Vec::new() });
    }
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for r in &mut regions {
        if r.outer.len() < 3 {
            continue;
        }
        if r.outer.len() + r.holes.iter().map(Vec::len).sum::<usize>() > MAX_POLY {
            return Err("polygon too large");
        }
        let mut holes = std::mem::take(&mut r.holes);
        while let Some(h) = holes.pop() {
            if bridge_hole(&mut r.outer, &h, &holes, &p2).is_none() {
                return Err("no bridge into a hole");
            }
        }
        ear_clip(&r.outer, &p2, &mut tris);
    }
    out.extend(tris.iter().map(|t| [gids[t[0] as usize], gids[t[1] as usize], gids[t[2] as usize]]));
    Ok(())
}

/// Drops the seam segments that end inside the triangle without going on: where the operands
/// only touch along a line (one lies against the other there, crossing nowhere), the chain stops
/// at a point inside the face. Such a chain bounds no region, so it does not cut the face; the
/// fragments on both sides of it are on the same side of the other operand anyway.
fn prune_dangling(inner: &mut Vec<Seg>, boundary: &[u32]) {
    let rim: HashSet<u32> = boundary.iter().copied().collect();
    let mut seen: HashSet<u64> = HashSet::default();
    inner.retain(|s| s.0 != s.1 && seen.insert(ekey(s.0, s.1)));
    loop {
        let mut deg: HashMap<u32, u32> = HashMap::default();
        for s in inner.iter() {
            *deg.entry(s.0).or_default() += 1;
            *deg.entry(s.1).or_default() += 1;
        }
        let loose = |p: u32| !rim.contains(&p) && deg.get(&p).copied() == Some(1);
        let before = inner.len();
        inner.retain(|s| !(loose(s.0) || loose(s.1)));
        if inner.len() == before {
            break;
        }
    }
}

/// One class per patch of fragments joined across non-seam edges: the exact seam classes (which
/// must agree), or ray parity for a patch that touches no seam.
fn classify_patches(
    subs: &[Sub],
    cls: &[Option<bool>],
    constraints: &HashSet<u64>,
    gpos: &[Vec3],
    other: &Side,
    other_bvh: &TriBvh,
) -> R<Vec<bool>> {
    let n = subs.len();
    let mut parent: Vec<u32> = (0..n as u32).collect();
    let mut edges: Vec<(u64, u32)> = Vec::with_capacity(n * 3);
    for (si, s) in subs.iter().enumerate() {
        for k in 0..3 {
            edges.push((ekey(s.v[k], s.v[(k + 1) % 3]), si as u32));
        }
    }
    edges.sort_unstable();
    let mut i = 0;
    while i < edges.len() {
        let mut j = i + 1;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            j += 1;
        }
        if j - i == 2 && !constraints.contains(&edges[i].0) {
            let (a, b) = (find(&mut parent, edges[i].1), find(&mut parent, edges[i + 1].1));
            if a != b {
                parent[a as usize] = b;
            }
        }
        i = j;
    }
    let mut class: Vec<Option<bool>> = vec![None; n];
    let mut rep: Vec<(f64, u32)> = vec![(-1.0, 0); n];
    for si in 0..n {
        let r = find(&mut parent, si as u32) as usize;
        if let Some(c) = cls[si] {
            if class[r].is_some_and(|x| x != c) {
                return Err("a patch both inside and outside the other operand");
            }
            class[r] = Some(c);
        }
        let s = &subs[si];
        let (a, b, c) = (gpos[s.v[0] as usize], gpos[s.v[1] as usize], gpos[s.v[2] as usize]);
        let area = (b - a).cross(c - a).len_sq();
        if area > rep[r].0 {
            rep[r] = (area, si as u32);
        }
    }
    let mut out = vec![false; n];
    for (si, o) in out.iter_mut().enumerate() {
        let r = find(&mut parent, si as u32) as usize;
        let c = match class[r] {
            Some(c) => c,
            None => {
                let s = &subs[rep[r].1 as usize];
                let c = (gpos[s.v[0] as usize] + gpos[s.v[1] as usize] + gpos[s.v[2] as usize]) * (1.0 / 3.0);
                let v = other_bvh.point_inside(&other.tris, c);
                class[r] = Some(v);
                v
            }
        };
        *o = c;
    }
    Ok(out)
}

pub(super) fn contact_attempt(
    a: &PolyMesh,
    b: &PolyMesh,
    op: BoolOp,
    b_tag: Option<&str>,
    op_id: u32,
    merged_mats: &[Material],
    b_mat_remap: &[u16],
) -> Option<PolyMesh> {
    let (bb_a, bb_b) = (a.aabb(), b.aabb());
    if !bb_a.is_valid() || !bb_b.is_valid() {
        return give_up("invalid bounds");
    }
    let lo = bb_a.min.min(bb_b.min);
    let hi = bb_a.max.max(bb_b.max);
    let center = (lo + hi) * 0.5;
    let ext = hi - lo;
    let half = 0.5 * ext.x.fmax(ext.y).fmax(ext.z);
    if !half.is_finite() || half <= 0.0 {
        return give_up("degenerate extent");
    }
    // A snap that keeps exact relations: a power-of-two scale about a centre on a coarse dyadic
    // grid, so `(v - c) * k` is exact in f64 and equal coordinates, half-units and other short
    // binary fractions land on the integer grid unchanged (the plain attempt's scale is not a
    // power of two, which turns a point lying exactly in a slanted face into a near miss).
    let unit = 2f64.powi(half.flog2().ceil() as i32);
    let c = Vec3::new((center.x / unit).round() * unit, (center.y / unit).round() * unit, (center.z / unit).round() * unit);
    // |v - c| <= half + unit / 2 <= 1.5 unit; keep it under 2^30 grid steps.
    let k = 2f64.powi((GRID / (1.5 * unit)).flog2().floor() as i32);
    let quant = move |v: Vec3| -> Q { [((v.x - c.x) * k).round() as i64, ((v.y - c.y) * k).round() as i64, ((v.z - c.z) * k).round() as i64] };
    let mut tag_table: TagTable = Vec::with_capacity(16);
    let sa = build_side(a, &quant, None, &[], &mut tag_table, 0);
    let sb = build_side(b, &quant, b_tag, b_mat_remap, &mut tag_table, 0);
    if sa.tris.is_empty() || sb.tris.is_empty() {
        return give_up("empty operand");
    }
    match run(&sa, &sb, half) {
        Ok((m, subs_a, in_a, subs_b, in_b)) => {
            let mut m = m;
            push_kept(&mut m, op, &subs_a, &in_a, &sa.tris, &subs_b, &in_b, &sb.tris);
            if m.faces.is_empty() && !matches!(op, BoolOp::Union) {
                // Exactly decided: the operands only touch (intersect), or the tool swallows the part.
                let mut empty = PolyMesh::new();
                empty.materials = merged_mats.to_vec();
                return Some(empty);
            }
            finish(m, a, b, 0, half, op_id, merged_mats, &tag_table)
        }
        Err(why) => give_up(why),
    }
}

type Built = (PolyMesh, Vec<Sub>, Vec<bool>, Vec<Sub>, Vec<bool>);

fn run(sa: &Side, sb: &Side, half: f64) -> R<Built> {
    let na = sa.pos.len() as u32;
    let normals = |s: &Side| -> Vec<[i128; 3]> {
        s.idx.iter().map(|t| cross3(sub3(&s.q[t[1] as usize], &s.q[t[0] as usize]), sub3(&s.q[t[2] as usize], &s.q[t[0] as usize]))).collect()
    };
    let edge_tris = |s: &Side| -> HashMap<u64, SmallVec<[u32; 2]>> {
        let mut m: HashMap<u64, SmallVec<[u32; 2]>> = crate::hash::map_for(s.idx.len() * 3 / 2);
        for (ti, t) in s.idx.iter().enumerate() {
            for k in 0..3 {
                m.entry(ekey(t[k], t[(k + 1) % 3])).or_default().push(ti as u32);
            }
        }
        m
    };
    // B's vertices at a grid point of A's are A's vertex.
    let at_a: HashMap<Q, u32> = sa.q.iter().enumerate().map(|(i, q)| (*q, i as u32)).collect();
    let gid_b: Vec<u32> = sb.q.iter().enumerate().map(|(j, q)| at_a.get(q).copied().unwrap_or(na + j as u32)).collect();
    let mut gpos: Vec<Vec3> = Vec::with_capacity((sa.pos.len() + sb.pos.len()) * 2);
    gpos.extend_from_slice(&sa.pos);
    gpos.extend_from_slice(&sb.pos);
    let mut sup: Vec<[Sup; 2]> = vec![[Sup::None; 2]; gpos.len()];
    for (i, s) in sup.iter_mut().take(sa.pos.len()).enumerate() {
        s[0] = Sup::V(i as u32);
    }
    for (j, &g) in gid_b.iter().enumerate() {
        sup[g as usize][1] = Sup::V(j as u32);
    }
    let mut cx = Ctx {
        sides: [sa, sb],
        nrm: [normals(sa), normals(sb)],
        gid: [(0..na).collect(), gid_b],
        gpos,
        sup,
        keys: HashMap::default(),
        rim: [HashMap::default(), HashMap::default()],
        segs: [HashMap::default(), HashMap::default()],
        edge_tris: [edge_tris(sa), edge_tris(sb)],
        touched: false,
    };
    let bvh_a = TriBvh::build(&sa.tris);
    let bvh_b = TriBvh::build(&sb.tris);
    let pad = 4.0 * half / GRID;
    let mut cands: Vec<u32> = Vec::with_capacity(64);
    for (ia, ta) in sa.tris.iter().enumerate() {
        bvh_b.query_aabb(&ta.aabb, pad, &mut cands);
        for &ib in &cands {
            cx.pair(ia as u32, ib)?;
        }
    }
    // Operands that only touch (at points, or along lines that cut no face) keep every face
    // whole; ray parity places them. Operands that do not meet at all are not a contact.
    if cx.segs[0].is_empty() && !cx.touched {
        return Err("no crossing found");
    }
    for rim in &mut cx.rim {
        for l in rim.values_mut() {
            l.sort_by(|x, y| cmp_par(x.0, y.0).then(x.1.cmp(&y.1)));
            if l.windows(2).any(|w| cmp_par(w[0].0, w[1].0) == Ordering::Equal) {
                return Err("two seam points at one place on an edge");
            }
        }
    }
    let mut constraints: HashSet<u64> = HashSet::default();
    let (subs_a, cls_a) = cx.split(0, &mut constraints)?;
    let (subs_b, cls_b) = cx.split(1, &mut constraints)?;
    let in_a = classify_patches(&subs_a, &cls_a, &constraints, &cx.gpos, sb, &bvh_b)?;
    let in_b = classify_patches(&subs_b, &cls_b, &constraints, &cx.gpos, sa, &bvh_a)?;
    let mut m = PolyMesh::new();
    m.verts = cx.gpos;
    Ok((m, subs_a, in_a, subs_b, in_b))
}
