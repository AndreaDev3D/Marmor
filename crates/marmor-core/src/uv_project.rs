//! UV projections and layout tools (parity backlog U2, U4):
//!
//! - `uv_project("cube"|"cylinder"|"sphere"|"view", ...)`: Blender's Cube / Cylinder / Sphere
//!   Projection and Project from View (orthographic).
//! - `uv_projectors([...])`: the UV Project modifier (each face takes the projector it faces
//!   most; projectors are directions or transforms, optionally perspective).
//! - `uv_warp(...)`: the UV Warp modifier (offset, scale, rotation about a centre, and the
//!   transform between two objects).
//! - `lightmap_pack`, `follow_active_quads`, `smart_project`.
//!
//! All of them only write face UVs.

use crate::fmath::Fmath;
use crate::marks::UnionFind;
use crate::math::Vec3;
use crate::mesh::{edge_key, PolyMesh};
use crate::uv_pack::{self, PackItem, PackOptions, PackShape};
use crate::uv_unwrap::{face_components, Distortion, Topology};
use crate::hash::{HashMap, HashSet};
use std::f64::consts::PI;

/// Projection frame: `right`, `up`, and `dir` towards the viewer / pole axis.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub right: Vec3,
    pub up: Vec3,
    pub dir: Vec3,
}

impl Frame {
    /// Frame looking against `dir` (from the viewer at `+dir`): world Z up unless `dir` is
    /// vertical, then world Y.
    pub fn facing(dir: Vec3) -> Result<Self, String> {
        if !(dir.is_finite() && dir.len_sq() > 1e-24) {
            return Err("direction must be a non-zero (x,y,z)".into());
        }
        let d = dir.normalized();
        let up0 = if d.z.abs() > 0.999 { Vec3::Y } else { Vec3::Z };
        let right = up0.cross(d).normalized();
        let up = d.cross(right).normalized();
        Ok(Self { right, up, dir: d })
    }

    /// Named view (`top`, `front`, ...) with the render view axes, or `x`/`-y`/... directions.
    pub fn named(s: &str) -> Result<Self, String> {
        let k = s.trim().to_ascii_lowercase();
        if let Ok((r, u)) = crate::render::view_axes(&k) {
            return Ok(Self { right: r, up: u, dir: r.cross(u) });
        }
        Self::facing(crate::knife::parse_dir_name(&k)?)
    }

    /// Frame whose pole (`dir`) is the given axis; for z it is the world frame.
    pub fn polar(axis: Vec3) -> Result<Self, String> {
        if !(axis.is_finite() && axis.len_sq() > 1e-24) {
            return Err("axis must be a non-zero (x,y,z)".into());
        }
        let a = axis.normalized();
        if (a - Vec3::Z).len() < 1e-12 {
            return Ok(Self { right: Vec3::X, up: Vec3::Y, dir: Vec3::Z });
        }
        if (a - Vec3::X).len() < 1e-12 {
            return Ok(Self { right: Vec3::Y, up: Vec3::Z, dir: Vec3::X });
        }
        if (a - Vec3::Y).len() < 1e-12 {
            return Ok(Self { right: Vec3::Z, up: Vec3::X, dir: Vec3::Y });
        }
        let f = Self::facing(a)?;
        Ok(f)
    }

    fn local(&self, p: Vec3) -> Vec3 {
        Vec3::new(p.dot(self.right), p.dot(self.up), p.dot(self.dir))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projection {
    Cube,
    Cylinder,
    Sphere,
    View,
}

impl Projection {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "cube" | "box" => Ok(Self::Cube),
            "cylinder" | "cyl" | "tube" => Ok(Self::Cylinder),
            "sphere" => Ok(Self::Sphere),
            "view" | "from_view" | "planar" => Ok(Self::View),
            o => Err(format!("unknown projection '{o}' (use \"cube\", \"cylinder\", \"sphere\" or \"view\")")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pole {
    Pinch,
    Fan,
}

/// Blender's `direction` of the cylinder and sphere projections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolarDirection {
    /// `ALIGN_TO_OBJECT`: the pole is the frame's `dir` (the part's Z unless `axis=` says otherwise).
    Object,
    /// `VIEW_ON_EQUATOR`: the view (`frame`) looks at the equator; the pole is the view's up axis.
    Equator,
    /// `VIEW_ON_POLES`: the view looks down the pole.
    Poles,
}

impl PolarDirection {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "object" | "align_to_object" => Ok(Self::Object),
            "equator" | "view_on_equator" => Ok(Self::Equator),
            "poles" | "pole" | "view_on_poles" => Ok(Self::Poles),
            o => Err(format!("unknown direction '{o}' (use \"object\", \"equator\" or \"poles\")")),
        }
    }
}

/// Blender's `align`: where u = 0 lies around the pole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolarAlign {
    /// `POLAR_ZX`: polar 0 is X.
    Zx,
    /// `POLAR_ZY`: polar 0 is Y.
    Zy,
}

impl PolarAlign {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "zx" | "polar_zx" | "x" => Ok(Self::Zx),
            "zy" | "polar_zy" | "y" => Ok(Self::Zy),
            o => Err(format!("unknown align '{o}' (use \"zx\" or \"zy\")")),
        }
    }
}

/// A camera for `uv_project("view", camera=...)` (Blender's Project from View through the
/// active camera): an object at `pos` with rotation `rot_deg` (XYZ Euler) looking down its -Z.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub pos: Vec3,
    pub rot_deg: Vec3,
    /// Perspective horizontal field of view in degrees (Blender: `2 atan(sensor / 2 / lens)`,
    /// 39.6 for the default 50 mm lens and 36 mm sensor); `None` with `ortho_scale` set.
    pub fov_deg: Option<f64>,
    /// Orthographic camera width in world units.
    pub ortho_scale: Option<f64>,
    /// Lens shift (x, y) in units of the frame width.
    pub shift: (f64, f64),
}

#[derive(Clone, Debug)]
pub struct ProjectOptions {
    pub kind: Projection,
    /// Pole axis (cylinder, sphere, `direction` object) or the view frame (view; cylinder and
    /// sphere with `direction` equator / poles, where the default frame is Blender's headless
    /// identity view, i.e. looking down -Z).
    pub frame: Frame,
    pub direction: PolarDirection,
    pub align: PolarAlign,
    /// Blender's Preserve Seams: flood the projection across faces, stopping at seams, so each
    /// seam-bounded island stays continuous in u (islands follow each other one unit apart).
    pub seams: bool,
    /// View: Blender's `orthographic=True` (u, v are the view's right / up coordinates as they are,
    /// with no centring or scaling).
    pub orthographic: bool,
    /// View through a camera.
    pub camera: Option<Camera>,
    /// Camera: render resolution `(width, height)` whose aspect the frame takes (Blender's
    /// `camera_bounds`); `None`: a square frame.
    pub camera_bounds: Option<(f64, f64)>,
    /// Projection centre (default: bounding-box centre).
    pub center: Option<Vec3>,
    /// Cube size (cube), radius (cylinder, sphere), world units per UV unit (view; default:
    /// the largest extent of the projected faces).
    pub scale: Option<f64>,
    pub pole: Pole,
    pub scale_to_bounds: bool,
    pub clip_to_bounds: bool,
    /// Texture width / height (U squeezed by `1/aspect`).
    pub aspect: f64,
    pub faces: Option<Vec<usize>>,
}

