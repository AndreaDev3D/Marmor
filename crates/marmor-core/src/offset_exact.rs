//! Exact offset of convex solids: the route `offset(part, d)` takes before the distance-field
//! one when the part is convex.
//!
//! - Grow with `join="round"` (default): the Minkowski sum with a ball of radius `d`, built as the
//!   convex hull of the vertices pushed out along directions of their normal cones: the faces move
//!   out by `d` and stay single flat faces, each edge becomes a cylinder strip of `segments` quads
//!   per 90 degrees, each corner a spherical patch. Every vertex is exactly `d` from the part; flat
//!   facets between them stay within `d * (1 - cos(step / 2))` of the true surface.
//! - Grow with `join="chamfer"`: the hull of every vertex pushed out along each of its face
//!   normals (flat bevels on edges and corners).
//! - Grow with `join="miter"`, and every shrink (`d < 0`): the intersection of the face planes
//!   moved by `d` (exact; for a shrink that is also the round result, since eroding a convex solid
//!   by a ball is the intersection of the moved half-spaces).

use crate::fmath::Fmath;
use crate::hull::convex_hull_points_ex;
use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// How grown edges and corners are joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    Round,
    Miter,
    Chamfer,
}

impl Join {
    pub fn parse(s: &str) -> Result<Join, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "round" | "arc" => Ok(Join::Round),
            "miter" | "mitre" | "sharp" => Ok(Join::Miter),
            "chamfer" | "bevel" | "flat" => Ok(Join::Chamfer),
            o => Err(format!("unknown join \"{o}\" (use \"round\", \"miter\" or \"chamfer\")")),
        }
    }
}

/// The distinct face planes `(unit normal, offset)` of a closed convex solid; `None` when some
/// vertex lies in front of a face plane (not convex) or a face is degenerate.
pub fn convex_planes(mesh: &PolyMesh) -> Option<Vec<(Vec3, f64)>> {
    if mesh.faces.len() < 4 {
        return None;
    }
    let size = mesh.aabb().size().len();
    let tol = 1e-9 * size.fmax(1e-300);
    let mut planes: Vec<(Vec3, f64)> = Vec::new();
    for fi in 0..mesh.faces.len() {
        let f = &mesh.faces[fi];
        let k = f.verts.len();
        let mut n = Vec3::ZERO;
        let mut c = Vec3::ZERO;
        for i in 0..k {
            n += mesh.verts[f.verts[i]].cross(mesh.verts[f.verts[(i + 1) % k]]);
            c += mesh.verts[f.verts[i]];
        }
        if n.len() <= 1e-12 * size * size {
            return None;
        }
        let n = n.normalized();
        let h = n.dot(c / k as f64);
        // Planar face.
        if f.verts.iter().any(|&v| (n.dot(mesh.verts[v]) - h).abs() > 1e3 * tol) {
            return None;
        }
        if !planes.iter().any(|(m, g)| (*m - n).len() < 1e-9 && (g - h).abs() <= 1e3 * tol) {
            planes.push((n, h));
        }
    }
    for (n, h) in &planes {
        if mesh.verts.iter().any(|p| n.dot(*p) - h > 1e3 * tol) {
            return None;
        }
    }
    Some(planes)
}

