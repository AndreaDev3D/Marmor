//! Blender-style deform modifiers that move vertices only (parity backlog Phase 3 and 7):
//! `displace` (procedural textures or a per-vertex expression), `set_position`, lattices of any
//! resolution, Simple Deform with limits / origin / locks, Laplacian and corrective smoothing,
//! the sculpt mesh filters, warp, wave, cage deforms (mesh deform, surface deform) and Laplacian
//! deform.
//!
//! Every deformer takes an [`Influence`]: an optional vertex selection (the selection language of
//! `crate::selection`) with Blender-style proportional falloff around it, so it can act on part
//! of the mesh only. The result is re-checked with [`finish`]: polygons bent out of plane become
//! triangles, faces that collapse, results that turn inside out (solids) or pass through
//! themselves are refused. Open surfaces (`PolyMesh::surface`) are accepted and stay surfaces.

use crate::fmath::Fmath;
use crate::edit::{Falloff, Prop};
use crate::math::Vec3;
use crate::mesh::PolyMesh;
use crate::noise::Texture;
use crate::selection::VertSelector;

/// Which vertices a deformer moves, and how strongly.
#[derive(Debug, Clone, Default)]
pub struct Influence {
    /// Selected vertices get weight 1; `None` = the whole part.
    pub sel: Option<VertSelector>,
    /// Proportional falloff around the selection (radius 0 = off).
    pub prop: Prop,
}

impl Influence {
    /// The whole part at full strength.
    pub fn all() -> Self {
        Self::default()
    }

    /// Per-vertex weight in `0..=1` (0 for vertices no face uses).
    pub fn weights(&self, mesh: &PolyMesh, what: &str) -> Result<Vec<f64>, String> {
        let used = used_verts(mesh);
        let mut w = match &self.sel {
            None => {
                if self.prop.radius > 0.0 {
                    return Err(format!("{what}: falloff= needs a selection (sel=\"...\")"));
                }
                vec![1.0; mesh.verts.len()]
            }
            Some(s) => {
                if !self.prop.radius.is_finite() || self.prop.radius < 0.0 {
                    return Err(format!("{what}: falloff must be a distance >= 0 (got {})", self.prop.radius));
                }
                let sel = s.select(mesh);
                if sel.is_empty() {
                    return Err(format!("{what}: the selection matched no vertex"));
                }
                crate::edit::falloff_weights(mesh, &sel, &self.prop)
            }
        };
        for (wi, u) in w.iter_mut().zip(&used) {
            if !*u {
                *wi = 0.0;
            }
        }
        Ok(w)
    }
}

/// Vertices referenced by at least one face.
pub fn used_verts(mesh: &PolyMesh) -> Vec<bool> {
    let mut used = vec![false; mesh.verts.len()];
    for f in &mesh.faces {
        for &v in &f.verts {
            if v < used.len() {
                used[v] = true;
            }
        }
    }
    used
}

/// Angle-weighted vertex normals (unit length; zero for unused vertices).
pub fn vertex_normals(mesh: &PolyMesh) -> Vec<Vec3> {
    let mut acc = vec![Vec3::ZERO; mesh.verts.len()];
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = mesh.face_normal(fi);
        if n.len_sq() < 1e-24 {
            continue;
        }
        let k = f.verts.len();
        for i in 0..k {
            let p = mesh.verts[f.verts[i]];
            let a = (mesh.verts[f.verts[(i + k - 1) % k]] - p).normalized();
            let b = (mesh.verts[f.verts[(i + 1) % k]] - p).normalized();
            let ang = a.dot(b).clamp(-1.0, 1.0).facos();
            acc[f.verts[i]] += n * ang;
        }
    }
    acc.into_iter().map(Vec3::normalized).collect()
}

/// Unique undirected edges.
pub fn edge_list(mesh: &PolyMesh) -> Vec<(usize, usize)> {
    let mut edges: Vec<(usize, usize)> = Vec::with_capacity(mesh.faces.len() * 2);
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 0..n {
            let (a, b) = (f.verts[k], f.verts[(k + 1) % n]);
            if a != b {
                edges.push(crate::mesh::edge_key(a, b));
            }
        }
    }
    edges.sort_unstable();
    edges.dedup();
    edges
}

/// Flat `subdivide` levels before deforming, so a coarse part has vertices to move.
pub fn refine(mesh: &PolyMesh, subdivs: usize, max_faces: usize, op_id: u32, what: &str) -> Result<PolyMesh, String> {
    if mesh.faces.is_empty() {
        return Err(format!("{what}: part has no faces"));
    }
    let mut out = crate::mesh_tools::subdivide(mesh, subdivs, max_faces, op_id).map_err(|e| e.replacen("subdivide", what, 1))?;
    out.surface = mesh.surface;
    Ok(out)
}

/// Check a deformed mesh (`out`, same faces as `before`, vertices moved): bent polygons are
/// triangulated from their old layout; faces collapsed to nothing, non-finite positions, a solid
/// turned inside out or collapsed, and new self-intersections are refused.
/// The shared gate in [`crate::validity`].
pub fn finish(before: &PolyMesh, out: PolyMesh, what: &str) -> Result<PolyMesh, String> {
    crate::validity::finish_moved(before, out, what, "use a smaller strength or a smaller selection")
}

/// What a per-vertex callback sees.
#[derive(Debug, Clone, Copy)]
pub struct VertexCtx {
    pub index: usize,
    pub pos: Vec3,
    pub normal: Vec3,
}

/// Direction a displacement moves along.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Direction {
    /// The vertex normal (Blender "Normal": face normals weighted by corner angle).
    Normal,
    /// The custom normals mixed onto the vertices (Blender "Custom Normal"); the vertex normal
    /// where the part has none.
    CustomNormal,
    /// A fixed direction (Blender "X" / "Y" / "Z"; any vector here). Not normalised: its length
    /// scales the displacement.
    Axis(Vec3),
    /// Blender "RGB to XYZ": the texture's red, green and blue move the vertex along X, Y and Z
    /// (a single value moves it equally along all three).
    RgbXyz,
}

impl Direction {
    pub fn parse_name(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "normal" | "normals" => Self::Normal,
            "custom_normal" | "custom_normals" | "clnor" => Self::CustomNormal,
            "x" | "+x" => Self::Axis(Vec3::X),
            "y" | "+y" => Self::Axis(Vec3::Y),
            "z" | "+z" => Self::Axis(Vec3::Z),
            "-x" => Self::Axis(-Vec3::X),
            "-y" => Self::Axis(-Vec3::Y),
            "-z" => Self::Axis(-Vec3::Z),
            "rgb_xyz" | "rgb_to_xyz" | "rgb" => Self::RgbXyz,
            o => return Err(format!("unknown direction '{o}' (use \"normal\", \"custom_normal\", \"x\", \"y\", \"z\", \"rgb_xyz\" or (x,y,z))")),
        })
    }
}

/// Settings shared by the displacement deformers.
#[derive(Debug, Clone)]
pub struct DisplaceOpts {
    pub strength: f64,
    /// Texture value that means "no displacement" (Blender's Midlevel).
    pub midlevel: f64,
    pub direction: Direction,
    pub subdivs: usize,
    pub influence: Influence,
}

impl Default for DisplaceOpts {
    fn default() -> Self {
        Self { strength: 1.0, midlevel: 0.5, direction: Direction::Normal, subdivs: 0, influence: Influence::all() }
    }
}

/// Blender's Displace modifier with any scalar source: every influenced vertex moves by
/// `weight * strength * (value - midlevel)` (clamped to +-10000, in float as Blender) along
/// `direction`, with Blender's vertex normals. `value` is called once per influenced vertex of
/// the (subdivided) mesh; its `normal` is Blender's vertex normal.
pub fn displace_with<F>(mesh: &PolyMesh, opts: &DisplaceOpts, max_faces: usize, op_id: u32, mut value: F) -> Result<PolyMesh, String>
where
    F: FnMut(VertexCtx) -> Result<f64, String>,
{
    displace_rgb_with(mesh, opts, max_faces, op_id, |c| value(c).map(|v| [v; 3]))
}

/// [`displace_with`] with a colour source, as Blender reads `texres.trgba`: with
/// [`Direction::RgbXyz`] each influenced vertex moves by `weight * strength * (rgb - midlevel)`
/// per axis (in float, not clamped, as Blender); every other direction reads the red channel
/// (give the scalar value there).
pub fn displace_rgb_with<F>(mesh: &PolyMesh, opts: &DisplaceOpts, max_faces: usize, op_id: u32, mut value: F) -> Result<PolyMesh, String>
where
    F: FnMut(VertexCtx) -> Result<[f64; 3], String>,
{
    const WHAT: &str = "displace";
    if !opts.strength.is_finite() || !opts.midlevel.is_finite() {
        return Err(format!("{WHAT}: strength and midlevel must be finite"));
    }
    if let Direction::Axis(d) = opts.direction {
        if !d.is_finite() || d.len_sq() < 1e-24 {
            return Err(format!("{WHAT}: direction must be a non-zero vector"));
        }
    }
    let base = refine(mesh, opts.subdivs, max_faces, op_id, WHAT)?;
    let w = opts.influence.weights(&base, WHAT)?;
    let normals = crate::displace_blender::vert_normals_true(&base);
    let custom = if opts.direction == Direction::CustomNormal { crate::displace_blender::vert_normals(&base) } else { Vec::new() };
    let mut out = base.clone();
    for i in 0..base.verts.len() {
        if w[i] <= 0.0 {
            continue;
        }
        let ctx = VertexCtx { index: i, pos: base.verts[i], normal: normals[i] };
        let rgb = value(ctx)?;
        if !rgb.iter().all(|c| c.is_finite()) {
            return Err(format!("{WHAT}: the value at vertex {i} is not a finite number"));
        }
        let dir = match opts.direction {
            Direction::Normal => normals[i],
            Direction::CustomNormal => custom[i],
            Direction::Axis(d) => d,
            Direction::RgbXyz => {
                out.verts[i] = base.verts[i] + crate::displace_blender::displace_rgb(rgb, opts.midlevel, opts.strength, w[i]);
                continue;
            }
        };
        out.verts[i] = base.verts[i] + dir * crate::displace_blender::displace_delta(rgb[0], opts.midlevel, opts.strength, w[i]);
    }
    finish(&base, out, WHAT)
}

/// Texture coordinates for [`displace`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexSpace {
    /// Relative to the part's bounding-box centre: the pattern moves with the part.
    Local,
    /// World coordinates: parts side by side share one continuous pattern.
    Global,
}

/// A procedural texture placed on a part.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextureOpts {
    pub texture: Texture,
    /// Frequency: the texture is sampled at `(p - origin) * scale`.
    pub scale: f64,
    pub space: TexSpace,
    pub seed: u64,
}

/// Blender's Displace modifier with a procedural texture.
pub fn displace(mesh: &PolyMesh, opts: &DisplaceOpts, tex: &TextureOpts, max_faces: usize, op_id: u32) -> Result<PolyMesh, String> {
    if !tex.scale.is_finite() || tex.scale <= 0.0 {
        return Err(format!("displace: scale must be > 0 (got {})", tex.scale));
    }
    let origin = match tex.space {
        // Local texture coordinates are object space: from the part origin.
        TexSpace::Local => mesh.origin,
        TexSpace::Global => Vec3::ZERO,
    };
    displace_with(mesh, opts, max_faces, op_id, |c| Ok(tex.texture.sample((c.pos - origin) * tex.scale, tex.seed)))
}

/// Geometry Nodes "Set Position": every influenced vertex moves to `weight` of the way from where
/// it is to the position `target` returns for it.
pub fn set_position_with<F>(
    mesh: &PolyMesh,
    subdivs: usize,
    influence: &Influence,
    max_faces: usize,
    op_id: u32,
    mut target: F,
) -> Result<PolyMesh, String>
where
    F: FnMut(VertexCtx) -> Result<Vec3, String>,
{
    const WHAT: &str = "set_position";
    let base = refine(mesh, subdivs, max_faces, op_id, WHAT)?;
    let w = influence.weights(&base, WHAT)?;
    let normals = vertex_normals(&base);
    let mut out = base.clone();
    for i in 0..base.verts.len() {
        if w[i] <= 0.0 {
            continue;
        }
        let p = target(VertexCtx { index: i, pos: base.verts[i], normal: normals[i] })?;
        if !p.is_finite() {
            return Err(format!("{WHAT}: the position at vertex {i} is not finite"));
        }
        out.verts[i] = base.verts[i].lerp(p, w[i]);
    }
    finish(&base, out, WHAT)
}

// ---------------------------------------------------------------------------------------------
// Lattice (D4), Blender's lattice deform
// ---------------------------------------------------------------------------------------------