impl Default for ProjectOptions {
    fn default() -> Self {
        Self {
            kind: Projection::Cube,
            frame: Frame { right: Vec3::X, up: Vec3::Y, dir: Vec3::Z },
            direction: PolarDirection::Object,
            align: PolarAlign::Zx,
            seams: false,
            orthographic: false,
            camera: None,
            camera_bounds: None,
            center: None,
            scale: None,
            pole: Pole::Pinch,
            scale_to_bounds: false,
            clip_to_bounds: false,
            aspect: 1.0,
            faces: None,
        }
    }
}

fn face_list(mesh: &PolyMesh, faces: &Option<Vec<usize>>) -> Result<Vec<usize>, String> {
    let f: Vec<usize> = match faces {
        Some(f) => {
            let mut f: Vec<usize> = f.iter().copied().filter(|&i| i < mesh.faces.len()).collect();
            f.sort_unstable();
            f.dedup();
            f
        }
        None => (0..mesh.faces.len()).collect(),
    };
    if f.is_empty() {
        return Err("the face selection is empty".into());
    }
    Ok(f)
}

fn bbox_center(mesh: &PolyMesh, faces: &[usize]) -> Vec3 {
    let mut lo = Vec3::splat(f64::INFINITY);
    let mut hi = Vec3::splat(f64::NEG_INFINITY);
    for &f in faces {
        for &v in &mesh.faces[f].verts {
            lo = lo.min(mesh.verts[v]);
            hi = hi.max(mesh.verts[v]);
        }
    }
    (lo + hi) * 0.5
}

fn bbox_size(mesh: &PolyMesh, faces: &[usize]) -> Vec3 {
    let mut lo = Vec3::splat(f64::INFINITY);
    let mut hi = Vec3::splat(f64::NEG_INFINITY);
    for &f in faces {
        for &v in &mesh.faces[f].verts {
            lo = lo.min(mesh.verts[v]);
            hi = hi.max(mesh.verts[v]);
        }
    }
    hi - lo
}

/// Blender's `snap_coordinate`: into [0, 1], snapping to the ends within a quarter texel of a
/// 65536-texel texture.
fn snap_coordinate(mut u: f64) -> f64 {
    if u < 0.0 {
        u += 1.0;
    }
    const EPS: f64 = 0.25 / 65536.0;
    if u < EPS {
        0.0
    } else if 1.0 - EPS < u {
        1.0
    } else {
        u
    }
}

/// Blender's `map_to_tube`: `(u, v, regular)`; corners on the axis are poles at u = 0.5.
fn map_to_tube(p: [f64; 3]) -> (f64, f64, bool) {
    let [x, y, z] = p;
    let v = (z + 1.0) / 2.0;
    if x * x + y * y < 1e-12 {
        (0.5, v, false)
    } else {
        (snap_coordinate(x.fatan2(-y) / (2.0 * PI)), v, true)
    }
}

/// Blender's `map_to_sphere`.
fn map_to_sphere(p: [f64; 3]) -> (f64, f64, bool) {
    let [x, y, z] = p;
    const EPS: f64 = 0.25 / 65536.0;
    let len_xy = (x * x + y * y).sqrt();
    let v = snap_coordinate(len_xy.fatan2(-z) / PI);
    if len_xy <= z.abs() * EPS {
        (0.5, v, false)
    } else {
        (snap_coordinate(x.fatan2(-y) / (2.0 * PI)), v, true)
    }
}

/// Blender's `uv_map_mirror`: faces that straddle the u = 0/1 wrap get their left corners moved
/// one turn right; with `fan`, pole corners take the mean u of their regular neighbours.
fn uv_map_mirror(uvs: &mut [[f64; 2]], regular: &[bool], fan: bool) {
    let n = uvs.len();
    if n == 0 {
        return;
    }
    // Exact ties (a corner exactly half a turn away, e.g. on a 16-sided cap) stay put, as
    // Blender's single-precision result does on its own primitives.
    const EPS: f64 = 1e-9;
    let mut right = -1.0e30f64;
    for p in uvs.iter_mut() {
        if p[0] >= 1.0 {
            p[0] -= 1.0;
        }
        right = right.fmax(p[0]);
    }
    let left = uvs.iter().map(|p| p[0]).filter(|&u| right <= u + 0.5 + EPS).fold(1.0e30, f64::fmin);
    for p in uvs.iter_mut() {
        if p[0] + 0.5 < right - EPS && 2.0 * p[0] + 1.0 < left + right - EPS {
            p[0] += 1.0;
        }
    }
    if !fan {
        return;
    }
    let (mut lo, mut hi) = (1.0e30f64, -1.0e30f64);
    let mut poles = 0;
    for i in 0..n {
        if regular[i] {
            lo = lo.fmin(uvs[i][0]);
            hi = hi.fmax(uvs[i][0]);
        } else {
            poles += 1;
        }
    }
    if poles == 0 || poles == n {
        return;
    }
    for i in 0..n {
        if regular[i] {
            continue;
        }
        let (ip, im) = ((i + 1) % n, (i + n - 1) % n);
        let (mut u, mut sum) = (0.0, 0.0);
        if regular[ip] {
            u += uvs[ip][0];
            sum += 1.0;
        }
        if regular[im] {
            u += uvs[im][0];
            sum += 1.0;
        }
        if sum == 0.0 {
            u += lo + hi;
            sum += 2.0;
        }
        uvs[i][0] = u / sum;
    }
}

/// Cosine and sine of a whole number of quarter turns, exactly.
fn quarter_cs(deg: f64) -> (f64, f64) {
    match ((deg / 90.0).round() as i64).rem_euclid(4) {
        0 => (1.0, 0.0),
        1 => (0.0, 1.0),
        2 => (-1.0, 0.0),
        _ => (0.0, -1.0),
    }
}

/// Blender's `uv_map_transform` (rows of the 3x3 matrix applied after `frame.local`).
fn polar_matrix(o: &ProjectOptions, radius: f64) -> [[f64; 3]; 3] {
    let ir = 1.0 / radius;
    match o.direction {
        PolarDirection::Object => match o.align {
            PolarAlign::Zx => [[ir, 0.0, 0.0], [0.0, ir, 0.0], [0.0, 0.0, ir]],
            // rotmat[0][0] = 0, [0][1] = 1, [1][0] = -1, [1][1] = 0 (column-major): (x, y) -> (-y, x).
            PolarAlign::Zy => [[0.0, -ir, 0.0], [ir, 0.0, 0.0], [0.0, 0.0, ir]],
        },
        PolarDirection::Equator | PolarDirection::Poles => {
            let eq = o.direction == PolarDirection::Equator;
            let up = if eq { 90.0 } else { 0.0 };
            let side = if (o.align == PolarAlign::Zy) == eq { 90.0 } else { 0.0 };
            // rotside about z by side + 180 degrees; rotup about x by `up`, scaled by 1 / radius.
            let (cs, sn) = quarter_cs(side + 180.0);
            let (c, s) = quarter_cs(up);
            let rside = [[cs, sn, 0.0], [-sn, cs, 0.0], [0.0, 0.0, 1.0]];
            let rup = [[ir, 0.0, 0.0], [0.0, c * ir, s * ir], [0.0, -s * ir, c * ir]];
            let mut m = [[0.0; 3]; 3];
            for (r, row) in m.iter_mut().enumerate() {
                for (k, cell) in row.iter_mut().enumerate() {
                    *cell = (0..3).map(|j| rup[r][j] * rside[j][k]).sum();
                }
            }
            m
        }
    }
}

