//! Larger pieces for a small map. A hard-surface model unwraps into thousands of narrow strips, and
//! on a map of a few texels per decimetre the gaps between them would take most of the image.
//! Neighbouring pieces are therefore unfolded against each other like a paper model wherever that
//! costs less room than keeping them apart. Pieces stay rigid, so nothing is stretched.

use super::Island;
use crate::fmath::Fmath;
use crate::mesh::PolyMesh;
use crate::uv_unwrap::tris_overlap;
use std::collections::BTreeMap;

/// Free texels a packed piece needs across, beside its own size.
const GAP: f64 = 5.0;

/// A rigid motion in the plane: turn by (cos, sin), then shift.
#[derive(Clone, Copy)]
struct Motion([f64; 2], [f64; 2]);

impl Motion {
    fn at(&self, p: [f64; 2]) -> [f64; 2] {
        let [c, s] = self.0;
        [c * p[0] - s * p[1] + self.1[0], s * p[0] + c * p[1] + self.1[1]]
    }
}

/// The longest edge two islands share: its length, the two faces, and its corners in both.
type Hinge = (f64, usize, usize, [usize; 4]);

/// A piece on its way: its points in its own frame, the box around them, its triangles.
struct Piece {
    corners: Vec<(u32, u32, u32)>,
    pts: Vec<[f64; 2]>,
    lo: [f64; 2],
    hi: [f64; 2],
    tris: Vec<[[f64; 2]; 3]>,
}

fn bounds(pts: impl Iterator<Item = [f64; 2]>) -> ([f64; 2], [f64; 2]) {
    pts.fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), p| ([lo[0].fmin(p[0]), lo[1].fmin(p[1])], [hi[0].fmax(p[0]), hi[1].fmax(p[1])]))
}

/// Slightly smaller, so that neighbours only touching do not count as overlapping.
fn shrunk(t: [[f64; 2]; 3]) -> [[f64; 2]; 3] {
    let mid = [0, 1].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0);
    t.map(|q| [mid[0] + (q[0] - mid[0]) * 0.98, mid[1] + (q[1] - mid[1]) * 0.98])
}

fn overlap(a: &Piece, b: &[[[f64; 2]; 3]], lo: [f64; 2], hi: [f64; 2]) -> bool {
    let near: Vec<&[[f64; 2]; 3]> = a.tris.iter().filter(|t| { let (l, h) = bounds(t.iter().copied()); l[0] < hi[0] && h[0] > lo[0] && l[1] < hi[1] && h[1] > lo[1] }).collect();
    !near.is_empty()
        && b.iter().any(|q| {
            let (l, h) = bounds(q.iter().copied());
            near.iter().any(|t| {
                let (tl, th) = bounds(t.iter().copied());
                tl[0] < h[0] && th[0] > l[0] && tl[1] < h[1] && th[1] > l[1] && tris_overlap(t, q)
            })
        })
}

