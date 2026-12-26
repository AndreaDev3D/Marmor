//! Face tools and topology modifiers (parity backlog G3, G4, G11):
//!
//! - [`poke`]: a vertex at the centre of each selected face, joined to its corners (Poke Faces).
//! - [`tris_to_quads`]: join pairs of triangles into quads (Triangles to Quads).
//! - [`beautify`]: flip the shared edge of triangle pairs to even out triangle shapes (Beautify).
//! - [`edge_split`]: split the mesh along sharp edges (Edge Split modifier); the result is an open
//!   surface made of the smooth patches.
//! - [`unsubdivide`]: the inverse of a quad subdivision (Decimate modifier, Un-Subdivide).

use crate::fmath::Fmath;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::{edge_key, Face, PolyMesh};
use smallvec::SmallVec;
use crate::hash::{HashMap, HashSet};

/// What a face tool changed (for the note line).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FaceToolReport {
    pub faces_before: usize,
    pub faces_after: usize,
    /// Faces poked, triangle pairs joined, edges flipped or split, or levels removed.
    pub changed: usize,
}

impl FaceToolReport {
    pub fn summary(&self, op: &str, what: &str) -> String {
        format!("{op}: {} {what}; faces {} -> {}", self.changed, self.faces_before, self.faces_after)
    }
}

fn check_result(op: &str, before: &PolyMesh, out: &PolyMesh, check_self_ix: bool) -> Result<(), String> {
    let was = MeshInvariants::compute(before).is_valid();
    let inv = MeshInvariants::compute(out);
    if was && !inv.is_valid() {
        return Err(format!(
            "{op}: the result would not be a valid {} (WT={}, NM={}, NMV={}, degenerate={})",
            if out.surface { "surface" } else { "solid" },
            inv.watertight,
            inv.non_manifold_edges,
            inv.non_manifold_verts,
            inv.degenerate_faces
        ));
    }
    if check_self_ix {
        use crate::boolean::{check_self_intersections, check_self_intersections_with_witness, OverlapCheck, SELF_INTERSECTION_BUDGET};
        if let (OverlapCheck::Overlap, w) = check_self_intersections_with_witness(out, SELF_INTERSECTION_BUDGET) {
            if !matches!(check_self_intersections(before, SELF_INTERSECTION_BUDGET), OverlapCheck::Overlap) {
                let at = w.map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default();
                return Err(format!("{op}: the result would pass through itself{at}"));
            }
        }
    }
    Ok(())
}

fn new_face_like(src: &Face, verts: SmallVec<[usize; 4]>, uvs: Vec<[f32; 2]>) -> Face {
    let mut f = src.clone();
    f.verts = verts;
    f.uvs = uvs;
    f
}

// ---------------------------------------------------------------------------------------------
// Poke
// ---------------------------------------------------------------------------------------------

/// `poke(faces, offset=0)`: each selected face gets a centre vertex (its centroid moved `offset`
/// along the face normal) and becomes a fan of triangles (Blender: Poke Faces, median centre).
pub fn poke(mesh: &PolyMesh, faces: &[usize], offset: f64, op_id: u32) -> Result<(PolyMesh, FaceToolReport), String> {
    if !offset.is_finite() {
        return Err("poke: offset must be finite".into());
    }
    if faces.is_empty() {
        return Err("poke: the selector matched no faces".into());
    }
    let sel: HashSet<usize> = faces.iter().copied().collect();
    let mut out = mesh.clone();
    out.faces.clear();
    for (fi, f) in mesh.faces.iter().enumerate() {
        if !sel.contains(&fi) {
            out.faces.push(f.clone());
            continue;
        }
        let n = f.verts.len();
        let c = mesh.face_centroid(fi) + mesh.face_normal(fi) * offset;
        let ci = out.add_vert(c);
        let has_uv = f.uvs.len() == n;
        let uc = if has_uv {
            let mut s = [0.0f32; 2];
            for uv in &f.uvs {
                s[0] += uv[0] / n as f32;
                s[1] += uv[1] / n as f32;
            }
            s
        } else {
            [0.0; 2]
        };
        for i in 0..n {
            let j = (i + 1) % n;
            let uvs = if has_uv { vec![f.uvs[i], f.uvs[j], uc] } else { Vec::new() };
            let mut nf = new_face_like(f, SmallVec::from_slice(&[f.verts[i], f.verts[j], ci]), uvs);
            nf.op_id = op_id;
            nf.lineage = out.alloc_lineage();
            out.faces.push(nf);
        }
    }
    check_result("poke", mesh, &out, offset != 0.0)?;
    let rep = FaceToolReport { faces_before: mesh.faces.len(), faces_after: out.faces.len(), changed: sel.len() };
    Ok((out, rep))
}

