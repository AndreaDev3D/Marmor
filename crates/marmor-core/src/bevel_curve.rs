//! Bevel of edge chains as curves.
//!
//! A chain of edges much shorter than the bevel width (an imprinted outline, a boolean
//! intersection curve on a fine tessellation) cannot be bevelled edge by edge: the band of one
//! edge runs over its neighbours. Here a smooth run of edges is one curve instead:
//!
//! 1. The faces near the bevelled edges are grouped into the surfaces between them (the faces
//!    connected without crossing a bevelled edge, cut to a neighbourhood of the edges).
//! 2. On each surface the bevelled border is offset by the width along the surface and the faces
//!    are split along the offset curve (the curve-imprint machinery of the region inset), with
//!    spokes from each border vertex to its point on the curve.
//! 3. The strips between the edges and the offset curves are removed. Across each chain the
//!    profile is lofted at stations about one width apart (sharp turns and chain ends always
//!    stations), from the offset curve on one side to the one on the other; the first and last
//!    rows zip into every point of the curves, so the band meets both surfaces without gaps.
//! 4. Where chains meet at a vertex the bands leave a hole, closed by a patch around a point
//!    pushed towards the corner by the profile's bulge.

use crate::fmath::Fmath;
use crate::inset_curve;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};
use std::collections::BTreeMap;

const RIM: &str = "__bvc_rim";
const HAD_INNER: &str = "__bvc_had_inner";

fn region_tag(k: usize) -> String {
    format!("__bvc_r{k}")
}

pub(crate) fn pkey(p: Vec3) -> (u64, u64, u64) {
    ((p.x + 0.0).to_bits(), (p.y + 0.0).to_bits(), (p.z + 0.0).to_bits())
}