/// Cylinder / sphere projection of the selected faces (Blender's `uv_cylinder_project` /
/// `uv_sphere_project`, including the Preserve Seams flood fill and the island offsets).
fn polar_project(mesh: &PolyMesh, faces: &[usize], o: &ProjectOptions, c: Vec3) -> Vec<Vec<[f64; 2]>> {
    let m = polar_matrix(o, o.scale.unwrap_or(1.0));
    let fr = o.frame;
    let sphere = o.kind == Projection::Sphere;
    let fan = o.pole == Pole::Fan;
    let map = |v: usize| -> (f64, f64, bool) {
        let l = fr.local(mesh.verts[v] - c).to_array();
        let pv = [0, 1, 2].map(|r| m[r][0] * l[0] + m[r][1] * l[1] + m[r][2] * l[2]);
        if sphere { map_to_sphere(pv) } else { map_to_tube(pv) }
    };
    let mut out: Vec<Vec<[f64; 2]>> = faces.iter().map(|&f| vec![[0.0; 2]; mesh.faces[f].verts.len()]).collect();
    if !o.seams {
        for (k, &f) in faces.iter().enumerate() {
            let mut regular = Vec::with_capacity(out[k].len());
            for (i, &v) in mesh.faces[f].verts.iter().enumerate() {
                let (u, vv, reg) = map(v);
                out[k][i] = [u, vv];
                regular.push(reg);
            }
            uv_map_mirror(&mut out[k], &regular, fan);
        }
        return out;
    }
    // Preserve Seams: flood across non-seam edges, carrying the branch of u.
    let seams: HashSet<(usize, usize)> = mesh.marks.seams.iter().map(|&(a, b)| edge_key(a, b)).collect();
    let mut adj: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    for (k, &f) in faces.iter().enumerate() {
        let fv = &mesh.faces[f].verts;
        for i in 0..fv.len() {
            adj.entry(edge_key(fv[i], fv[(i + 1) % fv.len()])).or_default().push(k);
        }
    }
    let mut tag = vec![false; faces.len()];
    let mut island_offset = 0.0f64;
    for k0 in 0..faces.len() {
        let mut max_u = 0.0f64;
        if !tag[k0] {
            let mut stack = vec![(k0, island_offset + 0.5)];
            while let Some((k, branch)) = stack.pop() {
                if tag[k] {
                    continue;
                }
                tag[k] = true;
                let fv = &mesh.faces[faces[k]].verts;
                let mut regular = Vec::with_capacity(fv.len());
                for i in 0..fv.len() {
                    let (mut u, vv, reg) = map(fv[i]);
                    regular.push(reg);
                    u += (branch - 0.5 - u).ceil();
                    max_u = max_u.fmax(u);
                    out[k][i] = [u, vv];
                    let e = edge_key(fv[i], fv[(i + 1) % fv.len()]);
                    if seams.contains(&e) {
                        continue;
                    }
                    if let Some(nb) = adj.get(&e) {
                        for &k2 in nb {
                            if !tag[k2] {
                                stack.push((k2, u));
                            }
                        }
                    }
                }
                uv_map_mirror(&mut out[k], &regular, fan);
            }
        }
        island_offset = max_u.fmax(island_offset).ceil();
    }
    out
}

/// Blender's correct-aspect (`shrink_loop_uv_by_aspect_ratio`), then scale or clip to bounds
/// (`uv_map_clip_correct`), then write.
fn finish(mesh: &mut PolyMesh, faces: &[usize], mut uvs: Vec<Vec<[f64; 2]>>, aspect: f64, scale_to_bounds: bool, clip: bool) {
    if aspect != 1.0 {
        for p in uvs.iter_mut().flatten() {
            if aspect > 1.0 {
                p[0] = p[0] / aspect + (0.5 - 0.5 / aspect);
            } else {
                p[1] = p[1] * aspect + (0.5 - 0.5 * aspect);
            }
        }
    }
    if scale_to_bounds {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in uvs.iter().flatten() {
            x0 = x0.fmin(p[0]);
            y0 = y0.fmin(p[1]);
            x1 = x1.fmax(p[0]);
            y1 = y1.fmax(p[1]);
        }
        // A flat extent maps to 0, as in Blender.
        let dx = if x1 - x0 > 0.0 { 1.0 / (x1 - x0) } else { 0.0 };
        let dy = if y1 - y0 > 0.0 { 1.0 / (y1 - y0) } else { 0.0 };
        for p in uvs.iter_mut().flatten() {
            *p = [(p[0] - x0) * dx, (p[1] - y0) * dy];
        }
    } else if clip {
        for p in uvs.iter_mut().flatten() {
            *p = [p[0].clamp(0.0, 1.0), p[1].clamp(0.0, 1.0)];
        }
    }
    for (k, &f) in faces.iter().enumerate() {
        mesh.faces[f].uvs = uvs[k].iter().map(|p| [p[0] as f32, p[1] as f32]).collect();
    }
}

/// Blender's `BKE_uvproject_camera_info` + `BKE_uvproject_from_camera` (no panoramic cameras).
fn camera_uv(cam: &Camera, bounds: Option<(f64, f64)>, p: Vec3) -> [f64; 2] {
    let r = |a: Vec3| a.rotate_euler_xyz_deg(cam.rot_deg.x, cam.rot_deg.y, cam.rot_deg.z);
    let d = p - cam.pos;
    // Camera space: x right, y up, z backwards (the camera looks down -z).
    let (x, y, mut z) = (d.dot(r(Vec3::X)), d.dot(r(Vec3::Y)), d.dot(r(Vec3::Z)));
    let (winx, winy) = bounds.unwrap_or((1.0, 1.0));
    let (xasp, yasp) = if winx > winy { (1.0, winx / winy) } else { (winy / winx, 1.0) };
    if z == 0.0 {
        z = 0.00001;
    }
    let (mut u, mut v) = match (cam.ortho_scale, cam.fov_deg) {
        (Some(s), _) => (x / s, y / s),
        (None, fov) => {
            let size = (fov.unwrap_or(39.597_752_709_049_88).to_radians() / 2.0).ftan();
            ((-x * ((1.0 / size) / z)) / 2.0, (-y * ((1.0 / size) / z)) / 2.0)
        }
    };
    u *= xasp;
    v *= yasp;
    [u + 0.5 - cam.shift.0 * xasp, v + 0.5 - cam.shift.1 * yasp]
}