// ---------------------------------------------------------------------------------------------
// Triangles to quads
// ---------------------------------------------------------------------------------------------

fn corner_angle(a: Vec3, b: Vec3, c: Vec3) -> f64 {
    (a - b).normalized().dot((c - b).normalized()).clamp(-1.0, 1.0).facos().to_degrees()
}

/// The quad `[a, y, b, x]` from triangles `[a, b, x]` and `[b, a, y]` when it is strictly convex;
/// returns its largest corner deviation from 90 degrees.
fn quad_shape(m: &PolyMesh, q: [usize; 4], n: Vec3) -> Option<f64> {
    let p: Vec<Vec3> = q.iter().map(|&v| m.verts[v]).collect();
    let mut worst = 0.0f64;
    for i in 0..4 {
        let (a, b, c) = (p[(i + 3) % 4], p[i], p[(i + 1) % 4]);
        if (b - a).cross(c - b).dot(n) <= 1e-12 * (b - a).len() * (c - b).len() {
            return None;
        }
        worst = worst.fmax((corner_angle(a, b, c) - 90.0).abs());
    }
    Some(worst)
}

/// Blender's `quad_calc_error` for joining two triangles into the quad `v`: how far the two ways
/// of splitting it bend (normal difference), how far its corners are from right angles, and how
/// unequal its two splits' areas are (concavity). Lower is better.
fn quad_calc_error(v: [Vec3; 4]) -> f64 {
    use std::f64::consts::{FRAC_PI_2, TAU};
    let tri_n = |a: Vec3, b: Vec3, c: Vec3| (b - a).cross(c - a).normalized();
    let ang = |a: Vec3, b: Vec3| a.dot(b).clamp(-1.0, 1.0).facos();
    let bend = |n1: Vec3, n2: Vec3| if (n1 - n2).len_sq() <= 1e-14 { 0.0 } else { ang(n1, n2) };
    let angle_a = bend(tri_n(v[0], v[1], v[2]), tri_n(v[0], v[2], v[3]));
    let angle_b = bend(tri_n(v[1], v[2], v[3]), tri_n(v[3], v[0], v[1]));
    let mut error = (angle_a + angle_b) / TAU;
    let e: [Vec3; 4] = std::array::from_fn(|i| (v[i] - v[(i + 1) % 4]).normalized());
    error += (0..4).map(|i| (ang(e[i], e[(i + 1) % 4]) - FRAC_PI_2).abs()).sum::<f64>() / TAU;
    let area = |a: Vec3, b: Vec3, c: Vec3| 0.5 * (b - a).cross(c - a).len();
    let area_a = area(v[0], v[1], v[2]) + area(v[0], v[2], v[3]);
    let area_b = area(v[1], v[2], v[3]) + area(v[3], v[0], v[1]);
    let (lo, hi) = (area_a.fmin(area_b), area_a.fmax(area_b));
    error + if hi > 0.0 { 1.0 - lo / hi } else { 1.0 }
}

