//! Marmor-Pipe arguments of Blender's procedural textures (`marmor_core::blender_tex`), shared by
//! the modifiers that read a texture (Warp; Displace and Wave can use the same): the texture type
//! and Blender's texture settings under their Python names, plus Texture Coordinates.

use super::Val;
use marmor_core::blender_tex::{BlenderTexture, ModTexture, MusgraveType, NoiseBasis, TexCoords, TexKind, VoronoiMetric, Wave};
use marmor_core::math::Vec3;
use marmor_core::hash::HashMap;

/// Keyword arguments read by [`texture_arg`] (add them to the op's allowed list).
pub(super) const TEXTURE_KWARGS: &[&str] = &[
    "noise_scale",
    "noise_depth",
    "noise_basis",
    "noise_type",
    "turbulence",
    "intensity",
    "contrast",
    "cloud_type",
    "wood_type",
    "marble_type",
    "noise_basis_2",
    "progression",
    "use_flip_axis",
    "stucci_type",
    "musgrave_type",
    "dimension_max",
    "lacunarity",
    "octaves",
    "offset",
    "gain",
    "noise_intensity",
    "distance_metric",
    "color_mode",
    "weight_1",
    "weight_2",
    "weight_3",
    "weight_4",
    "minkovsky_exponent",
    "distortion",
    "noise_distortion",
    "texture_coords",
    "texture_object",
];

/// Which texture types read each setting (Blender's texture panels).
fn readers(key: &str) -> &'static [&'static str] {
    match key {
        "noise_scale" => &["clouds", "wood", "marble", "stucci", "musgrave", "voronoi", "distorted_noise"],
        "noise_depth" => &["clouds", "marble", "magic"],
        "noise_basis" => &["clouds", "wood", "marble", "stucci", "musgrave", "distorted_noise"],
        "noise_type" => &["clouds", "wood", "marble", "stucci"],
        "turbulence" => &["wood", "marble", "magic", "stucci"],
        "cloud_type" => &["clouds"],
        "wood_type" => &["wood"],
        "marble_type" => &["marble"],
        "noise_basis_2" => &["wood", "marble"],
        "progression" | "use_flip_axis" => &["blend"],
        "stucci_type" => &["stucci"],
        "musgrave_type" | "dimension_max" | "lacunarity" | "octaves" | "offset" | "gain" => &["musgrave"],
        "noise_intensity" => &["musgrave", "voronoi"],
        "distance_metric" | "color_mode" | "weight_1" | "weight_2" | "weight_3" | "weight_4" | "minkovsky_exponent" => &["voronoi"],
        "distortion" | "noise_distortion" => &["distorted_noise"],
        _ => &[],
    }
}

fn pick(s: &str, names: &[&str], what: &str, ctx: &str) -> Result<u8, String> {
    let k = s.trim().to_ascii_lowercase();
    names
        .iter()
        .position(|n| *n == k)
        .map(|i| i as u8)
        .ok_or_else(|| format!("{ctx}: unknown {what} '{s}' (use {})", names.join(", ")))
}