/// `uv_project(kind, ...)`. Returns the number of faces written.
pub fn project(mesh: &mut PolyMesh, o: &ProjectOptions) -> Result<usize, String> {
    let faces = face_list(mesh, &o.faces)?;
    if !(o.aspect.is_finite() && o.aspect > 0.0) {
        return Err("aspect must be > 0".into());
    }
    if let Some(s) = o.scale {
        if !(s.is_finite() && s > 0.0) {
            return Err("scale must be > 0".into());
        }
    }
    if let Some((w, h)) = o.camera_bounds {
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return Err("the camera resolution must be > 0".into());
        }
    }
    if let Some(cam) = &o.camera {
        match (cam.ortho_scale, cam.fov_deg) {
            (Some(s), _) if !(s.is_finite() && s > 0.0) => return Err("ortho_scale must be > 0".into()),
            (None, Some(f)) if !(f.is_finite() && f > 0.0 && f < 180.0) => return Err("fov must be between 0 and 180 degrees".into()),
            _ => {}
        }
    }
    let c = o.center.unwrap_or_else(|| bbox_center(mesh, &faces));
    let fr = o.frame;
    let mut out: Vec<Vec<[f64; 2]>> = Vec::with_capacity(faces.len());
    match o.kind {
        Projection::Cube => {
            // Blender: per face, drop the dominant axis of its normal (`axis_dominant_v3`);
            // uv = 0.5 + (p - c) / size. Without a size, Blender takes the largest dimension of
            // the selection's bounding box (1 when it is flat to a point).
            let size = o.scale.unwrap_or_else(|| {
                let d = bbox_size(mesh, &faces);
                let m = d.x.fmax(d.y).fmax(d.z);
                if m > 0.0 { m } else { 1.0 }
            });
            for &f in &faces {
                let n = mesh.face_normal(f);
                let (ax, ay, az) = (n.x.abs(), n.y.abs(), n.z.abs());
                let (cu, cv) = if az >= ax && az >= ay {
                    (0, 1)
                } else if ay >= ax && ay >= az {
                    (0, 2)
                } else {
                    (1, 2)
                };
                out.push(
                    mesh.faces[f]
                        .verts
                        .iter()
                        .map(|&v| {
                            let d = (mesh.verts[v] - c).to_array();
                            [0.5 + d[cu] / size, 0.5 + d[cv] / size]
                        })
                        .collect(),
                );
            }
        }
        Projection::Cylinder | Projection::Sphere => out = polar_project(mesh, &faces, o, c),
        Projection::View => {
            if o.orthographic {
                // Blender's orthographic Project from View: the view's right / up coordinates.
                for &f in &faces {
                    out.push(mesh.faces[f].verts.iter().map(|&v| [mesh.verts[v].dot(fr.right), mesh.verts[v].dot(fr.up)]).collect());
                }
            } else if let Some(cam) = &o.camera {
                for &f in &faces {
                    out.push(mesh.faces[f].verts.iter().map(|&v| camera_uv(cam, o.camera_bounds, mesh.verts[v])).collect());
                }
            } else {
                let mut ext = 0.0f64;
                for &f in &faces {
                    for &v in &mesh.faces[f].verts {
                        let l = fr.local(mesh.verts[v] - c);
                        ext = ext.fmax(l.x.abs()).fmax(l.y.abs());
                    }
                }
                let size = o.scale.unwrap_or((2.0 * ext).fmax(1e-12));
                for &f in &faces {
                    out.push(
                        mesh.faces[f]
                            .verts
                            .iter()
                            .map(|&v| {
                                let l = fr.local(mesh.verts[v] - c);
                                [0.5 + l.x / size, 0.5 + l.y / size]
                            })
                            .collect(),
                    );
                }
            }
        }
    }
    finish(mesh, &faces, out, o.aspect, o.scale_to_bounds, o.clip_to_bounds);
    Ok(faces.len())
}

// ---------------------------------------------------------------------------------------------
// UV Project modifier
// ---------------------------------------------------------------------------------------------

/// A projector of the UV Project modifier.
#[derive(Clone, Copy, Debug)]
pub enum Projector {
    /// Orthographic, looking against `dir` (from the viewer at `+dir`), through the part centre.
    Direction(Vec3),
    /// A non-camera object (an empty) at `pos` with rotation `rot_deg` (XYZ Euler) and uniform
    /// `scale`, looking down its local -Z. With the global `fov_deg` it is a perspective camera.
    Transform { pos: Vec3, rot_deg: Vec3, scale: f64 },
    /// A camera object at `pos` with rotation `rot_deg`, looking down its local -Z, with its lens
    /// shift.
    Camera { pos: Vec3, rot_deg: Vec3, kind: CameraKind, shift: (f64, f64) },
}

/// The camera type of a camera projector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraKind {
    /// Perspective: the horizontal field of view in degrees (Blender's `angle`, sensor fit Auto).
    Persp { fov_deg: f64 },
    /// Orthographic: Blender's Orthographic Scale.
    Ortho { scale: f64 },
    /// Panoramic: u is the angle around the camera's local Y axis, v the height over the
    /// camera's Orthographic Scale (Blender's `BKE_uvproject_from_camera` for panoramic cameras).
    Pano { scale: f64 },
}

#[derive(Clone, Debug)]
pub struct ProjectorOptions {
    pub projectors: Vec<Projector>,
    /// Field of view in degrees that makes every `Transform` projector a perspective camera.
    pub fov_deg: Option<f64>,
    /// Blender's Aspect X / Y and Scale X / Y: they change camera projectors only.
    pub aspect: (f64, f64),
    pub scale: (f64, f64),
    /// World units across the UV square for non-camera projectors (default: part extent).
    pub size: Option<f64>,
    pub faces: Option<Vec<usize>>,
}

#[derive(Clone, Copy, PartialEq)]
enum ProjKind {
    /// Non-camera object: `0.5 + d / span` (Blender's inverse object matrix, then the 0.5
    /// offset matrix; `span` is `size` times the object's scale).
    Object { span: f64 },
    /// Perspective camera: `tan(fov / 2)`.
    Persp { tan_half: f64 },
    Ortho { scale: f64 },
    Pano { scale: f64 },
}

struct ProjFrame {
    origin: Vec3,
    right: Vec3,
    up: Vec3,
    /// Points from the projector towards the scene.
    look: Vec3,
    kind: ProjKind,
    shift: (f64, f64),
}

fn camera_kind(k: CameraKind) -> Result<ProjKind, String> {
    Ok(match k {
        CameraKind::Persp { fov_deg } if fov_deg.is_finite() && fov_deg > 0.0 && fov_deg < 180.0 => ProjKind::Persp { tan_half: (fov_deg.to_radians() * 0.5).ftan() },
        CameraKind::Persp { .. } => return Err("a camera's fov must be between 0 and 180 degrees".into()),
        CameraKind::Ortho { scale } | CameraKind::Pano { scale } if !(scale.is_finite() && scale > 0.0) => return Err("a camera's ortho scale must be > 0".into()),
        CameraKind::Ortho { scale } => ProjKind::Ortho { scale },
        CameraKind::Pano { scale } => ProjKind::Pano { scale },
    })
}