/// Triangle pairs sharing a manifold edge: (edge, tri0, tri1, a, b, x, y) with tri0 = [a,b,x],
/// tri1 = [b,a,y].
fn tri_pairs(m: &PolyMesh, only: Option<&HashSet<usize>>) -> Vec<(usize, usize, usize, usize, usize, usize)> {
    let adj = m.build_adjacency();
    let mut out = Vec::new();
    let mut keys: Vec<(usize, usize)> = adj.edge_faces.keys().copied().collect();
    keys.sort_unstable();
    for e in keys {
        let fs = &adj.edge_faces[&e];
        if fs.len() != 2 {
            continue;
        }
        let (f0, f1) = (fs[0], fs[1]);
        if m.faces[f0].verts.len() != 3 || m.faces[f1].verts.len() != 3 {
            continue;
        }
        if let Some(s) = only {
            if !s.contains(&f0) || !s.contains(&f1) {
                continue;
            }
        }
        // Orient: f0 runs a -> b.
        let t0 = &m.faces[f0].verts;
        let Some(k) = (0..3).find(|&k| edge_key(t0[k], t0[(k + 1) % 3]) == e) else { continue };
        let (a, b, x) = (t0[k], t0[(k + 1) % 3], t0[(k + 2) % 3]);
        let t1 = &m.faces[f1].verts;
        let Some(y) = t1.iter().copied().find(|&v| v != a && v != b) else { continue };
        out.push((f0, f1, a, b, x, y));
    }
    out
}

/// `tris_to_quads(angle=40, shape=40)`: join neighbouring triangles into quads where the angle
/// between their normals is at most `angle` and the quad's corners stay within `shape` degrees of
/// a right angle; the best pairs go first, ranked by Blender's join error (how much the quad
/// bends, how far its corners are from right angles, how unequal its two splits are), as Blender's
/// Triangles to Quads. Only triangles with the same material are joined. The vertices do not move.
pub fn tris_to_quads(mesh: &PolyMesh, angle_deg: f64, shape_deg: f64, only: Option<&[usize]>) -> Result<(PolyMesh, FaceToolReport), String> {
    for (v, what) in [(angle_deg, "angle"), (shape_deg, "shape")] {
        if !v.is_finite() || !(0.0..=180.0).contains(&v) {
            return Err(format!("tris_to_quads: {what} must be 0..180 degrees (got {v})"));
        }
    }
    let sel: Option<HashSet<usize>> = only.map(|s| s.iter().copied().collect());
    let mut cands: Vec<(f64, usize, usize, [usize; 4], bool)> = Vec::new();
    for (f0, f1, a, b, x, y) in tri_pairs(mesh, sel.as_ref()) {
        if mesh.faces[f0].mat_id != mesh.faces[f1].mat_id {
            continue;
        }
        let (n0, n1) = (mesh.face_normal(f0), mesh.face_normal(f1));
        let fa = n0.dot(n1).clamp(-1.0, 1.0).facos().to_degrees();
        if fa > angle_deg + 1e-9 {
            continue;
        }
        let q = [a, y, b, x];
        let Some(shape) = quad_shape(mesh, q, (n0 + n1).normalized()) else { continue };
        if shape > shape_deg + 1e-9 {
            continue;
        }
        let score = quad_calc_error(q.map(|v| mesh.verts[v]));
        cands.push((score, f0, f1, q, fa > 1e-6));
    }
    cands.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
    let mut used = vec![false; mesh.faces.len()];
    let mut quads: Vec<(usize, [usize; 4])> = Vec::new();
    let mut bent = false;
    for (_, f0, f1, q, b) in cands {
        if used[f0] || used[f1] {
            continue;
        }
        used[f0] = true;
        used[f1] = true;
        quads.push((f0, q));
        bent |= b;
    }
    let mut out = mesh.clone();
    out.faces.clear();
    for (fi, f) in mesh.faces.iter().enumerate() {
        if !used[fi] {
            out.faces.push(f.clone());
        }
    }
    for (f0, q) in &quads {
        let mut nf = new_face_like(&mesh.faces[*f0], SmallVec::from_slice(q), Vec::new());
        nf.lineage = out.alloc_lineage();
        out.faces.push(nf);
    }
    // A bent quad may be split along its other diagonal downstream: make sure that cannot pass
    // through the part (a coarse hull's quads can).
    check_result("tris_to_quads", mesh, &out, bent)?;
    let rep = FaceToolReport { faces_before: mesh.faces.len(), faces_after: out.faces.len(), changed: quads.len() };
    Ok((out, rep))
}

// ---------------------------------------------------------------------------------------------
// Beautify
// ---------------------------------------------------------------------------------------------

fn min_angle(p: [Vec3; 3]) -> f64 {
    (0..3).map(|i| corner_angle(p[(i + 2) % 3], p[i], p[(i + 1) % 3])).fold(180.0, f64::fmin)
}

