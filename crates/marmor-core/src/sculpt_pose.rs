//! Blender 5.1's Pose brush (`editors/sculpt_paint/mesh/sculpt_pose.cc`), ported.
//!
//! The brush builds an IK chain from the mesh itself (no rig): the segment origins come from the
//! topology around the stroke start (flood fill out to the brush radius, then growing the
//! factors one ring at a time for every further segment), from the face sets (one segment per
//! face set crossed), or from the face sets in FK mode (the active face set turns about its
//! border with the neighbouring set). Each segment's weights are blurred
//! `smooth_iterations` times; the drag then rotates (IK), twists, scales, translates or squashes
//! the segments, and every vertex moves by the weighted sum of its segments' transforms applied
//! to its stroke-start position.
//!
//! Blender keeps all of this in single precision; Marmor works in f64, so results agree to
//! float32 rounding. The weight blur runs as one Jacobi pass over the whole mesh, which is what
//! Blender does when the mesh fits in one PBVH leaf (its multi-node blur updates in place, in
//! thread order).

use crate::fmath::Fmath;
use crate::math::Vec3;
use smallvec::SmallVec;
use std::collections::VecDeque;

/// Where the chain comes from (Blender's Rotation Origins).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PoseOrigin {
    #[default]
    Topology,
    FaceSets,
    FaceSetsFk,
}

impl PoseOrigin {
    pub fn parse(s: &str) -> Result<PoseOrigin, String> {
        Ok(match s.to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "topology" => PoseOrigin::Topology,
            "face_sets" | "face_set" => PoseOrigin::FaceSets,
            "face_sets_fk" | "face_set_fk" | "fk" => PoseOrigin::FaceSetsFk,
            o => return Err(format!("unknown pose origin \"{o}\" (topology, face_sets, face_sets_fk)")),
        })
    }
}

/// What the drag does (Blender's Deformation, with Invert picking the second of each pair).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PoseDeform {
    #[default]
    Rotate,
    Twist,
    Scale,
    Translate,
    SquashStretch,
}

impl PoseDeform {
    pub fn parse(s: &str) -> Result<PoseDeform, String> {
        Ok(match s.to_ascii_lowercase().replace([' ', '-', '&'], "_").as_str() {
            "rotate" | "rotate_twist" => PoseDeform::Rotate,
            "twist" => PoseDeform::Twist,
            "scale" | "scale_translate" => PoseDeform::Scale,
            "translate" => PoseDeform::Translate,
            "squash_stretch" | "squash" | "stretch" | "squash__stretch" => PoseDeform::SquashStretch,
            o => return Err(format!("unknown pose deform \"{o}\" (rotate, twist, scale, translate, squash_stretch)")),
        })
    }

    /// Blender's pairs: Invert (Ctrl) turns rotate into twist and scale into translate.
    pub fn inverted(self) -> PoseDeform {
        match self {
            PoseDeform::Rotate => PoseDeform::Twist,
            PoseDeform::Twist => PoseDeform::Rotate,
            PoseDeform::Scale => PoseDeform::Translate,
            PoseDeform::Translate => PoseDeform::Scale,
            PoseDeform::SquashStretch => PoseDeform::SquashStretch,
        }
    }
}

/// Pose brush settings (Blender's defaults for the Essentials Pose brush).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoseOpts {
    pub origin: PoseOrigin,
    pub deform: PoseDeform,
    /// IK Segments (1..20; scale and squash use one).
    pub segments: usize,
    /// Smooth Iterations of the segment weights.
    pub smooth_iterations: usize,
    /// Pose Origin Offset, in brush radii.
    pub offset: f64,
    /// Keep Anchor Point.
    pub anchored: bool,
    /// Lock Rotation when Scaling.
    pub lock_rotation: bool,
}

impl Default for PoseOpts {
    fn default() -> Self {
        PoseOpts { origin: PoseOrigin::Topology, deform: PoseDeform::Rotate, segments: 1, smooth_iterations: 4, offset: 0.0, anchored: true, lock_rotation: false }
    }
}

