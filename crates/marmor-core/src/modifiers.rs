//! Generate modifiers from Blender's stack (parity backlog G1, G6, G12):
//!
//! - [`merge_by_distance`]: the Weld modifier / Merge by Distance with a chosen distance, in
//!   `all` or `connected` mode, for solids and open surfaces.
//! - [`mirror`]: several planes in one call, any plane (point + normal), `bisect` (cut at the
//!   plane first, keep one side), `merge` (weld the seam within a distance), and
//!   [`symmetrize`]-style half copies. Without the new options it runs the original
//!   `mirror(axis)` code ([`crate::ops::mirror_mesh`] / [`crate::surface::mirror_surface`]).
//! - [`array`]: the Array modifier's per-step transform (object offset), relative offset,
//!   fit to a length or to a path (with curve deformation), merge, and start / end caps.
//!
//! Every function returns a mesh valid for its kind (closed solid or open surface) or an error.

use crate::fmath::Fmath;
use crate::boolean::{boolean_op, BoolOp};
use crate::invariants::MeshInvariants;
use crate::math::{Aabb, Vec3};
use crate::mesh::{edge_key, PolyMesh};
use smallvec::SmallVec;
use crate::hash::HashMap;

// ---------------------------------------------------------------------------------------------
// Merge by distance (G12)
// ---------------------------------------------------------------------------------------------

/// Which vertex pairs `merge` may join (Blender's Weld modifier modes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeMode {
    /// Any two vertices closer than the distance.
    All,
    /// Only the two ends of an edge shorter than the distance.
    Connected,
}

impl MergeMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "all" => Ok(Self::All),
            "connected" | "edges" => Ok(Self::Connected),
            other => Err(format!("unknown merge mode '{other}' (use \"all\" or \"connected\")")),
        }
    }
}

/// What a merge changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergeReport {
    /// Vertices removed (merged into another one).
    pub merged_verts: usize,
    /// Faces removed: collapsed below three corners, or coincident pairs (an inner wall).
    pub removed_faces: usize,
}

/// Scale-relative weld tolerance used for seams (mirror plane, touching array copies).
pub fn seam_tol(mesh: &PolyMesh) -> f64 {
    (mesh.aabb().size().len() * 1e-6).fmax(1e-9)
}

fn grid_key(p: Vec3, inv: f64) -> (i64, i64, i64) {
    ((p.x * inv).floor() as i64, (p.y * inv).floor() as i64, (p.z * inv).floor() as i64)
}

/// Greedy clusters in index order (Blender's "All" mode): the first unassigned vertex claims every
/// unassigned candidate within `dist`. Returns the cluster target per vertex.
fn clusters_all(verts: &[Vec3], dist: f64, cand: Option<&[bool]>) -> Vec<usize> {
    let n = verts.len();
    let mut target: Vec<usize> = (0..n).collect();
    if dist <= 0.0 || n == 0 {
        return target;
    }
    let is_cand = |i: usize| cand.is_none_or(|c| c[i]);
    let inv = 1.0 / dist;
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::default();
    for (i, &p) in verts.iter().enumerate() {
        if is_cand(i) {
            grid.entry(grid_key(p, inv)).or_default().push(i);
        }
    }
    let d2 = dist * dist;
    let mut assigned = vec![false; n];
    for i in 0..n {
        if assigned[i] || !is_cand(i) {
            continue;
        }
        assigned[i] = true;
        let (kx, ky, kz) = grid_key(verts[i], inv);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(list) = grid.get(&(kx + dx, ky + dy, kz + dz)) {
                        for &j in list {
                            if !assigned[j] && (verts[j] - verts[i]).len_sq() <= d2 {
                                assigned[j] = true;
                                target[j] = i;
                            }
                        }
                    }
                }
            }
        }
    }
    target
}

fn uf_find(p: &mut [usize], mut x: usize) -> usize {
    while p[x] != x {
        p[x] = p[p[x]];
        x = p[x];
    }
    x
}

/// "Connected" mode: collapse every edge not longer than `dist` (transitively).
fn clusters_connected(mesh: &PolyMesh, dist: f64, only: Option<&[bool]>) -> Vec<usize> {
    let n = mesh.verts.len();
    let mut p: Vec<usize> = (0..n).collect();
    let d2 = dist * dist;
    for f in &mesh.faces {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if a != b && only.is_none_or(|o| o[a] && o[b]) && (mesh.verts[a] - mesh.verts[b]).len_sq() <= d2 {
                let (ra, rb) = (uf_find(&mut p, a), uf_find(&mut p, b));
                if ra != rb {
                    let (lo, hi) = (ra.min(rb), ra.max(rb));
                    p[hi] = lo;
                }
            }
        }
    }
    (0..n).map(|v| uf_find(&mut p, v)).collect()
}

/// Canonical cyclic order of a face: rotated to start at its smallest vertex; `true` when the
/// face runs the other way round than its sorted-start sequence (used to pair opposite faces).
fn canonical(verts: &[usize]) -> (Vec<usize>, Vec<usize>) {
    let n = verts.len();
    let k = (0..n).min_by_key(|&i| verts[i]).unwrap_or(0);
    let fwd: Vec<usize> = (0..n).map(|i| verts[(k + i) % n]).collect();
    let rev: Vec<usize> = (0..n).map(|i| verts[(k + n - i) % n]).collect();
    (fwd, rev)
}

