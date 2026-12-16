//! Blender's Laplacian Deform modifier (`MOD_laplaciandeform.cc`): cotangent Laplacian on the
//! corner triangles of the bound (rest) mesh, differential coordinates, and the least-squares
//! solve `[L; S] x = [delta; anchors]` with the anchors held with weight 1, followed by Repeat
//! passes that re-orient each differential coordinate in the frame of its vertex normal and its
//! most tangential neighbour.

use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// The factored normal matrix `L^T L + S^T S` (Blender's least-squares solver factors the same
/// matrix with a sparse LU): a skyline Cholesky factor in reverse Cuthill-McKee order.
struct Factor {
    perm: Vec<usize>,
    first: Vec<usize>,
    /// Row `i` of the factor from column `first[i]` to `i`.
    rows: Vec<Vec<f64>>,
}

/// The Laplacian rows with duplicate columns summed.
fn merged(rows: &[Vec<(usize, f64)>]) -> Vec<Vec<(usize, f64)>> {
    rows.iter()
        .map(|r| {
            let mut m: std::collections::BTreeMap<usize, f64> = std::collections::BTreeMap::new();
            for &(j, a) in r {
                *m.entry(j).or_insert(0.0) += a;
            }
            m.into_iter().collect()
        })
        .collect()
}

impl Factor {
    fn new(l: &[Vec<(usize, f64)>], n: usize, anchored: &[bool]) -> Option<Factor> {
        // M = L^T L + S^T S, symmetric, as maps per row.
        let mut m: Vec<std::collections::BTreeMap<usize, f64>> = vec![std::collections::BTreeMap::new(); n];
        for r in l {
            for &(j, a) in r {
                for &(k, b) in r {
                    *m[j].entry(k).or_insert(0.0) += a * b;
                }
            }
        }
        for (i, &a) in anchored.iter().enumerate() {
            if a {
                *m[i].entry(i).or_insert(0.0) += 1.0;
            }
        }
        // Reverse Cuthill-McKee, component by component from a lowest-degree vertex.
        let deg: Vec<usize> = m.iter().map(|r| r.len()).collect();
        let mut seen = vec![false; n];
        let mut order: Vec<usize> = Vec::with_capacity(n);
        let mut by_deg: Vec<usize> = (0..n).collect();
        by_deg.sort_by_key(|&i| (deg[i], i));
        for &s in &by_deg {
            if seen[s] {
                continue;
            }
            seen[s] = true;
            let mut q = std::collections::VecDeque::from([s]);
            while let Some(v) = q.pop_front() {
                order.push(v);
                let mut nb: Vec<usize> = m[v].keys().copied().filter(|&u| !seen[u]).collect();
                nb.sort_by_key(|&u| (deg[u], u));
                for u in nb {
                    seen[u] = true;
                    q.push_back(u);
                }
            }
        }
        order.reverse();
        let mut inv = vec![0usize; n];
        for (k, &v) in order.iter().enumerate() {
            inv[v] = k;
        }
        let first: Vec<usize> = order.iter().enumerate().map(|(k, &v)| m[v].keys().map(|&u| inv[u]).filter(|&c| c <= k).min().unwrap_or(k)).collect();
        let mut rows: Vec<Vec<f64>> = Vec::with_capacity(n);
        for k in 0..n {
            let v = order[k];
            let f = first[k];
            let mut row = vec![0.0f64; k - f + 1];
            for (&u, &a) in &m[v] {
                let c = inv[u];
                if c <= k {
                    row[c - f] = a;
                }
            }
            for j in f..k {
                let rj: &Vec<f64> = &rows[j];
                let lo = f.max(first[j]);
                let mut s = row[j - f];
                for c in lo..j {
                    s -= row[c - f] * rj[c - first[j]];
                }
                row[j - f] = s / rj[j - first[j]];
            }
            let s = row[k - f] - row[..k - f].iter().map(|x| x * x).sum::<f64>();
            if s <= 0.0 || !s.is_finite() {
                return None;
            }
            row[k - f] = s.sqrt();
            rows.push(row);
        }
        Some(Factor { perm: order, first, rows })
    }