/// `beautify(angle=180)`: flip the shared edge of a triangle pair when the two new triangles have
/// a larger smallest angle (a Delaunay flip), repeating until nothing improves (Blender: Beautify
/// Faces). Only pairs whose normals differ by at most `angle` degrees and whose quad is convex
/// are flipped; with a non-flat pair the surface changes, so a flip that would make the part pass
/// through itself is refused.
pub fn beautify(mesh: &PolyMesh, angle_deg: f64, only: Option<&[usize]>) -> Result<(PolyMesh, FaceToolReport), String> {
    if !angle_deg.is_finite() || !(0.0..=180.0).contains(&angle_deg) {
        return Err(format!("beautify: angle must be 0..180 degrees (got {angle_deg})"));
    }
    let mut out = mesh.clone();
    let sel: Option<HashSet<usize>> = only.map(|s| s.iter().copied().collect());
    let mut flips = 0usize;
    for _pass in 0..64 {
        let mut edges: HashSet<(usize, usize)> = HashSet::default();
        for f in &out.faces {
            let n = f.verts.len();
            for i in 0..n {
                edges.insert(edge_key(f.verts[i], f.verts[(i + 1) % n]));
            }
        }
        let mut touched = vec![false; out.faces.len()];
        let mut changed = 0usize;
        for (f0, f1, a, b, x, y) in tri_pairs(&out, sel.as_ref()) {
            if touched[f0] || touched[f1] || edges.contains(&edge_key(x, y)) {
                continue;
            }
            if out.faces[f0].mat_id != out.faces[f1].mat_id {
                continue;
            }
            let (n0, n1) = (out.face_normal(f0), out.face_normal(f1));
            if n0.dot(n1).clamp(-1.0, 1.0).facos().to_degrees() > angle_deg + 1e-9 {
                continue;
            }
            if quad_shape(&out, [a, y, b, x], (n0 + n1).normalized()).is_none() {
                continue;
            }
            let p = |v: usize| out.verts[v];
            let old = min_angle([p(a), p(b), p(x)]).fmin(min_angle([p(b), p(a), p(y)]));
            let new = min_angle([p(x), p(a), p(y)]).fmin(min_angle([p(y), p(b), p(x)]));
            if new <= old + 1e-6 {
                continue;
            }
            // New triangles [x, a, y] and [y, b, x] keep the winding of [a, y, b, x].
            out.faces[f0].verts = SmallVec::from_slice(&[x, a, y]);
            out.faces[f1].verts = SmallVec::from_slice(&[y, b, x]);
            out.faces[f0].uvs.clear();
            out.faces[f1].uvs.clear();
            edges.remove(&edge_key(a, b));
            edges.insert(edge_key(x, y));
            touched[f0] = true;
            touched[f1] = true;
            changed += 1;
        }
        flips += changed;
        if changed == 0 {
            break;
        }
    }
    check_result("beautify", mesh, &out, angle_deg > 1e-6)?;
    let rep = FaceToolReport { faces_before: mesh.faces.len(), faces_after: out.faces.len(), changed: flips };
    Ok((out, rep))
}

// ---------------------------------------------------------------------------------------------
// Edge split
// ---------------------------------------------------------------------------------------------

