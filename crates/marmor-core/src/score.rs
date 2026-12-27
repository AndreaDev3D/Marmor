//! Open cut lines (parity backlog E2): Blender's knife with an open path, Connect Vertex Path and
//! Connect Vertex Pairs.
//!
//! - [`score_lines`]: open 2D polylines projected along a view direction onto the part (Knife
//!   Project with an open line). Only the faces seen from the view are cut, or every face the line
//!   passes over with `through`.
//! - [`connect_path`]: a path of points on the surface, cut face to face along the surface.
//! - [`connect_verts`]: Connect Vertex Pairs, splitting each face between its selected vertices.
//!
//! The first two sweep the line into an open ribbon and cut the part along the ribbon with the
//! exact kernel (`boolean_exact_open.rs`): new points lie on the part's own faces, so the shape and
//! the volume do not change. A line that ends inside a face is joined to a corner of that face by
//! one extra edge (Blender's knife adds the same link), so every face stays a simple polygon.
//! Faces left of the line (seen from the view, walking along the line) get `<tag>_l`, faces right
//! of it `<tag>_r`; the scored edges are `edges="tag:<tag>_l and tag:<tag>_r"`.

use crate::fmath::Fmath;
use crate::bvh::TriBvh;
use crate::knife::{check_input, projection_frame, scale_of};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::selection::VertSelector;
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};

/// What a scoring operation did.
#[derive(Debug, Clone, Default)]
pub struct ScoreStats {
    pub faces_before: usize,
    pub faces_after: usize,
    pub new_verts: usize,
    /// Edges along the line (edges between a `<tag>_l` and a `<tag>_r` face, less the end links).
    pub scored_edges: usize,
    /// Extra edges joining line ends inside a face to a corner.
    pub links: usize,
}

impl ScoreStats {
    pub fn summary(&self, what: &str, tag: &str) -> String {
        let links = if self.links > 0 { format!(" + {} end link(s)", self.links) } else { String::new() };
        format!(
            "{what}: faces {}->{} (+{} verts), {} scored edge(s){links}; select them with edges=\"tag:{tag}_l and tag:{tag}_r\"",
            self.faces_before, self.faces_after, self.new_verts, self.scored_edges
        )
    }
}

/// Options for [`score_lines`].
#[derive(Debug, Clone)]
pub struct ScoreOptions {
    /// Direction the lines are seen from (pointing at the viewer).
    pub dir: Vec3,
    pub tag: String,
    /// Cut every face under the line (front and back), not only the faces seen from `dir`.
    pub through: bool,
}

/// Clean an open polyline: finite, no repeated points, at least 2 points, not crossing itself.
pub(crate) fn clean_line(pts: &[(f64, f64)], idx: usize) -> Result<Vec<(f64, f64)>, String> {
    let name = if idx == 0 { "line".to_string() } else { format!("line {}", idx + 1) };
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
    if out.len() < 2 {
        return Err(format!("{name} needs at least 2 distinct points"));
    }
    let cross = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let n = out.len();
    for i in 0..n - 1 {
        for j in (i + 2)..n - 1 {
            let (a, b, c, d) = (out[i], out[i + 1], out[j], out[j + 1]);
            let (o1, o2, o3, o4) = (cross(a, b, c), cross(a, b, d), cross(c, d, a), cross(c, d, b));
            if o1 * o2 < 0.0 && o3 * o4 < 0.0 {
                return Err(format!("{name} crosses itself (segments {} and {})", i + 1, j + 1));
            }
        }
    }
    Ok(out)
}

/// Strip of quads through `pts`, each point swept from `-lo[i]` to `+hi[i]` along `nrm[i]`.
/// Triangles face `tangent x normal` (the right side of the line).
fn ribbon(pts: &[Vec3], nrm: &[Vec3], lo: &[f64], hi: &[f64]) -> PolyMesh {
    let mut m = PolyMesh::new();
    for i in 0..pts.len() {
        m.add_vert(pts[i] - nrm[i] * lo[i]);
        m.add_vert(pts[i] + nrm[i] * hi[i]);
    }
    for i in 0..pts.len() - 1 {
        let (a0, a1, b0, b1) = (2 * i, 2 * i + 1, 2 * i + 2, 2 * i + 3);
        m.add_face(SmallVec::from_slice(&[a0, b0, b1]), 0, None);
        m.add_face(SmallVec::from_slice(&[a0, b1, a1]), 0, None);
    }
    m.surface = true;
    m
}

