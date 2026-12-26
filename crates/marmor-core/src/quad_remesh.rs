//! Feature-aware remeshing (parity backlog G7 quad remesh, and the local refinement behind
//! sculpt's dynamic topology).
//!
//! [`TriRemesher`] is an isotropic triangle remesher in the style of Botsch and Kobbelt (2004):
//! split long edges, collapse short ones, flip edges toward valence 6, relax tangentially and
//! project back onto the reference surface. Feature edges (sharper than an angle, and open
//! boundaries) are never flipped or collapsed across; vertices on them slide along the feature
//! lines and feature corners stay put.
//!
//! [`quad_remesh`] (Blender's QuadriFlow counterpart) splits the part into smooth regions between
//! its feature lines and lays each out on its own:
//!
//! - regions wide enough for a lattice cell get the cross field's lattice ([`crate::quad_field`]):
//!   the cross is pinned along the feature lines, which slide along themselves so the lattice sets
//!   their spacing where two lattice regions meet;
//! - narrow regions (a hole's wall, a gear's flank, a plate's side) get a structured grid when they
//!   are a strip between four corners or a ring between two loops; the feature lines around them
//!   are resampled evenly at the lattice spacing and kept as lattice points;
//! - anything else gets isotropic triangles paired into quads (best right-angled pairs first).
//!
//! A local search then merges neighbouring coarse faces and cuts them again into quads where that
//! removes irregular vertices, every face is split once (a quad into four, a leftover triangle
//! into three: an all-quad mesh), and the result is relaxed on the reference surface. A region
//! whose layout folds or strays from the input falls back to pairing on its own, and the whole
//! part falls back to the plain triangle pairing (computed first) when that has fewer irregular
//! vertices. The note says which layout each part got.

use crate::fmath::Fmath;
use crate::bvh::TriBvh;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::hash::{HashMap, HashSet};

type Edge = (usize, usize);

fn ek(a: usize, b: usize) -> Edge {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

/// The surface the remeshed vertices are projected onto, with its feature lines.
pub struct Reference {
    pub(crate) bvh: TriBvh,
    /// Feature segments of the reference (sharp edges and open boundaries).
    segs: Vec<(Vec3, Vec3)>,
    /// Feature corners (points where the number of feature edges is not 2).
    corners: Vec<Vec3>,
    cell: f64,
    grid: HashMap<(i64, i64, i64), Vec<usize>>,
}

impl Reference {
    pub fn new(mesh: &PolyMesh, sharp_deg: Option<f64>, keep_boundary: bool) -> Self {
        let bvh = TriBvh::build(mesh);
        let feats = feature_edges(mesh, sharp_deg, keep_boundary);
        let corner = feature_corners(&mesh.verts, &feats, sharp_deg);
        let mut corners: Vec<Vec3> = (0..mesh.verts.len()).filter(|&v| corner[v]).map(|v| mesh.verts[v]).collect();
        corners.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)).then(a.z.total_cmp(&b.z)));
        let segs: Vec<(Vec3, Vec3)> = feats.iter().map(|&(a, b)| (mesh.verts[a], mesh.verts[b])).collect();
        let diag = mesh.aabb().size().len().fmax(1e-9);
        let cell = diag / 32.0;
        let mut r = Self { bvh, segs, corners, cell, grid: HashMap::default() };
        r.index();
        r
    }

    fn key(&self, p: Vec3) -> (i64, i64, i64) {
        ((p.x / self.cell).floor() as i64, (p.y / self.cell).floor() as i64, (p.z / self.cell).floor() as i64)
    }

    fn index(&mut self) {
        let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::default();
        for (i, &(a, b)) in self.segs.iter().enumerate() {
            let (lo, hi) = (self.key(a.min(b)), self.key(a.max(b)));
            for x in lo.0..=hi.0 {
                for y in lo.1..=hi.1 {
                    for z in lo.2..=hi.2 {
                        grid.entry((x, y, z)).or_default().push(i);
                    }
                }
            }
        }
        self.grid = grid;
    }

    /// Closest point on the reference surface.
    pub fn project(&self, p: Vec3) -> Vec3 {
        self.bvh.closest_point(p).map(|h| h.point).unwrap_or(p)
    }

    /// Closest point on the reference surface whose face faces about the same way as `n`
    /// (within 60 degrees); `None` when the nearest surface is another side of the part.
    pub fn project_along(&self, p: Vec3, n: Vec3) -> Option<Vec3> {
        let h = self.bvh.closest_point(p)?;
        (h.normal.normalized().dot(n) >= 0.5).then_some(h.point)
    }

    /// Unsigned distance to the reference surface.
    pub fn distance(&self, p: Vec3) -> f64 {
        self.bvh.closest_point(p).map(|h| h.dist).unwrap_or(f64::INFINITY)
    }

    /// Closest point on the feature lines (searching outward over the segment grid).
    pub fn project_feature(&self, p: Vec3) -> Option<Vec3> {
        self.project_feature_along(p, None)
    }

    /// [`Self::project_feature`] onto segments within 30 degrees of `dir` only (when given): a
    /// vertex sliding along its own feature line does not jump onto a crossing one.
    pub fn project_feature_along(&self, p: Vec3, dir: Option<Vec3>) -> Option<Vec3> {
        let cos = 30f64.to_radians().fcos();
        let along = |a: Vec3, b: Vec3| dir.is_none_or(|d| (b - a).normalized().dot(d).abs() >= cos);
        if self.segs.is_empty() {
            return None;
        }
        let k = self.key(p);
        let mut best: Option<(f64, Vec3)> = None;
        for ring in 0..64i64 {
            for x in k.0 - ring..=k.0 + ring {
                for y in k.1 - ring..=k.1 + ring {
                    for z in k.2 - ring..=k.2 + ring {
                        if (x - k.0).abs().max((y - k.1).abs()).max((z - k.2).abs()) != ring {
                            continue;
                        }
                        if let Some(list) = self.grid.get(&(x, y, z)) {
                            for &i in list {
                                let (a, b) = self.segs[i];
                                if !along(a, b) {
                                    continue;
                                }
                                let q = closest_on_segment(p, a, b);
                                let d = (q - p).len_sq();
                                if best.is_none_or(|(bd, _)| d < bd) {
                                    best = Some((d, q));
                                }
                            }
                        }
                    }
                }
            }
            // Anything in a further ring is at least `ring * cell` away.
            if let Some((d, q)) = best {
                if d.sqrt() <= ring as f64 * self.cell {
                    return Some(q);
                }
            }
        }
        best.map(|b| b.1)
    }

    /// The nearest feature corner within `tol`.
    pub fn corner_near(&self, p: Vec3, tol: f64) -> Option<Vec3> {
        self.corners.iter().copied().filter(|c| (*c - p).len() <= tol).min_by(|a, b| (*a - p).len_sq().total_cmp(&(*b - p).len_sq()))
    }
}

fn closest_on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let d = b - a;
    let l2 = d.len_sq();
    if l2 <= 1e-300 {
        return a;
    }
    a + d * ((p - a).dot(d) / l2).clamp(0.0, 1.0)
}

/// Feature corners: vertices where the number of feature edges is not two, or where a feature
/// line turns by more than the sharp angle (30 degrees without one), such as the corners of an
/// open boundary.
fn feature_corners(verts: &[Vec3], feats: &[Edge], sharp_deg: Option<f64>) -> Vec<bool> {
    let mut nb: Vec<Vec<usize>> = vec![Vec::new(); verts.len()];
    for &(a, b) in feats {
        nb[a].push(b);
        nb[b].push(a);
    }
    let cos_t = sharp_deg.unwrap_or(30.0).to_radians().fcos();
    nb.iter()
        .enumerate()
        .map(|(v, n)| match n.len() {
            0 => false,
            2 => {
                let (d1, d2) = ((verts[v] - verts[n[0]]).normalized(), (verts[n[1]] - verts[v]).normalized());
                d1.dot(d2) < cos_t
            }
            _ => true,
        })
        .collect()
}

/// Feature edges of a mesh: dihedral angle above `sharp_deg` (if given) and open boundaries.
/// Open boundaries are feature lines whatever `_keep_boundary` says: left free, the remesh pulls
/// them inward and shrinks the surface (Blender's QuadriFlow keeps the outline with Preserve
/// Mesh Boundary off too).
pub fn feature_edges(mesh: &PolyMesh, sharp_deg: Option<f64>, _keep_boundary: bool) -> Vec<Edge> {
    let adj = mesh.build_adjacency();
    let mut out = Vec::new();
    let cos_t = sharp_deg.map(|a| a.to_radians().fcos());
    let mut keys: Vec<&Edge> = adj.edge_faces.keys().collect();
    keys.sort_unstable();
    for e in keys {
        let fs = &adj.edge_faces[e];
        if fs.len() == 1 {
            out.push(*e);
        } else if fs.len() == 2 {
            if let Some(c) = cos_t {
                let (n0, n1) = (mesh.face_normal(fs[0]), mesh.face_normal(fs[1]));
                if n0.dot(n1) < c {
                    out.push(*e);
                }
            }
        }
    }
    out
}

/// An editable triangle mesh with feature flags.
#[derive(Clone)]
pub struct TriRemesher {
    pub v: Vec<Vec3>,
    pub t: Vec<[usize; 3]>,
    pub alive: Vec<bool>,
    /// Feature edges.
    pub feat: HashSet<Edge>,
    /// Vertices that never move (feature corners).
    pub fixed: Vec<bool>,
    /// Vertices that may move (`None` = all); dynamic topology limits work to a region.
    pub movable: Option<Vec<bool>>,
    /// Feature chain of each vertex inside a feature line (`NO_CHAIN` elsewhere): collapses keep
    /// a closed feature loop (a hole's rim) at [`MIN_LOOP`] vertices or more.
    chain: Vec<u32>,
    /// Live vertices and the minimum per chain.
    chain_len: Vec<(usize, usize)>,
    /// A caller's label per vertex, kept through compaction (`u32::MAX` for new vertices).
    pub(crate) tag: Vec<u32>,
    /// Closed feature loops (centre, radius, edge length that splits them in [`MIN_LOOP`]): near a
    /// loop shorter than `MIN_LOOP` target edges (a small hole's rim) the edges shrink to fit it.
    loops: Vec<(Vec3, f64, f64)>,
    vt: Vec<Vec<usize>>,
}

const NO_CHAIN: u32 = u32::MAX;
/// Fewest vertices a closed feature loop keeps (a hexagon): fewer and a small hole's rim folds.
const MIN_LOOP: usize = 6;

impl TriRemesher {
    /// From a polygon mesh (triangulated); feature edges per [`feature_edges`].
    pub fn from_mesh(mesh: &PolyMesh, sharp_deg: Option<f64>, keep_boundary: bool) -> Self {
        let mut t = Vec::new();
        for fi in 0..mesh.faces.len() {
            for tri in mesh.triangulate_face(fi) {
                t.push(tri);
            }
        }
        let mut s = Self {
            v: mesh.verts.clone(),
            alive: vec![true; t.len()],
            t,
            feat: feature_edges(mesh, sharp_deg, keep_boundary).into_iter().collect(),
            fixed: vec![false; mesh.verts.len()],
            movable: None,
            chain: Vec::new(),
            chain_len: Vec::new(),
            tag: vec![u32::MAX; mesh.verts.len()],
            loops: Vec::new(),
            vt: Vec::new(),
        };
        // Faces of the polygon mesh may have been split: inner diagonals are not features.
        s.rebuild_vt();
        let mut feats: Vec<Edge> = s.feat.iter().copied().collect();
        feats.sort_unstable();
        s.fixed = feature_corners(&s.v, &feats, sharp_deg);
        s.find_chains(&feats);
        s
    }

    /// Group the feature vertices between corners into chains; a chain that closes on itself
    /// (or on one corner) is a loop and keeps at least [`MIN_LOOP`] vertices.
    fn find_chains(&mut self, feats: &[Edge]) {
        let nv = self.v.len();
        let mut fnb: Vec<Vec<usize>> = vec![Vec::new(); nv];
        for &(a, b) in feats {
            fnb[a].push(b);
            fnb[b].push(a);
        }
        self.chain = vec![NO_CHAIN; nv];
        self.chain_len.clear();
        for start in 0..nv {
            if self.fixed[start] || fnb[start].is_empty() || self.chain[start] != NO_CHAIN {
                continue;
            }
            let id = self.chain_len.len() as u32;
            let mut stack = vec![start];
            let mut members = 0;
            let mut corners: Vec<usize> = Vec::new();
            let mut pts: Vec<usize> = Vec::new();
            let mut length = 0.0;
            self.chain[start] = id;
            while let Some(v) = stack.pop() {
                members += 1;
                pts.push(v);
                for &w in &fnb[v] {
                    if v < w || self.fixed[w] {
                        length += (self.v[w] - self.v[v]).len();
                    }
                    if self.fixed[w] {
                        corners.push(w);
                    } else if self.chain[w] == NO_CHAIN {
                        self.chain[w] = id;
                        stack.push(w);
                    }
                }
            }
            corners.sort_unstable();
            corners.dedup();
            let min = match corners.len() {
                0 => MIN_LOOP,
                1 => MIN_LOOP - 1,
                _ => 0,
            };
            if corners.len() <= 1 {
                pts.extend(&corners);
                let c = pts.iter().fold(Vec3::ZERO, |a, &v| a + self.v[v]) / pts.len() as f64;
                let r = pts.iter().map(|&v| (self.v[v] - c).len()).fold(0.0, f64::fmax);
                self.loops.push((c, r, length / MIN_LOOP as f64));
            }
            self.chain_len.push((members, min));
        }
    }

    fn rebuild_vt(&mut self) {
        let mut vt = vec![Vec::new(); self.v.len()];
        for (i, t) in self.t.iter().enumerate() {
            if self.alive[i] {
                for &v in t {
                    vt[v].push(i);
                }
            }
        }
        self.vt = vt;
    }

    fn can_move(&self, v: usize) -> bool {
        !self.fixed[v] && self.movable.as_ref().is_none_or(|m| m.get(v).copied().unwrap_or(true))
    }

    fn is_feature_vert(&self, v: usize) -> bool {
        self.vt[v].iter().any(|&t| self.t[t].iter().any(|&w| w != v && self.feat.contains(&ek(v, w))))
    }

    pub(crate) fn edge_map(&self) -> HashMap<Edge, Vec<usize>> {
        let mut m: HashMap<Edge, Vec<usize>> = HashMap::default();
        for (i, t) in self.t.iter().enumerate() {
            if self.alive[i] {
                for k in 0..3 {
                    m.entry(ek(t[k], t[(k + 1) % 3])).or_default().push(i);
                }
            }
        }
        m
    }

    fn neighbors(&self, v: usize) -> Vec<usize> {
        let mut n: Vec<usize> = self.vt[v].iter().flat_map(|&t| self.t[t]).filter(|&w| w != v).collect();
        n.sort_unstable();
        n.dedup();
        n
    }

    fn tri_normal(&self, t: [usize; 3]) -> Vec3 {
        (self.v[t[1]] - self.v[t[0]]).cross(self.v[t[2]] - self.v[t[0]])
    }

    fn edge_in_region(&self, a: usize, b: usize) -> bool {
        self.movable.as_ref().is_none_or(|m| m[a] || m[b])
    }

    /// Feature vertices: on at least one feature edge.
    pub(crate) fn on_feature(&self) -> Vec<bool> {
        let mut f = vec![false; self.v.len()];
        for &(a, b) in &self.feat {
            f[a] = true;
            f[b] = true;
        }
        f
    }

