//! Blender's Decimate modifier, Collapse mode (`bmesh_decimate_collapse.cc`, GPL-2.0-or-later),
//! ported with the BMesh bookkeeping its choices depend on: faces are triangulated first (Beauty
//! quads, keeping a reference to the source face), every vertex gets the quadric of its faces'
//! planes (open borders weighted 100x), each edge between triangles is scored by the quadric error
//! at its optimal point (near-flat edges by Blender's topology fallback) in a float heap identical
//! to `BLI_heap`, and edges are collapsed cheapest first while no face would flip and no two edges
//! would merge, until the triangle count reaches `ratio`. Coordinates are single precision as in
//! Blender. With Triangulate off, triangles that came from one face and still share one of its
//! diagonals are joined again ([`crate::decimate_qem`]).

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::hash::HashMap;

type V3 = [f32; 3];

const COST_INVALID: f32 = f32::MAX;
const TOPOLOGY_FALLBACK_EPS: f32 = 1e-12;
const BOUNDARY_PRESERVE_WEIGHT: f64 = 100.0;
/// The same for UV seams ([`CollapseOpts::keep_uvs`]).
const SEAM_PRESERVE_WEIGHT: f64 = 10.0;
const OPTIMIZE_EPS: f64 = 1e-8;

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn len_sq(a: V3) -> f32 {
    dot(a, a)
}
/// `normalize_v3`.
fn normalize(a: V3) -> V3 {
    let d = dot(a, a);
    if d > 1.0e-35 {
        let m = 1.0 / d.sqrt();
        [a[0] * m, a[1] * m, a[2] * m]
    } else {
        [0.0; 3]
    }
}
/// `normal_tri_v3`.
fn normal_tri(v1: V3, v2: V3, v3: V3) -> V3 {
    normalize(cross(sub(v1, v2), sub(v2, v3)))
}

/// Blender's `Quadric` (a2, ab, ac, ad, b2, bc, bd, c2, cd, d2).
#[derive(Clone, Copy, Default)]
struct Quadric([f64; 10]);

impl Quadric {
    fn from_plane(v: [f64; 4]) -> Self {
        Self([v[0] * v[0], v[0] * v[1], v[0] * v[2], v[0] * v[3], v[1] * v[1], v[1] * v[2], v[1] * v[3], v[2] * v[2], v[2] * v[3], v[3] * v[3]])
    }
    fn add(&mut self, o: &Quadric) {
        for i in 0..10 {
            self.0[i] += o.0[i];
        }
    }
    fn sum(a: &Quadric, b: &Quadric) -> Quadric {
        let mut r = Quadric::default();
        for i in 0..10 {
            r.0[i] = a.0[i] + b.0[i];
        }
        r
    }
    fn mul(&mut self, s: f64) {
        for x in &mut self.0 {
            *x *= s;
        }
    }
    /// `BLI_quadric_evaluate`, same operation order.
    fn eval(&self, v: [f64; 3]) -> f64 {
        let [a2, ab, ac, ad, b2, bc, bd, c2, cd, d2] = self.0;
        let (v00, v01, v02) = (v[0] * v[0], v[0] * v[1], v[0] * v[2]);
        let (v11, v12) = (v[1] * v[1], v[1] * v[2]);
        let v22 = v[2] * v[2];
        (a2 * v00) + (ab * 2.0 * v01) + (ac * 2.0 * v02) + (ad * 2.0 * v[0]) + (b2 * v11) + (bc * 2.0 * v12) + (bd * 2.0 * v[1]) + (c2 * v22) + (cd * 2.0 * v[2]) + d2
    }
    /// `BLI_quadric_optimize`.
    fn optimize(&self) -> Option<[f64; 3]> {
        let [a2, ab, ac, ad, b2, bc, bd, c2, cd, _] = self.0;
        let det = a2 * (b2 * c2 - bc * bc) - ab * (ab * c2 - ac * bc) + ac * (ab * bc - ac * b2);
        if det.abs() <= OPTIMIZE_EPS {
            return None;
        }
        let inv = 1.0 / det;
        let m = [
            [(b2 * c2 - bc * bc) * inv, (ac * bc - ab * c2) * inv, (ab * bc - ac * b2) * inv],
            [(bc * ac - ab * c2) * inv, (a2 * c2 - ac * ac) * inv, (ac * ab - a2 * bc) * inv],
            [(ab * bc - b2 * ac) * inv, (ab * ac - a2 * bc) * inv, (a2 * b2 - ab * ab) * inv],
        ];
        let (x, y, z) = (ad, bd, cd);
        Some([
            -(m[0][0] * x + m[1][0] * y + m[2][0] * z),
            -(m[0][1] * x + m[1][1] * y + m[2][1] * z),
            -(m[0][2] * x + m[1][2] * y + m[2][2] * z),
        ])
    }
}

/// `BLI_heap` keyed by edge: a binary min-heap of float values whose sift rules (equal values
/// rise on insert, `remove` lifts the node to the root unconditionally) decide among equal costs.
struct Heap {
    tree: Vec<usize>,
    value: Vec<f32>,
    pos: Vec<Option<usize>>,
}

impl Heap {
    fn new(n: usize) -> Self {
        Heap { tree: Vec::with_capacity(n), value: vec![0.0; n], pos: vec![None; n] }
    }
    fn swap(&mut self, i: usize, j: usize) {
        self.tree.swap(i, j);
        self.pos[self.tree[i]] = Some(i);
        self.pos[self.tree[j]] = Some(j);
    }
    fn less(&self, i: usize, j: usize) -> bool {
        self.value[self.tree[i]] < self.value[self.tree[j]]
    }
    fn down(&mut self, mut i: usize) {
        let size = self.tree.len();
        loop {
            let (l, r) = (2 * i + 1, 2 * i + 2);
            let mut s = i;
            if l < size && self.less(l, s) {
                s = l;
            }
            if r < size && self.less(r, s) {
                s = r;
            }
            if s == i {
                break;
            }
            self.swap(i, s);
            i = s;
        }
    }
    fn up(&mut self, mut i: usize) {
        while i > 0 {
            let p = (i - 1) >> 1;
            if self.less(p, i) {
                break;
            }
            self.swap(p, i);
            i = p;
        }
    }
    fn insert(&mut self, e: usize, v: f32) {
        self.value[e] = v;
        self.tree.push(e);
        let i = self.tree.len() - 1;
        self.pos[e] = Some(i);
        self.up(i);
    }
    fn contains(&self, e: usize) -> bool {
        self.pos[e].is_some()
    }
    fn insert_or_update(&mut self, e: usize, v: f32) {
        let Some(i) = self.pos[e] else {
            self.insert(e, v);
            return;
        };
        let old = self.value[e];
        if v < old {
            self.value[e] = v;
            self.up(i);
        } else if v > old {
            self.value[e] = v;
            self.down(i);
        }
    }
    fn top_value(&self) -> Option<f32> {
        self.tree.first().map(|&e| self.value[e])
    }
    fn pop_min(&mut self) -> Option<usize> {
        let e = *self.tree.first()?;
        self.pos[e] = None;
        let last = self.tree.len() - 1;
        if last > 0 {
            self.tree.swap(0, last);
            self.pos[self.tree[0]] = Some(0);
        }
        self.tree.pop();
        if !self.tree.is_empty() {
            self.down(0);
        }
        Some(e)
    }
    fn remove(&mut self, e: usize) {
        let Some(mut i) = self.pos[e] else { return };
        while i > 0 {
            let p = (i - 1) >> 1;
            self.swap(p, i);
            i = p;
        }
        self.pop_min();
    }
}

struct BVert {
    co: V3,
    no: V3,
    /// Disk cycle from `v->e`.
    disk: Vec<usize>,
}
struct BEdge {
    v: [usize; 2],
    /// Radial cycle from `e->l`.
    radial: Vec<usize>,
    alive: bool,
}
struct BLoop {
    v: usize,
    e: usize,
    f: usize,
    next: usize,
    prev: usize,
    /// Source-face index on the loops of a triangulation diagonal (-1 elsewhere).
    idx: i64,
}
struct BFace {
    l: usize,
    len: usize,
    no: V3,
    src: usize,
    alive: bool,
}

