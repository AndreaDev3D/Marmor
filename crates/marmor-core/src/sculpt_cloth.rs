//! Blender 5.1's Cloth brush (`editors/sculpt_paint/mesh/sculpt_cloth.cc`), ported.
//!
//! The brush runs a small position-based cloth simulation on the mesh while the stroke goes on.
//! Every mesh edge, and every pair of neighbours of a vertex, becomes a length constraint at its
//! stroke-start length; each stroke step the brush adds forces (or moves deformation targets),
//! the constraints are relaxed five times in order, and the vertices move by their accelerated
//! velocity (Verlet, time step 0.01, damped). Vertices farther than `radius * (1 + sim_limit)`
//! from the simulation centre are not simulated; a smoothstep blends the simulated region into
//! the rest over its outer `sim_falloff` part.
//!
//! As in Blender the first step of a stroke only builds the simulation (it needs a direction),
//! so a stroke of n points simulates n - 1 steps; every result is deterministic (one fixed
//! iteration count, constraints in Blender's creation order). Blender works in single precision,
//! Marmor in f64. Collisions with other objects (Blender's Collision modifiers) do not apply to a
//! single part, and the normals stay those of the stroke start, as in a scripted Blender stroke
//! (Blender refreshes them only when the viewport redraws).

use crate::math::Vec3;
use crate::sculpt_pose::{flip, symm_valid, symmetry_feather, Adj};
use smallvec::SmallVec;
use std::collections::HashSet;

const ITERATIONS: usize = 5;
const DISPLACEMENT_FACTOR: f64 = 0.6;
const TIME_STEP: f64 = 0.01;
const SNAKEHOOK_STRENGTH: f64 = 0.35;
const GRAB_STRENGTH: f64 = 0.1;

/// What the brush does (Blender's Cloth Deformation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClothDeform {
    #[default]
    Drag,
    Push,
    PinchPoint,
    PinchPerpendicular,
    Inflate,
    Grab,
    Expand,
    SnakeHook,
}

impl ClothDeform {
    pub fn parse(s: &str) -> Result<ClothDeform, String> {
        Ok(match s.to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "drag" => ClothDeform::Drag,
            "push" => ClothDeform::Push,
            "pinch_point" | "pinch" => ClothDeform::PinchPoint,
            "pinch_perpendicular" | "pinch_folds" => ClothDeform::PinchPerpendicular,
            "inflate" => ClothDeform::Inflate,
            "grab" => ClothDeform::Grab,
            "expand" | "expand_contract" => ClothDeform::Expand,
            "snake_hook" => ClothDeform::SnakeHook,
            o => return Err(format!("unknown cloth deform \"{o}\" (drag, push, pinch_point, pinch_perpendicular, inflate, grab, expand, snake_hook)")),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            ClothDeform::Drag => "drag",
            ClothDeform::Push => "push",
            ClothDeform::PinchPoint => "pinch_point",
            ClothDeform::PinchPerpendicular => "pinch_perpendicular",
            ClothDeform::Inflate => "inflate",
            ClothDeform::Grab => "grab",
            ClothDeform::Expand => "expand",
            ClothDeform::SnakeHook => "snake_hook",
        }
    }

    /// Grab and snake hook move deformation targets instead of applying forces.
    fn deforms(self) -> bool {
        matches!(self, ClothDeform::Grab | ClothDeform::SnakeHook)
    }
}

/// Blender's Force Falloff: by the distance to the brush centre or to a plane across the drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClothForceFalloff {
    #[default]
    Radial,
    Plane,
}

impl ClothForceFalloff {
    pub fn parse(s: &str) -> Result<ClothForceFalloff, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "radial" => ClothForceFalloff::Radial,
            "plane" => ClothForceFalloff::Plane,
            o => return Err(format!("unknown cloth force falloff \"{o}\" (radial, plane)")),
        })
    }
}

/// Blender's Simulation Area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClothArea {
    /// Around the stroke start, fixed for the stroke.
    Local,
    /// The whole part.
    Global,
    /// Around the brush, following it.
    #[default]
    Dynamic,
}

impl ClothArea {
    pub fn parse(s: &str) -> Result<ClothArea, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "local" => ClothArea::Local,
            "global" => ClothArea::Global,
            "dynamic" => ClothArea::Dynamic,
            o => return Err(format!("unknown cloth simulation area \"{o}\" (local, global, dynamic)")),
        })
    }
}