    /// Resample every feature line evenly at about `l` (less near small loops, see
    /// [`Self::size_at`]; a closed loop keeps [`MIN_LOOP`] vertices): the vertices between the
    /// kept ones collapse into their neighbours along the line, so the kept ones stay exactly on
    /// it.
    pub(crate) fn resample_features(&mut self, l: f64, sel: &dyn Fn(Edge) -> bool) {
        let mut fnb: Vec<Vec<usize>> = vec![Vec::new(); self.v.len()];
        let mut feats: Vec<Edge> = self.feat.iter().copied().collect();
        feats.sort_unstable();
        for &(a, b) in &feats {
            fnb[a].push(b);
            fnb[b].push(a);
        }
        let ends: Vec<bool> = (0..self.v.len()).map(|v| self.fixed[v] || (!fnb[v].is_empty() && fnb[v].len() != 2)).collect();
        // Paths between ends, then loops without one.
        let mut used: HashSet<Edge> = HashSet::default();
        let mut paths: Vec<(Vec<usize>, bool)> = Vec::new();
        let walk = |start: usize, next: usize, used: &mut HashSet<Edge>| -> Vec<usize> {
            let mut path = vec![start];
            let (mut prev, mut cur) = (start, next);
            used.insert(ek(prev, cur));
            loop {
                path.push(cur);
                if ends[cur] || cur == start {
                    break;
                }
                let Some(&nx) = fnb[cur].iter().find(|&&w| w != prev && !used.contains(&ek(cur, w))) else { break };
                used.insert(ek(cur, nx));
                prev = cur;
                cur = nx;
            }
            path
        };
        for v in 0..self.v.len() {
            if ends[v] {
                for &w in &fnb[v] {
                    if !used.contains(&ek(v, w)) {
                        paths.push((walk(v, w, &mut used), false));
                    }
                }
            }
        }
        for v in 0..self.v.len() {
            if !ends[v] {
                if let Some(&w) = fnb[v].iter().find(|&&w| !used.contains(&ek(v, w))) {
                    paths.push((walk(v, w, &mut used), true));
                }
            }
        }
        for (path, closed) in paths {
            if !path.windows(2).any(|w| sel(ek(w[0], w[1]))) {
                continue;
            }
            let mut arc = vec![0.0];
            for w in path.windows(2) {
                arc.push(arc[arc.len() - 1] + (self.v[w[1]] - self.v[w[0]]).len());
            }
            let total = arc[arc.len() - 1];
            let size = path.iter().map(|&v| self.size_at(self.v[v], l)).fold(l, f64::fmin);
            let mut n = ((total / size).round() as usize).max(1);
            if closed {
                n = n.max(MIN_LOOP);
            }
            // Keep the ends and the vertex nearest each even step (the chords stand in for a
            // curved line, as the lattice's own edges do).
            let last = path.len() - 1;
            let mut keep = vec![false; path.len()];
            keep[0] = true;
            keep[last] = true;
            for j in 1..n {
                let t = total * j as f64 / n as f64;
                let i = arc.partition_point(|&a| a < t).min(last);
                let i = if i > 0 && (t - arc[i - 1]) < (arc[i] - t) { i - 1 } else { i };
                keep[i] = true;
            }
            // Collapse the others forward into their next neighbour on the path (a second pass
            // retries those refused while their neighbours were still there).
            for i in (1..last).chain(1..last) {
                if !keep[i] {
                    let r = path[i];
                    if self.vt[r].is_empty() || self.fixed[r] {
                        continue;
                    }
                    // Its live neighbours on the line, forward first.
                    let fwd = path[i + 1..].iter().copied().find(|&w| !self.vt[w].is_empty());
                    let back = path[..i].iter().rev().copied().find(|&w| !self.vt[w].is_empty());
                    for k in [fwd, back].into_iter().flatten() {
                        if self.feat.contains(&ek(r, k)) {
                            let target = self.v[k];
                            if self.try_collapse(r, k, target, 4.0 * l) {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    /// Target edge length at `p` for the overall length `l`: `l`, smaller near small feature
    /// loops (growing by half the distance from the loop).
    fn size_at(&self, p: Vec3, l: f64) -> f64 {
        self.loops.iter().fold(l, |acc, &(c, r, sz)| acc.fmin(sz + 0.5 * ((p - c).len() - r).fmax(0.0)))
    }

    /// Per-vertex target edge length (see [`Self::size_at`]); `None` when it is `l` everywhere.
    fn sizes(&self, l: f64) -> Option<Vec<f64>> {
        if self.loops.iter().all(|&(_, _, sz)| sz >= l) {
            return None;
        }
        Some(self.v.iter().map(|&p| self.size_at(p, l)).collect())
    }

    /// Split every edge longer than `hi` (times the smaller end's relative size) once, longest
    /// first. Returns the number of splits.
    pub fn split_long(&mut self, hi: f64) -> usize {
        self.split_long_sized(hi, None)
    }

    fn split_long_sized(&mut self, hi: f64, rel: Option<&[f64]>) -> usize {
        let em = self.edge_map();
        let k = |v: usize| rel.map_or(1.0, |r| r.get(v).copied().unwrap_or(1.0));
        let mut long: Vec<(f64, Edge)> = em
            .keys()
            .filter(|&&(a, b)| self.edge_in_region(a, b))
            .map(|&(a, b)| ((self.v[a] - self.v[b]).len(), (a, b)))
            .filter(|&(l, (a, b))| l > hi * k(a).fmin(k(b)))
            .collect();
        long.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
        let mut touched = vec![false; self.t.len()];
        let mut n = 0;
        for (_, (a, b)) in long {
            let tris: Vec<usize> = self.vt[a].iter().copied().filter(|&t| self.alive[t] && self.t[t].contains(&b)).collect();
            if tris.is_empty() || tris.len() > 2 || tris.iter().any(|&t| touched.get(t).copied().unwrap_or(true)) {
                continue;
            }
            for &t in &tris {
                touched[t] = true;
            }
            self.split_at(a, b, &tris, (self.v[a] + self.v[b]) * 0.5);
            touched.resize(self.t.len(), true);
            n += 1;
        }
        n
    }

    /// Split edge `(a, b)` (on triangles `tris`) at `p`; returns the new vertex.
    fn split_at(&mut self, a: usize, b: usize, tris: &[usize], p: Vec3) -> usize {
        let m = self.v.len();
        self.v.push(p);
        self.fixed.push(false);
        self.tag.push(u32::MAX);
        if let Some(mv) = self.movable.as_mut() {
            mv.push(true);
        }
        self.vt.push(Vec::new());
        if self.feat.remove(&ek(a, b)) {
            self.feat.insert(ek(a, m));
            self.feat.insert(ek(m, b));
            let c = if self.chain[a] != NO_CHAIN { self.chain[a] } else { self.chain[b] };
            let c = if c == NO_CHAIN {
                // Between two corners: a chain of its own.
                self.chain_len.push((0, 0));
                (self.chain_len.len() - 1) as u32
            } else {
                c
            };
            self.chain_len[c as usize].0 += 1;
            self.chain.push(c);
        } else {
            self.chain.push(NO_CHAIN);
        }
        for &t in tris {
            let tri = self.t[t];
            let k = (0..3).find(|&k| ek(tri[k], tri[(k + 1) % 3]) == ek(a, b)).unwrap_or(0);
            let (u, w, o) = (tri[k], tri[(k + 1) % 3], tri[(k + 2) % 3]);
            self.t[t] = [u, m, o];
            let nt = self.t.len();
            self.t.push([m, w, o]);
            self.alive.push(true);
            // Incidence: w loses t, gains nt; o gains nt; m gains both.
            self.vt[w].retain(|&x| x != t);
            self.vt[w].push(nt);
            self.vt[o].push(nt);
            self.vt[m].push(t);
            self.vt[m].push(nt);
        }
        m
    }

    /// Collapse edges shorter than `lo` when it keeps the mesh manifold, unfolded and without
    /// edges longer than `hi`. Returns the number of collapses.
    pub fn collapse_short(&mut self, lo: f64, hi: f64) -> usize {
        self.collapse_short_sized(lo, hi, None)
    }

    /// [`Self::collapse_short`] with both lengths scaled by the smaller end's relative size.
    fn collapse_short_sized(&mut self, lo: f64, hi: f64, rel: Option<&[f64]>) -> usize {
        let em = self.edge_map();
        let k = |v: usize| rel.map_or(1.0, |r| r.get(v).copied().unwrap_or(1.0));
        let mut short: Vec<(f64, Edge)> = em
            .keys()
            .filter(|&&(a, b)| self.edge_in_region(a, b))
            .map(|&(a, b)| ((self.v[a] - self.v[b]).len(), (a, b)))
            .filter(|&(l, (a, b))| l < lo * k(a).fmin(k(b)))
            .collect();
        short.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        let mut dead_v = vec![false; self.v.len()];
        let mut n = 0;
        for (_, (a, b)) in short {
            if dead_v[a] || dead_v[b] {
                continue;
            }
            let ka = k(a).fmin(k(b));
            if (self.v[a] - self.v[b]).len() >= lo * ka {
                continue;
            }
            if let Some(gone) = self.collapse_edge(a, b, hi * ka) {
                dead_v[gone] = true;
                n += 1;
            }
        }
        n
    }

    /// Collapse edge `(a, b)` under the remesher's rules (features and fixed corners keep their
    /// place, two feature lines never join; manifold and fold checks of `try_collapse`).
    /// Returns the removed vertex.
    pub(crate) fn collapse_edge(&mut self, a: usize, b: usize, hi: f64) -> Option<usize> {
        // Which end survives, and where.
        let (fa, fb) = (self.is_feature_vert(a), self.is_feature_vert(b));
        let on_feature = self.feat.contains(&ek(a, b));
        if fa && fb && !on_feature {
            return None;
        }
        let (ma, mb) = (self.can_move(a), self.can_move(b));
        // (removed, kept, target)
        let plan = if !ma && !mb {
            return None;
        } else if !ma || (fa && !fb) {
            if !mb {
                return None;
            }
            (b, a, self.v[a])
        } else if !mb || (fb && !fa) {
            (a, b, self.v[b])
        } else {
            (a, b, (self.v[a] + self.v[b]) * 0.5)
        };
        self.try_collapse(plan.0, plan.1, plan.2, hi).then_some(plan.0)
    }

    fn try_collapse(&mut self, r: usize, k: usize, target: Vec3, hi: f64) -> bool {
        let shared: Vec<usize> = self.vt[r].iter().copied().filter(|&t| self.alive[t] && self.t[t].contains(&k)).collect();
        if shared.is_empty() || shared.len() > 2 {
            return false;
        }
        let c = self.chain[r];
        if c != NO_CHAIN && self.chain_len[c as usize].0 <= self.chain_len[c as usize].1 {
            return false;
        }
        // Link condition: common neighbours are exactly the opposite vertices.
        let (nr, nk) = (self.neighbors(r), self.neighbors(k));
        let common: Vec<usize> = nr.iter().copied().filter(|x| nk.binary_search(x).is_ok()).collect();
        let opp: Vec<usize> = shared.iter().map(|&t| self.t[t].iter().copied().find(|&w| w != r && w != k).unwrap_or(usize::MAX)).collect();
        if common.len() != opp.len() || !common.iter().all(|c| opp.contains(c)) {
            return false;
        }
        // Opposite vertices keep at least 3 neighbours; a boundary-less tetrahedron cannot shrink.
        for &o in &opp {
            if self.neighbors(o).len() <= 3 {
                return false;
            }
        }
        if nr.len() + nk.len() <= 8 && shared.len() == 2 && common.len() == 2 && nr.len() == 3 && nk.len() == 3 {
            return false;
        }
        // A boundary vertex may not be pulled into the interior and two boundaries may not join.
        // Geometry: no new long edges, no flipped or degenerate triangles.
        for &x in nr.iter().chain(nk.iter()) {
            if x != r && x != k && (self.v[x] - target).len() > hi {
                return false;
            }
        }
        for &t in self.vt[r].iter().chain(self.vt[k].iter()) {
            if !self.alive[t] || shared.contains(&t) {
                continue;
            }
            let old = self.t[t];
            let new = old.map(|w| if w == r { k } else { w });
            let n0 = self.tri_normal(old);
            let pts = new.map(|w| if w == k { target } else { self.v[w] });
            let n1 = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
            if n1.len() < 1e-12 * (hi * hi) || n0.dot(n1) <= 0.2 * n0.len() * n1.len() {
                return false;
            }
        }
        // Feature edges of r move to k.
        let r_feats: Vec<usize> = nr.iter().copied().filter(|&w| self.feat.contains(&ek(r, w))).collect();
        for w in r_feats {
            self.feat.remove(&ek(r, w));
            if w != k {
                self.feat.insert(ek(k, w));
            }
        }
        for &t in &shared {
            self.alive[t] = false;
        }
        let r_tris = std::mem::take(&mut self.vt[r]);
        for t in r_tris {
            if !self.alive[t] {
                continue;
            }
            for w in self.t[t].iter_mut() {
                if *w == r {
                    *w = k;
                }
            }
            self.vt[k].push(t);
        }
        for o in opp.iter().chain(std::iter::once(&k)) {
            let alive = &self.alive;
            self.vt[*o].retain(|&t| alive[t]);
        }
        self.v[k] = target;
        self.fixed[k] = self.fixed[k] || self.fixed[r];
        if c != NO_CHAIN {
            self.chain_len[c as usize].0 -= 1;
            self.chain[r] = NO_CHAIN;
        }
        true
    }

    /// Flip edges whose flip brings the four vertices' valences closer to 6 (4 on boundaries).
    pub fn flip_valence(&mut self) -> usize {
        let em = self.edge_map();
        let mut keys: Vec<Edge> = em.keys().copied().filter(|e| em[e].len() == 2).collect();
        keys.sort_unstable();
        let mut val: Vec<i64> = (0..self.v.len()).map(|v| self.neighbors(v).len() as i64).collect();
        let boundary: HashSet<usize> = em.iter().filter(|(_, t)| t.len() == 1).flat_map(|(e, _)| [e.0, e.1]).collect();
        let target = |v: usize| if boundary.contains(&v) { 4 } else { 6 };
        let mut n = 0;
        for (a, b) in keys {
            if self.feat.contains(&(a, b)) || !self.edge_in_region(a, b) {
                continue;
            }
            let Some((t1, t2, c, d)) = self.flip_quad(a, b) else { continue };
            let dev = |x: i64, v: usize| (x - target(v)).abs();
            let before = dev(val[a], a) + dev(val[b], b) + dev(val[c], c) + dev(val[d], d);
            let after = dev(val[a] - 1, a) + dev(val[b] - 1, b) + dev(val[c] + 1, c) + dev(val[d] + 1, d);
            if after >= before || !self.flip_keeps_shape(t1, t2, a, b, c, d) {
                continue;
            }
            self.apply_flip(t1, t2, a, b, c, d);
            val[a] -= 1;
            val[b] -= 1;
            val[c] += 1;
            val[d] += 1;
            n += 1;
        }
        n
    }

    /// Flip the non-feature edges `(a, b)` (opposite corners `c`, `d`) for which `want` says so,
    /// in edge order, when the flip keeps the surface's shape. Returns the number of flips.
    pub(crate) fn flip_where(&mut self, mut want: impl FnMut(&Self, usize, usize, usize, usize) -> bool) -> usize {
        let mut keys: Vec<Edge> = self.edge_map().into_iter().filter(|(_, t)| t.len() == 2).map(|(e, _)| e).collect();
        keys.sort_unstable();
        let mut n = 0;
        for (a, b) in keys {
            if self.feat.contains(&(a, b)) || !self.edge_in_region(a, b) {
                continue;
            }
            let Some((t1, t2, c, d)) = self.flip_quad(a, b) else { continue };
            if !want(self, a, b, c, d) || !self.flip_keeps_shape(t1, t2, a, b, c, d) {
                continue;
            }
            self.apply_flip(t1, t2, a, b, c, d);
            n += 1;
        }
        n
    }

    /// The two triangles of edge `(a, b)` as `(t1, t2, c, d)`: `t1` holds `a -> b` and corner
    /// `c`, `t2` holds `b -> a` and corner `d`; `None` unless the edge has exactly these two
    /// triangles and `c`, `d` are not already joined.
    fn flip_quad(&self, a: usize, b: usize) -> Option<(usize, usize, usize, usize)> {
        let tris: Vec<usize> = self.vt[a].iter().copied().filter(|&t| self.alive[t] && self.t[t].contains(&b)).collect();
        if tris.len() != 2 {
            return None;
        }
        let (t1, t2) = (tris[0], tris[1]);
        // Orient: t1 holds a -> b.
        let has = |t: [usize; 3], u: usize, w: usize| (0..3).any(|k| t[k] == u && t[(k + 1) % 3] == w);
        let (t1, t2) = if has(self.t[t1], a, b) { (t1, t2) } else { (t2, t1) };
        if !has(self.t[t1], a, b) || !has(self.t[t2], b, a) {
            return None;
        }
        let c = self.t[t1].iter().copied().find(|&w| w != a && w != b).unwrap_or(a);
        let d = self.t[t2].iter().copied().find(|&w| w != a && w != b).unwrap_or(b);
        if c == d || self.neighbors(c).contains(&d) {
            return None;
        }
        Some((t1, t2, c, d))
    }

    /// Both triangles after the flip keep the orientation and are not slivers, and the edge is
    /// not on a fold or crease.
    fn flip_keeps_shape(&self, t1: usize, t2: usize, a: usize, b: usize, c: usize, d: usize) -> bool {
        let (n1, n2) = (self.tri_normal(self.t[t1]), self.tri_normal(self.t[t2]));
        if n1.normalized().dot(n2.normalized()) < 0.7 {
            return false; // folded or a crease: keep
        }
        let na = self.tri_normal([a, d, c]);
        let nb = self.tri_normal([b, c, d]);
        let avg = n1 + n2;
        na.dot(avg) > 0.0 && nb.dot(avg) > 0.0 && na.normalized().dot(nb.normalized()) >= 0.7
    }

    fn apply_flip(&mut self, t1: usize, t2: usize, a: usize, b: usize, c: usize, d: usize) {
        self.t[t1] = [a, d, c];
        self.t[t2] = [b, c, d];
        // Incidence: a loses t2, b loses t1, c gains t2, d gains t1.
        self.vt[a].retain(|&t| t != t2);
        self.vt[b].retain(|&t| t != t1);
        self.vt[c].push(t2);
        self.vt[d].push(t1);
    }

    /// Sorted neighbour list of every vertex.
    pub(crate) fn vertex_neighbors(&self) -> Vec<Vec<usize>> {
        (0..self.v.len()).map(|v| self.neighbors(v)).collect()
    }

    /// Area-weighted unit normal of every vertex.
    pub(crate) fn normals(&self) -> Vec<Vec3> {
        self.vertex_normals()
    }

    /// Every edge of the live triangles, sorted.
    pub(crate) fn edge_list(&self) -> Vec<Edge> {
        let mut e: Vec<Edge> = self.edge_map().into_keys().collect();
        e.sort_unstable();
        e
    }

    /// The vertex still has triangles.
    pub(crate) fn vertex_alive(&self, v: usize) -> bool {
        !self.vt[v].is_empty()
    }

    /// Where `v` lands when moved toward `target` (within `reach`): on the reference surface, or
    /// on its feature line for a feature vertex; `None` when it may not move or would fold a
    /// triangle.
    pub(crate) fn place(&self, r: &Reference, v: usize, target: Vec3, reach: f64) -> Option<Vec3> {
        if !self.can_move(v) {
            return None;
        }
        let fnb: Vec<usize> = self.neighbors(v).into_iter().filter(|&w| self.feat.contains(&ek(v, w))).collect();
        let q = match fnb.len() {
            0 => {
                let n = self.vt[v].iter().fold(Vec3::ZERO, |acc, &t| acc + self.tri_normal(self.t[t])).normalized();
                r.project_along(target, n)?
            }
            2 => {
                // Along its own line, between its two neighbours on it.
                let (a, b) = (self.v[fnb[0]], self.v[fnb[1]]);
                let q = r.project_feature_along(target, Some((b - a).normalized()))?;
                if (q - a).dot(b - a) <= 0.0 || (q - b).dot(a - b) <= 0.0 {
                    return None;
                }
                q
            }
            _ => return None,
        };
        ((q - self.v[v]).len() <= reach && !self.folds(v, q)).then_some(q)
    }

    /// Area-weighted vertex normals.
    fn vertex_normals(&self) -> Vec<Vec3> {
        let mut n = vec![Vec3::ZERO; self.v.len()];
        for (i, t) in self.t.iter().enumerate() {
            if self.alive[i] {
                let fnrm = self.tri_normal(*t);
                for &v in t {
                    n[v] += fnrm;
                }
            }
        }
        n.into_iter().map(|x| x.normalized()).collect()
    }

    /// Moving `v` to `q` turns a triangle around it by more than 60 degrees.
    fn folds(&self, v: usize, q: Vec3) -> bool {
        !self.vt[v].iter().all(|&t| {
            let tri = self.t[t];
            let old = self.tri_normal(tri);
            let pts = tri.map(|w| if w == v { q } else { self.v[w] });
            let new = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
            new.dot(old) > 0.5 * new.len() * old.len()
        })
    }

    /// Tangential relaxation toward the neighbours' centroid, then projection onto the reference
    /// (feature vertices onto the feature lines).
    pub fn relax(&mut self, r: &Reference, strength: f64) {
        let normals = self.vertex_normals();
        let feat_nb: Vec<Vec<usize>> = {
            let mut m = vec![Vec::new(); self.v.len()];
            for &(a, b) in &self.feat {
                m[a].push(b);
                m[b].push(a);
            }
            m
        };
        for v in 0..self.v.len() {
            if self.vt[v].is_empty() || !self.can_move(v) {
                continue;
            }
            let fnb = &feat_nb[v];
            let p = self.v[v];
            let q = if !fnb.is_empty() {
                if fnb.len() != 2 {
                    continue;
                }
                let c = (self.v[fnb[0]] + self.v[fnb[1]]) * 0.5;
                let moved = p + (c - p) * strength;
                r.project_feature(moved).unwrap_or(moved)
            } else {
                let nb = self.neighbors(v);
                if nb.is_empty() {
                    continue;
                }
                let c = nb.iter().fold(Vec3::ZERO, |acc, &w| acc + self.v[w]) / nb.len() as f64;
                let d = c - p;
                let n = normals[v];
                let moved = p + (d - n * d.dot(n)) * strength;
                match r.project_along(moved, n).filter(|q| !self.folds(v, *q)).or_else(|| r.project_along(p, n)) {
                    Some(q) => q,
                    None => continue,
                }
            };
            // Keep every triangle around v unflipped.
            if !self.folds(v, q) {
                self.v[v] = q;
            }
        }
    }

    /// One remeshing run toward edge length `l` (`iterations` rounds).
    pub fn remesh(&mut self, r: &Reference, l: f64, iterations: usize) {
        let (lo, hi) = (0.8 * l, 4.0 / 3.0 * l);
        for it in 0..iterations {
            // The first round splits until no edge is long (coarse input).
            let rounds = if it == 0 { 24 } else { 1 };
            for _ in 0..rounds {
                let rel = self.sizes(l).map(|s| s.into_iter().map(|x| x / l).collect::<Vec<f64>>());
                if self.split_long_sized(hi, rel.as_deref()) == 0 {
                    break;
                }
                if it == 0 {
                    // Long thin input triangles: flip toward Delaunay between the splits, or
                    // their long edges split over and over (many times the vertices needed).
                    self.flip_where(|tr, a, b, c, d| {
                        let cot = |o: usize| {
                            let (u, w) = (tr.v[a] - tr.v[o], tr.v[b] - tr.v[o]);
                            u.dot(w) / u.cross(w).len().fmax(1e-300)
                        };
                        cot(c) + cot(d) < 0.0
                    });
                }
            }
            let rel = self.sizes(l).map(|s| s.into_iter().map(|x| x / l).collect::<Vec<f64>>());
            self.collapse_short_sized(lo, hi, rel.as_deref());
            self.compact();
            self.flip_valence();
            for _ in 0..2 {
                self.relax(r, 0.5);
            }
        }
    }

    /// Drop dead triangles and unused vertices.
    pub fn compact(&mut self) {
        let mut used = vec![false; self.v.len()];
        let mut t2 = Vec::new();
        for (i, t) in self.t.iter().enumerate() {
            if self.alive[i] {
                t2.push(*t);
                for &v in t {
                    used[v] = true;
                }
            }
        }
        let mut map = vec![usize::MAX; self.v.len()];
        let mut v2 = Vec::new();
        let mut fixed2 = Vec::new();
        let mut chain2 = Vec::new();
        let mut tag2 = Vec::new();
        let mut mov2 = self.movable.as_ref().map(|_| Vec::new());
        for i in 0..self.v.len() {
            if used[i] {
                map[i] = v2.len();
                v2.push(self.v[i]);
                fixed2.push(self.fixed[i]);
                chain2.push(self.chain[i]);
                tag2.push(self.tag[i]);
                if let (Some(m2), Some(m)) = (mov2.as_mut(), self.movable.as_ref()) {
                    m2.push(m[i]);
                }
            }
        }
        self.t = t2.into_iter().map(|t| t.map(|v| map[v])).collect();
        self.alive = vec![true; self.t.len()];
        self.v = v2;
        self.fixed = fixed2;
        self.chain = chain2;
        self.tag = tag2;
        self.movable = mov2;
        self.feat = self.feat.iter().filter(|(a, b)| map[*a] != usize::MAX && map[*b] != usize::MAX).map(|&(a, b)| ek(map[a], map[b])).collect();
        self.rebuild_vt();
    }

    /// As a polygon mesh (triangles).
    pub fn to_mesh(&self, op_id: u32, tag: &str) -> PolyMesh {
        let mut m = PolyMesh::new();
        m.verts = self.v.clone();
        for (i, t) in self.t.iter().enumerate() {
            if self.alive[i] {
                m.add_face(smallvec::smallvec![t[0], t[1], t[2]], op_id, Some(tag));
            }
        }
        m.compact_unused_verts();
        m
    }
}

/// Options for [`quad_remesh`].
#[derive(Debug, Clone, Copy)]
pub struct QuadOpts {
    /// Target number of faces.
    pub faces: usize,
    /// Keep edges sharper than this angle (degrees); `None` = smooth everything.
    pub sharp_deg: Option<f64>,
    /// Keep open boundaries where they are.
    pub keep_boundary: bool,
    /// Mirror symmetry across the plane through the origin normal to this axis (0, 1, 2).
    pub symmetry: Option<usize>,
    /// QuadriFlow's random seed: each value turns the cross field's starting frame differently,
    /// so its singularities settle elsewhere (0 = the default layouts).
    pub seed: u64,
}

/// What [`quad_remesh`] produced (for the note line).
#[derive(Debug, Clone, PartialEq)]
pub struct QuadReport {
    pub faces: usize,
    pub quads: usize,
    /// Largest distance between the input surface and the result, measured both ways: a thin
    /// feature the new faces step over counts by its full height.
    pub max_dev: f64,
    /// Where the input reaches further from the result than [`LOST`] quad edges: a feature too
    /// small for the quads (a limb, a thin rib) that the result no longer has.
    pub lost_at: Option<Vec3>,
    /// Vertices whose valence is not 4 (irregular), interior only.
    pub irregular: usize,
    pub edge_length: f64,
    /// Finer retries needed (0 = the requested face count worked).
    pub retries: usize,
    /// Smooth regions (between feature lines) laid out by the cross field's lattice, of
    /// `regions`; 0 = the triangle pairing everywhere.
    pub field_regions: usize,
    pub regions: usize,
    /// Why the triangle pairing was used everywhere (empty when the field laid out a region).
    pub fallback: String,
    /// Edges sharper than 30 degrees kept as layout lines although `preserve_sharp` was off.
    pub kept_sharp: usize,
}

/// Quad remesh: an all-quad, watertight remesh of about `faces` faces that follows sharp edges.
pub fn quad_remesh(mesh: &PolyMesh, o: &QuadOpts, op_id: u32) -> Result<(PolyMesh, QuadReport), String> {
    if mesh.faces.is_empty() {
        return Err("empty part".into());
    }
    if o.faces < 6 {
        return Err(format!("faces must be at least 6 (got {})", o.faces));
    }
    if let Some(ax) = o.symmetry {
        check_symmetric(mesh, ax)?;
    }
    // Sharp edges with `preserve_sharp` off: a smooth layout folds over them (the lattice cannot
    // bend a quad round a 90-degree edge), so they are kept as layout lines all the same and the
    // report says how many.
    // Only parts with a hard edge (60 degrees or more) count: a coarse sphere or icosphere has
    // creases of 40-45 degrees everywhere and is laid out as one smooth surface.
    let hard = o.sharp_deg.is_none() && sharp_edge_count(mesh, HARD_EDGE_DEG) > 0;
    let kept_sharp = if hard { sharp_edge_count(mesh, KEPT_SHARP_DEG) } else { 0 };
    let o = &QuadOpts { sharp_deg: if kept_sharp > 0 { Some(KEPT_SHARP_DEG) } else { o.sharp_deg }, ..*o };
    // A target too coarse for a thin feature can fold the remesh through itself: retry finer.
    // So can a target that steps over a feature altogether; the closest result is kept then.
    let mut last = String::new();
    let mut lossy: Option<(PolyMesh, QuadReport)> = None;
    for (i, f) in [1.0, 1.5, 2.25].into_iter().enumerate() {
        let oo = QuadOpts { faces: (o.faces as f64 * f).round() as usize, ..*o };
        let res = match o.symmetry {
            Some(ax) => symmetric(mesh, &oo, ax, op_id),
            None => quad_remesh_once(mesh, &oo, op_id),
        };
        match res {
            Ok((m, mut rep)) => {
                rep.retries = i;
                rep.kept_sharp = kept_sharp;
                if let Some((d, at)) = furthest(mesh, &m) {
                    rep.max_dev = rep.max_dev.fmax(d);
                    rep.lost_at = (d > LOST * rep.edge_length).then_some(at);
                }
                if rep.lost_at.is_none() {
                    return Ok((m, rep));
                }
                if lossy.as_ref().is_none_or(|(_, r)| rep.max_dev < r.max_dev) {
                    lossy = Some((m, rep));
                }
            }
            Err(e) => last = e,
        }
    }
    lossy.ok_or(last)
}

/// How far (in quad edges) the input may reach from the result before a feature counts as lost:
/// rounding a corner over takes less than one edge.
const LOST: f64 = 1.5;

/// Dihedral angle (degrees) over which an edge is kept as a layout line when `preserve_sharp`
/// is off (see [`quad_remesh`]).
const KEPT_SHARP_DEG: f64 = 30.0;

/// Dihedral angle (degrees) from which a part counts as having hard edges (see [`quad_remesh`]).
const HARD_EDGE_DEG: f64 = 60.0;

/// Edges between two faces meeting at more than `deg` degrees.
fn sharp_edge_count(mesh: &PolyMesh, deg: f64) -> usize {
    let adj = mesh.build_adjacency();
    let c = deg.to_radians().fcos();
    adj.edge_faces.values().filter(|fs| fs.len() == 2 && mesh.face_normal(fs[0]).dot(mesh.face_normal(fs[1])) < c).count()
}

/// A cross-field layout try: whether the cross follows the principal curvature directions, and
/// a turn of the starting frame (radians), which moves where the field's singularities settle.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Layout {
    curvature: bool,
    twist: f64,
}

/// The field layouts tried, best first; the valid result with the fewest irregular vertices is
/// kept (the lattice's dislocations land differently for each). How many are tried depends on
/// the work (see [`FIELD_WORK`]); a part with sharp features pins the cross along them, so the
/// starting frame barely matters there and shifts of the lattice ([`SHIFTS`]) are tried instead.
const FIELD_TRIES: [Layout; 6] = [
    Layout { curvature: true, twist: 0.0 },
    Layout { curvature: false, twist: 0.0 },
    Layout { curvature: true, twist: 0.4 },
    Layout { curvature: false, twist: 0.4 },
    Layout { curvature: true, twist: 0.8 },
    Layout { curvature: false, twist: 0.8 },
];

/// Field tries times fine-mesh vertices allowed: a deterministic work cap (each try smooths both
/// fields over the fine mesh): about 2,000 target faces get one try, small targets several.
const FIELD_WORK: usize = 2_500;

/// A smooth region (between feature lines) gets the cross field's lattice when some point of it
/// lies at least this many lattice spacings from its feature lines; narrower regions (a hole's
/// wall, a gear's flank, a thin rim) get a structured grid when they are a strip or a ring
/// ([`structure_region`]) and the triangle pairing otherwise, since a lattice cell does not fit.
const FIELD_WIDTH: f64 = 1.0;

/// Rounds that hand the regions where the lattice failed (a fold, a deviation) back to pairing,
/// after the local patches (folds and strays get [`PATCH_ROUNDS`] each).
const MAX_REPAIRS: usize = 3 + 2 * PATCH_ROUNDS;

/// Shifts of the lattice's start (in lattice spacings along the cross) tried on parts with
/// features.
const SHIFTS: [(f64, f64); 4] = [(0.0, 0.0), (0.5, 0.5), (0.5, 0.0), (0.0, 0.5)];

/// The fine triangles' size as a fraction of the lattice spacing.
const FINE: f64 = 0.5;

/// `layout` with its starting frame turned for `seed` (QuadriFlow's seed); seed 0 keeps it.
fn seeded(layout: Layout, seed: u64) -> Layout {
    if seed == 0 {
        return layout;
    }
    // Golden-ratio steps spread the seeds' turns evenly over a quarter turn.
    let turn = (seed as f64 * 0.618_033_988_749_895).fract() * std::f64::consts::FRAC_PI_2;
    Layout { twist: layout.twist + turn, ..layout }
}

/// Two-sided distance between the input and a result: result vertices to the input (`fwd`) and
/// input vertices and triangle centres to the result.
fn two_sided(mesh: &PolyMesh, out: &PolyMesh, fwd: f64) -> f64 {
    furthest(mesh, out).map_or(fwd, |(d, _)| fwd.fmax(d))
}

/// The point of `mesh` (vertices and triangle centres) furthest from `out`, and how far it is.
fn furthest(mesh: &PolyMesh, out: &PolyMesh) -> Option<(f64, Vec3)> {
    let bvh = TriBvh::build(out);
    let mut worst: Option<(f64, Vec3)> = None;
    for p in probes(mesh) {
        if let Some(h) = bvh.closest_point(p) {
            if worst.is_none_or(|(d, _)| h.dist > d) {
                worst = Some((h.dist, p));
            }
        }
    }
    worst
}

/// The input's vertices and triangle centres (where the result must come close).
fn probes(mesh: &PolyMesh) -> Vec<Vec3> {
    let mut p = mesh.verts.clone();
    for fi in 0..mesh.faces.len() {
        for [a, b, c] in mesh.triangulate_face(fi) {
            p.push((mesh.verts[a] + mesh.verts[b] + mesh.verts[c]) / 3.0);
        }
    }
    p
}

/// A failed result: why, and where (a point of a fold), when known.
type Fail = (String, Option<Vec3>);

/// The smooth regions of a [`TriRemesher`] mesh: triangles joined across non-feature edges.
struct Regions {
    /// Region of each triangle (`u32::MAX` for dead ones).
    tri: Vec<u32>,
    /// Region of each vertex off the feature lines (`u32::MAX` on them and for unused ones).
    vert: Vec<u32>,
    /// Per region: the largest distance from a point to the region's feature lines (infinite
    /// without any).
    width: Vec<f64>,
}

impl Regions {
    fn of(tr: &TriRemesher) -> Self {
        let em = tr.edge_map();
        let mut tadj: Vec<Vec<usize>> = vec![Vec::new(); tr.t.len()];
        let mut keys: Vec<&Edge> = em.keys().collect();
        keys.sort_unstable();
        let mut on_feat = vec![false; tr.v.len()];
        for &(a, b) in &tr.feat {
            on_feat[a] = true;
            on_feat[b] = true;
        }
        for e in keys {
            let ts = &em[e];
            if ts.len() == 2 && !tr.feat.contains(e) {
                tadj[ts[0]].push(ts[1]);
                tadj[ts[1]].push(ts[0]);
            }
        }
        let mut tri = vec![u32::MAX; tr.t.len()];
        let mut n = 0u32;
        for start in 0..tr.t.len() {
            if !tr.alive[start] || tri[start] != u32::MAX {
                continue;
            }
            tri[start] = n;
            let mut stack = vec![start];
            while let Some(t) = stack.pop() {
                for &u in &tadj[t] {
                    if tri[u] == u32::MAX {
                        tri[u] = n;
                        stack.push(u);
                    }
                }
            }
            n += 1;
        }
        let mut vert = vec![u32::MAX; tr.v.len()];
        for (ti, t) in tr.t.iter().enumerate() {
            if tr.alive[ti] {
                for &v in t {
                    if !on_feat[v] {
                        vert[v] = tri[ti];
                    }
                }
            }
        }
        // Straight-line distance from each vertex to its region's feature lines.
        let mut segs: Vec<Vec<Edge>> = vec![Vec::new(); n as usize];
        for (ti, t) in tr.t.iter().enumerate() {
            if !tr.alive[ti] {
                continue;
            }
            for k in 0..3 {
                let e = ek(t[k], t[(k + 1) % 3]);
                if tr.feat.contains(&e) {
                    segs[tri[ti] as usize].push(e);
                }
            }
        }
        for sg in segs.iter_mut() {
            sg.sort_unstable();
            sg.dedup();
        }
        let mut width = vec![0.0f64; n as usize];
        let has_feat: Vec<bool> = segs.iter().map(|sg| !sg.is_empty()).collect();
        for (v, &r) in vert.iter().enumerate() {
            if r == u32::MAX {
                continue;
            }
            let p = tr.v[v];
            let d = segs[r as usize].iter().map(|&(a, b)| (closest_on_segment(p, tr.v[a], tr.v[b]) - p).len()).fold(f64::INFINITY, f64::fmin);
            if d.is_finite() {
                width[r as usize] = width[r as usize].fmax(d);
            }
        }
        for (w, h) in width.iter_mut().zip(&has_feat) {
            if !h {
                *w = f64::INFINITY;
            }
        }
        Self { tri, vert, width }
    }

    /// The region of the vertex off the feature lines nearest `p`.
    fn at(&self, tr: &TriRemesher, p: Vec3) -> Option<usize> {
        let mut best: Option<(f64, u32)> = None;
        for (v, &r) in self.vert.iter().enumerate() {
            if r == u32::MAX {
                continue;
            }
            let d = (tr.v[v] - p).len_sq();
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, r));
            }
        }
        best.map(|b| b.1 as usize)
    }
}

/// The composite layout on `dense` (compacted; fields `f` solved on it): the cross field's
/// lattice in the regions not `paired`, isotropic triangles of length `l` paired in the others.
/// Returns the split result unrelaxed and relaxed.
#[expect(clippy::too_many_arguments, reason = "the fine mesh, its regions and fields, and the remesh options")]
fn compose(dense: &TriRemesher, reg: &Regions, f: &crate::quad_field::Fields, paired: &[bool], l: f64, reference: &Reference, surface: bool, op_id: u32, locked: &[bool], patches: &[Vec3]) -> Result<(PolyMesh, PolyMesh), String> {
    let n = dense.v.len();
    let mut tr = dense.clone();
    tr.tag = (0..n as u32).collect();
    // Vertices of the lattice side (feature vertices next to a lattice region included) and of
    // the paired side.
    let mut near_field = vec![false; n];
    let mut near_paired = vec![false; n];
    for (ti, t) in tr.t.iter().enumerate() {
        let r = reg.tri[ti];
        if !tr.alive[ti] || r == u32::MAX {
            continue;
        }
        let side = if paired[r as usize] { &mut near_paired } else { &mut near_field };
        for &v in t {
            side[v] = true;
        }
    }
    // Locked lines keep their resampling on the paired side too, so a strip's opposite sides
    // keep matching counts.
    let mut pair_v: Vec<bool> = (0..n).map(|v| near_paired[v] && !near_field[v] && !locked[v]).collect();
    if near_field.iter().any(|&b| b) {
        // Locked feature lines are already at the lattice spacing and are lattice points: they
        // stay.
        tr.movable = Some(near_field.iter().zip(locked).map(|(&fl, &k)| fl && !k).collect());
        crate::quad_field::latticize_with(&mut tr, reference, f);
        // A fold left in the lattice (a dislocation the extraction could not untangle), or one
        // the finished layout showed (`patches`): the triangles within two lattice spacings of
        // it are remeshed and paired, the rest of the region keeps the lattice.
        let mut fz = folds(&tr.to_mesh(1, "t"), reference);
        fz.extend_from_slice(patches);
        if !fz.is_empty() {
            let rad = 2.0 * f.s;
            for v in 0..n {
                if near_field[v] && !locked[v] && !tr.fixed[v] && tr.vertex_alive(v) && !tr.is_feature_vert(v) && fz.iter().any(|c| (tr.v[v] - *c).len() < rad) {
                    pair_v[v] = true;
                    near_field[v] = false;
                }
            }
        }
    }
    if pair_v.iter().any(|&b| b) {
        tr.movable = Some(pair_v);
        tr.remesh(reference, l, 8);
    }
    tr.movable = None;
    tr.compact();
    // Narrow regions shaped like a strip or a ring: a structured grid instead of pairing.
    let mut banded: HashSet<Edge> = HashSet::default();
    if paired.iter().any(|&p| p) {
        let now = Regions::of(&tr);
        // Each current region's paired-ness, read off a surviving vertex of the fine mesh.
        let mut is_paired: Vec<Option<bool>> = vec![None; now.width.len()];
        for (v, &rn) in now.vert.iter().enumerate() {
            let t = tr.tag[v];
            if rn != u32::MAX && t != u32::MAX && reg.vert[t as usize] != u32::MAX {
                is_paired[rn as usize] = Some(paired[reg.vert[t as usize] as usize]);
            }
        }
        let mut members: Vec<Vec<usize>> = vec![Vec::new(); now.width.len()];
        for (ti, &rn) in now.tri.iter().enumerate() {
            if rn != u32::MAX && tr.alive[ti] {
                members[rn as usize].push(ti);
            }
        }
        for (rn, tris) in members.iter().enumerate() {
            if is_paired[rn] != Some(false) && !tris.is_empty() {
                if let Some(d) = structure_region(&mut tr, reference, tris, f.s) {
                    banded.extend(d);
                }
            }
        }
    }
    let diagonal = |e: Edge| {
        if banded.contains(&e) {
            return true;
        }
        let (a, b) = (tr.tag[e.0], tr.tag[e.1]);
        if a == u32::MAX || b == u32::MAX || !near_field[a as usize] || !near_field[b as usize] {
            return false;
        }
        let d = f.step_at(a as usize, tr.v[e.0], b as usize, tr.v[e.1]);
        d.0.abs() == 1 && d.1.abs() == 1
    };
    let (raw, flags) = pair_and_split(&tr, surface, op_id, Some(&diagonal))?;
    let mut relaxed = raw.clone();
    relax_quads(&mut relaxed, reference, &flags, 8);
    Ok((raw, relaxed))
}

/// The boundary loops of the region made of triangles `tris` (its feature lines and open edges),
/// each in the triangles' winding (the region on its left); `None` when a boundary vertex is
/// visited twice (the loops touch).
fn region_loops(tr: &TriRemesher, em: &HashMap<Edge, Vec<usize>>, tris: &[usize]) -> Option<Vec<Vec<usize>>> {
    // Boundary edges, in the triangles' winding (the region on their left).
    let mut next: HashMap<usize, usize> = HashMap::default();
    for &ti in tris {
        let t = tr.t[ti];
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let e = ek(a, b);
            if (tr.feat.contains(&e) || em.get(&e).is_some_and(|ts| ts.len() == 1)) && next.insert(a, b).is_some() {
                return None;
            }
        }
    }
    let mut starts: Vec<usize> = next.keys().copied().collect();
    starts.sort_unstable();
    let mut seen: HashSet<usize> = HashSet::default();
    let mut loops: Vec<Vec<usize>> = Vec::new();
    for st in starts {
        if seen.contains(&st) {
            continue;
        }
        let mut lp = vec![st];
        seen.insert(st);
        let mut cur = *next.get(&st)?;
        while cur != st {
            if !seen.insert(cur) || lp.len() > next.len() {
                return None;
            }
            lp.push(cur);
            cur = *next.get(&cur)?;
        }
        loops.push(lp);
    }
    Some(loops)
}

/// How a region can take a structured grid: a ring between two closed loops of about the same
/// length, or a disk with four corners whose opposite sides are about as long.
fn structurable(tr: &TriRemesher, loops: &[Vec<usize>]) -> bool {
    // Length along `lp` from index `from` to index `to` (all the way round when equal).
    let len = |lp: &[usize], from: usize, to: usize| -> f64 {
        let n = lp.len();
        let mut d = 0.0;
        let mut i = from;
        loop {
            d += (tr.v[lp[(i + 1) % n]] - tr.v[lp[i]]).len();
            i = (i + 1) % n;
            if i == to {
                return d;
            }
        }
    };
    let near = |a: f64, b: f64, k: f64| a.fmax(b) <= k * a.fmin(b);
    match loops {
        [a, b] => near(len(a, 0, 0), len(b, 0, 0), 1.3),
        [lp] => {
            let c: Vec<usize> = (0..lp.len()).filter(|&i| tr.fixed[lp[i]]).collect();
            if c.len() != 4 {
                return false;
            }
            let side = |k: usize| len(lp, c[k], c[(k + 1) % 4]);
            near(side(0), side(2), 1.5) && near(side(1), side(3), 1.5)
        }
        _ => false,
    }
}

/// Give the structured regions' opposite sides (a ring's two loops, a four-cornered patch's
/// opposite sides) as many segments: the longest segments of the side with fewer are split on
/// their feature line, a few rounds (a split can unbalance the region on the line's other side).
fn equalize(tr: &mut TriRemesher, r: &Reference, structured: &dyn Fn(&Regions, &TriRemesher) -> Vec<bool>) {
    for _ in 0..6 {
        let reg = Regions::of(tr);
        let sel = structured(&reg, tr);
        let em = tr.edge_map();
        let mut members: Vec<Vec<usize>> = vec![Vec::new(); reg.width.len()];
        for (ti, &rg) in reg.tri.iter().enumerate() {
            if rg != u32::MAX && tr.alive[ti] && sel[rg as usize] {
                members[rg as usize].push(ti);
            }
        }
        // (segments of the shorter side as edges, how many to split)
        let mut asks: Vec<(Vec<Edge>, usize)> = Vec::new();
        let segs = |lp: &[usize], from: usize, to: usize| -> Vec<Edge> {
            let n = lp.len();
            let mut out = Vec::new();
            let mut i = from;
            loop {
                out.push(ek(lp[i], lp[(i + 1) % n]));
                i = (i + 1) % n;
                if i == to {
                    return out;
                }
            }
        };
        for m in members.iter().filter(|m| !m.is_empty()) {
            let Some(loops) = region_loops(tr, &em, m) else { continue };
            let pairs: Vec<(Vec<Edge>, Vec<Edge>)> = match loops.as_slice() {
                [a, b] => vec![(segs(a, 0, 0), segs(b, 0, 0))],
                [lp] => {
                    let c: Vec<usize> = (0..lp.len()).filter(|&i| tr.fixed[lp[i]]).collect();
                    if c.len() != 4 {
                        continue;
                    }
                    let side = |k: usize| segs(lp, c[k], c[(k + 1) % 4]);
                    vec![(side(0), side(2)), (side(1), side(3))]
                }
                _ => continue,
            };
            for (x, y) in pairs {
                if x.len() != y.len() {
                    let k = x.len().abs_diff(y.len());
                    let short = if x.len() < y.len() { x } else { y };
                    asks.push((short, k));
                }
            }
        }
        if asks.is_empty() {
            return;
        }
        let mut touched: HashSet<usize> = HashSet::default();
        for (mut side, k) in asks {
            side.sort_by(|&(a, b), &(c, d)| (tr.v[c] - tr.v[d]).len().total_cmp(&(tr.v[a] - tr.v[b]).len()).then((a, b).cmp(&(c, d))));
            for &(a, b) in side.iter().take(k) {
                let tris: Vec<usize> = tr.vt[a].iter().copied().filter(|&t| tr.alive[t] && tr.t[t].contains(&b)).collect();
                if tris.is_empty() || tris.len() > 2 || tris.iter().any(|t| touched.contains(t)) {
                    continue;
                }
                touched.extend(&tris);
                let mid = (tr.v[a] + tr.v[b]) * 0.5;
                let p = r.project_feature_along(mid, Some((tr.v[b] - tr.v[a]).normalized())).unwrap_or(mid);
                let nt = tr.t.len();
                tr.split_at(a, b, &tris, p);
                touched.extend(nt..tr.t.len());
            }
        }
    }
}

/// Rows of a structured grid: an existing vertex or a point for a new one.
type Grid = Vec<Vec<Result<usize, Vec3>>>;

/// A structured grid for a narrow region (a gear's flank, a plate's side, a hole's wall), as
/// triangle pairs whose diagonals the pairing takes first: a disk bounded by four corners whose
/// opposite sides have as many segments (a Coons patch), or a ring between two loops of as many
/// vertices. `tris` are the region's triangles; `s` is the row spacing. Returns the diagonals, or
/// `None` (nothing changed) when the region has neither shape or the grid would fold.
fn structure_region(tr: &mut TriRemesher, r: &Reference, tris: &[usize], s: f64) -> Option<Vec<Edge>> {
    let loops = region_loops(tr, &tr.edge_map(), tris)?;
    // Grid rows (i along the first side, j across), as points or existing vertices.
    let (cols, rows, closed, grid): (usize, usize, bool, Grid) = match loops.len() {
        2 => {
            let (a, b) = (&loops[0], &loops[1]);
            let n = a.len();
            if b.len() != n || n < 3 {
                return None;
            }
            // b runs the other way round: a[i] faces b[(k - i) mod n] for the best k.
            let k = (0..n)
                .min_by(|&x, &y| {
                    let d = |k: usize| (0..n).map(|i| (tr.v[a[i]] - tr.v[b[(k + n - i) % n]]).len_sq()).sum::<f64>();
                    d(x).total_cmp(&d(y)).then(x.cmp(&y))
                })
                .unwrap_or(0);
            let gap = (0..n).map(|i| (tr.v[a[i]] - tr.v[b[(k + n - i) % n]]).len()).sum::<f64>() / n as f64;
            let m = ((gap / s).round() as usize).max(1);
            let grid = (0..n)
                .map(|i| {
                    let (p, q) = (a[i], b[(k + n - i) % n]);
                    (0..=m)
                        .map(|j| match j {
                            0 => Ok(p),
                            j if j == m => Ok(q),
                            j => Err(tr.v[p] + (tr.v[q] - tr.v[p]) * (j as f64 / m as f64)),
                        })
                        .collect()
                })
                .collect();
            (n, m, true, grid)
        }
        1 => {
            let lp = &loops[0];
            let corners: Vec<usize> = (0..lp.len()).filter(|&i| tr.fixed[lp[i]]).collect();
            if corners.len() != 4 {
                return None;
            }
            let side = |c: usize| -> Vec<usize> {
                let (from, to) = (corners[c], corners[(c + 1) % 4]);
                let len = (to + lp.len() - from) % lp.len();
                (0..=len).map(|i| lp[(from + i) % lp.len()]).collect()
            };
            let (s0, s1, s2, s3) = (side(0), side(1), side(2), side(3));
            let (n0, n1) = (s0.len() - 1, s1.len() - 1);
            if s2.len() - 1 != n0 || s3.len() - 1 != n1 {
                return None;
            }
            let p = |v: usize| tr.v[v];
            let (c00, c10, c11, c01) = (p(s0[0]), p(s1[0]), p(s2[0]), p(s3[0]));
            let grid = (0..=n0)
                .map(|i| {
                    (0..=n1)
                        .map(|j| {
                            if j == 0 {
                                return Ok(s0[i]);
                            }
                            if i == n0 {
                                return Ok(s1[j]);
                            }
                            if j == n1 {
                                return Ok(s2[n0 - i]);
                            }
                            if i == 0 {
                                return Ok(s3[n1 - j]);
                            }
                            let (u, w) = (i as f64 / n0 as f64, j as f64 / n1 as f64);
                            let (b, t, l, rr) = (p(s0[i]), p(s2[n0 - i]), p(s3[n1 - j]), p(s1[j]));
                            Err(b * (1.0 - w) + t * w + l * (1.0 - u) + rr * u - (c00 * ((1.0 - u) * (1.0 - w)) + c10 * (u * (1.0 - w)) + c11 * (u * w) + c01 * ((1.0 - u) * w)))
                        })
                        .collect()
                })
                .collect();
            (n0 + 1, n1, false, grid)
        }
        _ => return None,
    };
    let cells_i = if closed { cols } else { cols - 1 };
    if cells_i == 0 || rows == 0 {
        return None;
    }
    // Inner points onto the surface (along the grid's own normal).
    let at = |g: &Vec<Vec<Result<usize, Vec3>>>, i: usize, j: usize, v: &[Vec3]| match &g[i][j] {
        Ok(x) => v[*x],
        Err(p) => *p,
    };
    let base = tr.v.len();
    let mut new_v: Vec<Vec3> = Vec::new();
    let mut idx: Vec<Vec<usize>> = vec![vec![0; rows + 1]; cols];
    for i in 0..cols {
        for j in 0..=rows {
            idx[i][j] = match &grid[i][j] {
                Ok(x) => *x,
                Err(p) => {
                    let (ip, inx) = if closed { ((i + cols - 1) % cols, (i + 1) % cols) } else { (i.saturating_sub(1), (i + 1).min(cols - 1)) };
                    let du = at(&grid, inx, j, &tr.v) - at(&grid, ip, j, &tr.v);
                    let dv = at(&grid, i, j + 1, &tr.v) - at(&grid, i, j - 1, &tr.v);
                    let n = du.cross(dv).normalized();
                    new_v.push(r.project_along(*p, n).unwrap_or(*p));
                    base + new_v.len() - 1
                }
            };
        }
    }
    let pos = |x: usize| if x >= base { new_v[x - base] } else { tr.v[x] };
    let mut new_t: Vec<[usize; 3]> = Vec::new();
    let mut diags: Vec<Edge> = Vec::new();
    for i in 0..cells_i {
        let i1 = (i + 1) % cols;
        for j in 0..rows {
            let (a, b, c, d) = (idx[i][j], idx[i1][j], idx[i1][j + 1], idx[i][j + 1]);
            new_t.push([a, b, c]);
            new_t.push([a, c, d]);
            diags.push(ek(a, c));
        }
    }
    // Every triangle faces the way the surface does and is not a sliver.
    for t in &new_t {
        let (p0, p1, p2) = (pos(t[0]), pos(t[1]), pos(t[2]));
        let n = (p1 - p0).cross(p2 - p0);
        let h = r.bvh.closest_point((p0 + p1 + p2) / 3.0)?;
        if n.len() < 1e-9 * s * s || n.normalized().dot(h.normal.normalized()) < 0.3 {
            return None;
        }
    }
    for &ti in tris {
        tr.alive[ti] = false;
    }
    for p in new_v {
        tr.v.push(p);
        tr.fixed.push(false);
        tr.chain.push(NO_CHAIN);
        tr.tag.push(u32::MAX);
        if let Some(m) = tr.movable.as_mut() {
            m.push(false);
        }
    }
    for t in new_t {
        tr.t.push(t);
        tr.alive.push(true);
    }
    tr.rebuild_vt();
    Some(diags)
}

/// Centres of the faces of `m` folded over against the input: no way to split the face into
/// triangles facing the input's normal there.
fn folds(m: &PolyMesh, r: &Reference) -> Vec<Vec3> {
    let mut out = Vec::new();
    for face in &m.faces {
        let f = &face.verts;
        let n = f.len();
        let c = f.iter().fold(Vec3::ZERO, |a, &v| a + m.verts[v]) / n as f64;
        // The input's normal at the centre and at each corner (a face by a sharp edge may take
        // the other side's normal at some of them): folded when it fits none.
        let ups: Vec<Vec3> = std::iter::once(c).chain(f.iter().map(|&v| m.verts[v])).filter_map(|p| r.bvh.closest_point(p)).map(|h| h.normal.normalized()).collect();
        // Fits: some fan from a corner splits the face into triangles facing `up` (a concave
        // face has one).
        let fits = |up: Vec3| {
            (0..n).any(|k| {
                let o = m.verts[f[k]];
                (1..n - 1).all(|j| {
                    let t = (m.verts[f[(k + j) % n]] - o).cross(m.verts[f[(k + j + 1) % n]] - o);
                    let len = t.len();
                    len > 1e-12 && t.dot(up) / len >= 0.2
                })
            })
        };
        // Or each triangle of some fan faces the input next to it (a face bent over a rounded
        // edge, half of it on each side).
        let fits_locally = || {
            (0..n).any(|k| {
                let o = m.verts[f[k]];
                (1..n - 1).all(|j| {
                    let (p1, p2) = (m.verts[f[(k + j) % n]], m.verts[f[(k + j + 1) % n]]);
                    let t = (p1 - o).cross(p2 - o);
                    let len = t.len();
                    len > 1e-12 && r.bvh.closest_point((o + p1 + p2) / 3.0).is_some_and(|h| t.dot(h.normal.normalized()) / len >= 0.2)
                })
            })
        };
        if !ups.is_empty() && !ups.iter().any(|&u| fits(u)) && !fits_locally() {
            out.push(c);
        }
    }
    out
}

/// The regions (not yet paired) where the result strays from the input by more than `limit`
/// (result vertices off the input, and input points the result misses), the largest distance,
/// and the far points in those regions (on `src`'s side).
fn far_regions(job: &Job, out: &PolyMesh, limit: f64, reg: &Regions, dense: &TriRemesher, paired: &[bool]) -> (Vec<usize>, f64, Vec<Vec3>) {
    let mut worst = 0.0f64;
    let mut far: Vec<Vec3> = Vec::new();
    for &p in &out.verts {
        let d = job.whole.distance(p);
        worst = worst.fmax(d);
        if d > limit {
            far.push(p);
        }
    }
    let bvh = TriBvh::build(out);
    for p in probes(job.src) {
        if let Some(h) = bvh.closest_point(p) {
            worst = worst.fmax(h.dist);
            if h.dist > limit {
                far.push(p);
            }
        }
    }
    // Only the lattice's own strays count (the structured grids and the pairing are the fallback).
    let far: Vec<(Vec3, usize)> = far.into_iter().take(512).filter_map(|p| {
        let p = (job.side)(p);
        reg.at(dense, p).filter(|&r| !paired[r]).map(|r| (p, r))
    }).collect();
    let mut bad: Vec<usize> = far.iter().map(|&(_, r)| r).collect();
    bad.sort_unstable();
    bad.dedup();
    (bad, worst, far.into_iter().map(|(p, _)| p).collect())
}

/// One remesh: the surface to remesh and how to finish the result.
struct Job<'a> {
    src: &'a PolyMesh,
    faces: usize,
    /// How many copies of `src` the finished mesh holds (the symmetric remesh mirrors its half):
    /// the result's face count is measured against `faces * copies`.
    copies: usize,
    sharp: Option<f64>,
    keep_boundary: bool,
    seed: u64,
    /// The surface the vertices are projected onto (`src`'s).
    reference: &'a Reference,
    /// The surface the result is measured against (the whole part's).
    whole: &'a Reference,
    /// Where a point of the result lies on `src` (the symmetric remesh mirrors the other half).
    side: &'a dyn Fn(Vec3) -> Vec3,
    op_id: u32,
    /// Validation (and for the symmetric remesh the mirroring) of a result with edge length `l`.
    finalize: &'a dyn Fn(PolyMesh, f64) -> Result<(PolyMesh, QuadReport), Fail>,
}

/// The all-quad remesh of the job: the cross field's lattice on the smooth regions wide enough
/// for it, the triangle pairing on the rest (and on everything when the lattice does not help).
fn hybrid(job: &Job) -> Result<(PolyMesh, QuadReport), String> {
    let target = (job.faces.max(1) * job.copies) as f64;
    let miss = |r: &Result<(PolyMesh, QuadReport), String>| r.as_ref().map_or(f64::NAN, |(_, q)| q.faces as f64 / target - 1.0);
    let mut best = hybrid_at(job, 1.0);
    // Off the requested count by more than the slack (the rows of a narrow strip change in whole
    // steps, so the count jumps): again at the spacing scaled by the miss, then between the two
    // spacings that bracket the request; the closest wins.
    // The closest tries above and below the request: (scale, miss).
    let (mut over, mut under): (Bracket, Bracket) = (None, None);
    let (mut k, mut m) = (1.0, miss(&best));
    for _ in 1..COUNT_PASSES {
        if m.is_nan() || m.abs() <= COUNT_SLACK {
            break;
        }
        if m > 0.0 { over = Some((k, m)) } else { under = Some((k, m)) }
        k = match (over, under) {
            (Some((k0, m0)), Some((k1, m1))) => k0 + (k1 - k0) * m0 / (m0 - m1),
            _ => k * (1.0 + m).sqrt(),
        };
        let res = hybrid_at(job, k);
        m = miss(&res);
        if m.abs() < miss(&best).abs() {
            best = res;
        }
    }
    best
}

/// Distance from the input a field layout may always reach, in lattice spacings (see
/// [`hybrid_at`]).
const FAR_FLOOR: f64 = 0.03;

/// How much further from the input than the triangle pairing a field layout may stray (a lattice
/// quad and a paired one of the same size sag differently on a tight curve, a torus's inside;
/// a lattice cut across a thin feature strays by the feature's size, far more).
const FAR_SLACK: f64 = 1.25;

/// Rounds that remesh and pair the surroundings of a fold left in the lattice (or of the points
/// where it strays from the input), before the whole region is handed back to pairing.
const PATCH_ROUNDS: usize = 2;

/// A try's spacing scale and how far its face count missed.
type Bracket = Option<(f64, f64)>;

/// Passes of the remesh at most while its face count misses the request.
const COUNT_PASSES: usize = 3;

/// How far the face count may miss the request before the remesh runs again at a corrected
/// spacing.
const COUNT_SLACK: f64 = 0.05;

/// [`hybrid`] with the edge lengths scaled by `k`.
fn hybrid_at(job: &Job, k: f64) -> Result<(PolyMesh, QuadReport), String> {
    let Job { src, faces, sharp, keep_boundary, seed, reference, op_id, finalize, .. } = *job;
    let area: f64 = (0..src.faces.len()).map(|f| src.face_area(f)).sum();
    // The pairing layout (isotropic triangles paired best right angle first): the fallback.
    // Pairing turns most triangles into quads and the split makes 4 (3) faces of each, so the
    // final count is about 2.1 x the triangle count.
    let n_tri = (faces as f64 / 2.1).fmax(4.0);
    let l = k * (4.0 * area / (3f64.sqrt() * n_tri)).sqrt();
    let mut base = TriRemesher::from_mesh(src, sharp, keep_boundary);
    base.remesh(reference, l, 8);
    base.compact();
    let pairing = pair_and_split(&base, src.surface, op_id, None).and_then(|(raw, _)| {
        let flags = tr_feature_flags(&raw, sharp, keep_boundary, reference, l);
        let mut relaxed = raw.clone();
        relax_quads(&mut relaxed, reference, &flags, 4);
        finalize(relaxed, l).or_else(|_| finalize(raw, l)).map_err(|e| e.0)
    });
    // Lattice spacing: lattice quads of side s, split into four, make about 4 area / s^2 faces.
    // Strips narrower than the lattice spacing take the size of the small hole they ring (a rim
    // keeps [`MIN_LOOP`] edges), so the spacing grows until the predicted count (4 faces per s^2
    // of area at the local size) meets the request.
    let base_regions = Regions::of(&base);
    let s = {
        let mut s = k * 2.0 * (area / faces as f64).sqrt();
        let target = faces as f64 / (k * k);
        if !base.loops.is_empty() {
            let tris: Vec<(Vec3, f64, f64)> = base
                .t
                .iter()
                .zip(&base.alive)
                .zip(&base_regions.tri)
                .filter(|&((_, &a), _)| a)
                .map(|((t, _), &r)| {
                    let [a, b, c] = [base.v[t[0]], base.v[t[1]], base.v[t[2]]];
                    let w = if r == u32::MAX { 0.0 } else { base_regions.width[r as usize] };
                    ((a + b + c) / 3.0, (b - a).cross(c - a).len() * 0.5, w)
                })
                .collect();
            for _ in 0..6 {
                let size = |c: Vec3, w: f64| if w >= FIELD_WIDTH * s { s } else { base.size_at(c, s) };
                let predicted: f64 = tris.iter().map(|&(c, a, w)| 4.0 * a / size(c, w).powi(2)).sum();
                s *= (predicted / target).sqrt();
            }
        }
        s
    };
    let wide = |w: f64| w >= FIELD_WIDTH * s;
    let paired_only = |res: Result<(PolyMesh, QuadReport), String>, regions: usize, why: String| {
        res.map(|(m, mut r)| {
            r.regions = regions;
            r.fallback = why;
            (m, r)
        })
    };
    // Cheap early decision on the pairing's own triangles: no region wide enough, no lattice.
    if !base_regions.width.iter().any(|&w| wide(w)) {
        return paired_only(pairing, base_regions.width.len(), "no region is wider than a lattice spacing".to_string());
    }
    // The fine mesh: the pairing's isotropic triangles, refined.
    let mut dense = base.clone();
    dense.remesh(reference, FINE * s, 8);
    dense.compact();
    // Regions that take a structured grid instead of the lattice: narrow strips, rings between
    // two loops of about the same length, and four-cornered patches with matching opposite
    // sides. Their feature lines are resampled at the lattice spacing and kept as lattice points
    // (the grid cannot follow a line the lattice slides); lines between two lattice regions
    // slide along themselves, so the lattice sets their spacing.
    let structured = |reg: &Regions, tr: &TriRemesher| -> Vec<bool> {
        let em = tr.edge_map();
        let mut members: Vec<Vec<usize>> = vec![Vec::new(); reg.width.len()];
        for (ti, &r) in reg.tri.iter().enumerate() {
            if r != u32::MAX && tr.alive[ti] {
                members[r as usize].push(ti);
            }
        }
        members.iter().zip(&reg.width).map(|(m, &w)| !wide(w) || region_loops(tr, &em, m).is_some_and(|l| structurable(tr, &l))).collect()
    };
    let near = |reg: &Regions, tr: &TriRemesher, sel: &[bool]| -> Vec<bool> {
        let mut t = vec![false; tr.v.len()];
        for (ti, tri) in tr.t.iter().enumerate() {
            let r = reg.tri[ti];
            if tr.alive[ti] && r != u32::MAX && sel[r as usize] {
                for &v in tri {
                    t[v] = true;
                }
            }
        }
        t
    };
    let reg0 = Regions::of(&dense);
    let near0 = near(&reg0, &dense, &structured(&reg0, &dense));
    dense.resample_features(s, &|e: Edge| near0[e.0] && near0[e.1]);
    dense.compact();
    equalize(&mut dense, reference, &structured);
    dense.compact();
    let reg = Regions::of(&dense);
    let paired0 = structured(&reg, &dense);
    let on = dense.on_feature();
    let locked: Vec<bool> = near(&reg, &dense, &paired0).iter().zip(&on).map(|(&t, &o)| t && o).collect();
    // As close to the input as the pairing (25% slack), or within 3% of the lattice spacing
    // where the pairing lands closer than that (on a fine smooth part both are a small fraction
    // of an edge, and the pairing's own edge sits closer only by chance).
    let floor = FAR_FLOOR * s;
    let limit = match &pairing {
        Ok((m, r)) => (two_sided(src, m, r.max_dev) * FAR_SLACK).fmax(floor),
        Err(_) => floor,
    };
    // The tries: without features, turns of the cross field's starting frame; with them (the
    // cross is pinned along the features, so the frame barely matters), shifts of the lattice.
    let budget = (FIELD_WORK / dense.v.len().max(1)).clamp(1, FIELD_TRIES.len());
    let plan: Vec<(Layout, Vec<(f64, f64)>)> = if dense.feat.is_empty() {
        FIELD_TRIES[..budget].iter().map(|&l| (l, vec![(0.0, 0.0)])).collect()
    } else {
        vec![(FIELD_TRIES[0], SHIFTS[..budget.min(SHIFTS.len())].to_vec())]
    };
    let mut best: Option<(PolyMesh, QuadReport)> = None;
    // The last reason a field try was given up (for the report when none is kept).
    let mut why = String::from("no field layout was tried");
    for (layout, shifts) in plan {
        let layout = seeded(layout, seed);
        let fields = crate::quad_field::Fields::solve(&dense, s, layout.curvature, layout.twist, &locked, &shifts);
        for f in fields {
        let mut paired = paired0.clone();
        let mut patches: Vec<Vec3> = Vec::new();
        let mut patched = 0;
        let mut strayed = 0;
        for repair in 0..=MAX_REPAIRS {
            // Every region a structured grid or paired from the start: the grids are still laid
            // out (once); after a repair has given up every field region, the pairing stands.
            if paired.iter().all(|&p| p) && repair > 0 {
                break;
            }
            let (raw, relaxed) = match compose(&dense, &reg, &f, &paired, l, reference, src.surface, op_id, &locked, &patches) {
                Ok(x) => x,
                Err(e) => {
                    why = format!("the field layout failed ({e})");
                    break;
                }
            };
            // A fold in the lattice: those regions paired before paying for the validation.
            let (fr, fw) = (folds(&relaxed, reference), folds(&raw, reference));
            let res = if fr.is_empty() {
                finalize(relaxed, s).or_else(|_| finalize(raw, s))
            } else if fw.is_empty() {
                // Only the relaxation folded: those surroundings are patched as a fold in the
                // lattice is; after that the unrelaxed layout stands (its split points lie on
                // chords, inside a curved surface, and may stray).
                if patched < PATCH_ROUNDS {
                    why = format!("the relaxed field layout folded ({} faces turned over)", fr.len());
                    patched += 1;
                    patches.extend(fr.iter().map(|&c| (job.side)(c)));
                    continue;
                }
                finalize(raw, s)
            } else {
                let mut bad: Vec<usize> = fr.iter().filter_map(|&c| reg.at(&dense, (job.side)(c))).filter(|&r| !paired[r]).collect();
                bad.sort_unstable();
                bad.dedup();
                if bad.is_empty() {
                    finalize(relaxed, s).or_else(|_| finalize(raw, s))
                } else if patched < PATCH_ROUNDS {
                    why = format!("the field layout folded ({} faces turned over)", fr.len());
                    patched += 1;
                    patches.extend(fr.iter().map(|&c| (job.side)(c)));
                    continue;
                } else {
                    why = format!("the field layout folded ({} faces turned over)", fr.len());
                    for r in bad {
                        paired[r] = true;
                    }
                    continue;
                }
            };
            match res {
                Ok((m, mut rep)) => {
                    let (bad, worst, far) = far_regions(job, &m, limit, &reg, &dense, &paired);
                    if bad.is_empty() {
                        rep.field_regions = paired.iter().filter(|&&p| !p).count();
                        rep.regions = paired.len();
                        if best.as_ref().is_none_or(|b| rep.irregular < b.1.irregular) {
                            best = Some((m, rep));
                        }
                        break;
                    }
                    why = format!("the field layout strayed {worst:.2e} from the input, more than {limit:.2e} (the triangle pairing's distance, times {FAR_SLACK}, or {FAR_FLOOR} lattice spacings)");
                    // Where it strays (a shallow feature corner the lattice line cut; which one
                    // depends on the lattice's phase): those surroundings are remeshed and paired
                    // and the rest of the region keeps the lattice; a region that still strays
                    // after that goes back to pairing.
                    if strayed < PATCH_ROUNDS {
                        strayed += 1;
                        patches.extend(far);
                        continue;
                    }
                    for r in bad {
                        paired[r] = true;
                    }
                }
                Err((e, at)) => {
                    why = format!("the field layout was not valid ({e})");
                    match at.and_then(|p| reg.at(&dense, (job.side)(p))) {
                        Some(r) if !paired[r] => paired[r] = true,
                        _ => break,
                    }
                }
            }
        }
        }
    }
    match (best, pairing) {
        (Some(b), Ok(p)) if p.1.irregular <= b.1.irregular => {
            let why = format!("the triangle pairing has fewer irregular vertices ({} against the field's {})", p.1.irregular, b.1.irregular);
            paired_only(Ok(p), reg.width.len(), why)
        }
        (Some(b), _) => Ok(b),
        (None, p) => paired_only(p, reg.width.len(), why),
    }
}

fn quad_remesh_once(mesh: &PolyMesh, o: &QuadOpts, op_id: u32) -> Result<(PolyMesh, QuadReport), String> {
    let reference = Reference::new(mesh, o.sharp_deg, o.keep_boundary);
    // Very coarse targets can relax a quad through a thin feature: the caller retries unrelaxed.
    let finalize = |out: PolyMesh, l: f64| finish_at(mesh, out, l, &reference);
    let side = |p: Vec3| p;
    hybrid(&Job { src: mesh, faces: o.faces, copies: 1, sharp: o.sharp_deg, keep_boundary: o.keep_boundary, seed: o.seed, reference: &reference, whole: &reference, side: &side, op_id, finalize: &finalize })
}

fn finish_at(mesh: &PolyMesh, mut out: PolyMesh, l: f64, reference: &Reference) -> Result<(PolyMesh, QuadReport), Fail> {
    out.surface = mesh.surface;
    out.materials = mesh.materials.clone();
    if !out.surface {
        out.ensure_outward_winding();
    }
    let inv = MeshInvariants::compute(&out);
    let ok = if out.surface { inv.is_valid_surface() } else { inv.is_valid_solid() };
    if !ok {
        return Err((format!("the quad remesh is not valid (NM={}, B={}); try another faces= count", inv.non_manifold_edges, inv.boundary_edges), None));
    }
    use crate::boolean::{check_self_intersections_with_witness, OverlapCheck, SELF_INTERSECTION_BUDGET};
    if let (OverlapCheck::Overlap, w) = check_self_intersections_with_witness(&out, SELF_INTERSECTION_BUDGET) {
        let at = w.map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default();
        return Err((format!("the quad remesh passes through itself{at}; try more faces"), w));
    }
    let quads = out.faces.iter().filter(|f| f.verts.len() == 4).count();
    let max_dev = out.verts.iter().map(|p| reference.distance(*p)).fold(0.0, f64::fmax);
    let adj = out.build_adjacency();
    let mut val: HashMap<usize, usize> = HashMap::default();
    let mut bnd: HashSet<usize> = HashSet::default();
    for (e, fs) in &adj.edge_faces {
        *val.entry(e.0).or_default() += 1;
        *val.entry(e.1).or_default() += 1;
        if fs.len() == 1 {
            bnd.insert(e.0);
            bnd.insert(e.1);
        }
    }
    let irregular = val.iter().filter(|(v, &k)| !bnd.contains(v) && k != 4).count();
    let rep = QuadReport { faces: out.faces.len(), quads, max_dev, lost_at: None, irregular, edge_length: l / 2.0, retries: 0, field_regions: 0, regions: 0, fallback: String::new(), kept_sharp: 0 };
    Ok((out, rep))
}


/// Pair triangles into quads (never across a feature) and split every face once into quads.
/// Also returns the per-vertex feature flags of the result (0 free, 1 on a feature line, 2 fixed
/// corner), read from the remesher's own feature edges.
fn pair_and_split(tr: &TriRemesher, surface: bool, op_id: u32, prefer: Option<&dyn Fn(Edge) -> bool>) -> Result<(PolyMesh, Vec<u8>), String> {
    let em = tr.edge_map();
    let mut cands: Vec<(f64, usize, usize, Edge)> = Vec::new();
    for (e, ts) in &em {
        if ts.len() != 2 || tr.feat.contains(e) {
            continue;
        }
        let (t1, t2) = (tr.t[ts[0]], tr.t[ts[1]]);
        let Some(q) = quad_of(t1, t2, *e) else { continue };
        let pts = q.map(|v| tr.v[v]);
        let mut worst: f64 = 0.0;
        for k in 0..4 {
            let (p, a, b) = (pts[k], pts[(k + 3) % 4], pts[(k + 1) % 4]);
            let (u, w) = ((a - p).normalized(), (b - p).normalized());
            let ang = u.dot(w).clamp(-1.0, 1.0).facos().to_degrees();
            worst = worst.fmax((ang - 90.0).abs());
        }
        let n1 = tr.tri_normal(t1).normalized();
        let n2 = tr.tri_normal(t2).normalized();
        let bend = n1.dot(n2).clamp(-1.0, 1.0).facos().to_degrees();
        if worst < 60.0 && bend < 40.0 {
            // Preferred diagonals (the lattice's) go first.
            let first = if prefer.is_some_and(|p| p(*e)) { -1000.0 } else { 0.0 };
            cands.push((first + worst + 0.5 * bend, ts[0], ts[1], *e));
        }
    }
    cands.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.3.cmp(&b.3)));
    let mut used = vec![false; tr.t.len()];
    let mut faces: Vec<Vec<usize>> = Vec::new();
    for &(_, a, b, e) in &cands {
        if used[a] || used[b] {
            continue;
        }
        if let Some(q) = quad_of(tr.t[a], tr.t[b], e) {
            used[a] = true;
            used[b] = true;
            faces.push(q.to_vec());
        }
    }
    if prefer.is_some() {
        faces = augment_pairs(tr, &cands);
        faces = merge_leftovers(tr, faces);
        faces = improve_layout(tr, faces);
    } else {
        for (i, t) in tr.t.iter().enumerate() {
            if tr.alive[i] && !used[i] {
                faces.push(t.to_vec());
            }
        }
    }
    // Split: corner, edge midpoint, centre, edge midpoint.
    let mut out = PolyMesh::new();
    out.surface = surface;
    out.verts = tr.v.clone();
    let mut fcount = vec![0usize; tr.v.len()];
    for &(a, b) in &tr.feat {
        fcount[a] += 1;
        fcount[b] += 1;
    }
    let mut flag: Vec<u8> = (0..tr.v.len())
        .map(|v| match (tr.fixed[v], fcount[v]) {
            (true, _) => 2,
            (_, 0) => 0,
            (_, 2) => 1,
            _ => 2,
        })
        .collect();
    let mut mid: HashMap<Edge, usize> = HashMap::default();
    // A face whose split at its centre would fold (a concave corner) is cut into triangles first
    // (ear by ear), each split into three.
    let faces: Vec<Vec<usize>> = faces
        .into_iter()
        .flat_map(|f| {
            let pts: Vec<Vec3> = f.iter().map(|&v| tr.v[v]).collect();
            if f.len() == 3 || centre_splits(&pts) {
                vec![f]
            } else {
                ears(&f, &pts)
            }
        })
        .collect();
    for f in &faces {
        let n = f.len();
        let c = f.iter().fold(Vec3::ZERO, |a, &v| a + tr.v[v]) / n as f64;
        let ci = out.add_vert(c);
        flag.push(0);
        let mids: Vec<usize> = (0..n)
            .map(|k| {
                let e = ek(f[k], f[(k + 1) % n]);
                *mid.entry(e).or_insert_with(|| {
                    let p = (tr.v[e.0] + tr.v[e.1]) * 0.5;
                    out.verts.push(p);
                    flag.push(if tr.feat.contains(&e) { 1 } else { 0 });
                    out.verts.len() - 1
                })
            })
            .collect();
        for k in 0..n {
            let prev = mids[(k + n - 1) % n];
            out.add_face(smallvec::smallvec![f[k], mids[k], ci, prev], op_id, Some("quad_remesh"));
        }
    }
    // Order-preserving compaction, as `compact_unused_verts` does.
    let mut used = vec![false; out.verts.len()];
    for f in &out.faces {
        for &v in &f.verts {
            used[v] = true;
        }
    }
    let flag: Vec<u8> = flag.into_iter().zip(used).filter(|(_, u)| *u).map(|(f, _)| f).collect();
    out.compact_unused_verts();
    Ok((out, flag))
}