fn seg_dist2(p0: Vec3, p1: Vec3, q0: Vec3, q1: Vec3) -> f64 {
    let (d1, d2, r) = (p1 - p0, q1 - q0, p0 - q0);
    let (a, e, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    if a <= 1e-300 && e <= 1e-300 {
        return r.len_sq();
    }
    let (s, t);
    if a <= 1e-300 {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = d1.dot(r);
        if e <= 1e-300 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = d1.dot(d2);
            let den = a * e - b * b;
            let mut s0 = if den > 1e-300 { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
            let mut t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t0 = 0.0;
                s0 = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t0 = 1.0;
                s0 = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = s0;
            t = t0;
        }
    }
    ((p0 + d1 * s) - (q0 + d2 * t)).len_sq()
}

/// Whether a curve bevel error may go away with a smaller width (the surfaces too narrow, the
/// bands crossing); other errors come from the shape of the edges and stay.
pub(crate) fn width_bound(e: &str) -> bool {
    ["meets itself", "leaves the region", "too narrow", "too small", "cross each other", "overlap", "pinch", "turned the part inside out", "folds back", "no inner region"]
        .iter()
        .any(|k| e.contains(k))
}

/// Bevel the edges `bev` (edge keys of `mesh`, closed chains or chains meeting at corners) with
/// the offset `amount` on both sides, `segs` segments and the Blender `profile` shape.
/// Also tells whether some strip had to be taken a few percent narrower than `amount` (two offset
/// curves met there).
pub(crate) fn curve_bevel_full(
    mesh: &PolyMesh,
    bev: &HashSet<(usize, usize)>,
    amount: f64,
    segs: usize,
    profile: f64,
    op_id: u32,
) -> Result<(PolyMesh, bool), String> {
    let mut last = String::new();
    for reach in [4.0, 12.0] {
        let mut narrowed = false;
        match attempt(mesh, bev, amount, segs, profile, reach * amount, op_id, &mut narrowed) {
            Ok(m) => return Ok((m, narrowed)),
            Err(e) => {
                let retry = e.contains("leaves the region");
                last = e;
                if !retry {
                    break;
                }
            }
        }
    }
    Err(last)
}

#[expect(clippy::too_many_arguments, reason = "internal step of the curve bevel; the arguments are the bevel's own settings")]
fn attempt(
    input: &PolyMesh,
    bev_in: &HashSet<(usize, usize)>,
    amount: f64,
    segs: usize,
    profile: f64,
    reach: f64,
    op_id: u32,
    narrowed: &mut bool,
) -> Result<PolyMesh, String> {
    // Work on a copy without unused vertices: the inset renumbers vertices when it drops some, and
    // the original vertices must keep their numbers throughout.
    let (base, bev) = {
        let mut used = vec![false; input.verts.len()];
        for f in &input.faces {
            for &v in &f.verts {
                used[v] = true;
            }
        }
        let mut remap = vec![usize::MAX; input.verts.len()];
        let mut m = input.clone();
        m.verts.clear();
        for (i, &u) in used.iter().enumerate() {
            if u {
                remap[i] = m.verts.len();
                m.verts.push(input.verts[i]);
            }
        }
        for f in m.faces.iter_mut() {
            for v in f.verts.iter_mut() {
                *v = remap[*v];
            }
        }
        let mut b = crate::hash::set_for(bev_in.len());
        for &(x, y) in bev_in {
            if remap[x] == usize::MAX || remap[y] == usize::MAX {
                return Err("a bevelled edge is not part of the solid".into());
            }
            b.insert(edge_key(remap[x], remap[y]));
        }
        (m, b)
    };
    let nf = base.faces.len();
    let mut owner: HashMap<(usize, usize), usize> = crate::hash::map_for(nf * 4);
    for (fi, f) in base.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
        }
    }
    let mut adj: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut bev_sorted: Vec<(usize, usize)> = bev.iter().copied().collect();
    bev_sorted.sort_unstable();
    for &(a, b) in &bev_sorted {
        if !owner.contains_key(&(a, b)) || !owner.contains_key(&(b, a)) {
            return Err("a bevelled edge is not a manifold edge".into());
        }
        adj.entry(a).or_default().push(b);
        adj.entry(b).or_default().push(a);
    }
    if adj.values().any(|n| n.len() < 2) {
        return Err("the edges form an open chain".into());
    }
    let corners: Vec<usize> = adj.iter().filter(|(_, n)| n.len() != 2).map(|(&v, _)| v).collect();

    // 1. Faces near the edges, grouped into surfaces.
    let segs_list: Vec<(Vec3, Vec3)> = bev_sorted.iter().map(|&(a, b)| (base.verts[a], base.verts[b])).collect();
    let cell = reach.fmax(1e-12);
    let cell_of = |p: Vec3| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64);
    // Counted in floats: a part a million times longer than the bevel overflows whole numbers.
    let cells = |lo: (i64, i64, i64), hi: (i64, i64, i64)| [(lo.0, hi.0), (lo.1, hi.1), (lo.2, hi.2)].iter().map(|(a, b)| *b as f64 - *a as f64 + 1.0).product::<f64>();
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::default();
    for (si, &(p, q)) in segs_list.iter().enumerate() {
        let lo = cell_of(Vec3::new(p.x.fmin(q.x) - reach, p.y.fmin(q.y) - reach, p.z.fmin(q.z) - reach));
        let hi = cell_of(Vec3::new(p.x.fmax(q.x) + reach, p.y.fmax(q.y) + reach, p.z.fmax(q.z) + reach));
        if cells(lo, hi) > 1e6 {
            return Err("the edges are too long for this width".into());
        }
        for x in lo.0..=hi.0 {
            for y in lo.1..=hi.1 {
                for z in lo.2..=hi.2 {
                    grid.entry((x, y, z)).or_default().push(si);
                }
            }
        }
    }
    let bev_verts: HashSet<usize> = adj.keys().copied().collect();
    let mut near: Vec<bool> = vec![false; nf];
    for (fi, f) in base.faces.iter().enumerate() {
        if f.verts.iter().any(|v| bev_verts.contains(v)) {
            near[fi] = true;
            continue;
        }
        let k = f.verts.len();
        // Every cell the face's box covers: a long facet (a pipe's side, its corners far away)
        // can pass right by the edges.
        let mut cand: Vec<usize> = Vec::new();
        let (mut lo, mut hi) = (cell_of(base.verts[f.verts[0]]), cell_of(base.verts[f.verts[0]]));
        for &v in &f.verts {
            let c = cell_of(base.verts[v]);
            lo = (lo.0.min(c.0), lo.1.min(c.1), lo.2.min(c.2));
            hi = (hi.0.max(c.0), hi.1.max(c.1), hi.2.max(c.2));
        }
        if cells(lo, hi) > 4096.0 {
            cand.extend(0..segs_list.len());
        } else {
            for x in lo.0..=hi.0 {
                for y in lo.1..=hi.1 {
                    for z in lo.2..=hi.2 {
                        if let Some(c) = grid.get(&(x, y, z)) {
                            cand.extend_from_slice(c);
                        }
                    }
                }
            }
        }
        if cand.is_empty() {
            continue;
        }
        cand.sort_unstable();
        cand.dedup();
        let r2 = reach * reach;
        near[fi] = (0..k).any(|i| {
            let (p0, p1) = (base.verts[f.verts[i]], base.verts[f.verts[(i + 1) % k]]);
            cand.iter().any(|&si| seg_dist2(p0, p1, segs_list[si].0, segs_list[si].1) < r2)
        });
    }
    let mut v_faces: HashMap<usize, Vec<usize>> = HashMap::default();
    for (fi, f) in base.faces.iter().enumerate() {
        for &v in &f.verts {
            v_faces.entry(v).or_default().push(fi);
        }
    }
    let mut freg: Vec<Option<usize>>;
    let mut nreg;
    let mut pass = 0;
    loop {
        pass += 1;
        let mut uf = crate::marks::UnionFind::new(nf);
        for (&(a, b), &f) in &owner {
            if a < b && near[f] && !bev.contains(&edge_key(a, b)) {
                if let Some(&g) = owner.get(&(b, a)) {
                    if near[g] {
                        uf.union(f, g);
                    }
                }
            }
        }
        // Surfaces touching the edges, numbered in face order.
        let mut root_id: BTreeMap<usize, usize> = BTreeMap::new();
        let mut touching: HashSet<usize> = HashSet::default();
        for &(a, b) in &bev_sorted {
            touching.insert(uf.find(owner[&(a, b)]));
            touching.insert(uf.find(owner[&(b, a)]));
        }
        freg = vec![None; nf];
        for fi in 0..nf {
            if !near[fi] {
                continue;
            }
            let r = uf.find(fi);
            if touching.contains(&r) {
                let n = root_id.len();
                freg[fi] = Some(*root_id.entry(r).or_insert(n));
            }
        }
        nreg = root_id.len();
        // A surface whose border passes a vertex twice cannot be offset; take in the faces there.
        let mut outs: HashMap<(usize, usize), usize> = HashMap::default();
        for (fi, f) in base.faces.iter().enumerate() {
            let Some(r) = freg[fi] else { continue };
            let k = f.verts.len();
            for i in 0..k {
                let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
                let twin = owner.get(&(b, a)).copied();
                if twin.is_none_or(|g| freg[g] != Some(r)) {
                    *outs.entry((r, a)).or_insert(0) += 1;
                }
            }
        }
        let mut pinched: Vec<usize> = outs.iter().filter(|(_, &n)| n > 1).map(|(&(_, v), _)| v).collect();
        if pinched.is_empty() {
            break;
        }
        if pass > 8 {
            return Err("the faces around the edges pinch together".into());
        }
        pinched.sort_unstable();
        for v in pinched {
            if bev_verts.contains(&v) {
                return Err("a surface meets itself at a bevelled vertex".into());
            }
            for &f in &v_faces[&v] {
                near[f] = true;
            }
        }
    }
    for &(a, b) in &bev_sorted {
        if freg[owner[&(a, b)]] == freg[owner[&(b, a)]] {
            return Err("the same surface lies on both sides of a bevelled edge".into());
        }
    }

    // 2. Offset curves on every surface.
    let mut m = base.clone();
    for (fi, f) in m.faces.iter_mut().enumerate() {
        if let Some(r) = freg[fi] {
            f.add_tag(region_tag(r));
            if f.has_tag("inner") {
                f.add_tag(HAD_INNER);
            }
        }
    }
    let mut spokes: HashMap<(usize, usize), Vec3> = HashMap::default();
    for r in 0..nreg {
        let tag = region_tag(r);
        let sel: HashSet<usize> = (0..m.faces.len()).filter(|&f| m.faces[f].has_tag(&tag)).collect();
        let first = m.faces.len() - sel.len();
        // A strip exactly twice the width wide (a wall between two bevelled rims) would have its
        // two offset curves meet; take it a few percent narrower there (the band stays within 5%
        // of the width) and leave a hair of the strip between the two bands.
        let mut tries = [1.0, 0.97, 0.95].into_iter();
        let ci = loop {
            let f = tries.next().ok_or("the surfaces between the edges are too narrow")?;
            match inset_curve::inset_along(&m, &sel, amount * f, &bev, op_id) {
                Ok(ci) => {
                    *narrowed |= f < 1.0;
                    break ci;
                }
                Err(e) if e.contains("meets itself") => continue,
                Err(e) => {
                    return Err(e);
                }
            }
        };
        if ci.spokes.is_empty() {
            return Err("the offset curve could not be matched to the edges".into());
        }
        let mut out = ci.mesh;
        let inner: HashSet<usize> = ci.inner.iter().copied().collect();
        for fi in first..out.faces.len() {
            let f = &mut out.faces[fi];
            if inner.contains(&fi) {
                if !f.has_tag(HAD_INNER) {
                    f.tags.retain(|t| t != "inner");
                }
            } else {
                f.tags.clear();
                f.add_tag(RIM);
            }
        }
        for lp in &ci.spokes {
            for &(b, c) in lp {
                spokes.insert((r, b), out.verts[c]);
            }
        }
        m = out;
    }

    // 3. Remove the strips; the boundary they leave runs along the offset curves.
    let mut res = m.clone();
    res.faces = m.faces.iter().filter(|f| !f.has_tag(RIM)).cloned().collect();
    for f in res.faces.iter_mut() {
        f.tags.retain(|t| !t.starts_with("__bvc_"));
    }
    let mut pos_id: HashMap<(u64, u64, u64), Option<usize>> = HashMap::default();
    {
        let mut used = vec![false; res.verts.len()];
        for f in &res.faces {
            for &v in &f.verts {
                used[v] = true;
            }
        }
        for (v, &u) in used.iter().enumerate() {
            if u {
                pos_id.entry(pkey(res.verts[v])).and_modify(|e| *e = None).or_insert(Some(v));
            }
        }
    }
    let find = |r: usize, l: usize| -> Result<usize, String> {
        let p = spokes.get(&(r, l)).ok_or("a bevelled vertex has no offset point")?;
        pos_id.get(&pkey(*p)).copied().flatten().ok_or_else(|| "an offset point was lost".to_string())
    };
    let bnext = boundary_next(&res)?;
    let mut bowner: HashMap<(usize, usize), usize> = crate::hash::map_for(bnext.len());
    for (fi, f) in res.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if bnext.get(&a) == Some(&b) {
                bowner.insert((a, b), fi);
            }
        }
    }

    // Chains between corners, and closed chains.
    let corner_set: HashSet<usize> = corners.iter().copied().collect();
    let mut used_e: HashSet<(usize, usize)> = HashSet::default();
    let mut chains: Vec<(Vec<usize>, bool)> = Vec::new();
    let other = |v: usize, prev: usize| -> usize {
        let n = &adj[&v];
        if n[0] == prev {
            n[1]
        } else {
            n[0]
        }
    };
    for &c in &corners {
        for &n in &adj[&c] {
            if used_e.contains(&edge_key(c, n)) {
                continue;
            }
            used_e.insert(edge_key(c, n));
            let mut path = vec![c];
            let (mut prev, mut cur) = (c, n);
            loop {
                path.push(cur);
                if corner_set.contains(&cur) {
                    break;
                }
                let nx = other(cur, prev);
                if !used_e.insert(edge_key(cur, nx)) {
                    return Err("the edge chains could not be followed".into());
                }
                prev = cur;
                cur = nx;
            }
            chains.push((path, false));
        }
    }
    for &(a, b) in &bev_sorted {
        if used_e.contains(&(a, b)) {
            continue;
        }
        used_e.insert((a, b));
        let mut path = vec![a];
        let (mut prev, mut cur) = (a, b);
        while cur != a {
            path.push(cur);
            let nx = other(cur, prev);
            used_e.insert(edge_key(cur, nx));
            prev = cur;
            cur = nx;
        }
        chains.push((path, true));
    }

    let template_of = |f: usize| {
        let mut t = base.faces[f].clone();
        t.tags.clear();
        t.uvs.clear();
        t.op_id = op_id;
        t
    };
    let mut new_faces: Vec<crate::mesh::Face> = Vec::new();
    let mut consumed: HashSet<(usize, usize)> = HashSet::default();
    let limit = res.verts.len() + 1;
    for (path, closed) in &chains {
        let f0 = owner[&(path[0], path[1])];
        let (x, y) = (freg[f0].ok_or("no surface")?, freg[owner[&(path[1], path[0])]].ok_or("no surface")?);
        for i in 0..path.len() - 1 + usize::from(*closed) {
            let (a, b) = (path[i], path[(i + 1) % path.len()]);
            if freg[owner[&(a, b)]] != Some(x) || freg[owner[&(b, a)]] != Some(y) {
                return Err("a chain changes surfaces along its length".into());
            }
        }
        let pts: Vec<Vec3> = path.iter().map(|&v| base.verts[v]).collect();
        let st = stations(&pts, *closed, amount);
        let mut template = template_of(f0);
        template.add_tag("bevel");
        // Rows of each station.
        let mut rows: Vec<Vec<usize>> = Vec::with_capacity(st.len());
        // How far each station's points lie behind and ahead of it along the chain.
        let mut reach: Vec<(f64, f64)> = Vec::with_capacity(st.len());
        let mut tab: Vec<(f64, f64)> = Vec::with_capacity(st.len());
        for &(i, t) in &st {
            let l = path[i];
            let (a, b) = (find(x, l)?, find(y, l)?);
            let (pa, pb, pl) = (res.verts[a], res.verts[b], base.verts[l]);
            let mid = pl + t * (0.5 * ((pa - pl).dot(t) + (pb - pl).dot(t)));
            let (ta, tb) = ((pa - pl).dot(t), (pb - pl).dot(t));
            reach.push(((-ta).fmax(-tb).fmax(0.0), ta.fmax(tb).fmax(0.0)));
            tab.push((ta, tb));
            let prof = crate::bevel::profile_points(pa, mid, pb, t, segs, profile);
            let mut row = vec![a];
            for p in prof.iter().take(segs).skip(1) {
                res.verts.push(*p);
                row.push(res.verts.len() - 1);
            }
            row.push(b);
            rows.push(row);
        }
        let n = st.len();
        let spans = if *closed { n } else { n - 1 };
        for k in 0..spans {
            let k1 = (k + 1) % n;
            // From one station's point to the next one's (all the way round for a closed chain
            // with one station).
            let walk = |from: usize, to: usize| -> Result<Vec<usize>, String> {
                let mut run = vec![from];
                let mut cur = from;
                while cur != to || (k1 == k && run.len() == 1) {
                    cur = *bnext.get(&cur).ok_or("the offset curve is broken")?;
                    run.push(cur);
                    if run.len() > limit {
                        return Err("the offset curve does not run between the stations".into());
                    }
                }
                Ok(run)
            };
            let mut run_x = walk(rows[k][0], rows[k1][0])?;
            let mut run_y = walk(rows[k1][segs], rows[k][segs])?;
            run_y.reverse();
            // Where the chain's own edges are long, more stations between, about a width
            // apart: each where the plane across the chain meets the two offset curves (a point
            // added to the curve there), so the band's faces stay square to the chain.
            let (i0, i1) = (st[k].0, st[k1].0);
            let mut lp: Vec<Vec3> = vec![pts[i0]];
            let mut i = i0;
            while i != i1 || lp.len() == 1 {
                i = (i + 1) % pts.len();
                lp.push(pts[i]);
            }
            let len: f64 = lp.windows(2).map(|w| (w[1] - w[0]).len()).sum();
            // A mitred station's points lie ahead of (or behind) it along the chain; the stations
            // between start beyond them.
            let (mut r0, mut r1) = (reach[k].1, reach[k1].0);
            let mut first_row = rows[k].clone();
            let mut last_row = rows[k1].clone();
            // Square ends: where chains meet at a corner and the two mitre points of a chain's end
            // lie at different distances along it (a concave edge meeting a convex one), the band
            // ends with a row square to the chain at the farther point; the offset curve beyond
            // is left to the corner patch.
            if !*closed {
                let skew = |(ta, tb): (f64, f64)| (ta - tb).abs() > 0.1 * amount;
                let s0 = if k == 0 && skew(tab[k]) { tab[k].0.fmax(tab[k].1).fmax(0.0) } else { 0.0 };
                let s1 = if k1 == n - 1 && skew(tab[k1]) { (-tab[k1].0).fmax(-tab[k1].1).fmax(0.0) } else { 0.0 };
                if s0 + s1 < len - 0.25 * amount {
                    let mut square = |s: f64, run_x: &mut Vec<usize>, run_y: &mut Vec<usize>| -> Option<Vec<usize>> {
                        let (pl, t) = along(&lp, s);
                        let qa = split_run(&mut res, &mut bowner, run_x, pl, t, amount, false)?;
                        let qb = split_run(&mut res, &mut bowner, run_y, pl, t, amount, true)?;
                        let prof = crate::bevel::profile_points(res.verts[qa], pl, res.verts[qb], t, segs, profile);
                        let mut row = vec![qa];
                        for p in prof.iter().take(segs).skip(1) {
                            res.verts.push(*p);
                            row.push(res.verts.len() - 1);
                        }
                        row.push(qb);
                        Some(row)
                    };
                    if s0 > 0.0 {
                        if let Some(row) = square(s0, &mut run_x, &mut run_y) {
                            first_row = row;
                            r0 = s0;
                        }
                    }
                    if s1 > 0.0 {
                        if let Some(row) = square(len - s1, &mut run_x, &mut run_y) {
                            last_row = row;
                            r1 = s1;
                        }
                    }
                }
            }
            // Where the rows go: none on a straight span between flat faces (the strips stay
            // whole); else at the chain's own points (the surface's tessellation: a polygonal rim
            // keeps one row per edge) at least half a width apart, and where the chain's points
            // are sparse, evenly at the density of the offset curves' points (one to three widths
            // apart; longer faces turn into slivers on a curved surface).
            let straight_run = |run: &[usize]| {
                let (a, b) = (res.verts[run[0]], res.verts[run[run.len() - 1]]);
                let d = b - a;
                d.len_sq() > 0.0 && run.iter().all(|&i| { let r = res.verts[i] - a; (r - d * (r.dot(d) / d.len_sq())).len() <= 1e-7 * amount })
            };
            let at: Vec<f64> = if lp.len() == 2 && straight_run(&run_x) && straight_run(&run_y) {
                Vec::new()
            } else {
                let mut acc = 0.0;
                let mut own = Vec::new();
                for w in lp.windows(2).take(lp.len().saturating_sub(2)) {
                    acc += (w[1] - w[0]).len();
                    own.push(acc);
                }
                let mut marks: Vec<f64> = vec![r0];
                for x in own.iter().copied().filter(|&x| x > r0 + 0.5 * amount && x < len - r1 - 0.5 * amount) {
                    if x - marks[marks.len() - 1] >= 0.5 * amount {
                        marks.push(x);
                    }
                }
                marks.push(len - r1);
                // The offset curves' point spacing over this span.
                let pts_x = run_x.len().saturating_sub(1).max(1);
                let pts_y = run_y.len().saturating_sub(1).max(1);
                let step = (len / pts_x.max(pts_y) as f64).clamp(amount, 3.0 * amount);
                let mut at = Vec::new();
                for w in marks.windows(2) {
                    let g = w[1] - w[0];
                    let nsub = if g < 1.5 * step { 0 } else { ((g / step).round() as usize).saturating_sub(1) };
                    at.extend((1..=nsub).map(|j| w[0] + g * j as f64 / (nsub + 1) as f64));
                    at.push(w[1]);
                }
                at.pop();
                at
            };
            let mut span_rows: Vec<Vec<usize>> = vec![first_row];
            for &sj in &at {
                let (pl, t) = along(&lp, sj);
                let Some(qa) = split_run(&mut res, &mut bowner, &mut run_x, pl, t, amount, false) else { continue };
                let Some(qb) = split_run(&mut res, &mut bowner, &mut run_y, pl, t, amount, true) else { continue };
                let last = span_rows.last().map(|r| (r[0], r[segs]));
                if last == Some((qa, qb)) || qa == last_row[0] && qb == last_row[segs] {
                    continue;
                }
                let (pa, pb) = (res.verts[qa], res.verts[qb]);
                let mid = pl + t * (0.5 * ((pa - pl).dot(t) + (pb - pl).dot(t)));
                let prof = crate::bevel::profile_points(pa, mid, pb, t, segs, profile);
                let mut row = vec![qa];
                for p in prof.iter().take(segs).skip(1) {
                    res.verts.push(*p);
                    row.push(res.verts.len() - 1);
                }
                row.push(qb);
                span_rows.push(row);
            }
            span_rows.push(last_row);
            let (mut cx, mut cy) = (0usize, 0usize);
            for w in span_rows.windows(2) {
                let (r0, r1) = (&w[0], &w[1]);
                let sub = |run: &[usize], cur: &mut usize, from: usize, to: usize| -> Result<Vec<usize>, String> {
                    let s = (*cur..run.len()).find(|&q| run[q] == from).ok_or("a station is off its offset curve")?;
                    let e = (s..run.len()).find(|&q| run[q] == to).ok_or("a station is off its offset curve")?;
                    *cur = e;
                    Ok(run[s..=e].to_vec())
                };
                let sx = sub(&run_x, &mut cx, r0[0], r1[0])?;
                let sy = sub(&run_y, &mut cy, r0[segs], r1[segs])?;
                for w in sx.windows(2).map(|w| (w[0], w[1])).chain(sy.windows(2).map(|w| (w[1], w[0]))) {
                    if !consumed.insert(w) {
                        return Err("the offset curves overlap".into());
                    }
                }
                for r in 0..segs {
                    let u: Vec<usize> = if r == 0 { sx.clone() } else { vec![r0[r], r1[r]] };
                    let v: Vec<usize> = if r + 1 == segs { sy.clone() } else { vec![r0[r + 1], r1[r + 1]] };
                    for poly in zipper(&res.verts, &u, &v) {
                        let mut f = template.clone();
                        f.verts = poly;
                        new_faces.push(f);
                    }
                }
            }
        }
    }
    let first_new = res.faces.len();
    for mut f in new_faces {
        f.lineage = res.alloc_lineage();
        res.faces.push(f);
    }

    // 4. Corner patches.
    let holes = boundary_next(&res)?;
    let mut half_owner: HashMap<(usize, usize), usize> = HashMap::default();
    for (fi, f) in res.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            half_owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
        }
    }
    if !holes.is_empty() {
        if corners.is_empty() {
            return Err("the band leaves a gap".into());
        }
        let bulge = {
            let c = crate::bevel::profile_coeffs(2, profile, std::f64::consts::FRAC_PI_2);
            (1.0 - 2.0 * c[1].0).clamp(0.0, 1.0)
        };
        let mut seen: HashSet<usize> = HashSet::default();
        let mut starts: Vec<usize> = holes.keys().copied().collect();
        starts.sort_unstable();
        for s in starts {
            if seen.contains(&s) {
                continue;
            }
            let mut lp = vec![s];
            seen.insert(s);
            let mut cur = holes[&s];
            while cur != s {
                if !seen.insert(cur) {
                    return Err("a corner gap is not a simple loop".into());
                }
                lp.push(cur);
                cur = *holes.get(&cur).ok_or("a corner gap is open")?;
            }
            let g = lp.iter().fold(Vec3::new(0.0, 0.0, 0.0), |acc, &v| acc + res.verts[v]) * (1.0 / lp.len() as f64);
            let (cv, d) = corners
                .iter()
                .map(|&c| (c, (base.verts[c] - g).len()))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .ok_or("no corner")?;
            if d > 4.0 * amount {
                return Err("the band leaves a gap away from the corners".into());
            }
            let f_any = v_faces[&cv][0];
            let mut template = template_of(f_any);
            template.add_tag("bevel_corner");
            let k = lp.len();
            if k == 3 || segs == 1 {
                let mut f = template.clone();
                f.verts = lp.iter().rev().copied().collect();
                f.lineage = res.alloc_lineage();
                res.faces.push(f);
                continue;
            }
            // Normals of the faces round the gap (the band and surface faces it borders).
            let rim: Vec<Vec3> = lp
                .iter()
                .enumerate()
                .map(|(i, &u)| half_owner.get(&(u, lp[(i + 1) % k])).map_or(Vec3::ZERO, |&f| res.face_normal(f).normalized()))
                .collect();
            let pts: Vec<Vec3> = lp.iter().map(|&v| res.verts[v]).collect();
            // A fan round a centre that bulges towards the corner like the profile when the edges
            // meeting there are all convex or all concave; where they mix, the patch is a saddle,
            // and the least-area triangulation of the gap may span it better than a fan round the
            // centroid: the one whose faces turn least against each other and the rim wins.
            let convex = |nb: usize| {
                let (l, r) = (base.face_normal(owner[&(cv, nb)]), base.face_normal(owner[&(nb, cv)]));
                l.cross(r).dot(base.verts[nb] - base.verts[cv]) > 0.0
            };
            let kinds: Vec<bool> = adj[&cv].iter().map(|&nb| convex(nb)).collect();
            let same = kinds.iter().all(|&c| c == kinds[0]);
            let c = g + (base.verts[cv] - g) * if same { bulge } else { 0.0 };
            let mut ext = pts.clone();
            ext.push(c);
            let fan: Vec<[usize; 3]> = (0..k).map(|i| [(i + 1) % k, i, k]).collect();
            let taut: Vec<[usize; 3]> = min_area_triangulation(&pts).into_iter().map(|t| [t[2], t[1], t[0]]).collect();
            let use_fan = same || patch_turn(&ext, &taut, &rim) >= patch_turn(&ext, &fan, &rim);
            let tris = if use_fan {
                res.verts.push(c);
                fan
            } else {
                taut
            };
            let ci = res.verts.len() - 1;
            for t in tris {
                let mut f = template.clone();
                f.verts = t.iter().map(|&i| if i == k { ci } else { lp[i] }).collect();
                f.lineage = res.alloc_lineage();
                res.faces.push(f);
            }
        }
    }
    let _ = first_new;
    res.compact_unused_verts();
    let inv = crate::invariants::MeshInvariants::compute(&res);
    // (Only the faces this bevel changed are checked for slivers and crossings.)
    let changed = crate::bevel::changed_faces(input, &res);
    let degenerate = (0..res.faces.len()).filter(|&f| changed[f] && res.face_area(f) < 1e-12).count();
    if !inv.watertight || inv.non_manifold_edges > 0 || inv.boundary_edges > 0 || degenerate > 0 {
        return Err(format!(
            "the curve bevel is not a clean solid (open edges {}, non-manifold edges {}, degenerate faces {})",
            inv.boundary_edges, inv.non_manifold_edges, degenerate
        ));
    }
    if inv.signed_volume <= 0.0 {
        return Err("the curve bevel turned the part inside out".into());
    }
    if inv.components != crate::invariants::MeshInvariants::compute(input).components {
        return Err("the curve bevel split or merged parts".into());
    }
    if crate::bevel::crosses_where_changed(&res, &changed) {
        return Err("the bevel surfaces cross each other or the part (width too large here)".into());
    }
    Ok(res)
}