/// Blender's texture of type `name` with the settings given in `kw`, and its Texture Coordinates
/// (`texture_coords="local"|"global"|"object"|"uv"`, `texture_object=(pos, rot[, scale])`).
pub(super) fn texture_arg(name: &str, kw: &HashMap<String, Val>, ctx: &str) -> Result<ModTexture, String> {
    let mut t = BlenderTexture::new(name).map_err(|e| format!("{ctx}: {e}"))?;
    let kind = name.trim().to_ascii_lowercase();
    for key in TEXTURE_KWARGS {
        if kw.contains_key(*key) && !key.starts_with("texture_") && !key.eq(&"intensity") && !key.eq(&"contrast") {
            let r = readers(key);
            if !r.contains(&kind.as_str()) {
                return Err(format!("{ctx}: {key}= is read by the {} texture{}", r.join(", "), if r.len() > 1 { "s" } else { "" }));
            }
        }
    }
    let num = |key: &str| kw.get(key).map(|v| v.as_num(ctx).map(|x| x as f32)).transpose();
    let text = |key: &str| kw.get(key).map(|v| v.as_str(ctx)).transpose();
    let basis = |key: &str| -> Result<Option<NoiseBasis>, String> {
        text(key)?.map(|s| NoiseBasis::parse(s).map_err(|e| format!("{ctx}: {e}"))).transpose()
    };
    if let Some(v) = num("noise_scale")? {
        if !(v.is_finite() && v > 0.0) {
            return Err(format!("{ctx}: noise_scale must be > 0"));
        }
        t.noise_scale = v;
    }
    if let Some(v) = kw.get("noise_depth") {
        let d = v.as_num(ctx)?;
        if !(0.0..=30.0).contains(&d) || d.fract() != 0.0 {
            return Err(format!("{ctx}: noise_depth must be a whole number 0..30"));
        }
        t.noise_depth = d as i32;
    }
    if let Some(b) = basis("noise_basis")? {
        t.noise_basis = b;
    }
    if let Some(s) = text("noise_type")? {
        t.hard = match s.trim().to_ascii_lowercase().as_str() {
            "soft" | "soft_noise" => false,
            "hard" | "hard_noise" => true,
            o => return Err(format!("{ctx}: unknown noise_type '{o}' (use soft_noise, hard_noise)")),
        };
    }
    for (key, slot) in [
        ("turbulence", &mut t.turbulence),
        ("intensity", &mut t.brightness),
        ("contrast", &mut t.contrast),
        ("dimension_max", &mut t.dimension_max),
        ("lacunarity", &mut t.lacunarity),
        ("octaves", &mut t.octaves),
        ("offset", &mut t.offset),
        ("gain", &mut t.gain),
        ("noise_intensity", &mut t.noise_intensity),
        ("minkovsky_exponent", &mut t.minkovsky_exponent),
        ("distortion", &mut t.distortion),
    ] {
        if let Some(v) = kw.get(key) {
            let x = v.as_num(ctx)? as f32;
            if !x.is_finite() {
                return Err(format!("{ctx}: {key} must be finite"));
            }
            *slot = x;
        }
    }
    for (k, key) in ["weight_1", "weight_2", "weight_3", "weight_4"].iter().enumerate() {
        if let Some(v) = num(key)? {
            t.weights[k] = v;
        }
    }
    let wave = |key: &str| -> Result<Wave, String> {
        text(key)?.map_or(Ok(Wave::Sin), |s| Wave::parse(s).map_err(|e| format!("{ctx}: {e}")))
    };
    t.kind = match t.kind {
        TexKind::Blend { .. } => TexKind::Blend {
            progression: text("progression")?
                .map_or(Ok(0), |s| pick(s, &["linear", "quadratic", "easing", "diagonal", "spherical", "quadratic_sphere", "radial"], "progression", ctx))?,
            flip: text("use_flip_axis")?.map_or(Ok(0), |s| pick(s, &["horizontal", "vertical"], "flip axis", ctx))? == 1,
        },
        TexKind::Clouds { .. } => TexKind::Clouds {
            color: match text("cloud_type")?.map(|s| s.trim().to_ascii_lowercase()) {
                None => false,
                Some(c) if c == "grayscale" || c == "greyscale" => false,
                Some(c) if c == "color" || c == "colour" => true,
                Some(c) => return Err(format!("{ctx}: unknown cloud_type '{c}' (use grayscale, color)")),
            },
        },
        TexKind::Wood { .. } => TexKind::Wood {
            wood_type: text("wood_type")?.map_or(Ok(0), |s| pick(s, &["bands", "rings", "bandnoise", "ringnoise"], "wood type", ctx))?,
            wave: wave("noise_basis_2")?,
        },
        TexKind::Marble { .. } => TexKind::Marble {
            marble_type: text("marble_type")?.map_or(Ok(0), |s| pick(s, &["soft", "sharp", "sharper"], "marble type", ctx))?,
            wave: wave("noise_basis_2")?,
        },
        TexKind::Stucci { .. } => TexKind::Stucci {
            stucci_type: text("stucci_type")?.map_or(Ok(0), |s| pick(s, &["plastic", "wall_in", "wall_out"], "stucci type", ctx))?,
        },
        TexKind::Musgrave { .. } => {
            let names = ["multifractal", "ridged_multifractal", "hybrid_multifractal", "fbm", "hetero_terrain"];
            let types = [
                MusgraveType::MultiFractal,
                MusgraveType::RidgedMultiFractal,
                MusgraveType::HybridMultiFractal,
                MusgraveType::Fbm,
                MusgraveType::HeteroTerrain,
            ];
            let k = text("musgrave_type")?.map_or(Ok(0), |s| pick(s, &names, "musgrave type", ctx))?;
            TexKind::Musgrave { musgrave_type: types[usize::from(k)] }
        }
        TexKind::Voronoi { .. } => TexKind::Voronoi {
            metric: text("distance_metric")?
                .map_or(Ok(VoronoiMetric::Distance), |s| VoronoiMetric::parse(s).map_err(|e| format!("{ctx}: {e}")))?,
            color_mode: text("color_mode")?
                .map_or(Ok(0), |s| pick(s, &["intensity", "position", "position_outline", "position_outline_intensity"], "color mode", ctx))?,
        },
        TexKind::DistortedNoise { .. } => TexKind::DistortedNoise {
            distortion_basis: basis("noise_distortion")?.unwrap_or(NoiseBasis::BlenderOriginal),
        },
        k => k,
    };
    let coords = match text("texture_coords")?.map(|s| s.trim().to_ascii_lowercase()) {
        None => {
            if kw.contains_key("texture_object") {
                return Err(format!("{ctx}: texture_object= is read by texture_coords=\"object\""));
            }
            TexCoords::Local
        }
        Some(c) if c == "local" => TexCoords::Local,
        Some(c) if c == "global" => TexCoords::Global,
        Some(c) if c == "uv" => TexCoords::Uv,
        Some(c) if c == "object" => object_frame(kw.get("texture_object"), ctx)?,
        Some(c) => return Err(format!("{ctx}: unknown texture_coords '{c}' (use local, global, object, uv)")),
    };
    Ok(ModTexture { texture: t, coords })
}

/// `texture_object=(pos, rot[, scale])` (an empty's location, Euler XYZ rotation in degrees and
/// scale; a bare `(x, y, z)` is a location).
fn object_frame(v: Option<&Val>, ctx: &str) -> Result<TexCoords, String> {
    let Some(v) = v else {
        return Err(format!("{ctx}: texture_coords=\"object\" needs texture_object=(pos, rot[, scale])"));
    };
    let one = Vec3::new(1.0, 1.0, 1.0);
    match v {
        Val::List(items) if items.len() == 3 && items.iter().all(|i| matches!(i, Val::Num(_))) => {
            Ok(TexCoords::Object { pos: v.as_vec3(ctx)?, rot_deg: Vec3::ZERO, scale: one })
        }
        Val::List(items) if items.len() == 2 || items.len() == 3 => {
            let scale = match items.get(2) {
                None => one,
                Some(Val::Num(s)) => Vec3::new(*s, *s, *s),
                Some(s) => s.as_vec3(ctx)?,
            };
            Ok(TexCoords::Object { pos: items[0].as_vec3(ctx)?, rot_deg: items[1].as_vec3(ctx)?, scale })
        }
        _ => Err(format!("{ctx}: texture_object= takes (pos, rot[, scale])")),
    }
}
