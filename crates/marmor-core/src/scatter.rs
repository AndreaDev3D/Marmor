//! Point distribution (parity backlog N1): Blender's Distribute Points on Faces (random and
//! Poisson disk), Distribute Points in Volume (random and grid) and Mesh to Points, plus the
//! instance orientation helpers (`align` to a normal, random rotation and scale).
//!
//! Every result is deterministic for a given seed: the generator is [`Rng`] (integer state) and
//! points are produced in a fixed order.

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::sampling::{MeshSampler, Rng};
use crate::hash::HashMap;
use std::collections::BTreeMap;

/// Most points one call may return.
pub const MAX_POINTS: usize = 100_000;

/// A distributed point with its normal and the face it lies on (`usize::MAX` for volume points).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrientedPoint {
    pub pos: Vec3,
    pub normal: Vec3,
    pub face: usize,
}

/// Surface distribution method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceMode {
    /// Independent uniform points (by area).
    Random,
    /// Random points no closer than `min_dist` to each other (Blender's Poisson Disk).
    Poisson,
}

impl SurfaceMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "random" => Ok(Self::Random),
            "poisson" | "poisson_disk" | "blue" => Ok(Self::Poisson),
            o => Err(format!("unknown scatter mode '{o}' (use \"random\" or \"poisson\")")),
        }
    }
}

/// Options for [`scatter_surface`].
#[derive(Debug, Clone)]
pub struct SurfaceOpts {
    /// Exact number of points (random) or the target (poisson). One of `count` / `density`.
    pub count: Option<usize>,
    /// Points per unit area.
    pub density: Option<f64>,
    pub mode: SurfaceMode,
    /// Minimum distance between points (poisson). `None` picks one from the count.
    pub min_dist: Option<f64>,
    pub seed: f64,
    /// Faces to distribute on (`None` = all).
    pub faces: Option<Vec<bool>>,
    /// Use the smooth (interpolated vertex) normal instead of the face normal.
    pub smooth_normals: bool,
}

/// Distribute points on the surface. `weight(point, normal)` returns a density factor in
/// `0..=1` for each candidate (Blender's Density Factor); points are kept with that probability.
pub fn scatter_surface(
    mesh: &PolyMesh,
    o: &SurfaceOpts,
    mut weight: impl FnMut(Vec3, Vec3) -> Result<f64, String>,
) -> Result<Vec<OrientedPoint>, String> {
    let sampler = MeshSampler::with_faces(mesh, o.faces.as_deref());
    let area = sampler.area();
    if area <= 0.0 {
        return Err(if o.faces.is_some() { "the selection has no faces with area".into() } else { "the part has no surface area".into() });
    }
    let target = match (o.count, o.density) {
        (Some(n), None) => n,
        (None, Some(d)) => {
            if !d.is_finite() || d < 0.0 {
                return Err(format!("density must be >= 0 (got {d})"));
            }
            let n = (d * area).round();
            if n > MAX_POINTS as f64 {
                return Err(format!("density {d} over area {area:.4} gives {n} points (at most {MAX_POINTS}); lower it"));
            }
            n as usize
        }
        _ => return Err("give a point count n or density=, not both".into()),
    };
    if target > MAX_POINTS {
        return Err(format!("{target} points requested (at most {MAX_POINTS})"));
    }
    let mut rng = Rng::new(o.seed, 0x5CA7);
    let pick = |sp: crate::sampling::SurfacePoint| OrientedPoint {
        pos: sp.point,
        normal: if o.smooth_normals { sp.smooth_normal } else { sp.normal },
        face: sp.face,
    };
    match o.mode {
        SurfaceMode::Random => {
            let mut out = Vec::with_capacity(target);
            let max_tries = target.saturating_mul(64).max(1024);
            let mut tries = 0usize;
            while out.len() < target && tries < max_tries {
                tries += 1;
                let Some(sp) = sampler.sample(&mut rng) else { break };
                let p = pick(sp);
                let w = weight(p.pos, p.normal)?;
                if w >= 1.0 || (w > 0.0 && rng.next_f64() < w) {
                    out.push(p);
                }
            }
            Ok(out)
        }
        SurfaceMode::Poisson => {
            let r = match o.min_dist {
                Some(r) if r.is_finite() && r > 0.0 => r,
                Some(r) => return Err(format!("min_dist must be > 0 (got {r})")),
                // Dart throwing fills about 0.7 * area / r^2 points before it saturates; aim at
                // twice the target so the target is reached.
                None if target > 0 => (0.35 * area / target as f64).sqrt(),
                None => return Ok(Vec::new()),
            };
            let max_fill = (area / (r * r) * 1.2).ceil() as usize + 16;
            let cap = if o.count.is_some() { target } else { usize::MAX };
            // Candidates: enough random darts to saturate the disk packing (or the density).
            let candidates = match o.count {
                Some(_) => max_fill.saturating_mul(12).clamp(256, 400_000),
                None => target.min(400_000),
            };
            let mut grid: HashMap<(i64, i64, i64), Vec<Vec3>> = HashMap::default();
            let key = |p: Vec3| ((p.x / r).floor() as i64, (p.y / r).floor() as i64, (p.z / r).floor() as i64);
            let mut out = Vec::new();
            for _ in 0..candidates {
                if out.len() >= cap {
                    break;
                }
                let Some(sp) = sampler.sample(&mut rng) else { break };
                let p = pick(sp);
                let (kx, ky, kz) = key(p.pos);
                let mut clear = true;
                'scan: for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            if let Some(list) = grid.get(&(kx + dx, ky + dy, kz + dz)) {
                                if list.iter().any(|q| (*q - p.pos).len_sq() < r * r) {
                                    clear = false;
                                    break 'scan;
                                }
                            }
                        }
                    }
                }
                if !clear {
                    continue;
                }
                let w = weight(p.pos, p.normal)?;
                if !(w >= 1.0 || (w > 0.0 && rng.next_f64() < w)) {
                    continue;
                }
                grid.entry((kx, ky, kz)).or_default().push(p.pos);
                out.push(p);
            }
            Ok(out)
        }
    }
}