/// Merge each leftover triangle into a neighbouring quad (a pentagon), where removing the shared
/// edge brings its ends' valences toward 4: a lattice dislocation then splits into one valence-5
/// centre instead of a valence-3 centre next to an over-full vertex.
fn merge_leftovers(tr: &TriRemesher, faces: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    let mut faces: Vec<Option<Vec<usize>>> = faces.into_iter().map(Some).collect();
    let mut ef: std::collections::BTreeMap<Edge, Vec<usize>> = std::collections::BTreeMap::new();
    for (fi, f) in faces.iter().enumerate() {
        let f = f.as_ref().expect("all faces present");
        for k in 0..f.len() {
            ef.entry(ek(f[k], f[(k + 1) % f.len()])).or_default().push(fi);
        }
    }
    let mut val = vec![0i64; tr.v.len()];
    for e in ef.keys() {
        val[e.0] += 1;
        val[e.1] += 1;
    }
    let mut merged = vec![false; faces.len()];
    for ti in 0..faces.len() {
        let Some(t) = faces[ti].clone() else { continue };
        if t.len() != 3 || merged[ti] {
            continue;
        }
        let mut best: Option<(i64, usize, Edge)> = None;
        for k in 0..3 {
            let e = ek(t[k], t[(k + 1) % 3]);
            if tr.feat.contains(&e) {
                continue;
            }
            let Some(fs) = ef.get(&e) else { continue };
            for &g in fs {
                if g == ti || merged[g] || faces[g].as_ref().is_none_or(|f| f.len() != 4) {
                    continue;
                }
                let gain = val[e.0] + val[e.1] - 8;
                if gain > 0 && best.is_none_or(|b| gain > b.0) {
                    best = Some((gain, g, e));
                }
            }
        }
        let Some((_, g, e)) = best else { continue };
        let q = faces[g].clone().expect("present");
        // t holds u -> v; walk t from v round to u, then q from u round to v.
        let (u, v) = match (0..3).find(|&k| ek(t[k], t[(k + 1) % 3]) == e) {
            Some(k) => (t[k], t[(k + 1) % 3]),
            None => continue,
        };
        let Some(iv) = t.iter().position(|&x| x == v) else { continue };
        let Some(iu) = q.iter().position(|&x| x == u) else { continue };
        if q[(iu + 3) % 4] != v {
            continue; // the quad must hold v -> u
        }
        let mut poly: Vec<usize> = (0..3).map(|k| t[(iv + k) % 3]).collect(); // v, w, u
        poly.extend((1..3).map(|k| q[(iu + k) % 4]));
        let mut sorted = poly.clone();
        sorted.sort_unstable();
        sorted.dedup();
        if sorted.len() != 5 || !splits_cleanly(&poly.iter().map(|&v| tr.v[v]).collect::<Vec<Vec3>>()) {
            continue;
        }
        faces[ti] = Some(poly);
        faces[g] = None;
        merged[ti] = true;
        merged[g] = true;
        val[e.0] -= 1;
        val[e.1] -= 1;
    }
    faces.into_iter().flatten().collect()
}