/// The slice of BMesh the collapse needs, with BMesh's cycle orders and its face pool's slot reuse.
struct BMesh {
    verts: Vec<BVert>,
    edges: Vec<BEdge>,
    loops: Vec<BLoop>,
    faces: Vec<BFace>,
    face_free: Vec<usize>,
    totface: usize,
}

impl BMesh {
    fn other(&self, e: usize, v: usize) -> usize {
        let ev = self.edges[e].v;
        if ev[0] == v { ev[1] } else { ev[0] }
    }
    fn has_vert(&self, e: usize, v: usize) -> bool {
        self.edges[e].v.contains(&v)
    }
    fn disk_remove(&mut self, e: usize, v: usize) {
        let d = &mut self.verts[v].disk;
        if let Some(p) = d.iter().position(|&x| x == e) {
            d.remove(p);
        }
    }
    fn radial_append(&mut self, e: usize, l: usize) {
        let r = &mut self.edges[e].radial;
        if r.is_empty() {
            r.push(l);
        } else {
            // Inserted after `e->l`, then `e->l = l`.
            let head = r.remove(0);
            r.insert(0, l);
            r.push(head);
        }
        self.loops[l].e = e;
    }
    fn radial_remove(&mut self, e: usize, l: usize) {
        let r = &mut self.edges[e].radial;
        if let Some(p) = r.iter().position(|&x| x == l) {
            r.remove(p);
        }
    }
    fn edge_create(&mut self, a: usize, b: usize) -> usize {
        let e = self.edges.len();
        self.edges.push(BEdge { v: [a, b], radial: Vec::new(), alive: true });
        self.verts[a].disk.push(e);
        self.verts[b].disk.push(e);
        e
    }
    fn edge_find(&self, a: usize, b: usize) -> Option<usize> {
        self.verts[a].disk.iter().copied().find(|&e| self.other(e, a) == b)
    }
    fn face_create(&mut self, vs: &[usize], es: &[usize], src: usize, no: V3) -> usize {
        let f = match self.face_free.pop() {
            Some(s) => s,
            None => {
                self.faces.push(BFace { l: 0, len: 0, no, src, alive: false });
                self.faces.len() - 1
            }
        };
        let n = vs.len();
        let base = self.loops.len();
        for i in 0..n {
            self.loops.push(BLoop { v: vs[i], e: es[i], f, next: base + (i + 1) % n, prev: base + (i + n - 1) % n, idx: -1 });
        }
        for (i, &e) in es.iter().enumerate() {
            self.radial_append(e, base + i);
        }
        self.faces[f] = BFace { l: base, len: n, no, src, alive: true };
        self.totface += 1;
        f
    }
    fn face_loops(&self, f: usize) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.faces[f].len);
        let first = self.faces[f].l;
        let mut l = first;
        loop {
            out.push(l);
            l = self.loops[l].next;
            if l == first {
                break;
            }
        }
        out
    }
    fn face_kill(&mut self, f: usize) {
        for l in self.face_loops(f) {
            let e = self.loops[l].e;
            self.radial_remove(e, l);
        }
        self.faces[f].alive = false;
        self.face_free.push(f);
        self.totface -= 1;
    }
    fn edge_kill(&mut self, e: usize) {
        while let Some(&l) = self.edges[e].radial.first() {
            self.face_kill(self.loops[l].f);
        }
        let [a, b] = self.edges[e].v;
        self.disk_remove(e, a);
        self.disk_remove(e, b);
        self.edges[e].alive = false;
    }
    /// `BM_vert_splice(v_dst, v_src)`.
    fn vert_splice(&mut self, dst: usize, src: usize) {
        while let Some(&e) = self.verts[src].disk.first() {
            for l in self.edges[e].radial.clone() {
                let next = self.loops[l].next;
                if self.loops[l].v == src {
                    self.loops[l].v = dst;
                } else if self.loops[next].v == src {
                    self.loops[next].v = dst;
                }
            }
            self.disk_remove(e, src);
            let ev = &mut self.edges[e].v;
            if ev[0] == src {
                ev[0] = dst;
            } else {
                ev[1] = dst;
            }
            self.verts[dst].disk.push(e);
        }
    }
    /// `BM_edge_splice(e_dst, e_src)`.
    fn edge_splice(&mut self, dst: usize, src: usize) {
        while let Some(&l) = self.edges[src].radial.first() {
            self.radial_remove(src, l);
            self.radial_append(dst, l);
        }
        self.edge_kill(src);
    }
    /// Loops of `v` in `BM_LOOPS_OF_VERT` order (disk, then radial).
    fn vert_loops(&self, v: usize) -> Vec<usize> {
        let mut out = Vec::new();
        for &e in &self.verts[v].disk {
            for &l in &self.edges[e].radial {
                if self.loops[l].v == v {
                    out.push(l);
                }
            }
        }
        out
    }
    fn is_boundary(&self, e: usize) -> bool {
        self.edges[e].radial.len() == 1
    }
    fn is_manifold(&self, e: usize) -> bool {
        self.edges[e].radial.len() == 2
    }
}

/// `axis_dominant_v3_to_m3` (negated normal when `negate`): the two projection rows.
fn axis_rows(n: V3, negate: bool) -> (V3, V3) {
    let n = if negate { [-n[0], -n[1], -n[2]] } else { n };
    let f = n[0] * n[0] + n[1] * n[1];
    if f > f32::EPSILON {
        let d = 1.0 / f.sqrt();
        let r1 = [n[1] * d, -n[0] * d, 0.0];
        let r2 = [-n[2] * r1[1], n[2] * r1[0], n[0] * r1[1] - n[1] * r1[0]];
        (r1, r2)
    } else {
        ([if n[2] < 0.0 { -1.0 } else { 1.0 }, 0.0, 0.0], [0.0, 1.0, 0.0])
    }
}

fn cross_tri_v2(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (a[0] - b[0]) * (b[1] - c[1]) + (a[1] - b[1]) * (c[0] - b[0])
}
fn len_v2(a: [f32; 2], b: [f32; 2]) -> f32 {
    let (x, y) = (a[0] - b[0], a[1] - b[1]);
    (x * x + y * y).sqrt()
}

/// `BLI_polyfill_edge_calc_rotate_beauty__area` (lock_degenerate off): negative when the 1-3
/// diagonal beats 2-4.
fn rotate_beauty(v1: V3, v2: V3, v3: V3, v4: V3) -> f32 {
    let tri = |a: V3, b: V3, c: V3| cross(sub(a, b), sub(b, c));
    let (na, nb) = (tri(v2, v3, v4), tri(v2, v4, v1));
    let no = [na[0] + nb[0], na[1] + nb[1], na[2] + nb[2]];
    let d = dot(no, no);
    if d <= 1.0e-35 {
        return f32::MAX;
    }
    let scale = d.sqrt();
    let m = 1.0 / scale;
    let no = [no[0] * m, no[1] * m, no[2] * m];
    let (r1, r2) = axis_rows(no, false);
    let p = |v: V3| [r1[0] * v[0] + r1[1] * v[1] + r1[2] * v[2], r2[0] * v[0] + r2[1] * v[1] + r2[2] * v[2]];
    let (a, b, c, e) = (p(v1), p(v2), p(v3), p(v4));
    let sig = |x: f32| {
        if x > 1e-5 {
            1
        } else if x < -1e-5 {
            -1
        } else {
            0
        }
    };
    if sig(cross_tri_v2(b, c, e) / scale) + sig(cross_tri_v2(b, e, a) / scale) == 0 {
        return f32::MAX;
    }
    let (a234, a241, a123, a134) = (cross_tri_v2(b, c, e), cross_tri_v2(b, e, a), cross_tri_v2(a, b, c), cross_tri_v2(a, c, e));
    if (a123 >= 0.0) != (a134 >= 0.0) || a123.abs() <= 1e-12 || a134.abs() <= 1e-12 {
        return f32::MAX;
    }
    if (a234 >= 0.0) != (a241 >= 0.0) || a234.abs() <= 1e-12 || a241.abs() <= 1e-12 {
        return -f32::MAX;
    }
    let (l12, l23, l34, l41, l13, l24) = (len_v2(a, b), len_v2(b, c), len_v2(c, e), len_v2(e, a), len_v2(a, c), len_v2(b, e));
    let fac_24 = (a234.abs() / (l23 + l34 + l24)) + (a241.abs() / (l41 + l12 + l24));
    let fac_13 = (a123.abs() / (l12 + l23 + l13)) + (a134.abs() / (l34 + l41 + l13));
    fac_24 - fac_13
}

