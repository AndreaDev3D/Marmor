//! NURBS curves with Blender's knot modes and cyclic option, and NURBS surface primitives
//! (parity backlog C4). Clamped curves without these options keep using
//! [`crate::curves::eval_nurbs_3d`].

use crate::curves::bspline_basis;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::SmallVec;

/// Blender's NURBS knot modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnotMode {
    /// Uniform knots: the curve starts and ends inside the control polygon.
    Uniform,
    /// Clamped ("Endpoint"): the curve starts and ends on the end control points.
    Endpoint,
    /// Every `degree` control points form one Bezier segment through the shared points.
    Bezier,
}

impl KnotMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "uniform" => Ok(Self::Uniform),
            "endpoint" | "clamped" => Ok(Self::Endpoint),
            "bezier" => Ok(Self::Bezier),
            other => Err(format!("unknown knot mode '{other}' (uniform, endpoint, bezier)")),
        }
    }
}

/// Knot vector and parameter domain for `n` control points of degree `p`.
fn knots_for(n: usize, p: usize, mode: KnotMode) -> Result<(Vec<f64>, f64, f64), String> {
    let m = n + p + 1;
    Ok(match mode {
        KnotMode::Uniform => {
            let k: Vec<f64> = (0..m).map(|i| i as f64).collect();
            let (a, b) = (k[p], k[n]);
            (k, a, b)
        }
        KnotMode::Endpoint => {
            let inner = (n - p) as f64;
            let k = (0..m).map(|i| if i <= p { 0.0 } else if i >= n { inner } else { (i - p) as f64 }).collect();
            (k, 0.0, inner)
        }
        KnotMode::Bezier => {
            if (n - 1) % p != 0 {
                return Err(format!(
                    "nurbs: knots=\"bezier\" with degree {p} needs 1 + {p}*k control points (got {n}); add or remove points"
                ));
            }
            let segs = (n - 1) / p;
            let mut k = vec![0.0; p + 1];
            for s in 1..segs {
                k.extend(std::iter::repeat_n(s as f64, p));
            }
            k.extend(std::iter::repeat_n(segs as f64, p + 1));
            (k, 0.0, segs as f64)
        }
    })
}