/// The boundary of the union of `fs` (faces sharing edges, consistently wound) as one polygon,
/// and the edges inside it; `None` unless it is a single loop without repeated vertices.
fn union_polygon(fs: &[&Vec<usize>]) -> Option<(Vec<usize>, Vec<Edge>)> {
    let mut count: HashMap<Edge, usize> = HashMap::default();
    for f in fs {
        for k in 0..f.len() {
            *count.entry(ek(f[k], f[(k + 1) % f.len()])).or_default() += 1;
        }
    }
    let mut next: HashMap<usize, usize> = HashMap::default();
    for f in fs {
        for k in 0..f.len() {
            let (a, b) = (f[k], f[(k + 1) % f.len()]);
            if count[&ek(a, b)] == 1 && next.insert(a, b).is_some() {
                return None;
            }
        }
    }
    let mut inner: Vec<Edge> = count.iter().filter(|(_, &c)| c == 2).map(|(e, _)| *e).collect();
    inner.sort_unstable();
    let start = *next.keys().min()?;
    let mut poly = vec![start];
    let mut cur = next[&start];
    while cur != start {
        if poly.len() > next.len() {
            return None;
        }
        poly.push(cur);
        cur = *next.get(&cur)?;
    }
    (poly.len() == next.len()).then_some((poly, inner))
}

