//! Grooves along paths on the surface (parity backlog E2): V, U or square channels cut along
//! projected outlines or along chains of edges, on flat or curved faces.
//!
//! Every path is put on the surface first: a projected outline is resampled where the surface
//! bends away from the straight chord (so the groove follows a sphere or a cylinder), and every
//! point takes the surface normal there; an edge path takes the angle-weighted vertex normals.
//! Faces of earlier grooves (tagged with the groove tag or `groove_wall` / `groove_floor` /
//! `groove_bevel`) are ignored while projecting, and the surface is continued across their gap,
//! so a new groove crossing an old one runs at the old surface level instead of dipping in.
//!
//! A cutter is swept along each path: at each point the profile is laid out across the path
//! (width along `tangent x normal`, depth along `-normal`, rising above the surface by a margin)
//! and mitred at bends so the walls stay parallel. Path points too close to a sharp corner for the
//! mitre are dropped, so corners down to 30 degrees keep a clean mitre. An open path is capped at
//! both ends, a closed one forms a ring. All cutters of one call are united and subtracted in one
//! boolean, so crossings and T-junctions are clean.
//!
//! The boolean leaves the faces it touched in triangles. Afterwards the triangles that came from
//! the same original face (or the same cutter face) are merged back into polygons when they are
//! coplanar, and untouched faces get their original polygon back, so the part outside the groove
//! has the same faces and the same shading as before.

use crate::fmath::Fmath;
use crate::boolean::{boolean_op, has_self_intersections, BoolOp};
use crate::face_restore::{restore_polygons, FaceSource};
use crate::bvh::TriBvh;
use crate::invariants::MeshInvariants;
use crate::knife::{projection_frame, scale_of};
use crate::math::Vec3;
use crate::mesh::{Face, PolyMesh};
use crate::selector::EdgeSelector;
use smallvec::SmallVec;

/// Tag of the groove's side walls (and the end walls of an open groove).
pub const TAG_WALL: &str = "groove_wall";
/// Tag of the groove's floor (profile segments within 30 degrees of level).
pub const TAG_FLOOR: &str = "groove_floor";
/// Tag of the rounded or chamfered top edges (`edge_bevel`).
pub const TAG_BEVEL: &str = "groove_bevel";

/// Cross-section of a groove.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrooveProfile {
    V,
    U,
    Square,
}

impl GrooveProfile {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "v" => Ok(Self::V),
            "u" | "round" => Ok(Self::U),
            "square" | "box" | "rect" => Ok(Self::Square),
            other => Err(format!("unknown groove profile '{other}' (use \"v\", \"u\" or \"square\")")),
        }
    }
}

#[derive(Debug, Clone)]
pub struct GrooveOptions {
    pub width: f64,
    pub depth: f64,
    pub profile: GrooveProfile,
    pub tag: String,
    /// Width of the bevel on the two top edges (0 = sharp edges).
    pub edge_bevel: f64,
    /// Segments of that bevel (1 = chamfer, more = rounded).
    pub edge_segs: usize,
}

impl GrooveOptions {
    pub fn new(width: f64, depth: f64, profile: GrooveProfile, tag: &str) -> Self {
        Self { width, depth, profile, tag: tag.to_string(), edge_bevel: 0.0, edge_segs: 1 }
    }
}

#[derive(Debug, Clone, Default)]
pub struct GrooveStats {
    pub paths: usize,
    pub points: usize,
    pub removed_volume: f64,
    pub tagged_faces: usize,
    /// Faces of the part before the groove.
    pub faces_before: usize,
    /// Faces straight out of the boolean.
    pub faces_boolean: usize,
    /// Faces after merging the boolean's triangles back into polygons.
    pub faces_after: usize,
}

impl GrooveStats {
    pub fn summary(&self, tag: &str) -> String {
        format!(
            "groove: {} path(s), {} points, removed volume {:.6}; tag '{tag}' on {} faces; faces {} -> {} (boolean gave {})",
            self.paths, self.points, self.removed_volume, self.tagged_faces, self.faces_before, self.faces_after, self.faces_boolean
        )
    }
}

/// A path on the surface: points, surface normals, closed or not.
struct SurfacePath {
    pts: Vec<Vec3>,
    nrm: Vec<Vec3>,
    closed: bool,
}

fn check_opts(o: &GrooveOptions) -> Result<(), String> {
    if !(o.width.is_finite() && o.width > 0.0) {
        return Err("groove: width must be > 0".into());
    }
    if !(o.depth.is_finite() && o.depth > 0.0) {
        return Err("groove: depth must be > 0".into());
    }
    if o.tag.trim().is_empty() {
        return Err("groove: tag must not be empty".into());
    }
    if !(o.edge_bevel.is_finite() && o.edge_bevel >= 0.0) {
        return Err("groove: edge_bevel must be >= 0".into());
    }
    if !(1..=16).contains(&o.edge_segs) {
        return Err("groove: edge_segs must be 1..16".into());
    }
    Ok(())
}

/// A profile point `(across, up)` and whether it belongs to a top-edge bevel.
type ProfPt = (f64, f64, bool);