/// UV of point `d` (relative to the projector) for one projector: Blender's `MOD_uvproject.cc`.
fn projector_uv(fr: &ProjFrame, d: Vec3, aspect: (f64, f64), scale: (f64, f64)) -> [f64; 2] {
    let (x, y, z) = (d.dot(fr.right), d.dot(fr.up), -d.dot(fr.look));
    let (ax, ay) = aspect;
    let (sx, sy) = fr.shift;
    match fr.kind {
        // `projmat` is the inverse object matrix (Aspect and Scale do not apply), then the
        // 0.5 offset matrix.
        ProjKind::Object { span } => [0.5 + x / span, 0.5 + y / span],
        ProjKind::Pano { scale: camsize } => {
            // `BKE_uvproject_camera_info` + `_scale` + `BKE_uvproject_from_camera` (not do_persp).
            let (xasp, yasp) = if ax > ay { (1.0, ax / ay) } else { (ay / ax, 1.0) };
            let angle = x.fatan2(-z) / std::f64::consts::TAU;
            [angle * xasp * scale.0 + 0.5 - sx * xasp, y / camsize * yasp * scale.1 + 0.5 - sy * yasp]
        }
        ProjKind::Persp { .. } | ProjKind::Ortho { .. } => {
            // The camera's window matrix over `BKE_camera_params_compute_viewplane(1, 1, aspx,
            // aspy)` with the view plane times Scale (sensor fit Auto: with Aspect X >= Y the
            // height shrinks by Y / X, otherwise the width grows by X / Y), then the divide by w.
            let (px, py) = match fr.kind {
                ProjKind::Persp { tan_half } => {
                    // Blender divides by w = -z for points behind the camera too.
                    let w = if z == 0.0 { -1e-300 } else { z };
                    (x / (-w * tan_half), y / (-w * tan_half))
                }
                ProjKind::Ortho { scale: os } => (2.0 * x / os, 2.0 * y / os),
                _ => (0.0, 0.0),
            };
            let ycor = ay / ax;
            let (hx, hy) = if ax >= ay { (1.0, ycor) } else { (1.0 / ycor, 1.0) };
            [0.5 + 0.5 * (px / (hx * scale.0) - 2.0 * sx / hx), 0.5 + 0.5 * (py / (hy * scale.1) - 2.0 * sy / hy)]
        }
    }
}

/// UV Project modifier. Returns how many faces each projector took.
pub fn project_modifier(mesh: &mut PolyMesh, o: &ProjectorOptions) -> Result<Vec<usize>, String> {
    if o.projectors.is_empty() || o.projectors.len() > 10 {
        return Err("give 1 to 10 projectors".into());
    }
    for v in [o.aspect.0, o.aspect.1, o.scale.0, o.scale.1] {
        if !(v.is_finite() && v > 0.0) {
            return Err("aspect and scale must be > 0".into());
        }
    }
    let faces = face_list(mesh, &o.faces)?;
    let c = bbox_center(mesh, &faces);
    let axes = |rot_deg: Vec3| [Vec3::X, Vec3::Y, Vec3::Z].map(|a| a.rotate_euler_xyz_deg(rot_deg.x, rot_deg.y, rot_deg.z));
    // Frames first with a placeholder span for non-camera projectors; the span is fixed below.
    let mut frames: Vec<(ProjFrame, f64)> = Vec::with_capacity(o.projectors.len());
    for p in &o.projectors {
        frames.push(match *p {
            Projector::Direction(d) => {
                let f = Frame::facing(d)?;
                (ProjFrame { origin: c, right: f.right, up: f.up, look: -f.dir, kind: ProjKind::Object { span: 1.0 }, shift: (0.0, 0.0) }, 1.0)
            }
            Projector::Transform { pos, rot_deg, scale } => {
                if !(scale.is_finite() && scale > 0.0) {
                    return Err("a projector's scale must be > 0".into());
                }
                let [r, u, z] = axes(rot_deg);
                let kind = match o.fov_deg {
                    Some(f) => camera_kind(CameraKind::Persp { fov_deg: f })?,
                    None => ProjKind::Object { span: 1.0 },
                };
                (ProjFrame { origin: pos, right: r, up: u, look: -z, kind, shift: (0.0, 0.0) }, scale)
            }
            Projector::Camera { pos, rot_deg, kind, shift } => {
                if !(shift.0.is_finite() && shift.1.is_finite()) {
                    return Err("a camera's shift must be finite".into());
                }
                let [r, u, z] = axes(rot_deg);
                (ProjFrame { origin: pos, right: r, up: u, look: -z, kind: camera_kind(kind)?, shift }, 1.0)
            }
        });
    }
    let size = match o.size {
        Some(s) if s.is_finite() && s > 0.0 => s,
        Some(_) => return Err("size must be > 0".into()),
        None => {
            let mut e = 0.0f64;
            for (fr, _) in frames.iter().filter(|(fr, _)| matches!(fr.kind, ProjKind::Object { .. })) {
                for &f in &faces {
                    for &v in &mesh.faces[f].verts {
                        let d = mesh.verts[v] - fr.origin;
                        e = e.fmax(d.dot(fr.right).abs()).fmax(d.dot(fr.up).abs());
                    }
                }
            }
            (2.0 * e).fmax(1e-12)
        }
    };
    let frames: Vec<ProjFrame> = frames
        .into_iter()
        .map(|(mut fr, s)| {
            if let ProjKind::Object { span } = &mut fr.kind {
                *span = size * s;
            }
            fr
        })
        .collect();
    let mut counts = vec![0usize; frames.len()];
    for &f in &faces {
        let n = mesh.face_normal(f);
        let n = if n.len_sq() > 1e-18 { n.normalized() } else { Vec3::Z };
        // The projector the face looks at most directly: Blender compares the face normal with
        // each projector's own +Z axis (for cameras too), the first projector winning ties; a
        // single projector takes every face.
        let best = (0..frames.len())
            .max_by(|&a, &b| {
                // Blender's dot is in float: projectors facing equally in float tie (first wins).
                let score = |i: usize| n.dot(-frames[i].look) as f32;
                score(a).total_cmp(&score(b)).then(b.cmp(&a))
            })
            .unwrap_or(0);
        counts[best] += 1;
        let fr = &frames[best];
        mesh.faces[f].uvs = mesh.faces[f]
            .verts
            .iter()
            .map(|&v| {
                let uv = projector_uv(fr, mesh.verts[v] - fr.origin, o.aspect, o.scale);
                [uv[0] as f32, uv[1] as f32]
            })
            .collect();
    }
    Ok(counts)
}

// ---------------------------------------------------------------------------------------------
// UV Warp modifier
// ---------------------------------------------------------------------------------------------

/// A rigid transform with uniform scale (an "object" for UV Warp).
#[derive(Clone, Copy, Debug)]
pub struct Xform {
    pub pos: Vec3,
    pub rot_deg: Vec3,
    pub scale: f64,
}