/// Mesh adjacency in Blender's order: faces of a vertex by ascending index, neighbours as
/// (previous, next) corner of each such face, without duplicates.
pub(crate) struct Adj {
    pub vf: Vec<SmallVec<[usize; 8]>>,
    pub nb: Vec<SmallVec<[usize; 8]>>,
}

impl Adj {
    pub fn new(nv: usize, faces: &[SmallVec<[usize; 4]>]) -> Adj {
        let mut vf: Vec<SmallVec<[usize; 8]>> = vec![SmallVec::new(); nv];
        for (fi, f) in faces.iter().enumerate() {
            for &v in f {
                if !vf[v].contains(&fi) {
                    vf[v].push(fi);
                }
            }
        }
        let nb = (0..nv)
            .map(|v| {
                let mut out: SmallVec<[usize; 8]> = SmallVec::new();
                for &fi in &vf[v] {
                    let f = &faces[fi];
                    let k = f.len();
                    let Some(i) = f.iter().position(|&w| w == v) else { continue };
                    for u in [f[(i + k - 1) % k], f[(i + 1) % k]] {
                        if !out.contains(&u) {
                            out.push(u);
                        }
                    }
                }
                out
            })
            .collect();
        Adj { vf, nb }
    }
}

/// Blender's `flood_fill::FillDataMesh`: breadth first from the initial vertices (not marked
/// visited themselves), `f(from, to)` decides whether `to` is expanded.
pub(crate) fn flood(adj: &Adj, initial: &[usize], mut f: impl FnMut(usize, usize) -> bool) {
    let mut visited = vec![false; adj.nb.len()];
    let mut queue: VecDeque<usize> = initial.iter().copied().collect();
    while let Some(from) = queue.pop_front() {
        for &to in &adj.nb[from] {
            if visited[to] {
                continue;
            }
            visited[to] = true;
            if f(from, to) {
                queue.push_back(to);
            }
        }
    }
}

/// Blender's `symmetry_flip`.
pub(crate) fn flip(p: Vec3, it: u8) -> Vec3 {
    Vec3::new(if it & 1 != 0 { -p.x } else { p.x }, if it & 2 != 0 { -p.y } else { p.y }, if it & 4 != 0 { -p.z } else { p.z })
}

/// Blender's `is_symmetry_iteration_valid`: every axis of `i` is enabled in `symm`.
pub(crate) fn symm_valid(i: u8, symm: u8) -> bool {
    i == 0 || (symm & i == i)
}

/// Blender's `calc_symmetry_feather` (Sculpt symmetry Feather, on by default): the strength is
/// divided by how much the brush overlaps its mirror copies at `loc` (1 when they do not touch).
pub(crate) fn symmetry_feather(loc: Vec3, radius: f64, symm: u8) -> f64 {
    let mut overlap = 0.0;
    for i in 0..=symm {
        if !symm_valid(i, symm) {
            continue;
        }
        let d_sq = (flip(loc, i) - loc).len_sq();
        if d_sq <= 4.0 * radius * radius {
            overlap += (2.0 * radius - d_sq.sqrt()) / (2.0 * radius);
        }
    }
    if overlap > 0.0 {
        1.0 / overlap
    } else {
        1.0
    }
}

/// `SCULPT_check_vertex_pivot_symmetry`: on the same side of every symmetry plane as the pivot.
pub(crate) fn pivot_symmetry(v: Vec3, p: Vec3, symm: u8) -> bool {
    let (v, p) = (v.to_array(), p.to_array());
    for i in 0..3 {
        if symm & (1 << i) != 0 {
            if p[i] == 0.0 && v[i] > 0.0 {
                return false;
            }
            if v[i] * p[i] < 0.0 {
                return false;
            }
        }
    }
    true
}

/// Within `radius` of `c` or of one of its mirror copies.
pub(crate) fn inside_symm(v: Vec3, c: Vec3, radius: f64, symm: u8) -> bool {
    (0..=symm).any(|i| symm_valid(i, symm) && (flip(c, i) - v).len() < radius)
}

