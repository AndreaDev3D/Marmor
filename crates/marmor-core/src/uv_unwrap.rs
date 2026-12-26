//! Island unwrap (parity backlog U1/U3): Blender's Unwrap, with islands cut at seams.
//!
//! - Islands are the faces joined across edges that are not seams (stored [`crate::marks`]
//!   seams plus any given for one call), optionally also split by angle like the automatic
//!   unwrap. A vertex on a seam that does not cut its island apart is split in UV space.
//! - Methods: `"conformal"` (LSCM), `"angle"` (angle based: angles are optimised first, linear
//!   ABF with Newton refinement, then the island is laid out from them by LSCM) and
//!   `"minimum_stretch"` (LSCM start, then As-Rigid-As-Possible relaxation that refuses flips).
//! - `fill_holes` closes inner boundary loops with virtual fans during the solve so holes do
//!   not collapse; `aspect` corrects for a non-square texture; a face selection limits the
//!   unwrap to those faces (the other faces keep their UVs).
//! - Islands are scaled to their true 3D size, then packed with [`crate::uv_pack`].
//! - Pinned UVs (the `uv_pin` corner layer, [`crate::uv_tools::pin`]) hold as in Blender: an
//!   island with two or more pinned UV vertices is solved with them locked where they are (no
//!   rescale), one with a single pin is solved freely, scaled back to its UV area before and moved
//!   so the pin is where it was; islands with pins are left out of the packing.
//!
//! The UV tools that work on existing coordinates (`pack_islands`, `average_island_scale`,
//! `minimize_stretch`) live here too.

use crate::fmath::Fmath;
use crate::marks::{self, EdgeMark, UnionFind};
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::uv_pack::{self, PackItem, PackOptions};
use crate::hash::{HashMap, HashSet};
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnwrapMethod {
    Conformal,
    Angle,
    MinimumStretch,
}

impl UnwrapMethod {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "conformal" | "lscm" => Ok(Self::Conformal),
            "angle" | "angle_based" | "abf" => Ok(Self::Angle),
            "minimum_stretch" | "min_stretch" | "stretch" => Ok(Self::MinimumStretch),
            o => Err(format!("unknown unwrap method '{o}' (use \"angle\", \"conformal\" or \"minimum_stretch\")")),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Conformal => "conformal",
            Self::Angle => "angle",
            Self::MinimumStretch => "minimum_stretch",
        }
    }
}

#[derive(Clone, Debug)]
pub struct UnwrapOptions {
    pub method: UnwrapMethod,
    /// Seams for this call only, added to the stored seams.
    pub extra_seams: Vec<(usize, usize)>,
    /// Also split islands where the surface turns more than this many degrees.
    pub angle: Option<f64>,
    /// Only these faces (others keep their UVs).
    pub faces: Option<Vec<usize>>,
    pub fill_holes: bool,
    /// Texture width / height; islands are squeezed in U by `1 / aspect`.
    pub aspect: f64,
    /// Relaxation iterations for `MinimumStretch`.
    pub iterations: usize,
    pub pack: PackOptions,
    /// `MinimumStretch` importance weights: per mesh vertex weight (0..1, a vertex group) and
    /// Blender's `weight_factor` k. A triangle with mean weight m aims at
    /// `(1 + |k|)^(sign(k) (2m - 1))` times its true size (SLIM's `weightPerFaceMap`, inverted).
    pub weights: Option<(Vec<f64>, f64)>,
}