impl Xform {
    /// 3x4 matrix (rotation * scale, then translation).
    fn matrix(&self) -> [[f64; 4]; 3] {
        let cols = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| a.rotate_euler_xyz_deg(self.rot_deg.x, self.rot_deg.y, self.rot_deg.z) * self.scale);
        let t = self.pos.to_array();
        let mut m = [[0.0; 4]; 3];
        for r in 0..3 {
            for (c, col) in cols.iter().enumerate() {
                m[r][c] = col.to_array()[r];
            }
            m[r][3] = t[r];
        }
        m
    }
    fn inverse_matrix(&self) -> [[f64; 4]; 3] {
        let m = self.matrix();
        let s2 = (self.scale * self.scale).fmax(1e-300);
        // Inverse of (s R | t) = (R^T / s | -R^T t / s).
        let mut inv = [[0.0; 4]; 3];
        for r in 0..3 {
            for c in 0..3 {
                inv[r][c] = m[c][r] / s2;
            }
        }
        for row in inv.iter_mut() {
            row[3] = -(row[0] * m[0][3] + row[1] * m[1][3] + row[2] * m[2][3]);
        }
        inv
    }
}

fn mul34(a: &[[f64; 4]; 3], b: &[[f64; 4]; 3]) -> [[f64; 4]; 3] {
    let mut m = [[0.0; 4]; 3];
    for r in 0..3 {
        for c in 0..4 {
            let mut s = if c == 3 { a[r][3] } else { 0.0 };
            for k in 0..3 {
                s += a[r][k] * b[k][c];
            }
            m[r][c] = s;
        }
    }
    m
}

#[derive(Clone, Debug)]
pub struct WarpOptions {
    pub offset: (f64, f64),
    pub scale: (f64, f64),
    pub rotate_deg: f64,
    pub center: (f64, f64),
    /// Warp by the transform from `from` to `to` (Blender's Object From / Object To).
    pub from_to: Option<(Xform, Xform)>,
    /// Which 3D axes map to U and V (0 = x, 1 = y, 2 = z).
    pub axis_u: usize,
    pub axis_v: usize,
    pub faces: Option<Vec<usize>>,
    /// Per-vertex weight (Blender's vertex group): each corner moves this much of the way.
    pub weights: Option<Vec<f64>>,
}

impl Default for WarpOptions {
    fn default() -> Self {
        Self { offset: (0.0, 0.0), scale: (1.0, 1.0), rotate_deg: 0.0, center: (0.5, 0.5), from_to: None, axis_u: 0, axis_v: 1, faces: None, weights: None }
    }
}

/// UV Warp modifier on the existing UVs. Returns the faces changed.
pub fn uv_warp(mesh: &mut PolyMesh, o: &WarpOptions) -> Result<usize, String> {
    if mesh.faces.iter().all(|f| f.uvs.len() != f.verts.len()) {
        return Err("the part has no UVs (unwrap or project first)".into());
    }
    if o.axis_u > 2 || o.axis_v > 2 || o.axis_u == o.axis_v {
        return Err("axis_u and axis_v must be two different axes of x, y, z".into());
    }
    let faces = face_list(mesh, &o.faces)?;
    // 2D affine W from the 3D warp matrix dst^-1 * src restricted to the U and V axes.
    let w: [[f64; 3]; 2] = match o.from_to {
        Some((from, to)) => {
            let m = mul34(&to.inverse_matrix(), &from.matrix());
            let (iu, iv) = (o.axis_u, o.axis_v);
            [[m[iu][iu], m[iu][iv], m[iu][3]], [m[iv][iu], m[iv][iv], m[iv][3]]]
        }
        None => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    };
    let (s, c) = o.rotate_deg.to_radians().fsin_cos();
    let (cu, cv) = o.center;
    let mut n = 0;
    for &f in &faces {
        let fc = &mut mesh.faces[f];
        if fc.uvs.len() != fc.verts.len() {
            continue;
        }
        n += 1;
        for (k, p) in fc.uvs.iter_mut().enumerate() {
            let wt = o.weights.as_ref().map_or(1.0, |ws| ws.get(fc.verts[k]).copied().unwrap_or(0.0));
            if wt == 0.0 {
                continue;
            }
            // Blender (MOD_uvwarp.cc): warp * T(center) * S * R * T(offset) * T(-center), so the
            // offset is rotated and scaled with the UVs, and the object warp acts last, about the
            // centre.
            let (du, dv) = (p[0] as f64 + o.offset.0 - cu, p[1] as f64 + o.offset.1 - cv);
            let (ru, rv) = (c * du - s * dv, s * du + c * dv);
            let (u1, v1) = (ru * o.scale.0, rv * o.scale.1);
            let u2 = w[0][0] * u1 + w[0][1] * v1 + w[0][2] + cu;
            let v2 = w[1][0] * u1 + w[1][1] * v1 + w[1][2] + cv;
            let (u0, v0) = (p[0] as f64, p[1] as f64);
            *p = [(u0 + (u2 - u0) * wt) as f32, (v0 + (v2 - v0) * wt) as f32];
        }
    }
    Ok(n)
}

// ---------------------------------------------------------------------------------------------
// Lightmap pack
// ---------------------------------------------------------------------------------------------

/// `lightmap_pack(margin, quality)`: Blender's Lightmap Pack (see [`crate::uv_lightmap`]): every
/// face its own rectangle, sized in powers of two, triangles paired, packed by Blender's box
/// packer. `margin` is the inset of each face as a fraction of the UV square (Blender's
/// `1 / MARGIN_DIV`), `quality` Blender's Pack Quality (1..48). Returns the number of faces and
/// the share of the square they cover.
pub fn lightmap_pack(mesh: &mut PolyMesh, margin: f64, quality: usize, faces: Option<Vec<usize>>) -> Result<(usize, f64), String> {
    crate::uv_lightmap::lightmap_pack(mesh, margin, quality, faces)
}

// ---------------------------------------------------------------------------------------------
// Follow active quads
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FollowMode {
    Even,
    Length,
    LengthAverage,
}

impl FollowMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "even" => Ok(Self::Even),
            "length" => Ok(Self::Length),
            "length_average" | "average" => Ok(Self::LengthAverage),
            o => Err(format!("unknown mode '{o}' (use \"length_average\", \"length\" or \"even\")")),
        }
    }
}

