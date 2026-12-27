//! Multiresolution (parity backlog G14, Blender's Multires modifier).
//!
//! A [`Multires`] stack keeps a base cage, a number of Catmull-Clark (or simple) subdivision
//! levels and the displacement of the top level, stored per vertex in the local frame (normal and
//! tangent) of the smooth subdivided cage. As in Blender, the smooth surface of a Catmull-Clark
//! stack is the limit surface: every level shows its vertices at the limit positions (the
//! subdivision's own points moved by the limit masks), plus the displacement. Any level can be shown as an ordinary part; when the
//! shown level was edited (displace, sculpt, transform: anything that keeps its topology) the
//! change is folded into the stack before the next multires operation: edits at level `k >= 1`
//! are carried to the top level by linear subdivision, edits at level 0 move the cage and the
//! details ride along in their local frames.
//!
//! Vertex numbering follows the subdivision: level `k + 1` keeps the vertices of level `k` first,
//! then one vertex per edge (in first-seen order), then one per face, so every level's vertices
//! are a prefix of the next level's.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::hash::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// Most levels a stack can hold.
pub const MAX_LEVELS: usize = 6;
/// Most faces the top level may have.
pub const MAX_TOP_FACES: usize = 2_000_000;

type Edge = (usize, usize);

/// One subdivision step's topology.
#[derive(Debug, Clone)]
struct Step {
    /// Vertices before the step.
    nv: usize,
    /// Edges in first-seen order; edge point `i` is vertex `nv + i`.
    edges: Vec<Edge>,
    edge_faces: Vec<Vec<usize>>,
    /// Faces before the step (face point `f` is vertex `nv + edges.len() + f`).
    faces: Vec<Vec<usize>>,
    /// Faces after the step, with the index of their parent face.
    out_faces: Vec<(Vec<usize>, usize)>,
}

impl Step {
    fn new(nv: usize, faces: &[Vec<usize>]) -> Step {
        let mut index: HashMap<Edge, usize> = HashMap::default();
        let mut edges = Vec::new();
        let mut edge_faces: Vec<Vec<usize>> = Vec::new();
        for (fi, f) in faces.iter().enumerate() {
            let n = f.len();
            for k in 0..n {
                let e = edge_key(f[k], f[(k + 1) % n]);
                let i = *index.entry(e).or_insert_with(|| {
                    edges.push(e);
                    edge_faces.push(Vec::new());
                    edges.len() - 1
                });
                edge_faces[i].push(fi);
            }
        }
        let ne = edges.len();
        let mut out_faces = Vec::new();
        for (fi, f) in faces.iter().enumerate() {
            let n = f.len();
            let fp = nv + ne + fi;
            for k in 0..n {
                let e_next = nv + index[&edge_key(f[k], f[(k + 1) % n])];
                let e_prev = nv + index[&edge_key(f[(k + n - 1) % n], f[k])];
                out_faces.push((vec![f[k], e_next, fp, e_prev], fi));
            }
        }
        Step { nv, edges, edge_faces, faces: faces.to_vec(), out_faces }
    }

    fn nv_out(&self) -> usize {
        self.nv + self.edges.len() + self.faces.len()
    }

    /// Linear subdivision of per-vertex values (positions or offsets).
    fn linear(&self, p: &[Vec3]) -> Vec<Vec3> {
        let mut out = p[..self.nv].to_vec();
        out.extend(self.edges.iter().map(|&(a, b)| (p[a] + p[b]) * 0.5));
        out.extend(self.faces.iter().map(|f| f.iter().fold(Vec3::ZERO, |s, &v| s + p[v]) / f.len() as f64));
        out
    }

    /// Catmull-Clark positions (open boundaries as cubic B-spline curves, boundary corners too,
    /// like Blender's default "Boundary Smooth: All"; non-manifold vertices kept).
    fn catmull_clark(&self, p: &[Vec3]) -> Vec<Vec3> {
        self.catmull_clark_sharp(p, None)
    }