/// Blender's Unwrap defaults: conformal, no fill holes, iterations 10, and its packing step
/// (bounding boxes, any rotation, margin 0.001 `SCALED`).
impl Default for UnwrapOptions {
    fn default() -> Self {
        Self {
            method: UnwrapMethod::Conformal,
            extra_seams: Vec::new(),
            angle: None,
            faces: None,
            fill_holes: false,
            aspect: 1.0,
            iterations: 10,
            pack: PackOptions { shape: crate::uv_pack::PackShape::Aabb, ..PackOptions::default() },
            weights: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct UnwrapReport {
    pub islands: usize,
    /// Islands with no seam opening, split automatically by angle.
    pub auto_split: usize,
    /// Faces with a flipped or zero-area UV triangle.
    pub flipped: usize,
    /// Mean absolute corner-angle error, degrees.
    pub angle_error_deg: f64,
    /// Area-weighted mean of `|ln(local area scale / island area scale)|`.
    pub area_error: f64,
    pub utilization: f64,
    /// Islands that cannot be laid flat without a cut: (island number from 1, faces, reason).
    pub uncut: Vec<(usize, usize, String)>,
}

impl UnwrapReport {
    /// One note per island that needs a seam (none when every island opens flat).
    pub fn uncut_notes(&self, what: &str) -> Vec<String> {
        self.uncut.iter().map(|(i, n, why)| format!("{what}: island {i} ({n} faces) {why}")).collect()
    }

    pub fn summary(&self, what: &str) -> String {
        format!(
            "{what}: islands={} util={:.1}% angle_err={:.2}deg area_err={:.3} flipped={}{}",
            self.islands,
            self.utilization * 100.0,
            self.angle_error_deg,
            self.area_error,
            self.flipped,
            if self.auto_split > 0 { format!(" (auto-split {} closed island(s) with no seam)", self.auto_split) } else { String::new() }
        )
    }
}

// ---------------------------------------------------------------------------------------------
// Islands
// ---------------------------------------------------------------------------------------------

/// One island ready to solve: UV vertices are face corners joined across uncut edges.
pub(crate) struct Island {
    pub faces: Vec<usize>,
    /// Per island face: UV vertex of each corner.
    pub corner_uv: Vec<Vec<usize>>,
    pub pos: Vec<Vec3>,
    /// Triangles over UV vertices; the first `n_real` are real, the rest fill holes.
    pub tris: Vec<[usize; 3]>,
    pub n_real: usize,
    pub n_real_verts: usize,
}

impl Island {
    fn boundary_loops(&self) -> Vec<Vec<usize>> {
        let mut cnt: HashMap<(usize, usize), usize> = HashMap::default();
        for t in &self.tris {
            for i in 0..3 {
                *cnt.entry(edge_key(t[i], t[(i + 1) % 3])).or_insert(0) += 1;
            }
        }
        let mut next: HashMap<usize, usize> = HashMap::default();
        for t in &self.tris {
            for i in 0..3 {
                let (a, b) = (t[i], t[(i + 1) % 3]);
                if cnt[&edge_key(a, b)] == 1 {
                    next.insert(a, b);
                }
            }
        }
        let mut seen = HashSet::default();
        let mut keys: Vec<usize> = next.keys().copied().collect();
        keys.sort_unstable();
        let mut loops = Vec::new();
        for s in keys {
            if seen.contains(&s) {
                continue;
            }
            let mut lp = vec![s];
            seen.insert(s);
            let mut cur = s;
            while let Some(&n) = next.get(&cur) {
                if n == s || !seen.insert(n) {
                    break;
                }
                lp.push(n);
                cur = n;
                if lp.len() > next.len() {
                    break;
                }
            }
            if lp.len() >= 2 {
                loops.push(lp);
            }
        }
        loops
    }

    /// Why the island cannot be laid flat without a cut, if it cannot: a handle (genus above 0),
    /// or a closed band (two or more boundary loops where one of them does not turn: the rims of
    /// a tube, unlike a hole in a flat face, whose loop turns a full circle).
    fn uncut_reason(&self, mesh: &PolyMesh) -> Option<String> {
        let mut edges: HashSet<(usize, usize)> = HashSet::default();
        for c in &self.corner_uv {
            for (i, &a) in c.iter().enumerate() {
                edges.insert(edge_key(a, c[(i + 1) % c.len()]));
            }
        }
        let loops = self.boundary_loops();
        let chi = self.n_real_verts as i64 - edges.len() as i64 + self.faces.len() as i64;
        let genus = (2 - chi - loops.len() as i64) / 2;
        if genus > 0 {
            return Some(format!("has {genus} handle(s): add a seam across each"));
        }
        if loops.len() < 2 {
            return None;
        }
        // Turning of a boundary loop: the sum of (pi - corner angles of the island at the vertex).
        let mut angle_sum = vec![0.0f64; self.n_real_verts];
        for (fk, &f) in self.faces.iter().enumerate() {
            for (ci, &u) in self.corner_uv[fk].iter().enumerate() {
                angle_sum[u] += crate::normals::corner_angle(mesh, f, ci);
            }
        }
        let band = loops.iter().any(|lp| lp.iter().map(|&u| std::f64::consts::PI - angle_sum[u]).sum::<f64>().abs() < std::f64::consts::FRAC_PI_2);
        band.then(|| "is a closed band: add a seam along its side".to_string())
    }

    fn has_boundary(&self) -> bool {
        let mut cnt: HashMap<(usize, usize), usize> = HashMap::default();
        for t in &self.tris[..self.n_real] {
            for i in 0..3 {
                *cnt.entry(edge_key(t[i], t[(i + 1) % 3])).or_insert(0) += 1;
            }
        }
        cnt.values().any(|&c| c == 1)
    }

    /// Close every boundary loop but the longest with a fan around a virtual centre vertex.
    fn fill_holes(&mut self) {
        let loops = self.boundary_loops();
        if loops.len() < 2 {
            return;
        }
        // Blender sums the edge lengths in float and keeps the first longest loop (`len > maxlen`),
        // so loops whose lengths differ only below float precision tie and the first one wins.
        let len3 = |lp: &Vec<usize>| -> f32 { (0..lp.len()).map(|i| (self.pos[lp[(i + 1) % lp.len()]] - self.pos[lp[i]]).len() as f32).sum() };
        let mut outer = 0;
        let mut best = f32::NEG_INFINITY;
        for (li, lp) in loops.iter().enumerate() {
            let l = len3(lp);
            if l > best {
                best = l;
                outer = li;
            }
        }
        for (li, lp) in loops.iter().enumerate() {
            if li == outer || lp.len() < 3 {
                continue;
            }
            let c = lp.iter().fold(Vec3::ZERO, |acc, &v| acc + self.pos[v]) / lp.len() as f64;
            let ci = self.pos.len();
            self.pos.push(c);
            // Boundary half-edges run a -> b inside the island; the fill uses b -> a.
            for i in 0..lp.len() {
                let (a, b) = (lp[i], lp[(i + 1) % lp.len()]);
                self.tris.push([b, a, ci]);
            }
        }
    }
}

pub(crate) struct Topology {
    pairs: Vec<crate::marks::EdgeFacePair>,
    /// Face -> indices into `pairs`.
    face_pairs: Vec<Vec<usize>>,
}

impl Topology {
    pub(crate) fn new(mesh: &PolyMesh) -> Self {
        let pairs = marks::edge_face_pairs(mesh);
        let mut face_pairs = vec![Vec::new(); mesh.faces.len()];
        for (i, p) in pairs.iter().enumerate() {
            face_pairs[p.1].push(i);
            face_pairs[p.2].push(i);
        }
        Self { pairs, face_pairs }
    }
}

/// Connected face groups of `faces`, not crossing edges in `cut`.
pub(crate) fn face_components(faces: &[usize], topo: &Topology, cut: &dyn Fn((usize, usize), usize, usize) -> bool, nf: usize) -> Vec<Vec<usize>> {
    let mut inset = vec![false; nf];
    for &f in faces {
        inset[f] = true;
    }
    let mut seen = vec![false; nf];
    let mut out = Vec::new();
    for &s in faces {
        if seen[s] {
            continue;
        }
        seen[s] = true;
        let mut comp = vec![s];
        let mut stack = vec![s];
        while let Some(f) = stack.pop() {
            for &pi in &topo.face_pairs[f] {
                let (e, a, b, _) = topo.pairs[pi];
                let g = if a == f { b } else { a };
                if !inset[g] || seen[g] || cut(e, a, b) {
                    continue;
                }
                seen[g] = true;
                comp.push(g);
                stack.push(g);
            }
        }
        comp.sort_unstable();
        out.push(comp);
    }
    out
}

/// Split faces into charts whose normals stay within `angle_deg` of the chart's seed and running
/// mean (largest faces seed first), not crossing `cut` edges.
pub(crate) fn angle_charts(mesh: &PolyMesh, faces: &[usize], topo: &Topology, cut: &dyn Fn((usize, usize), usize, usize) -> bool, angle_deg: f64) -> Vec<Vec<usize>> {
    let nf = mesh.faces.len();
    let ct = angle_deg.clamp(1.0, 179.0).to_radians().fcos();
    let normal: Vec<Vec3> = (0..nf).map(|f| mesh.face_normal(f)).collect();
    let area: Vec<f64> = (0..nf).map(|f| mesh.face_area(f)).collect();
    let mut inset = vec![false; nf];
    for &f in faces {
        inset[f] = true;
    }
    let mut order = faces.to_vec();
    // Areas compared in float, as Blender sorts them: differences below float precision tie.
    order.sort_by(|&a, &b| (area[b] as f32).total_cmp(&(area[a] as f32)).then(a.cmp(&b)));
    let mut chart = vec![usize::MAX; nf];
    let mut out: Vec<Vec<usize>> = Vec::new();
    for s in order {
        if chart[s] != usize::MAX {
            continue;
        }
        let id = out.len();
        chart[s] = id;
        let seed = if normal[s].len_sq() > 1e-18 { normal[s].normalized() } else { Vec3::Z };
        let mut avg = seed * area[s].fmax(1e-12);
        let mut comp = vec![s];
        let mut queue = std::collections::VecDeque::from([s]);
        while let Some(f) = queue.pop_front() {
            for &pi in &topo.face_pairs[f] {
                let (e, a, b, _) = topo.pairs[pi];
                let g = if a == f { b } else { a };
                if !inset[g] || chart[g] != usize::MAX || cut(e, a, b) {
                    continue;
                }
                let ng = normal[g];
                let ok = if ng.len_sq() <= 1e-18 {
                    true
                } else {
                    let ng = ng.normalized();
                    let mean = if avg.len_sq() > 1e-18 { avg.normalized() } else { seed };
                    ng.dot(seed) >= ct && ng.dot(mean) >= ct
                };
                if ok {
                    chart[g] = id;
                    avg += if ng.len_sq() > 1e-18 { ng.normalized() * area[g].fmax(1e-12) } else { Vec3::ZERO };
                    comp.push(g);
                    queue.push_back(g);
                }
            }
        }
        comp.sort_unstable();
        out.push(comp);
    }
    out
}

/// Build the island over `faces`, splitting UV vertices across `cut` edges.
pub(crate) fn build_island(mesh: &PolyMesh, faces: &[usize], topo: &Topology, cut: &dyn Fn((usize, usize), usize, usize) -> bool) -> Island {
    let mut local: HashMap<usize, usize> = crate::hash::map_for(faces.len());
    let mut off = Vec::with_capacity(faces.len());
    let mut n = 0;
    for (i, &f) in faces.iter().enumerate() {
        local.insert(f, i);
        off.push(n);
        n += mesh.faces[f].verts.len();
    }
    let mut uf = UnionFind::new(n);
    for (i, &f) in faces.iter().enumerate() {
        for &pi in &topo.face_pairs[f] {
            let (e, a, b, c) = topo.pairs[pi];
            if a != f {
                continue; // handle each pair once, from its first face
            }
            let Some(&j) = local.get(&b) else { continue };
            if cut(e, a, b) {
                continue;
            }
            uf.union(off[i] + c[0], off[j] + c[2]);
            uf.union(off[i] + c[1], off[j] + c[3]);
        }
    }
    let mut id: HashMap<usize, usize> = HashMap::default();
    let mut pos = Vec::new();
    let mut corner_uv = Vec::with_capacity(faces.len());
    for (i, &f) in faces.iter().enumerate() {
        let fv = &mesh.faces[f].verts;
        let mut cu = Vec::with_capacity(fv.len());
        for (ci, &v) in fv.iter().enumerate() {
            let r = uf.find(off[i] + ci);
            let u = *id.entry(r).or_insert_with(|| {
                pos.push(mesh.verts[v]);
                pos.len() - 1
            });
            cu.push(u);
        }
        corner_uv.push(cu);
    }
    let mut tris = Vec::new();
    for (i, &f) in faces.iter().enumerate() {
        for [a, b, c] in mesh.triangulate_face_corners(f) {
            let cu = &corner_uv[i];
            tris.push([cu[a], cu[b], cu[c]]);
        }
    }
    let n_real = tris.len();
    let n_real_verts = pos.len();
    Island { faces: faces.to_vec(), corner_uv, pos, tris, n_real, n_real_verts }
}

// ---------------------------------------------------------------------------------------------
// Solvers
// ---------------------------------------------------------------------------------------------

/// Reference triangle in its own plane: `(0,0)`, `(|p1-p0|, 0)`, `(x2, y2 > 0)`.
fn ref_tri(p0: Vec3, p1: Vec3, p2: Vec3) -> [[f64; 2]; 3] {
    let e1 = p1 - p0;
    let e2 = p2 - p0;
    let l1 = e1.len();
    if l1 < 1e-15 {
        return [[0.0, 0.0], [0.0, 0.0], [0.0, 0.0]];
    }
    let x2 = e2.dot(e1) / l1;
    let y2 = e1.cross(e2).len() / l1;
    [[0.0, 0.0], [l1, 0.0], [x2, y2]]
}

/// Reference triangle with corner angles `a` and first edge length `l`.
fn ref_tri_from_angles(a: [f64; 3], l: f64) -> [[f64; 2]; 3] {
    let s2 = a[2].fsin().fmax(1e-12);
    let side02 = l * a[1].fsin() / s2;
    [[0.0, 0.0], [l, 0.0], [side02 * a[0].fcos(), side02 * a[0].fsin()]]
}

fn tri_angles(q: &[[f64; 2]; 3]) -> [f64; 3] {
    let ang = |p: [f64; 2], a: [f64; 2], b: [f64; 2]| -> f64 {
        let u = [a[0] - p[0], a[1] - p[1]];
        let v = [b[0] - p[0], b[1] - p[1]];
        let lu = (u[0] * u[0] + u[1] * u[1]).sqrt();
        let lv = (v[0] * v[0] + v[1] * v[1]).sqrt();
        if lu < 1e-15 || lv < 1e-15 {
            return PI / 3.0;
        }
        ((u[0] * v[0] + u[1] * v[1]) / (lu * lv)).clamp(-1.0, 1.0).facos()
    };
    [ang(q[0], q[1], q[2]), ang(q[1], q[2], q[0]), ang(q[2], q[0], q[1])]
}

fn area2(q: &[[f64; 2]; 3]) -> f64 {
    (q[1][0] - q[0][0]) * (q[2][1] - q[0][1]) - (q[2][0] - q[0][0]) * (q[1][1] - q[0][1])
}

/// Barycentric gradients of a reference triangle (and its area).
fn grads(q: &[[f64; 2]; 3]) -> Option<([[f64; 2]; 3], f64)> {
    let a2 = area2(q);
    if a2.abs() < 1e-24 {
        return None;
    }
    let mut g = [[0.0; 2]; 3];
    for (k, gk) in g.iter_mut().enumerate() {
        let (j, l) = ((k + 1) % 3, (k + 2) % 3);
        let d = [q[l][0] - q[j][0], q[l][1] - q[j][1]];
        *gk = [-d[1] / a2, d[0] / a2];
    }
    Some((g, 0.5 * a2.abs()))
}

/// Sparse symmetric matrix assembled by rows.
struct Sparse {
    rows: Vec<HashMap<usize, f64>>,
}

impl Sparse {
    fn new(n: usize) -> Self {
        Self { rows: vec![HashMap::default(); n] }
    }
    fn add(&mut self, r: usize, c: usize, v: f64) {
        *self.rows[r].entry(c).or_insert(0.0) += v;
    }
    /// Preconditioned conjugate gradients from `x`.
    fn solve(self, b: &[f64], x: &mut [f64], max_iter: usize, rel_tol: f64) {
        let n = b.len();
        let mut ptr = Vec::with_capacity(n + 1);
        let mut col = Vec::new();
        let mut val = Vec::new();
        let mut diag = vec![1.0; n];
        ptr.push(0);
        for (r, row) in self.rows.into_iter().enumerate() {
            let mut e: Vec<(usize, f64)> = row.into_iter().collect();
            e.sort_unstable_by_key(|x| x.0);
            for (c, v) in e {
                if c == r && v.abs() > 1e-300 {
                    diag[r] = 1.0 / v;
                }
                col.push(c);
                val.push(v);
            }
            ptr.push(col.len());
        }
        let mul = |v: &[f64], out: &mut [f64]| {
            for r in 0..n {
                let mut s = 0.0;
                for i in ptr[r]..ptr[r + 1] {
                    s += val[i] * v[col[i]];
                }
                out[r] = s;
            }
        };
        let mut ax = vec![0.0; n];
        mul(x, &mut ax);
        let mut r: Vec<f64> = (0..n).map(|i| b[i] - ax[i]).collect();
        let mut z: Vec<f64> = (0..n).map(|i| r[i] * diag[i]).collect();
        let mut p = z.clone();
        let mut rz: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
        let bnorm: f64 = b.iter().map(|v| v * v).sum::<f64>().fmax(1e-300);
        let mut ap = vec![0.0; n];
        for _ in 0..max_iter {
            let rr: f64 = r.iter().map(|v| v * v).sum();
            if rr <= rel_tol * rel_tol * bnorm || rr < 1e-30 {
                break;
            }
            mul(&p, &mut ap);
            let pap: f64 = p.iter().zip(&ap).map(|(a, b)| a * b).sum();
            if pap.abs() < 1e-300 {
                break;
            }
            let alpha = rz / pap;
            for i in 0..n {
                x[i] += alpha * p[i];
                r[i] -= alpha * ap[i];
            }
            let mut rz2 = 0.0;
            for i in 0..n {
                z[i] = r[i] * diag[i];
                rz2 += r[i] * z[i];
            }
            let beta = rz2 / rz.fmax(1e-300);
            for i in 0..n {
                p[i] = z[i] + beta * p[i];
            }
            rz = rz2;
        }
    }
}

fn cg_iters(n: usize) -> usize {
    (60 + 12 * (n as f64).sqrt() as usize * 4).min(6000)
}

/// Blender's automatic pins (p_chart_extrema_verts + p_chart_pin_positions): the vertices with
/// the smallest and largest coordinate along the axis of the island's longest extent, placed at
/// two of their own coordinates (the axis of their largest difference first; as U unless it is
/// Z), which sets the orientation of the free solve as in Blender.
fn blender_extrema_pins(isl: &Island) -> Vec<(usize, [f64; 2])> {
    let n = isl.n_real_verts.min(isl.pos.len());
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let (mut lov, mut hiv) = ([usize::MAX; 3], [usize::MAX; 3]);
    for (v, p) in isl.pos[..n].iter().enumerate() {
        let c = p.to_array();
        for i in 0..3 {
            if c[i] < lo[i] {
                lo[i] = c[i];
                lov[i] = v;
            }
            if c[i] > hi[i] {
                hi[i] = c[i];
                hiv[i] = v;
            }
        }
    }
    let mut dir = 0;
    let mut len = -1.0;
    for i in 0..3 {
        if hi[i] - lo[i] > len {
            dir = i;
            len = hi[i] - lo[i];
        }
    }
    let (a, b) = (lov[dir], hiv[dir]);
    if a == usize::MAX || b == usize::MAX || a == b {
        // Degenerate: the first triangle's first edge, (0, 0.5) and (1, 0.5).
        let t = isl.tris.first().copied().unwrap_or([0, 1, 2]);
        return vec![(t[0], [0.0, 0.5]), (t[1], [1.0, 0.5])];
    }
    let (ca, cb) = (isl.pos[a].to_array(), isl.pos[b].to_array());
    let s = [(ca[0] - cb[0]).abs(), (ca[1] - cb[1]).abs(), (ca[2] - cb[2]).abs()];
    let (dx, dy) = if s[0] > s[1] && s[0] > s[2] {
        (0, if s[1] > s[2] { 1 } else { 2 })
    } else if s[1] > s[0] && s[1] > s[2] {
        (1, if s[0] > s[2] { 0 } else { 2 })
    } else {
        (2, if s[0] > s[1] { 0 } else { 1 })
    };
    let (du, dv) = if dx == 2 { (1, 0) } else { (0, 1) };
    let place = |c: [f64; 3]| {
        let mut q = [0.0; 2];
        q[du] = c[dx];
        q[dv] = c[dy];
        q
    };
    vec![(a, place(ca)), (b, place(cb))]
}

/// LSCM over the island's triangles with the given reference shapes. Pins Blender's automatic
/// pair (or `pins` when given).
fn lscm(isl: &Island, refs: &[[[f64; 2]; 3]], pins: Option<&[(usize, [f64; 2])]>) -> Vec<[f64; 2]> {
    let nv = isl.pos.len();
    let mut uv = vec![[0.0f64; 2]; nv];
    if nv < 3 {
        for (i, p) in isl.pos.iter().enumerate() {
            uv[i] = [p.x, p.y];
        }
        return uv;
    }
    // Planar start: project on the mean normal plane.
    let mut nrm = Vec3::ZERO;
    for t in &isl.tris[..isl.n_real] {
        nrm += (isl.pos[t[1]] - isl.pos[t[0]]).cross(isl.pos[t[2]] - isl.pos[t[0]]);
    }
    let n = if nrm.len_sq() > 1e-24 { nrm.normalized() } else { Vec3::Z };
    let up = if n.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    let t1 = up.cross(n).normalized();
    let t2 = n.cross(t1);
    for (i, p) in isl.pos.iter().enumerate() {
        uv[i] = [p.dot(t1), p.dot(t2)];
    }
    let pin_list: Vec<(usize, [f64; 2])> = match pins {
        Some(p) if p.len() >= 2 => p.to_vec(),
        _ => blender_extrema_pins(isl),
    };
    let mut pinned = vec![None; nv];
    for &(v, p) in &pin_list {
        pinned[v] = Some(p);
    }
    let mut free = vec![usize::MAX; nv];
    let mut nfree = 0;
    for v in 0..nv {
        if pinned[v].is_none() {
            free[v] = nfree;
            nfree += 1;
        }
    }
    if nfree == 0 {
        for (v, p) in pin_list {
            uv[v] = p;
        }
        return uv;
    }
    let mut m = Sparse::new(2 * nfree);
    let mut rhs = vec![0.0; 2 * nfree];
    for (t, q) in isl.tris.iter().zip(refs) {
        let Some((g, a)) = grads(q) else { continue };
        let w = a.sqrt();
        for row in 0..2 {
            let mut terms: Vec<(usize, f64)> = Vec::with_capacity(6);
            let mut b = 0.0;
            for k in 0..3 {
                let (cu, cv) = if row == 0 { (g[k][0], -g[k][1]) } else { (g[k][1], g[k][0]) };
                let (cu, cv) = (cu * w, cv * w);
                let v = t[k];
                match pinned[v] {
                    Some(p) => b -= cu * p[0] + cv * p[1],
                    None => {
                        terms.push((2 * free[v], cu));
                        terms.push((2 * free[v] + 1, cv));
                    }
                }
            }
            for &(ra, va) in &terms {
                rhs[ra] += va * b;
                for &(cb, vb) in &terms {
                    m.add(ra, cb, va * vb);
                }
            }
        }
    }
    for r in 0..2 * nfree {
        m.add(r, r, 1e-12);
    }
    let mut x = vec![0.0; 2 * nfree];
    for v in 0..nv {
        if free[v] != usize::MAX {
            x[2 * free[v]] = uv[v][0];
            x[2 * free[v] + 1] = uv[v][1];
        }
    }
    m.solve(&rhs, &mut x, cg_iters(2 * nfree), 1e-10);
    for v in 0..nv {
        match pinned[v] {
            Some(p) => uv[v] = p,
            None => {
                let (a, b) = (x[2 * free[v]], x[2 * free[v] + 1]);
                if a.is_finite() && b.is_finite() {
                    uv[v] = [a, b];
                }
            }
        }
    }
    // Keep the layout counter-clockwise (the faces' winding), unless the caller's pins hold it.
    let signed: f64 = isl.tris[..isl.n_real].iter().map(|t| area2(&[uv[t[0]], uv[t[1]], uv[t[2]]])).sum();
    if signed < 0.0 && !pins.is_some_and(|p| p.len() >= 2) {
        for p in uv.iter_mut() {
            p[0] = -p[0];
        }
    }
    uv
}

/// Angle optimisation (linear ABF with Newton refinement of the wheel condition). Returns the
/// optimised corner angles per triangle.
fn abf_angles(isl: &Island, refs3: &[[[f64; 2]; 3]]) -> Vec<[f64; 3]> {
    let nt = isl.tris.len();
    let beta: Vec<[f64; 3]> = refs3.iter().map(|q| tri_angles(q).map(|a| a.clamp(1e-3, PI - 1e-3))).collect();
    // Interior vertices: not on a boundary edge.
    let mut cnt: HashMap<(usize, usize), usize> = HashMap::default();
    for t in &isl.tris {
        for i in 0..3 {
            *cnt.entry(edge_key(t[i], t[(i + 1) % 3])).or_insert(0) += 1;
        }
    }
    let mut boundary = vec![false; isl.pos.len()];
    for (&(a, b), &c) in &cnt {
        if c != 2 {
            boundary[a] = true;
            boundary[b] = true;
        }
    }
    let mut vcorners: Vec<Vec<(usize, usize)>> = vec![Vec::new(); isl.pos.len()];
    for (ti, t) in isl.tris.iter().enumerate() {
        for k in 0..3 {
            vcorners[t[k]].push((ti, k));
        }
    }
    let interior: Vec<usize> = (0..isl.pos.len()).filter(|&v| !boundary[v] && vcorners[v].len() >= 3).collect();
    let nrows = nt + 2 * interior.len();
    let wdiag: Vec<f64> = beta.iter().flat_map(|b| b.iter().map(|x| x * x)).collect(); // D = beta^2
    let mut alpha = beta.clone();
    for _iter in 0..4 {
        // Constraint rows C (per angle a = 3t+k) and residual rhs r' = r + C (alpha - beta).
        let mut rows_of: Vec<Vec<(usize, f64)>> = vec![Vec::new(); 3 * nt];
        let mut rhs = vec![0.0; nrows];
        for (ti, a) in alpha.iter().enumerate() {
            for k in 0..3 {
                rows_of[3 * ti + k].push((ti, 1.0));
            }
            rhs[ti] = PI - (a[0] + a[1] + a[2]);
        }
        for (ii, &v) in interior.iter().enumerate() {
            let rv = nt + 2 * ii;
            let rw = rv + 1;
            let mut sum = 0.0;
            let mut wheel = 0.0;
            for &(ti, k) in &vcorners[v] {
                let (kn, kp) = ((k + 1) % 3, (k + 2) % 3);
                sum += alpha[ti][k];
                rows_of[3 * ti + k].push((rv, 1.0));
                let (an, ap) = (alpha[ti][kn], alpha[ti][kp]);
                wheel += an.fsin().fmax(1e-12).fln() - ap.fsin().fmax(1e-12).fln();
                rows_of[3 * ti + kn].push((rw, an.fcos() / an.fsin().fmax(1e-12)));
                rows_of[3 * ti + kp].push((rw, -ap.fcos() / ap.fsin().fmax(1e-12)));
            }
            rhs[rv] = 2.0 * PI - sum;
            rhs[rw] = -wheel;
        }
        // r' = r + C (alpha - beta)
        for ti in 0..nt {
            for k in 0..3 {
                let d = alpha[ti][k] - beta[ti][k];
                for &(r, c) in &rows_of[3 * ti + k] {
                    rhs[r] += c * d;
                }
            }
        }
        let mut m = Sparse::new(nrows);
        for (a, rows) in rows_of.iter().enumerate() {
            for &(r1, c1) in rows {
                for &(r2, c2) in rows {
                    m.add(r1, r2, wdiag[a] * c1 * c2);
                }
            }
        }
        for r in 0..nrows {
            m.add(r, r, 1e-10);
        }
        let mut lam = vec![0.0; nrows];
        m.solve(&rhs, &mut lam, cg_iters(nrows) * 2, 1e-11);
        let mut next = beta.clone();
        let mut ok = true;
        for ti in 0..nt {
            for k in 0..3 {
                let a = 3 * ti + k;
                let e: f64 = rows_of[a].iter().map(|&(r, c)| c * lam[r]).sum::<f64>() * wdiag[a];
                if !e.is_finite() {
                    ok = false;
                }
                next[ti][k] = (beta[ti][k] + e).clamp(1e-4, PI - 1e-4);
            }
            let s: f64 = next[ti].iter().sum();
            for x in next[ti].iter_mut() {
                *x *= PI / s;
            }
        }
        if !ok {
            break;
        }
        let change: f64 = next.iter().zip(&alpha).map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).abs()).sum::<f64>()).sum::<f64>() / (3 * nt).max(1) as f64;
        alpha = next;
        if change < 1e-7 {
            break;
        }
    }
    alpha
}