/// Local search on the coarse layout before the split, where every non-quad face and every
/// vertex whose valence is not 4 becomes an irregular vertex: a few neighbouring faces whose
/// union has an even number of sides (a triangle and a pentagon with up to two quads between
/// them, two quads, ...) are merged and cut again into quads by a ladder of rungs across the
/// union (every placement tried) when that lowers the count and every new quad splits cleanly.
/// Never across a feature edge.
fn improve_layout(tr: &TriRemesher, faces: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    let vn = tr.vertex_normals();
    let mut faces: Vec<Option<Vec<usize>>> = faces.into_iter().map(Some).collect();
    let mut val = vec![0i64; tr.v.len()];
    let mut ef: std::collections::BTreeMap<Edge, Vec<usize>> = std::collections::BTreeMap::new();
    for (fi, f) in faces.iter().enumerate() {
        let f = f.as_ref().expect("all faces present");
        for k in 0..f.len() {
            ef.entry(ek(f[k], f[(k + 1) % f.len()])).or_default().push(fi);
        }
    }
    for e in ef.keys() {
        val[e.0] += 1;
        val[e.1] += 1;
    }
    let bad = |k: i64| i64::from(k != 4);
    // Faces across each non-feature edge of `f`.
    let across = |faces: &[Option<Vec<usize>>], ef: &std::collections::BTreeMap<Edge, Vec<usize>>, fi: usize| -> Vec<usize> {
        let Some(f) = faces[fi].as_ref() else { return Vec::new() };
        let mut out = Vec::new();
        for k in 0..f.len() {
            let e = ek(f[k], f[(k + 1) % f.len()]);
            if tr.feat.contains(&e) {
                continue;
            }
            if let Some(l) = ef.get(&e) {
                out.extend(l.iter().copied().filter(|&g| g != fi));
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    };
    for _ in 0..4 {
        let mut changed = 0;
        let mut fi = 0;
        while fi < faces.len() {
            let Some(f0) = faces[fi].clone() else {
                fi += 1;
                continue;
            };
            // Groups to try: f0 with a neighbour (quads too: edge rotations), and a non-quad f0
            // with a non-quad one or two quads away.
            let mut groups: Vec<Vec<usize>> = Vec::new();
            for g in across(&faces, &ef, fi) {
                groups.push(vec![fi, g]);
                if f0.len() != 4 && faces[g].as_ref().is_some_and(|x| x.len() == 4) {
                    for h in across(&faces, &ef, g) {
                        if h == fi {
                            continue;
                        }
                        let hl = faces[h].as_ref().map_or(4, |x| x.len());
                        if hl != 4 {
                            groups.push(vec![fi, g, h]);
                        } else {
                            for x in across(&faces, &ef, h) {
                                if x != fi && x != g && faces[x].as_ref().is_some_and(|y| y.len() != 4) {
                                    groups.push(vec![fi, g, h, x]);
                                }
                            }
                        }
                    }
                }
            }
            let mut done = false;
            for grp in groups {
                let fs: Vec<&Vec<usize>> = grp.iter().filter_map(|&g| faces[g].as_ref()).collect();
                if fs.len() != grp.len() {
                    continue;
                }
                let Some((poly, inner)) = union_polygon(&fs) else { continue };
                let n = poly.len();
                if n % 2 != 0 || !(6..=12).contains(&n) || inner.len() != grp.len() - 1 || inner.iter().any(|e| tr.feat.contains(e)) {
                    continue;
                }
                let before_faces: i64 = fs.iter().map(|f| bad(f.len() as i64)).sum();
                let m = n / 2;
                let mut best: Option<(i64, i64, Vec<Vec<usize>>)> = None;
                for rot in 0..m {
                    let h = |i: isize| poly[((rot as isize + i).rem_euclid(n as isize)) as usize];
                    let rungs: Vec<Edge> = (1..m as isize - 1).map(|i| ek(h(i), h(-1 - i))).collect();
                    if rungs.iter().any(|r| !inner.contains(r) && ef.contains_key(r)) {
                        continue;
                    }
                    let quads: Vec<Vec<usize>> = (0..m as isize - 1).map(|i| vec![h(i), h(i + 1), h(-2 - i), h(-1 - i)]).collect();
                    if !quads.iter().all(|q| splits_validly(&q.iter().map(|&v| tr.v[v]).collect::<Vec<Vec3>>(), q.iter().fold(Vec3::ZERO, |a, &v| a + vn[v]))) {
                        continue;
                    }
                    let mut dv: std::collections::BTreeMap<usize, i64> = std::collections::BTreeMap::new();
                    for e in &inner {
                        *dv.entry(e.0).or_default() -= 1;
                        *dv.entry(e.1).or_default() -= 1;
                    }
                    for r in &rungs {
                        *dv.entry(r.0).or_default() += 1;
                        *dv.entry(r.1).or_default() += 1;
                    }
                    let gain: i64 = before_faces + dv.iter().map(|(&v, &d)| bad(val[v]) - bad(val[v] + d)).sum::<i64>();
                    let dev: i64 = dv.iter().map(|(&v, &d)| (val[v] + d - 4).abs() - (val[v] - 4).abs()).sum();
                    if (gain > 0 || (gain == 0 && dev < 0)) && best.as_ref().is_none_or(|b| (gain, -dev) > (b.0, -b.1)) {
                        best = Some((gain, dev, quads));
                    }
                }
                let Some((_, _, quads)) = best else { continue };
                for &g in &grp {
                    let f = faces[g].take().expect("present");
                    for k in 0..f.len() {
                        let ke = ek(f[k], f[(k + 1) % f.len()]);
                        if let Some(l) = ef.get_mut(&ke) {
                            l.retain(|&x| x != g);
                            if l.is_empty() {
                                ef.remove(&ke);
                                val[ke.0] -= 1;
                                val[ke.1] -= 1;
                            }
                        }
                    }
                }
                for q in quads {
                    let ni = faces.len();
                    for k in 0..4 {
                        let ke = ek(q[k], q[(k + 1) % 4]);
                        let l = ef.entry(ke).or_default();
                        if l.is_empty() {
                            val[ke.0] += 1;
                            val[ke.1] += 1;
                        }
                        l.push(ni);
                    }
                    faces.push(Some(q));
                }
                changed += 1;
                done = true;
                break;
            }
            let _ = done;
            fi += 1;
        }
        if changed == 0 {
            break;
        }
    }
    faces.into_iter().flatten().collect()
}

/// The polygon splits at its centre into quads that do not cross themselves: it faces the
/// surface's way `up` (within 60 degrees), is star-shaped from the centre (every edge seen at 6
/// degrees or more) and no corner is reflex by more than about 30 degrees (the relaxation after
/// the split evens such corners out).
fn splits_validly(pts: &[Vec3], up: Vec3) -> bool {
    let k = pts.len();
    let n = (0..k).fold(Vec3::ZERO, |acc, i| acc + pts[i].cross(pts[(i + 1) % k]));
    if n.dot(up) <= 0.5 * n.len() * up.len() {
        return false;
    }
    let c = pts.iter().fold(Vec3::ZERO, |a, &p| a + p) / k as f64;
    (0..k).all(|i| {
        let (u, w) = (pts[i] - c, pts[(i + 1) % k] - c);
        let (a, b) = (pts[i] - pts[(i + k - 1) % k], pts[(i + 1) % k] - pts[i]);
        u.cross(w).dot(n) > 0.1 * u.len() * w.len() * n.len() && a.cross(b).dot(n) > -0.5 * a.len() * b.len() * n.len()
    })
}

/// Splitting the polygon at its centroid (corner, edge midpoint, centre, edge midpoint) gives
/// quads that all face the polygon's way.
fn centre_splits(pts: &[Vec3]) -> bool {
    let k = pts.len();
    let n = (0..k).fold(Vec3::ZERO, |acc, i| acc + pts[i].cross(pts[(i + 1) % k]));
    let c = pts.iter().fold(Vec3::ZERO, |a, &p| a + p) / k as f64;
    let up = |a: Vec3, b: Vec3, d: Vec3| {
        let t = (b - a).cross(d - a);
        t.dot(n) > 0.05 * t.len() * n.len()
    };
    (0..k).all(|i| {
        let (p, m, q) = (pts[i], (pts[i] + pts[(i + 1) % k]) * 0.5, (pts[i] + pts[(i + k - 1) % k]) * 0.5);
        (up(p, m, c) && up(p, c, q)) || (up(m, c, q) && up(p, m, q))
    })
}

/// The polygon `f` (corners at `pts`) cut into triangles, best-shaped convex ear first.
fn ears(f: &[usize], pts: &[Vec3]) -> Vec<Vec<usize>> {
    let k = pts.len();
    let n = (0..k).fold(Vec3::ZERO, |acc, i| acc + pts[i].cross(pts[(i + 1) % k]));
    let mut idx: Vec<usize> = (0..k).collect();
    let mut out = Vec::new();
    while idx.len() > 3 {
        let m = idx.len();
        let score = |j: usize| {
            let (a, b, c) = (pts[idx[(j + m - 1) % m]], pts[idx[j]], pts[idx[(j + 1) % m]]);
            let t = (c - b).cross(a - b);
            if t.dot(n) <= 0.0 {
                return f64::NEG_INFINITY;
            }
            // No other corner inside the ear.
            let inside = idx.iter().any(|&o| {
                let p = pts[o];
                o != idx[(j + m - 1) % m] && o != idx[j] && o != idx[(j + 1) % m] && (b - a).cross(p - a).dot(n) > 0.0 && (c - b).cross(p - b).dot(n) > 0.0 && (a - c).cross(p - c).dot(n) > 0.0
            });
            if inside {
                return f64::NEG_INFINITY;
            }
            t.len() / ((a - b).len_sq() + (c - b).len_sq() + (a - c).len_sq()).fmax(1e-300)
        };
        let j = (0..m).max_by(|&x, &y| score(x).total_cmp(&score(y)).then(y.cmp(&x))).unwrap_or(0);
        out.push(vec![f[idx[(j + m - 1) % m]], f[idx[j]], f[idx[(j + 1) % m]]]);
        idx.remove(j);
    }
    out.push(idx.iter().map(|&i| f[i]).collect());
    out
}

/// The polygon is convex enough to split into quads at its centre: every corner turns the same
/// way as the polygon (by at least about 6 degrees), so no split quad crosses itself.
fn splits_cleanly(pts: &[Vec3]) -> bool {
    let k = pts.len();
    let n = (0..k).fold(Vec3::ZERO, |acc, i| acc + pts[i].cross(pts[(i + 1) % k]));
    (0..k).all(|i| {
        let (a, b) = (pts[i] - pts[(i + k - 1) % k], pts[(i + 1) % k] - pts[i]);
        a.cross(b).dot(n) > 0.1 * a.len() * b.len() * n.len()
    })
}

/// A maximum-cardinality-leaning matching of the triangles: the greedy pairing in `cands`
/// order, then short augmenting paths (alternating free / paired triangles) that pair up
/// leftover triangles, each found by breadth-first search so the fewest pairs change.
fn augment_pairs(tr: &TriRemesher, cands: &[(f64, usize, usize, Edge)]) -> Vec<Vec<usize>> {
    const FREE: usize = usize::MAX;
    let n = tr.t.len();
    let mut adj: Vec<Vec<(usize, Edge)>> = vec![Vec::new(); n];
    for &(_, a, b, e) in cands {
        adj[a].push((b, e));
        adj[b].push((a, e));
    }
    let mut mate = vec![FREE; n];
    let mut medge: Vec<Edge> = vec![(0, 0); n];
    for &(_, a, b, e) in cands {
        if mate[a] == FREE && mate[b] == FREE {
            mate[a] = b;
            mate[b] = a;
            medge[a] = e;
            medge[b] = e;
        }
    }
    const MAX_NODES: usize = 64;
    for root in 0..n {
        if !tr.alive[root] || mate[root] != FREE {
            continue;
        }
        // BFS over even nodes; parent links rebuild the path.
        let mut parent: std::collections::BTreeMap<usize, (usize, Edge)> = std::collections::BTreeMap::new();
        let mut seen: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
        seen.insert(root);
        let mut queue = std::collections::VecDeque::from([root]);
        let mut found: Option<(usize, usize, Edge)> = None;
        'bfs: while let Some(x) = queue.pop_front() {
            for &(y, e) in &adj[x] {
                if seen.contains(&y) {
                    continue;
                }
                if mate[y] == FREE {
                    found = Some((x, y, e));
                    break 'bfs;
                }
                let z = mate[y];
                if seen.contains(&z) {
                    continue;
                }
                seen.insert(y);
                seen.insert(z);
                parent.insert(y, (x, e));
                queue.push_back(z);
            }
            if seen.len() > MAX_NODES {
                break;
            }
        }
        let Some((mut x, y, e)) = found else { continue };
        // Flip the path: y-x pair up, then x's old mate pairs with its parent, and so on.
        let (mut nb, mut ne) = (y, e);
        loop {
            let old = mate[x];
            mate[x] = nb;
            medge[x] = ne;
            mate[nb] = x;
            medge[nb] = ne;
            if x == root {
                break;
            }
            // x was reached as the mate of `old`, which hangs off its parent.
            let (px, pe) = parent[&old];
            nb = old;
            ne = pe;
            x = px;
        }
    }
    let mut faces = Vec::new();
    for t in 0..n {
        if !tr.alive[t] {
            continue;
        }
        match mate[t] {
            FREE => faces.push(tr.t[t].to_vec()),
            u if u > t => match quad_of(tr.t[t], tr.t[u], medge[t]).or_else(|| quad_of(tr.t[u], tr.t[t], medge[t])) {
                Some(q) => faces.push(q.to_vec()),
                None => {
                    faces.push(tr.t[t].to_vec());
                    faces.push(tr.t[u].to_vec());
                }
            },
            _ => {}
        }
    }
    faces
}

/// The quad `(a, c, b, d)` from triangles sharing edge `e`, in the triangles' winding.
fn quad_of(t1: [usize; 3], t2: [usize; 3], e: Edge) -> Option<[usize; 4]> {
    // Rotate t1 so that it reads (x, y, c) with {x, y} = e.
    let k = (0..3).find(|&k| ek(t1[k], t1[(k + 1) % 3]) == e)?;
    let (x, y, c) = (t1[k], t1[(k + 1) % 3], t1[(k + 2) % 3]);
    // t2 must hold y -> x.
    let j = (0..3).find(|&j| t2[j] == y && t2[(j + 1) % 3] == x)?;
    let d = t2[(j + 2) % 3];
    Some([x, d, y, c])
}

/// Per-vertex flags after the split: 0 free, 1 on a feature line, 2 fixed corner.
fn tr_feature_flags(m: &PolyMesh, sharp: Option<f64>, keep_boundary: bool, r: &Reference, l: f64) -> Vec<u8> {
    let mut flag = vec![0u8; m.verts.len()];
    let feats = feature_edges(m, sharp, keep_boundary);
    let mut cnt = vec![0usize; m.verts.len()];
    for (a, b) in feats {
        cnt[a] += 1;
        cnt[b] += 1;
    }
    for (v, c) in cnt.iter().enumerate() {
        flag[v] = match c {
            0 => 0,
            2 => 1,
            _ => 2,
        };
        if flag[v] != 0 && r.corner_near(m.verts[v], 1e-6 * l.fmax(1e-12)).is_some() {
            flag[v] = 2;
        }
    }
    flag
}

/// Tangential smoothing of the quad mesh on the reference, keeping corners and feature lines.
fn relax_quads(m: &mut PolyMesh, r: &Reference, flag: &[u8], iterations: usize) {
    let n = m.verts.len();
    let mut nb: Vec<Vec<usize>> = vec![Vec::new(); n];
    for f in &m.faces {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            nb[a].push(b);
            nb[b].push(a);
        }
    }
    for l in nb.iter_mut() {
        l.sort_unstable();
        l.dedup();
    }
    let mut vfaces: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (fi, f) in m.faces.iter().enumerate() {
        for &v in &f.verts {
            vfaces[v].push(fi);
        }
    }
    let fnormal = |m: &PolyMesh, fi: usize, v: usize, q: Vec3| -> Vec3 {
        let f = &m.faces[fi].verts;
        let k = f.len();
        let mut s = Vec3::ZERO;
        for i in 0..k {
            let a = if f[i] == v { q } else { m.verts[f[i]] };
            let b = if f[(i + 1) % k] == v { q } else { m.verts[f[(i + 1) % k]] };
            s += a.cross(b);
        }
        s
    };
    for _ in 0..iterations {
        for v in 0..n {
            if flag[v] == 2 || nb[v].is_empty() {
                continue;
            }
            let p = m.verts[v];
            // A move folds when a face turns by more than 60 degrees or stops being convex (every
            // corner must turn the same way as the face).
            let folds = |m: &PolyMesh, q: Vec3| {
                !vfaces[v].iter().all(|&f| {
                    let (a, b) = (fnormal(m, f, v, p), fnormal(m, f, v, q));
                    if a.dot(b) <= 0.5 * a.len() * b.len() {
                        return false;
                    }
                    let fv = &m.faces[f].verts;
                    let k = fv.len();
                    let at = |i: usize| if fv[i % k] == v { q } else { m.verts[fv[i % k]] };
                    (0..k).all(|i| {
                        let (x, y, z) = (at(i + k - 1), at(i), at(i + 1));
                        (y - x).cross(z - y).dot(b) > 0.0
                    })
                })
            };
            let q = if flag[v] == 1 {
                let fnb: Vec<usize> = nb[v].iter().copied().filter(|&w| flag[w] != 0).collect();
                if fnb.len() != 2 {
                    continue;
                }
                let c = (m.verts[fnb[0]] + m.verts[fnb[1]]) * 0.5;
                let moved = p + (c - p) * 0.5;
                r.project_feature(moved).unwrap_or(moved)
            } else {
                let c = nb[v].iter().fold(Vec3::ZERO, |a, &w| a + m.verts[w]) / nb[v].len() as f64;
                let nrm = vfaces[v].iter().fold(Vec3::ZERO, |a, &f| a + fnormal(m, f, v, p)).normalized();
                let d = c - p;
                // The tangential move, or failing that just the projection of the vertex itself
                // (split midpoints start on chords, inside curved surfaces).
                let moved = r.project_along(p + (d - nrm * d.dot(nrm)) * 0.5, nrm).filter(|q| !folds(m, *q));
                match moved.or_else(|| r.project_along(p, nrm)) {
                    Some(q) => q,
                    None => continue,
                }
            };
            if !folds(m, q) {
                m.verts[v] = q;
            } else if let Some(h) = [0.5, 0.25].into_iter().map(|t| p + (q - p) * t).find(|h| flag[v] == 0 && !folds(m, *h)) {
                // Part of the way: a move that would fold the full way still gets closer.
                m.verts[v] = h;
            }
        }
    }
}