/// Apply a vertex remap (`target[v]` = surviving vertex, positions already updated): drop repeated
/// corners and faces left with fewer than three, and remove coincident faces (opposite pairs are an
/// inner wall and both go; same-direction duplicates keep one). Returns the number of faces removed.
fn apply_remap(mesh: &mut PolyMesh, target: &[usize]) -> usize {
    let before = mesh.faces.len();
    let mut faces = Vec::with_capacity(before);
    for mut f in std::mem::take(&mut mesh.faces) {
        let has_uvs = f.uvs.len() == f.verts.len();
        let mut verts: SmallVec<[usize; 4]> = SmallVec::new();
        let mut uvs: Vec<[f32; 2]> = Vec::new();
        for (k, &v) in f.verts.iter().enumerate() {
            let t = target[v];
            if verts.last() != Some(&t) {
                verts.push(t);
                if has_uvs {
                    uvs.push(f.uvs[k]);
                }
            }
        }
        while verts.len() > 1 && verts.first() == verts.last() {
            verts.pop();
            if has_uvs {
                uvs.pop();
            }
        }
        if verts.len() < 3 {
            continue;
        }
        f.verts = verts;
        if has_uvs {
            f.uvs = uvs;
        }
        faces.push(f);
    }
    // Coincident faces.
    let mut by_set: HashMap<Vec<usize>, Vec<usize>> = HashMap::default();
    for (fi, f) in faces.iter().enumerate() {
        let mut key: Vec<usize> = f.verts.to_vec();
        key.sort_unstable();
        by_set.entry(key).or_default().push(fi);
    }
    let mut drop = vec![false; faces.len()];
    for group in by_set.values().filter(|g| g.len() > 1) {
        let mut alive: Vec<usize> = group.clone();
        // Pair opposite orientations first.
        let mut i = 0;
        while i < alive.len() {
            let (fwd_i, _) = canonical(&faces[alive[i]].verts);
            let mut paired = None;
            for j in (i + 1)..alive.len() {
                let (_, rev_j) = canonical(&faces[alive[j]].verts);
                if rev_j == fwd_i {
                    paired = Some(j);
                    break;
                }
            }
            if let Some(j) = paired {
                drop[alive[i]] = true;
                drop[alive[j]] = true;
                alive.remove(j);
                alive.remove(i);
            } else {
                i += 1;
            }
        }
        // Same-direction duplicates: keep the first.
        let mut kept: Vec<Vec<usize>> = Vec::new();
        for &fi in &alive {
            let (fwd, _) = canonical(&faces[fi].verts);
            if kept.contains(&fwd) {
                drop[fi] = true;
            } else {
                kept.push(fwd);
            }
        }
    }
    let mut k = 0;
    faces.retain(|_| {
        let keep = !drop[k];
        k += 1;
        keep
    });
    mesh.faces = faces;
    mesh.compact_unused_verts();
    before - mesh.faces.len()
}

/// Merge each cluster to the mean of its members and rebuild the faces.
fn weld_with_targets(mesh: &PolyMesh, target: &[usize]) -> (PolyMesh, MergeReport) {
    let n = mesh.verts.len();
    let mut sum = vec![Vec3::ZERO; n];
    let mut cnt = vec![0usize; n];
    for v in 0..n {
        sum[target[v]] += mesh.verts[v];
        cnt[target[v]] += 1;
    }
    let mut out = mesh.clone();
    let mut merged = 0usize;
    for v in 0..n {
        if target[v] != v {
            merged += 1;
        } else if cnt[v] > 1 {
            out.verts[v] = sum[v] / (cnt[v] as f64);
        }
    }
    if merged == 0 {
        return (out, MergeReport::default());
    }
    let removed = apply_remap(&mut out, target);
    (out, MergeReport { merged_verts: merged, removed_faces: removed })
}

fn kind_name(m: &PolyMesh) -> &'static str {
    if m.surface {
        "surface"
    } else {
        "solid"
    }
}

fn describe_bad(inv: &MeshInvariants) -> String {
    if !inv.surface && inv.watertight && inv.has_negligible_volume() {
        return format!("it collapses to (nearly) zero volume, vol={:.3e}", inv.signed_volume);
    }
    format!(
        "WT={} NM={} NMV={} B={} CW={} degenerate={}",
        inv.watertight, inv.non_manifold_edges, inv.non_manifold_verts, inv.boundary_edges, inv.consistent_winding, inv.degenerate_faces
    )
}

/// `merge(distance, mode="all")`: Blender's Weld modifier / Merge by Distance. Vertices closer than
/// `distance` are merged to their mean position; faces that collapse are removed and coincident
/// face pairs (an inner wall between two touching shells) are dropped, so touching solids become
/// one closed solid. An open surface whose boundary closes becomes a solid. A valid input that the
/// merge would tear (for example a distance larger than a feature) is refused.
pub fn merge_by_distance(mesh: &PolyMesh, distance: f64, mode: MergeMode) -> Result<(PolyMesh, MergeReport), String> {
    merge_by_distance_masked(mesh, distance, mode, None)
}

/// [`merge_by_distance`] limited to the vertices where `only[v]` is true (Blender's Weld vertex
/// group): other vertices never merge.
pub fn merge_by_distance_masked(mesh: &PolyMesh, distance: f64, mode: MergeMode, only: Option<&[bool]>) -> Result<(PolyMesh, MergeReport), String> {
    if only.is_some_and(|o| o.len() != mesh.verts.len()) {
        return Err("merge: one vertex-group flag per vertex".into());
    }
    if !distance.is_finite() || distance < 0.0 {
        return Err(format!("merge: distance must be a finite length >= 0 (got {distance})"));
    }
    if mesh.faces.is_empty() {
        return Err("merge: the part has no faces".into());
    }
    let target = match mode {
        MergeMode::All => clusters_all(&mesh.verts, distance, only),
        MergeMode::Connected => clusters_connected(mesh, distance, only),
    };
    let (mut out, rep) = weld_with_targets(mesh, &target);
    if rep.merged_verts == 0 {
        settle_after_weld(&mut out);
        return Ok((out, rep));
    }
    if out.faces.is_empty() {
        return Err(format!("merge: distance {distance} collapses the whole part; use a smaller distance"));
    }
    let was_valid = MeshInvariants::compute(mesh).is_valid();
    settle_after_weld(&mut out);
    let inv = MeshInvariants::compute(&out);
    if was_valid && !inv.is_valid() {
        return Err(format!(
            "merge: merging at distance {distance} would leave an invalid {} ({}); use a smaller distance or mode=\"connected\"",
            kind_name(&out),
            describe_bad(&inv)
        ));
    }
    Ok((out, rep))
}

