//! Restoring polygons after operations that triangulate their result (booleans, bisect, groove).
//!
//! The boolean kernels work on triangles, so every face of their result is a triangle, also the
//! faces the operation never touched. This module puts the polygons back:
//!
//! - Every output face carries its source: a face of one of the operands (or a virtual flat
//!   region such as a bisect cap).
//! - Connected faces with the same source, material and tags form a group. A group that covers
//!   its source face exactly (same corners, same area) becomes that face again, with the same
//!   vertex loop. Any other group is split into flat pieces, and each flat piece is merged into
//!   simple polygons with [`crate::knife::merge_into_polygons`] (one n-gon per piece; a piece
//!   with holes becomes the fewest simple polygons the greedy merge finds, never a fan).
//! - Points the kernel made twice (a hair apart) are welded first, flat triangles patching
//!   T-junctions are absorbed, and new points left in the middle of a straight edge between two
//!   faces are dissolved. Vertices of the operands never move and are never removed.
//! - The result must be the same solid: closed and oriented as before, same volume, no new
//!   self-intersection. A group whose merged polygons would cross another face keeps its
//!   triangles; if the result still fails, the input is returned unchanged.
//!
//! Lineage, tags, material and op id of a merged face come from the group's faces, so face
//! attribute layers (copied by source face) and position-based marks carry as before.

use crate::fmath::Fmath;
use crate::boolean::{check_self_intersections_near, OverlapCheck, SELF_INTERSECTION_BUDGET};
use crate::math::{Aabb, Vec3};
use crate::mesh::{Face, PolyMesh};
use smallvec::SmallVec;

/// Where an output face came from: face `face` of source mesh `src`. A source index past the end
/// of the source list names a virtual flat region (such as a bisect cap): its faces are merged
/// when flat but never restored verbatim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FaceSource {
    pub src: u32,
    pub face: u32,
}

/// What [`restore_polygons`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestoreStats {
    pub faces_before: usize,
    pub faces_after: usize,
    /// Source faces given back exactly (same corners).
    pub whole: usize,
    /// Flat pieces merged into polygons.
    pub merged: usize,
    /// Short edges welded (points the kernel made twice).
    pub welded: usize,
    /// New points dissolved from the middle of straight edges.
    pub dissolved: usize,
}

use crate::hash::{Build as FxBuild, HashMap as Map, HashSet as Set};

fn scale_of(m: &PolyMesh) -> f64 {
    let s = m.aabb().size();
    s.x.fmax(s.y).fmax(s.z).fmax(1e-300)
}

/// Grid lookup of the source vertices (a point is "original" when one lies within `tol`).
struct PointSet {
    cell: f64,
    tol: f64,
    grid: Map<(i64, i64, i64), SmallVec<[Vec3; 2]>>,
}

