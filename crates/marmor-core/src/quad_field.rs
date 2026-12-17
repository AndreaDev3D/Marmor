//! Cross-field guided quad layout for [`crate::quad_remesh`] (parity G7, QuadriFlow's missing
//! piece).
//!
//! The method follows Instant Meshes (Jakob, Tarini, Panozzo and Sorkine-Hornung, 2015), the
//! field stage QuadriFlow (Huang et al., 2018; BSD-3-Clause, shipped in Blender as
//! `extern/quadriflow`) builds on. This is an independent implementation from the papers:
//!
//! 1. an orientation field: one tangent direction per vertex, read with 4-fold rotational symmetry
//!    (a cross), smoothed over the surface; along sharp edges and open boundaries it is pinned to
//!    the edge direction, and where the surface curves more one way than the other it is pulled
//!    toward the principal directions;
//! 2. a position field: per vertex, the nearest point of a square lattice of spacing `s` laid out
//!    along the cross, smoothed so that neighbouring vertices agree on the lattice; feature lines
//!    lie on lattice lines and feature corners on lattice points;
//! 3. extraction on the triangle mesh itself, so the result stays watertight and keeps the
//!    features exactly: edges whose ends round to the same lattice point collapse (with the
//!    remesher's manifold and fold checks), the survivors move onto their lattice points, edges
//!    are flipped toward lattice-unit and lattice-diagonal ones, and the quad pairing removes the
//!    lattice diagonals first.
//!
//! What QuadriFlow adds on top (a min-cost flow that removes the lattice's dislocations, so no
//! triangle or pentagon is left before the split) is not done here: a dislocation becomes a
//! pentagon or a triangle of the coarse layout, and so one or two irregular vertices after the
//! split.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::quad_remesh::{Reference, TriRemesher};

type Edge = (usize, usize);

/// The two fields on a [`TriRemesher`] mesh: per vertex the normal, the cross direction and the
/// lattice point; `s` is the lattice spacing.
pub(crate) struct Fields {
    n: Vec<Vec3>,
    q: Vec<Vec3>,
    o: Vec<Vec3>,
    pub(crate) s: f64,
}

/// The rotations of `q1` (about `n1`) and of `q0` (about `n0`) that agree best.
fn compat_orient(q0: Vec3, n0: Vec3, q1: Vec3, n1: Vec3) -> (Vec3, Vec3) {
    let a = [q0, n0.cross(q0)];
    let b = [q1, n1.cross(q1)];
    let mut best = (-1.0, 0, 0);
    for (i, ai) in a.iter().enumerate() {
        for (j, bj) in b.iter().enumerate() {
            let s = ai.dot(*bj).abs();
            if s > best.0 {
                best = (s, i, j);
            }
        }
    }
    let dp = a[best.1].dot(b[best.2]);
    (a[best.1], if dp < 0.0 { -b[best.2] } else { b[best.2] })
}

/// A point near both tangent planes, between the two vertices.
fn middle_point(p0: Vec3, n0: Vec3, p1: Vec3, n1: Vec3) -> Vec3 {
    let (n0p0, n0p1, n1p0, n1p1, n0n1) = (n0.dot(p0), n0.dot(p1), n1.dot(p0), n1.dot(p1), n0.dot(n1));
    let denom = 1.0 / (1.0 - n0n1 * n0n1 + 1e-4);
    let l0 = 2.0 * (n0p1 - n0p0 - n0n1 * (n1p0 - n1p1)) * denom;
    let l1 = 2.0 * (n1p0 - n1p1 - n0n1 * (n0p1 - n0p0)) * denom;
    (p0 + p1) * 0.5 - (n0 * l0 + n1 * l1) * 0.25
}

/// Lattice point (origin `o`, axes `q`, `t`, spacing `s`) below `p`, with its index.
fn floor_index(o: Vec3, q: Vec3, t: Vec3, p: Vec3, s: f64) -> ((i64, i64), Vec3) {
    let d = p - o;
    let (a, b) = ((q.dot(d) / s).floor(), (t.dot(d) / s).floor());
    ((a as i64, b as i64), o + q * (a * s) + t * (b * s))
}

