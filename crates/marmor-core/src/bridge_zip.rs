//! Blender's Bridge Edge Loops between loops of unequal size (`bmo_bridge.cc`, Blender 5.1): the
//! loops are turned to face the same way, the smaller one is stretched to the larger one's length
//! by repeating vertices (`BM_edgeloop_expand`), turned to the closest pairing
//! (`bm_bridge_best_rotation`, closed loops), joined by quads and triangles, the quads split by
//! the Beauty rule and the rungs rotated by Beautify Fill (angle method, rungs only).

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::tri_methods::{split_13, QuadMethod};
use std::cmp::Ordering;
use crate::hash::{HashMap, HashSet};
use std::collections::BinaryHeap;

/// Blender's `EDGELOOP_EPS` / the bridge's `eps`.
const EPS: f64 = 1e-5;

/// Blender's `BLI_FOREACH_SPARSE_RANGE(src, dst, i)`: `dst` indices spread evenly over `0..src`.
fn sparse_range(src: usize, dst: usize) -> Vec<usize> {
    if dst == 0 {
        return Vec::new();
    }
    let (s, d2) = (src as i64, 2 * dst as i64);
    let mut err = d2 - s;
    let mut i = 0i64;
    let mut out = Vec::with_capacity(dst);
    loop {
        let delta = err.div_euclid(d2);
        i -= delta;
        if i >= s {
            break;
        }
        out.push(i as usize);
        err -= delta * d2 + 2 * s;
    }
    out
}

/// Blender's `BM_edgeloop_expand` (no splitting): repeat vertices until the loop has `len` of them.
fn expand(list: &[usize], len: usize) -> Vec<usize> {
    let mut l = list.to_vec();
    while l.len() * 2 < len {
        l = l.iter().flat_map(|&v| [v, v]).collect();
    }
    if l.len() < len {
        let dup = sparse_range(l.len(), len - l.len());
        let mut out = Vec::with_capacity(len);
        let mut k = 0;
        for (i, &v) in l.iter().enumerate() {
            out.push(v);
            if k < dup.len() && dup[k] == i {
                out.push(v);
                k += 1;
            }
        }
        l = out;
    }
    l
}

/// Blender's `BM_edgeloop_calc_center`: weighted by the edge lengths at each point, wrapping round.
fn center(p: &[Vec3]) -> Vec3 {
    let n = p.len();
    let mut c = Vec3::ZERO;
    let mut tot = 0.0;
    for i in 0..n {
        let w = (p[i] - p[(i + n - 1) % n]).len() + (p[(i + 1) % n] - p[i]).len();
        c += p[i] * w;
        tot += w;
    }
    if tot != 0.0 {
        c * (1.0 / tot)
    } else {
        c
    }
}

/// Blender's `BM_edgeloop_calc_normal` (Newell, wrapping round; +Z when it vanishes).
fn newell(p: &[Vec3]) -> Vec3 {
    let n = p.len();
    let mut no = Vec3::ZERO;
    for i in 0..n {
        let (a, b) = (p[(i + n - 1) % n], p[i]);
        no += Vec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
    }
    if no.len() < EPS {
        Vec3::new(0.0, 0.0, 1.0)
    } else {
        no.normalized()
    }
}

/// Blender's `BM_edgeloop_calc_normal_aligned`.
fn normal_aligned(p: &[Vec3], align: Vec3) -> Vec3 {
    let n = p.len();
    let mut no = Vec3::ZERO;
    for i in 0..n {
        let dir = p[i] - p[(i + n - 1) % n];
        no += dir.cross(align.cross(dir));
    }
    if no.len() < EPS {
        Vec3::new(0.0, 0.0, 1.0)
    } else {
        no.normalized()
    }
}

/// Which way a face runs along the boundary edge `u -> v`: `Some(true)` when a face holds
/// `u -> v`, `Some(false)` when it holds `v -> u`, `None` for a wire edge.
pub(crate) type Winding<'a> = &'a dyn Fn(usize, usize) -> Option<bool>;

