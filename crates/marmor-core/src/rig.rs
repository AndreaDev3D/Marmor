//! Part rigging: pivots (local origins), parent/child links and joints.
//!
//! Geometry is always stored in world coordinates. A rig only changes how a part is *exported*:
//! glTF scene export writes each pivoted part's vertices relative to its pivot and puts the pivot
//! in the node transform, and nests children under their parent node with parent-local
//! transforms. So a wheel spins about its axle and a knuckle steers about its kingpin when the
//! file is opened in Blender, three.js or a game engine. Joint type, axis and limits are written
//! to the node's `extras.marmor_joint` (Blender shows them as custom properties).
//!
//! A moving part with levels of detail (`wheel` with `wheel_LOD1` hanging on it) exports as a node
//! without a mesh, `wheel`, that holds `wheel_LOD0`, `wheel_LOD1`, ...: an engine moves the node
//! and shows one level, and hiding a level never hides the parts that hang on the node.

use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// The part a lower level of detail belongs to, by its name: `wheel_LOD2` belongs to `wheel`.
/// `None` for the full level (`_LOD0`) and any other name.
pub fn lower_level(name: &str) -> Option<&str> {
    let (stem, k) = name.rsplit_once("_LOD")?;
    (k != "0" && !stem.is_empty() && !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit())).then_some(stem)
}

/// The name without its level: `hero` for `hero_LOD0` and `hero_LOD2`, `hero` itself for `hero`.
pub fn without_level(name: &str) -> &str {
    lower_level(name).or_else(|| name.strip_suffix("_LOD0")).unwrap_or(name)
}

/// The asset a collision shape belongs to, by the names engines read: `crate_collision`,
/// `UCX_crate_LOD0_01` (Unreal), `crate_convcolonly` and `crate_2_convcolonly` (Godot).
pub fn collision_of(name: &str) -> Option<&str> {
    let numbered = |s: &'_ str| -> Option<usize> { s.rsplit_once('_').filter(|(_, k)| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit())).map(|(a, _)| a.len()) };
    if let Some(s) = name.strip_suffix("_collision") {
        return Some(s);
    }
    if let Some(s) = name.strip_prefix("UCX_") {
        let s = numbered(s).map_or(s, |n| &s[..n]);
        return Some(s.strip_suffix("_LOD0").unwrap_or(s));
    }
    name.strip_suffix("_convcolonly").map(|s| numbered(s).map_or(s, |n| &s[..n]))
}

/// Is the full level of asset `stem` among `parts`: its main mesh (`hero_LOD0`), or that of a group
/// (`hero_head_LOD0`) when every part of it is in one? Each part comes with the node that holds it:
/// `wall_lamp_LOD0` in the node `wall_lamp`, or in none, is no group of an asset `wall`.
pub fn has_full_level<'a>(stem: &str, mut parts: impl Iterator<Item = (&'a str, Option<&'a str>)>) -> bool {
    parts.any(|(n, under)| match n.strip_suffix("_LOD0").and_then(|n| n.strip_prefix(stem)) {
        Some("") => true,
        Some(rest) => rest.starts_with('_') && under.is_some_and(|u| u.rsplit('/').next() == Some(stem)),
        None => false,
    })
}

/// How a child part moves relative to its parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JointKind {
    /// Rigidly attached (bolted, welded); only the hierarchy is exported.
    Fixed,
    /// Rotates about `axis` through the part's pivot (wheel, hinge, kingpin, arm bushing).
    Revolute,
    /// Slides along `axis` (shock shaft, drawer, piston).
    Prismatic,
}

impl JointKind {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_lowercase().as_str() {
            "fixed" | "weld" | "rigid" => Ok(Self::Fixed),
            "revolute" | "continuous" | "hinge" | "rotate" | "spin" => Ok(Self::Revolute),
            "prismatic" | "slide" | "slider" | "linear" => Ok(Self::Prismatic),
            other => Err(format!("unknown joint type '{other}' (valid: fixed, revolute, prismatic)")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::Revolute => "revolute",
            Self::Prismatic => "prismatic",
        }
    }
}

/// Joint between a part and its parent, in model (Z-up) coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Joint {
    pub kind: JointKind,
    /// Unit axis; ignored for `Fixed`.
    pub axis: Vec3,
    /// Motion range: degrees for revolute, model units for prismatic. `None` = unlimited.
    pub limits: Option<(f64, f64)>,
}

/// Rig data attached to one named part.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PartRig {
    /// Local origin in world coordinates (`None` = world origin, the historical behaviour).
    pub pivot: Option<Vec3>,
    pub parent: Option<String>,
    pub joint: Option<Joint>,
}

impl PartRig {
    pub fn is_empty(&self) -> bool {
        self.pivot.is_none() && self.parent.is_none() && self.joint.is_none()
    }