/// As-Rigid-As-Possible relaxation of `uv` towards the reference triangles; steps that would
/// flip a triangle are shortened (and abandoned if they still flip).
fn arap(isl: &Island, refs: &[[[f64; 2]; 3]], uv: &mut [[f64; 2]], iters: usize, fixed: &[usize]) {
    let nv = uv.len();
    if nv < 3 || iters == 0 {
        return;
    }
    let data: Vec<Option<([[f64; 2]; 3], f64)>> = refs.iter().map(grads).collect();
    // Global matrix (shared by u and v). The `fixed` vertices keep their UVs; with none, vertex 0
    // of the first good triangle is held (the solve is translation-free otherwise).
    let mut held = vec![false; nv];
    if fixed.is_empty() {
        held[isl.tris.iter().zip(&data).find(|(_, d)| d.is_some()).map(|(t, _)| t[0]).unwrap_or(0)] = true;
    } else {
        for &v in fixed {
            if v < nv {
                held[v] = true;
            }
        }
    }
    let build = || {
        let mut m = Sparse::new(nv);
        for (t, d) in isl.tris.iter().zip(&data) {
            let Some((g, a)) = d else { continue };
            for i in 0..3 {
                for j in 0..3 {
                    let v = a * (g[i][0] * g[j][0] + g[i][1] * g[j][1]);
                    if !held[t[i]] && !held[t[j]] {
                        m.add(t[i], t[j], v);
                    }
                }
            }
        }
        for (r, &h) in held.iter().enumerate() {
            if h {
                m.add(r, r, 1.0);
            }
        }
        for r in 0..nv {
            m.add(r, r, 1e-12);
        }
        m
    };
    let real = isl.n_real;
    let sign0: Vec<f64> = isl.tris[..real].iter().map(|t| area2(&[uv[t[0]], uv[t[1]], uv[t[2]]]).signum()).collect();
    for _ in 0..iters {
        // Local step: best rotation per triangle.
        let mut bu = vec![0.0; nv];
        let mut bv = vec![0.0; nv];
        for (t, d) in isl.tris.iter().zip(&data) {
            let Some((g, a)) = d else { continue };
            let mut j = [[0.0f64; 2]; 2];
            for k in 0..3 {
                let p = uv[t[k]];
                j[0][0] += p[0] * g[k][0];
                j[0][1] += p[0] * g[k][1];
                j[1][0] += p[1] * g[k][0];
                j[1][1] += p[1] * g[k][1];
            }
            let th = (j[1][0] - j[0][1]).fatan2(j[0][0] + j[1][1]);
            let (c, s) = (th.fcos(), th.fsin());
            let r = [[c, -s], [s, c]];
            for k in 0..3 {
                bu[t[k]] += a * (r[0][0] * g[k][0] + r[0][1] * g[k][1]);
                bv[t[k]] += a * (r[1][0] * g[k][0] + r[1][1] * g[k][1]);
            }
        }
        for (r, &h) in held.iter().enumerate() {
            if h {
                bu[r] = uv[r][0];
                bv[r] = uv[r][1];
            }
        }
        // Held rows are the identity: remove their coupling from the right-hand sides.
        let mut nu: Vec<f64> = uv.iter().map(|p| p[0]).collect();
        let mut nvv: Vec<f64> = uv.iter().map(|p| p[1]).collect();
        for (t, d) in isl.tris.iter().zip(&data) {
            let Some((g, a)) = d else { continue };
            for i in 0..3 {
                if held[t[i]] {
                    continue;
                }
                for j in 0..3 {
                    if held[t[j]] {
                        let v = a * (g[i][0] * g[j][0] + g[i][1] * g[j][1]);
                        bu[t[i]] -= v * uv[t[j]][0];
                        bv[t[i]] -= v * uv[t[j]][1];
                    }
                }
            }
        }
        build().solve(&bu, &mut nu, cg_iters(nv), 1e-10);
        build().solve(&bv, &mut nvv, cg_iters(nv), 1e-10);
        let cand: Vec<[f64; 2]> = (0..nv).map(|i| [nu[i], nvv[i]]).collect();
        if cand.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()) {
            return;
        }
        // Line search against flips.
        let mut step = 1.0;
        let mut accepted = false;
        for _ in 0..8 {
            let trial: Vec<[f64; 2]> = (0..nv).map(|i| [uv[i][0] + step * (cand[i][0] - uv[i][0]), uv[i][1] + step * (cand[i][1] - uv[i][1])]).collect();
            let flips = isl.tris[..real].iter().zip(&sign0).any(|(t, &s)| s != 0.0 && area2(&[trial[t[0]], trial[t[1]], trial[t[2]]]) * s <= 0.0);
            if !flips {
                uv.copy_from_slice(&trial);
                accepted = true;
                break;
            }
            step *= 0.5;
        }
        if !accepted {
            return;
        }
    }
}