/// Join the islands of one mesh. `scale`: texels per unit they will have, `longest`: the largest
/// side a piece may get, in texels.
pub(super) fn join(m: &PolyMesh, islands: Vec<Island>, scale: f64, longest: f64) -> Vec<Island> {
    let cost = |lo: [f64; 2], hi: [f64; 2]| ((hi[0] - lo[0]) * scale + GAP) * ((hi[1] - lo[1]) * scale + GAP);
    // Per face: its island and where its corners start there.
    let mut home = vec![(u32::MAX, 0usize); m.faces.len()];
    let mut pieces: Vec<Option<Piece>> = Vec::with_capacity(islands.len());
    for (i, isl) in islands.into_iter().enumerate() {
        let mut tris = Vec::new();
        let mut mirrored = 0.0;
        for (n, &(_, f, c)) in isl.corners.iter().enumerate() {
            if c == 0 {
                home[f as usize] = (i as u32, n);
                for t in m.triangulate_face_corners(f as usize) {
                    let q = t.map(|c| isl.pts[n + c]);
                    mirrored += (q[1][0] - q[0][0]) * (q[2][1] - q[0][1]) - (q[2][0] - q[0][0]) * (q[1][1] - q[0][1]);
                    tris.push(shrunk(q));
                }
            }
        }
        if mirrored < 0.0 {
            // Seen from behind it cannot be unfolded against the others.
            isl.corners.iter().for_each(|c| home[c.1 as usize].0 = u32::MAX);
        }
        let (lo, hi) = bounds(isl.pts.iter().copied());
        pieces.push(Some(Piece { corners: isl.corners, pts: isl.pts, lo, hi, tris }));
    }
    let mut shared: BTreeMap<(u32, u32), Hinge> = BTreeMap::new();
    for (_, f, g, c) in crate::marks::edge_face_pairs(m) {
        let (a, b) = (home[f].0, home[g].0);
        if a == b || a == u32::MAX || b == u32::MAX {
            continue;
        }
        let len = (m.verts[m.faces[f].verts[c[1]]] - m.verts[m.faces[f].verts[c[0]]]).len();
        let (key, entry) = if a < b { ((a, b), (len, f, g, c)) } else { ((b, a), (len, g, f, [c[2], c[3], c[0], c[1]])) };
        let best = shared.entry(key).or_insert(entry);
        if len > best.0 {
            *best = entry;
        }
    }
    let mut edges: Vec<_> = shared.into_iter().collect();
    edges.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0).then(a.0.cmp(&b.0)));

    // Which piece an island went into, and how it moved on the way there.
    let mut into: Vec<(u32, Motion)> = (0..pieces.len() as u32).map(|i| (i, Motion([1.0, 0.0], [0.0; 2]))).collect();
    let start: Vec<Vec<[f64; 2]>> = pieces.iter().map(|p| p.as_ref().map_or(Vec::new(), |p| p.pts.clone())).collect();
    // A point of an island where it is now: through every piece it was joined to.
    fn now(into: &[(u32, Motion)], mut i: u32, mut p: [f64; 2]) -> (u32, [f64; 2]) {
        while into[i as usize].0 != i {
            let (next, m) = into[i as usize];
            p = m.at(p);
            i = next;
        }
        (i, p)
    }
    // Two rounds: a piece that was in the way may fit once its neighbours have grown.
    for _ in 0..2 {
        for (_, (len, f, g, c)) in &edges {
            let spot = |face: usize, corner: usize| { let (i, n) = home[face]; now(&into, i, start[i as usize][n + corner]) };
            let ((mut a, p0), (_, p1)) = (spot(*f, c[0]), spot(*f, c[1]));
            let ((mut b, q0), (_, q1)) = (spot(*g, c[2]), spot(*g, c[3]));
            if a == b {
                continue;
            }
            let (mut p, mut q) = ([p0, p1], [q0, q1]);
            let points = |i: u32| pieces[i as usize].as_ref().map_or(0, |x| x.pts.len());
            if points(b) > points(a) {
                (a, b, p, q) = (b, a, q, p);
            }
            let (Some(pa), Some(pb)) = (&pieces[a as usize], &pieces[b as usize]) else { continue };
            let (d, e) = ([p[1][0] - p[0][0], p[1][1] - p[0][1]], [q[1][0] - q[0][0], q[1][1] - q[0][1]]);
            let norm = d[0].fhypot(d[1]) * e[0].fhypot(e[1]);
            if norm < len * len * 1e-3 {
                continue;
            }
            let turn = [(d[0] * e[0] + d[1] * e[1]) / norm, (d[1] * e[0] - d[0] * e[1]) / norm];
            let mid = |s: [[f64; 2]; 2]| [(s[0][0] + s[1][0]) * 0.5, (s[0][1] + s[1][1]) * 0.5];
            let (at, from) = (mid(p), Motion(turn, [0.0; 2]).at(mid(q)));
            let mv = Motion(turn, [at[0] - from[0], at[1] - from[1]]);
            let (lo, hi) = bounds(pb.pts.iter().map(|p| mv.at(*p)));
            let (l, h) = ([pa.lo[0].fmin(lo[0]), pa.lo[1].fmin(lo[1])], [pa.hi[0].fmax(hi[0]), pa.hi[1].fmax(hi[1])]);
            if cost(l, h) >= cost(pa.lo, pa.hi) + cost(pb.lo, pb.hi) || (h[0] - l[0]).fmax(h[1] - l[1]) * scale > longest {
                continue;
            }
            let tris: Vec<[[f64; 2]; 3]> = pb.tris.iter().map(|t| t.map(|q| mv.at(q))).collect();
            if overlap(pa, &tris, lo, hi) {
                continue;
            }
            into[b as usize] = (a, mv);
            let gone = pieces[b as usize].take();
            if let (Some(pa), Some(pb)) = (pieces[a as usize].as_mut(), gone) {
                pa.corners.extend(pb.corners);
                pa.pts.extend(pb.pts.into_iter().map(|p| mv.at(p)));
                pa.tris.extend(tris);
                (pa.lo, pa.hi) = (l, h);
            }
        }
    }
    pieces.into_iter().flatten().map(|p| Island { corners: p.corners, pts: p.pts, size: [p.hi[0] - p.lo[0], p.hi[1] - p.lo[1]], low: p.lo }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_beam_unfolds_into_one_strip() {
        let m = crate::primitives::make_box(10.0, 0.3, 0.3, 1);
        let faces: Vec<usize> = (0..m.faces.len()).collect();
        let isl = super::super::unwrap_islands(&m, &faces, 0, 1.0).expect("islands");
        assert_eq!(isl.len(), 6);
        let area = |v: &[Island]| v.iter().map(|i| i.size[0] * i.size[1]).sum::<f64>();
        let before = area(&isl);
        let out = join(&m, isl, 20.0, 2000.0);
        assert!(out.len() <= 3, "{} pieces", out.len());
        assert!((area(&out) - before).abs() < before * 0.15, "{} -> {}", before, area(&out));
        assert_eq!(out.iter().map(|i| i.corners.len()).sum::<usize>(), 24);
        // Every side keeps its size: nothing is stretched.
        for i in &out {
            for (n, c) in i.corners.iter().enumerate().filter(|(_, c)| c.2 == 0) {
                let f = &m.faces[c.1 as usize];
                let real = (m.verts[f.verts[1]] - m.verts[f.verts[0]]).len();
                assert!(((i.pts[n + 1][0] - i.pts[n][0]).fhypot(i.pts[n + 1][1] - i.pts[n][1]) - real).abs() < 1e-6);
            }
        }
    }
}