/// Lattice point nearest `p`.
fn round_pos(o: Vec3, q: Vec3, t: Vec3, p: Vec3, s: f64) -> Vec3 {
    let d = p - o;
    o + q * ((q.dot(d) / s).round() * s) + t * ((t.dot(d) / s).round() * s)
}

const CORNERS: [(i64, i64); 4] = [(0, 0), (1, 0), (0, 1), (1, 1)];

/// The pair of lattice points (of vertex 0's and vertex 1's lattices) that agree best near the
/// two vertices, and the lattice step from vertex 0's origin to vertex 1's origin.
#[expect(clippy::too_many_arguments, reason = "two vertices with three frame vectors each")]
fn compat_position(p0: Vec3, n0: Vec3, q0: Vec3, o0: Vec3, p1: Vec3, n1: Vec3, q1: Vec3, o1: Vec3, s: f64) -> (Vec3, Vec3, (i64, i64)) {
    let (t0, t1) = (n0.cross(q0), n1.cross(q1));
    let mid = middle_point(p0, n0, p1, n1);
    let (i0, b0) = floor_index(o0, q0, t0, mid, s);
    let (i1, b1) = floor_index(o1, q1, t1, mid, s);
    let mut best = (f64::INFINITY, b0, b1, (0, 0));
    for &(a0, c0) in &CORNERS {
        let x0 = b0 + (q0 * a0 as f64 + t0 * c0 as f64) * s;
        for &(a1, c1) in &CORNERS {
            let x1 = b1 + (q1 * a1 as f64 + t1 * c1 as f64) * s;
            let cost = (x0 - x1).len_sq();
            if cost < best.0 {
                best = (cost, x0, x1, ((i0.0 + a0) - (i1.0 + a1), (i0.1 + c0) - (i1.1 + c1)));
            }
        }
    }
    (best.1, best.2, best.3)
}

/// Gauss-Seidel sweeps on the coarsest level and on each finer one.
const COARSE_ITERS: usize = 100;
const LEVEL_ITERS: usize = 30;

/// Weight of the curvature pull, relative to all the neighbours together.
const CURV_WEIGHT: f64 = 0.2;
/// Below this anisotropy (`|k1 - k2| / (|k1| + |k2|)`) a vertex has no preferred direction.
const MIN_ANISOTROPY: f64 = 0.3;

/// Per vertex: the direction of largest normal curvature (fitted to the curvatures toward the
/// neighbours) and the anisotropy `|k1 - k2| / (|k1| + |k2|)`, when the fit is well posed.
fn principal_directions(v: &[Vec3], n: &[Vec3], nb: &[Vec<usize>]) -> Vec<Option<(Vec3, f64)>> {
    (0..v.len())
        .map(|i| {
            if nb[i].len() < 3 {
                return None;
            }
            let nn = n[i];
            let e1 = {
                let d = v[nb[i][0]] - v[i];
                (d - nn * d.dot(nn)).normalized()
            };
            if e1.len_sq() < 0.5 {
                return None;
            }
            let e2 = nn.cross(e1);
            // Least squares for k(t) = a cos^2 + 2 b cos sin + c sin^2.
            let mut m = [[0.0f64; 3]; 3];
            let mut r = [0.0f64; 3];
            for &u in &nb[i] {
                let d = v[u] - v[i];
                let l2 = d.len_sq();
                if l2 < 1e-30 {
                    continue;
                }
                let k = 2.0 * d.dot(nn) / l2;
                let (x, y) = (d.dot(e1), d.dot(e2));
                let h = (x * x + y * y).fmax(1e-30);
                let row = [x * x / h, 2.0 * x * y / h, y * y / h];
                for a in 0..3 {
                    for b in 0..3 {
                        m[a][b] += row[a] * row[b];
                    }
                    r[a] += row[a] * k;
                }
            }
            let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
            if det.abs() < 1e-12 {
                return None;
            }
            let solve = |col: usize| {
                let mut mm = m;
                for row in 0..3 {
                    mm[row][col] = r[row];
                }
                (mm[0][0] * (mm[1][1] * mm[2][2] - mm[1][2] * mm[2][1]) - mm[0][1] * (mm[1][0] * mm[2][2] - mm[1][2] * mm[2][0]) + mm[0][2] * (mm[1][0] * mm[2][1] - mm[1][1] * mm[2][0])) / det
            };
            let (a, b, c) = (solve(0), solve(1), solve(2));
            // Eigen-decomposition of [[a, b], [b, c]].
            let tr = 0.5 * (a + c);
            let disc = (0.25 * (a - c) * (a - c) + b * b).sqrt();
            let (k1, k2) = (tr + disc, tr - disc);
            let aniso = (k1 - k2).abs() / (k1.abs() + k2.abs()).fmax(1e-12);
            if aniso < MIN_ANISOTROPY {
                return None;
            }
            let theta = 0.5 * (2.0 * b).fatan2(a - c);
            let d = e1 * theta.fcos() + e2 * theta.fsin();
            Some((d, aniso.fmin(1.0)))
        })
        .collect()
}

