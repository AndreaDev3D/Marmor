//! Neighbouring UV islands made one before they are packed. An unwrap by angle cuts a round limb
//! into eight narrow strips, and each of them has a border of free pixels around it: on a tree or
//! an animal a third of the picture goes into borders. Here two neighbours become one island when
//! their common surface is smooth, opens without folds and hardly stretches.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::uv_unwrap::{unwrap_islands, UnwrapOptions};
use crate::PolyMesh;
use std::collections::{BTreeMap, BTreeSet};

/// A part with fewer islands loses little to borders and keeps its layout.
const MANY: usize = 48;
/// The least share of the smaller island's outline that must be common.
const COMMON: f64 = 0.18;
/// An edge sharper than this stays a cut: a baked normal map needs it there. Where the part is
/// shaded softly over sharper edges (a limb with six sides), up to `SOFT_DEG`.
const SHARP_DEG: f64 = 50.0;
const SOFT_DEG: f64 = 82.0;
/// No joined island gets more than this share of the whole surface: large ones pack badly.
const LARGEST: f64 = 0.14;
/// How much longer or shorter than the average a length may come out, and the share of the surface
/// that may lie outside of that.
const STRETCH: f64 = 1.55;
const UNEVEN: f64 = 0.1;
const ROUNDS: usize = 12;

type Uvs = Vec<Vec<[f32; 2]>>;
type Edge = (usize, usize);
/// Edges between two faces of one island that stay open: the long cut of a limb that was joined all
/// the way round.
type Cuts = BTreeSet<Edge>;