/// How a lattice blends its points (Blender's Lattice interpolation types).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatticeInterp {
    /// Each point pulls within one cell (trilinear).
    Linear,
    /// Cardinal spline (tension 0.71): passes through the points, slight overshoot.
    Cardinal,
    /// Catmull-Rom spline: passes through the points.
    CatmullRom,
    /// Uniform cubic B-spline: the smoothest; does not pass through the points (Blender's default).
    BSpline,
}

impl LatticeInterp {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "linear" | "lin" | "trilinear" => Ok(Self::Linear),
            "cardinal" => Ok(Self::Cardinal),
            "catmull_rom" | "catmull-rom" | "catmullrom" | "catrom" => Ok(Self::CatmullRom),
            "bspline" | "b-spline" | "b_spline" => Ok(Self::BSpline),
            o => Err(format!("unknown lattice interp '{o}' (use \"bspline\", \"catmull_rom\", \"cardinal\" or \"linear\")")),
        }
    }

    /// Weights of the points at offsets -1, 0, +1, +2 from the cell start for the fraction `t`
    /// (Blender's `key_curve_position_weights`).
    fn weights(self, t: f64) -> [f64; 4] {
        let (t2, t3) = (t * t, t * t * t);
        let spline = |fc: f64| {
            [
                -fc * t3 + 2.0 * fc * t2 - fc * t,
                (2.0 - fc) * t3 + (fc - 3.0) * t2 + 1.0,
                (fc - 2.0) * t3 + (3.0 - 2.0 * fc) * t2 + fc * t,
                fc * t3 - fc * t2,
            ]
        };
        match self {
            Self::Linear => [0.0, 1.0 - t, t, 0.0],
            Self::Cardinal => spline(0.71),
            Self::CatmullRom => spline(0.5),
            Self::BSpline => [
                -t3 / 6.0 + 0.5 * t2 - 0.5 * t + 1.0 / 6.0,
                0.5 * t3 - t2 + 2.0 / 3.0,
                -0.5 * t3 + 0.5 * t2 + 0.5 * t + 1.0 / 6.0,
                t3 / 6.0,
            ],
        }
    }
}

/// Most lattice points per axis.
pub const MAX_LATTICE_RES: usize = 64;

/// A free-form deformation lattice: `res` points per axis evenly spread over the box
/// `min..max` at rest, moved to `points` (index `i + nu * (j + nv * k)`, x fastest).
#[derive(Debug, Clone, PartialEq)]
pub struct Lattice {
    pub res: [usize; 3],
    pub min: Vec3,
    pub max: Vec3,
    pub points: Vec<Vec3>,
    pub interp: LatticeInterp,
}

impl Lattice {
    /// A lattice at rest (points on the even grid) over `min..max`.
    pub fn rest(res: [usize; 3], min: Vec3, max: Vec3, interp: LatticeInterp) -> Result<Self, String> {
        if res.iter().any(|&n| n == 0 || n > MAX_LATTICE_RES) {
            return Err(format!("lattice: grid needs 1..={MAX_LATTICE_RES} points per axis (got {res:?})"));
        }
        if !min.is_finite() || !max.is_finite() {
            return Err("lattice: bounds must be finite".into());
        }
        let mut l = Self { res, min, max, points: Vec::new(), interp };
        let n = res[0] * res[1] * res[2];
        l.points = (0..n).map(|idx| l.rest_point(idx)).collect();
        Ok(l)
    }

    pub fn index(&self, i: usize, j: usize, k: usize) -> usize {
        i + self.res[0] * (j + self.res[1] * k)
    }

    /// Rest position of point `idx`.
    pub fn rest_point(&self, idx: usize) -> Vec3 {
        let i = idx % self.res[0];
        let j = (idx / self.res[0]) % self.res[1];
        let k = idx / (self.res[0] * self.res[1]);
        let f = |c: usize, n: usize| if n > 1 { c as f64 / (n - 1) as f64 } else { 0.5 };
        let (fx, fy, fz) = (f(i, self.res[0]), f(j, self.res[1]), f(k, self.res[2]));
        let s = self.max - self.min;
        Vec3::new(self.min.x + s.x * fx, self.min.y + s.y * fy, self.min.z + s.z * fz)
    }

    /// Displacement of a point: the lattice points' displacements blended by their weights at `p`,
    /// as Blender does it: four points per axis around the cell, indices past either end of the
    /// grid clamped to the end point (so a point outside the lattice follows the nearest boundary
    /// layer).
    pub fn displacement(&self, p: Vec3) -> Vec3 {
        let size = self.max - self.min;
        let mut start = [0i64; 3];
        let mut wts = [[0.0f64; 4]; 3];
        for a in 0..3 {
            let n = self.res[a];
            let len = comp(size, a);
            if n > 1 && len.abs() > 1e-300 {
                let u = (comp(p, a) - comp(self.min, a)) / len * (n - 1) as f64;
                let ui = u.floor();
                wts[a] = self.interp.weights(u - ui);
                start[a] = ui as i64 - 1;
            } else {
                wts[a] = [0.0, 1.0, 0.0, 0.0];
                start[a] = -1;
            }
        }
        let clamp = |a: usize, i: i64| i.clamp(0, self.res[a] as i64 - 1) as usize;
        let mut d = Vec3::ZERO;
        for (kw, &ww) in wts[2].iter().enumerate() {
            if ww == 0.0 {
                continue;
            }
            let k = clamp(2, start[2] + kw as i64);
            for (kv, &wv) in wts[1].iter().enumerate() {
                if wv == 0.0 {
                    continue;
                }
                let j = clamp(1, start[1] + kv as i64);
                for (ku, &wu) in wts[0].iter().enumerate() {
                    if wu == 0.0 {
                        continue;
                    }
                    let i = clamp(0, start[0] + ku as i64);
                    let idx = self.index(i, j, k);
                    d += (self.points[idx] - self.rest_point(idx)) * (wu * wv * ww);
                }
            }
        }
        d
    }
}

/// Blender's Lattice modifier: every influenced vertex moves by `weight` times the lattice's
/// displacement at its position. A lattice whose points are at rest changes nothing.
pub fn lattice_deform(
    mesh: &PolyMesh,
    lattice: &Lattice,
    subdivs: usize,
    influence: &Influence,
    max_faces: usize,
    op_id: u32,
) -> Result<PolyMesh, String> {
    const WHAT: &str = "lattice";
    let n = lattice.res.iter().product::<usize>();
    if lattice.points.len() != n {
        return Err(format!("{WHAT}: a {}x{}x{} grid needs {n} points (got {})", lattice.res[0], lattice.res[1], lattice.res[2], lattice.points.len()));
    }
    if lattice.points.iter().any(|p| !p.is_finite()) {
        return Err(format!("{WHAT}: lattice points must be finite"));
    }
    let base = refine(mesh, subdivs, max_faces, op_id, WHAT)?;
    let w = influence.weights(&base, WHAT)?;
    let mut out = base.clone();
    for (i, p) in out.verts.iter_mut().enumerate() {
        if w[i] > 0.0 {
            *p += lattice.displacement(*p) * w[i];
        }
    }
    finish(&base, out, WHAT)
}

// ---------------------------------------------------------------------------------------------
// Simple Deform (D6), Blender's formulas
// ---------------------------------------------------------------------------------------------

/// The Simple Deform modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimpleMode {
    Twist,
    Bend,
    Taper,
    Stretch,
}

impl SimpleMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "twist" => Ok(Self::Twist),
            "bend" => Ok(Self::Bend),
            "taper" => Ok(Self::Taper),
            "stretch" => Ok(Self::Stretch),
            o => Err(format!("deform: unknown mode '{o}' (expected bend|twist|taper|stretch|curve|lattice)")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Twist => "twist",
            Self::Bend => "bend",
            Self::Taper => "taper",
            Self::Stretch => "stretch",
        }
    }
}

/// Options of Blender's Simple Deform beyond the mode, axis and amount.
#[derive(Debug, Clone, Default)]
pub struct SimpleOpts {
    /// Deform only between these fractions (0..=1) of the part's extent along the deformed axis;
    /// outside, the part follows rigidly (Blender's Limits). `None` = (0, 1).
    pub limits: Option<(f64, f64)>,
    /// Centre of the deformation (Blender's Origin object); `None` = the part origin
    /// ([`PolyMesh::origin`], Blender's object origin).
    pub origin: Option<Vec3>,
    /// World coordinates the deformation leaves alone (Blender's Lock X / Y / Z): they are taken
    /// out before the deformation and added back after. Not for bend (Blender has none there).
    pub lock: [bool; 3],
    /// Bend only: the axis the part runs along, which gets bent. `None` = Blender's choice for the
    /// rotation axis: Z for X or Y, X for Z.
    pub along: Option<char>,
    /// Cut the part into this many slices along the deformed axis first (0 = only when it has no
    /// vertices between its two ends along that axis; then automatic, as before).
    pub subdivs: usize,
    pub influence: Influence,
}

pub fn axis_index(axis: char) -> Result<usize, String> {
    match axis.to_ascii_lowercase() {
        'x' => Ok(0),
        'y' => Ok(1),
        'z' => Ok(2),
        o => Err(format!("deform: axis must be x, y or z (got '{o}')")),
    }
}

const AXIS_CHARS: [char; 3] = ['x', 'y', 'z'];

fn comp(v: Vec3, k: usize) -> f64 {
    [v.x, v.y, v.z][k]
}

fn set_comp(v: &mut Vec3, k: usize, x: f64) {
    match k {
        0 => v.x = x,
        1 => v.y = x,
        _ => v.z = x,
    }
}

/// Blender's default bend direction: the axis bent along for a rotation axis.
pub fn blender_bend_along(rot_axis: usize) -> usize {
    if rot_axis == 2 { 0 } else { 2 }
}

/// The rotation axis Marmor's original `deform("bend", axis)` used for a part along `along`
/// (along X or Z: about Y; along Y: about X); the part curves toward the third axis.
pub fn legacy_bend_axis(along: usize) -> usize {
    if along == 1 { 0 } else { 1 }
}

