//! How the shells of a multi-shell part meet (parity rows Join, Array, Mirror): apart, touching
//! along an edge or at a point (legitimate: no shared area, nothing to z-fight), sharing a wall
//! (faces back to back over an area), or overlapping in volume.
//!
//! The overlap check in the scene refuses shells that share a wall or overlap; [`classify`] tells
//! which, so edge and point contacts are let through and the ops that build several shells
//! (`join`, `array(union=false)`, `mirror(union=false)`, `spin(copies=true)`) can name the case and
//! the ways out ([`refusal`]).
//!
//! Pairs of triangles from different shells whose boxes meet are classified exactly enough for
//! this purpose: coplanar faces with a common area are a wall (opposite facing) or an overlap
//! (same facing, so the volumes lie on the same side); non-coplanar faces whose contact runs
//! through the inside of both faces cross, so the volumes overlap; contacts on a face's own edge
//! or corner are touches. A shell inside another without any contact is found by a winding
//! number test.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// How the shells meet, worst case first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Contact {
    /// Two shells overlap in volume (cross, or one inside the other).
    Overlap,
    /// Two shells share a wall: faces back to back over an area.
    SharedWall,
    /// Shells touch only along edges or at points.
    Touch,
    /// One shell, or shells apart.
    Apart,
}

/// The worst contact and a point where it happens.
#[derive(Clone, Copy, Debug)]
pub struct ContactReport {
    pub contact: Contact,
    pub at: Option<Vec3>,
    pub shells: usize,
}

struct Tri {
    p: [Vec3; 3],
    n: Vec3,
    shell: u32,
    face: u32,
    min: Vec3,
    max: Vec3,
}

/// Face shells by shared edges (vertex indices).
pub fn shells(mesh: &PolyMesh) -> (Vec<u32>, usize) {
    let nf = mesh.faces.len();
    let mut parent: Vec<usize> = (0..nf).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let mut first: crate::hash::HashMap<(usize, usize), usize> = crate::hash::map_for(nf * 3);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            let k = (a.min(b), a.max(b));
            match first.get(&k) {
                Some(&g) => {
                    let (ra, rb) = (find(&mut parent, fi), find(&mut parent, g));
                    if ra != rb {
                        parent[ra.max(rb)] = ra.min(rb);
                    }
                }
                None => {
                    first.insert(k, fi);
                }
            }
        }
    }
    let mut id = vec![u32::MAX; nf];
    let mut root_id: crate::hash::HashMap<usize, u32> = crate::hash::HashMap::default();
    for (fi, idf) in id.iter_mut().enumerate() {
        let r = find(&mut parent, fi);
        let n = root_id.len() as u32;
        *idf = *root_id.entry(r).or_insert(n);
    }
    let n = root_id.len();
    (id, n)
}

fn seg_dist(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let ab = b - a;
    let l2 = ab.len_sq();
    let t = if l2 > 0.0 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t - p).len()
}

/// Distance from `p` to the boundary of face `fi` (its own corners, not the triangulation).
fn face_edge_dist(mesh: &PolyMesh, fi: usize, p: Vec3) -> f64 {
    let f = &mesh.faces[fi].verts;
    let n = f.len();
    (0..n).map(|i| seg_dist(p, mesh.verts[f[i]], mesh.verts[f[(i + 1) % n]])).fold(f64::INFINITY, f64::fmin)
}

