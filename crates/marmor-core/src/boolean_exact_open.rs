//! Open constraint chains for the exact kernel: scored lines (an open knife cut).
//!
//! [`exact_score`] cuts a part's surface along its crossing with an open *ribbon* (a strip of
//! triangles swept along a polyline), the way [`super::exact_imprint`] cuts along a closed tool
//! surface. The differences:
//!
//! - Seam chains may end inside a triangle (a *slit*: the ribbon's end edge pierces the part
//!   there). [`subdivide_open`] joins each such dangling end to a free corner or rim point of its
//!   triangle with a *connector* edge (the one that best continues the slit, crossing nothing), so
//!   the slit plus connector runs from rim to rim and the existing chain splitter applies. Blender's
//!   knife does the same when a cut ends inside a face (it links the loose cut to the face rim).
//! - A caller filter drops the crossings on triangles it does not want cut (faces facing away from
//!   the view, or hidden behind others), so only the visible side is scored.
//! - Fragments are classed by side, not inside/outside: per source face, the fragments are grouped
//!   into patches across edges that are neither seam nor connector; a patch is *left* (class 1) or
//!   *right* (class 2) of the line by the vote of the seam segments on its rim, or gets a class of
//!   its own (3, 4, ...) when the votes disagree (a face crossed twice in opposite directions).
//!
//! Closed chains are handled exactly as in `exact_imprint`, which is not changed.

use crate::fmath::Fmath;
use super::{
    build_side, coplanar_tris_overlap, ekey, find, give_up, orient3d, pierces, sgn, subdivide, EdgePoints, Seg, Side,
    TagTable, GRID, Q,
};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};

/// A scored arrangement: the part's fragments classed by side (see the module docs).
pub(crate) struct ScoreArrangement {
    pub arr: crate::knife::Arrangement,
    /// Connector edges added at slit ends (global point ids, dangling end first).
    pub connectors: Vec<(u32, u32)>,
}

/// A slit end this close to a rim point (relative to the triangle) is joined onto it.
const SNAP: f64 = 1e-6;

/// Winding-preserving projection onto the plane most perpendicular to `normal` (as `subdivide`).
fn project(normal: Vec3, p: Vec3) -> [f64; 2] {
    let (ax, ay, az) = (normal.x.abs(), normal.y.abs(), normal.z.abs());
    if ax >= ay && ax >= az {
        if normal.x > 0.0 { [p.y, p.z] } else { [p.z, p.y] }
    } else if ay >= az {
        if normal.y > 0.0 { [p.z, p.x] } else { [p.x, p.z] }
    } else if normal.z > 0.0 {
        [p.x, p.y]
    } else {
        [p.y, p.x]
    }
}

/// Proper crossing of 2D segments `ab` and `cd` (touching at an end does not count).
fn crosses(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let o = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (o1, o2, o3, o4) = (o(a, b, c), o(a, b, d), o(c, d, a), o(c, d, b));
    ((o1 > 0.0 && o2 < 0.0) || (o1 < 0.0 && o2 > 0.0)) && ((o3 > 0.0 && o4 < 0.0) || (o3 < 0.0 && o4 > 0.0))
}