/// Merges edges shorter than `tol` whose two ends are both new (`new[v]`), one end onto the
/// other (never moving a point of `keep`); a pass that would leave a repeated vertex in a face
/// or a duplicate edge is dropped. Returns how many edges were merged.
pub(crate) fn merge_hairs(m: &mut PolyMesh, new: &[bool], keep: &HashSet<(u64, u64, u64)>, tol: f64) -> usize {
    let mut total = 0;
    for _ in 0..8 {
        let mut valence = vec![0usize; m.verts.len()];
        let mut short: Vec<(f64, usize, usize)> = Vec::new();
        for f in &m.faces {
            let k = f.verts.len();
            for i in 0..k {
                let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
                valence[a] += 1;
                if a < b && new.get(a) == Some(&true) && new.get(b) == Some(&true) {
                    let d = (m.verts[a] - m.verts[b]).len();
                    if d < tol {
                        short.push((d, a, b));
                    }
                }
            }
        }
        short.sort_by(|x, y| x.0.total_cmp(&y.0).then((x.1, x.2).cmp(&(y.1, y.2))));
        let mut map: Vec<usize> = (0..m.verts.len()).collect();
        let mut touched = vec![false; m.verts.len()];
        let mut n = 0;
        for (_, a, b) in short {
            if touched[a] || touched[b] {
                continue;
            }
            let (ka, kb) = (keep.contains(&pkey(m.verts[a])), keep.contains(&pkey(m.verts[b])));
            let (stay, drop) = match (ka, kb) {
                (true, true) => continue,
                (true, false) => (a, b),
                (false, true) => (b, a),
                _ if valence[b] > valence[a] => (b, a),
                _ => (a, b),
            };
            touched[a] = true;
            touched[b] = true;
            map[drop] = stay;
            n += 1;
        }
        if n == 0 {
            break;
        }
        let mut faces = Vec::with_capacity(m.faces.len());
        let mut half: HashSet<(usize, usize)> = crate::hash::set_for(m.faces.len() * 4);
        let mut ok = true;
        for f in &m.faces {
            let mut nv: SmallVec<[usize; 4]> = SmallVec::new();
            for &v in &f.verts {
                let x = map[v];
                if nv.last() != Some(&x) {
                    nv.push(x);
                }
            }
            while nv.len() > 1 && nv.first() == nv.last() {
                nv.pop();
            }
            if nv.len() < 3 {
                continue;
            }
            let k = nv.len();
            let mut seen: HashSet<usize> = crate::hash::set_for(k);
            if !nv.iter().all(|&v| seen.insert(v)) || !(0..k).all(|i| half.insert((nv[i], nv[(i + 1) % k]))) {
                ok = false;
                break;
            }
            let mut nf = f.clone();
            if nf.verts != nv {
                nf.uvs.clear();
            }
            nf.verts = nv;
            faces.push(nf);
        }
        if !ok {
            break;
        }
        m.faces = faces;
        total += n;
    }
    total
}

