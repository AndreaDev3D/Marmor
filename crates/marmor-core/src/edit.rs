//! Edit-mode vertex tools on a selection of faces, edges or vertices: `transform` (move, rotate,
//! scale about a pivot, optionally in the selection's normal frame) with Blender-style
//! proportional falloff, `shear`, `push_pull`, `shrink_fatten`, `merge` / `collapse` and `hook`.
//!
//! Every tool only moves vertices (merges also weld them). The result is re-checked: faces keep
//! their corners even when bent out of plane (as in Blender); only a face folded over or
//! self-crossing is split into triangles; collapsed faces are dropped, and the mesh must stay
//! watertight, manifold, outward-wound and free of self-intersections, or the tool fails with a
//! clear message. The input is never modified.

use crate::fmath::Fmath;
use crate::boolean::{check_self_intersections_with_witness, OverlapCheck, SELF_INTERSECTION_BUDGET};
use crate::invariants::MeshInvariants;
use crate::math::Vec3;
use crate::mesh::{Face, PolyMesh};
use crate::selection::VertSelector;
use crate::selector::{EdgeSelector, FaceSelector};
use smallvec::SmallVec;
use crate::hash::HashMap;

/// What a vertex tool acts on: the vertices of the selected faces, of the selected edges, or the
/// selected vertices themselves.
#[derive(Debug, Clone)]
pub enum ElemSel {
    Faces(FaceSelector),
    Edges(EdgeSelector),
    Verts(VertSelector),
}

impl ElemSel {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Faces(_) => "face",
            Self::Edges(_) => "edge",
            Self::Verts(_) => "vertex",
        }
    }

    /// Selected vertex indices (sorted, unique) and the faces the selection is made of (only for
    /// face selections; used for selection normals).
    pub fn resolve(&self, mesh: &PolyMesh) -> (Vec<usize>, Vec<usize>) {
        let mut on = vec![false; mesh.verts.len()];
        let mut faces = Vec::new();
        match self {
            Self::Faces(s) => {
                faces = s.select(mesh);
                for &fi in &faces {
                    for &v in &mesh.faces[fi].verts {
                        on[v] = true;
                    }
                }
            }
            Self::Edges(s) => {
                for (u, v) in s.select(mesh) {
                    on[u] = true;
                    on[v] = true;
                }
            }
            Self::Verts(s) => {
                for v in s.select(mesh) {
                    on[v] = true;
                }
            }
        }
        ((0..on.len()).filter(|&v| on[v]).collect(), faces)
    }
}

/// Where rotation and scaling are centred.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pivot {
    Point(Vec3),
    /// Centre of the selection's bounding box.
    Center,
    /// Mean of the selected vertices (Blender's default "median point").
    Median,
}

impl Pivot {
    pub fn parse_name(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "median" | "median_point" | "mean" => Ok(Self::Median),
            "center" | "centre" | "bbox" | "bounds" | "bounding_box" => Ok(Self::Center),
            "origin" | "world" => Ok(Self::Point(Vec3::ZERO)),
            o => Err(format!("unknown pivot '{o}' (use \"median\", \"center\", \"origin\" or (x,y,z))")),
        }
    }

    fn resolve(self, mesh: &PolyMesh, sel: &[usize]) -> Vec3 {
        match self {
            Self::Point(p) => p,
            Self::Median => {
                let mut s = Vec3::ZERO;
                for &v in sel {
                    s += mesh.verts[v];
                }
                s / sel.len().max(1) as f64
            }
            Self::Center => {
                let mut lo = Vec3::splat(f64::INFINITY);
                let mut hi = Vec3::splat(f64::NEG_INFINITY);
                for &v in sel {
                    lo = lo.min(mesh.verts[v]);
                    hi = hi.max(mesh.verts[v]);
                }
                (lo + hi) * 0.5
            }
        }
    }
}

/// Proportional-editing falloff curve (Blender's names). `t` is `1 - distance / radius`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Falloff {
    Smooth,
    Sphere,
    Root,
    InverseSquare,
    Sharp,
    Linear,
    Constant,
    /// `t` times a per-vertex pseudo-random factor (deterministic).
    Random,
}

impl Falloff {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "smooth" => Ok(Self::Smooth),
            "sphere" => Ok(Self::Sphere),
            "root" => Ok(Self::Root),
            "inverse_square" | "invsquare" | "inv_square" => Ok(Self::InverseSquare),
            "sharp" => Ok(Self::Sharp),
            "linear" | "lin" => Ok(Self::Linear),
            "constant" | "const" => Ok(Self::Constant),
            "random" => Ok(Self::Random),
            o => Err(format!(
                "unknown falloff_type '{o}' (use smooth, sphere, root, inverse_square, sharp, linear, constant or random)"
            )),
        }
    }

    /// Weight for `t = 1 - d / radius` in `0..=1`.
    pub fn weight(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Smooth => 3.0 * t * t - 2.0 * t * t * t,
            Self::Sphere => (2.0 * t - t * t).fmax(0.0).sqrt(),
            Self::Root => t.sqrt(),
            Self::InverseSquare => t * (2.0 - t),
            Self::Sharp => t * t,
            Self::Linear | Self::Random => t,
            Self::Constant => 1.0,
        }
    }
}

/// Proportional editing settings shared by every vertex tool.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prop {
    /// Radius (0 = off).
    pub radius: f64,
    pub curve: Falloff,
    /// Measure the distance over the mesh surface (Blender "Connected Only": geodesic
    /// distance across the faces) instead of straight.
    pub connected: bool,
    /// Ignore distance along this direction (Blender "Projected from View": the view axis).
    pub projected: Option<Vec3>,
}

impl Default for Prop {
    fn default() -> Self {
        Self { radius: 0.0, curve: Falloff::Smooth, connected: false, projected: None }
    }
}

impl Prop {
    pub fn new(radius: f64, curve: Falloff) -> Self {
        Self { radius, curve, connected: false, projected: None }
    }

    fn check(&self, tool: &str) -> Result<(), String> {
        if !self.radius.is_finite() || self.radius < 0.0 {
            return Err(format!("{tool}: falloff must be a distance >= 0 (got {})", self.radius));
        }
        Ok(())
    }
}

/// Axes the move / rotate / scale values are given in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Orient {
    Global,
    /// A frame whose Z axis is the selection's average normal (Blender's "Normal" orientation).
    Normal,
    /// Explicit X, Y and Z axes (any of Blender's orientations: Local, Gimbal, View, Cursor or
    /// a custom matrix, written out as its three axis directions).
    Axes([Vec3; 3]),
}

