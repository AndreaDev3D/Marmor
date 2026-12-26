//! Dissolve and clean-up operations (Blender's Delete/Dissolve and Clean Up menus) that keep a
//! part a valid closed solid.
//!
//! - [`limited_dissolve`]: merge neighbouring faces whose normals differ by less than an angle
//!   (same material and tags), then drop vertices between nearly collinear edges.
//! - [`dissolve_faces`], [`dissolve_edges`], [`dissolve_verts`]: merge the faces around a
//!   selection into one face each (the selected edges / vertices disappear).
//! - [`make_planar`]: move vertices so that polygons become flat.
//! - [`split_nonplanar`], [`split_concave`]: split polygons into flat or convex pieces (the shape
//!   does not change).
//! - [`delete_loose`], [`dissolve_degenerate`]: remove unused vertices; collapse edges shorter
//!   than a distance and the faces they flatten.
//!
//! Every operation re-checks the result: watertight, manifold, consistently wound and free of
//! self-intersections, or it fails with a message (the input is never changed). Merged faces
//! keep the tags, material and lineage of the largest face they were made from; UVs survive only
//! on faces that were not merged.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{edge_key, Face, PolyMesh};
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};

/// What a dissolve / clean-up operation did.
#[derive(Debug, Clone, Default)]
pub struct DissolveStats {
    pub faces_before: usize,
    pub faces_after: usize,
    pub verts_before: usize,
    pub verts_after: usize,
    /// Elements the operation was asked to work on (selected or found).
    pub targets: usize,
    /// Targets it could not handle (left as they were).
    pub skipped: usize,
}

impl DissolveStats {
    fn new(m: &PolyMesh) -> Self {
        Self { faces_before: m.faces.len(), verts_before: m.verts.len(), ..Default::default() }
    }
    fn finish(mut self, m: &PolyMesh) -> Self {
        self.faces_after = m.faces.len();
        self.verts_after = m.verts.len();
        self
    }
    pub fn summary(&self, what: &str) -> String {
        let mut s = format!("{what}: faces {}->{}, verts {}->{}", self.faces_before, self.faces_after, self.verts_before, self.verts_after);
        if self.skipped > 0 {
            s.push_str(&format!(" ({} of {} left: would break the solid)", self.skipped, self.targets));
        }
        s
    }
}

fn scale_of(m: &PolyMesh) -> f64 {
    let bb = m.aabb();
    if bb.is_valid() { (bb.max - bb.min).len().fmax(1e-300) } else { 1.0 }
}

/// Boundary, non-manifold or inconsistently wound edges, or degenerate faces. With `open_ok`
/// (an open surface part) boundary edges are allowed.
fn count_bad(faces: &[Face], open_ok: bool) -> usize {
    let mut directed: HashMap<(usize, usize), u32> = HashMap::default();
    let mut bad = 0;
    for f in faces {
        let n = f.verts.len();
        if n < 3 || f.verts.iter().collect::<HashSet<_>>().len() != n {
            bad += 1;
            continue;
        }
        for i in 0..n {
            *directed.entry((f.verts[i], f.verts[(i + 1) % n])).or_insert(0) += 1;
        }
    }
    bad + directed
        .iter()
        .filter(|(&(u, v), &c)| {
            c != 1
                || match directed.get(&(v, u)) {
                    Some(&1) => false,
                    None => !open_ok,
                    Some(_) => true,
                }
        })
        .count()
}

fn overlaps(m: &PolyMesh) -> bool {
    crate::boolean::check_self_intersections(m, crate::boolean::SELF_INTERSECTION_BUDGET) == crate::boolean::OverlapCheck::Overlap
}

/// Final validity check shared by every operation: closed, manifold, consistently wound, positive
/// volume, no zero-area face, and no self-intersection that the input did not already have.
fn validate(what: &str, m: &PolyMesh, input: &PolyMesh) -> Result<(), String> {
    if count_bad(&m.faces, input.surface) != 0 {
        let kind = if input.surface { "manifold surface" } else { "closed manifold" };
        return Err(format!("{what}: the result would not be a {kind}"));
    }
    if !input.surface && m.signed_volume() <= 0.0 {
        return Err(format!("{what}: the result would turn inside out"));
    }
    for fi in 0..m.faces.len() {
        if m.face_area(fi) <= 0.0 {
            return Err(format!("{what}: the result would have a zero-area face"));
        }
    }
    if overlaps(m) && !overlaps(input) {
        return Err(format!("{what}: the result would intersect itself"));
    }
    Ok(())
}

fn check_input(what: &str, m: &PolyMesh) -> Result<(), String> {
    if m.faces.is_empty() {
        return Err(format!("{what}: the part has no faces"));
    }
    if count_bad(&m.faces, m.surface) != 0 {
        let kind = if m.surface { "manifold surface (every edge on at most two faces, consistently wound)" } else { "closed manifold solid" };
        return Err(format!("{what}: the part must be a {kind}"));
    }
    Ok(())
}

/// Does face `fi` stay unfolded: no triangle of it faces backwards, and its triangles deviate
/// from the face normal by at most `acos(max_dev_cos)` on area average? (Sliver triangles along
/// a curved rim may tilt far without folding anything, so single triangles are not limited.)
fn face_unfolded(m: &PolyMesh, fi: usize, max_dev_cos: f64) -> bool {
    let n = m.face_normal(fi);
    if n.len_sq() < 0.5 {
        return false;
    }
    let (mut along, mut total) = (0.0, 0.0);
    for t in m.triangulate_face(fi) {
        let [a, b, c] = t.map(|v| m.verts[v]);
        let c3 = (b - a).cross(c - a);
        let (d, l) = (c3.dot(n), c3.len());
        if l <= 0.0 || d <= 0.0 {
            return false;
        }
        along += d;
        total += l;
    }
    along >= max_dev_cos * total
}

// ---------------------------------------------------------------------------------------------
// Merging groups of faces
// ---------------------------------------------------------------------------------------------