/// The Cloth brush's options. `None` takes the value of Blender's Essentials brush for the
/// deform type (Drag Cloth, Push Cloth, Pinch Point Cloth, Pinch Folds Cloth, Inflate Cloth,
/// Grab Cloth, Expand/Contract Cloth; snake hook as Drag Cloth).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClothOpts {
    pub deform: ClothDeform,
    pub force_falloff: Option<ClothForceFalloff>,
    pub area: Option<ClothArea>,
    /// Simulation Limit: the simulated region reaches `radius * (1 + sim_limit)`.
    pub sim_limit: Option<f64>,
    /// Simulation Falloff: the outer part of the limit where the simulation fades out (0..1).
    pub sim_falloff: Option<f64>,
    pub mass: Option<f64>,
    pub damping: Option<f64>,
    /// Soft Body Plasticity: pull back toward the stroke-start shape (0..1).
    pub softbody: Option<f64>,
    /// Pin Simulation Boundary (local and global areas).
    pub pin_boundary: bool,
}

/// The options with every default filled in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClothResolved {
    pub deform: ClothDeform,
    pub force_falloff: ClothForceFalloff,
    pub area: ClothArea,
    pub sim_limit: f64,
    pub sim_falloff: f64,
    pub mass: f64,
    pub damping: f64,
    pub softbody: f64,
    pub pin_boundary: bool,
}

impl ClothOpts {
    pub fn resolve(&self) -> ClothResolved {
        use ClothDeform as D;
        let d = self.deform;
        let (area, limit, damping, softbody) = match d {
            D::Grab => (ClothArea::Local, 5.0, 0.6, 0.0),
            D::Push => (ClothArea::Dynamic, 2.5, 0.01, 0.3),
            D::PinchPoint => (ClothArea::Dynamic, 3.5, 0.01, 0.4),
            D::PinchPerpendicular => (ClothArea::Dynamic, 2.5, 0.01, 0.4),
            D::Inflate | D::Expand => (ClothArea::Dynamic, 2.5, 0.4, 0.0),
            D::Drag | D::SnakeHook => (ClothArea::Dynamic, 2.5, 0.01, 0.5),
        };
        ClothResolved {
            deform: d,
            force_falloff: self.force_falloff.unwrap_or_default(),
            area: self.area.unwrap_or(area),
            sim_limit: self.sim_limit.unwrap_or(limit),
            sim_falloff: self.sim_falloff.unwrap_or(0.75),
            mass: self.mass.unwrap_or(1.0),
            damping: self.damping.unwrap_or(damping),
            softbody: self.softbody.unwrap_or(softbody),
            pin_boundary: self.pin_boundary,
        }
    }
}