/// Profile points from one rim to the other, below the surface by up to `depth` and rising
/// `lift` above it at the rims, with the top edges bevelled when asked.
fn profile_points(o: &GrooveOptions, lift: f64) -> Result<Vec<ProfPt>, String> {
    let h = o.width * 0.5;
    let base: Vec<(f64, f64)> = match o.profile {
        // The walls meet the surface `width` apart and run on straight up to the lift.
        GrooveProfile::V => {
            let top = h * (1.0 + lift / o.depth);
            vec![(-top, lift), (0.0, -o.depth), (top, lift)]
        }
        GrooveProfile::Square => vec![(-h, lift), (-h, -o.depth), (h, -o.depth), (h, lift)],
        GrooveProfile::U => {
            let rv = o.depth.fmin(h);
            let n = 8;
            // The walls run straight down to where the round bottom starts. When the groove is no
            // deeper than half its width that is at the surface itself, and a ring of cutter
            // points lying exactly in the faces of the part makes the boolean's seam a chain of
            // zero-area slivers (they fold on a faceted hull). So the walls end a little below the
            // surface: the rims stay `width` apart and the corner moves off the arc by about
            // s^2 / width, far less than the arc's own chord error.
            let s = 0.1 * rv * (std::f64::consts::PI / n as f64).fsin();
            let v0 = (-o.depth + rv).fmin(-s);
            let mut v = vec![(-h, lift), (-h, v0)];
            for k in 1..n {
                let a = std::f64::consts::PI * (1.0 + k as f64 / n as f64);
                v.push((h * a.fcos(), -o.depth + rv + rv * a.fsin()));
            }
            v.push((h, v0));
            v.push((h, lift));
            v
        }
    };
    let mut pts: Vec<ProfPt> = base.into_iter().map(|(u, v)| (u, v, false)).collect();
    if o.edge_bevel > 0.0 {
        pts = bevel_left(&pts, o.edge_bevel, o.edge_segs, lift)?;
        let mirror = |p: &[ProfPt]| -> Vec<ProfPt> { p.iter().rev().map(|&(u, v, b)| (-u, v, b)).collect() };
        pts = mirror(&bevel_left(&mirror(&pts), o.edge_bevel, o.edge_segs, lift)?);
    }
    Ok(pts)
}

/// Bevel the left rim (where the profile first goes below the surface): the material edge there
/// is replaced by a chamfer (`segs = 1`) or a rounded edge from `e` out on the surface to `e`
/// down the wall; above the surface the cutter carries the bevel's first edge on a little and
/// then rises straight up.
fn bevel_left(p: &[ProfPt], e: f64, segs: usize, lift: f64) -> Result<Vec<ProfPt>, String> {
    let i = (0..p.len() - 1)
        .find(|&i| p[i].1 >= 0.0 && p[i + 1].1 < 0.0)
        .ok_or("groove: the profile does not cross the surface")?;
    let (a, b) = (p[i], p[i + 1]);
    let s = a.1 / (a.1 - b.1);
    let r = (a.0 + (b.0 - a.0) * s, 0.0);
    // Walk e down the profile from the rim.
    let mut left = e;
    let mut cur = r;
    let mut j = i + 1;
    let mut end = None;
    while j < p.len() {
        let seg = ((p[j].0 - cur.0).powi(2) + (p[j].1 - cur.1).powi(2)).sqrt();
        if seg >= left {
            let f = left / seg;
            end = Some(((cur.0 + (p[j].0 - cur.0) * f, cur.1 + (p[j].1 - cur.1) * f), j));
            break;
        }
        left -= seg;
        cur = (p[j].0, p[j].1);
        j += 1;
        if p[j - 1].0 >= 0.0 {
            break;
        }
    }
    let Some((bpt, jn)) = end.filter(|&((u, _), _)| u < -1e-12) else {
        return Err("groove: edge_bevel is too large for this groove (it must stay on the wall above the bottom)".into());
    };
    let apt = (r.0 - e, 0.0);
    let mut out: Vec<ProfPt> = vec![(apt.0, lift, true), (apt.0, apt.1, true)];
    for k in 1..segs {
        let t = k as f64 / segs as f64;
        let w = |x: f64, y: f64, z: f64| (1.0 - t) * (1.0 - t) * x + 2.0 * t * (1.0 - t) * y + t * t * z;
        out.push((w(apt.0, r.0, bpt.0), w(apt.1, r.1, bpt.1), true));
    }
    out.push((bpt.0, bpt.1, true));
    // No cutter point on the surface itself: a cutter point lying exactly in the part's face
    // makes the seam a chain of zero-area slivers (see the U profile). The bevel's first edge is
    // carried on above the surface (half its drop below it), so it still meets the surface
    // exactly at the bevel's outer edge and the cut is the same.
    let (p1, q) = (out[2], out[1]);
    let h = (0.5 * -p1.1).fmin(0.5 * lift);
    let x = q.0 + (q.0 - p1.0) * h / -p1.1;
    out[0].0 = x;
    out[1] = (x, h, true);
    out.extend_from_slice(&p[jn..]);
    Ok(out)
}

/// Class tag of the profile segment from `a` to `b` (the closing top segment is a wall).
fn segment_tag(a: ProfPt, b: ProfPt) -> &'static str {
    if a.2 && b.2 {
        return TAG_BEVEL;
    }
    let (du, dv) = (b.0 - a.0, b.1 - a.1);
    if dv.abs() <= du.abs() * (30f64).to_radians().ftan() && a.1 < 0.0 && b.1 < 0.0 {
        TAG_FLOOR
    } else {
        TAG_WALL
    }
}