/// Merge each group of faces into as few simple polygons as possible (one per group when the
/// group is a disc). Faces outside every group are kept as they are. Returns the new faces and,
/// for each new face, the group it was merged from.
fn merge_groups(m: &PolyMesh, groups: &[Vec<usize>], op_id: u32) -> (Vec<Face>, Vec<Option<usize>>) {
    let nf = m.faces.len();
    let mut in_group = vec![usize::MAX; nf];
    for (gi, g) in groups.iter().enumerate() {
        if g.len() >= 2 {
            for &f in g {
                in_group[f] = gi;
            }
        }
    }
    // Incidence counts: one per triangle for grouped faces, one per face otherwise, so a vertex
    // becomes interior to a merged polygon only when everything around it was merged.
    let mut cnt = vec![0u32; m.verts.len()];
    let mut tris_of: Vec<Vec<[u32; 3]>> = vec![Vec::new(); nf];
    for fi in 0..nf {
        if in_group[fi] == usize::MAX {
            for &v in &m.faces[fi].verts {
                cnt[v] += 1;
            }
        } else {
            for t in m.triangulate_face(fi) {
                if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                    for &v in &t {
                        cnt[v] += 1;
                    }
                    tris_of[fi].push(t.map(|v| v as u32));
                }
            }
        }
    }
    let mut out = Vec::with_capacity(nf);
    let mut merged = Vec::with_capacity(nf);
    for (fi, &g) in in_group.iter().enumerate().take(nf) {
        if g == usize::MAX {
            out.push(m.faces[fi].clone());
            merged.push(None);
        }
    }
    for (gi, g) in groups.iter().enumerate().filter(|(_, g)| g.len() >= 2) {
        let rep = *g.iter().max_by(|&&a, &&b| m.face_area(a).total_cmp(&m.face_area(b)).then(b.cmp(&a))).unwrap_or(&g[0]);
        let tris: Vec<[u32; 3]> = g.iter().flat_map(|&f| tris_of[f].iter().copied()).collect();
        for poly in crate::knife::merge_into_polygons(&tris, &cnt) {
            let src = &m.faces[rep];
            let mut f = Face::new(poly.iter().map(|&v| v as usize).collect::<SmallVec<[usize; 4]>>(), src.lineage, op_id);
            f.tags = src.tags.clone();
            f.mat_id = src.mat_id;
            out.push(f);
            merged.push(Some(gi));
        }
    }
    (out, merged)
}

/// Remove vertices that lie on exactly two faces, between edges turning by at most `max_deg`
/// (both faces keep at least 3 vertices). `only` restricts it to some vertices.
fn dissolve_two_face_verts(m: &mut PolyMesh, max_deg: f64, only: Option<&HashSet<usize>>) -> usize {
    let cos_lim = max_deg.to_radians().fcos();
    let mut total = 0;
    for _pass in 0..16 {
        let mut occ: HashMap<usize, SmallVec<[(usize, usize); 4]>> = HashMap::default();
        for (fi, f) in m.faces.iter().enumerate() {
            for (ci, &v) in f.verts.iter().enumerate() {
                if only.is_none_or(|s| s.contains(&v)) {
                    occ.entry(v).or_default().push((fi, ci));
                }
            }
        }
        let mut cand: Vec<usize> = occ.iter().filter(|(_, o)| o.len() == 2).map(|(&v, _)| v).collect();
        cand.sort_unstable();
        let mut dirty: HashSet<usize> = HashSet::default();
        let mut removed = 0;
        for x in cand {
            let o = &occ[&x];
            let ((f1, c1), (f2, c2)) = (o[0], o[1]);
            if f1 == f2 || dirty.contains(&f1) || dirty.contains(&f2) {
                continue;
            }
            let (a, b) = (&m.faces[f1].verts, &m.faces[f2].verts);
            let (na, nb) = (a.len(), b.len());
            if na <= 3 || nb <= 3 {
                continue;
            }
            let (p, q) = (a[(c1 + na - 1) % na], a[(c1 + 1) % na]);
            if !(b[(c2 + nb - 1) % nb] == q && b[(c2 + 1) % nb] == p) {
                continue;
            }
            let (e1, e2) = ((m.verts[x] - m.verts[p]).normalized(), (m.verts[q] - m.verts[x]).normalized());
            if e1.dot(e2) < cos_lim {
                continue;
            }
            m.faces[f1].verts.remove(c1);
            m.faces[f2].verts.remove(c2);
            m.faces[f1].uvs.clear();
            m.faces[f2].uvs.clear();
            dirty.insert(f1);
            dirty.insert(f2);
            removed += 1;
        }
        total += removed;
        if removed == 0 {
            break;
        }
    }
    total
}

/// Also drop the two-face vertices of `out` (see [`dissolve_two_face_verts`]) when the result
/// stays valid; otherwise keep `out` as it is. Fails only if `out` itself is not valid.
fn with_two_face_verts_dissolved(
    what: &str,
    out: PolyMesh,
    input: &PolyMesh,
    max_deg: f64,
    only: Option<&HashSet<usize>>,
) -> Result<PolyMesh, String> {
    let mut probe = out.clone();
    if dissolve_two_face_verts(&mut probe, max_deg, only) > 0 {
        probe.compact_unused_verts();
        if validate(what, &probe, input).is_ok() {
            return Ok(probe);
        }
    }
    validate(what, &out, input)?;
    Ok(out)
}

fn finish_mesh(m: &PolyMesh, faces: Vec<Face>) -> PolyMesh {
    let mut out = m.clone();
    out.faces = faces;
    out.compact_unused_verts();
    out
}

/// Connected components of `faces` (sharing an edge with `joins(f, g)` true).
fn components(m: &PolyMesh, faces: &[usize], joins: &dyn Fn(usize, usize) -> bool) -> Vec<Vec<usize>> {
    let sel: HashSet<usize> = faces.iter().copied().collect();
    let adj = m.build_adjacency();
    let mut seen: HashSet<usize> = HashSet::default();
    let mut out = Vec::new();
    let mut order: Vec<usize> = sel.iter().copied().collect();
    order.sort_unstable();
    for s in order {
        if !seen.insert(s) {
            continue;
        }
        let mut comp = vec![s];
        let mut stack = vec![s];
        while let Some(f) = stack.pop() {
            let fv = &m.faces[f].verts;
            for i in 0..fv.len() {
                let k = edge_key(fv[i], fv[(i + 1) % fv.len()]);
                if let Some(inc) = adj.edge_faces.get(&k) {
                    for &g in inc {
                        if g != f && sel.contains(&g) && !seen.contains(&g) && joins(f, g) {
                            seen.insert(g);
                            comp.push(g);
                            stack.push(g);
                        }
                    }
                }
            }
        }
        out.push(comp);
    }
    out
}

/// Merge groups, keeping every group whose merged polygons would fold (beyond `fold_deg`) as it
/// was. Returns the mesh and the groups that were kept unmerged. (A group's polygons do not depend
/// on the other groups, so groups can be checked and merged independently.)
fn merge_checked(m: &PolyMesh, groups: Vec<Vec<usize>>, fold_deg: f64, op_id: u32) -> (PolyMesh, Vec<Vec<usize>>) {
    let cos = fold_deg.clamp(0.0, 89.0).to_radians().fcos();
    let mut groups: Vec<Vec<usize>> = groups.into_iter().filter(|g| g.len() >= 2).collect();
    let mut kept = Vec::new();
    for _round in 0..4 {
        let (faces, merged) = merge_groups(m, &groups, op_id);
        let trial = finish_mesh(m, faces);
        // Find groups whose merged faces fold; drop them and retry.
        let bad: HashSet<usize> =
            (0..trial.faces.len()).filter_map(|fi| merged[fi].filter(|_| !face_unfolded(&trial, fi, cos))).collect();
        if bad.is_empty() {
            return (trial, kept);
        }
        let (drop, keep): (Vec<_>, Vec<_>) = groups.into_iter().enumerate().partition(|(gi, _)| bad.contains(gi));
        kept.extend(drop.into_iter().map(|(_, g)| g));
        groups = keep.into_iter().map(|(_, g)| g).collect();
    }
    let (faces, _) = merge_groups(m, &groups, op_id);
    (finish_mesh(m, faces), kept)
}