/// Cut `mesh` along `ribbon` with retries (as the closed knife does), tag the sides.
fn cut_scored(
    mesh: &PolyMesh,
    ribbon: &PolyMesh,
    what: &str,
    keep: &dyn Fn(usize, Vec3, Vec3) -> bool,
    tag: &str,
    op_id: u32,
) -> Result<(PolyMesh, usize), String> {
    let tl = format!("{tag}_l");
    let tr = format!("{tag}_r");
    let tags = [None, Some(tl.as_str()), Some(tr.as_str())];
    let scale = scale_of(mesh).fmax(scale_of(ribbon));
    let nudges = [(1u32, 0.0), (2, 0.0), (3, 0.0), (1, 1e-6), (1, 1e-5)];
    let mut last = String::new();
    for (attempt, nudge) in nudges {
        let moved;
        let tool = if nudge > 0.0 {
            let mut t = ribbon.clone();
            t.translate(Vec3::new(0.3141, 0.5926, 0.7536).normalized() * (nudge * scale));
            moved = t;
            &moved
        } else {
            ribbon
        };
        match crate::boolean::exact_score(mesh, tool, attempt, keep) {
            Ok(sa) => match crate::knife::assemble(mesh, &sa.arr, &tags, op_id, 0.0, false) {
                Ok(m) => return Ok((m, sa.connectors.len())),
                Err(e) => last = e,
            },
            Err(e) if e.starts_with("coplanar") => {
                return Err(format!("{what}: the line runs exactly along a face of the part; move it slightly"));
            }
            Err(e) if e.starts_with("nothing to cut") => {
                return Err(format!("{what}: the line misses the part (or only crosses faces turned away from dir; try through=true)"));
            }
            Err(e) => last = e,
        }
    }
    Err(format!("{what}: could not cut the part cleanly ({last})"))
}

fn stats(before: &PolyMesh, after: &PolyMesh, tag: &str, links: usize) -> ScoreStats {
    let (tl, tr) = (format!("{tag}_l"), format!("{tag}_r"));
    let mut side: HashMap<(usize, usize), u8> = HashMap::default();
    for f in &after.faces {
        let bit = u8::from(f.has_tag(&tl)) | (u8::from(f.has_tag(&tr)) << 1);
        if bit == 0 {
            continue;
        }
        let n = f.verts.len();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            *side.entry((a.min(b), a.max(b))).or_insert(0) |= bit;
        }
    }
    ScoreStats {
        faces_before: before.faces.len(),
        faces_after: after.faces.len(),
        new_verts: after.verts.len().saturating_sub(before.verts.len()),
        // The end links also lie between the two sides; count only the line itself.
        scored_edges: side.values().filter(|&&b| b == 3).count().saturating_sub(links),
        links,
    }
}

