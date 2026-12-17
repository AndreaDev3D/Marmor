//! UV island packing (parity backlog U3/U4): `pack_islands(margin=, rotate=, shape=, ...)` and
//! the packing step of the island unwrap and smart project.
//!
//! A port of Blender 5.1's packer (`source/blender/geometry/intern/uv_pack.cc`), in `f32` as
//! Blender computes it:
//! - each island is pre-rotated to its smallest bounding rectangle and stood up (tall), unless
//!   rotation is off or `cardinal`;
//! - the islands, sorted largest first, are packed by the "alpaca" strip packer, the optimal
//!   square-packing tables, `BLI_box_pack_2d` and (`shape="convex"` / `"concave"`) the xatlas
//!   bitmap packer; the layout with the smallest square wins;
//! - margins: `margin` on every side of each island. `"scaled"` is Blender's
//!   `margin * 0.1 * sum(sqrt(w * h))` over the island bounds, `"add"` is in the islands' current
//!   UV units, `"fraction"` is in the final `[0, 1]` units (a search on the scale).

use crate::fmath::Fmath;
use crate::uv_lightmap::{box_fit_2d, box_pack_2d, convex_hull_2d};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackShape {
    Aabb,
    Convex,
    Concave,
}

impl PackShape {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "aabb" | "box" | "bounding_box" => Ok(Self::Aabb),
            "convex" | "convex_hull" | "hull" => Ok(Self::Convex),
            "concave" | "exact" | "exact_shape" => Ok(Self::Concave),
            o => Err(format!("unknown pack shape '{o}' (use \"concave\", \"convex\" or \"aabb\")")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarginMethod {
    Scaled,
    Add,
    Fraction,
}

impl MarginMethod {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "scaled" => Ok(Self::Scaled),
            "add" => Ok(Self::Add),
            "fraction" => Ok(Self::Fraction),
            o => Err(format!("unknown margin_method '{o}' (use \"fraction\", \"add\" or \"scaled\")")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RotateMethod {
    /// Turn each island to its smallest bounding rectangle, then any angle while packing.
    Any,
    /// Quarter turns only (0, 90, 180, 270 degrees).
    Cardinal,
    /// Turn each island to its smallest bounding rectangle, horizontal or vertical.
    AxisAligned,
    /// Smallest bounding rectangle, turned to lie wider than tall (Blender's `AXIS_ALIGNED_X`).
    AxisAlignedX,
    /// Smallest bounding rectangle, turned to stand taller than wide (`AXIS_ALIGNED_Y`).
    AxisAlignedY,
}

impl RotateMethod {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "any" => Ok(Self::Any),
            "cardinal" => Ok(Self::Cardinal),
            "axis_aligned" | "axis" => Ok(Self::AxisAligned),
            "axis_aligned_x" | "horizontal" => Ok(Self::AxisAlignedX),
            "axis_aligned_y" | "vertical" => Ok(Self::AxisAlignedY),
            o => Err(format!("unknown rotate_method '{o}' (use \"any\", \"cardinal\", \"axis_aligned\", \"axis_aligned_x\" or \"axis_aligned_y\")")),
        }
    }
}

/// Blender's `pin_method`: what packing may still do to an island holding a pinned UV.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinMethod {
    /// Move and rotate, keep the size.
    Scale,
    /// Move and scale, keep the orientation.
    Rotation,
    /// Move only.
    RotationScale,
    /// Leave in place (the other islands pack around it).
    Locked,
}

impl PinMethod {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "scale" => Ok(Self::Scale),
            "rotation" => Ok(Self::Rotation),
            "rotation_scale" => Ok(Self::RotationScale),
            "locked" => Ok(Self::Locked),
            o => Err(format!("unknown pin_method '{o}' (use \"locked\", \"scale\", \"rotation\" or \"rotation_scale\")")),
        }
    }
    pub fn constraint(self) -> Constraint {
        match self {
            Self::Scale => Constraint { locked: false, no_rotate: false, no_scale: true },
            Self::Rotation => Constraint { locked: false, no_rotate: true, no_scale: false },
            Self::RotationScale => Constraint { locked: false, no_rotate: true, no_scale: true },
            Self::Locked => Constraint { locked: true, no_rotate: true, no_scale: true },
        }
    }
}

/// What the packer may do to one island.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Constraint {
    /// Stay exactly where it is; the others avoid it.
    pub locked: bool,
    pub no_rotate: bool,
    /// Keep the island's current size while the others scale.
    pub no_scale: bool,
}

#[derive(Clone, Debug)]
pub struct PackOptions {
    pub margin: f64,
    pub margin_method: MarginMethod,
    pub rotate: bool,
    pub rotate_method: RotateMethod,
    pub shape: PackShape,
    /// Scale the islands to fill the unit square (`false`: keep their size, only arrange).
    pub scale: bool,
    /// Per-item constraints (pinned islands); empty: every island is free.
    pub constraints: Vec<Constraint>,
    /// Bin width / height: the islands are packed into `[0, aspect] x [0, 1]`.
    pub aspect: f64,
}

/// Blender's Pack Islands defaults: margin 0.001, `SCALED`, any rotation, exact shape, scale.
impl Default for PackOptions {
    fn default() -> Self {
        Self { margin: 0.001, margin_method: MarginMethod::Scaled, rotate: true, rotate_method: RotateMethod::Any, shape: PackShape::Concave, scale: true, constraints: Vec::new(), aspect: 1.0 }
    }
}

/// One island to pack: its UV points, its faces as corner lists (indices into `pts`, in face
/// order, split as Blender splits them) and triangles (used when `polys` is empty).
#[derive(Clone, Debug, Default)]
pub struct PackItem {
    pub pts: Vec<[f64; 2]>,
    pub tris: Vec<[usize; 3]>,
    pub polys: Vec<Vec<usize>>,
}

#[derive(Clone, Debug)]
pub struct PackReport {
    pub islands: usize,
    /// Final scale applied to the islands' UV units.
    pub scale: f64,
    /// Fraction of the unit square covered by island triangles.
    pub utilization: f64,
}

fn tri_area(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]))
}

// ---------------------------------------------------------------------------------------------
// Blender's helpers (f32)
// ---------------------------------------------------------------------------------------------

type V2 = [f32; 2];
/// Blender's `float[2][2]`, column major: `m[col][row]`.
type M2 = [[f32; 2]; 2];

/// `DEG2RADF`.
fn deg2radf(d: f32) -> f32 {
    d * (std::f64::consts::PI / 180.0) as f32
}

/// `mul_m2_v2` / `mul_v2_m2v2`.
fn mul_m2(m: &M2, v: V2) -> V2 {
    [m[0][0] * v[0] + m[1][0] * v[1], m[0][1] * v[0] + m[1][1] * v[1]]
}

fn add2(a: V2, b: V2) -> V2 {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub2(a: V2, b: V2) -> V2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn len_sq2(a: V2) -> f32 {
    a[0] * a[0] + a[1] * a[1]
}

/// `rctf`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    xmin: f32,
    xmax: f32,
    ymin: f32,
    ymax: f32,
}

impl Rect {
    fn new(xmin: f32, xmax: f32, ymin: f32, ymax: f32) -> Self {
        Self { xmin, xmax, ymin, ymax }
    }
    /// `BLI_rctf_init_minmax`.
    fn minmax_init() -> Self {
        Self::new(f32::MAX, -f32::MAX, f32::MAX, -f32::MAX)
    }
    /// `BLI_rctf_do_minmax_v`.
    fn do_minmax(&mut self, p: V2) {
        self.xmin = self.xmin.fmin(p[0]);
        self.xmax = self.xmax.fmax(p[0]);
        self.ymin = self.ymin.fmin(p[1]);
        self.ymax = self.ymax.fmax(p[1]);
    }
    fn size_x(&self) -> f32 {
        self.xmax - self.xmin
    }
    fn size_y(&self) -> f32 {
        self.ymax - self.ymin
    }
}

/// `compare_ff_relative(a, b, FLT_EPSILON, 64)`.
fn compare_ff_relative(a: f32, b: f32) -> bool {
    if (a - b).abs() <= f32::EPSILON {
        return true;
    }
    let (ia, ib) = (a.to_bits() as i32, b.to_bits() as i32);
    if (ia < 0) != (ib < 0) {
        return false;
    }
    (i64::from(ia) - i64::from(ib)).abs() <= 64
}

/// Blender's `eUVPackIsland_RotationMethod`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rot {
    None,
    Any,
    Cardinal,
    AxisAligned,
    AxisAlignedX,
    AxisAlignedY,
}

/// `UVPackIsland_Params`, as far as the packer reads it.
struct Params {
    rotate_method: Rot,
    shape: PackShape,
    margin_method: MarginMethod,
    margin: f32,
    scale_to_fit: bool,
    target_aspect_y: f32,
    target_extent: f32,
}

/// `get_aspect_scaled_extent`.
fn aspect_extent(r: &Rect, p: &Params) -> f32 {
    (r.size_x() / p.target_aspect_y).fmax(r.size_y())
}

/// `get_aspect_scaled_area`.
fn aspect_area(r: &Rect, p: &Params) -> f32 {
    (r.size_x() / p.target_aspect_y) * r.size_y()
}