/// Regions for limited dissolve among the `allowed` faces: grown from the largest face, each
/// region keeps material and tags, and every face stays within the angle (cosine `cos`) of its
/// neighbour and of the region's seed.
fn grow_regions(m: &PolyMesh, normals: &[Vec3], tagset: &[Vec<&str>], allowed: &[bool], cos: f64) -> Vec<Vec<usize>> {
    let adj = m.build_adjacency();
    let mut order: Vec<usize> = (0..m.faces.len()).filter(|&f| allowed[f]).collect();
    order.sort_by(|&a, &b| m.face_area(b).total_cmp(&m.face_area(a)).then(a.cmp(&b)));
    let mut taken = vec![false; m.faces.len()];
    let mut groups = Vec::new();
    for &s in &order {
        if taken[s] || normals[s].len_sq() < 0.5 {
            continue;
        }
        taken[s] = true;
        let mut g = vec![s];
        let mut stack = vec![s];
        while let Some(f) = stack.pop() {
            let fv = &m.faces[f].verts;
            for i in 0..fv.len() {
                let Some(inc) = adj.edge_faces.get(&edge_key(fv[i], fv[(i + 1) % fv.len()])) else { continue };
                for &h in inc {
                    if taken[h]
                        || !allowed[h]
                        || m.faces[h].mat_id != m.faces[s].mat_id
                        || tagset[h] != tagset[s]
                        || normals[h].dot(normals[f]) < cos
                        || normals[h].dot(normals[s]) < cos
                    {
                        continue;
                    }
                    taken[h] = true;
                    g.push(h);
                    stack.push(h);
                }
            }
        }
        if g.len() >= 2 {
            groups.push(g);
        }
    }
    groups
}

// ---------------------------------------------------------------------------------------------
// Public operations
// ---------------------------------------------------------------------------------------------

/// Blender's Delimit of the planar Decimate and of Limited Dissolve: which edges are never
/// dissolved. `tags` is Marmor's own (faces with different tags stay apart). Blender's Normal
/// delimiter (faces wound against each other) never applies to a Marmor part, which is always
/// consistently wound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Delimit {
    pub material: bool,
    pub seam: bool,
    pub sharp: bool,
    pub uv: bool,
    pub tags: bool,
}

/// Options of the planar Decimate ([`decimate_planar`]).
#[derive(Clone, Copy, Debug, Default)]
struct VertRule {
    /// Blender's vertex pass: open-boundary vertices on two edges go too (cost: their turn).
    boundary: bool,
    /// Blender's All Boundaries: every vertex on exactly two edges goes, whatever its angle.
    all: bool,
}

/// Blender's Decimate modifier in Planar mode (`BM_mesh_decimate_dissolve`): like
/// [`limited_dissolve`] but with Blender's Delimit (none by default: faces of different materials
/// merge too), open-boundary vertices on two edges dissolved by their turn, and `all_boundaries`
/// (Blender's All Boundaries: every vertex on exactly two edges goes, whatever its angle). An
/// angle of 0 leaves the part as it is, as Blender's modifier.
pub fn decimate_planar(mesh: &PolyMesh, angle_deg: f64, delimit: Delimit, all_boundaries: bool, op_id: u32) -> Result<(PolyMesh, DissolveStats), String> {
    if angle_deg == 0.0 {
        let st = DissolveStats::new(mesh);
        return Ok((mesh.clone(), st.finish(mesh)));
    }
    dissolve_limited(mesh, angle_deg, delimit, VertRule { boundary: true, all: all_boundaries }, op_id)
}

/// Limited Dissolve, as Blender's (`BM_mesh_decimate_dissolve`): edges between two faces of the
/// same material and tags are dissolved cheapest first, the cost being minus the cosine of the
/// angle between the two faces' normals as a `float`, as Blender's heap holds it (each merged
/// face's normal is recomputed, so later costs see the merged face), while it stays under the
/// limit's; then each vertex left on exactly two edges is removed cheapest first while its cost
/// stays under `angle_deg`: the turn of its two edges weighted by the angle between its two faces
/// (Blender's turn × face angle / 90 degrees), so a vertex between two nearly flush faces goes even
/// where the outline turns, unless its removal would flip a neighbouring corner or leave a vertex
/// inside the corner cut off (Blender's degeneracy check). Equal costs go in edge and vertex
/// order, the same on every platform; Blender's order among them is its rounding noise. With `angle_deg = 0` only exactly
/// coplanar faces merge and the shape does not change. A result that would not be a valid solid
/// (a merged polygon folding through the part) falls back to growing flat regions instead.
pub fn limited_dissolve(mesh: &PolyMesh, angle_deg: f64, op_id: u32) -> Result<(PolyMesh, DissolveStats), String> {
    let delimit = Delimit { material: true, tags: true, ..Delimit::default() };
    dissolve_limited(mesh, angle_deg, delimit, VertRule::default(), op_id)
}

fn dissolve_limited(mesh: &PolyMesh, angle_deg: f64, delimit: Delimit, verts: VertRule, op_id: u32) -> Result<(PolyMesh, DissolveStats), String> {
    const WHAT: &str = "limited_dissolve";
    check_input(WHAT, mesh)?;
    if !angle_deg.is_finite() || !(0.0..=90.0).contains(&angle_deg) {
        return Err(format!("{WHAT}: angle must be between 0 and 90 degrees"));
    }
    let stats = DissolveStats::new(mesh);
    let normals: Vec<Vec3> = (0..mesh.faces.len()).map(|fi| mesh.face_normal(fi)).collect();
    let mut tagset: Vec<Vec<&str>> = mesh.faces.iter().map(|f| {
        let mut t: Vec<&str> = f.tags.iter().map(String::as_str).collect();
        t.sort_unstable();
        t
    }).collect();
    tagset.iter_mut().for_each(|t| t.dedup());
    if let Some((out, joins)) = blender_limited_dissolve(mesh, angle_deg, &tagset, delimit, verts, op_id) {
        if validate(WHAT, &out, mesh).is_ok() {
            let mut st = stats.finish(&out);
            st.targets = joins;
            return Ok((out, st));
        }
    }
    // Regions whose merged polygon would fold are grown again at half the angle (down to 0:
    // exactly coplanar faces), so a curved patch that cannot become one face still loses its
    // flat seams.
    let mut allowed = vec![true; mesh.faces.len()];
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut level = angle_deg;
    let mut merged_groups = None;
    let kept = loop {
        let cos = (level.to_radians().fcos() - 1e-9).fmin(1.0 - 1e-9);
        let found = grow_regions(mesh, &normals, &tagset, &allowed, cos);
        merged_groups.get_or_insert(found.len());
        let (_, bad) = merge_checked(mesh, found.clone(), level + 1.0, op_id);
        let bad_faces: HashSet<usize> = bad.iter().flatten().copied().collect();
        groups.extend(found.into_iter().filter(|g| !bad_faces.contains(&g[0])));
        if bad.is_empty() || level == 0.0 {
            break bad.len();
        }
        allowed.iter_mut().enumerate().for_each(|(f, a)| *a = bad_faces.contains(&f));
        level = if level < 0.25 { 0.0 } else { level * 0.5 };
    };
    let (out, _) = merge_checked(mesh, groups, angle_deg + 1.0, op_id);
    let out = with_two_face_verts_dissolved(WHAT, out, mesh, angle_deg.fmax(1e-6), None)?;
    let mut st = stats.finish(&out);
    st.targets = merged_groups.unwrap_or(0);
    st.skipped = kept;
    Ok((out, st))
}