/// Sweep the profile along the path into a closed cutter.
fn sweep(path: &SurfacePath, prof: &[ProfPt], tag: &str) -> Result<PolyMesh, String> {
    let n = path.pts.len();
    let seg_dir = |i: usize| -> Vec3 { (path.pts[(i + 1) % n] - path.pts[i]).normalized() };
    let mut m = PolyMesh::new();
    let k = prof.len();
    for i in 0..n {
        let (din, dout) = if path.closed {
            (seg_dir((i + n - 1) % n), seg_dir(i))
        } else if i == 0 {
            (seg_dir(0), seg_dir(0))
        } else if i == n - 1 {
            (seg_dir(n - 2), seg_dir(n - 2))
        } else {
            (seg_dir(i - 1), seg_dir(i))
        };
        let t = (din + dout).normalized();
        if t.len() < 0.5 {
            return Err("groove: the path turns back on itself".into());
        }
        let mut nn = path.nrm[i] - t * t.dot(path.nrm[i]);
        if nn.len() < 1e-9 {
            return Err("groove: the path runs along the surface normal somewhere".into());
        }
        nn = nn.normalized();
        let b = t.cross(nn);
        // Mitre: stretch the offsets across the bend by 1 / cos(half the turn).
        let c = t.dot(dout);
        if c < 0.2 {
            return Err("groove: a corner of the path is sharper than about 25 degrees; round it or split the path there".into());
        }
        let turn = dout - din;
        let kdir = if turn.len() > 1e-12 { turn.normalized() } else { Vec3::ZERO };
        for &(u, v, _) in prof {
            let o = b * u + nn * v;
            let o = o + kdir * (o.dot(kdir) * (1.0 / c - 1.0));
            m.add_vert(path.pts[i] + o);
        }
    }
    let ring = |i: usize, j: usize| i * k + j;
    let segs = if path.closed { n } else { n - 1 };
    for i in 0..segs {
        let i2 = (i + 1) % n;
        for j in 0..k {
            let j2 = (j + 1) % k;
            let class = if j2 == 0 { TAG_WALL } else { segment_tag(prof[j], prof[j2]) };
            let fi = m.add_face(SmallVec::from_slice(&[ring(i, j), ring(i2, j), ring(i2, j2), ring(i, j2)]), 0, None);
            m.faces[fi].add_tag(class);
        }
    }
    if !path.closed {
        let f0 = m.add_face((0..k).map(|j| ring(0, j)).collect::<SmallVec<[usize; 4]>>(), 0, None);
        let f1 = m.add_face((0..k).rev().map(|j| ring(n - 1, j)).collect::<SmallVec<[usize; 4]>>(), 0, None);
        m.faces[f0].add_tag(TAG_WALL);
        m.faces[f1].add_tag(TAG_WALL);
    }
    for f in &mut m.faces {
        f.add_tag(tag);
    }
    m.ensure_outward_winding();
    let inv = MeshInvariants::compute(&m);
    if !inv.is_valid_solid() || has_self_intersections(&m) {
        return Err("groove: the path bends too sharply for this width and depth (the cutter folds over itself); use a smaller width or a smoother path".into());
    }
    Ok(m)
}

/// Half-width of the cutter (the widest profile point), used to keep path points clear of the
/// inner side of a mitred corner.
fn half_span(prof: &[ProfPt]) -> f64 {
    prof.iter().map(|p| p.0.abs()).fold(0.0, f64::fmax)
}

/// Drop resampled points that lie too close to a sharp corner: inside a corner the mitred walls
/// meet `half / tan(interior / 2)` before it, and a cross-section between that point and the
/// corner would fold the cutter. Corners are the outline's own vertices (`corner[i]`).
fn clear_corners(path: &mut SurfacePath, corner: &mut Vec<bool>, half: f64) {
    for _round in 0..4 {
        let n = path.pts.len();
        if n < 3 {
            return;
        }
        let mut drop = vec![false; n];
        for i in 0..n {
            if !corner[i] || (!path.closed && (i == 0 || i == n - 1)) {
                continue;
            }
            let (ip, inx) = ((i + n - 1) % n, (i + 1) % n);
            let din = (path.pts[i] - path.pts[ip]).normalized();
            let dout = (path.pts[inx] - path.pts[i]).normalized();
            let turn = din.dot(dout).clamp(-1.0, 1.0).facos();
            if turn < 1e-3 {
                continue;
            }
            let clear = half * (0.5 * turn).fmin(1.45).ftan() * 1.2;
            for sgn in [-1isize, 1] {
                let mut j = i;
                loop {
                    let jn = (j as isize + sgn).rem_euclid(n as isize) as usize;
                    if jn == i || corner[jn] || (!path.closed && ((sgn < 0 && jn > j) || (sgn > 0 && jn < j))) {
                        break;
                    }
                    if (path.pts[jn] - path.pts[i]).len() >= clear {
                        break;
                    }
                    drop[jn] = true;
                    j = jn;
                }
            }
        }
        if !drop.iter().any(|&d| d) {
            return;
        }
        let keep: Vec<usize> = (0..n).filter(|&i| !drop[i]).collect();
        path.pts = keep.iter().map(|&i| path.pts[i]).collect();
        path.nrm = keep.iter().map(|&i| path.nrm[i]).collect();
        *corner = keep.iter().map(|&i| corner[i]).collect();
    }
}