/// Solve one island with `method`; UVs are in 3D units (true size), counter-clockwise. With two
/// or more `pins` (UV vertex, UV) those stay where they are and nothing is rescaled (Blender's
/// pinned LSCM: when the fully pinned triangles are mostly clockwise the island is solved
/// mirrored, as Blender's flip_faces does).
pub(crate) fn solve_island(isl: &Island, method: UnwrapMethod, iterations: usize, tri_scale: Option<&[f64]>, pins: &[(usize, [f64; 2])]) -> Vec<[f64; 2]> {
    let refs3: Vec<[[f64; 2]; 3]> = isl.tris.iter().map(|t| ref_tri(isl.pos[t[0]], isl.pos[t[1]], isl.pos[t[2]])).collect();
    let locked = pins.len() >= 2;
    // Mirror the pins (and the result back) when the pinned layout runs clockwise.
    let mirror = locked && {
        let mut at: HashMap<usize, [f64; 2]> = HashMap::default();
        at.extend(pins.iter().copied());
        let (mut up, mut down) = (0.0, 0.0);
        for t in &isl.tris[..isl.n_real] {
            if let (Some(a), Some(b), Some(c)) = (at.get(&t[0]), at.get(&t[1]), at.get(&t[2])) {
                let s = area2(&[*a, *b, *c]);
                if s > 0.0 {
                    up += s;
                } else {
                    down -= s;
                }
            }
        }
        down > up
    };
    let pin_list: Vec<(usize, [f64; 2])> = pins.iter().map(|&(v, p)| (v, if mirror { [-p[0], p[1]] } else { p })).collect();
    let lock = if locked { Some(pin_list.as_slice()) } else { None };
    let mut uv = match method {
        UnwrapMethod::Conformal | UnwrapMethod::MinimumStretch => lscm(isl, &refs3, lock),
        UnwrapMethod::Angle => {
            let ang = abf_angles(isl, &refs3);
            let refs: Vec<[[f64; 2]; 3]> = isl
                .tris
                .iter()
                .zip(&ang)
                .map(|(t, a)| ref_tri_from_angles(*a, (isl.pos[t[1]] - isl.pos[t[0]]).len().fmax(1e-12)))
                .collect();
            let uv_abf = lscm(isl, &refs, lock);
            // Keep the angle-based result unless it flips more than plain LSCM.
            let flips = |uv: &[[f64; 2]]| isl.tris[..isl.n_real].iter().filter(|t| area2(&[uv[t[0]], uv[t[1]], uv[t[2]]]) <= 0.0).count();
            let f_abf = flips(&uv_abf);
            if f_abf == 0 {
                uv_abf
            } else {
                let uv_c = lscm(isl, &refs3, lock);
                if flips(&uv_c) < f_abf { uv_c } else { uv_abf }
            }
        }
    };
    if !locked {
        normalize_area(isl, &mut uv);
    }
    if method == UnwrapMethod::MinimumStretch {
        let mut refs3 = refs3;
        // Pinned: relax at the layout's own scale (the pins fix it).
        let k = if locked { uv_scale_of(isl, &uv) } else { 1.0 };
        let sc_of = |i: usize| tri_scale.and_then(|s| s.get(i).copied()).unwrap_or(1.0) * k;
        for (i, r) in refs3.iter_mut().enumerate() {
            let s = sc_of(i);
            for p in r.iter_mut() {
                *p = [p[0] * s, p[1] * s];
            }
        }
        let fixed: Vec<usize> = pin_list.iter().map(|&(v, _)| v).collect();
        arap(isl, &refs3, &mut uv, iterations.max(1), if locked { &fixed } else { &[] });
        if !locked {
            normalize_area(isl, &mut uv);
        }
    }
    if mirror {
        for p in uv.iter_mut() {
            p[0] = -p[0];
        }
    }
    uv
}