/// A heap cost as Blender's heap stores it (`float`), totally ordered. Rounding to `f32` keeps
/// the last-bit noise of the angle out of the order: costs that are equal in exact arithmetic
/// (the symmetric edges of a sphere) compare equal and fall back to the element order.
#[derive(Clone, Copy, PartialEq)]
struct Cost(f32);
impl Eq for Cost {}
impl PartialOrd for Cost {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Cost {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&o.0)
    }
}

fn unit_normal(m: &PolyMesh, vs: &[usize]) -> Vec3 {
    let pts: SmallVec<[Vec3; 16]> = vs.iter().map(|&v| m.verts[v]).collect();
    let n = crate::triangulate::newell(&pts);
    let l = n.len();
    if l > 0.0 && l.is_finite() { n / l } else { Vec3::ZERO }
}

fn angle_between(a: Vec3, b: Vec3) -> f64 {
    a.dot(b).clamp(-1.0, 1.0).facos()
}

type Loop = SmallVec<[usize; 8]>;
type Joined = (Loop, SmallVec<[(usize, usize); 2]>);
type EdgeHeap = std::collections::BinaryHeap<std::cmp::Reverse<(Cost, (usize, usize), u32)>>;

/// The outline of two faces joined across the edges they share (in `a`'s orientation), when that
/// is one simple loop; the shared edges (undirected) with it.
fn join_loops(a: &[usize], b: &[usize]) -> Option<Joined> {
    let dir = |l: &[usize]| -> SmallVec<[(usize, usize); 8]> { (0..l.len()).map(|i| (l[i], l[(i + 1) % l.len()])).collect() };
    let (da, db) = (dir(a), dir(b));
    let shared: SmallVec<[(usize, usize); 2]> = da.iter().filter(|&&(u, v)| db.contains(&(v, u))).map(|&(u, v)| edge_key(u, v)).collect();
    if shared.is_empty() {
        return None;
    }
    let rest: SmallVec<[(usize, usize); 16]> =
        da.iter().chain(db.iter()).filter(|&&(u, v)| !shared.contains(&edge_key(u, v))).copied().collect();
    let mut next: SmallVec<[(usize, usize); 16]> = SmallVec::new();
    for &(u, v) in &rest {
        if next.iter().any(|&(s, _)| s == u) {
            return None;
        }
        next.push((u, v));
    }
    let start = rest.first()?.0;
    let mut out: SmallVec<[usize; 8]> = SmallVec::new();
    let mut cur = start;
    loop {
        out.push(cur);
        cur = next.iter().find(|&&(s, _)| s == cur)?.1;
        if cur == start || out.len() > rest.len() {
            break;
        }
    }
    (cur == start && out.len() == rest.len() && out.len() >= 3).then_some((out, shared))
}