/// A surface left with no open edge is a closed solid again (wound outward); a solid stays a solid.
fn settle_after_weld(out: &mut PolyMesh) {
    if out.surface {
        let inv = MeshInvariants::compute(out);
        if inv.boundary_edges == 0 && inv.watertight {
            out.surface = false;
            crate::surface::close_materials(out);
            out.ensure_outward_winding();
        }
    } else {
        out.ensure_outward_winding();
    }
}

// ---------------------------------------------------------------------------------------------
// Mirror (G6)
// ---------------------------------------------------------------------------------------------

/// A mirror plane through `point` with unit `normal`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MirrorPlane {
    pub point: Vec3,
    pub normal: Vec3,
    /// Index of the axis (0..3) when the normal is a coordinate axis, for exact snapping.
    axis: Option<usize>,
}

impl MirrorPlane {
    /// The plane through `point` perpendicular to axis `a` (`x`, `y` or `z`).
    pub fn axis(a: char, point: Vec3) -> Result<Self, String> {
        let (k, n) = match a.to_ascii_lowercase() {
            'x' => (0, Vec3::X),
            'y' => (1, Vec3::Y),
            'z' => (2, Vec3::Z),
            _ => return Err(format!("invalid mirror axis '{a}' (use x, y, z)")),
        };
        Ok(Self { point, normal: n, axis: Some(k) })
    }

    /// The plane through `point` with normal `n` (any length > 0).
    pub fn new(point: Vec3, n: Vec3) -> Result<Self, String> {
        if !n.is_finite() || n.len() < 1e-12 || !point.is_finite() {
            return Err("mirror plane needs a finite point and a non-zero normal".into());
        }
        let n = n.normalized();
        for (k, a) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
            if (n - a).len() < 1e-12 {
                return Ok(Self { point, normal: a, axis: Some(k) });
            }
            if (n + a).len() < 1e-12 {
                return Ok(Self { point, normal: a * -1.0, axis: Some(k) });
            }
        }
        Ok(Self { point, normal: n, axis: None })
    }

    pub fn dist(&self, p: Vec3) -> f64 {
        match self.axis {
            Some(k) => {
                let s = if self.normal.to_array()[k] < 0.0 { -1.0 } else { 1.0 };
                s * (p.to_array()[k] - self.point.to_array()[k])
            }
            None => (p - self.point).dot(self.normal),
        }
    }

    pub fn reflect(&self, p: Vec3) -> Vec3 {
        match self.axis {
            Some(k) => {
                let mut a = p.to_array();
                let c = self.point.to_array()[k];
                a[k] = if c == 0.0 { -a[k] } else { 2.0 * c - a[k] };
                Vec3::from_array(a)
            }
            None => p - self.normal * (2.0 * self.dist(p)),
        }
    }

    fn project(&self, p: Vec3) -> Vec3 {
        match self.axis {
            Some(k) => {
                let mut a = p.to_array();
                a[k] = self.point.to_array()[k];
                Vec3::from_array(a)
            }
            None => p - self.normal * self.dist(p),
        }
    }
}

/// Options for [`mirror`].
#[derive(Clone, Debug)]
pub struct MirrorOpts {
    /// Planes applied in order (each one doubles the part).
    pub planes: Vec<MirrorPlane>,
    /// Join the copy to the original. `false` keeps the original and its reflection as two
    /// separate shells of one part (Blender with Merge off).
    pub union: bool,
    /// Cut at the plane first and keep the positive side (the side the normal points to).
    pub bisect: bool,
    /// With `bisect`, keep the negative side instead.
    pub flip: bool,
    /// Weld distance at the plane: vertices this close to the plane are moved onto it and joined
    /// to their reflection.
    pub merge: Option<f64>,
}

fn reflect_mesh(mesh: &PolyMesh, pl: &MirrorPlane) -> PolyMesh {
    let mut m = mesh.clone();
    for v in &mut m.verts {
        *v = pl.reflect(*v);
    }
    m.mirror_winding();
    m
}