/// Join the islands (lists of faces) that open well together. The UVs of joined faces are new.
pub(crate) fn join(m: &mut PolyMesh, islands: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    if islands.len() < MANY {
        return islands;
    }
    let mut isl: Vec<Vec<usize>> = islands;
    let mut of = vec![usize::MAX; m.faces.len()];
    for (i, fs) in isl.iter().enumerate() {
        fs.iter().for_each(|&f| of[f] = i);
    }
    let limit = m.smooth_angle_deg.unwrap_or(0.0).clamp(SHARP_DEG, SOFT_DEG).to_radians().fcos();
    // Smooth edges between two chosen faces, in a fixed order: a sum of floats depends on it.
    let mut edges: Vec<(usize, usize, f64, bool, Edge)> = Vec::new();
    for (e, f, g, _) in crate::marks::edge_face_pairs(m) {
        if of[f] != usize::MAX && of[g] != usize::MAX {
            let long = (m.verts[e.0] - m.verts[e.1]).len();
            edges.push((f.min(g), f.max(g), long, m.face_normal(f).dot(m.face_normal(g)) >= limit, e));
        }
    }
    edges.sort_unstable_by(|a, b| (a.0, a.1, a.4).cmp(&(b.0, b.1, b.4)).then(a.2.total_cmp(&b.2)));
    tidy(m, &mut isl, &mut of, &edges);
    let area: Vec<f64> = (0..m.faces.len()).map(|f| if of[f] == usize::MAX { 0.0 } else { m.face_area(f) }).collect();
    let all: f64 = area.iter().sum();
    let mut refused: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut cuts = Cuts::new();
    for _ in 0..ROUNDS {
        let mut outline = vec![0.0; isl.len()];
        for (i, fs) in isl.iter().enumerate() {
            outline[i] = fs.iter().map(|&f| girth(m, f)).sum();
        }
        let mut common: BTreeMap<(usize, usize), (f64, f64)> = BTreeMap::new();
        for &(f, g, long, smooth, _) in &edges {
            let (a, b) = (of[f].min(of[g]), of[f].max(of[g]));
            if a == b {
                outline[a] -= 2.0 * long;
            } else {
                let c = common.entry((a, b)).or_default();
                *(if smooth { &mut c.0 } else { &mut c.1 }) += long;
            }
        }
        let size: Vec<f64> = isl.iter().map(|fs| fs.iter().map(|&f| area[f]).sum()).collect();
        let mut wanted: Vec<(f64, usize, usize)> = common
            .into_iter()
            .filter(|&((a, b), (smooth, hard))| !refused.contains(&(a, b)) && hard <= 0.1 * smooth && size[a] + size[b] <= LARGEST * all)
            .map(|((a, b), (smooth, _))| (smooth / outline[a].fmin(outline[b]).fmax(1e-300), a, b))
            .filter(|w| w.0 >= COMMON)
            .collect();
        // Those that have the most in common first, every island once a round.
        wanted.sort_unstable_by(|x, y| y.0.total_cmp(&x.0).then((x.1, x.2).cmp(&(y.1, y.2))));
        let mut busy = vec![false; isl.len()];
        wanted.retain(|&(_, a, b)| !busy[a] && !busy[b] && { (busy[a], busy[b]) = (true, true); true });
        if wanted.is_empty() {
            break;
        }
        // The edges between the two of each pair.
        let mut seam: BTreeMap<(usize, usize), Vec<Edge>> = wanted.iter().map(|w| ((w.1, w.2), Vec::new())).collect();
        for &(f, g, _, _, e) in &edges {
            if let Some(v) = seam.get_mut(&(of[f].min(of[g]), of[f].max(of[g]))) {
                v.push(e);
            }
        }
        let made: Vec<Option<(Uvs, Cuts)>> = {
            let (m, isl, wanted, seam, cuts) = (&*m, &isl, &wanted, &seam, &cuts);
            crate::par::runs(wanted.len(), 1, |r| {
                r.map(|k| {
                    let (_, a, b) = wanted[k];
                    let faces = both(&isl[a], &isl[b]);
                    // Sewn along all they have in common, or along one line when that closes a ring.
                    open(m, &faces, cuts, &Cuts::new()).map(|u| (u, Cuts::new())).or_else(|| {
                        let rest = all_but_the_longest(m, seam.get(&(a, b))?)?;
                        open(m, &faces, cuts, &rest).map(|u| (u, rest))
                    })
                })
                .collect::<Vec<_>>()
            })
            .into_iter()
            .flatten()
            .collect()
        };
        for (&(_, a, b), made) in wanted.iter().zip(made) {
            let Some((uvs, new)) = made else {
                refused.insert((a, b));
                continue;
            };
            cuts.extend(new);
            let faces = both(&isl[a], &isl[b]);
            for (&f, uv) in faces.iter().zip(uvs) {
                m.faces[f].uvs = uv;
                of[f] = a;
            }
            isl[a] = faces;
            isl[b].clear();
            // The new island is another one: ask its neighbours again.
            refused.retain(|&(x, y)| x != a && y != a && x != b && y != b);
        }
    }
    isl.retain(|i| !i.is_empty());
    isl
}

/// Straighten the borders between islands: a face that has more of its outline in common with
/// another island than with its own goes over. Teeth along a border keep neighbours at a distance
/// in the picture. Changed islands are laid out anew.
fn tidy(m: &mut PolyMesh, isl: &mut Vec<Vec<usize>>, of: &mut [usize], edges: &[(usize, usize, f64, bool, Edge)]) {
    let mut near: BTreeMap<usize, Vec<(usize, f64)>> = BTreeMap::new();
    for &(f, g, long, smooth, _) in edges {
        if smooth {
            near.entry(f).or_default().push((g, long));
            near.entry(g).or_default().push((f, long));
        }
    }
    let old = of.to_vec();
    let mut left: Vec<usize> = isl.iter().map(Vec::len).collect();
    for _ in 0..8 {
        let mut moved = 0;
        for (&f, list) in &near {
            let own = of[f];
            let mut with: BTreeMap<usize, f64> = BTreeMap::new();
            list.iter().for_each(|&(g, long)| *with.entry(of[g]).or_default() += long);
            let kept = with.remove(&own).unwrap_or(0.0);
            let Some((to, most)) = with.into_iter().fold(None, |a: Option<(usize, f64)>, b| if a.is_none_or(|a| b.1 > a.1) { Some(b) } else { a }) else { continue };
            // The larger island grows; two small ones must not swap faces for ever.
            if most > 1.15 * kept && (left[to], to) > (left[own], own) || most > 1.6 * kept {
                of[f] = to;
                left[own] -= 1;
                left[to] += 1;
                moved += 1;
            }
        }
        if moved == 0 {
            break;
        }
    }
    let mut new: Vec<Vec<usize>> = vec![Vec::new(); isl.len()];
    let mut touched = vec![false; isl.len()];
    for f in 0..of.len() {
        if of[f] != usize::MAX {
            new[of[f]].push(f);
            if of[f] != old[f] {
                (touched[of[f]], touched[old[f]]) = (true, true);
            }
        }
    }
    let made: Vec<Option<Uvs>> = {
        let (m, new, touched) = (&*m, &new, &touched);
        crate::par::runs(new.len(), 4, |r| r.map(|k| if touched[k] && !new[k].is_empty() { Some(open(m, &new[k], &Cuts::new(), &Cuts::new()).unwrap_or_else(|| flat(m, &new[k]))) } else { None }).collect::<Vec<_>>()).into_iter().flatten().collect()
    };
    for (fs, uvs) in new.iter().zip(made) {
        for (&f, uv) in fs.iter().zip(uvs.into_iter().flatten()) {
            m.faces[f].uvs = uv;
        }
    }
    *isl = new;
}