fn cut(mesh: &PolyMesh, paths: &[SurfacePath], o: &GrooveOptions, op_id: u32) -> Result<(PolyMesh, GrooveStats), String> {
    let lift = cutter_lift(mesh, o);
    let prof = profile_points(o, lift)?;
    let mut st = GrooveStats { paths: paths.len(), faces_before: mesh.faces.len(), ..Default::default() };
    let mut cutters = Vec::with_capacity(paths.len());
    for p in paths {
        cutters.push(sweep(p, &prof, &o.tag)?);
        st.points += p.pts.len();
    }
    // The booleans keep their triangles here: the tidy pass below gives the polygons back
    // once, with the cutters' walls known.
    let keep_tris = crate::face_restore::KeepTriangles::new();
    // One tool for all paths, so crossings are cut once and meet cleanly.
    let mut tool = cutters[0].clone();
    let mut united = true;
    for c in &cutters[1..] {
        match boolean_op(&tool, c, BoolOp::Union, None, op_id) {
            Ok(u) => tool = u,
            Err(_) => {
                united = false;
                break;
            }
        }
    }
    let raw = if united {
        boolean_op(mesh, &tool, BoolOp::Difference, None, op_id).map_err(|e| format!("groove: {e}"))?
    } else {
        let mut out = mesh.clone();
        for c in &cutters {
            out = boolean_op(&out, c, BoolOp::Difference, None, op_id).map_err(|e| format!("groove: {e}"))?;
        }
        out
    };
    drop(keep_tris);
    let inv = MeshInvariants::compute(&raw);
    if !inv.is_valid_solid() {
        return Err("groove: the result is not a closed solid".into());
    }
    st.removed_volume = mesh.signed_volume() - raw.signed_volume();
    if st.removed_volume <= 1e-12 * scale_of(mesh).powi(3) {
        return Err("groove: the path misses the part (nothing was removed)".into());
    }
    st.faces_boolean = raw.faces.len();
    // Fragments are traced back to the single cutters (the united tool is all triangles).
    let tools: Vec<&PolyMesh> = cutters.iter().collect();
    let mut out = tidy(&raw, mesh, &tools, &o.tag);
    out = snap_short_edges(&out, mesh, 1e-4 * scale_of(mesh));
    if mesh.smooth_angle_deg.is_some() || crate::marks::custom_normals_world(mesh).is_some() {
        keep_surface_shading(&mut out, mesh);
    }
    st.faces_after = out.faces.len();
    st.tagged_faces = out.faces.iter().filter(|f| f.has_tag(&o.tag)).count();
    Ok((out, st))
}

/// Close up edges shorter than `tol` that end at a new point: where two grooves cross on a
/// curved part, the walls and the faceted surface meet in a cluster of points a hair apart
/// (1.7e-5 on a 6-unit hull) instead of one, and such a micro-edge later breaks insets and
/// triangulations. The new point moves onto the other end (onto a vertex of the part when that is
/// one; two vertices of the part are never merged). Faces left with fewer than three corners go.
/// Returns `m` unchanged unless the result is the same valid solid with no face turned over.
fn snap_short_edges(m: &PolyMesh, orig: &PolyMesh, tol: f64) -> PolyMesh {
    let key = |p: Vec3| (p.x.to_bits(), p.y.to_bits(), p.z.to_bits());
    let old: crate::hash::HashSet<(u64, u64, u64)> = orig.verts.iter().map(|&p| key(p)).collect();
    let is_old: Vec<bool> = m.verts.iter().map(|&p| old.contains(&key(p))).collect();
    let mut edges: Vec<(f64, usize, usize)> = Vec::new();
    for f in &m.faces {
        let n = f.verts.len();
        for i in 0..n {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % n]);
            if a < b {
                let d = (m.verts[a] - m.verts[b]).len();
                if d < tol && !(is_old[a] && is_old[b]) {
                    edges.push((d, a, b));
                }
            }
        }
    }
    if edges.is_empty() {
        return m.clone();
    }
    edges.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    let mut root: Vec<usize> = (0..m.verts.len()).collect();
    fn find(r: &mut [usize], mut x: usize) -> usize {
        while r[x] != x {
            r[x] = r[r[x]];
            x = r[x];
        }
        x
    }
    for &(_, a, b) in &edges {
        let (ra, rb) = (find(&mut root, a), find(&mut root, b));
        if ra == rb || (is_old[ra] && is_old[rb]) || (m.verts[ra] - m.verts[rb]).len() >= tol {
            continue;
        }
        // Keep the vertex of the part, else the lower index.
        let (keep, gone) = if is_old[ra] || (!is_old[rb] && ra < rb) { (ra, rb) } else { (rb, ra) };
        root[gone] = keep;
    }
    let map: Vec<usize> = (0..m.verts.len()).map(|v| find(&mut root, v)).collect();
    if map.iter().enumerate().all(|(i, &r)| i == r) {
        return m.clone();
    }
    let mut out = m.clone();
    out.faces.clear();
    let mut focus: Vec<bool> = Vec::with_capacity(m.faces.len());
    for (fi, f) in m.faces.iter().enumerate() {
        let mut vs: SmallVec<[usize; 4]> = SmallVec::new();
        for &v in &f.verts {
            let r = map[v];
            if vs.last() != Some(&r) {
                vs.push(r);
            }
        }
        while vs.len() > 1 && vs.first() == vs.last() {
            vs.pop();
        }
        if vs.len() < 3 {
            continue;
        }
        let mut nf = f.clone();
        if vs.len() != f.verts.len() || vs.iter().zip(&f.verts).any(|(a, b)| a != b) {
            nf.verts = vs;
            nf.uvs.clear();
            let before = m.face_normal(fi);
            out.faces.push(nf);
            focus.push(true);
            let after = out.face_normal(out.faces.len() - 1);
            if after.dot(before) <= 0.5 {
                return m.clone();
            }
        } else {
            out.faces.push(nf);
            focus.push(false);
        }
    }
    out.compact_unused_verts();
    let inv = MeshInvariants::compute(&out);
    let dv = (out.signed_volume() - m.signed_volume()).abs();
    if !inv.is_valid_solid() || dv > 1e-6 * m.signed_volume().abs().fmax(1e-12) || !matches!(crate::boolean::check_self_intersections_near(&out, &focus, crate::boolean::SELF_INTERSECTION_BUDGET).0, crate::boolean::OverlapCheck::Clear) {
        return m.clone();
    }
    out
}