impl PointSet {
    fn new(srcs: &[&PolyMesh], tol: f64) -> Self {
        let cell = (tol * 64.0).fmax(1e-300);
        let mut grid: Map<(i64, i64, i64), SmallVec<[Vec3; 2]>> = Map::default();
        for m in srcs {
            for &p in &m.verts {
                if p.is_finite() {
                    grid.entry(Self::key(p, cell)).or_default().push(p);
                }
            }
        }
        Self { cell, tol, grid }
    }
    fn key(p: Vec3, cell: f64) -> (i64, i64, i64) {
        ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64)
    }
    fn contains(&self, p: Vec3) -> bool {
        let k = Self::key(p, self.cell);
        // Neighbour cells only on the sides the point is within `tol` of.
        let span = |x: f64, c: i64| -> (i64, i64) {
            let f = x / self.cell - c as f64;
            let t = self.tol / self.cell;
            (if f < t { -1 } else { 0 }, if f > 1.0 - t { 1 } else { 0 })
        };
        let ((x0, x1), (y0, y1), (z0, z1)) = (span(p.x, k.0), span(p.y, k.1), span(p.z, k.2));
        for dx in x0..=x1 {
            for dy in y0..=y1 {
                for dz in z0..=z1 {
                    if let Some(l) = self.grid.get(&(k.0 + dx, k.1 + dy, k.2 + dz)) {
                        if l.iter().any(|q| (*q - p).len_sq() <= self.tol * self.tol) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

/// Closed, oriented and manifold as a signature to compare before and after.
/// (closed, consistently wound, non-manifold edges, boundary edges, broken faces): from the
/// faces' directed edges; a broken face has fewer than three or repeated corners.
fn shape_sig(m: &PolyMesh) -> (bool, bool, usize, usize, usize) {
    let mut cnt: Map<(usize, usize), (u32, u32)> = Map::with_capacity_and_hasher(m.faces.len() * 3, FxBuild::default());
    let mut broken = 0;
    for f in &m.faces {
        let k = f.verts.len();
        if k < 3 || (0..k).any(|i| f.verts[i + 1..].contains(&f.verts[i])) {
            broken += 1;
        }
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            let e = cnt.entry((a.min(b), a.max(b))).or_default();
            if a < b {
                e.0 += 1;
            } else {
                e.1 += 1;
            }
        }
    }
    let (mut nm, mut bnd, mut wound) = (0, 0, true);
    for &(f, b) in cnt.values() {
        match f + b {
            1 => bnd += 1,
            2 => wound &= f == 1,
            _ => nm += 1,
        }
    }
    (bnd == 0 && nm == 0, wound, nm, bnd, broken)
}

/// Restore polygons on `out` (see the module notes). `prov[fi]` is the source of output face
/// `fi`; `srcs` are the source meshes in the frame of `out`. Returns `None` when there is nothing
/// to merge or when the merged mesh would not be the same solid (the caller keeps `out`).
pub fn restore_polygons(out: &PolyMesh, prov: &[Option<FaceSource>], srcs: &[&PolyMesh]) -> Option<(PolyMesh, RestoreStats)> {
    let nf = out.faces.len();
    if prov.len() != nf || nf < 2 {
        return None;
    }
    // Nothing to merge unless two faces share a source.
    {
        let mut seen: Set<FaceSource> = Set::with_capacity_and_hasher(nf, FxBuild::default());
        if prov.iter().flatten().all(|s| seen.insert(*s)) {
            return None;
        }
    }
    let sig0 = shape_sig(out);
    if !(sig0.0 && sig0.1 && sig0.2 == 0 && sig0.4 == 0) {
        return None; // only closed, oriented, manifold results are restored
    }
    let scale = scale_of(out);
    let tol = 1e-9 * scale;
    let vol0 = out.signed_volume();
    let real: Vec<&PolyMesh> = srcs.to_vec();
    let orig = PointSet::new(&real, tol);

    // Working copy: each face remembers its index in `out` (in its lineage) through the clean-up.
    let mut w = out.clone();
    for (i, f) in w.faces.iter_mut().enumerate() {
        f.lineage = i as u64;
    }
    let mut st = RestoreStats { faces_before: nf, ..Default::default() };
    let mut is_orig: Vec<bool> = w.verts.iter().map(|&p| orig.contains(p)).collect();
    if needs_weld(&w, 1e-7 * scale, 1e-9 * scale) {
        let mut c = w.clone();
        let welded = weld_short_edges(&mut c, 1e-7 * scale, &is_orig);
        let flat = absorb_flat_triangles(&mut c, 1e-9 * scale);
        if welded + flat > 0 {
            c.compact_unused_verts();
            let sig = shape_sig(&c);
            let vol_ok = (c.signed_volume() - vol0).abs() <= 1e-7 * vol0.abs().fmax(1e-300);
            if sig == sig0 && vol_ok {
                w = c;
                st.welded = welded;
                is_orig = w.verts.iter().map(|&p| orig.contains(p)).collect();
            }
        }
    }
    let src_of = |w: &PolyMesh, fi: usize| -> Option<FaceSource> { prov[w.faces[fi].lineage as usize] };

    // Groups: connected faces with one source, material and tags.
    let wn = w.faces.len();
    let mut edge_face: Map<(usize, usize), usize> = Map::with_capacity_and_hasher(wn * 3, FxBuild::default());
    for (fi, f) in w.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            edge_face.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
        }
    }
    let mut parent: Vec<usize> = (0..wn).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let same_class = |w: &PolyMesh, f: usize, g: usize| w.faces[f].mat_id == w.faces[g].mat_id && w.faces[f].tags == w.faces[g].tags;
    for fi in 0..wn {
        let Some(s) = src_of(&w, fi) else { continue };
        let f = &w.faces[fi];
        let k = f.verts.len();
        for i in 0..k {
            let (u, v) = (f.verts[i], f.verts[(i + 1) % k]);
            if let Some(&g) = edge_face.get(&(v, u)) {
                if g != fi && src_of(&w, g) == Some(s) && same_class(&w, fi, g) {
                    let (ra, rb) = (find(&mut parent, fi), find(&mut parent, g));
                    if ra != rb {
                        parent[ra.max(rb)] = ra.min(rb);
                    }
                }
            }
        }
    }
    let mut by_root: Vec<(usize, usize)> = (0..wn).filter(|&fi| src_of(&w, fi).is_some()).map(|fi| (find(&mut parent, fi), fi)).collect();
    by_root.sort_unstable();
    let mut groups: Vec<Vec<usize>> = by_root
        .chunk_by(|a, b| a.0 == b.0)
        .filter(|c| c.len() >= 2)
        .map(|c| c.iter().map(|x| x.1).collect())
        .collect();
    groups.sort_unstable_by_key(|g| g[0]);
    if groups.is_empty() {
        return None;
    }

    // Each group becomes one or more pieces: a whole source face, or flat pieces to merge.
    enum Piece {
        /// The source face's loop, and whether it is flat (then it covers exactly what its
        /// triangles covered and needs no crossing check).
        Whole(SmallVec<[usize; 4]>, bool),
        Flat(Vec<usize>),
    }
    let mut pieces: Vec<(usize, Piece)> = Vec::new(); // (group, piece)
    for (gi, g) in groups.iter().enumerate() {
        let s = src_of(&w, g[0]).unwrap_or(FaceSource { src: u32::MAX, face: 0 });
        if let Some(loop_) = whole_face(&w, g, s, &real, tol) {
            let flat = loop_is_flat(&w, &loop_, tol);
            pieces.push((gi, Piece::Whole(loop_, flat)));
            continue;
        }
        for p in flat_pieces(&w, g, tol) {
            if p.len() >= 2 {
                pieces.push((gi, Piece::Flat(p)));
            }
        }
    }
    if pieces.is_empty() {
        return None;
    }

    let mut enabled = vec![true; groups.len()];
    for _round in 0..12 {
        // Faces taken by an enabled piece.
        let mut taken = vec![usize::MAX; wn];
        for (pi, (gi, p)) in pieces.iter().enumerate() {
            if !enabled[*gi] {
                continue;
            }
            let faces: &[usize] = match p {
                Piece::Whole(..) => &groups[*gi],
                Piece::Flat(f) => f,
            };
            for &f in faces {
                taken[f] = pi;
            }
        }
        // Incidence counts: one per triangle for merged faces, one per face otherwise.
        let mut cnt = vec![0u32; w.verts.len()];
        let mut tris_of: Vec<Vec<[u32; 3]>> = vec![Vec::new(); wn];
        for fi in 0..wn {
            if taken[fi] == usize::MAX {
                for &v in &w.faces[fi].verts {
                    cnt[v] += 1;
                }
            } else {
                for t in w.triangulate_face(fi) {
                    if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                        for &v in &t {
                            cnt[v] += 1;
                        }
                        tris_of[fi].push(t.map(|v| v as u32));
                    }
                }
            }
        }
        let mut faces: Vec<Face> = Vec::with_capacity(wn);
        let mut owner: Vec<Option<usize>> = Vec::with_capacity(wn);
        // Faces whose surface is exactly as before (kept, or a flat source face given back).
        let mut same: Vec<bool> = Vec::with_capacity(wn);
        for (fi, &t) in taken.iter().enumerate().take(wn) {
            if t == usize::MAX {
                faces.push(w.faces[fi].clone());
                owner.push(None);
                same.push(true);
            }
        }
        let (mut whole, mut merged) = (0, 0);
        for (gi, p) in &pieces {
            if !enabled[*gi] {
                continue;
            }
            let rep_i = match p {
                Piece::Whole(..) => groups[*gi][0],
                Piece::Flat(f) => f[0],
            };
            let rep = &w.faces[rep_i];
            let mk = |verts: SmallVec<[usize; 4]>| {
                let mut f = Face::new(verts, rep.lineage, rep.op_id);
                f.tags = rep.tags.clone();
                f.mat_id = rep.mat_id;
                f
            };
            match p {
                Piece::Whole(l, flat) => {
                    faces.push(mk(l.clone()));
                    owner.push(Some(*gi));
                    same.push(*flat);
                    whole += 1;
                }
                Piece::Flat(fl) => {
                    let tris: Vec<[u32; 3]> = fl.iter().flat_map(|&f| tris_of[f].iter().copied()).collect();
                    let pp = piece_polygons(&w, &tris, w.face_normal(fl[0]), tol);
                    let polys = pp.unwrap_or_else(|| crate::knife::merge_into_polygons(&geometric_order(&w, &tris), &cnt));
                    for poly in polys {
                        faces.push(mk(poly.iter().map(|&v| v as usize).collect()));
                        owner.push(Some(*gi));
                        same.push(false);
                    }
                    merged += 1;
                }
            }
        }
        let lens: Vec<usize> = faces.iter().map(|f| f.verts.len()).collect();
        let dissolved = dissolve_new_collinear(&mut faces, &w.verts, &is_orig, tol);
        // Faces to check for crossings: the merged ones and any that lost a point.
        let focus: Vec<bool> = faces.iter().zip(&lens).zip(&same).map(|((f, &l), &k)| !k || f.verts.len() != l).collect();
        let w_faces = std::mem::take(&mut w.faces);
        let mut res = w.clone();
        w.faces = w_faces;
        res.faces = faces;
        res.compact_unused_verts();
        if res.faces.len() >= wn && st.welded == 0 {
            return None;
        }
        let sig = shape_sig(&res);
        let vol_ok = (res.signed_volume() - vol0).abs() <= 1e-7 * vol0.abs().fmax(1e-300);
        if sig != sig0 || !vol_ok {
            return None;
        }
        let (chk, at) = check_self_intersections_near(&res, &focus, SELF_INTERSECTION_BUDGET);
        match (chk, at) {
            (OverlapCheck::Clear, _) => {
                // Lineage back from the faces of `out`.
                for f in &mut res.faces {
                    f.lineage = out.faces[f.lineage as usize].lineage;
                }
                st.whole = whole;
                st.merged = merged;
                st.dissolved = dissolved;
                st.faces_after = res.faces.len();
                return Some((res, st));
            }
            (OverlapCheck::Overlap, Some(p)) => {
                let r = 1e-4 * scale;
                let mut hit = false;
                for (fi, gi) in owner.iter().enumerate() {
                    let Some(gi) = *gi else { continue };
                    let bb = res.faces[fi].verts.iter().fold(Aabb::empty(), |mut b, &v| {
                        b.include(res.verts[v]);
                        b
                    });
                    if enabled[gi] && bb.min.x - r <= p.x && p.x <= bb.max.x + r && bb.min.y - r <= p.y && p.y <= bb.max.y + r && bb.min.z - r <= p.z && p.z <= bb.max.z + r {
                        enabled[gi] = false;
                        hit = true;
                    }
                }
                if !hit {
                    return None;
                }
            }
            _ => return None,
        }
    }
    None
}

/// The polygons of one flat piece (triangles `tris`, normal `n`) from its boundary loops: one
/// polygon when the piece is a disc; with holes, the holes are chained to the outer loop and to
/// each other by straight cuts between corners (one more cut than holes), which splits the piece
/// into two simple polygons. `None` when the boundary is not a set of simple loops or no clean
/// cut is found (the caller then merges greedily).
fn piece_polygons(w: &PolyMesh, tris: &[[u32; 3]], n: Vec3, tol: f64) -> Option<Vec<Vec<u32>>> {
    let set: Set<(u32, u32)> = tris.iter().flat_map(|t| (0..3).map(move |k| (t[k], t[(k + 1) % 3]))).collect();
    let mut next: Map<u32, u32> = Map::default();
    for t in tris {
        for k in 0..3 {
            let (u, v) = (t[k], t[(k + 1) % 3]);
            if !set.contains(&(v, u)) && next.insert(u, v).is_some() {
                return None; // a pinch: two boundary edges leave one point
            }
        }
    }
    let mut starts: Vec<u32> = next.keys().copied().collect();
    starts.sort_unstable();
    let mut used: Set<u32> = Set::default();
    let mut loops: Vec<Vec<u32>> = Vec::new();
    for s in starts {
        if used.contains(&s) {
            continue;
        }
        let mut l = Vec::new();
        let mut x = s;
        loop {
            if !used.insert(x) {
                return None;
            }
            l.push(x);
            x = *next.get(&x)?;
            if x == s {
                break;
            }
        }
        if l.len() < 3 {
            return None;
        }
        loops.push(l);
    }
    // 2D frame with u x v = n, so the piece's own winding is counter-clockwise.
    let n = n.normalized();
    let a = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = a.cross(n).normalized();
    let v = n.cross(u);
    let p2 = |i: u32| -> [f64; 2] {
        let p = w.verts[i as usize];
        [p.dot(u), p.dot(v)]
    };
    let area = |l: &[u32]| -> f64 {
        let mut s = 0.0;
        for k in 0..l.len() {
            let (p, q) = (p2(l[k]), p2(l[(k + 1) % l.len()]));
            s += p[0] * q[1] - q[0] * p[1];
        }
        0.5 * s
    };
    let (mut outer, mut holes): (Vec<Vec<u32>>, Vec<Vec<u32>>) = (Vec::new(), Vec::new());
    for l in loops {
        if area(&l) > 0.0 {
            outer.push(l);
        } else {
            holes.push(l);
        }
    }
    if outer.len() != 1 {
        return None;
    }
    let outer = outer.pop()?;
    if holes.is_empty() {
        return Some(vec![outer]);
    }
    // Loops: 0 = outer, then the holes. Region on the left of every loop edge.
    let mut all = vec![outer];
    all.extend(holes);
    let mut edges: Vec<(u32, u32)> = Vec::new();
    for l in &all {
        for k in 0..l.len() {
            edges.push((l[k], l[(k + 1) % l.len()]));
        }
    }
    let prev_of: Map<u32, u32> = edges.iter().map(|&(a, b)| (b, a)).collect();
    let corner = |x: u32| -> bool {
        let (Some(&p), Some(&q)) = (prev_of.get(&x), next.get(&x)) else { return false };
        let (a, b, c) = (p2(p), p2(x), p2(q));
        let cr = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
        let l = ((c[0] - a[0]).powi(2) + (c[1] - a[1]).powi(2)).sqrt();
        cr.abs() > tol * l.fmax(1e-300)
    };
    let corners: Vec<Vec<u32>> = all.iter().map(|l| l.iter().copied().filter(|&x| corner(x)).collect()).collect();
    if corners.iter().any(|c| c.len() < 3) {
        return None;
    }
    // Inside the region at `p` (between its outgoing and incoming loop edges), heading to `q`.
    let in_wedge = |p: u32, q: u32| -> bool {
        let (Some(&a), Some(&b)) = (prev_of.get(&p), next.get(&p)) else { return false };
        let (pp, pa, pb, pq) = (p2(p), p2(a), p2(b), p2(q));
        let ang = |d: [f64; 2]| d[1].fatan2(d[0]);
        let base = ang([pb[0] - pp[0], pb[1] - pp[1]]);
        let rel = |d: [f64; 2]| (ang(d) - base).rem_euclid(std::f64::consts::TAU);
        let to_a = rel([pa[0] - pp[0], pa[1] - pp[1]]);
        let to_q = rel([pq[0] - pp[0], pq[1] - pp[1]]);
        to_q > 1e-9 && to_q < to_a - 1e-9
    };
    let rim = SegmentGrid::new(edges.iter().map(|&(x, y)| ((x, y), p2(x), p2(y))).collect());
    let crosses = |p: u32, q: u32, bridges: &[(u32, u32)]| -> bool {
        let (a, b) = (p2(p), p2(q));
        // Touching counts as crossing (a cut may not graze another point).
        let hits = |(x, y): (u32, u32), c: [f64; 2], d: [f64; 2]| {
            !(x == p || x == q || y == p || y == q) && !apart(a, b, c, d, rim.pad) && segments_touch(a, b, c, d)
        };
        rim.any_near(a, b, |&(id, c, d)| hits(id, c, d)) || bridges.iter().any(|&(x, y)| hits((x, y), p2(x), p2(y)))
    };
    // The cuts depend on distances only, never on vertex order: candidate cuts (corner to corner
    // between two loops) are taken in order of length, and cuts of equal length (within a tie
    // tolerance relative to the piece) are taken or left together. A group is taken when it joins
    // loops or makes a one-sided cut two-sided; when every loop is joined and no cut is one-sided
    // (each piece then has one boundary), groups not needed are removed again, longest first. A
    // symmetric piece therefore gets a symmetric set of cuts (a rectangular hole in a rectangle:
    // four corner cuts, a frame of four quads), and mirrored, rotated or renumbered input gets the
    // mirrored, rotated layout.
    let nl = all.len();
    let loop_of: Map<u32, usize> = all.iter().enumerate().flat_map(|(li, l)| l.iter().map(move |&x| (x, li))).collect();
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for &x in &all[0] {
        let p = p2(x);
        lo = [lo[0].fmin(p[0]), lo[1].fmin(p[1])];
        hi = [hi[0].fmax(p[0]), hi[1].fmax(p[1])];
    }
    // Equal lengths: within 1e-7 of the piece's size (and 100x the model's point tolerance), well
    // above the round-off of the kernel's crossing points, so mirror images tie in mm and in m.
    let tie = (1e-7 * (hi[0] - lo[0]).fhypot(hi[1] - lo[1])).fmax(100.0 * tol).fmax(1e-300);
    let flat: Vec<u32> = corners.iter().flatten().copied().collect();
    if flat.len() > MAX_CUT_CORNERS {
        return None;
    }
    // Candidates: from each corner to its nearest corners on other loops (all within a tie of the
    // `k_near`-th nearest), each pair once.
    let places: Vec<(u32, usize, [f64; 2])> = flat.iter().map(|&x| (x, loop_of[&x], p2(x))).collect();
    let candidates = |k_near: usize| -> Vec<(f64, u32, u32)> {
        let mut set: Vec<(f64, u32, u32)> = Vec::new();
        let mut ds: Vec<(f64, u32)> = Vec::with_capacity(places.len());
        for &(x, lx, p) in &places {
            ds.clear();
            ds.extend(places.iter().filter(|q| q.1 != lx).map(|&(y, _, q)| (((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt(), y)));
            if ds.is_empty() {
                continue;
            }
            let k = k_near.min(ds.len()) - 1;
            let lim = ds.select_nth_unstable_by(k, |a, b| a.0.total_cmp(&b.0)).1 .0 + tie;
            set.extend(ds.iter().filter(|e| e.0 <= lim).map(|&(d, y)| (d, x.min(y), x.max(y))));
        }
        set.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        set.dedup_by(|a, b| a.1 == b.1 && a.2 == b.2);
        set
    };
    let seg_cross = |c: (u32, u32), d: (u32, u32)| -> bool {
        if c.0 == d.0 || c.0 == d.1 || c.1 == d.0 || c.1 == d.1 {
            return false;
        }
        let (a, b, x, y) = (p2(c.0), p2(c.1), p2(d.0), p2(d.1));
        !apart(a, b, x, y, rim.pad) && segments_touch(a, b, x, y)
    };
    // Two cuts between the same two loops from one point would leave a face that passes through
    // that point twice (a hole hung from one rim corner by two cuts); such a cut is not taken.
    let pinches = |c: (u32, u32), d: (u32, u32)| -> bool {
        if c == d || !(c.0 == d.0 || c.0 == d.1 || c.1 == d.0 || c.1 == d.1) {
            return false;
        }
        let pair = |e: (u32, u32)| {
            let (a, b) = (loop_of[&e.0], loop_of[&e.1]);
            (a.min(b), a.max(b))
        };
        pair(c) == pair(d)
    };
    let status = |cuts: &[(u32, u32)]| -> (usize, usize) {
        let es: Vec<(usize, usize)> = cuts.iter().map(|c| (loop_of[&c.0], loop_of[&c.1])).collect();
        components_and_bridges(nl, &es)
    };
    let choose = |k_near: usize| -> Option<Vec<(u32, u32)>> {
        let cand = candidates(k_near);
        let mut groups: Vec<Vec<(u32, u32)>> = Vec::new();
        let mut cuts: Vec<(u32, u32)> = Vec::new();
        let mut st = (nl, 0usize);
        let mut i = 0;
        while i < cand.len() && st != (1, 0) {
            let d0 = cand[i].0;
            let mut j = i;
            while j < cand.len() && cand[j].0 - d0 <= tie {
                j += 1;
            }
            let valid: Vec<(u32, u32)> = cand[i..j]
                .iter()
                .map(|c| (c.1, c.2))
                .filter(|&(x, y)| in_wedge(x, y) && in_wedge(y, x) && !crosses(x, y, &cuts) && !cuts.iter().any(|&d| pinches((x, y), d)))
                .collect();
            i = j;
            // Cuts of one group that cross each other, or pinch, are all left out (taking one of
            // them would pick a side).
            let keep: Vec<(u32, u32)> =
                valid.iter().copied().filter(|&c| !valid.iter().any(|&d| d != c && (seg_cross(c, d) || pinches(c, d)))).collect();
            if keep.is_empty() {
                continue;
            }
            let mut trial = cuts.clone();
            trial.extend_from_slice(&keep);
            let st2 = status(&trial);
            if st2 < st {
                st = st2;
                cuts = trial;
                groups.push(keep);
            }
        }
        if st != (1, 0) {
            return None;
        }
        for gi in (0..groups.len()).rev() {
            let rest: Vec<(u32, u32)> = groups.iter().enumerate().filter(|&(k, _)| k != gi).flat_map(|(_, g)| g.iter().copied()).collect();
            if status(&rest) == (1, 0) {
                groups.remove(gi);
            }
        }
        Some(groups.into_iter().flatten().collect())
    };
    let bridges = choose(4).or_else(|| choose(usize::MAX))?;
    // Trace the faces of loops + cuts (each cut used both ways), keeping the region on the left.
    let mut out_edges: Map<u32, SmallVec<[u32; 4]>> = Map::default();
    for &(a, b) in &edges {
        out_edges.entry(a).or_default().push(b);
    }
    for &(a, b) in &bridges {
        out_edges.entry(a).or_default().push(b);
        out_edges.entry(b).or_default().push(a);
    }
    let mut seen: Set<(u32, u32)> = Set::default();
    let mut half: Vec<(u32, u32)> = edges.clone();
    for &(a, b) in &bridges {
        half.push((a, b));
        half.push((b, a));
    }
    let mut polys = Vec::new();
    for &(s0, s1) in &half {
        if seen.contains(&(s0, s1)) {
            continue;
        }
        let mut poly = Vec::new();
        let (mut a, mut b) = (s0, s1);
        loop {
            if !seen.insert((a, b)) {
                return None;
            }
            poly.push(a);
            let outs = out_edges.get(&b)?;
            let c = if outs.len() == 1 {
                outs[0]
            } else {
                // First outgoing edge clockwise from the way back (b -> a).
                let (pb, pa) = (p2(b), p2(a));
                let back = (pa[1] - pb[1]).fatan2(pa[0] - pb[0]);
                let mut best: Option<(f64, u32)> = None;
                for &c in outs.iter() {
                    if c == a {
                        continue;
                    }
                    let pc = p2(c);
                    let cw = (back - (pc[1] - pb[1]).fatan2(pc[0] - pb[0])).rem_euclid(std::f64::consts::TAU);
                    if best.is_none_or(|bst| cw < bst.0) {
                        best = Some((cw, c));
                    }
                }
                best?.1
            };
            a = b;
            b = c;
            if (a, b) == (s0, s1) {
                break;
            }
            if poly.len() > edges.len() + 2 * bridges.len() {
                return None;
            }
        }
        let distinct: Set<u32> = poly.iter().copied().collect();
        if distinct.len() != poly.len() || poly.len() < 3 || area(&poly) <= 0.0 {
            return None;
        }
        polys.push(poly);
    }
    Some(polys)
}

/// Whether the boxes around segments `a-b` and `c-d` are more than `pad` apart.
fn apart(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2], pad: f64) -> bool {
    (0..2).any(|k| a[k].fmax(b[k]) + pad < c[k].fmin(d[k]) || c[k].fmax(d[k]) + pad < a[k].fmin(b[k]))
}

/// A loop edge: its corners and their places in the plane.
type RimEdge = ((u32, u32), [f64; 2], [f64; 2]);

/// The loop edges of a piece in square cells, so that a cut is held against the edges around it
/// only.
struct SegmentGrid {
    edges: Vec<RimEdge>,
    cells: Vec<Vec<u32>>,
    lo: [f64; 2],
    /// Cells per unit of length, and cells along each side.
    per: f64,
    side: [usize; 2],
    /// Round-off allowance.
    pad: f64,
}

impl SegmentGrid {
    fn new(edges: Vec<RimEdge>) -> Self {
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in edges.iter().flat_map(|e| [e.1, e.2]) {
            for k in 0..2 {
                lo[k] = lo[k].fmin(p[k]);
                hi[k] = hi[k].fmax(p[k]);
            }
        }
        let size = (hi[0] - lo[0]).fmax(hi[1] - lo[1]).fmax(1e-300);
        let along = (edges.len() as f64).sqrt().ceil().clamp(1.0, 256.0);
        let per = along / size;
        let side = [0, 1].map(|k| ((hi[k] - lo[k]) * per).floor() as usize + 1);
        let mut g = Self { edges, cells: vec![Vec::new(); side[0] * side[1]], lo, per, side, pad: 1e-9 * size };
        for i in 0..g.edges.len() {
            let ([x0, y0], [x1, y1]) = g.span(g.edges[i].1, g.edges[i].2);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    g.cells[y * g.side[0] + x].push(i as u32);
                }
            }
        }
        g
    }

    /// First and last cell of the box around `a-b`, a little widened.
    fn span(&self, a: [f64; 2], b: [f64; 2]) -> ([usize; 2], [usize; 2]) {
        let at = |v: f64, k: usize| (((v - self.lo[k]) * self.per).fmax(0.0) as usize).min(self.side[k] - 1);
        ([0, 1].map(|k| at(a[k].fmin(b[k]) - self.pad, k)), [0, 1].map(|k| at(a[k].fmax(b[k]) + self.pad, k)))
    }

    fn any_near(&self, a: [f64; 2], b: [f64; 2], mut f: impl FnMut(&RimEdge) -> bool) -> bool {
        let ([x0, y0], [x1, y1]) = self.span(a, b);
        (y0..=y1).any(|y| (x0..=x1).any(|x| self.cells[y * self.side[0] + x].iter().any(|&i| f(&self.edges[i as usize]))))
    }
}