    fn solve(&self, b: &[Vec3]) -> Vec<Vec3> {
        let n = self.perm.len();
        let mut y: Vec<Vec3> = self.perm.iter().map(|&v| b[v]).collect();
        for k in 0..n {
            let f = self.first[k];
            let row = &self.rows[k];
            let mut s = y[k];
            for c in f..k {
                s = s - y[c] * row[c - f];
            }
            y[k] = s * (1.0 / row[k - f]);
        }
        for k in (0..n).rev() {
            let f = self.first[k];
            let row = &self.rows[k];
            y[k] = y[k] * (1.0 / row[k - f]);
            let yk = y[k];
            for c in f..k {
                y[c] = y[c] - yk * row[c - f];
            }
        }
        let mut x = vec![Vec3::ZERO; n];
        for (k, &v) in self.perm.iter().enumerate() {
            x[v] = y[k];
        }
        x
    }
}

/// Right-hand side `L^T b + S^T t` of the normal equations.
fn rhs(l: &[Vec<(usize, f64)>], n: usize, anchors: &[(usize, Vec3)], b: &[Vec3]) -> Vec<Vec3> {
    let mut out = vec![Vec3::ZERO; n];
    for (r, bi) in l.iter().zip(b) {
        for &(j, a) in r {
            out[j] += *bi * a;
        }
    }
    for &(v, t) in anchors {
        out[v] += t;
    }
    out
}

/// Neighbours of each vertex in the order of Blender's edges (`mesh_calc_edges`: face by face,
/// each face's closing edge first, an edge listed where it first appears).
fn vert_rings(mesh: &PolyMesh) -> Vec<Vec<usize>> {
    let mut ring: Vec<Vec<usize>> = vec![Vec::new(); mesh.verts.len()];
    let mut seen: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
    for f in &mesh.faces {
        let v = &f.verts;
        for i in 0..v.len() {
            let (a, b) = (v[(i + v.len() - 1) % v.len()], v[i]);
            let k = (a.min(b), a.max(b));
            if a != b && seen.insert(k) {
                ring[k.0].push(k.1);
                ring[k.1].push(k.0);
            }
        }
    }
    ring
}

// Blender keeps positions, normals, weights and differential coordinates in float and only
// solves in double; near-degenerate corner triangles (collinear n-gon corners) and tied
// neighbour choices make the result depend on that float arithmetic, so it is reproduced here.
pub(crate) type F3 = [f32; 3];

pub(crate) fn f3(v: Vec3) -> F3 {
    [v.x as f32, v.y as f32, v.z as f32]
}

pub(crate) fn v3(a: F3) -> Vec3 {
    Vec3::new(f64::from(a[0]), f64::from(a[1]), f64::from(a[2]))
}

pub(crate) fn sub3(a: F3, b: F3) -> F3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn add3(a: F3, b: F3) -> F3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn mul3(a: F3, f: f32) -> F3 {
    [a[0] * f, a[1] * f, a[2] * f]
}