/// The cutter rises above the surface by enough to clear the chords between path points and the
/// bulge of a curved face across the width.
fn cutter_lift(mesh: &PolyMesh, o: &GrooveOptions) -> f64 {
    (0.25 * o.depth).fmax(0.05 * o.width) + 1e-4 * scale_of(mesh)
}

/// Merge the boolean's triangles back into polygons with the shared clean-up
/// ([`crate::face_restore`]): each face is traced to the face of the part (or of the single
/// cutter) it lies on, since the united tool the boolean saw is itself a merged mesh. Returns
/// `raw` unchanged if the result would not be the same solid.
fn tidy(raw: &PolyMesh, orig: &PolyMesh, tools: &[&PolyMesh], tag: &str) -> PolyMesh {
    let tol = 1e-9 * scale_of(orig);
    let ob = TriBvh::build(orig);
    let tbs: Vec<TriBvh> = tools.iter().map(|t| TriBvh::build(t)).collect();
    let mut prov: Vec<Option<FaceSource>> = vec![None; raw.faces.len()];
    for (fi, s) in prov.iter_mut().enumerate() {
        let tris = raw.triangulate_face(fi);
        let Some(&[a, b, c]) = tris.first() else { continue };
        let p = (raw.verts[a] + raw.verts[b] + raw.verts[c]) * (1.0 / 3.0);
        // On the part's surface as it was (also earlier grooves), else on a cutter face.
        let nrm = raw.face_normal(fi);
        // (A cutter's faces come out of the difference turned inside out.)
        let on = |b: &TriBvh, sign: f64| b.closest_point(p).filter(|h| h.dist <= tol && sign * h.normal.dot(nrm) > 0.99);
        if let Some(h) = on(&ob, 1.0) {
            *s = Some(FaceSource { src: 0, face: h.face_idx as u32 });
        } else if raw.faces[fi].has_tag(tag) {
            *s = tbs.iter().enumerate().find_map(|(i, b)| on(b, -1.0).map(|h| FaceSource { src: i as u32 + 1, face: h.face_idx as u32 }));
        }
    }
    let mut srcs: Vec<&PolyMesh> = vec![orig];
    srcs.extend_from_slice(tools);
    match restore_polygons(raw, &prov, &srcs) {
        Some((m, _)) => m,
        None => raw.clone(),
    }
}

