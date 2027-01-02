//! Curve geometry (parity backlog C2): tubes and sweeps with a radius per point, a taper curve,
//! tilt per point, half fill, and ribbons (an open profile swept into an open-surface part).
//!
//! Rings come from [`crate::primitives::add_sweep_rings`] (parallel-transport frames, miter
//! joints, refusal of folds); this module only decides each ring's size and roll. An open path
//! whose radius reaches 0 at an end closes in a point (a taper to a tip).

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::primitives::{add_sweep_rings, add_tube_cap, TubeCap};
use smallvec::SmallVec;
use std::f64::consts::PI;

/// Most path points a curve-geometry sweep accepts.
pub const MAX_SWEEP_POINTS: usize = 4096;

/// A value along a path: one number, one number per path point, or a curve of values spread
/// evenly over the path's length (or given as `(t, value)` pairs with `t` from 0 to 1).
#[derive(Debug, Clone, PartialEq)]
pub enum Along {
    Const(f64),
    /// One value per path point (same count as the path).
    PerPoint(Vec<f64>),
    /// `(t, value)` samples, `t` ascending in 0..=1, interpolated linearly by length fraction.
    Curve(Vec<(f64, f64)>),
}

impl Along {
    /// Values spread evenly from t = 0 to t = 1.
    pub fn even(values: &[f64]) -> Self {
        if values.len() == 1 {
            return Self::Const(values[0]);
        }
        let n = values.len().max(2) - 1;
        Self::Curve(values.iter().enumerate().map(|(i, &v)| (i as f64 / n as f64, v)).collect())
    }

    fn check(&self, what: &str) -> Result<(), String> {
        let ok = match self {
            Self::Const(v) => v.is_finite(),
            Self::PerPoint(v) => v.iter().all(|x| x.is_finite()),
            Self::Curve(c) => {
                c.len() >= 2
                    && c.iter().all(|(t, v)| t.is_finite() && v.is_finite())
                    && c.windows(2).all(|w| w[1].0 > w[0].0)
                    && c[0].0 <= 1e-12
                    && c[c.len() - 1].0 >= 1.0 - 1e-12
            }
        };
        if ok {
            Ok(())
        } else {
            Err(format!("{what}: values must be finite; a curve needs >= 2 (t, value) pairs with t rising from 0 to 1"))
        }
    }

    /// The value at path point `i`, which lies at length fraction `t`.
    fn at(&self, i: usize, t: f64) -> f64 {
        match self {
            Self::Const(v) => *v,
            Self::PerPoint(v) => v[i],
            Self::Curve(c) => {
                let k = c.partition_point(|&(ct, _)| ct <= t).clamp(1, c.len() - 1);
                let ((t0, v0), (t1, v1)) = (c[k - 1], c[k]);
                if t1 > t0 {
                    v0 + (v1 - v0) * ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
                } else {
                    v1
                }
            }
        }
    }
}

/// How each ring along the path is sized and rolled.
#[derive(Debug, Clone)]
pub struct CurveShape {
    /// Size factor: the tube radius, or the profile scale of a sweep.
    pub radius: Along,
    /// Multiplier along the path (Blender's taper curve).
    pub taper: Along,
    /// Roll of the cross-section about the path, degrees (Blender's tilt).
    pub tilt_deg: Along,
    /// Extra roll growing linearly from 0 at the start to this at the end, degrees.
    pub twist_deg: f64,
    /// How the cross-section turns the corners of a poly path.
    pub corners: Corners,
}

/// How a sweep turns the corners of a poly path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Corners {
    /// Marmor's default: the section is stretched onto the mitre plane, so both runs keep their
    /// exact cross-section up to the joint (constant wall thickness).
    #[default]
    Mitre,
    /// Blender's: the unscaled section placed square to the bisector of the turn, in Blender's
    /// minimum-twist frames (the corner is thinner than the runs by cos(turn / 2)). Vertex sets
    /// match a Blender curve with the same bevel.
    Blender,
}

impl Corners {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mitre" | "miter" => Ok(Self::Mitre),
            "blender" => Ok(Self::Blender),
            o => Err(format!("corners must be \"mitre\" or \"blender\" (got '{o}')")),
        }
    }
}