/// Cut `mesh` at the plane and keep the side where `sign * dist >= 0`, leaving the cut open (no
/// cap). Vertices within `tol` of the plane are moved onto it. Crossing faces are cut along the
/// plane into whole polygons, as Blender's bisect; cut vertices are shared by both faces of an edge.
pub fn clip_half_space(mesh: &PolyMesh, pl: &MirrorPlane, sign: f64, tol: f64) -> PolyMesh {
    let mut out = mesh.clone();
    let d: Vec<f64> = mesh
        .verts
        .iter()
        .map(|&p| {
            let x = sign * pl.dist(p);
            if x.abs() <= tol {
                0.0
            } else {
                x
            }
        })
        .collect();
    for (v, &dv) in d.iter().enumerate() {
        if dv == 0.0 {
            out.verts[v] = pl.project(out.verts[v]);
        }
    }
    let mut cut: HashMap<(usize, usize), usize> = HashMap::default();
    let mut faces = Vec::with_capacity(mesh.faces.len());
    for (fi, f) in mesh.faces.iter().enumerate() {
        let any_pos = f.verts.iter().any(|&v| d[v] > 0.0);
        let any_neg = f.verts.iter().any(|&v| d[v] < 0.0);
        if !any_neg {
            faces.push(f.clone());
            continue;
        }
        if !any_pos {
            continue;
        }
        // Blender's bisect: the polygon is cut along the plane into whole pieces (a concave face
        // the plane crosses several times gives several polygons); only a polygon the line
        // cannot split cleanly (touching the plane at a vertex) is cut as its triangles.
        let pieces = match clip_polygon(mesh, &mut out, &mut cut, pl, &f.verts, &d) {
            Some(p) => p,
            None => mesh
                .triangulate_face(fi)
                .into_iter()
                .filter_map(|t| clip_polygon(mesh, &mut out, &mut cut, pl, &t, &d))
                .flatten()
                .collect(),
        };
        for kept in pieces {
            if kept.len() >= 3 {
                let mut nf = f.clone();
                nf.verts = kept;
                nf.uvs.clear();
                faces.push(nf);
            }
        }
    }
    out.faces = faces;
    out.compact_unused_verts();
    out
}

/// The vertex where edge `a`-`b` crosses the plane (shared by both faces of the edge).
fn plane_cut_vertex(mesh: &PolyMesh, out: &mut PolyMesh, cut: &mut HashMap<(usize, usize), usize>, pl: &MirrorPlane, d: &[f64], a: usize, b: usize) -> usize {
    let key = edge_key(a, b);
    *cut.entry(key).or_insert_with(|| {
        let (p, q) = key;
        let t = d[p] / (d[p] - d[q]);
        let pos = pl.project(mesh.verts[p] + (mesh.verts[q] - mesh.verts[p]) * t);
        out.verts.push(pos);
        out.verts.len() - 1
    })
}

/// The part of polygon `poly` on the kept side (`d >= 0`), as whole polygons: the kept boundary
/// runs are joined along the plane by the chords that lie inside the polygon (the crossings
/// sorted along the cut line, paired in order). `None` when the pairing is ambiguous (a vertex
/// touching the plane without crossing it, coincident crossings).
fn clip_polygon(
    mesh: &PolyMesh,
    out: &mut PolyMesh,
    cut: &mut HashMap<(usize, usize), usize>,
    pl: &MirrorPlane,
    poly: &[usize],
    d: &[f64],
) -> Option<Vec<SmallVec<[usize; 4]>>> {
    let n = poly.len();
    let start = (0..n).find(|&i| d[poly[i]] > 0.0)?;
    // The kept loop; `short[i]`: the loop leaves the polygon's boundary after kept[i] (it skips
    // the vertices on the other side and goes on along the plane).
    let mut kept: Vec<usize> = Vec::with_capacity(n + 2);
    let mut short: Vec<bool> = Vec::with_capacity(n + 2);
    for k in 0..n {
        let (a, b) = (poly[(start + k) % n], poly[(start + k + 1) % n]);
        if d[a] >= 0.0 {
            kept.push(a);
            short.push(false);
        }
        if (d[a] > 0.0 && d[b] < 0.0) || (d[a] < 0.0 && d[b] > 0.0) {
            kept.push(plane_cut_vertex(mesh, out, cut, pl, d, a, b));
            short.push(false);
        }
        if d[b] < 0.0 {
            if let Some(s) = short.last_mut() {
                *s = true;
            }
        }
    }
    let shorts: Vec<usize> = (0..kept.len()).filter(|&i| short[i]).collect();
    if shorts.len() <= 1 {
        return Some(vec![SmallVec::from_slice(&kept)]);
    }
    // Runs of the kept boundary, each from an entry point to an exit point on the plane.
    let m = kept.len();
    let chains: Vec<Vec<usize>> = (0..shorts.len())
        .map(|j| {
            let end = shorts[j];
            let begin = (shorts[(j + shorts.len() - 1) % shorts.len()] + 1) % m;
            let len = (end + m - begin) % m + 1;
            (0..len).map(|k| kept[(begin + k) % m]).collect()
        })
        .collect();
    if chains.iter().any(|c| c.len() < 2) {
        return None;
    }
    let normal = {
        let mut acc = Vec3::ZERO;
        for i in 0..n {
            let (p, q) = (mesh.verts[poly[i]], mesh.verts[poly[(i + 1) % n]]);
            acc += Vec3::new((p.y - q.y) * (p.z + q.z), (p.z - q.z) * (p.x + q.x), (p.x - q.x) * (p.y + q.y));
        }
        acc
    };
    let dir = normal.cross(pl.normal);
    if dir.len_sq() <= 1e-24 {
        return None;
    }
    // Crossings along the cut line: (t, chain, is_exit).
    let mut ends: Vec<(f64, usize, bool)> = Vec::with_capacity(2 * chains.len());
    for (j, c) in chains.iter().enumerate() {
        ends.push((out.verts[c[0]].dot(dir), j, false));
        ends.push((out.verts[c[c.len() - 1]].dot(dir), j, true));
    }
    ends.sort_by(|a, b| a.0.total_cmp(&b.0));
    let scale = dir.len() * (1.0 + ends.iter().map(|e| e.0.abs()).fold(0.0, f64::fmax));
    let mut next = vec![usize::MAX; chains.len()];
    for pair in ends.chunks(2) {
        let [(ta, ca, ea), (tb, cb, eb)] = [pair[0], pair[1]];
        if ea == eb || (tb - ta) <= 1e-12 * scale {
            return None;
        }
        let (exit, entry) = if ea { (ca, cb) } else { (cb, ca) };
        next[exit] = entry;
    }
    let mut used = vec![false; chains.len()];
    let mut polys = Vec::new();
    for c0 in 0..chains.len() {
        if used[c0] {
            continue;
        }
        let mut poly_out: SmallVec<[usize; 4]> = SmallVec::new();
        let mut c = c0;
        loop {
            if used[c] {
                return None;
            }
            used[c] = true;
            poly_out.extend_from_slice(&chains[c]);
            c = next[c];
            if c == usize::MAX {
                return None;
            }
            if c == c0 {
                break;
            }
        }
        polys.push(poly_out);
    }
    Some(polys)
}

