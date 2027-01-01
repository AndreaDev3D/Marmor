//! Knife family: split faces along a curve without changing the shape.
//!
//! - [`imprint_outlines`] — Blender *Knife Project*: a closed 2D outline is projected along a
//!   direction onto the part; the faces it crosses are split along the projected curve and the
//!   enclosed faces seen from that direction (or on every side, `through`) get a tag.
//! - [`imprint_solid`] — Blender *Intersect (Knife)*: the intersection curve of another solid is
//!   imprinted; faces inside the other solid get a tag. Nothing is removed.
//! - [`knife_plane`] — Blender *Bisect* without clearing or filling: the part is split along a
//!   plane into faces above and below it, and stays one closed solid.
//!
//! All three build an [`Arrangement`] (the part's triangles cut along the curve, every fragment
//! classified) and hand it to one assembler: fragments of one source face and one class are
//! merged back into simple polygons, faces the curve does not cross are kept as they were (tags,
//! UVs, n-gons), and seam points that end up between two collinear edges are dissolved. No
//! vertex of the part moves and every new point lies on the part's surface, so the volume is
//! unchanged and the result is closed and manifold by construction (and checked before return).
//!
//! The outline and the tool cuts use the exact-predicate kernel (`boolean_exact.rs`): crossing
//! points are created once per (edge, triangle) and shared by every triangle that touches them,
//! so the new edges are shared exactly by both sides (no T-junctions).

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{Face, PolyMesh};
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};

/// A part's triangles cut along a curve. Fragments keep the winding of their source triangle.
#[derive(Debug, Clone, Default)]
pub(crate) struct Arrangement {
    pub verts: Vec<Vec3>,
    /// 0 = vertex of the part, 1 = new point on an edge of the part, 2 = new point inside a triangle.
    pub kind: Vec<u8>,
    /// Part vertex -> index in `verts`.
    pub vid: Vec<u32>,
    /// Source face of each triangle of the part (triangles in `triangulate_face` order).
    pub tri_face: Vec<u32>,
    /// Triangles that were cut or got new points on their rim.
    pub tri_split: Vec<bool>,
    pub frags: Vec<[u32; 3]>,
    pub frag_tri: Vec<u32>,
    /// Caller-defined class (the tools: 1 = inside the tool / above the plane).
    pub frag_class: Vec<u8>,
}

/// What a knife operation did.
#[derive(Debug, Clone, Default)]
pub struct KnifeStats {
    pub faces_before: usize,
    pub faces_after: usize,
    /// Faces that received the tag (imprint) or the `above` tag (plane knife).
    pub tagged_faces: usize,
    pub tagged_area: f64,
    /// Vertices added on the seam.
    pub new_verts: usize,
}

impl KnifeStats {
    pub fn summary(&self, what: &str, tag: &str) -> String {
        format!(
            "{what}: faces {}->{} (+{} seam verts); tag '{tag}' on {} faces, area {:.4}",
            self.faces_before, self.faces_after, self.new_verts, self.tagged_faces, self.tagged_area
        )
    }
}

/// Options for [`imprint_outlines`].
#[derive(Debug, Clone)]
pub struct ImprintOptions {
    /// Direction the outline is seen from: the tagged faces face this way.
    pub dir: Vec3,
    pub tag: String,
    /// Tag the enclosed faces on every side (and behind other faces), not only the ones seen from `dir`.
    pub through: bool,
}

/// Right and up axes of the outline plane for a projection direction `dir` (pointing at the
/// viewer): up is world +Z made perpendicular to `dir`, or +Y when `dir` is within ~8 degrees of
/// vertical, and right = up x dir. This matches the render views: `top` (0,0,1) -> right +X, up +Y;
/// `front` (0,-1,0) -> +X, +Z; `right` (1,0,0) -> +Y, +Z; `back`, `left`, `bottom` likewise.
pub fn projection_frame(dir: Vec3) -> Result<(Vec3, Vec3, Vec3), String> {
    let l = dir.len();
    if !l.is_finite() || l < 1e-12 {
        return Err("dir must be a non-zero vector".into());
    }
    let d = dir / l;
    let up0 = if d.z.abs() > 0.99 { Vec3::Y } else { Vec3::Z };
    let up = (up0 - d * up0.dot(d)).normalized();
    let right = up.cross(d).normalized();
    Ok((right, up, d))
}

/// Parse a projection direction name: a view (`top`, `bottom`, `front`, `back`, `left`, `right`)
/// or an axis (`x`, `-x`, `+y`, ...).
pub fn parse_dir_name(s: &str) -> Result<Vec3, String> {
    let k = s.trim().to_ascii_lowercase();
    Ok(match k.as_str() {
        "x" | "+x" => Vec3::X,
        "-x" => -Vec3::X,
        "y" | "+y" => Vec3::Y,
        "-y" => -Vec3::Y,
        "z" | "+z" => Vec3::Z,
        "-z" => -Vec3::Z,
        _ => {
            let (r, u) = crate::render::view_axes(&k)
                .map_err(|_| format!("unknown dir '{s}' (use (x,y,z), top|bottom|front|back|left|right or x|-x|y|-y|z|-z)"))?;
            r.cross(u)
        }
    })
}

pub(crate) fn scale_of(m: &PolyMesh) -> f64 {
    let bb = m.aabb();
    if bb.is_valid() {
        (bb.max - bb.min).len().fmax(1e-300)
    } else {
        1.0
    }
}

pub(crate) fn check_input(mesh: &PolyMesh, what: &str) -> Result<(), String> {
    if mesh.faces.is_empty() {
        return Err(format!("{what}: the part has no faces"));
    }
    if mesh.verts.iter().any(|v| !v.is_finite()) {
        return Err(format!("{what}: the part has non-finite vertices"));
    }
    if count_bad_edges(&mesh.faces) != 0 {
        if mesh.surface {
            return Err(format!(
                "{what}: works on closed solids only (it checks that the cut keeps the enclosed volume), but this part is an open surface; thicken() it first"
            ));
        }
        return Err(format!("{what}: the part must be a closed manifold solid"));
    }
    Ok(())
}

/// Boundary, non-manifold or inconsistently wound edges of a face list.
fn count_bad_edges(faces: &[Face]) -> usize {
    let mut directed: HashMap<(usize, usize), u32> = HashMap::default();
    for f in faces {
        let n = f.verts.len();
        for i in 0..n {
            let (u, v) = (f.verts[i], f.verts[(i + 1) % n]);
            if u == v {
                return 1;
            }
            *directed.entry((u, v)).or_insert(0) += 1;
        }
    }
    directed.iter().filter(|(&(u, v), &c)| c != 1 || directed.get(&(v, u)) != Some(&1)).count()
}

// ---------------------------------------------------------------------------------------------
// Outline and tool imprints
// ---------------------------------------------------------------------------------------------