    /// Catmull-Clark with infinitely sharp `sharp` edges (midpoint edge points; crease rule
    /// `(e0 + 6 v + e1) / 8` at vertices on two sharp edges; corners on three or more stay).
    fn catmull_clark_sharp(&self, p: &[Vec3], sharp: Option<&HashSet<Edge>>) -> Vec<Vec3> {
        let is_sharp = |e: &Edge| sharp.is_some_and(|s| s.contains(e));
        let fp: Vec<Vec3> = self.faces.iter().map(|f| f.iter().fold(Vec3::ZERO, |s, &v| s + p[v]) / f.len() as f64).collect();
        let ep: Vec<Vec3> = self
            .edges
            .iter()
            .zip(&self.edge_faces)
            .map(|(&(a, b), fs)| if fs.len() == 2 && !is_sharp(&(a, b)) { (p[a] + p[b] + fp[fs[0]] + fp[fs[1]]) * 0.25 } else { (p[a] + p[b]) * 0.5 })
            .collect();
        // Per vertex: sum of adjacent face points, edge midpoints, boundary neighbours.
        let mut fsum = vec![Vec3::ZERO; self.nv];
        let mut fcount = vec![0usize; self.nv];
        for (fi, f) in self.faces.iter().enumerate() {
            for &v in f {
                fsum[v] += fp[fi];
                fcount[v] += 1;
            }
        }
        let mut msum = vec![Vec3::ZERO; self.nv];
        let mut ecount = vec![0usize; self.nv];
        let mut bnb: Vec<Vec<usize>> = vec![Vec::new(); self.nv];
        let mut snb: Vec<Vec<usize>> = vec![Vec::new(); self.nv];
        for (&(a, b), fs) in self.edges.iter().zip(&self.edge_faces) {
            if is_sharp(&(a, b)) {
                snb[a].push(b);
                snb[b].push(a);
            }
            let m = (p[a] + p[b]) * 0.5;
            msum[a] += m;
            msum[b] += m;
            ecount[a] += 1;
            ecount[b] += 1;
            if fs.len() == 1 {
                bnb[a].push(b);
                bnb[b].push(a);
            }
        }
        let mut out: Vec<Vec3> = (0..self.nv)
            .map(|v| {
                if ecount[v] == 0 {
                    return p[v];
                }
                if snb[v].len() >= 2 && bnb[v].is_empty() {
                    return if snb[v].len() == 2 { (p[snb[v][0]] + p[v] * 6.0 + p[snb[v][1]]) / 8.0 } else { p[v] };
                }
                if !bnb[v].is_empty() {
                    return if bnb[v].len() == 2 { (p[bnb[v][0]] + p[v] * 6.0 + p[bnb[v][1]]) / 8.0 } else { p[v] };
                }
                let n = ecount[v] as f64;
                let q = fsum[v] / fcount[v] as f64;
                let r = msum[v] / n;
                (q + r * 2.0 + p[v] * (n - 3.0)) / n
            })
            .collect();
        out.extend(ep);
        out.extend(fp);
        out
    }
}

/// The steps from the base up to `levels`.
fn steps(base: &PolyMesh, levels: usize) -> Vec<Step> {
    let mut faces: Vec<Vec<usize>> = base.faces.iter().map(|f| f.verts.to_vec()).collect();
    let mut nv = base.verts.len();
    let mut out = Vec::with_capacity(levels);
    for _ in 0..levels {
        let s = Step::new(nv, &faces);
        nv = s.nv_out();
        faces = s.out_faces.iter().map(|(f, _)| f.clone()).collect();
        out.push(s);
    }
    out
}

/// Catmull-Clark limit positions of the vertices of a subdivided level (all faces quads): the
/// quad mask `(n^2 v + 4 sum(e) + sum(d)) / (n (n + 5))` inside, the cubic B-spline mask
/// `(e0 + 4 v + e1) / 6` along open boundaries; non-manifold vertices stay.
fn limit_positions(p: &[Vec3], faces: &[Vec<usize>]) -> Vec<Vec3> {
    limit_positions_sharp(p, faces, None)
}

