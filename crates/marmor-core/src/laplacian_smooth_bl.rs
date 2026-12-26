//! Blender's Smooth Laplacian modifier, ported from MOD_laplaciansmooth.cc: cotangent weights
//! (normalised per vertex, or divided by the ring area), a scale-dependent umbrella operator on
//! open boundaries, the weights built once from the input shape, one implicit solve per repeat,
//! Blender's X / Y / Z switches, and volume preservation about the input centroid. Also the
//! edit-mode operator (Vertex > Smooth Laplacian, bmo_smooth_laplacian.cc), which differs: see
//! [`laplacian_smooth_blender_edit`].

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::hash::HashMap;

/// Options of [`laplacian_smooth_blender`] (Blender's names and defaults in brackets).
#[derive(Debug, Clone)]
pub struct BlenderLaplacianOpts {
    /// Lambda Factor (0.01).
    pub lambda: f64,
    /// Lambda Border (0.01).
    pub lambda_border: f64,
    /// Repeat (1).
    pub iterations: usize,
    /// Preserve Volume (on).
    pub preserve_volume: bool,
    /// Normalized (on): cotangent weights divided by their sum instead of by the ring area.
    pub normalized: bool,
    /// X / Y / Z (all on).
    pub axes: [bool; 3],
    /// Per-vertex weight (Blender's vertex group), `None` = 1 everywhere.
    pub weights: Option<Vec<f64>>,
}

impl Default for BlenderLaplacianOpts {
    fn default() -> Self {
        Self { lambda: 0.01, lambda_border: 0.01, iterations: 1, preserve_volume: true, normalized: true, axes: [true; 3], weights: None }
    }
}

const MIN_AREA: f64 = 0.00001;

fn cot_weight(v1: Vec3, v2: Vec3, v3: Vec3) -> f64 {
    let a = v2 - v1;
    let b = v3 - v1;
    let c = a.cross(b).len();
    if c > f32::EPSILON as f64 { a.dot(b) / c } else { 0.0 }
}

fn fan_volume(center: Vec3, mesh: &PolyMesh, pos: &[Vec3]) -> f64 {
    let mut vol = 0.0;
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 2..n {
            let (a, b, c) = (pos[f.verts[0]] - center, pos[f.verts[k - 1]] - center, pos[f.verts[k]] - center);
            vol += a.dot(b.cross(c)) / 6.0;
        }
    }
    vol.abs()
}

/// Solve `A x = b` for the three columns of `b` by Gauss-Seidel (`A` is diagonally dominant for
/// sensible weights); `None` when it does not converge.
fn solve(rows: &[Vec<(usize, f64)>], diag: &[f64], b: &[Vec3], x0: &[Vec3]) -> Option<Vec<Vec3>> {
    let n = rows.len();
    let mut x = x0.to_vec();
    let scale = b.iter().fold(1e-12f64, |m, p| m.fmax(p.x.abs()).fmax(p.y.abs()).fmax(p.z.abs()));
    for _ in 0..20_000 {
        let mut change = 0.0f64;
        for i in 0..n {
            let mut s = b[i];
            for &(j, a) in &rows[i] {
                s = s - x[j] * a;
            }
            let v = s / diag[i];
            change = change.fmax((v - x[i]).len());
            x[i] = v;
        }
        if !change.is_finite() {
            return None;
        }
        if change <= 1e-14 * scale {
            return Some(x);
        }
    }
    None
}