/// Clean one outline: finite, no repeated consecutive points, no closing duplicate, at least 3
/// points, non-zero area and not crossing itself.
fn clean_outline(pts: &[(f64, f64)], idx: usize) -> Result<Vec<(f64, f64)>, String> {
    let name = if idx == 0 { "outline".to_string() } else { format!("outline {}", idx + 1) };
    if pts.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
        return Err(format!("{name} has non-finite points"));
    }
    let span = pts.iter().fold(0.0f64, |m, p| m.fmax(p.0.abs()).fmax(p.1.abs())).fmax(1e-300);
    let tol = 1e-12 * span;
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(pts.len());
    for &p in pts {
        if out.last().is_none_or(|q: &(f64, f64)| (p.0 - q.0).abs() > tol || (p.1 - q.1).abs() > tol) {
            out.push(p);
        }
    }
    while out.len() > 1 {
        let (f, l) = (out[0], out[out.len() - 1]);
        if (f.0 - l.0).abs() <= tol && (f.1 - l.1).abs() <= tol {
            out.pop();
        } else {
            break;
        }
    }
    if out.len() < 3 {
        return Err(format!("{name} needs at least 3 distinct points"));
    }
    let n = out.len();
    let cross = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    for i in 0..n {
        for j in (i + 1)..n {
            if j == i + 1 || (i == 0 && j == n - 1) {
                continue;
            }
            let (a, b, c, d) = (out[i], out[(i + 1) % n], out[j], out[(j + 1) % n]);
            let (o1, o2, o3, o4) = (cross(a, b, c), cross(a, b, d), cross(c, d, a), cross(c, d, b));
            if o1 * o2 <= 0.0 && o3 * o4 <= 0.0 {
                // Collinear disjoint segments pass the sign test only when they overlap.
                let disjoint = o1 == 0.0
                    && o2 == 0.0
                    && (a.0.fmax(b.0) < c.0.fmin(d.0)
                        || c.0.fmax(d.0) < a.0.fmin(b.0)
                        || a.1.fmax(b.1) < c.1.fmin(d.1)
                        || c.1.fmax(d.1) < a.1.fmin(b.1));
                if !disjoint {
                    return Err(format!("{name} crosses itself (segments {} and {})", i + 1, j + 1));
                }
            }
        }
    }
    let area2: f64 = (0..n).map(|i| out[i].0 * out[(i + 1) % n].1 - out[(i + 1) % n].0 * out[i].1).sum();
    if area2.abs() <= 1e-12 * span * span {
        return Err(format!("{name} encloses no area"));
    }
    Ok(out)
}

/// The outline swept along `d` through the whole part: a closed prism, well past both sides.
fn outline_prism(outline: &[(f64, f64)], frame: (Vec3, Vec3, Vec3), part: &PolyMesh) -> Result<PolyMesh, String> {
    let (right, up, d) = frame;
    let bb = part.aabb();
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for i in 0..8 {
        let c = Vec3::new(
            if i & 1 == 0 { bb.min.x } else { bb.max.x },
            if i & 2 == 0 { bb.min.y } else { bb.max.y },
            if i & 4 == 0 { bb.min.z } else { bb.max.z },
        );
        lo = lo.fmin(c.dot(d));
        hi = hi.fmax(c.dot(d));
    }
    let margin = 0.25 * (hi - lo) + 1e-3 * scale_of(part);
    let mut prism = crate::primitives::make_extrude_2d(outline, lo - margin, hi + margin, 0)?;
    for v in &mut prism.verts {
        *v = right * v.x + up * v.y + d * v.z;
    }
    prism.ensure_outward_winding();
    Ok(prism)
}

/// Run the exact arrangement with a few tie-breaking retries, then assemble.
fn cut_with_tool(
    mesh: &PolyMesh,
    tool: &PolyMesh,
    what: &str,
    classify: &dyn Fn(&Arrangement) -> Vec<u8>,
    tags: &[Option<&str>; 2],
    op_id: u32,
) -> Result<PolyMesh, String> {
    let mut last = String::new();
    // Exact ties are broken symbolically first (attempts 1-3 move the tool by grid steps only in
    // the predicates). A tool edge lying exactly in a face of the part still leaves seam points a
    // few grid steps apart, too close for float triangulation; the last attempts move the tool
    // itself by 1e-6 / 1e-5 of the model. The part's surface never moves, only the seam does.
    let scale = scale_of(mesh).fmax(scale_of(tool));
    // An imprint uses fragments with doubled edges (see `assemble`) when no attempt gives a result
    // without them. An inset has a better way out of that, so it gets the error.
    let nudges = [(1u32, 0.0), (2, 0.0), (3, 0.0), (1, 1e-6), (1, 1e-5)];
    let rounds = [false, true].into_iter().take(if what == "imprint" { 2 } else { 1 });
    for (doubled, (attempt, nudge)) in rounds.flat_map(|d| nudges.map(|n| (d, n))) {
        let moved;
        let tool = if nudge > 0.0 {
            let mut t = tool.clone();
            t.translate(Vec3::new(0.3141, 0.5926, 0.7536).normalized() * (nudge * scale));
            moved = t;
            &moved
        } else {
            tool
        };
        match crate::boolean::exact_imprint(mesh, tool, attempt) {
            Ok(mut arr) => {
                arr.frag_class = classify(&arr);
                match assemble(mesh, &arr, tags, op_id, if what == "imprint" { IMPRINT_SNAP } else { 0.0 }, doubled) {
                    Ok(m) => return Ok(m),
                    Err(e) => last = e,
                }
            }
            Err(e) if e.starts_with("coplanar") => {
                return Err(format!(
                    "{what}: the cut runs exactly along a face of the part (coplanar faces); move or resize it slightly"
                ));
            }
            Err(e) => last = e,
        }
    }
    Err(format!("{what}: could not cut the part cleanly ({last})"))
}

/// Area-weighted normal and centroid of a fragment.
fn frag_geom(arr: &Arrangement, fi: usize) -> (Vec3, Vec3) {
    let [a, b, c] = arr.frags[fi].map(|i| arr.verts[i as usize]);
    ((b - a).cross(c - a), (a + b + c) * (1.0 / 3.0))
}

/// Knife Project: imprint closed outlines (2D points in the plane perpendicular to `opts.dir`,
/// axes from [`projection_frame`], origin at the world origin) onto `mesh`.
pub fn imprint_outlines(
    mesh: &PolyMesh,
    outlines: &[Vec<(f64, f64)>],
    opts: &ImprintOptions,
    op_id: u32,
) -> Result<(PolyMesh, KnifeStats), String> {
    check_input(mesh, "imprint")?;
    if opts.tag.trim().is_empty() {
        return Err("imprint: tag must not be empty".into());
    }
    if outlines.is_empty() {
        return Err("imprint: no outline given".into());
    }
    let frame = projection_frame(opts.dir).map_err(|e| format!("imprint: {e}"))?;
    let d = frame.2;
    let cleaned: Vec<Vec<(f64, f64)>> =
        outlines.iter().enumerate().map(|(i, o)| clean_outline(o, i)).collect::<Result<_, _>>().map_err(|e| format!("imprint: {e}"))?;
    let mut out = mesh.clone();
    let tag = opts.tag.as_str();
    for o in &cleaned {
        let prism = outline_prism(o, frame, &out)?;
        let through = opts.through;
        let scale = scale_of(&out);
        let bvh = (!through).then(|| crate::bvh::TriBvh::build(&out));
        let classify = |arr: &Arrangement| -> Vec<u8> {
            (0..arr.frags.len())
                .map(|fi| {
                    if arr.frag_class[fi] == 0 {
                        return 0;
                    }
                    if through {
                        return 1;
                    }
                    let (n, c) = frag_geom(arr, fi);
                    let nl = n.len();
                    if nl <= 0.0 || n.dot(d) <= 1e-9 * nl {
                        return 0;
                    }
                    // Seen from `dir`: nothing of the part in front of it.
                    let src = arr.tri_face[arr.frag_tri[fi] as usize] as usize;
                    let hit = bvh.as_ref().and_then(|b| b.raycast_min_t(c + d * (1e-9 * scale), d, 1e-9 * scale, Some(src)));
                    u8::from(hit.is_none())
                })
                .collect()
        };
        out = cut_with_tool(&out, &prism, "imprint", &classify, &[None, Some(tag)], op_id)?;
    }
    let stats = stats_for(mesh, &out, tag);
    Ok((out, stats))
}