/// [`limit_positions`] with infinitely sharp `sharp` edges: the B-spline mask along two sharp
/// edges, corners (three or more) stay.
fn limit_positions_sharp(p: &[Vec3], faces: &[Vec<usize>], sharp: Option<&HashSet<Edge>>) -> Vec<Vec3> {
    let n = p.len();
    // Ordered: the sums below must add up in the same order on every run.
    let mut edge_count: std::collections::BTreeMap<Edge, u32> = std::collections::BTreeMap::new();
    let mut esum = vec![Vec3::ZERO; n];
    let mut dsum = vec![Vec3::ZERO; n];
    let mut valence = vec![0usize; n];
    let mut quads = vec![0usize; n];
    let mut other = vec![false; n];
    for f in faces {
        let k = f.len();
        for i in 0..k {
            *edge_count.entry(edge_key(f[i], f[(i + 1) % k])).or_insert(0) += 1;
            if k == 4 {
                dsum[f[i]] += p[f[(i + 2) % 4]];
                quads[f[i]] += 1;
            } else {
                other[f[i]] = true;
            }
        }
    }
    let mut bnb: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut snb: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut bad = vec![false; n];
    for (&(a, b), &c) in &edge_count {
        if sharp.is_some_and(|s| s.contains(&(a, b))) {
            snb[a].push(b);
            snb[b].push(a);
        }
        esum[a] += p[b];
        esum[b] += p[a];
        valence[a] += 1;
        valence[b] += 1;
        match c {
            1 => {
                bnb[a].push(b);
                bnb[b].push(a);
            }
            2 => {}
            _ => {
                bad[a] = true;
                bad[b] = true;
            }
        }
    }
    (0..n)
        .map(|v| {
            if bad[v] || valence[v] == 0 || other[v] {
                return p[v];
            }
            if snb[v].len() >= 2 && bnb[v].is_empty() {
                return if snb[v].len() == 2 { (p[snb[v][0]] + p[v] * 4.0 + p[snb[v][1]]) / 6.0 } else { p[v] };
            }
            if !bnb[v].is_empty() {
                return if bnb[v].len() == 2 { (p[bnb[v][0]] + p[v] * 4.0 + p[bnb[v][1]]) / 6.0 } else { p[v] };
            }
            let k = valence[v] as f64;
            if quads[v] != valence[v] {
                return p[v];
            }
            (p[v] * (k * k) + esum[v] * 4.0 + dsum[v]) / (k * (k + 5.0))
        })
        .collect()
}

fn topo_hash(nv: usize, faces: impl Iterator<Item = Vec<usize>>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    nv.hash(&mut h);
    for f in faces {
        f.hash(&mut h);
    }
    h.finish()
}

fn mesh_topo_hash(m: &PolyMesh) -> u64 {
    topo_hash(m.verts.len(), m.faces.iter().map(|f| f.verts.to_vec()))
}

/// Per-vertex frames (tangent, bitangent, normal) of a polygon mesh given as positions + faces.
fn frames(p: &[Vec3], faces: &[Vec<usize>]) -> Vec<[Vec3; 3]> {
    let mut n = vec![Vec3::ZERO; p.len()];
    let mut first: Vec<Option<usize>> = vec![None; p.len()];
    for f in faces {
        let k = f.len();
        let mut fnrm = Vec3::ZERO;
        for i in 0..k {
            fnrm += p[f[i]].cross(p[f[(i + 1) % k]]);
        }
        for i in 0..k {
            n[f[i]] += fnrm;
            if first[f[i]].is_none() {
                first[f[i]] = Some(f[(i + 1) % k]);
            }
        }
    }
    (0..p.len())
        .map(|v| {
            let nn = n[v].normalized();
            let dir = first[v].map(|w| p[w] - p[v]).unwrap_or(Vec3::X);
            let mut t = dir - nn * dir.dot(nn);
            if t.len() < 1e-12 {
                t = if nn.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
                t = t - nn * t.dot(nn);
            }
            let t = t.normalized();
            [t, nn.cross(t), nn]
        })
        .collect()
}

/// Blender's Simple multires levels: level 1 is the linear subdivision (face centres and edge
/// midpoints); every further level is the Catmull-Clark limit of the level below with the base
/// cage's edges infinitely sharp (`multires_reshape_smooth_object_grids(Simple)`), so points slide
/// within each base face. Lower levels show the top level's values at their own vertices.
fn simple_levels(base: &[Vec3], st: &[Step], upto: usize) -> Vec<Vec3> {
    let mut p = base.to_vec();
    let mut sharp: HashSet<Edge> = st.first().map(|s| s.edges.iter().copied().collect()).unwrap_or_default();
    for (j, s) in st.iter().enumerate() {
        p = if j == 0 { s.linear(&p) } else { s.catmull_clark_sharp(&p, Some(&sharp)) };
        let mut next = crate::hash::set_for(sharp.len() * 2);
        for (i, e) in s.edges.iter().enumerate() {
            if sharp.contains(e) {
                next.insert(edge_key(e.0, s.nv + i));
                next.insert(edge_key(s.nv + i, e.1));
            }
        }
        sharp = next;
        if j > 0 {
            let faces: Vec<Vec<usize>> = s.out_faces.iter().map(|(f, _)| f.clone()).collect();
            p = limit_positions_sharp(&p, &faces, Some(&sharp));
        }
    }
    let n = if upto == 0 { base.len() } else { st[upto - 1].nv_out() };
    p.truncate(n);
    p
}