/// Whether segments `a-b` and `c-d` cross or touch. Segments on one line touch only where they
/// overlap (two cuts along one diagonal on either side of a hole do not).
fn segments_touch(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let orient = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (d1, d2) = (orient(a, b, c), orient(a, b, d));
    let (d3, d4) = (orient(c, d, a), orient(c, d, b));
    let lab = (b[0] - a[0]).fhypot(b[1] - a[1]);
    let lcd = (d[0] - c[0]).fhypot(d[1] - c[1]);
    let eps = 1e-12 * lab * lcd;
    if d1.abs() <= eps && d2.abs() <= eps {
        // On one line: overlap of the projections onto a-b.
        let dir = [(b[0] - a[0]) / lab.fmax(1e-300), (b[1] - a[1]) / lab.fmax(1e-300)];
        let t = |p: [f64; 2]| (p[0] - a[0]) * dir[0] + (p[1] - a[1]) * dir[1];
        let (tc, td) = (t(c), t(d));
        return tc.fmax(td) >= -1e-12 * lab && tc.fmin(td) <= lab * (1.0 + 1e-12);
    }
    d1 * d2 <= 0.0 && d3 * d4 <= 0.0
}

/// Above this many corners on the loops of one piece, cuts are not searched (the candidate search
/// is quadratic); the piece is merged greedily instead.
const MAX_CUT_CORNERS: usize = 6000;