/// The faces seen from their mean direction.
fn flat(m: &PolyMesh, faces: &[usize]) -> Uvs {
    let n = faces.iter().fold(Vec3::ZERO, |s, &f| s + m.face_normal(f) * m.face_area(f)).normalized();
    let side = if n.x.abs() < 0.8 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) };
    let u = side.cross(n).normalized();
    let v = n.cross(u);
    faces.iter().map(|&f| m.faces[f].verts.iter().map(|&p| [m.verts[p].dot(u) as f32, m.verts[p].dot(v) as f32]).collect()).collect()
}

fn both(a: &[usize], b: &[usize]) -> Vec<usize> {
    let mut v = [a, b].concat();
    v.sort_unstable();
    v
}

fn girth(m: &PolyMesh, f: usize) -> f64 {
    let v = &m.faces[f].verts;
    (0..v.len()).map(|i| (m.verts[v[i]] - m.verts[v[(i + 1) % v.len()]]).len()).sum()
}

fn root(up: &BTreeMap<usize, usize>, mut v: usize) -> usize {
    while let Some(&u) = up.get(&v) {
        if u == v {
            break;
        }
        v = u;
    }
    v
}

fn one(up: &mut BTreeMap<usize, usize>, a: usize, b: usize) {
    let (a, b) = (root(up, a), root(up, b));
    up.insert(a.max(b), a.min(b));
}

/// The edges that do not belong to the longest unbroken line of `seam`; `None` when there is one only.
fn all_but_the_longest(m: &PolyMesh, seam: &[Edge]) -> Option<Cuts> {
    let mut up = BTreeMap::new();
    seam.iter().for_each(|&(a, b)| one(&mut up, a, b));
    let mut long: BTreeMap<usize, f64> = BTreeMap::new();
    for &(a, b) in seam {
        *long.entry(root(&up, a)).or_default() += (m.verts[a] - m.verts[b]).len();
    }
    let most = long.iter().fold((0, 0.0), |x, (&k, &l)| if l > x.1 { (k, l) } else { x }).0;
    (long.len() > 1).then(|| seam.iter().copied().filter(|e| root(&up, e.0) != most).collect())
}