/// `edge_split(angle=30, edges=)`: split the mesh along every edge sharper than `angle` degrees
/// (and along the given edges): each vertex is duplicated once per smooth fan of faces around it,
/// so the patches between sharp edges come apart (Blender: Edge Split modifier). The shape does not
/// change; the result is an open surface whose open edges are the split edges.
pub fn edge_split(mesh: &PolyMesh, angle_deg: Option<f64>, extra: &[(usize, usize)]) -> Result<(PolyMesh, FaceToolReport), String> {
    if let Some(a) = angle_deg {
        if !a.is_finite() || !(0.0..=180.0).contains(&a) {
            return Err(format!("edge_split: angle must be 0..180 degrees (got {a})"));
        }
    }
    let adj = mesh.build_adjacency();
    let marked: HashSet<(usize, usize)> = extra.iter().map(|&(a, b)| edge_key(a, b)).collect();
    // Union-find over face corners: corners at the same vertex join across smooth manifold edges.
    let mut corner_base = Vec::with_capacity(mesh.faces.len() + 1);
    let mut total = 0usize;
    for f in &mesh.faces {
        corner_base.push(total);
        total += f.verts.len();
    }
    let mut parent: Vec<usize> = (0..total).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let corner_of = |fi: usize, v: usize| -> Option<usize> { mesh.faces[fi].verts.iter().position(|&w| w == v).map(|k| corner_base[fi] + k) };
    let mut split_edges = 0usize;
    let mut keys: Vec<(usize, usize)> = adj.edge_faces.keys().copied().collect();
    keys.sort_unstable();
    for e in keys {
        let fs = &adj.edge_faces[&e];
        if fs.len() != 2 {
            continue;
        }
        let (f0, f1) = (fs[0], fs[1]);
        let sharp = marked.contains(&e)
            || angle_deg.is_some_and(|a| mesh.face_normal(f0).dot(mesh.face_normal(f1)).clamp(-1.0, 1.0).facos().to_degrees() > a + 1e-9);
        if sharp {
            split_edges += 1;
            continue;
        }
        for v in [e.0, e.1] {
            if let (Some(c0), Some(c1)) = (corner_of(f0, v), corner_of(f1, v)) {
                let (r0, r1) = (find(&mut parent, c0), find(&mut parent, c1));
                if r0 != r1 {
                    parent[r1] = r0;
                }
            }
        }
    }
    let mut out = mesh.clone();
    out.verts.clear();
    let mut new_index: HashMap<usize, usize> = HashMap::default();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for (k, &v) in f.verts.iter().enumerate() {
            let root = find(&mut parent, corner_base[fi] + k);
            let ni = *new_index.entry(root).or_insert_with(|| {
                out.verts.push(mesh.verts[v]);
                out.verts.len() - 1
            });
            out.faces[fi].verts[k] = ni;
        }
    }
    let rep = FaceToolReport { faces_before: mesh.faces.len(), faces_after: out.faces.len(), changed: split_edges };
    if split_edges == 0 {
        return Ok((mesh.clone(), rep));
    }
    crate::surface::mark_surface(&mut out);
    let inv = MeshInvariants::compute(&out);
    if !inv.is_valid_surface() {
        return Err(format!("edge_split: the split mesh is not a valid surface (NM={}, CW={})", inv.non_manifold_edges, inv.consistent_winding));
    }
    Ok((out, rep))
}

// ---------------------------------------------------------------------------------------------
// Un-subdivide
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lab {
    Unset,
    K,
    M,
    C,
}

/// Label every vertex K (kept corner), M (edge midpoint) or C (face centre) so that every quad
/// reads K, M, C, M around and every triangle is a corner (K, M, M) or centre (M, M, M) triangle of
/// a 4-split; `None` if the mesh does not have that pattern. `ef`: faces per edge.
fn label_grid(m: &PolyMesh, vf: &[Vec<usize>], ef: &HashMap<(usize, usize), SmallVec<[usize; 2]>>, seed: usize, seed_lab: Lab) -> Option<Vec<Lab>> {
    let mut lab = vec![Lab::Unset; m.verts.len()];
    let mut face_done = vec![false; m.faces.len()];
    let mut queue: Vec<usize> = Vec::new();
    lab[seed] = seed_lab;
    queue.push(seed);
    let set = |lab: &mut Vec<Lab>, v: usize, l: Lab, q: &mut Vec<usize>| -> bool {
        match lab[v] {
            Lab::Unset => {
                lab[v] = l;
                if l != Lab::M {
                    q.push(v);
                }
                true
            }
            x => x == l,
        }
    };
    while let Some(v) = queue.pop() {
        for &fi in &vf[v] {
            if face_done[fi] {
                continue;
            }
            let q = &m.faces[fi].verts;
            let k = q.iter().position(|&w| w == v)?;
            let me = lab[v];
            if q.len() == 3 {
                // Corner triangle (v, a, b): a and b are midpoints; across (a, b) lies the centre
                // triangle (a, b, c), and across its other edges lie corner triangles whose third
                // vertex is a kept corner.
                if me != Lab::K {
                    return None;
                }
                let (a, b) = (q[(k + 1) % 3], q[(k + 2) % 3]);
                if !set(&mut lab, a, Lab::M, &mut queue) || !set(&mut lab, b, Lab::M, &mut queue) {
                    return None;
                }
                face_done[fi] = true;
                let across = |f: usize, x: usize, y: usize| -> Option<usize> {
                    let fs = ef.get(&edge_key(x, y))?;
                    if fs.len() != 2 {
                        return None;
                    }
                    let g = if fs[0] == f { fs[1] } else { fs[0] };
                    (m.faces[g].verts.len() == 3).then_some(g)
                };
                let third = |g: usize, x: usize, y: usize| m.faces[g].verts.iter().copied().find(|&w| w != x && w != y);
                let ct = across(fi, a, b)?;
                let c = third(ct, a, b)?;
                if !set(&mut lab, c, Lab::M, &mut queue) {
                    return None;
                }
                for (x, y) in [(b, c), (c, a)] {
                    let g = across(ct, x, y)?;
                    if !set(&mut lab, third(g, x, y)?, Lab::K, &mut queue) {
                        return None;
                    }
                }
                continue;
            }
            let opp = if me == Lab::K { Lab::C } else { Lab::K };
            if !set(&mut lab, q[(k + 2) % 4], opp, &mut queue)
                || !set(&mut lab, q[(k + 1) % 4], Lab::M, &mut queue)
                || !set(&mut lab, q[(k + 3) % 4], Lab::M, &mut queue)
            {
                return None;
            }
            face_done[fi] = true;
        }
    }
    Some(lab)
}