/// The sharpest turn (degrees) between the triangles `tris` of a patch over the points `p` (the
/// gap's loop, then any centre), and between them and the faces round the gap, whose normals
/// `rim[i]` lie across the loop's edge from point `i` to `i + 1`.
fn patch_turn(p: &[Vec3], tris: &[[usize; 3]], rim: &[Vec3]) -> f64 {
    let k = rim.len();
    let mut by_edge: HashMap<(usize, usize), Vec3> = HashMap::default();
    for t in tris {
        let n = (p[t[1]] - p[t[0]]).cross(p[t[2]] - p[t[0]]).normalized();
        for i in 0..3 {
            by_edge.insert((t[i], t[(i + 1) % 3]), n);
        }
    }
    let ang = |a: Vec3, b: Vec3| a.dot(b).clamp(-1.0, 1.0).facos().to_degrees();
    let mut worst: f64 = 0.0;
    for (&(a, b), &n) in &by_edge {
        if let Some(&m) = by_edge.get(&(b, a)) {
            worst = worst.fmax(ang(n, m));
        } else if b == (a + k - 1) % k && a < k {
            // A loop edge, run backwards by the patch: the rim face lies across it.
            worst = worst.fmax(ang(n, rim[b]));
        }
    }
    worst
}

/// The strip between `u` and `v` as one polygon when both sides are straight runs and all its
/// points lie in one plane.
fn flat_strip(verts: &[Vec3], u: &[usize], v: &[usize]) -> Option<SmallVec<[usize; 4]>> {
    let (nu, nv) = (u.len(), v.len());
    if nu < 2 || nv < 2 || u[0] == v[0] || u[nu - 1] == v[nv - 1] {
        return None;
    }
    let mut poly: SmallVec<[usize; 4]> = SmallVec::new();
    poly.push(u[0]);
    poly.extend(v.iter().copied());
    poly.extend(u[1..].iter().rev().copied());
    let pts: Vec<Vec3> = poly.iter().map(|&i| verts[i]).collect();
    let size = pts.iter().map(|&p| (p - pts[0]).len()).fold(0.0, f64::fmax);
    if size <= 0.0 {
        return None;
    }
    let tol = 1e-7 * size;
    let straight = |side: &[usize]| {
        let (a, b) = (verts[side[0]], verts[side[side.len() - 1]]);
        let d = b - a;
        let l2 = d.len_sq();
        l2 > 0.0 && side.iter().all(|&i| {
            let r = verts[i] - a;
            let t = r.dot(d) / l2;
            (0.0..=1.0).contains(&t) && (r - d * t).len() <= tol
        })
    };
    if !straight(u) || !straight(v) {
        return None;
    }
    let mut n = Vec3::ZERO;
    for i in 0..pts.len() {
        n += pts[i].cross(pts[(i + 1) % pts.len()]);
    }
    if n.len_sq() <= 0.0 {
        return None;
    }
    let n = n.normalized();
    pts.iter().all(|&p| (p - pts[0]).dot(n).abs() <= tol).then_some(poly)
}