/// The faces laid out as one piece, or `None` when that does not go well. Edges in `cuts` and
/// `more` stay open.
fn open(m: &PolyMesh, faces: &[usize], cuts: &Cuts, more: &Cuts) -> Option<Uvs> {
    // Corners that are one vertex of the sheet: those that a sewn edge joins.
    let mut first = Vec::with_capacity(faces.len());
    let mut corners = 0;
    for &f in faces {
        first.push(corners);
        corners += m.faces[f].verts.len();
    }
    let mut up = BTreeMap::new();
    let mut sides: BTreeMap<Edge, Vec<(usize, usize)>> = BTreeMap::new();
    for (k, &f) in faces.iter().enumerate() {
        let v = &m.faces[f].verts;
        for i in 0..v.len() {
            let j = (i + 1) % v.len();
            let (x, y) = (first[k] + i, first[k] + j);
            sides.entry((v[i].min(v[j]), v[i].max(v[j]))).or_default().push(if v[i] < v[j] { (x, y) } else { (y, x) });
        }
    }
    let mut edges = 0;
    for (e, s) in &sides {
        match s[..] {
            [_] => edges += 1,
            [p, q] if !cuts.contains(e) && !more.contains(e) => {
                edges += 1;
                one(&mut up, p.0, q.0);
                one(&mut up, p.1, q.1);
            }
            [_, _] => edges += 2,
            _ => return None,
        }
    }
    let mut part = PolyMesh::new();
    let mut new: BTreeMap<usize, usize> = BTreeMap::new();
    for (k, &f) in faces.iter().enumerate() {
        let v: Vec<usize> = m.faces[f].verts.iter().enumerate().map(|(i, &v)| *new.entry(root(&up, first[k] + i)).or_insert_with(|| part.add_vert(m.verts[v]))).collect();
        part.add_face(v, 0, None);
    }
    // One sheet without holes.
    if part.verts.len() + part.faces.len() != edges + 1 {
        return None;
    }
    unwrap_islands(&mut part, &UnwrapOptions::default()).ok()?;
    let every: Vec<usize> = (0..part.faces.len()).collect();
    (even(&part) && crate::marks::uv_islands(&part).len() == 1 && crate::bake::folds(&part, &every).is_empty()).then(|| part.faces.into_iter().map(|f| f.uvs).collect())
}