/// What [`snap_outline_corners`] did: corners moved onto the part's vertices or edges, and the
/// corners left very close to one, which [`CornerReport::note`] checks against the cut's result.
#[derive(Debug, Clone, Default)]
pub struct CornerReport {
    pub moved: usize,
    pub largest_move: f64,
    /// Corners near a vertex or an edge, not moved: `(distance seen from the view, "vertex",
    /// "edge" or "face diagonal", 3D point on it)`.
    pub near: Vec<(f64, &'static str, Vec3)>,
    /// "outline" or "line".
    pub what: &'static str,
}

impl CornerReport {
    /// A note for the corners in `near` that left an edge about that short in `result` (the
    /// imprinted part): one line for the closest corner and a count of the others. The cut can
    /// still avoid the short edge (it puts a point very near a corner of the part on it, and a
    /// diagonal of a flat face goes away), so only an edge really there is reported.
    pub fn note(&self, result: &PolyMesh) -> Option<String> {
        if self.near.is_empty() {
            return None;
        }
        // Per corner, the shortest edge of the result lying within 4x the distance of the point.
        let mut left: Vec<Option<f64>> = vec![None; self.near.len()];
        for f in &result.faces {
            let n = f.verts.len();
            for k in 0..n {
                let (a, b) = (result.verts[f.verts[k]], result.verts[f.verts[(k + 1) % n]]);
                let len = (b - a).len();
                for (i, &(dist, _, w)) in self.near.iter().enumerate() {
                    let r = 4.0 * dist;
                    if len <= r && (a - w).len() <= r && (b - w).len() <= r && left[i].is_none_or(|l| len < l) {
                        left[i] = Some(len);
                    }
                }
            }
        }
        let real: Vec<(f64, &'static str, Vec3, f64)> =
            self.near.iter().zip(&left).filter_map(|(&(d, k, w), l)| l.map(|l| (d, k, w, l))).collect();
        let &(dist, kind, w, len) = real.iter().min_by(|a, b| a.0.total_cmp(&b.0))?;
        let more = if real.len() > 1 { format!(" ({} more corner(s) like it)", real.len() - 1) } else { String::new() };
        Some(format!(
            "imprint: an {} corner passes {dist:.3} from a mesh {kind} near ({:.3}, {:.3}, {:.3}) and leaves an edge {len:.3} long; snap={} would put it on the {kind}{more}",
            self.what,
            w.x,
            w.y,
            w.z,
            round_up_nice(2.0 * dist)
        ))
    }
}

/// The smallest 1, 2 or 5 times a power of ten at least `x`, written plainly (0.0358 -> "0.05",
/// 0.062 -> "0.1").
pub(crate) fn round_up_nice(x: f64) -> String {
    if !(x > 0.0 && x.is_finite()) {
        return "0".into();
    }
    // The power of ten at or below x, found with plain arithmetic (no libm call).
    let mut e = 0i32;
    while 10f64.powi(e) > x {
        e -= 1;
    }
    while 10f64.powi(e + 1) <= x {
        e += 1;
    }
    let mut m = [1.0, 2.0, 5.0, 10.0].into_iter().find(|&m| m * 10f64.powi(e) >= x).unwrap_or(10.0);
    if m >= 10.0 {
        m = 1.0;
        e += 1;
    }
    format!("{:.*}", (-e).max(0) as usize, m * 10f64.powi(e))
}

/// The vertex or edge of the part nearest an outline corner, seen from the view (in the outline's
/// plane), among the faces around the point under the corner: `(distance, 2D point on it, kind,
/// 3D point)`, kind being "vertex", "edge" or "face diagonal" (an edge of the face's triangles,
/// which the cut works on). Vertices within `reach` win over edges. `None` when the corner is off the
/// part or nothing is within `reach`.
fn near_part(
    mesh: &PolyMesh,
    bvh: &crate::bvh::TriBvh,
    vert_faces: &[Vec<usize>],
    frame: (Vec3, Vec3, Vec3),
    far: f64,
    c: (f64, f64),
    reach: f64,
) -> Option<(f64, (f64, f64), &'static str, Vec3)> {
    let (right, up, d) = frame;
    let p = right * c.0 + up * c.1;
    let hit = bvh.raycast_min_t(p + d * (far - p.dot(d)), -d, 0.0, None)?;
    let mut faces: Vec<usize> = mesh.faces[hit.face_idx].verts.iter().flat_map(|&v| vert_faces[v].iter().copied()).collect();
    faces.sort_unstable();
    faces.dedup();
    let flat = |v: Vec3| (v.dot(right), v.dot(up));
    let mut vbest: Option<(f64, usize)> = None;
    let mut ebest: Option<(f64, (f64, f64), Vec3, &'static str)> = None;
    // The cut works on the triangles of `triangulate_face`, so a diagonal of a polygon face is
    // an edge to it as much as the face's own sides.
    for &fi in &faces {
        for t in mesh.triangulate_face(fi) {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let (pa, pb) = (flat(mesh.verts[a]), flat(mesh.verts[b]));
                let da = ((pa.0 - c.0).powi(2) + (pa.1 - c.1).powi(2)).sqrt();
                if da <= reach && vbest.is_none_or(|(bd, bv)| da < bd || (da == bd && a < bv)) {
                    vbest = Some((da, a));
                }
                let (ex, ey) = (pb.0 - pa.0, pb.1 - pa.1);
                let l2 = ex * ex + ey * ey;
                if l2 <= 0.0 {
                    continue;
                }
                let s = (((c.0 - pa.0) * ex + (c.1 - pa.1) * ey) / l2).clamp(0.0, 1.0);
                let q = (pa.0 + ex * s, pa.1 + ey * s);
                let de = ((q.0 - c.0).powi(2) + (q.1 - c.1).powi(2)).sqrt();
                if de <= reach && ebest.is_none_or(|(bd, _, _, _)| de < bd) {
                    let fv = &mesh.faces[fi].verts;
                    let side = fv.iter().enumerate().any(|(i, &v)| {
                        let w = fv[(i + 1) % fv.len()];
                        (v, w) == (a, b) || (v, w) == (b, a)
                    });
                    ebest = Some((de, q, mesh.verts[a].lerp(mesh.verts[b], s), if side { "edge" } else { "face diagonal" }));
                }
            }
        }
    }
    if let Some((dv, v)) = vbest {
        return Some((dv, flat(mesh.verts[v]), "vertex", mesh.verts[v]));
    }
    ebest.map(|(de, q, w, kind)| (de, q, kind, w))
}

/// Corners of `outlines` (2D, in the plane of [`projection_frame`]`(dir)`) near the part: with
/// `snap > 0`, a corner within `snap` of a vertex of the part (seen from `dir`) moves onto it,
/// otherwise one within `snap` of an edge moves onto the edge. Refused when two corners of one
/// outline would land on the same point or the outline would cross itself. Without `snap`, a
/// corner closer than 1e-4 of the part to a vertex or an edge, but not on it, goes in
/// [`CornerReport::near`]: the cut may leave an edge about that short there. `closed` says whether the outlines are
/// closed (`imprint`) or open lines (`imprint(closed=false)`).
pub fn snap_outline_corners(
    mesh: &PolyMesh,
    outlines: &mut [Vec<(f64, f64)>],
    dir: Vec3,
    snap: f64,
    closed: bool,
) -> Result<CornerReport, String> {
    if !(snap >= 0.0 && snap.is_finite()) {
        return Err("imprint: snap must be a distance >= 0".into());
    }
    let what = if closed { "outline" } else { "line" };
    let mut rep = CornerReport { what, ..Default::default() };
    if mesh.faces.is_empty() {
        return Ok(rep);
    }
    let frame = projection_frame(dir).map_err(|e| format!("imprint: {e}"))?;
    let scale = scale_of(mesh);
    let bvh = crate::bvh::TriBvh::build(mesh);
    let mut vert_faces: Vec<Vec<usize>> = vec![Vec::new(); mesh.verts.len()];
    for (fi, f) in mesh.faces.iter().enumerate() {
        for &v in &f.verts {
            vert_faces[v].push(fi);
        }
    }
    let bb = mesh.aabb();
    let far = (bb.max - bb.min).len() + bb.min.len().fmax(bb.max.len()) + 1.0;
    let trap = 1e-4 * scale;
    let on = 1e-9 * scale;
    let mut traps: Vec<(f64, &'static str, Vec3)> = Vec::new();
    let n_out = outlines.len();
    for (oi, o) in outlines.iter_mut().enumerate() {
        let mut moved_here: Vec<usize> = Vec::new();
        for (k, corner) in o.iter_mut().enumerate() {
            let reach = if snap > 0.0 { snap } else { trap };
            let np = near_part(mesh, &bvh, &vert_faces, frame, far, *corner, reach);
            let Some((dist, at, kind, world)) = np else { continue };
            if dist <= on {
                continue;
            }
            if snap > 0.0 {
                *corner = at;
                moved_here.push(k);
                rep.moved += 1;
                rep.largest_move = rep.largest_move.fmax(dist);
            } else {
                traps.push((dist, kind, world));
            }
        }
        if moved_here.is_empty() {
            continue;
        }
        let name = if n_out == 1 { what.to_string() } else { format!("{what} {}", oi + 1) };
        let span = o.iter().fold(0.0f64, |m, p| m.fmax(p.0.abs()).fmax(p.1.abs())).fmax(1e-300);
        for &k in &moved_here {
            for j in 0..o.len() {
                if j != k && (o[j].0 - o[k].0).abs() <= 1e-12 * span && (o[j].1 - o[k].1).abs() <= 1e-12 * span {
                    let (a, b) = (k.min(j) + 1, k.max(j) + 1);
                    return Err(format!(
                        "imprint: snap={snap} puts corners {a} and {b} of {name} on the same point ({:.4}, {:.4}); use a smaller snap",
                        o[k].0, o[k].1
                    ));
                }
            }
        }
        let check = if closed { clean_outline(o, oi) } else { crate::score::clean_line(o, oi) };
        if let Err(e) = check {
            let corners: Vec<String> = moved_here.iter().map(|k| (k + 1).to_string()).collect();
            return Err(format!("imprint: snap={snap} moved corner(s) {} of {name}, and then {e}; use a smaller snap", corners.join(", ")));
        }
    }
    rep.near = traps;
    Ok(rep)
}

/// Intersect (Knife): imprint the intersection curve of `tool` onto `mesh`; faces of `mesh`
/// inside `tool` get `tag`. Nothing is removed and `tool` is not changed.
pub fn imprint_solid(mesh: &PolyMesh, tool: &PolyMesh, tag: &str, op_id: u32) -> Result<(PolyMesh, KnifeStats), String> {
    check_input(mesh, "imprint")?;
    if tool.faces.is_empty() || count_bad_edges(&tool.faces) != 0 {
        return Err("imprint: the tool part must be a closed manifold solid".into());
    }
    if tag.trim().is_empty() {
        return Err("imprint: tag must not be empty".into());
    }
    let (ba, bb) = (mesh.aabb(), tool.aabb());
    if !ba.overlaps(&bb, 0.0) {
        let mut out = mesh.clone();
        out.faces.iter_mut().for_each(|f| f.op_id = op_id);
        return Ok((out, stats_for(mesh, mesh, tag)));
    }
    let classify = |arr: &Arrangement| arr.frag_class.clone();
    let out = cut_with_tool(mesh, tool, "imprint", &classify, &[None, Some(tag)], op_id)?;
    let stats = stats_for(mesh, &out, tag);
    Ok((out, stats))
}

/// Cut the closed `mesh` along its crossing with the closed `tool`'s surface; `classify` maps the
/// arrangement (whose `frag_class` holds the kernel's inside-the-tool flag) to classes, and class 1
/// fragments get `tag`. The shape is unchanged. Used by the region inset.
pub(crate) fn imprint_classified(
    mesh: &PolyMesh,
    tool: &PolyMesh,
    classify: &dyn Fn(&Arrangement) -> Vec<u8>,
    tag: &str,
    op_id: u32,
) -> Result<PolyMesh, String> {
    cut_with_tool(mesh, tool, "inset", classify, &[None, Some(tag)], op_id)
}

fn stats_for(before: &PolyMesh, after: &PolyMesh, tag: &str) -> KnifeStats {
    let mut s = KnifeStats {
        faces_before: before.faces.len(),
        faces_after: after.faces.len(),
        new_verts: after.verts.len().saturating_sub(before.verts.len()),
        ..Default::default()
    };
    for (fi, f) in after.faces.iter().enumerate() {
        if f.has_tag(tag) {
            s.tagged_faces += 1;
            s.tagged_area += after.face_area(fi);
        }
    }
    s
}

// ---------------------------------------------------------------------------------------------
// Plane knife
// ---------------------------------------------------------------------------------------------

/// Plane knife: split every face the plane `normal . x = offset` crosses, keep both halves in one
/// closed part. Faces above the plane (on the `normal` side) get `above`, the others `below`.
pub fn knife_plane(
    mesh: &PolyMesh,
    normal: Vec3,
    offset: f64,
    above: Option<&str>,
    below: Option<&str>,
    op_id: u32,
) -> Result<(PolyMesh, KnifeStats), String> {
    check_input(mesh, "knife")?;
    let l = normal.len();
    if !l.is_finite() || l < 1e-12 || !offset.is_finite() {
        return Err("knife: normal must be a non-zero vector and offset finite".into());
    }
    let n = normal / l;
    let offset = offset / l;
    let arr = plane_arrangement(mesh, n, offset);
    let out = assemble(mesh, &arr, &[below, above], op_id, 0.0, false)
        .or_else(|_| assemble(mesh, &arr, &[below, above], op_id, 0.0, true))
        .map_err(|e| format!("knife: {e}"))?;
    // A plane that runs through a face must leave edges in it: never return the part uncut without
    // a word. A plane that only passes between separate bodies of one part cuts nothing.
    let tol = 1e-9 * scale_of(mesh);
    let side = |v: Vec3| {
        let d = n.dot(v) - offset;
        if d > tol { 1 } else if d < -tol { -1 } else { 0 }
    };
    let crosses = mesh.faces.iter().any(|f| {
        let on = |w: i32| f.verts.iter().any(|&v| side(mesh.verts[v]) == w);
        on(1) && on(-1)
    });
    if crosses {
        let cut = out.faces.iter().any(|f| {
            let k = f.verts.len();
            (0..k).any(|i| {
                let (p, q) = (out.verts[f.verts[i]], out.verts[f.verts[(i + 1) % k]]);
                (p - q).len() > tol && side(p) == 0 && side(q) == 0
            })
        });
        if !cut {
            return Err("knife: the plane crosses the part but the result has no edge in it. This is an engine fault; moving the plane slightly works around it".into());
        }
    }
    let stats = stats_for(mesh, &out, above.unwrap_or(""));
    Ok((out, stats))
}

/// Split the part's triangles by a plane, exactly: vertices within 1e-12 of the part's size from
/// the plane count as on it, and each edge crossing the plane gets one shared point.
fn plane_arrangement(mesh: &PolyMesh, n: Vec3, offset: f64) -> Arrangement {
    let eps = 1e-12 * scale_of(mesh);
    let dist: Vec<f64> = mesh
        .verts
        .iter()
        .map(|&v| {
            let d = n.dot(v) - offset;
            if d.abs() <= eps { 0.0 } else { d }
        })
        .collect();
    let mut arr = Arrangement {
        verts: mesh.verts.clone(),
        kind: vec![0; mesh.verts.len()],
        vid: (0..mesh.verts.len() as u32).collect(),
        ..Default::default()
    };
    let mut edge_pt: HashMap<(usize, usize), u32> = HashMap::default();
    let face_tris = mesh.kernel_triangles();
    for (fi, ft) in face_tris.iter().enumerate() {
        let face_up = mesh.face_normal(fi).dot(n) > 0.0;
        for &t in ft {
            if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                continue;
            }
            let ti = arr.tri_face.len() as u32;
            arr.tri_face.push(fi as u32);
            let s = t.map(|v| dist[v]);
            let has_pos = s.iter().any(|&x| x > 0.0);
            let has_neg = s.iter().any(|&x| x < 0.0);
            if !(has_pos && has_neg) {
                arr.tri_split.push(false);
                arr.frags.push(t.map(|v| v as u32));
                arr.frag_tri.push(ti);
                // A triangle lying in the plane belongs to the side its solid is on.
                arr.frag_class.push(u8::from(has_pos || (!has_neg && !face_up)));
                continue;
            }
            arr.tri_split.push(true);
            // Walk the rim, inserting the crossing points; remember where the zeros are.
            let mut ring: SmallVec<[(u32, f64); 5]> = SmallVec::new();
            for k in 0..3 {
                let (p, q) = (t[k], t[(k + 1) % 3]);
                ring.push((p as u32, s[k]));
                if s[k] * s[(k + 1) % 3] < 0.0 {
                    let key = if p < q { (p, q) } else { (q, p) };
                    let id = *edge_pt.entry(key).or_insert_with(|| {
                        let (dp, dq) = (dist[key.0], dist[key.1]);
                        let tt = dp / (dp - dq);
                        arr.verts.push(mesh.verts[key.0].lerp(mesh.verts[key.1], tt));
                        arr.kind.push(1);
                        (arr.verts.len() - 1) as u32
                    });
                    ring.push((id, 0.0));
                }
            }
            let zeros: SmallVec<[usize; 2]> = (0..ring.len()).filter(|&i| ring[i].1 == 0.0).collect();
            if zeros.len() != 2 {
                // Cannot happen for a triangle with both signs; keep it whole rather than guess.
                arr.frags.push(t.map(|v| v as u32));
                arr.frag_tri.push(ti);
                arr.frag_class.push(u8::from(s.iter().sum::<f64>() > 0.0));
                continue;
            }
            let m = ring.len();
            for (from, to) in [(zeros[0], zeros[1]), (zeros[1], zeros[0])] {
                let mut piece: SmallVec<[u32; 5]> = SmallVec::new();
                let mut k = from;
                let mut side = 0.0;
                loop {
                    piece.push(ring[k].0);
                    side += ring[k].1;
                    if k == to {
                        break;
                    }
                    k = (k + 1) % m;
                }
                for j in 1..piece.len().saturating_sub(1) {
                    arr.frags.push([piece[0], piece[j], piece[j + 1]]);
                    arr.frag_tri.push(ti);
                    arr.frag_class.push(u8::from(side > 0.0));
                }
            }
        }
    }
    arr
}

// ---------------------------------------------------------------------------------------------
// Assembly
// ---------------------------------------------------------------------------------------------

/// Merge the arrangement's fragments back into faces: untouched source faces verbatim, cut faces
/// as simple polygons per (source face, class), then dissolve collinear seam points. Faces of
/// class `c` get `tags[c]` (none past the end of `tags`).
///
/// `snap` (relative to the part's size): new points closer than that to a corner of the part go
/// onto it (an imprint corner next to a facet corner); if that ever breaks the result, the
/// fragments are assembled without it. 0 keeps every point where the cut put it.
///
/// Fragments that share an edge more than once each way are refused unless `doubled`: they are
/// sound, but stray points at such an edge cannot be cleaned up, so callers ask for them last.
pub(crate) fn assemble(a: &PolyMesh, arr: &Arrangement, tags: &[Option<&str>], op_id: u32, snap: f64, doubled: bool) -> Result<PolyMesh, String> {
    if snap > 0.0 {
        match assemble_with(a, arr, tags, op_id, snap * scale_of(a), doubled) {
            Ok(m) => return Ok(m),
            Err(e) => {
                if std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
                    eprintln!("knife: snapped assembly failed ({e}); assembling without the snap");
                }
            }
        }
    }
    assemble_with(a, arr, tags, op_id, 0.0, doubled)
}

/// How close (relative to the part's size) an imprint's new point must be to a corner of the part
/// to be put on it.
const IMPRINT_SNAP: f64 = 1e-4;

fn assemble_with(a: &PolyMesh, arr: &Arrangement, tags: &[Option<&str>], op_id: u32, snap: f64, doubled: bool) -> Result<PolyMesh, String> {
    let nv = arr.verts.len();
    let scale = scale_of(a);
    // 1. Weld points the kernel made twice (a crossing right at a vertex, two crossings at one
    //    place): each new point snaps to the nearest point of higher rank within a few grid steps.
    //    Part vertices never move; a point on an edge only moves along it (onto its end vertex).
    let tol = 4e-9 * scale;
    let mut rep: Vec<u32> = (0..nv as u32).collect();
    {
        let mut used = vec![false; nv];
        for f in &arr.frags {
            for &v in f {
                used[v as usize] = true;
            }
        }
        let mut order: Vec<u32> = (0..nv as u32).filter(|&v| used[v as usize]).collect();
        order.sort_by_key(|&v| (arr.kind[v as usize], v));
        let cell = |p: Vec3| -> (i64, i64, i64) { ((p.x / tol).floor() as i64, (p.y / tol).floor() as i64, (p.z / tol).floor() as i64) };
        let mut grid: HashMap<(i64, i64, i64), SmallVec<[u32; 2]>> = HashMap::default();
        for &v in &order {
            let p = arr.verts[v as usize];
            let c = cell(p);
            if arr.kind[v as usize] > 0 {
                let mut best: Option<(u8, f64, u32)> = None;
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            let Some(list) = grid.get(&(c.0 + dx, c.1 + dy, c.2 + dz)) else { continue };
                            for &r in list {
                                let d2 = (arr.verts[r as usize] - p).len_sq();
                                if d2 <= tol * tol {
                                    let key = (arr.kind[r as usize], d2, r);
                                    if best.is_none_or(|b| (key.0, key.1) < (b.0, b.1)) {
                                        best = Some(key);
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some((_, _, r)) = best {
                    rep[v as usize] = r;
                    continue;
                }
            }
            grid.entry(c).or_default().push(v);
        }
    }
    // 1b. A new point within `snap` of a corner of the part (a cut's corner landing next to a
    //     facet corner) would leave a face of about snap^2 area: put it on that corner.
    let mut verts = arr.verts.clone();
    if snap > 0.0 {
        snap_to_part_vertices(arr, a, &mut rep, snap);
    }
    // 2. Welded fragments; drop the ones that collapsed.
    let mut frags: Vec<([u32; 3], u32, u8)> = Vec::with_capacity(arr.frags.len());
    for (i, f) in arr.frags.iter().enumerate() {
        let g = f.map(|v| rep[v as usize]);
        if g[0] == g[1] || g[1] == g[2] || g[0] == g[2] {
            continue;
        }
        frags.push((g, arr.frag_tri[i], arr.frag_class[i]));
    }
    {
        let mut directed: HashMap<(u32, u32), u32> = crate::hash::map_for(frags.len() * 3);
        for (f, _, _) in &frags {
            for k in 0..3 {
                *directed.entry((f[k], f[(k + 1) % 3])).or_insert(0) += 1;
            }
        }
        // Every edge must be used as often one way as the other. More than once each way is sound
        // (`doubled`): two faces of the part that share a straight run of three points may both
        // carry the run's long side as a diagonal of their triangles, and the faces merged from
        // them do not have it. What comes out is checked again below.
        let unpaired = |(&(u, v), &c): &(&(u32, u32), &u32)| directed.get(&(v, u)) != Some(&c) || (c > 1 && !doubled);
        let bad = directed.iter().filter(unpaired).count();
        if bad > 0 {
            if std::env::var_os("MARMOR_BOOL_TRACE").is_some() {
                let mut raw: HashMap<(u32, u32), u32> = HashMap::default();
                for f in &arr.frags {
                    for k in 0..3 {
                        *raw.entry((f[k], f[(k + 1) % 3])).or_insert(0) += 1;
                    }
                }
                let raw_bad = raw.iter().filter(|(&(u, v), &c)| raw.get(&(v, u)) != Some(&c)).count();
                eprintln!("knife: {bad} bad edges after welding, {raw_bad} before");
            }
            return Err("the cut left open or doubled edges".into());
        }
    }
    let nf = a.faces.len();
    let planar: Vec<bool> = (0..nf).map(|fi| a.faces[fi].verts.len() == 3 || face_is_planar(a, fi)).collect();
    let region = |t: u32| -> u64 {
        let f = arr.tri_face[t as usize] as usize;
        if planar[f] { f as u64 } else { (1u64 << 40) | u64::from(t) }
    };
    collapse_stray_points(&mut frags, &verts, &arr.kind, &region, doubled);
    let mut vert_frags = vec![0u32; nv];
    for (f, _, _) in &frags {
        for &v in f {
            vert_frags[v as usize] += 1;
        }
    }

    // 3. Group fragments by source face; decide which faces stay untouched.
    let mut by_face: Vec<Vec<usize>> = vec![Vec::new(); nf];
    for (i, (_, t, _)) in frags.iter().enumerate() {
        by_face[arr.tri_face[*t as usize] as usize].push(i);
    }
    let mut face_touched = vec![false; nf];
    for (t, &split) in arr.tri_split.iter().enumerate() {
        if split {
            face_touched[arr.tri_face[t] as usize] = true;
        }
    }
    let mut out_faces: Vec<Face> = Vec::with_capacity(nf + frags.len() / 2);
    for fi in 0..nf {
        let src = &a.faces[fi];
        let list = &by_face[fi];
        if list.is_empty() {
            continue;
        }
        let mapped: SmallVec<[u32; 4]> = src.verts.iter().map(|&v| rep[arr.vid[v] as usize]).collect();
        let distinct = mapped.iter().collect::<HashSet<_>>().len() == mapped.len();
        if !face_touched[fi] && distinct {
            // One class for the whole face: the area-weighted majority of its triangles.
            let mut w = [0.0f64; 256];
            for &i in list {
                let [p, q, r] = frags[i].0.map(|v| verts[v as usize]);
                w[usize::from(frags[i].2)] += (q - p).cross(r - p).len();
            }
            let class = (1..256).fold(0, |b, c| if w[c] > w[b] { c } else { b });
            let mut f = src.clone();
            f.verts = mapped.iter().map(|&v| v as usize).collect();
            if let Some(t) = tags.get(class).copied().flatten() {
                f.add_tag(t);
            }
            out_faces.push(f);
            continue;
        }
        let planar = planar[fi];
        let mut groups: HashMap<(u32, u8), Vec<[u32; 3]>> = HashMap::default();
        for &i in list {
            let (tri, t, class) = frags[i];
            let key_tri = if planar { u32::MAX } else { t };
            groups.entry((key_tri, class)).or_default().push(tri);
        }
        let mut keys: Vec<(u32, u8)> = groups.keys().copied().collect();
        keys.sort_unstable();
        for key in keys {
            for poly in merge_into_polygons(&groups[&key], &vert_frags) {
                let mut f = Face::new(poly.iter().map(|&v| v as usize).collect::<SmallVec<[usize; 4]>>(), src.lineage, op_id);
                f.tags = src.tags.clone();
                f.mat_id = src.mat_id;
                if let Some(t) = tags.get(usize::from(key.1)).copied().flatten() {
                    f.add_tag(t);
                }
                out_faces.push(f);
            }
        }
    }

    // 4. Undo zero-width spikes, then dissolve new points left between two collinear edges of
    //    exactly two faces.
    unspike(&mut out_faces, &mut verts, &arr.kind, scale);
    dissolve_collinear_points(&mut out_faces, &verts, &arr.kind, scale);

    // 5. Compact and check.
    let mut remap = vec![usize::MAX; nv];
    let mut new_verts: Vec<Vec3> = Vec::with_capacity(nv);
    for f in &mut out_faces {
        for v in f.verts.iter_mut() {
            if remap[*v] == usize::MAX {
                remap[*v] = new_verts.len();
                new_verts.push(verts[*v]);
            }
            *v = remap[*v];
        }
    }
    verts = new_verts;
    let mut out = a.clone();
    out.verts = verts;
    out.faces = out_faces;
    if count_bad_edges(&out.faces) != 0 {
        return Err("the result is not a closed manifold".into());
    }
    if snap > 0.0 && (0..out.faces.len()).any(|fi| out.face_area(fi) <= 1e-12 * scale * scale) {
        return Err("snapping left a face without area".into());
    }
    let (v0, v1) = (a.signed_volume(), out.signed_volume());
    if (v1 - v0).abs() > 1e-7 * v0.abs().fmax(1e-300) + 1e-12 * scale * scale * scale {
        return Err(format!("the cut changed the volume ({v0} -> {v1})"));
    }
    Ok(out)
}

/// Move new points onto a vertex of the part closer than `snap`: only onto a corner of every face
/// the point lies on (so a point on an edge moves along it), only in the plane of every fragment
/// around it (the surface does not move), and only when no fragment turns over or flattens;
/// fragments that shrink to an edge are dropped later. The seam moves by less than `snap`.
fn snap_to_part_vertices(arr: &Arrangement, a: &PolyMesh, rep: &mut [u32], snap: f64) {
    let mut faces_of: HashMap<u32, SmallVec<[u32; 4]>> = HashMap::default();
    let mut frags_of: HashMap<u32, SmallVec<[usize; 8]>> = HashMap::default();
    for (i, f) in arr.frags.iter().enumerate() {
        for &v in f {
            let r = rep[v as usize];
            if arr.kind[r as usize] == 0 {
                continue;
            }
            let sf = arr.tri_face[arr.frag_tri[i] as usize];
            let e = faces_of.entry(r).or_default();
            if !e.contains(&sf) {
                e.push(sf);
            }
            let fr = frags_of.entry(r).or_default();
            if !fr.contains(&i) {
                fr.push(i);
            }
        }
    }
    if faces_of.is_empty() {
        return;
    }
    // A corner of the seam: the edges between fragments of different classes at the point turn
    // by more than 30 degrees there (or there are not exactly two).
    let seam_corner = |x: u32, rep: &[u32]| -> bool {
        let mut classes: HashMap<u32, SmallVec<[u8; 2]>> = HashMap::default();
        for &i in &frags_of[&x] {
            let t = arr.frags[i].map(|v| rep[v as usize]);
            for &y in &t {
                if y != x {
                    let c = classes.entry(y).or_default();
                    if !c.contains(&arr.frag_class[i]) {
                        c.push(arr.frag_class[i]);
                    }
                }
            }
        }
        let p = arr.verts[x as usize];
        let dirs: SmallVec<[Vec3; 2]> = classes.iter().filter(|(_, c)| c.len() > 1).map(|(&y, _)| (arr.verts[y as usize] - p).normalized()).collect();
        dirs.len() != 2 || dirs[0].dot(dirs[1]) > -(30f64.to_radians().fcos())
    };
    let cell = |p: Vec3| -> (i64, i64, i64) { ((p.x / snap).floor() as i64, (p.y / snap).floor() as i64, (p.z / snap).floor() as i64) };
    let mut grid: HashMap<(i64, i64, i64), SmallVec<[u32; 2]>> = HashMap::default();
    for &v in &arr.vid {
        grid.entry(cell(arr.verts[v as usize])).or_default().push(v);
    }
    let mut pts: Vec<u32> = faces_of.keys().copied().collect();
    pts.sort_unstable();
    for x in pts {
        let p = arr.verts[x as usize];
        let c = cell(p);
        // A group with a corner of the seam goes within `snap`; points along its sides only when
        // all but on the part's corner (1/50 of that), so the sides stay straight.
        let lim = snap;
        let mut cands: SmallVec<[(f64, u32); 4]> = SmallVec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &r in grid.get(&(c.0 + dx, c.1 + dy, c.2 + dz)).into_iter().flatten() {
                        let d2 = (arr.verts[r as usize] - p).len_sq();
                        if d2 <= lim * lim && !cands.iter().any(|&(_, q)| q == r) {
                            cands.push((d2, r));
                        }
                    }
                }
            }
        }
        cands.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let on_corner = |y: u32, r: u32| faces_of[&y].iter().all(|&sf| a.faces[sf as usize].verts.iter().any(|&mv| arr.vid[mv] == r));
        'cand: for (_, r) in cands {
            if rep[x as usize] != x || !on_corner(x, r) {
                continue;
            }
            let pr = arr.verts[r as usize];
            // The new points next to `x` that are as close to `r` go with it (several crossings
            // around one corner): move them together, so no fragment between them flips.
            let mut group: SmallVec<[u32; 4]> = smallvec::smallvec![x];
            let mut k = 0;
            while k < group.len() {
                for &i in &frags_of[&group[k]] {
                    for y in arr.frags[i].map(|v| rep[v as usize]) {
                        if arr.kind[y as usize] > 0 && !group.contains(&y) && faces_of.contains_key(&y) && (arr.verts[y as usize] - pr).len_sq() <= lim * lim && on_corner(y, r) {
                            group.push(y);
                        }
                    }
                }
                k += 1;
            }
            if !group.iter().any(|&g| seam_corner(g, rep)) && group.iter().any(|&g| (arr.verts[g as usize] - pr).len() > snap / 50.0) {
                continue;
            }
            let moved = |v: u32| if group.contains(&v) { r } else { v };
            for &g in &group {
                for &i in &frags_of[&g] {
                    let t = arr.frags[i].map(|v| rep[v as usize]);
                    let m = t.map(moved);
                    if m[0] == m[1] || m[1] == m[2] || m[0] == m[2] {
                        continue;
                    }
                    let old = t.map(|v| arr.verts[v as usize]);
                    let new = m.map(|v| arr.verts[v as usize]);
                    let (no, nn) = ((old[1] - old[0]).cross(old[2] - old[0]), (new[1] - new[0]).cross(new[2] - new[0]));
                    // Turned over or flattened, unless flattened onto a line (a sliver between
                    // the seam and an edge of the part that closes up).
                    let flat = nn.dot(no) <= 1e-3 * no.len_sq() && nn.len() > 1e-6 * no.len();
                    if no.len_sq() > 0.0 && (flat || no.dot(pr - old[0]).abs() > 1e-6 * snap * no.len()) {
                        continue 'cand;
                    }
                }
            }
            for v in rep.iter_mut() {
                if group.contains(v) {
                    *v = r;
                }
            }
            break;
        }
    }
}