/// Nearest vertex to `p` (lowest index on ties).
pub(crate) fn nearest_vert(pos: &[Vec3], p: Vec3) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (i, q) in pos.iter().enumerate() {
        let d = (*q - p).len_sq();
        if best.is_none_or(|(_, b)| d < b) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i)
}

/// `find_symm_verts_mesh`: the vertex and, per enabled mirror, the vertex nearest its mirror
/// image (Blender searches the PBVH leaves that touch the sphere of `max_distance`; Marmor checks
/// the part's bounding box, the same for a part that fits in one leaf), sorted.
pub(crate) fn symm_verts(pos: &[Vec3], v: usize, max_distance: f64, symm: u8) -> Vec<usize> {
    let mut out = vec![v];
    let (lo, hi) = bounds(pos);
    for i in 1..=symm {
        if !symm_valid(i, symm) {
            continue;
        }
        let q = flip(pos[v], i);
        let c = Vec3::new(q.x.clamp(lo.x, hi.x), q.y.clamp(lo.y, hi.y), q.z.clamp(lo.z, hi.z));
        if (c - q).len() > max_distance {
            continue;
        }
        if let Some(n) = nearest_vert(pos, q) {
            out.push(n);
        }
    }
    out.sort_unstable();
    out
}

fn bounds(pos: &[Vec3]) -> (Vec3, Vec3) {
    let mut lo = Vec3::new(f64::MAX, f64::MAX, f64::MAX);
    let mut hi = Vec3::new(f64::MIN, f64::MIN, f64::MIN);
    for p in pos {
        lo = Vec3::new(lo.x.fmin(p.x), lo.y.fmin(p.y), lo.z.fmin(p.z));
        hi = Vec3::new(hi.x.fmax(p.x), hi.y.fmax(p.y), hi.z.fmax(p.z));
    }
    (lo, hi)
}

/// Blender's `smooth::blur_geometry_data_array` on a mesh in one PBVH leaf: each iteration sets
/// every value to the average of its neighbours' values.
pub(crate) fn blur(adj: &Adj, data: &mut [f64], iterations: usize) {
    for _ in 0..iterations {
        let new: Vec<f64> = (0..data.len())
            .map(|v| {
                let nb = &adj.nb[v];
                if nb.is_empty() {
                    0.0
                } else {
                    let k = 1.0 / nb.len() as f64;
                    nb.iter().map(|&u| data[u] * k).sum()
                }
            })
            .collect();
        data.copy_from_slice(&new);
    }
}

/// Row-major 3x3 matrix.
pub(crate) type M3 = [[f64; 3]; 3];

fn m_mul(a: &M3, b: &M3) -> M3 {
    let mut o = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            o[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

pub(crate) fn m_apply(a: &M3, v: Vec3) -> Vec3 {
    Vec3::new(a[0][0] * v.x + a[0][1] * v.y + a[0][2] * v.z, a[1][0] * v.x + a[1][1] * v.y + a[1][2] * v.z, a[2][0] * v.x + a[2][1] * v.y + a[2][2] * v.z)
}

fn m_t(a: &M3) -> M3 {
    let mut o = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            o[i][j] = a[j][i];
        }
    }
    o
}

const I3: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Rotation by `ang` about the unit `axis`.
pub(crate) fn axis_angle(axis: Vec3, ang: f64) -> M3 {
    let (s, c) = ang.fsin_cos();
    let t = 1.0 - c;
    let (x, y, z) = (axis.x, axis.y, axis.z);
    [[t * x * x + c, t * x * y - s * z, t * x * z + s * y], [t * x * y + s * z, t * y * y + c, t * y * z - s * x], [t * x * z - s * y, t * y * z + s * x, t * z * z + c]]
}

/// Blender's `angle_normalized_v3v3`.
fn angle_normalized(a: Vec3, b: Vec3) -> f64 {
    if a.dot(b) >= 0.0 {
        2.0 * ((b - a).len() / 2.0).fmin(1.0).fasin()
    } else {
        std::f64::consts::PI - 2.0 * ((a + b).len() / 2.0).fmin(1.0).fasin()
    }
}