/// `is_quad_flip_v3`.
fn quad_flip(v1: V3, v2: V3, v3: V3, v4: V3) -> u8 {
    let (d12, d23, d34, d41) = (sub(v1, v2), sub(v2, v3), sub(v3, v4), sub(v4, v1));
    let mut r = 0;
    if dot(cross(d12, d23), cross(d34, d41)) < 0.0 {
        r |= 1;
    }
    if dot(cross(d23, d34), cross(d41, d12)) < 0.0 {
        r |= 2;
    }
    r
}

/// Mesh face normal as Blender computes it (triangle, quad diagonals, Newell).
fn poly_normal(p: &[V3]) -> V3 {
    match p.len() {
        3 => normal_tri(p[0], p[1], p[2]),
        4 => normalize(cross(sub(p[0], p[2]), sub(p[1], p[3]))),
        n => {
            let mut s = [0.0f32; 3];
            let mut prev = p[n - 1];
            for &cur in p {
                s[0] += (prev[1] - cur[1]) * (prev[2] + cur[2]);
                s[1] += (prev[2] - cur[2]) * (prev[0] + cur[0]);
                s[2] += (prev[0] - cur[0]) * (prev[1] + cur[1]);
                prev = cur;
            }
            normalize(s)
        }
    }
}

/// Options of [`decimate_collapse`].
pub struct CollapseOpts<'a> {
    /// Blender's Ratio (the share of triangles kept).
    pub ratio: f64,
    /// Marmor's `faces=`: the triangle count to reach instead of the ratio.
    pub target_faces: Option<usize>,
    /// Vertex-group weights and their factor (weights already inverted when asked).
    pub weights: Option<(&'a [f64], f64)>,
    /// Blender's Symmetry axis (0 = X).
    pub symmetry: Option<usize>,
    /// Blender's Triangulate: off re-joins the triangles of one source face.
    pub triangulate: bool,
    /// The edge order Blender's mesh has (each edge's two vertices, `v1` kept on collapse); by
    /// default edges are numbered as faces first use them.
    pub edges: Option<&'a [[usize; 2]]>,
    /// Marmor's own: other shapes the mesh takes. An edge then costs what it costs in the worst
    /// of them, and no face may flip in any.
    pub poses: &'a [OtherShape],
    /// Marmor's own, for a mesh of triangles: its UV layout stays. A seam gets shorter only along
    /// itself, and every corner keeps its place in the image.
    pub keep_uvs: bool,
    /// Marmor's own, one number a vertex: how many times shorter the edges stay there than elsewhere.
    pub detail: Option<&'a [f64]>,
}

/// A shape that a mesh takes later: a shape key at full, a bent arm.
#[derive(Debug, Clone)]
pub struct OtherShape {
    /// Every vertex's way there from where it is.
    pub by: Vec<Vec3>,
    /// No face may flip in it, even when the wanted number of triangles is then out of reach.
    pub firm: bool,
}

/// Mirror edge of every edge across the plane `axis = 0` (`bm_edge_symmetry_map`).
fn symmetry_map(bm: &BMesh, axis: usize, limit: f32) -> Vec<Option<usize>> {
    let n = bm.edges.len();
    let mid = |e: usize| {
        let [a, b] = bm.edges[e].v;
        let (p, q) = (bm.verts[a].co, bm.verts[b].co);
        [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1]), 0.5 * (p[2] + q[2])]
    };
    let cell = (limit * 2.0).fmax(f32::MIN_POSITIVE);
    #[expect(clippy::cast_possible_truncation, reason = "grid cell index")]
    let key = |p: V3| [(p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64, (p[2] / cell).floor() as i64];
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::default();
    for e in 0..n {
        grid.entry(key(mid(e))).or_default().push(e);
    }
    let limit_sq = limit * limit;
    let mut map: Vec<Option<usize>> = vec![None; n];
    for e in 0..n {
        if map[e].is_some() {
            continue;
        }
        let mut co = mid(e);
        co[axis] *= -1.0;
        let [a, b] = bm.edges[e].v;
        let (mut c1, mut c2) = (bm.verts[a].co, bm.verts[b].co);
        c1[axis] *= -1.0;
        c2[axis] *= -1.0;
        let dir = sub(c2, c1);
        let k = key(co);
        let mut found: Option<usize> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let Some(list) = grid.get(&[k[0] + dx, k[1] + dy, k[2] + dz]) else { continue };
                    for &o in list {
                        if len_sq(sub(mid(o), co)) > limit_sq || found.is_some_and(|f| f <= o) {
                            continue;
                        }
                        let [oa, ob] = bm.edges[o].v;
                        let (o1, o2) = (bm.verts[oa].co, bm.verts[ob].co);
                        let ok = if dot(sub(o2, o1), dir) > 0.0 {
                            len_sq(sub(c1, o1)) <= limit_sq && len_sq(sub(c2, o2)) <= limit_sq
                        } else {
                            len_sq(sub(c1, o2)) <= limit_sq && len_sq(sub(c2, o1)) <= limit_sq
                        };
                        if ok {
                            found = Some(o);
                        }
                    }
                }
            }
        }
        if let Some(o) = found {
            map[e] = Some(o);
            map[o] = Some(e);
        }
    }
    map
}

/// The quadric of every vertex (`bm_decim_build_quadrics`), with the vertices at `at` and the face
/// normals `no`. A UV seam is held like an open border, only not as firmly.
fn quadrics(bm: &BMesh, at: &dyn Fn(usize) -> V3, no: &dyn Fn(usize) -> V3, layout: Option<&Layout>) -> Vec<Quadric> {
    let mut q = vec![Quadric::default(); bm.verts.len()];
    for f in 0..bm.faces.len() {
        if !bm.faces[f].alive {
            continue;
        }
        let ls = bm.face_loops(f);
        let mut c = [0.0f32; 3];
        for &l in &ls {
            let p = at(bm.loops[l].v);
            c = [c[0] + p[0], c[1] + p[1], c[2] + p[2]];
        }
        #[expect(clippy::cast_precision_loss, reason = "face size")]
        let inv = 1.0 / ls.len() as f32;
        let c = [c[0] * inv, c[1] * inv, c[2] * inv];
        let no = no(f);
        let mut pl = [f64::from(no[0]), f64::from(no[1]), f64::from(no[2]), 0.0];
        pl[3] = -(pl[0] * f64::from(c[0]) + pl[1] * f64::from(c[1]) + pl[2] * f64::from(c[2]));
        let fq = Quadric::from_plane(pl);
        for &l in &ls {
            q[bm.loops[l].v].add(&fq);
        }
    }
    let seams = bm.edges.iter().enumerate().filter(|(e, _)| layout.is_some_and(|l| l.seam[*e])).flat_map(|(e, x)| x.radial.iter().map(move |&l| (e, l, SEAM_PRESERVE_WEIGHT)));
    let borders = (0..bm.edges.len()).filter(|&e| bm.edges[e].alive && bm.is_boundary(e)).map(|e| (e, bm.edges[e].radial[0], BOUNDARY_PRESERVE_WEIGHT));
    for (e, l, weight) in borders.chain(seams) {
        let [a, b] = bm.edges[e].v;
        let f = bm.loops[l].f;
        let ep = cross(sub(at(b), at(a)), no(f));
        let mut pl = [f64::from(ep[0]), f64::from(ep[1]), f64::from(ep[2]), 0.0];
        let d = pl[0] * pl[0] + pl[1] * pl[1] + pl[2] * pl[2];
        let len = if d > 1.0e-35 {
            let d = d.sqrt();
            let m = 1.0 / d;
            for x in pl.iter_mut().take(3) {
                *x *= m;
            }
            d
        } else {
            0.0
        };
        if len > f64::from(f32::EPSILON) {
            let (pa, pb) = (at(a), at(b));
            let c = [0.5 * (pa[0] + pb[0]), 0.5 * (pa[1] + pb[1]), 0.5 * (pa[2] + pb[2])];
            pl[3] = -(pl[0] * f64::from(c[0]) + pl[1] * f64::from(c[1]) + pl[2] * f64::from(c[2]));
            let mut eq = Quadric::from_plane(pl);
            eq.mul(weight);
            q[a].add(&eq);
            q[b].add(&eq);
        }
    }
    q
}