/// Blender's Smooth Laplacian on `mesh` (see [`BlenderLaplacianOpts`]). Returns the moved
/// positions (one per vertex of `mesh`).
pub fn laplacian_smooth_blender(mesh: &PolyMesh, o: &BlenderLaplacianOpts) -> Result<Vec<Vec3>, String> {
    let nv = mesh.verts.len();
    if !(o.lambda.is_finite() && o.lambda_border.is_finite()) {
        return Err("laplacian_smooth: lambda and lambda_border must be finite".into());
    }
    if !o.axes.iter().any(|&a| a) {
        return Err("laplacian_smooth: axes switches all off, so nothing would move".into());
    }
    let mut pos = mesh.verts.clone();
    if o.iterations == 0 || nv == 0 {
        return Ok(pos);
    }
    // Unique edges in first-seen order.
    let mut edge_ix: HashMap<(usize, usize), usize> = HashMap::default();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 0..n {
            let (a, b) = (f.verts[k], f.verts[(k + 1) % n]);
            let key = (a.min(b), a.max(b));
            edge_ix.entry(key).or_insert_with(|| {
                edges.push(key);
                edges.len() - 1
            });
        }
    }
    // init_laplacian_matrix
    let mut eweights = vec![0.0f64; edges.len()];
    let mut ne_ed = vec![0usize; nv];
    let mut ne_fa = vec![0usize; nv];
    let mut zerola = vec![false; nv];
    let mut ring_areas = vec![0.0f64; nv];
    let mut vlengths = vec![0.0f64; nv];
    let mut vweights = vec![0.0f64; nv];
    for (i, &(a, b)) in edges.iter().enumerate() {
        ne_ed[a] += 1;
        ne_ed[b] += 1;
        let mut w = (pos[a] - pos[b]).len();
        if w < MIN_AREA {
            zerola[a] = true;
            zerola[b] = true;
        } else {
            w = 1.0 / w;
        }
        eweights[i] = w;
    }
    // Per corner (face, k): (prev, curr, next) and its three cotangent weights.
    let mut corners: Vec<(usize, usize, usize, [f64; 3])> = Vec::new();
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 0..n {
            // Blender starts with curr = last corner, next = first.
            let curr = f.verts[(k + n - 1) % n];
            let next = f.verts[k];
            let prev = f.verts[(k + n - 2) % n];
            let (vp, vc, vn) = (pos[prev], pos[curr], pos[next]);
            ne_fa[curr] += 1;
            let area = 0.5 * (vp - vc).cross(vn - vc).len();
            if area < MIN_AREA {
                zerola[curr] = true;
            }
            ring_areas[prev] += area;
            ring_areas[curr] += area;
            ring_areas[next] += area;
            let w1 = cot_weight(vc, vn, vp) / 2.0;
            let w2 = cot_weight(vn, vp, vc) / 2.0;
            let w3 = cot_weight(vp, vc, vn) / 2.0;
            vweights[curr] += w2 + w3;
            vweights[next] += w1 + w3;
            vweights[prev] += w1 + w2;
            corners.push((prev, curr, next, [w1, w2, w3]));
        }
    }
    let boundary = |i: usize| ne_ed[i] != ne_fa[i];
    for (i, &(a, b)) in edges.iter().enumerate() {
        if boundary(a) && boundary(b) {
            vlengths[a] += eweights[i];
            vlengths[b] += eweights[i];
        }
    }
    // Diagonal and per-vertex scales (iteration 0 of laplaciansmoothModifier_do).
    let mut diag = vec![0.0f64; nv];
    let (lam, lamb) = (o.lambda.abs(), o.lambda_border.abs());
    for i in 0..nv {
        let wpaint = o.weights.as_ref().map_or(1.0, |w| w[i]);
        if zerola[i] {
            diag[i] = 1.0;
            continue;
        }
        if o.normalized {
            let w = vweights[i];
            vweights[i] = if w == 0.0 { 0.0 } else { -lam * wpaint / w };
            let w = vlengths[i];
            vlengths[i] = if w == 0.0 { 0.0 } else { -lamb * wpaint * 2.0 / w };
            diag[i] = if boundary(i) { 1.0 + lamb * wpaint * 2.0 } else { 1.0 + lam * wpaint };
        } else {
            let w = vweights[i] * ring_areas[i];
            vweights[i] = if w == 0.0 { 0.0 } else { -lam * wpaint / (4.0 * w) };
            let w = vlengths[i];
            vlengths[i] = if w == 0.0 { 0.0 } else { -lamb * wpaint * 2.0 / w };
            diag[i] = if boundary(i) { 1.0 + lamb * wpaint * 2.0 } else { 1.0 + lam * wpaint / (4.0 * ring_areas[i]) };
        }
    }
    // fill_laplacian_matrix (off-diagonal entries, summed per (row, col)).
    let mut off: Vec<HashMap<usize, f64>> = vec![HashMap::default(); nv];
    let mut add = |r: usize, c: usize, v: f64| {
        if r == c {
            return; // never happens for a valid face; keeps the diagonal separate
        }
        *off[r].entry(c).or_insert(0.0) += v;
    };
    for &(prev, curr, next, w) in &corners {
        if !boundary(curr) && !zerola[curr] {
            add(curr, next, w[2] * vweights[curr]);
            add(curr, prev, w[1] * vweights[curr]);
        }
        if !boundary(next) && !zerola[next] {
            add(next, curr, w[2] * vweights[next]);
            add(next, prev, w[0] * vweights[next]);
        }
        if !boundary(prev) && !zerola[prev] {
            add(prev, curr, w[1] * vweights[prev]);
            add(prev, next, w[0] * vweights[prev]);
        }
    }
    for (i, &(a, b)) in edges.iter().enumerate() {
        if boundary(a) && boundary(b) && !zerola[a] && !zerola[b] {
            add(a, b, eweights[i] * vlengths[a]);
            add(b, a, eweights[i] * vlengths[b]);
        }
    }
    let rows: Vec<Vec<(usize, f64)>> = off
        .into_iter()
        .map(|m| {
            let mut r: Vec<(usize, f64)> = m.into_iter().collect();
            r.sort_by_key(|e| e.0);
            r
        })
        .collect();
    let centroid = pos.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / nv as f64);
    for _ in 0..o.iterations {
        let sol = solve(&rows, &diag, &pos, &pos).ok_or("laplacian_smooth: the smoothing system did not converge (degenerate faces?)")?;
        let vini = if o.preserve_volume { fan_volume(centroid, mesh, &pos) } else { 0.0 };
        for i in 0..nv {
            if zerola[i] {
                continue;
            }
            let l = if boundary(i) { if o.lambda_border >= 0.0 { 1.0 } else { -1.0 } } else if o.lambda >= 0.0 { 1.0 } else { -1.0 };
            let d = (sol[i] - pos[i]) * l;
            pos[i] = Vec3::new(
                pos[i].x + if o.axes[0] { d.x } else { 0.0 },
                pos[i].y + if o.axes[1] { d.y } else { 0.0 },
                pos[i].z + if o.axes[2] { d.z } else { 0.0 },
            );
        }
        if o.preserve_volume {
            let vend = fan_volume(centroid, mesh, &pos);
            if vend != 0.0 {
                let beta = (vini / vend).fpowf(1.0 / 3.0);
                for p in pos.iter_mut() {
                    let q = centroid + (*p - centroid) * beta;
                    *p = Vec3::new(
                        if o.axes[0] { q.x } else { p.x },
                        if o.axes[1] { q.y } else { p.y },
                        if o.axes[2] { q.z } else { p.z },
                    );
                }
            }
        }
    }
    Ok(pos)
}