/// Blender's `ortho_v3_v3`: a vector perpendicular to `v` (from its dominant axis).
fn ortho(v: Vec3) -> Vec3 {
    let (x, y, z) = (v.x.abs(), v.y.abs(), v.z.abs());
    let axis = if x > y { if x > z { 0 } else { 2 } } else if y > z { 1 } else { 2 };
    match axis {
        0 => Vec3::new(-v.y - v.z, v.x, v.x),
        1 => Vec3::new(v.y, -v.x - v.z, v.y),
        _ => Vec3::new(v.z, v.z, -v.x - v.y),
    }
}

/// Blender's `rotation_between_vecs_to_quat`, as a matrix.
fn rotation_between(a: Vec3, b: Vec3) -> M3 {
    let axis = a.cross(b);
    if axis.len() > f32::EPSILON as f64 {
        axis_angle(axis.normalized(), angle_normalized(a, b))
    } else if a.dot(b) > 0.0 {
        I3
    } else {
        axis_angle(ortho(a).normalized(), std::f64::consts::PI)
    }
}

#[derive(Debug, Clone)]
struct Segment {
    orig: Vec3,
    head: Vec3,
    initial_orig: Vec3,
    initial_head: Vec3,
    len: f64,
    rot: M3,
    scale: Vec3,
    weights: Vec<f64>,
}

struct Chain {
    segs: Vec<Segment>,
    grab_delta_offset: Vec3,
}

fn new_chain(n: usize, nv: usize) -> Chain {
    let seg = Segment { orig: Vec3::ZERO, head: Vec3::ZERO, initial_orig: Vec3::ZERO, initial_head: Vec3::ZERO, len: 0.0, rot: I3, scale: Vec3::new(1.0, 1.0, 1.0), weights: vec![0.0; nv] };
    Chain { segs: vec![seg; n], grab_delta_offset: Vec3::ZERO }
}

/// `ik_chain_origin_heads_init`.
fn heads_init(ch: &mut Chain, initial: Vec3) {
    for i in 0..ch.segs.len() {
        let head = if i == 0 { initial } else { ch.segs[i - 1].orig };
        let s = &mut ch.segs[i];
        s.initial_orig = s.orig;
        s.head = head;
        s.initial_head = head;
        s.len = (head - s.orig).len();
        s.scale = Vec3::new(1.0, 1.0, 1.0);
    }
}

/// Everything the pose brush reads from the part at the stroke start.
pub(crate) struct Input<'a> {
    pub pos: &'a [Vec3],
    pub adj: &'a Adj,
    /// Face set per face (Blender reads 0 where the part has none).
    pub face_sets: &'a [i32],
    /// Stroke start on the surface (Blender's `cache->location`).
    pub location: Vec3,
    /// Vertex under the cursor (Blender's active vertex) and the face hit.
    pub active_vert: usize,
    pub active_face: usize,
    pub radius: f64,
    pub symm: u8,
}

fn vert_face_set(inp: &Input, v: usize) -> i32 {
    inp.adj.vf[v].iter().fold(0, |m, &f| m.max(inp.face_sets[f]))
}

fn vert_has_face_set(inp: &Input, v: usize, s: i32) -> bool {
    inp.adj.vf[v].iter().any(|&f| inp.face_sets[f] == s)
}

fn vert_unique_face_set(inp: &Input, v: usize) -> bool {
    let mut it = inp.adj.vf[v].iter().map(|&f| inp.face_sets[f]);
    match it.next() {
        Some(first) => it.all(|s| s == first),
        None => true,
    }
}