/// `is_larger`: is `b` preferred over `a`?
fn is_larger(a: &Rect, b: &Rect, p: &Params) -> bool {
    let (ea, eb) = (aspect_extent(a, p), aspect_extent(b, p));
    if compare_ff_relative(ea, eb) {
        return aspect_area(b, p) < aspect_area(a, p);
    }
    eb < ea
}

/// `UVPhi`: an island's placement. Invalid while `t[0] == -1`.
#[derive(Clone, Copy, Debug)]
struct Phi {
    t: V2,
    rot: f32,
}

impl Default for Phi {
    fn default() -> Self {
        Self { t: [-1.0, -1.0], rot: 0.0 }
    }
}

impl Phi {
    fn is_valid(&self) -> bool {
        self.t[0] != -1.0
    }
}

/// `dist_signed_squared_to_edge`.
fn dist_signed_sq_to_edge(probe: V2, a: V2, b: V2) -> f32 {
    let edge = sub2(b, a);
    let side = sub2(probe, a);
    let el = len_sq2(edge);
    if el < 1e-40 {
        return len_sq2(side);
    }
    let num = edge[0] * side[1] - edge[1] * side[0];
    let ssq = if num >= 0.0 { num * num } else { -num * num };
    ssq / el
}

// ---------------------------------------------------------------------------------------------
// Blender's polygon fill (polyfill_2d.cc) and its Beautify pass (polyfill_2d_beautify.cc), f32
// ---------------------------------------------------------------------------------------------

/// `span_tri_v2_sign`: 1 convex, 0 tangential, -1 concave (for a clockwise polygon).
fn span_sign_f32(v1: V2, v2: V2, v3: V2) -> i8 {
    // area_tri_signed_v2_alt_2x(v3, v2, v1)
    let d2 = [v2[0] - v3[0], v2[1] - v3[1]];
    let d3 = [v1[0] - v3[0], v1[1] - v3[1]];
    let a = d2[0] * d3[1] - d3[0] * d2[1];
    if a > 0.0 {
        1
    } else if a == 0.0 {
        0
    } else {
        -1
    }
}

/// `BLI_polyfill_calc` (ear clipping with clip-even and sweep; the k-d tree only speeds up the
/// same point-in-ear test). Triangles index `co`.
fn polyfill_f32(co: &[V2]) -> Vec<[usize; 3]> {
    polyfill_f32_sign(co, 0)
}

/// `BLI_polyfill_calc` with its `coords_sign`: 1 = the corners wind clockwise (walked forward), -1
/// = counter-clockwise (walked backwards), 0 = measure the winding (`cross_poly_v2`).
pub(crate) fn polyfill_f32_sign(co: &[V2], coords_sign: i8) -> Vec<[usize; 3]> {
    let n = co.len();
    if n < 3 {
        return Vec::new();
    }
    // cross_poly_v2: >= 0 for clockwise; a counter-clockwise polygon is walked backwards.
    let forward = if coords_sign == 0 {
        let mut cross = 0.0f32;
        let mut prev_co = co[n - 1];
        for &c in co {
            cross += (prev_co[0] - c[0]) * (c[1] + prev_co[1]);
            prev_co = c;
        }
        cross <= 0.0
    } else {
        coords_sign == 1
    };
    let idx: Vec<usize> = (0..n).map(|i| if forward { i } else { n - 1 - i }).collect();
    let mut next: Vec<usize> = (0..n).map(|i| (i + 1) % n).collect();
    let mut prev: Vec<usize> = (0..n).map(|i| (i + n - 1) % n).collect();
    let pt = |p: usize| co[idx[p]];
    let mut sign: Vec<i8> = (0..n).map(|i| span_sign_f32(pt(prev[i]), pt(i), pt(next[i]))).collect();
    let mut concave = sign.iter().filter(|&&s| s != 1).count();
    let (mut head, mut count) = (0usize, n);
    let (mut ear_init, mut reverse) = (0usize, false);
    let mut tris = Vec::with_capacity(n - 2);
    while count > 3 {
        let check = |e: usize, accept: i8, sign: &[i8], next: &[usize], prev: &[usize]| -> bool {
            if concave == 0 {
                return true;
            }
            if sign[e] != accept {
                return false;
            }
            let (v1, v2, v3) = (pt(prev[e]), pt(e), pt(next[e]));
            let mut c = next[next[e]];
            while c != prev[e] {
                if sign[c] != 1 {
                    let v = pt(c);
                    if span_sign_f32(v3, v1, v) != -1 && span_sign_f32(v1, v2, v) != -1 && span_sign_f32(v2, v3, v) != -1 {
                        return false;
                    }
                }
                c = next[c];
            }
            true
        };
        let mut found = None;
        'pass: for accept in [1i8, 0] {
            let mut e = ear_init;
            for _ in 0..count {
                if check(e, accept, &sign, &next, &prev) {
                    found = Some(e);
                    break 'pass;
                }
                e = if reverse { prev[e] } else { next[e] };
            }
        }
        let ear = found.unwrap_or_else(|| {
            // Desperate mode: the first corner that is not concave, else the last one tried.
            let mut e = ear_init;
            for _ in 0..count {
                if sign[e] != -1 {
                    return e;
                }
                e = next[e];
            }
            e
        });
        if sign[ear] != 1 {
            concave -= 1;
        }
        let (p, q) = (prev[ear], next[ear]);
        tris.push([idx[p], idx[ear], idx[q]]);
        next[p] = q;
        prev[q] = p;
        if head == ear {
            head = q;
        }
        count -= 1;
        for x in [p, q] {
            if sign[x] != 1 {
                sign[x] = span_sign_f32(pt(prev[x]), pt(x), pt(next[x]));
                if sign[x] == 1 {
                    concave -= 1;
                }
            }
        }
        ear_init = if reverse { prev[p] } else { next[q] };
        if sign[ear_init] != 1 {
            ear_init = if reverse { prev[ear_init] } else { next[ear_init] };
            reverse = !reverse;
        }
    }
    if count == 3 {
        tris.push([idx[head], idx[next[head]], idx[next[next[head]]]]);
    }
    tris
}

fn cross_tri_f32(v1: V2, v2: V2, v3: V2) -> f32 {
    (v1[0] - v2[0]) * (v2[1] - v3[1]) + (v1[1] - v2[1]) * (v3[0] - v2[0])
}

fn len_f32(a: V2, b: V2) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1]];
    (d[0] * d[0] + d[1] * d[1]).sqrt()
}

/// `BLI_polyfill_beautify_quad_rotate_calc_ex` (lock_degenerate off): negative when the 1-3
/// diagonal beats the current 2-4 one, with the quad's area.
fn quad_rotate_cost_f32(v1: V2, v2: V2, v3: V2, v4: V2) -> (f32, f32) {
    const EPS_ZERO_AREA: f32 = 1e-12;
    let a234 = cross_tri_f32(v2, v3, v4);
    let a241 = cross_tri_f32(v2, v4, v1);
    let a123 = cross_tri_f32(v1, v2, v3);
    let a134 = cross_tri_f32(v1, v3, v4);
    let area = (a234.abs() + a241.abs() + a123.abs() + a134.abs()) / 8.0;
    if (a123 >= 0.0) != (a134 >= 0.0) || a123.abs() <= EPS_ZERO_AREA || a134.abs() <= EPS_ZERO_AREA {
        return (f32::MAX, area);
    }
    if (a234 >= 0.0) != (a241 >= 0.0) || a234.abs() <= EPS_ZERO_AREA || a241.abs() <= EPS_ZERO_AREA {
        return (-f32::MAX, area);
    }
    let (l12, l23, l34, l41) = (len_f32(v1, v2), len_f32(v2, v3), len_f32(v3, v4), len_f32(v4, v1));
    let (l13, l24) = (len_f32(v1, v3), len_f32(v2, v4));
    let fac_24 = a234.abs() / (l23 + l34 + l24) + a241.abs() / (l41 + l12 + l24);
    let fac_13 = a123.abs() / (l12 + l23 + l13) + a134.abs() / (l34 + l41 + l13);
    (fac_24 - fac_13, area)
}

/// Blender's `Heap` (BLI_heap.cc): a binary min-heap; equal values move up past their parent.
struct BlHeap {
    /// Per node: value, tree position, payload.
    nodes: Vec<(f32, usize, usize)>,
    tree: Vec<usize>,
}

