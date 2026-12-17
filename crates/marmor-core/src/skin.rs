//! `skin(points, edges, radii)`: a watertight solid around a branching graph of points (parity
//! backlog G9, Blender's Skin modifier).
//!
//! Every edge becomes a round cone (a capsule whose two end spheres can differ in radius) and every
//! point without an edge a sphere; the solid is their union. The union is meshed from its signed
//! distance field on a voxel grid with surface nets, the same dual-contouring scheme `remesh` uses,
//! then each vertex is pulled onto the exact surface (kept inside its voxel). Joints blend where
//! the round cones meet, so branches never need booleans and can never leave a coplanar seam.

use crate::fmath::Fmath;
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use smallvec::smallvec;

/// Options for [`skin`].
#[derive(Debug, Clone)]
pub struct SkinOpts {
    pub points: Vec<Vec3>,
    pub edges: Vec<(usize, usize)>,
    /// One radius per point.
    pub radii: Vec<f64>,
    /// Voxel size; `None` picks a third of the smallest radius, at least 24 and at most 160 voxels
    /// across the shape.
    pub voxel: Option<f64>,
}

/// What [`skin`] built (for the note line).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkinReport {
    pub voxel: f64,
    pub shells: usize,
}

const MAX_CELLS_PER_AXIS: f64 = 160.0;
const MAX_CELLS: usize = 4_500_000;

#[derive(Clone, Copy)]
enum Prim {
    Sphere(Vec3, f64),
    Cone(Vec3, Vec3, f64, f64),
}

impl Prim {
    fn bbox(&self) -> (Vec3, Vec3) {
        match *self {
            Prim::Sphere(c, r) => (c - Vec3::splat(r), c + Vec3::splat(r)),
            Prim::Cone(a, b, r1, r2) => (
                (a - Vec3::splat(r1)).min(b - Vec3::splat(r2)),
                (a + Vec3::splat(r1)).max(b + Vec3::splat(r2)),
            ),
        }
    }

    fn sd(&self, p: Vec3) -> f64 {
        match *self {
            Prim::Sphere(c, r) => (p - c).len() - r,
            Prim::Cone(a, b, r1, r2) => sd_round_cone(p, a, b, r1, r2),
        }
    }
}

/// Exact signed distance to a round cone (Inigo Quilez's formulation).
fn sd_round_cone(p: Vec3, a: Vec3, b: Vec3, r1: f64, r2: f64) -> f64 {
    let ba = b - a;
    let l2 = ba.dot(ba);
    let rr = r1 - r2;
    let a2 = l2 - rr * rr;
    if a2 <= 1e-12 * l2.fmax(1e-300) {
        // One end sphere swallows the other.
        return ((p - a).len() - r1).fmin((p - b).len() - r2);
    }
    let il2 = 1.0 / l2;
    let pa = p - a;
    let y = pa.dot(ba);
    let z = y - l2;
    let x2 = (pa * l2 - ba * y).len_sq();
    let y2 = y * y * l2;
    let z2 = z * z * l2;
    let k = rr.signum() * rr * rr * x2;
    if z.signum() * a2 * z2 > k {
        return (x2 + z2).sqrt() * il2 - r2;
    }
    if y.signum() * a2 * y2 < k {
        return (x2 + y2).sqrt() * il2 - r1;
    }
    ((x2 * a2 * il2).sqrt() + y * rr) * il2 - r1
}

fn field(prims: &[Prim], p: Vec3) -> f64 {
    prims.iter().map(|q| q.sd(p)).fold(f64::INFINITY, f64::fmin)
}

fn gradient(prims: &[Prim], p: Vec3, e: f64) -> Vec3 {
    let dx = field(prims, p + Vec3::new(e, 0.0, 0.0)) - field(prims, p - Vec3::new(e, 0.0, 0.0));
    let dy = field(prims, p + Vec3::new(0.0, e, 0.0)) - field(prims, p - Vec3::new(0.0, e, 0.0));
    let dz = field(prims, p + Vec3::new(0.0, 0.0, e)) - field(prims, p - Vec3::new(0.0, 0.0, e));
    Vec3::new(dx, dy, dz) / (2.0 * e)
}