/// Undo zero-width spikes: a face running `p -> v -> q` along one line and back (the cut ran
/// along an edge of the part, and the kernel's tie-break left the cut's corner a few grid steps
/// beside it). The nearer of `p` and `q` belongs on the edge from `v` of the face next door: put it
/// there (on the line) and drop `v` from this face, which then runs straight from `p` to `q`.
fn unspike(faces: &mut [Face], verts: &mut [Vec3], kind: &[u8], scale: f64) {
    let tol = 1e-7 * scale;
    for _pass in 0..8 {
        let mut owner: HashMap<(usize, usize), usize> = HashMap::default();
        for (fi, f) in faces.iter().enumerate() {
            let n = f.verts.len();
            for i in 0..n {
                owner.insert((f.verts[i], f.verts[(i + 1) % n]), fi);
            }
        }
        let mut dirty: HashSet<usize> = HashSet::default();
        for fi in 0..faces.len() {
            if dirty.contains(&fi) || faces[fi].verts.len() < 4 {
                continue;
            }
            let n = faces[fi].verts.len();
            for i in 0..n {
                let fv = &faces[fi].verts;
                let (p, v, q) = (fv[(i + n - 1) % n], fv[i], fv[(i + 1) % n]);
                let (da, db) = (verts[p] - verts[v], verts[q] - verts[v]);
                let (la, lb) = (da.len(), db.len());
                if la <= 0.0 || lb <= 0.0 || da.dot(db) <= 0.0 || da.cross(db).len() > tol * la.fmax(lb) {
                    continue;
                }
                // The face next door along the longer leg, and the point that goes onto it.
                let (near, far, key) = if lb < la { (q, p, (v, p)) } else { (p, q, (q, v)) };
                let Some(&g) = owner.get(&key) else { continue };
                if g == fi || dirty.contains(&g) || faces[g].verts.contains(&near) {
                    continue;
                }
                let Some(k) = faces[g].verts.iter().position(|&x| x == key.0) else { continue };
                faces[g].verts.insert(k + 1, near);
                faces[g].uvs.clear();
                faces[fi].verts.remove(i);
                faces[fi].uvs.clear();
                if kind.get(near).copied().unwrap_or(0) > 0 {
                    let d = verts[far] - verts[v];
                    let t = (verts[near] - verts[v]).dot(d) / d.len_sq();
                    verts[near] = verts[v] + d * t;
                }
                dirty.insert(fi);
                dirty.insert(g);
                break;
            }
        }
        if dirty.is_empty() {
            break;
        }
    }
}