/// Give every face that lies on the part's old surface the shading it had there: each corner
/// takes the old corner normals interpolated at its point (stored as custom normals), so new
/// points along the groove's rim shade like the surface around them. Groove faces keep their own
/// smooth-by-angle normals.
fn keep_surface_shading(out: &mut PolyMesh, orig: &PolyMesh) {
    let tol = 1e-9 * scale_of(orig);
    let old = orig.compute_corner_normals();
    let mine = out.compute_corner_normals();
    let ob = TriBvh::build(orig);
    let mut world = Vec::with_capacity(out.faces.len());
    let mut changed = false;
    for (fi, mine_f) in mine.iter().enumerate() {
        let tris = out.triangulate_face(fi);
        let nrm = out.face_normal(fi);
        let src = tris.first().and_then(|&[a, b, c]| {
            let p = (out.verts[a] + out.verts[b] + out.verts[c]) * (1.0 / 3.0);
            ob.closest_point(p).filter(|h| h.dist <= tol && h.normal.dot(nrm) > 0.99).map(|h| h.face_idx)
        });
        let Some(sf) = src else {
            world.push(mine_f.clone());
            continue;
        };
        let sv = &orig.faces[sf].verts;
        let stris = orig.triangulate_face(sf);
        let mut cs = Vec::with_capacity(out.faces[fi].verts.len());
        for &v in &out.faces[fi].verts {
            let p = out.verts[v];
            // The old triangle under p and p's barycentric weights in it.
            let mut best: Option<(f64, [usize; 3], [f64; 3])> = None;
            for t in &stris {
                let (a, b, c) = (orig.verts[t[0]], orig.verts[t[1]], orig.verts[t[2]]);
                let q = crate::bvh::closest_pt_on_tri(p, a, b, c);
                let d = (q - p).len();
                let n = (b - a).cross(c - a);
                let n2 = n.len_sq();
                if n2 <= 1e-300 {
                    continue;
                }
                let w = [(c - b).cross(q - b).dot(n) / n2, (a - c).cross(q - c).dot(n) / n2, (b - a).cross(q - a).dot(n) / n2];
                if best.as_ref().is_none_or(|bst| d < bst.0) {
                    best = Some((d, *t, w));
                }
            }
            let n = best.map(|(_, t, w)| {
                let corner = |vi: usize| sv.iter().position(|&x| x == vi).map(|ci| old[sf][ci]).unwrap_or(nrm);
                corner(t[0]) * w[0].fmax(0.0) + corner(t[1]) * w[1].fmax(0.0) + corner(t[2]) * w[2].fmax(0.0)
            });
            cs.push(n.filter(|n| n.len_sq() > 1e-18).map(|n| n.normalized()).unwrap_or(nrm));
        }
        changed = true;
        world.push(cs);
    }
    if changed {
        crate::marks::set_custom_normals(out, &world);
    }
}

/// Groove along outlines drawn in the view plane of `dir` (as `imprint`), projected onto the
/// first surface seen from `dir`. `closed` joins each outline's last point to its first.
pub fn groove_outlines(
    mesh: &PolyMesh,
    outlines: &[Vec<(f64, f64)>],
    dir: Vec3,
    closed: bool,
    o: &GrooveOptions,
    op_id: u32,
) -> Result<(PolyMesh, GrooveStats), String> {
    groove_paths(mesh, outlines, dir, &[closed], o, op_id)
}

/// Faces of earlier grooves, ignored when a new path is projected.
fn is_groove_face(f: &Face, tag: &str) -> bool {
    f.has_tag(tag) || f.has_tag(TAG_WALL) || f.has_tag(TAG_FLOOR) || f.has_tag(TAG_BEVEL)
}