    /// Compact one-line description for observations, e.g.
    /// `pivot=(1.0,0.5,0.0) parent=hub joint=revolute axis=(0,1,0) limits=[-30,30]`.
    pub fn summary(&self) -> String {
        let mut s = Vec::new();
        if let Some(p) = self.pivot {
            s.push(format!("pivot=({:.3},{:.3},{:.3})", p.x, p.y, p.z));
        }
        if let Some(parent) = &self.parent {
            s.push(format!("parent={parent}"));
        }
        if let Some(j) = &self.joint {
            let mut t = format!("joint={}", j.kind.as_str());
            if j.kind != JointKind::Fixed {
                t.push_str(&format!(" axis=({:.3},{:.3},{:.3})", j.axis.x, j.axis.y, j.axis.z));
            }
            if let Some((lo, hi)) = j.limits {
                t.push_str(&format!(" limits=[{lo},{hi}]"));
            }
            s.push(t);
        }
        s.join(" ")
    }
}

/// A pivot given as a point or as a named spot on the part's bounding box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PivotSpec {
    Point(Vec3),
    /// Bounding-box centre.
    Center,
    /// Centre of the bounding box's bottom face (min z).
    Bottom,
    /// Centre of the bounding box's top face (max z).
    Top,
    /// World origin (clears the pivot).
    Origin,
    /// Area-weighted centre of the surface (Blender: Origin to Center of Mass (Surface)).
    CenterOfMass,
    /// Centre of the enclosed volume (Blender: Origin to Center of Mass (Volume)); falls back to
    /// the surface centre for an open surface or a flat part.
    CenterOfVolume,
}

/// Area-weighted centroid of the faces (fan triangles of each face).
pub fn surface_centroid(mesh: &PolyMesh) -> Option<Vec3> {
    let mut sum = Vec3::ZERO;
    let mut area = 0.0;
    for fi in 0..mesh.faces.len() {
        for [a, b, c] in mesh.triangulate_face(fi) {
            let (p, q, r) = (mesh.verts[a], mesh.verts[b], mesh.verts[c]);
            let w = 0.5 * (q - p).cross(r - p).len();
            sum += (p + q + r) * (w / 3.0);
            area += w;
        }
    }
    (area > 1e-300).then(|| sum / area)
}

/// Centroid of the enclosed volume (signed tetrahedra to the origin); `None` for an open or
/// flat part.
pub fn volume_centroid(mesh: &PolyMesh) -> Option<Vec3> {
    if mesh.surface {
        return None;
    }
    let mut sum = Vec3::ZERO;
    let mut vol = 0.0;
    for fi in 0..mesh.faces.len() {
        for [a, b, c] in mesh.triangulate_face(fi) {
            let (p, q, r) = (mesh.verts[a], mesh.verts[b], mesh.verts[c]);
            let v = p.dot(q.cross(r)) / 6.0;
            sum += (p + q + r) * (v / 4.0);
            vol += v;
        }
    }
    let scale = mesh.aabb().size().len();
    (vol.abs() > 1e-12 * scale * scale * scale).then(|| sum / vol)
}

impl PivotSpec {
    pub fn parse_name(s: &str) -> Result<Self, String> {
        match s.trim().to_lowercase().as_str() {
            "center" | "centre" | "bbox" | "bounds" => Ok(Self::Center),
            "center_of_mass" | "centre_of_mass" | "com" => Ok(Self::CenterOfMass),
            "center_of_volume" | "centre_of_volume" | "volume" => Ok(Self::CenterOfVolume),
            "bottom" | "base" | "min_z" => Ok(Self::Bottom),
            "top" | "max_z" => Ok(Self::Top),
            "origin" | "world" | "none" => Ok(Self::Origin),
            other => Err(format!(
                "unknown pivot '{other}' (valid: (x,y,z), \"center\"/\"bounds\", \"bottom\", \"top\", \"origin\", \"center_of_mass\", \"center_of_volume\")"
            )),
        }
    }

    /// Resolve against the part's geometry; `None` means "no pivot" (world origin).
    pub fn resolve(&self, mesh: &PolyMesh) -> Option<Vec3> {
        let bb = mesh.aabb();
        let c = (bb.min + bb.max) * 0.5;
        match *self {
            Self::Point(p) => Some(p),
            Self::Center => Some(c),
            Self::Bottom => Some(Vec3::new(c.x, c.y, bb.min.z)),
            Self::Top => Some(Vec3::new(c.x, c.y, bb.max.z)),
            Self::Origin => None,
            Self::CenterOfMass => Some(surface_centroid(mesh).unwrap_or(c)),
            Self::CenterOfVolume => Some(volume_centroid(mesh).or_else(|| surface_centroid(mesh)).unwrap_or(c)),
        }
    }
}