/// Knife with open lines: each polyline (2D points in the plane perpendicular to `opts.dir`,
/// axes from [`projection_frame`]) is projected along `opts.dir` onto the part and scored into
/// its faces. The shape does not change.
pub fn score_lines(mesh: &PolyMesh, lines: &[Vec<(f64, f64)>], opts: &ScoreOptions, op_id: u32) -> Result<(PolyMesh, ScoreStats), String> {
    check_input(mesh, "imprint")?;
    if opts.tag.trim().is_empty() {
        return Err("imprint: tag must not be empty".into());
    }
    if lines.is_empty() {
        return Err("imprint: no line given".into());
    }
    let (right, up, d) = projection_frame(opts.dir).map_err(|e| format!("imprint: {e}"))?;
    let cleaned: Vec<Vec<(f64, f64)>> =
        lines.iter().enumerate().map(|(i, l)| clean_line(l, i)).collect::<Result<_, _>>().map_err(|e| format!("imprint: {e}"))?;
    let mut out = mesh.clone();
    let mut links = 0;
    for (li, line) in cleaned.iter().enumerate() {
        let scale = scale_of(&out);
        let bvh = TriBvh::build(&out);
        let bb = out.aabb();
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
        let margin = 0.25 * (hi - lo) + 1e-3 * scale;
        // A line ending exactly on a vertex or an edge of the part stops there (the exact cut puts
        // the end on it).
        let pts: Vec<Vec3> = line.iter().map(|&(x, y)| right * x + up * y).collect();
        let base = |p: Vec3| p - d * p.dot(d);
        let pts: Vec<Vec3> = pts.into_iter().map(base).collect();
        let nrm = vec![d; pts.len()];
        let lo_v = vec![-(lo - margin); pts.len()];
        let hi_v = vec![hi + margin; pts.len()];
        let rib = ribbon(&pts, &nrm, &lo_v, &hi_v);
        let through = opts.through;
        let keep = |face: usize, n: Vec3, p: Vec3| -> bool {
            if through {
                return true;
            }
            if n.dot(d) <= 1e-9 {
                return false;
            }
            bvh.raycast_min_t(p + d * (1e-9 * scale), d, 1e-9 * scale, Some(face)).is_none()
        };
        let (m, l) = cut_scored(&out, &rib, "imprint", &keep, &opts.tag, op_id)?;
        // Whatever went wrong inside the cut, a line must come out as edges of the part (new
        // ones, or the existing edges it runs along): never drop one without a word.
        if !has_edge_along(&m, line, right, up, 1e-7 * scale) {
            let name = if cleaned.len() == 1 { "the line".to_string() } else { format!("line {}", li + 1) };
            let (a, b) = (line[0], line[line.len() - 1]);
            return Err(format!(
                "imprint: {name} (from ({:.4}, {:.4}) to ({:.4}, {:.4})) could not be cut: the result has no edge along it. This is an engine fault; moving its ends slightly works around it",
                a.0, a.1, b.0, b.1
            ));
        }
        out = m;
        links += l;
    }
    let st = stats(mesh, &out, &opts.tag, links);
    Ok((out, st))
}

/// Whether some edge of `mesh`, seen along the view (`right`, `up`), lies on the 2D polyline
/// `line`: its ends and its midpoint within `tol` of the line (so an edge may run across a
/// straight-through corner of the line, but not cut a bend), and not a point.
fn has_edge_along(mesh: &PolyMesh, line: &[(f64, f64)], right: Vec3, up: Vec3, tol: f64) -> bool {
    let flat = |v: Vec3| (v.dot(right), v.dot(up));
    let near_seg = |p: (f64, f64), a: (f64, f64), b: (f64, f64)| -> bool {
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        let l2 = ex * ex + ey * ey;
        let s = if l2 > 0.0 { (((p.0 - a.0) * ex + (p.1 - a.1) * ey) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let (qx, qy) = (a.0 + ex * s - p.0, a.1 + ey * s - p.1);
        qx * qx + qy * qy <= tol * tol
    };
    mesh.faces.iter().any(|f| {
        let n = f.verts.len();
        (0..n).any(|k| {
            let (p, q) = (flat(mesh.verts[f.verts[k]]), flat(mesh.verts[f.verts[(k + 1) % n]]));
            let mid = (0.5 * (p.0 + q.0), 0.5 * (p.1 + q.1));
            let on = |x: (f64, f64)| line.windows(2).any(|w| near_seg(x, w[0], w[1]));
            ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)) > tol * tol && on(p) && on(q) && on(mid)
        })
    })
}