#[derive(Debug, Clone)]
pub struct TransformOpts {
    pub translate: Vec3,
    pub rot_deg: Vec3,
    pub scale: Vec3,
    pub pivot: Pivot,
    /// Proportional editing (radius 0 = off).
    pub prop: Prop,
    pub orient: Orient,
    /// Mesh symmetry editing (Blender's Mirror X / Y / Z): the vertex mirrored across each
    /// enabled axis plane follows with the mirrored motion; vertices on the plane stay on it.
    pub mirror: [bool; 3],
}

impl Default for TransformOpts {
    fn default() -> Self {
        Self {
            translate: Vec3::ZERO,
            rot_deg: Vec3::ZERO,
            scale: Vec3::splat(1.0),
            pivot: Pivot::Median,
            prop: Prop::default(),
            orient: Orient::Global,
            mirror: [false; 3],
        }
    }
}

/// What an edit did, for the observation note.
#[derive(Debug, Clone, Default)]
pub struct EditStats {
    /// Vertices in the selection.
    pub selected: usize,
    /// Unselected vertices moved by the falloff.
    pub influenced: usize,
    /// Faces that folded over or crossed themselves and were split into triangles.
    pub triangulated: usize,
    /// Vertices removed by merging.
    pub merged: usize,
    /// Selected vertices that found no target surface (`snap`).
    pub missed: usize,
}

impl EditStats {
    pub fn summary(&self, tool: &str) -> String {
        let mut s = format!("{tool}: {} verts", self.selected);
        if self.influenced > 0 {
            s.push_str(&format!(" +{} by falloff", self.influenced));
        }
        if self.merged > 0 {
            s.push_str(&format!(", merged {}", self.merged));
        }
        if self.missed > 0 {
            s.push_str(&format!(", {} missed the target", self.missed));
        }
        if self.triangulated > 0 {
            s.push_str(&format!(", {} folded faces triangulated", self.triangulated));
        }
        s
    }
}

// ---------------------------------------------------------------------------------------------
// Small rotation helpers
// ---------------------------------------------------------------------------------------------

type Mat3 = [[f64; 3]; 3];

const IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Axis and angle (radians) of a rotation matrix.
fn axis_angle(m: &Mat3) -> (Vec3, f64) {
    let tr = m[0][0] + m[1][1] + m[2][2];
    let cos = ((tr - 1.0) * 0.5).clamp(-1.0, 1.0);
    let angle = cos.facos();
    if angle < 1e-12 {
        return (Vec3::Z, 0.0);
    }
    let v = Vec3::new(m[2][1] - m[1][2], m[0][2] - m[2][0], m[1][0] - m[0][1]);
    if v.len() > 1e-9 {
        return (v.normalized(), angle);
    }
    // angle ~ pi: axis from the largest diagonal entry of (M + I) / 2.
    let d = [(m[0][0] + 1.0) * 0.5, (m[1][1] + 1.0) * 0.5, (m[2][2] + 1.0) * 0.5];
    let axis = if d[0] >= d[1] && d[0] >= d[2] {
        let x = d[0].fmax(0.0).sqrt();
        Vec3::new(x, m[0][1] / (2.0 * x), m[0][2] / (2.0 * x))
    } else if d[1] >= d[2] {
        let y = d[1].fmax(0.0).sqrt();
        Vec3::new(m[0][1] / (2.0 * y), y, m[1][2] / (2.0 * y))
    } else {
        let z = d[2].fmax(0.0).sqrt();
        Vec3::new(m[0][2] / (2.0 * z), m[1][2] / (2.0 * z), z)
    };
    (axis.normalized(), angle)
}

/// Rodrigues rotation matrix.
fn rot_matrix(axis: Vec3, angle: f64) -> Mat3 {
    if angle.abs() < 1e-15 {
        return IDENTITY;
    }
    let (s, c) = angle.fsin_cos();
    let t = 1.0 - c;
    let (x, y, z) = (axis.x, axis.y, axis.z);
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}

/// Orthonormal frame `(t, b, n)` with `n` the given direction (deterministic tangent choice).
fn frame_from_normal(n: Vec3) -> (Vec3, Vec3, Vec3) {
    let n = n.normalized();
    let helper = if n.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    // Tangent: horizontal when possible, so a side face's frame has X along the face's width.
    let t = helper.cross(n).normalized();
    let b = n.cross(t);
    (t, b, n)
}

// ---------------------------------------------------------------------------------------------
// Selection geometry
// ---------------------------------------------------------------------------------------------

/// Area-weighted average normal of the selection (selected faces, or faces touching the
/// selected vertices).
fn selection_normal(mesh: &PolyMesh, sel_verts: &[usize], sel_faces: &[usize]) -> Vec3 {
    let mut s = Vec3::ZERO;
    if !sel_faces.is_empty() {
        for &fi in sel_faces {
            s += mesh.face_normal(fi) * mesh.face_area(fi);
        }
    } else {
        let mut on = vec![false; mesh.verts.len()];
        for &v in sel_verts {
            on[v] = true;
        }
        for fi in 0..mesh.faces.len() {
            if mesh.faces[fi].verts.iter().any(|&v| on[v]) {
                s += mesh.face_normal(fi) * mesh.face_area(fi);
            }
        }
    }
    s.normalized()
}

/// Angle-weighted vertex normals, from `faces` only when given (else from every face).
fn vertex_normals(mesh: &PolyMesh, faces: Option<&[usize]>) -> Vec<Vec3> {
    let mut acc = vec![Vec3::ZERO; mesh.verts.len()];
    let mut add = |fi: usize| {
        let n = mesh.face_normal(fi);
        let fv = &mesh.faces[fi].verts;
        let k = fv.len();
        for i in 0..k {
            let p = mesh.verts[fv[i]];
            let a = (mesh.verts[fv[(i + k - 1) % k]] - p).normalized();
            let b = (mesh.verts[fv[(i + 1) % k]] - p).normalized();
            let ang = a.dot(b).clamp(-1.0, 1.0).facos();
            acc[fv[i]] += n * ang;
        }
    };
    match faces {
        Some(fs) => fs.iter().for_each(|&fi| add(fi)),
        None => (0..mesh.faces.len()).for_each(add),
    }
    acc.into_iter().map(Vec3::normalized).collect()
}

