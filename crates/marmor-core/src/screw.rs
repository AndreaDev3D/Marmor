//! Screw modifier / Spin (parity backlog G8): sweep a profile polyline about any axis through any
//! angle, with an optional offset along the axis per turn (a helix) and repeated iterations.
//!
//! A closed profile (first point = last point) gives a closed solid: a full turn without offset
//! closes on itself, otherwise flat end caps close it. An open profile gives an open surface,
//! unless its ends lie on the axis and it makes a full turn (then it is closed and a solid, like
//! `revolve`).

use crate::fmath::Fmath;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::SmallVec;

/// Options for [`screw`] (Blender's Screw modifier).
#[derive(Clone, Copy, Debug)]
pub struct ScrewOpts {
    /// Axis direction (any length > 0); the turn is right-handed about it.
    pub axis: Vec3,
    /// A point on the axis.
    pub origin: Vec3,
    /// Angle of one iteration in degrees (negative turns the other way).
    pub angle_deg: f64,
    /// Offset along the axis per iteration.
    pub screw: f64,
    /// Segments per iteration.
    pub steps: usize,
    /// Number of times the angle and offset are repeated.
    pub iterations: usize,
    /// Flip the normals of an open (surface) result (Blender's Flip). Ignored for solids, which
    /// always face outward.
    pub flip: bool,
    /// Merge (Blender's Merge + Merge Distance): profile points closer to the axis than this are
    /// welded into one vertex at their first position. Points exactly on the axis always are.
    pub merge: f64,
    /// UVs as Blender's Screw makes them for a profile with a UV map: U runs with the sweep,
    /// `1/steps` per step times the fraction of a turn per iteration, V is the profile point's
    /// height along the axis (signed distance to the plane through the object origin). End caps
    /// get the profile's own shape (distance from the axis, height).
    pub uvs: bool,
    /// Blender's Stretch U: U runs 0..1 over each iteration whatever the angle.
    pub stretch_u: bool,
    /// Blender's Stretch V: V runs 0..1 over the profile's height range.
    pub stretch_v: bool,
}

impl Default for ScrewOpts {
    fn default() -> Self {
        Self {
            axis: Vec3::Z,
            origin: Vec3::ZERO,
            angle_deg: 360.0,
            screw: 0.0,
            steps: 32,
            iterations: 1,
            flip: false,
            merge: 0.0,
            uvs: true,
            stretch_u: false,
            stretch_v: false,
        }
    }
}

/// Default segment count for an angle: 32 per full turn, at least 4.
pub fn default_steps(angle_deg: f64) -> usize {
    ((32.0 * angle_deg.abs() / 360.0).ceil() as usize).max(4)
}

fn rotate(v: Vec3, k: Vec3, theta: f64) -> Vec3 {
    let (s, c) = theta.fsin_cos();
    v * c + k.cross(v) * s + k * (k.dot(v) * (1.0 - c))
}

/// Sweep `profile` about the axis. See the module docs for when the result is a solid or a surface.
/// An open profile's sheet faces away from the axis at its farthest point (Blender's Screw with
/// Calc Order); `flip` reverses it.
pub fn screw(profile: &[Vec3], o: &ScrewOpts, op_id: u32) -> Result<PolyMesh, String> {
    screw_with(profile, o, false, op_id)
}

/// [`screw`] for a path swept by `spin`: an open profile's sheet faces (path direction) x (sweep
/// direction), the rule every sheet swept from a path follows (Blender's Spin does the same);
/// `flip` reverses it. Closed results face outward as with [`screw`].
pub fn screw_along_path(profile: &[Vec3], o: &ScrewOpts, op_id: u32) -> Result<PolyMesh, String> {
    screw_with(profile, o, true, op_id)
}

