//! Marmor-Pipe bindings for painting and baking: `smart_mat`, `paint`, weathering, decals, `bake`
//! and `game_ready`. Engine code lives in `marmor_core::{paint, paint_presets, decal, bake,
//! game_ready}`.

use super::{check_allowed_kwargs, check_positional_count, material_faces, Parser, Val};
use marmor_core::bake::{self, BakeOptions, BakeReport, MapKind, UvMode};
use marmor_core::bvh::{closest_pt_on_tri, TriBvh};
use marmor_core::fmath::Fmath;
use marmor_core::game_ready::{self, Collision, Engine, GameOptions, Group};
use marmor_core::math::{Aabb, Vec3};
use marmor_core::paint::{self, Blend, Decal, Layer, Mapping, Mask, NoiseKind, Paint, PatternKind};
use marmor_core::materials;
use marmor_core::paint_presets::{self as presets, Settings, Tag, Weather};
use marmor_core::selector::FaceSelector;
use marmor_core::texture::Texture;
use marmor_core::PolyMesh;
use marmor_core::hash::HashMap;
use std::sync::Arc;

/// Pipe ops handled here (also callable as `op(part, ...)`).
pub(super) const OPS: &[&str] =
    &[
        "smart_mat", "paint", "edge_wear", "dirt", "dust", "rust", "scratches", "wet", "snow", "moss", "stains", "peel", "sun_fade", "soot", "smudges", "frost", "oil", "mud",
        "cracks", "decal", "text_decal", "serial", "mesh_maps", "bake", "billboard",
    ];

/// Effects whose one bare number is how much of it there is.
const EFFECTS: &[&str] = &[
    "edge_wear", "dirt", "dust", "rust", "scratches", "wet", "snow", "moss", "stains", "peel", "sun_fade", "soot", "smudges", "frost", "oil", "mud", "cracks",
];

/// Calls on the scene's parts.
pub(super) const CALLS: &[&str] = &["bake", "game_ready"];

const BAKE_KEYS: &[&str] = &["resolution", "padding", "samples", "ao_rays", "ao_distance", "ao_pose", "ao_alone", "maps", "uv", "cage", "name", "from", "parts", "atlas", "focus", "focus_scale"];
const GAME_KEYS: &[&str] = &[
    "target_tris", "texture_size", "lods", "collision", "collision_tris", "engine", "remove_hidden", "keep_source", "join_fixed", "name", "parts", "padding", "samples", "ao_rays", "ao_distance", "ao_pose", "ao_alone", "maps", "uv", "cage", "focus",
    "focus_scale", "focus_tris", "ao_map", "ao_map_size", "ao_strength", "groups", "stand_in", "near_only", "near_levels",
];

pub(super) fn allowed_kwargs(op: &str) -> Option<&'static [&'static str]> {
    Some(match op {
        "smart_mat" => &[
            "name", "color", "color2", "age", "wear", "rust", "dirt", "scratches", "dust", "wet", "detail", "variation", "grain", "seed", "scale", "faces", "tag", "metallic",
            "roughness",
        ],
        "paint" => &[
            "color", "metallic", "roughness", "emissive", "emissive_strength", "height", "opacity", "faces", "tag", "mask", "amount", "softness", "scale", "pattern", "width",
            "angle", "mapping", "image", "stroke", "snap", "radius", "falloff", "seed", "weathered", "stretch", "blend", "flatten", "clearcoat", "clearcoat_roughness", "pick", "expr",
        ],
        "edge_wear" => &["width", "amount", "irregularity", "reveal", "primer", "depth", "seed", "faces", "tag"],
        "dirt" => &["amount", "cavities", "bottom", "radius", "color", "seed", "faces", "tag"],
        "dust" => &["amount", "direction", "scale", "color", "seed", "faces", "tag"],
        "rust" => &["amount", "source", "direction", "streaks", "length", "radius", "scale", "seed", "faces", "tag"],
        "scratches" => &["density", "length", "width", "depth", "reveal", "seed", "faces", "tag"],
        "wet" => &["amount", "puddles", "scale", "seed", "faces", "tag"],
        "snow" => &["amount", "direction", "scale", "seed", "faces", "tag"],
        "moss" => &["amount", "direction", "scale", "color", "seed", "faces", "tag"],
        "stains" => &["amount", "source", "direction", "length", "radius", "scale", "color", "seed", "faces", "tag"],
        "peel" => &["amount", "scale", "depth", "reveal", "seed", "faces", "tag"],
        "sun_fade" => &["amount", "direction", "scale", "seed", "faces", "tag"],
        "soot" => &["amount", "source", "length", "radius", "scale", "seed", "faces", "tag"],
        "smudges" | "frost" => &["amount", "scale", "seed", "faces", "tag"],
        "oil" => &["amount", "source", "direction", "length", "radius", "scale", "seed", "faces", "tag"],
        "mud" => &["amount", "height", "scale", "color", "seed", "faces", "tag"],
        "cracks" => &["amount", "scale", "width", "depth", "color", "seed", "faces", "tag"],
        "decal" => &[
            "name", "image", "face", "position", "size", "rotation", "depth", "wear", "weathered", "color", "color2", "roughness", "metallic", "emissive", "height",
            "opacity", "faces", "tag", "seed",
        ],
        "text_decal" | "serial" => &[
            "text", "face", "font", "position", "size", "rotation", "depth", "wear", "weathered", "color", "roughness", "metallic", "emissive", "height", "opacity",
            "faces", "tag", "seed",
        ],
        "mesh_maps" => &["curvature", "ao", "thickness", "position", "normal", "id", "height", "resolution", "show", "samples", "ao_rays", "ao_distance", "padding", "uv", "name"],
        "bake" => BAKE_KEYS,
        "billboard" => &["sides", "resolution", "padding", "samples", "ao_rays", "ao_distance", "name"],
        _ => return None,
    })
}

pub(super) fn max_positional(op: &str) -> Option<usize> {
    Some(match op {
        "smart_mat" | "decal" | "text_decal" | "serial" | "paint" | "bake" | "billboard" => 1,
        o if EFFECTS.contains(&o) => 1,
        "mesh_maps" => 0,
        _ => return None,
    })
}

pub(super) fn usage(op: &str) -> Option<&'static str> {
    Some(match op {
        "smart_mat" => "smart_mat(\"painted_steel\", color=, color2=, age=0..1, wear=0..1, rust=, dirt=, scratches=, dust=, wet=, detail=1, variation=1, grain=\"x\"|\"y\"|\"z\", seed=0, scale=part diagonal|\"real\", faces=)",
        "paint" => "paint(color=, metallic=, roughness=, emissive=, height=, opacity=1, faces=sel, blend=\"mix\"|\"multiply\"|\"screen\"|\"overlay\"|\"add\", flatten=0..1, clearcoat=, clearcoat_roughness=, mask=\"noise\"|\"cells\"|\"stones\"|\"pebbles\"|\"rings\"|\"bands\"|\"veins\"|\"cracks\"|\"edges\"|\"cavities\"|\"crevices\"|\"ridges\"|\"occlusion\"|\"up\"|\"down\"|\"top\"|\"bottom\"|[...], amount=0.5, scale=, stretch=(x,y,z), pattern=, pick=share|\"vary\", width=, angle=, mapping=, image=, stroke=[(x,y,z),...] or a list of strokes, snap=false, radius=, falloff=)",
        "edge_wear" => "edge_wear(width=, amount=0.4, irregularity=0.7, reveal=\"steel\"|colour, primer=true, depth=, seed=0, faces=)",
        "dirt" => "dirt(amount=0.4, cavities=0.85, bottom=0.45, radius=, color=, seed=0, faces=)",
        "dust" => "dust(amount=0.4, direction=(0,0,1), scale=, color=, seed=0, faces=)",
        "rust" => "rust(amount=0.35, source=\"face selector\"|part|[(x,y,z),...], direction=(0,0,-1), streaks=true, length=, radius=, scale=, seed=0, faces=)",
        "scratches" => "scratches(density=20, length=, width=, depth=, reveal=\"steel\"|colour, seed=0, faces=)",
        "wet" => "wet(amount=0.6, puddles=0.4, scale=, seed=0, faces=)",
        "snow" => "snow(amount=0.5, direction=(0,0,1), scale=, seed=0, faces=)",
        "moss" => "moss(amount=0.4, direction=(0,0,1), scale=, color=, seed=0, faces=)",
        "stains" => "stains(amount=0.4, source=\"face selector\"|part|[(x,y,z),...], direction=(0,0,-1), length=, radius=, scale=, color=, seed=0, faces=)",
        "peel" => "peel(amount=0.3, reveal=\"steel\"|\"wood\"|colour, scale=, depth=, seed=0, faces=)",
        "sun_fade" => "sun_fade(amount=0.5, direction=(0,0,1), scale=, seed=0, faces=)",
        "soot" => "soot(amount=0.5, source=\"face selector\"|part|[(x,y,z),...], length=, radius=, scale=, seed=0, faces=) (rises from the source, or thickest at the top)",
        "smudges" => "smudges(amount=0.4, scale=, seed=0, faces=) (finger marks, seen in the shine)",
        "frost" => "frost(amount=0.5, scale=, seed=0, faces=)",
        "oil" => "oil(amount=0.4, source=\"face selector\"|part|[(x,y,z),...], direction=(0,0,-1), length=, radius=, scale=, seed=0, faces=)",
        "mud" => "mud(amount=0.5, height=0.3 (share of the part's height), scale=, color=, seed=0, faces=)",
        "cracks" => "cracks(amount=0.5, scale=, width=, depth=, color=, seed=0, faces=)",
        "decal" => "decal(\"hazard_stripes\"|\"file.png\", face=\"front\", position=(0,0)|(x,y,z), size=(w,h), rotation=0, wear=0, weathered=false, color=, color2=, depth=)",
        "text_decal" => "text_decal(\"FUEL-09\", face=\"front\", font=\"stencil\"|\"plain\"|\"file.ttf\", size=letter height, position=(0,0), rotation=0, color=, wear=0, weathered=false)",
        "serial" => "serial(\"IND-0842\", face=\"front\", size=, position=) (small stencilled text, lower right by default)",
        "mesh_maps" => "mesh_maps(curvature=true, ao=true, thickness=false, position=false, normal=false, id=false, resolution=1024, show=\"curvature\")",
        "bake" => "bake(resolution=1024, padding=, samples=4, ao_rays=24, ao_pose=\"clip:0.5\"|\"shape key\"|\"rest\"|[...], maps=[\"height\", \"curvature\", ...], uv=\"auto\"|\"keep\"|\"unwrap\", from=high_part, cage=) on a part, or bake(...) as a statement for the whole scene (parts=[...], atlas=true, focus=[\"screen\"], focus_scale=3, ao_alone=[\"pouch_*\"])",
        "billboard" => "billboard(sides=3, resolution=1024, name=\"billboard\") (upright see-through pictures of a plant, crossed on its middle: the level for far away)",
        "game_ready" => "game_ready(target_tris=8000, texture_size=2048, lods=[1.0, 0.5, 0.2], collision=\"convex\"|\"convex_parts\"|\"box\"|\"none\", collision_tris=300, name=\"asset\", engine=\"unity\"|\"unreal\"|\"godot\"|\"three\"|\"roblox\", remove_hidden=false, keep_source=false, join_fixed=false, parts=[...], groups=[(\"head\", [\"head_*\"], 2048, 0.4), ...], focus=[...], focus_scale=3, focus_tris=1, ao_map=true, ao_map_size=, ao_strength=1, ao_distance=, ao_pose=\"clip:0.5\"|\"shape key\"|\"rest\"|[...], ao_alone=[\"pouch_*\"], stand_in=[(\"slab\", \"slab_plain\")], near_only=[\"thorns\"], near_levels=1, uv=\"unwrap\")",
        _ => return None,
    })
}