/// Validates the graph and builds the primitives.
fn primitives(o: &SkinOpts) -> Result<Vec<Prim>, String> {
    let n = o.points.len();
    if n == 0 {
        return Err("skin: needs at least one point".into());
    }
    if o.radii.len() != n {
        return Err(format!("skin: {} radii for {} points (give one radius, or one per point)", o.radii.len(), n));
    }
    for (i, p) in o.points.iter().enumerate() {
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return Err(format!("skin: point {i} is not finite"));
        }
    }
    for (i, &r) in o.radii.iter().enumerate() {
        if !r.is_finite() || r <= 0.0 {
            return Err(format!("skin: radius {i} must be > 0 (got {r})"));
        }
    }
    let mut used = vec![false; n];
    let mut prims = Vec::new();
    for &(a, b) in &o.edges {
        if a >= n || b >= n {
            return Err(format!("skin: edge ({a}, {b}) names a point that does not exist (there are {n} points)"));
        }
        if a == b {
            return Err(format!("skin: edge ({a}, {b}) joins a point to itself"));
        }
        used[a] = true;
        used[b] = true;
        let (pa, pb) = (o.points[a], o.points[b]);
        if (pb - pa).len() <= 1e-12 {
            prims.push(Prim::Sphere(pa, o.radii[a].fmax(o.radii[b])));
        } else {
            prims.push(Prim::Cone(pa, pb, o.radii[a], o.radii[b]));
        }
    }
    for (i, &u) in used.iter().enumerate() {
        if !u {
            prims.push(Prim::Sphere(o.points[i], o.radii[i]));
        }
    }
    Ok(prims)
}