/// Subdivided positions of `base` at level `upto` (`limit`: moved onto the limit surface).
fn smooth_of(base: &[Vec3], st: &[Step], upto: usize, simple: bool, limit: bool) -> Vec<Vec3> {
    if simple && limit {
        return simple_levels(base, st, upto);
    }
    let mut p = base.to_vec();
    for s in &st[..upto] {
        p = if simple { s.linear(&p) } else { s.catmull_clark(&p) };
    }
    if !simple && limit && upto > 0 {
        let faces: Vec<Vec<usize>> = st[upto - 1].out_faces.iter().map(|(f, _)| f.clone()).collect();
        p = limit_positions(&p, &faces);
    }
    p
}

/// Fits cage positions (starting from `start`) so that their subdivision reproduces `target`
/// (vertex for vertex, level `levels`): `Some` only when the fit is exact, i.e. `target` is such a
/// subdivision.
fn fit_exact(start: &[Vec3], st: &[Step], levels: usize, limit: bool, target: &[Vec3], scale: f64) -> Option<Vec<Vec3>> {
    let n0 = start.len();
    let mut cage = start.to_vec();
    for _ in 0..200 {
        let s = smooth_of(&cage, st, levels, false, limit);
        let mut worst: f64 = 0.0;
        for i in 0..n0 {
            let d = target[i] - s[i];
            worst = worst.fmax(d.len());
            cage[i] += d;
        }
        if !worst.is_finite() || worst > 10.0 * scale {
            return None;
        }
        if worst < 1e-11 * scale {
            break;
        }
    }
    let s = smooth_of(&cage, st, levels, false, limit);
    s.iter().zip(target).all(|(a, b)| (*a - *b).len() <= 1e-8 * scale).then_some(cage)
}

/// A multiresolution stack.
#[derive(Debug, Clone)]
pub struct Multires {
    /// The base cage (level 0), without a stack of its own.
    pub base: PolyMesh,
    pub levels: usize,
    /// Simple (linear) subdivision instead of Catmull-Clark.
    pub simple: bool,
    /// Displacement of every top-level vertex in its local frame (tangent, bitangent, normal).
    disp: Vec<Vec3>,
    /// The level the part shows, and its topology hash and positions when it was produced.
    pub level: usize,
    shown_hash: u64,
    shown: Vec<Vec3>,
}

impl Multires {
    /// A new stack over `mesh` with `levels` levels and no displacement.
    pub fn new(mesh: &PolyMesh, levels: usize, simple: bool) -> Result<Multires, String> {
        if levels == 0 || levels > MAX_LEVELS {
            return Err(format!("levels must be 1..={MAX_LEVELS} (got {levels})"));
        }
        if mesh.faces.is_empty() {
            return Err("empty part".into());
        }
        let quads_after_one: usize = mesh.faces.iter().map(|f| f.verts.len()).sum();
        let top = quads_after_one.saturating_mul(4usize.saturating_pow(levels as u32 - 1));
        if top > MAX_TOP_FACES {
            return Err(format!("{levels} levels would make {top} faces (limit {MAX_TOP_FACES}); use fewer levels"));
        }
        let mut base = mesh.clone();
        base.multires = None;
        let st = steps(&base, levels);
        let n_top = st.last().map(|s| s.nv_out()).unwrap_or(base.verts.len());
        let mut m = Multires { base, levels, simple, disp: vec![Vec3::ZERO; n_top], level: levels, shown_hash: 0, shown: Vec::new() };
        m.shown = m.positions_at(levels, &st);
        Ok(m)
    }

    /// The undisplaced surface at level `upto`: the linear subdivision (simple) or the
    /// Catmull-Clark limit positions.
    fn smooth(&self, st: &[Step], upto: usize) -> Vec<Vec3> {
        smooth_of(&self.base.verts, st, upto, self.simple, true)
    }