/// One level of un-subdivision; `None` if the pattern is not found.
fn unsubdivide_once(m: &PolyMesh) -> Option<PolyMesh> {
    if m.faces.is_empty() || m.faces.iter().any(|f| f.verts.len() != 4 && f.verts.len() != 3) {
        return None;
    }
    let nv = m.verts.len();
    let mut vf: Vec<Vec<usize>> = vec![Vec::new(); nv];
    for (fi, f) in m.faces.iter().enumerate() {
        for &v in &f.verts {
            vf[v].push(fi);
        }
    }
    let adj = m.build_adjacency();
    let mut on_boundary = vec![false; nv];
    for (&(a, b), fs) in &adj.edge_faces {
        if fs.len() == 1 {
            on_boundary[a] = true;
            on_boundary[b] = true;
        }
    }
    // Label each connected component, choosing the labelling with the fewest irregular centres.
    let mut lab = vec![Lab::Unset; nv];
    for start_face in 0..m.faces.len() {
        let s = m.faces[start_face].verts[0];
        if lab[s] != Lab::Unset {
            continue;
        }
        let nb = m.faces[start_face].verts[1];
        let mut best: Option<(usize, Vec<Lab>)> = None;
        let third = m.faces[start_face].verts[2];
        for (seed, l) in [(s, Lab::K), (s, Lab::C), (nb, Lab::K), (nb, Lab::C), (third, Lab::K)] {
            let Some(cand) = label_grid(m, &vf, &adj.edge_faces, seed, l) else { continue };
            // Every face of the component must be labelled and centres must be interior.
            let comp_ok = cand.iter().enumerate().all(|(v, &x)| x != Lab::C || (!on_boundary[v] && vf[v].len() >= 3));
            if !comp_ok {
                continue;
            }
            let irregular = cand.iter().enumerate().filter(|&(v, &x)| x == Lab::C && vf[v].len() != 4).count();
            if best.as_ref().is_none_or(|(b, _)| irregular < *b) {
                best = Some((irregular, cand));
            }
        }
        // A centre triangle cannot seed its component (it has no kept corner): try another face.
        let Some((_, cand)) = best else {
            if m.faces[start_face].verts.len() == 3 {
                continue;
            }
            return None;
        };
        for (v, x) in cand.into_iter().enumerate() {
            if x != Lab::Unset {
                lab[v] = x;
            }
        }
    }
    if m.faces.iter().any(|f| f.verts.iter().any(|&v| lab[v] == Lab::Unset)) {
        return None;
    }
    // Every triangle is a corner or a centre triangle of a 4-split.
    let mut used = 0usize;
    for f in &m.faces {
        if f.verts.len() == 3 {
            let ks = f.verts.iter().filter(|&&v| lab[v] == Lab::K).count();
            if ks > 1 || f.verts.iter().any(|&v| lab[v] == Lab::C) {
                return None;
            }
        }
    }
    let mut out = m.clone();
    out.faces.clear();
    for c in 0..nv {
        if lab[c] != Lab::C {
            continue;
        }
        // Quads around c, each rotated to [c, a, k, b]; chain them by b -> next a.
        let mut quads: Vec<(usize, usize, usize, usize)> = Vec::new();
        for &fi in &vf[c] {
            let q = &m.faces[fi].verts;
            let k = q.iter().position(|&w| w == c)?;
            quads.push((fi, q[(k + 1) % 4], q[(k + 2) % 4], q[(k + 3) % 4]));
        }
        let mut ring: SmallVec<[usize; 4]> = SmallVec::new();
        let mut cur = 0usize;
        for _ in 0..quads.len() {
            let (_, _, kk, b) = quads[cur];
            ring.push(kk);
            cur = quads.iter().position(|&(_, a, _, _)| a == b)?;
        }
        if cur != 0 || ring.len() != quads.len() {
            return None;
        }
        let src = &m.faces[quads[0].0];
        let mut nf = src.clone();
        nf.verts = ring;
        nf.uvs.clear();
        nf.lineage = out.alloc_lineage();
        out.faces.push(nf);
        used += quads.len();
    }
    // Each centre triangle (a, b, c) with the corner triangles across its edges becomes the coarse
    // triangle of their kept corners.
    for (fi, f) in m.faces.iter().enumerate() {
        if f.verts.len() != 3 || f.verts.iter().any(|&v| lab[v] != Lab::M) {
            continue;
        }
        let mut ring: SmallVec<[usize; 4]> = SmallVec::new();
        for k in 0..3 {
            let (x, y) = (f.verts[(k + 2) % 3], f.verts[k]);
            let fs = adj.edge_faces.get(&edge_key(x, y))?;
            let g = *fs.iter().find(|&&g| g != fi)?;
            let kv = m.faces[g].verts.iter().copied().find(|&w| w != x && w != y)?;
            if m.faces[g].verts.len() != 3 || lab[kv] != Lab::K {
                return None;
            }
            ring.push(kv);
        }
        let mut nf = f.clone();
        nf.verts = ring;
        nf.uvs.clear();
        nf.lineage = out.alloc_lineage();
        out.faces.push(nf);
        used += 4;
    }
    if used != m.faces.len() {
        return None;
    }
    out.compact_unused_verts();
    Some(out)
}

