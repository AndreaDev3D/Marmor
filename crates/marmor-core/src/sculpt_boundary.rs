//! Blender 5.1's Boundary brush (`editors/sculpt_paint/mesh/sculpt_boundary.cc`), ported.
//!
//! The brush edits an open boundary of the mesh: from the vertex under the stroke it finds the
//! nearest boundary vertex within the radius, follows that boundary loop, then walks into the
//! mesh one ring of edges at a time until the walk from the start vertex is longer than the
//! radius (times `1 + offset`). Every vertex reached remembers its boundary vertex and its ring
//! number; the ring number through the brush curve (and, for the boundary falloff types, the
//! distance along the boundary) gives its strength. The drag then bends the strip about the
//! last ring, expands it along its rings, inflates it along the normals, grabs it, twists it
//! about the boundary's direction into the mesh, or smooths each ring.
//!
//! Every step of the stroke deforms the stroke-start positions (smooth: the current ones), as
//! Blender does; Blender works in single precision, Marmor in f64.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::sculpt_pose::{axis_angle, flip, flood, m_apply, nearest_vert, pivot_symmetry, Adj};
use smallvec::SmallVec;
use crate::hash::HashMap;

/// What the drag does (Blender's Deformation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoundaryDeform {
    #[default]
    Bend,
    Expand,
    Inflate,
    Grab,
    Twist,
    Smooth,
}

impl BoundaryDeform {
    pub fn parse(s: &str) -> Result<BoundaryDeform, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "bend" => BoundaryDeform::Bend,
            "expand" => BoundaryDeform::Expand,
            "inflate" => BoundaryDeform::Inflate,
            "grab" => BoundaryDeform::Grab,
            "twist" => BoundaryDeform::Twist,
            "smooth" => BoundaryDeform::Smooth,
            o => return Err(format!("unknown boundary deform \"{o}\" (bend, expand, inflate, grab, twist, smooth)")),
        })
    }
}

/// How the strength changes along the boundary (Blender's Boundary Falloff).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoundaryFalloff {
    #[default]
    Constant,
    Radius,
    Loop,
    LoopInvert,
}

impl BoundaryFalloff {
    pub fn parse(s: &str) -> Result<BoundaryFalloff, String> {
        Ok(match s.to_ascii_lowercase().replace([' ', '-', '&'], "_").as_str() {
            "constant" => BoundaryFalloff::Constant,
            "radius" => BoundaryFalloff::Radius,
            "loop" => BoundaryFalloff::Loop,
            "loop_invert" | "loop_and_invert" | "loop__invert" => BoundaryFalloff::LoopInvert,
            o => return Err(format!("unknown boundary falloff \"{o}\" (constant, radius, loop, loop_invert)")),
        })
    }
}

/// The Boundary brush's options (Blender's defaults).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BoundaryOpts {
    pub deform: BoundaryDeform,
    pub falloff: BoundaryFalloff,
    /// Boundary Origin Offset: the strip reaches `radius * (1 + offset)` into the mesh.
    pub offset: f64,
}

const NONE: i64 = -1;

/// One active boundary (Blender's `SculptBoundary`), for one symmetry pass.
struct Boundary {
    initial_pos: Vec3,
    /// Boundary vertices in flood order (the first one may appear twice, as in Blender).
    verts: Vec<usize>,
    distance: HashMap<usize, f64>,
    /// Per vertex: its boundary vertex and ring number (`NONE` when not reached).
    orig_vert: Vec<i64>,
    steps: Vec<i64>,
    max_steps: i64,
    strength: Vec<f64>,
    pivot_position: Vec3,
    bend_pivot: Vec<Vec3>,
    bend_axis: Vec<Vec3>,
    slide_dir: Vec<Vec3>,
    twist_pivot: Vec3,
    twist_axis: Vec3,
}

/// Blender's `math::normalize`: the zero vector stays zero.
fn normalize(v: Vec3) -> Vec3 {
    let l = v.len();
    if l > 1e-35 {
        v / l
    } else {
        Vec3::ZERO
    }
}

