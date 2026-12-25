//! Smart-material presets and the weathering effects they are built from. A preset is a plain
//! base material plus ordinary [`Layer`]s, so everything it makes can be added to, replaced or
//! reordered by later paint operations.

use crate::export::srgb_to_linear;
use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::Material;
use crate::paint::{Layer, Mapping, Mask, NoiseKind, PatternKind};

/// Preset names, in the order they are documented.
pub const PRESET_NAMES: [&str; 24] = [
    "painted_steel", "brushed_aluminium", "rusted_iron", "galvanized_steel", "oxidized_copper", "blackened_steel", "worn_brass", "chrome",
    "granite", "sandstone", "copper_ore", "weathered_wood", "concrete", "mossy_rock", "cracked_stone", "brick", "rubber", "hard_plastic",
    "soft_plastic", "leather", "glass", "fabric", "ceramic", "carbon_fiber",
];

/// What a chip in the paint shows: `(linear colour, metallic, roughness)`.
pub fn reveal(name: &str) -> Result<([f32; 3], f32, f32), String> {
    Ok(match name.trim().to_ascii_lowercase().as_str() {
        "steel" => ([0.50, 0.51, 0.52], 1.0, 0.34),
        "iron" => ([0.33, 0.31, 0.29], 1.0, 0.5),
        "aluminium" | "aluminum" => ([0.80, 0.81, 0.82], 1.0, 0.3),
        "brass" => ([0.80, 0.58, 0.25], 1.0, 0.25),
        "copper" => ([0.86, 0.47, 0.33], 1.0, 0.3),
        "primer" => ([0.24, 0.075, 0.045], 0.0, 0.8),
        "grey_primer" | "gray_primer" => ([0.22, 0.23, 0.24], 0.0, 0.8),
        "wood" => ([0.45, 0.28, 0.14], 0.0, 0.75),
        "plastic" => ([0.55, 0.55, 0.54], 0.0, 0.6),
        "rust" => (RUST, 0.0, 0.92),
        o => return Err(format!("unknown reveal '{o}' (use steel, iron, aluminium, brass, copper, primer, grey_primer, wood, plastic, rust, or a colour)")),
    })
}

const RUST: [f32; 3] = [0.165, 0.052, 0.016];
const RUST_DARK: [f32; 3] = [0.055, 0.021, 0.011];
const RUST_LIGHT: [f32; 3] = [0.36, 0.125, 0.028];
const DIRT: [f32; 3] = [0.060, 0.043, 0.030];
const DUST: [f32; 3] = [0.38, 0.33, 0.26];

/// Where an effect's layers go.
#[derive(Clone, Copy)]
pub struct Tag {
    pub space: u8,
    pub seed: u64,
    pub preset: bool,
}

impl Tag {
    fn layer(self, name: &str, masks: Vec<Mask>) -> Layer {
        Layer { name: name.into(), space: self.space, masks, weathering: true, preset: self.preset, ..Layer::default() }
    }
}

fn fbm(scale: f64, octaves: u8, lo: f64, hi: f64, seed: u64) -> Mask {
    stretched(scale, [1.0; 3], octaves, lo, hi, seed)
}

fn stretched(scale: f64, stretch: [f64; 3], octaves: u8, lo: f64, hi: f64, seed: u64) -> Mask {
    Mask::Noise { kind: NoiseKind::Fbm, scale, stretch, grain: None, octaves, lo, hi, world: false, seed }
}

fn noise(kind: NoiseKind, scale: f64, lo: f64, hi: f64, seed: u64) -> Mask {
    Mask::Noise { kind, scale, stretch: [1.0; 3], grain: None, octaves: 1, lo, hi, world: false, seed }
}

/// Paint worn off outward edges: a primer ring (when given) and the bare material inside it.
pub fn edge_wear(t: Tag, width: f64, amount: f64, irregularity: f64, bare: ([f32; 3], f32, f32), primer: bool, depth: f64) -> Vec<Layer> {
    let mask = |w: f64, a: f64| Mask::EdgeWear { width: w, amount: a, irregularity, seed: t.seed };
    let mut out = Vec::new();
    if amount <= 0.0 {
        return out;
    }
    if primer {
        let (c, m, r) = ([0.24, 0.075, 0.045], 0.0, 0.8);
        out.push(Layer { color: Some(c), metallic: Some(m), roughness: Some(r), height: -depth * 0.5, ..t.layer("wear", vec![mask(width, amount)]) });
    }
    let (w, a) = if primer { (width * 0.93, (amount - 0.10).fmax(0.0)) } else { (width, amount) };
    out.push(Layer { color: Some(bare.0), metallic: Some(bare.1), roughness: Some(bare.2), height: -depth * if primer { 0.5 } else { 1.0 }, ..t.layer("wear", vec![mask(w, a)]) });
    out
}