impl BlHeap {
    fn swap(&mut self, i: usize, j: usize) {
        self.tree.swap(i, j);
        self.nodes[self.tree[i]].1 = i;
        self.nodes[self.tree[j]].1 = j;
    }
    fn less(&self, i: usize, j: usize) -> bool {
        self.nodes[self.tree[i]].0 < self.nodes[self.tree[j]].0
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
    fn insert(&mut self, value: f32, ptr: usize) -> usize {
        let id = self.nodes.len();
        self.nodes.push((value, self.tree.len(), ptr));
        self.tree.push(id);
        self.up(self.tree.len() - 1);
        id
    }
    fn pop_min(&mut self) -> Option<usize> {
        let &top = self.tree.first()?;
        let ptr = self.nodes[top].2;
        let last = self.tree.len() - 1;
        if last > 0 {
            self.swap(0, last);
            self.tree.pop();
            self.down(0);
        } else {
            self.tree.pop();
        }
        Some(ptr)
    }
    fn remove(&mut self, node: usize) {
        let mut i = self.nodes[node].1;
        while i > 0 {
            let p = (i - 1) >> 1;
            self.swap(p, i);
            i = p;
        }
        self.pop_min();
    }
    fn update(&mut self, node: usize, value: f32, ptr: usize) {
        self.nodes[node].2 = ptr;
        let old = self.nodes[node].0;
        if value < old {
            self.nodes[node].0 = value;
            self.up(self.nodes[node].1);
        } else if value > old {
            self.nodes[node].0 = value;
            self.down(self.nodes[node].1);
        }
    }
}

/// `BLI_polyfill_beautify`: rotate inner diagonals, best first, on half edges in place.
pub(crate) fn polyfill_beautify_f32(co: &[V2], tris: &mut [[usize; 3]]) {
    const NONE: usize = usize::MAX;
    let n = co.len();
    let tris_len = tris.len();
    if n < 4 || tris_len != n - 2 {
        return;
    }
    let coord_last = n - 1;
    // Half edge: vertex, next, radial, base index.
    let mut he: Vec<[usize; 4]> = vec![[NONE; 4]; 3 * tris_len];
    let mut order: Vec<(usize, usize, usize)> = Vec::with_capacity(2 * (tris_len - 1));
    for (i, t) in tris.iter().enumerate() {
        for (j_prev, j_curr) in [(2, 0), (0, 1), (1, 2)] {
            let ep = i * 3 + j_prev;
            he[ep] = [t[j_prev], i * 3 + j_curr, NONE, NONE];
            let (a, b) = (t[j_prev].min(t[j_curr]), t[j_prev].max(t[j_curr]));
            if !(a + 1 == b || (a == 0 && b == coord_last)) {
                order.push((a, b, ep));
            }
        }
    }
    if order.len() != 2 * (tris_len - 1) {
        return;
    }
    order.sort_unstable();
    for (base, pair) in order.chunks_exact(2).enumerate() {
        let (ea, eb) = (pair[0].2, pair[1].2);
        if (pair[0].0, pair[0].1) != (pair[1].0, pair[1].1) {
            return;
        }
        he[ea][2] = eb;
        he[eb][2] = ea;
        he[ea][3] = base;
        he[eb][3] = base;
    }
    let cost = |he: &[[usize; 4]], ea: usize| -> (f32, f32) {
        let eb = he[ea][2];
        let a_other = he[he[ea][1]][1];
        let b_other = he[he[eb][1]][1];
        quad_rotate_cost_f32(co[he[a_other][0]], co[he[ea][0]], co[he[b_other][0]], co[he[eb][0]])
    };
    let mut heap = BlHeap { nodes: Vec::new(), tree: Vec::new() };
    let mut table: Vec<Option<usize>> = vec![None; tris_len - 1];
    for i in 0..he.len() {
        if he[i][2] < i {
            let (c, _) = cost(&he, i);
            if c < 0.0 {
                table[he[i][3]] = Some(heap.insert(c, i));
            }
        }
    }
    while let Some(e) = heap.pop_min() {
        table[he[e][3]] = None;
        // polyedge_rotate
        let e0 = e;
        let e1 = he[e0][1];
        let e2 = he[e1][1];
        let e3 = he[e0][2];
        let e4 = he[e3][1];
        let e5 = he[e4][1];
        he[e0][1] = e2;
        he[e1][1] = e3;
        he[e2][1] = e4;
        he[e3][1] = e5;
        he[e4][1] = e0;
        he[e5][1] = e1;
        he[e0][0] = he[e5][0];
        he[e3][0] = he[e2][0];
        // polyedge_beauty_cost_update
        let a0 = he[e][1];
        let a1 = he[a0][1];
        let r = he[e][2];
        let a2 = he[r][1];
        let a3 = he[a2][1];
        for x in [a0, a1, a2, a3] {
            let base = he[x][3];
            if base == NONE {
                continue;
            }
            let (c, area) = cost(&he, x);
            if c < -1e-6 * area.fmax(1.0) {
                match table[base] {
                    None => table[base] = Some(heap.insert(c, x)),
                    Some(node) => heap.update(node, c, x),
                }
            } else if let Some(node) = table[base].take() {
                heap.remove(node);
            }
        }
    }
    let mut k = 0;
    for i in 0..he.len() {
        if he[i][0] == NONE {
            continue;
        }
        let mut e = i;
        let mut t = [0usize; 3];
        for slot in t.iter_mut() {
            *slot = he[e][0];
            he[e][0] = NONE;
            e = he[e][1];
        }
        if k < tris.len() {
            tris[k] = t;
        }
        k += 1;
    }
}

/// Blender's literal `0.7071f` (not 1/sqrt(2) to the last bit), used where Blender writes it.
#[expect(clippy::approx_constant, reason = "Blender's own rounded literal, kept bit for bit")]
const BL_0_7071: f32 = 0.7071;

/// `PackIsland`.
struct Island {
    tri: Vec<V2>,
    cons: Constraint,
    pivot: V2,
    half: V2,
    pre_rotate: f32,
    angle: f32,
    pre_translate: V2,
}

impl Island {
    /// `add_triangle`: clockwise.
    fn add_triangle(&mut self, a: V2, b: V2, c: V2) {
        if dist_signed_sq_to_edge(a, b, c) < 0.0 {
            self.tri.extend([a, b, c]);
        } else {
            self.tri.extend([a, c, b]);
        }
    }
    /// `add_polygon`: `BLI_polyfill_calc` then `BLI_polyfill_beautify`, as Blender splits
    /// each UV face (and the convex hull) into the triangles the occupancy search traces.
    fn add_polygon(&mut self, uvs: &[V2]) {
        match uvs.len() {
            0..=2 => {}
            3 => self.add_triangle(uvs[0], uvs[1], uvs[2]),
            _ => {
                let mut tris = polyfill_f32(uvs);
                polyfill_beautify_f32(uvs, &mut tris);
                for t in tris {
                    self.add_triangle(uvs[t[0]], uvs[t[1]], uvs[t[2]]);
                }
            }
        }
    }
    fn can_rotate_with(&self, m: Rot) -> bool {
        !matches!(m, Rot::None | Rot::AxisAlignedX | Rot::AxisAlignedY) && !self.cons.no_rotate
    }
    fn can_rotate_before_pack(&self, p: &Params) -> bool {
        let m = if matches!(p.rotate_method, Rot::AxisAlignedX | Rot::AxisAlignedY) { Rot::AxisAligned } else { p.rotate_method };
        self.can_rotate_with(m)
    }
    fn can_rotate(&self, p: &Params) -> bool {
        self.can_rotate_with(p.rotate_method)
    }
    fn can_scale(&self, p: &Params) -> bool {
        p.scale_to_fit && !self.cons.no_scale
    }
    fn can_translate(&self) -> bool {
        !self.cons.locked
    }
    /// `build_transformation` (aspect 1): clockwise by `angle`, times `scale`.
    fn transform(scale: f32, angle: f64) -> M2 {
        let (c, s) = (angle.fcos(), angle.fsin());
        let sc = f64::from(scale);
        [[(c * sc) as f32, (-s * sc) as f32], [(s * sc) as f32, (c * sc) as f32]]
    }
    /// `build_inverse_transformation` (aspect 1).
    fn inverse_transform(scale: f32, angle: f64) -> M2 {
        let (c, s) = (angle.fcos(), angle.fsin());
        let sc = f64::from(scale);
        [[(c / sc) as f32, (s / sc) as f32], [(-s / sc) as f32, (c / sc) as f32]]
    }
    /// `calculate_pre_rotation_`.
    fn pre_rotation(&mut self, p: &Params) {
        self.pre_rotate = 0.0;
        if p.rotate_method == Rot::Cardinal || !self.can_rotate_before_pack(p) {
            return;
        }
        let mut coords = self.tri.clone();
        let mut angle = -box_fit_2d(&coords);
        // angle_to_mat2(matrix, -angle)
        let (c, s) = ((-angle).fcos(), (-angle).fsin());
        let m: M2 = [[c, s], [-s, c]];
        let mut b = Rect::minmax_init();
        for q in coords.iter_mut() {
            *q = mul_m2(&m, *q);
            b.do_minmax(*q);
        }
        let diag = [b.size_x(), b.size_y()];
        match p.rotate_method {
            Rot::AxisAlignedX => {
                if diag[0] < diag[1] {
                    angle += deg2radf(90.0);
                }
                self.pre_rotate = angle_wrap(angle);
            }
            Rot::AxisAlignedY => {
                if diag[0] > diag[1] {
                    angle += deg2radf(90.0);
                }
                self.pre_rotate = angle_wrap(angle);
            }
            _ => {
                if diag[1] < diag[0] {
                    angle += deg2radf(90.0);
                }
                self.pre_rotate = plusminus_90_angle(angle);
            }
        }
        if self.pre_rotate == 0.0 {
            return;
        }
        let m = Self::transform(1.0, f64::from(self.pre_rotate));
        for q in self.tri.iter_mut() {
            *q = mul_m2(&m, *q);
        }
    }
    /// `finalize_geometry_`.
    fn finalize(&mut self, p: &Params) {
        self.pre_rotation(p);
        if p.shape == PackShape::Convex && self.tri.len() > 3 {
            let hull = convex_hull_2d(&self.tri);
            if hull.len() >= 3 {
                let pts: Vec<V2> = hull.iter().map(|&i| self.tri[i]).collect();
                self.tri.clear();
                self.add_polygon(&pts);
            }
        }
        self.calculate_pivot();
    }
    /// `calculate_pivot_`: the centre of the bounding box.
    fn calculate_pivot(&mut self) {
        let mut b = Rect::minmax_init();
        for &q in &self.tri {
            b.do_minmax(q);
        }
        self.pivot = [(b.xmin + b.xmax) * 0.5, (b.ymin + b.ymax) * 0.5];
        self.half = [(b.xmax - b.xmin) * 0.5, (b.ymax - b.ymin) * 0.5];
    }
    /// `place_`.
    fn place(&mut self, scale: f32, phi: Phi) {
        self.angle = phi.rot + self.pre_rotate;
        let mi = Self::inverse_transform(scale, f64::from(phi.rot));
        self.pre_translate = sub2(mul_m2(&mi, phi.t), self.pivot);
        if self.pre_rotate != 0.0 {
            let mi = Self::inverse_transform(1.0, f64::from(self.pre_rotate));
            self.pre_translate = mul_m2(&mi, self.pre_translate);
        }
    }
    /// `get_diagonal_support`.
    fn diagonal_support(&self, scale: f32, rotation: f32, margin: f32) -> V2 {
        if rotation == deg2radf(-180.0) || rotation == 0.0 || rotation == deg2radf(180.0) {
            return [self.half[0] * scale + margin, self.half[1] * scale + margin];
        }
        if rotation == deg2radf(-90.0) || rotation == deg2radf(90.0) || rotation == deg2radf(270.0) {
            return [self.half[1] * scale + margin, self.half[0] * scale + margin];
        }
        let m = Self::transform(scale, f64::from(rotation));
        let d = mul_m2(&m, self.half);
        let (sx, sy) = (d[0].abs(), d[1].abs());
        [sx + sy * BL_0_7071 + margin, sx * BL_0_7071 + sy + margin]
    }
}

/// `angle_wrap`: into `[-90, 90]` degrees.
fn angle_wrap(a: f32) -> f32 {
    use std::f64::consts::{FRAC_PI_2, PI};
    let q = ((f64::from(a) + FRAC_PI_2) / PI) as f32;
    (f64::from(a) - f64::from(q.floor()) * PI) as f32
}

/// `angle_match`.
fn angle_match(a: f32, target: f32) -> f32 {
    if (a - target).abs() < deg2radf(0.1) {
        target
    } else {
        a
    }
}

/// `plusminus_90_angle`.
fn plusminus_90_angle(a: f32) -> f32 {
    let a = angle_wrap(a);
    let a = angle_match(a, deg2radf(-90.0));
    let a = angle_match(a, deg2radf(0.0));
    angle_match(a, deg2radf(90.0))
}

/// `UVAABBIsland`.
#[derive(Clone, Copy, Debug)]
struct Aabb {
    diag: V2,
    index: usize,
}

// ---------------------------------------------------------------------------------------------
// Alpaca packers
// ---------------------------------------------------------------------------------------------

/// `pack_islands_alpaca_turbo`.
fn alpaca_turbo(exclude_index: usize, exclude: &Rect, aabbs: &[Aabb], aspect: f32, phis: &mut [Phi]) -> Rect {
    let mut next_u1 = exclude.xmax;
    let mut next_v1 = exclude.ymax;
    let mut zigzag = next_u1 < next_v1 * aspect;
    let mut u0 = if zigzag { next_u1 } else { 0.0 };
    let mut v0 = if zigzag { 0.0 } else { next_v1 };
    for a in aabbs.iter().skip(exclude_index) {
        let (du, dv) = (a.diag[0], a.diag[1]);
        let restart = if zigzag { next_v1 < v0 + dv } else { next_u1 < u0 + du };
        if restart {
            zigzag = next_u1 < next_v1 * aspect;
            u0 = if zigzag { next_u1 } else { 0.0 };
            v0 = if zigzag { 0.0 } else { next_v1 };
        }
        phis[a.index] = Phi { t: [u0 + du * 0.5, v0 + dv * 0.5], rot: 0.0 };
        if zigzag {
            v0 += dv;
            next_u1 = next_u1.fmax(u0 + du);
            next_v1 = next_v1.fmax(v0);
        } else {
            u0 += du;
            next_v1 = next_v1.fmax(v0 + dv);
            next_u1 = next_u1.fmax(u0);
        }
    }
    Rect::new(0.0, next_u1, 0.0, next_v1)
}

/// `update_hole_rotate`.
fn update_hole_rotate(hole: &mut V2, hole_diag: &mut V2, hole_rotate: &mut bool, u0: f32, v0: f32, u1: f32, v1: f32) {
    let hole_area = hole_diag[0] * hole_diag[1];
    let quad_area = (u1 - u0) * (v1 - v0);
    if quad_area <= hole_area {
        return;
    }
    *hole = [u0, v0];
    *hole_diag = [u1 - u0, v1 - v0];
    if hole_diag[1] < hole_diag[0] {
        hole_diag.swap(0, 1);
        *hole_rotate = true;
    } else {
        *hole_rotate = false;
    }
}

/// `pack_islands_alpaca_rotate` (island aspect 1).
fn alpaca_rotate(exclude_index: usize, exclude: &Rect, aabbs: &[Aabb], aspect: f32, phis: &mut [Phi]) -> Rect {
    let mut next_u1 = exclude.xmax;
    let mut next_v1 = exclude.ymax;
    let mut zigzag = next_u1 / aspect < next_v1;
    let mut hole: V2 = [0.0, 0.0];
    let mut hole_diag: V2 = [0.0, 0.0];
    let mut hole_rotate = false;
    let mut u0 = if zigzag { next_u1 } else { 0.0 };
    let mut v0 = if zigzag { 0.0 } else { next_v1 };
    let quarter = deg2radf(90.0);
    for a in aabbs.iter().skip(exclude_index) {
        let uvdiag_x = a.diag[0];
        let min_dsm = uvdiag_x.fmin(a.diag[1]);
        let max_dsm = uvdiag_x.fmax(a.diag[1]);
        if min_dsm < hole_diag[0] && max_dsm < hole_diag[1] {
            phis[a.index] = if hole_rotate == (min_dsm == a.diag[0]) {
                Phi { t: [hole[0] + a.diag[1] * 0.5, hole[1] + a.diag[0] * 0.5], rot: quarter }
            } else {
                Phi { t: [hole[0] + a.diag[0] * 0.5, hole[1] + a.diag[1] * 0.5], rot: 0.0 }
            };
            let p0 = hole[0];
            let p1 = hole[1];
            let p2 = hole[0] + if hole_rotate { max_dsm } else { min_dsm };
            let p3 = hole[1] + if hole_rotate { min_dsm } else { max_dsm };
            let p4 = hole[0] + if hole_rotate { hole_diag[1] } else { hole_diag[0] };
            let p5 = hole[1] + if hole_rotate { hole_diag[0] } else { hole_diag[1] };
            hole_diag[0] = 0.0;
            update_hole_rotate(&mut hole, &mut hole_diag, &mut hole_rotate, p0, p3, p4, p5);
            update_hole_rotate(&mut hole, &mut hole_diag, &mut hole_rotate, p2, p1, p4, p5);
            continue;
        }
        let restart = if zigzag { next_v1 < v0 + min_dsm } else { next_u1 < u0 + min_dsm };
        if restart {
            update_hole_rotate(&mut hole, &mut hole_diag, &mut hole_rotate, u0, v0, next_u1, next_v1);
            zigzag = next_u1 / aspect < next_v1;
            u0 = if zigzag { next_u1 } else { 0.0 };
            v0 = if zigzag { 0.0 } else { next_v1 };
        }
        phis[a.index] = if zigzag == (min_dsm == uvdiag_x) {
            Phi { t: [u0 + a.diag[1] * 0.5, v0 + a.diag[0] * 0.5], rot: quarter }
        } else {
            Phi { t: [u0 + a.diag[0] * 0.5, v0 + a.diag[1] * 0.5], rot: 0.0 }
        };
        if zigzag {
            v0 += min_dsm;
            next_u1 = next_u1.fmax(u0 + max_dsm);
            next_v1 = next_v1.fmax(v0);
        } else {
            u0 += min_dsm;
            next_v1 = next_v1.fmax(v0 + max_dsm);
            next_u1 = next_u1.fmax(u0);
        }
    }
    Rect::new(0.0, next_u1, 0.0, next_v1)
}

/// `pack_islands_fast`.
fn pack_fast(exclude_index: usize, exclude: &Rect, aabbs: &[Aabb], rotate: bool, aspect: f32, phis: &mut [Phi]) -> Rect {
    if rotate {
        alpaca_rotate(exclude_index, exclude, aabbs, aspect, phis)
    } else {
        alpaca_turbo(exclude_index, exclude, aabbs, aspect, phis)
    }
}

// ---------------------------------------------------------------------------------------------
// Optimal square packings
// ---------------------------------------------------------------------------------------------

/// `pack_gobel` (Frits Göbel, 1979).
fn pack_gobel(aabbs: &[Aabb], scale: f32, m: usize, phis: &mut [Phi]) {
    let half_sqrt = 0.5f32.sqrt();
    for (i, a) in aabbs.iter().enumerate() {
        let phi = &mut phis[a.index];
        phi.rot = 0.0;
        if i == 0 {
            phi.t = [0.5 * scale, 0.5 * scale];
            continue;
        }
        let xx = (i - 1) % m;
        let yy = (i - 1) / m;
        phi.t = [(xx as f32 + 0.5) * scale, (yy as f32 + 0.5) * scale];
        if xx >= yy {
            phi.t[0] += (1.0 + half_sqrt) * scale;
        } else {
            phi.t[1] += half_sqrt * scale;
        }
        if i == m * (m + 1) + 1 {
            phi.t[0] += (m as f32 + half_sqrt) * scale;
            phi.t[1] -= scale;
        } else if i > m * (m + 1) + 1 {
            phi.rot = deg2radf(45.0);
            phi.t[0] = (((i - m * (m + 1)) as f32 - 1.5) * phi.rot.fcos() + 1.0) * scale;
            phi.t[1] = phi.t[0];
        }
    }
}

/// `pack_islands_optimal_pack_table`.
#[expect(clippy::too_many_arguments, reason = "Blender's pack_islands_optimal_pack_table signature")]
fn optimal_table(table_count: usize, max_extent: f32, optimal: &[f32], count: usize, large_uv: f32, aabbs: &[Aabb], p: &Params, phis: &mut [Phi], r_extent: &mut Rect) -> bool {
    if table_count < count {
        return false;
    }
    let extent = Rect::new(0.0, large_uv * max_extent, 0.0, large_uv * max_extent);
    if is_larger(&extent, r_extent, p) {
        return false;
    }
    *r_extent = extent;
    for (i, a) in aabbs.iter().enumerate().take(count) {
        phis[a.index] = Phi { t: [optimal[i * 3] * large_uv, optimal[i * 3 + 1] * large_uv], rot: optimal[i * 3 + 2] };
    }
    true
}

#[expect(clippy::excessive_precision, reason = "Blender's square packing tables, digit for digit")]
const OPT_11: [f32; 33] = [
    2.6238700165660708840676, 2.4365065643739085565755, 0.70130710554829878145, 1.9596047386700836678841, 1.6885655318806973568257, 0.70130710554829878145, 1.9364970731945949644626, 3.1724566890997589752033, 0.70130710554829878145, 1.2722458068219282267819, 2.4245322476118422727609, 0.70130710554829878145,
    3.1724918301381124230431, 1.536261617698265524723, 0.70130710554829878145, 3.3770999999999999907629, 3.3770999999999999907629, 0.0, 0.5, 1.5, 0.0, 2.5325444557069398676674, 0.5, 0.0, 0.5, 3.3770999999999999907629, 0.0, 1.5, 0.5, 0.0, 0.5, 0.5, 0.0,
];

#[expect(clippy::excessive_precision, reason = "Blender's square packing tables, digit for digit")]
const OPT_18: [f32; 54] = [
    2.4700161985907582717914, 2.4335783708246112588824, 0.42403103949074028022892, 1.3528594569415370862941, 2.3892972847076845432923, 0.42403103949074028022892, 2.0585783708246108147932, 1.5221405430584633577951, 0.42403103949074028022892, 1.7642972847076845432923, 3.3007351124738324443797, 0.42403103949074028022892,
    3.3228756555322949139963, 1.5, 0.0, 3.3228756555322949139963, 3.3228756555322949139963, 0.0, 0.5, 1.5, 0.0, 2.3228756555322949139963, 4.3228756555322949139963, 0.0, 0.5, 3.3228756555322949139963, 0.0, 1.5, 0.5, 0.0, 3.3228756555322949139963, 0.5, 0.0, 3.3228756555322949139963,
    4.3228756555322949139963, 0.0, 4.3228756555322949139963, 1.5, 0.0, 4.3228756555322949139963, 3.3228756555322949139963, 0.0, 0.5, 0.5, 0.0, 0.5, 4.3228756555322949139963, 0.0, 4.3228756555322949139963, 0.5, 0.0, 4.3228756555322949139963, 4.3228756555322949139963, 0.0,
];

#[expect(clippy::excessive_precision, clippy::approx_constant, reason = "Blender's square packing tables, digit for digit")]
const OPT_19: [f32; 57] = [
    2.1785113019775792508881, 1.9428090415820631342569, 0.78539816339744827899949, 1.4714045207910317891731, 2.6499158227686105959719, 0.78539816339744827899949, 2.9428090415820640224354, 2.7071067811865479058042, 0.78539816339744827899949, 2.2357022603955165607204, 3.4142135623730953675192, 0.78539816339744827899949,
    1.4428090415820635783462, 1.2642977396044836613243, 0.78539816339744827899949, 3.3856180831641271566923, 1.5, 0.0, 0.73570226039551600560884, 1.9714045207910311230393, 0.78539816339744827899949, 3.6213203435596432733234, 3.4428090415820635783462, 0.78539816339744827899949, 2.9142135623730958116084,
    4.1499158227686105959719, 0.78539816339744827899949, 2.3856180831641271566923, 0.5, 0.0, 0.5, 3.3856180831641271566923, 0.0, 1.5, 4.3856180831641271566923, 0.0, 4.3856180831641271566923, 2.5, 0.0, 3.3856180831641271566923, 0.5, 0.0, 4.3856180831641271566923, 1.5, 0.0, 0.5, 0.5, 0.0, 0.5,
    4.3856180831641271566923, 0.0, 4.3856180831641271566923, 0.5, 0.0, 4.3856180831641271566923, 4.3856180831641271566923, 0.0,
];

#[expect(clippy::excessive_precision, clippy::approx_constant, reason = "Blender's square packing tables, digit for digit")]
const OPT_26: [f32; 78] = [
    2.3106601717798209705279, 2.8106601717798214146171, 0.78539816339744827899949, 1.6035533905932735088129, 2.1035533905932739529021, 0.78539816339744827899949, 3.0177669529663684322429, 2.1035533905932739529021, 0.78539816339744827899949, 2.3106601717798209705279, 1.3964466094067264911871, 0.78539816339744827899949,
    1.6035533905932735088129, 3.5177669529663688763321, 0.78539816339744827899949, 0.89644660940672593607559, 2.8106601717798214146171, 0.78539816339744827899949, 3.0177669529663684322429, 3.5177669529663688763321, 0.78539816339744827899949, 3.7248737341529158939579, 2.8106601717798214146171, 0.78539816339744827899949,
    2.3106601717798209705279, 4.2248737341529167821363, 0.78539816339744827899949, 0.5, 1.5, 0.0, 1.5, 0.5, 0.0, 3.1213203435596419410558, 0.5, 0.0, 4.1213203435596419410558, 1.5, 0.0, 0.5, 4.1213203435596419410558, 0.0, 0.5, 0.5, 0.0, 4.1213203435596419410558, 4.1213203435596419410558, 0.0, 4.1213203435596419410558, 0.5, 0.0,
    1.5, 5.1213203435596419410558, 0.0, 3.1213203435596419410558, 5.1213203435596419410558, 0.0, 5.1213203435596419410558, 2.5, 0.0, 5.1213203435596419410558, 1.5, 0.0, 0.5, 5.1213203435596419410558, 0.0, 4.1213203435596419410558, 5.1213203435596419410558, 0.0, 5.1213203435596419410558, 4.1213203435596419410558, 0.0,
    5.1213203435596419410558, 0.5, 0.0, 5.1213203435596419410558, 5.1213203435596419410558, 0.0,
];

/// `pack_islands_optimal_pack`: known optimal packings of equal squares.
#[expect(clippy::excessive_precision, reason = "Blender's square packing extents, digit for digit")]
fn optimal_pack(aabbs: &[Aabb], p: &Params, phis: &mut [Phi], r_extent: &mut Rect) {
    if p.shape == PackShape::Aabb || p.target_aspect_y != 1.0 || p.rotate_method != Rot::Any {
        return;
    }
    let large_uv = aabbs.iter().fold(0.0f32, |m, a| m.fmax(a.diag[0]).fmax(a.diag[1]));
    let mut count = aabbs.len();
    optimal_table(11, 3.8770999999999999907629, &OPT_11, count, large_uv, aabbs, p, phis, r_extent);
    optimal_table(18, 4.8228756555322949139963, &OPT_18, count, large_uv, aabbs, p, phis, r_extent);
    optimal_table(19, 4.8856180831641271566923, &OPT_19, count, large_uv, aabbs, p, phis, r_extent);
    optimal_table(26, 5.6213203435596419410558, &OPT_26, count, large_uv, aabbs, p, phis, r_extent);
    count = match count {
        37 => 38,
        50 | 51 => 52,
        65 | 66 => 67,
        c => c,
    };
    for a in 1..20usize {
        let n = a * a + a + 3 + ((a - 1) as f32 * 2.0f32.sqrt()).floor() as usize;
        if count == n {
            let max_uv_gobel = large_uv * (a as f32 + 1.0 + 0.5f32.sqrt());
            let extent = Rect::new(0.0, max_uv_gobel, 0.0, max_uv_gobel);
            if is_larger(r_extent, &extent, p) {
                *r_extent = extent;
                pack_gobel(aabbs, large_uv, a, phis);
            }
            return;
        }
    }
}

/// `pack_island_box_pack_2d`: `BLI_box_pack_2d` in the given order.
fn box_pack(aabbs: &[Aabb], p: &Params, phis: &mut [Phi], r_extent: &mut Rect) {
    let sizes: Vec<(f32, f32)> = aabbs.iter().map(|a| (a.diag[0] / p.target_aspect_y, a.diag[1])).collect();
    let (pos, max_u, max_v) = box_pack_2d(&sizes, false);
    let extent = Rect::new(0.0, max_u * p.target_aspect_y, 0.0, max_v);
    if is_larger(r_extent, &extent, p) {
        *r_extent = extent;
        for (k, a) in aabbs.iter().enumerate() {
            phis[a.index] = Phi { t: [(pos[k].0 + sizes[k].0 * 0.5) * p.target_aspect_y, pos[k].1 + sizes[k].1 * 0.5], rot: 0.0 };
        }
    }
}

// ---------------------------------------------------------------------------------------------
// xatlas packer
// ---------------------------------------------------------------------------------------------

const BITMAP_RADIX: usize = 800;
const TERMINAL: f32 = 1_048_576.0;

/// `Occupancy`: a bitmap of signed distances to the placed islands.
struct Occupancy {
    scale_recip: f32,
    bitmap: Vec<f32>,
    witness: V2,
    witness_distance: f32,
    triangle_hint: usize,
}

impl Occupancy {
    fn new(initial_scale: f32) -> Self {
        let mut o = Self { scale_recip: 1.0, bitmap: vec![TERMINAL; BITMAP_RADIX * BITMAP_RADIX], witness: [-1.0, -1.0], witness_distance: 0.0, triangle_hint: 0 };
        o.increase_scale();
        o.scale_recip = BITMAP_RADIX as f32 / initial_scale;
        o
    }
    fn increase_scale(&mut self) {
        self.scale_recip *= 0.5;
        self.clear();
    }
    fn clear(&mut self) {
        self.bitmap.fill(TERMINAL);
        self.witness = [-1.0, -1.0];
        self.witness_distance = 0.0;
        self.triangle_hint = 0;
    }
    /// `trace_triangle`: write the triangle's distances, or query: `>= 0` occupied, `-1` free.
    fn trace_triangle(&mut self, uv0: V2, uv1: V2, uv2: V2, margin: f32, write: bool) -> f32 {
        let x0 = uv0[0].fmin(uv1[0]).fmin(uv2[0]);
        let y0 = uv0[1].fmin(uv1[1]).fmin(uv2[1]);
        let x1 = uv0[0].fmax(uv1[0]).fmax(uv2[0]);
        let y1 = uv0[1].fmax(uv1[1]).fmax(uv2[1]);
        let spread = if write { margin * 2.0 } else { 0.0 };
        let r = self.scale_recip;
        let radix = BITMAP_RADIX as i32;
        let ix0 = (((x0 - spread) * r).floor() as i32).max(0);
        let iy0 = (((y0 - spread) * r).floor() as i32).max(0);
        let ix1 = (((x1 + spread) * r + 2.0).floor() as i32).min(radix);
        let iy1 = (((y1 + spread) * r + 2.0).floor() as i32).min(radix);
        let s0 = [uv0[0] * r, uv0[1] * r];
        let s1 = [uv1[0] * r, uv1[1] * r];
        let s2 = [uv2[0] * r, uv2[1] * r];
        let epsilon = BL_0_7071.fmax(2.0 * margin * r);
        if !write {
            let (wx, wy) = (self.witness[0], self.witness[1]);
            if ix0 as f32 <= wx && wx < ix1 as f32 && iy0 as f32 <= wy && wy < iy1 as f32 {
                let distance = signed_distance_fat_triangle(self.witness, s0, s1, s2);
                let extent = epsilon - distance - self.witness_distance;
                if extent > -0.1 {
                    return extent.fmax(0.0);
                }
            }
        }
        for y in (iy0..iy1).rev() {
            for x in (ix0..ix1).rev() {
                let idx = y as usize * BITMAP_RADIX + x as usize;
                let hot = self.bitmap[idx];
                if !write && hot > epsilon {
                    continue;
                }
                let probe = [x as f32, y as f32];
                let distance = signed_distance_fat_triangle(probe, s0, s1, s2);
                if write {
                    self.bitmap[idx] = distance.fmin(hot);
                    continue;
                }
                let extent = epsilon - distance - hot;
                if extent > 0.0 {
                    self.witness = probe;
                    self.witness_distance = hot;
                    return extent;
                }
            }
        }
        -1.0
    }
    /// `trace_island`.
    fn trace_island(&mut self, island: &Island, phi: Phi, scale: f32, margin: f32, write: bool) -> f32 {
        let support = island.diagonal_support(scale, phi.rot, margin);
        if !write && (phi.t[0] < support[0] || phi.t[1] < support[1]) {
            return TERMINAL;
        }
        let m = Island::transform(scale, f64::from(phi.rot));
        let delta = sub2(phi.t, mul_m2(&m, island.pivot));
        let n = island.tri.len();
        let mut i = 0;
        while i < n {
            let j = (i + self.triangle_hint) % n;
            let a = add2(mul_m2(&m, island.tri[j]), delta);
            let b = add2(mul_m2(&m, island.tri[j + 1]), delta);
            let c = add2(mul_m2(&m, island.tri[j + 2]), delta);
            let extent = self.trace_triangle(a, b, c, margin, write);
            if !write && extent >= 0.0 {
                self.triangle_hint = j;
                return extent;
            }
            i += 3;
        }
        -1.0
    }
}

/// `signed_distance_fat_triangle`.
fn signed_distance_fat_triangle(probe: V2, uv0: V2, uv1: V2, uv2: V2) -> f32 {
    let d01 = dist_signed_sq_to_edge(probe, uv0, uv1);
    let d12 = dist_signed_sq_to_edge(probe, uv1, uv2);
    let d20 = dist_signed_sq_to_edge(probe, uv2, uv0);
    let mut r = d01.fmax(d12).fmax(d20);
    if r < 0.0 {
        return -(-r).sqrt();
    }
    r = r.fmin(len_sq2(sub2(probe, uv0)));
    r = r.fmin(len_sq2(sub2(probe, uv1)));
    r = r.fmin(len_sq2(sub2(probe, uv2)));
    r.sqrt()
}

/// `find_best_fit_for_island`.
fn find_best_fit(island: &Island, scan_line: i32, occ: &mut Occupancy, scale: f32, quarter_turns: i32, margin: f32, aspect: f32) -> Phi {
    let bitmap_scale = 1.0 / occ.scale_recip;
    let sqrt_aspect = aspect.sqrt();
    let scan_line_x = (scan_line as f32 * sqrt_aspect) as i32;
    let scan_line_y = (scan_line as f32 / sqrt_aspect) as i32;
    let mut phi = Phi { t: [-1.0, -1.0], rot: deg2radf((quarter_turns * 90) as f32) };
    let support = island.diagonal_support(scale, phi.rot, 0.0);
    let mut t = ((2.0 * support[0] + margin) * occ.scale_recip).ceil() as i32;
    while t < scan_line_x {
        phi.t = sub2([t as f32 * bitmap_scale, scan_line_y as f32 * bitmap_scale], support);
        let extent = occ.trace_island(island, phi, scale, margin, false);
        if extent < 0.0 {
            return phi;
        }
        t += 1.max(extent as i32);
    }
    t = ((2.0 * support[1] + margin) * occ.scale_recip).ceil() as i32;
    while t <= scan_line_y {
        phi.t = sub2([scan_line_x as f32 * bitmap_scale, t as f32 * bitmap_scale], support);
        let extent = occ.trace_island(island, phi, scale, margin, false);
        if extent < 0.0 {
            return phi;
        }
        t += 1.max(extent as i32);
    }
    Phi::default()
}

/// `guess_initial_scale`.
fn guess_initial_scale(islands: &[Island], scale: f32, margin: f32) -> f32 {
    let mut sum = 1e-40f32;
    for isl in islands {
        sum += isl.half[0] * 2.0 * scale + 2.0 * margin;
        sum += isl.half[1] * 2.0 * scale + 2.0 * margin;
    }
    sum.sqrt() / 6.0
}

/// `UVMinimumEnclosingSquareFinder`.
struct SquareFinder<'a> {
    margin: f32,
    params: &'a Params,
    best_quad: f32,
    best_angle: f32,
    best_bounds: Rect,
    points: Vec<V2>,
    indices: Vec<usize>,
}

