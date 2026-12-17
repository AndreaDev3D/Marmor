//! Whole-mesh tools that match Blender modifiers and edit-mode operators one to one:
//! `triangulate` (Triangulate modifier / Triangulate Faces), `subdivide` (Subdivide), `cast` (Cast
//! modifier / To Sphere), `smooth_verts` (Smooth modifier / Smooth Vertices).

use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::{Face, PolyMesh};
use smallvec::SmallVec;

/// Split every face with at least `min_verts` corners (minimum 4) into triangles, like Blender's
/// Triangulate modifier: quads along the shorter diagonal ("Shortest Diagonal"), n-gons by ear
/// clipping (Blender's default n-gon method is "Beauty"). A concave quad is split at its reflex
/// corner and concave n-gons are ear-clipped, so no triangle leaves its face. Tags, material, lineage and
/// corner UVs carry over to the new triangles; vertices are unchanged, so the solid is unchanged.
pub fn triangulate(mesh: &PolyMesh, min_verts: usize) -> Result<PolyMesh, String> {
    if min_verts < 4 {
        return Err(format!("triangulate: min_verts must be 4 or more (got {min_verts}); triangles are already triangles"));
    }
    let mut faces: Vec<Face> = Vec::with_capacity(mesh.faces.len() * 2);
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.verts.len();
        if n < min_verts {
            faces.push(f.clone());
            continue;
        }
        let corners = mesh.triangulate_face_corners(fi);
        if corners.len() != n - 2 {
            return Err(format!(
                "triangulate: face {fi} ({n} corners) could not be split into {} triangles (repeated vertices?)",
                n - 2
            ));
        }
        let has_uvs = f.uvs.len() == n;
        for [a, b, c] in corners {
            let mut nf = f.clone();
            nf.verts = SmallVec::from_slice(&[f.verts[a], f.verts[b], f.verts[c]]);
            nf.uvs = if has_uvs { vec![f.uvs[a], f.uvs[b], f.uvs[c]] } else { Vec::new() };
            faces.push(nf);
        }
    }
    let mut out = mesh.clone();
    out.faces = faces;
    Ok(out)
}

/// Most levels `subdivide` accepts.
pub const MAX_SUBDIVIDE_LEVELS: usize = 6;

/// Linear (flat) subdivision, `levels` times, as Blender's Subdivide with one cut per level: every
/// edge is split at its midpoint, triangles into four triangles, convex planar quads into four
/// quads around their centre (other quads are ear-clipped first), and faces of 5 or more corners
/// are kept whole with the new edge vertices (a cylinder's 32-gon cap becomes a 64-gon). No vertex
/// moves, so the shape and volume are exactly unchanged; tags and materials carry over (UVs are
/// dropped). Errors if the result would exceed `max_faces`.
pub fn subdivide(mesh: &PolyMesh, levels: usize, max_faces: usize, op_id: u32) -> Result<PolyMesh, String> {
    if levels > MAX_SUBDIVIDE_LEVELS {
        return Err(format!("subdivide: n must be 0..={MAX_SUBDIVIDE_LEVELS} (got {levels})"));
    }
    if levels == 0 {
        return Ok(mesh.clone());
    }
    let (out, applied) = crate::shrinkwrap::subdivide_linear_ex(mesh, levels, max_faces, op_id, true);
    if applied < levels {
        return Err(format!(
            "subdivide: {levels} levels would exceed the face budget ({max_faces} faces; {} after {applied} levels)",
            out.faces.len()
        ));
    }
    if out.faces.len() > max_faces {
        return Err(format!("subdivide: {} faces exceed the face budget ({max_faces})", out.faces.len()));
    }
    Ok(out)
}

/// Target shape of [`cast`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastShape {
    Sphere,
    Cylinder,
    Cuboid,
}

impl CastShape {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "sphere" => Ok(Self::Sphere),
            "cylinder" | "cyl" => Ok(Self::Cylinder),
            "cuboid" | "box" | "cube" => Ok(Self::Cuboid),
            other => Err(format!("cast: unknown shape '{other}' (use \"sphere\", \"cylinder\" or \"cuboid\")")),
        }
    }
}