/// Blender's limited dissolve (see [`limited_dissolve`]); `None` when nothing changes or a join
/// cannot be made. Returns the mesh and the number of edges dissolved.
fn blender_limited_dissolve(
    mesh: &PolyMesh,
    angle_deg: f64,
    tagset: &[Vec<&str>],
    delimit: Delimit,
    vrule: VertRule,
    op_id: u32,
) -> Option<(PolyMesh, usize)> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    // Blender's heaps hold `float` costs: an edge costs minus the cosine of its face angle (the
    // dot product of the two normals, no inverse cosine) against minus the `float` cosine of the
    // limit; a vertex costs an angle against the `float` limit.
    let limit = angle_deg.to_radians() as f32;
    let edge_limit = -limit.fcos();
    let seams = if delimit.seam { crate::marks::edge_marks(mesh, crate::marks::EdgeMark::Seam) } else { HashSet::default() };
    let sharp = if delimit.sharp { crate::marks::edge_marks(mesh, crate::marks::EdgeMark::Sharp) } else { HashSet::default() };
    // UV delimiter: the two faces' corners differ at either end of the edge.
    let uv_at = |f: usize, v: usize| -> Option<[f32; 2]> {
        let face = &mesh.faces[f];
        let i = face.verts.iter().position(|&w| w == v)?;
        face.uvs.get(i).copied()
    };
    let uv_split = |e: (usize, usize), a: usize, b: usize| -> bool {
        [e.0, e.1].iter().any(|&v| match (uv_at(a, v), uv_at(b, v)) {
            (Some(p), Some(q)) => (p[0] - q[0]).abs() > 1e-6 || (p[1] - q[1]).abs() > 1e-6,
            _ => false,
        })
    };
    // Is the edge between source faces `a` and `b` a delimiter?
    let delimiter = |e: (usize, usize), a: usize, b: usize| -> bool {
        (delimit.material && mesh.faces[a].mat_id != mesh.faces[b].mat_id)
            || (delimit.tags && tagset[a] != tagset[b])
            || seams.contains(&e)
            || sharp.contains(&e)
            || (delimit.uv && uv_split(e, a, b))
    };
    let nf = mesh.faces.len();
    let mut loops: Vec<Option<SmallVec<[usize; 8]>>> = mesh.faces.iter().map(|f| Some(f.verts.iter().copied().collect())).collect();
    let mut normal: Vec<Vec3> = mesh.faces.iter().map(|f| unit_normal(mesh, &f.verts)).collect();
    let mut area: Vec<f64> = (0..nf).map(|f| mesh.face_area(f)).collect();
    let mut rep: Vec<usize> = (0..nf).collect();
    let mut changed = vec![false; nf];
    let mut ef: HashMap<(usize, usize), SmallVec<[usize; 2]>> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        for i in 0..n {
            ef.entry(edge_key(f.verts[i], f.verts[(i + 1) % n])).or_default().push(fi);
        }
    }
    let edge_cost = |e: (usize, usize), ef: &HashMap<(usize, usize), SmallVec<[usize; 2]>>, normal: &[Vec3]| -> Option<f64> {
        let fs = ef.get(&e)?;
        if fs.len() != 2 || fs[0] == fs[1] {
            return None;
        }
        let (a, b) = (fs[0], fs[1]);
        if delimiter(e, a, b) || normal[a].len_sq() < 0.5 || normal[b].len_sq() < 0.5 {
            return None;
        }
        Some(-normal[a].dot(normal[b]))
    };
    // Edges, cheapest first (ties in edge order); stale entries carry an old version.
    let mut ver: HashMap<(usize, usize), u32> = HashMap::default();
    let mut heap: EdgeHeap = BinaryHeap::new();
    let mut keys: Vec<(usize, usize)> = ef.keys().copied().collect();
    keys.sort_unstable();
    for e in keys {
        if let Some(c) = edge_cost(e, &ef, &normal) {
            heap.push(Reverse((Cost(c as f32), e, 0)));
        }
    }
    let mut joins = 0usize;
    while let Some(Reverse((Cost(c), e, v))) = heap.pop() {
        if ver.get(&e).copied().unwrap_or(0) != v {
            continue;
        }
        if c >= edge_limit {
            break;
        }
        let Some(fs) = ef.get(&e).cloned() else { continue };
        if fs.len() != 2 || fs[0] == fs[1] {
            continue;
        }
        let (a, b) = (fs[0], fs[1]);
        let (Some(la), Some(lb)) = (loops[a].clone(), loops[b].clone()) else { continue };
        let Some((joined, shared)) = join_loops(&la, &lb) else {
            *ver.entry(e).or_insert(0) += 1;
            continue;
        };
        for k in &shared {
            ef.remove(k);
            *ver.entry(*k).or_insert(0) += 1;
        }
        for i in 0..lb.len() {
            if let Some(fs) = ef.get_mut(&edge_key(lb[i], lb[(i + 1) % lb.len()])) {
                fs.iter_mut().filter(|f| **f == b).for_each(|f| *f = a);
            }
        }
        if area[b] > area[a] {
            rep[a] = rep[b];
        }
        area[a] += area[b];
        normal[a] = unit_normal(mesh, &joined);
        loops[a] = Some(joined.clone());
        loops[b] = None;
        changed[a] = true;
        joins += 1;
        for i in 0..joined.len() {
            let k = edge_key(joined[i], joined[(i + 1) % joined.len()]);
            let nv = {
                let x = ver.entry(k).or_insert(0);
                *x += 1;
                *x
            };
            if let Some(c) = edge_cost(k, &ef, &normal) {
                heap.push(Reverse((Cost(c as f32), k, nv)));
            }
        }
    }
    // Vertices on exactly two edges (two faces, one shared path through them).
    let mut vf: Vec<SmallVec<[usize; 4]>> = vec![SmallVec::new(); mesh.verts.len()];
    for (fi, l) in loops.iter().enumerate() {
        for &v in l.iter().flatten() {
            vf[v].push(fi);
        }
    }
    let vert_cost = |x: usize, loops: &[Option<SmallVec<[usize; 8]>>], vf: &[SmallVec<[usize; 4]>], normal: &[Vec3]| -> Option<(f64, usize, usize, usize, usize)> {
        let fs = &vf[x];
        if vrule.boundary && fs.len() == 1 {
            // An open-boundary vertex on two edges: Blender's cost is its turn alone.
            let fa = fs[0];
            let la = loops[fa].as_ref()?;
            if la.len() <= 3 {
                return None;
            }
            let ia = la.iter().position(|&w| w == x)?;
            let (p, q) = (la[(ia + la.len() - 1) % la.len()], la[(ia + 1) % la.len()]);
            let (e1, e2) = (mesh.verts[x] - mesh.verts[p], mesh.verts[q] - mesh.verts[x]);
            if e1.len_sq() <= 0.0 || e2.len_sq() <= 0.0 {
                return None;
            }
            let turn = angle_between(e1.normalized(), e2.normalized());
            // All Boundaries: every such vertex goes, the straightest first (so a face that
            // would lose all its corners keeps a valid triangle; Blender's leaves none).
            return Some((if vrule.all { turn - std::f64::consts::PI } else { turn }, fa, fa, p, q));
        }
        if fs.len() != 2 || fs[0] == fs[1] {
            return None;
        }
        let (fa, fb) = (fs[0], fs[1]);
        let (la, lb) = (loops[fa].as_ref()?, loops[fb].as_ref()?);
        if la.len() <= 3 || lb.len() <= 3 {
            return None;
        }
        let ia = la.iter().position(|&w| w == x)?;
        let ib = lb.iter().position(|&w| w == x)?;
        let (p, q) = (la[(ia + la.len() - 1) % la.len()], la[(ia + 1) % la.len()]);
        if lb[(ib + lb.len() - 1) % lb.len()] != q || lb[(ib + 1) % lb.len()] != p {
            return None;
        }
        let (e1, e2) = (mesh.verts[x] - mesh.verts[p], mesh.verts[q] - mesh.verts[x]);
        if e1.len_sq() <= 0.0 || e2.len_sq() <= 0.0 {
            return None;
        }
        let turn = angle_between(e1.normalized(), e2.normalized());
        if vrule.all {
            return Some((turn - std::f64::consts::PI, fa, fb, p, q));
        }
        // Blender: a vertex on a delimiting edge costs its turn alone.
        if vrule.boundary && (delimiter(edge_key(p, x), fa, fb) || delimiter(edge_key(x, q), fa, fb)) {
            return Some((turn, fa, fb, p, q));
        }
        let faces = angle_between(normal[fa], normal[fb]);
        Some((turn * faces / std::f64::consts::FRAC_PI_2, fa, fb, p, q))
    };
    let mut vver = vec![0u32; mesh.verts.len()];
    let mut vheap: BinaryHeap<Reverse<(Cost, usize, u32)>> = BinaryHeap::new();
    for x in 0..mesh.verts.len() {
        if let Some((c, ..)) = vert_cost(x, &loops, &vf, &normal) {
            vheap.push(Reverse((Cost(c as f32), x, 0)));
        }
    }
    // Vertices refused for a degenerate face; Blender looks at them again once a face of theirs
    // loses a vertex.
    let mut refused = vec![false; mesh.verts.len()];
    let mut removed = 0usize;
    while let Some(Reverse((Cost(c), x, v))) = vheap.pop() {
        if vver[x] != v {
            continue;
        }
        if c >= limit {
            break;
        }
        let Some((_, fa, fb, p, q)) = vert_cost(x, &loops, &vf, &normal) else { continue };
        let pair: SmallVec<[usize; 2]> = if fa == fb { SmallVec::from_slice(&[fa]) } else { SmallVec::from_slice(&[fa, fb]) };
        if !vrule.all && collapse_is_degenerate(mesh, &loops, &vf, &normal, x, p, q, &pair) {
            refused[x] = true;
            continue;
        }
        for &f in &pair {
            if let Some(l) = loops[f].as_mut() {
                l.retain(|w| *w != x);
                normal[f] = unit_normal(mesh, l);
            }
            changed[f] = true;
        }
        vf[x].clear();
        vver[x] += 1;
        removed += 1;
        for n in [p, q] {
            vver[n] += 1;
            refused[n] = false;
            if let Some((c, ..)) = vert_cost(n, &loops, &vf, &normal) {
                vheap.push(Reverse((Cost(c as f32), n, vver[n])));
            }
        }
        for &f in &pair {
            for &y in loops[f].iter().flatten() {
                if refused[y] && y != p && y != q {
                    refused[y] = false;
                    vver[y] += 1;
                    if let Some((c, ..)) = vert_cost(y, &loops, &vf, &normal) {
                        vheap.push(Reverse((Cost(c as f32), y, vver[y])));
                    }
                }
            }
        }
    }
    if joins == 0 && removed == 0 {
        return None;
    }
    let mut faces = Vec::with_capacity(nf);
    for (fi, l) in loops.into_iter().enumerate() {
        let Some(l) = l else { continue };
        if !changed[fi] {
            faces.push(mesh.faces[fi].clone());
            continue;
        }
        let src = &mesh.faces[rep[fi]];
        let mut f = Face::new(l.into_iter().collect::<SmallVec<[usize; 4]>>(), src.lineage, op_id);
        f.tags = mesh.faces[fi].tags.clone();
        f.mat_id = src.mat_id;
        faces.push(f);
    }
    Some((finish_mesh(mesh, faces), joins))
}