/// sqrt(UV area / 3D area) of the island's real triangles (1 when either is zero).
fn uv_scale_of(isl: &Island, uv: &[[f64; 2]]) -> f64 {
    let (mut a3, mut a2) = (0.0, 0.0);
    for t in &isl.tris[..isl.n_real] {
        a3 += 0.5 * (isl.pos[t[1]] - isl.pos[t[0]]).cross(isl.pos[t[2]] - isl.pos[t[0]]).len();
        a2 += 0.5 * area2(&[uv[t[0]], uv[t[1]], uv[t[2]]]).abs();
    }
    if a3 > 0.0 && a2 > 0.0 { (a2 / a3).sqrt() } else { 1.0 }
}

/// Scale UVs so the real triangles' UV area equals their 3D area.
fn normalize_area(isl: &Island, uv: &mut [[f64; 2]]) {
    let mut a3 = 0.0;
    let mut a2 = 0.0;
    for t in &isl.tris[..isl.n_real] {
        a3 += 0.5 * (isl.pos[t[1]] - isl.pos[t[0]]).cross(isl.pos[t[2]] - isl.pos[t[0]]).len();
        a2 += 0.5 * area2(&[uv[t[0]], uv[t[1]], uv[t[2]]]).abs();
    }
    if a2 > 1e-300 && a3 > 0.0 {
        let s = (a3 / a2).sqrt();
        for p in uv.iter_mut() {
            p[0] *= s;
            p[1] *= s;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Distortion metrics
// ---------------------------------------------------------------------------------------------

/// Accumulates angle and area distortion over faces' UVs.
#[derive(Default)]
pub struct Distortion {
    ang_sum: f64,
    ang_n: usize,
    flipped: usize,
}

impl Distortion {
    /// Mean angle error (degrees), area error, and the number of faces with a mirrored or
    /// collapsed UV triangle.
    pub fn report(mesh: &PolyMesh, faces: &[usize]) -> (f64, f64, usize) {
        let mut d = Distortion::default();
        // Area error relative to each face set's overall scale.
        let mut rows: Vec<(f64, f64)> = Vec::new();
        for &f in faces {
            let fc = &mesh.faces[f];
            if fc.uvs.len() != fc.verts.len() {
                continue;
            }
            let mut face_flipped = false;
            for [a, b, c] in mesh.triangulate_face_corners(f) {
                let (p0, p1, p2) = (mesh.verts[fc.verts[a]], mesh.verts[fc.verts[b]], mesh.verts[fc.verts[c]]);
                let a3 = 0.5 * (p1 - p0).cross(p2 - p0).len();
                if a3 < 1e-14 {
                    continue;
                }
                let q = [fc.uvs[a], fc.uvs[b], fc.uvs[c]].map(|u| [u[0] as f64, u[1] as f64]);
                let au = 0.5 * area2(&q);
                if au <= 0.0 {
                    face_flipped = true;
                }
                let r3 = tri_angles(&ref_tri(p0, p1, p2));
                let r2 = tri_angles(&q);
                for k in 0..3 {
                    d.ang_sum += (r3[k] - r2[k]).abs();
                    d.ang_n += 1;
                }
                rows.push((a3, au.abs()));
            }
            if face_flipped {
                d.flipped += 1;
            }
        }
        let tot3: f64 = rows.iter().map(|r| r.0).sum();
        let tot2: f64 = rows.iter().map(|r| r.1).sum();
        let mean = if tot3 > 0.0 { tot2 / tot3 } else { 1.0 };
        let mut area_err = 0.0;
        if tot3 > 0.0 && mean > 0.0 {
            for (a3, a2) in &rows {
                area_err += a3 * ((a2 / a3).fmax(1e-12) / mean).fln().abs();
            }
            area_err /= tot3;
        }
        let ang = if d.ang_n > 0 { (d.ang_sum / d.ang_n as f64).to_degrees() } else { 0.0 };
        (ang, area_err, d.flipped)
    }
}

// ---------------------------------------------------------------------------------------------
// The unwrap
// ---------------------------------------------------------------------------------------------

/// Unwrap with islands cut at seams. Only `opts.faces` (or all faces) get new UVs.
pub fn unwrap_islands(mesh: &mut PolyMesh, opts: &UnwrapOptions) -> Result<UnwrapReport, String> {
    if mesh.faces.is_empty() {
        return Err("unwrap: empty mesh".into());
    }
    if !(opts.aspect.is_finite() && opts.aspect > 0.0) {
        return Err("unwrap: aspect must be a positive number (texture width / height)".into());
    }
    let faces: Vec<usize> = match &opts.faces {
        Some(f) => {
            let mut f: Vec<usize> = f.iter().copied().filter(|&i| i < mesh.faces.len()).collect();
            f.sort_unstable();
            f.dedup();
            if f.is_empty() {
                return Err("unwrap: the face selection is empty".into());
            }
            f
        }
        None => (0..mesh.faces.len()).collect(),
    };
    let mut seams = marks::edge_marks(mesh, EdgeMark::Seam);
    seams.extend(opts.extra_seams.iter().map(|&(a, b)| edge_key(a, b)));
    let topo = Topology::new(mesh);
    let cut = |e: (usize, usize), _a: usize, _b: usize| seams.contains(&e);
    let mut groups = face_components(&faces, &topo, &cut, mesh.faces.len());
    if let Some(ang) = opts.angle {
        groups = groups.into_iter().flat_map(|g| angle_charts(mesh, &g, &topo, &cut, ang)).collect();
    }
    let mut islands: Vec<Island> = Vec::new();
    let mut auto_split = 0;
    for g in groups {
        let isl = build_island(mesh, &g, &topo, &cut);
        if isl.has_boundary() {
            islands.push(isl);
            continue;
        }
        // Closed island (no seam opens it): split by angle until every piece has a boundary.
        auto_split += 1;
        let mut work = vec![(g, 66.0f64)];
        while let Some((fs, ang)) = work.pop() {
            for sub in angle_charts(mesh, &fs, &topo, &cut, ang) {
                let si = build_island(mesh, &sub, &topo, &cut);
                if si.has_boundary() || sub.len() <= 1 || ang <= 5.0 {
                    islands.push(si);
                } else {
                    work.push((sub, ang * 0.5));
                }
            }
        }
    }
    let pin_flags = crate::attributes::layer(mesh, crate::uv_tools::PIN_LAYER).is_some().then(|| crate::uv_tools::pins(mesh));
    let mut items: Vec<PackItem> = Vec::with_capacity(islands.len());
    let mut pinned_island = vec![false; islands.len()];
    let uncut: Vec<(usize, usize, String)> =
        islands.iter().enumerate().filter_map(|(i, isl)| isl.uncut_reason(mesh).map(|why| (i + 1, isl.faces.len(), why))).collect();
    for (ii, isl) in islands.iter_mut().enumerate() {
        if opts.fill_holes {
            isl.fill_holes();
        }
        // Pinned UV vertices: the mean of their pinned corners' current UVs (Blender's
        // p_vert_load_pin_select_uvs), in the aspect-corrected frame of the solve.
        let mut pins: Vec<(usize, [f64; 2])> = Vec::new();
        let mut area_before = 0.0;
        if let Some(pf) = &pin_flags {
            let mut acc: std::collections::BTreeMap<usize, ([f64; 2], usize)> = std::collections::BTreeMap::new();
            for (fk, &f) in isl.faces.iter().enumerate() {
                let fc = &mesh.faces[f];
                if fc.uvs.len() != fc.verts.len() {
                    continue;
                }
                for ci in 0..fc.verts.len() {
                    if pf[f].get(ci).copied().unwrap_or(false) {
                        let e = acc.entry(isl.corner_uv[fk][ci]).or_insert(([0.0, 0.0], 0));
                        e.0[0] += f64::from(fc.uvs[ci][0]) * opts.aspect;
                        e.0[1] += f64::from(fc.uvs[ci][1]);
                        e.1 += 1;
                    }
                }
            }
            pins = acc.into_iter().map(|(v, (s, n))| (v, [s[0] / n as f64, s[1] / n as f64])).collect();
            if pins.len() == 1 {
                for &f in &isl.faces {
                    let fc = &mesh.faces[f];
                    if fc.uvs.len() == fc.verts.len() {
                        for [a, b, c] in mesh.triangulate_face_corners(f) {
                            let q = [a, b, c].map(|k| [f64::from(fc.uvs[k][0]) * opts.aspect, f64::from(fc.uvs[k][1])]);
                            area_before += 0.5 * area2(&q).abs();
                        }
                    }
                }
            }
        }
        pinned_island[ii] = !pins.is_empty();
        // Importance weights: per triangle, the mean weight of its real corners.
        let tri_scale: Option<Vec<f64>> = match (&opts.weights, opts.method) {
            (Some((w, k)), UnwrapMethod::MinimumStretch) => {
                let mut wv = vec![f64::NAN; isl.pos.len()];
                for (fk, &f) in isl.faces.iter().enumerate() {
                    for (ci, &v) in mesh.faces[f].verts.iter().enumerate() {
                        wv[isl.corner_uv[fk][ci]] = w.get(v).copied().unwrap_or(1.0);
                    }
                }
                let (base, sign) = (1.0 + k.abs(), if *k >= 0.0 { 1.0 } else { -1.0 });
                Some(
                    isl.tris
                        .iter()
                        .map(|t| {
                            let real: Vec<f64> = t.iter().map(|&i| wv[i]).filter(|x| x.is_finite()).collect();
                            let m = if real.is_empty() { 0.5 } else { real.iter().sum::<f64>() / real.len() as f64 };
                            base.fpowf(sign * (2.0 * m - 1.0))
                        })
                        .collect(),
                )
            }
            _ => None,
        };
        let mut uv = solve_island(isl, opts.method, opts.iterations, tri_scale.as_deref(), &pins);
        uv.truncate(isl.n_real_verts);
        if let [(pv, puv)] = pins[..] {
            // One pin (Blender's p_chart_lscm_transform_single_pin): keep the UV area the island
            // had, then put the pin back.
            let a_new: f64 = isl.tris[..isl.n_real].iter().map(|t| 0.5 * area2(&[uv[t[0]], uv[t[1]], uv[t[2]]]).abs()).sum();
            if a_new > 0.0 && area_before > 0.0 {
                let s = (area_before / a_new).sqrt();
                for p in uv.iter_mut() {
                    *p = [p[0] * s, p[1] * s];
                }
            }
            let d = [puv[0] - uv[pv][0], puv[1] - uv[pv][1]];
            for p in uv.iter_mut() {
                *p = [p[0] + d[0], p[1] + d[1]];
            }
        }
        if (opts.aspect - 1.0).abs() > 1e-12 {
            for p in uv.iter_mut() {
                p[0] /= opts.aspect;
            }
        }
        items.push(PackItem { pts: uv, tris: isl.tris[..isl.n_real].to_vec(), polys: isl.corner_uv.clone() });
    }
    // Islands with pins stay where they are (Blender packs the unwrap with PIN_IGNORE).
    let mut free: Vec<PackItem> = Vec::new();
    let mut held: Vec<Option<PackItem>> = Vec::with_capacity(items.len());
    for (it, &p) in items.into_iter().zip(&pinned_island) {
        if p {
            held.push(Some(it));
        } else {
            free.push(it);
            held.push(None);
        }
    }
    let utilization = if free.is_empty() { 0.0 } else { uv_pack::pack(&mut free, &opts.pack)?.utilization };
    let mut free_iter = free.into_iter();
    for (isl, h) in islands.iter().zip(held) {
        let Some(it) = h.or_else(|| free_iter.next()) else { continue };
        for (k, &f) in isl.faces.iter().enumerate() {
            mesh.faces[f].uvs = isl.corner_uv[k].iter().map(|&u| [it.pts[u][0] as f32, it.pts[u][1] as f32]).collect();
        }
    }
    let (ang, area, flipped) = Distortion::report(mesh, &faces);
    Ok(UnwrapReport { islands: islands.len(), auto_split, flipped, angle_error_deg: ang, area_error: area, utilization, uncut })
}

// ---------------------------------------------------------------------------------------------
// Tools on existing UVs
// ---------------------------------------------------------------------------------------------

/// Existing UV islands as pack items: per island, the faces, each face's corner -> point map,
/// and the item.
pub(crate) fn islands_as_items(mesh: &PolyMesh, only: Option<&HashSet<usize>>) -> Vec<(Vec<usize>, Vec<Vec<usize>>, PackItem)> {
    let mut out = Vec::new();
    for isl in marks::uv_islands(mesh) {
        if let Some(sel) = only {
            if !isl.iter().any(|f| sel.contains(f)) {
                continue;
            }
        }
        let isl = blender_face_order(mesh, &isl);
        let mut pts: Vec<[f64; 2]> = Vec::new();
        let mut key: HashMap<(usize, i64, i64), usize> = HashMap::default();
        let mut corner_pt = Vec::with_capacity(isl.len());
        let mut tris = Vec::new();
        for &f in &isl {
            let fc = &mesh.faces[f];
            let mut cp = Vec::with_capacity(fc.verts.len());
            for (ci, &v) in fc.verts.iter().enumerate() {
                let u = fc.uvs[ci];
                let k = (v, (u[0] as f64 * 1e5).round() as i64, (u[1] as f64 * 1e5).round() as i64);
                let id = *key.entry(k).or_insert_with(|| {
                    pts.push([u[0] as f64, u[1] as f64]);
                    pts.len() - 1
                });
                cp.push(id);
            }
            for [a, b, c] in mesh.triangulate_face_corners(f) {
                tris.push([cp[a], cp[b], cp[c]]);
            }
            corner_pt.push(cp);
        }
        let polys = corner_pt.clone();
        out.push((isl, corner_pt, PackItem { pts, tris, polys }));
    }
    out
}

/// The faces of a UV island in the order Blender's `BM_mesh_calc_face_groups` visits them: a
/// depth-first walk from the lowest face across edges whose two sides share their UVs. The
/// packer traces faces in this order, which decides where the exact-shape search stops.
fn blender_face_order(mesh: &PolyMesh, isl: &[usize]) -> Vec<usize> {
    let Some(&seed) = isl.iter().min() else { return Vec::new() };
    let close = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() <= 1e-5 && (a[1] - b[1]).abs() <= 1e-5;
    let mut by_edge: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    for &f in isl {
        let v = &mesh.faces[f].verts;
        for (k, &a) in v.iter().enumerate() {
            let b = v[(k + 1) % v.len()];
            by_edge.entry((a.min(b), a.max(b))).or_default().push(f);
        }
    }
    let uv_at = |f: usize, v: usize| -> Option<[f32; 2]> {
        let fc = &mesh.faces[f];
        fc.verts.iter().position(|&x| x == v).and_then(|i| fc.uvs.get(i).copied())
    };
    let mut seen: HashSet<usize> = [seed].into_iter().collect();
    let mut stack = vec![seed];
    let mut out = Vec::with_capacity(isl.len());
    while let Some(f) = stack.pop() {
        out.push(f);
        let fc = &mesh.faces[f];
        let n = fc.verts.len();
        for (k, &a) in fc.verts.iter().enumerate() {
            let b = fc.verts[(k + 1) % n];
            let (Some(ua), Some(ub)) = (fc.uvs.get(k).copied(), fc.uvs.get((k + 1) % n).copied()) else { continue };
            for &g in by_edge.get(&(a.min(b), a.max(b))).map_or(&[][..], Vec::as_slice) {
                if g == f || seen.contains(&g) {
                    continue;
                }
                if matches!((uv_at(g, a), uv_at(g, b)), (Some(ga), Some(gb)) if close(ua, ga) && close(ub, gb)) {
                    seen.insert(g);
                    stack.push(g);
                }
            }
        }
    }
    // Faces the walk does not reach keep their order at the end.
    out.extend(isl.iter().copied().filter(|f| !seen.contains(f)));
    out
}

/// One island: its faces, per-face corner points, and its packed placement.
type PackedIsland = (Vec<usize>, Vec<Vec<usize>>, PackItem);

fn write_items(mesh: &mut PolyMesh, isl: &[PackedIsland]) {
    for (faces, cp, it) in isl {
        for (k, &f) in faces.iter().enumerate() {
            mesh.faces[f].uvs = cp[k].iter().map(|&i| [it.pts[i][0] as f32, it.pts[i][1] as f32]).collect();
        }
    }
}

fn require_uvs(mesh: &PolyMesh, what: &str) -> Result<(), String> {
    if mesh.faces.iter().any(|f| !f.uvs.is_empty() && f.uvs.len() == f.verts.len()) {
        Ok(())
    } else {
        Err(format!("{what}: the part has no UVs (unwrap or project first)"))
    }
}

/// Blender's `udim_source`: the region `pack_islands` packs into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UdimSource {
    /// `CLOSEST_UDIM`: the unit tile holding the centre of the islands' bounds.
    ClosestUdim,
    /// `ORIGINAL_AABB`: the islands' own bounding box (packed at its height, its width / height
    /// aspect kept).
    OriginalAabb,
    /// `CUSTOM_REGION`: the box `min .. max`.
    Region([f64; 2], [f64; 2]),
}

/// Options of `pack_islands` beyond the packer's.
#[derive(Clone, Copy, Debug)]
pub struct PackIslandsOptions {
    /// Islands whose UV triangles overlap are packed together as one.
    pub merge_overlap: bool,
    /// Islands holding a pinned UV (the `uv_pin` corner layer) follow this rule.
    pub pin: Option<uv_pack::PinMethod>,
    pub udim: UdimSource,
}

impl Default for PackIslandsOptions {
    fn default() -> Self {
        Self { merge_overlap: false, pin: None, udim: UdimSource::ClosestUdim }
    }
}

/// Do two UV triangles overlap with positive area? Touching edges and corners do not count
/// (separating axis over the six edges, 1e-7 UV units of slack).
pub(crate) fn tris_overlap(a: &[[f64; 2]; 3], b: &[[f64; 2]; 3]) -> bool {
    for (t, o) in [(a, b), (b, a)] {
        let orient = (t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[1][1] - t[0][1]) * (t[2][0] - t[0][0]);
        if orient == 0.0 {
            return false;
        }
        for i in 0..3 {
            let (p, q) = (t[i], t[(i + 1) % 3]);
            let len = ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt();
            if len == 0.0 {
                continue;
            }
            // Unit normal pointing out of `t`: `o` is separated when it lies entirely beyond it.
            let n = [(q[1] - p[1]) * orient.signum() / len, -(q[0] - p[0]) * orient.signum() / len];
            let d0 = n[0] * p[0] + n[1] * p[1];
            let min_o = o.iter().map(|r| n[0] * r[0] + n[1] * r[1]).fold(f64::INFINITY, f64::fmin);
            if min_o >= d0 - 1e-7 {
                return false;
            }
        }
    }
    true
}

/// Groups of islands whose UV triangles overlap (sorted, by smallest member).
pub(crate) fn overlap_groups(items: &[PackItem]) -> Vec<Vec<usize>> {
    let n = items.len();
    let bb: Vec<[f64; 4]> = items
        .iter()
        .map(|it| it.pts.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| [b[0].fmin(p[0]), b[1].fmin(p[1]), b[2].fmax(p[0]), b[3].fmax(p[1])]))
        .collect();
    let mut uf = marks::UnionFind::new(n);
    for i in 0..n {
        for j in i + 1..n {
            let (a, b) = (bb[i], bb[j]);
            if a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1] {
                continue;
            }
            let hit = items[i].tris.iter().any(|ti| {
                let ta = [items[i].pts[ti[0]], items[i].pts[ti[1]], items[i].pts[ti[2]]];
                items[j].tris.iter().any(|tj| tris_overlap(&ta, &[items[j].pts[tj[0]], items[j].pts[tj[1]], items[j].pts[tj[2]]]))
            });
            if hit {
                uf.union(i, j);
            }
        }
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut root_group: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        let r = uf.find(i);
        match root_group[r] {
            Some(g) => groups[g].push(i),
            None => {
                root_group[r] = Some(groups.len());
                groups.push(vec![i]);
            }
        }
    }
    groups
}