/// One of [`CollapseOpts::poses`]: what lies between it and the mesh as it is, and its quadrics.
struct Pose {
    firm: bool,
    by: Vec<V3>,
    q: Vec<Quadric>,
}

impl Pose {
    /// Where a point `fac` of the way from vertex `a` to `b`, now at `p`, is in the pose.
    fn of(&self, p: V3, a: usize, b: usize, fac: f32) -> V3 {
        std::array::from_fn(|i| p[i] + self.by[a][i] * (1.0 - fac) + self.by[b][i] * fac)
    }
}

/// The UV layout that a collapse leaves alone ([`CollapseOpts::keep_uvs`]).
struct Layout {
    /// Per loop. Corners of one vertex that mean the same place have the very same numbers.
    uv: Vec<[f32; 2]>,
    /// Per edge: the UVs of its two faces differ.
    seam: Vec<bool>,
    /// Vertices that stay: a seam ends, forks or meets the open border there.
    fixed: Vec<bool>,
}

/// Where the ends of an edge may meet.
enum Goal {
    Anywhere,
    /// At the first, at the second.
    End([bool; 2]),
    Nowhere,
}

impl Layout {
    /// `None` when `mesh` is not all triangles with UVs. `bm`: made from it just now.
    fn of(bm: &BMesh, mesh: &PolyMesh) -> Option<Layout> {
        if mesh.faces.iter().any(|f| f.verts.len() != 3 || f.uvs.len() != 3) {
            return None;
        }
        let mut uv: Vec<[f32; 2]> = bm.loops.iter().enumerate().map(|(l, x)| mesh.faces[bm.faces[x.f].src].uvs[l - bm.faces[x.f].l]).collect();
        for v in 0..bm.verts.len() {
            let mut places: Vec<[f32; 2]> = Vec::new();
            for l in bm.vert_loops(v) {
                match places.iter().find(|p| (0..2).all(|k| (p[k] - uv[l][k]).abs() < 1e-5)) {
                    Some(p) => uv[l] = *p,
                    None => places.push(uv[l]),
                }
            }
        }
        // The UVs of the edge's ends on one of its faces.
        let ends = |e: &BEdge, l: usize| {
            let next = bm.loops[l].next;
            if bm.loops[l].v == e.v[0] { [uv[l], uv[next]] } else { [uv[next], uv[l]] }
        };
        let seam: Vec<bool> = bm.edges.iter().map(|e| matches!(e.radial[..], [l, r] if ends(e, l) != ends(e, r))).collect();
        let fixed = bm.verts.iter().map(|v| {
            let n = v.disk.iter().filter(|&&e| seam[e]).count();
            n > 0 && (n != 2 || v.disk.iter().any(|&e| bm.is_boundary(e)))
        });
        Some(Layout { fixed: fixed.collect(), uv, seam })
    }

    fn goal(&self, bm: &BMesh, e: usize) -> Goal {
        let ends = bm.edges[e].v;
        match ends.map(|v| bm.verts[v].disk.iter().any(|&x| self.seam[x])) {
            [false, false] => Goal::Anywhere,
            [true, true] if !self.seam[e] => Goal::Nowhere,
            [true, true] => {
                // An island of one triangle would vanish.
                let last = bm.edges[e].radial.iter().any(|&l| self.seam[bm.loops[bm.loops[l].next].e] && self.seam[bm.loops[bm.loops[l].prev].e]);
                match ends.map(|v| self.fixed[v]) {
                    [true, true] => Goal::Nowhere,
                    _ if last => Goal::Nowhere,
                    [false, false] => Goal::End([true, true]),
                    held => Goal::End(held),
                }
            }
            on => Goal::End(on),
        }
    }

    /// Edge `gone` has become one with `kept`.
    fn hand_on(&mut self, [gone, kept]: [usize; 2]) {
        self.seam[kept] |= std::mem::take(&mut self.seam[gone]);
    }

    /// The new UVs of the corners around `e` when its ends meet at `opt`, `fac` of the way along it.
    fn meet(&self, bm: &BMesh, e: usize, opt: V3, fac: f32) -> Vec<(usize, [f32; 2])> {
        let ends = bm.edges[e].v;
        // Per face at the edge: the UVs of both ends, and of the point where they meet.
        let mut sides: Vec<([[f32; 2]; 2], [f32; 2])> = Vec::with_capacity(2);
        for &l in &bm.edges[e].radial {
            let next = bm.loops[l].next;
            let (a, b) = if bm.loops[l].v == ends[0] { (l, next) } else { (next, l) };
            sides.push(([self.uv[a], self.uv[b]], self.place(bm, [a, b, bm.loops[l].prev], opt, fac)));
        }
        if let ([(_, p), (_, q)], false) = (&mut sides[..], self.seam[e]) {
            // Away from a seam both faces mean the same place.
            *p = [0, 1].map(|k| (p[k] + q[k]) * 0.5);
            *q = *p;
        }
        let mut out = Vec::new();
        for (k, v) in ends.into_iter().enumerate() {
            for l in bm.vert_loops(v) {
                // Corners beyond a seam keep theirs.
                if let Some((_, to)) = sides.iter().find(|(old, _)| old[k] == self.uv[l]) {
                    out.push((l, *to));
                }
            }
        }
        out
    }

    /// The UV of the point `opt` on a triangle: `ls` are its corners at the two ends of an edge and
    /// the one across, `fac` is how far along the edge the point lies.
    fn place(&self, bm: &BMesh, ls: [usize; 3], opt: V3, fac: f32) -> [f32; 2] {
        let p = ls.map(|l| bm.verts[bm.loops[l].v].co);
        let uv = ls.map(|l| self.uv[l]);
        if fac <= 0.0 || fac >= 1.0 {
            return uv[usize::from(fac >= 1.0)];
        }
        let (e1, e2, d) = (sub(p[1], p[0]), sub(p[2], p[0]), sub(opt, p[0]));
        let (d00, d01, d11, d20, d21) = (len_sq(e1), dot(e1, e2), len_sq(e2), dot(d, e1), dot(d, e2));
        let det = d00 * d11 - d01 * d01;
        // On a sliver: straight along the edge.
        let w = if det > d00 * d11 * 1e-3 { ((d00 * d21 - d01 * d20) / det).clamp(-0.5, 0.5) } else { 0.0 };
        let v = fac - if d00 > 0.0 { w * d01 / d00 } else { 0.0 };
        [0, 1].map(|k| uv[0][k] * (1.0 - v - w) + uv[1][k] * v + uv[2][k] * w)
    }
}

struct Decim {
    bm: BMesh,
    layout: Option<Layout>,
    q: Vec<Quadric>,
    w: Option<Vec<f32>>,
    w_factor: f32,
    /// What a collapse costs more at a vertex ([`CollapseOpts::detail`]).
    dear: Option<Vec<f32>>,
    heap: Heap,
    sym: Option<Vec<Option<usize>>>,
    poses: Vec<Pose>,
    /// Out of edges with the poses that are not firm: they no longer forbid anything.
    pressed: bool,
}