/// Blender's Essentials strength and falloff preset for a deform type: (strength, sharp curve).
pub fn essentials_strength(d: ClothDeform) -> (f64, bool) {
    match d {
        ClothDeform::Push => (0.849_303_901_195_526_1, true),
        ClothDeform::PinchPoint | ClothDeform::Inflate => (0.3, false),
        ClothDeform::PinchPerpendicular => (0.5, false),
        ClothDeform::Grab => (1.0, false),
        ClothDeform::Expand | ClothDeform::Drag | ClothDeform::SnakeHook => (0.6, false),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Structural,
    Softbody,
    Pin,
    Deformation,
}

struct Constraint {
    a: usize,
    b: usize,
    kind: Kind,
    length: f64,
    strength: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeState {
    Uninitialized,
    Active,
    Inactive,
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

fn smoothstep_weight(distance: f64, radius_inv: f64) -> f64 {
    let p = 1.0 - distance * radius_inv;
    (3.0 * p * p - 2.0 * p * p * p).clamp(0.0, 1.0)
}

pub(crate) struct Input<'a> {
    /// Positions when the stroke starts.
    pub orig: &'a [Vec3],
    pub faces: &'a [SmallVec<[usize; 4]>],
    pub adj: &'a Adj,
    pub radius: f64,
    pub symm: u8,
    /// Per-vertex factor (sculpt mask and auto-masking; 1 = free).
    pub mask: &'a [f64],
    pub invert: bool,
    /// Which way counts as "front" for the area normal (Blender: the view direction).
    pub view: Vec3,
}

struct Sim<'a> {
    inp: &'a Input<'a>,
    o: ClothResolved,
    init: Vec<Vec3>,
    pos: Vec<Vec3>,
    prev: Vec<Vec3>,
    acc: Vec<Vec3>,
    tweak: Vec<f64>,
    deformation_pos: Vec<Vec3>,
    deformation_strength: Vec<f64>,
    softbody_pos: Vec<Vec3>,
    constraints: Vec<Constraint>,
    state: NodeState,
    normals: Vec<Vec3>,
    curve: &'a dyn Fn(f64) -> f64,
    /// The current step's radius (Blender's `cache.radius`; `inp.radius` is `initial_radius`).
    radius: f64,
}

impl Sim<'_> {
    /// `cloth_brush_simulation_falloff_get`.
    fn sim_falloff(&self, radius: f64, location: Vec3, co: Vec3) -> f64 {
        if self.o.area == ClothArea::Global {
            return 1.0;
        }
        let distance = (location - co).len();
        let limit = radius + radius * self.o.sim_limit;
        let falloff = radius + radius * self.o.sim_limit * self.o.sim_falloff;
        if distance > limit {
            return 0.0;
        }
        if distance < falloff || limit <= falloff {
            return 1.0;
        }
        let p = 1.0 - (distance - falloff) / (limit - falloff);
        3.0 * p * p - 2.0 * p * p * p
    }

    /// `BKE_brush_curve_strength`.
    fn curve_strength(&self, p: f64, len: f64) -> f64 {
        if p >= len {
            0.0
        } else {
            (self.curve)(p / len)
        }
    }

    fn add(&mut self, a: usize, b: usize, kind: Kind, strength: f64) {
        let length = if kind == Kind::Structural { (self.init[a] - self.init[b]).len() } else { 0.0 };
        self.constraints.push(Constraint { a, b, kind, length, strength });
    }

    /// `ensure_nodes_constraints` / `add_constraints_for_verts` for the one node (the part).
    fn ensure_constraints(&mut self, sim_location: Vec3, sim_radius: f64, location_symm: Vec3) {
        let r = self.inp.radius;
        let pin = self.o.pin_boundary && self.o.area != ClothArea::Dynamic;
        let plane = self.o.force_falloff == ClothForceFalloff::Plane;
        let radius_sq = if self.o.deform.deforms() { r * r } else { 0.0 };
        let sim_radius_sq = if self.o.area == ClothArea::Local { sim_radius * sim_radius } else { f64::MAX };
        let mut created: HashSet<(usize, usize)> = HashSet::new();
        let key = |a: usize, b: usize| (a.min(b), a.max(b));
        for v in 0..self.init.len() {
            let len_sq = (self.init[v] - sim_location).len_sq();
            if len_sq < sim_radius_sq {
                if self.o.softbody > 0.0 {
                    self.add(v, v, Kind::Softbody, 1.0);
                }
                let nb = self.inp.adj.nb[v].clone();
                for &n in &nb {
                    if created.insert(key(v, n)) {
                        self.add(v, n, Kind::Structural, 1.0);
                    }
                }
                for &a in &nb {
                    for &b in &nb {
                        if a != b && created.insert(key(a, b)) {
                            self.add(a, b, Kind::Structural, 1.0);
                        }
                    }
                }
            }
            match self.o.deform {
                ClothDeform::Grab => {
                    if plane {
                        self.add(v, v, Kind::Deformation, GRAB_STRENGTH);
                    } else if len_sq < radius_sq {
                        let fade = self.curve_strength(len_sq.sqrt(), self.radius);
                        self.add(v, v, Kind::Deformation, fade * GRAB_STRENGTH);
                    }
                }
                ClothDeform::SnakeHook => self.add(v, v, Kind::Deformation, SNAKEHOOK_STRENGTH),
                _ => {}
            }
            if pin {
                let f = self.sim_falloff(r, location_symm, self.init[v]);
                if f < 1.0 {
                    self.add(v, v, Kind::Pin, 1.0 - f);
                }
            }
        }
    }

    /// Area normal and centre over the vertices within half the radius of `location`
    /// (Blender's `calc_area_normal_and_center`, normal radius factor 0.5).
    fn area(&self, location: Vec3, view: Vec3) -> (Option<Vec3>, Option<Vec3>) {
        let nr = self.radius * 0.5;
        let (nr_sq, inv) = (nr * nr, 1.0 / nr);
        let mut nos = [Vec3::ZERO; 2];
        let mut cos = [Vec3::ZERO; 2];
        let mut count = [0usize; 2];
        for (v, p) in self.pos.iter().enumerate() {
            let d_sq = (*p - location).len_sq();
            if d_sq > nr_sq {
                continue;
            }
            let n = self.normals[v];
            let d = d_sq.sqrt();
            let fi = usize::from(view.dot(n) <= 0.0);
            let af = smoothstep_weight(d, inv);
            cos[fi] += location + (*p - location) * (1.0 - af);
            count[fi] += 1;
            nos[fi] += n * af;
        }
        let normal = (0..2).find_map(|i| (count[i] != 0 && nos[i] != Vec3::ZERO).then(|| normalize(nos[i])));
        let center = (0..2).find_map(|i| (count[i] != 0).then(|| cos[i] / count[i] as f64));
        (normal, center)
    }
}