/// Faces of one part used by `cast` and `smooth_verts` to keep the result a valid solid: polygons
/// bent out of plane become triangles of their old layout, and a result whose faces pass through
/// each other or that turned inside out is refused.
/// The shared gate in [`crate::validity`] (faces squashed to nothing, e.g. rings of a box cap
/// pushed onto one cylinder rim, are refused there).
fn finish_moved(before: &PolyMesh, out: PolyMesh, what: &str) -> Result<PolyMesh, String> {
    crate::validity::finish_moved(before, out, what, "use a smaller factor or fewer iterations")
}

fn used_verts(mesh: &PolyMesh) -> Vec<bool> {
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

/// Blender's Cast modifier (and edit-mode To Sphere): move every vertex towards a sphere, a
/// cylinder about `axis`, or a cuboid, by `factor` (0 = unchanged, 1 = fully on the shape,
/// negative pushes away). The shape is centred on the part's bounding-box centre. `radius = 0`
/// takes the mean distance of the vertices from the centre (sphere) or from the axis (cylinder);
/// for a cuboid the default size is the bounding box and `radius` gives a cube of that half-size.
/// `subdivs` first applies flat `subdivide` levels so a coarse part has vertices to move. Refuses
/// results that pass through themselves or turn inside out. [`cast_ex`] has every Cast option.
#[expect(clippy::too_many_arguments, reason = "mirrors the Cast modifier's settings; the public signature is used by the language layer")]
pub fn cast(
    mesh: &PolyMesh,
    shape: CastShape,
    factor: f64,
    axis: char,
    radius: f64,
    subdivs: usize,
    max_faces: usize,
    op_id: u32,
) -> Result<PolyMesh, String> {
    let o = CastOpts { shape, factor, axis, size: radius, subdivs, max_faces, ..CastOpts::default() };
    cast_ex(mesh, &o, op_id)
}

/// Options of [`cast_ex`]: Blender's Cast modifier settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CastOpts {
    pub shape: CastShape,
    /// Blender's Factor (Marmor's default 1; Blender's 0.5).
    pub factor: f64,
    /// Cylinder axis (Blender's cylinder is always about the local Z axis).
    pub axis: char,
    /// Blender's Size: sphere / cylinder radius or cuboid half-size; 0 = automatic.
    pub size: f64,
    /// Blender's Radius: only vertices within this distance of the centre move (per axis for the
    /// cuboid); 0 = every vertex.
    pub influence: f64,
    /// Blender's Size from Radius: the size is `influence` (automatic when that is 0).
    pub size_from_radius: bool,
    /// Centre of the shape. `None` = the bounding-box centre; `Some` = Blender's centre (the object
    /// origin, or the control object's location).
    pub center: Option<Vec3>,
    /// With `center: None`: centre on the part origin ([`PolyMesh::origin`]; Blender without a
    /// control object: the object origin) instead of the bounding-box centre.
    pub origin_center: bool,
    /// Blender's automatic sphere / cylinder radius: the mean distance from the centre including
    /// the cylinder's axis component (`false`: the cylinder's mean distance from its axis).
    pub blender_auto_radius: bool,
    /// Rotation of the shape's frame in degrees (XYZ Euler): Blender's Use Transform with a
    /// rotated control object. `None` = world axes.
    pub rot_deg: Option<Vec3>,
    /// Blender's X / Y / Z switches: which coordinates (of the shape's frame) move.
    pub axes: [bool; 3],
    pub subdivs: usize,
    pub max_faces: usize,
}

impl Default for CastOpts {
    fn default() -> Self {
        Self {
            shape: CastShape::Sphere,
            factor: 1.0,
            axis: 'z',
            size: 0.0,
            influence: 0.0,
            size_from_radius: false,
            center: None,
            origin_center: false,
            blender_auto_radius: false,
            rot_deg: None,
            axes: [true; 3],
            subdivs: 0,
            max_faces: 1_000_000,
        }
    }
}