/// `subdivide` for constraint sets with open chains: every interior chain end (a point inside
/// the triangle with one segment) is joined to a free rim point by a connector segment first.
/// Connectors are appended to `connectors` (global ids, dangling end first).
fn subdivide_open(
    boundary: &[u32],
    segs: &[Seg],
    normal: Vec3,
    gpos: &[Vec3],
    out: &mut Vec<[u32; 3]>,
    connectors: &mut Vec<(u32, u32)>,
) -> Option<()> {
    let rim: HashSet<u32> = boundary.iter().copied().collect();
    let mut adj: HashMap<u32, SmallVec<[u32; 2]>> = HashMap::default();
    let mut seen: HashSet<u64> = HashSet::default();
    for &(p, q, _) in segs {
        if p == q || !seen.insert(ekey(p, q)) {
            continue;
        }
        adj.entry(p).or_default().push(q);
        adj.entry(q).or_default().push(p);
    }
    let mut ends: Vec<u32> = adj.iter().filter(|(g, a)| !rim.contains(g) && a.len() == 1).map(|(&g, _)| g).collect();
    if ends.is_empty() {
        return subdivide(boundary, segs, normal, gpos, out);
    }
    ends.sort_unstable();
    let p2 = |g: u32| project(normal, gpos[g as usize]);
    let size = boundary.iter().map(|&g| (gpos[g as usize] - gpos[boundary[0] as usize]).len()).fold(0.0, f64::fmax).fmax(1e-300);
    let mut all: Vec<Seg> = segs.to_vec();
    let mut used: HashSet<u32> = boundary.iter().copied().filter(|g| adj.contains_key(g)).collect();
    let points: Vec<u32> = rim.iter().copied().chain(adj.keys().copied()).collect::<HashSet<u32>>().into_iter().collect();
    for e in ends {
        let pe = p2(e);
        let prev = adj[&e][0];
        let pp = p2(prev);
        let (dx, dy) = (pe[0] - pp[0], pe[1] - pp[1]);
        let dl = (dx * dx + dy * dy).sqrt().fmax(1e-300);
        let mut best: Option<(f64, u32)> = None;
        'cand: for &c in boundary {
            if used.contains(&c) {
                continue;
            }
            let pc = p2(c);
            let (cx, cy) = (pc[0] - pe[0], pc[1] - pe[1]);
            let cl = (cx * cx + cy * cy).sqrt();
            if cl <= 0.0 {
                continue;
            }
            for &(s, t, _) in &all {
                if s == e || t == e || s == c || t == c {
                    continue;
                }
                if crosses(pe, pc, p2(s), p2(t)) {
                    continue 'cand;
                }
            }
            // No other point on (or within round-off of) the connector.
            for &g in &points {
                if g == e || g == c {
                    continue;
                }
                let pg = p2(g);
                let t = ((pg[0] - pe[0]) * cx + (pg[1] - pe[1]) * cy) / (cl * cl);
                if (0.0..=1.0).contains(&t) {
                    let (qx, qy) = (pe[0] + cx * t - pg[0], pe[1] + cy * t - pg[1]);
                    if (qx * qx + qy * qy).sqrt() <= 1e-9 * cl {
                        continue 'cand;
                    }
                }
            }
            // A rim point at the slit end itself (a line ending on a vertex) wins; otherwise prefer
            // continuing the slit straight on, then the shorter connector.
            let score = if cl <= SNAP * size {
                10.0 - cl / size
            } else {
                (dx * cx + dy * cy) / (dl * cl) - 1e-3 * cl / dl.fmax(cl)
            };
            if best.is_none_or(|(b, _)| score > b) {
                best = Some((score, c));
            }
        }
        let Some((_, c)) = best else {
            return give_up("no free rim point to join a slit end to");
        };
        used.insert(c);
        all.push((e, c, u32::MAX));
        connectors.push((e, c));
    }
    subdivide(boundary, &all, normal, gpos, out)
}