/// Volume distribution method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeMode {
    Random,
    Grid,
}

impl VolumeMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "random" => Ok(Self::Random),
            "grid" => Ok(Self::Grid),
            o => Err(format!("unknown scatter_volume mode '{o}' (use \"random\" or \"grid\")")),
        }
    }
}

/// Options for [`scatter_volume`].
#[derive(Debug, Clone)]
pub struct VolumeOpts {
    pub mode: VolumeMode,
    /// Random: exact count. Grid: unused.
    pub count: Option<usize>,
    /// Random: points per unit volume (instead of `count`).
    pub density: Option<f64>,
    /// Grid: spacing between grid points.
    pub spacing: Option<f64>,
    pub seed: f64,
}

/// Distribute points inside a closed part. Normals of the returned points are `+Z`.
pub fn scatter_volume(mesh: &PolyMesh, o: &VolumeOpts) -> Result<Vec<OrientedPoint>, String> {
    if mesh.surface {
        return Err("needs a closed solid (this part is an open surface); thicken() it first".into());
    }
    let sampler = MeshSampler::new(mesh);
    let bb = mesh.aabb();
    let size = bb.size();
    if !(size.x > 0.0 && size.y > 0.0 && size.z > 0.0) {
        return Err("the part has no volume".into());
    }
    let vol = mesh.signed_volume().abs();
    let mk = |p: Vec3| OrientedPoint { pos: p, normal: Vec3::Z, face: usize::MAX };
    match o.mode {
        VolumeMode::Random => {
            let n = match (o.count, o.density) {
                (Some(n), None) => n,
                (None, Some(d)) if d.is_finite() && d >= 0.0 => {
                    let n = (d * vol).round();
                    if n > MAX_POINTS as f64 {
                        return Err(format!("density {d} over volume {vol:.4} gives {n} points (at most {MAX_POINTS})"));
                    }
                    n as usize
                }
                (None, Some(d)) => return Err(format!("density must be >= 0 (got {d})")),
                _ => return Err("give a point count n or density=, not both".into()),
            };
            if n > MAX_POINTS {
                return Err(format!("{n} points requested (at most {MAX_POINTS})"));
            }
            let mut rng = Rng::new(o.seed, 0x701E);
            let mut out = Vec::with_capacity(n);
            let mut lines = 0usize;
            // Uniform in the volume: a random line along x (kept with probability inside length /
            // box length), then a uniform point on its inside intervals.
            while out.len() < n {
                lines += 1;
                if lines > n.saturating_mul(4096).max(100_000) {
                    return Err("could not place points inside the part (is it closed?)".into());
                }
                let y = rng.range(bb.min.y, bb.max.y);
                let z = rng.range(bb.min.z, bb.max.z);
                let xs = sampler.crossings_x(y, z);
                let spans = inside_spans(&xs);
                let total: f64 = spans.iter().map(|(a, b)| b - a).sum();
                if total <= 0.0 || rng.next_f64() * size.x >= total {
                    continue;
                }
                let mut t = rng.next_f64() * total;
                for (a, b) in &spans {
                    if t <= b - a {
                        out.push(mk(Vec3::new(a + t, y, z)));
                        break;
                    }
                    t -= b - a;
                }
            }
            Ok(out)
        }
        VolumeMode::Grid => {
            let h = match o.spacing {
                Some(h) if h.is_finite() && h > 0.0 => h,
                Some(h) => return Err(format!("spacing must be > 0 (got {h})")),
                None => return Err("grid mode needs spacing=".into()),
            };
            // (a side that is a multiple of the spacing up to rounding counts as one)
            let cnt = |s: f64| (s / h + 1e-9).floor() as usize + 1;
            let (nx, ny, nz) = (cnt(size.x), cnt(size.y), cnt(size.z));
            if (nx as f64) * (ny as f64) * (nz as f64) > 50.0 * MAX_POINTS as f64 {
                return Err(format!("spacing {h} gives a {nx}x{ny}x{nz} grid; use a larger spacing"));
            }
            // Centre the lattice in the bounding box. Rule: points inside the part or on its
            // surface (within 1e-8 of the part size) are kept, so a box whose sides are a
            // multiple of the spacing keeps its boundary layers on every side, as Blender's grid
            // does for a box centred on its origin.
            let off = |lo: f64, s: f64, n: usize| lo + 0.5 * (s - (n - 1) as f64 * h);
            let (x0, y0, z0) = (off(bb.min.x, size.x, nx), off(bb.min.y, size.y, ny), off(bb.min.z, size.z, nz));
            let tol = 1e-8 * size.len();
            let mut out = Vec::new();
            for k in 0..nz {
                let z = z0 + k as f64 * h;
                for j in 0..ny {
                    let y = y0 + j as f64 * h;
                    // The crossing line is nudged by ~3e-9 of the size, less than `tol`: only
                    // points within `tol` of the surface can be misjudged, and those are kept by
                    // the distance test.
                    let spans = inside_spans(&sampler.crossings_x(y, z));
                    for i in 0..nx {
                        let x = x0 + i as f64 * h;
                        let p = Vec3::new(x, y, z);
                        let keep = spans.iter().any(|(a, b)| x > *a && x < *b) || sampler.closest(p).is_some_and(|c| (c.point - p).len() <= tol);
                        if keep {
                            out.push(mk(Vec3::new(x, y, z)));
                            if out.len() > MAX_POINTS {
                                return Err(format!("spacing {h} gives more than {MAX_POINTS} points; use a larger spacing"));
                            }
                        }
                    }
                }
            }
            Ok(out)
        }
    }
}