/// Collapse new points that are not corners of the final faces: a point inside one flat region
/// of one class, or a point in the middle of a straight seam (exactly two seam edges, collinear).
/// Each collapse moves the point onto a neighbour along a seam edge (or anywhere inside its flat
/// region), so the regions keep their exact shape; it is refused when it would fold a triangle
/// or break the link condition.
fn collapse_stray_points(frags: &mut Vec<([u32; 3], u32, u8)>, verts: &[Vec3], kind: &[u8], region: &dyn Fn(u32) -> u64, doubled: bool) {
    let key = |f: &([u32; 3], u32, u8)| (region(f.1), f.2);
    for _pass in 0..16 {
        let mut edge: HashMap<(u32, u32), usize> = crate::hash::map_for(frags.len() * 3);
        let mut vfr: HashMap<u32, SmallVec<[usize; 8]>> = HashMap::default();
        // Ends of `doubled` edges: no telling which triangles are neighbours there.
        let mut shared: HashSet<u32> = HashSet::default();
        for (i, f) in frags.iter().enumerate() {
            for k in 0..3 {
                let (u, v) = (f.0[k], f.0[(k + 1) % 3]);
                if edge.insert((u, v), i).is_some() && doubled {
                    shared.extend([u, v]);
                }
                vfr.entry(f.0[k]).or_default().push(i);
            }
        }
        let mut cand: Vec<u32> = vfr.keys().copied().filter(|&v| kind[v as usize] > 0).collect();
        cand.sort_unstable();
        let mut dead = vec![false; frags.len()];
        let mut touched = vec![false; frags.len()];
        let mut any = false;
        for x in cand {
            let inc = &vfr[&x];
            if shared.contains(&x) || inc.iter().any(|&i| touched[i]) {
                continue;
            }
            // Neighbours of x and which edges x-p are seams (the faces on both sides differ).
            let mut nbrs: SmallVec<[u32; 8]> = SmallVec::new();
            for &i in inc {
                for &v in &frags[i].0 {
                    if v != x && !nbrs.contains(&v) {
                        nbrs.push(v);
                    }
                }
            }
            let mut hard: SmallVec<[u32; 4]> = SmallVec::new();
            for &p in &nbrs {
                let (Some(&f1), Some(&f2)) = (edge.get(&(x, p)), edge.get(&(p, x))) else {
                    hard.push(p);
                    continue;
                };
                if key(&frags[f1]) != key(&frags[f2]) {
                    hard.push(p);
                }
            }
            let targets: SmallVec<[u32; 8]> = match hard.len() {
                0 => {
                    let k0 = key(&frags[inc[0]]);
                    if inc.iter().any(|&i| key(&frags[i]) != k0) {
                        continue;
                    }
                    nbrs.clone()
                }
                2 => {
                    let (p, q) = (verts[hard[0] as usize], verts[hard[1] as usize]);
                    let xx = verts[x as usize];
                    let pq = q - p;
                    let l2 = pq.len_sq();
                    let t = if l2 > 0.0 { (xx - p).dot(pq) / l2 } else { -1.0 };
                    if !(0.0..=1.0).contains(&t) || (xx - p).cross(pq).len_sq() > 1e-24 * l2 * l2 {
                        continue;
                    }
                    hard.iter().copied().collect()
                }
                _ => continue,
            };
            'target: for p in targets {
                let (Some(&f1), Some(&f2)) = (edge.get(&(x, p)), edge.get(&(p, x))) else { continue };
                let apex = |f: usize| frags[f].0.iter().copied().find(|&v| v != x && v != p).unwrap_or(x);
                let (a1, a2) = (apex(f1), apex(f2));
                // Link condition: x and p share exactly the two apexes.
                let Some(p_inc) = vfr.get(&p) else { continue };
                if shared.contains(&p) || p_inc.iter().any(|&i| touched[i]) {
                    continue;
                }
                let p_nbrs: HashSet<u32> = p_inc.iter().flat_map(|&i| frags[i].0).filter(|&v| v != p).collect();
                let common = nbrs.iter().filter(|v| p_nbrs.contains(v)).count();
                if common != 2 || a1 == a2 {
                    continue;
                }
                // No remaining triangle may fold or collapse when x moves onto p.
                let pp = verts[p as usize];
                for &i in inc {
                    if i == f1 || i == f2 {
                        continue;
                    }
                    let t = frags[i].0.map(|v| verts[v as usize]);
                    let old = (t[1] - t[0]).cross(t[2] - t[0]);
                    let nt = frags[i].0.map(|v| if v == x { pp } else { verts[v as usize] });
                    let new = (nt[1] - nt[0]).cross(nt[2] - nt[0]);
                    let ol = old.len();
                    if new.dot(old) <= 1e-9 * ol * ol || new.len() <= 1e-9 * ol {
                        continue 'target;
                    }
                }
                for &i in inc {
                    touched[i] = true;
                    if i == f1 || i == f2 {
                        dead[i] = true;
                    } else {
                        for v in frags[i].0.iter_mut() {
                            if *v == x {
                                *v = p;
                            }
                        }
                    }
                }
                any = true;
                break;
            }
        }
        if !any {
            break;
        }
        let mut k = 0;
        frags.retain(|_| {
            let keep = !dead[k];
            k += 1;
            keep
        });
    }
}