/// [`cast`] with all of Blender's Cast options (see [`CastOpts`]). With `center` given the
/// automatic sizes follow Blender exactly: the mean distance from the centre (sphere), and for
/// the cuboid the bounding box of the vertices about the centre, with the centre point itself
/// included, made symmetric. The cylinder's automatic radius is the mean distance from its axis
/// (Blender measures from the centre point, height included).
pub fn cast_ex(mesh: &PolyMesh, o: &CastOpts, op_id: u32) -> Result<PolyMesh, String> {
    if !o.factor.is_finite() {
        return Err(format!("cast: factor must be finite (got {})", o.factor));
    }
    if !o.size.is_finite() || o.size < 0.0 {
        return Err(format!("cast: radius / size must be >= 0 (0 = automatic, got {})", o.size));
    }
    if !o.influence.is_finite() || o.influence < 0.0 {
        return Err(format!("cast: influence must be >= 0 (0 = every vertex, got {})", o.influence));
    }
    for (v, what) in [(o.center, "center"), (o.rot_deg, "rot")] {
        if let Some(c) = v {
            if !(c.x.is_finite() && c.y.is_finite() && c.z.is_finite()) {
                return Err(format!("cast: {what} must be finite"));
            }
        }
    }
    let ax = match o.axis.to_ascii_lowercase() {
        'x' => 0,
        'y' => 1,
        'z' => 2,
        other => return Err(format!("cast: axis must be x, y or z (got '{other}')")),
    };
    if !o.axes.iter().any(|&a| a) {
        return Err("cast: axes switches all off, so nothing would move".into());
    }
    if mesh.faces.is_empty() {
        return Err("cast: part has no faces".into());
    }
    let base = subdivide(mesh, o.subdivs, o.max_faces, op_id).map_err(|e| e.replacen("subdivide", "cast", 1))?;
    let used = used_verts(&base);
    let c = match o.center {
        Some(c) => c,
        // Blender without a control object: the object origin (the part origin).
        None if o.origin_center => mesh.origin,
        None => base.aabb().center(),
    };
    let comp = |v: Vec3, k: usize| [v.x, v.y, v.z][k];
    let with = |v: Vec3, k: usize, x: f64| {
        let mut a = [v.x, v.y, v.z];
        a[k] = x;
        Vec3::new(a[0], a[1], a[2])
    };
    // The shape's frame: offsets from the centre in the (rotated) frame axes.
    let frame = match o.rot_deg {
        Some(r) => [Vec3::X, Vec3::Y, Vec3::Z].map(|a| a.rotate_euler_xyz_deg(r.x, r.y, r.z)),
        None => [Vec3::X, Vec3::Y, Vec3::Z],
    };
    let to_local = |p: Vec3| {
        let d = p - c;
        Vec3::new(d.dot(frame[0]), d.dot(frame[1]), d.dot(frame[2]))
    };
    let to_world = |l: Vec3| c + frame[0] * l.x + frame[1] * l.y + frame[2] * l.z;
    let cylinder = o.shape == CastShape::Cylinder;
    // Which coordinates move (a cylinder never moves along its axis).
    let mut axes = o.axes;
    if cylinder {
        axes[ax] = false;
    }
    // `l` and `target` are in the shape's frame; the result is a world position.
    let mask = |l: Vec3, target: Vec3| {
        let t = l.lerp(target, o.factor);
        to_world(Vec3::new(if axes[0] { t.x } else { l.x }, if axes[1] { t.y } else { l.y }, if axes[2] { t.z } else { l.z }))
    };
    // Offset from the centre that the shape acts on (the axis component is ignored for a cylinder).
    let rel = |p: Vec3| {
        let r = to_local(p);
        if cylinder { with(r, ax, 0.0) } else { r }
    };
    let has_influence = o.influence > f32::EPSILON as f64;
    let size = if o.size_from_radius { if has_influence { o.influence } else { 0.0 } } else { o.size };
    let mut out = base.clone();
    match o.shape {
        CastShape::Sphere | CastShape::Cylinder => {
            let r = if size > 0.0 {
                size
            } else {
                let (sum, n) = base
                    .verts
                    .iter()
                    .zip(&used)
                    .filter(|(_, u)| **u)
                    .fold((0.0, 0usize), |(s, n), (p, _)| (s + if o.blender_auto_radius { to_local(*p).len() } else { rel(*p).len() }, n + 1));
                sum / n.max(1) as f64
            };
            if r <= 1e-12 {
                return Err("cast: the part has no extent around its centre".into());
            }
            for (i, p) in out.verts.iter_mut().enumerate() {
                let d = rel(*p);
                let l = d.len();
                if !used[i] || l <= 1e-12 * r || (has_influence && l > o.influence) {
                    continue;
                }
                let lp = to_local(*p);
                let target = lp + d * (r / l - 1.0);
                *p = mask(lp, target);
            }
        }
        CastShape::Cuboid => {
            let half = if size > 0.0 {
                Vec3::new(size, size, size)
            } else if o.center.is_some() {
                // Blender: the bounding box of the offsets from the centre and of the centre point
                // itself, made symmetric about the centre.
                let (mut lo, mut hi) = (c, c);
                for (p, _) in base.verts.iter().zip(&used).filter(|(_, u)| **u) {
                    lo = lo.min(*p - c);
                    hi = hi.max(*p - c);
                }
                Vec3::new(lo.x.abs().fmax(hi.x.abs()), lo.y.abs().fmax(hi.y.abs()), lo.z.abs().fmax(hi.z.abs()))
            } else {
                // The bounding box about the centre, made symmetric (in the shape's frame).
                let mut h = Vec3::ZERO;
                for (p, _) in base.verts.iter().zip(&used).filter(|(_, u)| **u) {
                    let l = to_local(*p);
                    h = Vec3::new(h.x.fmax(l.x.abs()), h.y.fmax(l.y.abs()), h.z.fmax(l.z.abs()));
                }
                h
            };
            if half.x <= 1e-12 || half.y <= 1e-12 || half.z <= 1e-12 {
                return Err("cast: the part is flat, so it has no cuboid to cast to".into());
            }
            for (i, p) in out.verts.iter_mut().enumerate() {
                let d = to_local(*p);
                if !used[i] || d.len() <= 1e-12 * half.len() {
                    continue;
                }
                if has_influence && (0..3).any(|k| comp(d, k).abs() > o.influence) {
                    continue;
                }
                // Scale the offset until it reaches the box surface along its own ray.
                let s = (0..3)
                    .filter(|&k| comp(d, k).abs() > 1e-15)
                    .map(|k| comp(half, k) / comp(d, k).abs())
                    .fold(f64::INFINITY, f64::fmin);
                *p = mask(d, d * s);
            }
        }
    }
    finish_moved(&base, out, "cast")
}