/// Connected components and bridges (edges whose removal disconnects their component) of the
/// multigraph with `n` nodes and edges `es` (parallel edges are not bridges).
fn components_and_bridges(n: usize, es: &[(usize, usize)]) -> (usize, usize) {
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    for (i, &(a, b)) in es.iter().enumerate() {
        adj[a].push((b, i));
        adj[b].push((a, i));
    }
    let mut disc = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let (mut t, mut comps, mut bridges) = (0usize, 0usize, 0usize);
    for s in 0..n {
        if disc[s] != usize::MAX {
            continue;
        }
        comps += 1;
        disc[s] = t;
        low[s] = t;
        t += 1;
        // (node, edge it was reached by, next neighbour to visit)
        let mut st: Vec<(usize, usize, usize)> = vec![(s, usize::MAX, 0)];
        while let Some(&(v, pe, i)) = st.last() {
            if i < adj[v].len() {
                if let Some(top) = st.last_mut() {
                    top.2 += 1;
                }
                let (w, e) = adj[v][i];
                if e == pe {
                    continue;
                }
                if disc[w] == usize::MAX {
                    disc[w] = t;
                    low[w] = t;
                    t += 1;
                    st.push((w, e, 0));
                } else {
                    low[v] = low[v].min(disc[w]);
                }
            } else {
                st.pop();
                if let Some(&(u, _, _)) = st.last() {
                    low[u] = low[u].min(low[v]);
                    if low[v] > disc[u] {
                        bridges += 1;
                    }
                }
            }
        }
    }
    (comps, bridges)
}