/// `follow_active_quads(seed, mode)`: lay the quads connected to the `seed` quad out as a grid
/// that follows the seed's UVs (made from its edge lengths when it has none). Only quads take
/// part. Returns the number of quads laid out.
pub fn follow_active_quads(mesh: &mut PolyMesh, seed: usize, mode: FollowMode, faces: Option<Vec<usize>>) -> Result<usize, String> {
    if seed >= mesh.faces.len() || mesh.faces[seed].verts.len() != 4 {
        return Err("the active face must be a quad".into());
    }
    let allowed: HashSet<usize> = match &faces {
        Some(f) => f.iter().copied().filter(|&i| mesh.faces[i].verts.len() == 4).chain(std::iter::once(seed)).collect(),
        None => (0..mesh.faces.len()).filter(|&i| mesh.faces[i].verts.len() == 4).collect(),
    };
    // Edge rings for length_average: opposite edges of a quad share a ring.
    let mut edge_id: HashMap<(usize, usize), usize> = HashMap::default();
    for &f in &allowed {
        let v = &mesh.faces[f].verts;
        for i in 0..4 {
            let k = edge_key(v[i], v[(i + 1) % 4]);
            let n = edge_id.len();
            edge_id.entry(k).or_insert(n);
        }
    }
    let mut uf = UnionFind::new(edge_id.len());
    for &f in &allowed {
        let v = &mesh.faces[f].verts;
        for i in 0..2 {
            let a = edge_id[&edge_key(v[i], v[i + 1])];
            let b = edge_id[&edge_key(v[i + 2], v[(i + 3) % 4])];
            uf.union(a, b);
        }
    }
    let mut ring_sum: HashMap<usize, (f64, usize)> = HashMap::default();
    for (&(a, b), &id) in &edge_id {
        let r = uf.find(id);
        let e = ring_sum.entry(r).or_insert((0.0, 0));
        e.0 += (mesh.verts[a] - mesh.verts[b]).len();
        e.1 += 1;
    }
    let edge_len = |uf: &mut UnionFind, a: usize, b: usize| -> f64 {
        match mode {
            FollowMode::LengthAverage => {
                let r = uf.find(edge_id[&edge_key(a, b)]);
                let (s, n) = ring_sum[&r];
                s / n.max(1) as f64
            }
            _ => (mesh.verts[a] - mesh.verts[b]).len(),
        }
    };
    // Seed UVs.
    let made_seed = mesh.faces[seed].uvs.len() != 4;
    let mut uv: HashMap<usize, Vec<[f64; 2]>> = HashMap::default();
    if made_seed {
        let v = mesh.faces[seed].verts.clone();
        let w = edge_len(&mut uf, v[0], v[1]);
        let h = edge_len(&mut uf, v[1], v[2]);
        uv.insert(seed, vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]);
    } else {
        uv.insert(seed, mesh.faces[seed].uvs.iter().map(|p| [p[0] as f64, p[1] as f64]).collect());
    }
    // Walk across shared edges.
    let mut edge_faces: HashMap<(usize, usize), Vec<usize>> = HashMap::default();
    for &f in &allowed {
        let v = &mesh.faces[f].verts;
        for i in 0..4 {
            edge_faces.entry(edge_key(v[i], v[(i + 1) % 4])).or_default().push(f);
        }
    }
    let mut queue = std::collections::VecDeque::from([seed]);
    while let Some(a) = queue.pop_front() {
        let va = mesh.faces[a].verts.clone();
        let ua = uv[&a].clone();
        for i in 0..4 {
            let (p, q) = (va[i], va[(i + 1) % 4]);
            let Some(nb) = edge_faces.get(&edge_key(p, q)) else { continue };
            for &b in nb {
                if b == a || uv.contains_key(&b) {
                    continue;
                }
                let vb = &mesh.faces[b].verts;
                let (Some(bp), Some(bq)) = (vb.iter().position(|&x| x == p), vb.iter().position(|&x| x == q)) else { continue };
                // In A: outer neighbour of p is va[i-1], of q is va[i+2]. In B: the corner next to
                // p that is not q, and next to q that is not p.
                let a_out_p = va[(i + 3) % 4];
                let a_out_q = va[(i + 2) % 4];
                let other = |k: usize, not: usize| -> usize {
                    let n1 = vb[(k + 1) % 4];
                    if n1 != not { n1 } else { vb[(k + 3) % 4] }
                };
                let b_out_p = other(bp, q);
                let b_out_q = other(bq, p);
                let fac = |uf: &mut UnionFind, shared: usize, a_out: usize, b_out: usize| -> f64 {
                    match mode {
                        FollowMode::Even => 1.0,
                        _ => {
                            let la = edge_len(uf, shared, a_out);
                            let lb = edge_len(uf, shared, b_out);
                            if la > 1e-15 { lb / la } else { 1.0 }
                        }
                    }
                };
                let (u_p, u_q) = (ua[i], ua[(i + 1) % 4]);
                let (u_ap, u_aq) = (ua[(i + 3) % 4], ua[(i + 2) % 4]);
                let fp = fac(&mut uf, p, a_out_p, b_out_p);
                let fq = fac(&mut uf, q, a_out_q, b_out_q);
                let mut ub = vec![[0.0; 2]; 4];
                ub[bp] = u_p;
                ub[bq] = u_q;
                let kp = vb.iter().position(|&x| x == b_out_p).unwrap_or(0);
                let kq = vb.iter().position(|&x| x == b_out_q).unwrap_or(0);
                ub[kp] = [u_p[0] + (u_p[0] - u_ap[0]) * fp, u_p[1] + (u_p[1] - u_ap[1]) * fp];
                ub[kq] = [u_q[0] + (u_q[0] - u_aq[0]) * fq, u_q[1] + (u_q[1] - u_aq[1]) * fq];
                uv.insert(b, ub);
                queue.push_back(b);
            }
        }
    }
    if made_seed {
        // Fit the whole layout into [0, 1], keeping its proportions.
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in uv.values().flatten() {
            x0 = x0.fmin(p[0]);
            y0 = y0.fmin(p[1]);
            x1 = x1.fmax(p[0]);
            y1 = y1.fmax(p[1]);
        }
        let s = (x1 - x0).fmax(y1 - y0).fmax(1e-300);
        for f in uv.values_mut() {
            for p in f.iter_mut() {
                *p = [(p[0] - x0) / s, (p[1] - y0) / s];
            }
        }
    }
    let n = uv.len();
    for (f, u) in uv {
        mesh.faces[f].uvs = u.iter().map(|p| [p[0] as f32, p[1] as f32]).collect();
    }
    Ok(n)
}

// ---------------------------------------------------------------------------------------------
// Smart UV Project
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct SmartOptions {
    pub angle_deg: f64,
    pub margin: f64,
    pub area_weight: f64,
    pub aspect: f64,
    pub scale_to_bounds: bool,
    pub faces: Option<Vec<usize>>,
    pub margin_method: uv_pack::MarginMethod,
    pub rotate_method: uv_pack::RotateMethod,
}

/// Blender's Smart UV Project defaults: 66 degrees, island margin 0 (`SCALED`), area weight 0,
/// rotation `AXIS_ALIGNED_Y`.
impl Default for SmartOptions {
    fn default() -> Self {
        Self {
            angle_deg: 66.0,
            margin: 0.0,
            area_weight: 0.0,
            aspect: 1.0,
            scale_to_bounds: false,
            faces: None,
            margin_method: uv_pack::MarginMethod::Scaled,
            rotate_method: uv_pack::RotateMethod::AxisAlignedY,
        }
    }
}

