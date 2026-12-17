//! Rolling-ball edge fillets on arbitrary planar-faced solids (including post-boolean meshes).
//!
//! Every selected sharp edge is grouped into straight feature segments (collinear mesh edges that
//! separate the same pair of planes). For each segment an exact fillet tool is built in the plane
//! perpendicular to the edge:
//! - convex edge: a "wedge" between the two faces and the rolling-ball arc, subtracted;
//! - concave edge: a "bead" between the two faces and the arc, added (a weld-style fillet).
//!
//! Joints between tools:
//! - two segments meeting end to end (a polygonal rim such as a hole or boss outline, or two
//!   edges meeting at a corner whose third edge stays sharp) are mitred on the bisector plane;
//!   where both cut the same section from it (equal edges of a rim) the two share that face and
//!   become one tool, otherwise they overlap slightly past it;
//! - three or more convex segments at a corner overlap fully, so the corner becomes the
//!   intersection of their cylinders (within ~0.06 r^3 of a true ball corner per box corner);
//! - a free convex end runs on past the vertex (the end face bounds the cut) unless the vertex
//!   touches a concave edge, where it stops so it cannot cut into the wall.
//!
//! Concave beads are added first and flush with the end faces; the convex edges are then
//! re-detected on that result, so the outline a bead leaves on an end face is rounded too.
//! All tools go through the regular watertight booleans, so results keep the kernel's manifold
//! guarantees.

use crate::fmath::Fmath;
use crate::boolean::{boolean_batch, BoolOp};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::selector::EdgeSelector;

/// One straight run of filleted edges between two planes.
#[derive(Clone, Debug)]
struct Segment {
    n1: Vec3,
    n2: Vec3,
    convex: bool,
    t: Vec3,      // unit direction
    origin: Vec3, // a point on the line
    s0: f64,      // extent along `t` from `origin`
    s1: f64,
}

/// Result of a fillet: the new mesh plus human-readable warnings (skipped edges etc.).
pub struct FilletResult {
    pub mesh: PolyMesh,
    pub warnings: Vec<String>,
    pub segments: usize,
}

fn same_dir(a: Vec3, b: Vec3, cos_tol: f64) -> bool {
    a.dot(b) >= cos_tol
}

fn same_plane_pair(a: &Segment, n1: Vec3, n2: Vec3, cos_tol: f64) -> bool {
    (same_dir(a.n1, n1, cos_tol) && same_dir(a.n2, n2, cos_tol))
        || (same_dir(a.n1, n2, cos_tol) && same_dir(a.n2, n1, cos_tol))
}

/// Unit slerp between two unit vectors.
fn slerp(a: Vec3, b: Vec3, k: f64) -> Vec3 {
    let c = a.dot(b).clamp(-1.0, 1.0);
    let th = c.facos();
    if th < 1e-9 {
        return a;
    }
    let s = th.fsin();
    (a * (((1.0 - k) * th).fsin() / s) + b * ((k * th).fsin() / s)).normalized()
}

/// How one end of a prism is closed.
#[derive(Clone, Copy)]
enum EndCap {
    /// Perpendicular cap at this position along the segment axis.
    At(f64),
    /// Cap on the plane through `point` with unit `normal` (pointing away from this prism's
    /// body), pushed `overlap` past the plane.
    Plane { point: Vec3, normal: Vec3, overlap: f64 },
}

/// Where the profile (a planar polygon perpendicular to `t` through the axis origin), swept along
/// `t`, meets one end cap. `None` when the cap plane runs along the sweep.
fn cap_points(profile: &[Vec3], t: Vec3, cap: EndCap) -> Option<Vec<Vec3>> {
    profile
        .iter()
        .map(|&q| match cap {
            EndCap::At(s) => Some(q + t * s),
            EndCap::Plane { point, normal, overlap } => {
                let dn = normal.dot(t);
                if dn.abs() < 1e-6 {
                    return None;
                }
                // normal·(q + t s - point) = overlap
                let s = (overlap - normal.dot(q - point)) / dn;
                Some(q + t * s)
            }
        })
        .collect()
}