impl SquareFinder<'_> {
    fn update(&mut self, angle: f64) -> f32 {
        let dir = [angle.fcos() as f32, angle.fsin() as f32];
        let mut b = Rect::minmax_init();
        for &i in &self.indices {
            let p = self.points[i];
            b.do_minmax([p[0] * dir[0] + p[1] * dir[1], -p[0] * dir[1] + p[1] * dir[0]]);
        }
        b.xmin -= self.margin;
        b.ymin -= self.margin;
        b.xmax += self.margin;
        b.ymax += self.margin;
        let quad = aspect_extent(&b, self.params);
        if self.best_quad > quad {
            self.best_quad = quad;
            self.best_angle = angle as f32;
            self.best_bounds = b;
        }
        quad
    }
    fn update_recursive(&mut self, angle0: f32, quad0: f32, angle1: f32, quad1: f32) {
        let angle_mid = (angle0 + angle1) * 0.5;
        let quad_mid = self.update(f64::from(angle_mid));
        let sep = angle1 - angle0;
        if sep < deg2radf(0.002) {
            return;
        }
        let search = deg2radf(10.0) < sep;
        if search || quad0 <= quad1 {
            self.update_recursive(angle0, quad0, angle_mid, quad_mid);
        }
        if search || quad1 <= quad0 {
            self.update_recursive(angle_mid, quad_mid, angle1, quad1);
        }
    }
}