pub(super) type Kw = HashMap<String, Val>;

pub(super) fn num(kw: &Kw, key: &str, d: f64, lo: f64, hi: f64, ctx: &str) -> Result<f64, String> {
    let Some(v) = kw.get(key) else { return Ok(d) };
    let v = v.as_num(ctx)?;
    if !(lo..=hi).contains(&v) {
        return Err(format!("{ctx}: {key} must be between {lo} and {hi} (got {v})"));
    }
    Ok(v)
}

pub(super) fn length(kw: &Kw, key: &str, d: f64, ctx: &str) -> Result<f64, String> {
    let v = kw.get(key).map(|v| v.as_num(ctx)).transpose()?.unwrap_or(d);
    if !(v.is_finite() && v > 0.0) {
        return Err(format!("{ctx}: {key} must be a positive length (got {v})"));
    }
    Ok(v)
}

pub(super) fn flag(kw: &Kw, key: &str, d: bool, ctx: &str) -> Result<bool, String> {
    kw.get(key).map_or(Ok(d), |v| v.as_bool(ctx))
}

pub(super) fn text<'a>(kw: &'a Kw, key: &str, ctx: &str) -> Result<Option<&'a str>, String> {
    kw.get(key).map(|v| v.as_str(ctx)).transpose()
}

fn seed(kw: &Kw, ctx: &str) -> Result<u64, String> {
    let v = kw.get("seed").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
    if !v.is_finite() {
        return Err(format!("{ctx}: seed must be a number"));
    }
    Ok((v + 0.0).to_bits())
}

fn unit_dir(kw: &Kw, key: &str, d: Vec3, ctx: &str) -> Result<Vec3, String> {
    let v = kw.get(key).map(|v| v.as_vec3(ctx)).transpose()?.unwrap_or(d).normalized();
    if v.len_sq() < 0.5 {
        return Err(format!("{ctx}: {key} must not be (0, 0, 0)"));
    }
    Ok(v)
}

fn to_linear(c: [f32; 4]) -> [f32; 3] {
    [c[0], c[1], c[2]].map(|v| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).fpowf(2.4) }
    })
}

pub(super) fn color(kw: &Kw, key: &str, ctx: &str) -> Result<Option<[f32; 3]>, String> {
    kw.get(key).map(|v| v.as_rgba(ctx).map(to_linear)).transpose()
}

fn srgb8(kw: &Kw, key: &str, ctx: &str) -> Result<Option<[u8; 3]>, String> {
    Ok(kw.get(key).map(|v| v.as_rgba(ctx)).transpose()?.map(|c| [c[0], c[1], c[2]].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)))
}

/// What a chip or scratch shows: a named material or a colour.
fn bare(kw: &Kw, d: &str, ctx: &str) -> Result<([f32; 3], f32, f32), String> {
    match kw.get("reveal") {
        Some(Val::Str(s)) if !s.starts_with('#') => presets::reveal(s).map_err(|e| format!("{ctx}: {e}")),
        Some(v) => Ok((to_linear(v.as_rgba(ctx)?), 0.0, 0.7)),
        None => presets::reveal(d).map_err(|e| format!("{ctx}: {e}")),
    }
}

fn diagonal(mesh: &PolyMesh) -> f64 {
    mesh.aabb().size().len().fmax(1e-9)
}

/// Add layers to the materials of the chosen faces.
fn add_layers(p: &mut Parser, mesh: &mut PolyMesh, kw: &Kw, layers: Vec<Layer>, under: bool, ctx: &str) -> Result<(), String> {
    let faces = material_faces(mesh, kw, ctx)?;
    if faces.as_ref().is_some_and(|f| f.is_empty()) {
        p.scene.push_warning(format!("{ctx}: faces=/tag= matched no faces; nothing is painted"));
        return Ok(());
    }
    paint::repaint(mesh, faces.as_deref(), |m| {
        let mut stack = m.paint.as_ref().map_or_else(Paint::default, |p| (**p).clone());
        stack.add(layers.clone(), under)?;
        // Previews of unbaked paint show the last coat that covers everything.
        for l in layers.iter().filter(|l| l.masks.is_empty() && l.opacity > 0.999 && l.image.is_none() && l.blend == Blend::Mix) {
            if let Some(c) = l.color.filter(|_| !m.has_textures()) {
                let c = c.map(|v| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.fpowf(1.0 / 2.4) - 0.055 });
                m.color = [c[0], c[1], c[2], m.color[3]];
            }
        }
        m.paint = Some(Arc::new(stack));
        Ok(())
    })
    .map_err(|e| format!("{ctx}: {e}"))
}

/// Pipe ops handled here. Returns `None` when `op` is not ours.
pub(super) fn dispatch(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &Kw, ctx: &str) -> Option<Result<PolyMesh, String>> {
    let allowed = allowed_kwargs(op)?;
    let res = (|| {
        check_allowed_kwargs(kw, allowed, ctx)?;
        check_positional_count(pos.len(), max_positional(op), Some(allowed), ctx)?;
        if mesh.faces.is_empty() {
            return Err(format!("{ctx}: the part has no faces to paint"));
        }
        match op {
            "bake" => return bake_part(p, mesh, pos, kw, ctx),
            "mesh_maps" => return mesh_maps(p, mesh, kw, ctx),
            "billboard" => return billboard(p, mesh, pos, kw, ctx),
            _ => {}
        }
        // `dirt(0.5)`: the one bare number of an effect is how much of it there is.
        let named;
        let kw = match (op, pos.first()) {
            (op, Some(v)) if EFFECTS.contains(&op) => {
                let key = if op == "scratches" { "density" } else { "amount" };
                if kw.contains_key(key) {
                    return Err(format!("{ctx}: {key} given twice"));
                }
                let mut k = kw.clone();
                k.insert(key.into(), v.clone());
                named = k;
                &named
            }
            _ => kw,
        };
        if matches!(kw.get("mapping"), Some(Val::Str(m)) if m.trim().eq_ignore_ascii_case("uv")) && mesh.faces.iter().all(|f| f.uvs.is_empty()) {
            return Err(format!("{ctx}: mapping=\"uv\" needs UVs and this part has none: build it with sheet(rows, uv=true), or add unwrap() or uv_project() first"));
        }
        let mut out = mesh.clone();
        let tag = Tag { space: paint::ensure_space(&mut out).map_err(|e| format!("{ctx}: {e}"))?, seed: seed(kw, ctx)?, preset: false };
        let diag = diagonal(&out);
        let under = flag(kw, "weathered", false, ctx)?;
        let (layers, under) = match op {
            "smart_mat" => {
                smart_mat(p, &mut out, pos, kw, tag, diag, ctx)?;
                return Ok(out);
            }
            "paint" => (vec![paint_layer(p, mesh, pos, kw, tag, diag, ctx)?], under),
            "edge_wear" => {
                let bare = bare(kw, "steel", ctx)?;
                let w = length(kw, "width", inherited(mesh, "wear", |m| if let Mask::EdgeWear { width, .. } = m { Some(*width) } else { None }).unwrap_or(diag * 0.011), ctx)?;
                let a = num(kw, "amount", inherited(mesh, "wear", |m| if let Mask::EdgeWear { amount, .. } = m { Some(*amount) } else { None }).unwrap_or(0.4), 0.0, 1.0, ctx)?;
                let depth = kw.get("depth").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(w * 0.04);
                (presets::edge_wear(tag, w, a, num(kw, "irregularity", 0.7, 0.0, 1.0, ctx)?, bare, flag(kw, "primer", bare.1 > 0.5, ctx)?, depth), false)
            }
            "dirt" => {
                let a = num(kw, "amount", 0.4, 0.0, 1.0, ctx)?;
                (presets::dirt(tag, length(kw, "radius", diag * 0.03, ctx)?, a, num(kw, "cavities", 0.85, 0.0, 1.0, ctx)?, num(kw, "bottom", 0.45, 0.0, 1.0, ctx)?, color(kw, "color", ctx)?), false)
            }
            "dust" => {
                let up = unit_dir(kw, "direction", Vec3::Z, ctx)?;
                (presets::dust(tag, length(kw, "scale", diag * 0.08, ctx)?, num(kw, "amount", 0.4, 0.0, 1.0, ctx)?, up, color(kw, "color", ctx)?), false)
            }
            "rust" => {
                let a = num(kw, "amount", 0.35, 0.0, 1.0, ctx)?;
                match kw.get("source") {
                    None => {
                        if let Some(k) = ["direction", "streaks", "length", "radius"].iter().find(|k| kw.contains_key(**k)) {
                            return Err(format!("{ctx}: {k}= needs source= (where the rust runs from)"));
                        }
                        (presets::rust(tag, length(kw, "scale", diag * 0.13, ctx)?, a, diag * 0.0006), false)
                    }
                    Some(src) => {
                        let (pts, mean) = sources(p, &out, src, kw, diag, ctx)?;
                        let dir = unit_dir(kw, "direction", Vec3::new(0.0, 0.0, -1.0), ctx)?;
                        let len = if flag(kw, "streaks", true, ctx)? { length(kw, "length", mean * 9.0, ctx)? } else { mean * 0.5 };
                        (presets::rust_streaks(tag, pts, dir, len, a), false)
                    }
                }
            }
            "scratches" => {
                let len = length(kw, "length", diag * 0.075, ctx)?;
                let d = num(kw, "density", 20.0, 0.0, 800.0, ctx)?;
                let depth = kw.get("depth").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(diag * 0.00016);
                (presets::scratches(tag, d, len, length(kw, "width", len * 0.015, ctx)?, depth, bare(kw, "steel", ctx)?), false)
            }
            "wet" => (presets::wet(tag, length(kw, "scale", diag * 0.2, ctx)?, share(kw, 0.6, ctx)?, num(kw, "puddles", 0.4, 0.0, 1.0, ctx)?), false),
            "snow" => (presets::snow(tag, length(kw, "scale", diag * 0.2, ctx)?, share(kw, 0.5, ctx)?, unit_dir(kw, "direction", Vec3::Z, ctx)?), false),
            "moss" => (presets::moss(tag, length(kw, "scale", diag * 0.13, ctx)?, share(kw, 0.4, ctx)?, unit_dir(kw, "direction", Vec3::Z, ctx)?, color(kw, "color", ctx)?), false),
            "sun_fade" => (presets::sun_fade(tag, length(kw, "scale", diag * 0.3, ctx)?, share(kw, 0.5, ctx)?, unit_dir(kw, "direction", Vec3::Z, ctx)?), false),
            "smudges" => (presets::smudges(tag, length(kw, "scale", diag * 0.2, ctx)?, share(kw, 0.4, ctx)?), false),
            "frost" => (presets::frost(tag, length(kw, "scale", diag * 0.2, ctx)?, share(kw, 0.5, ctx)?), false),
            "mud" => (presets::mud(tag, length(kw, "scale", diag * 0.2, ctx)?, share(kw, 0.5, ctx)?, num(kw, "height", 0.3, 0.01, 1.0, ctx)?, color(kw, "color", ctx)?), false),
            "peel" => {
                let bare = bare(kw, "steel", ctx)?;
                (presets::peel(tag, length(kw, "scale", diag * 0.12, ctx)?, share(kw, 0.3, ctx)?, length(kw, "depth", diag * 0.0006, ctx)?, bare), false)
            }
            "cracks" => {
                let scale = length(kw, "scale", diag * 0.2, ctx)?;
                let width = length(kw, "width", scale * 0.02, ctx)?;
                (presets::cracks(tag, scale, share(kw, 0.5, ctx)?, width, length(kw, "depth", width * 1.5, ctx)?, color(kw, "color", ctx)?), false)
            }
            "stains" | "soot" | "oil" => {
                let a = share(kw, if op == "soot" { 0.5 } else { 0.4 }, ctx)?;
                let scale = length(kw, "scale", diag * 0.2, ctx)?;
                let (pts, mean) = match kw.get("source") {
                    Some(src) => sources(p, &out, src, kw, diag, ctx)?,
                    None => match ["direction", "length", "radius"].iter().find(|k| kw.contains_key(**k)) {
                        Some(k) => return Err(format!("{ctx}: {k}= needs source= (where it runs from)")),
                        None => (Vec::new(), 0.0),
                    },
                };
                let dir = unit_dir(kw, "direction", Vec3::new(0.0, 0.0, -1.0), ctx)?;
                let len = length(kw, "length", (mean * 9.0).fmax(1e-9), ctx)?;
                (
                    match op {
                        "stains" => presets::stains(tag, scale, a, pts, dir, len, color(kw, "color", ctx)?),
                        "soot" => presets::soot(tag, scale, a, pts, len),
                        _ => presets::oil(tag, scale, a, pts, dir, len),
                    },
                    false,
                )
            }
            "decal" | "text_decal" | "serial" => (vec![decal_layer(p, &out, op, pos, kw, tag, diag, ctx)?], under),
            _ => return Err(format!("{ctx}: unknown paint op '{op}'")),
        };
        add_layers(p, &mut out, kw, layers, under, ctx)?;
        Ok(out)
    })();
    Some(res.map_err(|e| with_usage(op, e)))
}