/// `pack_islands(...)`: repack the existing UV islands (all, or those touching `faces`).
pub fn pack_islands(mesh: &mut PolyMesh, opts: &PackOptions, faces: Option<&[usize]>, extra: &PackIslandsOptions) -> Result<uv_pack::PackReport, String> {
    require_uvs(mesh, "pack_islands")?;
    let sel: Option<HashSet<usize>> = faces.map(|f| f.iter().copied().collect());
    let mut isl = islands_as_items(mesh, sel.as_ref());
    if isl.is_empty() {
        return Err("pack_islands: no UV island in the selection".into());
    }
    let singles: Vec<PackItem> = isl.iter().map(|x| x.2.clone()).collect();
    // Items to pack: single islands, or groups of overlapping ones packed rigidly together.
    let groups: Vec<Vec<usize>> = if extra.merge_overlap { overlap_groups(&singles) } else { (0..singles.len()).map(|i| vec![i]).collect() };
    let mut items: Vec<PackItem> = groups
        .iter()
        .map(|g| {
            let mut it = PackItem::default();
            for &i in g {
                let base = it.pts.len();
                it.pts.extend_from_slice(&singles[i].pts);
                it.tris.extend(singles[i].tris.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
                it.polys.extend(singles[i].polys.iter().map(|q| q.iter().map(|&k| k + base).collect::<Vec<usize>>()));
            }
            it
        })
        .collect();
    // Pinned islands.
    let mut o = opts.clone();
    if let Some(pm) = extra.pin {
        let pins = crate::uv_tools::pins(mesh);
        o.constraints = groups
            .iter()
            .map(|g| if g.iter().any(|&i| isl[i].0.iter().any(|&f| pins[f].iter().any(|&p| p))) { pm.constraint() } else { uv_pack::Constraint::default() })
            .collect();
    }
    // Target region, packed at its height with its width / height aspect.
    let (lo, hi) = items.iter().flat_map(|it| it.pts.iter()).fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), p| ([lo[0].fmin(p[0]), lo[1].fmin(p[1])], [hi[0].fmax(p[0]), hi[1].fmax(p[1])]));
    let (origin, size) = match extra.udim {
        UdimSource::ClosestUdim => ([((lo[0] + hi[0]) * 0.5).floor(), ((lo[1] + hi[1]) * 0.5).floor()], [1.0, 1.0]),
        UdimSource::OriginalAabb => (lo, [(hi[0] - lo[0]).fmax(1e-12), (hi[1] - lo[1]).fmax(1e-12)]),
        UdimSource::Region(a, b) => {
            if !(b[0] > a[0] && b[1] > a[1]) {
                return Err("pack_islands: the region must be ((u0, v0), (u1, v1)) with u1 > u0 and v1 > v0".into());
            }
            (a, [b[0] - a[0], b[1] - a[1]])
        }
    };
    let side = size[1];
    o.aspect = size[0] / size[1];
    let locked: Vec<bool> = (0..items.len()).map(|i| o.constraints.get(i).is_some_and(|c| c.locked)).collect();
    for it in items.iter_mut() {
        for p in it.pts.iter_mut() {
            *p = [(p[0] - origin[0]) / side, (p[1] - origin[1]) / side];
        }
    }
    let rep = uv_pack::pack(&mut items, &o)?;
    for it in items.iter_mut() {
        for p in it.pts.iter_mut() {
            *p = [origin[0] + p[0] * side, origin[1] + p[1] * side];
        }
    }
    // Back to single islands (locked ones exactly as they were).
    for ((g, it), &lk) in groups.iter().zip(&items).zip(&locked) {
        if lk {
            continue;
        }
        let mut off = 0;
        for &i in g {
            let n = isl[i].2.pts.len();
            isl[i].2.pts = it.pts[off..off + n].to_vec();
            off += n;
        }
    }
    write_items(mesh, &isl);
    Ok(rep)
}