fn face_is_planar(m: &PolyMesh, fi: usize) -> bool {
    let f = &m.faces[fi];
    let n = m.face_normal(fi);
    if n.len_sq() < 0.5 {
        return false;
    }
    let p0 = m.verts[f.verts[0]];
    let ext = f.verts.iter().map(|&v| (m.verts[v] - p0).len()).fold(0.0, f64::fmax);
    f.verts.iter().all(|&v| n.dot(m.verts[v] - p0).abs() <= 1e-10 * ext.fmax(1e-300))
}

/// Merge triangles of one planar region (consistent winding) into simple polygons: grow a
/// polygon by absorbing a neighbouring triangle across one of its edges when the triangle's
/// third vertex is new, or when it fills a notch whose middle vertex then becomes interior.
pub(crate) fn merge_into_polygons(tris: &[[u32; 3]], vert_frags: &[u32]) -> Vec<Vec<u32>> {
    let mut edge_tri: HashMap<(u32, u32), usize> = crate::hash::map_for(tris.len() * 3);
    for (i, t) in tris.iter().enumerate() {
        for k in 0..3 {
            edge_tri.insert((t[k], t[(k + 1) % 3]), i);
        }
    }
    let mut used = vec![false; tris.len()];
    let mut polys = Vec::new();
    for seed in 0..tris.len() {
        if used[seed] {
            continue;
        }
        used[seed] = true;
        let mut poly: Vec<u32> = tris[seed].to_vec();
        let mut in_poly: HashSet<u32> = poly.iter().copied().collect();
        let mut absorbed: HashMap<u32, u32> = poly.iter().map(|&v| (v, 1)).collect();
        // Walk the rim edge by edge; stop after a full lap without growth.
        let mut i = 0usize;
        let mut idle = 0usize;
        while idle < poly.len() {
            let m = poly.len();
            i %= m;
            let (u, v) = (poly[i], poly[(i + 1) % m]);
            let cand = edge_tri.get(&(v, u)).copied().filter(|&t| !used[t]);
            let mut grew = false;
            if let Some(t) = cand {
                let tv = tris[t];
                let w = tv.iter().copied().find(|&x| x != u && x != v).unwrap_or(u);
                let next = poly[(i + 2) % m];
                let prev = poly[(i + m - 1) % m];
                let interior = |x: u32| absorbed.get(&x).copied().unwrap_or(0) + 1 == vert_frags[x as usize];
                if !in_poly.contains(&w) {
                    // ..u, v.. -> ..u, w, v..; keep checking from u (edge u-w).
                    poly.insert(i + 1, w);
                    in_poly.insert(w);
                    grew = true;
                } else if m > 3 && w == next && w != prev && interior(v) {
                    // ..u, v, w.. -> ..u, w..
                    let pos = (i + 1) % m;
                    poly.remove(pos);
                    in_poly.remove(&v);
                    if pos == 0 {
                        i -= 1;
                    }
                    grew = true;
                } else if m > 3 && w == prev && w != next && interior(u) {
                    // ..w, u, v.. -> ..w, v..; continue from w (edge w-v).
                    poly.remove(i);
                    in_poly.remove(&u);
                    i = if i == 0 { m - 2 } else { i - 1 };
                    grew = true;
                }
                if grew {
                    used[t] = true;
                    for x in tv {
                        *absorbed.entry(x).or_insert(0) += 1;
                    }
                }
            }
            if grew {
                idle = 0;
            } else {
                idle += 1;
                i += 1;
            }
        }
        if poly.len() >= 3 {
            polys.push(poly);
        }
    }
    polys
}

