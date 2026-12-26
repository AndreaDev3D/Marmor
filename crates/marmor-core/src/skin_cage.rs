//! `skin(points, edges=, radius=)` with Blender's construction (the Skin modifier, MOD_skin.cc):
//! a low-poly quad cage around a graph of points.
//!
//! Steps, as Blender: edges are subdivided so frames stay about one radius apart (the new points
//! spaced by `r^((rad1/rad0 + 1)/2)`, radii interpolated); edge frames are propagated from the
//! root of each island (a fresh Z-up frame after the root and after branch points, otherwise the
//! parent frame rotated onto the new edge); every point with one edge gets a capped frame, with two
//! edges a frame halfway between the edge frames (or two frames at a seam of a loop), an isolated
//! point a box. Frame corners around a branch point closer than half a frame side are merged, the
//! branch frames are joined by their convex hull (minus the quads the frames fill), hull triangles
//! are paired into quads (best-scoring flattest pairs first, symmetric across the symmetry planes),
//! frames that end up inside the hull are attached to the nearest hull face, branch smoothing moves
//! the hull vertices towards their neighbours, and finally neighbouring frames are bridged by quads.

use crate::fmath::Fmath;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};

/// Options for [`skin_cage`].
#[derive(Debug, Clone)]
pub struct SkinCageOpts {
    pub points: Vec<Vec3>,
    pub edges: Vec<(usize, usize)>,
    /// Per point (x, y) radius (Blender's skin radius; default 0.25, 0.25).
    pub radii: Vec<(f64, f64)>,
    /// Root points (one per island; islands without one use their lowest-index point).
    pub roots: Vec<bool>,
    /// Mark Loose points (a loose branch point does not subdivide its edges).
    pub loose: Vec<bool>,
    pub branch_smoothing: f64,
    /// X / Y / Z symmetry for pairing hull triangles (Blender default X only).
    pub symmetry: [bool; 3],
    pub smooth_shade: bool,
}

/// What [`skin_cage`] built (for the note line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkinCageReport {
    pub branch_points: usize,
    /// Frames that ended inside a branch hull and were attached to a hull face (or capped).
    pub detached_frames: usize,
    pub islands: usize,
}

type Mat3 = [Vec3; 3];

/// Undirected edges in order of first appearance, and the faces on each.
type EdgeFaces = (Vec<(usize, usize)>, HashMap<(usize, usize), Vec<usize>>);

fn angle_normalized(a: Vec3, b: Vec3) -> f64 {
    if a.dot(b) >= 0.0 {
        2.0 * ((a - b).len() / 2.0).fmin(1.0).fasin()
    } else {
        std::f64::consts::PI - 2.0 * ((-a - b).len() / 2.0).fmin(1.0).fasin()
    }
}

/// Blender's `rotate_normalized_v3_v3v3fl`: `p` rotated by `angle` about the unit `axis`.
fn rotate(p: Vec3, axis: Vec3, angle: f64) -> Vec3 {
    let (s, c) = angle.fsin_cos();
    p * c + axis.cross(p) * s + axis * (axis.dot(p) * (1.0 - c))
}

fn calc_edge_mat(a: Vec3, b: Vec3) -> Mat3 {
    let x = (b - a).normalized();
    let z_up = Vec3::Z;
    let dot = x.dot(z_up);
    let eps = f32::EPSILON as f64;
    if dot > -1.0 + eps && dot < 1.0 - eps {
        let y = z_up.cross(x).normalized();
        let z = x.cross(y).normalized();
        [x, y, z]
    } else {
        [x, Vec3::X, Vec3::Y]
    }
}