fn with_usage(op: &str, e: String) -> String {
    match usage(op) {
        Some(u) if !e.contains("usage:") => format!("{e} (usage: {u})"),
        _ => e,
    }
}

/// `amount=` of an effect, 0..1.
fn share(kw: &Kw, usual: f64, ctx: &str) -> Result<f64, String> {
    num(kw, "amount", usual, 0.0, 1.0, ctx)
}

/// The points an effect runs from, with `radius=` if given, and their mean radius.
fn sources(p: &mut Parser, mesh: &PolyMesh, src: &Val, kw: &Kw, diag: f64, ctx: &str) -> Result<(Vec<(Vec3, f64)>, f64), String> {
    let mut pts = rust_sources(p, mesh, src, diag, ctx)?;
    if kw.contains_key("radius") {
        let r = length(kw, "radius", 1.0, ctx)?;
        pts.iter_mut().for_each(|q| q.1 = r);
    }
    let mean = pts.iter().map(|q| q.1).sum::<f64>() / pts.len().max(1) as f64;
    Ok((pts, mean))
}

/// A setting of the preset's own effect, which an explicit op replaces but starts from.
fn inherited(mesh: &PolyMesh, name: &str, get: impl Fn(&Mask) -> Option<f64>) -> Option<f64> {
    mesh.materials.iter().filter_map(|m| m.paint.as_ref()).flat_map(|p| &p.layers).filter(|l| l.preset && l.name == name).flat_map(|l| &l.masks).find_map(get)
}

fn smart_mat(p: &mut Parser, mesh: &mut PolyMesh, pos: &[Val], kw: &Kw, tag: Tag, diag: f64, ctx: &str) -> Result<(), String> {
    let name = pos.first().or_else(|| kw.get("name")).ok_or_else(|| format!("{ctx}: which material? For example \"painted_steel\", \"oak\" or \"marble\"; all of them: inspect(topic=\"materials_list\")"))?.as_str(ctx)?;
    let part = |k: &str| -> Result<Option<f64>, String> { if kw.contains_key(k) { num(kw, k, 0.0, 0.0, 1.0, ctx).map(Some) } else { Ok(None) } };
    // The sizes its features have in life, instead of ones that grow with the part.
    let scale = match kw.get("scale") {
        Some(Val::Str(s)) if s.trim().eq_ignore_ascii_case("real") => materials::find(name).map_or(diag, |m| m.real / p.scene.unit.meters_per_unit()),
        Some(Val::Str(s)) => return Err(format!("{ctx}: scale= is a length or \"real\" (got \"{s}\")")),
        _ => length(kw, "scale", diag, ctx)?,
    };
    let size = mesh.aabb().size();
    let grain = match text(kw, "grain", ctx)?.map(|g| g.trim().to_ascii_lowercase()).as_deref() {
        None => None,
        Some("x") => Some(0),
        Some("y") => Some(1),
        Some("z") => Some(2),
        Some(o) => return Err(format!("{ctx}: grain= is the axis the grain runs along: \"x\", \"y\" or \"z\" (got \"{o}\")")),
    };
    let o = Settings {
        color: color(kw, "color", ctx)?,
        color2: color(kw, "color2", ctx)?,
        weather: Weather { wear: part("wear")?, rust: part("rust")?, dirt: part("dirt")?, scratches: part("scratches")?, dust: part("dust")? },
        age: part("age")?,
        detail: num(kw, "detail", 1.0, 0.0, 10.0, ctx)?,
        variation: num(kw, "variation", 1.0, 0.0, 3.0, ctx)?,
        scale,
        grain,
        longest: if size.z > size.x.fmax(size.y) * 1.001 { 2 } else { usize::from(size.y > size.x * 1.001) },
    };
    let tag = Tag { preset: true, ..tag };
    let (mut mat, mut layers) = presets::preset(name, &o, tag).map_err(|e| format!("{ctx}: {e}"))?;
    if let Some(a) = part("wet")? {
        if mat.transmission > 0.0 || mat.color[3] < 1.0 {
            return Err(format!("{ctx}: {name} is see-through and is not painted; wet= has nothing to darken"));
        }
        layers.extend(presets::wet(tag, scale * 0.2, a, 0.4));
    }
    if let Some(m) = part("metallic")? {
        mat.metallic = m as f32;
    }
    if let Some(r) = part("roughness")? {
        mat.roughness = r as f32;
    }
    if !layers.is_empty() {
        let mut stack = Paint::default();
        stack.add(layers, false).map_err(|e| format!("{ctx}: {e}"))?;
        mat.paint = Some(Arc::new(stack));
    }
    let faces = material_faces(mesh, kw, ctx)?;
    super::assign_material_to(p.scene, mesh, mat, faces, ctx);
    Ok(())
}

fn mapping(kw: &Kw, d: Mapping, ctx: &str) -> Result<Mapping, String> {
    text(kw, "mapping", ctx)?.map_or(Ok(d), |s| Mapping::parse(s).map_err(|e| format!("{ctx}: {e}")))
}