/// One step's brush state for one symmetry pass (Blender's StrokeCache `*_symm` values).
struct Step {
    location: Vec3,
    last_location: Vec3,
    grab_delta: Vec3,
    initial_location: Vec3,
    view: Vec3,
}

/// Runs a cloth stroke: every point is one step (the brush location; Blender: the surface under
/// the cursor), `initial` the stroke start on the surface (the centre of a local simulation
/// area). `strength` is Blender's brush strength (0..1); `steps` per point the pressure term of
/// the strength and the radius; `curve` the falloff preset. Returns the new positions.
pub(crate) fn cloth(inp: &Input, o: &ClothResolved, points: &[Vec3], steps: &[(f64, f64)], initial: Vec3, strength: f64, curve: &dyn Fn(f64) -> f64) -> Vec<Vec3> {
    let nv = inp.orig.len();
    let flip_sign = if inp.invert { -1.0 } else { 1.0 };
    // brush_strength() for the cloth brush (overlap 1 in a scripted stroke), with the pressure
    // term and the symmetry feather at the step's location and radius.
    let bstrength = |loc: Vec3, (pf, radius): (f64, f64)| {
        let feather = symmetry_feather(loc, radius, inp.symm);
        match o.deform {
            ClothDeform::Grab | ClothDeform::SnakeHook => strength * feather * pf,
            ClothDeform::Expand => 0.1 * strength * strength * flip_sign * feather * pf,
            _ => 10.0 * strength * strength * flip_sign * feather * pf,
        }
    };
    let mut sim = Sim {
        inp,
        o: *o,
        init: inp.orig.to_vec(),
        pos: inp.orig.to_vec(),
        prev: inp.orig.to_vec(),
        acc: vec![Vec3::ZERO; nv],
        tweak: vec![0.0; nv],
        deformation_pos: if o.deform.deforms() { inp.orig.to_vec() } else { Vec::new() },
        deformation_strength: vec![1.0; nv],
        softbody_pos: inp.orig.to_vec(),
        constraints: Vec::new(),
        state: NodeState::Uninitialized,
        normals: crate::sculpt_boundary::blender_vertex_normals(inp.orig, inp.faces),
        curve,
        radius: inp.radius,
    };
    // Brush locations and drags per step (Blender's stroke_cache_update and
    // sculpt_update_brush_delta): grab and snake hook read the location only at the first step;
    // grab stays there, snake hook moves by the previous step's drag.
    let n = points.len();
    let mut locs: Vec<Vec3> = Vec::with_capacity(n);
    let mut deltas: Vec<Vec3> = Vec::with_capacity(n);
    for k in 0..n {
        let gd = if k == 0 {
            Vec3::ZERO
        } else if o.deform == ClothDeform::Grab {
            points[k] - points[0]
        } else {
            points[k] - points[k - 1]
        };
        let loc = match o.deform {
            ClothDeform::Grab => points[0],
            ClothDeform::SnakeHook if k > 0 => locs[k - 1] + deltas[k - 1],
            _ => points[k],
        };
        locs.push(loc);
        deltas.push(gd);
    }
    let r = inp.radius;
    let limit_r = r + r * o.sim_limit;
    let mut sculpt_normal = Vec3::ZERO;
    let mut last_center = Vec3::ZERO;
    for k in 0..n {
        sim.radius = steps[k].1;
        let bstrength = bstrength(locs[k], steps[k]);
        for i in 0..=inp.symm {
            if !symm_valid(i, inp.symm) {
                continue;
            }
            let st = Step {
                location: flip(locs[k], i),
                last_location: if k > 0 { flip(locs[k - 1], i) } else { Vec3::ZERO },
                grab_delta: flip(deltas[k], i),
                initial_location: flip(initial, i),
                view: flip(inp.view, i),
            };
            let sim_location = if o.area == ClothArea::Local { st.initial_location } else { st.location };
            // The brush's nodes (`brush_affected_nodes_gather`): the part, if its bounds reach
            // the simulation sphere.
            let in_area = match o.area {
                ClothArea::Global => true,
                ClothArea::Local => bounds_dist_sq(&sim.pos, st.initial_location) <= limit_r * limit_r,
                ClothArea::Dynamic => bounds_dist_sq(&sim.pos, st.location) <= (sim.radius * (1.0 + o.sim_limit)).powi(2),
            };
            if !in_area {
                continue;
            }
            // update_sculpt_normal: computed on the main pass, mirrored on the others.
            if i == 0 {
                sculpt_normal = sim.area(st.location, st.view).0.unwrap_or(Vec3::ZERO);
            }
            let sculpt_normal_symm = flip(sculpt_normal, i);
            if k == 0 {
                // The first step of a pass only builds the constraints (local area) and does
                // not simulate.
                if o.area == ClothArea::Local && sim.state == NodeState::Uninitialized {
                    sim.ensure_constraints(sim_location, limit_r, st.location);
                }
                continue;
            }
            if sim.state == NodeState::Uninitialized {
                sim.ensure_constraints(sim_location, limit_r, st.location);
            }
            sim.state = NodeState::Active;
            apply_brush_forces(&mut sim, &st, i, sim_location, sculpt_normal_symm, bstrength, &mut sculpt_normal, &mut last_center);
            simulation_step(&mut sim, sim_location);
            sim.state = NodeState::Inactive;
        }
    }
    sim.pos
}