/// `BM_mesh_calc_volume(bm, false)`: tetrahedra from the origin over each face's tessellation
/// (made on the stored, original face normals).
fn tess_volume(mesh: &PolyMesh, pos: &[Vec3], normals: &[Vec3]) -> f64 {
    let mut vol = 0.0;
    for (f, &nrm) in mesh.faces.iter().zip(normals) {
        let pts: Vec<Vec3> = f.verts.iter().map(|&v| pos[v]).collect();
        for [a, b, c] in crate::tri_methods::tessellate_face(nrm, &pts) {
            vol += pts[a].dot(pts[b].cross(pts[c])) / 6.0;
        }
    }
    vol.abs()
}

/// Least squares `min |M x - b|` by conjugate gradients on the normal equations, where row `i` of
/// `M` is `diag[i]` at `i` plus `rows[i]` for a selected vertex, and only `rows[i]` for an
/// unselected one (whose unknown is fixed at 0, as Blender's locked solver variables).
fn solve_least_squares(rows: &[Vec<(usize, f64)>], diag: &[f64], b: &[Vec3], selected: &dyn Fn(usize) -> bool) -> Option<Vec<Vec3>> {
    let n = rows.len();
    let mul = |x: &[f64]| -> Vec<f64> {
        (0..n).map(|i| rows[i].iter().fold(if selected(i) { x[i] * diag[i] } else { 0.0 }, |s, &(j, a)| s + x[j] * a)).collect()
    };
    let mul_t = |y: &[f64]| -> Vec<f64> {
        let mut out = vec![0.0; n];
        for i in 0..n {
            if selected(i) {
                out[i] += y[i] * diag[i];
            }
            for &(j, a) in &rows[i] {
                out[j] += y[i] * a;
            }
        }
        for (i, o) in out.iter_mut().enumerate() {
            if !selected(i) {
                *o = 0.0;
            }
        }
        out
    };
    let dot = |a: &[f64], c: &[f64]| -> f64 { a.iter().zip(c).map(|(p, q)| p * q).sum() };
    let mut cols: Vec<Vec<f64>> = Vec::with_capacity(3);
    for k in 0..3 {
        let bk: Vec<f64> = b.iter().map(|p| [p.x, p.y, p.z][k]).collect();
        let mut x = bk.clone();
        let rhs = mul_t(&bk);
        let ax = mul_t(&mul(&x));
        let mut r: Vec<f64> = rhs.iter().zip(&ax).map(|(p, q)| p - q).collect();
        let mut p = r.clone();
        let mut rr = dot(&r, &r);
        let tol = dot(&rhs, &rhs).fmax(1e-300) * 1e-28;
        let mut done = false;
        for _ in 0..(20 * n + 1000) {
            if rr <= tol {
                done = true;
                break;
            }
            let ap = mul_t(&mul(&p));
            let pap = dot(&p, &ap);
            if pap <= 0.0 {
                done = true;
                break;
            }
            let alpha = rr / pap;
            for ((xi, ri), (pi, api)) in x.iter_mut().zip(r.iter_mut()).zip(p.iter().zip(&ap)) {
                *xi += alpha * pi;
                *ri -= alpha * api;
            }
            let rr2 = dot(&r, &r);
            if !rr2.is_finite() {
                return None;
            }
            let beta = rr2 / rr;
            for (pi, ri) in p.iter_mut().zip(&r) {
                *pi = ri + beta * *pi;
            }
            rr = rr2;
        }
        if !done {
            return None;
        }
        cols.push(x);
    }
    Some((0..n).map(|i| Vec3::new(cols[0][i], cols[1][i], cols[2][i])).collect())
}