fn paint_layer(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &Kw, tag: Tag, diag: f64, ctx: &str) -> Result<Layer, String> {
    let mut l = Layer { space: tag.space, opacity: num(kw, "opacity", 1.0, 0.0, 1.0, ctx)? as f32, color: color(kw, "color", ctx)?, ..Layer::default() };
    if let Some(v) = pos.first() {
        l.color = Some(to_linear(v.as_rgba(ctx)?));
    }
    let part = |k: &str| -> Result<Option<f32>, String> { if kw.contains_key(k) { num(kw, k, 0.0, 0.0, 1.0, ctx).map(|v| Some(v as f32)) } else { Ok(None) } };
    l.metallic = part("metallic")?;
    l.roughness = part("roughness")?;
    let glow = num(kw, "emissive_strength", 1.0, 0.0, 1000.0, ctx)? as f32;
    l.emissive = color(kw, "emissive", ctx)?.map(|c| c.map(|v| v * glow));
    l.height = kw.get("height").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
    if let Some(b) = text(kw, "blend", ctx)? {
        l.blend = Blend::parse(b).map_err(|e| format!("{ctx}: {e}"))?;
        if l.color.is_none() && !kw.contains_key("image") {
            return Err(format!("{ctx}: blend= says how the colour meets the one below; give color= or image= as well"));
        }
    }
    l.flatten = num(kw, "flatten", 0.0, 0.0, 1.0, ctx)? as f32;
    l.coat = part("clearcoat")?.map(|c| Ok::<_, String>((c, num(kw, "clearcoat_roughness", 0.05, 0.0, 1.0, ctx)? as f32))).transpose()?;
    if l.coat.is_none() && kw.contains_key("clearcoat_roughness") {
        return Err(format!("{ctx}: clearcoat_roughness= needs clearcoat="));
    }
    let amount = num(kw, "amount", 0.5, 0.0, 1.0, ctx)?;
    // Two sizes for a pattern on stretched UVs: along u and along v.
    let (scale, tall) = match kw.get("scale") {
        Some(Val::List(l)) => {
            let sizes = l.iter().map(|x| x.as_num(ctx)).collect::<Result<Vec<_>, _>>()?;
            match sizes[..] {
                [u, v] if u > 0.0 && v > 0.0 && (v / u).is_finite() && text(kw, "mapping", ctx)? == Some("uv") && kw.contains_key("pattern") && !kw.contains_key("image") => (u, v / u),
                _ => return Err(format!("{ctx}: scale=(u, v) is for pattern= with mapping=\"uv\": two positive sizes in UV units. One size in model units, round and along a tube: mapping=\"along\"")),
            }
        }
        _ => (length(kw, "scale", diag * 0.1, ctx)?, 1.0),
    };
    let s = tag.seed ^ 0x9a17;
    // Features drawn out along a direction, as many times as the vector is long.
    let grain = match kw.get("stretch") {
        None => None,
        Some(v) => {
            let v = v.as_vec3(ctx)?;
            let k = v.len();
            if !(1.0..=100.0).contains(&k) {
                return Err(format!("{ctx}: stretch= points along the grain and is as long as the features are drawn out, 1..100, e.g. (0,0,6) for fibres 6 times longer than wide, upright"));
            }
            Some((v / k, k))
        }
    };
    let world = matches!(kw.get("mapping"), Some(Val::Str(m)) if m.trim().eq_ignore_ascii_case("world"));
    // Half the width of the edge between covered and bare, in the noise's own 0..1.
    let soft = if kw.contains_key("softness") { 0.005 + 0.4 * num(kw, "softness", 0.0, 0.0, 1.0, ctx)? } else { 0.06 };
    let names: Vec<String> = match kw.get("mask") {
        None => Vec::new(),
        Some(Val::List(v)) => v.iter().map(|x| x.as_str(ctx).map(str::to_string)).collect::<Result<_, _>>()?,
        Some(v) => vec![v.as_str(ctx)?.to_string()],
    };
    for name in &names {
        let (not, key) = match name.trim().strip_prefix("not ").or_else(|| name.trim().strip_prefix('!')) {
            Some(r) => (true, r.trim()),
            None => (false, name.trim()),
        };
        let cut = 0.93 - 0.86 * amount;
        let noise = |kind, octaves, lo, hi| Mask::Noise { kind, scale, stretch: [1.0; 3], grain, octaves, lo, hi, world, seed: s };
        let m = match key.to_ascii_lowercase().as_str() {
            "noise" | "clouds" => noise(NoiseKind::Fbm, 5, cut - soft, cut + soft),
            "cells" => noise(NoiseKind::Cells, 1, 1.0 - amount - 0.01, 1.0 - amount + 0.01),
            // The gaps between the very cells that "cells" fills with the same seed and scale.
            "stones" => noise(NoiseKind::Stones, 1, 1.0 - amount * 0.45, 1.0 - amount * 0.25),
            "pebbles" => noise(NoiseKind::Pebbles, 1, 0.9 - 0.9 * amount, 1.3 - 0.9 * amount),
            // Both run along stretch=, or upright.
            "rings" => noise(NoiseKind::Rings, 1, 0.75 - 0.75 * amount, 1.25 - 0.75 * amount),
            "bands" => noise(NoiseKind::Bands, 1, 1.0 - amount - 0.02, 1.0 - amount + 0.02),
            "veins" => noise(NoiseKind::Ridged, 1, 1.0 - amount * 0.4, 1.0 - amount * 0.2),
            "cracks" => noise(NoiseKind::Cracks, 1, 1.0 - amount * 0.16, 1.0 - amount * 0.06),
            "edges" => Mask::EdgeWear { width: length(kw, "width", diag * 0.011, ctx)?, amount, irregularity: 0.0, seed: s },
            "cavities" | "cavity" => Mask::Dirt { radius: scale * 0.3, amount, cavities: 1.0, bottom: 0.0, seed: s },
            // How deep or high counts, as a share of the width: from a sixth of it down to nothing.
            k @ ("crevices" | "ridges") => {
                let lo = 0.16 * (1.0 - amount);
                Mask::Relief { reach: length(kw, "width", diag * 0.011, ctx)?, below: k == "crevices", lo, hi: lo + 0.1 }
            }
            "occlusion" | "ao" => Mask::Occlusion { lo: 0.6 - 0.6 * amount, hi: 1.0 - 0.6 * amount },
            "up" => Mask::Facing { dir: Vec3::Z, lo: 0.9 - amount, hi: 1.0 - 0.5 * amount },
            "down" => Mask::Facing { dir: Vec3::new(0.0, 0.0, -1.0), lo: 0.9 - amount, hi: 1.0 - 0.5 * amount },
            "top" => Mask::Gradient { dir: Vec3::Z, from: 1.0 - amount - 0.1, to: 1.0 - amount + 0.1 },
            "bottom" => Mask::Gradient { dir: Vec3::Z, from: amount + 0.1, to: amount - 0.1 },
            o => return Err(format!("{ctx}: unknown mask '{o}' (use noise, cells, stones, pebbles, rings, bands, veins, cracks, edges, cavities, crevices, ridges, occlusion, up, down, top, bottom; \"not up\" inverts)")),
        };
        l.masks.push(if not { Mask::Not(Box::new(m)) } else { m });
    }
    if let Some(src) = text(kw, "expr", ctx)? {
        let f = super::proc_ops::sdf_formula(p, src).map_err(|e| format!("{ctx}: expr: {e}"))?;
        l.masks.push(Mask::Formula(Arc::new(f)));
    }
    if kw.contains_key("softness") && !l.masks.iter().any(|m| matches!(m, Mask::Noise { kind: NoiseKind::Fbm, .. } ) || matches!(m, Mask::Not(b) if matches!(**b, Mask::Noise { kind: NoiseKind::Fbm, .. }))) {
        return Err(format!("{ctx}: softness= sets the edge of mask=\"noise\"; for the edge of a stroke use falloff="));
    }
    if let Some(v) = text(kw, "pattern", ctx)? {
        let kind = PatternKind::parse(v).map_err(|e| format!("{ctx}: {e}"))?;
        let angle = kw.get("angle").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0);
        let (mapping, scale, tall) = if text(kw, "mapping", ctx)? == Some("along") {
            let on = material_faces(mesh, kw, ctx)?;
            let (scale, tall) = paint::along(mesh, on.as_deref(), kind, scale, angle).ok_or_else(|| format!("{ctx}: mapping=\"along\" follows the part's UVs and these faces have none; tube(), cyl() and sheet(uv=true) bring some, or add unwrap()"))?;
            (Mapping::Uv, scale, tall)
        } else {
            (mapping(kw, Mapping::Box, ctx)?, scale, tall)
        };
        l.masks.push(match kw.get("pick") {
            None => Mask::Pattern { kind, scale, tall, angle, width: num(kw, "width", 0.5, 0.0, 1.0, ctx)?, mapping },
            // Whole pieces: each by a different amount, or a share of them altogether.
            Some(Val::Str(v)) if v == "vary" => Mask::Pick { kind, scale, tall, angle, mapping, lo: 0.0, hi: 1.0, seed: s },
            Some(Val::Str(v)) => return Err(format!("{ctx}: pick= is a share from 0 to 1 or \"vary\" (got \"{v}\")")),
            Some(_) => {
                let share = num(kw, "pick", 0.5, 0.0, 1.0, ctx)?;
                Mask::Pick { kind, scale, tall, angle, mapping, lo: 1.0 - share, hi: 1.0 - share + 1e-9, seed: s }
            }
        });
    } else if kw.contains_key("pick") {
        return Err(format!("{ctx}: pick= chooses pieces of a pattern; give pattern= as well"));
    }
    if let Some(v) = text(kw, "image", ctx)? {
        let t = p.scene.load_texture(v).map_err(|e| format!("{ctx}: {e}"))?;
        let on = mapping(kw, Mapping::Triplanar, ctx)?;
        // On the part's own UVs the picture fills the square once unless a size is given.
        l.image = Some((t, on, if on == Mapping::Uv && !kw.contains_key("scale") { 1.0 } else { scale }));
    }
    if let Some(v) = kw.get("stroke") {
        let r = length(kw, "radius", diag * 0.02, ctx)?;
        let bad = || format!("{ctx}: stroke must be a list of points (x, y, z) or (x, y, z, pressure), or a list of such strokes");
        let Val::List(items) = v else { return Err(bad()) };
        let numbers = |v: &Val| matches!(v, Val::List(c) if matches!(c.first(), Some(Val::Num(_))));
        // One point, one stroke, or several strokes.
        let strokes: Vec<&[Val]> = if numbers(v) {
            vec![std::slice::from_ref(v)]
        } else if items.first().is_some_and(numbers) {
            vec![items.as_slice()]
        } else {
            items.iter().map(|s| match s { Val::List(q) if !q.is_empty() => Ok(q.as_slice()), _ => Err(bad()) }).collect::<Result<_, _>>()?
        };
        if strokes.is_empty() {
            return Err(bad());
        }
        if strokes.iter().map(|s| s.len()).sum::<usize>() > 2000 {
            return Err(format!("{ctx}: the strokes of one layer may have at most 2000 points together"));
        }
        let lines = strokes
            .into_iter()
            .map(|s| {
                s.iter()
                    .map(|q| match q {
                        Val::List(c) if c.len() == 4 => Ok((Vec3::new(c[0].as_num(ctx)?, c[1].as_num(ctx)?, c[2].as_num(ctx)?), r * c[3].as_num(ctx)?.clamp(0.0, 1.0))),
                        q => Ok((q.as_vec3(ctx)?, r)),
                    })
                    .collect::<Result<Vec<_>, String>>()
            })
            .collect::<Result<Vec<_>, String>>()?;
        let falloff = num(kw, "falloff", 0.3, 0.0, 1.0, ctx)?;
        let lines = if flag(kw, "snap", false, ctx)? {
            snap_strokes(mesh, &lines, diag)
        } else {
            if let Some(what) = off_the_surface(mesh, &lines, falloff, diag) {
                let layer = mesh.materials.iter().filter_map(|m| m.paint.as_ref()).map(|p| p.layers.len()).max().unwrap_or(0) + 1;
                p.missed_strokes.push((ctx.to_string(), layer, what));
            }
            lines
        };
        l.masks.push(Mask::stroke(&lines, falloff));
    } else if kw.contains_key("snap") {
        return Err(format!("{ctx}: snap= lays a stroke on the surface; give stroke= as well"));
    }
    if l.color.is_none() && l.image.is_none() && l.metallic.is_none() && l.roughness.is_none() && l.emissive.is_none() && l.height == 0.0 && l.flatten == 0.0 && l.coat.is_none() {
        return Err(format!("{ctx}: nothing to paint; give color=, image=, metallic=, roughness=, emissive=, clearcoat=, flatten= or height="));
    }
    Ok(l)
}

/// Strokes laid on the surface: every point moves to the nearest place on it, and long stretches get
/// points in between, so that the paint follows a rounded part instead of cutting through it.
fn snap_strokes(mesh: &PolyMesh, lines: &[Vec<(Vec3, f64)>], diag: f64) -> Vec<Vec<(Vec3, f64)>> {
    let bvh = TriBvh::build(mesh);
    lines.iter().map(|l| dense(l, diag).into_iter().map(|(p, r)| (bvh.closest_point(p).map_or(p, |h| h.point), r)).collect()).collect()
}

/// A stroke with points in between, about a radius apart.
fn dense(line: &[(Vec3, f64)], diag: f64) -> Vec<(Vec3, f64)> {
    let mut out: Vec<(Vec3, f64)> = line.first().copied().into_iter().collect();
    for w in line.windows(2) {
        let ((a, ra), (b, rb)) = (w[0], w[1]);
        let n = ((b - a).len() / ra.fmax(rb).fmax(diag * 0.002)).ceil().clamp(1.0, 256.0) as usize;
        out.extend((1..=n).map(|k| {
            let t = k as f64 / n as f64;
            (a + (b - a) * t, ra + (rb - ra) * t)
        }));
    }
    out
}