/// `grow_pose_factor`.
fn grow_factor(inp: &Input, pose_origin: Option<Vec3>, target: Vec3, max_len: f64, r_origin: Option<&mut Vec3>, factor: &mut [f64]) {
    let mut prev_len = f64::MAX;
    let mut r_origin = r_origin;
    loop {
        let prev = factor.to_vec();
        let mut sum = Vec3::ZERO;
        let mut count = 0usize;
        for v in 0..factor.len() {
            let max = inp.adj.nb[v].iter().fold(0.0f64, |m, &u| m.fmax(prev[u]));
            if max > prev[v] {
                factor[v] = max;
                if pivot_symmetry(inp.pos[v], target, inp.symm) {
                    sum += inp.pos[v];
                    count += 1;
                }
            }
        }
        if count == 0 {
            if let Some(o) = r_origin.as_deref_mut() {
                *o = target;
            }
            return;
        }
        let avg = sum / count as f64;
        match pose_origin {
            Some(po) => {
                let len = (avg - po).len();
                if len < prev_len {
                    prev_len = len;
                } else {
                    factor.copy_from_slice(&prev);
                    return;
                }
            }
            None => {
                let len = (avg - target).len();
                if len >= max_len {
                    if let Some(o) = r_origin.as_deref_mut() {
                        *o = avg;
                    }
                    factor.copy_from_slice(&prev);
                    return;
                }
            }
        }
    }
}

/// `calc_pose_data` (mesh): the first segment's origin and factor.
fn pose_data(inp: &Input, offset: f64, factor: &mut [f64]) -> Vec3 {
    let init = inp.location;
    let mut tot = 0usize;
    let mut sum = Vec3::ZERO;
    let mut fallback = init;
    let start = symm_verts(inp.pos, inp.active_vert, inp.radius, inp.symm);
    flood(inp.adj, &start, |_, to| {
        factor[to] = 1.0;
        let co = inp.pos[to];
        if (init - fallback).len_sq() < (init - co).len_sq() {
            fallback = co;
        }
        if inside_symm(co, init, inp.radius, inp.symm) {
            return true;
        }
        if pivot_symmetry(co, init, inp.symm) {
            sum += co;
            tot += 1;
        }
        false
    });
    let mut origin = if tot > 0 { sum / tot as f64 } else { fallback };
    let dir = (origin - init).normalized();
    origin += dir * (inp.radius * offset);
    if offset != 0.0 {
        grow_factor(inp, Some(origin), origin, 0.0, None, factor);
    }
    origin
}

fn effective_segments(o: &PoseOpts) -> usize {
    if matches!(o.deform, PoseDeform::Scale | PoseDeform::Translate | PoseDeform::SquashStretch) {
        1
    } else {
        o.segments
    }
}

fn chain_topology(inp: &Input, o: &PoseOpts) -> Option<Chain> {
    let nv = inp.pos.len();
    let seg_len = inp.radius * (1.0 + o.offset);
    let nearest = nearest_vert(inp.pos, inp.location)?;
    let mut grow = vec![0.0; nv];
    grow[nearest] = 1.0;
    let n = effective_segments(o);
    let mut ch = new_chain(n, nv);
    ch.segs[0].orig = pose_data(inp, o.offset, &mut grow);
    let mut next_target = ch.segs[0].orig;
    ch.segs[0].weights.copy_from_slice(&grow);
    let mut prev = grow.clone();
    for seg in ch.segs.iter_mut().take(n).skip(1) {
        let mut origin = seg.orig;
        grow_factor(inp, None, next_target, seg_len, Some(&mut origin), &mut grow);
        seg.orig = origin;
        next_target = origin;
        for j in 0..nv {
            seg.weights[j] = grow[j] - prev[j];
            prev[j] = grow[j];
        }
    }
    heads_init(&mut ch, inp.location);
    Some(ch)
}