/// Area and diameter of the intersection of two coplanar triangles (normal `n`), by clipping.
fn coplanar_overlap_area(a: &[Vec3; 3], b: &[Vec3; 3], n: Vec3) -> (f64, f64) {
    let mut poly: Vec<Vec3> = b.to_vec();
    // Orient `a` counter-clockwise about n.
    let flip = (a[1] - a[0]).cross(a[2] - a[0]).dot(n) < 0.0;
    let order = if flip { [0, 2, 1] } else { [0, 1, 2] };
    for k in 0..3 {
        let (p, q) = (a[order[k]], a[order[(k + 1) % 3]]);
        let inward = n.cross(q - p);
        let side = |x: Vec3| (x - p).dot(inward);
        let mut next = Vec::with_capacity(poly.len() + 1);
        for i in 0..poly.len() {
            let (u, v) = (poly[i], poly[(i + 1) % poly.len()]);
            let (su, sv) = (side(u), side(v));
            if su >= 0.0 {
                next.push(u);
            }
            if (su >= 0.0) != (sv >= 0.0) {
                let t = su / (su - sv);
                next.push(u + (v - u) * t);
            }
        }
        poly = next;
        if poly.len() < 3 {
            return (0.0, 0.0);
        }
    }
    let mut s = Vec3::ZERO;
    for i in 1..poly.len() - 1 {
        s += (poly[i] - poly[0]).cross(poly[i + 1] - poly[0]);
    }
    let mut diam: f64 = 0.0;
    for i in 0..poly.len() {
        for j in i + 1..poly.len() {
            diam = diam.fmax((poly[i] - poly[j]).len());
        }
    }
    (0.5 * s.dot(n).abs(), diam)
}

/// The part of triangle `t` on the plane (point `o`, unit normal `n`), as two points (equal for a
/// single point), or `None` when the triangle lies on one side.
fn plane_cut(t: &[Vec3; 3], o: Vec3, n: Vec3, eps: f64) -> Option<(Vec3, Vec3)> {
    let d: Vec<f64> = t.iter().map(|&p| {
        let x = (p - o).dot(n);
        if x.abs() <= eps { 0.0 } else { x }
    }).collect();
    if d.iter().all(|&x| x > 0.0) || d.iter().all(|&x| x < 0.0) {
        return None;
    }
    let mut pts: Vec<Vec3> = Vec::with_capacity(3);
    for i in 0..3 {
        let j = (i + 1) % 3;
        if d[i] == 0.0 {
            pts.push(t[i]);
        }
        if (d[i] > 0.0 && d[j] < 0.0) || (d[i] < 0.0 && d[j] > 0.0) {
            let s = d[i] / (d[i] - d[j]);
            pts.push(t[i] + (t[j] - t[i]) * s);
        }
    }
    if pts.is_empty() {
        return None;
    }
    // The two extreme points.
    let mut best = (pts[0], pts[0], 0.0);
    for i in 0..pts.len() {
        for j in i + 1..pts.len() {
            let l = (pts[i] - pts[j]).len_sq();
            if l > best.2 {
                best = (pts[i], pts[j], l);
            }
        }
    }
    Some((best.0, best.1))
}

/// Smallest altitude of a triangle (twice its area over its longest edge).
fn thickness(p: &[Vec3; 3]) -> f64 {
    let area2 = (p[1] - p[0]).cross(p[2] - p[0]).len();
    let longest = (p[1] - p[0]).len().fmax((p[2] - p[1]).len()).fmax((p[0] - p[2]).len());
    if longest > 0.0 {
        area2 / longest
    } else {
        0.0
    }
}