/// What a warning says of strokes that miss: of several layers it says it once.
const LOST: &str = " of the stroke's points are so far from the surface that less than half of their paint shows";

/// Do the strokes of a layer miss the surface? A point does where less than half of its paint shows,
/// beside or under the surface, and no other stroke of the layer reaches the surface close by:
/// strokes laid out at several depths, of which one hits, are no mistake. Nor is a stroke that goes
/// on past the end of the part, as a stripe over several panels does.
fn off_the_surface(mesh: &PolyMesh, lines: &[Vec<(Vec3, f64)>], falloff: f64, diag: f64) -> Option<String> {
    let points: Vec<(usize, Vec3, f64)> = lines.iter().enumerate().flat_map(|(k, l)| dense(l, diag).into_iter().map(move |(p, r)| (k, p, r))).filter(|q| q.2 > 0.0).collect();
    let r = points.iter().map(|q| q.2).fold(0.0, f64::fmax);
    let mut reach = Aabb::empty();
    points.iter().for_each(|q| reach.include(q.1));
    // Most strokes lie on a small piece of a large part.
    let near = (0..mesh.faces.len()).filter(|&f| {
        let mut b = Aabb::empty();
        mesh.faces[f].verts.iter().for_each(|&v| b.include(mesh.verts[v]));
        b.overlaps(&reach, r)
    });
    let bvh = TriBvh::build_of(mesh, near);
    let shown = (1.0 - falloff / 2.0) * (1.0 + 1e-9);
    let (mut good, mut lost, mut beyond) = (Vec::new(), Vec::new(), Vec::new());
    for &(k, p, r) in &points {
        match bvh.closest_point(p).map(|h| h.dist).filter(|&d| d <= r) {
            Some(d) if d <= r * shown => good.push((k, p)),
            Some(d) => lost.push((k, p, r, d)),
            None => beyond.push((k, p, r)),
        }
    }
    let short = |v: f64| marmor_core::render::fmt_num((v * 1e5).round() / 1e5);
    // Points far from the surface count when they lie under it, not past the end of the part.
    let under = |p: Vec3, on: Vec3, normal: Vec3| (p - on).dot(normal) < -0.5 * (p - on).len();
    let mut deep = Vec::new();
    let seen = good.len() + lost.len();
    // For how many points each of `deep` stands.
    let mut each = 1.0;
    if seen == 0 {
        let bvh = TriBvh::build(mesh);
        let mut nearest = f64::INFINITY;
        for &(k, p, r) in &beyond {
            let Some(h) = bvh.closest_point(p) else { continue };
            nearest = nearest.fmin(h.dist);
            if under(p, h.point, h.normal) {
                deep.push((k, p, r, h.dist));
            }
        }
        if deep.is_empty() {
            return Some(format!("the stroke does not reach the surface: it passes {} away and its radius is {}", short(nearest), short(r)));
        }
    } else if (lost.len() + beyond.len()) * 2 > seen + beyond.len() {
        // A dozen of them tell enough, and a tree of the whole part takes long for each stroke.
        let some = uneven(&beyond, 12);
        each = beyond.len() as f64 / some.len().max(1) as f64;
        let mut best = vec![(f64::INFINITY, false); some.len()];
        for t in (0..mesh.faces.len()).flat_map(|f| mesh.triangulate_face(f)) {
            let [a, b, c] = t.map(|v| mesh.verts[v]);
            for (&(_, p, _), best) in some.iter().zip(&mut best) {
                let on = closest_pt_on_tri(p, a, b, c);
                if (p - on).len_sq() < best.0 {
                    *best = ((p - on).len_sq(), under(p, on, (b - a).cross(c - a).normalized()));
                }
            }
        }
        deep.extend(some.iter().zip(best).filter(|(_, b)| b.1).map(|(&(k, p, r), b)| (k, p, r, b.0.sqrt())));
    }
    let all = seen as f64 + deep.len() as f64 * each;
    if (lost.len() as f64 + deep.len() as f64 * each) * 2.0 <= all {
        return None;
    }
    let alone = |&&(k, p, r, d): &&(usize, Vec3, f64, f64)| {
        let close = 1.5 * d + r;
        !good.iter().any(|g| g.0 != k && (g.1 - p).len_sq() <= close * close)
    };
    let picked = uneven(&lost, 500);
    let lost_each = lost.len() as f64 / picked.len().max(1) as f64;
    let (lost, deep): (Vec<_>, Vec<_>) = (picked.iter().filter(alone).collect(), deep.iter().filter(alone).collect());
    let off = lost.len() as f64 * lost_each + deep.len() as f64 * each;
    (off * 2.0 > all).then(|| {
        let far = lost.iter().chain(&deep).map(|q| q.3).fold(0.0, f64::fmax);
        format!("{:.0} %{LOST} (radius {}, the farthest {} away)", 100.0 * off / all, short(r), short(far))
    })
}

/// At most `most` of a list, spread over it with an uneven step: an even one can meet the same place
/// of a regular pattern each time.
fn uneven<T: Copy>(list: &[T], most: usize) -> Vec<T> {
    if list.len() <= most {
        return list.to_vec();
    }
    (0..most as u64).map(|k| list[(k * 618_034 % 1_000_000 * list.len() as u64 / 1_000_000) as usize]).collect()
}