/// Triangles (index triples into `p`, in the loop's order) of the least-area triangulation of
/// the closed loop `p`; for a loop that is not flat this is the saddle that spans it most tautly.
fn min_area_triangulation(p: &[Vec3]) -> Vec<[usize; 3]> {
    let n = p.len();
    let area = |a: usize, b: usize, c: usize| (p[b] - p[a]).cross(p[c] - p[a]).len();
    let mut cost = vec![vec![0.0f64; n]; n];
    let mut pick = vec![vec![0usize; n]; n];
    for gap in 2..n {
        for i in 0..n - gap {
            let j = i + gap;
            let mut best = f64::INFINITY;
            for (k, cost_k) in cost.iter().enumerate().take(j).skip(i + 1) {
                let c = cost[i][k] + cost_k[j] + area(i, k, j);
                if c < best {
                    best = c;
                    pick[i][j] = k;
                }
            }
            cost[i][j] = best;
        }
    }
    let mut out = Vec::with_capacity(n - 2);
    let mut stack = vec![(0usize, n - 1)];
    while let Some((i, j)) = stack.pop() {
        if j < i + 2 {
            continue;
        }
        let k = pick[i][j];
        out.push([i, k, j]);
        stack.push((i, k));
        stack.push((k, j));
    }
    out
}