/// Per-vertex weights: 1 on the selection; with a radius, unselected vertices within the radius
/// of the nearest selected vertex (straight, or over the surface when `connected`; ignoring the
/// `projected` direction) get `curve.weight(1 - d / radius)`.
pub(crate) fn falloff_weights(mesh: &PolyMesh, sel: &[usize], prop: &Prop) -> Vec<f64> {
    let nv = mesh.verts.len();
    let mut w = vec![0.0; nv];
    for &v in sel {
        w[v] = 1.0;
    }
    let radius = prop.radius;
    if radius <= 0.0 || sel.is_empty() {
        return w;
    }
    let proj: Vec<Vec3> = match prop.projected.map(Vec3::normalized).filter(|d| d.len_sq() > 0.5) {
        Some(d) => mesh.verts.iter().map(|&p| p - d * p.dot(d)).collect(),
        None => mesh.verts.clone(),
    };
    let dist = if prop.connected {
        geodesic_dists(mesh, &proj, sel)
    } else {
        let cell = radius;
        let key = |p: Vec3| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64);
        let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::default();
        for &v in sel {
            grid.entry(key(proj[v])).or_default().push(v);
        }
        let mut dist = vec![f64::INFINITY; nv];
        for (vi, p) in proj.iter().enumerate() {
            let (kx, ky, kz) = key(*p);
            let mut best = f64::INFINITY;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(list) = grid.get(&(kx + dx, ky + dy, kz + dz)) {
                            for &s in list {
                                best = best.fmin((proj[s] - *p).len_sq());
                            }
                        }
                    }
                }
            }
            dist[vi] = best.sqrt();
        }
        dist
    };
    for vi in 0..nv {
        // Blender keeps vertices exactly at the radius (weight 0, or 1 with Constant).
        if w[vi] >= 1.0 || dist[vi] > radius {
            continue;
        }
        let mut x = prop.curve.weight(1.0 - dist[vi] / radius);
        if prop.curve == Falloff::Random {
            x *= unit_hash(vi as u64);
        }
        w[vi] = x;
    }
    w
}

/// Blender's connected-proportional distance (`mesh_transdata_dist_calc`): distances spread
/// from the selection along edges and across faces, where a corner opposite a reached edge
/// takes the unfolded straight-line (geodesic) distance through the face, repeated until
/// nothing improves.
fn geodesic_dists(mesh: &PolyMesh, pos: &[Vec3], sel: &[usize]) -> Vec<f64> {
    let nv = mesh.verts.len();
    let mut adj: Vec<SmallVec<[usize; 6]>> = vec![SmallVec::new(); nv];
    let mut vfaces: Vec<SmallVec<[usize; 6]>> = vec![SmallVec::new(); nv];
    for (fi, f) in mesh.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if a != b && !adj[a].contains(&b) {
                adj[a].push(b);
                adj[b].push(a);
            }
            if !vfaces[a].contains(&fi) {
                vfaces[a].push(fi);
            }
        }
    }
    let mut d = vec![f64::INFINITY; nv];
    for &v in sel {
        d[v] = 0.0;
    }
    // `add(v0, v1, v2)`: improve v0 from v1 along an edge, or from the edge v1-v2 across a face.
    let add = |d: &mut Vec<f64>, v0: usize, v1: usize, v2: Option<usize>| -> bool {
        if d[v0] <= d[v1] {
            return false;
        }
        let d0 = match v2 {
            Some(v2) => {
                if d[v0] <= d[v2] {
                    return false;
                }
                geo_tri(pos[v0], pos[v1], pos[v2], d[v1], d[v2])
            }
            None => d[v1] + (pos[v1] - pos[v0]).len(),
        };
        if d0 < d[v0] {
            d[v0] = d0;
            return true;
        }
        false
    };
    let mut queue: Vec<usize> = sel.to_vec();
    let mut tagged = vec![false; nv];
    let mut passes = 0;
    while !queue.is_empty() && passes <= nv + 1 {
        passes += 1;
        let mut next: Vec<usize> = Vec::new();
        tagged.iter_mut().for_each(|x| *x = false);
        while let Some(v) = queue.pop() {
            for &w in &adj[v] {
                if add(&mut d, w, v, None) && !tagged[w] {
                    tagged[w] = true;
                    next.push(w);
                }
            }
            for &fi in &vfaces[v] {
                let f = &mesh.faces[fi].verts;
                let k = f.len();
                let Some(c) = f.iter().position(|&x| x == v) else { continue };
                for (a, b) in [(v, f[(c + 1) % k]), (f[(c + k - 1) % k], v)] {
                    if !d[a].is_finite() || !d[b].is_finite() {
                        continue;
                    }
                    for &w in f.iter() {
                        if w != a && w != b && add(&mut d, w, a, Some(b)) && !tagged[w] {
                            tagged[w] = true;
                            next.push(w);
                        }
                    }
                }
            }
        }
        queue = next;
    }
    d
}

/// Distance to `v0` across the triangle (v0, v1, v2) given the distances at v1 and v2: the
/// straight line from the virtual source unfolded into the triangle's plane when it crosses
/// the edge v1-v2, otherwise the shorter way through v1 or v2 (Blender's
/// `geodesic_distance_propagate_across_triangle`).
fn geo_tri(v0: Vec3, v1: Vec3, v2: Vec3, d1: f64, d2: f64) -> f64 {
    let v10 = v0 - v1;
    let v12 = v2 - v1;
    if d1 != 0.0 && d2 != 0.0 {
        let d12 = v12.len();
        let n = v12.cross(v10);
        let nl = n.len();
        if d12 > 0.0 && nl > 0.0 {
            let u = v12 * (1.0 / d12);
            let n = n * (1.0 / nl);
            let vv = n.cross(u);
            let p0 = (v10.dot(u), v10.dot(vv).abs());
            let a = 0.5 * (1.0 + (d1 * d1 - d2 * d2) / (d12 * d12));
            let hh = d1 * d1 - a * a * d12 * d12;
            if hh > 0.0 {
                let h = hh.sqrt();
                let s = (a * d12, -h);
                let xi = s.0 + h * (p0.0 - s.0) / (p0.1 + h);
                if (0.0..=d12).contains(&xi) {
                    return ((s.0 - p0.0).powi(2) + (s.1 - p0.1).powi(2)).sqrt();
                }
            }
        }
    }
    (d1 + v10.len()).fmin(d2 + (v0 - v2).len())
}

fn unit_hash(x: u64) -> f64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

fn check_vec(v: Vec3, what: &str) -> Result<(), String> {
    if v.is_finite() {
        Ok(())
    } else {
        Err(format!("{what} must be finite"))
    }
}

// ---------------------------------------------------------------------------------------------
// Result check
// ---------------------------------------------------------------------------------------------