/// Blender's `bm_vert_collapse_is_degenerate`: would joining the two edges at `x` (between `p` and
/// `q`) flip a neighbouring corner of one of `faces`, or leave another of its vertices inside the
/// triangle cut off? Computed in each face's plane, around `x`.
#[expect(clippy::too_many_arguments, reason = "Blender's check reads the dissolve's working state: loops, vertex faces and normals")]
fn collapse_is_degenerate(
    mesh: &PolyMesh,
    loops: &[Option<SmallVec<[usize; 8]>>],
    vf: &[SmallVec<[usize; 4]>],
    normal: &[Vec3],
    x: usize,
    p: usize,
    q: usize,
    faces: &[usize],
) -> bool {
    let c = mesh.verts[x];
    let (a, b) = (mesh.verts[p] - c, mesh.verts[q] - c);
    let (la, lb) = (a.len(), b.len());
    if la <= 0.0 || lb <= 0.0 || (a.dot(b) / (la * lb)).abs() >= 1.0 - f64::from(f32::EPSILON) {
        return false;
    }
    // A vertex on exactly two edges.
    let edge_pair = |v: usize| -> bool {
        let mut nb: SmallVec<[usize; 4]> = SmallVec::new();
        for &f in &vf[v] {
            let Some(l) = loops[f].as_ref() else { continue };
            let Some(i) = l.iter().position(|&w| w == v) else { continue };
            for w in [l[(i + l.len() - 1) % l.len()], l[(i + 1) % l.len()]] {
                if !nb.contains(&w) {
                    nb.push(w);
                }
            }
        }
        nb.len() == 2
    };
    let cross_tri = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| (a[0] - b[0]) * (b[1] - c[1]) + (a[1] - b[1]) * (c[0] - b[0]);
    let side = |l1: [f64; 2], l2: [f64; 2], pt: [f64; 2]| (l1[0] - pt[0]) * (l2[1] - pt[1]) - (l2[0] - pt[0]) * (l1[1] - pt[1]);
    let sign = |v: f64| -> i8 {
        if v > 0.0 {
            1
        } else if v < 0.0 {
            -1
        } else {
            0
        }
    };
    for &f in faces {
        let Some(l) = loops[f].as_ref() else { continue };
        let n = l.len();
        if n <= 3 {
            continue;
        }
        let Some(i) = l.iter().position(|&w| w == x) else { continue };
        // A right-handed basis of the face's plane (Blender's `axis_dominant_v3_to_m3`).
        let nz = normal[f];
        let u = if nz.x * nz.x + nz.y * nz.y > f64::from(f32::EPSILON) {
            Vec3::new(nz.y, -nz.x, 0.0).normalized()
        } else {
            Vec3::new(if nz.z < 0.0 { -1.0 } else { 1.0 }, 0.0, 0.0)
        };
        let w = nz.cross(u);
        let to2 = |v: usize| -> [f64; 2] {
            let d = mesh.verts[v] - c;
            [u.dot(d), w.dot(d)]
        };
        let (prev, next) = (l[(i + n - 1) % n], l[(i + 1) % n]);
        let mut tri = [to2(prev), [0.0, 0.0], to2(next)];
        if !edge_pair(prev) {
            let adj = to2(l[(i + n - 2) % n]);
            if sign(cross_tri(adj, tri[0], tri[1])) != sign(cross_tri(adj, tri[0], tri[2])) {
                return true;
            }
        }
        if !edge_pair(next) {
            let adj = to2(l[(i + 2) % n]);
            if sign(cross_tri(adj, tri[2], tri[1])) != sign(cross_tri(adj, tri[2], tri[0])) {
                return true;
            }
        }
        if cross_tri(tri[0], tri[1], tri[2]) < 0.0 {
            tri.swap(1, 2);
        }
        for k in 2..n - 1 {
            let pt = to2(l[(i + k) % n]);
            if side(tri[0], tri[1], pt) >= 0.0 && side(tri[1], tri[2], pt) >= 0.0 && side(tri[2], tri[0], pt) >= 0.0 {
                return true;
            }
        }
    }
    false
}

/// Dissolve Faces: merge each connected group of selected faces into one face.
pub fn dissolve_faces(mesh: &PolyMesh, faces: &[usize], op_id: u32) -> Result<(PolyMesh, DissolveStats), String> {
    const WHAT: &str = "dissolve";
    check_input(WHAT, mesh)?;
    let mut stats = DissolveStats::new(mesh);
    let groups = components(mesh, faces, &|_, _| true);
    stats.targets = faces.len();
    let (out, kept) = merge_checked(mesh, groups, 89.0, op_id);
    validate(WHAT, &out, mesh)?;
    let mut st = stats.finish(&out);
    st.skipped = kept.len();
    Ok((out, st))
}