fn chain_face_sets(inp: &Input, o: &PoseOpts) -> Chain {
    let nv = inp.pos.len();
    let mut ch = new_chain(effective_segments(o), nv);
    let mut weighted = vec![false; nv];
    let mut visited_sets: Vec<i32> = Vec::new();
    let add = |s: &mut Vec<i32>, x: i32| {
        if !s.contains(&x) {
            s.push(x);
        }
    };
    let (mut cur_vert, mut cur_set) = (inp.active_vert, 0i32);
    let mut valid = 0usize;
    for i in 0..ch.segs.len() {
        valid += 1;
        let first = i == 0;
        add(&mut visited_sets, cur_set);
        let start = symm_verts(inp.pos, cur_vert, inp.radius, inp.symm);
        let mut next: Option<(usize, i32)> = None;
        let (mut bsum, mut bcount) = (Vec3::ZERO, 0usize);
        let (mut fsum, mut fcount) = (Vec3::ZERO, 0usize);
        let initial_co = inp.pos[cur_vert];
        let weights = &mut ch.segs[i].weights;
        flood(inp.adj, &start, |_, to| {
            let p = inp.pos[to];
            let sym = pivot_symmetry(p, initial_co, inp.symm);
            if cur_set == 0 {
                weights[to] = 1.0;
                weighted[to] = true;
                if inside_symm(p, initial_co, inp.radius, inp.symm) {
                    let s = vert_face_set(inp, to);
                    add(&mut visited_sets, s);
                } else if sym {
                    cur_set = vert_face_set(inp, to);
                    add(&mut visited_sets, cur_set);
                }
                return true;
            }
            let ok = if first { visited_sets.iter().any(|&s| vert_has_face_set(inp, to, s)) } else { vert_has_face_set(inp, to, cur_set) };
            if !ok {
                return false;
            }
            let mut visit_next = false;
            if !weighted[to] {
                weights[to] = 1.0;
                weighted[to] = true;
                visit_next = true;
            }
            if sym {
                fsum += p;
                fcount += 1;
            }
            if !sym || vert_unique_face_set(inp, to) {
                return visit_next;
            }
            let mut boundary = false;
            for &nb in &inp.adj.nb[to] {
                let cand = vert_face_set(inp, nb);
                if vert_unique_face_set(inp, nb) && !visited_sets.contains(&cand) {
                    if next.is_none() {
                        next = Some((nb, cand));
                    }
                    boundary = true;
                }
            }
            if boundary {
                bsum += p;
                bcount += 1;
            }
            visit_next
        });
        ch.segs[i].orig = if bcount > 0 {
            bsum / bcount as f64
        } else if fcount > 0 {
            fsum / fcount as f64
        } else {
            Vec3::ZERO
        };
        match next {
            Some((v, s)) => {
                cur_vert = v;
                cur_set = s;
            }
            None => break,
        }
    }
    ch.segs.truncate(valid);
    heads_init(&mut ch, inp.pos[inp.active_vert]);
    ch
}

fn face_set_center(inp: &Input, step: &[i32], a: i32, b: i32) -> Option<Vec3> {
    let (mut sum, mut count) = (Vec3::ZERO, 0usize);
    for (v, (&st, &p)) in step.iter().zip(inp.pos.iter()).enumerate() {
        if st != 0 && vert_has_face_set(inp, v, a) && vert_has_face_set(inp, v, b) {
            sum += p;
            count += 1;
        }
    }
    (count > 0).then(|| sum / count as f64)
}

fn chain_face_sets_fk(inp: &Input) -> Chain {
    let nv = inp.pos.len();
    let mut ch = new_chain(1, nv);
    let active = inp.active_vert;
    let active_set = inp.face_sets.get(inp.active_face).copied().unwrap_or(0);
    let mut visited_sets: Vec<i32> = Vec::new();
    let mut step = vec![0i32; nv];
    step[active] = 1;
    let (mut masked, mut target, mut masked_it) = (0i32, 0i32, 0i32);
    flood(inp.adj, &[active], |from, to| {
        step[to] = step[from] + 1;
        let to_set = vert_face_set(inp, to);
        if !visited_sets.contains(&to_set) && vert_unique_face_set(inp, to) && !vert_unique_face_set(inp, from) && vert_has_face_set(inp, from, to_set) {
            visited_sets.push(to_set);
            if step[to] >= masked_it {
                masked = to_set;
                masked_it = step[to];
            }
            if target == 0 {
                target = to_set;
            }
        }
        vert_has_face_set(inp, to, active_set)
    });
    ch.segs[0].orig = face_set_center(inp, &step, active_set, masked).unwrap_or(Vec3::ZERO);
    let head = if target != masked { face_set_center(inp, &step, active_set, target) } else { None };
    ch.segs[0].head = head.unwrap_or(inp.location);
    ch.grab_delta_offset = ch.segs[0].head - inp.location;
    let start = symm_verts(inp.pos, active, inp.radius, inp.symm);
    let w = &mut ch.segs[0].weights;
    flood(inp.adj, &start, |_, to| {
        w[to] = 1.0;
        !vert_has_face_set(inp, to, masked)
    });
    let h = ch.segs[0].head;
    heads_init(&mut ch, h);
    ch
}