/// One fillet tool piece: `profile` (any winding) swept along `t` between two end sections, each
/// holding the profile's points in profile order.
struct Sweep {
    profile: Vec<Vec3>,
    t: Vec3,
    secs: [Vec<Vec3>; 2],
}

/// Two piece ends meeting on the very same section: `perm[k]` is the index, in the section of
/// piece `b` at end `eb`, of point `k` of piece `a`'s section at end `ea`.
struct Joint {
    a: usize,
    ea: usize,
    b: usize,
    eb: usize,
    perm: Vec<usize>,
}

/// One closed tool from the pieces `members`, joined face to face at `joints` (both ends of each
/// joint among `members`): a joint section is a single ring of vertices shared by both pieces, so
/// neighbouring pieces neither overlap by a sliver nor touch along a seam. `None` when the end
/// sections of a piece cross.
fn sweep_mesh(pieces: &[Sweep], members: &[usize], joints: &[&Joint], op_id: u32) -> Option<PolyMesh> {
    let mut m = PolyMesh::new();
    let mut ids: std::collections::HashMap<(usize, usize), Vec<usize>> = std::collections::HashMap::new();
    let new_ring = |m: &mut PolyMesh, pts: &[Vec3]| pts.iter().map(|&q| m.add_vert(q)).collect::<Vec<_>>();
    for jn in joints {
        let ring = ids.entry((jn.a, jn.ea)).or_insert_with(|| new_ring(&mut m, &pieces[jn.a].secs[jn.ea])).clone();
        let mut other = vec![0; ring.len()];
        for (k, &id) in ring.iter().enumerate() {
            other[jn.perm[k]] = id;
        }
        ids.insert((jn.b, jn.eb), other);
    }
    for &p in members {
        let pc = &pieces[p];
        let n = pc.profile.len();
        if (0..n).any(|k| (pc.secs[1][k] - pc.secs[0][k]).dot(pc.t) <= 0.0) {
            return None;
        }
        let shared = [ids.contains_key(&(p, 0)), ids.contains_key(&(p, 1))];
        let mut a = ids.entry((p, 0)).or_insert_with(|| new_ring(&mut m, &pc.secs[0])).clone();
        let mut b = ids.entry((p, 1)).or_insert_with(|| new_ring(&mut m, &pc.secs[1])).clone();
        let area = pc.profile.iter().zip(pc.profile.iter().cycle().skip(1)).fold(Vec3::ZERO, |acc, (&q, &w)| acc + q.cross(w));
        if area.dot(pc.t) < 0.0 {
            a.reverse();
            b.reverse();
        }
        if !shared[0] {
            m.add_face(a.iter().rev().copied().collect::<Vec<_>>(), op_id, Some("fillet"));
        }
        if !shared[1] {
            m.add_face(b.clone(), op_id, Some("fillet"));
        }
        for i in 0..n {
            let j = (i + 1) % n;
            m.add_face(vec![a[i], a[j], b[j], b[i]], op_id, Some("fillet"));
        }
    }
    m.ensure_outward_winding();
    Some(m)
}

/// Union-find root of `x`, halving the path.
fn find(root: &mut [usize], mut x: usize) -> usize {
    while root[x] != x {
        root[x] = root[root[x]];
        x = root[x];
    }
    x
}

/// The permutation taking section `sa` onto section `sb` when the two hold the same points within
/// `eps` (each point of `sa` matching exactly one of `sb`).
fn same_section(sa: &[Vec3], sb: &[Vec3], eps: f64) -> Option<Vec<usize>> {
    if sa.len() != sb.len() {
        return None;
    }
    let mut used = vec![false; sb.len()];
    let mut perm = Vec::with_capacity(sa.len());
    for &q in sa {
        let k = (0..sb.len()).find(|&k| !used[k] && (sb[k] - q).len() <= eps)?;
        used[k] = true;
        perm.push(k);
    }
    Some(perm)
}