/// Grime in inward corners and occluded areas, and near the bottom.
pub fn dirt(t: Tag, radius: f64, amount: f64, cavities: f64, bottom: f64, color: Option<[f32; 3]>) -> Vec<Layer> {
    if amount <= 0.0 {
        return Vec::new();
    }
    let m = Mask::Dirt { radius, amount, cavities, bottom, seed: t.seed ^ 0xd1 };
    vec![Layer { color: Some(color.unwrap_or(DIRT)), metallic: Some(0.0), roughness: Some(0.93), ..t.layer("dirt", vec![m]) }]
}

pub fn dust(t: Tag, scale: f64, amount: f64, up: Vec3, color: Option<[f32; 3]>) -> Vec<Layer> {
    if amount <= 0.0 {
        return Vec::new();
    }
    let m = Mask::Dust { up, amount, scale, seed: t.seed ^ 0xd5 };
    vec![Layer { color: Some(color.unwrap_or(DUST)), metallic: Some(0.0), roughness: Some(0.97), ..t.layer("dust", vec![m]) }]
}

/// Rust breaking out in patches, denser with `amount`, in three tones with a rough raised surface.
pub fn rust(t: Tag, scale: f64, amount: f64, height: f64) -> Vec<Layer> {
    if amount <= 0.0 {
        return Vec::new();
    }
    let s = t.seed ^ 0x4e57;
    // The noise is centred on 0.5 and rarely leaves 0.1..0.9.
    let cut = 0.93 - 0.86 * amount.clamp(0.0, 1.0);
    let area = fbm(scale, 6, cut - 0.03, cut + 0.05, s);
    let halo = fbm(scale, 6, cut - 0.14, cut + 0.03, s);
    vec![
        Layer { color: Some(RUST_LIGHT), opacity: 0.5, roughness: Some(0.85), ..t.layer("rust", vec![halo]) },
        Layer { color: Some(RUST), metallic: Some(0.0), roughness: Some(0.92), height, ..t.layer("rust", vec![area.clone()]) },
        Layer { color: Some(RUST_DARK), roughness: Some(0.97), height: height * 0.6, ..t.layer("rust", vec![area.clone(), fbm(scale * 0.22, 5, 0.45, 0.7, s ^ 3)]) },
        Layer { color: Some(RUST_LIGHT), opacity: 0.7, ..t.layer("rust", vec![area, fbm(scale * 0.10, 4, 0.55, 0.8, s ^ 4)]) },
    ]
}

/// Rust around points, running down from them.
pub fn rust_streaks(t: Tag, sources: Vec<(Vec3, f64)>, dir: Vec3, length: f64, amount: f64) -> Vec<Layer> {
    if amount <= 0.0 || sources.is_empty() {
        return Vec::new();
    }
    let core: Vec<(Vec3, f64)> = sources.iter().map(|(p, r)| (*p, r * 0.75)).collect();
    let s = t.seed ^ 0x57ea;
    vec![
        Layer { color: Some(RUST_LIGHT), roughness: Some(0.85), opacity: 0.8, ..t.layer("rust_streaks", vec![Mask::Streaks { sources, dir, length, amount, seed: s }]) },
        Layer { color: Some(RUST), metallic: Some(0.0), roughness: Some(0.92), ..t.layer("rust_streaks", vec![Mask::Streaks { sources: core, dir, length: length * 0.6, amount, seed: s ^ 1 }]) },
    ]
}

/// Fine scratches; `bare` is what they show.
pub fn scratches(t: Tag, density: f64, length: f64, width: f64, depth: f64, bare: ([f32; 3], f32, f32)) -> Vec<Layer> {
    if density <= 0.0 {
        return Vec::new();
    }
    let m = Mask::Scratches { density, length, width, seed: t.seed ^ 0x5c };
    vec![Layer { color: Some(bare.0), metallic: Some(bare.1), roughness: Some(bare.2), height: -depth, opacity: 0.85, ..t.layer("scratches", vec![m]) }]
}