/// Most `smooth_verts` iterations in one call.
pub const MAX_SMOOTH_ITERATIONS: usize = 200;

/// Blender's Smooth modifier: `iterations` times, every vertex moves by `factor` towards the
/// average of the midpoints of its edges (half way to the plain neighbour average). Polygons bent
/// out of plane are triangulated; results that pass through themselves or turn inside out are
/// refused. A closed part shrinks as it smooths, as in Blender.
pub fn smooth_verts(mesh: &PolyMesh, factor: f64, iterations: usize) -> Result<PolyMesh, String> {
    if !factor.is_finite() {
        return Err(format!("smooth_verts: factor must be finite (got {factor})"));
    }
    if iterations > MAX_SMOOTH_ITERATIONS {
        return Err(format!("smooth_verts: iterations must be 0..={MAX_SMOOTH_ITERATIONS} (got {iterations})"));
    }
    if mesh.faces.is_empty() {
        return Err("smooth_verts: part has no faces".into());
    }
    let mut edges: Vec<(usize, usize)> = Vec::new();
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
    let mut out = mesh.clone();
    let nv = out.verts.len();
    for _ in 0..iterations {
        let mut acc = vec![Vec3::ZERO; nv];
        let mut cnt = vec![0usize; nv];
        for &(a, b) in &edges {
            let mid = (out.verts[a] + out.verts[b]) * 0.5;
            acc[a] += mid;
            acc[b] += mid;
            cnt[a] += 1;
            cnt[b] += 1;
        }
        for i in 0..nv {
            if cnt[i] > 0 {
                let avg = acc[i] / cnt[i] as f64;
                out.verts[i] = out.verts[i].lerp(avg, factor);
            }
        }
    }
    finish_moved(mesh, out, "smooth_verts")
}