/// A loop as Blender's bridge holds it: vertex ids in order, and its normal.
struct Loop {
    v: Vec<usize>,
    no: Vec3,
}

impl Loop {
    fn flip(&mut self) {
        self.v.reverse();
        self.no = -self.no;
    }
}

fn tri_normal(a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    (b - a).cross(c - a)
}

fn angle(a: Vec3, b: Vec3) -> f64 {
    let (la, lb) = (a.len(), b.len());
    (a.dot(b) / (la * lb)).clamp(-1.0, 1.0).facos()
}

/// Blender's `bm_edge_calc_rotate_beauty__angle` with the bridge's restriction (the new edge must
/// join the two loops): how much flatter the pair gets when edge 2-4 becomes 1-3 (negative =
/// better), `None` when the rotation is not allowed.
fn rotate_cost(m: &PolyMesh, on_a: &HashSet<usize>, v: [usize; 4]) -> Option<f64> {
    let [v1, v2, v3, v4] = v;
    if on_a.contains(&v1) == on_a.contains(&v3) || v1 == v3 {
        return None;
    }
    let p = |i: usize| m.verts[i];
    let angle_24 = angle(tri_normal(p(v2), p(v3), p(v4)), tri_normal(p(v2), p(v4), p(v1)));
    let (na, nb) = (tri_normal(p(v1), p(v2), p(v3)), tri_normal(p(v1), p(v3), p(v4)));
    if na.len() == 0.0 || nb.len() == 0.0 {
        return None;
    }
    Some(angle(na, nb) - angle_24)
}

#[derive(PartialEq)]
struct Entry(f64, u64, usize, u64);

impl Eq for Entry {}