/// Symmetric remesh: remesh the half on the positive side as a surface whose cut edge stays on
/// the plane, then mirror it and weld the seam.
fn symmetric(mesh: &PolyMesh, o: &QuadOpts, ax: usize, op_id: u32) -> Result<(PolyMesh, QuadReport), String> {
    let normal = [Vec3::X, Vec3::Y, Vec3::Z][ax];
    let half = crate::remesh::bisect_mesh(mesh, normal, 0.0, true, op_id).map_err(|e| format!("symmetry: {e}"))?;
    // Remove the cap faces lying on the plane: the half becomes a surface with its seam open.
    let comp = |p: Vec3| [p.x, p.y, p.z][ax];
    let bb = mesh.aabb().size().len().fmax(1e-9);
    let mut open = half.clone();
    open.faces.retain(|f| !f.verts.iter().all(|&v| comp(half.verts[v]).abs() < 1e-9 * bb));
    open.compact_unused_verts();
    open.surface = true;
    let faces = (o.faces / 2).max(6);
    let reference = Reference::new(&open, o.sharp_deg, true);
    let whole = Reference::new(mesh, o.sharp_deg, o.keep_boundary);
    let finalize = |q: PolyMesh, l: f64| mirror_weld(mesh, q, ax, bb, l, op_id, &whole);
    // Points of the mirrored half map back onto the remeshed one.
    let side = |p: Vec3| match ax {
        0 => Vec3::new(p.x.abs(), p.y, p.z),
        1 => Vec3::new(p.x, p.y.abs(), p.z),
        _ => Vec3::new(p.x, p.y, p.z.abs()),
    };
    hybrid(&Job { src: &open, faces, copies: 2, sharp: o.sharp_deg, keep_boundary: true, seed: o.seed, reference: &reference, whole: &whole, side: &side, op_id, finalize: &finalize })
}