/// Rings for [`Corners::Blender`]: each section in Blender's bevel-list frame at its point, with
/// the axes [`add_sweep_rings`] uses (on a path along +X, section x along -Y and y along -Z).
fn blender_rings(m: &mut PolyMesh, path: &[Vec3], closed: bool, what: &str, section: &dyn Fn(usize) -> Vec<(f64, f64)>) -> Result<Vec<Vec<usize>>, String> {
    let frames = crate::deformers::blender_path_frames(path, &[], &[], closed, None);
    if frames.len() != path.len() {
        return Err(format!("{what} path contains duplicate adjacent points"));
    }
    Ok(frames
        .iter()
        .enumerate()
        .map(|(i, f)| section(i).into_iter().map(|(x, y)| m.add_vert(f.pos - f.x_axis * x - f.y_axis * y)).collect())
        .collect())
}

fn rings_for(m: &mut PolyMesh, path: &[Vec3], closed: bool, up: Vec3, what: &str, corners: Corners, section: &dyn Fn(usize) -> Vec<(f64, f64)>) -> Result<Vec<Vec<usize>>, String> {
    match corners {
        Corners::Mitre => add_sweep_rings(m, path, closed, up, what, section),
        Corners::Blender => blender_rings(m, path, closed, what, section),
    }
}

impl Default for CurveShape {
    fn default() -> Self {
        Self { radius: Along::Const(1.0), taper: Along::Const(1.0), tilt_deg: Along::Const(0.0), twist_deg: 0.0, corners: Corners::Mitre }
    }
}

/// Length fraction (0..=1) of every path point; a closed path's points stop short of 1.
fn length_fractions(path: &[Vec3], closed: bool) -> Vec<f64> {
    let n = path.len();
    let mut acc = vec![0.0; n];
    for i in 1..n {
        acc[i] = acc[i - 1] + (path[i] - path[i - 1]).len();
    }
    let total = acc[n - 1] + if closed { (path[0] - path[n - 1]).len() } else { 0.0 };
    if total <= 0.0 {
        return acc;
    }
    acc.iter().map(|a| a / total).collect()
}

/// (scale, roll in radians) at every path point.
fn ring_params(path: &[Vec3], closed: bool, shape: &CurveShape, what: &str) -> Result<Vec<(f64, f64)>, String> {
    let n = path.len();
    for (name, a) in [("radius", &shape.radius), ("taper", &shape.taper), ("tilt", &shape.tilt_deg)] {
        a.check(&format!("{what}: {name}"))?;
        if let Along::PerPoint(v) = a {
            if v.len() != n {
                return Err(format!("{what}: {name} has {} values for {n} path points", v.len()));
            }
        }
    }
    if !shape.twist_deg.is_finite() {
        return Err(format!("{what}: twist must be finite"));
    }
    if closed && (shape.twist_deg / 360.0 - (shape.twist_deg / 360.0).round()).abs() > 1e-9 {
        return Err(format!(
            "{what}: a closed path needs a twist in whole turns (a multiple of 360, got {}) so the ends meet",
            shape.twist_deg
        ));
    }
    let ts = length_fractions(path, closed);
    let mut out = Vec::with_capacity(n);
    for (i, &t) in ts.iter().enumerate() {
        let s = shape.radius.at(i, t) * shape.taper.at(i, t);
        if s < 0.0 {
            return Err(format!("{what}: radius x taper is negative ({s}) at path point {i}"));
        }
        let roll = (shape.tilt_deg.at(i, t) + shape.twist_deg * t).to_radians();
        out.push((s, roll));
    }
    // Size 0 is allowed only at the two ends of an open path (a tip).
    let tiny = |s: f64| s <= 1e-9;
    for (i, &(s, _)) in out.iter().enumerate() {
        let end = !closed && (i == 0 || i + 1 == n);
        if tiny(s) && !end {
            return Err(format!(
                "{what}: radius reaches 0 at path point {i}; only the ends of an open path may taper to a point"
            ));
        }
    }
    if out.iter().all(|&(s, _)| tiny(s)) {
        return Err(format!("{what}: radius is 0 everywhere"));
    }
    Ok(out)
}