/// One level of the multigrid hierarchy: a vertex graph with positions, normals, areas and the
/// feature constraints.
struct Level {
    v: Vec<Vec3>,
    n: Vec<Vec3>,
    area: Vec<f64>,
    adj: Vec<Vec<(usize, f64)>>,
    /// Pinned cross direction (feature lines and corners).
    pin: Vec<Option<Vec3>>,
    /// Lattice point fixed at the vertex (feature corners).
    corner: Vec<bool>,
    /// Principal curvature direction and how strongly the surface prefers it (0..1).
    curv: Vec<Option<(Vec3, f64)>>,
    /// Coarser level's vertex of each vertex (empty on the coarsest level).
    up: Vec<usize>,
}

impl Level {
    /// Merge vertex pairs (similar normals and areas first) into a coarser graph.
    fn coarsen(&mut self) -> Option<Level> {
        let nv = self.v.len();
        let mut cand: Vec<(f64, usize, usize)> = Vec::new();
        for i in 0..nv {
            for &(j, _) in &self.adj[i] {
                if i < j {
                    let ratio = (self.area[i] / self.area[j].fmax(1e-300)).fmax(self.area[j] / self.area[i].fmax(1e-300));
                    cand.push((self.n[i].dot(self.n[j]) / ratio, i, j));
                }
            }
        }
        cand.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        let mut up = vec![usize::MAX; nv];
        let mut c = Level { v: Vec::new(), n: Vec::new(), area: Vec::new(), adj: Vec::new(), pin: Vec::new(), corner: Vec::new(), curv: Vec::new(), up: Vec::new() };
        let add = |c: &mut Level, members: &[usize], me: &Level| {
            let a: f64 = members.iter().map(|&m| me.area[m]).sum::<f64>().fmax(1e-300);
            let v = members.iter().fold(Vec3::ZERO, |acc, &m| acc + me.v[m] * me.area[m]) / a;
            let n = members.iter().fold(Vec3::ZERO, |acc, &m| acc + me.n[m] * me.area[m]).normalized();
            let corner = members.iter().any(|&m| me.corner[m]);
            let pin = members.iter().find_map(|&m| me.pin[m]).map(|d| (d - n * d.dot(n)).normalized()).filter(|d| d.len_sq() > 0.5);
            // A corner keeps its own position.
            let v = members.iter().find(|&&m| me.corner[m]).map(|&m| me.v[m]).unwrap_or(v);
            c.v.push(v);
            c.n.push(if n.len_sq() > 0.5 { n } else { me.n[members[0]] });
            c.area.push(a);
            c.pin.push(pin);
            c.corner.push(corner);
            let curv = members
                .iter()
                .filter_map(|&m| me.curv[m])
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(d, w)| ((d - n * d.dot(n)).normalized(), w))
                .filter(|(d, _)| d.len_sq() > 0.5);
            c.curv.push(curv);
            c.v.len() - 1
        };
        for &(_, i, j) in &cand {
            if up[i] == usize::MAX && up[j] == usize::MAX && !(self.corner[i] && self.corner[j]) {
                let k = add(&mut c, &[i, j], self);
                up[i] = k;
                up[j] = k;
            }
        }
        for (i, u) in up.iter_mut().enumerate() {
            if *u == usize::MAX {
                *u = add(&mut c, &[i], self);
            }
        }
        if c.v.len() as f64 > 0.9 * nv as f64 {
            return None;
        }
        let mut adj: Vec<std::collections::BTreeMap<usize, f64>> = vec![std::collections::BTreeMap::new(); c.v.len()];
        for i in 0..nv {
            for &(j, w) in &self.adj[i] {
                let (a, b) = (up[i], up[j]);
                if a != b {
                    *adj[a].entry(b).or_insert(0.0) += w;
                }
            }
        }
        c.adj = adj.into_iter().map(|m| m.into_iter().collect()).collect();
        self.up = up;
        Some(c)
    }

    fn smooth_orientation(&self, q: &mut [Vec3], iters: usize) {
        for _ in 0..iters {
            for v in 0..self.v.len() {
                if self.pin[v].is_some() || self.adj[v].is_empty() {
                    continue;
                }
                let n = self.n[v];
                let mut sum = q[v];
                let mut w = 0.0;
                for &(u, wu) in &self.adj[v] {
                    let (a, b) = compat_orient(sum, n, q[u], self.n[u]);
                    let x = a * w + b * wu;
                    let x = (x - n * x.dot(n)).normalized();
                    if x.len_sq() > 0.5 {
                        sum = x;
                    }
                    w += wu;
                }
                if let Some((d, k)) = self.curv[v] {
                    // Pulled toward the principal direction where the surface bends one way.
                    let (a, b) = compat_orient(sum, n, d, n);
                    let x = (a * w + b * (CURV_WEIGHT * k * w)).normalized();
                    if x.len_sq() > 0.5 {
                        sum = x;
                    }
                }
                q[v] = sum;
            }
        }
    }

    fn smooth_position(&self, q: &[Vec3], o: &mut [Vec3], s: f64, iters: usize) {
        for _ in 0..iters {
            for v in 0..self.v.len() {
                if self.corner[v] || self.adj[v].is_empty() {
                    continue;
                }
                let (pv, n) = (self.v[v], self.n[v]);
                let mut sum = o[v];
                let mut w = 0.0;
                for &(u, wu) in &self.adj[v] {
                    let (qv, qu) = compat_orient(q[v], n, q[u], self.n[u]);
                    let (a, b, _) = compat_position(pv, n, qv, sum, self.v[u], self.n[u], qu, o[u], s);
                    sum = (a * w + b * wu) / (w + wu);
                    w += wu;
                    sum = sum - n * n.dot(sum - pv);
                }
                let t = n.cross(q[v]);
                let mut r = round_pos(sum, q[v], t, pv, s);
                if self.pin[v].is_some() {
                    // Feature lines run along a lattice line.
                    r = r - t * t.dot(r - pv);
                }
                o[v] = r;
            }
        }
    }
}