/// `rotate_inside_square`.
fn rotate_inside_square(idx: &[Aabb], islands: &[Island], p: &Params, scale: f32, margin: f32, phis: &mut [Phi], r_extent: &mut Rect) -> bool {
    if idx.is_empty() || p.rotate_method != Rot::Any {
        return false;
    }
    if p.shape == PackShape::Aabb && idx.len() > 1 {
        return false;
    }
    let mut f = SquareFinder { margin, params: p, best_quad: aspect_extent(r_extent, p) * 0.999, best_angle: 0.0, best_bounds: Rect::new(0.0, 0.0, 0.0, 0.0), points: Vec::new(), indices: Vec::new() };
    for a in idx {
        let isl = &islands[a.index];
        let s = if isl.can_scale(p) { scale } else { 1.0 };
        let m = Island::transform(s, f64::from(phis[a.index].rot));
        let delta = sub2(phis[a.index].t, mul_m2(&m, isl.pivot));
        for &q in &isl.tri {
            f.points.push(add2(mul_m2(&m, q), delta));
        }
    }
    f.indices = convex_hull_2d(&f.points);
    let q180 = f.update(f64::from(deg2radf(-180.0)));
    f.update_recursive(deg2radf(-180.0), q180, deg2radf(180.0), q180);
    if f.best_angle == 0.0 {
        return false;
    }
    let m = Island::transform(1.0, f64::from(f.best_angle));
    for a in idx {
        let phi = &mut phis[a.index];
        phi.rot += f.best_angle;
        phi.t = mul_m2(&m, phi.t);
        phi.t[0] -= f.best_bounds.xmin;
        phi.t[1] -= f.best_bounds.ymin;
    }
    *r_extent = Rect::new(0.0, f.best_bounds.size_x(), 0.0, f.best_bounds.size_y());
    true
}