/// Outward normals and convexity of a manifold edge, or `None` when it is open or nearly flat.
fn edge_info(mesh: &PolyMesh, fs: &[usize], u: usize, v: usize, min_bend: f64) -> Option<(Vec3, Vec3, bool)> {
    if fs.len() != 2 {
        return None;
    }
    let n1 = mesh.face_normal(fs[0]);
    let n2 = mesh.face_normal(fs[1]);
    if n1.len_sq() < 0.5 || n2.len_sq() < 0.5 || n1.dot(n2).clamp(-1.0, 1.0).facos() < min_bend {
        return None;
    }
    // Exact test on an outward-wound mesh: with `e` the edge direction as face 0 traverses it,
    // the edge is convex iff (n1 x n2) . e > 0. (A face-centroid test fails on concave faces.)
    let fv = &mesh.faces[fs[0]].verts;
    let k = fv.len();
    let forward = (0..k).any(|i| fv[i] == u && fv[(i + 1) % k] == v);
    let e = if forward { mesh.verts[v] - mesh.verts[u] } else { mesh.verts[u] - mesh.verts[v] };
    let convex = n1.cross(n2).dot(e) > 0.0;
    Some((n1, n2, convex))
}

type EdgeFilter<'a> = &'a dyn Fn(Vec3, Vec3, bool, &[usize]) -> bool;

/// Group mesh edges into straight segments (same plane pair, collinear, overlapping/touching).
fn collect_segments(
    mesh: &PolyMesh,
    edges: &[(usize, usize)],
    keep: EdgeFilter<'_>,
    tol: f64,
    min_bend: f64,
) -> (Vec<Segment>, usize) {
    let cos_tol = (1.0f64.to_radians()).fcos(); // normals within 1 deg are "the same plane"
    let adj = mesh.build_adjacency();
    let mut out: Vec<Segment> = Vec::new();
    let mut open = 0usize;
    for &(u, v) in edges {
        let Some(fs) = adj.edge_faces.get(&(u, v)) else { continue };
        if fs.len() != 2 {
            open += 1;
            continue;
        }
        let (pu, pv) = (mesh.verts[u], mesh.verts[v]);
        let Some((n1, n2, convex)) = edge_info(mesh, fs, u, v, min_bend) else { continue };
        if !keep(pu, pv, convex, fs) {
            continue;
        }
        let d = pv - pu;
        let len = d.len();
        if len < tol {
            continue;
        }
        let mut t = d / len;
        let key = if t.x.abs() > 1e-9 { t.x } else if t.y.abs() > 1e-9 { t.y } else { t.z };
        if key < 0.0 {
            t = t * -1.0;
        }
        let sv = d.dot(t);
        out.push(Segment { n1, n2, convex, t, origin: pu, s0: sv.fmin(0.0), s1: sv.fmax(0.0) });
    }
    // Merge until stable (order independent).
    loop {
        let mut changed = false;
        'outer: for i in 0..out.len() {
            for j in (i + 1)..out.len() {
                let (a, b) = (&out[i], &out[j]);
                if a.convex != b.convex || !same_dir(a.t, b.t, 1.0 - 1e-9) || !same_plane_pair(a, b.n1, b.n2, cos_tol) {
                    continue;
                }
                let off = b.origin - a.origin;
                if (off - a.t * off.dot(a.t)).len() > tol * 10.0 {
                    continue;
                }
                let (bs0, bs1) = (off.dot(a.t) + b.s0, off.dot(a.t) + b.s1);
                if bs0 <= a.s1 + tol * 10.0 && bs1 >= a.s0 - tol * 10.0 {
                    let (ns0, ns1) = (a.s0.fmin(bs0), a.s1.fmax(bs1));
                    out[i].s0 = ns0;
                    out[i].s1 = ns1;
                    out.swap_remove(j);
                    changed = true;
                    break 'outer;
                }
            }
        }
        if !changed {
            break;
        }
    }
    (out, open)
}