/// A slit end that lands on a rim point of its triangle is that rim point: the line ends on a
/// vertex of the part or on one of its edges, and only the tool's tie-breaking shift (a few grid
/// steps) put the end inside the triangle. Renaming it there lets the chain run rim to rim; joining
/// it by a connector instead would need an edge of zero length. Of rim points equally near, the one
/// the end is already joined to wins (the segment between them then has no length and goes), then
/// the lowest id. A slit end on an edge of its triangle, away from the rim points, goes onto that
/// edge as a new rim point (of both triangles along the edge): the line ends on the edge there.
fn snap_slit_ends(segs_a: &mut HashMap<u32, Vec<Seg>>, idx: &[[u32; 3]], pts_a: &mut EdgePoints, gpos: &mut [Vec3]) {
    let mut tris: Vec<u32> = segs_a.keys().copied().collect();
    tris.sort_unstable();
    let mut ren: HashMap<u32, u32> = HashMap::default();
    for ti in tris {
        let t = idx[ti as usize];
        let mut rim: SmallVec<[u32; 8]> = SmallVec::new();
        for k in 0..3 {
            let (i, j) = (t[k], t[(k + 1) % 3]);
            rim.push(i);
            if let Some(l) = pts_a.on_edge.get(&ekey(i, j)) {
                rim.extend(l.iter().map(|&(_, id)| id));
            }
        }
        let size = (1..3).map(|k| (gpos[t[k] as usize] - gpos[t[0] as usize]).len()).fold(0.0, f64::fmax);
        let mut adj: HashMap<u32, SmallVec<[u32; 2]>> = HashMap::default();
        let mut seen: HashSet<u64> = HashSet::default();
        for &(p, q, _) in &segs_a[&ti] {
            if p == q || !seen.insert(ekey(p, q)) {
                continue;
            }
            adj.entry(p).or_default().push(q);
            adj.entry(q).or_default().push(p);
        }
        let mut ends: Vec<u32> = adj.iter().filter(|(g, a)| a.len() == 1 && !rim.contains(g)).map(|(&g, _)| g).collect();
        ends.sort_unstable();
        for e in ends {
            let pe = gpos[e as usize];
            let best = rim
                .iter()
                .map(|&c| ((gpos[c as usize] - pe).len(), !adj[&e].contains(&c), c))
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
            if let Some((d, _, c)) = best {
                if d <= SNAP * size {
                    ren.insert(e, c);
                    continue;
                }
            }
            // Onto the nearest edge of the triangle, if it is that close.
            let mut on: Option<(f64, u32, u32, f64)> = None;
            for k in 0..3 {
                let (lo, hi) = (t[k].min(t[(k + 1) % 3]), t[k].max(t[(k + 1) % 3]));
                let (a, b) = (gpos[lo as usize], gpos[hi as usize]);
                let ab = b - a;
                let s = ((pe - a).dot(ab) / ab.len_sq().fmax(1e-300)).clamp(0.0, 1.0);
                let d = (a + ab * s - pe).len();
                if d <= SNAP * size && s > 0.0 && s < 1.0 && on.is_none_or(|o| d < o.0) {
                    on = Some((d, lo, hi, s));
                }
            }
            if let Some((_, lo, hi, s)) = on {
                gpos[e as usize] = gpos[lo as usize].lerp(gpos[hi as usize], s);
                let l = pts_a.on_edge.entry(ekey(lo, hi)).or_default();
                l.push((s, e));
                l.sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            }
        }
    }
    rename_points(segs_a, &ren);
    // A chain that ends on an edge right next to one of its vertices ends on that vertex: the
    // tool's shift moved the end a few grid steps, and a line meeting the edge at a small angle
    // carries that much further along it (a line ending on a vertex, nearly along a diagonal of
    // the face: 2e-7 of the diagonal). Left there, the chain stops on the diagonal, not on the
    // vertex, the line and its link enclose nothing, and the cut comes back as the face it was.
    let mut nb: HashMap<u32, SmallVec<[u32; 2]>> = HashMap::default();
    for segs in segs_a.values() {
        for &(p, q, _) in segs {
            for (u, v) in [(p, q), (q, p)] {
                let l = nb.entry(u).or_default();
                if !l.contains(&v) {
                    l.push(v);
                }
            }
        }
    }
    let mut ren: HashMap<u32, u32> = HashMap::default();
    let mut keys: Vec<u64> = pts_a.on_edge.keys().copied().collect();
    keys.sort_unstable();
    for key in keys {
        let (lo, hi) = ((key >> 32) as u32, (key & 0xffff_ffff) as u32);
        let list = pts_a.on_edge.get_mut(&key).expect("key");
        list.retain(|&(t, id)| {
            let v = if t <= SNAP {
                lo
            } else if t >= 1.0 - SNAP {
                hi
            } else {
                return true;
            };
            let others = nb.get(&id).map_or(0, |l| l.iter().filter(|&&w| w != v).count());
            if others > 1 {
                return true;
            }
            ren.insert(id, v);
            false
        });
    }
    pts_a.on_edge.retain(|_, l| !l.is_empty());
    rename_points(segs_a, &ren);
}

/// Rename the chain points in `ren`; segments that collapse go.
fn rename_points(segs_a: &mut HashMap<u32, Vec<Seg>>, ren: &HashMap<u32, u32>) {
    if ren.is_empty() {
        return;
    }
    for segs in segs_a.values_mut() {
        for s in segs.iter_mut() {
            s.0 = ren.get(&s.0).copied().unwrap_or(s.0);
            s.1 = ren.get(&s.1).copied().unwrap_or(s.1);
        }
        segs.retain(|s| s.0 != s.1);
    }
    segs_a.retain(|_, s| !s.is_empty());
}