/// Join a part that lies on one side of the plane to its reflection: vertices within `tol` move
/// onto the plane, faces lying in the plane become inner walls and are removed (solids) or kept
/// once (surfaces), and the seam is welded.
fn seam_join(src: &PolyMesh, pl: &MirrorPlane, tol: f64) -> PolyMesh {
    let mut a = src.clone();
    let mut on = vec![false; a.verts.len()];
    for (v, p) in a.verts.iter_mut().enumerate() {
        if pl.dist(*p).abs() <= tol {
            *p = pl.project(*p);
            on[v] = true;
        }
    }
    if !a.surface {
        a.faces.retain(|f| !f.verts.iter().all(|&v| on[v]));
    }
    let mut b = reflect_mesh(&a, pl);
    if a.surface {
        b.faces.retain(|f| !f.verts.iter().all(|&v| on[v]));
    }
    let n = a.verts.len();
    let mut out = a;
    out.append_mesh(&b);
    let cand: Vec<bool> = (0..out.verts.len()).map(|v| on[v % n]).collect();
    // Snap reflected plane vertices exactly (reflection of an on-plane point is the point itself).
    for v in n..out.verts.len() {
        if on[v - n] {
            out.verts[v] = out.verts[v - n];
        }
    }
    let target = clusters_all(&out.verts, tol.fmax(1e-12), Some(&cand));
    let (mut welded, _) = weld_with_targets(&out, &target);
    welded.compact_unused_verts();
    welded
}

/// True when `copy` (the reflection) has exactly the vertices of `src` (within `tol`), so the part
/// is symmetric about the plane.
fn is_mirror_symmetric(src: &PolyMesh, copy: &PolyMesh, tol: f64) -> bool {
    if src.verts.len() != copy.verts.len() || src.faces.len() != copy.faces.len() {
        return false;
    }
    let tol = tol.fmax(1e-12);
    let same = |a: &[Vec3], b: &[Vec3]| {
        let inv = 1.0 / tol;
        let mut cells: HashMap<(i64, i64, i64), Vec<Vec3>> = HashMap::default();
        for &p in a {
            cells.entry(grid_key(p, inv)).or_default().push(p);
        }
        b.iter().all(|&q| {
            let (x, y, z) = grid_key(q, inv);
            (-1..=1).any(|dx| {
                (-1..=1).any(|dy| {
                    (-1..=1).any(|dz| cells.get(&(x + dx, y + dy, z + dz)).is_some_and(|c| c.iter().any(|&p| (p - q).len() <= tol)))
                })
            })
        })
    };
    // Same vertices and same face centres: the faces coincide too.
    let centres = |m: &PolyMesh| (0..m.faces.len()).map(|fi| m.face_centroid(fi)).collect::<Vec<_>>();
    same(&src.verts, &copy.verts) && same(&centres(src), &centres(copy))
}