/// Build the fillet tools (wedges for convex, beads for concave) for one set of segments.
fn build_tools(
    segsv: &[Segment],
    r: f64,
    segs: usize,
    tol: f64,
    near_concave: &dyn Fn(Vec3) -> bool,
    warnings: &mut Vec<String>,
    op_id: u32,
) -> Vec<PolyMesh> {
    let delta = (r * 0.01).fmax(tol * 50.0);
    let end_pos = |sg: &Segment, e: usize| sg.origin + sg.t * if e == 0 { sg.s0 } else { sg.s1 };
    // Unit direction leaving the vertex along the segment.
    let leave = |sg: &Segment, e: usize| if e == 0 { sg.t } else { sg.t * -1.0 };
    let (mut knife, mut short) = (0usize, 0usize);
    let mut pieces: Vec<Sweep> = Vec::new();
    let mut piece_of: Vec<Option<usize>> = vec![None; segsv.len()];
    // Mitred ends: (piece, end, mate segment, mate end, the mitre plane with no overlap).
    let mut mitres: Vec<(usize, usize, usize, usize, EndCap)> = Vec::new();
    for (si, sg) in segsv.iter().enumerate() {
        let (n1, n2) = (sg.n1, sg.n2);
        let c12 = n1.dot(n2);
        if 1.0 + c12 < 1e-6 {
            knife += 1;
            continue;
        }
        let k = if sg.convex { 1.0 } else { -1.0 };
        let p = sg.origin;
        let centre = p - (n1 + n2) * (k * r / (1.0 + c12));
        let bis = (n1 + n2).normalized();
        let mut prof: Vec<Vec3> = Vec::with_capacity(segs + 3);
        prof.push(centre + n1 * (k * (r + delta)));
        for i in 1..segs {
            prof.push(centre + slerp(n1, n2, i as f64 / segs as f64) * (k * r));
        }
        prof.push(centre + n2 * (k * (r + delta)));
        prof.push(p + bis * (k * delta * 4.0));
        for q in prof.iter_mut() {
            let d = (*q - p).dot(sg.t);
            *q = *q - sg.t * d;
        }
        let mut ends = [EndCap::At(sg.s0), EndCap::At(sg.s1)];
        let mut flush: [Option<(usize, usize, EndCap)>; 2] = [None, None];
        for (e, cap) in ends.iter_mut().enumerate() {
            let v = end_pos(sg, e);
            let mates: Vec<(usize, usize)> = segsv
                .iter()
                .enumerate()
                .filter(|&(j, o)| j != si && o.convex == sg.convex)
                .flat_map(|(j, o)| (0..2usize).filter(move |&f| (end_pos(o, f) - v).len() <= tol * 100.0).map(move |f| (j, f)))
                .collect();
            let out = if e == 0 { -1.0 } else { 1.0 }; // axial direction pointing out of this end
            let s_here = if e == 0 { sg.s0 } else { sg.s1 };
            *cap = if mates.len() == 1 {
                // Two segments meet: mitre on the bisector plane, overlapping slightly.
                let (j, f) = mates[0];
                let (da, db) = (leave(sg, e), leave(&segsv[j], f));
                let m = (da - db).len();
                if m < 1e-9 {
                    EndCap::At(s_here + out * delta * 0.1)
                } else {
                    // Plane normal pointing from this segment towards its neighbour.
                    let normal = (db - da) / m;
                    flush[e] = Some((j, f, EndCap::Plane { point: v, normal, overlap: 0.0 }));
                    EndCap::Plane { point: v, normal, overlap: delta * 0.1 }
                }
            } else if sg.convex {
                if mates.is_empty() && near_concave(v) {
                    EndCap::At(s_here + out * delta * 0.1)
                } else {
                    EndCap::At(s_here + out * (r * 2.0 + delta))
                }
            } else {
                // Concave beads stop flush with the face the notch runs into.
                EndCap::At(s_here)
            };
        }
        let (Some(s0), Some(s1)) = (cap_points(&prof, sg.t, ends[0]), cap_points(&prof, sg.t, ends[1])) else {
            short += 1;
            continue;
        };
        let pi = pieces.len();
        piece_of[si] = Some(pi);
        for (e, fl) in flush.iter().enumerate() {
            if let Some((j, f, cap)) = *fl {
                mitres.push((pi, e, j, f, cap));
            }
        }
        pieces.push(Sweep { profile: prof, t: sg.t, secs: [s0, s1] });
    }
    // A mitre whose two neighbours cut the very same section from the plane (a rim of equal
    // edges, mirror images of each other across the mitre) becomes a shared face: the overlap
    // otherwise leaves sliver steps where the neighbours' arcs part, and near the walls those
    // slivers touch the faces they graze.
    let orig: Vec<[Vec<Vec3>; 2]> = pieces.iter().map(|pc| pc.secs.clone()).collect();
    let mut joints: Vec<Joint> = Vec::new();
    for &(a, ea, j, f, cap) in &mitres {
        let Some(b) = piece_of[j] else { continue };
        if b <= a {
            continue;
        }
        let Some(&(_, eb, _, _, cap_b)) = mitres.iter().find(|m| m.0 == b && m.1 == f && piece_of[m.2] == Some(a) && m.3 == ea) else {
            continue;
        };
        let (Some(za), Some(zb)) = (cap_points(&pieces[a].profile, pieces[a].t, cap), cap_points(&pieces[b].profile, pieces[b].t, cap_b)) else {
            continue;
        };
        let Some(perm) = same_section(&za, &zb, tol * 1e-2) else { continue };
        let mut zbn = za.clone();
        for (k, &q) in za.iter().enumerate() {
            zbn[perm[k]] = q;
        }
        pieces[a].secs[ea] = za;
        pieces[b].secs[eb] = zbn;
        joints.push(Joint { a, ea, b, eb, perm });
    }
    // Pieces joined by shared faces become one tool.
    let mut root: Vec<usize> = (0..pieces.len()).collect();
    for jn in &joints {
        let (ra, rb) = (find(&mut root, jn.a), find(&mut root, jn.b));
        root[ra.max(rb)] = ra.min(rb);
    }
    let mut tools = Vec::new();
    for p in 0..pieces.len() {
        if find(&mut root, p) != p {
            continue;
        }
        let members: Vec<usize> = (p..pieces.len()).filter(|&q| find(&mut root, q) == p).collect();
        let mine: Vec<&Joint> = joints.iter().filter(|jn| find(&mut root, jn.a) == p).collect();
        if let Some(tool) = sweep_mesh(&pieces, &members, &mine, op_id) {
            tools.push(tool);
            continue;
        }
        // The shared sections cross somewhere: fall back to separate, overlapping pieces.
        for &q in &members {
            pieces[q].secs = orig[q].clone();
            match sweep_mesh(&pieces, &[q], &[], op_id) {
                Some(tool) => tools.push(tool),
                None => short += 1,
            }
        }
    }
    if knife > 0 {
        warnings.push(format!("fillet: skipped {knife} knife edge(s) (faces fold back on each other)"));
    }
    if short > 0 {
        warnings.push(format!("fillet: skipped {short} edge(s) too short for their mitres (radius too large here?)"));
    }
    tools
}