impl Decim {
    /// How far along `e` the point `opt` lies: 0 at its first vertex, 1 at its second.
    fn along(&self, e: usize, opt: V3) -> f32 {
        let [a, b] = self.bm.edges[e].v;
        let (p1, p2) = (self.bm.verts[a].co, self.bm.verts[b].co);
        if (0..3).all(|i| (p1[i] - p2[i]).abs() <= f32::EPSILON) {
            return 0.5;
        }
        let u = sub(p2, p1);
        let d = len_sq(u);
        if d > 0.0 { dot(u, sub(opt, p1)) / d } else { 0.0 }
    }

    fn target_co_db(&self, e: usize) -> [f64; 3] {
        let [a, b] = self.bm.edges[e].v;
        let q = Quadric::sum(&self.q[a], &self.q[b]);
        if let Some(Goal::End(ends)) = self.layout.as_ref().map(|l| l.goal(&self.bm, e)) {
            // The cheaper of the ends that are allowed, the first of two alike.
            let at = [a, b].map(|v| self.bm.verts[v].co.map(f64::from));
            return if ends[0] && (!ends[1] || q.eval(at[0]).abs() <= q.eval(at[1]).abs()) { at[0] } else { at[1] };
        }
        if let Some(p) = q.optimize() {
            return p;
        }
        let (p, r) = (self.bm.verts[a].co, self.bm.verts[b].co);
        [0.5 * (f64::from(p[0]) + f64::from(r[0])), 0.5 * (f64::from(p[1]) + f64::from(r[1])), 0.5 * (f64::from(p[2]) + f64::from(r[2]))]
    }
    #[expect(clippy::cast_possible_truncation, reason = "Blender stores the point in single precision")]
    fn target_co(&self, e: usize) -> V3 {
        let p = self.target_co_db(e);
        [p[0] as f32, p[1] as f32, p[2] as f32]
    }

    /// `bm_decim_build_edge_cost_single`.
    #[expect(clippy::cast_possible_truncation, reason = "Blender's cost is single precision")]
    fn edge_cost(&mut self, e: usize) {
        let [a, b] = self.bm.edges[e].v;
        let tri = |f: usize| self.bm.faces[f].len == 3;
        let lf = |i: usize| self.bm.loops[self.bm.edges[e].radial[i]].f;
        let zero_w = self.w.as_ref().is_some_and(|w| w[a] == 0.0 || w[b] == 0.0);
        let ok = !zero_w
            && !matches!(self.layout.as_ref().map(|l| l.goal(&self.bm, e)), Some(Goal::Nowhere))
            && if self.bm.is_boundary(e) {
                tri(lf(0))
            } else if self.bm.is_manifold(e) {
                tri(lf(0)) && tri(lf(1))
            } else {
                false
            };
        if !ok {
            self.heap.remove(e);
            return;
        }
        let opt = self.target_co_db(e);
        let mut cost = (self.q[a].eval(opt) + self.q[b].eval(opt)) as f32;
        cost = cost.abs();
        if !self.poses.is_empty() {
            let at = opt.map(|x| x as f32);
            let fac = self.along(e, at).clamp(0.0, 1.0);
            for p in &self.poses {
                let there = p.of(at, a, b, fac).map(f64::from);
                cost = cost.fmax((p.q[a].eval(there) + p.q[b].eval(there)).abs() as f32);
            }
        }
        if let Some(d) = &self.dear {
            cost *= d[a].fmax(d[b]);
        }
        let (pa, pb) = (self.bm.verts[a].co, self.bm.verts[b].co);
        if cost < TOPOLOGY_FALLBACK_EPS {
            let nd = dot(self.bm.verts[a].no, self.bm.verts[b].no).abs();
            match &self.w {
                None => cost = nd / (-len_sq(sub(pa, pb))).fmin(-f32::EPSILON) - cost,
                Some(w) => {
                    let ew = w[a] + w[b];
                    cost = nd / (-len_sq(sub(pa, pb)).sqrt()).fmin(-f32::EPSILON) - cost;
                    if ew != 0.0 {
                        cost *= 1.0 + ew * self.w_factor;
                    }
                }
            }
        } else if let Some(w) = &self.w {
            let ew = 2.0 - (w[a] + w[b]);
            if ew != 0.0 {
                cost += len_sq(sub(pa, pb)).sqrt() * (ew * self.w_factor);
            }
        }
        self.heap.insert_or_update(e, cost);
    }

    fn invalidate(&mut self, e: usize) {
        self.heap.insert(e, COST_INVALID);
    }

    /// `bm_edge_collapse_is_degenerate_topology`.
    fn degenerate_topology(&self, e: usize) -> bool {
        let bm = &self.bm;
        let [v1, v2] = bm.edges[e].v;
        let mb = |x: usize| matches!(bm.edges[x].radial.len(), 1 | 2);
        if !bm.verts[v1].disk.iter().all(|&x| mb(x)) || !bm.verts[v2].disk.iter().all(|&x| mb(x)) {
            return true;
        }
        let mut tv: Vec<usize> = Vec::with_capacity(16);
        let mut tf: Vec<usize> = Vec::with_capacity(16);
        for &x in &bm.verts[v1].disk {
            tv.extend_from_slice(&bm.edges[x].v);
            for &l in &bm.edges[x].radial {
                tf.push(bm.loops[l].f);
            }
        }
        for &l in &bm.edges[e].radial {
            let f = bm.loops[l].f;
            tf.retain(|&x| x != f);
            for lf in bm.face_loops(f) {
                let v = bm.loops[lf].v;
                tv.retain(|&x| x != v);
            }
        }
        bm.verts[v2].disk.iter().any(|&x| {
            bm.edges[x].v.iter().any(|v| tv.contains(v)) || bm.edges[x].radial.iter().any(|&l| tf.contains(&bm.loops[l].f))
        }) || self.makes_pillow(e)
    }

    /// Marmor's exception (Blender's result is not a solid): the collapse would leave two faces on
    /// the same three vertices, `(v1, a, b)` and `(v2, a, b)` with `a`, `b` the far corners of
    /// `e`'s two triangles, as when a tetrahedron collapses into two coincident triangles.
    fn makes_pillow(&self, e: usize) -> bool {
        let bm = &self.bm;
        let r = &bm.edges[e].radial;
        if r.len() != 2 {
            return false;
        }
        let [v1, v2] = bm.edges[e].v;
        let far = |l: usize| bm.loops[bm.loops[bm.loops[l].next].next].v;
        let Some(ab) = bm.edge_find(far(r[0]), far(r[1])) else { return false };
        let on = |v: usize| bm.edges[ab].radial.iter().any(|&l| bm.face_loops(bm.loops[l].f).iter().any(|&fl| bm.loops[fl].v == v));
        on(v1) && on(v2)
    }

    /// `bm_edge_collapse_is_degenerate_flip`.
    fn degenerate_flip(&self, e: usize, opt: V3) -> bool {
        let bm = &self.bm;
        for v in bm.edges[e].v {
            for l in bm.vert_loops(v) {
                let lp = bm.loops[l].prev;
                if bm.loops[l].e == e || bm.loops[lp].e == e {
                    continue;
                }
                let co_prev = bm.verts[bm.loops[lp].v].co;
                let co_next = bm.verts[bm.loops[bm.loops[l].next].v].co;
                let other = sub(co_prev, co_next);
                let ce = cross(other, sub(co_prev, bm.verts[v].co));
                let co = cross(other, sub(co_prev, opt));
                if dot(ce, co) <= (len_sq(ce) + len_sq(co)) * 0.01 {
                    return true;
                }
            }
        }
        !self.poses.is_empty() && self.flips_in_a_pose(e, opt)
    }