    fn top_faces(&self, st: &[Step]) -> Vec<Vec<usize>> {
        match st.last() {
            Some(s) => s.out_faces.iter().map(|(f, _)| f.clone()).collect(),
            None => self.base.faces.iter().map(|f| f.verts.to_vec()).collect(),
        }
    }

    /// Top-level positions: the smooth subdivision plus the displacement.
    fn top(&self, st: &[Step]) -> Vec<Vec3> {
        let s = self.smooth(st, self.levels);
        let fr = frames(&s, &self.top_faces(st));
        s.iter().zip(&fr).zip(&self.disp).map(|((p, f), d)| *p + f[0] * d.x + f[1] * d.y + f[2] * d.z).collect()
    }

    fn set_top(&mut self, st: &[Step], t: &[Vec3]) {
        let s = self.smooth(st, self.levels);
        let fr = frames(&s, &self.top_faces(st));
        self.disp = t.iter().zip(&s).zip(&fr).map(|((t, s), f)| {
            let d = *t - *s;
            Vec3::new(d.dot(f[0]), d.dot(f[1]), d.dot(f[2]))
        }).collect();
    }

    /// Positions shown at level `k`: the cage at 0, the top-level surface at its vertices above.
    fn positions_at(&self, k: usize, st: &[Step]) -> Vec<Vec3> {
        if k == 0 {
            return self.base.verts.clone();
        }
        let n = st[k - 1].nv_out();
        self.top(st)[..n].to_vec()
    }

    /// `cur` is the shown level, possibly edited: the same vertices (same order) and every edge of
    /// the shown faces still present (operations may triangulate the faces).
    pub fn matches(&self, cur: &PolyMesh) -> bool {
        if cur.verts.len() != self.shown.len() {
            return false;
        }
        if mesh_topo_hash(cur) == self.shown_hash {
            return true;
        }
        let faces: Vec<Vec<usize>> = if self.level == 0 {
            self.base.faces.iter().map(|f| f.verts.to_vec()).collect()
        } else {
            steps(&self.base, self.level).pop().map(|s| s.out_faces.into_iter().map(|(f, _)| f).collect()).unwrap_or_default()
        };
        let mut have = crate::hash::HashSet::default();
        for f in &cur.faces {
            let k = f.verts.len();
            for i in 0..k {
                have.insert(edge_key(f.verts[i], f.verts[(i + 1) % k]));
            }
        }
        faces.iter().all(|f| (0..f.len()).all(|i| have.contains(&edge_key(f[i], f[(i + 1) % f.len()]))))
    }

    /// How far `cur` moved from the shown level (sum of squared vertex moves); for picking the
    /// right stack when several match.
    pub fn moved(&self, cur: &PolyMesh) -> f64 {
        cur.verts.iter().zip(&self.shown).map(|(a, b)| (*a - *b).len_sq()).sum()
    }

    /// Folds edits of the shown level into the stack. `Ok(true)` when something changed.
    pub fn sync(&mut self, cur: &PolyMesh) -> Result<bool, String> {
        if !self.matches(cur) {
            return Err("the part's topology changed since its multires level was shown (an operation added or removed elements); multires_apply() keeps the current shape, or start again with multires(levels)".into());
        }
        let delta: Vec<Vec3> = cur.verts.iter().zip(&self.shown).map(|(a, b)| *a - *b).collect();
        let scale = self.base.aabb().size().len().fmax(1e-12);
        if delta.iter().all(|d| d.len() <= 1e-12 * scale) {
            return Ok(false);
        }
        let st = steps(&self.base, self.levels);
        if self.level == 0 {
            for (p, d) in self.base.verts.iter_mut().zip(&delta) {
                *p += *d;
            }
        } else {
            let mut up = delta;
            for s in &st[self.level..] {
                up = s.linear(&up);
            }
            let t: Vec<Vec3> = self.top(&st).iter().zip(&up).map(|(a, b)| *a + *b).collect();
            self.set_top(&st, &t);
        }
        self.shown = cur.verts.clone();
        Ok(true)
    }