/// Blender's edit-mode Smooth Laplacian (Vertex > Smooth Laplacian), ported from
/// bmo_smooth_laplacian.cc as `edbm_do_smooth_laplacian_vertex_exec` calls it: the operator runs
/// once per repeat, so the weights are rebuilt from the current shape each time; only the selected
/// vertices move; a vertex on an open edge or next to an unselected face is a border vertex, which
/// is only scaled by `1 / (1 + 2 lambda_border)` (Blender adds the border umbrella for unselected
/// open edges only); a step that stretches an edge past 1.8x or below 0.15x leaves its vertices
/// where they were; Preserve Volume scales the selection about the origin. `sel` = the selected
/// vertices (`None` = all). Returns the moved positions.
pub fn laplacian_smooth_blender_edit(mesh: &PolyMesh, o: &BlenderLaplacianOpts, sel: Option<&[bool]>) -> Result<Vec<Vec3>, String> {
    let nv = mesh.verts.len();
    if !(o.lambda.is_finite() && o.lambda_border.is_finite()) {
        return Err("laplacian_smooth: lambda and lambda_border must be finite".into());
    }
    if !o.axes.iter().any(|&a| a) {
        return Err("laplacian_smooth: axes switches all off, so nothing would move".into());
    }
    let mut pos = mesh.verts.clone();
    if o.iterations == 0 || nv == 0 || mesh.faces.is_empty() {
        return Ok(pos);
    }
    let selected = |i: usize| sel.is_none_or(|s| s[i]);
    let face_sel: Vec<bool> = mesh.faces.iter().map(|f| f.verts.iter().all(|&v| selected(v))).collect();
    // Edges with their face count, in first-seen order.
    let mut edge_ix: HashMap<(usize, usize), usize> = HashMap::default();
    let mut edges: Vec<((usize, usize), usize)> = Vec::new();
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 0..n {
            let (a, b) = (f.verts[k], f.verts[(k + 1) % n]);
            let key = (a.min(b), a.max(b));
            let i = *edge_ix.entry(key).or_insert_with(|| {
                edges.push((key, 0));
                edges.len() - 1
            });
            edges[i].1 += 1;
        }
    }
    // vert_is_boundary: an open edge at the vertex, or an unselected face round it.
    let mut border = vec![false; nv];
    for &((a, b), c) in &edges {
        if c == 1 {
            border[a] = true;
            border[b] = true;
        }
    }
    for (f, &s) in mesh.faces.iter().zip(&face_sel) {
        if !s {
            for &v in &f.verts {
                border[v] = true;
            }
        }
    }
    // Border umbrella edges: open edges that are not selected (an edge is selected when both ends are).
    let umbrella: Vec<usize> = (0..edges.len()).filter(|&i| edges[i].1 == 1 && !(selected(edges[i].0 .0) && selected(edges[i].0 .1))).collect();
    let (lam, lamb) = (o.lambda, o.lambda_border);
    let normals: Vec<Vec3> = mesh
        .faces
        .iter()
        .map(|f| {
            let n = f.verts.len();
            (0..n).fold(Vec3::ZERO, |s, k| s + pos[f.verts[k]].cross(pos[f.verts[(k + 1) % n]])).normalized()
        })
        .collect();
    for _ in 0..o.iterations {
        // init_laplacian_matrix
        let mut zerola = vec![false; nv];
        let mut ring_areas = vec![0.0f64; nv];
        let mut vlengths = vec![0.0f64; nv];
        let mut vweights = vec![0.0f64; nv];
        let mut eweights = vec![0.0f64; edges.len()];
        for &i in &umbrella {
            let (a, b) = edges[i].0;
            let w = (pos[a] - pos[b]).len();
            if w > MIN_AREA {
                eweights[i] = 1.0 / w;
                vlengths[a] += 1.0 / w;
                vlengths[b] += 1.0 / w;
            } else {
                zerola[a] = true;
                zerola[b] = true;
            }
        }
        let mut corners: Vec<(usize, usize, usize, [f64; 3])> = Vec::new();
        for (f, &s) in mesh.faces.iter().zip(&face_sel) {
            if !s {
                continue;
            }
            let n = f.verts.len();
            for k in 0..n {
                let (prev, curr, next) = (f.verts[(k + n - 1) % n], f.verts[k], f.verts[(k + 1) % n]);
                let (vp, vc, vn) = (pos[prev], pos[curr], pos[next]);
                let area = 0.5 * (vp - vc).cross(vn - vc).len();
                if area < MIN_AREA {
                    zerola[curr] = true;
                }
                ring_areas[prev] += area;
                ring_areas[curr] += area;
                ring_areas[next] += area;
                let w1 = cot_weight(vc, vn, vp) / 2.0;
                let w2 = cot_weight(vn, vp, vc) / 2.0;
                let w3 = cot_weight(vp, vc, vn) / 2.0;
                vweights[prev] += w1 + w2;
                vweights[curr] += w2 + w3;
                vweights[next] += w1 + w3;
                corners.push((prev, curr, next, [w1, w2, w3]));
            }
        }
        // Diagonal and right-hand side (only the selected vertices are unknowns).
        let mut diag = vec![1.0f64; nv];
        for i in 0..nv {
            if !selected(i) {
                continue;
            }
            if !zerola[i] && ring_areas[i] != 0.0 {
                let w = vweights[i] * ring_areas[i];
                vweights[i] = if w == 0.0 { 0.0 } else { -lam / (4.0 * w) };
                let w = vlengths[i];
                vlengths[i] = if w == 0.0 { 0.0 } else { -lamb * 2.0 / w };
                diag[i] = if border[i] { 1.0 + lamb * 2.0 } else { 1.0 + lam / (4.0 * ring_areas[i]) };
            }
        }
        // fill_laplacian_matrix; entries towards unselected (locked, value 0) vertices drop out.
        // A row of an unselected vertex (an unselected open edge next to a selected vertex) stays in
        // Blender's least-squares system with a zero right-hand side.
        let mut off: Vec<HashMap<usize, f64>> = vec![HashMap::default(); nv];
        let mut add = |r: usize, c: usize, v: f64| {
            if r != c && selected(c) {
                *off[r].entry(c).or_insert(0.0) += v;
            }
        };
        let ok = |i: usize| !zerola[i] && !border[i];
        for &(prev, curr, next, w) in &corners {
            if ok(prev) {
                add(prev, curr, w[1] * vweights[prev]);
                add(prev, next, w[0] * vweights[prev]);
            }
            if ok(curr) {
                add(curr, next, w[2] * vweights[curr]);
                add(curr, prev, w[1] * vweights[curr]);
            }
            if ok(next) {
                add(next, curr, w[2] * vweights[next]);
                add(next, prev, w[0] * vweights[next]);
            }
        }
        for &i in &umbrella {
            let (a, b) = edges[i].0;
            if !zerola[a] && !zerola[b] {
                add(a, b, eweights[i] * vlengths[a]);
                add(b, a, eweights[i] * vlengths[b]);
            }
        }
        let rows: Vec<Vec<(usize, f64)>> = off
            .into_iter()
            .map(|m| {
                let mut r: Vec<(usize, f64)> = m.into_iter().collect();
                r.sort_by_key(|e| e.0);
                r
            })
            .collect();
        let b: Vec<Vec3> = (0..nv).map(|i| if selected(i) { pos[i] } else { Vec3::ZERO }).collect();
        let square = (0..nv).all(|i| selected(i) || rows[i].is_empty());
        let sol = if square { solve(&rows, &diag, &b, &b) } else { solve_least_squares(&rows, &diag, &b, &selected) }
            .ok_or("laplacian_smooth: the smoothing system did not converge (degenerate faces?)")?;
        // validate_solution: an edge stretched past 1.8x or shrunk below 0.15x freezes its ends.
        for &((a, c), _) in &edges {
            let leni = (pos[a] - pos[c]).len();
            let lene = (sol[a] - sol[c]).len();
            if lene > leni * 1.8 || lene < leni * 0.15 {
                zerola[a] = true;
                zerola[c] = true;
            }
        }
        let vini = if o.preserve_volume { tess_volume(mesh, &pos, &normals) } else { 0.0 };
        for i in 0..nv {
            if selected(i) && !zerola[i] {
                pos[i] = Vec3::new(
                    if o.axes[0] { sol[i].x } else { pos[i].x },
                    if o.axes[1] { sol[i].y } else { pos[i].y },
                    if o.axes[2] { sol[i].z } else { pos[i].z },
                );
            }
        }
        if o.preserve_volume {
            let vend = tess_volume(mesh, &pos, &normals);
            if vend != 0.0 {
                let beta = (vini / vend).fpowf(1.0 / 3.0);
                for (i, p) in pos.iter_mut().enumerate() {
                    if selected(i) {
                        *p = Vec3::new(
                            if o.axes[0] { p.x * beta } else { p.x },
                            if o.axes[1] { p.y * beta } else { p.y },
                            if o.axes[2] { p.z * beta } else { p.z },
                        );
                    }
                }
            }
        }
    }
    Ok(pos)
}