fn rotate_scale(p: &[(f64, f64)], scale: f64, roll: f64, height: f64) -> Vec<(f64, f64)> {
    let (s, c) = roll.fsin_cos();
    p.iter().map(|&(x, y)| {
        let y = y * height;
        ((x * c - y * s) * scale, (x * s + y * c) * scale)
    }).collect()
}

/// Cross-section fill of a tube (Blender's 3D-curve fill mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TubeFill {
    /// The whole round section.
    Full,
    /// Half of the round section closed by a flat face through the path (a D-shaped solid). The
    /// round side faces +Z where the path starts (unless the path starts vertical).
    Half,
}

/// Sweep a closed `profile` along `path` with per-point size and roll, into a closed solid.
/// Open-path ends get flat caps (or a tip where the size is 0). `up` seeds the first frame.
#[expect(clippy::too_many_arguments, reason = "internal builder shared by tube and sweep")]
fn sweep_solid(
    profile: &[(f64, f64)],
    path: &[Vec3],
    closed: bool,
    params: &[(f64, f64)],
    height: Option<&[f64]>,
    up: Vec3,
    tag: &str,
    caps: Option<(TubeCap, TubeCap, f64, f64)>,
    corners: Corners,
    rev: bool,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let n = path.len();
    let np = profile.len();
    let mut m = PolyMesh::new();
    // A tip ring is built at a tiny size (so frames and miters stay defined) and then replaced
    // by one apex vertex.
    let rings = rings_for(&mut m, path, closed, up, tag, corners, &|i| {
        let (s, roll) = params[i];
        rotate_scale(profile, s.fmax(1e-9), roll, height.map_or(1.0, |values| values[i]))
    })?;
    let seg_count = if closed { n } else { n - 1 };
    let tip = |i: usize| !closed && params[i].0 <= 1e-9;
    let apex: Vec<Option<usize>> = (0..n).map(|i| tip(i).then(|| m.add_vert(path[i]))).collect();
    let vid = |i: usize, j: usize| apex[i].unwrap_or(rings[i][j % np]);
    // Blender's bevelled-curve / bevel-object UVs: U = path point / (points - 1) (a closed
    // path: / points), V = profile point / profile points in the profile's given order (`rev`:
    // the rings run the other way), the seams taking 1.
    let pair = |j: usize| if rev { crate::gen_uvs::reversed_pair(j, np) } else { (j, j + 1) };
    let cap_k = |j: usize| if rev { np - 1 - j } else { j };
    for i in 0..seg_count {
        let ni = (i + 1) % n;
        for j in 0..np {
            let (bj, bn) = pair(j);
            let uv = |a: usize, b: usize| crate::gen_uvs::surf(a, seg_count, b, np);
            let f = [vid(i, j), vid(ni, j), vid(ni, j + 1), vid(i, j + 1)];
            let fu = [uv(i, bj), uv(i + 1, bj), uv(i + 1, bn), uv(i, bn)];
            let mut f2: SmallVec<[usize; 4]> = SmallVec::new();
            let mut u2: Vec<[f32; 2]> = Vec::with_capacity(4);
            for (v, u) in f.into_iter().zip(fu) {
                if !f2.contains(&v) {
                    f2.push(v);
                    u2.push(u);
                }
            }
            let fi = m.add_face(f2, op_id, Some(tag));
            crate::gen_uvs::set(&mut m, fi, u2);
        }
    }
    if !closed {
        for (end, i) in [(true, 0usize), (false, n - 1)] {
            if apex[i].is_some() {
                continue;
            }
            let ring = &rings[i];
            match caps {
                Some((c0, c1, r0, r1)) => {
                    let (cap, r) = if end { (c0, r0) } else { (c1, r1) };
                    let out = if end { (path[0] - path[1]).normalized() } else { (path[n - 1] - path[n - 2]).normalized() };
                    add_tube_cap(&mut m, ring, path[i], out, r, cap, end, op_id);
                }
                None => {
                    let (f, uv): (SmallVec<[usize; 4]>, Vec<[f32; 2]>) = if end {
                        (ring.iter().copied().collect(), (0..np).map(|j| crate::gen_uvs::cap(cap_k(j), np)).collect())
                    } else {
                        (ring.iter().rev().copied().collect(), (0..np).rev().map(|j| crate::gen_uvs::cap(cap_k(j), np)).collect())
                    };
                    let fi = m.add_face(f, op_id, Some(if end { "cap_start" } else { "cap_end" }));
                    crate::gen_uvs::set(&mut m, fi, uv);
                }
            }
        }
    }
    m.compact_unused_verts();
    m.ensure_outward_winding();
    if crate::boolean::has_self_intersections(&m) {
        return Err(format!(
            "{tag}: the result passes through itself (the path turns tighter than the cross-section allows, or folds back); widen the turn, shrink the radius or profile, or add points"
        ));
    }
    Ok(m)
}