/// Evaluate a NURBS curve with `segs` steps. `cyclic` makes a periodic (uniform) closed curve
/// whose path repeats its first point; otherwise the knot `mode` decides how the ends behave.
pub fn eval_nurbs_curve(
    ctrl: &[Vec3],
    weights: Option<&[f64]>,
    degree: usize,
    segs: usize,
    cyclic: bool,
    mode: KnotMode,
) -> Result<Vec<Vec3>, String> {
    let n = ctrl.len();
    let min = if cyclic { 3 } else { 2 };
    if n < min {
        return Err(format!("nurbs requires at least {min} control points"));
    }
    if n > 256 {
        return Err("nurbs exceeds 256 control points".into());
    }
    if ctrl.iter().any(|p| !p.is_finite()) {
        return Err("nurbs: control point is not finite".into());
    }
    if let Some(w) = weights {
        if w.len() != n || w.iter().any(|x| !x.is_finite() || *x <= 0.0) {
            return Err(format!("nurbs: weights must be {n} finite numbers > 0"));
        }
    }
    let w_at = |i: usize| weights.map_or(1.0, |w| w[i % n]);
    let segs = segs.clamp(4, 1024);
    let mut out = Vec::with_capacity(segs + 1);
    if cyclic {
        let p = degree.clamp(1, (n - 1).min(5));
        let m = n + p;
        let knots: Vec<f64> = (0..=m + p).map(|i| i as f64).collect();
        for s in 0..segs {
            let u = p as f64 + n as f64 * s as f64 / segs as f64;
            let b = bspline_basis(&knots, p, u);
            let (mut num, mut den) = (Vec3::ZERO, 0.0);
            for (j, &v) in b.iter().enumerate() {
                let w = v * w_at(j);
                num += ctrl[j % n] * w;
                den += w;
            }
            out.push(num / den);
        }
        out.push(out[0]);
        return Ok(out);
    }
    let p = degree.clamp(1, (n - 1).min(5));
    let (knots, a, b) = knots_for(n, p, mode)?;
    for s in 0..=segs {
        let u = a + (b - a) * s as f64 / segs as f64;
        let basis = bspline_basis(&knots, p, u);
        let (mut num, mut den) = (Vec3::ZERO, 0.0);
        for (j, &v) in basis.iter().enumerate() {
            let w = v * w_at(j);
            num += ctrl[j] * w;
            den += w;
        }
        if den <= 1e-300 {
            return Err("nurbs: degenerate basis (zero denominator)".into());
        }
        out.push(num / den);
    }
    if mode != KnotMode::Uniform {
        out[0] = ctrl[0];
        out[segs] = ctrl[n - 1];
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Surface primitives from exact rational nets
// ---------------------------------------------------------------------------------------------

const H: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// Rational quadratic circle of radius 1 in XY: 9 points (first = last), weights and knots.
fn unit_circle() -> (Vec<(f64, f64)>, Vec<f64>, Vec<f64>) {
    let pts = vec![(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0), (-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (1.0, 0.0)];
    let w = vec![1.0, H, 1.0, H, 1.0, H, 1.0, H, 1.0];
    let k = vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0];
    (pts, w, k)
}

/// Rational quadratic half circle from -90 to +90 degrees in (r, z): 5 points.
fn unit_half_circle() -> (Vec<(f64, f64)>, Vec<f64>, Vec<f64>) {
    let pts = vec![(0.0, -1.0), (1.0, -1.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    let w = vec![1.0, H, 1.0, H, 1.0];
    let k = vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
    (pts, w, k)
}

/// Point (x, y) and weight sum of a rational 2D curve at `u`.
fn eval_rational_2d(pts: &[(f64, f64)], w: &[f64], knots: &[f64], u: f64) -> (f64, f64) {
    let b = bspline_basis(knots, 2, u);
    let (mut x, mut y, mut d) = (0.0, 0.0, 0.0);
    for (j, &v) in b.iter().enumerate() {
        let k = v * w[j];
        x += pts[j].0 * k;
        y += pts[j].1 * k;
        d += k;
    }
    (x / d, y / d)
}

/// `segs` samples (seam not repeated) of the exact unit circle, NURBS parameterisation.
fn circle_samples(segs: usize) -> Vec<(f64, f64)> {
    let (p, w, k) = unit_circle();
    (0..segs).map(|i| eval_rational_2d(&p, &w, &k, i as f64 / segs as f64)).collect()
}

/// Quad faces between consecutive rows, `wrap_u` joining each row's last point to its first.
fn grid_faces(m: &mut PolyMesh, rows: &[Vec<usize>], wrap_rows: bool, tag: &str, op_id: u32) {
    let nr = rows.len();
    let nc = rows[0].len();
    let rcount = if wrap_rows { nr } else { nr - 1 };
    for r in 0..rcount {
        let (a, b) = (&rows[r], &rows[(r + 1) % nr]);
        for c in 0..nc {
            let nc1 = (c + 1) % nc;
            let f: SmallVec<[usize; 4]> = [a[c], a[nc1], b[nc1], b[c]].into_iter().collect();
            m.add_face(f, op_id, Some(tag));
        }
    }
}

fn check_dims(vals: &[(&str, f64)], segs: usize, what: &str) -> Result<usize, String> {
    for (name, v) in vals {
        if !v.is_finite() || *v <= 1e-12 {
            return Err(format!("{what}: {name} must be > 0 (got {v})"));
        }
    }
    if !(4..=256).contains(&segs) {
        return Err(format!("{what}: segs must be 4..=256 (got {segs})"));
    }
    Ok(segs)
}

/// Blender's NURBS Sphere: a closed solid of radius `r` from the exact rational net (circle x
/// half circle), `segs` around and `segs / 2` from pole to pole.
pub fn make_nurbs_sphere(r: f64, segs: usize, op_id: u32) -> Result<PolyMesh, String> {
    let segs = check_dims(&[("r", r)], segs, "nurbs_sphere")?;
    let around = circle_samples(segs);
    let (hp, hw, hk) = unit_half_circle();
    let rings = (segs / 2).max(2);
    let mut m = PolyMesh::new();
    let south = m.add_vert(Vec3::new(0.0, 0.0, -r));
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for j in 1..rings {
        let (rr, z) = eval_rational_2d(&hp, &hw, &hk, j as f64 / rings as f64);
        rows.push(around.iter().map(|&(cx, cy)| m.add_vert(Vec3::new(r * rr * cx, r * rr * cy, r * z))).collect());
    }
    let north = m.add_vert(Vec3::new(0.0, 0.0, r));
    grid_faces(&mut m, &rows, false, "nurbs", op_id);
    let (first, last) = (&rows[0], &rows[rows.len() - 1]);
    for c in 0..segs {
        let c1 = (c + 1) % segs;
        m.add_face(SmallVec::<[usize; 4]>::from_slice(&[south, first[c1], first[c]]), op_id, Some("nurbs"));
        m.add_face(SmallVec::<[usize; 4]>::from_slice(&[north, last[c], last[c1]]), op_id, Some("nurbs"));
    }
    m.ensure_outward_winding();
    Ok(m)
}

/// Blender's NURBS Torus: major radius `big_r`, tube radius `r`, both circles exact rational.
pub fn make_nurbs_torus(big_r: f64, r: f64, segs: usize, op_id: u32) -> Result<PolyMesh, String> {
    let segs = check_dims(&[("R", big_r), ("r", r)], segs, "nurbs_torus")?;
    if r >= big_r {
        return Err(format!("nurbs_torus: r ({r}) must be smaller than R ({big_r})"));
    }
    let around = circle_samples(segs);
    let tube = circle_samples((segs / 2).max(4));
    let mut m = PolyMesh::new();
    let rows: Vec<Vec<usize>> = tube
        .iter()
        .map(|&(tc, tz)| {
            around.iter().map(|&(cx, cy)| m.add_vert(Vec3::new((big_r + r * tc) * cx, (big_r + r * tc) * cy, r * tz))).collect()
        })
        .collect();
    grid_faces(&mut m, &rows, true, "nurbs", op_id);
    m.ensure_outward_winding();
    Ok(m)
}

/// Blender's NURBS Cylinder: an open tube surface (no caps) of radius `r` and height `h`,
/// centred on the origin; `| fill()` caps it into a solid.
pub fn make_nurbs_cylinder(r: f64, h: f64, segs: usize, op_id: u32) -> Result<PolyMesh, String> {
    let segs = check_dims(&[("r", r), ("h", h)], segs, "nurbs_cylinder")?;
    let around = circle_samples(segs);
    let mut m = PolyMesh::new();
    let rows: Vec<Vec<usize>> = [-0.5 * h, 0.5 * h]
        .iter()
        .map(|&z| around.iter().map(|&(cx, cy)| m.add_vert(Vec3::new(r * cx, r * cy, z))).collect())
        .collect();
    grid_faces(&mut m, &rows, false, "nurbs", op_id);
    // Outward: faces run counter-clockwise seen from outside.
    let f0 = &m.faces[0];
    let (a, b, c) = (m.verts[f0.verts[0]], m.verts[f0.verts[1]], m.verts[f0.verts[2]]);
    let mid = (a + c) * 0.5;
    if (b - a).cross(c - a).dot(Vec3::new(mid.x, mid.y, 0.0)) < 0.0 {
        m.flip_winding();
    }
    crate::surface::mark_surface(&mut m);
    Ok(m)
}

/// Blender's NURBS Circle as a closed path of radius `r` (exact rational circle, `segs` points).
pub fn nurbs_circle_path(r: f64, segs: usize) -> Result<Vec<Vec3>, String> {
    let segs = check_dims(&[("r", r)], segs, "nurbs_circle")?;
    let mut pts: Vec<Vec3> = circle_samples(segs).into_iter().map(|(x, y)| Vec3::new(r * x, r * y, 0.0)).collect();
    pts.push(pts[0]);
    Ok(pts)
}