/// The triangles of a piece in an order and rotation fixed by their positions (largest first,
/// then by centroid; each starting at its lowest corner by position), so the greedy merge does
/// not depend on the order or numbering of the kernel's output.
fn geometric_order(w: &PolyMesh, tris: &[[u32; 3]]) -> Vec<[u32; 3]> {
    let pos = |v: u32| w.verts[v as usize];
    let lex = |a: Vec3, b: Vec3| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)).then(a.z.total_cmp(&b.z));
    let mut keyed: Vec<(f64, Vec3, [u32; 3])> = tris
        .iter()
        .map(|t| {
            let k = (0..3).min_by(|&i, &j| lex(pos(t[i]), pos(t[j]))).unwrap_or(0);
            let r = [t[k], t[(k + 1) % 3], t[(k + 2) % 3]];
            let (a, b, c) = (pos(r[0]), pos(r[1]), pos(r[2]));
            ((b - a).cross(c - a).len(), (a + b + c) * (1.0 / 3.0), r)
        })
        .collect();
    keyed.sort_by(|x, y| y.0.total_cmp(&x.0).then(lex(x.1, y.1)));
    keyed.into_iter().map(|k| k.2).collect()
}

/// The group covers its source face exactly (the same corners, the same area): the source
/// face's vertex loop in output indices, turned to the group's orientation.
fn whole_face(w: &PolyMesh, g: &[usize], s: FaceSource, srcs: &[&PolyMesh], tol: f64) -> Option<SmallVec<[usize; 4]>> {
    let m = srcs.get(s.src as usize)?;
    let sf = m.faces.get(s.face as usize)?;
    let mut gverts: SmallVec<[usize; 8]> = SmallVec::new();
    for &f in g {
        for &v in &w.faces[f].verts {
            if !gverts.contains(&v) {
                gverts.push(v);
            }
        }
    }
    if gverts.len() != sf.verts.len() {
        return None;
    }
    let mut loop_: SmallVec<[usize; 4]> = SmallVec::new();
    for &sv in &sf.verts {
        let p = m.verts[sv];
        let hit = gverts.iter().copied().find(|&v| (w.verts[v] - p).len_sq() <= tol * tol)?;
        if loop_.contains(&hit) {
            return None;
        }
        loop_.push(hit);
    }
    // Same area and orientation decides the direction.
    let mut n = Vec3::ZERO;
    let mut area = 0.0;
    for &f in g {
        for [a, b, c] in w.triangulate_face(f) {
            let x = (w.verts[b] - w.verts[a]).cross(w.verts[c] - w.verts[a]);
            n += x;
            area += 0.5 * x.len();
        }
    }
    let mut sn = Vec3::ZERO;
    let mut sarea = 0.0;
    for [a, b, c] in m.triangulate_face(s.face as usize) {
        let x = (m.verts[b] - m.verts[a]).cross(m.verts[c] - m.verts[a]);
        sn += x;
        sarea += 0.5 * x.len();
    }
    if (area - sarea).abs() > 1e-7 * sarea.fmax(1e-300) {
        return None;
    }
    if n.dot(sn) < 0.0 {
        loop_.reverse();
    }
    Some(loop_)
}