/// Do lengths in all directions come out about alike, a few small faces aside?
fn even(m: &PolyMesh) -> bool {
    let mut tris: Vec<(f64, f64, f64)> = Vec::new();
    for f in 0..m.faces.len() {
        if m.faces[f].uvs.len() != m.faces[f].verts.len() {
            return false;
        }
        for t in m.triangulate_face_corners(f) {
            let p: [Vec3; 3] = t.map(|c| m.verts[m.faces[f].verts[c]]);
            let q = t.map(|c| m.faces[f].uvs[c].map(f64::from));
            let (a, b) = (p[1] - p[0], p[2] - p[0]);
            let base = a.len();
            let real = 0.5 * a.cross(b).len();
            if base <= 0.0 || real <= 1e-14 * base * base {
                continue;
            }
            // The triangle in its own plane, and what the layout makes of its two directions.
            let (bx, by) = (a.dot(b) / base, 2.0 * real / base);
            let (u, v) = ([q[1][0] - q[0][0], q[1][1] - q[0][1]], [q[2][0] - q[0][0], q[2][1] - q[0][1]]);
            let x = [u[0] / base, u[1] / base];
            let y = [(v[0] - x[0] * bx) / by, (v[1] - x[1] * bx) / by];
            let sum = x[0] * x[0] + x[1] * x[1] + y[0] * y[0] + y[1] * y[1];
            let det = x[0] * y[1] - x[1] * y[0];
            let root = (sum * sum - 4.0 * det * det).fmax(0.0).sqrt();
            tris.push((real, ((sum + root) * 0.5).sqrt(), ((sum - root) * 0.5).fmax(0.0).sqrt() * det.signum()));
        }
    }
    let real: f64 = tris.iter().map(|t| t.0).sum();
    let flat: f64 = tris.iter().map(|t| t.0 * t.1 * t.2.abs()).sum();
    let mean = (flat / real.fmax(1e-300)).sqrt();
    let way = if tris.iter().map(|t| t.0 * t.2.signum()).sum::<f64>() < 0.0 { -1.0 } else { 1.0 };
    let bad: f64 = tris.iter().filter(|t| t.1 > STRETCH * mean || t.2 * way < mean / STRETCH).map(|t| t.0).sum();
    mean > 0.0 && bad <= UNEVEN * real
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bent limb of `n` rings with 16 sides.
    fn limb(n: usize) -> PolyMesh {
        let mut m = PolyMesh::new();
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let (r, mid) = (0.5 - 0.25 * t, Vec3::new(2.0 * (t * 2.0).fsin(), 0.0, 9.0 * t));
            for k in 0..16 {
                let (s, c) = (k as f64 / 16.0 * std::f64::consts::TAU).fsin_cos();
                m.add_vert(mid + Vec3::new(r * c, r * s, 0.0));
            }
        }
        for i in 0..n {
            for k in 0..16 {
                let j = (k + 1) % 16;
                m.add_face(vec![i * 16 + k, i * 16 + j, i * 16 + 16 + j, i * 16 + 16 + k], 0, None);
            }
        }
        m
    }

    /// Strips of two sides and ten rings, as an unwrap by angle leaves them.
    fn strips(m: &PolyMesh) -> Vec<Vec<usize>> {
        let mut out: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
        (0..m.faces.len()).for_each(|f| out.entry((f / 160, f % 16 / 2)).or_default().push(f));
        out.into_values().collect()
    }

    #[test]
    fn the_strips_of_a_limb_become_few_even_pieces() {
        let mut m = limb(100);
        let before = strips(&m);
        let made = join(&mut m, before.clone());
        assert_eq!(before.len(), 80);
        // Whole rings: ten sheets with one long cut each, about.
        assert!(made.len() <= 14, "{} pieces", made.len());
        let mut all: Vec<usize> = made.concat();
        all.sort_unstable();
        assert_eq!(all, (0..m.faces.len()).collect::<Vec<_>>());
        for i in made.iter().filter(|i| i.len() > 20) {
            assert!(crate::bake::folds(&m, i).is_empty());
        }
    }

    #[test]
    fn few_pieces_stay_as_they_are() {
        let mut m = limb(20);
        let before = strips(&m);
        assert_eq!(join(&mut m, before.clone()), before);
        assert!(m.faces.iter().all(|f| f.uvs.is_empty()));
    }

    #[test]
    fn a_softly_shaded_limb_of_six_sides_opens_whole() {
        let mut m = PolyMesh::new();
        for i in 0..=90 {
            for k in 0..6 {
                let (s, c) = (k as f64 / 6.0 * std::f64::consts::TAU).fsin_cos();
                m.add_vert(Vec3::new(0.5 * c, 0.5 * s, i as f64 * 0.3));
            }
        }
        for i in 0..90 {
            for k in 0..6 {
                let j = (k + 1) % 6;
                m.add_face(vec![i * 6 + k, i * 6 + j, i * 6 + 6 + j, i * 6 + 6 + k], 0, None);
            }
        }
        // Ten rings by one side: 54 strips.
        let before: Vec<Vec<usize>> = (0..54).map(|n| (0..10).map(|i| (n / 6 * 10 + i) * 6 + n % 6).collect()).collect();
        let hard = join(&mut m, before.clone()).len();
        m.smooth_angle_deg = Some(80.0);
        let soft = join(&mut m, before).len();
        assert!(hard >= 27 && soft <= 12, "{hard} {soft}");
    }

    #[test]
    fn a_sharp_edge_stays_a_cut() {
        // 40 roofs of two slopes each, every slope an island.
        let mut m = PolyMesh::new();
        let mut before = Vec::new();
        for i in 0..40 {
            let x = i as f64 * 3.0;
            let v: Vec<usize> = [(0.0, 0.0, 0.0), (0.0, 1.0, 0.0), (1.0, 0.0, 1.0), (1.0, 1.0, 1.0), (2.0, 0.0, 0.0), (2.0, 1.0, 0.0)].iter().map(|p| m.add_vert(Vec3::new(x + p.0, p.1, p.2))).collect();
            for f in [vec![v[0], v[2], v[3], v[1]], vec![v[2], v[4], v[5], v[3]]] {
                before.push(vec![m.faces.len()]);
                m.add_face(f, 0, None);
            }
        }
        assert_eq!(join(&mut m, before.clone()), before);
    }
}