/// Strengths of a preset's weathering, 0..1; `None` keeps the preset's own.
#[derive(Clone, Copy, Default)]
pub struct Weather {
    pub wear: Option<f64>,
    pub rust: Option<f64>,
    pub dirt: Option<f64>,
    pub scratches: Option<f64>,
    pub dust: Option<f64>,
}

/// A preset's base material and layers. `scale`: the size the features are proportioned to
/// (normally the part's diagonal), in model units. `color`: linear RGB of the main colour.
pub fn preset(name: &str, color: Option<[f32; 3]>, w: Weather, scale: f64, t: Tag) -> Result<(Material, Vec<Layer>), String> {
    let key = name.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    let key = match key.as_str() {
        "industrial_painted_steel" | "painted_metal" => "painted_steel",
        "brushed_aluminum" | "aluminium" | "aluminum" => "brushed_aluminium",
        "rusted_steel" | "rusty_iron" => "rusted_iron",
        "patina_copper" => "oxidized_copper",
        "brass" => "worn_brass",
        "wood" => "weathered_wood",
        "plastic" => "hard_plastic",
        "carbon_fibre" => "carbon_fiber",
        k => k,
    };
    let (l, s) = (scale, t.seed);
    let hex = |h: u32| -> [f32; 3] { [(h >> 16) & 255, (h >> 8) & 255, h & 255].map(|c| srgb_to_linear(c as f32 / 255.0)) };
    let shade = |c: [f32; 3], k: f32| c.map(|v| (v * k).clamp(0.0, 1.0));
    let paint = |masks: Vec<Mask>, c: [f32; 3], opacity: f32| Layer {
        name: "base".into(),
        space: t.space,
        masks,
        color: Some(c),
        opacity,
        preset: true,
        ..Layer::default()
    };
    // Roughness that varies a little keeps a surface from looking like plastic.
    let uneven = |scale: f64, r: f32, k: u64| Layer { color: None, roughness: Some(r), ..paint(vec![fbm(scale, 4, 0.35, 0.75, s ^ k)], [0.0; 3], 0.7) };
    let bump = |masks: Vec<Mask>, h: f64| Layer { color: None, height: h, ..paint(masks, [0.0; 3], 1.0) };
    let base = |c: [f32; 3], metallic: f32, roughness: f32| {
        let c = c.map(crate::export::linear_to_srgb);
        Material { name: key.to_string(), color: [c[0], c[1], c[2], 1.0], metallic, roughness, ..Material::default() }
    };
    let steel = reveal("steel")?;
    let wear_width = l * 0.011;
    // (wear, rust, dirt, scratches, dust) defaults, then what wear uncovers and its paint depth.
    let (mat, mut layers, d, bare, primer) = match key {
        "painted_steel" => {
            let c = color.unwrap_or(hex(0x5F7F8C));
            let ls = vec![
                paint(vec![fbm(l * 0.22, 4, 0.3, 0.8, s ^ 1)], shade(c, 0.86), 0.7),
                paint(vec![fbm(l * 0.05, 4, 0.5, 0.9, s ^ 2)], shade(c, 1.12), 0.35),
                uneven(l * 0.09, 0.62, 3),
                // Orange peel of sprayed enamel.
                bump(vec![fbm(l * 0.006, 2, 0.2, 0.8, s ^ 4)], l * 0.00005),
            ];
            (base(c, 0.0, 0.44), ls, [0.35, 0.10, 0.25, 0.15, 0.12], steel, true)
        }
        "brushed_aluminium" => {
            let c = color.unwrap_or([0.78, 0.79, 0.80]);
            let ls = vec![
                Layer { roughness: Some(0.48), ..paint(vec![stretched(l * 0.0035, [28.0, 1.0, 1.0], 3, 0.25, 0.8, s ^ 1)], shade(c, 0.78), 0.65) },
                bump(vec![stretched(l * 0.0028, [40.0, 1.0, 1.0], 2, 0.3, 0.75, s ^ 2)], l * 0.00004),
                uneven(l * 0.15, 0.36, 3),
            ];
            (base(c, 1.0, 0.28), ls, [0.15, 0.0, 0.12, 0.25, 0.05], ([0.88, 0.89, 0.90], 1.0, 0.2), false)
        }
        "rusted_iron" => {
            let c = color.unwrap_or([0.16, 0.145, 0.135]);
            let ls = vec![paint(vec![fbm(l * 0.06, 5, 0.35, 0.8, s ^ 1)], shade(c, 0.55), 0.8), uneven(l * 0.03, 0.8, 2), bump(vec![fbm(l * 0.012, 4, 0.3, 0.8, s ^ 3)], l * 0.0004)];
            (base(c, 1.0, 0.6), ls, [0.25, 0.72, 0.30, 0.0, 0.10], reveal("iron")?, false)
        }
        "galvanized_steel" => {
            let c = color.unwrap_or([0.52, 0.55, 0.57]);
            let ls = vec![
                // Zinc spangle: flat crystals of slightly different brightness and gloss.
                Layer { roughness: Some(0.52), ..paint(vec![noise(NoiseKind::Cells, l * 0.03, 0.15, 0.95, s ^ 1)], shade(c, 0.66), 0.75) },
                Layer { roughness: Some(0.3), ..paint(vec![noise(NoiseKind::Cells, l * 0.018, 0.55, 1.0, s ^ 2)], shade(c, 1.25), 0.5) },
                uneven(l * 0.2, 0.55, 3),
            ];
            (base(c, 1.0, 0.4), ls, [0.15, 0.05, 0.20, 0.12, 0.12], steel, false)
        }
        "oxidized_copper" => {
            let c = color.unwrap_or([0.52, 0.20, 0.11]);
            let green = hex(0x5FA892);
            let ls = vec![
                paint(vec![fbm(l * 0.1, 4, 0.3, 0.8, s ^ 1)], shade(c, 0.4), 0.8),
                Layer { metallic: Some(0.0), roughness: Some(0.88), height: l * 0.0003, ..paint(vec![fbm(l * 0.14, 6, 0.40, 0.56, s ^ 2)], green, 0.95) },
                Layer { metallic: Some(0.0), ..paint(vec![fbm(l * 0.14, 6, 0.44, 0.6, s ^ 2), fbm(l * 0.03, 4, 0.4, 0.8, s ^ 3)], hex(0x8FCDB8), 0.6) },
            ];
            (base(c, 1.0, 0.42), ls, [0.35, 0.0, 0.25, 0.05, 0.05], reveal("copper")?, false)
        }
        "blackened_steel" => {
            let c = color.unwrap_or([0.035, 0.036, 0.040]);
            let ls = vec![paint(vec![fbm(l * 0.12, 5, 0.35, 0.85, s ^ 1)], [0.085, 0.080, 0.078], 0.6), uneven(l * 0.05, 0.62, 2)];
            (base(c, 0.85, 0.42), ls, [0.32, 0.03, 0.15, 0.20, 0.10], steel, false)
        }
        "worn_brass" => {
            let c = color.unwrap_or([0.55, 0.36, 0.12]);
            let ls = vec![
                Layer { roughness: Some(0.55), ..paint(vec![fbm(l * 0.13, 5, 0.35, 0.75, s ^ 1)], [0.16, 0.095, 0.035], 0.75) },
                paint(vec![fbm(l * 0.035, 4, 0.5, 0.9, s ^ 2)], [0.10, 0.075, 0.035], 0.5),
            ];
            (base(c, 1.0, 0.32), ls, [0.45, 0.0, 0.40, 0.18, 0.05], reveal("brass")?, false)
        }
        "chrome" => {
            let c = color.unwrap_or([0.55, 0.56, 0.57]);
            (base(c, 1.0, 0.07), vec![uneven(l * 0.12, 0.2, 1)], [0.0, 0.0, 0.10, 0.10, 0.05], steel, false)
        }
        "granite" => {
            let c = color.unwrap_or(hex(0x9A948E));
            let g = l * 0.014;
            let ls = vec![
                paint(vec![noise(NoiseKind::Cells, g, 0.6, 0.66, s ^ 1)], shade(c, 1.55), 0.85),
                paint(vec![noise(NoiseKind::Cells, g * 0.8, 0.72, 0.76, s ^ 2)], [0.035, 0.035, 0.038], 0.9),
                paint(vec![noise(NoiseKind::Cells, g * 1.3, 0.80, 0.84, s ^ 3)], hex(0xA87C6B), 0.7),
                bump(vec![fbm(l * 0.05, 6, 0.2, 0.8, s ^ 4)], l * 0.0016),
            ];
            (base(c, 0.0, 0.72), ls, [0.0, 0.0, 0.30, 0.0, 0.10], reveal("plastic")?, false)
        }
        "sandstone" => {
            let c = color.unwrap_or(hex(0xC9A678));
            let ls = vec![
                // Bedding: noise stretched along the horizontal.
                paint(vec![stretched(l * 0.035, [14.0, 14.0, 1.0], 4, 0.35, 0.7, s ^ 1)], shade(c, 0.62), 0.75),
                paint(vec![stretched(l * 0.012, [18.0, 18.0, 1.0], 3, 0.5, 0.85, s ^ 2)], shade(c, 1.2), 0.5),
                bump(vec![stretched(l * 0.03, [9.0, 9.0, 1.0], 4, 0.3, 0.7, s ^ 1)], l * 0.0024),
                bump(vec![fbm(l * 0.004, 2, 0.2, 0.8, s ^ 3)], l * 0.0003),
            ];
            (base(c, 0.0, 0.93), ls, [0.0, 0.0, 0.28, 0.0, 0.12], reveal("plastic")?, false)
        }
        "copper_ore" => {
            let c = color.unwrap_or(hex(0x6B625B));
            let ls = vec![
                paint(vec![fbm(l * 0.09, 5, 0.35, 0.75, s ^ 1)], shade(c, 0.55), 0.8),
                Layer { metallic: Some(0.0), ..paint(vec![fbm(l * 0.12, 5, 0.62, 0.72, s ^ 2)], hex(0x3F8F78), 0.9) },
                Layer { metallic: Some(1.0), roughness: Some(0.35), height: l * 0.0006, ..paint(vec![noise(NoiseKind::Ridged, l * 0.11, 0.86, 0.93, s ^ 3), fbm(l * 0.2, 3, 0.35, 0.55, s ^ 4)], [0.72, 0.33, 0.19], 1.0) },
                bump(vec![fbm(l * 0.07, 6, 0.2, 0.8, s ^ 5)], l * 0.004),
            ];
            (base(c, 0.0, 0.85), ls, [0.0, 0.0, 0.30, 0.0, 0.08], reveal("copper")?, false)
        }
        "weathered_wood" => {
            let c = color.unwrap_or(hex(0x8C7A66));
            let grain = [1.0, 1.0, 16.0];
            let ls = vec![
                paint(vec![stretched(l * 0.018, grain, 4, 0.35, 0.7, s ^ 1)], shade(c, 0.5), 0.8),
                paint(vec![stretched(l * 0.007, grain, 3, 0.5, 0.8, s ^ 2)], shade(c, 1.35), 0.55),
                Layer { height: -l * 0.0022, ..paint(vec![stretched(l * 0.011, [1.0, 1.0, 26.0], 3, 0.66, 0.74, s ^ 3)], shade(c, 0.16), 0.9) },
                bump(vec![stretched(l * 0.006, grain, 3, 0.3, 0.75, s ^ 2)], l * 0.0008),
            ];
            (base(c, 0.0, 0.86), ls, [0.18, 0.0, 0.25, 0.05, 0.10], reveal("wood")?, false)
        }
        "concrete" => {
            let c = color.unwrap_or(hex(0x9C9B97));
            let ls = vec![
                paint(vec![fbm(l * 0.2, 5, 0.35, 0.8, s ^ 1)], shade(c, 0.72), 0.75),
                paint(vec![fbm(l * 0.03, 4, 0.5, 0.85, s ^ 2)], shade(c, 1.25), 0.4),
                // Air bubbles.
                Layer { height: -l * 0.0018, ..paint(vec![noise(NoiseKind::Cells, l * 0.012, 0.95, 0.96, s ^ 3), fbm(l * 0.005, 2, 0.45, 0.6, s ^ 4)], shade(c, 0.45), 0.85) },
                bump(vec![fbm(l * 0.02, 5, 0.2, 0.8, s ^ 5)], l * 0.0007),
            ];
            (base(c, 0.0, 0.9), ls, [0.10, 0.0, 0.32, 0.0, 0.15], ([0.42, 0.41, 0.38], 0.0, 0.9), false)
        }
        "mossy_rock" => {
            let c = color.unwrap_or(hex(0x77736C));
            let up = Mask::Facing { dir: Vec3::Z, lo: -0.1, hi: 0.75 };
            let moss = fbm(l * 0.09, 6, 0.38, 0.50, s ^ 2);
            let ls = vec![
                paint(vec![fbm(l * 0.08, 5, 0.35, 0.8, s ^ 1)], shade(c, 0.5), 0.8),
                bump(vec![fbm(l * 0.08, 6, 0.2, 0.8, s ^ 4)], l * 0.004),
                Layer { roughness: Some(0.97), height: l * 0.0025, ..paint(vec![up.clone(), moss.clone()], hex(0x4E6B26), 1.0) },
                Layer { height: l * 0.0012, ..paint(vec![up, moss, fbm(l * 0.012, 3, 0.45, 0.75, s ^ 3)], hex(0x86A03C), 0.75) },
            ];
            (base(c, 0.0, 0.88), ls, [0.0, 0.0, 0.35, 0.0, 0.0], reveal("plastic")?, false)
        }
        "cracked_stone" => {
            let c = color.unwrap_or(hex(0x8B857B));
            let crack = |lo: f64, hi: f64| noise(NoiseKind::Cracks, l * 0.17, lo, hi, s ^ 2);
            let ls = vec![
                paint(vec![fbm(l * 0.1, 5, 0.35, 0.8, s ^ 1)], shade(c, 0.66), 0.75),
                paint(vec![fbm(l * 0.018, 4, 0.5, 0.85, s ^ 3)], shade(c, 1.3), 0.45),
                bump(vec![fbm(l * 0.04, 6, 0.2, 0.8, s ^ 4)], l * 0.0016),
                Layer { height: -l * 0.0035, ..paint(vec![crack(0.94, 0.985)], [0.022, 0.019, 0.016], 0.95) },
            ];
            (base(c, 0.0, 0.88), ls, [0.10, 0.0, 0.30, 0.0, 0.10], ([0.45, 0.42, 0.37], 0.0, 0.9), false)
        }
        "brick" => {
            let c = color.unwrap_or(hex(0x9A4B36));
            let mortar = Mask::Pattern { kind: PatternKind::Bricks, scale: l * 0.12, angle: 0.0, width: 0.18, mapping: Mapping::Box };
            let ls = vec![
                paint(vec![fbm(l * 0.09, 4, 0.35, 0.75, s ^ 1)], shade(c, 0.62), 0.8),
                paint(vec![fbm(l * 0.012, 4, 0.5, 0.85, s ^ 2)], shade(c, 1.45), 0.4),
                bump(vec![fbm(l * 0.01, 4, 0.2, 0.8, s ^ 4)], l * 0.0008),
                Layer { height: -l * 0.003, roughness: Some(0.95), ..paint(vec![mortar], hex(0xB5AEA2), 1.0) },
            ];
            (base(c, 0.0, 0.88), ls, [0.0, 0.0, 0.30, 0.0, 0.10], reveal("plastic")?, false)
        }
        "rubber" => {
            let c = color.unwrap_or(hex(0x26272A));
            let ls = vec![paint(vec![fbm(l * 0.12, 4, 0.4, 0.85, s ^ 1)], shade(c, 1.7), 0.5), uneven(l * 0.05, 0.95, 2), bump(vec![fbm(l * 0.004, 2, 0.2, 0.8, s ^ 3)], l * 0.00012)];
            (base(c, 0.0, 0.82), ls, [0.18, 0.0, 0.20, 0.10, 0.20], (shade(c, 3.2), 0.0, 0.9), false)
        }
        "hard_plastic" => {
            let c = color.unwrap_or(hex(0x3B5C86));
            let ls = vec![uneven(l * 0.1, 0.46, 1), bump(vec![fbm(l * 0.0035, 2, 0.2, 0.8, s ^ 2)], l * 0.00005)];
            (base(c, 0.0, 0.34), ls, [0.15, 0.0, 0.12, 0.18, 0.08], (c.map(|v| v * 0.6 + 0.25), 0.0, 0.6), false)
        }
        "soft_plastic" => {
            let c = color.unwrap_or(hex(0xC9553F));
            let ls = vec![uneven(l * 0.12, 0.72, 1), bump(vec![fbm(l * 0.005, 3, 0.2, 0.8, s ^ 2)], l * 0.00012)];
            (base(c, 0.0, 0.6), ls, [0.08, 0.0, 0.18, 0.08, 0.12], (c.map(|v| v * 0.7 + 0.16), 0.0, 0.8), false)
        }
        "leather" => {
            let c = color.unwrap_or(hex(0x6B4226));
            let grain = noise(NoiseKind::Cracks, l * 0.011, 0.72, 0.95, s ^ 2);
            let ls = vec![
                paint(vec![fbm(l * 0.14, 5, 0.35, 0.8, s ^ 1)], shade(c, 0.6), 0.75),
                Layer { height: -l * 0.0006, roughness: Some(0.75), ..paint(vec![grain], shade(c, 0.42), 0.6) },
                uneven(l * 0.06, 0.42, 3),
            ];
            (base(c, 0.0, 0.55), ls, [0.30, 0.0, 0.25, 0.10, 0.05], (c.map(|v| v * 1.6 + 0.06), 0.0, 0.7), false)
        }
        "glass" => {
            let c = color.unwrap_or([0.86, 0.93, 0.92]);
            let mut m = base(c, 0.0, 0.06);
            m.transmission = 0.92;
            m.ior = 1.5;
            m.color[3] = 0.35;
            (m, Vec::new(), [0.0; 5], reveal("plastic")?, false)
        }
        "fabric" => {
            let c = color.unwrap_or(hex(0x5B6B57));
            let weave = || Mask::Pattern { kind: PatternKind::Weave, scale: l * 0.006, angle: 0.0, width: 0.5, mapping: Mapping::Triplanar };
            let ls = vec![paint(vec![Mask::Not(Box::new(weave()))], shade(c, 0.45), 0.8), paint(vec![fbm(l * 0.1, 4, 0.4, 0.85, s ^ 1)], shade(c, 1.35), 0.4), bump(vec![weave()], l * 0.0007)];
            (base(c, 0.0, 0.95), ls, [0.12, 0.0, 0.22, 0.0, 0.12], (c.map(|v| v * 1.4 + 0.08), 0.0, 0.95), false)
        }
        "ceramic" => {
            let c = color.unwrap_or(hex(0xE9E6DD));
            let ls = vec![paint(vec![fbm(l * 0.25, 3, 0.4, 0.85, s ^ 1)], shade(c, 0.9), 0.5), uneven(l * 0.1, 0.22, 2)];
            (base(c, 0.0, 0.14), ls, [0.10, 0.0, 0.12, 0.0, 0.05], ([0.52, 0.42, 0.33], 0.0, 0.85), false)
        }
        "carbon_fiber" => {
            let c = color.unwrap_or([0.022, 0.023, 0.026]);
            let weave = || Mask::Pattern { kind: PatternKind::Weave, scale: l * 0.012, angle: 45.0, width: 0.5, mapping: Mapping::Triplanar };
            let ls = vec![Layer { roughness: Some(0.3), ..paint(vec![weave()], shade(c, 4.0), 0.8) }, bump(vec![weave()], l * 0.00025)];
            (base(c, 0.3, 0.42), ls, [0.0, 0.0, 0.05, 0.10, 0.05], reveal("plastic")?, false)
        }
        _ => return Err(format!("no preset '{name}' (use {})", PRESET_NAMES.join(", "))),
    };
    let [wear, rusty, dirty, scratched, dusty] = [(w.wear, d[0]), (w.rust, d[1]), (w.dirt, d[2]), (w.scratches, d[3]), (w.dust, d[4])].map(|(v, d)| v.unwrap_or(d).clamp(0.0, 1.0));
    layers.extend(rust(t, l * 0.13, rusty, l * 0.0006));
    layers.extend(scratches(t, scratched * 70.0, l * 0.075, l * 0.0011, l * 0.00016, if primer { steel } else { bare }));
    layers.extend(edge_wear(t, wear_width, wear, 0.7, bare, primer, l * 0.0004));
    layers.extend(dirt(t, l * 0.03, dirty, 0.85, 0.45, None));
    layers.extend(dust(t, l * 0.08, dusty, Vec3::Z, None));
    let mut mat = mat;
    if key == "glass" {
        mat.name = "glass".into();
        layers.clear();
    }
    Ok((mat, layers))
}