/// `pack_island_xatlas`: returns how many islands it packed (0: no improvement).
fn pack_xatlas(idx: &[Aabb], islands: &[Island], scale: f32, margin: f32, p: &Params, r_phis: &mut [Phi], r_extent: &mut Rect) -> usize {
    if p.shape == PackShape::Aabb {
        return 0;
    }
    let mut phis = vec![Phi::default(); r_phis.len()];
    let mut occ = Occupancy::new(guess_initial_scale(islands, scale, margin));
    let mut extent = Rect::new(0.0, 0.0, 0.0, 0.0);
    let square_milestone = ((idx.len() as f64).sqrt() / 4.0 + 2.0) as usize;
    let mut scan_line: i32 = 0;
    let mut traced = 0usize;
    let mut i = 0usize;
    let mut placed_can_rotate = true;
    let scan_limit = BITMAP_RADIX as f32 * p.target_aspect_y.fmin(1.0 / p.target_aspect_y).sqrt();
    while i < idx.len() {
        while traced < i {
            let k = idx[traced].index;
            let isl = &islands[k];
            let s = if isl.can_scale(p) { scale } else { 1.0 };
            occ.trace_island(isl, phis[k], s, margin, true);
            traced += 1;
        }
        let k = idx[i].index;
        let isl = &islands[k];
        if !isl.can_translate() {
            phis[k] = Phi { t: isl.pivot, rot: 0.0 };
            i += 1;
            placed_can_rotate = false;
            continue;
        }
        let s = if isl.can_scale(p) { scale } else { 1.0 };
        let mut max_turns = 1;
        if isl.can_rotate(p) {
            if i != 0 && i < 50 {
                max_turns = 4;
            }
        } else {
            placed_can_rotate = false;
        }
        let mut phi = Phi::default();
        for turns in 0..max_turns {
            phi = find_best_fit(isl, scan_line, &mut occ, s, turns, margin, p.target_aspect_y);
            if phi.is_valid() {
                break;
            }
        }
        if !phi.is_valid() {
            scan_line += if i < 10 { 1 } else { 2 };
            if (scan_line as f32) < scan_limit {
                continue;
            }
            scan_line = 0;
            occ.increase_scale();
            traced = 0;
            continue;
        }
        phis[k] = phi;
        i += 1;
        if i == square_milestone && placed_can_rotate && rotate_inside_square(&idx[..i], islands, p, scale, margin, &mut phis, &mut extent) {
            scan_line = 0;
            traced = 0;
            occ.clear();
            continue;
        }
        let top_right = add2(isl.diagonal_support(s, phi.rot, margin), phi.t);
        extent.xmax = top_right[0].fmax(extent.xmax);
        extent.ymax = top_right[1].fmax(extent.ymax);
        if !is_larger(r_extent, &extent, p) && i >= square_milestone {
            return 0;
        }
        if i < 128 || (i & 31) == 16 {
            scan_line = 0;
        } else {
            scan_line = (scan_line - 25).max(0);
        }
    }
    if !is_larger(r_extent, &extent, p) {
        return 0;
    }
    *r_extent = extent;
    for a in &idx[..i] {
        r_phis[a.index] = phis[a.index];
    }
    i
}