fn check_path(path: &[Vec3], what: &str) -> Result<(), String> {
    if path.len() < 2 {
        return Err(format!("{what}: needs at least 2 path points"));
    }
    if path.len() > MAX_SWEEP_POINTS {
        return Err(format!("{what}: path has {} points (limit {MAX_SWEEP_POINTS})", path.len()));
    }
    if let Some(i) = path.iter().position(|p| !p.is_finite()) {
        return Err(format!("{what}: path point {i} is not finite"));
    }
    Ok(())
}

/// Round tube along `path` whose radius is `shape.radius x shape.taper` at each point, rolled by
/// tilt and twist (visible on the ring seam and with `fill = Half`), with the given end caps.
pub fn make_tube_shaped(
    path: &[Vec3],
    shape: &CurveShape,
    ring_segs: usize,
    closed: bool,
    caps: (TubeCap, TubeCap),
    fill: TubeFill,
    op_id: u32,
) -> Result<PolyMesh, String> {
    check_path(path, "tube")?;
    let params = ring_params(path, closed, shape, "tube")?;
    let segs = ring_segs.clamp(6, 64);
    let profile: Vec<(f64, f64)> = match fill {
        TubeFill::Full => (0..segs)
            .map(|j| {
                let a = 2.0 * PI * j as f64 / segs as f64;
                (a.fcos(), a.fsin())
            })
            .collect(),
        TubeFill::Half => {
            let half = (segs / 2).max(3);
            (0..=half)
                .map(|j| {
                    let a = -PI / 2.0 + PI * j as f64 / half as f64;
                    (a.fcos(), a.fsin())
                })
                .collect()
        }
    };
    let n = path.len();
    let caps = match fill {
        TubeFill::Full => Some((caps.0, caps.1, params[0].0, params[n - 1].0)),
        TubeFill::Half => {
            if caps != (TubeCap::Flat, TubeCap::Flat) {
                return Err("tube: fill=\"half\" takes flat caps only".into());
            }
            None
        }
    };
    // Half fill: seed the frame so the round side faces +Z (for a path that is not vertical).
    let up = match fill {
        TubeFill::Full => Vec3::Y,
        TubeFill::Half => {
            let d = (path[1] - path[0]).normalized();
            let u = Vec3::Z.cross(d);
            if u.len() > 1e-6 { u.normalized() } else { Vec3::Y }
        }
    };
    sweep_solid(&profile, path, closed, &params, None, up, "tube", caps, shape.corners, false, op_id)
}

/// Sweep a closed 2D `profile` along `path`, scaled by `shape.radius x shape.taper` and rolled by
/// tilt and twist at each point. Open paths get flat end caps (a tip where the scale is 0).
pub fn make_sweep_shaped(
    profile: &[(f64, f64)],
    path: &[Vec3],
    closed: bool,
    shape: &CurveShape,
    op_id: u32,
) -> Result<PolyMesh, String> {
    make_sweep_with_height(profile, path, closed, shape, None, op_id)
}