    /// Would a face turn over in one of the poses? Faces that a pose has already folded flat may
    /// go anywhere.
    fn flips_in_a_pose(&self, e: usize, opt: V3) -> bool {
        let bm = &self.bm;
        let [a, b] = bm.edges[e].v;
        let fac = self.along(e, opt).clamp(0.0, 1.0);
        let faces: Vec<[usize; 3]> = [a, b]
            .into_iter()
            .flat_map(|v| bm.vert_loops(v).into_iter().map(move |l| (v, l)))
            .filter(|&(_, l)| bm.loops[l].e != e && bm.loops[bm.loops[l].prev].e != e)
            .map(|(v, l)| [bm.loops[bm.loops[l].prev].v, bm.loops[bm.loops[l].next].v, v])
            .collect();
        self.poses.iter().filter(|p| p.firm || !self.pressed).any(|p| {
            let at = |v: usize| p.of(bm.verts[v].co, v, v, 0.0);
            let new = p.of(opt, a, b, fac);
            faces.iter().any(|&[before, after, v]| {
                let (p0, p1) = (at(before), at(after));
                let side = sub(p0, p1);
                dot(cross(side, sub(p0, at(v))), cross(side, sub(p0, new))) < 0.0
            })
        })
    }

    /// `bm_edge_collapse`: removes `v_clear` (an end of `e`); the killed edges besides `e`.
    fn collapse_edge(&mut self, e: usize, v_clear: usize) -> Option<[Option<usize>; 2]> {
        let bm = &mut self.bm;
        let v_other = bm.other(e, v_clear);
        let pick = |bm: &BMesh, l: usize| {
            let (lp, ln) = (bm.loops[l].prev, bm.loops[l].next);
            let (ep, en) = (bm.loops[lp].e, bm.loops[ln].e);
            if bm.has_vert(ep, v_clear) { [ep, en] } else { [en, ep] }
        };
        if bm.is_manifold(e) {
            let (la, lb) = (bm.edges[e].radial[0], bm.edges[e].radial[1]);
            let (ea, eb) = (pick(bm, la), pick(bm, lb));
            if ea[0] == eb[0] || ea[0] == eb[1] || ea[1] == eb[0] || ea[1] == eb[1] {
                return None;
            }
            bm.edge_kill(e);
            bm.vert_splice(v_other, v_clear);
            bm.edge_splice(ea[1], ea[0]);
            bm.edge_splice(eb[1], eb[0]);
            if let Some(l) = &mut self.layout {
                l.hand_on(ea);
                l.hand_on(eb);
            }
            if let Some(m) = self.sym.as_mut() {
                for (gone, kept) in [(ea[0], ea[1]), (eb[0], eb[1])] {
                    if let Some(mg) = m[gone] {
                        m[mg] = Some(kept);
                    }
                }
            }
            Some([Some(ea[0]), Some(eb[0])])
        } else if bm.is_boundary(e) {
            let la = bm.edges[e].radial[0];
            let ea = pick(bm, la);
            bm.edge_kill(e);
            bm.vert_splice(v_other, v_clear);
            bm.edge_splice(ea[1], ea[0]);
            if let Some(l) = &mut self.layout {
                l.hand_on(ea);
            }
            if let Some(m) = self.sym.as_mut() {
                if let Some(mg) = m[ea[0]] {
                    m[mg] = Some(ea[1]);
                }
            }
            Some([Some(ea[0]), None])
        } else {
            None
        }
    }

    /// `bm_decim_edge_collapse`: collapse `e` into its first vertex.
    fn decim_collapse(&mut self, e: usize, mut opt: V3, calc: bool) -> bool {
        let [v_other, v_clear] = self.bm.edges[e].v;
        let v_clear_no = self.bm.verts[v_clear].no;
        if calc {
            if self.degenerate_topology(e) {
                self.invalidate(e);
                return false;
            }
            opt = self.target_co(e);
            if self.degenerate_flip(e, opt) {
                self.invalidate(e);
                return false;
            }
        }
        let fac = self.along(e, opt);
        // Worked out while the faces along the edge are still there.
        let moved = self.layout.as_ref().map(|l| l.meet(&self.bm, e, opt, fac));
        let Some(cleared) = self.collapse_edge(e, v_clear) else {
            self.invalidate(e);
            return false;
        };
        if let (Some(l), Some(moved)) = (&mut self.layout, moved) {
            moved.into_iter().for_each(|(at, uv)| l.uv[at] = uv);
            l.fixed[v_other] |= l.fixed[v_clear];
            l.seam[e] = false;
        }
        if let Some(d) = self.dear.as_mut() {
            d[v_other] = d[v_other].fmax(d[v_clear]);
        }
        if let Some(w) = self.w.as_mut() {
            w[v_other] = ((fac * w[v_other]) + (1.0 - fac) * w[v_clear]).clamp(0.0, 1.0);
        }
        self.bm.verts[v_other].co = opt;
        for x in cleared.into_iter().flatten() {
            self.heap.remove(x);
        }
        let qc = self.q[v_clear];
        self.q[v_other].add(&qc);
        for p in &mut self.poses {
            let qc = p.q[v_clear];
            p.q[v_other].add(&qc);
            p.by[v_other] = p.of([0.0; 3], v_other, v_clear, fac.clamp(0.0, 1.0));
        }
        let s = 1.0 - fac;
        let n = self.bm.verts[v_other].no;
        self.bm.verts[v_other].no = normalize([s * n[0] + fac * v_clear_no[0], s * n[1] + fac * v_clear_no[1], s * n[2] + fac * v_clear_no[2]]);
        for x in self.bm.verts[v_other].disk.clone() {
            self.edge_cost(x);
        }
        for l in self.bm.vert_loops(v_other) {
            let f = self.bm.loops[l].f;
            if self.bm.faces[f].len == 3 {
                let (lp, ln) = (self.bm.loops[l].prev, self.bm.loops[l].next);
                let e_outer = if self.bm.has_vert(self.bm.loops[lp].e, self.bm.loops[l].v) { self.bm.loops[ln].e } else { self.bm.loops[lp].e };
                self.edge_cost(e_outer);
            }
        }
        true
    }

    fn share_vert(&self, a: usize, b: usize) -> bool {
        let (x, y) = (self.bm.edges[a].v, self.bm.edges[b].v);
        x.iter().any(|v| y.contains(v))
    }

    fn run(&mut self, target: usize, axis: Option<usize>) {
        let Some(axis) = axis else {
            while self.bm.totface > target && self.heap.top_value().is_some_and(|v| v != COST_INVALID) {
                let Some(e) = self.heap.pop_min() else { break };
                self.decim_collapse(e, [0.0; 3], true);
            }
            if self.bm.totface > target && !self.pressed && self.poses.iter().any(|p| !p.firm) {
                self.pressed = true;
                for e in 0..self.bm.edges.len() {
                    if self.bm.edges[e].alive {
                        self.heap.remove(e);
                        self.edge_cost(e);
                    }
                }
                self.run(target, None);
            }
            return;
        };
        'outer: while self.bm.totface > target && self.heap.top_value().is_some_and(|v| v != COST_INVALID) {
            let Some(e) = self.heap.pop_min() else { break };
            let mirr = self.sym.as_ref().and_then(|m| m[e]);
            let mut e_mirr: Option<usize> = None;
            let mut inv = 0u8;
            'check: {
                if let Some(em) = mirr {
                    if em != e {
                        if self.heap.contains(em) {
                            if self.share_vert(e, em) {
                                break 'check;
                            }
                            e_mirr = Some(em);
                        } else {
                            inv |= 1;
                            break 'check;
                        }
                    }
                }
                let ok_a = !self.degenerate_topology(e);
                let ok_b = e_mirr.is_none_or(|m| !self.degenerate_topology(m));
                if !ok_a || !ok_b {
                    inv |= 1 | if e_mirr.is_some() { 2 } else { 0 };
                    break 'check;
                }
                let mut opt = self.target_co(e);
                if mirr == Some(e) {
                    opt[axis] = 0.0;
                }
                if self.degenerate_flip(e, opt) {
                    inv |= 1 | if e_mirr.is_some() { 2 } else { 0 };
                    break 'check;
                }
                if self.decim_collapse(e, opt, false) {
                    if let Some(m) = e_mirr {
                        if self.heap.contains(m) {
                            self.heap.remove(m);
                            // Marmor's guard: when `e` and its mirror lie close across the plane,
                            // collapsing `e` can make the mirror's collapse degenerate (two edges
                            // on the same two vertices); Blender collapses it anyway and leaves
                            // doubled edges. The mirror then waits, as an invalid edge does.
                            if self.degenerate_topology(m) {
                                self.invalidate(m);
                                continue 'outer;
                            }
                            opt[axis] *= -1.0;
                            self.decim_collapse(m, opt, false);
                        }
                    }
                } else if let Some(m) = e_mirr {
                    if self.heap.contains(m) {
                        inv |= 2;
                        break 'check;
                    }
                }
                continue 'outer;
            }
            if inv & 1 != 0 {
                self.invalidate(e);
            }
            if inv & 2 != 0 {
                if let Some(m) = e_mirr {
                    self.heap.remove(m);
                    self.invalidate(m);
                }
            }
        }
    }
}