fn mirror_once(m: &PolyMesh, pl: &MirrorPlane, opts: &MirrorOpts, booleans: &mut usize, op_id: u32) -> Result<PolyMesh, String> {
    let tol = opts.merge.unwrap_or(0.0).fmax(seam_tol(m));
    let src = if opts.bisect {
        let sign = if opts.flip { -1.0 } else { 1.0 };
        let half = clip_half_space(m, pl, sign, tol);
        if half.faces.is_empty() {
            return Err(format!(
                "mirror: bisect keeps nothing: the part lies entirely on the {} side of the plane (use flip={})",
                if opts.flip { "positive" } else { "negative" },
                !opts.flip
            ));
        }
        half
    } else {
        m.clone()
    };
    if !opts.union {
        // Both copies as separate shells, nothing welded.
        let mut out = src.clone();
        out.append_mesh(&reflect_mesh(&src, pl));
        return Ok(out);
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for &p in &src.verts {
        let d = pl.dist(p);
        lo = lo.fmin(d);
        hi = hi.fmax(d);
    }
    let one_sided = lo >= -tol || hi <= tol;
    if opts.bisect || one_sided {
        return Ok(seam_join(&src, pl, tol));
    }
    // The part straddles the plane: union with its reflection.
    let copy = reflect_mesh(&src, pl);
    if is_mirror_symmetric(&src, &copy, tol) {
        // Already symmetric about the plane: the reflection coincides with the part.
        return Ok(src);
    }
    if src.surface {
        let mut out = src;
        out.append_mesh(&copy);
        let cand: Vec<bool> = out.verts.iter().map(|&p| pl.dist(p).abs() <= tol).collect();
        let target = clusters_all(&out.verts, tol, Some(&cand));
        Ok(weld_with_targets(&out, &target).0)
    } else {
        *booleans += 1;
        // The copies cross: their flush faces come back as one polygon, without T-vertices.
        boolean_op(&src, &copy, BoolOp::Union, Some("mirror"), op_id).map(|u| crate::seam_dissolve::dissolve_flush_seams(&u))
    }
}

/// `mirror(...)` with several planes, any plane, bisect and merge (Blender's Mirror modifier).
/// Planes apply in order, each doubling the part. The part keeps its kind (solid or surface).
///
/// Like Blender's default (Merge on), a part on one side of the plane is joined to its reflection
/// by welding the vertices on the plane (the faces stay as they are; a doubled wall lying in the
/// plane is removed, where Blender would keep one copy inside the solid). Only a solid that
/// crosses the plane is joined with a boolean union (see [`mirror_report`]).
pub fn mirror(mesh: &PolyMesh, opts: &MirrorOpts, op_id: u32) -> Result<PolyMesh, String> {
    mirror_report(mesh, opts, op_id).map(|(m, _)| m)
}

/// [`mirror`], also returning how many planes needed a boolean union (the part crossed them).
pub fn mirror_report(mesh: &PolyMesh, opts: &MirrorOpts, op_id: u32) -> Result<(PolyMesh, usize), String> {
    if opts.planes.is_empty() {
        return Err("mirror: no mirror plane given".into());
    }
    if let Some(d) = opts.merge {
        if !d.is_finite() || d < 0.0 {
            return Err(format!("mirror: merge distance must be a finite length >= 0 (got {d})"));
        }
    }
    let was_valid = MeshInvariants::compute(mesh).is_valid();
    let mut m = mesh.clone();
    let mut booleans = 0usize;
    for pl in &opts.planes {
        m = mirror_once(&m, pl, opts, &mut booleans, op_id)?;
    }
    if m.surface {
        crate::surface::mark_surface(&mut m);
    } else {
        m.ensure_outward_winding();
    }
    let inv = MeshInvariants::compute(&m);
    if was_valid && !inv.is_valid() {
        return Err(format!(
            "mirror: the mirrored {} is not valid ({}); the part probably touches the mirror plane only along an edge or a point, or crosses it (try bisect=true or a merge distance)",
            kind_name(&m),
            describe_bad(&inv)
        ));
    }
    Ok((m, booleans))
}

/// `symmetrize(axis, side=)`: Blender's Symmetrize. Keeps the `side` half (`-1` = negative side,
/// Blender's default "-X to +X"; `+1` = positive side) and mirrors it onto the other half.
pub fn symmetrize(mesh: &PolyMesh, plane: MirrorPlane, side: f64, op_id: u32) -> Result<PolyMesh, String> {
    let opts = MirrorOpts { planes: vec![plane], union: true, bisect: true, flip: side < 0.0, merge: None };
    mirror(mesh, &opts, op_id)
}

// ---------------------------------------------------------------------------------------------
// Array (G1)
// ---------------------------------------------------------------------------------------------

/// Options for [`array`]. The per-step transform is `p -> rot * (scale * p) + offset` with
/// `offset = step + relative * bbox size` (Blender: constant + relative + object offset); copy `i`
/// gets the transform applied `i` times.
#[derive(Clone, Debug)]
pub struct ArrayOpts {
    /// Number of copies; `None` with `fit` or `along` computes it.
    pub count: Option<usize>,
    pub step: Vec3,
    /// Offset in units of the part's bounding-box size per axis.
    pub relative: Vec3,
    /// Per-step rotation in degrees (Euler XYZ, about the world origin).
    pub rot_deg: Vec3,
    /// Per-step scale (about the world origin).
    pub scale: Vec3,
    /// Fit as many copies as fit in this length (Blender: Fit Length).
    pub fit_length: Option<f64>,
    /// Fit along this path and bend the result onto it (Blender: Fit Curve + Curve modifier).
    pub along: Option<Vec<Vec3>>,
    /// Weld vertices of touching copies (and caps) within this distance.
    pub merge: Option<f64>,
    /// Join overlapping copies with a boolean union (`false` = plain copies).
    pub union: bool,
    pub start_cap: Option<PolyMesh>,
    pub end_cap: Option<PolyMesh>,
    /// Face budget (0 = none).
    pub max_faces: usize,
    /// UV offset per copy (Blender's Offset U / V), added to the face UVs of copy `i` times `i`.
    pub uv_offset: (f64, f64),
    /// Blender's Merge First Last: with `merge`, the last copy also welds to the first (by default
    /// only neighbouring copies and the caps weld, as Blender).
    pub merge_first_last: bool,
}

impl Default for ArrayOpts {
    fn default() -> Self {
        Self {
            count: None,
            step: Vec3::ZERO,
            relative: Vec3::ZERO,
            rot_deg: Vec3::ZERO,
            scale: Vec3::splat(1.0),
            fit_length: None,
            along: None,
            merge: None,
            union: true,
            start_cap: None,
            end_cap: None,
            max_faces: 0,
            uv_offset: (0.0, 0.0),
            merge_first_last: false,
        }
    }
}

#[derive(Clone, Copy)]
struct Affine {
    m: [[f64; 3]; 3],
    t: Vec3,
}

impl Affine {
    fn apply(&self, p: Vec3) -> Vec3 {
        p.mul_mat3(&self.m) + self.t
    }
    fn inverse(&self) -> Option<Self> {
        let m = self.m;
        let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
        if !det.is_finite() || det.abs() < 1e-18 {
            return None;
        }
        let inv_det = 1.0 / det;
        let c = |r0: usize, c0: usize, r1: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
        let inv = [
            [c(1, 1, 2, 2) * inv_det, -c(0, 1, 2, 2) * inv_det, c(0, 1, 1, 2) * inv_det],
            [-c(1, 0, 2, 2) * inv_det, c(0, 0, 2, 2) * inv_det, -c(0, 0, 1, 2) * inv_det],
            [c(1, 0, 2, 1) * inv_det, -c(0, 0, 2, 1) * inv_det, c(0, 0, 1, 1) * inv_det],
        ];
        let t = (self.t * -1.0).mul_mat3(&inv);
        Some(Self { m: inv, t })
    }
    fn det(&self) -> f64 {
        let m = self.m;
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    }
}

fn transform_mesh(m: &mut PolyMesh, a: &Affine) {
    for v in &mut m.verts {
        *v = a.apply(*v);
    }
    if a.det() < 0.0 {
        m.mirror_winding();
    }
}

fn path_length(path: &[Vec3]) -> f64 {
    path.windows(2).map(|w| (w[1] - w[0]).len()).sum()
}

/// The start of `path` up to arc length `len` (the whole path if it is shorter).
fn trim_path(path: &[Vec3], len: f64) -> Vec<Vec3> {
    let mut out = vec![path[0]];
    let mut acc = 0.0;
    for w in path.windows(2) {
        let seg = (w[1] - w[0]).len();
        if acc + seg >= len - 1e-12 {
            let t = if seg > 0.0 { ((len - acc) / seg).clamp(0.0, 1.0) } else { 0.0 };
            let p = w[0] + (w[1] - w[0]) * t;
            if (p - *out.last().unwrap_or(&p)).len() > 1e-12 {
                out.push(p);
            }
            return out;
        }
        acc += seg;
        out.push(w[1]);
    }
    out
}

/// Number of copies that fit in `len` with a step of length `step_len` (Blender's rule).
fn fit_count(len: f64, step_len: f64) -> Result<usize, String> {
    if !len.is_finite() || len <= 0.0 {
        return Err(format!("array: fit length must be positive (got {len})"));
    }
    if step_len <= 1e-12 {
        return Err("array: fit needs a non-zero step (step= or relative=)".into());
    }
    Ok(((len + 1e-9) / step_len).floor() as usize + 1)
}

/// Combine placed copies: union (boolean where bounding boxes overlap), weld within a distance,
/// or plain copies.
/// `first_last`: with `merge`, the indices of the first and last copies, which weld too (Blender's
/// Merge First Last); otherwise only neighbouring copies in `copies` weld.
fn combine(
    copies: Vec<PolyMesh>,
    union: bool,
    merge: Option<f64>,
    first_last: Option<(usize, usize)>,
    surface: bool,
    max_faces: usize,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let budget = |m: &PolyMesh| -> Result<(), String> {
        if max_faces > 0 && m.faces.len() > max_faces {
            Err(format!("array exceeded face limit ({} > {max_faces}); reduce count or simplify input", m.faces.len()))
        } else {
            Ok(())
        }
    };
    let weld_mode = merge.is_some() || surface;
    if weld_mode || !union {
        let mut acc = PolyMesh::new();
        let mut owner: Vec<usize> = Vec::new();
        let mut first = true;
        for (ci, c) in copies.iter().enumerate() {
            if first {
                acc = c.clone();
                first = false;
            } else {
                acc.append_mesh(c);
            }
            owner.resize(acc.verts.len(), ci);
            budget(&acc)?;
        }
        if weld_mode && (merge.is_some() || union) {
            let d = merge.unwrap_or(0.0).fmax(seam_tol(&acc));
            // Candidates: vertices with a vertex of another copy within d.
            let inv = 1.0 / d;
            let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::default();
            for (i, &p) in acc.verts.iter().enumerate() {
                grid.entry(grid_key(p, inv)).or_default().push(i);
            }
            let d2 = d * d;
            // Blender's Merge welds each copy to the one before it (and the caps to the end
            // copies); the coincident-seam weld of open surfaces joins any copies.
            let pair = |a: usize, b: usize| {
                merge.is_none() || a.abs_diff(b) == 1 || first_last.is_some_and(|(f, l)| (a, b) == (f, l) || (a, b) == (l, f))
            };
            let cand: Vec<bool> = acc
                .verts
                .iter()
                .enumerate()
                .map(|(i, &p)| {
                    let (kx, ky, kz) = grid_key(p, inv);
                    for dx in -1..=1 {
                        for dy in -1..=1 {
                            for dz in -1..=1 {
                                if let Some(l) = grid.get(&(kx + dx, ky + dy, kz + dz)) {
                                    if l.iter().any(|&j| owner[j] != owner[i] && pair(owner[i], owner[j]) && (acc.verts[j] - p).len_sq() <= d2) {
                                        return true;
                                    }
                                }
                            }
                        }
                    }
                    false
                })
                .collect();
            let target = clusters_all(&acc.verts, d, Some(&cand));
            acc = weld_with_targets(&acc, &target).0;
        }
        return Ok(acc);
    }
    // Boolean union where copies overlap (the original array rule).
    const MAX_CSG_UNIONS: usize = 64;
    let mut it = copies.into_iter();
    let mut acc = it.next().ok_or("array: nothing to repeat")?;
    let mut bbs: Vec<Aabb> = vec![acc.aabb()];
    let mut unions = 0usize;
    let mut crossed = false;
    for c in it {
        let bb = c.aabb();
        if bbs.iter().any(|b| b.overlaps(&bb, 1e-5)) {
            unions += 1;
            if unions > MAX_CSG_UNIONS {
                return Err(format!("overlapping array CSG unions exceed limit ({MAX_CSG_UNIONS}); separate copies, use merge= or reduce count"));
            }
            let before = acc.signed_volume() + c.signed_volume();
            acc = boolean_op(&acc, &c, BoolOp::Union, None, op_id)?;
            // Copies that overlap in volume (not only touch) leave flush faces split with
            // T-vertices; touching copies keep their faces, as Blender's Array with Merge.
            crossed |= acc.signed_volume() < before - 1e-9 * before.abs();
        } else {
            acc.append_mesh(&c);
        }
        budget(&acc)?;
        bbs.push(bb);
    }
    Ok(if crossed { crate::seam_dissolve::dissolve_flush_seams(&acc) } else { acc })
}

/// The Array modifier with Blender's options (see [`ArrayOpts`]). Returns the mesh and the number
/// of copies made (caps not counted).
pub fn array(mesh: &PolyMesh, opts: &ArrayOpts, op_id: u32) -> Result<(PolyMesh, usize), String> {
    const MAX_TOTAL: usize = 256;
    let bb = mesh.aabb();
    if !bb.is_valid() {
        return Err("array: empty part".into());
    }
    let size = bb.size();
    let offset = opts.step + Vec3::new(opts.relative.x * size.x, opts.relative.y * size.y, opts.relative.z * size.z);
    let s = opts.scale;
    if !s.is_finite() || s.x.abs() < 1e-9 || s.y.abs() < 1e-9 || s.z.abs() < 1e-9 {
        return Err(format!("array: scale must be finite and non-zero per axis (got ({}, {}, {}))", s.x, s.y, s.z));
    }
    if !offset.is_finite() || !opts.rot_deg.is_finite() {
        return Err("array: step, relative and rot must be finite".into());
    }
    let r = Vec3::euler_xyz_deg_matrix(opts.rot_deg.x, opts.rot_deg.y, opts.rot_deg.z);
    let mut m = r;
    for row in &mut m {
        row[0] *= s.x;
        row[1] *= s.y;
        row[2] *= s.z;
    }
    let step_tf = Affine { m, t: offset };
    let count = match (opts.count, opts.fit_length, &opts.along) {
        (Some(n), None, _) => n,
        (None, Some(len), _) => fit_count(len, offset.len())?,
        (None, None, Some(path)) => {
            if path.len() < 2 {
                return Err("array: along= needs a path of at least 2 points".into());
            }
            // Copies whose extent fits on the path: the first copy spans its own size along the step.
            let axis_len = axis_extent(&bb, offset);
            fit_count((path_length(path) - axis_len).fmax(1e-9), offset.len()).map(|n| n.max(1))?
        }
        (Some(_), Some(_), _) => return Err("array: give either a count or fit=, not both".into()),
        (None, None, None) => return Err("array: missing count (or fit= / along=)".into()),
    };
    if count == 0 {
        return Err("array count must be >= 1".into());
    }
    if count > MAX_TOTAL {
        return Err(format!("array count {count} exceeds limit ({MAX_TOTAL})"));
    }
    let mut copies: Vec<PolyMesh> = Vec::with_capacity(count + 2);
    let mut cur = mesh.clone();
    for i in 0..count {
        if i > 0 {
            transform_mesh(&mut cur, &step_tf);
            if opts.uv_offset != (0.0, 0.0) {
                for f in &mut cur.faces {
                    for uv in &mut f.uvs {
                        uv[0] += opts.uv_offset.0 as f32;
                        uv[1] += opts.uv_offset.1 as f32;
                    }
                }
            }
        }
        copies.push(cur.clone());
    }
    if let Some(cap) = &opts.start_cap {
        let inv = step_tf.inverse().ok_or("array: the per-step transform cannot be inverted for start_cap")?;
        let mut c = cap.clone();
        transform_mesh(&mut c, &inv);
        copies.insert(0, c);
    }
    if let Some(cap) = &opts.end_cap {
        let mut c = cap.clone();
        for _ in 0..count {
            transform_mesh(&mut c, &step_tf);
        }
        copies.push(c);
    }
    let surface = mesh.surface;
    if !surface && copies.iter().any(|c| c.surface) {
        return Err("array: a cap is an open surface but the part is a solid; caps must be solids".into());
    }
    let first = usize::from(opts.start_cap.is_some());
    let first_last = opts.merge_first_last.then_some((first, first + count - 1));
    let mut out = combine(copies, opts.union, opts.merge, first_last, surface, opts.max_faces, op_id)?;
    if let Some(path) = &opts.along {
        if path.len() > 256 {
            return Err("array: along= path exceeds 256 points".into());
        }
        let ob = out.aabb();
        let span = axis_extent(&ob, offset);
        let trimmed = trim_path(path, span);
        let path_use = if trimmed.len() >= 2 && path_length(&trimmed) > 1e-9 { trimmed } else { path.clone() };
        out = crate::deform::deform_curve(&out, &path_use, dominant_axis(offset), op_id)?;
        if surface {
            crate::surface::mark_surface(&mut out);
        }
    }
    if surface {
        crate::surface::mark_surface(&mut out);
    } else {
        out.ensure_outward_winding();
    }
    let inv = MeshInvariants::compute(&out);
    if MeshInvariants::compute(mesh).is_valid() && !inv.is_valid() {
        return Err(format!(
            "array: the result is not a valid {} ({}); copies may touch without matching vertices (use union=true), overlap (avoid merge=), or close a ring whose last copy meets the first (merge_first_last=true)",
            kind_name(&out),
            describe_bad(&inv)
        ));
    }
    Ok((out, count))
}

fn dominant_axis(v: Vec3) -> char {
    let (ax, ay, az) = (v.x.abs(), v.y.abs(), v.z.abs());
    if ax >= ay && ax >= az {
        'x'
    } else if ay >= az {
        'y'
    } else {
        'z'
    }
}

fn axis_extent(bb: &Aabb, offset: Vec3) -> f64 {
    let s = bb.size();
    match dominant_axis(offset) {
        'x' => s.x,
        'y' => s.y,
        _ => s.z,
    }
}