/// Blender's Simple Deform modifier. `axis` is Blender's Axis: the axis twist, taper and stretch
/// act along, and the axis bend rotates about (the part bends along `opts.along`, by default Z
/// for an X or Y axis and X for a Z axis, curving toward the third axis). `angle_deg` is used by
/// twist and bend, `factor` by taper and stretch; both are spread over the deformed length (the
/// limited range), measured from the centre (`opts.origin` or the bounding-box centre):
///
/// * twist: rotate about the axis by `t * angle / L`;
/// * bend: arc of radius `L / angle`;
/// * taper: scale across by `1 + t * factor / L`;
/// * stretch: along by `1 + factor / L`, across by `1 + (t^2 - 1) * factor / L`,
///
/// where `t` is the coordinate along the axis, clamped to the limits (the rest follows rigidly).
/// The faces are kept as they are. Bend slices only with `subdivs > 0` (as Blender, where the
/// user adds loop cuts); twist, taper and stretch also slice a part with no vertices between its
/// ends along the axis. Slices split faces across the axis and never triangulate.
pub fn deform_simple_ext(
    mesh: &PolyMesh,
    mode: SimpleMode,
    axis: char,
    angle_deg: f64,
    factor: f64,
    opts: &SimpleOpts,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let what = format!("deform(\"{}\")", mode.name());
    if mesh.faces.is_empty() {
        return Err(format!("{what}: empty mesh"));
    }
    let ax = axis_index(axis)?;
    if !angle_deg.is_finite() || !factor.is_finite() {
        return Err(format!("{what}: angle and factor must be finite"));
    }
    // Bend: rotation axis `ax`, along `l`, curving toward `u`.
    let (long, up) = if mode == SimpleMode::Bend {
        let l = match opts.along {
            Some(c) => axis_index(c)?,
            None => blender_bend_along(ax),
        };
        if l == ax {
            return Err(format!("{what}: along= must differ from the bend axis '{axis}' (the axis the bend turns about)"));
        }
        (l, 3 - ax - l)
    } else {
        if opts.along.is_some() {
            return Err(format!("{what}: along= only applies to bend"));
        }
        (ax, ax)
    };
    if mode == SimpleMode::Bend && opts.lock.iter().any(|&b| b) {
        return Err(format!("{what}: lock= does not apply to bend (Blender's Bend has no axis locks)"));
    }
    if opts.lock[ax] {
        return Err(format!("{what}: lock cannot include the deform axis '{axis}' (lock the other axes)"));
    }
    let (lo_f, hi_f) = opts.limits.unwrap_or((0.0, 1.0));
    if !(0.0..=1.0).contains(&lo_f) || !(0.0..=1.0).contains(&hi_f) || hi_f <= lo_f {
        return Err(format!("{what}: limits must be two fractions 0 <= lo < hi <= 1 (got ({lo_f}, {hi_f}))"));
    }
    if let Some(o) = opts.origin {
        if !o.is_finite() {
            return Err(format!("{what}: origin must be finite"));
        }
    }
    let steps = if opts.subdivs > 0 {
        opts.subdivs.clamp(2, 24)
    } else if matches!(mode, SimpleMode::Taper | SimpleMode::Stretch) {
        8
    } else {
        ((angle_deg.abs() / 12.0).ceil() as usize).clamp(8, 24)
    };
    // Bend moves the part as it is, as Blender's Simple Deform (no slicing unless subdivs= asks);
    // the other modes slice a part that has no vertices between its ends.
    let mut base = if mode == SimpleMode::Bend && opts.subdivs == 0 {
        mesh.clone()
    } else {
        crate::deform::deform_base(mesh, AXIS_CHARS[long], steps, opts.subdivs > 0, op_id)
    };
    base.surface = mesh.surface;
    let w = opts.influence.weights(&base, &what)?;
    let bb = base.aabb();
    // Blender's Simple Deform works about the object origin (the part origin), `origin=` an
    // Origin object's place.
    let c = opts.origin.unwrap_or(mesh.origin);
    let (lo, hi) = (comp(bb.min, long) - comp(c, long), comp(bb.max, long) - comp(c, long));
    let a0 = lo + (hi - lo) * lo_f;
    let a1 = lo + (hi - lo) * hi_f;
    let amount = match mode {
        SimpleMode::Twist | SimpleMode::Bend => angle_deg.to_radians(),
        SimpleMode::Taper | SimpleMode::Stretch => factor,
    };
    let f = amount / (a1 - a0).abs().fmax(1e-5);
    let mut out = base.clone();
    for (i, v) in out.verts.iter_mut().enumerate() {
        if w[i] <= 0.0 {
            continue;
        }
        let p = *v;
        let mut r = p - c;
        let mut held = Vec3::ZERO;
        for (k, &locked) in opts.lock.iter().enumerate() {
            if locked {
                set_comp(&mut held, k, comp(r, k));
                set_comp(&mut r, k, 0.0);
            }
        }
        let t = comp(r, long);
        let tc = t.clamp(a0, a1);
        let cut = t - tc;
        let mut q = r;
        match mode {
            SimpleMode::Twist => {
                let (s, cs) = (tc * f).fsin_cos();
                let (k1, k2) = match ax {
                    0 => (1, 2),
                    1 => (2, 0),
                    _ => (0, 1),
                };
                let (r1, r2) = (comp(r, k1), comp(r, k2));
                set_comp(&mut q, k1, r1 * cs - r2 * s);
                set_comp(&mut q, k2, r1 * s + r2 * cs);
            }
            SimpleMode::Taper => {
                let sc = 1.0 + tc * f;
                for o in (0..3).filter(|&o| o != ax) {
                    set_comp(&mut q, o, comp(r, o) * sc);
                }
            }
            SimpleMode::Stretch => {
                let sc = tc * tc * f - f + 1.0;
                for o in (0..3).filter(|&o| o != ax) {
                    set_comp(&mut q, o, comp(r, o) * sc);
                }
                set_comp(&mut q, ax, tc * (1.0 + f) + cut);
            }
            SimpleMode::Bend => {
                if f.abs() > 1e-6 {
                    let radius = 1.0 / f;
                    let (s, cs) = (tc * f).fsin_cos();
                    let rr = radius - comp(r, up);
                    // Past a limit the part continues straight along the bent end's direction.
                    set_comp(&mut q, long, rr * s + cut * cs);
                    set_comp(&mut q, up, radius - rr * cs + cut * s);
                }
            }
        }
        let q = q + held + c;
        *v = p.lerp(q, w[i]);
    }
    let hint = if mode == SimpleMode::Bend {
        "use a smaller angle, or bend the part along its longer side (along=)"
    } else {
        "use a smaller angle or factor"
    };
    crate::validity::finish_moved(&base, out, &what, hint)
}

// ---------------------------------------------------------------------------------------------
// Curve modifier (Blender's Curve deform)
// ---------------------------------------------------------------------------------------------

/// Quaternion `[w, x, y, z]`, as Blender stores it.
type Quat = [f64; 4];

fn q_mul(a: Quat, b: Quat) -> Quat {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] + a[2] * b[0] + a[3] * b[1] - a[1] * b[3],
        a[0] * b[3] + a[3] * b[0] + a[1] * b[2] - a[2] * b[1],
    ]
}

fn q_rotate(q: Quat, v: Vec3) -> Vec3 {
    // Blender's mul_qt_v3.
    let t0 = -q[1] * v.x - q[2] * v.y - q[3] * v.z;
    let t1 = q[0] * v.x + q[2] * v.z - q[3] * v.y;
    let t2 = q[0] * v.y + q[3] * v.x - q[1] * v.z;
    let r2 = q[0] * v.z + q[1] * v.y - q[2] * v.x;
    Vec3::new(
        t0 * -q[1] + t1 * q[0] - t2 * q[3] + r2 * q[2],
        t0 * -q[2] + t2 * q[0] - r2 * q[1] + t1 * q[3],
        t0 * -q[3] + r2 * q[0] - t1 * q[2] + t2 * q[1],
    )
}

fn q_normalized(q: Quat) -> Quat {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l > 0.0 { [q[0] / l, q[1] / l, q[2] / l, q[3] / l] } else { [1.0, 0.0, 0.0, 0.0] }
}

fn q_axis_angle(axis: Vec3, angle: f64) -> Quat {
    let l = axis.len();
    if l == 0.0 {
        return [1.0, 0.0, 0.0, 0.0];
    }
    let n = axis / l;
    let (s, c) = (0.5 * angle).fsin_cos();
    [c, n.x * s, n.y * s, n.z * s]
}

/// Blender's `interp_qt_qtqt` (slerp along the shorter arc, lerp when nearly aligned).
fn q_slerp(a: Quat, b: Quat, t: f64) -> Quat {
    let mut cosom = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    let mut qa = a;
    if cosom < 0.0 {
        cosom = -cosom;
        qa = [-a[0], -a[1], -a[2], -a[3]];
    }
    let (w0, w1) = if cosom.abs() < 1.0 - 1e-4 {
        let omega = cosom.facos();
        let s = omega.fsin();
        (((1.0 - t) * omega).fsin() / s, (t * omega).fsin() / s)
    } else {
        (1.0 - t, t)
    };
    [w0 * qa[0] + w1 * b[0], w0 * qa[1] + w1 * b[1], w0 * qa[2] + w1 * b[2], w0 * qa[3] + w1 * b[3]]
}

/// Blender's `angle_normalized_v3v3`.
fn angle_normalized(a: Vec3, b: Vec3) -> f64 {
    if a.dot(b) >= 0.0 {
        2.0 * ((a - b).len() / 2.0).clamp(-1.0, 1.0).fasin()
    } else {
        std::f64::consts::PI - 2.0 * ((a + b).len() / 2.0).clamp(-1.0, 1.0).fasin()
    }
}

/// Blender's `vec_to_quat(q, vec, 5 /* -Z */, 1 /* Y up */)`.
fn vec_to_quat_negz_yup(vec: Vec3) -> Quat {
    let len = vec.len();
    if len == 0.0 {
        return [1.0, 0.0, 0.0, 0.0];
    }
    let tvec = vec; // axis > 2: the vector itself, tracked by Z
    let mut nor = Vec3::new(-tvec.y, tvec.x, 0.0);
    if tvec.x.abs() + tvec.y.abs() < 1e-4 {
        nor.x = 1.0;
    }
    let co = tvec.z / len;
    let nor = nor.normalized();
    let half = 0.5 * co.clamp(-1.0, 1.0).facos();
    let (s, c) = half.fsin_cos();
    let q = [c, nor.x * s, nor.y * s, nor.z * s];
    // Roll so Y is up (axis Z != upflag Y): the image of Z under q.
    let (q0, q1, q2, q3) = (q[0], q[1], q[2], q[3]);
    let fp = [2.0 * (q0 * q2 + q1 * q3), 2.0 * (q2 * q3 - q0 * q1), 1.0 - 2.0 * (q1 * q1 + q2 * q2)];
    let angle = -0.5 * (-fp[0]).fatan2(-fp[1]);
    let (si, co2) = angle.fsin_cos();
    let si = si / len;
    let q2 = [co2, tvec.x * si, tvec.y * si, tvec.z * si];
    q_mul(q2, q)
}

/// Blender's `quat_apply_track`.
fn quat_apply_track(q: Quat, axis: usize, upflag: usize) -> Quat {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let track: [Quat; 6] = [
        [h, 0.0, -h, 0.0],
        [0.5, 0.5, 0.5, 0.5],
        [h, 0.0, 0.0, h],
        [h, 0.0, h, 0.0],
        [0.5, -0.5, -0.5, 0.5],
        [0.0, h, h, 0.0],
    ];
    let mut q = q_mul(q, track[axis]);
    let a = if axis > 2 { axis - 3 } else { axis };
    if upflag != (2 - a) >> 1 {
        let mut r = [h, 0.0, 0.0, 0.0];
        r[a + 1] = if a == 1 { h } else { -h };
        q = q_mul(q, r);
    }
    q
}

/// Blender's `vec_apply_track`.
fn vec_apply_track(v: Vec3, axis: usize) -> Vec3 {
    match axis {
        0 | 3 => Vec3::new(v.x, v.z, -v.y),
        4 => Vec3::new(-v.z, v.y, v.x),
        5 => Vec3::new(-v.x, -v.y, v.z),
        _ => v,
    }
}

/// One evaluated point of the path (Blender's `BevPoint`).
#[derive(Debug, Clone, Copy)]
struct PathPoint {
    pos: Vec3,
    dir: Vec3,
    quat: Quat,
    radius: f64,
}

/// The deform axis of [`curve_deform`]: Blender's Deformation Axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveAxis {
    PosX,
    PosY,
    PosZ,
    NegX,
    NegY,
    NegZ,
}

impl CurveAxis {
    /// `"x"`, `"-y"`, `"pos_z"`, `"neg_x"` ...
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "x" | "+x" | "pos_x" => Ok(Self::PosX),
            "y" | "+y" | "pos_y" => Ok(Self::PosY),
            "z" | "+z" | "pos_z" => Ok(Self::PosZ),
            "-x" | "neg_x" => Ok(Self::NegX),
            "-y" | "neg_y" => Ok(Self::NegY),
            "-z" | "neg_z" => Ok(Self::NegZ),
            o => Err(format!("curve axis must be x, y, z, -x, -y or -z (got '{o}')")),
        }
    }

    fn code(self) -> usize {
        self as usize
    }
}

/// Settings of [`curve_deform`].
#[derive(Debug, Clone)]
pub struct CurveDeformOpts {
    pub axis: CurveAxis,
    /// The path is closed (Blender's Cyclic U): the last point joins the first.
    pub cyclic: bool,
    /// Tilt of each path point in radians (empty = 0), rolling the part about the path.
    pub tilt: Vec<f64>,
    /// Radius of each path point (empty = 1), scaling the part's cross-section (Blender's
    /// Radius, used when the curve's Radius option is on, as by default).
    pub radius: Vec<f64>,
    /// Directions at the two ends of an open path; `None` = along its first and last segments
    /// (a poly curve). A Bezier curve's ends point along its handles.
    pub end_dirs: Option<(Vec3, Vec3)>,
    pub influence: Influence,
}

impl Default for CurveDeformOpts {
    fn default() -> Self {
        Self { axis: CurveAxis::PosX, cyclic: false, tilt: Vec::new(), radius: Vec::new(), end_dirs: None, influence: Influence::all() }
    }
}