/// Snaps the open seam of a remeshed half onto the plane, mirrors it and welds the seam.
fn mirror_weld(mesh: &PolyMesh, mut q: PolyMesh, ax: usize, bb: f64, l: f64, op_id: u32, whole: &Reference) -> Result<(PolyMesh, QuadReport), Fail> {
    let comp = |p: Vec3| [p.x, p.y, p.z][ax];
    // Snap the seam onto the plane, mirror, weld.
    let seam: HashSet<usize> = feature_edges(&q, None, true).into_iter().flat_map(|(a, b)| [a, b]).filter(|&v| comp(q.verts[v]).abs() < 1e-3 * bb).collect();
    for &v in &seam {
        match ax {
            0 => q.verts[v].x = 0.0,
            1 => q.verts[v].y = 0.0,
            _ => q.verts[v].z = 0.0,
        }
    }
    let n0 = q.verts.len();
    let mut full = q.clone();
    let mut map = vec![0usize; n0];
    for (v, slot) in map.iter_mut().enumerate() {
        if seam.contains(&v) {
            *slot = v;
        } else {
            let mut p = q.verts[v];
            match ax {
                0 => p.x = -p.x,
                1 => p.y = -p.y,
                _ => p.z = -p.z,
            }
            *slot = full.add_vert(p);
        }
    }
    for f in &q.faces {
        let mut vs: Vec<usize> = f.verts.iter().map(|&v| map[v]).collect();
        vs.reverse();
        full.add_face(vs, op_id, Some("quad_remesh"));
    }
    full.surface = mesh.surface;
    finish_at(mesh, full, l, whole)
}

/// The part must be mirror-symmetric (within 1e-6 of its size) about the plane `axis = 0`.
fn check_symmetric(mesh: &PolyMesh, ax: usize) -> Result<(), String> {
    let r = Reference::new(mesh, None, false);
    let tol = 1e-6 * mesh.aabb().size().len().fmax(1e-9);
    let mirrored = |p: Vec3| match ax {
        0 => Vec3::new(-p.x, p.y, p.z),
        1 => Vec3::new(p.x, -p.y, p.z),
        _ => Vec3::new(p.x, p.y, -p.z),
    };
    if mesh.verts.iter().any(|p| r.distance(mirrored(*p)) > tol) {
        return Err(format!("symmetry needs a part that is mirror-symmetric about {} = 0", ["x", "y", "z"][ax]));
    }
    Ok(())
}