/// Squared distance from `p` to the bounding box of `pos` (0 inside).
fn bounds_dist_sq(pos: &[Vec3], p: Vec3) -> f64 {
    let (mut lo, mut hi) = (Vec3::splat(f64::MAX), Vec3::splat(f64::MIN));
    for q in pos {
        lo = lo.min(*q);
        hi = hi.max(*q);
    }
    let c = p.max(lo).min(hi);
    (p - c).len_sq()
}

#[expect(clippy::too_many_arguments, reason = "one step of a Blender brush port, threading the stroke state as Blender does")]
fn apply_brush_forces(sim: &mut Sim, st: &Step, pass: u8, sim_location: Vec3, sculpt_normal_symm: Vec3, bstrength: f64, sculpt_normal: &mut Vec3, last_center: &mut Vec3) {
    let o = sim.o;
    let r = sim.radius;
    if st.grab_delta == Vec3::ZERO {
        return;
    }
    let grab_delta = normalize(st.grab_delta);
    let offset = if o.deform == ClothDeform::Push { sculpt_normal_symm * r * 2.0 } else { Vec3::ZERO };
    let plane = o.force_falloff == ClothForceFalloff::Plane;
    let mut x_axis = Vec3::ZERO;
    let mut z_axis = Vec3::ZERO;
    let mut area_co = Vec3::ZERO;
    if o.deform == ClothDeform::PinchPerpendicular || plane {
        // calc_brush_plane: the area plane on the main pass, mirrored on the others.
        let area_no = if pass == 0 {
            let (no, co) = sim.area(st.location, st.view);
            let no = no.unwrap_or(Vec3::ZERO);
            *sculpt_normal = no;
            *last_center = co.unwrap_or(st.location);
            no
        } else {
            flip(*sculpt_normal, pass)
        };
        area_co = flip(*last_center, pass);
        let x = area_no.cross(st.grab_delta);
        // normalize_m4 normalizes the axes; the forces normalize them again.
        x_axis = normalize(normalize(x));
        z_axis = normalize(normalize(area_no));
    }
    if o.deform.deforms() {
        sim.deformation_strength.iter_mut().for_each(|s| *s = 0.0);
    }
    let falloff_plane = plane.then_some((grab_delta, area_co));
    let mass_inv = 1.0 / sim.o.mass;
    for v in 0..sim.pos.len() {
        let position = sim.pos[v];
        let current = if o.deform == ClothDeform::Grab { sim.init[v] } else { position };
        let mut f = sim.inp.mask[v];
        f *= sim.sim_falloff(r, sim_location, position);
        let distance = match falloff_plane {
            Some((n, c)) => (n.dot(current) - n.dot(c)).abs(),
            None => (current - st.location).len(),
        };
        if distance >= r {
            f = 0.0;
        }
        f *= sim.curve_strength(distance, r);
        f *= bstrength;
        let force = match o.deform {
            ClothDeform::Drag => normalize(st.location - st.last_location) * f,
            ClothDeform::Push => -offset * f,
            ClothDeform::Grab => {
                sim.deformation_pos[v] = sim.init[v] + st.grab_delta * f;
                sim.deformation_strength[v] = if plane { f.clamp(0.0, 1.0) } else { 1.0 };
                continue;
            }
            ClothDeform::SnakeHook => {
                sim.deformation_pos[v] = position + st.grab_delta * f;
                sim.deformation_strength[v] = f;
                continue;
            }
            ClothDeform::PinchPoint => {
                let dir = match falloff_plane {
                    Some((n, c)) => normalize(n * -(n.dot(position) - n.dot(c))),
                    None => normalize(st.location - position),
                };
                dir * f
            }
            ClothDeform::PinchPerpendicular => {
                let dc = normalize(st.location - position);
                (x_axis * dc.dot(x_axis) + z_axis * dc.dot(z_axis)) * f
            }
            ClothDeform::Inflate => sim.normals[v] * f,
            ClothDeform::Expand => {
                sim.tweak[v] += f * 0.01;
                continue;
            }
        };
        sim.acc[v] += force * mass_inv;
    }
}