/// Classify one pair of triangles from different shells.
fn pair(mesh: &PolyMesh, a: &Tri, b: &Tri, eps: f64, edge_eps: f64, area_eps: f64) -> Option<(Contact, Vec3)> {
    let c = a.n.cross(b.n);
    let coplanar = c.len() < 1e-9 && (b.p[0] - a.p[0]).dot(a.n).abs() <= eps;
    if coplanar {
        // An area contact needs real width as well as area: a strip narrower than the weld
        // tolerance (numeric noise where two shells meet at an edge) is an edge contact. The
        // width allowed is also kept well below the triangles' own thickness, so a part whose
        // size dwarfs its features (a 2-unit spike 1e9 long) still sees its walls overlap.
        let (area, diam) = coplanar_overlap_area(&a.p, &b.p, a.n);
        let width_eps = area_eps.sqrt().fmin(1e-3 * thickness(&a.p).fmin(thickness(&b.p)));
        if area > area_eps && area > width_eps * diam {
            let at = (a.p[0] + a.p[1] + a.p[2]) * (1.0 / 3.0);
            return Some((if a.n.dot(b.n) > 0.0 { Contact::Overlap } else { Contact::SharedWall }, at));
        }
        return Some((Contact::Touch, a.p[0]));
    }
    let (a0, a1) = plane_cut(&a.p, b.p[0], b.n, eps)?;
    let (b0, b1) = plane_cut(&b.p, a.p[0], a.n, eps)?;
    let dir = c.normalized();
    let (ta0, ta1) = (a0.dot(dir), a1.dot(dir));
    let (tb0, tb1) = (b0.dot(dir), b1.dot(dir));
    let lo = ta0.fmin(ta1).fmax(tb0.fmin(tb1));
    let hi = ta0.fmax(ta1).fmin(tb0.fmax(tb1));
    if hi < lo - eps {
        return None;
    }
    // Midpoint of the contact, on the segment of `a` (which lies on the planes' line).
    let mid = 0.5 * (lo + hi);
    let m = a0 + dir * (mid - ta0);
    let inside_a = face_edge_dist(mesh, a.face as usize, m) > edge_eps;
    let inside_b = face_edge_dist(mesh, b.face as usize, m) > edge_eps;
    if inside_a && inside_b && hi - lo > eps {
        Some((Contact::Overlap, m))
    } else {
        Some((Contact::Touch, m))
    }
}

fn winding(tris: &[Tri], shell: u32, p: Vec3) -> f64 {
    let mut w = 0.0;
    for t in tris.iter().filter(|t| t.shell == shell) {
        let (a, b, c) = (t.p[0] - p, t.p[1] - p, t.p[2] - p);
        let (la, lb, lc) = (a.len(), b.len(), c.len());
        let num = a.dot(b.cross(c));
        let den = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
        w += 2.0 * num.fatan2(den);
    }
    w / (4.0 * std::f64::consts::PI)
}

/// How the shells of `mesh` meet (see the module notes).
pub fn classify(mesh: &PolyMesh) -> ContactReport {
    let (shell, ns) = shells(mesh);
    if ns <= 1 {
        return ContactReport { contact: Contact::Apart, at: None, shells: ns };
    }
    let bb = mesh.aabb();
    let scale = bb.size().len().fmax(1e-300);
    let (eps, edge_eps, area_eps) = (1e-9 * scale, 1e-7 * scale, (1e-6 * scale) * (1e-6 * scale));
    let mut tris: Vec<Tri> = Vec::with_capacity(mesh.faces.len() * 2);
    for (fi, &shell_fi) in shell.iter().enumerate().take(mesh.faces.len()) {
        for [i, j, k] in mesh.triangulate_face(fi) {
            let p = [mesh.verts[i], mesh.verts[j], mesh.verts[k]];
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            if n.len() <= 1e-300 {
                continue;
            }
            let mut min = p[0];
            let mut max = p[0];
            for q in &p[1..] {
                min = Vec3::new(min.x.fmin(q.x), min.y.fmin(q.y), min.z.fmin(q.z));
                max = Vec3::new(max.x.fmax(q.x), max.y.fmax(q.y), max.z.fmax(q.z));
            }
            tris.push(Tri { p, n: n.normalized(), shell: shell_fi, face: fi as u32, min, max });
        }
    }
    // Sweep over x for box pairs across shells.
    let mut order: Vec<usize> = (0..tris.len()).collect();
    order.sort_by(|&a, &b| tris[a].min.x.total_cmp(&tris[b].min.x));
    let mut worst = (Contact::Apart, None);
    let mut touching = vec![false; ns];
    let mut active: Vec<usize> = Vec::new();
    for &i in &order {
        let ti = &tris[i];
        active.retain(|&j| tris[j].max.x >= ti.min.x - eps);
        for &j in &active {
            let tj = &tris[j];
            if tj.shell == ti.shell
                || tj.min.y > ti.max.y + eps
                || ti.min.y > tj.max.y + eps
                || tj.min.z > ti.max.z + eps
                || ti.min.z > tj.max.z + eps
            {
                continue;
            }
            if let Some((c, at)) = pair(mesh, ti, tj, eps, edge_eps, area_eps) {
                touching[ti.shell as usize] = true;
                touching[tj.shell as usize] = true;
                if c < worst.0 {
                    worst = (c, Some(at));
                    if c == Contact::Overlap {
                        return ContactReport { contact: c, at: Some(at), shells: ns };
                    }
                }
            }
        }
        active.push(i);
    }
    // A shell inside another: test one point of each shell against the shells around it.
    let mut sb: Vec<(Vec3, Vec3)> = vec![(Vec3::splat(f64::INFINITY), Vec3::splat(f64::NEG_INFINITY)); ns];
    for t in &tris {
        let b = &mut sb[t.shell as usize];
        b.0 = Vec3::new(b.0.x.fmin(t.min.x), b.0.y.fmin(t.min.y), b.0.z.fmin(t.min.z));
        b.1 = Vec3::new(b.1.x.fmax(t.max.x), b.1.y.fmax(t.max.y), b.1.z.fmax(t.max.z));
    }
    let mut probe: Vec<Option<(Vec3, f64)>> = vec![None; ns];
    for t in &tris {
        let area = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).len();
        let slot = &mut probe[t.shell as usize];
        if slot.is_none_or(|s| area > s.1) {
            // Just inside the shell (faces point outward).
            let c = (t.p[0] + t.p[1] + t.p[2]) * (1.0 / 3.0) - t.n * (1e-6 * scale);
            *slot = Some((c, area));
        }
    }
    for (a, &probe_a) in probe.iter().enumerate() {
        let Some((p, _)) = probe_a else { continue };
        // How many times the material covers the point: a closed cavity inside its solid, or a
        // solid standing free in such a cavity, still makes one.
        let mut around = 0.0;
        for (b, &(lo, hi)) in sb.iter().enumerate() {
            if a == b || p.x < lo.x || p.y < lo.y || p.z < lo.z || p.x > hi.x || p.y > hi.y || p.z > hi.z {
                continue;
            }
            around += winding(&tris, b as u32, p);
        }
        if around > 0.5 && around + winding(&tris, a as u32, p) > 1.5 {
            return ContactReport { contact: Contact::Overlap, at: Some(p), shells: ns };
        }
    }
    let _ = touching;
    ContactReport { contact: worst.0, at: worst.1, shells: ns }
}