/// Pair sorted crossings into inside intervals.
fn inside_spans(xs: &[f64]) -> Vec<(f64, f64)> {
    xs.chunks_exact(2).map(|c| (c[0], c[1])).filter(|(a, b)| b > a).collect()
}

/// Which elements [`points_of`] returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Element {
    Verts,
    Edges,
    Faces,
}

impl Element {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "verts" | "vertices" | "points" | "vert" => Ok(Self::Verts),
            "edges" | "edge" => Ok(Self::Edges),
            "faces" | "face" => Ok(Self::Faces),
            o => Err(format!("unknown element '{o}' (use \"verts\", \"edges\" or \"faces\")")),
        }
    }
}

/// Mesh to Points: vertex positions (with vertex normals), edge midpoints (with the mean normal
/// of the edge's faces) or face centroids (with face normals), in index order. `mask` (per
/// element: per vertex, per sorted edge or per face) limits the result.
pub fn points_of(mesh: &PolyMesh, el: Element, mask: Option<&[bool]>) -> Vec<OrientedPoint> {
    let keep = |i: usize| mask.is_none_or(|m| m.get(i).copied().unwrap_or(false));
    let fnormals: Vec<Vec3> = (0..mesh.faces.len()).map(|f| mesh.face_normal(f)).collect();
    match el {
        Element::Faces => (0..mesh.faces.len())
            .filter(|&f| keep(f))
            .map(|f| OrientedPoint { pos: mesh.face_centroid(f), normal: fnormals[f], face: f })
            .collect(),
        Element::Verts => {
            let mut vn = vec![Vec3::ZERO; mesh.verts.len()];
            for (f, face) in mesh.faces.iter().enumerate() {
                let w = mesh.face_area(f);
                for &v in &face.verts {
                    if v < vn.len() {
                        vn[v] += fnormals[f] * w;
                    }
                }
            }
            (0..mesh.verts.len())
                .filter(|&v| keep(v))
                .map(|v| OrientedPoint { pos: mesh.verts[v], normal: vn[v].normalized(), face: usize::MAX })
                .collect()
        }
        Element::Edges => {
            let edges = sorted_edges(mesh);
            edges
                .iter()
                .enumerate()
                .filter(|(i, _)| keep(*i))
                .map(|(_, ((a, b), fs))| {
                    let n = fs.iter().fold(Vec3::ZERO, |acc, &f| acc + fnormals[f]).normalized();
                    OrientedPoint { pos: (mesh.verts[*a] + mesh.verts[*b]) * 0.5, normal: n, face: fs.first().copied().unwrap_or(usize::MAX) }
                })
                .collect()
        }
    }
}