/// Scored line: cut `a`'s surface along its crossing with the open ribbon `b`, keeping only the
/// crossings on triangles for which `keep(source face, triangle normal, point on the seam)` holds.
/// Ribbon triangles must face the *right* side of the line: fragments behind them (opposite their
/// normal) are class 1. `attempt` works as in `exact_imprint`.
pub(crate) fn exact_score(
    a: &PolyMesh,
    b: &PolyMesh,
    attempt: u32,
    keep: &dyn Fn(usize, Vec3, Vec3) -> bool,
) -> Result<ScoreArrangement, String> {
    const SHIFTS: [[i64; 3]; 2] = [[6, 10, 14], [-14, 6, 10]];
    let (shift, jitter) = match attempt {
        0 | 1 => (SHIFTS[0], 0),
        2 => (SHIFTS[1], 0),
        n => ([0; 3], n - 2),
    };
    let fail = |why: &str| -> String {
        if std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
            eprintln!("exact score gave up: {why}");
        }
        why.to_string()
    };
    let (bb_a, bb_b) = (a.aabb(), b.aabb());
    if !bb_a.is_valid() || !bb_b.is_valid() {
        return Err(fail("invalid bounds"));
    }
    let lo = bb_a.min.min(bb_b.min);
    let hi = bb_a.max.max(bb_b.max);
    let center = (lo + hi) * 0.5;
    let ext = hi - lo;
    let half = 0.5 * ext.x.fmax(ext.y).fmax(ext.z);
    if !half.is_finite() || half <= 0.0 {
        return Err(fail("degenerate extent"));
    }
    let k = GRID / (half * 1.0001);
    let quant = move |v: Vec3| -> Q {
        [((v.x - center.x) * k).round() as i64, ((v.y - center.y) * k).round() as i64, ((v.z - center.z) * k).round() as i64]
    };
    let mut tag_table: TagTable = Vec::with_capacity(16);
    let sa: Side = build_side(a, &quant, None, &[], &mut tag_table, 0);
    let mut sb: Side = build_side(b, &quant, None, &[], &mut tag_table, jitter);
    if sa.tris.is_empty() || sb.tris.is_empty() {
        return Err(fail("empty operand"));
    }
    for q in &mut sb.q {
        for ax in 0..3 {
            q[ax] += shift[ax];
        }
    }
    let (na, nb) = (sa.pos.len() as u32, sb.pos.len() as u32);
    let mut gpos: Vec<Vec3> = Vec::with_capacity((na + nb) as usize * 2);
    gpos.extend_from_slice(&sa.pos);
    gpos.extend_from_slice(&sb.pos);
    let bvh_b = super::TriBvh::build(&sb.tris);

    let mut pts_a = EdgePoints::default();
    let mut pts_b = EdgePoints::default();
    let mut segs_a: HashMap<u32, Vec<Seg>> = HashMap::default();
    let mut cands: Vec<u32> = Vec::with_capacity(64);
    for (ia, ta) in sa.tris.iter().enumerate() {
        bvh_b.query_aabb(&ta.aabb, 1e-9, &mut cands);
        let ai = sa.idx[ia];
        let qa = [&sa.q[ai[0] as usize], &sa.q[ai[1] as usize], &sa.q[ai[2] as usize]];
        for &ib in &cands {
            let bi = sb.idx[ib as usize];
            let qb = [&sb.q[bi[0] as usize], &sb.q[bi[1] as usize], &sb.q[bi[2] as usize]];
            let tb = &sb.tris[ib as usize];
            if ta.normal.dot(tb.normal).abs() > 1.0 - 1e-10
                && (tb.normal.dot(ta.v[0]) - tb.w).abs() < 1e-7 * half.fmax(1.0)
                && coplanar_tris_overlap(ta, tb)
            {
                return Err(fail("coplanar: the line runs exactly along a face of the part"));
            }
            let s_a = [0, 1, 2].map(|i| sgn(orient3d(qb[0], qb[1], qb[2], qa[i])));
            if s_a[0] == s_a[1] && s_a[1] == s_a[2] {
                continue;
            }
            let s_b = [0, 1, 2].map(|i| sgn(orient3d(qa[0], qa[1], qa[2], qb[i])));
            if s_b[0] == s_b[1] && s_b[1] == s_b[2] {
                continue;
            }
            let mut hit: SmallVec<[u32; 4]> = SmallVec::new();
            for e in 0..3 {
                let f = (e + 1) % 3;
                if s_a[e] != s_a[f] {
                    let (p, q) = if ai[e] < ai[f] { (ai[e], ai[f]) } else { (ai[f], ai[e]) };
                    if pierces(&sa.q[p as usize], &sa.q[q as usize], &bi, &sb.q) {
                        let id = pts_a.get(p, q, ib, &sa, qb, &mut gpos);
                        if !hit.contains(&id) {
                            hit.push(id);
                        }
                    }
                }
                if s_b[e] != s_b[f] {
                    let (p, q) = if bi[e] < bi[f] { (bi[e], bi[f]) } else { (bi[f], bi[e]) };
                    if pierces(&sb.q[p as usize], &sb.q[q as usize], &ai, &sa.q) {
                        let id = pts_b.get(p, q, ia as u32, &sb, qa, &mut gpos);
                        if !hit.contains(&id) {
                            hit.push(id);
                        }
                    }
                }
            }
            match hit.len() {
                0 | 1 => {}
                2 => segs_a.entry(ia as u32).or_default().push((hit[0], hit[1], ib)),
                _ => return Err(fail("triangle pair meeting in more than two points")),
            }
        }
    }
    for l in pts_a.on_edge.values_mut() {
        l.sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    }
    // Same float placement as `exact_imprint`: new points lie on the part's own surface.
    let plane_t = |p: Vec3, q: Vec3, t: &[Vec3; 3]| -> Option<f64> {
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        let (d0, d1) = (n.dot(p - t[0]), n.dot(q - t[0]));
        let den = d0 - d1;
        (den != 0.0 && den.is_finite()).then(|| (d0 / den).clamp(0.0, 1.0))
    };
    let mut kind = vec![0u8; gpos.len()];
    for (&(key, ob), &id) in &pts_a.ids {
        let (lo, hi) = ((key >> 32) as usize, (key & 0xffff_ffff) as usize);
        if let Some(t) = plane_t(sa.pos[lo], sa.pos[hi], &sb.tris[ob as usize].v) {
            gpos[id as usize] = sa.pos[lo].lerp(sa.pos[hi], t);
        }
        kind[id as usize] = 1;
    }
    for (&(key, oa), &id) in &pts_b.ids {
        let (lo, hi) = ((key >> 32) as usize, (key & 0xffff_ffff) as usize);
        if let Some(t) = plane_t(sb.pos[lo], sb.pos[hi], &sa.tris[oa as usize].v) {
            gpos[id as usize] = sb.pos[lo].lerp(sb.pos[hi], t);
        }
        kind[id as usize] = 2;
    }
    // Drop the crossings on triangles the caller does not want cut (whole triangles, so chains
    // stay whole inside each triangle).
    segs_a.retain(|&ti, segs| {
        let t = &sa.tris[ti as usize];
        let (p, q, _) = segs[0];
        keep(sa.face[ti as usize] as usize, t.normal, (gpos[p as usize] + gpos[q as usize]) * 0.5)
    });
    if segs_a.is_empty() {
        return Err(fail("nothing to cut: the line misses the part"));
    }
    snap_slit_ends(&mut segs_a, &sa.idx, &mut pts_a, &mut gpos);
    let tri_split: Vec<bool> = sa
        .idx
        .iter()
        .enumerate()
        .map(|(ti, t)| segs_a.contains_key(&(ti as u32)) || (0..3).any(|k| pts_a.on_edge.contains_key(&ekey(t[k], t[(k + 1) % 3]))))
        .collect();

    // Split every touched triangle; vote each fragment's side from the seam segments on its rim.
    let none: Vec<Seg> = Vec::new();
    let mut frags: Vec<[u32; 3]> = Vec::with_capacity(sa.tris.len() + segs_a.len() * 4);
    let mut frag_tri: Vec<u32> = Vec::with_capacity(frags.capacity());
    let mut votes: Vec<f64> = Vec::with_capacity(frags.capacity());
    let mut connectors: Vec<(u32, u32)> = Vec::new();
    let mut boundary: Vec<u32> = Vec::new();
    let mut pieces: Vec<[u32; 3]> = Vec::new();
    let mut seg_of: HashMap<u64, u32> = HashMap::default();
    for (ti, t) in sa.idx.iter().enumerate() {
        let tsegs = segs_a.get(&(ti as u32)).unwrap_or(&none);
        if !tri_split[ti] {
            frags.push([t[0], t[1], t[2]]);
            frag_tri.push(ti as u32);
            votes.push(0.0);
            continue;
        }
        boundary.clear();
        for k in 0..3 {
            let (i, j) = (t[k], t[(k + 1) % 3]);
            boundary.push(i);
            if let Some(l) = pts_a.on_edge.get(&ekey(i, j)) {
                if i < j {
                    boundary.extend(l.iter().map(|&(_, id)| id));
                } else {
                    boundary.extend(l.iter().rev().map(|&(_, id)| id));
                }
            }
        }
        pieces.clear();
        let tri = &sa.tris[ti];
        subdivide_open(&boundary, tsegs, tri.normal, &gpos, &mut pieces, &mut connectors)
            .ok_or_else(|| fail("could not split a triangle along the line"))?;
        seg_of.clear();
        for &(p, q, o) in tsegs {
            seg_of.insert(ekey(p, q), o);
        }
        for pc in &pieces {
            let mut vote = 0.0;
            for k in 0..3 {
                let (u, w) = (pc[k], pc[(k + 1) % 3]);
                if let Some(&o) = seg_of.get(&ekey(u, w)) {
                    let left = tri.normal.cross(gpos[w as usize] - gpos[u as usize]);
                    vote -= left.dot(sb.tris[o as usize].normal);
                }
            }
            frags.push(*pc);
            frag_tri.push(ti as u32);
            votes.push(vote);
        }
    }
    let mut seam: Vec<(u32, u32)> = segs_a.values().flatten().map(|&(p, q, _)| (p, q)).collect();
    seam.sort_unstable();
    seam.dedup();
    let mut cut: HashSet<u64> = seam.iter().map(|&(p, q)| ekey(p, q)).collect();
    cut.extend(connectors.iter().map(|&(p, q)| ekey(p, q)));
    // A slit end on a rim point (the line ends on a vertex or on a crossing) moves onto it and is
    // welded there by the assembler; any other dangling end is a real corner of the result: keep
    // it out of the collinear clean-up.
    for &(e, c) in &connectors {
        let (pe, pc) = (gpos[e as usize], gpos[c as usize]);
        if (pe - pc).len() <= SNAP * half {
            gpos[e as usize] = pc;
        } else {
            kind[e as usize] = 0;
        }
    }

    // Patches per source face across edges that are neither seam nor connector.
    let n = frags.len();
    let mut parent: Vec<u32> = (0..n as u32).collect();
    let mut edges: Vec<(u64, u32)> = Vec::with_capacity(n * 3);
    for (fi, f) in frags.iter().enumerate() {
        for k in 0..3 {
            edges.push((ekey(f[k], f[(k + 1) % 3]), fi as u32));
        }
    }
    edges.sort_unstable();
    let mut i = 0;
    while i < edges.len() {
        let mut j = i + 1;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            j += 1;
        }
        if j - i == 2 && !cut.contains(&edges[i].0) {
            let (f1, f2) = (edges[i].1, edges[i + 1].1);
            if sa.face[frag_tri[f1 as usize] as usize] == sa.face[frag_tri[f2 as usize] as usize] {
                let (r1, r2) = (find(&mut parent, f1), find(&mut parent, f2));
                if r1 != r2 {
                    parent[r1 as usize] = r2;
                }
            }
        }
        i = j;
    }
    let mut pos = vec![0.0f64; n];
    let mut neg = vec![0.0f64; n];
    for (fi, &vote) in votes.iter().enumerate().take(n) {
        let r = find(&mut parent, fi as u32) as usize;
        if vote > 0.0 {
            pos[r] += vote;
        } else {
            neg[r] -= vote;
        }
    }
    let mut class_of: HashMap<usize, u8> = HashMap::default();
    let mut next_class = 3u32;
    let mut frag_class = vec![0u8; n];
    for (fi, class) in frag_class.iter_mut().enumerate() {
        let r = find(&mut parent, fi as u32) as usize;
        let c = match class_of.get(&r) {
            Some(&c) => c,
            None => {
                let (p, q) = (pos[r], neg[r]);
                let c = if p + q <= 1e-300 {
                    0
                } else if p.fmin(q) <= 0.05 * p.fmax(q) {
                    if p > q { 1 } else { 2 }
                } else {
                    if next_class > 255 {
                        return Err(fail("too many separate regions in one face"));
                    }
                    next_class += 1;
                    (next_class - 1) as u8
                };
                class_of.insert(r, c);
                c
            }
        };
        *class = c;
    }
    let arr = crate::knife::Arrangement {
        verts: gpos,
        kind,
        vid: sa.vid,
        tri_face: sa.face,
        tri_split,
        frags,
        frag_tri,
        frag_class,
    };
    Ok(ScoreArrangement { arr, connectors })
}