/// Dissolve Edges: remove each selected edge by merging the two faces on its sides (chains of
/// edges merge whole groups), then remove the edges' end vertices left between only two faces.
pub fn dissolve_edges(mesh: &PolyMesh, edges: &[(usize, usize)], op_id: u32) -> Result<(PolyMesh, DissolveStats), String> {
    const WHAT: &str = "dissolve";
    check_input(WHAT, mesh)?;
    let mut stats = DissolveStats::new(mesh);
    let adj = mesh.build_adjacency();
    let mut parent: Vec<usize> = (0..mesh.faces.len()).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let mut touched: HashSet<usize> = HashSet::default();
    let mut ends: HashSet<usize> = HashSet::default();
    for &(u, v) in edges {
        let Some(inc) = adj.edge_faces.get(&edge_key(u, v)) else { continue };
        if inc.len() == 2 && inc[0] != inc[1] {
            let (a, b) = (find(&mut parent, inc[0]), find(&mut parent, inc[1]));
            parent[a] = b;
            touched.insert(inc[0]);
            touched.insert(inc[1]);
            ends.insert(u);
            ends.insert(v);
        }
    }
    stats.targets = edges.len();
    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::default();
    let mut tl: Vec<usize> = touched.into_iter().collect();
    tl.sort_unstable();
    for f in tl {
        let r = find(&mut parent, f);
        by_root.entry(r).or_default().push(f);
    }
    let mut groups: Vec<Vec<usize>> = by_root.into_values().collect();
    groups.sort();
    let (out, kept) = merge_checked(mesh, groups, 89.0, op_id);
    // End vertices: map to the compacted mesh by position.
    let pos: HashSet<[u64; 3]> = ends.iter().map(|&v| key3(mesh.verts[v])).collect();
    let only: HashSet<usize> = (0..out.verts.len()).filter(|&v| pos.contains(&key3(out.verts[v]))).collect();
    let out = with_two_face_verts_dissolved(WHAT, out, mesh, 180.0, Some(&only))?;
    let mut st = stats.finish(&out);
    st.skipped = kept.len();
    Ok((out, st))
}

fn key3(p: Vec3) -> [u64; 3] {
    [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]
}

/// Dissolve Vertices: merge the faces around each selected vertex into one face, which removes
/// the vertex (a vertex on only two faces is simply dropped from both).
pub fn dissolve_verts(mesh: &PolyMesh, verts: &[usize], op_id: u32) -> Result<(PolyMesh, DissolveStats), String> {
    const WHAT: &str = "dissolve";
    check_input(WHAT, mesh)?;
    let mut stats = DissolveStats::new(mesh);
    stats.targets = verts.len();
    let sel: HashSet<usize> = verts.iter().copied().collect();
    let mut vf: HashMap<usize, Vec<usize>> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for &v in &f.verts {
            if sel.contains(&v) {
                vf.entry(v).or_default().push(fi);
            }
        }
    }
    // Two-face vertices are dropped directly; the rest merge their face fans (fans that share a
    // face merge together).
    let mut parent: Vec<usize> = (0..mesh.faces.len()).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let mut fan_faces: HashSet<usize> = HashSet::default();
    let mut two: HashSet<usize> = HashSet::default();
    let mut vs: Vec<usize> = vf.keys().copied().collect();
    vs.sort_unstable();
    for v in vs {
        let fs = &vf[&v];
        if fs.len() == 2 {
            two.insert(v);
            continue;
        }
        for w in fs.windows(2) {
            let (a, b) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
            parent[a] = b;
        }
        fan_faces.extend(fs.iter().copied());
    }
    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::default();
    let mut fl: Vec<usize> = fan_faces.into_iter().collect();
    fl.sort_unstable();
    for f in fl {
        let r = find(&mut parent, f);
        by_root.entry(r).or_default().push(f);
    }
    let mut groups: Vec<Vec<usize>> = by_root.into_values().collect();
    groups.sort();
    let (mut out, _) = merge_checked(mesh, groups, 89.0, op_id);
    let pos2: HashSet<[u64; 3]> = two.iter().map(|&v| key3(mesh.verts[v])).collect();
    let only: HashSet<usize> = (0..out.verts.len()).filter(|&v| pos2.contains(&key3(out.verts[v]))).collect();
    dissolve_two_face_verts(&mut out, 180.0, Some(&only));
    out.compact_unused_verts();
    validate(WHAT, &out, mesh)?;
    let left: HashSet<[u64; 3]> = out.verts.iter().map(|&p| key3(p)).collect();
    let mut st = stats.finish(&out);
    st.skipped = sel.iter().filter(|&&v| left.contains(&key3(mesh.verts[v]))).count();
    Ok((out, st))
}

/// Largest distance of a face's vertices from its (Newell) plane.
fn planarity_error(m: &PolyMesh, fi: usize) -> f64 {
    let f = &m.faces[fi];
    if f.verts.len() <= 3 {
        return 0.0;
    }
    let n = m.face_normal(fi);
    let c = m.face_centroid(fi);
    f.verts.iter().map(|&v| n.dot(m.verts[v] - c).abs()).fold(0.0, f64::fmax)
}

/// Make Planar Faces: move vertices towards the planes of their polygons (`factor` of the way,
/// `iterations` times). Triangles are always flat and only pull through shared vertices.
pub fn make_planar(mesh: &PolyMesh, factor: f64, iterations: usize) -> Result<(PolyMesh, DissolveStats, f64, f64), String> {
    const WHAT: &str = "make_planar";
    check_input(WHAT, mesh)?;
    if !factor.is_finite() || !(0.0..=1.0).contains(&factor) {
        return Err(format!("{WHAT}: factor must be between 0 and 1"));
    }
    let mut stats = DissolveStats::new(mesh);
    let before = (0..mesh.faces.len()).map(|fi| planarity_error(mesh, fi)).fold(0.0, f64::fmax);
    let mut m = mesh.clone();
    stats.targets = (0..m.faces.len()).filter(|&fi| planarity_error(&m, fi) > 1e-12 * scale_of(&m)).count();
    for _ in 0..iterations.min(1000) {
        let mut acc = vec![Vec3::ZERO; m.verts.len()];
        let mut cnt = vec![0u32; m.verts.len()];
        for fi in 0..m.faces.len() {
            if m.faces[fi].verts.len() <= 3 {
                continue;
            }
            let n = m.face_normal(fi);
            let c = m.face_centroid(fi);
            for &v in &m.faces[fi].verts {
                acc[v] += n * (-n.dot(m.verts[v] - c));
                cnt[v] += 1;
            }
        }
        for v in 0..m.verts.len() {
            if cnt[v] > 0 {
                m.verts[v] += acc[v] * (factor / cnt[v] as f64);
            }
        }
    }
    validate(WHAT, &m, mesh)?;
    let after = (0..m.faces.len()).map(|fi| planarity_error(&m, fi)).fold(0.0, f64::fmax);
    Ok((m.clone(), stats.finish(&m), before, after))
}

