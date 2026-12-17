//! Remesh modifier modes (parity backlog G7): `blocks`, `smooth` and `sharp`.
//!
//! All three classify the nodes of a regular grid as inside or outside the part (exact
//! ray-crossing winding along X scanlines, the same scheme `remesh` uses) and then build:
//!
//! - `blocks`: the boundary faces of the inside voxels, welded on the lattice (Minecraft look);
//! - `smooth`: one vertex per boundary cell at the mean of its edge crossings (surface nets);
//! - `sharp`: the same cells, but each vertex solves the crossing planes (dual contouring with a
//!   quadratic error function), so edges and corners of the input stay sharp.
//!
//! The grid size follows Blender: `depth` (octree depth) gives `2^depth` cells across the largest
//! side of the bounding box divided by `scale`.

use crate::fmath::Fmath;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::smallvec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemeshMode {
    Blocks,
    Smooth,
    Sharp,
}

impl RemeshMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "blocks" | "block" => Ok(Self::Blocks),
            "smooth" => Ok(Self::Smooth),
            "sharp" => Ok(Self::Sharp),
            _ => Err(format!("unknown remesh mode \"{s}\" (use \"voxel\", \"blocks\", \"smooth\" or \"sharp\")")),
        }
    }
}

const MAX_CELLS_PER_AXIS: usize = 256;

/// Grid cell size for `depth` (1..=8) and `scale` (0 < scale <= 1): `2^depth / scale`... as in
/// Blender, `2^depth` cells span the largest side times `1/scale`.
pub fn cell_size(mesh: &PolyMesh, depth: u32, scale: f64) -> Result<f64, String> {
    if !(1..=8).contains(&depth) {
        return Err(format!("remesh: depth must be 1..=8 (got {depth})"));
    }
    if !scale.is_finite() || scale <= 0.0 || scale > 1.0 {
        return Err(format!("remesh: scale must be in (0, 1] (got {scale})"));
    }
    let s = mesh.aabb().size();
    let m = s.x.fmax(s.y).fmax(s.z);
    if !m.is_finite() || m <= 0.0 {
        return Err("remesh: the part has no extent".into());
    }
    Ok(m / (scale * (1u32 << depth) as f64))
}

struct Hit {
    t: f64,
    wind: i32,
    n: Vec3,
}

struct Grid {
    origin: Vec3,
    h: f64,
    n: [usize; 3],
    inside: Vec<bool>,
    /// Hits along grid lines per axis: index = line id (the other two node indices).
    lines: [Vec<Vec<Hit>>; 3],
}

impl Grid {
    fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.n[1] + y) * self.n[0] + x
    }
    fn node(&self, x: usize, y: usize, z: usize) -> Vec3 {
        self.origin + Vec3::new(x as f64, y as f64, z as f64) * self.h
    }
    fn line_id(&self, axis: usize, a: usize, b: usize) -> usize {
        // (a, b) are the node indices along the two other axes in cyclic order (y,z), (z,x), (x,y).
        let nb = self.n[(axis + 2) % 3];
        a * nb + b
    }
}