/// `do_simulation_step`: relax the constraints, then move the vertices.
fn simulation_step(sim: &mut Sim, sim_location: Vec3) {
    let r = sim.radius;
    let nv = sim.pos.len();
    // calc_constraint_factors.
    let factors: Vec<f64> = (0..nv).map(|v| sim.inp.mask[v] * sim.sim_falloff(r, sim_location, sim.init[v])).collect();
    let plasticity = sim.o.softbody;
    for _ in 0..ITERATIONS {
        for c in &sim.constraints {
            let (a, b) = (c.a, c.b);
            let pa = sim.pos[a];
            let pb = match c.kind {
                Kind::Structural => sim.pos[b],
                Kind::Softbody => sim.softbody_pos[a],
                Kind::Pin => sim.init[a],
                Kind::Deformation => sim.deformation_pos[a],
            };
            let v1_to_v2 = pb - pa;
            let current = v1_to_v2.len();
            let constraint_distance = c.length + sim.tweak[a] * 0.5 + sim.tweak[b] * 0.5;
            let correction = if current > 0.0 { v1_to_v2 * (DISPLACEMENT_FACTOR * (1.0 - constraint_distance / current)) } else { v1_to_v2 * DISPLACEMENT_FACTOR };
            let half = correction * 0.5;
            let (fa, fb) = (factors[a], factors[b]);
            let ds = if c.kind == Kind::Deformation { (sim.deformation_strength[a] + sim.deformation_strength[b]) * 0.5 } else { 1.0 };
            if c.kind == Kind::Softbody {
                sim.pos[a] += half * (fa * c.strength * plasticity);
                sim.softbody_pos[a] += half * (-fa * c.strength * (1.0 - plasticity));
            } else {
                sim.pos[a] += half * (fa * c.strength * ds);
                if a != b {
                    sim.pos[b] += half * (-fb * c.strength * ds);
                }
            }
        }
    }
    // solve_verts_simulation.
    for v in 0..nv {
        let f = sim.inp.mask[v];
        let diff = sim.pos[v] - sim.prev[v];
        sim.prev[v] = sim.pos[v];
        sim.pos[v] += sim.acc[v] * (f * TIME_STEP);
        let fd = f * (1.0 - sim.o.damping) * sim.sim_falloff(r, sim_location, sim.init[v]);
        sim.pos[v] += diff * fd;
        sim.acc[v] = Vec3::ZERO;
    }
}