/// Split Non-Planar Faces: polygons whose triangles turn by more than `angle_deg` against each
/// other are split into those triangles. The shape does not change.
pub fn split_nonplanar(mesh: &PolyMesh, angle_deg: f64, op_id: u32) -> Result<(PolyMesh, DissolveStats), String> {
    const WHAT: &str = "split_nonplanar";
    check_input(WHAT, mesh)?;
    let cos = angle_deg.clamp(0.0, 180.0).to_radians().fcos();
    let mut stats = DissolveStats::new(mesh);
    let mut faces = Vec::with_capacity(mesh.faces.len());
    for fi in 0..mesh.faces.len() {
        let f = &mesh.faces[fi];
        let tris = mesh.triangulate_face(fi);
        let normals: Vec<Vec3> = tris.iter().map(|t| {
            let [a, b, c] = t.map(|v| mesh.verts[v]);
            (b - a).cross(c - a).normalized()
        }).collect();
        let bent = f.verts.len() > 3
            && normals.iter().enumerate().any(|(i, a)| normals[i + 1..].iter().any(|b| a.dot(*b) < cos - 1e-12));
        if !bent {
            faces.push(f.clone());
            continue;
        }
        stats.targets += 1;
        let corners = mesh.triangulate_face_corners(fi);
        for (k, t) in tris.iter().enumerate() {
            let mut nf = Face::new(SmallVec::from_slice(t), f.lineage, op_id);
            nf.tags = f.tags.clone();
            nf.mat_id = f.mat_id;
            if f.uvs.len() == f.verts.len() {
                if let Some(c) = corners.get(k) {
                    nf.uvs = c.iter().map(|&ci| f.uvs[ci]).collect();
                }
            }
            faces.push(nf);
        }
    }
    let out = finish_mesh(mesh, faces);
    validate(WHAT, &out, mesh)?;
    Ok((out.clone(), stats.finish(&out)))
}

/// Split Concave Faces: split every concave polygon into convex pieces (its triangulation with
/// the diagonals that are not needed for convexity merged back). The shape does not change.
pub fn split_concave(mesh: &PolyMesh, op_id: u32) -> Result<(PolyMesh, DissolveStats), String> {
    const WHAT: &str = "split_concave";
    check_input(WHAT, mesh)?;
    let mut stats = DissolveStats::new(mesh);
    let mut faces = Vec::with_capacity(mesh.faces.len());
    for fi in 0..mesh.faces.len() {
        let f = &mesh.faces[fi];
        let n = mesh.face_normal(fi);
        if f.verts.len() <= 3 || is_convex(mesh, &f.verts, n) {
            faces.push(f.clone());
            continue;
        }
        stats.targets += 1;
        // Hertel-Mehlhorn: drop each triangulation diagonal whose removal keeps both ends convex.
        let mut polys: Vec<Vec<usize>> = mesh.triangulate_face(fi).iter().map(|t| t.to_vec()).collect();
        loop {
            let mut done = true;
            'outer: for i in 0..polys.len() {
                for j in (i + 1)..polys.len() {
                    if let Some(mergedp) = join_convex(mesh, &polys[i], &polys[j], n) {
                        polys[i] = mergedp;
                        polys.remove(j);
                        done = false;
                        break 'outer;
                    }
                }
            }
            if done {
                break;
            }
        }
        for p in polys {
            let mut nf = Face::new(p.into_iter().collect::<SmallVec<[usize; 4]>>(), f.lineage, op_id);
            nf.tags = f.tags.clone();
            nf.mat_id = f.mat_id;
            faces.push(nf);
        }
    }
    let out = finish_mesh(mesh, faces);
    validate(WHAT, &out, mesh)?;
    Ok((out.clone(), stats.finish(&out)))
}

fn is_convex(m: &PolyMesh, poly: &[usize], n: Vec3) -> bool {
    let k = poly.len();
    let span = poly.iter().map(|&v| (m.verts[v] - m.verts[poly[0]]).len()).fold(0.0, f64::fmax).fmax(1e-300);
    (0..k).all(|i| {
        let (a, b, c) = (m.verts[poly[(i + k - 1) % k]], m.verts[poly[i]], m.verts[poly[(i + 1) % k]]);
        (b - a).cross(c - b).dot(n) >= -1e-12 * span * span
    })
}

/// Do all vertices of `poly` lie in its Newell plane (to 1e-10 of its size)?
fn is_flat(m: &PolyMesh, poly: &[usize]) -> bool {
    let k = poly.len();
    let mut n = Vec3::ZERO;
    let mut c = Vec3::ZERO;
    for i in 0..k {
        let (a, b) = (m.verts[poly[i]], m.verts[poly[(i + 1) % k]]);
        n += a.cross(b);
        c += a;
    }
    let n = n.normalized();
    let c = c * (1.0 / k as f64);
    let span = poly.iter().map(|&v| (m.verts[v] - c).len()).fold(0.0, f64::fmax).fmax(1e-300);
    poly.iter().all(|&v| n.dot(m.verts[v] - c).abs() <= 1e-10 * span)
}

/// Join two polygons sharing exactly one edge (u -> v in `a`, v -> u in `b`) if the result is convex.
fn join_convex(m: &PolyMesh, a: &[usize], b: &[usize], n: Vec3) -> Option<Vec<usize>> {
    let (na, nb) = (a.len(), b.len());
    for i in 0..na {
        let (u, v) = (a[i], a[(i + 1) % na]);
        let Some(j) = (0..nb).find(|&j| b[j] == v && b[(j + 1) % nb] == u) else { continue };
        // a: ..., u, v, ...  b: ..., v, u, ...  -> a up to u, then b after u up to before v, then v...
        let mut p = Vec::with_capacity(na + nb - 2);
        for k in 0..na {
            p.push(a[(i + 1 + k) % na]); // starts at v, ends at u
        }
        for k in 2..nb {
            p.push(b[(j + k) % nb]); // after u in b, up to before v
        }
        let uniq: HashSet<usize> = p.iter().copied().collect();
        if uniq.len() != p.len() {
            return None;
        }
        // Only flat pieces: a bent piece would be triangulated differently and change the shape.
        return (is_flat(m, &p) && is_convex(m, &p, n)).then_some(p);
    }
    None
}

/// Delete Loose: remove vertices no face uses. Returns the count.
pub fn delete_loose(mesh: &PolyMesh) -> Result<(PolyMesh, DissolveStats), String> {
    let mut stats = DissolveStats::new(mesh);
    let mut out = mesh.clone();
    out.compact_unused_verts();
    stats.targets = mesh.verts.len() - out.verts.len();
    Ok((out.clone(), stats.finish(&out)))
}

/// Degenerate Dissolve: merge vertices closer than `dist` and drop the faces and edges that
/// collapse. Fails if that would break the solid.
pub fn dissolve_degenerate(mesh: &PolyMesh, dist: f64) -> Result<(PolyMesh, DissolveStats), String> {
    const WHAT: &str = "dissolve_degenerate";
    check_input(WHAT, mesh)?;
    if !dist.is_finite() || dist < 0.0 {
        return Err(format!("{WHAT}: dist must be >= 0"));
    }
    let mut stats = DissolveStats::new(mesh);
    let mut out = mesh.clone();
    out.weld_and_clean(dist);
    stats.targets = mesh.verts.len().saturating_sub(out.verts.len()) + mesh.faces.len().saturating_sub(out.faces.len());
    validate(WHAT, &out, mesh).map_err(|e| format!("{e} (try a smaller dist)"))?;
    Ok((out.clone(), stats.finish(&out)))
}