// ---------------------------------------------------------------------------------------------
// pack_islands
// ---------------------------------------------------------------------------------------------

/// A stable merge sort on a "less than" test (`std::stable_sort`; the test need not be a total
/// order, so `slice::sort_by` is not used).
fn stable_sort<T: Copy>(v: &mut [T], less: &dyn Fn(&T, &T) -> bool) {
    let n = v.len();
    if n < 2 {
        return;
    }
    let mid = n / 2;
    stable_sort(&mut v[..mid], less);
    stable_sort(&mut v[mid..], less);
    let mut out = Vec::with_capacity(n);
    let (mut i, mut j) = (0, mid);
    while i < mid && j < n {
        if less(&v[j], &v[i]) {
            out.push(v[j]);
            j += 1;
        } else {
            out.push(v[i]);
            i += 1;
        }
    }
    out.extend_from_slice(&v[i..mid]);
    out.extend_from_slice(&v[j..]);
    v.copy_from_slice(&out);
}

/// `pack_islands_scale_margin`: the size of the square covering the layout.
fn pack_scale_margin(islands: &[Island], scale: f32, margin: f32, p: &Params, phis: &mut [Phi]) -> f32 {
    let all_can_rotate = islands.iter().all(|i| i.can_rotate(p));
    let mut aabbs: Vec<Aabb> = islands
        .iter()
        .enumerate()
        .map(|(i, isl)| {
            let s = if isl.can_scale(p) { scale } else { 1.0 };
            Aabb { diag: [isl.half[0] * 2.0 * s + 2.0 * margin, isl.half[1] * 2.0 * s + 2.0 * margin], index: i }
        })
        .collect();
    // Largest first (std::stable_sort), locked islands before the others.
    let less = |a: &Aabb, b: &Aabb| -> bool {
        let (ta, tb) = (islands[a.index].can_translate(), islands[b.index].can_translate());
        if ta != tb {
            return tb;
        }
        if !all_can_rotate {
            return b.diag[0] * b.diag[1] < a.diag[0] * a.diag[1];
        }
        let (mut au, mut av) = (a.diag[0], a.diag[1]);
        let (mut bu, mut bv) = (b.diag[0], b.diag[1]);
        if au > av {
            std::mem::swap(&mut au, &mut av);
        }
        if bu > bv {
            std::mem::swap(&mut bu, &mut bv);
        }
        let du = au - bu;
        let dv = (av - bv) + du * 0.05;
        if dv == 0.0 {
            return du > 0.0;
        }
        dv > 0.0
    };
    stable_sort(&mut aabbs, &less);
    let mut locked_bounds = Rect::new(0.0, 0.0, 0.0, 0.0);
    let mut locked_count = 0usize;
    for (i, a) in aabbs.iter().enumerate() {
        let isl = &islands[a.index];
        if isl.can_translate() {
            break;
        }
        let bl = sub2(isl.pivot, isl.half);
        let tr = add2(isl.pivot, isl.half);
        if i == 0 {
            locked_bounds = Rect::new(bl[0], tr[0], bl[1], tr[1]);
        } else {
            locked_bounds.do_minmax(bl);
            locked_bounds.do_minmax(tr);
        }
        phis[a.index] = Phi { t: isl.pivot, rot: 0.0 };
        locked_count = i + 1;
    }
    let mut cutoff = 1024usize;
    if p.margin_method == MarginMethod::Fraction && margin > 0.0 {
        cutoff = 81;
    }
    cutoff = cutoff.max(locked_count);
    let mut slow = cutoff.min(islands.len());
    let mut extent = pack_fast(locked_count, &locked_bounds, &aabbs[..slow], all_can_rotate, p.target_aspect_y, phis);
    let fast_extent = extent;
    if locked_count == 0 {
        optimal_pack(&aabbs[..slow], p, phis, &mut extent);
        box_pack(&aabbs[..slow], p, phis, &mut extent);
    }
    let max_xatlas = pack_xatlas(&aabbs[..slow], islands, scale, margin, p, phis, &mut extent);
    if max_xatlas != 0 {
        slow = max_xatlas;
    }
    if all_can_rotate && aabbs.len() > slow {
        rotate_inside_square(&aabbs[..slow], islands, p, scale, margin, phis, &mut extent);
    }
    if extent == fast_extent {
        slow = slow.min(locked_count);
        extent = locked_bounds;
    }
    let final_extent = pack_fast(slow, &extent, &aabbs, all_can_rotate, p.target_aspect_y, phis);
    aspect_extent(&final_extent, p)
}