/// Sweep with an optional extra profile-height factor at each ring, before the roll.
pub(crate) fn make_sweep_with_height(
    profile: &[(f64, f64)],
    path: &[Vec3],
    closed: bool,
    shape: &CurveShape,
    height: Option<&[f64]>,
    op_id: u32,
) -> Result<PolyMesh, String> {
    check_path(path, "sweep")?;
    if height.is_some_and(|values| values.len() != path.len()
        || values.iter().any(|v| !v.is_finite() || *v <= 0.0))
    {
        return Err("sweep requires one finite positive height factor per ring".into());
    }
    if profile.len() < 3 {
        return Err("sweep requires a 2D profile with at least 3 points".into());
    }
    if profile.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return Err("sweep: profile point is not finite".into());
    }
    // Profile y points up (+Z on a path along +X), like Blender's bevel object.
    let mut prof: Vec<(f64, f64)> = profile.iter().map(|&(x, y)| (x, -y)).collect();
    let rev = crate::curves::poly_area_2d(&prof) < 0.0;
    if rev {
        prof.reverse();
    }
    let params = ring_params(path, closed, shape, "sweep")?;
    sweep_solid(&prof, path, closed, &params, height, Vec3::Z, "sweep", None, shape.corners, rev, op_id)
}

/// Sweep an open 2D polyline `profile` along `path` into an open-surface part (Blender's
/// extruded curve without bevel, a "ribbon"). A closed path gives a band with two boundary loops.
pub fn make_ribbon(
    profile: &[(f64, f64)],
    path: &[Vec3],
    closed: bool,
    shape: &CurveShape,
    op_id: u32,
) -> Result<PolyMesh, String> {
    check_path(path, "ribbon")?;
    if profile.len() < 2 {
        return Err("ribbon: the profile needs at least 2 points".into());
    }
    if profile.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return Err("ribbon: profile point is not finite".into());
    }
    if profile.windows(2).any(|w| (w[1].0 - w[0].0).fhypot(w[1].1 - w[0].1) <= 1e-12) {
        return Err("ribbon: the profile has repeated points".into());
    }
    let params = ring_params(path, closed, shape, "ribbon")?;
    if params.iter().any(|&(s, _)| s <= 1e-9) {
        return Err("ribbon: the width must stay above 0 along the whole path".into());
    }
    let n = path.len();
    let np = profile.len();
    // Profile y points up (+Z on a path along +X), like Blender's bevel object.
    let profile: Vec<(f64, f64)> = profile.iter().map(|&(x, y)| (x, -y)).collect();
    let mut m = PolyMesh::new();
    let rings = rings_for(&mut m, path, closed, Vec3::Z, "ribbon", shape.corners, &|i| {
        let (s, roll) = params[i];
        rotate_scale(&profile, s, roll, 1.0)
    })?;
    let seg_count = if closed { n } else { n - 1 };
    for i in 0..seg_count {
        let ni = (i + 1) % n;
        for j in 0..np - 1 {
            // Wound like Blender's extruded / bevel-object curve: the face normal is the frame's side
            // the profile turns to (for the default profile, the left of the direction of travel).
            let f: SmallVec<[usize; 4]> = [rings[i][j], rings[i][j + 1], rings[ni][j + 1], rings[ni][j]].into_iter().collect();
            let fi = m.add_face(f, op_id, Some("ribbon"));
            // Blender's extruded-curve UVs: U = path point / (points - 1) (a closed path:
            // / points), V = profile point / (profile points - 1).
            let uv = |a: usize, b: usize| crate::gen_uvs::surf(a, seg_count, b, np - 1);
            crate::gen_uvs::set(&mut m, fi, vec![uv(i, j), uv(i, j + 1), uv(i + 1, j + 1), uv(i + 1, j)]);
        }
    }
    crate::surface::mark_surface(&mut m);
    if crate::boolean::has_self_intersections(&m) {
        return Err(
            "ribbon: the strip passes through itself (the path turns tighter than the width allows); widen the turn or narrow the ribbon"
                .into(),
        );
    }
    Ok(m)
}

/// Which part of Blender's bevel section a [`make_tube_blender`] keeps (Blender's Fill Mode of a
/// 3D curve): the whole loop, the outer half (both quarters on the section's +x side), or only the
/// front (upper) or back (lower) quarter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlenderFill {
    Full,
    Half,
    Front,
    Back,
}

impl BlenderFill {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "full" => Some(Self::Full),
            "half" => Some(Self::Half),
            "front" => Some(Self::Front),
            "back" => Some(Self::Back),
            _ => None,
        }
    }
}