impl PartialOrd for Entry {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Entry {
    // Smallest cost first, then the earliest pushed.
    fn cmp(&self, o: &Self) -> Ordering {
        o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
    }
}

/// The two triangles of `tris` on edge `e` as Blender's `(v1, v2, v3, v4)`: the triangle running
/// `v2 -> v4` holds `v1`, the other `v3`.
fn quad_of(tris: &[[usize; 3]], at: &HashMap<(usize, usize), Vec<usize>>, e: (usize, usize)) -> Option<(usize, usize, [usize; 4])> {
    let ts = at.get(&e)?;
    if ts.len() != 2 {
        return None;
    }
    let (t1, t2) = (ts[0], ts[1]);
    let k = (0..3).find(|&k| edge_key(tris[t1][k], tris[t1][(k + 1) % 3]) == e)?;
    let (v2, v4, v1) = (tris[t1][k], tris[t1][(k + 1) % 3], tris[t1][(k + 2) % 3]);
    let v3 = *tris[t2].iter().find(|&&x| x != v2 && x != v4)?;
    Some((t1, t2, [v1, v2, v3, v4]))
}

/// Blender's `BM_mesh_beautify_fill` (angle method, restricted to edges between the loops) on the
/// strip triangles: the rung with the largest gain is rotated first, its neighbours re-measured,
/// and no edge goes back to a state it had.
fn beautify(m: &PolyMesh, on_a: &HashSet<usize>, tris: &mut [[usize; 3]], fixed_edges: &HashSet<(usize, usize)>) {
    let build = |tris: &[[usize; 3]]| {
        let mut at: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
        for (ti, t) in tris.iter().enumerate() {
            for k in 0..3 {
                at.entry(edge_key(t[k], t[(k + 1) % 3])).or_default().push(ti);
            }
        }
        at
    };
    let mut at = build(tris);
    // The edges that may turn: inner edges of the strip (two strip triangles), in a fixed order.
    let mut slots: Vec<(usize, usize)> = at.iter().filter(|(_, ts)| ts.len() == 2).map(|(e, _)| *e).collect();
    slots.sort_unstable();
    let mut slot_of: HashMap<(usize, usize), usize> = slots.iter().enumerate().map(|(i, &e)| (e, i)).collect();
    // Per edge slot, the states (edge, far corners) it has been in.
    let mut states: Vec<HashSet<[(usize, usize); 2]>> = vec![HashSet::default(); slots.len()];
    let mut version = vec![0u64; slots.len()];
    let mut heap = BinaryHeap::new();
    let mut seq = 0u64;
    for (i, &e) in slots.iter().enumerate() {
        if let Some((_, _, q)) = quad_of(tris, &at, e) {
            if let Some(c) = rotate_cost(m, on_a, q).filter(|&c| c < 0.0) {
                heap.push(Entry(c, seq, i, 0));
                seq += 1;
            }
        }
    }
    while let Some(Entry(_, _, i, ver)) = heap.pop() {
        if ver != version[i] {
            continue;
        }
        version[i] += 1;
        let e = slots[i];
        let Some((t1, t2, [v1, v2, v3, v4])) = quad_of(tris, &at, e) else { continue };
        let ne = edge_key(v1, v3);
        // BM_EDGEROT_CHECK_EXISTS: no rotation onto an edge that is already there.
        if at.contains_key(&ne) || fixed_edges.contains(&ne) {
            continue;
        }
        tris[t1] = [v1, v2, v3];
        tris[t2] = [v3, v4, v1];
        at = build(tris);
        slot_of.remove(&e);
        slot_of.insert(ne, i);
        slots[i] = ne;
        states[i].insert([ne, edge_key(v2, v4)]);
        for side in [edge_key(v1, v2), edge_key(v2, v3), edge_key(v3, v4), edge_key(v4, v1)] {
            let Some(&j) = slot_of.get(&side) else { continue };
            version[j] += 1;
            let Some((_, _, q)) = quad_of(tris, &at, side) else { continue };
            // The state this edge would move into (its far corners become the edge).
            if states[j].contains(&[edge_key(q[0], q[2]), side]) {
                continue;
            }
            if let Some(c) = rotate_cost(m, on_a, q).filter(|&c| c < 0.0) {
                heap.push(Entry(c, seq, j, version[j]));
                seq += 1;
            }
        }
    }
}

/// Triangles joining loops `a` and `b` (vertex ids of `m`, in the order Blender found them;
/// `closed` for loops) the way Blender's Bridge Edge Loops joins loops of different sizes.
/// `twist` is Marmor's twist (Blender's Twist + 1). `winding` gives the faces already on the
/// loop edges (Blender's winding vote). The triangles run as Blender's faces do; the caller turns
/// them to fit its strip.
pub(crate) fn zip(m: &PolyMesh, a: &[usize], b: &[usize], closed: bool, twist: i64, winding: Winding) -> Vec<[usize; 3]> {
    let pts = |l: &[usize]| l.iter().map(|&v| m.verts[v]).collect::<Vec<Vec3>>();
    let (mut la, mut lb) = (Loop { v: a.to_vec(), no: Vec3::ZERO }, Loop { v: b.to_vec(), no: Vec3::ZERO });
    if la.v.len() < lb.v.len() {
        std::mem::swap(&mut la, &mut lb);
    }
    let el_dir = center(&pts(&la.v)) - center(&pts(&lb.v));
    if closed {
        la.no = newell(&pts(&la.v));
        lb.no = newell(&pts(&lb.v));
    } else {
        let (pa, pb) = (pts(&la.v), pts(&lb.v));
        let dir_a0 = pa[0] - pa[pa.len() - 1];
        let dir_b0 = pb[0] - pb[pb.len() - 1];
        let dir_a = dir_a0.cross(el_dir).cross(el_dir);
        let dir_b = dir_b0.cross(el_dir).cross(el_dir);
        let (ta, tb) = if dir_a.len_sq() > 0.0 && dir_b.len_sq() > 0.0 { (dir_a, dir_b) } else { (dir_a0, dir_b0) };
        if ta.dot(tb) < 0.0 {
            lb.flip();
        }
        let no = el_dir.normalized();
        la.no = normal_aligned(&pts(&la.v), no);
        lb.no = normal_aligned(&pts(&lb.v), no);
    }
    let (dot_a, dot_b) = (la.no.dot(el_dir), lb.no.dot(el_dir));
    if el_dir.len_sq() < EPS || (dot_a.abs() < EPS && dot_b.abs() < EPS) {
        if la.no.dot(lb.no) < 0.0 {
            lb.flip();
        }
    } else if (dot_a < 0.0) != (dot_b < 0.0) {
        lb.flip();
    }
    if (la.no + lb.no).dot(el_dir) < 0.0 {
        la.flip();
        lb.flip();
    }
    // Winding vote: follow the faces already on the loops.
    let mut votes = [0i64; 2];
    for (i, l) in [&la, &lb].into_iter().enumerate() {
        let dir = if i == 0 { 1 } else { -1 };
        let n = l.v.len();
        let m_edges = if closed { n } else { n - 1 };
        for k in 0..m_edges {
            if let Some(fwd) = winding(l.v[k], l.v[(k + 1) % n]) {
                votes[i] += if fwd { dir } else { -dir };
            }
        }
    }
    if votes[0] != 0 || votes[1] != 0 {
        let mut flip = [false, false];
        if dot_a.abs() < EPS && votes[0] < 0 {
            flip[0] = !flip[0];
            votes[0] = -votes[0];
        }
        if dot_b.abs() < EPS && votes[1] < 0 {
            flip[1] = !flip[1];
            votes[1] = -votes[1];
        }
        if votes[0] + votes[1] < 0 {
            flip = [!flip[0], !flip[1]];
        }
        if flip[0] {
            la.flip();
        }
        if flip[1] {
            lb.flip();
        }
    }
    let n = la.v.len();
    let mut bx = expand(&lb.v, n);
    if closed {
        // bm_bridge_best_rotation: the start of the stretched loop closest to the larger loop.
        let mut best = (f64::MAX, 0usize);
        for s in 0..n {
            let len: f64 = (0..n).map(|i| (m.verts[la.v[i]] - m.verts[bx[(s + i) % n]]).len()).sum();
            if len < best.0 {
                best = (len, s);
            }
        }
        bx.rotate_left(best.1);
        if twist != 0 {
            bx.rotate_left((-twist).rem_euclid(n as i64) as usize);
        }
    }
    let segs = if closed { n } else { n - 1 };
    let mut tris: Vec<[usize; 3]> = Vec::with_capacity(2 * segs);
    for i in 0..segs {
        let j = (i + 1) % n;
        let (va, vb, va_n, vb_n) = (la.v[i], bx[i], la.v[j], bx[j]);
        if vb == vb_n {
            tris.push([vb, va_n, va]);
            continue;
        }
        let q = [vb, vb_n, va_n, va];
        if split_13(m, q, QuadMethod::Beauty) {
            tris.push([q[0], q[1], q[3]]);
            tris.push([q[1], q[2], q[3]]);
        } else {
            tris.push([q[0], q[1], q[2]]);
            tris.push([q[0], q[2], q[3]]);
        }
    }
    let on_a: HashSet<usize> = la.v.iter().copied().collect();
    // Edges the strip does not make (the loops' own) still block a rotation onto them.
    let mut fixed: HashSet<(usize, usize)> = HashSet::default();
    for l in [&la.v, &lb.v] {
        let k = l.len();
        for i in 0..if closed { k } else { k - 1 } {
            fixed.insert(edge_key(l[i], l[(i + 1) % k]));
        }
    }
    beautify(m, &on_a, &mut tris, &fixed);
    tris
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_range_matches_blender() {
        assert_eq!(sparse_range(6, 2), vec![1, 4]);
        assert_eq!(expand(&[0, 1, 2, 3, 4, 5], 8), vec![0, 1, 1, 2, 3, 4, 4, 5]);
        assert_eq!(expand(&[0, 1, 2], 8).len(), 8);
    }
}