impl Fields {
    /// Solve both fields on `tr` (compacted) with lattice spacing `s`, coarse to fine: the
    /// orientation field once, the position field once per `shifts` entry (the lattice's
    /// starting offset along the cross, in lattice spacings: it moves where the lattice's
    /// dislocations settle).
    pub fn solve(tr: &TriRemesher, s: f64, curvature: bool, twist: f64, locked: &[bool], shifts: &[(f64, f64)]) -> Vec<Self> {
        let nv = tr.v.len();
        let nb = tr.vertex_neighbors();
        let n = tr.normals();
        // Feature neighbours and pinned directions.
        let mut fnb: Vec<Vec<usize>> = vec![Vec::new(); nv];
        let mut feats: Vec<Edge> = tr.feat.iter().copied().collect();
        feats.sort_unstable();
        for &(a, b) in &feats {
            fnb[a].push(b);
            fnb[b].push(a);
        }
        let tangent = |v: usize, d: Vec3| (d - n[v] * d.dot(n[v])).normalized();
        let mut pin = vec![None; nv];
        for v in 0..nv {
            let f = &fnb[v];
            let d = match f.len() {
                0 => None,
                2 if !tr.fixed[v] => Some(tr.v[f[1]] - tr.v[f[0]]),
                _ => Some(tr.v[f[0]] - tr.v[v]),
            };
            pin[v] = d.map(|d| tangent(v, d)).filter(|d| d.len_sq() > 0.5);
        }
        let mut area = vec![0.0; nv];
        for (ti, t) in tr.t.iter().enumerate() {
            if tr.alive[ti] {
                let a = (tr.v[t[1]] - tr.v[t[0]]).cross(tr.v[t[2]] - tr.v[t[0]]).len() / 6.0;
                for &x in t {
                    area[x] += a;
                }
            }
        }
        let adj: Vec<Vec<(usize, f64)>> = nb.iter().map(|l| l.iter().map(|&u| (u, 1.0)).collect()).collect();
        // Feature corners and locked vertices are lattice points.
        let corner: Vec<bool> = (0..nv).map(|v| tr.fixed[v] || locked[v]).collect();
        let curv = if curvature { principal_directions(&tr.v, &n, &nb) } else { vec![None; nv] };
        let mut levels = vec![Level { v: tr.v.clone(), n: n.clone(), area, adj, pin, corner, curv, up: Vec::new() }];
        while levels.last().is_some_and(|l| l.v.len() > 64) {
            let Some(c) = levels.last_mut().and_then(|l| l.coarsen()) else { break };
            levels.push(c);
        }
        // Coarsest: start from the cube map of an axis frame (each vertex takes the frame of the
        // cube face its normal points at), turned by `twist` about a fixed skew axis.
        let frame = {
            let k = Vec3::new(1.0, 2.0, 3.0).normalized();
            let rot = |v: Vec3| v * twist.fcos() + k.cross(v) * twist.fsin() + k * (k.dot(v) * (1.0 - twist.fcos()));
            [rot(Vec3::X), rot(Vec3::Y), rot(Vec3::Z)]
        };
        let top = levels.last().expect("one level");
        let mut q: Vec<Vec3> = (0..top.v.len())
            .map(|v| {
                if let Some(d) = top.pin[v] {
                    return d;
                }
                let nn = top.n[v];
                let a = frame.map(|f| nn.dot(f).abs());
                let axis = if a[2] >= a[0] && a[2] >= a[1] { frame[0] } else if a[0] >= a[1] { frame[1] } else { frame[2] };
                let d = (axis - nn * axis.dot(nn)).normalized();
                if d.len_sq() > 0.5 {
                    d
                } else {
                    (Vec3::new(0.6, 0.48, 0.64) - nn * nn.dot(Vec3::new(0.6, 0.48, 0.64))).normalized()
                }
            })
            .collect();
        top.smooth_orientation(&mut q, COARSE_ITERS);
        for li in (0..levels.len() - 1).rev() {
            let l = &levels[li];
            q = (0..l.v.len())
                .map(|v| l.pin[v].unwrap_or_else(|| {
                    let p = q[l.up[v]];
                    let d = (p - l.n[v] * p.dot(l.n[v])).normalized();
                    if d.len_sq() > 0.5 { d } else { (l.n[v].cross(Vec3::new(0.6, 0.48, 0.64))).normalized() }
                }))
                .collect();
            l.smooth_orientation(&mut q, LEVEL_ITERS);
        }
        // Position field: per level the orientation is the restriction of the finest one.
        let mut qs: Vec<Vec<Vec3>> = vec![q.clone()];
        for li in 1..levels.len() {
            let (fine, coarse) = (&levels[li - 1], &levels[li]);
            let mut qc: Vec<Vec3> = coarse.pin.iter().map(|p| p.unwrap_or(Vec3::ZERO)).collect();
            let prev = &qs[li - 1];
            for (&c, &pv) in fine.up.iter().zip(prev.iter()).take(fine.v.len()) {
                if qc[c].len_sq() < 0.5 {
                    let d = (pv - coarse.n[c] * pv.dot(coarse.n[c])).normalized();
                    if d.len_sq() > 0.5 {
                        qc[c] = d;
                    }
                }
            }
            for x in qc.iter_mut() {
                if x.len_sq() < 0.5 {
                    *x = Vec3::X;
                }
            }
            qs.push(qc);
        }
        let top = levels.last().expect("one level");
        let tq = &qs[levels.len() - 1];
        let mut out = Vec::with_capacity(shifts.len());
        for &(a, b) in shifts {
            let mut o: Vec<Vec3> = (0..top.v.len()).map(|v| if top.corner[v] { top.v[v] } else { top.v[v] + (tq[v] * a + top.n[v].cross(tq[v]) * b) * s }).collect();
            top.smooth_position(tq, &mut o, s, COARSE_ITERS);
            for li in (0..levels.len() - 1).rev() {
                let l = &levels[li];
                o = (0..l.v.len())
                    .map(|v| {
                        if l.corner[v] {
                            return l.v[v];
                        }
                        let p = o[l.up[v]];
                        p - l.n[v] * l.n[v].dot(p - l.v[v])
                    })
                    .collect();
                l.smooth_position(&qs[li], &mut o, s, LEVEL_ITERS);
            }
            out.push(Self { n: n.clone(), q: q.clone(), o, s });
        }
        out
    }