/// Replace the vertex positions of `mesh` with `new_pos` and turn the result into a valid solid:
/// weld vertices that now coincide (merges), drop collapsed faces, split faces that are no
/// longer valid polygons (folded or self-crossing) into triangles, then verify watertight / manifold / outward / no self-intersection.
/// `allow_flip`: the whole part moved rigidly (a mirror may turn it inside out legitimately).
fn finish_edit(
    tool: &str,
    mesh: &PolyMesh,
    new_pos: Vec<Vec3>,
    moved: &[bool],
    allow_flip: bool,
    explicit_merge: bool,
    stats: &mut EditStats,
) -> Result<PolyMesh, String> {
    if new_pos.iter().any(|p| !p.is_finite()) {
        return Err(format!("{tool}: the result has non-finite vertex positions"));
    }
    let bb = mesh.aabb();
    let diag = if bb.is_valid() { bb.size().len().fmax(1e-12) } else { 1.0 };
    let tol = diag * 1e-9;

    // 1. Weld coincident vertices (only needed when a moved vertex lands on another one).
    let nv = new_pos.len();
    let mut remap: Vec<usize> = (0..nv).collect();
    {
        let cell = tol * 4.0;
        let key = |p: Vec3| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64);
        let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::default();
        for (i, p) in new_pos.iter().enumerate() {
            grid.entry(key(*p)).or_default().push(i);
        }
        for (i, p) in new_pos.iter().enumerate() {
            if !moved[i] {
                continue;
            }
            let (kx, ky, kz) = key(*p);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(list) = grid.get(&(kx + dx, ky + dy, kz + dz)) {
                            for &j in list {
                                // Vertices that already coincided (a rip's two sides, a seam)
                                // stay apart unless merged on purpose: only a vertex that lands
                                // on another one welds.
                                if j != i
                                    && (new_pos[j] - *p).len_sq() <= tol * tol
                                    && (explicit_merge || (mesh.verts[j] - mesh.verts[i]).len_sq() > tol * tol)
                                {
                                    // union: map both to the smaller root
                                    let ri = find(&mut remap, i);
                                    let rj = find(&mut remap, j);
                                    if ri != rj {
                                        let (a, b) = if ri < rj { (ri, rj) } else { (rj, ri) };
                                        remap[b] = a;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for i in 0..nv {
            remap[i] = find(&mut remap, i);
        }
    }
    let merged = (0..nv).filter(|&i| remap[i] != i).count();
    stats.merged = merged;

    let mut out = PolyMesh::new();
    out.verts = new_pos;
    out.materials = mesh.materials.clone();
    out.smooth_angle_deg = mesh.smooth_angle_deg;
    out.weighted_normals = mesh.weighted_normals;
    let touched_vert = |v: usize| moved[v];
    let mut triangulated = 0usize;
    for f in &mesh.faces {
        let touched = f.verts.iter().any(|&v| touched_vert(v));
        if !touched {
            out.faces.push(f.clone());
            continue;
        }
        // Remap and split at repeated vertices (a merge can pinch a face into separate loops).
        let has_uv = f.uvs.len() == f.verts.len();
        let corners: Vec<(usize, Option<[f32; 2]>)> = f
            .verts
            .iter()
            .enumerate()
            .map(|(i, &v)| (remap[v], if has_uv { Some(f.uvs[i]) } else { None }))
            .collect();
        for lp in split_loops(corners) {
            if lp.len() < 3 {
                continue;
            }
            let mut nf = Face::new(lp.iter().map(|c| c.0).collect::<SmallVec<[usize; 4]>>(), f.lineage, f.op_id);
            nf.tags = f.tags.clone();
            nf.mat_id = f.mat_id;
            if has_uv {
                nf.uvs = lp.iter().filter_map(|c| c.1).collect();
            }
            let fi = out.faces.len();
            out.faces.push(nf);
            let area = out.face_area(fi);
            if area <= (diag * 1e-7) * (diag * 1e-7) {
                if merged > 0 {
                    // A sliver left by a merge: drop it (the check below decides if that is ok).
                    out.faces.pop();
                    continue;
                }
                return Err(format!(
                    "{tool}: a face collapses to zero area near {} (the selection was squashed flat across it); move less, or merge() the vertices instead",
                    fmt_p(out.face_centroid(fi))
                ));
            }
            // Bent polygons stay as they are (as in Blender); only one that is no longer a valid
            // polygon (folded over or self-crossing) is split into triangles.
            if out.faces[fi].verts.len() > 3 && !crate::validity::polygon_is_valid(&out, fi) {
                let tris = out.triangulate_face_corners(fi);
                let Some(src) = out.faces.pop() else { continue };
                for [a, b, c] in tris {
                    let mut t = Face::new(SmallVec::from_slice(&[src.verts[a], src.verts[b], src.verts[c]]), src.lineage, src.op_id);
                    t.tags = src.tags.clone();
                    t.mat_id = src.mat_id;
                    if src.uvs.len() == src.verts.len() {
                        t.uvs = vec![src.uvs[a], src.uvs[b], src.uvs[c]];
                    }
                    out.faces.push(t);
                }
                triangulated += 1;
            }
        }
    }
    stats.triangulated = triangulated;
    if merged > 0 {
        out.compact_unused_verts();
    }

    if out.faces.is_empty() {
        return Err(format!("{tool}: nothing is left (the whole part collapsed)"));
    }
    out.surface = mesh.surface;
    // Compare with the input: an open surface keeps its open edges (a grid, a masked or ripped
    // part); the edit is refused only when it adds non-manifold or open edges, closes or opens
    // edges without a merge, or breaks a consistent winding.
    let inv0 = MeshInvariants::compute(mesh);
    let mut inv = MeshInvariants::compute(&out);
    let boundary_bad =
        if merged > 0 { inv.boundary_edges > inv0.boundary_edges } else { inv.boundary_edges != inv0.boundary_edges };
    if inv.non_manifold_edges > inv0.non_manifold_edges
        || boundary_bad
        || (inv0.watertight && !inv.watertight)
        || (inv0.consistent_winding && !inv.consistent_winding)
    {
        return Err(format!(
            "{tool}: the {} would tear or pinch the surface (NM {} -> {}, B {} -> {}); merge fewer vertices or move them less",
            if merged > 0 { "merge" } else { "edit" },
            inv0.non_manifold_edges,
            inv.non_manifold_edges,
            inv0.boundary_edges,
            inv.boundary_edges
        ));
    }
    let closed = inv0.watertight && inv0.non_manifold_edges == 0 && inv0.boundary_edges == 0 && !mesh.surface;
    if !closed {
        // An open surface has no volume to check; refuse faces folded back onto a neighbour the
        // input did not have (the self-intersection check below catches the rest).
        if merged == 0 {
            let f0 = crate::validity::folded_edges(mesh);
            let new_folds = crate::validity::folded_edges(&out).into_iter().filter(|e| !f0.contains(e)).count();
            if new_folds > 0 {
                return Err(format!(
                    "{tool}: the surface folds back onto itself ({new_folds} edge(s) folded flat); move less, or use a smaller falloff"
                ));
            }
        }
        return match check_self_intersections_with_witness(&out, SELF_INTERSECTION_BUDGET) {
            (OverlapCheck::Overlap, witness)
                if check_self_intersections_with_witness(mesh, SELF_INTERSECTION_BUDGET).0 != OverlapCheck::Overlap =>
            {
                let at = witness.filter(|p| p.is_finite()).map(|p| format!(" near {}", fmt_p(p))).unwrap_or_default();
                Err(format!("{tool}: the moved surface passes through another part of the surface{at}; move less, or use a smaller falloff"))
            }
            _ => Ok(out),
        };
    }
    let vol = out.signed_volume();
    if vol <= 0.0 {
        if allow_flip && vol < 0.0 {
            // The faces are those of the input, so its marks and corner data turn with them.
            if merged == 0 && triangulated == 0 {
                out.marks = mesh.marks.clone();
                out.attrs = mesh.attrs.clone();
            }
            out.mirror_winding();
            inv = MeshInvariants::compute(&out);
        } else {
            return Err(format!(
                "{tool}: the result is turned inside out (volume {vol:.4}); the selection was pushed through the opposite side"
            ));
        }
    }
    if inv.has_negligible_volume() {
        return Err(format!("{tool}: the result is flat (negligible volume)"));
    }
    match check_self_intersections_with_witness(&out, SELF_INTERSECTION_BUDGET) {
        (OverlapCheck::Overlap, witness) => {
            // Only blame the edit when the input was clean.
            if check_self_intersections_with_witness(mesh, SELF_INTERSECTION_BUDGET).0 != OverlapCheck::Overlap {
                let at = witness.filter(|p| p.is_finite()).map(|p| format!(" near {}", fmt_p(p))).unwrap_or_default();
                return Err(format!(
                    "{tool}: the moved surface passes through another part of the solid{at}; move less, or use a smaller falloff"
                ));
            }
        }
        (OverlapCheck::Clear | OverlapCheck::Unverified, _) => {}
    }
    Ok(out)
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

fn fmt_p(p: Vec3) -> String {
    format!("({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)
}

/// Drop consecutive duplicates and split a corner cycle at repeated vertices into simple loops.
type Corner = (usize, Option<[f32; 2]>);
fn split_loops(mut c: Vec<Corner>) -> Vec<Vec<Corner>> {
    c.dedup_by(|a, b| a.0 == b.0);
    while c.len() > 1 && c.first().map(|x| x.0) == c.last().map(|x| x.0) {
        c.pop();
    }
    let mut out = Vec::new();
    let mut stack: Vec<Corner> = Vec::new();
    for corner in c {
        if let Some(pos) = stack.iter().position(|s| s.0 == corner.0) {
            let lp: Vec<Corner> = stack.drain(pos..).collect();
            out.push(lp);
        }
        stack.push(corner);
    }
    out.push(stack);
    out.retain(|l| l.len() >= 3);
    out
}

fn require_selection(tool: &str, sel: &ElemSel, verts: &[usize]) -> Result<(), String> {
    if verts.is_empty() {
        return Err(format!("{tool}: {} selector matched nothing", sel.kind_name()));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------------------------

/// Move, rotate and scale the selection about a pivot (scale first, then rotate, then move),
/// with optional proportional falloff: unselected vertices within `falloff` of the selection
/// follow with a weight from the falloff curve (move scaled by the weight, rotation angle scaled
/// by the weight, scale factor interpolated from 1).
pub fn transform(mesh: &PolyMesh, sel: &ElemSel, opts: &TransformOpts) -> Result<(PolyMesh, EditStats), String> {
    const TOOL: &str = "transform";
    check_vec(opts.translate, "transform: move")?;
    check_vec(opts.rot_deg, "transform: rot")?;
    check_vec(opts.scale, "transform: scale")?;
    opts.prop.check(TOOL)?;
    if let Pivot::Point(p) = opts.pivot {
        check_vec(p, "transform: pivot")?;
    }
    let (sel_verts, sel_faces) = sel.resolve(mesh);
    require_selection(TOOL, sel, &sel_verts)?;
    let pivot = opts.pivot.resolve(mesh, &sel_verts);
    let (fx, fy, fz) = match opts.orient {
        Orient::Global => (Vec3::X, Vec3::Y, Vec3::Z),
        Orient::Normal => {
            let n = selection_normal(mesh, &sel_verts, &sel_faces);
            if n.len_sq() < 0.5 {
                return Err("transform: along=\"normal\" needs a selection with a defined normal (its normals cancel out)".into());
            }
            frame_from_normal(n)
        }
        Orient::Axes([x, y, z]) => {
            let (x, y, z) = (x.normalized(), y.normalized(), z.normalized());
            let ok = x.len_sq() > 0.5 && y.len_sq() > 0.5 && z.len_sq() > 0.5 && x.dot(y).abs() < 1e-6 && x.dot(z).abs() < 1e-6 && y.dot(z).abs() < 1e-6;
            if !ok {
                return Err("transform: axes= must be three perpendicular, non-zero directions (X, Y, Z)".into());
            }
            (x, y, z)
        }
    };
    let to_local = |d: Vec3| Vec3::new(d.dot(fx), d.dot(fy), d.dot(fz));
    let to_world = |l: Vec3| fx * l.x + fy * l.y + fz * l.z;
    let rot_full = Vec3::euler_xyz_deg_matrix(opts.rot_deg.x, opts.rot_deg.y, opts.rot_deg.z);
    let (axis, angle) = axis_angle(&rot_full);

    let weights = falloff_weights(mesh, &sel_verts, &opts.prop);
    let mut is_sel = vec![false; mesh.verts.len()];
    sel_verts.iter().for_each(|&v| is_sel[v] = true);
    let mut stats = EditStats { selected: sel_verts.len(), ..Default::default() };
    let mut new_pos = mesh.verts.clone();
    let mut moved = vec![false; mesh.verts.len()];
    let mut all_full = true;
    for (vi, &w) in weights.iter().enumerate() {
        if w <= 0.0 {
            all_full = false;
            continue;
        }
        if !is_sel[vi] {
            stats.influenced += 1;
            all_full = false;
        }
        let l = to_local(mesh.verts[vi] - pivot);
        let s = Vec3::new(1.0 + w * (opts.scale.x - 1.0), 1.0 + w * (opts.scale.y - 1.0), 1.0 + w * (opts.scale.z - 1.0));
        let l = Vec3::new(l.x * s.x, l.y * s.y, l.z * s.z);
        let l = if w >= 1.0 { l.mul_mat3(&rot_full) } else { l.mul_mat3(&rot_matrix(axis, angle * w)) };
        let p = pivot + to_world(l + opts.translate * w);
        if (p - mesh.verts[vi]).len_sq() > 0.0 {
            moved[vi] = true;
        }
        new_pos[vi] = p;
    }
    if opts.mirror.iter().any(|&m| m) {
        all_full &= mirror_motion(mesh, &weights, &mut new_pos, &mut moved, opts.mirror, &mut stats);
    }
    let out = finish_edit(TOOL, mesh, new_pos, &moved, all_full, false, &mut stats)?;
    Ok((out, stats))
}

/// Mesh symmetry editing: every vertex the transform left alone whose mirror image (across the
/// enabled axis planes, one at a time) moved takes the mirrored motion; moved vertices lying on
/// an enabled plane are kept on it. Returns whether every vertex is still a full-weight one.
fn mirror_motion(mesh: &PolyMesh, weights: &[f64], new_pos: &mut [Vec3], moved: &mut [bool], mirror: [bool; 3], stats: &mut EditStats) -> bool {
    let bb = mesh.aabb();
    let tol = bb.size().len().fmax(1e-12) * 1e-5;
    let cell = tol * 4.0;
    let key = |p: Vec3| ((p.x / cell).round() as i64, (p.y / cell).round() as i64, (p.z / cell).round() as i64);
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::default();
    for (i, p) in mesh.verts.iter().enumerate() {
        grid.entry(key(*p)).or_default().push(i);
    }
    let find = |p: Vec3| -> Option<usize> {
        let (kx, ky, kz) = key(p);
        let mut best: Option<(f64, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &j in grid.get(&(kx + dx, ky + dy, kz + dz)).map(|v| v.as_slice()).unwrap_or(&[]) {
                        let d = (mesh.verts[j] - p).len();
                        if d <= tol && best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, j));
                        }
                    }
                }
            }
        }
        best.map(|b| b.1)
    };
    let mut all_full = true;
    for (k, on) in mirror.iter().enumerate() {
        if !on {
            continue;
        }
        let flip = |p: Vec3| match k {
            0 => Vec3::new(-p.x, p.y, p.z),
            1 => Vec3::new(p.x, -p.y, p.z),
            _ => Vec3::new(p.x, p.y, -p.z),
        };
        let comp = |p: Vec3| match k {
            0 => p.x,
            1 => p.y,
            _ => p.z,
        };
        let src: Vec<usize> = (0..mesh.verts.len()).filter(|&v| weights[v] > 0.0).collect();
        for v in src {
            let p = mesh.verts[v];
            if comp(p).abs() <= tol {
                // On the plane: stays on it.
                let q = new_pos[v];
                new_pos[v] = match k {
                    0 => Vec3::new(0.0, q.y, q.z),
                    1 => Vec3::new(q.x, 0.0, q.z),
                    _ => Vec3::new(q.x, q.y, 0.0),
                };
                moved[v] = (new_pos[v] - p).len_sq() > 0.0;
                continue;
            }
            let Some(m) = find(flip(p)) else { continue };
            if m == v || weights[m] > 0.0 {
                continue;
            }
            new_pos[m] = flip(new_pos[v]);
            if (new_pos[m] - mesh.verts[m]).len_sq() > 0.0 {
                moved[m] = true;
                stats.influenced += 1;
                all_full = false;
            }
        }
    }
    all_full
}

/// Shear the selection: every vertex moves along `dir` by `factor * ((p - pivot) . by)`
/// (Blender's Shear: offset along one axis proportional to the distance along another).
pub fn shear(
    mesh: &PolyMesh,
    sel: &ElemSel,
    factor: f64,
    dir: Vec3,
    by: Vec3,
    pivot: Pivot,
    prop: &Prop,
) -> Result<(PolyMesh, EditStats), String> {
    const TOOL: &str = "shear";
    if !factor.is_finite() {
        return Err(format!("shear: factor must be finite (got {factor})"));
    }
    let dir = dir.normalized();
    let by = by.normalized();
    if dir.len_sq() < 0.5 || by.len_sq() < 0.5 {
        return Err("shear: axis and by must be non-zero directions".into());
    }
    if dir.dot(by).abs() > 1.0 - 1e-9 {
        return Err("shear: axis and by must be different directions".into());
    }
    per_vertex_offset(TOOL, mesh, sel, pivot, prop, |p, piv, _vi| dir * (factor * (p - piv).dot(by)))
}

/// Move each selected vertex toward (negative `dist`) or away from (positive) the pivot by
/// `dist` (Blender's Push/Pull).
pub fn push_pull(
    mesh: &PolyMesh,
    sel: &ElemSel,
    dist: f64,
    pivot: Pivot,
    prop: &Prop,
) -> Result<(PolyMesh, EditStats), String> {
    if !dist.is_finite() {
        return Err(format!("push_pull: distance must be finite (got {dist})"));
    }
    per_vertex_offset("push_pull", mesh, sel, pivot, prop, |p, piv, _vi| {
        (p - piv).normalized() * dist
    })
}

/// Move each selected vertex along its vertex normal by `dist` (positive = outward, Blender's
/// Shrink/Fatten). For a face selection the normals come from the selected faces only, so a flat
/// face moves straight out. `even`: scale by 1/cos of the angle between the vertex normal and
/// its faces so the faces move by `dist` (Blender's "Offset Even").
pub fn shrink_fatten(
    mesh: &PolyMesh,
    sel: &ElemSel,
    dist: f64,
    even: bool,
    prop: &Prop,
) -> Result<(PolyMesh, EditStats), String> {
    if !dist.is_finite() {
        return Err(format!("shrink_fatten: distance must be finite (got {dist})"));
    }
    let (_, sel_faces) = sel.resolve(mesh);
    let use_faces = if sel_faces.is_empty() { None } else { Some(sel_faces.as_slice()) };
    let normals = vertex_normals(mesh, use_faces);
    let all_normals = if use_faces.is_some() { vertex_normals(mesh, None) } else { normals.clone() };
    // `even`: smallest cosine between the vertex normal and any incident face normal.
    let mut min_cos = vec![1.0f64; mesh.verts.len()];
    if even {
        let face_list: Vec<usize> = match use_faces {
            Some(fs) => fs.to_vec(),
            None => (0..mesh.faces.len()).collect(),
        };
        for fi in face_list {
            let n = mesh.face_normal(fi);
            for &v in &mesh.faces[fi].verts {
                let c = n.dot(normals[v]).fmax(0.2);
                if c < min_cos[v] {
                    min_cos[v] = c;
                }
            }
        }
    }
    per_vertex_offset("shrink_fatten", mesh, sel, Pivot::Median, prop, |_p, _piv, vi| {
        let n = if normals[vi].len_sq() > 0.5 { normals[vi] } else { all_normals[vi] };
        n * (dist / min_cos[vi])
    })
}

/// Blend the selected vertices toward a sphere around the pivot (Blender's To Sphere): the
/// radius is the selection's mean distance from the pivot, `factor` 0..=1 blends from the
/// current shape to the sphere.
pub fn to_sphere(
    mesh: &PolyMesh,
    sel: &ElemSel,
    factor: f64,
    pivot: Pivot,
    prop: &Prop,
) -> Result<(PolyMesh, EditStats), String> {
    if !factor.is_finite() || !(0.0..=1.0).contains(&factor) {
        return Err(format!("to_sphere: factor must be between 0 and 1 (got {factor})"));
    }
    let (sel_verts, _) = sel.resolve(mesh);
    require_selection("to_sphere", sel, &sel_verts)?;
    let piv = pivot.resolve(mesh, &sel_verts);
    let radius = sel_verts.iter().map(|&v| (mesh.verts[v] - piv).len()).sum::<f64>() / sel_verts.len() as f64;
    if radius <= 0.0 {
        return Err("to_sphere: the selection has no extent around the pivot".into());
    }
    per_vertex_offset("to_sphere", mesh, sel, pivot, prop, |p, piv, _vi| {
        let d = p - piv;
        if d.len_sq() == 0.0 {
            return Vec3::ZERO;
        }
        (piv + d.normalized() * radius - p) * factor
    })
}

/// Shared driver for tools that compute an offset per vertex (weighted by the falloff).
fn per_vertex_offset(
    tool: &str,
    mesh: &PolyMesh,
    sel: &ElemSel,
    pivot: Pivot,
    prop: &Prop,
    offset: impl Fn(Vec3, Vec3, usize) -> Vec3,
) -> Result<(PolyMesh, EditStats), String> {
    prop.check(tool)?;
    let (sel_verts, _) = sel.resolve(mesh);
    require_selection(tool, sel, &sel_verts)?;
    let piv = pivot.resolve(mesh, &sel_verts);
    let weights = falloff_weights(mesh, &sel_verts, prop);
    let mut is_sel = vec![false; mesh.verts.len()];
    sel_verts.iter().for_each(|&v| is_sel[v] = true);
    let mut stats = EditStats { selected: sel_verts.len(), ..Default::default() };
    let mut new_pos = mesh.verts.clone();
    let mut moved = vec![false; mesh.verts.len()];
    for (vi, &w) in weights.iter().enumerate() {
        if w <= 0.0 {
            continue;
        }
        if !is_sel[vi] {
            stats.influenced += 1;
        }
        let d = offset(mesh.verts[vi], piv, vi) * w;
        if d.len_sq() > 0.0 {
            new_pos[vi] = mesh.verts[vi] + d;
            moved[vi] = true;
        }
    }
    let out = finish_edit(tool, mesh, new_pos, &moved, false, false, &mut stats)?;
    Ok((out, stats))
}

/// Where `merge` puts the merged vertices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MergeAt {
    /// Mean of the selected vertices (Blender "At Center").
    Center,
    /// Each connected group of selected vertices merges at its own centre (Blender "Collapse").
    Collapse,
    /// The selected vertex that comes first / last in (x, y, z) order (Marmor has no selection
    /// history, so "first" and "last" are the lowest and highest vertex in that order).
    First,
    Last,
    /// A given point (Blender "At Cursor").
    Point(Vec3),
}

impl MergeAt {
    pub fn parse_name(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "center" | "centre" | "median" => Ok(Self::Center),
            "collapse" => Ok(Self::Collapse),
            "first" => Ok(Self::First),
            "last" => Ok(Self::Last),
            o => Err(format!("unknown merge at='{o}' (use \"center\", \"collapse\", \"first\", \"last\" or (x,y,z))")),
        }
    }
}

/// Merge the selected vertices into one (or one per connected group for `Collapse`). Faces that
/// shrink below three corners disappear; the result must still be a valid solid.
pub fn merge(mesh: &PolyMesh, sel: &ElemSel, at: MergeAt) -> Result<(PolyMesh, EditStats), String> {
    const TOOL: &str = "merge";
    let (sel_verts, _) = sel.resolve(mesh);
    require_selection(TOOL, sel, &sel_verts)?;
    if sel_verts.len() < 2 {
        return Err("merge: the selection has only one vertex; nothing to merge".into());
    }
    let mut new_pos = mesh.verts.clone();
    let mut moved = vec![false; mesh.verts.len()];
    let lex = |a: &usize, b: &usize| {
        let (p, q) = (mesh.verts[*a], mesh.verts[*b]);
        p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)).then(p.z.total_cmp(&q.z))
    };
    let groups: Vec<Vec<usize>> = if at == MergeAt::Collapse {
        // Connected groups of selected vertices (through edges with both ends selected).
        let mut on = vec![false; mesh.verts.len()];
        for &v in &sel_verts {
            on[v] = true;
        }
        let mut parent: Vec<usize> = (0..mesh.verts.len()).collect();
        for f in &mesh.faces {
            let k = f.verts.len();
            for i in 0..k {
                let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
                if on[a] && on[b] {
                    let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                    if ra != rb {
                        parent[ra.max(rb)] = ra.min(rb);
                    }
                }
            }
        }
        let mut by_root: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
        for &v in &sel_verts {
            let r = find(&mut parent, v);
            by_root.entry(r).or_default().push(v);
        }
        by_root.into_values().filter(|g| g.len() > 1).collect()
    } else {
        vec![sel_verts.clone()]
    };
    if groups.is_empty() {
        return Err("merge: at=\"collapse\" found no connected group of two or more selected vertices".into());
    }
    for g in &groups {
        let target = match at {
            MergeAt::Center | MergeAt::Collapse => {
                let mut s = Vec3::ZERO;
                for &v in g {
                    s += mesh.verts[v];
                }
                s / g.len() as f64
            }
            MergeAt::First => g.iter().min_by(|a, b| lex(a, b)).map(|&v| mesh.verts[v]).unwrap_or(Vec3::ZERO),
            MergeAt::Last => g.iter().max_by(|a, b| lex(a, b)).map(|&v| mesh.verts[v]).unwrap_or(Vec3::ZERO),
            MergeAt::Point(p) => {
                check_vec(p, "merge: at")?;
                p
            }
        };
        for &v in g {
            new_pos[v] = target;
            moved[v] = true;
        }
    }
    let mut stats = EditStats { selected: sel_verts.len(), ..Default::default() };
    let out = finish_edit(TOOL, mesh, new_pos, &moved, false, true, &mut stats)?;
    Ok((out, stats))
}