/// One warning for all the strokes of the statement that miss the surface: `(where, layer, what)`.
pub(super) fn tell_missed_strokes(p: &mut Parser) {
    let missed = std::mem::take(&mut p.missed_strokes);
    let Some((ctx, ..)) = missed.first() else { return };
    let part = p.stmt_name.as_ref().map_or(String::new(), |n| format!("part '{n}', "));
    let mut lines: Vec<String> = Vec::new();
    for (_, layer, what) in &missed {
        let told = lines.iter().any(|l| l.contains(LOST));
        let line = format!("layer {layer}: {}", if told { what.replace(LOST, "") } else { what.clone() });
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    let more = if lines.len() > 6 { format!("; {} more", lines.len() - 6) } else { String::new() };
    lines.truncate(6);
    p.scene.push_warning(format!("{ctx}: {part}{}{more}; snap=true lays strokes on the surface", lines.join("; ")));
}

/// Points rust runs from, each with a radius: listed points, the separate shells of another part,
/// or the connected groups of faces a selector picks.
fn rust_sources(p: &mut Parser, mesh: &PolyMesh, v: &Val, diag: f64, ctx: &str) -> Result<Vec<(Vec3, f64)>, String> {
    let groups = |m: &PolyMesh, faces: &[usize]| -> Vec<(Vec3, f64)> {
        let mut parent: Vec<usize> = (0..m.verts.len()).collect();
        fn root(parent: &mut [usize], mut i: usize) -> usize {
            while parent[i] != i {
                parent[i] = parent[parent[i]];
                i = parent[i];
            }
            i
        }
        for &f in faces {
            let a = root(&mut parent, m.faces[f].verts[0]);
            for &v in &m.faces[f].verts {
                let b = root(&mut parent, v);
                parent[b] = a;
            }
        }
        let mut boxes: Vec<(usize, Aabb)> = Vec::new();
        for &f in faces {
            let r = root(&mut parent, m.faces[f].verts[0]);
            let i = boxes.iter().position(|b| b.0 == r).unwrap_or_else(|| {
                boxes.push((r, Aabb::empty()));
                boxes.len() - 1
            });
            m.faces[f].verts.iter().for_each(|&v| boxes[i].1.include(m.verts[v]));
        }
        boxes.iter().map(|b| (b.1.center(), (b.1.size().len() * 0.36).fmax(diag * 1e-3))).collect()
    };
    let whole = |m: &PolyMesh| groups(m, &(0..m.faces.len()).collect::<Vec<_>>());
    let out = match v {
        Val::Mesh(m) => whole(m),
        Val::List(items) if matches!(items.first(), Some(Val::Str(_)) | Some(Val::Mesh(_))) => {
            let mut all = Vec::new();
            for it in items {
                all.extend(rust_sources(p, mesh, it, diag, ctx)?);
            }
            all
        }
        Val::List(_) => v.as_vec3_list(ctx)?.into_iter().map(|q| (q, diag * 0.012)).collect(),
        _ => {
            let s = v.as_str(ctx)?;
            if mesh.faces.iter().any(|f| f.has_tag(s)) {
                groups(mesh, &(0..mesh.faces.len()).filter(|&f| mesh.faces[f].has_tag(s)).collect::<Vec<_>>())
            } else if let Ok(m) = p.scene.get_part(s) {
                whole(m)
            } else {
                let sel = FaceSelector::parse_simple(s).map_err(|e| format!("{ctx}: source: no tag or part '{s}', and as a selector: {e}"))?;
                groups(mesh, &sel.select(mesh))
            }
        }
    };
    if out.is_empty() {
        return Err(format!("{ctx}: source= matches nothing on this part"));
    }
    if out.len() > 500 {
        return Err(format!("{ctx}: source= gives {} points; at most 500", out.len()));
    }
    Ok(out)
}

/// Right, up and outward for a surface facing `n`, with up as near +Z as it can be (+Y on a top or bottom).
fn upright(n: Vec3) -> [Vec3; 3] {
    let up = if n.z.abs() > 0.9 { Vec3::Y } else { Vec3::Z };
    let x = up.cross(n).normalized();
    [x, n.cross(x), n]
}

/// Which way the surface nearest `q` faces, averaged where faces meet there.
fn facing_at(mesh: &PolyMesh, q: Vec3) -> Vec3 {
    let mut best = f64::INFINITY;
    let mut n = Vec3::ZERO;
    for fi in 0..mesh.faces.len() {
        let d = mesh.triangulate_face(fi).iter().fold(f64::INFINITY, |d, t| {
            let [a, b, c] = t.map(|i| mesh.verts[i]);
            d.fmin((marmor_core::bvh::closest_pt_on_tri(q, a, b, c) - q).len())
        });
        let slack = 1e-6 * (1.0 + best.fmin(d));
        if d < best - slack {
            (best, n) = (d, mesh.face_normal(fi));
        } else if d <= best + slack {
            n += mesh.face_normal(fi);
        }
    }
    n.normalized()
}

/// A flat frame on the chosen faces: centre, right, up, outward, and half extents along right / up.
fn face_frame(mesh: &PolyMesh, v: Option<&Val>, ctx: &str) -> Result<(Vec3, [Vec3; 3], [f64; 2]), String> {
    let name = v.map_or(Ok("front"), |v| v.as_str(ctx))?;
    let faces: Vec<usize> = if mesh.faces.iter().any(|f| f.has_tag(name)) {
        (0..mesh.faces.len()).filter(|&f| mesh.faces[f].has_tag(name)).collect()
    } else {
        FaceSelector::parse_simple(name).map_err(|e| format!("{ctx}: face: {e}"))?.select(mesh)
    };
    let n = faces.iter().fold(Vec3::ZERO, |s, &f| s + mesh.face_normal(f) * mesh.face_area(f)).normalized();
    if n.len_sq() < 0.5 {
        return Err(format!("{ctx}: face=\"{name}\" matches no faces with one direction; pick a flat side such as \"front\", \"top\" or \"tag:panel\", or leave face= out and give position=(x, y, z) on the surface"));
    }
    let [x, y, n] = upright(n);
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for &v in faces.iter().flat_map(|&f| &mesh.faces[f].verts) {
        for (k, a) in [x, y, n].into_iter().enumerate() {
            let d = mesh.verts[v].dot(a);
            lo[k] = lo[k].fmin(d);
            hi[k] = hi[k].fmax(d);
        }
    }
    let c = x * ((lo[0] + hi[0]) * 0.5) + y * ((lo[1] + hi[1]) * 0.5) + n * hi[2];
    Ok((c, [x, y, n], [(hi[0] - lo[0]) * 0.5, (hi[1] - lo[1]) * 0.5]))
}

#[expect(clippy::too_many_arguments, reason = "the op's context")]
fn decal_layer(p: &mut Parser, mesh: &PolyMesh, op: &str, pos: &[Val], kw: &Kw, tag: Tag, diag: f64, ctx: &str) -> Result<Layer, String> {
    // A point in space without a face: lie on the surface nearest it, so round parts work too.
    // With a face as well, the face gives the direction, unless the surface at the point faces elsewhere:
    // a cut can leave inner walls tagged "front".
    let spot = match kw.get("position") {
        Some(v @ Val::List(l)) if l.len() == 3 => {
            let q = v.as_vec3(ctx)?;
            let follow = !kw.contains_key("face") || face_frame(mesh, kw.get("face"), ctx)?.1[2].dot(facing_at(mesh, q)) <= 0.3;
            follow.then_some(q)
        }
        _ => None,
    };
    let (home, axes, half) = match spot {
        Some(q) => {
            let n = facing_at(mesh, q);
            if n.len_sq() < 0.5 {
                return Err(format!("{ctx}: no surface to lie on near position="));
            }
            (q, upright(n), [diag * 0.25; 2])
        }
        None => face_frame(mesh, kw.get("face"), ctx)?,
    };
    let (mut center, [mut x, mut y, n]) = (home, axes);
    let pair = |v: &Val| -> Result<[f64; 2], String> {
        match v {
            Val::List(l) if l.len() == 2 => Ok([l[0].as_num(ctx)?, l[1].as_num(ctx)?]),
            _ => Err(format!("{ctx}: size is a number or (width, height)")),
        }
    };
    let (image, size): (Arc<Texture>, [f64; 2]) = if op == "decal" {
        let name = pos.first().or_else(|| kw.get("name")).or_else(|| kw.get("image")).ok_or_else(|| format!("{ctx}: which decal? One of {}, or an image file", marmor_core::decal::DECAL_NAMES.join(", ")))?.as_str(ctx)?;
        let file = name.contains('.') || kw.contains_key("image");
        let loaded = if file { Some(p.scene.load_texture(name).map_err(|e| format!("{ctx}: {e}"))?) } else { None };
        // Natural proportions: the image's own, or the sign's.
        let aspect = match &loaded {
            Some(t) => t.size().map_or(1.0, |(w, h)| w as f64 / h as f64),
            None => match name.trim() {
                "hazard_stripes" | "hazard" | "chevrons" => 6.0,
                "arrow" | "barcode" => 2.0,
                "vent" => 1.4,
                _ => 1.0,
            },
        };
        let size = match kw.get("size") {
            Some(Val::Num(h)) => [h * aspect, *h],
            Some(v) => pair(v)?,
            None => {
                let k = (half[0] * 2.0 / aspect).fmin(half[1] * 2.0) * 0.5;
                [k * aspect, k]
            }
        };
        if !(size[0] > 0.0 && size[1] > 0.0 && size[0].is_finite() && size[1].is_finite() && size[0] / size[1] < 200.0 && size[1] / size[0] < 200.0) {
            return Err(format!("{ctx}: size must be two positive lengths"));
        }
        let t = match loaded {
            Some(t) => t,
            None => Arc::new(marmor_core::decal::builtin(name, size, srgb8(kw, "color", ctx)?, srgb8(kw, "color2", ctx)?, tag.seed).map_err(|e| format!("{ctx}: {e}"))?),
        };
        (t, size)
    } else {
        let s = pos.first().or_else(|| kw.get("text")).ok_or_else(|| format!("{ctx}: missing the text"))?;
        let s = match s {
            Val::Num(v) => format!("{v}"),
            v => v.as_str(ctx)?.to_string(),
        };
        let ink = srgb8(kw, "color", ctx)?.unwrap_or([28, 28, 28]);
        let file;
        let font = match text(kw, "font", ctx)?.unwrap_or("stencil") {
            "stencil" => Err(true),
            "plain" | "block" => Err(false),
            f => {
                file = marmor_core::font::read_font_bytes(p.scene, f).map_err(|e| format!("{ctx}: font: {e}"))?;
                Ok(file.as_slice())
            }
        };
        let t = marmor_core::decal::text(&s, font, ink).map_err(|e| format!("{ctx}: {e}"))?;
        let lines = s.replace("\\n", "\n").split('\n').count() as f64;
        let h = match kw.get("size") {
            Some(Val::Num(h)) => *h * lines * 1.2,
            Some(v) => {
                let [w, h] = pair(v)?;
                h.fmin(w / t.aspect)
            }
            None if op == "serial" => (half[1] * 0.12).fmin(half[0] * 0.9 / t.aspect) * lines,
            None => (half[1] * 0.35 * lines).fmin(half[0] * 1.4 / t.aspect),
        };
        if !(h.is_finite() && h > 0.0) {
            return Err(format!("{ctx}: size must be a positive letter height"));
        }
        let size = [h * t.aspect, h];
        if op == "serial" && !kw.contains_key("position") {
            center = center + x * (half[0] * 0.86 - size[0] * 0.5) - y * (half[1] * 0.84 - size[1] * 0.5);
        }
        (Arc::new(t.texture), size)
    };
    match kw.get("position") {
        None => {}
        Some(Val::List(v)) if v.len() == 2 => center = center + x * v[0].as_num(ctx)? + y * v[1].as_num(ctx)?,
        Some(v) => center = v.as_vec3(ctx).map_err(|_| format!("{ctx}: position is (right, up) from the middle of the face, or a point (x, y, z)"))?,
    }
    let (s, c) = kw.get("rotation").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0).to_radians().fsin_cos();
    (x, y) = (x * c + y * s, y * c - x * s);
    // Lettering that runs off its face loses characters; a sign wrapping over an edge may be meant.
    if op != "decal" && spot.is_none() {
        let past = |a: Vec3, half: f64| (x.dot(a) * size[0]).abs() * 0.5 + (y.dot(a) * size[1]).abs() / 2.4 + (center - home).dot(a).abs() > half * 1.02;
        if past(axes[0], half[0]) || past(axes[1], half[1]) {
            p.scene.push_warning(format!(
                "{ctx}: the text ({} x {}) runs off its face ({} x {}) and is cut there; use a smaller size= or another position=",
                marmor_core::render::fmt_num(size[0]),
                marmor_core::render::fmt_num(size[1]),
                marmor_core::render::fmt_num(half[0] * 2.0),
                marmor_core::render::fmt_num(half[1] * 2.0)
            ));
        }
    }
    let depth = length(kw, "depth", (size[0].fmax(size[1]) * 0.5).fmax(diag * 0.02), ctx)?;
    let part = |k: &str, d: Option<f32>| -> Result<Option<f32>, String> { if kw.contains_key(k) { num(kw, k, 0.0, 0.0, 1.0, ctx).map(|v| Some(v as f32)) } else { Ok(d) } };
    // A mark that covers nothing is a mistake in face=, position= or size=.
    let reach = (size[0] * size[0] + size[1] * size[1]).sqrt() * 0.5 + depth;
    if !mesh.faces.iter().enumerate().any(|(i, f)| mesh.face_normal(i).dot(n) > 0.3 && {
        let mut b = Aabb::empty();
        f.verts.iter().for_each(|&v| b.include(mesh.verts[v]));
        (center - center.max(b.min).min(b.max)).len() <= reach
    }) {
        p.scene.push_warning(format!("{ctx}: the decal does not touch the part; check face=, position= and size="));
    }
    let d = Decal { image, center, x, y, n, size, depth, wear: num(kw, "wear", 0.0, 0.0, 1.0, ctx)?, seed: tag.seed ^ 0xdeca };
    Ok(Layer {
        name: "decal".into(),
        space: tag.space,
        masks: vec![Mask::Decal(d)],
        opacity: num(kw, "opacity", 1.0, 0.0, 1.0, ctx)? as f32,
        metallic: part("metallic", Some(0.0))?,
        roughness: part("roughness", Some(0.5))?,
        emissive: color(kw, "emissive", ctx)?,
        height: kw.get("height").map(|v| v.as_num(ctx)).transpose()?.unwrap_or(0.0),
        ..Layer::default()
    })
}

// ---------------------------------------------------------------------------------------------
// Baking
// ---------------------------------------------------------------------------------------------

fn whole(kw: &Kw, key: &str, d: usize, lo: usize, hi: usize, ctx: &str) -> Result<usize, String> {
    let Some(v) = kw.get(key) else { return Ok(d) };
    let v = v.as_num(ctx)?;
    if v.fract() != 0.0 || !(lo as f64..=hi as f64).contains(&v) {
        return Err(format!("{ctx}: {key} must be a whole number from {lo} to {hi} (got {v})"));
    }
    Ok(v as usize)
}