/// Fillet the edges matched by `sel` with radius `r`, approximating each arc with `segs` segments.
pub fn fillet_edges(
    mesh: &PolyMesh,
    sel: &EdgeSelector,
    r: f64,
    segs: usize,
    op_id: u32,
) -> Result<FilletResult, String> {
    if r <= 0.0 || !r.is_finite() {
        return Err("fillet: radius must be > 0".into());
    }
    let segs = segs.clamp(1, 32);
    // The beads and wedges are cut on the kernel's triangles; the polygons of the part are
    // restored once at the end.
    let keep_tris = crate::face_restore::KeepTriangles::new();
    let bb = mesh.aabb();
    let ext = (bb.max - bb.min).len().fmax(1e-12);
    let tol = ext * 1e-7;
    let min_bend = 5.0f64.to_radians();
    let mut warnings = Vec::new();

    let edges = sel.select(mesh);
    let (all, open) = collect_segments(mesh, &edges, &|_, _, _, _| true, tol, min_bend);
    if open > 0 {
        warnings.push(format!("fillet: skipped {open} open/non-manifold edge(s)"));
    }
    if all.is_empty() {
        return Err("fillet: no sharp edges matched (selector picked only flat or open edges)".into());
    }
    let concave: Vec<Segment> = all.iter().filter(|s| !s.convex).cloned().collect();
    let mut convex: Vec<Segment> = all.iter().filter(|s| s.convex).cloned().collect();

    // ---- Phase 1: concave beads, flush with the faces their notches run into.
    let mut out = mesh.clone();
    if !concave.is_empty() {
        let never = |_: Vec3| false;
        let beads = build_tools(&concave, r, segs, tol, &never, &mut warnings, op_id);
        if !beads.is_empty() {
            out = boolean_batch(&out, &beads, BoolOp::Union, Some("fillet"), op_id)
                .map_err(|e| format!("fillet (concave edges): {e}"))?;
        }
        // Re-detect the convex edges on the beaded part: the originals (possibly shortened by a
        // bead) plus the outlines the beads left on end faces.
        if !convex.is_empty() {
            let orig = convex.clone();
            // An edge of the beaded part that runs along one of the original convex segments.
            let on_orig = |pu: Vec3, pv: Vec3| {
                let d = (pv - pu).normalized();
                orig.iter().any(|sg| {
                    d.dot(sg.t).abs() > 1.0 - 1e-6
                        && [pu, pv].iter().all(|&q| {
                            let off = q - sg.origin;
                            let s = off.dot(sg.t);
                            (off - sg.t * s).len() <= tol * 100.0 && s >= sg.s0 - tol * 100.0 && s <= sg.s1 + tol * 100.0
                        })
                })
            };
            // Bead end outlines: edges lying in a bead's end-cap plane, within the bead profile's
            // reach of the notch vertex.
            // Only where the end face's own edges at the notch were selected too, so the bead
            // outline continues a rounded edge rather than ending against a sharp one.
            let caps: Vec<(Vec3, Vec3)> = concave
                .iter()
                .flat_map(|sg| [(sg.origin + sg.t * sg.s0, sg.t), (sg.origin + sg.t * sg.s1, sg.t)])
                .filter(|&(v, t)| {
                    orig.iter().any(|o| {
                        o.t.dot(t).abs() < 0.1
                            && [o.s0, o.s1].iter().any(|&s| (o.origin + o.t * s - v).len() <= tol * 100.0)
                    })
                })
                .collect();
            let reach = r * 4.0 + tol * 100.0;
            let on_cap = |q: Vec3| -> Option<usize> {
                caps.iter().position(|&(v, t)| (q - v).dot(t).abs() <= tol * 100.0 && (q - v).len() <= reach)
            };
            let keep = |pu: Vec3, pv: Vec3, cvx: bool, _fs: &[usize]| {
                cvx && (on_orig(pu, pv) || matches!((on_cap(pu), on_cap(pv)), (Some(a), Some(b)) if a == b))
            };
            let mut all_edges: Vec<(usize, usize)> = out.build_adjacency().edge_faces.keys().copied().collect();
            all_edges.sort_unstable();
            convex = collect_segments(&out, &all_edges, &keep, tol, min_bend).0;
        }
    }

    // ---- Phase 2: convex wedges.
    if !convex.is_empty() {
        let adj = out.build_adjacency();
        let mut pts: Vec<Vec3> = Vec::new();
        for (&(u, v), fs) in &adj.edge_faces {
            if let Some((_, _, false)) = edge_info(&out, fs, u, v, min_bend) {
                pts.push(out.verts[u]);
                pts.push(out.verts[v]);
            }
        }
        let near = |q: Vec3| pts.iter().any(|&c| (c - q).len() <= tol * 100.0);
        let cutters = build_tools(&convex, r, segs, tol, &near, &mut warnings, op_id);
        if !cutters.is_empty() {
            out = boolean_batch(&out, &cutters, BoolOp::Difference, Some("fillet"), op_id)
                .map_err(|e| format!("fillet (convex edges): {e}"))?;
        }
    }
    out.compact_unused_verts();
    let inv = crate::invariants::MeshInvariants::compute(&out);
    // Overlapping beads/cuts from edges closer than ~2r can leave a closed but self-crossing shell.
    if !inv.watertight
        || inv.non_manifold_edges > 0
        || inv.boundary_edges > 0
        || crate::boolean::has_self_intersections(&out)
    {
        return Err(format!(
            "fillet: radius {r} is too large for the geometry here (neighbouring fillets or a thin wall overlap); \
             use a smaller radius or select fewer edges"
        ));
    }
    drop(keep_tris);
    let out = crate::face_restore::restore_by_position(&out, mesh);
    Ok(FilletResult { mesh: out, warnings, segments: all.len() })
}