/// Groove along several outlines at once (open and closed mixed: `closed` holds one flag per
/// outline, or one flag for all). All cutters are built against the surface as it is now and cut
/// in one boolean.
pub fn groove_paths(
    mesh: &PolyMesh,
    outlines: &[Vec<(f64, f64)>],
    dir: Vec3,
    closed: &[bool],
    o: &GrooveOptions,
    op_id: u32,
) -> Result<(PolyMesh, GrooveStats), String> {
    crate::knife::check_input(mesh, "groove")?;
    check_opts(o)?;
    if outlines.is_empty() {
        return Err("groove: no outline given".into());
    }
    if closed.is_empty() || (closed.len() != 1 && closed.len() != outlines.len()) {
        return Err(format!("groove: closed= needs one flag or one per path ({} paths)", outlines.len()));
    }
    let (right, up, d) = projection_frame(dir).map_err(|e| format!("groove: {e}"))?;
    let scale = scale_of(mesh);
    // Earlier grooves are left out of the surface the paths are projected onto.
    let filtered;
    let surf = if mesh.faces.iter().any(|f| is_groove_face(f, &o.tag)) {
        let mut s = mesh.clone();
        s.faces.retain(|f| !is_groove_face(f, &o.tag));
        filtered = s;
        &filtered
    } else {
        mesh
    };
    let bvh = TriBvh::build(surf);
    let bb = mesh.aabb();
    let top = [bb.min, bb.max].iter().flat_map(|a| [a.x, a.y, a.z]).fold(0.0f64, |m, x| m.fmax(x.abs())) * 4.0 + scale;
    // Front-facing hits only: through a gap left by an ignored groove the ray would otherwise
    // reach the inside of the far wall.
    let ray = |x: f64, y: f64| -> Option<(Vec3, Vec3)> {
        let p = right * x + up * y;
        bvh.raycast_min_t(p + d * top, -d, 0.0, None).filter(|h| h.normal.dot(d) > 1e-9).map(|h| (h.point, h.normal))
    };
    let plane_at = |x: f64, y: f64, p0: Vec3, n0: Vec3| -> Option<Vec3> {
        let q = right * x + up * y;
        let den = n0.dot(d);
        (den.abs() >= 1e-6).then(|| q + d * (n0.dot(p0 - q) / den))
    };
    let half = half_span(&profile_points(o, cutter_lift(mesh, o))?);
    let mut paths = Vec::new();
    for (oi, ol) in outlines.iter().enumerate() {
        let closed = if closed.len() == 1 { closed[0] } else { closed[oi] };
        // A point past the part's outline continues the tangent plane of the nearest point of
        // the same outline that does hit (so a groove can run off an edge); an outline that
        // misses everywhere is refused.
        let anchor_of = |ol: &[(f64, f64)]| -> Option<Vec<(f64, f64, Vec3, Vec3)>> {
            let mut v = Vec::new();
            let segs = ol.len().max(2) - 1 + usize::from(closed);
            for i in 0..segs {
                let (a, b) = (ol[i], ol[(i + 1) % ol.len()]);
                for k in 0..=32 {
                    let t = k as f64 / 32.0;
                    let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                    if let Some((p, n)) = ray(x, y) {
                        v.push((x, y, p, n));
                    }
                }
            }
            (!v.is_empty()).then_some(v)
        };
        let mut pts2: Vec<(f64, f64)> = Vec::new();
        for &q in ol {
            if !q.0.is_finite() || !q.1.is_finite() {
                return Err(format!("groove: outline {} has non-finite points", oi + 1));
            }
            if pts2.last().is_none_or(|l: &(f64, f64)| (l.0 - q.0).abs() + (l.1 - q.1).abs() > 1e-12 * scale) {
                pts2.push(q);
            }
        }
        if closed && pts2.len() > 2 {
            let (f, l) = (pts2[0], pts2[pts2.len() - 1]);
            if (f.0 - l.0).abs() + (f.1 - l.1).abs() <= 1e-12 * scale {
                pts2.pop();
            }
        }
        let need = if closed { 3 } else { 2 };
        if pts2.len() < need {
            return Err(format!("groove: outline {} needs at least {need} distinct points", oi + 1));
        }
        let anchors = anchor_of(&pts2).ok_or_else(|| format!("groove: outline {} misses the part seen from dir", oi + 1))?;
        // Surface point and normal at parameter t of the segment a-b. Where the ray misses (off
        // the part, or over the gap of an ignored groove) the surface is continued: from the
        // tangent planes of the nearest hits on either side along the path (blended by distance),
        // else from the nearest hit of the outline.
        let at = |a: (f64, f64), b: (f64, f64), t: f64| -> Result<(Vec3, Vec3), String> {
            let xy = |t: f64| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let (x, y) = xy(t);
            if let Some(h) = ray(x, y) {
                return Ok(h);
            }
            let len = (b.0 - a.0).fhypot(b.1 - a.1).fmax(1e-300);
            let step = (0.25 * o.width).fmax(1e-4 * scale) / len;
            let maxd = 0.25 * scale / len;
            let find = |sgn: f64| -> Option<(f64, Vec3, Vec3)> {
                let mut s = step;
                while s <= maxd {
                    let (xx, yy) = xy(t + sgn * s);
                    if let Some((p, n)) = ray(xx, yy) {
                        return Some((s, p, n));
                    }
                    s += step;
                }
                None
            };
            match (find(-1.0), find(1.0)) {
                (Some((sl, pl, nl)), Some((sr, pr, nr))) => {
                    if let (Some(ql), Some(qr)) = (plane_at(x, y, pl, nl), plane_at(x, y, pr, nr)) {
                        let w = sl / (sl + sr);
                        let n = (nl * (1.0 - w) + nr * w).normalized();
                        return Ok((ql * (1.0 - w) + qr * w, n));
                    }
                }
                (Some((_, p, n)), None) | (None, Some((_, p, n))) => {
                    if let Some(q) = plane_at(x, y, p, n) {
                        return Ok((q, n));
                    }
                }
                (None, None) => {}
            }
            let &(_, _, p0, n0) = anchors
                .iter()
                .min_by(|a, b| ((a.0 - x).powi(2) + (a.1 - y).powi(2)).total_cmp(&((b.0 - x).powi(2) + (b.1 - y).powi(2))))
                .ok_or("groove: no anchor")?;
            plane_at(x, y, p0, n0)
                .map(|q| (q, n0))
                .ok_or_else(|| format!("groove: outline point ({x:.4}, {y:.4}) misses the part seen from dir"))
        };
        // Resample: split a segment while the surface under its middle leaves the chord.
        let mut pts = Vec::new();
        let mut nrm = Vec::new();
        let mut corner = Vec::new();
        let segs = if closed { pts2.len() } else { pts2.len() - 1 };
        let tol = 0.02 * o.width.fmin(o.depth);
        for i in 0..segs {
            let (a, b) = (pts2[i], pts2[(i + 1) % pts2.len()]);
            let mut stack: Vec<(f64, f64)> = vec![(0.0, 1.0)];
            let mut done: Vec<(f64, Vec3, Vec3)> = Vec::new();
            while let Some((t0, t1)) = stack.pop() {
                let (p0, n0) = at(a, b, t0)?;
                let (p1, _) = at(a, b, t1)?;
                let tm = 0.5 * (t0 + t1);
                let (pm, _) = at(a, b, tm)?;
                if (pm - (p0 + p1) * 0.5).len() > tol && (t1 - t0) > 1.0 / 256.0 {
                    stack.push((tm, t1));
                    stack.push((t0, tm));
                } else {
                    done.push((t0, p0, n0));
                }
            }
            for (t0, p, n) in done {
                pts.push(p);
                nrm.push(n);
                corner.push(t0 == 0.0);
            }
        }
        if !closed {
            let l = pts2[pts2.len() - 1];
            let (p, n) = at(pts2[pts2.len() - 2], l, 1.0)?;
            pts.push(p);
            nrm.push(n);
            corner.push(true);
        }
        if !closed {
            for _end in 0..2 {
                run_straight_out(&mut pts, &mut nrm, &mut corner, o, &|p| ray(p.dot(right), p.dot(up)), &|p, p0, n0| {
                    plane_at(p.dot(right), p.dot(up), p0, n0)
                });
                pts.reverse();
                nrm.reverse();
                corner.reverse();
            }
        }
        // Points on an edge between faces take the blended normal of the faces there.
        for i in 0..pts.len() {
            if let Some(n) = blended_normal(&bvh, pts[i], 1e-7 * scale) {
                nrm[i] = n;
            }
        }
        let mut path = SurfacePath { pts, nrm, closed };
        clear_corners(&mut path, &mut corner, half);
        paths.push(path);
    }
    cut(mesh, &paths, o, op_id)
}