fn comp(v: Vec3, k: usize) -> f64 {
    match k {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

/// Passes of the ambiguous-configuration fill in [`build_grid`].
const FILL_PASSES: usize = 8;

fn build_grid(mesh: &PolyMesh, h: f64) -> Result<Grid, String> {
    let bb = mesh.aabb();
    // 1.5 cells around the part, plus one node per fill pass below (each can grow the inside by
    // one node; reaching the outermost nodes would leave the surface open). Whole cells, so the
    // lattice is the same.
    let pad = 1.5 + FILL_PASSES as f64;
    let origin = bb.min - Vec3::splat(pad * h);
    let size = bb.size() + Vec3::splat(2.0 * pad * h);
    let n = [
        (size.x / h).ceil() as usize + 1,
        (size.y / h).ceil() as usize + 1,
        (size.z / h).ceil() as usize + 1,
    ];
    if n.iter().any(|&k| k > MAX_CELLS_PER_AXIS + 4 + 2 * FILL_PASSES) {
        return Err(format!("remesh: {}x{}x{} grid is too fine (at most {MAX_CELLS_PER_AXIS} cells per axis); lower depth", n[0], n[1], n[2]));
    }
    // Tiny irrational offsets keep scanlines off vertices and edges.
    let jitter = [1.793e-7 * h, 1.137e-7 * h, 2.713e-7 * h];
    let mut lines: [Vec<Vec<Hit>>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (axis, l) in lines.iter_mut().enumerate() {
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        *l = (0..n[a] * n[b]).map(|_| Vec::new()).collect();
    }
    for fi in 0..mesh.faces.len() {
        for [ia, ib, ic] in mesh.triangulate_face(fi) {
            let p = [mesh.verts[ia], mesh.verts[ib], mesh.verts[ic]];
            let nrm = (p[1] - p[0]).cross(p[2] - p[0]);
            let nl = nrm.len();
            if nl < 1e-300 {
                continue;
            }
            let nn = nrm / nl;
            for (axis, axis_lines) in lines.iter_mut().enumerate() {
                let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                let (oa, ob) = (comp(origin, a) + jitter[a], comp(origin, b) + jitter[b]);
                let pa: Vec<f64> = p.iter().map(|q| comp(*q, a)).collect();
                let pb: Vec<f64> = p.iter().map(|q| comp(*q, b)).collect();
                let pr: Vec<f64> = p.iter().map(|q| comp(*q, axis)).collect();
                let det = (pa[1] - pa[0]) * (pb[2] - pb[0]) - (pa[2] - pa[0]) * (pb[1] - pb[0]);
                if det.abs() < 1e-300 {
                    continue;
                }
                let lo_a = ((pa.iter().copied().fold(f64::INFINITY, f64::fmin) - oa) / h).floor().fmax(0.0) as usize;
                let hi_a = (((pa.iter().copied().fold(f64::NEG_INFINITY, f64::fmax) - oa) / h).ceil() as usize).min(n[a] - 1);
                let lo_b = ((pb.iter().copied().fold(f64::INFINITY, f64::fmin) - ob) / h).floor().fmax(0.0) as usize;
                let hi_b = (((pb.iter().copied().fold(f64::NEG_INFINITY, f64::fmax) - ob) / h).ceil() as usize).min(n[b] - 1);
                let wind = if det > 0.0 { 1 } else { -1 };
                for ia_ in lo_a..=hi_a {
                    let qa = oa + ia_ as f64 * h;
                    for ib_ in lo_b..=hi_b {
                        let qb = ob + ib_ as f64 * h;
                        // Barycentric coordinates of (qa, qb) in the projected triangle.
                        let u = ((qa - pa[0]) * (pb[2] - pb[0]) - (pa[2] - pa[0]) * (qb - pb[0])) / det;
                        let v = ((pa[1] - pa[0]) * (qb - pb[0]) - (qa - pa[0]) * (pb[1] - pb[0])) / det;
                        if u < 0.0 || v < 0.0 || u + v > 1.0 {
                            continue;
                        }
                        let t = pr[0] + u * (pr[1] - pr[0]) + v * (pr[2] - pr[0]);
                        let id = ia_ * n[b] + ib_;
                        axis_lines[id].push(Hit { t, wind, n: nn });
                    }
                }
            }
        }
    }
    for l in lines.iter_mut() {
        for hits in l.iter_mut() {
            hits.sort_by(|p, q| p.t.total_cmp(&q.t));
        }
    }
    let mut g = Grid { origin, h, n, inside: vec![false; n[0] * n[1] * n[2]], lines };
    // Inside: winding along X lines (axis 0, line id = y * nz + z).
    for z in 0..n[2] {
        for y in 0..n[1] {
            let hits = &g.lines[0][y * n[2] + z];
            if hits.len() < 2 {
                continue;
            }
            let mut w = 0i32;
            let mut k = 0usize;
            for x in 0..n[0] {
                let px = origin.x + x as f64 * h;
                while k < hits.len() && hits[k].t < px {
                    w += hits[k].wind;
                    k += 1;
                }
                if w != 0 {
                    let i = g.idx(x, y, z);
                    g.inside[i] = true;
                }
            }
        }
    }
    // Remove ambiguous 2x2x2 configurations (inside or outside nodes not connected along cube
    // edges): they would give non-manifold edges or vertices. Filling grows the part by one node.
    const CUBE_EDGES: [(usize, usize); 12] = [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];
    let connected = |mask: u8, want: bool| -> bool {
        let first = (0..8).find(|&c| ((mask >> c) & 1 == 1) == want);
        let Some(first) = first else { return true };
        let mut seen = 1u8 << first;
        loop {
            let mut grew = false;
            for &(a, b) in &CUBE_EDGES {
                let ok = ((mask >> a) & 1 == 1) == want && ((mask >> b) & 1 == 1) == want;
                if ok && (((seen >> a) & 1) != ((seen >> b) & 1)) {
                    seen |= (1 << a) | (1 << b);
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        (0..8).all(|c| ((mask >> c) & 1 == 1) != want || (seen >> c) & 1 == 1)
    };
    for _ in 0..FILL_PASSES {
        let mut changed = false;
        for z in 0..n[2] - 1 {
            for y in 0..n[1] - 1 {
                for x in 0..n[0] - 1 {
                    let mut mask = 0u8;
                    for c in 0..8 {
                        if g.inside[g.idx(x + (c & 1), y + ((c >> 1) & 1), z + ((c >> 2) & 1))] {
                            mask |= 1 << c;
                        }
                    }
                    if mask == 0 || mask == 255 || (connected(mask, true) && connected(mask, false)) {
                        continue;
                    }
                    for c in 0..8 {
                        let i = g.idx(x + (c & 1), y + ((c >> 1) & 1), z + ((c >> 2) & 1));
                        g.inside[i] = true;
                    }
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    Ok(g)
}

/// The crossing on the grid edge from node `p` along `axis` (one step), with its normal.
fn crossing(g: &Grid, x: usize, y: usize, z: usize, axis: usize) -> (Vec3, Option<Vec3>) {
    let p0 = g.node(x, y, z);
    let i = [x, y, z];
    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
    let id = g.line_id(axis, i[a], i[b]);
    let lo = comp(p0, axis);
    let hi = lo + g.h;
    let mut best: Option<&Hit> = None;
    for hit in &g.lines[axis][id] {
        if hit.t >= lo - 1e-9 * g.h && hit.t <= hi + 1e-9 * g.h {
            best = Some(hit);
            break;
        }
    }
    let mut p = p0;
    let t = best.map(|hh| hh.t.clamp(lo, hi)).unwrap_or(lo + 0.5 * g.h);
    match axis {
        0 => p.x = t,
        1 => p.y = t,
        _ => p.z = t,
    }
    (p, best.map(|hh| hh.n))
}

/// Solves min sum (n_i . (x - p_i))^2 + w |x - m|^2 for a 3x3 system.
fn solve_qef(planes: &[(Vec3, Vec3)], m: Vec3, w: f64) -> Vec3 {
    let mut a = [[w, 0.0, 0.0], [0.0, w, 0.0], [0.0, 0.0, w]];
    let mut rhs = [w * m.x, w * m.y, w * m.z];
    for &(p, n) in planes {
        let nv = [n.x, n.y, n.z];
        let d = n.dot(p);
        for r in 0..3 {
            for c in 0..3 {
                a[r][c] += nv[r] * nv[c];
            }
            rhs[r] += nv[r] * d;
        }
    }
    // Cramer's rule (the system is symmetric positive definite thanks to w > 0).
    let det3 = |m: &[[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det3(&a);
    if d.abs() < 1e-300 {
        return m;
    }
    let mut out = [0.0; 3];
    for (k, o) in out.iter_mut().enumerate() {
        let mut mk = a;
        for r in 0..3 {
            mk[r][k] = rhs[r];
        }
        *o = det3(&mk) / d;
    }
    Vec3::new(out[0], out[1], out[2])
}

/// Surface nets (`sharpness: None`) or dual contouring: each cell's vertex solves its crossing
/// planes and is kept when it lies within `sharpness` cells of its cell (Blender's Sharpness);
/// further out it falls back to the mean of the crossings, as Blender's dualcon.
fn dual_surface(g: &Grid, sharpness: Option<f64>, op_id: u32) -> PolyMesh {
    let [nx, ny, nz] = g.n;
    let mut out = PolyMesh::new();
    let mut cell_vert = vec![u32::MAX; nx * ny * nz];
    const CUBE_EDGES: [(usize, usize); 12] = [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];
    for z in 0..nz - 1 {
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                let mut mask = 0u8;
                for c in 0..8 {
                    if g.inside[g.idx(x + (c & 1), y + ((c >> 1) & 1), z + ((c >> 2) & 1))] {
                        mask |= 1 << c;
                    }
                }
                if mask == 0 || mask == 255 {
                    continue;
                }
                let mut sum = Vec3::ZERO;
                let mut planes: Vec<(Vec3, Vec3)> = Vec::new();
                let mut cnt = 0usize;
                for &(ca, cb) in &CUBE_EDGES {
                    if ((mask >> ca) & 1) == ((mask >> cb) & 1) {
                        continue;
                    }
                    let axis = match ca ^ cb {
                        1 => 0,
                        2 => 1,
                        _ => 2,
                    };
                    let (cx, cy, cz) = (x + (ca & 1), y + ((ca >> 1) & 1), z + ((ca >> 2) & 1));
                    let (p, nrm) = crossing(g, cx, cy, cz, axis);
                    sum += p;
                    cnt += 1;
                    if let Some(nrm) = nrm {
                        planes.push((p, nrm));
                    }
                }
                let mean = sum / cnt as f64;
                let mut v = mean;
                if let Some(s) = sharpness.filter(|_| planes.len() >= 2) {
                    let lo = g.node(x, y, z) - Vec3::splat(s * g.h);
                    let hi = g.node(x, y, z) + Vec3::splat((1.0 + s) * g.h);
                    let q = solve_qef(&planes, mean, 0.05);
                    if q.x >= lo.x && q.y >= lo.y && q.z >= lo.z && q.x <= hi.x && q.y <= hi.y && q.z <= hi.z {
                        v = q;
                    }
                }
                cell_vert[g.idx(x, y, z)] = out.add_vert(v) as u32;
            }
        }
    }
    let quad = |out: &mut PolyMesh, v: [u32; 4], flip: bool| {
        let q = if flip { [v[0], v[3], v[2], v[1]] } else { v };
        out.add_face(smallvec![q[0] as usize, q[1] as usize, q[2] as usize, q[3] as usize], op_id, Some("remesh"));
    };
    for z in 1..nz - 1 {
        for y in 1..ny - 1 {
            for x in 1..nx - 1 {
                let s0 = g.inside[g.idx(x, y, z)];
                if s0 != g.inside[g.idx(x + 1, y, z)] {
                    let v = [cell_vert[g.idx(x, y - 1, z - 1)], cell_vert[g.idx(x, y, z - 1)], cell_vert[g.idx(x, y, z)], cell_vert[g.idx(x, y - 1, z)]];
                    if v.iter().all(|&i| i != u32::MAX) {
                        quad(&mut out, v, !s0);
                    }
                }
                if s0 != g.inside[g.idx(x, y + 1, z)] {
                    let v = [cell_vert[g.idx(x - 1, y, z - 1)], cell_vert[g.idx(x - 1, y, z)], cell_vert[g.idx(x, y, z)], cell_vert[g.idx(x, y, z - 1)]];
                    if v.iter().all(|&i| i != u32::MAX) {
                        quad(&mut out, v, !s0);
                    }
                }
                if s0 != g.inside[g.idx(x, y, z + 1)] {
                    let v = [cell_vert[g.idx(x - 1, y - 1, z)], cell_vert[g.idx(x, y - 1, z)], cell_vert[g.idx(x, y, z)], cell_vert[g.idx(x - 1, y, z)]];
                    if v.iter().all(|&i| i != u32::MAX) {
                        quad(&mut out, v, !s0);
                    }
                }
            }
        }
    }
    out
}

/// Boundary faces of the inside voxels (a voxel = the cube around an inside node).
fn blocks_surface(g: &Grid, op_id: u32) -> PolyMesh {
    let [nx, ny, nz] = g.n;
    let mut out = PolyMesh::new();
    // Lattice corners of voxels sit at node + (+-h/2); index them on the dual lattice.
    let mut corner: std::collections::HashMap<(usize, usize, usize), usize> = std::collections::HashMap::new();
    let half = Vec3::splat(0.5 * g.h);
    let mut cv = |out: &mut PolyMesh, k: (usize, usize, usize)| -> usize {
        *corner.entry(k).or_insert_with(|| out.add_vert(g.node(k.0, k.1, k.2) - half))
    };
    for z in 1..nz - 1 {
        for y in 1..ny - 1 {
            for x in 1..nx - 1 {
                if !g.inside[g.idx(x, y, z)] {
                    continue;
                }
                // Corner (i, j, k) of voxel (x, y, z) at dual index (x + i, y + j, z + k).
                let c = |i: usize, j: usize, k: usize| (x + i, y + j, z + k);
                type DualQuad = ((isize, isize, isize), [(usize, usize, usize); 4]);
                let faces: [DualQuad; 6] = [
                    ((1, 0, 0), [c(1, 0, 0), c(1, 1, 0), c(1, 1, 1), c(1, 0, 1)]),
                    ((-1, 0, 0), [c(0, 0, 0), c(0, 0, 1), c(0, 1, 1), c(0, 1, 0)]),
                    ((0, 1, 0), [c(0, 1, 0), c(0, 1, 1), c(1, 1, 1), c(1, 1, 0)]),
                    ((0, -1, 0), [c(0, 0, 0), c(1, 0, 0), c(1, 0, 1), c(0, 0, 1)]),
                    ((0, 0, 1), [c(0, 0, 1), c(1, 0, 1), c(1, 1, 1), c(0, 1, 1)]),
                    ((0, 0, -1), [c(0, 0, 0), c(0, 1, 0), c(1, 1, 0), c(1, 0, 0)]),
                ];
                for ((dx, dy, dz), q) in faces {
                    let (ox, oy, oz) = ((x as isize + dx) as usize, (y as isize + dy) as usize, (z as isize + dz) as usize);
                    if g.inside[g.idx(ox, oy, oz)] {
                        continue;
                    }
                    let vs: Vec<usize> = q.iter().map(|&k| cv(&mut out, k)).collect();
                    out.add_face(smallvec![vs[0], vs[1], vs[2], vs[3]], op_id, Some("remesh"));
                }
            }
        }
    }
    out
}

/// `remesh(mode=, depth=4, scale=0.9)` for the blocks, smooth and sharp modes, with Blender's
/// Sharpness 1.
pub fn remesh_mode(mesh: &PolyMesh, mode: RemeshMode, h: f64, op_id: u32) -> Result<PolyMesh, String> {
    remesh_mode_sharp(mesh, mode, h, 1.0, op_id)
}

/// [`remesh_mode`] with Blender's Sharpness (sharp mode; `>= 0`): how many cells beyond its own
/// cell a feature vertex may go before it falls back to the mean of the cell's crossings.
pub fn remesh_mode_sharp(mesh: &PolyMesh, mode: RemeshMode, h: f64, sharpness: f64, op_id: u32) -> Result<PolyMesh, String> {
    if !(sharpness.is_finite() && sharpness >= 0.0) {
        return Err(format!("remesh: sharpness must be >= 0 (got {sharpness})"));
    }
    if mesh.faces.is_empty() {
        return Err("remesh: empty mesh".into());
    }
    if !h.is_finite() || h <= 0.0 {
        return Err(format!("remesh: voxel size must be > 0 (got {h})"));
    }
    let g = build_grid(mesh, h)?;
    if !g.inside.iter().any(|&b| b) {
        return Err("remesh: the part is thinner than one voxel; raise depth or lower voxel_size".into());
    }
    let mut out = match mode {
        RemeshMode::Blocks => blocks_surface(&g, op_id),
        RemeshMode::Smooth => dual_surface(&g, None, op_id),
        RemeshMode::Sharp => dual_surface(&g, Some(sharpness), op_id),
    };
    out.materials = mesh.materials.clone();
    if out.faces.is_empty() {
        return Err("remesh: nothing to mesh at this resolution; raise depth".into());
    }
    out.ensure_outward_winding();
    let inv = MeshInvariants::compute(&out);
    if !inv.is_valid_solid() {
        return Err(format!(
            "remesh: the grid could not mesh this part cleanly (WT={}, NM={}, NMV={}); try another depth",
            inv.watertight, inv.non_manifold_edges, inv.non_manifold_verts
        ));
    }
    if mode == RemeshMode::Sharp {
        use crate::boolean::{check_self_intersections, OverlapCheck, SELF_INTERSECTION_BUDGET};
        if matches!(check_self_intersections(&out, SELF_INTERSECTION_BUDGET), OverlapCheck::Overlap) {
            // Feature placement folded the surface somewhere: fall back to smooth placement.
            let mut smooth = dual_surface(&g, None, op_id);
            smooth.materials = mesh.materials.clone();
            smooth.ensure_outward_winding();
            return Ok(smooth);
        }
    }
    Ok(out)
}