/// Whether the corners `l` lie within `tol` of one plane.
fn loop_is_flat(w: &PolyMesh, l: &[usize], tol: f64) -> bool {
    let mut n = Vec3::ZERO;
    for i in 0..l.len() {
        let (a, b) = (w.verts[l[i]], w.verts[l[(i + 1) % l.len()]]);
        n += a.cross(b);
    }
    if l.len() == 3 {
        return true;
    }
    let len = n.len();
    if len <= 0.0 {
        return false;
    }
    let n = n * (1.0 / len);
    let p0 = w.verts[l[0]];
    l.iter().all(|&v| n.dot(w.verts[v] - p0).abs() <= tol)
}

/// Split a group into connected flat pieces: grow from the largest face over faces whose
/// corners all lie within `tol` of its plane.
fn flat_pieces(w: &PolyMesh, g: &[usize], tol: f64) -> Vec<Vec<usize>> {
    let inset: Set<usize> = g.iter().copied().collect();
    let mut edge_face: Map<(usize, usize), usize> = Map::with_capacity_and_hasher(g.len() * 3, FxBuild::default());
    for &f in g {
        let fv = &w.faces[f].verts;
        let k = fv.len();
        for i in 0..k {
            edge_face.insert((fv[i], fv[(i + 1) % k]), f);
        }
    }
    let mut order: Vec<(f64, usize)> = g.iter().map(|&f| (w.face_area(f), f)).collect();
    order.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut done: Set<usize> = Set::default();
    let mut out = Vec::new();
    for &(_, seed) in &order {
        if done.contains(&seed) {
            continue;
        }
        done.insert(seed);
        let n = w.face_normal(seed);
        if n.len_sq() < 0.5 {
            continue;
        }
        let p0 = w.verts[w.faces[seed].verts[0]];
        let on = |f: usize| w.faces[f].verts.iter().all(|&v| n.dot(w.verts[v] - p0).abs() <= tol);
        let mut piece = vec![seed];
        let mut stack = vec![seed];
        while let Some(f) = stack.pop() {
            let fv = &w.faces[f].verts;
            let k = fv.len();
            for i in 0..k {
                let Some(&h) = edge_face.get(&(fv[(i + 1) % k], fv[i])) else { continue };
                if inset.contains(&h) && !done.contains(&h) && on(h) && w.face_normal(h).dot(n) > 0.0 {
                    done.insert(h);
                    piece.push(h);
                    stack.push(h);
                }
            }
        }
        out.push(piece);
    }
    out
}