fn screw_with(profile: &[Vec3], o: &ScrewOpts, by_path: bool, op_id: u32) -> Result<PolyMesh, String> {
    if profile.iter().any(|p| !p.is_finite()) || !o.origin.is_finite() {
        return Err("screw: profile points and origin must be finite".into());
    }
    if !o.axis.is_finite() || o.axis.len() < 1e-12 {
        return Err("screw: axis must be a non-zero direction".into());
    }
    if !o.angle_deg.is_finite() || o.angle_deg.abs() < 1e-9 {
        return Err(format!("screw: angle must be a non-zero number of degrees (got {})", o.angle_deg));
    }
    if !o.screw.is_finite() {
        return Err("screw: screw offset must be finite".into());
    }
    if o.steps == 0 || o.steps > 1024 {
        return Err(format!("screw: steps must be 1..=1024 (got {})", o.steps));
    }
    if !o.merge.is_finite() || o.merge < 0.0 {
        return Err("screw: merge distance must be >= 0".into());
    }
    if o.iterations == 0 || o.iterations > 256 {
        return Err(format!("screw: iterations must be 1..=256 (got {})", o.iterations));
    }
    let k = o.axis.normalized();
    let mut pts: Vec<Vec3> = profile.to_vec();
    let scale = {
        let mut bb = crate::math::Aabb::empty();
        for &p in &pts {
            bb.include(p);
        }
        bb.include(o.origin);
        bb.size().len().fmax(1e-9)
    };
    let tol = scale * 1e-9;
    pts.dedup_by(|a, b| (*a - *b).len() <= tol);
    let closed = pts.len() > 3 && (pts[0] - pts[pts.len() - 1]).len() <= tol;
    if closed {
        pts.pop();
    }
    if pts.len() < 2 || (closed && pts.len() < 3) {
        return Err("screw: the profile needs at least 2 distinct points (3 for a closed profile)".into());
    }
    let total_angle = o.angle_deg * o.iterations as f64;
    let total_steps = o.steps * o.iterations;
    let total_shift = o.screw * o.iterations as f64;
    let full = (total_angle.abs() - 360.0).abs() < 1e-9;
    let wrap = full && total_shift == 0.0;
    if total_shift == 0.0 && total_angle.abs() > 360.0 + 1e-9 {
        return Err(format!(
            "screw: {total_angle} degrees without a screw offset would overlap itself; use angle <= 360 or a screw offset"
        ));
    }
    let np = pts.len();
    if total_steps.saturating_mul(np) > 2_000_000 {
        return Err(format!("screw: {total_steps} steps x {np} profile points is too many vertices"));
    }
    let rings = if wrap { total_steps } else { total_steps + 1 };
    let mut m = PolyMesh::new();
    for r in 0..rings {
        let t = r as f64 / total_steps as f64;
        let theta = (total_angle * t).to_radians();
        let shift = k * (total_shift * t);
        for &p in &pts {
            m.add_vert(o.origin + rotate(p - o.origin, k, theta) + shift);
        }
    }
    let idx = |r: usize, j: usize| (r % rings) * np + j;
    let segs: Vec<(usize, usize)> = (0..np - 1).map(|j| (j, j + 1)).chain(closed.then_some((np - 1, 0))).collect();
    // Orientation of an open profile (Blender's "Calc Order"): at the profile point farthest from
    // the axis the surface faces away from the axis (along the axis when the profile runs
    // radially there). Closed profiles are oriented outward after welding.
    let mut reverse = false;
    if !closed && by_path {
        // The quads below run (a, b, b', a'): normal (b - a) x sweep, the path rule as built.
        reverse = o.flip;
    } else if !closed {
        let radial = |p: Vec3| {
            let d = p - o.origin;
            d - k * d.dot(k)
        };
        let far = (0..np).max_by(|&a, &b| radial(pts[a]).len().total_cmp(&radial(pts[b]).len())).unwrap_or(0);
        let step_theta = (total_angle / total_steps as f64).to_radians();
        // Sweep direction at the far point (never on the axis, unlike a segment's other end).
        let pf = pts[far];
        let sweep = o.origin + rotate(pf - o.origin, k, step_theta) + k * (total_shift / total_steps as f64) - pf;
        let mut nrm = Vec3::ZERO;
        for &(a, b) in &segs {
            if a == far || b == far {
                nrm += (pts[b] - pts[a]).cross(sweep);
            }
        }
        let out_dir = radial(pts[far]);
        let score = if out_dir.len() > 1e-9 * scale && nrm.dot(out_dir.normalized()).abs() > 1e-9 * nrm.len() {
            nrm.dot(out_dir)
        } else {
            nrm.dot(k)
        };
        reverse = score < 0.0;
        if o.flip {
            reverse = !reverse;
        }
    }
    // Blender's Screw UVs (MOD_screw.cc): U = step x scale, V = height along the axis.
    let uvs = o.uvs && !by_path;
    let u_scale = if o.stretch_u { 1.0 / o.steps as f64 } else { total_angle / 360.0 / total_steps as f64 };
    let mut height: Vec<f64> = pts.iter().map(|p| p.dot(k)).collect();
    if o.stretch_v {
        let (lo, hi) = height.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &v| (l.fmin(v), h.fmax(v)));
        let inv = if hi > lo { 1.0 / (hi - lo) } else { 0.0 };
        for v in &mut height {
            *v = (*v - lo) * inv;
        }
    }
    let uv = |r: usize, j: usize| [(r as f64 * u_scale) as f32, height[j] as f32];
    for r in 0..total_steps {
        for &(a, b) in &segs {
            let mut f: SmallVec<[usize; 4]> = SmallVec::from_slice(&[idx(r, a), idx(r, b), idx(r + 1, b), idx(r + 1, a)]);
            let mut fuv = vec![uv(r, a), uv(r, b), uv(r + 1, b), uv(r + 1, a)];
            if reverse {
                f.reverse();
                fuv.reverse();
            }
            let fi = m.add_face(f, op_id, Some("screw"));
            if uvs {
                m.faces[fi].uvs = fuv;
            }
        }
    }
    if closed && !wrap {
        // The caps (Marmor's; Blender leaves the ends open) take the profile's shape.
        let flat = |j: usize| {
            let d = pts[j] - o.origin;
            [(d - k * d.dot(k)).len() as f32, height[j] as f32]
        };
        let start: SmallVec<[usize; 4]> = (0..np).rev().map(|j| idx(0, j)).collect();
        let end: SmallVec<[usize; 4]> = (0..np).map(|j| idx(total_steps, j)).collect();
        let s = m.add_face(start, op_id, Some("cap"));
        let e = m.add_face(end, op_id, Some("cap"));
        if uvs {
            m.faces[s].uvs = (0..np).rev().map(flat).collect();
            m.faces[e].uvs = (0..np).map(flat).collect();
        }
    }
    if o.merge > 0.0 {
        for (j, &pj) in pts.iter().enumerate().take(np) {
            let d = pj - o.origin;
            if (d - k * d.dot(k)).len() < o.merge {
                let p0 = m.verts[idx(0, j)];
                for r in 1..rings {
                    m.verts[idx(r, j)] = p0;
                }
            }
        }
    }
    // Points on the axis coincide on every ring: weld them (faces collapse to triangles).
    m.weld_and_clean(tol.fmax(1e-12));
    if m.faces.is_empty() {
        return Err("screw: the profile lies on the axis; nothing to sweep".into());
    }
    let inv = MeshInvariants::compute(&m);
    if inv.boundary_edges == 0 {
        m.ensure_outward_winding();
        let inv = MeshInvariants::compute(&m);
        if !inv.is_valid_solid() {
            return Err(format!(
                "screw: the swept profile is not a valid solid (WT={}, NM={}, NMV={}, vol={:.3e}); does the profile cross the axis or itself?",
                inv.watertight, inv.non_manifold_edges, inv.non_manifold_verts, inv.signed_volume
            ));
        }
    } else {
        crate::surface::mark_surface(&mut m);
        if !inv.is_valid_surface() {
            return Err(format!(
                "screw: the swept profile is not a valid surface (NM={}, degenerate={}); does the profile cross the axis or itself?",
                inv.non_manifold_edges, inv.degenerate_faces
            ));
        }
    }
    if let (crate::boolean::OverlapCheck::Overlap, w) =
        crate::boolean::check_self_intersections_with_witness(&m, crate::boolean::SELF_INTERSECTION_BUDGET)
    {
        let at = w.map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default();
        return Err(format!(
            "screw: the sweep passes through itself{at}; the screw offset per turn must exceed the profile's extent along the axis, and the profile must not cross the axis"
        ));
    }
    Ok(m)
}