/// A face's normal as Blender takes it for vertex normals.
fn blender_face_normal(pos: &[Vec3], f: &[usize]) -> Vec3 {
    let k = f.len();
    normalize(match k {
        3 => (pos[f[0]] - pos[f[1]]).cross(pos[f[1]] - pos[f[2]]),
        4 => (pos[f[0]] - pos[f[2]]).cross(pos[f[1]] - pos[f[3]]),
        _ => {
            let mut s = Vec3::ZERO;
            for i in 0..k {
                let (a, b) = (pos[f[i]], pos[f[(i + 1) % k]]);
                s += Vec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
            }
            s
        }
    })
}

/// The angle Blender weighs corner `i` of a face with.
fn corner_angle(pos: &[Vec3], f: &[usize], i: usize) -> f64 {
    let (k, v) = (f.len(), f[i]);
    let a = normalize(pos[f[(i + k - 1) % k]] - pos[v]);
    let b = normalize(pos[f[(i + 1) % k]] - pos[v]);
    safe_acos_approx(a.dot(b))
}

/// Blender's vertex normals (`mesh::normals_calc_verts`): face normals weighted by the corner
/// angle through `math::safe_acos_approx`.
pub(crate) fn blender_vertex_normals(pos: &[Vec3], faces: &[SmallVec<[usize; 4]>]) -> Vec<Vec3> {
    let mut out = vec![Vec3::ZERO; pos.len()];
    for f in faces {
        if f.len() < 3 {
            continue;
        }
        let n = blender_face_normal(pos, f);
        for (i, &v) in f.iter().enumerate() {
            out[v] += n * corner_angle(pos, f, i);
        }
    }
    out.into_iter().map(normalize).collect()
}

/// One vertex's normal, from the faces round it in rising order: the same bits as
/// `blender_vertex_normals` gives it.
pub(crate) fn blender_vertex_normal(pos: &[Vec3], faces: &[SmallVec<[usize; 4]>], round: &[usize], v: usize) -> Vec3 {
    let mut out = Vec3::ZERO;
    for f in round.iter().map(|&f| &faces[f]).filter(|f| f.len() >= 3) {
        let n = blender_face_normal(pos, f);
        for i in (0..f.len()).filter(|&i| f[i] == v) {
            out += n * corner_angle(pos, f, i);
        }
    }
    normalize(out)
}

/// Blender's `math::safe_acos_approx`.
fn safe_acos_approx(x: f64) -> f64 {
    let x = x.clamp(-1.0, 1.0);
    let ax = x.abs();
    let r = (1.0 - ax).sqrt() * (std::f64::consts::FRAC_PI_2 + ax * (-0.213_300_989 + ax * (0.077_980_478 + ax * -0.021_640_95)));
    if x < 0.0 {
        std::f64::consts::PI - r
    } else {
        r
    }
}