/// A bevelled curve built with Blender's rules (`BKE_curve_bevel_make`, the bevel list and
/// `rotateBevelPiece`): the path points as given (sample them with Blender's resolution rule),
/// Blender's round section with `bevel_resolution` (4 + 2 r points around a full circle),
/// minimum-twist frames, no corner scaling, the taper read at the point index.
#[derive(Debug, Clone)]
pub struct BlenderTube {
    pub points: Vec<Vec3>,
    pub cyclic: bool,
    /// Directions at the two ends (Bezier handles); `None` = along the end segments.
    pub end_dirs: Option<(Vec3, Vec3)>,
    /// Bevel depth (the round section's radius) and Extrude.
    pub depth: f64,
    pub extrude: f64,
    pub bevel_resolution: usize,
    pub fill: BlenderFill,
    /// Fill Caps on an open path.
    pub caps: bool,
    /// Per-point radius and tilt (radians); empty = 1 and 0.
    pub radius: Vec<f64>,
    pub tilt: Vec<f64>,
    /// Taper curve as (fraction, factor) pairs, read at `index / (n - 1)` and linear between.
    pub taper: Vec<(f64, f64)>,
}

/// Blender's bevel section points (y across, z up) for the round bevel.
pub(crate) fn blender_section(depth: f64, extrude: f64, res: usize, fill: BlenderFill) -> (Vec<(f64, f64)>, bool) {
    let quarter: Vec<(f64, f64)> = (0..=res)
        .map(|i| {
            let a = (PI / 2.0 / (res + 1) as f64) * i as f64;
            (a.fcos() * depth, a.fsin() * depth)
        })
        .collect();
    if extrude == 0.0 && fill == BlenderFill::Full {
        let nr = 4 + 2 * res;
        let d = 2.0 * PI / nr as f64;
        let mut ang = -((nr - 1) as f64) * d;
        let mut out = Vec::with_capacity(nr);
        for _ in 0..nr {
            out.push((ang.fcos() * depth, ang.fsin() * depth - extrude));
            ang += d;
        }
        return (out, true);
    }
    let use_extrude = extrude != 0.0;
    let mut out = Vec::new();
    if matches!(fill, BlenderFill::Back | BlenderFill::Half | BlenderFill::Full) {
        out.push((0.0, -extrude - depth));
        for i in (0..=res).rev() {
            out.push((quarter[i].0, -quarter[i].1 - extrude));
        }
    }
    if use_extrude && matches!(fill, BlenderFill::Front | BlenderFill::Back) {
        out.push((depth, if fill == BlenderFill::Front { -extrude } else { extrude }));
    }
    if matches!(fill, BlenderFill::Front | BlenderFill::Half | BlenderFill::Full) {
        let start = if !use_extrude && matches!(fill, BlenderFill::Half | BlenderFill::Full) { 1 } else { 0 };
        for q in &quarter[start..] {
            out.push((q.0, q.1 + extrude));
        }
        out.push((0.0, extrude + depth));
    }
    if fill == BlenderFill::Full {
        for i in (1..=res).rev() {
            out.push((-quarter[i].0, quarter[i].1 + extrude));
        }
        if use_extrude {
            out.push((-depth, extrude));
        }
        for q in &quarter {
            out.push((-q.0, -q.1 - extrude));
        }
    }
    (out, fill == BlenderFill::Full)
}