/// Smart UV Project: cluster face normals into projection directions within `angle_deg`, project
/// every face flat along its direction, split into connected islands, pack. Returns
/// `(projection directions, islands, angle error, utilization)`.
pub fn smart_project(mesh: &mut PolyMesh, o: &SmartOptions) -> Result<(usize, usize, f64, f64), String> {
    if !(o.angle_deg.is_finite() && o.angle_deg > 0.0 && o.angle_deg <= 89.0) {
        return Err("angle must be between 0 and 89 degrees".into());
    }
    if !(o.area_weight.is_finite() && (0.0..=1.0).contains(&o.area_weight)) {
        return Err("area_weight must be between 0 and 1".into());
    }
    let faces = face_list(mesh, &o.faces)?;
    // Blender's smart_project_exec, in f32 as Blender computes it.
    let limit = o.angle_deg.to_radians() as f32;
    let (limit_cos, limit_half_cos) = (limit.fcos(), (limit / 2.0).fcos());
    let area_weight = o.area_weight as f32;
    let corners = |f: usize| -> Vec<[f32; 3]> { mesh.faces[f].verts.iter().map(|&v| mesh.verts[v]).map(|p| [p.x as f32, p.y as f32, p.z as f32]).collect() };
    let normal: HashMap<usize, [f32; 3]> = faces.iter().map(|&f| (f, crate::uv_lightmap::bm_face_normal(&corners(f)))).collect();
    // ThickFace: (area, face), sorted largest first by the C library's qsort (MSVC's: Blender's
    // Windows build), then the faces of no area dropped from the end (their UVs become 0).
    let mut thick: Vec<(f32, usize)> = faces.iter().map(|&f| (crate::uv_lightmap::bm_face_area(&corners(f)), f)).collect();
    crate::uv_lightmap::msvc_qsort(&mut thick, &mut |a: &(f32, usize), b: &(f32, usize)| {
        if !(a.0 > 1e-12 || b.0 > 1e-12) {
            0
        } else if a.0 < b.0 {
            1
        } else if a.0 > b.0 {
            -1
        } else {
            0
        }
    });
    let mut zero_area = Vec::new();
    while let Some(&(a, f)) = thick.last() {
        if a > 1e-12 {
            break;
        }
        zero_area.push(f);
        thick.pop();
    }
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // smart_uv_project_calculate_project_normals.
    let mut dirs: Vec<[f32; 3]> = Vec::new();
    if let Some(&(_, first)) = thick.first() {
        let mut project = normal[&first];
        let mut tagged = vec![false; thick.len()];
        let mut group: Vec<usize> = Vec::new();
        loop {
            for i in (0..thick.len()).rev() {
                if !tagged[i] && dot(normal[&thick[i].1], project) > limit_half_cos {
                    group.push(i);
                    tagged[i] = true;
                }
            }
            let mut avg = [0.0f32; 3];
            for &i in &group {
                let (area, f) = thick[i];
                let w = if area_weight <= 0.0 {
                    1.0
                } else if area_weight >= 1.0 {
                    area
                } else {
                    area * area_weight + (1.0 - area_weight)
                };
                let n = normal[&f];
                avg = [avg[0] + n[0] * w, avg[1] + n[1] * w, avg[2] + n[2] * w];
            }
            let (avg, len) = crate::uv_lightmap::normalize3(avg);
            if len != 0.0 {
                dirs.push(avg);
            }
            let mut best = 1.0f32;
            let mut best_i = 0usize;
            for i in (0..thick.len()).rev() {
                if tagged[i] {
                    continue;
                }
                let mut t = -1.0f32;
                for d in &dirs {
                    t = t.fmax(dot(*d, normal[&thick[i].1]));
                }
                if t < best {
                    best = t;
                    best_i = i;
                }
            }
            if best < limit_cos {
                project = normal[&thick[best_i].1];
                group.clear();
                group.push(best_i);
                tagged[best_i] = true;
            } else {
                // Blender loops forever when every gathered normal cancels out: use the seed.
                if dirs.is_empty() {
                    dirs.push(project);
                }
                break;
            }
        }
    }
    // Each face to the first best direction, projected by axis_dominant_v3_to_m3.
    let mut best: HashMap<usize, usize> = HashMap::default();
    for &(_, f) in &thick {
        let n = normal[&f];
        let mut b = (dot(n, dirs[0]), 0usize);
        for (k, d) in dirs.iter().enumerate().skip(1) {
            let t = dot(n, *d);
            if t > b.0 {
                b = (t, k);
            }
        }
        best.insert(f, b.1);
    }
    let frames: Vec<([f32; 3], [f32; 3])> = dirs.iter().map(|&n| ortho_basis(n)).collect();
    for &f in &zero_area {
        mesh.faces[f].uvs = vec![[0.0, 0.0]; mesh.faces[f].verts.len()];
    }
    let projected: Vec<usize> = faces.iter().copied().filter(|f| best.contains_key(f)).collect();
    let topo = Topology::new(mesh);
    // Islands: connected faces with the same direction; a seam splits an island too.
    let seams = crate::marks::edge_marks(mesh, crate::marks::EdgeMark::Seam);
    let cut = |e: (usize, usize), a: usize, b: usize| best.get(&a) != best.get(&b) || seams.contains(&e);
    let groups = face_components(&projected, &topo, &cut, mesh.faces.len());
    let mut items = Vec::with_capacity(groups.len());
    let mut maps = Vec::with_capacity(groups.len());
    for g in &groups {
        let (n1, n2) = frames[best[&g[0]]];
        let mut pts: Vec<[f64; 2]> = Vec::new();
        let mut id: HashMap<usize, usize> = HashMap::default();
        let mut corner = Vec::with_capacity(g.len());
        let mut tris = Vec::new();
        for &f in g {
            let cp: Vec<usize> = mesh.faces[f]
                .verts
                .iter()
                .map(|&v| {
                    *id.entry(v).or_insert_with(|| {
                        let p = mesh.verts[v];
                        let c = [p.x as f32, p.y as f32, p.z as f32];
                        pts.push([f64::from(dot(n1, c)) / o.aspect, f64::from(dot(n2, c))]);
                        pts.len() - 1
                    })
                })
                .collect();
            for [a, b, c] in mesh.triangulate_face_corners(f) {
                tris.push([cp[a], cp[b], cp[c]]);
            }
            corner.push(cp);
        }
        items.push(PackItem { pts, tris, polys: corner.clone() });
        maps.push(corner);
    }
    let popts = PackOptions { margin: o.margin, margin_method: o.margin_method, rotate_method: o.rotate_method, shape: PackShape::Aabb, rotate: true, ..Default::default() };
    let rep = uv_pack::pack(&mut items, &popts)?;
    for (gi, g) in groups.iter().enumerate() {
        for (k, &f) in g.iter().enumerate() {
            mesh.faces[f].uvs = maps[gi][k].iter().map(|&i| [items[gi].pts[i][0] as f32, items[gi].pts[i][1] as f32]).collect();
        }
    }
    if o.scale_to_bounds {
        let uvs: Vec<Vec<[f64; 2]>> = faces.iter().map(|&f| mesh.faces[f].uvs.iter().map(|p| [p[0] as f64, p[1] as f64]).collect()).collect();
        finish(mesh, &faces, uvs, 1.0, true, false);
    }
    let (ang, _, _) = Distortion::report(mesh, &faces);
    Ok((dirs.len(), groups.len(), ang, rep.utilization))
}

/// `ortho_basis_v3v3_v3`: the first two rows of `axis_dominant_v3_to_m3`, so a point projects to
/// `(n1 . p, n2 . p)`.
fn ortho_basis(n: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let f = n[0] * n[0] + n[1] * n[1];
    if f > f32::EPSILON {
        let d = 1.0 / f.sqrt();
        let n1 = [n[1] * d, -n[0] * d, 0.0];
        let n2 = [-n[2] * n1[1], n[2] * n1[0], n[0] * n1[1] - n[1] * n1[0]];
        (n1, n2)
    } else {
        ([if n[2] < 0.0 { -1.0 } else { 1.0 }, 0.0, 0.0], [0.0, 1.0, 0.0])
    }
}