pub(super) fn bake_options(p: &Parser, kw: &Kw, size_key: &str, size: usize, name: &str, ctx: &str) -> Result<BakeOptions, String> {
    // Shared servers and WASM: 2048 px keeps one request's memory and time bounded.
    let max = if p.scene.allow_fs_import { bake::MAX_SIDE } else { 2048 };
    let mut o = BakeOptions {
        name: text(kw, "name", ctx)?.unwrap_or(name).to_string(),
        resolution: whole(kw, size_key, size, bake::MIN_SIDE, max, ctx)?,
        samples: whole(kw, "samples", 4, 1, 16, ctx)?,
        rays: whole(kw, "ao_rays", 24, 0, 512, ctx)? as u32,
        ..BakeOptions::default()
    };
    // Any count is accepted; the grid takes the next square.
    o.samples = [1, 4, 9, 16].into_iter().find(|s| *s >= o.samples).unwrap_or(16);
    if p.scene.draft {
        // Too many islands for a trial texture: rather a larger one than an error.
        (o.grow, o.resolution, o.samples, o.rays) = (o.resolution, o.resolution.min(bake::DRAFT_SIDE), 1, o.rays.min(8));
    }
    if kw.contains_key("padding") {
        let asked = whole(kw, "padding", 4, 0, 256, ctx)?;
        o.padding = Some(if p.scene.draft { (asked * o.resolution).div_ceil(o.grow) } else { asked });
    }
    if kw.contains_key("ao_distance") {
        o.ao_distance = Some(length(kw, "ao_distance", 1.0, ctx)?);
    }
    o.ao_pose = names(kw.get("ao_pose"), "ao_pose", ctx).map_err(|_| format!("{ctx}: ao_pose is a pose or a list of them, e.g. \"open:0.5\" or [\"rest\", \"open:0.5\"]"))?;
    if o.ao_pose.len() > 8 {
        return Err(format!("{ctx}: ao_pose takes at most 8 poses (got {})", o.ao_pose.len()));
    }
    o.ao_alone = names(kw.get("ao_alone"), "ao_alone", ctx)?;
    if kw.contains_key("cage") {
        o.cage = Some(length(kw, "cage", 1.0, ctx)?);
    }
    o.uv = match text(kw, "uv", ctx)?.unwrap_or("auto") {
        "auto" => UvMode::Auto,
        "keep" => UvMode::Keep,
        "unwrap" | "new" => UvMode::Unwrap,
        u => return Err(format!("{ctx}: uv '{u}' (use \"auto\", \"keep\" or \"unwrap\")")),
    };
    if kw.contains_key("focus") {
        o.focus = names(kw.get("focus"), "focus", ctx)?;
    }
    if let Some(v) = kw.get("focus_scale") {
        o.focus_scale = v.as_num(ctx)?;
        if o.focus.is_empty() {
            return Err(format!("{ctx}: focus_scale= needs focus=[\"part\", ...]"));
        }
        if !(1.0..=16.0).contains(&o.focus_scale) {
            return Err(format!("{ctx}: focus_scale must be from 1 to 16 (got {})", o.focus_scale));
        }
    }
    if let Some(v) = kw.get("maps") {
        let list = if let Val::List(l) = v { l.as_slice() } else { std::slice::from_ref(v) };
        for m in list {
            let k = MapKind::parse(m.as_str(ctx)?).map_err(|e| format!("{ctx}: {e}"))?;
            if !o.maps.contains(&k) {
                o.maps.push(k);
            }
        }
    }
    Ok(o)
}

/// `groups=[("head", ["head_*"], 2048, 0.4), ...]`: a name, the parts, and if wanted the side of the
/// textures (16 or more) and the share of the triangles (up to 1).
fn groups(p: &Parser, v: Option<&Val>, ctx: &str) -> Result<Vec<Group>, String> {
    let how = || format!("{ctx}: groups is a list of (\"name\", [\"part\", \"start_*\"]), with a texture size and a share of the triangles if wanted: groups=[(\"head\", [\"head_*\"], 2048, 0.4)]");
    let max = if p.scene.allow_fs_import { bake::MAX_SIDE } else { 2048 };
    let list = match v {
        None => return Ok(Vec::new()),
        Some(Val::List(l)) if l.len() <= 32 => l,
        Some(Val::List(l)) => return Err(format!("{ctx}: groups: at most 32 groups (got {})", l.len())),
        Some(_) => return Err(how()),
    };
    list.iter()
        .map(|g| {
            let Val::List(g) = g else { return Err(how()) };
            let [Val::Str(name), parts, numbers @ ..] = g.as_slice() else { return Err(how()) };
            let mut out = Group { name: name.clone(), parts: names(Some(parts), "groups", ctx).map_err(|_| how())?, texture_size: None, share: None };
            if out.parts.is_empty() || numbers.len() > 2 {
                return Err(how());
            }
            for n in numbers {
                let n = n.as_num(ctx).map_err(|_| how())?;
                if n > 0.0 && n <= 1.0 && out.share.is_none() {
                    out.share = Some(n);
                } else if n.fract() == 0.0 && (bake::MIN_SIDE as f64..=max as f64).contains(&n) && out.texture_size.is_none() {
                    out.texture_size = Some(n as usize);
                } else {
                    return Err(format!("{ctx}: groups: '{name}' takes one texture size from {} to {max} and one share of the triangles from 0 to 1 (got {n})", bake::MIN_SIDE));
                }
            }
            Ok(out)
        })
        .collect()
}

fn stand_ins(v: Option<&Val>, ctx: &str) -> Result<Vec<(String, String)>, String> {
    let how = || format!("{ctx}: stand_in is a list of (\"part\", \"calm part\"): stand_in=[(\"slab\", \"slab_plain\")]");
    let Some(v) = v else { return Ok(Vec::new()) };
    let Val::List(l) = v else { return Err(how()) };
    l.iter()
        .map(|s| match s {
            Val::List(s) => match s.as_slice() {
                [Val::Str(part), Val::Str(calm)] if part != calm => Ok((part.clone(), calm.clone())),
                _ => Err(how()),
            },
            _ => Err(how()),
        })
        .collect()
}

fn ao_map_size(p: &Parser, kw: &Kw, key: &str, ctx: &str) -> Result<Option<usize>, String> {
    let max = if p.scene.allow_fs_import { 4096 } else { 2048 };
    let size = kw.contains_key(key).then(|| whole(kw, key, 1024, 64, max, ctx)).transpose()?;
    Ok(if p.scene.draft { Some(size.unwrap_or(bake::DRAFT_SIDE).min(bake::DRAFT_SIDE)) } else { size })
}

fn describe(what: &str, names: &[&str], r: &BakeReport, metres: f64) -> String {
    let mut s = format!(
        "bake: {what} -> {0}x{0} px, {1} islands{2} covering {3:.0} %, {4} px per unit",
        r.resolution,
        r.islands,
        if r.unwrapped { "" } else { " (own UVs kept)" },
        r.coverage * 100.0,
        marmor_core::render::fmt_num((r.density * 10.0).round() / 10.0)
    );
    if r.unwrapped {
        s.push_str(&r.own.note(names));
    }
    if r.misses > 0 {
        s.push_str(&format!(", {:.1} % of texels found no source surface (raise cage=)", r.misses as f64 * 100.0 / (r.misses + r.texels) as f64));
    }
    if !r.glass.is_empty() {
        let sides: Vec<String> = r.glass.iter().map(|g| format!("{0}x{0}", g.0)).collect();
        s.push_str(&format!(", paint on {} see-through face(s) -> {} px with its opacity", r.glass.iter().map(|g| g.1).sum::<usize>(), sides.join(" and ")));
    }
    if r.skipped_faces > 0 {
        s.push_str(&format!(", {} see-through face(s) keep their material", r.skipped_faces));
    }
    s.push_str(&r.height_note(metres));
    s
}

fn bake_part(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &Kw, ctx: &str) -> Result<PolyMesh, String> {
    if let Some(k) = ["parts", "atlas", "focus", "focus_scale", "ao_alone"].iter().find(|k| kw.contains_key(**k)) {
        return Err(format!("{ctx}: {k}= is for bake(...) as a statement on the whole scene"));
    }
    let mut kw = kw.clone();
    if let Some(v) = pos.first() {
        kw.insert("resolution".into(), v.clone());
    }
    let o = bake_options(p, &kw, "resolution", 1024, "baked", ctx)?;
    let from = kw.get("from").map(|v| v.as_mesh(ctx)).transpose()?;
    let source = from.as_ref().map(|m| vec![m]);
    let poses = marmor_core::shape_keys::in_shapes(from.as_ref().unwrap_or(mesh), &o.ao_pose).map_err(|e| format!("{ctx}: ao_pose: {e}"))?;
    let poses: Vec<Vec<&PolyMesh>> = poses.iter().map(|m| m.iter().collect()).collect();
    let lost = bake::hides_paint(mesh) || source.iter().flatten().chain([&mesh]).any(|m| source.is_some() && bake::has_painted_glass(m));
    if lost {
        p.scene.push_warning(hidden_paint(ctx, "this part"));
    }
    let out = match &source {
        Some(s) => bake::bake(&[mesh], Some(s), &[], &poses, &o, &mut p.scene.bake_masks),
        None => bake::bake_painted(&[mesh], &[], &poses, &o, &mut p.scene.bake_masks),
    };
    let out = out.map_err(|e| format!("{ctx}: {e}"))?;
    let metres = p.scene.unit.meters_per_unit();
    p.scene.push_note(describe("part", &["the part"], &out.report, metres));
    out.meshes.into_iter().next().ok_or_else(|| format!("{ctx}: nothing was baked"))
}

fn billboard(p: &mut Parser, mesh: &PolyMesh, pos: &[Val], kw: &Kw, ctx: &str) -> Result<PolyMesh, String> {
    let sides = match pos.first().or_else(|| kw.get("sides")) {
        Some(v) => v.as_num(ctx)?,
        None => 3.0,
    };
    if sides.fract() != 0.0 || !(1.0..=8.0).contains(&sides) {
        return Err(format!("{ctx}: sides must be a whole number between 1 and 8 (got {sides})"));
    }
    let name = text(kw, "name", ctx)?.unwrap_or("billboard").to_string();
    let mut o = bake_options(p, kw, "resolution", 1024, &name, ctx)?;
    if !kw.contains_key("ao_rays") {
        // The plant's own pictures hold their shade already, and leaves on cards would shade like boards.
        o.rays = 0;
    }
    let out = marmor_core::sheet::bake_billboard(&name, mesh, sides as usize, &o, &mut p.scene.bake_masks).map_err(|e| format!("{ctx}: {e}"))?;
    p.scene.push_note(format!("billboard '{name}': {sides} crossed pictures, {0}x{0} px, {1} triangles", o.resolution, sides * 2.0));
    Ok(out)
}

fn mesh_maps(p: &mut Parser, mesh: &PolyMesh, kw: &Kw, ctx: &str) -> Result<PolyMesh, String> {
    let mut o = bake_options(p, kw, "resolution", 1024, "maps", ctx)?;
    let kinds = [("curvature", MapKind::Curvature), ("ao", MapKind::Ao), ("thickness", MapKind::Thickness), ("position", MapKind::Position), ("normal", MapKind::WorldNormal), ("id", MapKind::Id), ("height", MapKind::Height)];
    for (k, m) in kinds {
        if flag(kw, k, false, ctx)? {
            o.maps.push(m);
        }
    }
    let show = text(kw, "show", ctx)?.map(|s| if s == "normal" { Ok(MapKind::WorldNormal) } else { MapKind::parse(s) }).transpose().map_err(|e| format!("{ctx}: show: {e}"))?;
    if let Some(m) = show.filter(|m| !o.maps.contains(m)) {
        o.maps.push(m);
    }
    if o.maps.is_empty() {
        o.maps = vec![MapKind::Curvature, MapKind::Ao];
    }
    let out = bake::bake(&[mesh], None, &[], &[], &o, &mut p.scene.bake_masks).map_err(|e| format!("{ctx}: {e}"))?;
    let metres = p.scene.unit.meters_per_unit();
    p.scene.push_note(describe("mesh maps", &["the part"], &out.report, metres));
    let mut m = out.meshes.into_iter().next().ok_or_else(|| format!("{ctx}: nothing was baked"))?;
    if let Some(kind) = show {
        // Show the map itself: the part wears it, unlit by gloss or relief.
        let mat = m.materials.iter_mut().find(|x| x.name == o.name).and_then(|x| x.maps.as_mut().map(|maps| (&mut x.metallic, maps)));
        if let Some((metallic, maps)) = mat {
            *metallic = 0.0;
            let mut only = (**maps).clone();
            let image = only.extra.iter().find(|e| e.0 == kind.name()).map(|e| Arc::clone(&e.1));
            if image.is_some() {
                only.base_color = image;
                (only.metallic_roughness, only.occlusion, only.normal, only.emissive) = (None, None, None, None);
                *maps = Arc::new(only);
            }
        }
    }
    Ok(m)
}