/// Surface normal at a point on the surface: the mean of the normals of every triangle within
/// `tol` of it (so a point on an edge or a corner gets the blend of its faces).
fn surface_normal(bvh: &TriBvh, p: Vec3, tol: f64) -> Option<Vec3> {
    let q = crate::math::Aabb { min: p - Vec3::new(tol, tol, tol), max: p + Vec3::new(tol, tol, tol) };
    let mut ids = Vec::new();
    bvh.query_aabb(&q, 0.0, &mut ids);
    let mut sum = Vec3::ZERO;
    let mut seen: Vec<Vec3> = Vec::new();
    for i in ids {
        let t = &bvh.tris()[i];
        if (crate::bvh::closest_pt_on_tri(p, t.v0, t.v1, t.v2) - p).len() <= tol && !seen.iter().any(|s| s.dot(t.normal) > 1.0 - 1e-9) {
            seen.push(t.normal);
            sum += t.normal;
        }
    }
    (sum.len() > 1e-9).then(|| sum.normalized())
}

/// Connect Vertex Path along the surface: cut the faces along a path of points (each moved onto
/// the nearest point of the surface). Ends on a vertex join it; ends inside a face are linked to
/// a corner of that face.
pub fn connect_path(mesh: &PolyMesh, points: &[Vec3], tag: &str, op_id: u32) -> Result<(PolyMesh, ScoreStats), String> {
    check_input(mesh, "connect")?;
    if tag.trim().is_empty() {
        return Err("connect: tag must not be empty".into());
    }
    if points.iter().any(|p| !p.is_finite()) {
        return Err("connect: path points must be finite".into());
    }
    let scale = scale_of(mesh);
    let bvh = TriBvh::build(mesh);
    let mut pts: Vec<Vec3> = Vec::with_capacity(points.len());
    let mut nrm: Vec<Vec3> = Vec::with_capacity(points.len());
    for (i, &p) in points.iter().enumerate() {
        let h = bvh.closest_point(p).ok_or("connect: the part has no faces")?;
        if h.dist > 0.05 * scale {
            return Err(format!(
                "connect: path point {} ({:.4}, {:.4}, {:.4}) is {:.4} away from the surface; give points on the part",
                i + 1,
                p.x,
                p.y,
                p.z,
                h.dist
            ));
        }
        if pts.last().is_some_and(|q: &Vec3| (*q - h.point).len() <= 1e-9 * scale) {
            continue;
        }
        let n = surface_normal(&bvh, h.point, 1e-7 * scale).unwrap_or(h.normal);
        pts.push(h.point);
        nrm.push(n);
    }
    if pts.len() < 2 {
        return Err("connect: the path needs at least 2 distinct points".into());
    }
    // A point on an edge or a corner takes the normals of the faces its own segments run over
    // (seen a short way along each segment), not every face around it.
    let probe = |p: Vec3, q: Vec3| -> Option<Vec3> {
        let h = bvh.closest_point(p + (q - p) * 1e-3)?;
        surface_normal(&bvh, h.point, 1e-9 * scale).or(Some(h.normal))
    };
    let m = pts.len();
    for i in 0..m {
        let mut sum = Vec3::ZERO;
        for j in [i.wrapping_sub(1), i + 1] {
            if j < m {
                if let Some(n) = probe(pts[i], pts[j]) {
                    sum += n;
                }
            }
        }
        if sum.len() > 1e-9 {
            nrm[i] = sum.normalized();
        }
    }
    // Ribbon half-height per point: deeper than the chords sink below (or rise above) the surface.
    let mut depth = vec![0.0f64; pts.len()];
    for i in 0..pts.len() - 1 {
        let mut dmax = 0.0f64;
        for k in 1..8 {
            let q = pts[i].lerp(pts[i + 1], k as f64 / 8.0);
            dmax = dmax.fmax(bvh.surface_distance(q).unwrap_or(0.0));
        }
        depth[i] = depth[i].fmax(dmax);
        depth[i + 1] = depth[i + 1].fmax(dmax);
    }
    let half: Vec<f64> = depth.iter().map(|&d| 3.0 * d + 0.01 * scale).collect();
    // A path ending on a vertex or an edge stops there (the exact cut puts the end on it).
    let rib = ribbon(&pts, &nrm, &half, &half);
    // Cut only faces turned the same way as the path's surface near them (not the far side of a
    // thin wall the ribbon reaches).
    let keep = |_face: usize, tn: Vec3, p: Vec3| -> bool {
        let mut best = (f64::MAX, Vec3::ZERO);
        for i in 0..pts.len() - 1 {
            let (a, b) = (pts[i], pts[i + 1]);
            let ab = b - a;
            let t = if ab.len_sq() > 0.0 { ((p - a).dot(ab) / ab.len_sq()).clamp(0.0, 1.0) } else { 0.0 };
            let dd = (a + ab * t - p).len();
            if dd < best.0 {
                best = (dd, nrm[i] * (1.0 - t) + nrm[i + 1] * t);
            }
        }
        tn.dot(best.1) > 1e-6 * best.1.len()
    };
    let (out, links) = cut_scored(mesh, &rib, "connect", &keep, tag, op_id)?;
    // As for imprint: the path must come out as edges of the part, never be dropped silently.
    let tol = 1e-7 * scale;
    let on_rib = |p: Vec3| {
        rib.faces.iter().any(|f| {
            let [a, b, c] = [0, 1, 2].map(|k| rib.verts[f.verts[k]]);
            (crate::bvh::closest_pt_on_tri(p, a, b, c) - p).len() <= tol
        })
    };
    let along = out.faces.iter().any(|f| {
        let n = f.verts.len();
        (0..n).any(|k| {
            let (p, q) = (out.verts[f.verts[k]], out.verts[f.verts[(k + 1) % n]]);
            (p - q).len() > tol && on_rib(p) && on_rib(q)
        })
    });
    if !along {
        return Err(
            "connect: the path could not be cut: the result has no edge along it. This is an engine fault; moving its ends slightly works around it"
                .into(),
        );
    }
    let st = stats(mesh, &out, tag, links);
    Ok((out, st))
}