/// The point at arc length `s` along the polyline `lp`, and the direction of its edge there.
fn along(lp: &[Vec3], s: f64) -> (Vec3, Vec3) {
    let mut acc = 0.0;
    for (i, w) in lp.windows(2).enumerate() {
        let l = (w[1] - w[0]).len();
        if l > 0.0 && acc + l >= s {
            let d = (w[1] - w[0]) * (1.0 / l);
            // At one of the chain's points, the direction halfway between its two edges.
            if (acc + l - s).abs() <= 1e-9 * l && i + 2 < lp.len() {
                let e = (lp[i + 2] - lp[i + 1]).normalized();
                return (w[1], (d + e).normalized());
            }
            return (w[0] + (w[1] - w[0]) * ((s - acc) / l), d);
        }
        acc += l;
    }
    let k = lp.len();
    (lp[k - 1], (lp[k - 1] - lp[k.saturating_sub(2)]).normalized())
}

/// Where the plane through `pl` across the chain (normal `t`) meets the offset curve `run`
/// (running along `t`): a point of the run when one is within a twentieth of the width, else a
/// new vertex inserted into the run and into the face along that stretch (whose edges run
/// backwards along the run when `reversed`). None when the plane misses the run.
fn split_run(
    res: &mut PolyMesh,
    bowner: &mut HashMap<(usize, usize), usize>,
    run: &mut Vec<usize>,
    pl: Vec3,
    t: Vec3,
    amount: f64,
    reversed: bool,
) -> Option<usize> {
    let d: Vec<f64> = run.iter().map(|&v| (res.verts[v] - pl).dot(t)).collect();
    let i = (0..run.len().saturating_sub(1)).find(|&i| d[i] <= 0.0 && d[i + 1] > 0.0)?;
    let (u, v) = (run[i], run[i + 1]);
    let (pu, pv) = (res.verts[u], res.verts[v]);
    let q = pu + (pv - pu) * (-d[i] / (d[i + 1] - d[i]));
    if ((q - pl).len() - amount).abs() > 0.5 * amount {
        return None;
    }
    let snap = 0.2 * amount;
    if (q - pu).len() <= snap {
        return Some(u);
    }
    if (q - pv).len() <= snap {
        return Some(v);
    }
    let key = if reversed { (v, u) } else { (u, v) };
    let f = *bowner.get(&key)?;
    let k = res.faces[f].verts.len();
    let pos = (0..k).find(|&j| res.faces[f].verts[j] == key.0 && res.faces[f].verts[(j + 1) % k] == key.1)?;
    let qi = res.verts.len();
    res.verts.push(q);
    let face = &mut res.faces[f];
    face.verts.insert(pos + 1, qi);
    face.uvs.clear();
    bowner.remove(&key);
    bowner.insert((key.0, qi), f);
    bowner.insert((qi, key.1), f);
    run.insert(i + 1, qi);
    Some(qi)
}