/// Blender's path of a 3D poly curve: directions, minimum-twist orientations and tilt
/// (`BKE_curve_bevelList_make` for a `POLY` spline, twist method Minimum, no smoothing).
fn curve_path_points(points: &[Vec3], tilt: &[f64], radius: &[f64], cyclic: bool, end_dirs: Option<(Vec3, Vec3)>) -> Vec<PathPoint> {
    // Drop points on top of their predecessor, as Blender does.
    let mut pts: Vec<(Vec3, f64, f64)> = Vec::with_capacity(points.len());
    for (i, p) in points.iter().enumerate() {
        let t = tilt.get(i).copied().unwrap_or(0.0);
        let r = radius.get(i).copied().unwrap_or(1.0);
        if let Some(last) = pts.last() {
            if (last.0 - *p).len() < 1e-5 {
                continue;
            }
        }
        pts.push((*p, t, r));
    }
    if cyclic && pts.len() > 2 && (pts[0].0 - pts[pts.len() - 1].0).len() < 1e-5 {
        pts.pop();
    }
    let n = pts.len();
    let mut b: Vec<PathPoint> = pts.iter().map(|&(pos, _, radius)| PathPoint { pos, dir: Vec3::ZERO, quat: [1.0, 0.0, 0.0, 0.0], radius }).collect();
    if n < 2 {
        return b;
    }
    let tilt_of = |i: usize| pts[i].1;
    if n == 2 {
        let d = (b[1].pos - b[0].pos).normalized();
        for (i, p) in b.iter_mut().enumerate() {
            p.dir = d;
            p.quat = q_normalized(q_mul(q_axis_angle(d, tilt_of(i)), vec_to_quat_negz_yup(d)));
        }
        return b;
    }
    let bisect = |a: Vec3, m: Vec3, c: Vec3| ((m - a).normalized() + (c - m).normalized()).normalized();
    if cyclic {
        for i in 0..n {
            b[i].dir = bisect(b[(i + n - 1) % n].pos, b[i].pos, b[(i + 1) % n].pos);
        }
    } else {
        let (d0, d1) = end_dirs.unwrap_or((b[1].pos - b[0].pos, b[n - 1].pos - b[n - 2].pos));
        b[0].dir = d0.normalized();
        b[n - 1].dir = d1.normalized();
        for i in 1..n - 1 {
            b[i].dir = bisect(b[i - 1].pos, b[i].pos, b[i + 1].pos);
        }
    }
    let min_twist = |b: &mut Vec<PathPoint>, cur: usize, prev: usize| {
        let angle = angle_normalized(b[prev].dir, b[cur].dir);
        b[cur].quat = if angle > 0.0 { q_mul(q_axis_angle(b[prev].dir.cross(b[cur].dir), angle), b[prev].quat) } else { b[prev].quat };
    };
    // Blender walks the points as n-1, 0, 1, ..., n-2 (previous: n-2, n-1, 0, ...).
    let order: Vec<(usize, usize)> = (0..n).map(|k| ((k + n - 1) % n, (k + n - 2) % n)).collect();
    let nr_init = if cyclic { n - 1 } else { n - 2 };
    for (k, &(cur, prev)) in order.iter().enumerate() {
        if n - 1 - k >= nr_init {
            b[cur].quat = vec_to_quat_negz_yup(b[cur].dir);
        } else {
            min_twist(&mut b, cur, prev);
        }
    }
    if cyclic {
        let (first, last) = (n - 1, n - 2);
        let v1 = q_rotate(b[first].quat, Vec3::Y).normalized();
        let v2 = q_rotate(b[last].quat, Vec3::Y).normalized();
        let ang = angle_normalized(b[first].dir, b[last].dir);
        let v2 = q_rotate(q_axis_angle(b[last].dir.cross(b[first].dir), ang), v2);
        let mut angle = angle_normalized(v1, v2);
        let cross = v1.cross(v2).normalized();
        if angle_normalized(b[first].dir, cross) < std::f64::consts::FRAC_PI_2 {
            angle = -angle;
        }
        for (k, &(cur, _)) in order.iter().enumerate() {
            let fac = angle * (1.0 - (n - 1 - k) as f64 / n as f64);
            b[cur].quat = q_mul(q_axis_angle(b[cur].dir, fac), b[cur].quat);
        }
    } else {
        min_twist(&mut b, 0, 1);
        min_twist(&mut b, n - 1, n - 2);
    }
    for (i, p) in b.iter_mut().enumerate() {
        p.quat = q_normalized(q_mul(q_axis_angle(p.dir, tilt_of(i)), p.quat));
    }
    b
}

/// Position, orientation and radius at fraction `ctime` of the path (Blender's
/// `BKE_where_on_path` for an evaluated curve: linear between points, past an open end
/// straight on along the end segment with the end orientation).
fn where_on_path(b: &[PathPoint], accum: &[f64], cyclic: bool, mut ctime: f64) -> (Vec3, Quat, f64) {
    let n = b.len();
    let seg = accum.len();
    let total = accum[seg - 1];
    if cyclic && !(0.0..=1.0).contains(&ctime) {
        ctime -= ctime.floor();
    }
    let goal = ctime * total;
    let idx = if ctime <= 0.0 || ctime >= 1.0 {
        (ctime.clamp(0.0, 1.0) * (seg - 1) as f64) as usize
    } else {
        accum.iter().position(|&l| goal < l).unwrap_or(seg - 1)
    };
    let frac = if idx == 0 { goal / accum[0] } else { (goal - accum[idx - 1]) / (accum[idx] - accum[idx - 1]) };
    let (p1, p2) = if idx + 1 < n { (idx, idx + 1) } else { (idx, 0) };
    let pos = b[p1].pos * (1.0 - frac) + b[p2].pos * frac;
    let f = frac.clamp(0.0, 1.0);
    let quat = q_slerp(b[p1].quat, b[p2].quat, f);
    let radius = b[p1].radius * (1.0 - f) + b[p2].radius * f;
    (pos, quat, radius)
}

/// Blender's Curve modifier with the curve object at the world origin, the path in world
/// coordinates (default curve settings: Bounds Clamp off, Stretch off, Radius on, twist
/// Minimum). Blender works in the curve object's space, so the part's own origin plays no part
/// (measured: a moved part on a curve at the world origin matches Blender within 5e-7). Each
/// vertex is carried along the path by its world coordinate along the deform axis, as arc
/// length (so the part keeps its length; past an open end it continues straight along the
/// end segment), and its other two coordinates are laid out across the path's frame, scaled
/// by the path radius. Negative axes run the part backwards along the path.
pub fn curve_deform(mesh: &PolyMesh, path: &[Vec3], opts: &CurveDeformOpts, op_id: u32) -> Result<PolyMesh, String> {
    const WHAT: &str = "deform(\"curve\")";
    if path.iter().any(|p| !p.is_finite()) || opts.tilt.iter().chain(&opts.radius).any(|v| !v.is_finite()) {
        return Err(format!("{WHAT}: path, tilt and radius must be finite"));
    }
    if !opts.tilt.is_empty() && opts.tilt.len() != path.len() {
        return Err(format!("{WHAT}: tilt= needs one value per path point ({}) or a single value", path.len()));
    }
    if !opts.radius.is_empty() && opts.radius.len() != path.len() {
        return Err(format!("{WHAT}: radius= needs one value per path point ({}) or a single value", path.len()));
    }
    let b = curve_path_points(path, &opts.tilt, &opts.radius, opts.cyclic, opts.end_dirs);
    if b.len() < 2 {
        return Err(format!("{WHAT}: the path needs at least 2 distinct points"));
    }
    let n = b.len();
    let mut accum = Vec::with_capacity(n);
    let mut len = 0.0;
    for i in 0..n - 1 {
        len += (b[i + 1].pos - b[i].pos).len();
        accum.push(len);
    }
    if opts.cyclic {
        accum.push(len + (b[0].pos - b[n - 1].pos).len());
    }
    let total = accum[accum.len() - 1];
    if total <= 1e-12 {
        return Err(format!("{WHAT}: the path has zero length"));
    }
    let axis = opts.axis.code();
    let index = axis % 3;
    let steps = ((total / 0.1).ceil() as usize).clamp(8, 24);
    let mut base = crate::deform::deform_base(mesh, AXIS_CHARS[index], steps, false, op_id);
    base.surface = mesh.surface;
    let w = opts.influence.weights(&base, WHAT)?;
    let upflag = if axis == 0 || axis == 2 { 1 } else { 0 };
    let mut out = base.clone();
    for (i, v) in out.verts.iter_mut().enumerate() {
        if w[i] <= 0.0 {
            continue;
        }
        let co = *v;
        let fac = if axis > 2 { -comp(co, index) / total } else { comp(co, index) / total };
        let (loc, quat, radius) = where_on_path(&b, &accum, opts.cyclic, fac);
        let quat = q_normalized(quat_apply_track(quat, axis, upflag));
        let mut cent = vec_apply_track(co, axis);
        set_comp(&mut cent, index, 0.0);
        let cent = cent * radius;
        let q = q_rotate(quat, cent) + loc;
        *v = co.lerp(q, w[i]);
    }
    crate::validity::finish_moved(&base, out, WHAT, "use a path with gentler bends (fillet_path) or a thinner part")
}

// ---------------------------------------------------------------------------------------------
// Laplacian and corrective smoothing (D5)
// ---------------------------------------------------------------------------------------------

/// Vertex neighbours (sorted, unique) through face edges.
pub fn neighbours(mesh: &PolyMesh) -> Vec<Vec<usize>> {
    let mut adj = vec![Vec::new(); mesh.verts.len()];
    for (a, b) in edge_list(mesh) {
        adj[a].push(b);
        adj[b].push(a);
    }
    for n in &mut adj {
        n.sort_unstable();
    }
    adj
}

/// Vertices on open edges (an edge used by one face).
pub fn boundary_verts(mesh: &PolyMesh) -> Vec<bool> {
    let mut count: std::collections::HashMap<(usize, usize), usize> = std::collections::HashMap::new();
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 0..n {
            let (a, b) = (f.verts[k], f.verts[(k + 1) % n]);
            if a != b {
                *count.entry(crate::mesh::edge_key(a, b)).or_insert(0) += 1;
            }
        }
    }
    let mut on = vec![false; mesh.verts.len()];
    for ((a, b), c) in count {
        if c == 1 {
            on[a] = true;
            on[b] = true;
        }
    }
    on
}

/// Most smoothing iterations in one call (as `smooth_verts`).
pub use crate::mesh_tools::MAX_SMOOTH_ITERATIONS;

/// Settings of [`laplacian_smooth`].
#[derive(Debug, Clone)]
pub struct LaplacianSmoothOpts {
    /// Implicit step per iteration (Blender's Lambda Factor, in neighbour-average units).
    pub lambda: f64,
    /// Step for vertices on open edges (Blender's Lambda Border); `None` = `lambda`.
    pub lambda_border: Option<f64>,
    pub iterations: usize,
    /// Rescale about the centroid to the original volume after each iteration (solids only).
    pub preserve_volume: bool,
    pub influence: Influence,
}

impl Default for LaplacianSmoothOpts {
    fn default() -> Self {
        Self { lambda: 0.5, lambda_border: None, iterations: 1, preserve_volume: true, influence: Influence::all() }
    }
}

/// Volume enclosed by `mesh`'s faces at positions `pos`, each face split into a fan from its first
/// corner: the measure Blender's Smooth Laplacian preserves (`compute_volume` in
/// MOD_laplaciansmooth.cc), so a bent quad counts with the same diagonal as in Blender.
fn fan_volume(mesh: &PolyMesh, pos: &[Vec3]) -> f64 {
    let mut vol = 0.0;
    for f in &mesh.faces {
        let Some(&a) = f.verts.first() else { continue };
        for k in 1..f.verts.len().saturating_sub(1) {
            let (p, q, r) = (pos[a], pos[f.verts[k]], pos[f.verts[k + 1]]);
            vol += p.dot(q.cross(r));
        }
    }
    vol / 6.0
}

/// Blender's Smooth Laplacian modifier: each iteration solves the implicit (backward Euler)
/// Laplacian step `(1 + l) p'_i - l * mean(p'_j) = p_i` over the vertex neighbours (`l` =
/// `lambda`, or `lambda_border` on open edges), so large steps stay stable; with
/// `preserve_volume` the result is scaled about its centroid back to the original volume, which
/// removes the shrinking of plain smoothing. Vertices outside the selection stay fixed; those in
/// the falloff move by their weight.
pub fn laplacian_smooth(mesh: &PolyMesh, opts: &LaplacianSmoothOpts) -> Result<PolyMesh, String> {
    const WHAT: &str = "laplacian_smooth";
    let lb = opts.lambda_border.unwrap_or(opts.lambda);
    if !opts.lambda.is_finite() || !lb.is_finite() || opts.lambda < 0.0 || lb < 0.0 {
        return Err(format!("{WHAT}: lambda must be >= 0 (got {})", opts.lambda));
    }
    if opts.iterations > MAX_SMOOTH_ITERATIONS {
        return Err(format!("{WHAT}: iterations must be 0..={MAX_SMOOTH_ITERATIONS} (got {})", opts.iterations));
    }
    if mesh.faces.is_empty() {
        return Err(format!("{WHAT}: part has no faces"));
    }
    let w = opts.influence.weights(mesh, WHAT)?;
    let adj = neighbours(mesh);
    let border = if mesh.surface { boundary_verts(mesh) } else { vec![false; mesh.verts.len()] };
    let v0 = fan_volume(mesh, &mesh.verts);
    let mut cur = mesh.verts.clone();
    for _ in 0..opts.iterations {
        let rhs = cur.clone();
        let mut x = cur.clone();
        // Gauss-Seidel on the diagonally dominant system; fixed vertices keep their rhs.
        for _sweep in 0..100 {
            let mut change: f64 = 0.0;
            for i in 0..x.len() {
                if w[i] <= 0.0 || adj[i].is_empty() {
                    continue;
                }
                let l = if border[i] { lb } else { opts.lambda } * w[i];
                let mut avg = Vec3::ZERO;
                for &j in &adj[i] {
                    avg += x[j];
                }
                avg = avg / adj[i].len() as f64;
                let nx = (rhs[i] + avg * l) / (1.0 + l);
                change = change.fmax((nx - x[i]).len_sq());
                x[i] = nx;
            }
            if change.sqrt() <= 1e-12 * (1.0 + v0.abs().fcbrt()) {
                break;
            }
        }
        if opts.preserve_volume && !mesh.surface && v0 > 0.0 {
            let v1 = fan_volume(mesh, &x);
            if v1 > 0.0 {
                let s = (v0 / v1).fcbrt();
                // Scale about the centroid of the moved vertices so fixed ones barely move.
                let (mut c, mut n) = (Vec3::ZERO, 0.0);
                for i in 0..x.len() {
                    if w[i] > 0.0 {
                        c += x[i] * w[i];
                        n += w[i];
                    }
                }
                let c = if n > 0.0 { c / n } else { Vec3::ZERO };
                for i in 0..x.len() {
                    if w[i] > 0.0 {
                        let target = c + (x[i] - c) * s;
                        x[i] = x[i].lerp(target, w[i]);
                    }
                }
            }
        }
        cur = x;
    }
    let mut out = mesh.clone();
    out.verts = cur;
    finish(mesh, out, WHAT)
}