/// Connect Vertex Pairs: in every face holding two or more selected vertices that are not
/// neighbours along the face, split the face between them (consecutive selected vertices in face
/// order, so three selected corners of a hexagon cut out a triangle). Returns the number of new
/// edges.
pub fn connect_verts(mesh: &PolyMesh, verts: &VertSelector, op_id: u32) -> Result<(PolyMesh, usize), String> {
    if mesh.faces.is_empty() {
        return Err("connect: the part has no faces".into());
    }
    let sel: HashSet<usize> = verts.select(mesh).into_iter().collect();
    if sel.len() < 2 {
        return Err(format!("connect: the selection has {} vertex(es); select at least two on one face", sel.len()));
    }
    let mut out = mesh.clone();
    out.faces.clear();
    let mut new_edges = 0usize;
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        let picks: Vec<usize> = (0..n).filter(|&i| sel.contains(&f.verts[i])).collect();
        let adjacent = |a: usize, b: usize| (a + 1) % n == b || (b + 1) % n == a;
        let k = picks.len();
        let chords: Vec<(usize, usize)> = if k < 2 {
            Vec::new()
        } else if k == 2 {
            if adjacent(picks[0], picks[1]) { Vec::new() } else { vec![(picks[0], picks[1])] }
        } else {
            (0..k).map(|i| (picks[i], picks[(i + 1) % k])).filter(|&(a, b)| !adjacent(a, b)).collect()
        };
        if chords.is_empty() {
            out.faces.push(f.clone());
            continue;
        }
        check_chords(mesh, fi, &chords)?;
        let piece = |from: usize, to: usize| -> SmallVec<[usize; 4]> {
            let mut v = SmallVec::new();
            let mut i = from;
            loop {
                v.push(i);
                if i == to {
                    break;
                }
                i = (i + 1) % n;
            }
            v
        };
        let mut polys: Vec<SmallVec<[usize; 4]>> = Vec::new();
        if k == 2 {
            let (a, b) = chords[0];
            polys.push(piece(a, b));
            polys.push(piece(b, a));
        } else {
            for &(a, b) in &chords {
                polys.push(piece(a, b));
            }
            // The middle: the selected corners in face order (boundary edges between neighbours).
            polys.push(picks.iter().copied().collect());
        }
        new_edges += chords.len();
        for corners in polys {
            let mut nf = f.clone();
            nf.verts = corners.iter().map(|&c| f.verts[c]).collect();
            if f.uvs.len() == n {
                nf.uvs = corners.iter().map(|&c| f.uvs[c]).collect();
            }
            nf.op_id = op_id;
            out.faces.push(nf);
        }
    }
    if new_edges == 0 {
        return Err("connect: no face holds two selected vertices that are not already joined by an edge".into());
    }
    crate::loop_tools::finalize("connect", mesh, &out, false)?;
    Ok((out, new_edges))
}