/// Remove new points (kind > 0) that sit between two collinear edges and belong to exactly two
/// faces (which then share the longer edge instead). The shape does not change.
fn dissolve_collinear_points(faces: &mut [Face], verts: &[Vec3], kind: &[u8], _scale: f64) {
    for _pass in 0..8 {
        let mut occ: HashMap<usize, SmallVec<[(usize, usize); 4]>> = HashMap::default();
        for (fi, f) in faces.iter().enumerate() {
            for (ci, &v) in f.verts.iter().enumerate() {
                if kind.get(v).copied().unwrap_or(0) > 0 {
                    occ.entry(v).or_default().push((fi, ci));
                }
            }
        }
        let mut cand: Vec<usize> = occ.iter().filter(|(_, o)| o.len() == 2).map(|(&v, _)| v).collect();
        cand.sort_unstable();
        let mut dirty: HashSet<usize> = HashSet::default();
        let mut removed = 0usize;
        for x in cand {
            let o = &occ[&x];
            let ((f1, c1), (f2, c2)) = (o[0], o[1]);
            if f1 == f2 || dirty.contains(&f1) || dirty.contains(&f2) {
                continue;
            }
            let (a1, b1) = (&faces[f1].verts, &faces[f2].verts);
            if a1.len() <= 3 || b1.len() <= 3 {
                continue;
            }
            let (n1, m1) = (a1.len(), b1.len());
            let (p, q) = (a1[(c1 + n1 - 1) % n1], a1[(c1 + 1) % n1]);
            let (p2, q2) = (b1[(c2 + m1 - 1) % m1], b1[(c2 + 1) % m1]);
            if !(p == q2 && q == p2) {
                continue;
            }
            let (pp, qq, xx) = (verts[p], verts[q], verts[x]);
            let pq = qq - pp;
            let l2 = pq.len_sq();
            if l2 <= 0.0 {
                continue;
            }
            let t = (xx - pp).dot(pq) / l2;
            if !(0.0..=1.0).contains(&t) || (xx - pp).cross(pq).len_sq() > 1e-24 * l2 * l2 {
                continue;
            }
            faces[f1].verts.remove(c1);
            faces[f2].verts.remove(c2);
            dirty.insert(f1);
            dirty.insert(f2);
            removed += 1;
        }
        if removed == 0 {
            break;
        }
    }
}