/// The convex solid `{x : n.x <= h}` of the planes, with its faces in plane order (planes that do
/// not touch it are dropped). `inside` must be strictly inside every plane.
fn halfspace_intersection(planes: &[(Vec3, f64)], inside: Vec3, op_id: u32) -> Result<PolyMesh, String> {
    let mut dual = Vec::with_capacity(planes.len());
    for (n, h) in planes {
        let s = h - n.dot(inside);
        if s <= 0.0 {
            return Err("nothing is left".into());
        }
        dual.push(*n / s);
    }
    let hull = convex_hull_points_ex(&dual, op_id, true)?;
    // Each dual face is a primal vertex.
    let mut pv = Vec::with_capacity(hull.faces.len());
    for fi in 0..hull.faces.len() {
        let f = &hull.faces[fi];
        let k = f.verts.len();
        let mut a = Vec3::ZERO;
        for i in 0..k {
            a += hull.verts[f.verts[i]].cross(hull.verts[f.verts[(i + 1) % k]]);
        }
        let a = a.normalized();
        let b = a.dot(hull.verts[f.verts[0]]);
        if b <= 0.0 {
            return Err("nothing is left".into());
        }
        pv.push(inside + a / b);
    }
    // Each dual vertex (a plane) is a primal face: the primal vertices of the dual faces around it.
    let mut around: Vec<Vec<usize>> = vec![Vec::new(); hull.verts.len()];
    for (fi, f) in hull.faces.iter().enumerate() {
        for &v in &f.verts {
            around[v].push(fi);
        }
    }
    let mut out = PolyMesh::new();
    out.verts = pv;
    for (v, fs) in around.iter().enumerate() {
        if fs.len() < 3 {
            continue;
        }
        let q = hull.verts[v];
        let n = q.normalized();
        let c = fs.iter().fold(Vec3::ZERO, |s, &f| s + out.verts[f]) / fs.len() as f64;
        let t = (out.verts[fs[0]] - c).normalized();
        let b = n.cross(t);
        let mut ring: Vec<(f64, usize)> = fs.iter().map(|&f| {
            let d = out.verts[f] - c;
            (d.dot(b).fatan2(d.dot(t)), f)
        }).collect();
        ring.sort_by(|x, y| x.0.total_cmp(&y.0));
        out.add_face(ring.into_iter().map(|(_, f)| f).collect::<Vec<_>>(), op_id, Some("offset"));
    }
    out.compact_unused_verts();
    Ok(out)
}

/// `t` of the way from unit `a` to unit `b` along the great circle.
fn slerp(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    let th = a.cross(b).len().fatan2(a.dot(b));
    if th < 1e-12 {
        return a;
    }
    (a * ((1.0 - t) * th).fsin() + b * (t * th).fsin()) / th.fsin()
}

/// Steps of an arc of `angle` radians at most `step` apart.
fn steps(angle: f64, step: f64) -> usize {
    ((angle / step) - 1e-9).ceil().fmax(1.0) as usize
}

/// Unit directions of a vertex's normal cone, at most about `step` radians apart: the face
/// normals, the arcs between neighbouring ones (evenly cut, so the two ends of an edge sample its
/// arc at the same directions and the edge's strip of facets stays flat) and, when the cone is
/// wider than one step, a barycentric grid inside the spherical polygon (fanned into triangles).
/// `ns` are the distinct normals of the faces around the vertex.
fn cone_directions(ns: &[Vec3], step: f64) -> Vec<Vec3> {
    let ang = |a: Vec3, b: Vec3| a.cross(b).len().fatan2(a.dot(b));
    let mut out = Vec::new();
    match ns.len() {
        0 => {}
        1 => out.push(ns[0]),
        2 => {
            let k = steps(ang(ns[0], ns[1]), step);
            out.extend((0..=k).map(|j| slerp(ns[0], ns[1], j as f64 / k as f64)));
        }
        _ => {
            let axis = ns.iter().fold(Vec3::ZERO, |s, n| s + *n).normalized();
            // Order the normals around the axis.
            let t0 = (ns[0] - axis * ns[0].dot(axis)).normalized();
            let b0 = axis.cross(t0);
            let mut ord: Vec<(f64, Vec3)> = ns.iter().map(|n| (n.dot(b0).fatan2(n.dot(t0)), *n)).collect();
            ord.sort_by(|x, y| x.0.total_cmp(&y.0));
            let ord: Vec<Vec3> = ord.into_iter().map(|(_, n)| n).collect();
            // Boundary arcs (the edges' arcs).
            for i in 0..ord.len() {
                let (p, q) = (ord[i], ord[(i + 1) % ord.len()]);
                let k = steps(ang(p, q), step);
                out.extend((0..k).map(|j| slerp(p, q, j as f64 / k as f64)));
            }
            // Inside: a barycentric grid per fan triangle, unless the cone is thinner than a step
            // (then the facets between its boundary arcs are already that close).
            for i in 1..ord.len() - 1 {
                let (a, b, c) = (ord[0], ord[i], ord[i + 1]);
                let (ab, bc, ca) = (ang(a, b), ang(b, c), ang(c, a));
                if ab.fmin(bc).fmin(ca) <= step {
                    continue;
                }
                let m = steps(ab.fmax(bc).fmax(ca), step);
                for x in 0..=m {
                    for y in 0..=(m - x) {
                        let z = m - x - y;
                        // Strictly inside, or on a fan diagonal (a-b unless it is the first arc,
                        // c-a unless it is the last); the arcs are sampled above.
                        let inside = x > 0 && y > 0 && z > 0;
                        let on_ab = z == 0 && x > 0 && y > 0 && i > 1;
                        let on_ca = y == 0 && x > 0 && z > 0 && i + 1 < ord.len() - 1;
                        if !(inside || on_ab || on_ca) {
                            continue;
                        }
                        out.push((a * x as f64 + b * y as f64 + c * z as f64).normalized());
                    }
                }
            }
        }
    }
    out
}