/// `decimate(mode="unsubdivide", iterations=1)`: undo quad subdivision levels (Blender: Decimate
/// modifier, Un-Subdivide). Each level keeps every other vertex of the quad grid: the face-centre
/// vertices and edge midpoints go, the four quads around each centre become one face (an n-gon
/// where the centre had n quads), and each triangle 4-split (three corner triangles around a centre
/// triangle, as `subdivide` makes) becomes one triangle. Vertices do not move. Needs a quad/triangle
/// mesh with that pattern (from `subdivide` or `subsurf`); stops early when a level does not have it.
pub fn unsubdivide(mesh: &PolyMesh, iterations: usize) -> Result<(PolyMesh, FaceToolReport), String> {
    if iterations == 0 || iterations > 16 {
        return Err(format!("decimate: iterations must be 1..=16 (got {iterations})"));
    }
    let mut cur = mesh.clone();
    let mut done = 0usize;
    for _ in 0..iterations {
        match unsubdivide_once(&cur) {
            Some(next) => {
                check_result("decimate", &cur, &next, false)?;
                cur = next;
                done += 1;
            }
            None => break,
        }
    }
    if done == 0 {
        return Err(
            "decimate: un-subdivide needs an all-quad mesh made by subdividing (every quad a corner, two edge midpoints and a face centre); this mesh does not have that pattern"
                .into(),
        );
    }
    let rep = FaceToolReport { faces_before: mesh.faces.len(), faces_after: cur.faces.len(), changed: done };
    Ok((cur, rep))
}