/// `solve_ik_chain`.
fn solve_ik(ch: &mut Chain, initial_target: Vec3, anchored: bool) {
    let mut target = initial_target;
    for s in ch.segs.iter_mut() {
        let cur = (target - s.orig).normalized();
        let init = (s.initial_head - s.initial_orig).normalized();
        s.rot = rotation_between(init, cur);
        let head = s.orig + cur * s.len;
        s.head = head;
        s.orig += target - head;
        target = s.orig;
    }
    if anchored {
        let last = ch.segs.last().expect("a chain has a segment");
        let d = last.initial_orig - last.orig;
        for s in ch.segs.iter_mut() {
            s.orig += d;
            s.head += d;
        }
    }
}

/// The scale from the drag: segment length over the length minus the target's signed distance
/// past the plane through the head (`calc_scale_from_grab_delta`).
fn scale_from_target(ch: &Chain, target: Vec3) -> f64 {
    let s = &ch.segs[0];
    let dir = (s.initial_head - s.initial_orig).normalized();
    let d = (target - s.initial_head).dot(dir);
    s.len / (s.len - d)
}

/// What [`pose`] did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoseReport {
    pub segments: usize,
}

/// Applies one pose drag: `orig` are the stroke-start positions, `factor` the per-vertex
/// mask / automask weight, `grab_deltas` the drag at each stroke step (from the stroke start),
/// `strength` Blender's strength (the pose brush
/// uses it unsquared), `roll` the twist angle in radians, `falloff` the brush curve at
/// `t = segment / segments` (twist only). Returns the new positions.
pub(crate) fn pose(inp: &Input, o: &PoseOpts, factor: &[f64], grab_deltas: &[Vec3], strength: f64, roll: f64, falloff: &dyn Fn(f64) -> f64) -> Result<(Vec<Vec3>, PoseReport), String> {
    let mut ch = match o.origin {
        PoseOrigin::Topology => chain_topology(inp, o).ok_or("the part has no vertices")?,
        PoseOrigin::FaceSets => chain_face_sets(inp, o),
        PoseOrigin::FaceSetsFk => chain_face_sets_fk(inp),
    };
    for s in ch.segs.iter_mut() {
        blur(inp.adj, &mut s.weights, o.smooth_iterations);
    }
    let loc = inp.location;
    let gd = grab_deltas.last().copied().unwrap_or(Vec3::ZERO) * strength;
    match o.deform {
        PoseDeform::Rotate => {
            // Blender solves the chain at every step of the drag (the first with no drag yet),
            // each time from the origins the previous step left.
            for d in grab_deltas {
                let t = loc + *d * strength + ch.grab_delta_offset;
                solve_ik(&mut ch, t, o.anchored);
            }
        }
        PoseDeform::Twist => {
            let n = ch.segs.len();
            for (i, s) in ch.segs.iter_mut().enumerate() {
                let axis = (s.initial_head - s.initial_orig).normalized();
                let r = roll * falloff(i as f64 / n as f64);
                // rotation_between_quats(current, identity) = current^-1.
                s.rot = axis_angle(axis, -r);
            }
        }
        PoseDeform::Translate => {
            for s in ch.segs.iter_mut() {
                s.head = s.initial_head + gd;
                s.orig = s.initial_orig + gd;
                s.rot = I3;
            }
        }
        PoseDeform::Scale => {
            let t = loc + gd;
            if !o.lock_rotation {
                for d in grab_deltas {
                    solve_ik(&mut ch, loc + *d * strength, o.anchored);
                }
            }
            let k = scale_from_target(&ch, t);
            for s in ch.segs.iter_mut() {
                s.scale = Vec3::new(k, k, k);
            }
        }
        PoseDeform::SquashStretch => {
            let t = loc + gd;
            let z = scale_from_target(&ch, t);
            let sc = if z.abs() < 1e-5 {
                Vec3::ZERO
            } else {
                let xy = (1.0 / z.abs()).sqrt() * z.signum();
                Vec3::new(xy, xy, z)
            };
            for s in ch.segs.iter_mut() {
                s.scale = sc;
            }
        }
    }
    // Per symmetry area and segment: p' = P * R * S * T(orig - initial_orig) * P^-1 * p, with
    // P the pivot at the (mirrored) segment origin.
    let pivot = loc.to_array();
    let flip_area = |area: u8| -> u8 {
        let mut f = 0u8;
        for (i, &pv) in pivot.iter().enumerate() {
            let bit = 1u8 << i;
            if inp.symm & bit == 0 {
                continue;
            }
            let mut on = area & bit != 0;
            if pv < 0.0 {
                on = !on;
            }
            if on {
                f |= bit;
            }
        }
        f
    };
    let fm = |f: u8| -> M3 { [[if f & 1 != 0 { -1.0 } else { 1.0 }, 0.0, 0.0], [0.0, if f & 2 != 0 { -1.0 } else { 1.0 }, 0.0], [0.0, 0.0, if f & 4 != 0 { -1.0 } else { 1.0 }]] };
    // (linear, translation) per area per segment.
    let mut xf: Vec<Vec<(M3, Vec3)>> = vec![Vec::new(); 8];
    for (area, slot) in xf.iter_mut().enumerate() {
        let f = flip_area(area as u8);
        let fl = fm(f);
        for s in &ch.segs {
            let rot = m_mul(&m_mul(&fl, &s.rot), &fl);
            let orig = flip(s.orig, f);
            let init_orig = flip(s.initial_orig, f);
            let local = if o.deform == PoseDeform::SquashStretch {
                let head = flip(s.head, f);
                let z = (head - orig).normalized();
                let (x, y) = ortho_basis(z);
                [[x.x, y.x, z.x], [x.y, y.y, z.y], [x.z, y.z, z.z]]
            } else {
                I3
            };
            let r = if o.deform == PoseDeform::SquashStretch { I3 } else { rot };
            let sd = [[s.scale.x, 0.0, 0.0], [0.0, s.scale.y, 0.0], [0.0, 0.0, s.scale.z]];
            let m = m_mul(&r, &sd);
            let d = orig - init_orig;
            // P: x -> local*x + orig; P^-1: x -> local^T (x - orig).
            let lin = m_mul(&m_mul(&local, &m), &m_t(&local));
            let tr = orig + m_apply(&local, m_apply(&m, d)) - m_apply(&lin, orig);
            slot.push((lin, tr));
        }
    }
    let area_of = |p: Vec3| -> usize { usize::from(p.x < 0.0) | (usize::from(p.y < 0.0) << 1) | (usize::from(p.z < 0.0) << 2) };
    let mut out = inp.pos.to_vec();
    for v in 0..inp.pos.len() {
        let p = inp.pos[v];
        let a = area_of(p);
        let mut t = Vec3::ZERO;
        for (k, s) in ch.segs.iter().enumerate() {
            let w = s.weights[v];
            if w == 0.0 {
                continue;
            }
            let (lin, tr) = &xf[a][k];
            t += (m_apply(lin, p) + *tr - p) * w;
        }
        out[v] = p + t * factor[v];
    }
    Ok((out, PoseReport { segments: ch.segs.len() }))
}

/// Blender's `ortho_basis_v3v3_v3`.
fn ortho_basis(n: Vec3) -> (Vec3, Vec3) {
    let eps = f32::EPSILON as f64;
    let f = n.x * n.x + n.y * n.y;
    if f > eps {
        let d = 1.0 / f.sqrt();
        let a = Vec3::new(n.y * d, -n.x * d, 0.0);
        let b = Vec3::new(-n.z * a.y, n.z * a.x, n.x * a.y - n.y * a.x);
        (a, b)
    } else {
        let a = Vec3::new(if n.z < 0.0 { -1.0 } else { 1.0 }, 0.0, 0.0);
        (a, Vec3::new(0.0, 1.0, 0.0))
    }
}