/// Orthonormal frame at vertex `i`: the vertex normal, and its first neighbour's direction
/// projected onto the tangent plane.
fn vertex_frame(verts: &[Vec3], normals: &[Vec3], adj: &[Vec<usize>], i: usize) -> Option<(Vec3, Vec3, Vec3)> {
    let n = normals[i];
    if n.len_sq() < 0.5 {
        return None;
    }
    for &j in &adj[i] {
        let e = verts[j] - verts[i];
        let t = e - n * e.dot(n);
        if t.len_sq() > 1e-24 {
            let t = t.normalized();
            return Some((t, n.cross(t), n));
        }
    }
    None
}

/// Smoothing of Blender's Corrective Smooth (Smooth Type).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorrectiveSmoothType {
    /// Simple: each vertex moves `factor` of the way to the mean of its neighbours.
    Simple,
    /// Length Weight: neighbours weighted by edge length (Blender doubles the factor).
    LengthWeighted,
}

impl CorrectiveSmoothType {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "simple" => Ok(Self::Simple),
            "length_weighted" | "length_weight" | "length" => Ok(Self::LengthWeighted),
            other => Err(format!("unknown smooth_type \"{other}\" (simple, length_weighted)")),
        }
    }
}

/// Settings of [`corrective_smooth_with`] (Blender's defaults in brackets).
#[derive(Debug, Clone, Copy)]
pub struct CorrectiveOpts {
    /// Factor (0.5).
    pub factor: f64,
    /// Repeat (5).
    pub iterations: usize,
    /// Scale (1).
    pub scale: f64,
    /// Smooth Type (Simple).
    pub smooth_type: CorrectiveSmoothType,
    /// Only Smooth (off): the smoothed positions, no detail restored.
    pub only_smooth: bool,
    /// Pin Boundaries (off): vertices on open edges are not smoothed.
    pub pin_boundary: bool,
}

impl Default for CorrectiveOpts {
    fn default() -> Self {
        Self { factor: 0.5, iterations: 5, scale: 1.0, smooth_type: CorrectiveSmoothType::Simple, only_smooth: false, pin_boundary: false }
    }
}

/// Blender's smooth_iter__simple / smooth_iter__length_weight (Jacobi steps over the edges).
fn cs_smooth(pos: &mut [Vec3], edges: &[(usize, usize)], weights: &[f64], o: &CorrectiveOpts) {
    let n = pos.len();
    let mut count = vec![0.0f64; n];
    for &(a, b) in edges {
        count[a] += 1.0;
        count[b] += 1.0;
    }
    let mut delta = vec![Vec3::ZERO; n];
    let mut lens = vec![0.0f64; n];
    for _ in 0..o.iterations {
        for &(a, b) in edges {
            let mut d = pos[b] - pos[a];
            if o.smooth_type == CorrectiveSmoothType::LengthWeighted {
                let l = d.len();
                d = d * l;
                lens[a] += l;
                lens[b] += l;
            }
            delta[a] += d;
            delta[b] = delta[b] - d;
        }
        for (i, p) in pos.iter_mut().enumerate() {
            let k = match o.smooth_type {
                CorrectiveSmoothType::Simple => o.factor * weights[i] / if count[i] > 0.0 { count[i] } else { 1.0 },
                CorrectiveSmoothType::LengthWeighted => {
                    let div = lens[i] * count[i];
                    if div > 1.192_092_9e-6 {
                        2.0 * o.factor * weights[i] / div
                    } else {
                        0.0
                    }
                }
            };
            *p += delta[i] * k;
            delta[i] = Vec3::ZERO;
            lens[i] = 0.0;
        }
    }
}

/// Blender's calc_tangent_ortho.
fn cs_ortho(ts: &mut [Vec3; 3]) {
    ts[2] = ts[2].normalized();
    let (ta, tb) = (ts[0], ts[1]);
    ts[1] = ts[2].cross(ta);
    if ts[1].dot(tb) < 0.0 {
        ts[1] = -ts[1];
    }
    ts[0] = ta - ts[2] * ts[2].dot(ta);
    let ta2 = ta.dot(ta);
    let b = if ta2 > 0.0 { ts[0] * (ts[0].dot(ts[1]) / ta2) } else { Vec3::ZERO };
    ts[1] = ts[1] - ts[2] * ts[2].dot(ts[1]) - b;
    ts[0] = ts[0].normalized();
    ts[1] = ts[1].normalized();
}

/// Blender's calc_tangent_spaces: one frame per face corner (in face order) with its corner
/// angle as weight.
fn cs_tangents(mesh: &PolyMesh, pos: &[Vec3]) -> Vec<(usize, [Vec3; 3], f64)> {
    let mut out = Vec::new();
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 0..n {
            let (p, c, nx) = (f.verts[(k + n - 1) % n], f.verts[k], f.verts[(k + 1) % n]);
            let dp = (pos[p] - pos[c]).normalized();
            let dn = (pos[c] - pos[nx]).normalized();
            let mut ts = [dn - dp, dp + dn, Vec3::ZERO];
            ts[2] = ts[1].cross(ts[0]);
            cs_ortho(&mut ts);
            out.push((c, ts, dn.dot(dp).clamp(-1.0, 1.0).facos().abs()));
        }
    }
    out
}

/// Coordinates of `v` in the basis `ts` (Blender inverts the frame, or transposes it when singular).
fn cs_in_frame(ts: &[Vec3; 3], v: Vec3) -> Vec3 {
    let (a, b, c) = (ts[0], ts[1], ts[2]);
    let det = a.dot(b.cross(c));
    if det != 0.0 {
        Vec3::new(v.dot(b.cross(c)), v.dot(c.cross(a)), v.dot(a.cross(b))) / det
    } else {
        Vec3::new(a.dot(v), b.dot(v), c.dot(v))
    }
}

/// Blender's Corrective Smooth: smooth the part, then put back the detail the smoothing takes
/// from `rest` (rest minus smoothed rest, carried in per-corner tangent frames, weighted by the
/// corner angles). The influence weights and `vgroup` (Blender's vertex group, one weight per
/// vertex) scale the smoothing per vertex, as Blender does.
pub fn corrective_smooth_with(
    mesh: &PolyMesh,
    rest: &PolyMesh,
    o: &CorrectiveOpts,
    influence: &Influence,
    vgroup: Option<&[f64]>,
) -> Result<PolyMesh, String> {
    const WHAT: &str = "corrective_smooth";
    if !o.factor.is_finite() || !o.scale.is_finite() {
        return Err(format!("{WHAT}: factor and scale must be finite"));
    }
    if o.iterations > MAX_SMOOTH_ITERATIONS {
        return Err(format!("{WHAT}: iterations must be 0..={MAX_SMOOTH_ITERATIONS} (got {})", o.iterations));
    }
    if mesh.faces.is_empty() {
        return Err(format!("{WHAT}: part has no faces"));
    }
    if rest.verts.len() != mesh.verts.len() {
        return Err(format!(
            "{WHAT}: rest must have the same vertices as the part ({} vs {}); use the part before a deformer, with no subdivs= on the deformer (subdivide first)",
            rest.verts.len(),
            mesh.verts.len()
        ));
    }
    let mut w = influence.weights(mesh, WHAT)?;
    if let Some(vg) = vgroup {
        for (wi, g) in w.iter_mut().zip(vg) {
            *wi *= g;
        }
    }
    let mut edge_faces: std::collections::HashMap<(usize, usize), usize> = std::collections::HashMap::new();
    for f in &mesh.faces {
        let n = f.verts.len();
        for k in 0..n {
            let (a, b) = (f.verts[k], f.verts[(k + 1) % n]);
            if a != b {
                *edge_faces.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
    }
    let mut edges: Vec<(usize, usize)> = edge_faces.keys().copied().collect();
    edges.sort_unstable();
    if o.pin_boundary {
        for (&(a, b), &k) in &edge_faces {
            if k == 1 {
                w[a] = 0.0;
                w[b] = 0.0;
            }
        }
    }
    let mut out = mesh.clone();
    cs_smooth(&mut out.verts, &edges, &w, o);
    if !o.only_smooth {
        let mut rest_s = rest.verts.clone();
        cs_smooth(&mut rest_s, &edges, &w, o);
        let deltas: Vec<Vec3> = cs_tangents(mesh, &rest_s).iter().map(|(c, ts, _)| cs_in_frame(ts, rest.verts[*c] - rest_s[*c])).collect();
        let frames = cs_tangents(mesh, &out.verts);
        let mut wsum = vec![0.0f64; out.verts.len()];
        for (c, _, wt) in &frames {
            wsum[*c] += wt;
        }
        for ((c, ts, wt), d) in frames.iter().zip(&deltas) {
            if wsum[*c] > 0.0 {
                let back = ts[0] * d.x + ts[1] * d.y + ts[2] * d.z;
                out.verts[*c] += back * (wt / wsum[*c] * o.scale);
            }
        }
    }
    finish(mesh, out, WHAT)
}

/// Blender's Smooth Corrective modifier with Simple smoothing ([`corrective_smooth_with`]):
/// smooth the part, then add back the detail the rest shape had over its own smoothed version.
/// `rest` must have the same vertices as the part (the part before a deformer); `scale`
/// multiplies the detail.
pub fn corrective_smooth(
    mesh: &PolyMesh,
    rest: &PolyMesh,
    factor: f64,
    iterations: usize,
    scale: f64,
    influence: &Influence,
) -> Result<PolyMesh, String> {
    let o = CorrectiveOpts { factor, iterations, scale, ..CorrectiveOpts::default() };
    corrective_smooth_with(mesh, rest, &o, influence, None)
}

// ---------------------------------------------------------------------------------------------
// Warp (D7)
// ---------------------------------------------------------------------------------------------

/// Falloff of [`warp`]: Blender's curve names, `None` (every vertex fully, radius ignored), or
/// Blender's Custom Curve ([`WarpOpts::curve`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WarpFalloff {
    None,
    Curve(Falloff),
    Custom,
}

impl WarpFalloff {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Ok(Self::None),
            "curve" | "custom" => Ok(Self::Custom),
            other => Falloff::parse(other).map(Self::Curve).map_err(|e| format!("{e}, curve or none")),
        }
    }
}

/// Settings of [`warp`].
#[derive(Debug, Clone)]
pub struct WarpOpts {
    pub from: Vec3,
    pub to: Vec3,
    /// Extra rotation (degrees, Euler XYZ) and scale of the `to` frame relative to `from`.
    pub rot_deg: Vec3,
    pub scale: Vec3,
    pub radius: f64,
    pub strength: f64,
    pub falloff: WarpFalloff,
    /// The custom curve of [`WarpFalloff::Custom`] (`None`: Blender's default, a straight line).
    pub curve: Option<crate::curve_map::CurveMap>,
    /// Blender's Preserve Volume: blend the transform itself (location, rotation along the
    /// shortest arc, scale) by the falloff instead of the moved positions.
    pub preserve_volume: bool,
    /// Blender's texture: each vertex's factor is multiplied by the texture's value.
    pub texture: Option<crate::blender_tex::ModTexture>,
    /// Blender's vertex group weights (one per vertex): they scale the strength, and a vertex
    /// at weight 0 stays.
    pub vgroup: Option<Vec<f64>>,
    pub subdivs: usize,
    pub influence: Influence,
}

impl Default for WarpOpts {
    fn default() -> Self {
        Self {
            from: Vec3::ZERO,
            to: Vec3::ZERO,
            rot_deg: Vec3::ZERO,
            scale: Vec3::splat(1.0),
            radius: 1.0,
            strength: 1.0,
            falloff: WarpFalloff::Curve(Falloff::Smooth),
            curve: None,
            preserve_volume: false,
            texture: None,
            vgroup: None,
            subdivs: 0,
            influence: Influence::all(),
        }
    }
}