fn item_area_3d(mesh: &PolyMesh, faces: &[usize]) -> f64 {
    faces.iter().map(|&f| mesh.face_area(f)).sum()
}

fn item_area_uv(it: &PackItem) -> f64 {
    it.tris.iter().map(|t| 0.5 * area2(&[it.pts[t[0]], it.pts[t[1]], it.pts[t[2]]]).abs()).sum()
}

/// 3D position of each island point.
fn item_positions(mesh: &PolyMesh, x: &PackedIsland) -> Vec<Vec3> {
    let mut pos = vec![Vec3::ZERO; x.2.pts.len()];
    for (k, &f) in x.0.iter().enumerate() {
        for (ci, &v) in mesh.faces[f].verts.iter().enumerate() {
            pos[x.1[k][ci]] = mesh.verts[v];
        }
    }
    pos
}

fn bbox_mid(pts: &[[f64; 2]]) -> [f64; 2] {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in pts {
        for k in 0..2 {
            lo[k] = lo[k].fmin(p[k]);
            hi[k] = hi[k].fmax(p[k]);
        }
    }
    [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5]
}

/// Blender's `uv_parametrizer_average` shear / non-uniform pass on one island: up to 10 rounds
/// of `u' = su u + c v, v' = v / su`, with `su = sqrt(sum |dP/du| A / sum |dP/dv| A)` (scale_uv)
/// and `c` the area-weighted mean cosine between dP/du and dP/dv, clamped to +-0.5 (shear).
fn shear_scale_island(pts: &mut [[f64; 2]], tris: &[[usize; 3]], pos: &[Vec3], scale_uv: bool, shear: bool) {
    for _ in 0..10 {
        let (mut scale_cou, mut scale_cov, mut scale_cross, mut weight_sum) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for t in tris {
            let (a, b, c) = (pts[t[0]], pts[t[1]], pts[t[2]]);
            let s = [[a[0] - c[0], a[1] - c[1]], [b[0] - c[0], b[1] - c[1]]];
            let det = s[0][0] * s[1][1] - s[0][1] * s[1][0];
            if det == 0.0 {
                continue;
            }
            let m = [[s[1][1] / det, -s[0][1] / det], [-s[1][0] / det, s[0][0] / det]];
            let (da, db) = (pos[t[0]] - pos[t[2]], pos[t[1]] - pos[t[2]]);
            let cou = da * m[0][0] + db * m[0][1];
            let cov = da * m[1][0] + db * m[1][1];
            let w = 0.5 * da.cross(db).len();
            scale_cou += cou.len() * w;
            scale_cov += cov.len() * w;
            if shear {
                let (nu, nv) = (cou.normalized(), cov.normalized());
                scale_cross += nu.dot(nv) * w;
            }
            weight_sum += w;
        }
        if scale_cou * scale_cov < 1e-10 {
            break;
        }
        let su = if scale_uv { (scale_cou / scale_cov).sqrt() } else { 1.0 };
        let c = if weight_sum > 0.0 { (scale_cross / weight_sum).clamp(-0.5, 0.5) } else { 0.0 };
        for p in pts.iter_mut() {
            *p = [su * p[0] + c * p[1], p[1] / su];
        }
        if (su - 1.0).abs() + c.abs() + (1.0 / su - 1.0).abs() < 1e-6 {
            break;
        }
    }
}