/// [`laplacian_smooth_blender`] on a part, refusing results that pass through themselves or turn
/// inside out. On an open surface the volume is not defined, so Preserve Volume is skipped there
/// (Blender rescales by the near-zero volume of the open sheet, which is unstable).
pub fn laplacian_smooth_blender_part(mesh: &PolyMesh, o: &BlenderLaplacianOpts) -> Result<PolyMesh, String> {
    if mesh.faces.is_empty() {
        return Err("laplacian_smooth: part has no faces".into());
    }
    if o.iterations > crate::mesh_tools::MAX_SMOOTH_ITERATIONS {
        return Err(format!("laplacian_smooth: iterations must be 0..={} (got {})", crate::mesh_tools::MAX_SMOOTH_ITERATIONS, o.iterations));
    }
    let o2 = BlenderLaplacianOpts { preserve_volume: o.preserve_volume && !mesh.surface, ..o.clone() };
    let pos = laplacian_smooth_blender(mesh, &o2)?;
    let mut out = mesh.clone();
    out.verts = pos;
    crate::validity::finish_moved(mesh, out, "laplacian_smooth", "use a smaller lambda or fewer iterations")
}

/// [`laplacian_smooth_blender_edit`] on a part, refusing results that pass through themselves or
/// turn inside out.
pub fn laplacian_smooth_blender_edit_part(mesh: &PolyMesh, o: &BlenderLaplacianOpts, sel: Option<&[bool]>) -> Result<PolyMesh, String> {
    if mesh.faces.is_empty() {
        return Err("laplacian_smooth: part has no faces".into());
    }
    if o.iterations > crate::mesh_tools::MAX_SMOOTH_ITERATIONS {
        return Err(format!("laplacian_smooth: iterations must be 0..={} (got {})", crate::mesh_tools::MAX_SMOOTH_ITERATIONS, o.iterations));
    }
    let pos = laplacian_smooth_blender_edit(mesh, o, sel)?;
    let mut out = mesh.clone();
    out.verts = pos;
    crate::validity::finish_moved(mesh, out, "laplacian_smooth", "use a smaller lambda or fewer iterations")
}