/// Blender's Warp modifier: the space around `from` is carried to `to` (with the optional extra
/// rotation and scale about `from`); a vertex at distance `d` from `from` moves by
/// `strength * curve(1 - d / radius)` of the way.
pub fn warp(mesh: &PolyMesh, o: &WarpOpts, max_faces: usize, op_id: u32) -> Result<PolyMesh, String> {
    const WHAT: &str = "warp";
    if !o.from.is_finite() || !o.to.is_finite() || !o.rot_deg.is_finite() || !o.scale.is_finite() {
        return Err(format!("{WHAT}: from, to, rot and scale must be finite"));
    }
    if !o.strength.is_finite() {
        return Err(format!("{WHAT}: strength must be finite"));
    }
    if o.falloff != WarpFalloff::None && (!o.radius.is_finite() || o.radius <= 0.0) {
        return Err(format!("{WHAT}: radius must be > 0 (got {})", o.radius));
    }
    if o.preserve_volume && o.scale.x * o.scale.y * o.scale.z <= 0.0 {
        return Err(format!("{WHAT}: preserve_volume needs a positive scale"));
    }
    let base = refine(mesh, o.subdivs, max_faces, op_id, WHAT)?;
    let w = o.influence.weights(&base, WHAT)?;
    if let Some(g) = &o.vgroup {
        if g.len() != base.verts.len() {
            return Err(format!("{WHAT}: vgroup= needs subdivs=0"));
        }
    }
    let tex = o.texture.as_ref().map(|t| t.values(&base)).transpose().map_err(|e| format!("{WHAT}: {e}"))?;
    // The `to` frame in the `from` frame: x -> t + M x, M = R * diag(scale). Blender's negative
    // strength inverts the rotation and scale and negates the offset.
    let r = Vec3::euler_xyz_deg_matrix(o.rot_deg.x, o.rot_deg.y, o.rot_deg.z);
    let mut m = [[0.0; 3]; 3];
    for (row, rr) in m.iter_mut().zip(&r) {
        *row = [rr[0] * o.scale.x, rr[1] * o.scale.y, rr[2] * o.scale.z];
    }
    let mut t = o.to - o.from;
    let mut strength = o.strength;
    if strength < 0.0 {
        strength = -strength;
        m = invert3(&m).ok_or_else(|| format!("{WHAT}: a negative strength needs an invertible scale"))?;
        t = -t;
    }
    // Preserve Volume: Blender's mat4_to_loc_rot_size of the final matrix (column lengths, the
    // normalized columns as the rotation).
    let size = Vec3::new(
        (m[0][0] * m[0][0] + m[1][0] * m[1][0] + m[2][0] * m[2][0]).sqrt(),
        (m[0][1] * m[0][1] + m[1][1] * m[1][1] + m[2][1] * m[2][1]).sqrt(),
        (m[0][2] * m[0][2] + m[1][2] * m[1][2] + m[2][2] * m[2][2]).sqrt(),
    );
    let mut rot = m;
    for row in &mut rot {
        row[0] /= size.x;
        row[1] /= size.y;
        row[2] /= size.z;
    }
    let q = quat_from_mat3(&rot);
    let mut out = base.clone();
    for (i, p) in out.verts.iter_mut().enumerate() {
        if w[i] <= 0.0 {
            continue;
        }
        // Blender's vertex group weight times strength; a vertex at weight 0 stays.
        let weight = match &o.vgroup {
            Some(g) => {
                let k = g[i] * strength;
                if k <= 0.0 {
                    continue;
                }
                k
            }
            None => strength,
        };
        let d = (*p - o.from).len();
        let fall = match o.falloff {
            WarpFalloff::None => 1.0,
            _ if d >= o.radius => continue,
            WarpFalloff::Curve(c) => {
                let mut x = c.weight(1.0 - d / o.radius);
                if c == Falloff::Random {
                    x *= crate::noise::random(i as f64);
                }
                x
            }
            WarpFalloff::Custom => {
                let x = 1.0 - d / o.radius;
                o.curve.as_ref().map_or(x, |c| c.eval(x))
            }
        };
        let mut fac = w[i] * weight * fall;
        if let Some(tv) = &tex {
            fac *= tv[i];
        }
        if fac == 0.0 {
            continue;
        }
        let l = *p - o.from;
        if o.preserve_volume && fac != 1.0 {
            // Blender's blend_m4_m4m4(unit, final, fac): location and scale lerped, rotation
            // slerped from the identity, applied in the `from` frame.
            let s = Vec3::splat(1.0).lerp(size, fac);
            let rb = quat_to_mat3(slerp_from_identity(q, fac));
            *p = o.from + t * fac + Vec3::new(l.x * s.x, l.y * s.y, l.z * s.z).mul_mat3(&rb);
        } else {
            let target = o.from + t + l.mul_mat3(&m);
            *p = p.lerp(target, fac);
        }
    }
    finish(&base, out, WHAT)
}