/// Directed open edges of `m` as `next[u] = v`; Err when a vertex starts two.
fn boundary_next(m: &PolyMesh) -> Result<HashMap<usize, usize>, String> {
    let mut dirs: HashSet<(usize, usize)> = crate::hash::set_for(m.faces.len() * 4);
    for f in &m.faces {
        let k = f.verts.len();
        for i in 0..k {
            dirs.insert((f.verts[i], f.verts[(i + 1) % k]));
        }
    }
    let mut next = HashMap::default();
    for f in &m.faces {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if !dirs.contains(&(b, a)) && next.insert(a, b).is_some() {
                return Err("the offset curves touch each other".into());
            }
        }
    }
    Ok(next)
}

/// The fixed stations of a chain: indices into `pts` and the chain direction there, at the ends
/// of an open chain and at sharp turns (one at least, for a closed chain). The band adds more
/// stations between them, about `spacing` apart.
fn stations(pts: &[Vec3], closed: bool, spacing: f64) -> Vec<(usize, Vec3)> {
    let n = pts.len();
    let m = if closed { n } else { n - 1 };
    let mut arc = vec![0.0; n + 1];
    for i in 0..m {
        arc[i + 1] = arc[i] + (pts[(i + 1) % n] - pts[i]).len();
    }
    let total = arc[m];
    let at = |i: isize| -> usize { i.rem_euclid(n as isize) as usize };
    // Arc position of index i (unwrapped for closed chains).
    let pos = |i: isize| -> f64 {
        if closed {
            let w = i.div_euclid(n as isize) as f64;
            arc[at(i)] + w * total
        } else {
            arc[i.clamp(0, n as isize - 1) as usize]
        }
    };
    let half = 0.5 * spacing;
    // Points about half a spacing before and after i.
    let window = |i: usize| -> (usize, usize) {
        let s = pos(i as isize);
        let mut j = i as isize;
        while (closed || j > 0) && s - pos(j) < half && (i as isize - j) < n as isize {
            j -= 1;
        }
        let mut k = i as isize;
        while (closed || k < n as isize - 1) && pos(k) - s < half && (k - i as isize) < n as isize {
            k += 1;
        }
        (at(j), at(k))
    };
    let tangent = |i: usize| -> Vec3 {
        let (j, k) = window(i);
        let t = (pts[k] - pts[j]).normalized();
        if t.len_sq() > 0.5 {
            t
        } else {
            (pts[(i + 1) % n] - pts[(i + n - 1) % n]).normalized()
        }
    };
    // Sharp turns (local maxima of the turn over the window).
    let turn: Vec<f64> = (0..n)
        .map(|i| {
            if !closed && (i == 0 || i == n - 1) {
                return 0.0;
            }
            let (j, k) = window(i);
            let (d1, d2) = ((pts[i] - pts[j]).normalized(), (pts[k] - pts[i]).normalized());
            d1.dot(d2).clamp(-1.0, 1.0).facos()
        })
        .collect();
    let sharp = 25f64.to_radians();
    // The ends of an open chain first, then the sharpest turns, each at least a spacing (half a
    // spacing from an end) away from those already taken.
    let mut forced: Vec<usize> = if closed { Vec::new() } else { vec![0, n - 1] };
    let mut cand: Vec<usize> = (0..n).filter(|&i| turn[i] > sharp).collect();
    cand.sort_by(|&a, &b| turn[b].total_cmp(&turn[a]).then(a.cmp(&b)));
    for c in cand {
        let near = forced.iter().any(|&p| {
            let d = (arc[c] - arc[p]).abs();
            let d = if closed { d.fmin(total - d) } else { d };
            let end = !closed && (p == 0 || p == n - 1);
            d < if end { 0.5 * spacing } else { spacing }
        });
        if !near {
            forced.push(c);
        }
    }
    forced.sort_unstable();
    forced.dedup();
    if closed && forced.is_empty() {
        forced.push(0);
    }
    let out = forced;
    out.into_iter().map(|i| (i, tangent(i))).collect()
}