/// `offset` of a convex solid by `d` with the given join; `Ok(None)` when the part is not convex
/// (the caller then uses the distance field).
pub fn offset_convex(mesh: &PolyMesh, d: f64, join: Join, segs: usize, op_id: u32) -> Result<Option<PolyMesh>, String> {
    let Some(planes) = convex_planes(mesh) else { return Ok(None) };
    let inside = mesh.verts.iter().fold(Vec3::ZERO, |s, p| s + *p) / mesh.verts.len().max(1) as f64;
    let mut out = if d < 0.0 || join == Join::Miter {
        let moved: Vec<(Vec3, f64)> = planes.iter().map(|(n, h)| (*n, h + d)).collect();
        halfspace_intersection(&moved, inside, op_id).map_err(|e| {
            if e == "nothing is left" {
                format!("offset {d} removes the whole part")
            } else {
                e
            }
        })?
    } else {
        // Distinct face normals around every vertex.
        let mut vn: Vec<Vec<Vec3>> = vec![Vec::new(); mesh.verts.len()];
        for fi in 0..mesh.faces.len() {
            let n = mesh.face_normal(fi).normalized();
            for &v in &mesh.faces[fi].verts {
                if !vn[v].iter().any(|m| (*m - n).len() < 1e-9) {
                    vn[v].push(n);
                }
            }
        }
        let mut pts = Vec::new();
        for (v, ns) in vn.iter().enumerate() {
            if ns.is_empty() {
                continue;
            }
            let dirs = if join == Join::Chamfer { ns.clone() } else { cone_directions(ns, std::f64::consts::FRAC_PI_2 / segs.max(1) as f64) };
            for u in dirs {
                pts.push(mesh.verts[v] + u * d);
            }
        }
        convex_hull_points_ex(&pts, op_id, true)?
    };
    // Faces parallel to an original face keep its tags and material.
    for f in out.faces.iter_mut() {
        f.tags.clear();
        f.tags.push("offset".into());
    }
    for fi in 0..out.faces.len() {
        let n = out.face_normal(fi).normalized();
        if let Some(src) = (0..mesh.faces.len()).find(|&g| (mesh.face_normal(g).normalized() - n).len() < 1e-9) {
            let (tags, mat) = (mesh.faces[src].tags.clone(), mesh.faces[src].mat_id);
            let f = &mut out.faces[fi];
            if !tags.is_empty() {
                f.tags = tags;
            }
            f.mat_id = mat;
        }
    }
    out.materials = mesh.materials.clone();
    out.smooth_angle_deg = mesh.smooth_angle_deg;
    out.ensure_outward_winding();
    Ok(Some(out))
}