/// `is_quad_convex_v3`: the quad projected on the plane of its diagonals' cross product turns the
/// same way at every corner.
fn quad_convex_v3(v: [V3; 4]) -> bool {
    let plane = cross(sub(v[0], v[2]), sub(v[1], v[3]));
    if len_sq(plane) < 1e-8f32 * 1e-8f32 {
        return false;
    }
    let pp = dot(plane, plane);
    let proj = v.map(|p| {
        let mul = -(dot(p, plane) / pp);
        [p[0] + plane[0] * mul, p[1] + plane[1] * mul, p[2] + plane[2] * mul]
    });
    let dirs: [V3; 4] = [0, 1, 2, 3].map(|i| sub(proj[i], proj[(i + 3) % 4]));
    (0..4).all(|i| dot(plane, cross(dirs[i], dirs[(i + 1) % 4])) > 0.0)
}

/// `bm_decim_triangulate_end`'s choice: the edges whose two triangles are joined again (both
/// loops carry the same source face, opposite directions; a lone pair only into a convex quad),
/// in edge order.
fn rejoin_edges(bm: &BMesh) -> Vec<usize> {
    let mut out = Vec::new();
    for e in 0..bm.edges.len() {
        if !bm.edges[e].alive || bm.edges[e].radial.len() != 2 {
            continue;
        }
        let (la, lb) = (bm.edges[e].radial[0], bm.edges[e].radial[1]);
        let ia = bm.loops[la].idx;
        if ia == -1 || bm.loops[lb].idx != ia || bm.loops[la].v == bm.loops[lb].v {
            continue;
        }
        // `CAN_LOOP_MERGE`.
        let can_merge = |l: usize| {
            let r = &bm.edges[bm.loops[l].e].radial;
            if r.len() != 2 {
                return false;
            }
            let rn = if r[0] == l { r[1] } else { r[0] };
            bm.loops[l].v != bm.loops[rn].v && bm.loops[l].idx == ia && bm.loops[rn].idx == ia
        };
        let (next, prev) = (|l: usize| bm.loops[l].next, |l: usize| bm.loops[l].prev);
        let (fa, fb) = (bm.loops[la].f, bm.loops[lb].f);
        if bm.faces[fa].len == 3
            && bm.faces[fb].len == 3
            && !can_merge(next(la))
            && !can_merge(prev(la))
            && !can_merge(next(lb))
            && !can_merge(prev(lb))
        {
            let [v1, v2] = bm.edges[e].v;
            let apex = |l: usize| {
                let n = bm.loops[next(l)].v;
                if n == v1 || n == v2 { bm.loops[prev(l)].v } else { n }
            };
            let co = |v: usize| bm.verts[v].co;
            if !quad_convex_v3([co(v1), co(apex(la)), co(v2), co(apex(lb))]) {
                continue;
            }
        }
        out.push(e);
    }
    out
}

/// One surviving face: its corners (a triangle, or the faces `BM_faces_join` made of the
/// triangles re-joined) and its source face.
pub(crate) type CollapsedFace = (Vec<usize>, usize);

/// The faces left: each group of triangles joined across the chosen edges becomes one face, its
/// outline walked along the triangles' own loops (every edge shared inside the group goes, as in
/// `BM_faces_join`). A group whose outline is not one simple loop stays as triangles.
fn joined_faces(bm: &BMesh, join: &[usize]) -> Vec<CollapsedFace> {
    let nf = bm.faces.len();
    let mut parent: Vec<usize> = (0..nf).collect();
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
    for &e in join {
        let r = &bm.edges[e].radial;
        if r.len() == 2 {
            let (a, b) = (find(&mut parent, bm.loops[r[0]].f), find(&mut parent, bm.loops[r[1]].f));
            if a != b {
                parent[a.max(b)] = a.min(b);
            }
        }
    }
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); nf];
    for (f, face) in bm.faces.iter().enumerate() {
        if face.alive {
            let r = find(&mut parent, f);
            members[r].push(f);
        }
    }
    let mut out = Vec::new();
    for (root, group) in members.iter().enumerate() {
        if group.is_empty() {
            continue;
        }
        let src = bm.faces[root].src;
        let tri = |f: usize| bm.face_loops(f).iter().map(|&l| bm.loops[l].v).collect::<Vec<usize>>();
        if group.len() == 1 {
            out.push((tri(root), src));
            continue;
        }
        // Outline: loops whose edge has no other loop in the group.
        let mut next: HashMap<usize, usize> = HashMap::default();
        let mut simple = true;
        for &f in group {
            for l in bm.face_loops(f) {
                let inner = bm.edges[bm.loops[l].e].radial.iter().any(|&o| o != l && find_root(&parent, bm.loops[o].f) == root);
                if !inner && next.insert(bm.loops[l].v, bm.loops[bm.loops[l].next].v).is_some() {
                    simple = false;
                }
            }
        }
        let mut ring = Vec::with_capacity(next.len());
        if simple {
            if let Some(start) = bm.face_loops(root).iter().map(|&l| bm.loops[l].v).find(|v| next.contains_key(v)) {
                let mut cur = start;
                loop {
                    ring.push(cur);
                    match next.get(&cur) {
                        Some(&n) if n == start => break,
                        Some(&n) if ring.len() < next.len() => cur = n,
                        _ => {
                            simple = false;
                            break;
                        }
                    }
                }
            }
        }
        if simple && ring.len() == next.len() && ring.len() >= 3 {
            out.push((ring, src));
        } else {
            out.extend(group.iter().map(|&f| (tri(f), bm.faces[f].src)));
        }
    }
    out
}

/// The root of `x` without path compression (the parents are final).
fn find_root(p: &[usize], mut x: usize) -> usize {
    while p[x] != x {
        x = p[x];
    }
    x
}