/// Collapse edges shorter than `eps`, one end onto the other, only where the surface stays
/// manifold (the link condition) and never moving an original vertex (`pinned`). Returns how
/// many edges went.
pub(crate) fn weld_short_edges(m: &mut PolyMesh, eps: f64, pinned: &[bool]) -> usize {
    let mut done = 0;
    for _round in 0..32 {
        let mut cands: Vec<(f64, usize, usize)> = Vec::new();
        for f in &m.faces {
            let n = f.verts.len();
            for i in 0..n {
                let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
                if a < b {
                    let l = (m.verts[a] - m.verts[b]).len();
                    if l < eps {
                        cands.push((l, a, b));
                    }
                }
            }
        }
        if cands.is_empty() {
            break;
        }
        cands.sort_by(|x, y| x.0.total_cmp(&y.0).then((x.1, x.2).cmp(&(y.1, y.2))));
        cands.dedup_by(|x, y| x.1 == y.1 && x.2 == y.2);
        let mut vf: Map<usize, SmallVec<[usize; 8]>> = Map::default();
        for (fi, f) in m.faces.iter().enumerate() {
            for &v in &f.verts {
                vf.entry(v).or_default().push(fi);
            }
        }
        let mut touched: Set<usize> = Set::default();
        let mut dead = vec![false; m.faces.len()];
        let mut any = false;
        for &(_, a, b) in &cands {
            let (pa, pb) = (pinned.get(a).copied().unwrap_or(false), pinned.get(b).copied().unwrap_or(false));
            if pa && pb {
                continue;
            }
            // Keep `keep`, remove `gone`.
            let (keep, gone) = if pb { (b, a) } else { (a, b) };
            let (Some(fk), Some(fg)) = (vf.get(&keep), vf.get(&gone)) else { continue };
            if fk.iter().chain(fg.iter()).any(|f| touched.contains(f)) {
                continue;
            }
            let nbr = |fs: &SmallVec<[usize; 8]>, me: usize| -> Set<usize> {
                let mut s = Set::default();
                for &f in fs {
                    let fv = &m.faces[f].verts;
                    let k = fv.len();
                    for i in 0..k {
                        if fv[i] == me {
                            s.insert(fv[(i + 1) % k]);
                            s.insert(fv[(i + k - 1) % k]);
                        }
                    }
                }
                s
            };
            let (nk, ng) = (nbr(fk, keep), nbr(fg, gone));
            // Faces holding both ends must be triangles with the two as neighbours.
            let shared: SmallVec<[usize; 4]> = fg.iter().copied().filter(|f| fk.contains(f)).collect();
            if shared.iter().any(|&f| m.faces[f].verts.len() != 3) {
                continue;
            }
            let apex: Set<usize> = shared.iter().flat_map(|&f| m.faces[f].verts.iter().copied()).filter(|&v| v != keep && v != gone).collect();
            let common: Set<usize> = nk.intersection(&ng).copied().collect();
            if common != apex || shared.len() != 2 {
                continue;
            }
            for &f in fk.iter().chain(fg.iter()) {
                touched.insert(f);
            }
            for &f in &shared {
                dead[f] = true;
            }
            for &f in fg {
                if dead[f] {
                    continue;
                }
                for v in m.faces[f].verts.iter_mut() {
                    if *v == gone {
                        *v = keep;
                    }
                }
                m.faces[f].uvs.clear();
            }
            done += 1;
            any = true;
        }
        if !any {
            break;
        }
        let mut i = 0;
        m.faces.retain(|_| {
            let k = !dead[i];
            i += 1;
            k
        });
    }
    done
}

/// Whether [`weld_short_edges`] or [`absorb_flat_triangles`] would find anything.
fn needs_weld(m: &PolyMesh, eps: f64, tol: f64) -> bool {
    m.faces.iter().enumerate().any(|(fi, f)| {
        let k = f.verts.len();
        (0..k).any(|i| (m.verts[f.verts[i]] - m.verts[f.verts[(i + 1) % k]]).len_sq() < eps * eps)
            || (k == 3 && flat_mid(m, fi, tol).is_some())
    })
}

/// Remove triangles whose three points lie on a line (within `tol`): the middle point goes into
/// the face across the long edge, which keeps the surface closed. Returns how many went.
pub(crate) fn absorb_flat_triangles(m: &mut PolyMesh, tol: f64) -> usize {
    let mut removed = 0;
    for _pass in 0..8 {
        let mut gone = vec![false; m.faces.len()];
        let mut edge_face: Map<(usize, usize), usize> = Map::default();
        let mut any_flat = false;
        for (fi, f) in m.faces.iter().enumerate() {
            if f.verts.len() == 3 && flat_mid(m, fi, tol).is_some() {
                any_flat = true;
            }
            for i in 0..f.verts.len() {
                edge_face.insert((f.verts[i], f.verts[(i + 1) % f.verts.len()]), fi);
            }
        }
        if !any_flat {
            break;
        }
        let mut changed = 0;
        for fi in 0..m.faces.len() {
            if gone[fi] || m.faces[fi].verts.len() != 3 {
                continue;
            }
            let Some(k) = flat_mid(m, fi, tol) else { continue };
            let v = [m.faces[fi].verts[0], m.faces[fi].verts[1], m.faces[fi].verts[2]];
            let (a, b, c) = (v[(k + 2) % 3], v[k], v[(k + 1) % 3]);
            // This face runs a -> b -> c; the face across the long edge runs c -> a.
            let Some(&g) = edge_face.get(&(c, a)) else { continue };
            if g == fi || gone[g] {
                continue;
            }
            let gv = &m.faces[g].verts;
            let Some(pos) = (0..gv.len()).find(|&i| gv[i] == c && gv[(i + 1) % gv.len()] == a) else { continue };
            if gv.contains(&b) {
                continue;
            }
            let mut nv = gv.clone();
            nv.insert(pos + 1, b);
            m.faces[g].verts = nv;
            m.faces[g].uvs.clear();
            gone[fi] = true;
            changed += 1;
            edge_face.remove(&(c, a));
            edge_face.insert((c, b), g);
            edge_face.insert((b, a), g);
        }
        if changed == 0 {
            break;
        }
        let mut i = 0;
        m.faces.retain(|_| {
            let keep = !gone[i];
            i += 1;
            keep
        });
        removed += changed;
    }
    removed
}

/// The corner of triangle `fi` that lies on the segment between the other two (within `tol`).
fn flat_mid(m: &PolyMesh, fi: usize, tol: f64) -> Option<usize> {
    let v = &m.faces[fi].verts;
    (0..3).find(|&k| {
        let (a, b, c) = (m.verts[v[(k + 2) % 3]], m.verts[v[k]], m.verts[v[(k + 1) % 3]]);
        let ac = c - a;
        let l2 = ac.len_sq();
        if l2 <= tol * tol {
            return false;
        }
        let t = (b - a).dot(ac) / l2;
        let h = (a + ac * t - b).len();
        t > 0.0 && t < 1.0 && h <= tol && h <= 1e-5 * l2.sqrt()
    })
}