/// The mesh's edges (sorted vertex pairs, in sorted order) with their faces.
pub fn sorted_edges(mesh: &PolyMesh) -> Vec<((usize, usize), Vec<usize>)> {
    let mut map: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (f, face) in mesh.faces.iter().enumerate() {
        let n = face.verts.len();
        for i in 0..n {
            map.entry(edge_key(face.verts[i], face.verts[(i + 1) % n])).or_default().push(f);
        }
    }
    map.into_iter().collect()
}

/// Euler XYZ angles in degrees (Marmor's `rot=` convention, `R = Rz * Ry * Rx`) of a rotation
/// matrix given by rows.
pub fn euler_xyz_deg(r: &[[f64; 3]; 3]) -> Vec3 {
    let sy = (-r[2][0]).clamp(-1.0, 1.0);
    let ry = sy.fasin();
    let (rx, rz) = if sy.abs() < 1.0 - 1e-9 {
        (r[2][1].fatan2(r[2][2]), r[1][0].fatan2(r[0][0]))
    } else {
        // Gimbal lock: put all of the roll into x.
        ((-r[1][2]).fatan2(r[1][1]), 0.0)
    };
    Vec3::new(rx.to_degrees(), ry.to_degrees(), rz.to_degrees())
}

/// Per-instance random rotation and scale (Blender's Rotate / Scale Instances with a random
/// value), deterministic by seed.
#[derive(Debug, Clone, Copy)]
pub struct InstanceJitter {
    /// Max random rotation in degrees about the instance's local x, y, z (uniform in `±r`).
    pub rot: Vec3,
    /// Uniform scale factor range.
    pub scale: (f64, f64),
    pub seed: f64,
}

impl InstanceJitter {
    /// `(rotation matrix, scale factor)` for instance `i`.
    pub fn sample(&self, i: usize) -> ([[f64; 3]; 3], f64) {
        let mut rng = Rng::new(self.seed, 0x1A57_0000 ^ (i as u64).wrapping_mul(0x9E37_79B9));
        let mut a = [0.0; 3];
        for (k, r) in [self.rot.x, self.rot.y, self.rot.z].into_iter().enumerate() {
            a[k] = if r != 0.0 { rng.range(-r, r) } else { 0.0 };
        }
        let s = if self.scale.0 != self.scale.1 { rng.range(self.scale.0, self.scale.1) } else { self.scale.0 };
        (Vec3::euler_xyz_deg_matrix(a[0], a[1], a[2]), s)
    }
}

/// The instance transform `p' = A * J * R * (s * j * p) + t`: the instance's own Euler rotation
/// `rot_deg` and scale first, then the random jitter about its local axes, then the alignment of
/// local `+Z` to `normal` (if any), then the translation to `at`.
pub fn instance_trs(at: Vec3, normal: Option<Vec3>, rot_deg: Vec3, scale: Vec3, jitter: Option<(&InstanceJitter, usize)>) -> Option<crate::instancing::Trs> {
    use crate::sampling::{align_z_to, mat_mul};
    let r = Vec3::euler_xyz_deg_matrix(rot_deg.x, rot_deg.y, rot_deg.z);
    let (j, js) = match jitter {
        Some((jt, i)) => jt.sample(i),
        None => (Vec3::euler_xyz_deg_matrix(0.0, 0.0, 0.0), 1.0),
    };
    let a = normal.map(align_z_to).unwrap_or(Vec3::euler_xyz_deg_matrix(0.0, 0.0, 0.0));
    let rot = mat_mul(&a, &mat_mul(&j, &r));
    let s = scale * js;
    let l = [
        [rot[0][0] * s.x, rot[0][1] * s.y, rot[0][2] * s.z],
        [rot[1][0] * s.x, rot[1][1] * s.y, rot[1][2] * s.z],
        [rot[2][0] * s.x, rot[2][1] * s.y, rot[2][2] * s.z],
    ];
    crate::instancing::Trs::from_mat3_translation(l, at)
}