pub(crate) fn dot3(a: F3, b: F3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross3(a: F3, b: F3) -> F3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// `normalize_v3` (tiny vectors become zero).
pub(crate) fn norm3(a: F3) -> F3 {
    let d = dot3(a, a);
    if d > 1.0e-35 { mul3(a, 1.0 / d.sqrt()) } else { [0.0; 3] }
}

/// `normal_tri_v3`.
pub(crate) fn tri_normal(a: F3, b: F3, c: F3) -> F3 {
    norm3(cross3(sub3(a, b), sub3(b, c)))
}

/// `cotangent_tri_weight_v3`: the cotangent of the angle at `v1`.
fn cot(v1: F3, v2: F3, v3: F3) -> f32 {
    let (a, b) = (sub3(v2, v1), sub3(v3, v1));
    let c = dot3(cross3(a, b), cross3(a, b)).sqrt();
    if c > f32::EPSILON { dot3(a, b) / c } else { 0.0 }
}

/// The tangent frame `(n, u, n x u)` of `p` with `u` toward `q` (rotateDifferentialCoordinates).
fn frame(n: F3, p: F3, q: F3) -> (F3, F3) {
    let u = sub3(q, p);
    let u = norm3(sub3(u, mul3(n, dot3(u, n))));
    (u, cross3(n, u))
}

/// Blender's Laplacian Deform on `mesh` (the bound rest shape): `targets[v]` is the position of
/// each anchor vertex (Blender: the anchors of the Anchors vertex group where the earlier
/// modifiers put them); `repeat` is Blender's Repeat. Returns the solved positions, or `None`
/// when the system has no solution (Blender: "The system did not find a solution").
pub fn laplacian_deform_blender(mesh: &PolyMesh, targets: &[Option<Vec3>], repeat: usize) -> Option<Vec<Vec3>> {
    let n = mesh.verts.len();
    let co: Vec<F3> = mesh.verts.iter().map(|&v| f3(v)).collect();
    // Blender triangulates the modifier's input, where the anchors already sit at their targets
    // (a quad's diagonal and an n-gon's fill depend on it); the rest shape gives the weights.
    let mut cur = mesh.clone();
    for (p, t) in cur.verts.iter_mut().zip(targets) {
        if let Some(t) = t {
            *p = *t;
        }
    }
    let tris: Vec<[usize; 3]> = (0..mesh.faces.len())
        .flat_map(|fi| crate::shrinkwrap_blender::corner_tris(&cur, fi).into_iter().map(move |t| t.map(|c| mesh.faces[fi].verts[c])))
        .collect();
    // initLaplacianMatrix: rows, differential coordinates and summed triangle normals.
    let mut rows: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    let mut delta: Vec<F3> = vec![[0.0; 3]; n];
    let mut no: Vec<F3> = vec![[0.0; 3]; n];
    let mut ringf: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (ti, t) in tris.iter().enumerate() {
        let nn = tri_normal(co[t[0]], co[t[1]], co[t[2]]);
        for &v in t {
            no[v] = add3(no[v], nn);
            ringf[v].push(ti);
        }
        for j in 0..3 {
            let (i0, i1, i2) = (t[j], t[(j + 1) % 3], t[(j + 2) % 3]);
            let (v1, v2, v3) = (co[i0], co[i1], co[i2]);
            let w2 = cot(v3, v1, v2);
            let w3 = cot(v2, v3, v1);
            let d = &mut delta[i0];
            *d = add3(*d, mul3(v1, w2 + w3));
            *d = sub3(*d, mul3(v2, w2));
            *d = sub3(*d, mul3(v3, w3));
            rows[i0].push((i1, f64::from(-w2)));
            rows[i0].push((i2, f64::from(-w3)));
            rows[i0].push((i0, f64::from(w2 + w3)));
        }
    }
    // computeImplictRotations: the first ring neighbour (in Blender's edge order) whose edge is
    // most perpendicular to the normal.
    let no: Vec<F3> = no.into_iter().map(norm3).collect();
    let ringv = vert_rings(mesh);
    let unit_verts: Vec<usize> = ringv
        .iter()
        .enumerate()
        .map(|(i, ring)| {
            let mut best = (1_000_000.0f32, 0usize);
            for &j in ring {
                let m = dot3(norm3(sub3(co[j], co[i])), no[i]).abs();
                if m < best.0 {
                    best = (m, j);
                }
            }
            best.1
        })
        .collect();
    let anchors: Vec<(usize, Vec3)> = targets.iter().enumerate().filter_map(|(i, t)| t.map(|p| (i, v3(f3(p))))).collect();
    let l = merged(&rows);
    let anchored: Vec<bool> = targets.iter().map(Option::is_some).collect();
    let fac = Factor::new(&l, n, &anchored)?;
    let mut x = fac.solve(&rhs(&l, n, &anchors, &delta.iter().map(|&d| v3(d)).collect::<Vec<_>>()));
    for _ in 0..repeat {
        // rotateDifferentialCoordinates: each differential coordinate keeps its components in
        // the frame of its vertex normal and its unit neighbour, rest frame to solved frame.
        let xs: Vec<F3> = x.iter().map(|&p| f3(p)).collect();
        let b: Vec<Vec3> = (0..n)
            .map(|i| {
                let k = unit_verts[i];
                let (u0, e0) = frame(no[i], co[i], co[k]);
                let di = delta[i];
                let (alpha, beta, gamma) = (dot3(no[i], di), dot3(u0, di), dot3(e0, di));
                let mut pj = co[k];
                let mut ni = [0.0f32; 3];
                for &f in &ringf[i] {
                    let t = tris[f];
                    if t.contains(&k) {
                        pj = xs[k];
                    }
                    ni = add3(ni, tri_normal(xs[t[0]], xs[t[1]], xs[t[2]]));
                }
                let ni = norm3(ni);
                let (u, e2) = frame(ni, xs[i], pj);
                let f = [0, 1, 2].map(|c| alpha * ni[c] + beta * u[c] + gamma * e2[c]);
                v3(if dot3(f, f) > f32::EPSILON { f } else { di })
            })
            .collect();
        x = fac.solve(&rhs(&l, n, &anchors, &b));
    }
    if x.iter().any(|p| !p.is_finite()) {
        return None;
    }
    Some(x)
}

/// [`laplacian_deform_blender`] with Marmor's anchors: each anchor group is moved rigidly
/// (rotated about its median by `rot_deg`, then moved by `offset`; a later anchor wins on
/// overlap) and those positions are the targets. `subdivs` refines the mesh first.
pub fn laplacian_deform_anchored(mesh: &PolyMesh, anchors: &[crate::deformers::Anchor], repeat: usize, max_faces: usize, subdivs: usize, op_id: u32) -> Result<PolyMesh, String> {
    const WHAT: &str = "laplacian_deform";
    if anchors.is_empty() {
        return Err(format!("{WHAT}: needs at least one anchor (sel, move)"));
    }
    if !(1..=50).contains(&repeat) {
        return Err(format!("{WHAT}: repeat must be 1..=50 (got {repeat})"));
    }
    let base = crate::deformers::refine(mesh, subdivs, max_faces, op_id, WHAT)?;
    let used = crate::deformers::used_verts(&base);
    let mut targets: Vec<Option<Vec3>> = vec![None; base.verts.len()];
    for (k, a) in anchors.iter().enumerate() {
        if !a.offset.is_finite() || !a.rot_deg.is_finite() {
            return Err(format!("{WHAT}: anchor {k}: move and rot must be finite"));
        }
        let sel: Vec<usize> = a.sel.select(&base).into_iter().filter(|&v| used[v]).collect();
        if sel.is_empty() {
            return Err(format!("{WHAT}: anchor {k}: the selection matched no vertex"));
        }
        let median = sel.iter().fold(Vec3::ZERO, |s, &v| s + base.verts[v]) / sel.len() as f64;
        let m = Vec3::euler_xyz_deg_matrix(a.rot_deg.x, a.rot_deg.y, a.rot_deg.z);
        for v in sel {
            targets[v] = Some(median + (base.verts[v] - median).mul_mat3(&m) + a.offset);
        }
    }
    if (0..base.verts.len()).all(|v| !used[v] || targets[v].is_some()) {
        return Err(format!("{WHAT}: every vertex is anchored; nothing is left to solve (anchor fewer vertices)"));
    }
    let Some(x) = laplacian_deform_blender(&base, &targets, repeat) else {
        return Err(format!("{WHAT}: the system has no solution (every connected piece needs an anchor; loose vertices are not allowed)"));
    };
    let mut out = base.clone();
    for ((p, q), &u) in out.verts.iter_mut().zip(&x).zip(&used) {
        if u {
            *p = *q;
        }
    }
    crate::deformers::finish(&base, out, WHAT)
}