    /// The part at level `k` (0 = cage, `levels` = full detail), carrying this stack.
    pub fn mesh_at(&self, k: usize, op_id: u32) -> Result<PolyMesh, String> {
        if k > self.levels {
            return Err(format!("level {k} is above the stack's {} levels", self.levels));
        }
        let st = steps(&self.base, self.levels);
        let mut out;
        if k == 0 {
            out = self.base.clone();
        } else {
            out = PolyMesh::new();
            out.materials = self.base.materials.clone();
            out.surface = self.base.surface;
            out.smooth_angle_deg = self.base.smooth_angle_deg;
            out.verts = self.positions_at(k, &st);
            // Parent base face of every face at level k.
            let mut parent: Vec<usize> = (0..self.base.faces.len()).collect();
            for s in &st[..k] {
                parent = s.out_faces.iter().map(|&(_, p)| parent[p]).collect();
            }
            for ((f, _), &pf) in st[k - 1].out_faces.iter().zip(&parent) {
                let src = &self.base.faces[pf];
                let fid = out.add_face(f.clone(), op_id, None);
                out.faces[fid].mat_id = src.mat_id;
                out.faces[fid].tags = src.tags.clone();
            }
        }
        let mut stack = self.clone();
        stack.level = k;
        stack.shown_hash = mesh_topo_hash(&out);
        stack.shown = out.verts.clone();
        out.multires = Some(std::sync::Arc::new(stack));
        crate::element_ops::check_valid("multires", &out)?;
        Ok(out)
    }

    /// Carry the stored layers (UV maps, seams, attributes) of `input`, a part showing level
    /// `j <= k` of this stack's topology, onto `out` (level `k`) through the subdivision steps
    /// with subsurf's bilinear rule, as Blender's Multires subdivides UVs like Subdivision
    /// Surface. `false` (nothing written; the position carry applies) when `input` shows no
    /// level of this stack.
    pub fn carry_layers(&self, input: &PolyMesh, k: usize, out: &mut PolyMesh) -> bool {
        use crate::attr_tools::{carry_subdivided, VertSrc};
        if !crate::attributes::valid(input) || k == 0 || k > self.levels {
            return false;
        }
        let st = steps(&self.base, self.levels);
        let same = |nv: usize, faces: &mut dyn Iterator<Item = &[usize]>| {
            input.verts.len() == nv && {
                let mut n = 0;
                let ok = faces.zip(&input.faces).all(|(a, b)| {
                    n += 1;
                    a == b.verts.as_slice()
                });
                ok && n == input.faces.len()
            }
        };
        let Some(j) = (0..k).find(|&j| {
            if j == 0 {
                same(self.base.verts.len(), &mut self.base.faces.iter().map(|f| f.verts.as_slice()))
            } else {
                same(st[j - 1].nv_out(), &mut st[j - 1].out_faces.iter().map(|(f, _)| f.as_slice()))
            }
        }) else {
            return false;
        };
        let mut cur = input.clone();
        let mut layers = input.attrs.layers.clone();
        for s in &st[j..k] {
            let mut child = PolyMesh::new();
            child.verts = vec![Vec3::ZERO; s.nv_out()];
            let mut face_src = Vec::with_capacity(s.out_faces.len());
            let mut seen = vec![0usize; s.faces.len()];
            for (f, pf) in &s.out_faces {
                child.add_face(f.clone(), 0, None);
                face_src.push((*pf, seen[*pf]));
                seen[*pf] += 1;
            }
            let mut vert_src: Vec<VertSrc> = (0..s.nv).map(VertSrc::Vert).collect();
            vert_src.extend(s.edges.iter().map(|&(a, b)| VertSrc::Edge(a, b)));
            vert_src.extend((0..s.faces.len()).map(VertSrc::Face));
            layers = carry_subdivided(&cur, &layers, &child, &vert_src, &face_src);
            cur = child;
        }
        if cur.faces.len() != out.faces.len() || cur.faces.iter().zip(&out.faces).any(|(a, b)| a.verts != b.verts) {
            return false;
        }
        out.attrs = crate::attributes::Attributes {
            topo: crate::marks::topo_hash(out),
            layers,
            bones: input.attrs.bones.clone(),
            shape_meta: input.attrs.shape_meta.clone(),
            vgroup_locks: input.attrs.vgroup_locks.clone(),
            touching: false,
        };
        true
    }