    /// Lattice step from `a`'s lattice point to `b`'s, the two vertices at `pa` and `pb`.
    pub(crate) fn step_at(&self, a: usize, pa: Vec3, b: usize, pb: Vec3) -> (i64, i64) {
        let (qa, qb) = compat_orient(self.q[a], self.n[a], self.q[b], self.n[b]);
        compat_position(pa, self.n[a], qa, self.o[a], pb, self.n[b], qb, self.o[b], self.s).2
    }

    /// Lattice step from `a`'s lattice point to `b`'s.
    pub(crate) fn step(&self, tr: &TriRemesher, a: usize, b: usize) -> (i64, i64) {
        let (qa, qb) = compat_orient(self.q[a], self.n[a], self.q[b], self.n[b]);
        compat_position(tr.v[a], self.n[a], qa, self.o[a], tr.v[b], self.n[b], qb, self.o[b], self.s).2
    }
}

fn sq(d: (i64, i64)) -> i64 {
    d.0 * d.0 + d.1 * d.1
}

/// Rebuild `tr` (compacted, the mesh `f` was solved on) as a triangulated lattice of `f`'s
/// spacing where its vertices may move: collapse edges whose ends share a lattice point, move the
/// survivors onto their lattice points, flip toward lattice-unit edges. Vertex indices stay (dead
/// vertices lose their triangles).
pub(crate) fn latticize_with(tr: &mut TriRemesher, r: &Reference, f: &Fields) {
    let s = f.s;
    for _ in 0..6 {
        let mut changed = 0;
        // Collapse edges inside one lattice cell, shortest first.
        let mut edges: Vec<(f64, Edge)> = tr
            .edge_list()
            .into_iter()
            .filter(|&(a, b)| f.step(tr, a, b) == (0, 0))
            .map(|(a, b)| ((tr.v[a] - tr.v[b]).len(), (a, b)))
            .collect();
        edges.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        let mut dead = vec![false; tr.v.len()];
        for (_, (a, b)) in edges {
            if dead[a] || dead[b] {
                continue;
            }
            if let Some(gone) = tr.collapse_edge(a, b, 3.0 * s) {
                dead[gone] = true;
                changed += 1;
            }
        }
        // Move survivors onto their lattice points (on the surface; features on their lines).
        for v in 0..tr.v.len() {
            if !tr.vertex_alive(v) || tr.fixed[v] {
                continue;
            }
            // Failing the lattice point, at least back onto the surface (collapses leave
            // vertices on chords).
            if let Some(p) = tr.place(r, v, f.o[v], s).or_else(|| tr.place(r, v, tr.v[v], s)) {
                tr.v[v] = p;
            }
        }
        // Flip toward shorter lattice steps.
        changed += tr.flip_where(|tr, a, b, c, d| sq(f.step(tr, c, d)) < sq(f.step(tr, a, b)));
        if changed == 0 {
            break;
        }
    }
}