/// Inverse of a 3x3 matrix (`None` when singular).
fn invert3(m: &[[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let c = |r: usize, k: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (k1, k2) = ((k + 1) % 3, (k + 2) % 3);
        m[r1][k1] * m[r2][k2] - m[r1][k2] * m[r2][k1]
    };
    let det = m[0][0] * c(0, 0) + m[0][1] * c(0, 1) + m[0][2] * c(0, 2);
    if !det.is_finite() || det.abs() < 1e-300 {
        return None;
    }
    let mut inv = [[0.0; 3]; 3];
    for (r, row) in inv.iter_mut().enumerate() {
        for (k, v) in row.iter_mut().enumerate() {
            *v = c(k, r) / det;
        }
    }
    Some(inv)
}

/// Unit quaternion `[w, x, y, z]` of a rotation matrix (Blender's `mat3_to_quat`), with `w >= 0`.
fn quat_from_mat3(m: &[[f64; 3]; 3]) -> [f64; 4] {
    let tr = m[0][0] + m[1][1] + m[2][2];
    let q = if tr > 0.0 {
        let s = 2.0 * (1.0 + tr).sqrt();
        [0.25 * s, (m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = 2.0 * (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt();
        [(m[2][1] - m[1][2]) / s, 0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s]
    } else if m[1][1] > m[2][2] {
        let s = 2.0 * (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt();
        [(m[0][2] - m[2][0]) / s, (m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s]
    } else {
        let s = 2.0 * (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt();
        [(m[1][0] - m[0][1]) / s, (m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s]
    };
    let n = q.iter().map(|c| c * c).sum::<f64>().sqrt();
    let sign = if q[0] < 0.0 { -1.0 } else { 1.0 };
    q.map(|c| sign * c / n)
}

/// Blender's `interp_qt_qtqt(identity, q, t)` (shortest arc; `q[0] >= 0`).
fn slerp_from_identity(q: [f64; 4], t: f64) -> [f64; 4] {
    let cosom = q[0];
    let (sc1, sc2) = if 1.0 - cosom > 1e-4 {
        let omega = cosom.clamp(-1.0, 1.0).facos();
        let sinom = omega.fsin();
        (((1.0 - t) * omega).fsin() / sinom, (t * omega).fsin() / sinom)
    } else {
        (1.0 - t, t)
    };
    [sc1 + sc2 * q[0], sc2 * q[1], sc2 * q[2], sc2 * q[3]]
}

/// Rotation matrix of a quaternion `[w, x, y, z]` (normalised first).
fn quat_to_mat3(q: [f64; 4]) -> [[f64; 3]; 3] {
    let n = q.iter().map(|c| c * c).sum::<f64>().sqrt();
    let [w, x, y, z] = q.map(|c| c / n);
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
        [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x)],
        [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

// ---------------------------------------------------------------------------------------------
// Wave (D8)
// ---------------------------------------------------------------------------------------------

/// Which coordinates the wave travels along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveMotion {
    /// Straight wave fronts moving along X (Blender Motion X only).
    X,
    /// Along Y.
    Y,
    /// Circular ripples from the start point (Blender Motion X and Y).
    XY,
}

impl WaveMotion {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "x" => Ok(Self::X),
            "y" => Ok(Self::Y),
            "xy" | "yx" | "radial" | "circular" => Ok(Self::XY),
            o => Err(format!("unknown wave axis '{o}' (use \"x\", \"y\" or \"xy\")")),
        }
    }
}

/// Settings of [`wave`] (Blender's Wave modifier names and defaults).
#[derive(Debug, Clone)]
pub struct WaveOpts {
    /// Scene time (Blender's current frame).
    pub time: f64,
    /// Blender's Time Offset: the wave starts at `time_offset`.
    pub time_offset: f64,
    /// Blender's Life Time: after `lifetime` time units the wave dies down over `damping`
    /// (0 = forever).
    pub lifetime: f64,
    /// Blender's Damping Time (0 means 10, as in Blender).
    pub damping: f64,
    pub height: f64,
    pub width: f64,
    pub narrowness: f64,
    pub speed: f64,
    pub motion: WaveMotion,
    /// Start position (x, y) of the wave, from the part origin (Blender's object-space start).
    pub start: (f64, f64),
    /// Distance from the start beyond which the wave fades out (0 = no falloff).
    pub falloff: f64,
    /// Move along vertex normals instead of +Z (Blender's Normals option).
    pub normals: bool,
    /// The normal components used with `normals` (Blender's X / Y / Z toggles).
    pub normal_axes: [bool; 3],
    /// Blender's Cyclic: a train of pulses every `2 * width` behind the front.
    pub cyclic: bool,
    /// Blender's texture: the wave height at each vertex is scaled by its value.
    pub texture: Option<crate::blender_tex::ModTexture>,
    pub subdivs: usize,
    pub influence: Influence,
}

impl Default for WaveOpts {
    fn default() -> Self {
        Self {
            time: 0.0,
            time_offset: 0.0,
            lifetime: 0.0,
            damping: 10.0,
            height: 0.5,
            width: 1.5,
            narrowness: 1.5,
            speed: 0.25,
            motion: WaveMotion::XY,
            start: (0.0, 0.0),
            falloff: 0.0,
            normals: false,
            normal_axes: [true; 3],
            cyclic: true,
            texture: None,
            subdivs: 0,
            influence: Influence::all(),
        }
    }
}

/// Blender's Wave modifier (`MOD_wave.cc`) at `time`: with `s` the distance from `start` (along
/// X, Y, or radial) minus `speed * (time - time_offset)`, a vertex with `-width < s < width`
/// rises by `height * (exp(-(s * narrowness)^2) - exp(-(width * narrowness)^2))` along +Z (or
/// its normal), times the falloff `1 - d / falloff`. Cyclic wraps `s` into a train of pulses
/// every `2 * width` behind the front; ahead of the front the surface stays flat. After
/// `lifetime` the height dies down as `1 - sqrt(t / damping)`. A texture scales the height by its
/// value at each vertex; normals are Blender's vertex normals (custom normals when the part has
/// them).
pub fn wave(mesh: &PolyMesh, o: &WaveOpts, max_faces: usize, op_id: u32) -> Result<PolyMesh, String> {
    const WHAT: &str = "wave";
    for (name, v) in [
        ("time", o.time),
        ("time_offset", o.time_offset),
        ("lifetime", o.lifetime),
        ("damping", o.damping),
        ("height", o.height),
        ("speed", o.speed),
        ("start", o.start.0),
        ("start", o.start.1),
    ] {
        if !v.is_finite() {
            return Err(format!("{WHAT}: {name} must be finite"));
        }
    }
    if !o.width.is_finite() || o.width <= 0.0 || !o.narrowness.is_finite() || o.narrowness <= 0.0 {
        return Err(format!("{WHAT}: width and narrowness must be > 0"));
    }
    if !o.falloff.is_finite() || o.falloff < 0.0 {
        return Err(format!("{WHAT}: falloff must be >= 0"));
    }
    let base = refine(mesh, o.subdivs, max_faces, op_id, WHAT)?;
    let w = o.influence.weights(&base, WHAT)?;
    let normals = if o.normals { crate::displace_blender::vert_normals(&base) } else { Vec::new() };
    let tex = match &o.texture {
        Some(t) => Some(t.values(&base).map_err(|e| format!("{WHAT}: {e}"))?),
        None => None,
    };
    let damp = if o.damping == 0.0 { 10.0 } else { o.damping };
    let elapsed = o.time - o.time_offset;
    let mut lifefac = o.height;
    if o.lifetime != 0.0 && elapsed > o.lifetime {
        let x = elapsed - o.lifetime;
        lifefac = if x > damp { 0.0 } else { o.height * (1.0 - (x / damp).sqrt()) };
    }
    let minfac = (-(o.width * o.narrowness) * (o.width * o.narrowness)).fexp();
    let mut out = base.clone();
    if lifefac != 0.0 {
        for (i, p) in out.verts.iter_mut().enumerate() {
            if w[i] <= 0.0 {
                continue;
            }
            // Blender's start position is in object space: from the part origin.
            let (dx, dy) = (p.x - mesh.origin.x - o.start.0, p.y - mesh.origin.y - o.start.1);
            let dist = match o.motion {
                WaveMotion::X => dx,
                WaveMotion::Y => dy,
                WaveMotion::XY => (dx * dx + dy * dy).sqrt(),
            };
            let mut s = dist - elapsed * o.speed;
            if o.cyclic {
                // C `fmodf`: the remainder keeps the sign of the dividend.
                s = (s - o.width) % (2.0 * o.width) + o.width;
            }
            let fall = if o.falloff != 0.0 { (1.0 - dist.abs() / o.falloff).clamp(0.0, 1.0) } else { 1.0 };
            if fall == 0.0 || s <= -o.width || s >= o.width {
                continue;
            }
            let mut g = (-(s * o.narrowness) * (s * o.narrowness)).fexp() - minfac;
            if let Some(t) = &tex {
                g *= t[i];
            }
            let a = lifefac * g * fall * w[i];
            if o.normals {
                let n = normals[i];
                let d = Vec3::new(
                    if o.normal_axes[0] { n.x } else { 0.0 },
                    if o.normal_axes[1] { n.y } else { 0.0 },
                    if o.normal_axes[2] { n.z } else { 0.0 },
                );
                *p += d * a;
            } else {
                p.z += a;
            }
        }
    }
    finish(&base, out, WHAT)
}

// ---------------------------------------------------------------------------------------------
// Mesh filters (S1)
// ---------------------------------------------------------------------------------------------

/// Sculpt-mode mesh filters as operations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Filter {
    /// Move along vertex normals by a distance (Blender's Inflate filter).
    Inflate(f64),
    /// Even out vertex spacing without changing the shape: each pass moves every vertex by
    /// `factor` toward its neighbours' mean, keeping only the part of the move in its tangent
    /// plane (Blender's Relax filter).
    Relax { factor: f64, iterations: usize },
    /// The opposite of smoothing: each pass moves every vertex away from its neighbours' mean by
    /// `factor` of the distance, deepening creases and ridges (Blender's Sharpen filter).
    Sharpen { factor: f64, iterations: usize },
    /// Blender's Smooth filter / Smooth Vertices limited to a selection: each pass moves every
    /// vertex `factor` of the way toward the mean of its edge midpoints.
    Smooth { factor: f64, iterations: usize },
}

/// The op name a filter reports under.
pub fn filter_name(filter: Filter) -> &'static str {
    match filter {
        Filter::Inflate(_) => "inflate",
        Filter::Relax { .. } => "relax",
        Filter::Sharpen { .. } => "sharpen",
        Filter::Smooth { .. } => "smooth_verts",
    }
}

/// Apply a mesh filter to the influenced vertices (`weight` scales each move).
pub fn mesh_filter(mesh: &PolyMesh, filter: Filter, influence: &Influence) -> Result<PolyMesh, String> {
    let w = influence.weights(mesh, filter_name(filter))?;
    mesh_filter_weighted(mesh, filter, &w)
}

/// [`mesh_filter`] with explicit per-vertex weights (one per vertex, `0..=1`), each step of
/// every iteration scaled by its vertex's weight (Blender's Smooth modifier with a vertex group).
pub fn mesh_filter_weighted(mesh: &PolyMesh, filter: Filter, w: &[f64]) -> Result<PolyMesh, String> {
    let what = filter_name(filter);
    if w.len() != mesh.verts.len() {
        return Err(format!("{what}: {} weights for {} vertices", w.len(), mesh.verts.len()));
    }
    let (amount, iterations) = match filter {
        Filter::Inflate(d) => (d, 1),
        Filter::Relax { factor, iterations } | Filter::Sharpen { factor, iterations } | Filter::Smooth { factor, iterations } => {
            (factor, iterations)
        }
    };
    if !amount.is_finite() {
        return Err(format!("{what}: the amount must be finite (got {amount})"));
    }
    if iterations > MAX_SMOOTH_ITERATIONS {
        return Err(format!("{what}: iterations must be 0..={MAX_SMOOTH_ITERATIONS} (got {iterations})"));
    }
    if mesh.faces.is_empty() {
        return Err(format!("{what}: part has no faces"));
    }
    let adj = neighbours(mesh);
    let mut out = mesh.clone();
    for _ in 0..iterations {
        let prev = out.verts.clone();
        let normals = if matches!(filter, Filter::Inflate(_) | Filter::Relax { .. }) { vertex_normals(&out) } else { Vec::new() };
        for i in 0..prev.len() {
            if w[i] <= 0.0 || adj[i].is_empty() {
                continue;
            }
            let mean = |pts: &[Vec3]| adj[i].iter().fold(Vec3::ZERO, |a, &j| a + pts[j]) / adj[i].len() as f64;
            let d = match filter {
                Filter::Inflate(dist) => normals[i] * dist,
                Filter::Relax { factor, .. } => {
                    let m = mean(&prev) - prev[i];
                    let n = normals[i];
                    (m - n * m.dot(n)) * factor
                }
                Filter::Sharpen { factor, .. } => (prev[i] - mean(&prev)) * factor,
                Filter::Smooth { factor, .. } => {
                    let mid = adj[i].iter().fold(Vec3::ZERO, |a, &j| a + (prev[i] + prev[j]) * 0.5) / adj[i].len() as f64;
                    (mid - prev[i]) * factor
                }
            };
            out.verts[i] = prev[i] + d * w[i];
        }
    }
    finish(mesh, out, what)
}

// ---------------------------------------------------------------------------------------------
// Cage deformation (D9)
// ---------------------------------------------------------------------------------------------

/// Same vertices (the deformed copy of a rest shape; only its vertex positions are used, so faces
/// split into triangles by the edit that moved it do not matter).
fn same_topology(a: &PolyMesh, b: &PolyMesh) -> bool {
    a.verts.len() == b.verts.len()
}

/// Triangles of every face (fan / ear clipping of the rest layout), as vertex indices.
fn triangles(mesh: &PolyMesh) -> Vec<[usize; 3]> {
    let mut out = Vec::with_capacity(mesh.faces.len() * 2);
    for fi in 0..mesh.faces.len() {
        out.extend(mesh.triangulate_face(fi));
    }
    out
}

/// Most `vertices x cage triangles` products `mesh_deform` evaluates.
pub const MAX_CAGE_WORK: usize = 60_000_000;

/// Mean value coordinates of `p` with respect to a closed triangle cage (Ju, Schaefer and
/// Warren 2005), accumulated straight into the deformed position `sum w_j * moved_j / sum w_j`.
fn mvc_point(p: Vec3, rest: &[Vec3], moved: &[Vec3], tris: &[[usize; 3]], eps: f64) -> Option<Vec3> {
    use std::f64::consts::PI;
    let n = rest.len();
    let mut d = vec![0.0; n];
    let mut u = vec![Vec3::ZERO; n];
    for j in 0..n {
        let e = rest[j] - p;
        d[j] = e.len();
        if d[j] < eps {
            return Some(moved[j]);
        }
        u[j] = e / d[j];
    }
    let (mut acc, mut total) = (Vec3::ZERO, 0.0);
    for t in tris {
        let l = [(u[t[1]] - u[t[2]]).len(), (u[t[2]] - u[t[0]]).len(), (u[t[0]] - u[t[1]]).len()];
        let th = [2.0 * (l[0] * 0.5).fmin(1.0).fasin(), 2.0 * (l[1] * 0.5).fmin(1.0).fasin(), 2.0 * (l[2] * 0.5).fmin(1.0).fasin()];
        let h = 0.5 * (th[0] + th[1] + th[2]);
        if PI - h < 1e-9 {
            // p lies on this triangle: 2D barycentric coordinates.
            let w = [th[0].fsin() * d[t[2]] * d[t[1]], th[1].fsin() * d[t[0]] * d[t[2]], th[2].fsin() * d[t[1]] * d[t[0]]];
            let s = w[0] + w[1] + w[2];
            if s <= 0.0 {
                return None;
            }
            return Some((moved[t[0]] * w[0] + moved[t[1]] * w[1] + moved[t[2]] * w[2]) / s);
        }
        let det = u[t[0]].dot(u[t[1]].cross(u[t[2]]));
        let sign = if det < 0.0 { -1.0 } else { 1.0 };
        let mut c = [0.0; 3];
        let mut s = [0.0; 3];
        let mut skip = false;
        for i in 0..3 {
            let (ip, im) = ((i + 1) % 3, (i + 2) % 3);
            c[i] = (2.0 * h.fsin() * (h - th[i]).fsin()) / (th[ip].fsin() * th[im].fsin()) - 1.0;
            s[i] = sign * (1.0 - c[i] * c[i]).fmax(0.0).sqrt();
            if s[i].abs() <= 1e-9 || !c[i].is_finite() {
                skip = true;
            }
        }
        if skip {
            // p is in the triangle's plane but outside it: it contributes nothing.
            continue;
        }
        for i in 0..3 {
            let (ip, im) = ((i + 1) % 3, (i + 2) % 3);
            let w = (th[i] - c[ip] * th[im] - c[im] * th[ip]) / (d[t[i]] * th[ip].fsin() * s[im]);
            if w.is_finite() {
                acc += moved[t[i]] * w;
                total += w;
            }
        }
    }
    if total.abs() < 1e-300 || !total.is_finite() {
        return None;
    }
    Some(acc / total)
}

/// Blender's Mesh Deform modifier with mean value coordinates: every vertex is written as a
/// weighted mean of the closed cage's rest vertices, then rebuilt from the deformed cage's
/// vertices, so the part follows the cage smoothly (inside or outside it). `cage_moved` must have
/// the same vertices as `cage_rest`. A cage that did not move changes nothing.
pub fn mesh_deform(
    mesh: &PolyMesh,
    cage_rest: &PolyMesh,
    cage_moved: &PolyMesh,
    subdivs: usize,
    influence: &Influence,
    max_faces: usize,
    op_id: u32,
) -> Result<PolyMesh, String> {
    const WHAT: &str = "mesh_deform";
    if !same_topology(cage_rest, cage_moved) {
        return Err(format!("{WHAT}: the deformed cage must have the same vertices as the rest cage ({} vs {}; move a copy of it with transform, set_position, lattice ...)", cage_moved.verts.len(), cage_rest.verts.len()));
    }
    let inv = crate::invariants::MeshInvariants::compute(cage_rest);
    if cage_rest.surface || !inv.watertight || inv.boundary_edges > 0 || inv.non_manifold_edges > 0 {
        return Err(format!("{WHAT}: the cage must be a closed solid (watertight, manifold)"));
    }
    if cage_moved.verts.iter().any(|v| !v.is_finite()) {
        return Err(format!("{WHAT}: the deformed cage has non-finite vertices"));
    }
    let base = refine(mesh, subdivs, max_faces, op_id, WHAT)?;
    let w = influence.weights(&base, WHAT)?;
    let tris = triangles(cage_rest);
    let work = base.verts.len().saturating_mul(tris.len());
    if work > MAX_CAGE_WORK {
        return Err(format!(
            "{WHAT}: {} vertices x {} cage triangles is too much work (limit {MAX_CAGE_WORK}); use a coarser cage or fewer subdivs",
            base.verts.len(),
            tris.len()
        ));
    }
    let bb = cage_rest.aabb();
    let eps = 1e-12 * bb.size().len().fmax(1e-9);
    let mut out = base.clone();
    for (i, p) in out.verts.iter_mut().enumerate() {
        if w[i] <= 0.0 {
            continue;
        }
        let q = mvc_point(*p, &cage_rest.verts, &cage_moved.verts, &tris, eps)
            .ok_or_else(|| format!("{WHAT}: vertex {i} at ({:.3}, {:.3}, {:.3}) has no mean value coordinates (degenerate cage?)", p.x, p.y, p.z))?;
        *p = p.lerp(q, w[i]);
    }
    finish(&base, out, WHAT)
}

/// Barycentric coordinates of `q` (on or near the triangle `a b c`).
fn barycentric(q: Vec3, a: Vec3, b: Vec3, c: Vec3) -> [f64; 3] {
    let (v0, v1, v2) = (b - a, c - a, q - a);
    let (d00, d01, d11) = (v0.dot(v0), v0.dot(v1), v1.dot(v1));
    let (d20, d21) = (v2.dot(v0), v2.dot(v1));
    let den = d00 * d11 - d01 * d01;
    if den.abs() < 1e-300 {
        return [1.0, 0.0, 0.0];
    }
    let v = (d11 * d20 - d01 * d21) / den;
    let w = (d00 * d21 - d01 * d20) / den;
    [1.0 - v - w, v, w]
}

/// Orthonormal frame of a triangle: first edge, in-plane perpendicular, normal.
fn tri_frame(a: Vec3, b: Vec3, c: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
    let n = (b - a).cross(c - a);
    if n.len_sq() < 1e-30 {
        return None;
    }
    let n = n.normalized();
    let t = (b - a).normalized();
    Some((t, n.cross(t), n))
}

/// Most triangles one vertex binds to in `surface_deform`.
const MAX_BIND_TRIS: usize = 16;

/// Blender's Surface Deform modifier: each vertex is bound to the target triangles nearest to it
/// (its closest point in barycentric coordinates plus its offset in the triangle's frame,
/// blended over the nearby triangles by inverse distance to the power `falloff`), then follows
/// those triangles from `target_rest` to `target_moved`. The targets must have the same
/// vertices. A target that did not move changes nothing.
#[expect(clippy::too_many_arguments, reason = "mirrors the Surface Deform modifier's settings; the public signature is used by the language layer")]
pub fn surface_deform(
    mesh: &PolyMesh,
    target_rest: &PolyMesh,
    target_moved: &PolyMesh,
    falloff: f64,
    subdivs: usize,
    influence: &Influence,
    max_faces: usize,
    op_id: u32,
) -> Result<PolyMesh, String> {
    const WHAT: &str = "surface_deform";
    if !same_topology(target_rest, target_moved) {
        return Err(format!("{WHAT}: the deformed target must have the same vertices as the rest target ({} vs {})", target_moved.verts.len(), target_rest.verts.len()));
    }
    if !falloff.is_finite() || !(0.0..=16.0).contains(&falloff) {
        return Err(format!("{WHAT}: falloff must be 0..=16 (got {falloff})"));
    }
    if target_moved.verts.iter().any(|v| !v.is_finite()) {
        return Err(format!("{WHAT}: the deformed target has non-finite vertices"));
    }
    let tris = triangles(target_rest);
    let mut soup = PolyMesh::new();
    soup.verts = target_rest.verts.clone();
    for t in &tris {
        soup.add_face(smallvec::SmallVec::from_slice(t), 0, None);
    }
    let bvh = crate::bvh::TriBvh::build(&soup);
    if bvh.is_empty() {
        return Err(format!("{WHAT}: the target has no faces with area"));
    }
    let base = refine(mesh, subdivs, max_faces, op_id, WHAT)?;
    let w = influence.weights(&base, WHAT)?;
    let tb = target_rest.aabb();
    let scale = tb.size().len().fmax(1e-9);
    let mut cand: Vec<usize> = Vec::new();
    let mut out = base.clone();
    for (i, p) in out.verts.iter_mut().enumerate() {
        if w[i] <= 0.0 {
            continue;
        }
        let Some(hit) = bvh.closest_point(*p) else { continue };
        let r = hit.dist * 1.5 + 1e-3 * scale;
        let q = crate::math::Aabb { min: *p - Vec3::splat(r), max: *p + Vec3::splat(r) };
        bvh.query_aabb(&q, 0.0, &mut cand);
        let mut near: Vec<(f64, usize)> = cand
            .iter()
            .map(|&ti| {
                let t = &bvh.tris()[ti];
                let cp = crate::bvh::closest_pt_on_tri(*p, t.v0, t.v1, t.v2);
                ((cp - *p).len(), ti)
            })
            .filter(|(d, _)| *d <= r)
            .collect();
        if near.is_empty() {
            near.push((hit.dist, hit.tri_idx));
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        near.truncate(MAX_BIND_TRIS);
        let eps = 1e-6 * scale;
        let (mut acc, mut total) = (Vec3::ZERO, 0.0);
        for (dist, ti) in near {
            let fi = bvh.tris()[ti].face_idx;
            let [ia, ib, ic] = [soup.faces[fi].verts[0], soup.faces[fi].verts[1], soup.faces[fi].verts[2]];
            let (a, b, c) = (target_rest.verts[ia], target_rest.verts[ib], target_rest.verts[ic]);
            let (a2, b2, c2) = (target_moved.verts[ia], target_moved.verts[ib], target_moved.verts[ic]);
            let (Some((t0, s0, n0)), Some((t1, s1, n1))) = (tri_frame(a, b, c), tri_frame(a2, b2, c2)) else { continue };
            let cp = crate::bvh::closest_pt_on_tri(*p, a, b, c);
            let bc = barycentric(cp, a, b, c);
            let off = *p - cp;
            let cp2 = a2 * bc[0] + b2 * bc[1] + c2 * bc[2];
            let moved = cp2 + t1 * off.dot(t0) + s1 * off.dot(s0) + n1 * off.dot(n0);
            let wt = 1.0 / (dist + eps).fpowf(falloff);
            acc += moved * wt;
            total += wt;
        }
        if total > 0.0 {
            *p = p.lerp(acc / total, w[i]);
        }
    }
    finish(&base, out, WHAT)
}

// ---------------------------------------------------------------------------------------------
// Laplacian deform (D10)
// ---------------------------------------------------------------------------------------------

/// One anchor group of [`laplacian_deform`]: its vertices are moved rigidly (rotated about their
/// median by `rot_deg`, then moved by `offset`) and held there.
#[derive(Debug, Clone)]
pub struct Anchor {
    pub sel: VertSelector,
    pub offset: Vec3,
    pub rot_deg: Vec3,
}

/// Most solver iterations of the conjugate-gradient solve.
const MAX_CG_ITERS: usize = 2000;

/// Blender's Laplacian Deform modifier: the anchor vertices are put where their anchors say, and
/// every other vertex is solved for so that each vertex keeps its Laplacian coordinate (its
/// offset from its neighbours' mean, i.e. the surface detail), in the least-squares sense.
/// `iterations` > 1 re-orients the detail vectors in the new local frames and solves again
/// (Blender's Repeat), so rotated regions keep their detail upright. Vertices in no anchor are
/// free; a connected piece with no anchor stays where it is.
pub fn laplacian_deform(mesh: &PolyMesh, anchors: &[Anchor], iterations: usize, max_faces: usize, subdivs: usize, op_id: u32) -> Result<PolyMesh, String> {
    const WHAT: &str = "laplacian_deform";
    if anchors.is_empty() {
        return Err(format!("{WHAT}: needs at least one anchor (sel, move)"));
    }
    if iterations == 0 || iterations > 20 {
        return Err(format!("{WHAT}: iterations must be 1..=20 (got {iterations})"));
    }
    let base = refine(mesh, subdivs, max_faces, op_id, WHAT)?;
    let n = base.verts.len();
    let used = used_verts(&base);
    let adj = neighbours(&base);
    // Anchor targets (a later anchor wins on overlap).
    let mut fixed: Vec<Option<Vec3>> = vec![None; n];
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
            fixed[v] = Some(median + (base.verts[v] - median).mul_mat3(&m) + a.offset);
        }
    }
    let free: Vec<usize> = (0..n).filter(|&v| used[v] && fixed[v].is_none() && !adj[v].is_empty()).collect();
    if free.is_empty() {
        return Err(format!("{WHAT}: every vertex is anchored; nothing is left to solve (anchor fewer vertices)"));
    }
    // Uniform Laplacian L p_i = p_i - mean(p_j); detail vectors in local frames of the rest shape.
    let lap = |pts: &[Vec3], i: usize| -> Vec3 {
        if adj[i].is_empty() {
            return Vec3::ZERO;
        }
        pts[i] - adj[i].iter().fold(Vec3::ZERO, |s, &j| s + pts[j]) / adj[i].len() as f64
    };
    let rest = &base.verts;
    let rest_n = vertex_normals(&base);
    let delta0: Vec<Vec3> = (0..n).map(|i| lap(rest, i)).collect();
    let local: Vec<Option<Vec3>> = (0..n)
        .map(|i| vertex_frame(rest, &rest_n, &adj, i).map(|(t, b, nn)| Vec3::new(delta0[i].dot(t), delta0[i].dot(b), delta0[i].dot(nn))))
        .collect();
    let mut cur = rest.clone();
    for (v, f) in fixed.iter().enumerate() {
        if let Some(p) = f {
            cur[v] = *p;
        }
    }
    let mut is_free = vec![false; n];
    for &v in &free {
        is_free[v] = true;
    }
    let mut delta = delta0;
    for it in 0..iterations {
        if it > 0 {
            // Re-orient the detail vectors in the current frames.
            let mut tmp = base.clone();
            tmp.verts = cur.clone();
            let nn = vertex_normals(&tmp);
            for i in 0..n {
                if let (Some(l), Some((t, b, nrm))) = (local[i], vertex_frame(&cur, &nn, &adj, i)) {
                    delta[i] = t * l.x + b * l.y + nrm * l.z;
                }
            }
        }
        cur = solve_laplacian(&cur, &adj, &is_free, &delta, &lap)?;
    }
    let mut out = base.clone();
    out.verts = cur;
    finish(&base, out, WHAT)
}

/// Least-squares solve of `L p = delta` for the free vertices (the others fixed at `start`), by
/// conjugate gradients on the normal equations `L^T L x = L^T (delta - L p_fixed)`, matrix-free.
fn solve_laplacian(
    start: &[Vec3],
    adj: &[Vec<usize>],
    is_free: &[bool],
    delta: &[Vec3],
    lap: &dyn Fn(&[Vec3], usize) -> Vec3,
) -> Result<Vec<Vec3>, String> {
    let n = start.len();
    // Lᵀ y for the uniform Laplacian: (Lᵀy)_j = y_j - sum over i with j in N(i) of y_i / deg_i.
    let lt = |y: &[Vec3]| -> Vec<Vec3> {
        let mut out = y.to_vec();
        for i in 0..n {
            if adj[i].is_empty() {
                continue;
            }
            let s = y[i] / adj[i].len() as f64;
            for &j in &adj[i] {
                out[j] = out[j] - s;
            }
        }
        out
    };
    let ata = |x: &[Vec3]| -> Vec<Vec3> {
        let y: Vec<Vec3> = (0..n).map(|i| lap(x, i)).collect();
        let mut z = lt(&y);
        for j in 0..n {
            if !is_free[j] {
                z[j] = Vec3::ZERO;
            }
        }
        z
    };
    // Residual r = Lᵀ(delta - L p) restricted to the free vertices, starting from `start`.
    let mut x = start.to_vec();
    let lp: Vec<Vec3> = (0..n).map(|i| delta[i] - lap(&x, i)).collect();
    let mut r = lt(&lp);
    for j in 0..n {
        if !is_free[j] {
            r[j] = Vec3::ZERO;
        }
    }
    let dot = |a: &[Vec3], b: &[Vec3]| a.iter().zip(b).map(|(p, q)| p.dot(*q)).sum::<f64>();
    let mut d = r.clone();
    let mut rr = dot(&r, &r);
    let r0 = rr.fmax(1e-300);
    for _ in 0..MAX_CG_ITERS {
        if rr <= 1e-24 * r0 || rr < 1e-30 {
            break;
        }
        // The matrix is applied to the direction only (fixed vertices contribute through r).
        let mut dd = d.clone();
        for j in 0..n {
            if !is_free[j] {
                dd[j] = Vec3::ZERO;
            }
        }
        let ad = ata(&dd);
        let dad = dot(&dd, &ad);
        if dad <= 0.0 || !dad.is_finite() {
            break;
        }
        let alpha = rr / dad;
        for j in 0..n {
            if is_free[j] {
                x[j] += dd[j] * alpha;
                r[j] = r[j] - ad[j] * alpha;
            }
        }
        let rr_new = dot(&r, &r);
        let beta = rr_new / rr;
        for j in 0..n {
            d[j] = r[j] + d[j] * beta;
        }
        rr = rr_new;
    }
    if x.iter().any(|p| !p.is_finite()) {
        return Err("laplacian_deform: the solve did not converge".into());
    }
    Ok(x)
}

/// One point of Blender's bevel list for [`crate::curve_geom::make_tube_blender`]: position,
/// the section's x and y axes (Blender's `mul_qt_v3(quat, X / Y)`), and the point radius.
pub(crate) struct BevelFrame {
    pub pos: Vec3,
    pub x_axis: Vec3,
    pub y_axis: Vec3,
    pub radius: f64,
}

/// Blender's bevel-list frames of a 3D poly path (minimum twist, tilt in radians), the same
/// frames the Curve modifier uses.
pub(crate) fn blender_path_frames(points: &[Vec3], tilt: &[f64], radius: &[f64], cyclic: bool, end_dirs: Option<(Vec3, Vec3)>) -> Vec<BevelFrame> {
    curve_path_points(points, tilt, radius, cyclic, end_dirs)
        .into_iter()
        .map(|p| BevelFrame { pos: p.pos, x_axis: q_rotate(p.quat, Vec3::X), y_axis: q_rotate(p.quat, Vec3::Y), radius: p.radius })
        .collect()
}