/// `average_island_scale(scale_uv=, shear=)` (Blender's Average Islands Scale): optionally
/// straighten each island (shear) and balance its U and V scale (scale_uv), then scale each
/// island about its bounding-box centre so every island has the same UV-to-surface area ratio
/// (the total UV area is kept). Returns the island count.
pub fn average_island_scale(mesh: &mut PolyMesh, faces: Option<&[usize]>, scale_uv: bool, shear: bool) -> Result<usize, String> {
    require_uvs(mesh, "average_island_scale")?;
    let sel: Option<HashSet<usize>> = faces.map(|f| f.iter().copied().collect());
    let mut isl = islands_as_items(mesh, sel.as_ref());
    // Each island keeps its bounding-box centre (Blender's `chart->origin`).
    let origins: Vec<[f64; 2]> = isl.iter().map(|x| bbox_mid(&x.2.pts)).collect();
    if scale_uv || shear {
        for x in isl.iter_mut() {
            let pos = item_positions(mesh, x);
            shear_scale_island(&mut x.2.pts, &x.2.tris, &pos, scale_uv, shear);
        }
    }
    let tot_uv: f64 = isl.iter().map(|x| item_area_uv(&x.2)).sum();
    let tot_3d: f64 = isl.iter().map(|x| item_area_3d(mesh, &x.0)).sum();
    if tot_uv <= 0.0 || tot_3d <= 0.0 {
        return Err("average_island_scale: the islands have no area".into());
    }
    let tot_fac = tot_3d / tot_uv;
    for x in isl.iter_mut() {
        let (a2, a3) = (item_area_uv(&x.2), item_area_3d(mesh, &x.0));
        if a2 <= 0.0 || a3 <= 0.0 {
            continue;
        }
        let s = ((a3 / a2) / tot_fac).sqrt();
        let c = bbox_mid(&x.2.pts);
        for p in x.2.pts.iter_mut() {
            *p = [c[0] + (p[0] - c[0]) * s, c[1] + (p[1] - c[1]) * s];
        }
    }
    for (x, o) in isl.iter_mut().zip(&origins) {
        let c = bbox_mid(&x.2.pts);
        for p in x.2.pts.iter_mut() {
            *p = [p[0] - c[0] + o[0], p[1] - c[1] + o[1]];
        }
    }
    write_items(mesh, &isl);
    Ok(isl.len())
}

/// `minimize_stretch(iterations, fill_holes=, blend=)`: relax each existing island towards its 3D
/// shape (ARAP; with `fill_holes`, inner holes are closed by virtual fans during the solve), put
/// it back at its old UV centre and UV area, then mix `blend * old + (1 - blend) * relaxed`
/// (Blender's blend). Returns `(islands, angle error before, after)`.
pub fn minimize_stretch(mesh: &mut PolyMesh, iterations: usize, faces: Option<&[usize]>, fill_holes: bool, blend: f64) -> Result<(usize, f64, f64), String> {
    require_uvs(mesh, "minimize_stretch")?;
    if !(blend.is_finite() && (0.0..=1.0).contains(&blend)) {
        return Err("minimize_stretch: blend must be between 0 and 1".into());
    }
    let sel: Option<HashSet<usize>> = faces.map(|f| f.iter().copied().collect());
    let mut isl = islands_as_items(mesh, sel.as_ref());
    let all: Vec<usize> = isl.iter().flat_map(|x| x.0.iter().copied()).collect();
    let (before, _, _) = Distortion::report(mesh, &all);
    if iterations == 0 {
        // Blender's default from a script: zero iterations, so nothing moves (0 only means
        // "until stopped" when the operator runs interactively).
        return Ok((isl.len(), before, before));
    }
    let pin_flags = crate::attributes::layer(mesh, crate::uv_tools::PIN_LAYER).is_some().then(|| crate::uv_tools::pins(mesh));
    for x in isl.iter_mut() {
        // Rebuild a solver island with UV vertices = the island's points.
        let mut pos = vec![Vec3::ZERO; x.2.pts.len()];
        for (k, &f) in x.0.iter().enumerate() {
            for (ci, &v) in mesh.faces[f].verts.iter().enumerate() {
                pos[x.1[k][ci]] = mesh.verts[v];
            }
        }
        let mut is = Island { faces: x.0.clone(), corner_uv: x.1.clone(), pos, tris: x.2.tris.clone(), n_real: x.2.tris.len(), n_real_verts: x.2.pts.len() };
        if fill_holes {
            is.fill_holes();
        }
        let refs3: Vec<[[f64; 2]; 3]> = is.tris.iter().map(|t| ref_tri(is.pos[t[0]], is.pos[t[1]], is.pos[t[2]])).collect();
        let a_old = item_area_uv(&x.2);
        let n = x.2.pts.len() as f64;
        let c_old = x.2.pts.iter().fold([0.0, 0.0], |acc, p| [acc[0] + p[0] / n, acc[1] + p[1] / n]);
        let mut uv = x.2.pts.clone();
        // Virtual hole centres start at the mean UV of their rim.
        let mut acc = vec![([0.0f64; 2], 0usize); is.pos.len() - is.n_real_verts];
        for t in &is.tris[is.n_real..] {
            let (a, c) = (t[1], t[2]);
            if c >= is.n_real_verts && a < is.n_real_verts {
                let e = &mut acc[c - is.n_real_verts];
                e.0 = [e.0[0] + uv[a][0], e.0[1] + uv[a][1]];
                e.1 += 1;
            }
        }
        uv.extend(acc.iter().map(|(s, n)| [s[0] / (*n).max(1) as f64, s[1] / (*n).max(1) as f64]));
        // Work at true scale (orientation of the layout must be counter-clockwise for ARAP).
        let signed: f64 = is.tris.iter().map(|t| area2(&[uv[t[0]], uv[t[1]], uv[t[2]]])).sum();
        let mirrored = signed < 0.0;
        if mirrored {
            for p in uv.iter_mut() {
                p[0] = -p[0];
            }
        }
        // Pinned UVs stay where they are (Blender's stretch minimizer skips pinned vertices).
        let mut fixed: Vec<usize> = Vec::new();
        if let Some(pf) = &pin_flags {
            for (k, &f) in x.0.iter().enumerate() {
                for (ci, &pt) in x.1[k].iter().enumerate() {
                    if pf[f].get(ci).copied().unwrap_or(false) {
                        fixed.push(pt);
                    }
                }
            }
            fixed.sort_unstable();
            fixed.dedup();
        }
        let refs3 = if fixed.is_empty() {
            normalize_area(&is, &mut uv);
            refs3
        } else {
            // Relax at the island's UV scale, around its pins.
            let k = uv_scale_of(&is, &uv);
            refs3.into_iter().map(|r| r.map(|p| [p[0] * k, p[1] * k])).collect()
        };
        arap(&is, &refs3, &mut uv, iterations, &fixed);
        uv.truncate(is.n_real_verts);
        if mirrored {
            for p in uv.iter_mut() {
                p[0] = -p[0];
            }
        }
        let tmp = PackItem { pts: uv.clone(), tris: x.2.tris.clone(), polys: Vec::new() };
        let a_new = item_area_uv(&tmp);
        let s = if a_new > 0.0 && a_old > 0.0 { (a_old / a_new).sqrt() } else { 1.0 };
        let c_new = uv.iter().fold([0.0, 0.0], |acc, p| [acc[0] + p[0] / n, acc[1] + p[1] / n]);
        let old = std::mem::take(&mut x.2.pts);
        let keep = !fixed.is_empty();
        x.2.pts = uv
            .iter()
            .zip(&old)
            .map(|(p, o)| {
                let q = if keep { *p } else { [c_old[0] + (p[0] - c_new[0]) * s, c_old[1] + (p[1] - c_new[1]) * s] };
                [blend * o[0] + (1.0 - blend) * q[0], blend * o[1] + (1.0 - blend) * q[1]]
            })
            .collect();
    }
    write_items(mesh, &isl);
    let (after, _, _) = Distortion::report(mesh, &all);
    Ok((isl.len(), before, after))
}