/// Hook: pull the selection toward `target` by `strength` (0..=1, 1 = the selection's median
/// lands on the target), with optional falloff around the selection.
pub fn hook(
    mesh: &PolyMesh,
    sel: &ElemSel,
    target: Vec3,
    strength: f64,
    prop: &Prop,
) -> Result<(PolyMesh, EditStats), String> {
    check_vec(target, "hook: target")?;
    if !strength.is_finite() {
        return Err(format!("hook: strength must be finite (got {strength})"));
    }
    let (sel_verts, _) = sel.resolve(mesh);
    require_selection("hook", sel, &sel_verts)?;
    let median = Pivot::Median.resolve(mesh, &sel_verts);
    let opts = TransformOpts {
        translate: (target - median) * strength,
        prop: *prop,
        ..Default::default()
    };
    transform(mesh, sel, &opts).map_err(|e| e.replacen("transform:", "hook:", 1))
}

/// How [`snap`] finds each selected vertex's place on the target part.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SnapMode {
    /// The closest point on the target surface (Blender's "Snap to Face, Nearest").
    Nearest,
    /// Along a direction (both senses; a hit ahead wins) to the target surface (Blender's
    /// "Project individual elements").
    Project(Vec3),
}

/// Snap the selected vertices onto the surface of another part (`target`), standing `offset` off
/// it along the surface normal. With a falloff radius the vertices around the selection follow
/// with the weighted displacement of their nearest selected vertex. Vertices that find no surface
/// (a projection that misses) stay put and are counted in `EditStats::missed`.
pub fn snap(
    mesh: &PolyMesh,
    sel: &ElemSel,
    target: &PolyMesh,
    mode: SnapMode,
    offset: f64,
    prop: &Prop,
) -> Result<(PolyMesh, EditStats), String> {
    const TOOL: &str = "snap";
    prop.check(TOOL)?;
    if !offset.is_finite() {
        return Err(format!("snap: offset must be finite (got {offset})"));
    }
    if target.faces.is_empty() {
        return Err("snap: the target part has no faces".into());
    }
    let dir = match mode {
        SnapMode::Project(d) => {
            let d = d.normalized();
            if !d.is_finite() || d.len_sq() < 0.5 {
                return Err("snap: dir must be a non-zero (x,y,z) direction".into());
            }
            Some(d)
        }
        SnapMode::Nearest => None,
    };
    let (sel_verts, _) = sel.resolve(mesh);
    require_selection(TOOL, sel, &sel_verts)?;
    let bvh = crate::bvh::TriBvh::build(target);
    let mut stats = EditStats { selected: sel_verts.len(), ..Default::default() };
    // Displacement of each selected vertex.
    let mut disp: Vec<(usize, Vec3)> = Vec::with_capacity(sel_verts.len());
    for &v in &sel_verts {
        let p = mesh.verts[v];
        let hit: Option<(Vec3, Vec3)> = match dir {
            None => bvh.closest_point(p).map(|c| (c.point, c.normal)),
            Some(d) => {
                let fwd = bvh.raycast_min_t(p, d, 0.0, None);
                let back = bvh.raycast_min_t(p, -d, 0.0, None);
                fwd.or(back).map(|h| (h.point, h.normal))
            }
        };
        match hit {
            Some((q, n)) => {
                let n = n.normalized();
                disp.push((v, q + n * offset - p));
            }
            None => stats.missed += 1,
        }
    }
    if disp.is_empty() {
        return Err("snap: no selected vertex reaches the target (check dir= and placement)".into());
    }
    let mut new_pos = mesh.verts.clone();
    let mut moved = vec![false; mesh.verts.len()];
    for &(v, d) in &disp {
        if d.len_sq() > 0.0 {
            new_pos[v] = mesh.verts[v] + d;
            moved[v] = true;
        }
    }
    if prop.radius > 0.0 {
        let weights = falloff_weights(mesh, &sel_verts, prop);
        let mut is_sel = vec![false; mesh.verts.len()];
        sel_verts.iter().for_each(|&v| is_sel[v] = true);
        for (vi, &w) in weights.iter().enumerate() {
            if w <= 0.0 || is_sel[vi] {
                continue;
            }
            let p = mesh.verts[vi];
            let near = disp
                .iter()
                .min_by(|a, b| (mesh.verts[a.0] - p).len_sq().total_cmp(&(mesh.verts[b.0] - p).len_sq()));
            if let Some(&(_, d)) = near {
                stats.influenced += 1;
                if d.len_sq() > 0.0 {
                    new_pos[vi] = p + d * w;
                    moved[vi] = true;
                }
            }
        }
    }
    let out = finish_edit(TOOL, mesh, new_pos, &moved, false, false, &mut stats)?;
    Ok((out, stats))
}

/// Add the user tag `name` to the selected faces, so the selection can be reused later as
/// `tag:name` (tags follow the faces through later operations like any other tag).
pub fn tag_faces(mesh: &PolyMesh, sel: &FaceSelector, name: &str) -> Result<(PolyMesh, usize), String> {
    let name = name.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':')) {
        return Err(format!("tag: name '{name}' must be letters, digits, '_', '-', '.' or ':' (no spaces)"));
    }
    let faces = sel.select(mesh);
    if faces.is_empty() {
        return Err("tag: face selector matched nothing".into());
    }
    let mut out = mesh.clone();
    for &fi in &faces {
        out.faces[fi].add_tag(name);
    }
    Ok((out, faces.len()))
}