pub(super) fn part_list(kw: &Kw, first: Option<&Val>, ctx: &str) -> Result<Vec<String>, String> {
    names(kw.get("parts").or(first), "parts", ctx)
}

pub(super) fn names(v: Option<&Val>, key: &str, ctx: &str) -> Result<Vec<String>, String> {
    let list = match v {
        None => return Ok(Vec::new()),
        Some(Val::List(l)) => l.as_slice(),
        Some(v) => std::slice::from_ref(v),
    };
    list.iter().map(|v| v.as_str(ctx).map(str::to_string)).collect::<Result<_, _>>().map_err(|_| format!("{ctx}: {key} is a list of part names, e.g. [\"body\", \"lid\"]"))
}

/// `bake(...)` and `game_ready(...)` as statements on the scene. `None` when the call is not ours
/// (`bake(part, ...)` is the pipe op).
pub(super) fn call(p: &mut Parser, name: &str, pos: &[Val], kw: &Kw, ctx: &str) -> Option<Result<Val, String>> {
    if !CALLS.contains(&name) || matches!(pos.first(), Some(Val::Mesh(_))) {
        return None;
    }
    let res = (|| match name {
        "bake" => {
            check_allowed_kwargs(kw, BAKE_KEYS, ctx)?;
            check_positional_count(pos.len(), Some(1), Some(BAKE_KEYS), ctx)?;
            if kw.contains_key("from") {
                return Err(format!("{ctx}: from= works on one part: low = low | bake(from=high)"));
            }
            let (list, mut kw) = (part_list(kw, pos.first().filter(|v| !matches!(v, Val::Num(_))), ctx)?, kw.clone());
            if let Some(v @ Val::Num(_)) = pos.first() {
                kw.insert("resolution".into(), v.clone());
            }
            let names = if list.is_empty() { p.scene.part_names() } else { list.clone() };
            let atlas = flag(&kw, "atlas", true, ctx)?;
            warn_painted_sheets(p, &names, ctx);
            warn_hidden_paint(p, &names, ctx);
            if !atlas && kw.contains_key("focus") {
                return Err(format!("{ctx}: focus= shares one texture between parts; with atlas=false every part has its own"));
            }
            if atlas {
                let o = bake_options(p, &kw, "resolution", 2048, "atlas", ctx)?;
                let r = p.scene.bake(&list, &o).map_err(|e| format!("{ctx}: {e}"))?;
                let metres = p.scene.unit.meters_per_unit();
                p.scene.push_note(describe(&format!("{} part(s)", names.len()), &names.iter().map(String::as_str).collect::<Vec<_>>(), &r, metres));
            } else {
                for n in &names {
                    let mut o = bake_options(p, &kw, "resolution", 1024, n, ctx)?;
                    if kw.contains_key("name") {
                        o.name = format!("{}_{n}", o.name);
                    }
                    let r = p.scene.bake(std::slice::from_ref(n), &o).map_err(|e| format!("{ctx}: part '{n}': {e}"))?;
                    let metres = p.scene.unit.meters_per_unit();
                    p.scene.push_note(describe(&format!("part '{n}'"), &[n], &r, metres));
                }
            }
            sync_vars(p, &names);
            Ok(Val::Num(names.len() as f64))
        }
        _ => {
            check_allowed_kwargs(kw, GAME_KEYS, ctx)?;
            check_positional_count(pos.len(), Some(1), Some(GAME_KEYS), ctx)?;
            let mut kw = kw.clone();
            if let Some(v) = pos.first() {
                kw.insert("target_tris".into(), v.clone());
            }
            let engine = text(&kw, "engine", ctx)?.map_or(Ok(Engine::Any), Engine::parse).map_err(|e| format!("{ctx}: {e}"))?;
            let lods = match kw.get("lods") {
                None => engine.usual_lods(),
                Some(Val::List(l)) => l.iter().map(|v| v.as_num(ctx)).collect::<Result<_, _>>()?,
                Some(v) => vec![v.as_num(ctx)?],
            };
            if text(&kw, "uv", ctx)? == Some("keep") {
                return Err(format!("{ctx}: uv is \"auto\" (parts that bring a UV layout keep it) or \"unwrap\" (new UVs for all)"));
            }
            let o = GameOptions {
                name: text(&kw, "name", ctx)?.unwrap_or("asset").to_string(),
                engine,
                target_tris: whole(&kw, "target_tris", 8000, 50, 2_000_000, ctx)?,
                lods,
                collision: text(&kw, "collision", ctx)?.map_or(Ok(engine.usual_collision()), Collision::parse).map_err(|e| format!("{ctx}: {e}"))?,
                collision_tris: kw.contains_key("collision_tris").then(|| whole(&kw, "collision_tris", 300, 4, 100_000, ctx)).transpose()?,
                remove_hidden: flag(&kw, "remove_hidden", false, ctx)?,
                keep_source: flag(&kw, "keep_source", false, ctx)?,
                join_fixed: flag(&kw, "join_fixed", false, ctx)?,
                bake: bake_options(p, &kw, "texture_size", 2048, "asset", ctx)?,
                ao_map: flag(&kw, "ao_map", true, ctx)?,
                ao_map_size: ao_map_size(p, &kw, "ao_map_size", ctx)?,
                ao_strength: num(&kw, "ao_strength", 1.0, 0.0, 1.0, ctx)? as f32,
                focus_tris: match (num(&kw, "focus_tris", 1.0, 1.0, 16.0, ctx)?, kw.contains_key("focus")) {
                    (t, false) if t > 1.0 => return Err(format!("{ctx}: focus_tris= needs focus=[\"part\", ...]")),
                    (t, _) => t,
                },
                near_only: names(kw.get("near_only"), "near_only", ctx)?,
                near_levels: match (whole(&kw, "near_levels", 1, 1, 8, ctx)?, kw.contains_key("near_only")) {
                    (_, false) if kw.contains_key("near_levels") => return Err(format!("{ctx}: near_levels= needs near_only=[\"part\", ...]")),
                    (n, _) => n,
                },
                groups: groups(p, kw.get("groups"), ctx)?,
                stand_ins: stand_ins(kw.get("stand_in"), ctx)?,
            };
            let list = part_list(&kw, None, ctx)?;
            let old = p.scene.part_names();
            warn_painted_sheets(p, if list.is_empty() { &old } else { &list }, ctx);
            warn_hidden_paint(p, if list.is_empty() { &old } else { &list }, ctx);
            let (made, report) = game_ready::game_ready(p.scene, &list, &o).map_err(|e| format!("{ctx}: {e}"))?;
            p.scene.push_note(report);
            for n in old.iter().filter(|n| p.scene.get_part(n).is_err()) {
                p.vars.remove(n);
            }
            sync_vars(p, &made);
            Ok(Val::Num(made.len() as f64))
        }
    })();
    Some(res.map_err(|e| with_usage(name, e)))
}

/// Paint over a shared sheet cannot stay on the sheet: those faces go into the bake, where they
/// lose its sharpness. Say so.
fn warn_painted_sheets(p: &mut Parser, names: &[String], ctx: &str) {
    let over = |m: &marmor_core::Material| m.paint.is_some() && m.maps.as_ref().is_some_and(|x| x.shared && x.has_textures());
    let hit: Vec<&str> = names.iter().filter(|n| p.scene.get_part(n).is_ok_and(|m| m.faces.iter().any(|f| m.materials.get(f.mat_id as usize).is_some_and(over)))).map(String::as_str).collect();
    if !hit.is_empty() {
        let list = if hit.len() > 5 { format!("{} and {} more", hit[..5].join(", "), hit.len() - 5) } else { hit.join(", ") };
        p.scene.push_warning(format!("{ctx}: {list} wear(s) a shared sheet with paint over it, so those faces are baked and lose the sheet's sharpness; paint the sheet's own part before tile_sheet()/trim_sheet(), or put the dirt or sign on a thin part of its own"));
    }
}

fn hidden_paint(ctx: &str, whose: &str) -> String {
    format!("{ctx}: the paint on {whose} is not shown where the part wears a cut-out picture or a see-through one that several faces share, nor on glass with from=; paint the picture itself, or bake without from=")
}

/// Cards share one picture, so paint on some of them has no place in it. Say so.
fn warn_hidden_paint(p: &mut Parser, names: &[String], ctx: &str) {
    let hit: Vec<&str> = names.iter().filter(|n| p.scene.get_part(n).is_ok_and(|m| bake::hides_paint(m))).map(String::as_str).collect();
    if !hit.is_empty() {
        let list = if hit.len() > 5 { format!("{} and {} more", hit[..5].join(", "), hit.len() - 5) } else { hit.join(", ") };
        p.scene.push_warning(hidden_paint(ctx, &list));
    }
}

/// Later statements see the scene's new meshes under the parts' names.
fn sync_vars(p: &mut Parser, names: &[String]) {
    for n in names {
        if let Ok(m) = p.scene.get_part(n) {
            let m = PolyMesh::clone(m);
            p.vars.insert(n.clone(), Val::Mesh(m));
        }
    }
}

/// At the end of a script: paint that no `bake` turned into textures is not in any output.
pub(super) fn note_unbaked(p: &mut Parser) {
    let names: Vec<String> = p.scene.part_names().into_iter().filter(|n| p.scene.get_part(n).is_ok_and(|m| paint::is_painted(m))).collect();
    if !names.is_empty() {
        let list = if names.len() > 5 { format!("{} and {} more", names[..5].join(", "), names.len() - 5) } else { names.join(", ") };
        p.scene.push_note(format!("paint on {list} is not baked yet: previews and exports show plain colours until bake() or game_ready()"));
    }
    if p.scene.draft && p.scene.query_notes.iter().any(|n| n.starts_with("bake") || n.starts_with("game_ready")) {
        p.scene.push_note(format!("draft: textures are at most {} px with quick shadows; build without it for the files you deliver", bake::DRAFT_SIDE));
    }
}