/// `normal_quad_v3`: normal from the two diagonals.
fn normal_quad(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> Vec3 {
    (a - c).cross(b - d).normalized()
}

fn half(r: (f64, f64)) -> f64 {
    (r.0 + r.1) * 0.5
}

#[derive(Clone, Copy, Default)]
struct Merge {
    frame: Option<(usize, usize)>,
    corner: usize,
    is_target: bool,
}

#[derive(Clone)]
struct Frame {
    verts: [usize; 4],
    co: [Vec3; 4],
    merge: [Merge; 4],
    inside_hull: [bool; 4],
    detached: bool,
}

impl Default for Frame {
    fn default() -> Self {
        Self { verts: [0; 4], co: [Vec3::ZERO; 4], merge: [Merge::default(); 4], inside_hull: [false; 4], detached: false }
    }
}

const CAP_START: u8 = 1;
const CAP_END: u8 = 2;
const SEAM_FRAME: u8 = 4;
const FLIP_NORMAL: u8 = 8;

#[derive(Clone, Default)]
struct Node {
    frames: Vec<Frame>,
    flag: u8,
    seam_edges: [usize; 2],
}

fn create_frame(co: Vec3, rad: (f64, f64), mat: &Mat3, offset: f64) -> Frame {
    let ry = mat[1] * rad.0;
    let rz = mat[2] * rad.1;
    let rx = mat[0] * offset;
    let mut f = Frame::default();
    f.co[3] = co + ry + rz + rx;
    f.co[2] = co - ry + rz + rx;
    f.co[1] = co - ry - rz + rx;
    f.co[0] = co + ry - rz + rx;
    f
}

/// A tiny polygon mesh with stable vertex / face indices (deleted elements are tombstones).
struct Bm {
    co: Vec<Vec3>,
    v_alive: Vec<bool>,
    faces: Vec<Option<Vec<usize>>>,
    keys: HashMap<Vec<usize>, usize>,
}

fn face_key(f: &[usize]) -> Vec<usize> {
    let mut k = f.to_vec();
    k.sort_unstable();
    k
}

impl Bm {
    fn new() -> Self {
        Self { co: Vec::new(), v_alive: Vec::new(), faces: Vec::new(), keys: HashMap::default() }
    }
    fn add_vert(&mut self, p: Vec3) -> usize {
        self.co.push(p);
        self.v_alive.push(true);
        self.co.len() - 1
    }
    /// `BM_face_create_verts(..., BM_CREATE_NO_DOUBLE)`: an existing face with these vertices is reused.
    fn add_face(&mut self, f: Vec<usize>) -> usize {
        let k = face_key(&f);
        if let Some(&i) = self.keys.get(&k) {
            if self.faces[i].is_some() {
                return i;
            }
        }
        self.faces.push(Some(f));
        let i = self.faces.len() - 1;
        self.keys.insert(k, i);
        i
    }
    fn kill_face(&mut self, i: usize) {
        if let Some(f) = self.faces[i].take() {
            let k = face_key(&f);
            if self.keys.get(&k) == Some(&i) {
                self.keys.remove(&k);
            }
        }
    }
    fn live_faces(&self) -> impl Iterator<Item = (usize, &Vec<usize>)> {
        self.faces.iter().enumerate().filter_map(|(i, f)| f.as_ref().map(|f| (i, f)))
    }
    /// Undirected edge -> faces, edges in order of first appearance.
    fn edge_faces(&self) -> EdgeFaces {
        let mut order = Vec::new();
        let mut map: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
        for (fi, f) in self.live_faces() {
            for k in 0..f.len() {
                let (a, b) = (f[k], f[(k + 1) % f.len()]);
                let e = (a.min(b), a.max(b));
                let ent = map.entry(e).or_default();
                if ent.is_empty() {
                    order.push(e);
                }
                ent.push(fi);
            }
        }
        (order, map)
    }
    fn edge_exists(&self, a: usize, b: usize) -> bool {
        self.live_faces().any(|(_, f)| (0..f.len()).any(|k| {
            let (x, y) = (f[k], f[(k + 1) % f.len()]);
            (x == a && y == b) || (x == b && y == a)
        }))
    }
    fn face_normal(&self, f: &[usize]) -> Vec3 {
        // Newell's method (BM_face_normal_update).
        let mut n = Vec3::ZERO;
        for k in 0..f.len() {
            let (p, q) = (self.co[f[k]], self.co[f[(k + 1) % f.len()]]);
            n.x += (p.y - q.y) * (p.z + q.z);
            n.y += (p.z - q.z) * (p.x + q.x);
            n.z += (p.x - q.x) * (p.y + q.y);
        }
        n.normalized()
    }
    fn tri_area(&self, f: &[usize]) -> f64 {
        (self.co[f[1]] - self.co[f[0]]).cross(self.co[f[2]] - self.co[f[0]]).len() * 0.5
    }
    /// `weld_verts`: every `from` vertex is replaced by its target in all faces; faces left with
    /// fewer than three corners are removed.
    fn weld(&mut self, map: &HashMap<usize, usize>) {
        for i in 0..self.faces.len() {
            let Some(f) = self.faces[i].clone() else { continue };
            if !f.iter().any(|v| map.contains_key(v)) {
                continue;
            }
            let mut g: Vec<usize> = f.iter().map(|v| *map.get(v).unwrap_or(v)).collect();
            g.dedup();
            while g.len() > 1 && g.first() == g.last() {
                g.pop();
            }
            self.kill_face(i);
            if g.len() >= 3 {
                let k = face_key(&g);
                self.faces[i] = Some(g);
                self.keys.insert(k, i);
            }
        }
        for &v in map.keys() {
            self.v_alive[v] = false;
        }
    }
}

fn is_quad_convex(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> bool {
    let na = (b - a).cross(c - a);
    let nb = (c - a).cross(d - a);
    let eps = f32::EPSILON as f64;
    let nor = match (na.len() > eps, nb.len() > eps) {
        (true, true) => (na.normalized() + nb.normalized()).normalized(),
        (true, false) => na.normalized(),
        (false, true) => nb.normalized(),
        _ => return false,
    };
    let t = if nor.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = nor.cross(t).normalized();
    let w = nor.cross(u);
    let p = |q: Vec3| (q.dot(u), q.dot(w));
    let v = [p(a), p(b), p(c), p(d)];
    let ccw = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (c.1 - a.1) * (b.0 - a.0) > (b.1 - a.1) * (c.0 - a.0);
    // The two diagonals must cross.
    let (v1, v2, v3, v4) = (v[0], v[2], v[1], v[3]);
    ccw(v1, v3, v4) != ccw(v2, v3, v4) && ccw(v1, v2, v3) != ccw(v1, v2, v4)
}

fn quad_symmetric(co: &[Vec3; 4], sym: [bool; 3]) -> bool {
    let t2 = 1e-4f64 * 1e-4;
    for axis in 0..3 {
        if !sym[axis] {
            continue;
        }
        let m = |p: Vec3| {
            let mut a = p.to_array();
            a[axis] = -a[axis];
            Vec3::from_array(a)
        };
        if (m(co[0]) - co[1]).len_sq() < t2 {
            if (m(co[2]) - co[3]).len_sq() < t2 {
                return true;
            }
        } else if (m(co[0]) - co[3]).len_sq() < t2 && (m(co[2]) - co[1]).len_sq() < t2 {
            return true;
        }
    }
    false
}

fn quad_crosses_symmetry(co: &[Vec3; 4], sym: [bool; 3]) -> bool {
    for (axis, &on) in sym.iter().enumerate() {
        if !on {
            continue;
        }
        let (mut l, mut r) = (false, false);
        for p in co {
            let c = p.to_array()[axis];
            if c < 0.0 {
                l = true;
            } else if c > 0.0 {
                r = true;
            }
            if l && r {
                return true;
            }
        }
    }
    false
}

/// `quad_from_tris`: the quad of two triangles sharing edge `e`, in the first triangle's order.
fn quad_from_tris(e: (usize, usize), t0: &[usize], t1: &[usize]) -> [usize; 4] {
    let opp = *t1.iter().find(|v| !t0.contains(v)).expect("triangles share an edge");
    let mut q = [0usize; 4];
    let mut j = 0;
    for i in 0..3 {
        q[j] = t0[i];
        let a = t0[i];
        let b = t0[(i + 1) % 3];
        if (a == e.0 || a == e.1) && (b == e.0 || b == e.1) {
            j += 1;
            q[j] = opp;
        }
        j += 1;
    }
    q
}

fn hull_merge_triangles(bm: &mut Bm, sym: [bool; 3]) {
    let (order, ef) = bm.edge_faces();
    let mut cand: Vec<(f64, usize, (usize, usize))> = Vec::new();
    for (k, e) in order.iter().enumerate() {
        let fs = &ef[e];
        if fs.len() != 2 {
            continue;
        }
        let (f0, f1) = (bm.faces[fs[0]].as_ref().expect("live face"), bm.faces[fs[1]].as_ref().expect("live face"));
        if f0.len() != 3 || f1.len() != 3 {
            continue;
        }
        let q = quad_from_tris(*e, f0, f1);
        let co = [bm.co[q[0]], bm.co[q[1]], bm.co[q[2]], bm.co[q[3]]];
        let mut score = (bm.tri_area(f0) + bm.tri_area(f1)) * bm.face_normal(f0).dot(bm.face_normal(f1));
        if quad_crosses_symmetry(&co, sym) {
            if quad_symmetric(&co, sym) {
                score *= 10.0;
            } else {
                continue;
            }
        }
        if !is_quad_convex(co[0], co[1], co[2], co[3]) {
            continue;
        }
        cand.push((score, k, *e));
    }
    cand.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut used: HashSet<usize> = HashSet::default();
    let mut kill: Vec<usize> = Vec::new();
    for (_, _, e) in cand {
        let fs = &ef[&e];
        let (a, b) = (fs[0], fs[1]);
        if used.contains(&a) || used.contains(&b) {
            continue;
        }
        if face_share_face(bm, a, b) {
            continue;
        }
        let q = quad_from_tris(e, bm.faces[a].as_ref().expect("live face"), bm.faces[b].as_ref().expect("live face"));
        used.insert(a);
        used.insert(b);
        kill.push(a);
        kill.push(b);
        bm.add_face(q.to_vec());
    }
    for f in kill {
        bm.kill_face(f);
    }
}

/// `BM_face_share_face_check`: some third face shares an edge with both.
fn face_share_face(bm: &Bm, a: usize, b: usize) -> bool {
    let edges = |f: &Vec<usize>| -> Vec<(usize, usize)> {
        (0..f.len()).map(|k| {
            let (x, y) = (f[k], f[(k + 1) % f.len()]);
            (x.min(y), x.max(y))
        }).collect()
    };
    let ea = edges(bm.faces[a].as_ref().expect("live face"));
    let eb = edges(bm.faces[b].as_ref().expect("live face"));
    for (fi, f) in bm.live_faces() {
        if fi == a || fi == b {
            continue;
        }
        let ef = edges(f);
        if ef.iter().any(|e| ea.contains(e)) && ef.iter().any(|e| eb.contains(e)) {
            return true;
        }
    }
    false
}

fn bridge_order(a: &[Vec3; 4], b: &[Vec3; 4]) -> [usize; 4] {
    let mut best = [0, 1, 2, 3];
    let mut shortest = f64::MAX;
    for i in 0..8 {
        let mut o = [0usize; 4];
        for (j, oj) in o.iter_mut().enumerate() {
            *oj = if i < 4 { (j + i) % 4 } else { 3 - ((j + i - 4) % 4) };
        }
        let len: f64 = (0..4).map(|j| (a[j] - b[o[j]]).len_sq()).sum();
        if len < shortest {
            shortest = len;
            best = o;
        }
    }
    best
}

fn connect_frames(bm: &mut Bm, f1: [usize; 4], f2: [usize; 4]) {
    let q = [[f2[0], f2[1], f1[1], f1[0]], [f2[1], f2[2], f1[2], f1[1]], [f2[2], f2[3], f1[3], f1[2]], [f2[3], f2[0], f1[0], f1[3]]];
    let mut cs = [Vec3::ZERO; 4];
    for i in 0..4 {
        cs[i] = (bm.co[q[i][0]] + bm.co[q[i][1]] + bm.co[q[i][2]] + bm.co[q[i][3]]) * 0.25;
    }
    let cent = (cs[0] + cs[1] + cs[2] + cs[3]) * 0.25;
    let mut dot = 0.0;
    for i in 0..4 {
        let no = normal_quad(bm.co[q[i][0]], bm.co[q[i][1]], bm.co[q[i][2]], bm.co[q[i][3]]);
        dot += no.dot(cent - cs[i]);
    }
    let swap = dot > 0.0;
    for qi in q {
        if swap {
            bm.add_face(vec![qi[3], qi[2], qi[1], qi[0]]);
        } else {
            bm.add_face(qi.to_vec());
        }
    }
}

fn isect_ray_tri(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f64> {
    let e1 = b - a;
    let e2 = c - a;
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t >= 0.0).then_some(t)
}

/// Builds Blender's skin cage. Errors when the result is not a valid closed solid (Blender's cage
/// can pass through itself at tight branches), naming the reason.
pub fn skin_cage(o: &SkinCageOpts, op_id: u32) -> Result<(PolyMesh, SkinCageReport), String> {
    let n0 = o.points.len();
    if n0 == 0 {
        return Err("skin: no points".into());
    }
    if o.radii.len() != n0 || o.roots.len() != n0 || o.loose.len() != n0 {
        return Err("skin: one radius, root and loose flag per point".into());
    }
    for &(a, b) in &o.edges {
        if a >= n0 || b >= n0 {
            return Err(format!("skin: edge ({a}, {b}): point {} does not exist ({n0} points)", a.max(b)));
        }
        if a == b {
            return Err(format!("skin: edge ({a}, {b}) is not between two different points"));
        }
    }
    {
        let mut seen = HashSet::default();
        for &(a, b) in &o.edges {
            if !seen.insert((a.min(b), a.max(b))) {
                return Err(format!("skin: edge ({a}, {b}) is given twice"));
            }
        }
    }
    for (i, r) in o.radii.iter().enumerate() {
        if !(r.0 > 0.0 && r.1 > 0.0 && r.0.is_finite() && r.1.is_finite()) {
            return Err(format!("skin: radius of point {i} must be > 0"));
        }
    }
    // Islands and default roots.
    let mut parent: Vec<usize> = (0..n0).collect();
    fn find(p: &mut [usize], x: usize) -> usize {
        let mut r = x;
        while p[r] != r {
            r = p[r];
        }
        let mut y = x;
        while p[y] != r {
            let n = p[y];
            p[y] = r;
            y = n;
        }
        r
    }
    for &(a, b) in &o.edges {
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        if ra != rb {
            parent[ra.max(rb)] = ra.min(rb);
        }
    }
    let mut roots = o.roots.clone();
    let mut islands: HashMap<usize, bool> = HashMap::default();
    for (v, &is_root) in o.roots.iter().enumerate() {
        let r = find(&mut parent, v);
        let e = islands.entry(r).or_insert(false);
        *e |= is_root;
    }
    for (&r, &has) in &islands {
        if !has {
            roots[r] = true; // lowest index of the island
        }
    }

    // 0) Subdivide edges (subdivide_base).
    let mut deg0 = vec![0usize; n0];
    for &(a, b) in &o.edges {
        deg0[a] += 1;
        deg0[b] += 1;
    }
    let mut pos = o.points.clone();
    let mut rad = o.radii.clone();
    let mut root = roots.clone();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for &(a, b) in &o.edges {
        let (ba, bb) = (deg0[a] > 2, deg0[b] > 2);
        let subd = if (ba && o.loose[a]) || (bb && o.loose[b]) {
            if ba && bb { 2 } else { 0 }
        } else {
            let avg = half(o.radii[a]) + half(o.radii[b]);
            let l = (o.points[a] - o.points[b]).len();
            let mut s = ((l / avg).fmin(128.0)) as usize;
            if s < 2 && ba && bb {
                s = 2;
            }
            s
        };
        let mut radrat = half(o.radii[b]) / half(o.radii[a]);
        radrat = if radrat.is_finite() { (radrat + 1.0) / 2.0 } else { 1.0 };
        let mut u = a;
        for j in 0..subd {
            let r = (j + 1) as f64 / (subd + 1) as f64;
            let t = r.fpowf(radrat);
            pos.push(o.points[a].lerp(o.points[b], t));
            rad.push((o.radii[a].0 + (o.radii[b].0 - o.radii[a].0) * t, o.radii[a].1 + (o.radii[b].1 - o.radii[a].1) * t));
            root.push(false);
            let v = pos.len() - 1;
            edges.push((u, v));
            u = v;
        }
        edges.push((u, b));
    }
    let nv = pos.len();
    let mut emap: Vec<Vec<usize>> = vec![Vec::new(); nv];
    for (i, &(a, b)) in edges.iter().enumerate() {
        emap[a].push(i);
        emap[b].push(i);
    }
    let other = |e: usize, v: usize| if edges[e].0 == v { edges[e].1 } else { edges[e].0 };

    // 1) Edge matrices from the roots (build_edge_mats).
    let mut emat: Vec<(Mat3, usize)> = vec![([Vec3::ZERO; 3], usize::MAX); edges.len()];
    let mut visited = vec![false; edges.len()];
    let mut stack: Vec<(Mat3, usize, usize)> = Vec::new(); // (mat, parent_v, e)
    for v in 0..nv {
        if root[v] && !emap[v].is_empty() {
            let m = calc_edge_mat(pos[v], pos[other(emap[v][0], v)]);
            for &e in &emap[v] {
                stack.push((m, v, e));
            }
        }
    }
    while let Some((m, parent_v, e)) = stack.pop() {
        if visited[e] {
            continue;
        }
        visited[e] = true;
        let parent_is_branch = emap[parent_v].len() > 2 || root[parent_v];
        let v = other(e, parent_v);
        let mat = if parent_is_branch {
            calc_edge_mat(pos[parent_v], pos[v])
        } else {
            let x = (pos[v] - pos[parent_v]).normalized();
            let angle = angle_normalized(m[0], x);
            let axis = m[0].cross(x).normalized();
            [x, rotate(m[1], axis, angle), rotate(m[2], axis, angle)]
        };
        emat[e] = (mat, parent_v);
        for &e2 in &emap[v] {
            stack.push((mat, v, e2));
        }
    }

    // 2) Frames (build_frames).
    let mut nodes: Vec<Node> = vec![Node::default(); nv];
    for v in 0..nv {
        let r = rad[v];
        match emap[v].len() {
            0 => {
                let avg = half(r);
                let mat: Mat3 = [Vec3::Z, Vec3::X, Vec3::Y];
                nodes[v].flag |= CAP_START | CAP_END;
                nodes[v].frames = vec![create_frame(pos[v], r, &mat, avg), create_frame(pos[v], r, &mat, -avg)];
            }
            1 => {
                let (mut mat, origin) = emat[emap[v][0]];
                if origin != v {
                    mat[0] = -mat[0];
                }
                let fr = create_frame(pos[v], r, &mat, 0.0);
                nodes[v].flag |= CAP_START;
                let nrm = normal_quad(fr.co[0], fr.co[1], fr.co[2], fr.co[3]);
                if mat[0].dot(nrm) < 0.0 {
                    nodes[v].flag |= FLIP_NORMAL;
                }
                nodes[v].frames = vec![fr];
            }
            2 => {
                let (e1, e2) = (emat[emap[v][0]], emat[emap[v][1]]);
                let io = if e1.1 != v && e2.1 == v {
                    Some((e1.0, e2.0))
                } else if e1.1 == v && e2.1 != v {
                    Some((e2.0, e1.0))
                } else {
                    None
                };
                match io {
                    Some((ine, oute)) => {
                        let angle = angle_normalized(ine[0], oute[0]) / 2.0;
                        let axis = ine[0].cross(oute[0]).normalized();
                        let mat: Mat3 = [ine[0], rotate(ine[1], axis, angle), rotate(ine[2], axis, angle)];
                        nodes[v].frames = vec![create_frame(pos[v], r, &mat, 0.0)];
                    }
                    None => {
                        let avg = half(r);
                        nodes[v].flag |= SEAM_FRAME;
                        let mut m1 = e1.0;
                        if e1.1 != v {
                            m1[0] = -m1[0];
                        }
                        let mut m2 = e2.0;
                        if e2.1 != v {
                            m2[0] = -m2[0];
                        }
                        nodes[v].frames = vec![create_frame(pos[v], r, &m1, avg), create_frame(pos[v], r, &m2, avg)];
                        nodes[v].seam_edges = [emap[v][0], emap[v][1]];
                    }
                }
            }
            _ => {}
        }
    }

    let hull_frames = |nodes: &Vec<Node>, v: usize| -> Vec<(usize, usize)> {
        emap[v].iter().map(|&e| other(e, v)).filter(|&u| !nodes[u].frames.is_empty()).map(|u| (u, 0)).collect()
    };
    let frame_len = |f: &Frame| ((f.co[0] - f.co[1]).len() + (f.co[1] - f.co[2]).len()) * 0.5;

    // Merge close frame corners around branch points.
    let branch_count = (0..nv).filter(|&v| nodes[v].frames.is_empty()).count();
    for v in 0..nv {
        if !nodes[v].frames.is_empty() {
            continue;
        }
        let hf = hull_frames(&nodes, v);
        for i in 0..hf.len() {
            let side_a = frame_len(&nodes[hf[i].0].frames[hf[i].1]);
            for j in 0..4 {
                if nodes[hf[i].0].frames[hf[i].1].merge[j].frame.is_some() {
                    continue;
                }
                for k in (i + 1)..hf.len() {
                    let side_b = frame_len(&nodes[hf[k].0].frames[hf[k].1]);
                    let thresh = side_a.fmin(side_b) / 2.0;
                    for l in 0..4 {
                        let mk = nodes[hf[k].0].frames[hf[k].1].merge[l];
                        if mk.frame.is_some() || mk.is_target {
                            continue;
                        }
                        let (ci, ck) = (nodes[hf[i].0].frames[hf[i].1].co[j], nodes[hf[k].0].frames[hf[k].1].co[l]);
                        if (ci - ck).len() < thresh {
                            let mid = (ci + ck) * 0.5;
                            nodes[hf[i].0].frames[hf[i].1].co[j] = mid;
                            let fk = &mut nodes[hf[k].0].frames[hf[k].1];
                            fk.co[l] = mid;
                            fk.merge[l] = Merge { frame: Some(hf[i]), corner: j, is_target: fk.merge[l].is_target };
                            nodes[hf[i].0].frames[hf[i].1].merge[j].is_target = true;
                            break;
                        }
                    }
                }
            }
        }
    }

    // Output frame vertices.
    let mut bm = Bm::new();
    for node in nodes.iter_mut() {
        for fr in node.frames.iter_mut() {
            for j in 0..4 {
                if fr.merge[j].frame.is_none() {
                    fr.verts[j] = bm.add_vert(fr.co[j]);
                }
            }
        }
    }
    for v in 0..nv {
        for fi in 0..nodes[v].frames.len() {
            for j in 0..4 {
                if let Some((u, uf)) = nodes[v].frames[fi].merge[j].frame {
                    let c = nodes[v].frames[fi].merge[j].corner;
                    nodes[v].frames[fi].verts[j] = nodes[u].frames[uf].verts[c];
                }
            }
        }
    }

    // Branch hulls.
    for v in 0..nv {
        if !nodes[v].frames.is_empty() {
            continue;
        }
        let hf = hull_frames(&nodes, v);
        let mut ids: Vec<usize> = Vec::new();
        for &(u, fi) in &hf {
            for &id in &nodes[u].frames[fi].verts {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        let pts: Vec<Vec3> = ids.iter().map(|&i| bm.co[i]).collect();
        let tris = crate::hull::hull_triangles(&pts).map_err(|e| format!("skin: hull error at a branch point ({e})"))?;
        let mut on_hull = vec![false; ids.len()];
        let mut new_faces = Vec::new();
        for t in &tris {
            for &k in t {
                on_hull[k] = true;
            }
            new_faces.push(bm.add_face(vec![ids[t[0]], ids[t[1]], ids[t[2]]]));
        }
        // Interior vertices detach their frame (Blender marks only the first one per frame).
        for (k, &id) in ids.iter().enumerate() {
            if on_hull[k] {
                continue;
            }
            for &(u, fi) in &hf {
                let fr = &mut nodes[u].frames[fi];
                if !fr.detached {
                    if let Some(j) = (0..4).find(|&j| fr.verts[j] == id) {
                        fr.inside_hull[j] = true;
                        fr.detached = true;
                    }
                }
            }
        }
        for &(u, fi) in &hf {
            let vs = nodes[u].frames[fi].verts;
            if !nodes[u].frames[fi].detached && (0..4).any(|j| !bm.edge_exists(vs[j], vs[(j + 1) % 4])) {
                nodes[u].frames[fi].detached = true;
            }
        }
        // Remove the two triangles filling each attached frame.
        let mut kill: Vec<usize> = Vec::new();
        for &(u, fi) in &hf {
            if nodes[u].frames[fi].detached {
                continue;
            }
            let vs = nodes[u].frames[fi].verts;
            let diag = if bm.edge_exists(vs[0], vs[2]) {
                Some((vs[0], vs[2]))
            } else if bm.edge_exists(vs[1], vs[3]) {
                Some((vs[1], vs[3]))
            } else {
                None
            };
            let pair: Vec<usize> = match diag {
                Some((a, b)) => bm
                    .live_faces()
                    .filter(|(_, f)| (0..f.len()).any(|k| {
                        let (x, y) = (f[k], f[(k + 1) % f.len()]);
                        (x == a && y == b) || (x == b && y == a)
                    }))
                    .map(|(i, _)| i)
                    .collect(),
                None => Vec::new(),
            };
            if pair.len() == 2 {
                kill.extend(pair);
            } else {
                nodes[u].frames[fi].detached = true;
            }
        }
        for f in kill {
            bm.kill_face(f);
        }
    }

    hull_merge_triangles(&mut bm, o.symmetry);

    // Frames inside a hull: attach them to a hull face (skin_fix_hull_topology).
    let mut detached = 0usize;
    for node in nodes.iter_mut() {
        for frame in node.frames.iter_mut() {
            if !frame.detached {
                continue;
            }
            detached += 1;
            let fr = frame.clone();
            let target = hole_target_face(&bm, &fr);
            let coincident = target.is_some_and(|t| bm.faces[t].as_ref().expect("live face").iter().any(|x| fr.verts.contains(x)));
            // Detach the attached corners.
            let mut verts = fr.verts;
            for (vj, &inside) in verts.iter_mut().zip(&fr.inside_hull) {
                if !inside {
                    *vj = bm.add_vert(bm.co[*vj]);
                }
            }
            frame.verts = verts;
            let fixed = match target {
                Some(t) if !coincident => fix_hole(&mut bm, verts, t),
                _ => false,
            };
            if !fixed {
                bm.add_face(verts.to_vec());
            }
        }
    }

    // Branch smoothing.
    if o.branch_smoothing != 0.0 {
        let orig = bm.co.clone();
        let (order, _) = bm.edge_faces();
        let mut nb: Vec<Vec<usize>> = vec![Vec::new(); bm.co.len()];
        for (a, b) in order {
            nb[a].push(b);
            nb[b].push(a);
        }
        let mut tagged = vec![false; bm.co.len()];
        for n in &nodes {
            for f in &n.frames {
                for &x in &f.verts {
                    tagged[x] = true;
                }
            }
        }
        for i in 0..bm.co.len() {
            if !bm.v_alive[i] || nb[i].is_empty() {
                continue;
            }
            let w = if tagged[i] { o.branch_smoothing * 0.5 } else { o.branch_smoothing };
            let mut avg = bm.co[i];
            for &u in &nb[i] {
                avg += orig[u];
            }
            avg = avg / (nb[i].len() + 1) as f64;
            bm.co[i] = bm.co[i].lerp(avg, w);
        }
    }

    // End nodes, seams, caps.
    for n in &nodes {
        if n.flag & SEAM_FRAME != 0 {
            let a = n.frames[0].verts.map(|x| bm.co[x]);
            let b = n.frames[1].verts.map(|x| bm.co[x]);
            let ord = bridge_order(&a, &b);
            let f2 = ord.map(|k| n.frames[1].verts[k]);
            connect_frames(&mut bm, n.frames[0].verts, f2);
        } else if n.frames.len() == 2 {
            connect_frames(&mut bm, n.frames[0].verts, n.frames[1].verts);
        }
        if n.flag & CAP_START != 0 {
            let f = n.frames[0].verts;
            if n.flag & FLIP_NORMAL != 0 {
                bm.add_face(vec![f[0], f[1], f[2], f[3]]);
            } else {
                bm.add_face(vec![f[3], f[2], f[1], f[0]]);
            }
        }
        if n.flag & CAP_END != 0 {
            let f = n.frames[1].verts;
            bm.add_face(vec![f[0], f[1], f[2], f[3]]);
        }
    }
    // Connections.
    for (e, &(a, b)) in edges.iter().enumerate() {
        let (na, nb) = (&nodes[a], &nodes[b]);
        if na.frames.is_empty() || nb.frames.is_empty() {
            continue;
        }
        if na.flag & SEAM_FRAME != 0 || nb.flag & SEAM_FRAME != 0 {
            let fa = if na.flag & SEAM_FRAME != 0 && e != na.seam_edges[0] { 1 } else { 0 };
            let fb = if nb.flag & SEAM_FRAME != 0 && e != nb.seam_edges[0] { 1 } else { 0 };
            let (va, vb) = (na.frames[fa].verts, nb.frames[fb].verts);
            let ord = bridge_order(&va.map(|x| bm.co[x]), &vb.map(|x| bm.co[x]));
            connect_frames(&mut bm, va, ord.map(|k| vb[k]));
        } else {
            connect_frames(&mut bm, na.frames[0].verts, nb.frames[0].verts);
        }
    }
    hull_merge_triangles(&mut bm, o.symmetry);

    // To a PolyMesh (live vertices in creation order).
    let mut used = vec![false; bm.co.len()];
    for (_, f) in bm.live_faces() {
        for &v in f {
            used[v] = true;
        }
    }
    let mut remap = vec![usize::MAX; bm.co.len()];
    let mut out = PolyMesh::new();
    for i in 0..bm.co.len() {
        if used[i] {
            remap[i] = out.add_vert(bm.co[i]);
        }
    }
    for (_, f) in bm.live_faces() {
        let vs: SmallVec<[usize; 4]> = f.iter().map(|&v| remap[v]).collect();
        out.add_face(vs, op_id, Some("skin"));
    }
    out.smooth_angle_deg = if o.smooth_shade { Some(180.0) } else { None };
    let inv = MeshInvariants::compute(&out);
    if !inv.is_valid_solid() {
        return Err(format!(
            "skin: Blender's cage is not a closed solid here (WT={}, NM={}, NMV={}, {} frame(s) inside a branch hull); use method=\"volume\" for a blended solid",
            inv.watertight, inv.non_manifold_edges, inv.non_manifold_verts, detached
        ));
    }
    out.ensure_outward_winding();
    if let (crate::boolean::OverlapCheck::Overlap, w) =
        crate::boolean::check_self_intersections_with_witness(&out, crate::boolean::SELF_INTERSECTION_BUDGET)
    {
        let at = w.map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default();
        return Err(format!(
            "skin: Blender's cage passes through itself{at} (branches too close for their radii); use smaller radii, mark the branch point loose, or method=\"volume\""
        ));
    }
    Ok((out, SkinCageReport { branch_points: branch_count, detached_frames: detached, islands: islands.len() }))
}

/// `skin_hole_target_face`: the hull face hit by a ray from the frame centre along its normal,
/// or the face with the nearest centre when that is much closer.
fn hole_target_face(bm: &Bm, fr: &Frame) -> Option<usize> {
    let c = (bm.co[fr.verts[0]] + bm.co[fr.verts[1]] + bm.co[fr.verts[2]] + bm.co[fr.verts[3]]) * 0.25;
    let n = normal_quad(bm.co[fr.verts[3]], bm.co[fr.verts[2]], bm.co[fr.verts[1]], bm.co[fr.verts[0]]);
    let (mut isect, mut center) = (None, None);
    let (mut best_i, mut best_c) = (f64::MAX, f64::MAX);
    for (fi, f) in bm.live_faces() {
        let mut hit = f64::MAX;
        for k in 1..f.len().saturating_sub(1) {
            if let Some(t) = isect_ray_tri(c, n, bm.co[f[0]], bm.co[f[k]], bm.co[f[k + 1]]) {
                hit = hit.fmin(t);
            }
        }
        if hit < best_i {
            best_i = hit;
            isect = Some(fi);
        }
        let mc = f.iter().fold(Vec3::ZERO, |a, &v| a + bm.co[v]) / f.len() as f64;
        let d = (c - mc).len();
        if d < best_c {
            best_c = d;
            center = Some(fi);
        }
    }
    if isect.is_none() || best_c < best_i / 2.0 {
        center
    } else {
        isect
    }
}

/// `skin_fix_hole_no_good_verts`: extrude the target face, reduce it to a quad and weld it onto the
/// frame, so the hull opens into the frame.
fn fix_hole(bm: &mut Bm, frame: [usize; 4], target: usize) -> bool {
    let f = bm.faces[target].clone().expect("live face");
    bm.kill_face(target);
    let copies: Vec<usize> = f.iter().map(|&v| bm.add_vert(bm.co[v])).collect();
    let n = f.len();
    for k in 0..n {
        let (a, b) = (f[k], f[(k + 1) % n]);
        bm.add_face(vec![a, b, copies[(k + 1) % n], copies[k]]);
    }
    let mut top = copies;
    if top.len() == 3 {
        // Split the longest edge so the face has four corners.
        let (mut best, mut bl) = (0, -1.0);
        for k in 0..3 {
            let l = (bm.co[top[k]] - bm.co[top[(k + 1) % 3]]).len();
            if l > bl {
                bl = l;
                best = k;
            }
        }
        let (a, b) = (top[best], top[(best + 1) % 3]);
        let m = bm.add_vert((bm.co[a] + bm.co[b]) * 0.5);
        // The side face holding edge b -> a gets the midpoint too.
        let side = bm.live_faces().find(|(_, g)| (0..g.len()).any(|k| g[k] == b && g[(k + 1) % g.len()] == a)).map(|(i, _)| i);
        if let Some(si) = side {
            let mut g = bm.faces[si].clone().expect("live face");
            let pos = (0..g.len()).find(|&k| g[k] == b && g[(k + 1) % g.len()] == a).expect("side face holds the edge");
            g.insert(pos + 1, m);
            bm.kill_face(si);
            bm.add_face(g);
        }
        top.insert(best + 1, m);
    }
    while top.len() > 4 {
        let (mut best, mut bl) = (0, f64::MAX);
        for k in 0..top.len() {
            let l = (bm.co[top[k]] - bm.co[top[(k + 1) % top.len()]]).len();
            if l < bl {
                bl = l;
                best = k;
            }
        }
        let (safe, merge) = (top[best], top[(best + 1) % top.len()]);
        bm.co[safe] = (bm.co[safe] + bm.co[merge]) * 0.5;
        let mut map = HashMap::default();
        map.insert(merge, safe);
        bm.weld(&map);
        top.retain(|&x| x != merge);
    }
    if top.len() != 4 {
        return false;
    }
    let a = [bm.co[top[0]], bm.co[top[1]], bm.co[top[2]], bm.co[top[3]]];
    let b = frame.map(|x| bm.co[x]);
    let ord = bridge_order(&a, &b);
    let mut map = HashMap::default();
    for i in 0..4 {
        map.insert(top[i], frame[ord[i]]);
    }
    bm.weld(&map);
    true
}
