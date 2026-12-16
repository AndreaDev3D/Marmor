//! Blender's Hook modifier (MOD_hook.cc): the assigned vertices move with a hook object. Each
//! moves `fac` of the way to its hooked position `M * co`, where `fac` is the strength times the
//! falloff of its distance from the hook centre (Falloff Type and Radius), times its vertex-group
//! weight. Here the hook object is given by where it was (`center`, Blender's hook centre and
//! the object's rest location) and how it moved: translated to `to`, rotated by `rot_deg` (XYZ
//! Euler) and scaled by `scale` about its own origin. Falloff Type Curve reads the custom
//! falloff curve ([`crate::curve_map::CurveMap`], Blender's CurveMapping).

use crate::curve_map::CurveMap;
use crate::math::Vec3;
use crate::mesh::PolyMesh;

/// Blender's Falloff Type of the Hook (and Warp) modifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookFalloff {
    None,
    Constant,
    Linear,
    Sharp,
    Smooth,
    Root,
    Sphere,
    InverseSquare,
    /// Custom Curve: the curve of [`BlenderHookOpts::curve`] (Blender's default: a straight line).
    Curve,
}

impl HookFalloff {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "none" => Self::None,
            "constant" | "const" => Self::Constant,
            "linear" | "lin" => Self::Linear,
            "sharp" => Self::Sharp,
            "smooth" => Self::Smooth,
            "root" => Self::Root,
            "sphere" => Self::Sphere,
            "inverse_square" | "invsquare" | "inverse square" => Self::InverseSquare,
            "curve" | "custom" => Self::Curve,
            other => {
                return Err(format!(
                    "unknown falloff_type \"{other}\" (none, constant, linear, sharp, smooth, root, sphere, inverse_square, curve)"
                ))
            }
        })
    }
}

/// Settings of [`hook_blender`] (Blender's defaults in brackets).
#[derive(Debug, Clone)]
pub struct BlenderHookOpts {
    /// Hook centre: where the hook object was when the vertices were assigned.
    pub center: Vec3,
    /// Where the hook object is now.
    pub to: Vec3,
    /// Its rotation about its own origin, degrees XYZ Euler.
    pub rot_deg: Vec3,
    /// Its scale about its own origin.
    pub scale: Vec3,
    /// Strength (1).
    pub strength: f64,
    /// Falloff Type (Smooth) and Radius (0 = no falloff).
    pub falloff: HookFalloff,
    pub radius: f64,
    /// The custom falloff curve for [`HookFalloff::Curve`] (`None`: Blender's default line).
    pub curve: Option<CurveMap>,
}

fn falloff_factor(kind: HookFalloff, curve: Option<&CurveMap>, radius: f64, len_sq: f64) -> f64 {
    let r_sq = radius * radius;
    if len_sq > r_sq {
        return 0.0;
    }
    if len_sq <= 0.0 {
        return 1.0;
    }
    match kind {
        HookFalloff::Constant | HookFalloff::None => 1.0,
        HookFalloff::InverseSquare => 1.0 - len_sq / r_sq,
        _ => {
            let f = 1.0 - len_sq.sqrt() / radius;
            match kind {
                HookFalloff::Sharp => f * f,
                HookFalloff::Smooth => 3.0 * f * f - 2.0 * f * f * f,
                HookFalloff::Root => f.sqrt(),
                HookFalloff::Sphere => (2.0 * f - f * f).sqrt(),
                HookFalloff::Curve => curve.map_or(f, |c| c.eval(f)),
                _ => f,
            }
        }
    }
}

/// Positions of `mesh` after Blender's Hook: `weights[i]` is vertex `i`'s membership (0 = not
/// hooked; Blender's assigned indices give 1, a vertex group its weight).
pub fn hook_blender(mesh: &PolyMesh, weights: &[f64], o: &BlenderHookOpts) -> Result<Vec<Vec3>, String> {
    for (v, what) in [(o.center, "center"), (o.to, "to"), (o.rot_deg, "rot"), (o.scale, "scale")] {
        if !(v.x.is_finite() && v.y.is_finite() && v.z.is_finite()) {
            return Err(format!("hook: {what} must be finite"));
        }
    }
    if !o.strength.is_finite() {
        return Err("hook: strength must be finite".into());
    }
    if !(o.radius.is_finite() && o.radius >= 0.0) {
        return Err(format!("hook: falloff_radius must be >= 0 (got {})", o.radius));
    }
    let axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| a.rotate_euler_xyz_deg(o.rot_deg.x, o.rot_deg.y, o.rot_deg.z));
    let scale = [o.scale.x, o.scale.y, o.scale.z];
    let hooked = |p: Vec3| {
        let d = p - o.center;
        o.to + axes[0] * (d.x * scale[0]) + axes[1] * (d.y * scale[1]) + axes[2] * (d.z * scale[2])
    };
    let use_falloff = o.falloff != HookFalloff::None && o.radius > 0.0;
    let mut out = mesh.verts.clone();
    for (i, p) in out.iter_mut().enumerate() {
        let w = weights.get(i).copied().unwrap_or(0.0);
        if w == 0.0 {
            continue;
        }
        let f = if use_falloff { falloff_factor(o.falloff, o.curve.as_ref(), o.radius, (*p - o.center).len_sq()) } else { 1.0 };
        let fac = o.strength * f * w;
        if fac != 0.0 {
            *p = p.lerp(hooked(*p), fac);
        }
    }
    Ok(out)
}