/// Where a path starts off the part and comes in over a rounded rim no larger than the groove, the
/// groove runs straight through the rim, as a saw would cut it. Following the rounding down would
/// fold the cutter over itself, or leave a skin of the rim standing over the groove.
fn run_straight_out(
    pts: &mut Vec<Vec3>,
    nrm: &mut Vec<Vec3>,
    corner: &mut Vec<bool>,
    o: &GrooveOptions,
    ray: &dyn Fn(Vec3) -> Option<(Vec3, Vec3)>,
    plane_at: &dyn Fn(Vec3, Vec3, Vec3) -> Option<Vec3>,
) {
    const SAME_FACE: f64 = 0.985; // cos 10 deg
    if pts.len() < 2 || ray(pts[0]).is_some() {
        return;
    }
    let mut along = vec![0.0f64];
    for w in pts.windows(2) {
        along.push(along[along.len() - 1] + (w[1] - w[0]).len());
    }
    let total = along[along.len() - 1];
    let step = (0.05 * o.width).fmax(total / 4096.0);
    let hit = |s: f64| -> Option<(Vec3, Vec3)> {
        let i = along.partition_point(|&a| a <= s).clamp(1, along.len() - 1);
        let t = (s - along[i - 1]) / (along[i] - along[i - 1]).fmax(1e-300);
        ray(pts[i - 1].lerp(pts[i], t))
    };
    let Some(edge) = (1..).map(|k| k as f64 * step).take_while(|&s| s < total).find(|&s| hit(s).is_some()) else { return };
    let reach = 2.0 * o.width.fmax(o.depth);
    // The face behind the rim: flat for as long again, or the whole surface bends and is followed.
    let (Some((p0, n0)), Some((_, n1))) = (hit(edge + reach), hit((edge + 2.0 * reach).fmin(total))) else { return };
    if edge + reach >= total || n0.dot(n1) < SAME_FACE {
        return;
    }
    let mut rim = None;
    let mut s = edge;
    while s < edge + reach {
        if hit(s).is_none_or(|(_, n)| n.dot(n0) < SAME_FACE) {
            rim = Some(s);
        }
        s += step;
    }
    let Some(rim) = rim else { return };
    let mut keep = vec![true; pts.len()];
    for i in 0..pts.len() {
        if along[i] > rim + step {
            break;
        }
        let Some(q) = plane_at(pts[i], p0, n0) else { return };
        pts[i] = q;
        nrm[i] = n0;
        keep[i] = i == 0 || corner[i];
    }
    let mut k = keep.iter();
    pts.retain(|_| *k.next().unwrap_or(&true));
    let mut k = keep.iter();
    nrm.retain(|_| *k.next().unwrap_or(&true));
    let mut k = keep.iter();
    corner.retain(|_| *k.next().unwrap_or(&true));
}

fn blended_normal(bvh: &TriBvh, p: Vec3, tol: f64) -> Option<Vec3> {
    let q = crate::math::Aabb { min: p - Vec3::new(tol, tol, tol), max: p + Vec3::new(tol, tol, tol) };
    let mut ids = Vec::new();
    bvh.query_aabb(&q, 0.0, &mut ids);
    let mut seen: Vec<Vec3> = Vec::new();
    for i in ids {
        let t = &bvh.tris()[i];
        if (crate::bvh::closest_pt_on_tri(p, t.v0, t.v1, t.v2) - p).len() <= tol && !seen.iter().any(|s| s.dot(t.normal) > 1.0 - 1e-9) {
            seen.push(t.normal);
        }
    }
    let sum = seen.iter().fold(Vec3::ZERO, |a, &b| a + b);
    (sum.len() > 1e-9).then(|| sum.normalized())
}

/// Groove along selected edges (loops or paths; a branching selection is refused).
pub fn groove_edges(mesh: &PolyMesh, edges: &EdgeSelector, o: &GrooveOptions, op_id: u32) -> Result<(PolyMesh, GrooveStats), String> {
    crate::knife::check_input(mesh, "groove")?;
    check_opts(o)?;
    let sel = edges.select(mesh);
    if sel.is_empty() {
        return Err("groove: the edge selection is empty".into());
    }
    let chains = crate::loop_tools::chains_of(mesh, &sel, "groove")?;
    let vn = crate::loop_tools::vertex_normals(mesh);
    let paths: Vec<SurfacePath> = chains
        .into_iter()
        .map(|c| SurfacePath { pts: c.verts.iter().map(|&v| mesh.verts[v]).collect(), nrm: c.verts.iter().map(|&v| vn[v]).collect(), closed: c.closed })
        .collect();
    cut(mesh, &paths, o, op_id)
}