/// Blender's collapse decimation of `mesh`: the surviving vertices (single precision, as Blender)
/// and faces (triangles, or with Triangulate off the triangles of one source face joined again),
/// with [`CollapseOpts::keep_uvs`] also the UVs of those faces.
pub(crate) fn decimate_collapse(mesh: &PolyMesh, o: &CollapseOpts) -> (Vec<Vec3>, Vec<CollapsedFace>, Vec<Vec<[f32; 2]>>) {
    #[expect(clippy::cast_possible_truncation, reason = "Blender meshes are single precision")]
    let f32v = |p: Vec3| [p.x as f32, p.y as f32, p.z as f32];
    let nv = mesh.verts.len();
    let mut bm = BMesh { verts: Vec::with_capacity(nv), edges: Vec::new(), loops: Vec::new(), faces: Vec::new(), face_free: Vec::new(), totface: 0 };
    for &p in &mesh.verts {
        bm.verts.push(BVert { co: f32v(p), no: [0.0; 3], disk: Vec::new() });
    }
    // Normals as the modifier's BMesh gets them: faces from `BM_face_normal_update`, vertices
    // from `Mesh::vert_normals` (corner angles by `safe_acos_approx`, custom normals mixed).
    let fno: Vec<V3> = mesh.faces.iter().map(|f| poly_normal(&f.verts.iter().map(|&v| bm.verts[v].co).collect::<Vec<_>>())).collect();
    for (v, n) in bm.verts.iter_mut().zip(crate::displace_blender::vert_normals(mesh)) {
        v.no = f32v(n);
    }
    // Edges in the mesh's order.
    let mut emap: HashMap<(usize, usize), usize> = HashMap::default();
    let key = |a: usize, b: usize| if a < b { (a, b) } else { (b, a) };
    if let Some(es) = o.edges {
        for &[a, b] in es {
            let e = bm.edge_create(a, b);
            emap.insert(key(a, b), e);
        }
    }
    for f in &mesh.faces {
        let n = f.verts.len();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            if let std::collections::hash_map::Entry::Vacant(slot) = emap.entry(key(a, b)) {
                slot.insert(bm.edge_create(a, b));
            }
        }
    }
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        let vs: Vec<usize> = f.verts.to_vec();
        let es: Vec<usize> = (0..n).map(|i| emap[&key(vs[i], vs[(i + 1) % n])]).collect();
        bm.face_create(&vs, &es, fi, fno[fi]);
    }

    // Triangulate (`bm_decim_triangulate_begin`).
    let orig_faces = bm.faces.len();
    let mut has_cut = false;
    for f in 0..orig_faces {
        if !bm.faces[f].alive || bm.faces[f].len <= 3 {
            continue;
        }
        let ls = bm.face_loops(f);
        let n = ls.len();
        let co = |i: usize| bm.verts[bm.loops[ls[i]].v].co;
        let order: Vec<[usize; 3]> = if n == 4 {
            // Corners 1, 2, 3, 0 are Blender's l_v1..l_v4.
            let (c1, c2, c3, c0) = (co(1), co(2), co(3), co(0));
            let flip = quad_flip(c1, c2, c3, c0);
            let split_24 = if flip & 1 != 0 {
                true
            } else if flip & 2 != 0 {
                false
            } else {
                rotate_beauty(c1, c2, c3, c0) > 0.0
            };
            if split_24 { vec![[0, 1, 2], [0, 2, 3]] } else { vec![[1, 2, 3], [1, 3, 0]] }
        } else {
            // Single precision and Blender's own triangle order: the last triangle is the one
            // that keeps the source face (and its normal, which enters the quadrics).
            let (r1, r2) = axis_rows(bm.faces[f].no, true);
            let pts: Vec<[f32; 2]> = (0..n)
                .map(|i| {
                    let p = co(i);
                    [r1[0] * p[0] + r1[1] * p[1] + r1[2] * p[2], r2[0] * p[0] + r2[1] * p[1] + r2[2] * p[2]]
                })
                .collect();
            let mut tris = crate::uv_pack::polyfill_f32_sign(&pts, 1);
            if tris.len() != n - 2 {
                continue;
            }
            crate::uv_pack::polyfill_beautify_f32(&pts, &mut tris);
            tris
        };
        let (src, no) = (bm.faces[f].src, bm.faces[f].no);
        let mut new_faces: Vec<usize> = Vec::new();
        let mut new_edges: Vec<usize> = Vec::new();
        for t in &order {
            let v = t.map(|i| bm.loops[ls[i]].v);
            let mut es = [0usize; 3];
            for i in 0..3 {
                let ip = (i + 2) % 3;
                es[ip] = match bm.edge_find(v[ip], v[i]) {
                    Some(e) => e,
                    None => bm.edge_create(v[ip], v[i]),
                };
            }
            let nf = bm.face_create(&v, &es, src, no);
            for l in bm.face_loops(nf) {
                if bm.edges[bm.loops[l].e].radial.len() == 1 {
                    new_edges.push(bm.loops[l].e);
                }
            }
            new_faces.push(nf);
        }
        // The source face takes the last triangle's loops (keeping its own normal); the
        // triangle's slot, now holding the old loops, is killed.
        let Some(last) = new_faces.pop() else { continue };
        let (fl, flen) = (bm.faces[f].l, bm.faces[f].len);
        let (tl, tlen) = (bm.faces[last].l, bm.faces[last].len);
        for l in bm.face_loops(last) {
            bm.loops[l].f = f;
        }
        let mut l = fl;
        for _ in 0..flen {
            bm.loops[l].f = last;
            l = bm.loops[l].next;
        }
        bm.faces[f].l = tl;
        bm.faces[f].len = tlen;
        bm.faces[last].l = fl;
        bm.faces[last].len = flen;
        bm.face_kill(last);
        for &nf in &new_faces {
            let lsn = bm.face_loops(nf);
            let p = lsn.iter().map(|&l| bm.verts[bm.loops[l].v].co).collect::<Vec<_>>();
            bm.faces[nf].no = normal_tri(p[0], p[1], p[2]);
        }
        for &e in &new_edges {
            for l in bm.edges[e].radial.clone() {
                #[expect(clippy::cast_possible_wrap, reason = "face index")]
                {
                    bm.loops[l].idx = src as i64;
                }
                has_cut = true;
            }
        }
    }

    let layout = if o.keep_uvs { Layout::of(&bm, mesh) } else { None };
    let q = quadrics(&bm, &|v| bm.verts[v].co, &|f| bm.faces[f].no, layout.as_ref());
    let poses: Vec<Pose> = o
        .poses
        .iter()
        .map(|p| {
            let by: Vec<V3> = p.by.iter().map(|d| f32v(*d)).collect();
            let at = |v: usize| -> V3 { std::array::from_fn(|i| bm.verts[v].co[i] + by[v][i]) };
            let q = quadrics(&bm, &at, &|f| poly_normal(&bm.face_loops(f).iter().map(|&l| at(bm.loops[l].v)).collect::<Vec<_>>()), layout.as_ref());
            Pose { firm: p.firm, by, q }
        })
        .collect();

    let ne = bm.edges.len();
    #[expect(clippy::cast_possible_truncation, reason = "weights are single precision in Blender")]
    let w = o.weights.filter(|(_, f)| *f > 0.0).map(|(w, _)| (0..nv).map(|i| w.get(i).copied().unwrap_or(0.0) as f32).collect::<Vec<f32>>());
    #[expect(clippy::cast_possible_truncation, reason = "single precision factor")]
    let w_factor = o.weights.map_or(0.0, |(_, f)| f as f32);
    // The error of a curved surface grows with the sixth power of the length of its edges.
    #[expect(clippy::cast_possible_truncation, reason = "costs are single precision in Blender")]
    let dear = o.detail.map(|d| (0..nv).map(|i| d.get(i).copied().unwrap_or(1.0).clamp(0.25, 8.0).powi(6) as f32).collect::<Vec<f32>>());
    let mut d = Decim { bm, layout, q, w, w_factor, dear, heap: Heap::new(ne), sym: None, poses, pressed: false };
    for e in 0..ne {
        if d.bm.edges[e].alive {
            d.edge_cost(e);
        }
    }
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss, reason = "Blender: int(totface * factor)")]
    let target = o.target_faces.unwrap_or((d.bm.totface as f32 * o.ratio as f32) as usize);
    if let Some(axis) = o.symmetry {
        d.sym = Some(symmetry_map(&d.bm, axis, 0.00002));
    }
    d.run(target, o.symmetry);

    // Surviving faces in face-pool order; Triangulate off re-joins (`bm_decim_triangulate_end`).
    let (bm, layout) = (d.bm, d.layout);
    let verts: Vec<Vec3> = bm.verts.iter().map(|v| Vec3::new(f64::from(v.co[0]), f64::from(v.co[1]), f64::from(v.co[2]))).collect();
    let join = if !o.triangulate && has_cut { rejoin_edges(&bm) } else { Vec::new() };
    let uvs = layout.map_or(Vec::new(), |l| (0..bm.faces.len()).filter(|&f| bm.faces[f].alive).map(|f| bm.face_loops(f).into_iter().map(|x| l.uv[x]).collect()).collect());
    (verts, joined_faces(&bm, &join), uvs)
}