/// Each chord must run inside its face (seen along the face normal).
fn check_chords(mesh: &PolyMesh, fi: usize, chords: &[(usize, usize)]) -> Result<(), String> {
    let f = &mesh.faces[fi];
    let n = f.verts.len();
    let nrm = mesh.face_normal(fi);
    if nrm.len_sq() < 0.5 {
        return Err(format!("connect: face {fi} is degenerate"));
    }
    let ux = if nrm.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = (ux - nrm * ux.dot(nrm)).normalized();
    let w = nrm.cross(u);
    let p2: Vec<(f64, f64)> = f.verts.iter().map(|&v| (mesh.verts[v].dot(u), mesh.verts[v].dot(w))).collect();
    let cross = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    for &(a, b) in chords {
        let (pa, pb) = (p2[a], p2[b]);
        let mid = ((pa.0 + pb.0) * 0.5, (pa.1 + pb.1) * 0.5);
        let mut inside = false;
        for i in 0..n {
            let (p, q) = (p2[i], p2[(i + 1) % n]);
            if (p.1 > mid.1) != (q.1 > mid.1) && p.0 + (mid.1 - p.1) / (q.1 - p.1) * (q.0 - p.0) > mid.0 {
                inside = !inside;
            }
        }
        let mut blocked = !inside;
        for i in 0..n {
            let j = (i + 1) % n;
            if [i, j].contains(&a) || [i, j].contains(&b) {
                continue;
            }
            let (p, q) = (p2[i], p2[j]);
            if cross(pa, pb, p) * cross(pa, pb, q) < 0.0 && cross(p, q, pa) * cross(p, q, pb) < 0.0 {
                blocked = true;
            }
        }
        if blocked {
            let (va, vb) = (mesh.verts[f.verts[a]], mesh.verts[f.verts[b]]);
            return Err(format!(
                "connect: vertices ({:.3}, {:.3}, {:.3}) and ({:.3}, {:.3}, {:.3}) cannot be joined inside their face (it is concave there)",
                va.x, va.y, va.z, vb.x, vb.y, vb.z
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The guard that refuses a line the cut lost: a box seen from the top has edges along its
    /// top rim, none across the middle of the top face.
    #[test]
    fn has_edge_along_sees_only_edges_on_the_line() {
        let m = crate::primitives::make_box(2.0, 2.0, 2.0, 0);
        let (right, up) = (Vec3::X, Vec3::Y);
        assert!(has_edge_along(&m, &[(-1.0, 1.0), (1.0, 1.0)], right, up, 1e-9));
        assert!(has_edge_along(&m, &[(-1.0, -1.0), (-1.0, 0.0), (-1.0, 1.0)], right, up, 1e-9));
        assert!(!has_edge_along(&m, &[(-1.0, 0.0), (1.0, 0.0)], right, up, 1e-9));
        assert!(!has_edge_along(&m, &[(0.0, -1.0), (0.0, 1.0)], right, up, 1e-9));
        // A bend at a corner of the box: the rim edges lie along both of its legs.
        assert!(has_edge_along(&m, &[(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)], right, up, 1e-9));
        // A line along only part of a rim edge: the edge runs past its end.
        assert!(!has_edge_along(&m, &[(-1.0, 0.0), (-1.0, 1.0)], right, up, 1e-9));
        // A line from corner to corner across the face: its ends are on edges, none lies on it.
        assert!(!has_edge_along(&m, &[(-1.0, -1.0), (1.0, 1.0)], right, up, 1e-9));
    }
}