/// The part's open-boundary vertices: on an edge with fewer than two faces.
fn boundary_verts(nv: usize, faces: &[SmallVec<[usize; 4]>]) -> Vec<bool> {
    let mut count: HashMap<(usize, usize), u32> = HashMap::default();
    for f in faces {
        let k = f.len();
        for i in 0..k {
            let (a, b) = (f[i], f[(i + 1) % k]);
            *count.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    let mut out = vec![false; nv];
    for ((a, b), c) in count {
        if c < 2 {
            out[a] = true;
            out[b] = true;
        }
    }
    out
}

/// `is_vert_in_editable_boundary_mesh`: more than two neighbours, at most two on a boundary.
fn editable(adj: &Adj, bv: &[bool], v: usize) -> bool {
    let n = adj.nb[v].len();
    let b = adj.nb[v].iter().filter(|&&u| bv[u]).count();
    n > 2 && b <= 2
}

/// `get_closest_boundary_vert_mesh`: the boundary vertex fewest edges away within `radius`.
fn closest_boundary_vert(pos: &[Vec3], adj: &Adj, bv: &[bool], initial: usize, radius: f64) -> Option<usize> {
    if bv[initial] {
        return Some(initial);
    }
    let p0 = pos[initial];
    let mut steps = vec![0i64; pos.len()];
    let mut best: Option<(usize, i64)> = None;
    flood(adj, &[initial], |from, to| {
        steps[to] = steps[from] + 1;
        if bv[to] && best.is_none_or(|(_, s)| steps[to] < s) {
            best = Some((to, steps[to]));
        }
        (p0 - pos[to]).len_sq() < radius * radius
    });
    best.map(|(v, _)| v)
}

/// `data_init_mesh` plus the deform-specific data and the falloff for one pass.
#[expect(clippy::too_many_arguments, reason = "one step of a Blender brush port, threading the stroke state as Blender does")]
fn init(pos: &[Vec3], normals: &[Vec3], adj: &Adj, bv: &[bool], initial: usize, radius: f64, o: &BoundaryOpts, curve: &dyn Fn(f64) -> f64, mask: &[f64]) -> Option<Boundary> {
    let nv = pos.len();
    let bvert = closest_boundary_vert(pos, adj, bv, initial, radius)?;
    // Blender checks the vertex under the cursor here (not the boundary vertex found).
    if !editable(adj, bv, initial) {
        return None;
    }
    let mut b = Boundary {
        initial_pos: pos[bvert],
        verts: vec![bvert],
        distance: [(bvert, 0.0)].into_iter().collect(),
        orig_vert: vec![NONE; nv],
        steps: vec![NONE; nv],
        max_steps: 0,
        strength: vec![0.0; nv],
        pivot_position: Vec3::ZERO,
        bend_pivot: Vec::new(),
        bend_axis: Vec::new(),
        slide_dir: Vec::new(),
        twist_pivot: Vec3::ZERO,
        twist_axis: Vec3::ZERO,
    };
    // indices_init_mesh: follow the boundary from bvert.
    {
        let (verts, distance) = (&mut b.verts, &mut b.distance);
        flood(adj, &[bvert], |from, to| {
            if !bv[to] {
                return false;
            }
            let d = distance.get(&from).copied().unwrap_or(0.0) + (pos[from] - pos[to]).len();
            verts.push(to);
            distance.entry(to).or_insert(d);
            editable(adj, bv, to)
        });
    }
    // edit_data_init_mesh: rings into the mesh until the walk from bvert passes the radius.
    let limit = radius * (1.0 + o.offset);
    let mut current: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
    for &v in &b.verts {
        b.orig_vert[v] = v as i64;
        b.steps[v] = 0;
        current.push_back(v);
    }
    let mut step = 0i64;
    let mut accum = 0.0;
    loop {
        if accum > limit || current.is_empty() {
            b.max_steps = step;
            break;
        }
        let mut next = std::collections::VecDeque::new();
        while let Some(from) = current.pop_front() {
            for &n in &adj.nb[from] {
                if b.steps[n] != NONE {
                    continue;
                }
                b.orig_vert[n] = b.orig_vert[from];
                b.steps[n] = b.steps[from] + 1;
                next.push_back(n);
                if b.orig_vert[from] == bvert as i64 {
                    b.pivot_position = pos[n];
                    accum += (pos[from] - b.pivot_position).len();
                }
            }
        }
        current = next;
        step += 1;
    }
    let last = |b: &Boundary, i: usize| b.steps[i] == b.max_steps;
    match o.deform {
        BoundaryDeform::Bend => {
            let (mut piv, mut axis) = (vec![Vec3::ZERO; nv], vec![Vec3::ZERO; nv]);
            for i in 0..nv {
                if !last(&b, i) {
                    continue;
                }
                let ov = b.orig_vert[i] as usize;
                axis[ov] = normalize((pos[ov] - pos[i]).cross(normals[i]));
                piv[ov] = pos[i];
            }
            for i in 0..nv {
                if b.steps[i] == NONE {
                    continue;
                }
                let ov = b.orig_vert[i] as usize;
                piv[i] = piv[ov];
                axis[i] = axis[ov];
            }
            b.bend_pivot = piv;
            b.bend_axis = axis;
        }
        BoundaryDeform::Expand => {
            let mut dir = vec![Vec3::ZERO; nv];
            for i in 0..nv {
                if !last(&b, i) {
                    continue;
                }
                let ov = b.orig_vert[i] as usize;
                dir[ov] = normalize(pos[ov] - pos[i]);
            }
            for i in 0..nv {
                if b.steps[i] == NONE {
                    continue;
                }
                dir[i] = dir[b.orig_vert[i] as usize];
            }
            b.slide_dir = dir;
        }
        BoundaryDeform::Twist => {
            let sum = b.verts.iter().fold(Vec3::ZERO, |a, &v| a + pos[v]);
            b.twist_pivot = sum * (1.0 / b.verts.len() as f64);
            b.twist_axis = normalize(b.pivot_position - b.initial_pos);
        }
        _ => {}
    }
    // init_falloff_mesh.
    for (i, &mk) in mask.iter().enumerate().take(nv) {
        if b.steps[i] != NONE {
            b.strength[i] = mk * curve_strength(curve, b.steps[i] as f64, b.max_steps as f64);
        }
        if b.orig_vert[i] == bvert as i64 || o.falloff == BoundaryFalloff::Constant {
            continue;
        }
        let bd = if b.orig_vert[i] == NONE { 0.0 } else { b.distance.get(&(b.orig_vert[i] as usize)).copied().unwrap_or(0.0) };
        let (fd, dir) = match o.falloff {
            BoundaryFalloff::Radius => (bd, 1.0),
            BoundaryFalloff::Loop | BoundaryFalloff::LoopInvert => {
                let div = (bd / radius) as i64;
                let m = bd % radius;
                let fd = if div % 2 == 0 { m } else { radius - m };
                let dir = if o.falloff == BoundaryFalloff::LoopInvert && ((div - 1) & 2) == 0 { -1.0 } else { 1.0 };
                (fd, dir)
            }
            BoundaryFalloff::Constant => unreachable!("constant falloff skips the boundary distance"),
        };
        b.strength[i] *= dir * curve_strength(curve, fd, radius);
    }
    Some(b)
}

/// `BKE_brush_curve_strength(brush, p, len)`: 0 from `len` on, else the curve at `p / len`.
fn curve_strength(curve: &dyn Fn(f64) -> f64, p: f64, len: f64) -> f64 {
    if p >= len {
        0.0
    } else {
        curve(p / len)
    }
}

/// What a stroke gives the brush.
pub(crate) struct Input<'a> {
    pub orig: &'a [Vec3],
    pub faces: &'a [SmallVec<[usize; 4]>],
    pub adj: &'a Adj,
    /// Stroke start on the surface and the vertex under it (Blender's active vertex).
    pub location: Vec3,
    pub active_vert: usize,
    pub radius: f64,
    pub symm: u8,
    /// 1 = free, 0 = frozen (mask, selection, auto-masking).
    pub mask: &'a [f64],
    /// Ctrl: bend and twist snap their angle to tenths of a half turn.
    pub invert: bool,
}

/// Runs one stroke: `grab_deltas[k]` is the drag at step `k` from the stroke start (the first
/// is zero); returns the new positions and how many symmetry passes found a boundary.
/// `first` is Blender's brush strength at the first step and `later` from the second on (they
/// differ by the symmetry feather, which Blender's first step does not apply yet).
pub(crate) fn boundary(inp: &Input, o: &BoundaryOpts, grab_deltas: &[Vec3], first: f64, later: f64, curve: &dyn Fn(f64) -> f64) -> (Vec<Vec3>, usize) {
    let nv = inp.orig.len();
    let bv = boundary_verts(nv, inp.faces);
    let normals = blender_vertex_normals(inp.orig, inp.faces);
    let mut cur = inp.orig.to_vec();
    let passes: Vec<u8> = (0..=inp.symm).filter(|&i| crate::sculpt_pose::symm_valid(i, inp.symm)).collect();
    let mut bounds: Vec<Option<Boundary>> = (0..passes.len()).map(|_| None).collect();
    let mut found = 0;
    for (k, d) in grab_deltas.iter().enumerate() {
        let strength = if k == 0 { first } else { later };
        for (pi, &area) in passes.iter().enumerate() {
            if k == 0 {
                // The pass's boundary, from the positions at its first step.
                let initial = if area == 0 {
                    Some(inp.active_vert)
                } else {
                    let loc = flip(cur[inp.active_vert], area);
                    let (lo, hi) = bbox(&cur);
                    let c = Vec3::new(loc.x.clamp(lo.x, hi.x), loc.y.clamp(lo.y, hi.y), loc.z.clamp(lo.z, hi.z));
                    // Blender searches the PBVH leaves within radius^2 (sic) of the point.
                    let r2 = inp.radius * inp.radius;
                    if (c - loc).len() > r2 {
                        None
                    } else {
                        nearest_vert(&cur, loc)
                    }
                };
                let nrm = if area == 0 && o.deform != BoundaryDeform::Smooth { normals.clone() } else { blender_vertex_normals(&cur, inp.faces) };
                bounds[pi] = initial.and_then(|v| init(&cur, &nrm, inp.adj, &bv, v, inp.radius, o, curve, inp.mask));
                if bounds[pi].is_some() {
                    found += 1;
                }
            }
            let Some(b) = &bounds[pi] else { continue };
            let loc = flip(inp.location, area);
            let gd = flip(*d, area);
            let disp = gd.dot(normalize(loc - b.pivot_position));
            let angle = |disp: f64| {
                let mut f = strength * disp / inp.radius;
                if inp.invert {
                    f = (f * 10.0).floor() / 10.0;
                }
                f * std::f64::consts::PI
            };
            let s = match o.deform {
                BoundaryDeform::Bend | BoundaryDeform::Twist => angle(disp),
                BoundaryDeform::Expand | BoundaryDeform::Inflate => strength * disp,
                BoundaryDeform::Grab | BoundaryDeform::Smooth => strength,
            };
            let factor = |v: usize| -> f64 {
                if b.steps[v] == NONE || !pivot_symmetry(inp.orig[v], b.initial_pos, inp.symm) {
                    0.0
                } else {
                    b.strength[v] * s
                }
            };
            if o.deform == BoundaryDeform::Smooth {
                let moves: Vec<(usize, Vec3)> = (0..nv)
                    .filter_map(|v| {
                        let f = factor(v);
                        if f == 0.0 {
                            return None;
                        }
                        let (mut sum, mut n) = (Vec3::ZERO, 0usize);
                        for &u in &inp.adj.nb[v] {
                            if b.steps[u] == b.steps[v] {
                                sum += cur[u];
                                n += 1;
                            }
                        }
                        if n == 0 {
                            return None;
                        }
                        let avg = sum / n as f64;
                        Some((v, cur[v] + (avg - cur[v]) * f))
                    })
                    .collect();
                for (v, p) in moves {
                    cur[v] = p;
                }
                continue;
            }
            for v in 0..nv {
                let f = factor(v);
                if f == 0.0 {
                    continue;
                }
                let p = inp.orig[v];
                cur[v] = match o.deform {
                    BoundaryDeform::Bend => m_apply(&axis_angle(b.bend_axis[v], f), p - b.bend_pivot[v]) + b.bend_pivot[v],
                    BoundaryDeform::Expand => p + b.slide_dir[v] * f,
                    BoundaryDeform::Inflate => p + normals[v] * f,
                    BoundaryDeform::Grab => p + gd * f,
                    BoundaryDeform::Twist => m_apply(&axis_angle(b.twist_axis, f), p - b.twist_pivot) + b.twist_pivot,
                    BoundaryDeform::Smooth => unreachable!("smooth is handled above"),
                };
            }
        }
    }
    (cur, found)
}

fn bbox(pos: &[Vec3]) -> (Vec3, Vec3) {
    let mut lo = Vec3::new(f64::MAX, f64::MAX, f64::MAX);
    let mut hi = Vec3::new(f64::MIN, f64::MIN, f64::MIN);
    for p in pos {
        lo = Vec3::new(lo.x.fmin(p.x), lo.y.fmin(p.y), lo.z.fmin(p.z));
        hi = Vec3::new(hi.x.fmax(p.x), hi.y.fmax(p.y), hi.z.fmax(p.z));
    }
    (lo, hi)
}