    /// Apply Base: moves the cage so that its smooth subdivision follows the detailed surface
    /// (the lower levels then show the sculpted shape); the top level is unchanged.
    pub fn apply_base(&mut self) {
        let st = steps(&self.base, self.levels);
        let t = self.top(&st);
        let n0 = self.base.verts.len();
        let scale = self.base.aabb().size().len().fmax(1e-12);
        // Inverse subdivision amplifies fine detail: stop at the last cage that is still a valid
        // part, or when the fit stops converging.
        let mut good = self.base.verts.clone();
        let mut prev = f64::INFINITY;
        for _ in 0..64 {
            let s = self.smooth(&st, self.levels);
            let mut worst: f64 = 0.0;
            for i in 0..n0 {
                let d = t[i] - s[i];
                worst = worst.fmax(d.len());
                self.base.verts[i] += d;
            }
            if worst > prev * 1.01 || crate::element_ops::check_valid("apply_base", &self.base).is_err() {
                self.base.verts = good;
                break;
            }
            good = self.base.verts.clone();
            prev = worst;
            if worst < 1e-10 * scale {
                break;
            }
        }
        self.set_top(&st, &t);
    }

    /// Rebuild Subdivisions: recovers a stack from a mesh made by subdividing a coarser one (up
    /// to `max_levels` levels). The cage is the coarsest level's vertices, or, when the mesh is
    /// exactly a Catmull-Clark subdivision (plain or limit), the original cage. Errors when not
    /// even one level can be undone.
    pub fn rebuild(mesh: &PolyMesh, max_levels: usize, op_id: u32) -> Result<Multires, String> {
        let _ = op_id;
        let mut stages = vec![{
            let mut m = mesh.clone();
            m.multires = None;
            m
        }];
        while stages.len() <= max_levels.min(MAX_LEVELS) {
            // Multires levels are all quads (a triangle 4-split is not a Catmull-Clark level).
            if stages.last().expect("stages starts with the base mesh").faces.iter().any(|f| f.verts.len() != 4) {
                break;
            }
            match crate::facetools::unsubdivide(stages.last().expect("stages starts with the base mesh"), 1) {
                Ok((m, _)) => stages.push(m),
                Err(_) => break,
            }
        }
        let levels = stages.len() - 1;
        if levels == 0 {
            return Err("this part is not a subdivided mesh (an all-quad mesh with the corner / edge / face-centre pattern of a subdivision); nothing to rebuild".into());
        }
        stages.reverse(); // coarsest first
        let base = stages[0].clone();
        let st = steps(&base, levels);
        // My numbering at each level -> that stage's vertex index.
        let mut idx: Vec<usize> = (0..base.verts.len()).collect();
        for (j, s) in st.iter().enumerate() {
            let next = &stages[j + 1];
            let key = |p: Vec3| (p.x.to_bits(), p.y.to_bits(), p.z.to_bits());
            let pos: HashMap<(u64, u64, u64), usize> = next.verts.iter().enumerate().map(|(i, p)| (key(*p), i)).collect();
            let mut nb: Vec<Vec<usize>> = vec![Vec::new(); next.verts.len()];
            for f in &next.faces {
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
            let common = |a: usize, b: usize, not: usize| -> Option<usize> {
                let c: Vec<usize> = nb[a].iter().copied().filter(|x| *x != not && nb[b].binary_search(x).is_ok()).collect();
                (c.len() == 1).then(|| c[0])
            };
            let fail = || "rebuild_subdiv: the levels do not match a subdivision pattern".to_string();
            let mut ni = Vec::with_capacity(s.nv_out());
            for &iv in idx.iter().take(s.nv) {
                let p = stages[j].verts[iv];
                ni.push(*pos.get(&key(p)).ok_or_else(fail)?);
            }
            for &(a, b) in &s.edges {
                ni.push(common(ni[a], ni[b], usize::MAX).ok_or_else(fail)?);
            }
            let ne = s.edges.len();
            let eidx: HashMap<Edge, usize> = s.edges.iter().enumerate().map(|(i, e)| (*e, i)).collect();
            for f in &s.faces {
                let e0 = ni[s.nv + eidx[&edge_key(f[0], f[1])]];
                let e1 = ni[s.nv + eidx[&edge_key(f[1], f[2])]];
                ni.push(common(e0, e1, ni[f[1]]).ok_or_else(fail)?);
            }
            debug_assert_eq!(ni.len(), s.nv + ne + s.faces.len());
            // The mapped faces must be exactly the stage's faces.
            let canon = |f: &[usize]| {
                let k = f.iter().enumerate().min_by_key(|(_, v)| **v).map(|(i, _)| i).unwrap_or(0);
                (0..f.len()).map(|i| f[(k + i) % f.len()]).collect::<Vec<_>>()
            };
            let mut want: Vec<Vec<usize>> = next.faces.iter().map(|f| canon(&f.verts)).collect();
            let mut got: Vec<Vec<usize>> = s.out_faces.iter().map(|(f, _)| canon(&f.iter().map(|&v| ni[v]).collect::<Vec<_>>())).collect();
            want.sort();
            got.sort();
            if want != got {
                return Err(fail());
            }
            idx = ni;
        }
        let fine = stages.last().expect("stages starts with the base mesh");
        let t: Vec<Vec3> = idx.iter().map(|&i| fine.verts[i]).collect();
        // A mesh that is exactly a Catmull-Clark subdivision (plain or limit) gets its original
        // cage back; any other mesh keeps the coarse level's vertices where they are, as Blender's
        // Rebuild Subdivisions / Unsubdivide do, and the difference becomes displacement.
        let scale = base.aabb().size().len().fmax(1e-12);
        let mut base = base;
        for limit in [false, true] {
            if let Some(cage) = fit_exact(&base.verts, &st, levels, limit, &t, scale) {
                let mut fitted = base.clone();
                fitted.verts = cage;
                if crate::element_ops::check_valid("rebuild_subdiv", &fitted).is_ok() {
                    base = fitted;
                    break;
                }
            }
        }
        let mut m = Multires::new(&base, levels, false)?;
        m.set_top(&st, &t);
        Ok(m)
    }

    /// Unsubdivide: adds a level below the current base (the base must itself be a subdivided
    /// mesh). The top level and the shown level keep their shape.
    pub fn unsubdivide(&self, op_id: u32) -> Result<Multires, String> {
        if self.levels >= MAX_LEVELS {
            return Err(format!("the stack already has {MAX_LEVELS} levels"));
        }
        let st = steps(&self.base, self.levels);
        let mut top = self.base.clone();
        top.verts = self.top(&st);
        top.faces = Vec::new();
        for (f, pf) in self.top_faces_with_parent(&st) {
            let fid = top.add_face(f, op_id, None);
            top.faces[fid].mat_id = self.base.faces[pf].mat_id;
            top.faces[fid].tags = self.base.faces[pf].tags.clone();
        }
        let r = Multires::rebuild(&top, self.levels + 1, op_id)?;
        if r.levels <= self.levels {
            return Err("unsubdivide: the base cage is not a subdivided mesh, so no lower level can be built".into());
        }
        Ok(r)
    }

    fn top_faces_with_parent(&self, st: &[Step]) -> Vec<(Vec<usize>, usize)> {
        let mut parent: Vec<usize> = (0..self.base.faces.len()).collect();
        for s in st {
            parent = s.out_faces.iter().map(|&(_, p)| parent[p]).collect();
        }
        self.top_faces(st).into_iter().zip(parent).collect()
    }

    /// More levels (Blender's Subdivide button): the detailed top level is subdivided further
    /// with the stack's rule, so the details are kept.
    pub fn extend(&self, levels: usize) -> Result<Multires, String> {
        if levels <= self.levels {
            return Err(format!("the stack already has {} levels", self.levels));
        }
        let st_old = steps(&self.base, self.levels);
        // The detail (top minus the undisplaced surface) is subdivided linearly onto the finer
        // levels and added to their undisplaced surface, so an undisplaced stack stays exact.
        let old_smooth = self.smooth(&st_old, self.levels);
        let mut d: Vec<Vec3> = self.top(&st_old).iter().zip(&old_smooth).map(|(a, b)| *a - *b).collect();
        let mut m = Multires::new(&self.base, levels, self.simple)?;
        let st = steps(&self.base, levels);
        for s in &st[self.levels..] {
            d = s.linear(&d);
        }
        let t: Vec<Vec3> = m.smooth(&st, levels).iter().zip(&d).map(|(a, b)| *a + *b).collect();
        m.set_top(&st, &t);
        Ok(m)
    }

    /// The smooth subdivision (without displacement) at the shown level, vertex for vertex.
    pub fn smooth_shown(&self) -> Vec<Vec3> {
        let st = steps(&self.base, self.levels);
        self.smooth(&st, self.level)
    }

    /// Largest displacement length (for notes).
    pub fn max_displacement(&self) -> f64 {
        self.disp.iter().map(|d| d.len()).fold(0.0, f64::fmax)
    }
}