/// `pack_islands_margin_fraction`: the largest scale that fits the unit square.
fn pack_margin_fraction(islands: &mut [Island], margin_fraction: f32, rescale_margin: bool, p: &Params) -> f32 {
    let (mut scale_low, mut value_low, mut scale_high, mut value_high) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut phis_a = vec![Phi::default(); islands.len()];
    let mut phis_b = vec![Phi::default(); islands.len()];
    // Which buffer holds the best fitting layout: 0 none, 1 a, 2 b.
    let mut low = 0u8;
    let min_scale_roundoff = 1e-5f32;
    for iteration in 0..25 {
        let mut scale = 1.0f32;
        if iteration == 0 {
        } else if scale_low == 0.0 {
            scale = scale_high * 0.1;
        } else if scale_high == 0.0 {
            scale = scale_low * 10.0;
        } else {
            if scale_high < scale_low * 1.0001 {
                break;
            }
            scale = (scale_low.sqrt() * value_high - scale_high.sqrt() * value_low) / (value_high - value_low);
            scale *= scale;
            if iteration & 1 != 0 {
                scale = (scale * (scale_low * scale_high).sqrt()).sqrt();
            }
        }
        scale = scale.fmax(min_scale_roundoff);
        let target = if low == 1 { 2 } else { 1 };
        let margin = if rescale_margin { margin_fraction * scale } else { margin_fraction };
        let buf = if target == 1 { &mut phis_a } else { &mut phis_b };
        let max_uv = pack_scale_margin(islands, scale, margin, p, buf) / p.target_extent;
        let value = max_uv.sqrt() - 1.0;
        if value <= 0.0 {
            scale_low = scale;
            value_low = value;
            low = target;
            if value == 0.0 {
                break;
            }
        } else {
            scale_high = scale;
            value_high = value;
            if scale == min_scale_roundoff {
                scale_low = scale;
                break;
            }
            if low == 0 {
                low = target;
            }
        }
    }
    if low != 0 {
        let best = if low == 1 { &phis_a } else { &phis_b };
        for (isl, phi) in islands.iter_mut().zip(best) {
            let s = if isl.can_scale(p) { scale_low } else { 1.0 };
            isl.place(s, *phi);
        }
    }
    scale_low
}

/// `calc_margin_from_aabb_length_sum`.
fn margin_from_aabb_length_sum(islands: &[Island], margin: f32) -> f32 {
    let mut sum = 0.0f64;
    for isl in islands {
        let w = isl.half[0] * 2.0;
        let h = isl.half[1] * 2.0;
        sum += f64::from((w * h).sqrt());
    }
    (f64::from(margin) * sum * 0.1) as f32
}

/// `pack_islands`: returns the scale applied to the islands that may scale.
fn pack_islands_bl(islands: &mut [Island], p: &Params) -> f32 {
    for isl in islands.iter_mut() {
        isl.finalize(p);
    }
    let can_scale = islands.iter().filter(|i| i.can_scale(p)).count();
    let can_translate = islands.iter().filter(|i| i.can_translate()).count();
    if can_translate == 0 {
        return 1.0;
    }
    if p.margin_method == MarginMethod::Fraction && p.margin > 0.0 && can_scale > 0 {
        return pack_margin_fraction(islands, p.margin, false, p);
    }
    let margin = match p.margin_method {
        MarginMethod::Scaled => margin_from_aabb_length_sum(islands, p.margin),
        _ => p.margin,
    };
    if can_scale > 0 && can_scale != islands.len() {
        return pack_margin_fraction(islands, margin, true, p);
    }
    let mut phis = vec![Phi::default(); islands.len()];
    let max_uv = pack_scale_margin(islands, 1.0, margin, p, &mut phis);
    let result = if can_scale > 0 && max_uv > 1e-14 { p.target_extent / max_uv } else { 1.0 };
    for (isl, phi) in islands.iter_mut().zip(&phis) {
        isl.place(1.0, *phi);
    }
    result
}

/// Pack `items` into `[0, aspect] x [0, 1]` in place (locked items keep their points).
pub fn pack(items: &mut [PackItem], opts: &PackOptions) -> Result<PackReport, String> {
    if items.is_empty() {
        return Ok(PackReport { islands: 0, scale: 1.0, utilization: 0.0 });
    }
    if !(opts.margin.is_finite() && opts.margin >= 0.0) {
        return Err("pack: margin must be >= 0".into());
    }
    if !(opts.aspect.is_finite() && opts.aspect > 0.0) {
        return Err("pack: the bin aspect must be > 0".into());
    }
    let rotate_method = if !opts.rotate {
        Rot::None
    } else {
        match opts.rotate_method {
            RotateMethod::Any => Rot::Any,
            RotateMethod::Cardinal => Rot::Cardinal,
            RotateMethod::AxisAligned => Rot::AxisAligned,
            RotateMethod::AxisAlignedX => Rot::AxisAlignedX,
            RotateMethod::AxisAlignedY => Rot::AxisAlignedY,
        }
    };
    let p = Params { rotate_method, shape: opts.shape, margin_method: opts.margin_method, margin: opts.margin as f32, scale_to_fit: opts.scale, target_aspect_y: opts.aspect as f32, target_extent: 1.0 };
    let total_area: f64 = items.iter().map(|it| it.tris.iter().map(|t| tri_area(it.pts[t[0]], it.pts[t[1]], it.pts[t[2]]).abs()).sum::<f64>()).sum();
    let mut islands: Vec<Island> = items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let mut isl = Island { tri: Vec::with_capacity(it.tris.len() * 3), cons: opts.constraints.get(i).copied().unwrap_or_default(), pivot: [0.0; 2], half: [0.0; 2], pre_rotate: 0.0, angle: 0.0, pre_translate: [0.0; 2] };
            let f = |q: [f64; 2]| [q[0] as f32, q[1] as f32];
            if it.polys.is_empty() {
                for t in &it.tris {
                    isl.add_triangle(f(it.pts[t[0]]), f(it.pts[t[1]]), f(it.pts[t[2]]));
                }
            } else {
                let mut uvs: Vec<V2> = Vec::new();
                for poly in &it.polys {
                    uvs.clear();
                    uvs.extend(poly.iter().filter_map(|&k| it.pts.get(k)).map(|&q| f(q)));
                    isl.add_polygon(&uvs);
                }
            }
            if isl.tri.is_empty() {
                // No triangle (a degenerate island): its points still take up room.
                let pts: Vec<V2> = it.pts.iter().map(|&q| f(q)).collect();
                if let Some(&first) = pts.first() {
                    for w in pts.windows(2) {
                        isl.add_triangle(first, w[0], w[1]);
                    }
                    if isl.tri.is_empty() {
                        isl.tri.extend([first, first, first]);
                    }
                }
            }
            isl
        })
        .collect();
    let scale = pack_islands_bl(&mut islands, &p);
    for (it, isl) in items.iter_mut().zip(&islands) {
        if !isl.can_translate() || it.pts.is_empty() {
            continue;
        }
        // island_uv_transform: uv = M (uv + pre_translate), in double from the f32 matrix.
        let s = if isl.can_scale(&p) { scale } else { 1.0 };
        let m = Island::transform(s, f64::from(isl.angle));
        let pre = [f64::from(isl.pre_translate[0]), f64::from(isl.pre_translate[1])];
        for q in it.pts.iter_mut() {
            let x = f64::from(q[0] as f32) + pre[0];
            let y = f64::from(q[1] as f32) + pre[1];
            *q = [f64::from((f64::from(m[0][0]) * x + f64::from(m[1][0]) * y) as f32), f64::from((f64::from(m[0][1]) * x + f64::from(m[1][1]) * y) as f32)];
        }
    }
    let scale = f64::from(scale);
    let utilization = total_area * scale * scale / opts.aspect;
    Ok(PackReport { islands: items.len(), scale, utilization: utilization.fmin(1.0) })
}