/// Builds the skin solid. Faces are tagged `skin`.
pub fn skin(o: &SkinOpts, op_id: u32) -> Result<(PolyMesh, SkinReport), String> {
    let prims = primitives(o)?;
    let mut lo = Vec3::splat(f64::INFINITY);
    let mut hi = Vec3::splat(f64::NEG_INFINITY);
    for q in &prims {
        let (a, b) = q.bbox();
        lo = lo.min(a);
        hi = hi.max(b);
    }
    let size = hi - lo;
    let max_axis = size.x.fmax(size.y).fmax(size.z);
    let r_min = o.radii.iter().copied().fold(f64::INFINITY, f64::fmin);
    let mut h = match o.voxel {
        Some(v) => {
            if !v.is_finite() || v <= 0.0 {
                return Err(format!("skin: voxel must be > 0 (got {v})"));
            }
            v
        }
        // A third of the thinnest radius, and at least 24 voxels across the whole shape.
        None => (r_min / 3.0).fmin(max_axis / 24.0),
    };
    let floor_h = max_axis / MAX_CELLS_PER_AXIS;
    if h < floor_h {
        if o.voxel.is_some() {
            return Err(format!(
                "skin: voxel={h} needs more than {MAX_CELLS_PER_AXIS} voxels across the {max_axis:.4} wide shape; use voxel >= {floor_h:.4}"
            ));
        }
        h = floor_h;
    }
    let mut last_err = String::new();
    // Try the chosen voxel, then finer ones if the first grid pinches thin features.
    for attempt in 0..3 {
        let hh = h / (1u32 << attempt) as f64;
        if attempt > 0 && hh < floor_h * 0.999 / 2.0 {
            break;
        }
        match mesh_field(&prims, lo, hi, hh, op_id) {
            Ok(m) => {
                let inv = MeshInvariants::compute(&m);
                return Ok((m, SkinReport { voxel: hh, shells: inv.components }));
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

fn mesh_field(prims: &[Prim], lo: Vec3, hi: Vec3, h: f64, op_id: u32) -> Result<PolyMesh, String> {
    let origin = lo - Vec3::splat(2.0 * h);
    let span = hi - lo + Vec3::splat(4.0 * h);
    let nx = (span.x / h).ceil() as usize + 1;
    let ny = (span.y / h).ceil() as usize + 1;
    let nz = (span.z / h).ceil() as usize + 1;
    if nx.saturating_mul(ny).saturating_mul(nz) > MAX_CELLS {
        return Err(format!("skin: a {nx}x{ny}x{nz} voxel grid is too large; use a larger voxel"));
    }
    let idx = |x: usize, y: usize, z: usize| (z * ny + y) * nx + x;
    let pos = |x: usize, y: usize, z: usize| origin + Vec3::new(x as f64 * h, y as f64 * h, z as f64 * h);
    let mut val = vec![f64::INFINITY; nx * ny * nz];
    for q in prims {
        let (a, b) = q.bbox();
        let cell = |v: f64, o: f64, n: usize, up: bool| -> usize {
            let t = (v - o) / h;
            let i = if up { t.ceil() + 2.0 } else { t.floor() - 2.0 };
            (i.fmax(0.0) as usize).min(n - 1)
        };
        let (x0, x1) = (cell(a.x, origin.x, nx, false), cell(b.x, origin.x, nx, true));
        let (y0, y1) = (cell(a.y, origin.y, ny, false), cell(b.y, origin.y, ny, true));
        let (z0, z1) = (cell(a.z, origin.z, nz, false), cell(b.z, origin.z, nz, true));
        for z in z0..=z1 {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let i = idx(x, y, z);
                    let d = q.sd(pos(x, y, z));
                    if d < val[i] {
                        val[i] = d;
                    }
                }
            }
        }
    }
    // Keep the surface off grid points so every crossing is strict.
    let eps = 1e-7 * h;
    for v in val.iter_mut() {
        if v.abs() < eps {
            *v = eps;
        }
    }
    let mut inside: Vec<bool> = val.iter().map(|&v| v < 0.0).collect();
    // Outer layer of the grid is always outside (the margin is two voxels).
    // Remove ambiguous cells: where a cell's inside (or outside) corners are not connected along
    // cube edges, surface nets would join two sheets at one vertex; fill the cell instead.
    const CUBE_EDGES: [(usize, usize); 12] = [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];
    let corner = |x: usize, y: usize, z: usize, c: usize| idx(x + (c & 1), y + ((c >> 1) & 1), z + ((c >> 2) & 1));
    let connected = |mask: u8, want: bool| -> bool {
        let members: Vec<usize> = (0..8).filter(|&c| ((mask >> c) & 1 == 1) == want).collect();
        if members.len() <= 1 {
            return true;
        }
        let mut seen = 1u8 << members[0];
        loop {
            let mut grew = false;
            for &(a, b) in &CUBE_EDGES {
                let (ia, ib) = (((mask >> a) & 1 == 1) == want, ((mask >> b) & 1 == 1) == want);
                if !(ia && ib) {
                    continue;
                }
                let (sa, sb) = ((seen >> a) & 1 == 1, (seen >> b) & 1 == 1);
                if sa != sb {
                    seen |= (1 << a) | (1 << b);
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        members.iter().all(|&c| (seen >> c) & 1 == 1)
    };
    for _pass in 0..8 {
        let mut changed = false;
        for z in 1..nz - 2 {
            for y in 1..ny - 2 {
                for x in 1..nx - 2 {
                    let mut mask = 0u8;
                    for c in 0..8 {
                        if inside[corner(x, y, z, c)] {
                            mask |= 1 << c;
                        }
                    }
                    if mask == 0 || mask == 255 {
                        continue;
                    }
                    if !connected(mask, true) || !connected(mask, false) {
                        for c in 0..8 {
                            let i = corner(x, y, z, c);
                            if !inside[i] {
                                inside[i] = true;
                                val[i] = -eps;
                            }
                        }
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut out = PolyMesh::new();
    let mut cell_vert = vec![u32::MAX; nx * ny * nz];
    for z in 0..nz - 1 {
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                let mut mask = 0u8;
                for c in 0..8 {
                    if inside[corner(x, y, z, c)] {
                        mask |= 1 << c;
                    }
                }
                if mask == 0 || mask == 255 {
                    continue;
                }
                let mut sum = Vec3::ZERO;
                let mut cnt = 0usize;
                for &(a, b) in &CUBE_EDGES {
                    if ((mask >> a) & 1) == ((mask >> b) & 1) {
                        continue;
                    }
                    let (ia, ib) = (corner(x, y, z, a), corner(x, y, z, b));
                    let pa = pos(x + (a & 1), y + ((a >> 1) & 1), z + ((a >> 2) & 1));
                    let pb = pos(x + (b & 1), y + ((b >> 1) & 1), z + ((b >> 2) & 1));
                    let (va, vb) = (val[ia], val[ib]);
                    let t = if va.is_finite() && vb.is_finite() && (va - vb).abs() > 1e-300 { (va / (va - vb)).clamp(0.0, 1.0) } else { 0.5 };
                    sum += pa + (pb - pa) * t;
                    cnt += 1;
                }
                let mut p = sum / cnt as f64;
                // Pull onto the exact surface, staying inside the cell.
                let cmin = pos(x, y, z);
                let cmax = cmin + Vec3::splat(h);
                for _ in 0..4 {
                    let f = field(prims, p);
                    if f.abs() < 1e-9 * h {
                        break;
                    }
                    let g = gradient(prims, p, h * 1e-3);
                    let g2 = g.len_sq();
                    if g2 < 1e-12 {
                        break;
                    }
                    p = (p - g * (f / g2)).max(cmin).min(cmax);
                }
                cell_vert[idx(x, y, z)] = out.add_vert(p) as u32;
            }
        }
    }
    let quad = |out: &mut PolyMesh, v: [u32; 4], flip: bool| {
        let q = if flip { [v[0], v[3], v[2], v[1]] } else { v };
        out.add_face(smallvec![q[0] as usize, q[1] as usize, q[2] as usize, q[3] as usize], op_id, Some("skin"));
    };
    for z in 1..nz - 1 {
        for y in 1..ny - 1 {
            for x in 1..nx - 1 {
                let s0 = inside[idx(x, y, z)];
                if s0 != inside[idx(x + 1, y, z)] {
                    let v = [cell_vert[idx(x, y - 1, z - 1)], cell_vert[idx(x, y, z - 1)], cell_vert[idx(x, y, z)], cell_vert[idx(x, y - 1, z)]];
                    if v.iter().all(|&i| i != u32::MAX) {
                        quad(&mut out, v, !s0);
                    }
                }
                if s0 != inside[idx(x, y + 1, z)] {
                    let v = [cell_vert[idx(x - 1, y, z - 1)], cell_vert[idx(x - 1, y, z)], cell_vert[idx(x, y, z)], cell_vert[idx(x, y, z - 1)]];
                    if v.iter().all(|&i| i != u32::MAX) {
                        quad(&mut out, v, !s0);
                    }
                }
                if s0 != inside[idx(x, y, z + 1)] {
                    let v = [cell_vert[idx(x - 1, y - 1, z)], cell_vert[idx(x, y - 1, z)], cell_vert[idx(x, y, z)], cell_vert[idx(x - 1, y, z)]];
                    if v.iter().all(|&i| i != u32::MAX) {
                        quad(&mut out, v, !s0);
                    }
                }
            }
        }
    }
    if out.faces.is_empty() {
        return Err("skin: the shape is thinner than one voxel; use a smaller voxel".into());
    }
    out.ensure_outward_winding();
    let inv = MeshInvariants::compute(&out);
    if !inv.is_valid_solid() {
        return Err(format!(
            "skin: the voxel grid (voxel {h:.4}) could not mesh this graph cleanly (NM={}, B={}); use a smaller voxel",
            inv.non_manifold_edges, inv.boundary_edges
        ));
    }
    use crate::boolean::{check_self_intersections_with_witness, OverlapCheck, SELF_INTERSECTION_BUDGET};
    if let (OverlapCheck::Overlap, w) = check_self_intersections_with_witness(&out, SELF_INTERSECTION_BUDGET) {
        let at = w.map(|p| format!(" near ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)).unwrap_or_default();
        return Err(format!("skin: the meshed surface passes through itself{at}; use a smaller voxel"));
    }
    Ok(out)
}