/// See [`BlenderTube`]. A full section with caps (or on a closed path) is a closed solid; the
/// other fills, or no caps, give an open surface part whose faces point out of the section like
/// Blender's.
pub fn make_tube_blender(t: &BlenderTube, op_id: u32) -> Result<PolyMesh, String> {
    let what = "tube";
    if t.points.len() < 2 || t.points.iter().any(|p| !p.is_finite()) {
        return Err(format!("{what}: the path needs at least 2 finite points"));
    }
    if !(t.depth.is_finite() && t.depth > 0.0) || !t.extrude.is_finite() || t.extrude < 0.0 {
        return Err(format!("{what}: the bevel depth must be > 0 and the extrude >= 0"));
    }
    if t.bevel_resolution > 32 {
        return Err(format!("{what}: bevel_resolution is 0..=32 (Blender's limit; got {})", t.bevel_resolution));
    }
    let n_in = t.points.len();
    if (!t.radius.is_empty() && t.radius.len() != n_in) || (!t.tilt.is_empty() && t.tilt.len() != n_in) {
        return Err(format!("{what}: radius and tilt need one value per path point ({n_in})"));
    }
    let frames = crate::deformers::blender_path_frames(&t.points, &t.tilt, &t.radius, t.cyclic, t.end_dirs);
    let n = frames.len();
    if n < 2 {
        return Err(format!("{what}: the path has fewer than 2 distinct points"));
    }
    let (section, closed_section) = blender_section(t.depth, t.extrude, t.bevel_resolution, t.fill);
    let taper_at = |f: f64| -> f64 {
        if t.taper.is_empty() {
            return 1.0;
        }
        let k = &t.taper;
        if f <= k[0].0 {
            return k[0].1;
        }
        for w in k.windows(2) {
            if f <= w[1].0 {
                let s = if w[1].0 > w[0].0 { (f - w[0].0) / (w[1].0 - w[0].0) } else { 1.0 };
                return w[0].1 + (w[1].1 - w[0].1) * s;
            }
        }
        k[k.len() - 1].1
    };
    let mut m = PolyMesh::new();
    let mut rings: Vec<Vec<usize>> = Vec::with_capacity(n);
    for (i, f) in frames.iter().enumerate() {
        let rf = if t.taper.is_empty() { f.radius } else { taper_at(i as f64 / (n - 1) as f64) };
        if rf.abs() < 1e-12 {
            // A collapsed section (radius or taper 0) is one point.
            let v = m.add_vert(f.pos);
            rings.push(vec![v; section.len()]);
        } else {
            rings.push(section.iter().map(|&(a, b)| m.add_vert(f.pos + (f.x_axis * a + f.y_axis * b) * rf)).collect());
        }
    }
    let ns = section.len();
    let seg_count = if t.cyclic { n } else { n - 1 };
    let around = if closed_section { ns } else { ns - 1 };
    // Blender's UVs (`mesh_nurbs_displist_to_mesh`): U = path point / (points - 1) (cyclic:
    // / points), V = section point / (points - 1) (a closed section: / points), the seams
    // taking 1; the caps take (point / (points - 1), 0).
    let v_den = if closed_section { ns } else { ns - 1 };
    for i in 0..seg_count {
        let (r0, r1) = (&rings[i], &rings[(i + 1) % n]);
        let uv = |a: usize, b: usize| crate::gen_uvs::surf(a, seg_count, b, v_den);
        for b in 0..around {
            let c = (b + 1) % ns;
            let mut f: SmallVec<[usize; 4]> = SmallVec::new();
            let mut fu: Vec<[f32; 2]> = Vec::with_capacity(4);
            // Wound like Blender's: the normal points out of the section's convex side.
            for (v, u) in [r0[b], r0[c], r1[c], r1[b]].into_iter().zip([uv(i, b), uv(i, b + 1), uv(i + 1, b + 1), uv(i + 1, b)]) {
                if f.last() != Some(&v) && f.first() != Some(&v) {
                    f.push(v);
                    fu.push(u);
                }
            }
            if f.len() >= 3 {
                let fi = m.add_face(f, op_id, Some("tube"));
                crate::gen_uvs::set(&mut m, fi, fu);
            }
        }
    }
    let solid = closed_section && (t.cyclic || t.caps);
    if t.caps && !t.cyclic {
        if rings[0][0] != rings[0][1] {
            let mut first: SmallVec<[usize; 4]> = rings[0].iter().copied().collect();
            first.reverse();
            let fi = m.add_face(first, op_id, Some("cap"));
            crate::gen_uvs::set(&mut m, fi, (0..ns).rev().map(|b| crate::gen_uvs::cap(b, ns)).collect());
        }
        if rings[n - 1][0] != rings[n - 1][1] {
            let fi = m.add_face(rings[n - 1].iter().copied().collect::<SmallVec<[usize; 4]>>(), op_id, Some("cap"));
            crate::gen_uvs::set(&mut m, fi, (0..ns).map(|b| crate::gen_uvs::cap(b, ns)).collect());
        }
    }
    if solid {
        m.ensure_outward_winding();
    } else {
        crate::surface::mark_surface(&mut m);
    }
    Ok(m)
}