/// Faces between two polylines `u` and `v` running the same way (`u` on the left of the
/// direction, seen from outside): a quad when both are single steps, else a strip of triangles
/// that advances along the shorter diagonal.
fn zipper(verts: &[Vec3], u: &[usize], v: &[usize]) -> Vec<SmallVec<[usize; 4]>> {
    let mut out = Vec::new();
    if u.len() == 2 && v.len() == 2 {
        let q: SmallVec<[usize; 4]> = SmallVec::from_slice(&[u[0], v[0], v[1], u[1]]);
        if q[0] != q[1] && q[2] != q[3] {
            out.push(q);
            return out;
        }
    }
    // A flat strip whose sides are straight (a straight edge between flat faces, whose offset
    // curve picked up points where it crossed the face's tessellation) stays one face.
    if let Some(poly) = flat_strip(verts, u, v) {
        out.push(poly);
        return out;
    }
    let (mut i, mut j) = (0usize, 0usize);
    while i + 1 < u.len() || j + 1 < v.len() {
        let adv_u = if i + 1 == u.len() {
            false
        } else if j + 1 == v.len() {
            true
        } else {
            (verts[u[i + 1]] - verts[v[j]]).len_sq() <= (verts[u[i]] - verts[v[j + 1]]).len_sq()
        };
        let t: [usize; 3] = if adv_u { [u[i], v[j], u[i + 1]] } else { [u[i], v[j], v[j + 1]] };
        if adv_u {
            i += 1;
        } else {
            j += 1;
        }
        if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
            out.push(SmallVec::from_slice(&t));
        }
    }
    out
}