/// Remove new points (not `orig`) that sit between two collinear edges and belong to exactly two
/// faces (which then share the longer edge instead). The shape does not change.
fn dissolve_new_collinear(faces: &mut [Face], verts: &[Vec3], orig: &[bool], tol: f64) -> usize {
    // Which faces hold each new point (removing other points does not change it).
    let mut occ: Map<usize, SmallVec<[usize; 4]>> = Map::default();
    for (fi, f) in faces.iter().enumerate() {
        for &v in &f.verts {
            if !orig.get(v).copied().unwrap_or(true) {
                occ.entry(v).or_default().push(fi);
            }
        }
    }
    let mut cand: Vec<(usize, usize, usize)> = occ.iter().filter(|(_, o)| o.len() == 2 && o[0] != o[1]).map(|(&v, o)| (v, o[0], o[1])).collect();
    cand.sort_unstable();
    let mut total = 0;
    for _pass in 0..4 {
        let mut removed = 0;
        for &(x, f1, f2) in &cand {
            let (Some(c1), Some(c2)) = (faces[f1].verts.iter().position(|&v| v == x), faces[f2].verts.iter().position(|&v| v == x)) else { continue };
            let (a1, b1) = (&faces[f1].verts, &faces[f2].verts);
            if a1.len() <= 3 || b1.len() <= 3 {
                continue;
            }
            let (n1, m1) = (a1.len(), b1.len());
            let (p, q) = (a1[(c1 + n1 - 1) % n1], a1[(c1 + 1) % n1]);
            let (p2, q2) = (b1[(c2 + m1 - 1) % m1], b1[(c2 + 1) % m1]);
            if !(p == q2 && q == p2) {
                continue;
            }
            let (pp, qq, xx) = (verts[p], verts[q], verts[x]);
            let pq = qq - pp;
            let l2 = pq.len_sq();
            if l2 <= 0.0 {
                continue;
            }
            let t = (xx - pp).dot(pq) / l2;
            let h2 = (xx - pp).cross(pq).len_sq() / l2;
            if !(0.0..=1.0).contains(&t) || h2 > tol * tol {
                continue;
            }
            faces[f1].verts.remove(c1);
            faces[f2].verts.remove(c2);
            faces[f1].uvs.clear();
            faces[f2].uvs.clear();
            removed += 1;
        }
        total += removed;
        if removed == 0 {
            break;
        }
    }
    total
}

// ---------------------------------------------------------------------------------------------
// Provenance through the boolean kernels
// ---------------------------------------------------------------------------------------------

thread_local! {
    static KEEP_TRIS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// While a guard is alive, booleans on this thread keep their triangles. For tools that run
/// several booleans in a row on their own intermediate shapes (fillet beads, then wedges) and
/// restore once at the end with [`restore_by_position`].
pub struct KeepTriangles(());

impl KeepTriangles {
    pub fn new() -> Self {
        KEEP_TRIS.with(|c| c.set(c.get() + 1));
        Self(())
    }
}

impl Default for KeepTriangles {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for KeepTriangles {
    fn drop(&mut self) {
        KEEP_TRIS.with(|c| c.set(c.get().saturating_sub(1)));
    }
}

/// Restore polygons on `out` against `orig` by position: each face lying on a face of `orig`
/// (within 1e-9 of the size, facing the same way) counts as coming from it; other faces (new
/// surfaces) stay as they are. Returns `out` unchanged when nothing can be merged.
pub fn restore_by_position(out: &PolyMesh, orig: &PolyMesh) -> PolyMesh {
    let tol = 1e-9 * scale_of(orig);
    let bvh = crate::bvh::TriBvh::build(orig);
    let mut prov: Vec<Option<FaceSource>> = vec![None; out.faces.len()];
    for (fi, s) in prov.iter_mut().enumerate() {
        let tris = out.triangulate_face(fi);
        let Some(&[a, b, c]) = tris.first() else { continue };
        let p = (out.verts[a] + out.verts[b] + out.verts[c]) * (1.0 / 3.0);
        let n = out.face_normal(fi);
        if let Some(h) = bvh.closest_point(p).filter(|h| h.dist <= tol && h.normal.dot(n) > 0.99) {
            *s = Some(FaceSource { src: 0, face: h.face_idx as u32 });
        }
    }
    match restore_polygons(out, &prov, &[orig]) {
        Some((m, _)) => m,
        None => out.clone(),
    }
}

/// Temporary source stamp in a face's lineage while a boolean runs:
/// `PROV_BIT | SRC_BIT | side | face` (with the attribute carry's provenance bit, so operations
/// that renew other lineage, such as `append_mesh`, keep it).
const SRC_BIT: u64 = 1 << 61;
const PROV_BIT: u64 = crate::attributes::PROV_BIT;
const SIDE_SHIFT: u32 = 40;
const FACE_MASK: u64 = (1 << SIDE_SHIFT) - 1;

/// Whether `lineage` is a source stamp of [`stamp_sources`] (a face of a boolean operand while
/// the boolean runs).
pub(crate) fn is_source_stamp(lineage: u64) -> bool {
    lineage & SRC_BIT != 0 && lineage & PROV_BIT != 0
}

/// A copy of `m` whose faces carry their own index (and `side`) as lineage, plus the old lineage.
pub(crate) fn stamp_sources(m: &PolyMesh, side: u32) -> (PolyMesh, Vec<u64>) {
    let mut c = m.clone();
    let mut old = Vec::with_capacity(c.faces.len());
    for (fi, f) in c.faces.iter_mut().enumerate() {
        old.push(f.lineage);
        f.lineage = PROV_BIT | SRC_BIT | (u64::from(side) << SIDE_SHIFT) | (fi as u64 & FACE_MASK);
    }
    (c, old)
}

/// Read the stamps of [`stamp_sources`] off `res` (restoring each face's lineage to its source
/// face's) and restore its polygons against `sides` (the unstamped operands, by side).
pub(crate) fn finish_sources(mut res: PolyMesh, sides: &[(&PolyMesh, &[u64])]) -> PolyMesh {
    let mut prov: Vec<Option<FaceSource>> = Vec::with_capacity(res.faces.len());
    for f in &mut res.faces {
        let l = f.lineage;
        let mut p = None;
        if l & SRC_BIT != 0 && l & PROV_BIT != 0 {
            let side = ((l & !(SRC_BIT | PROV_BIT)) >> SIDE_SHIFT) as usize;
            let face = (l & FACE_MASK) as usize;
            if let Some(&old) = sides.get(side).and_then(|s| s.1.get(face)) {
                f.lineage = old;
                p = Some(FaceSource { src: side as u32, face: face as u32 });
            }
        }
        prov.push(p);
    }
    let srcs: Vec<&PolyMesh> = sides.iter().map(|s| s.0).collect();
    if KEEP_TRIS.with(|c| c.get()) > 0 {
        return res;
    }
    match restore_polygons(&res, &prov, &srcs) {
        Some((m, _)) => m,
        None => res,
    }
}