/// The error for an op that built several shells which share a wall or overlap, or `None` when
/// they are apart or only touch along edges or at points. `what` names the new shells ("the
/// reflection"), `ways` lists the op's ways out.
pub fn refusal(mesh: &PolyMesh, op: &str, what: &str, ways: &str) -> Option<String> {
    if mesh.surface {
        return None;
    }
    let r = classify(mesh);
    let at = r.at.map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default();
    match r.contact {
        Contact::Overlap => Some(format!(
            "{op}: {what} would overlap in volume{at}; separate shells in one part must not overlap or share a wall (no z-fighting). Ways out: {ways}"
        )),
        Contact::SharedWall => Some(format!(
            "{op}: {what} would share a wall (faces back to back){at}; separate shells in one part are kept only when they do not touch over an area (edges and points may touch). Ways out: {ways}"
        )),
        _ => None,
    }
}

/// The self-intersection check run on each shell alone (for shells that touch each other only
/// along edges or at points, where the pairs across shells are contacts, not crossings).
pub fn self_intersections_per_shell(mesh: &PolyMesh) -> (crate::boolean::OverlapCheck, Option<Vec3>) {
    use crate::boolean::OverlapCheck;
    let (shell, ns) = shells(mesh);
    let mut faces: Vec<Vec<usize>> = vec![Vec::new(); ns];
    for (fi, &s) in shell.iter().enumerate() {
        faces[s as usize].push(fi);
    }
    for fs in faces {
        let mut m = mesh.clone();
        m.faces = fs.iter().map(|&f| mesh.faces[f].clone()).collect();
        m.compact_unused_verts();
        let r = crate::boolean::check_self_intersections_with_witness(&m, crate::boolean::SELF_INTERSECTION_BUDGET);
        if r.0 != OverlapCheck::Clear {
            return r;
        }
    }
    (OverlapCheck::Clear, None)
}
