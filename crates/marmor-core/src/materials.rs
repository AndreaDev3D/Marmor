//! The library of smart materials: what each is called, how big its features really are, and the
//! tools its recipe is written with. The recipes stand by family in `materials/`; the first 24 and
//! the weathering live in [`crate::paint_presets`].
//!
//! A recipe is written in millimetres on an object of its [`Entry::real`] size. Laid on a part it
//! grows and shrinks with the part, or keeps the true sizes with `scale="real"`.

mod cloth;
mod ground;
mod metal;
mod organic;
mod plastic;
mod scifi;
mod stone;
mod wood;

use crate::export::{linear_to_srgb, srgb_to_linear};
use crate::fmath::Fmath;
use crate::math::Vec3;
use crate::mesh::Material;
use crate::paint::{Blend, Layer, Mapping, Mask, NoiseKind, PatternKind};
use crate::texture::{Finish, MaterialMaps};
use std::cell::Cell;
use std::sync::Arc;

/// One material of the library.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub name: &'static str,
    pub family: &'static str,
    /// Diagonal in metres of the object on which the recipe's sizes are true.
    pub real: f64,
    /// What it is, and what `color=` and `color2=` change.
    pub about: &'static str,
}

const fn e(family: &'static str, name: &'static str, real: f64, about: &'static str) -> Entry {
    Entry { name, family, real, about }
}

/// Families, in the order they are listed.
pub const FAMILIES: [&str; 13] = ["metal", "painted metal", "stone", "ground", "building", "wood", "cloth", "plastic and rubber", "paper", "glass and liquid", "organic", "sci-fi", "effect"];

/// Every material by name, family by family.
pub const LIBRARY: &[Entry] = &[
    // Metal.
    e("metal", "steel", 0.5, "clean machined steel"),
    e("metal", "stainless_steel", 0.6, "fine brushed kitchen and medical steel; grain= sets the direction"),
    e("metal", "brushed_aluminium", 0.4, "brushed sheet, grain along x"),
    e("metal", "galvanized_steel", 0.8, "zinc spangle of ducts and lamp posts"),
    e("metal", "blackened_steel", 0.5, "dark oiled steel of tools and hinges"),
    e("metal", "gunmetal", 0.4, "phosphate finish of firearms, steel at the edges"),
    e("metal", "cast_iron", 0.6, "dark, rough sand-cast skin"),
    e("metal", "rusted_iron", 0.8, "iron eaten by rust; rust= sets how far"),
    e("metal", "heat_tinted_steel", 0.4, "straw, purple and blue temper colours of exhausts and welds"),
    e("metal", "damascus_steel", 0.25, "etched pattern-welded blade steel"),
    e("metal", "knurled_steel", 0.12, "diamond knurling for grips and knobs"),
    e("metal", "hammered_metal", 0.4, "planished sheet with round hammer marks"),
    e("metal", "diamond_plate", 1.5, "raised tread bars of ramps and truck beds"),
    e("metal", "corrugated_metal", 3.0, "roofing and container sheet; the ribs run up"),
    e("metal", "chrome", 0.3, "polished chrome plating"),
    e("metal", "mirror", 0.8, "silvered mirror"),
    e("metal", "copper", 0.4, "clean copper, slightly dulled"),
    e("metal", "oxidized_copper", 1.0, "green patina of roofs and statues"),
    e("metal", "worn_brass", 0.3, "handled brass, dark in the corners"),
    e("metal", "bronze", 0.4, "warm brown bronze"),
    e("metal", "aged_bronze", 1.5, "statue bronze: brown skin, green runs, bright worn edges"),
    e("metal", "gold", 0.1, "polished gold"),
    e("metal", "silver", 0.15, "silver with a breath of tarnish"),
    e("metal", "titanium", 0.4, "bead-blasted titanium"),
    e("metal", "lead", 0.5, "soft dull lead"),
    e("metal", "anodized_aluminium", 0.3, "dyed aluminium of bikes and flashlights; color= is the dye"),
    e("metal", "foil", 0.6, "crumpled metal foil, gold as on spacecraft"),
    // Painted metal.
    e("painted metal", "painted_steel", 1.5, "industrial enamel over primer, chipped at the edges"),
    e("painted metal", "car_paint", 3.0, "metallic flakes under a clear coat; color= the paint"),
    e("painted metal", "powder_coat", 0.8, "even matt coating with orange peel"),
    e("painted metal", "chipped_paint", 1.2, "old paint flaking off rusty steel; color2= the older coat"),
    e("painted metal", "enamel", 0.4, "glassy white enamel with black chips"),
    // Stone.
    e("stone", "granite", 0.8, "speckled granite, rough"),
    e("stone", "marble", 1.0, "polished white marble; color2= the veins"),
    e("stone", "black_marble", 1.0, "polished black marble with white and gold veins"),
    e("stone", "limestone", 1.0, "pale limestone with fossils and pores"),
    e("stone", "sandstone", 1.5, "warm sandstone in beds"),
    e("stone", "slate", 0.8, "split slate in thin flat layers"),
    e("stone", "basalt", 1.5, "dark volcanic rock with gas holes"),
    e("stone", "travertine", 1.0, "cream stone in bands, with long pits"),
    e("stone", "terrazzo", 1.0, "polished chips in cement; color= the cement, color2= the chips"),
    e("stone", "onyx", 0.3, "polished banded onyx; jade with a green color="),
    e("stone", "obsidian", 0.2, "black volcanic glass"),
    e("stone", "lava", 4.0, "black crust over glowing cracks; color2= the glow"),
    e("stone", "mossy_rock", 1.5, "rock with moss on top"),
    e("stone", "cracked_stone", 1.5, "weathered stone with deep cracks"),
    e("stone", "copper_ore", 0.5, "ore with native copper veins"),
    // Ground.
    e("ground", "asphalt", 3.0, "road surface with stones in tar"),
    e("ground", "gravel", 1.5, "loose rounded stones"),
    e("ground", "sand", 2.0, "wind ripples in fine sand"),
    e("ground", "soil", 1.5, "loose dark earth with crumbs"),
    e("ground", "mud", 2.0, "wet mud with puddles"),
    e("ground", "dry_earth", 2.0, "dried mud broken into plates"),
    e("ground", "forest_floor", 1.5, "leaf litter over soil"),
    e("ground", "snow", 2.0, "settled snow with sparkle"),
    e("ground", "ice", 2.0, "frozen lake: white cracks in blue ice"),
    // Building.
    e("building", "concrete", 2.0, "cast concrete with bubbles"),
    e("building", "cast_concrete", 4.0, "fair-faced panels with joints and tie holes"),
    e("building", "brick", 1.9, "brick in mortar"),
    e("building", "brick_wall", 2.5, "bricks each of their own shade; color= the bricks, color2= the mortar"),
    e("building", "stone_wall", 3.0, "rubble wall in mortar"),
    e("building", "cobblestone", 1.5, "rounded paving stones"),
    e("building", "flagstone", 3.0, "large irregular slabs"),
    e("building", "plaster", 2.5, "smooth trowelled plaster"),
    e("building", "stucco", 2.0, "rough thrown render"),
    e("building", "old_plaster", 3.0, "plaster fallen off a brick wall; color2= the bricks"),
    e("building", "adobe", 3.0, "mud and straw wall"),
    e("building", "ceramic_tiles", 1.2, "glazed wall tiles; color2= the grout"),
    e("building", "checker_tiles", 2.4, "polished floor in two colours"),
    e("building", "roof_tiles", 3.0, "overlapping clay tiles"),
    e("building", "roof_shingles", 3.0, "overlapping slate or wood shingles"),
    // Wood. The grain follows the part's longest side.
    e("wood", "oak", 1.2, "oiled oak"),
    e("wood", "pine", 1.2, "pale pine with knots"),
    e("wood", "birch", 1.2, "light even birch"),
    e("wood", "walnut", 0.8, "dark walnut"),
    e("wood", "mahogany", 1.0, "red mahogany"),
    e("wood", "ebony", 0.4, "near-black ebony"),
    e("wood", "varnished_wood", 0.8, "glossy lacquered wood of instruments and boats"),
    e("wood", "weathered_wood", 1.5, "grey cracked barn wood, grain along z"),
    e("wood", "painted_wood", 1.2, "paint peeling off boards; color= the paint, color2= the wood"),
    e("wood", "charred_wood", 0.8, "burnt timber in black blocks"),
    e("wood", "planks", 2.4, "boards side by side with nails"),
    e("wood", "parquet", 2.0, "herringbone floor, varnished"),
    e("wood", "plywood", 1.0, "sheet with glued layers at the edge"),
    e("wood", "osb", 1.2, "pressed wood chips"),
    e("wood", "bamboo", 1.0, "split bamboo with nodes"),
    e("wood", "bark", 1.0, "deeply furrowed tree bark"),
    e("wood", "cork", 0.3, "pressed cork"),
    // Cloth.
    e("cloth", "fabric", 0.2, "plain woven cloth"),
    e("cloth", "cotton", 0.6, "fine plain weave"),
    e("cloth", "linen", 0.6, "uneven natural threads"),
    e("cloth", "canvas", 1.0, "heavy tent and bag cloth"),
    e("cloth", "burlap", 0.6, "coarse jute sacking"),
    e("cloth", "denim", 0.6, "blue twill with white weft"),
    e("cloth", "wool", 0.6, "thick soft twill"),
    e("cloth", "felt", 0.4, "matted fibres"),
    e("cloth", "knit", 0.5, "knitted jersey stitches"),
    e("cloth", "silk", 0.6, "smooth, shiny along the threads"),
    e("cloth", "velvet", 0.8, "dark pile, light at the rim"),
    e("cloth", "nylon", 0.8, "ripstop of jackets and tents"),
    e("cloth", "carpet", 2.0, "looped pile"),
    e("cloth", "plaid", 0.8, "tartan of two colours; color2= the stripes"),
    e("cloth", "camouflage", 1.0, "four-colour woodland print; color= the ground"),
    e("cloth", "leather", 0.2, "grained leather, pebbles of 2 mm"),
    e("cloth", "suede", 0.5, "soft brushed leather"),
    // Plastic and rubber.
    e("plastic and rubber", "hard_plastic", 0.4, "semi-gloss moulded plastic"),
    e("plastic and rubber", "soft_plastic", 0.3, "matt soft-touch plastic"),
    e("plastic and rubber", "glossy_plastic", 0.3, "polished toy and appliance plastic"),
    e("plastic and rubber", "polymer_grip", 0.25, "stippled grip of tools and pistols"),
    e("plastic and rubber", "rubber", 0.4, "matt rubber"),
    e("plastic and rubber", "tire_rubber", 0.7, "tyre rubber, greyed and dusty"),
    e("plastic and rubber", "silicone", 0.2, "soft satin silicone"),
    e("plastic and rubber", "foam", 0.5, "open-cell foam"),
    e("plastic and rubber", "vinyl", 1.0, "embossed seat covers"),
    e("plastic and rubber", "epoxy", 3.0, "poured glossy floor"),
    e("plastic and rubber", "wax", 0.2, "candle wax"),
    e("plastic and rubber", "ceramic", 0.3, "glazed ceramic, bare clay at chips"),
    e("plastic and rubber", "carbon_fiber", 0.6, "twill carbon under resin"),
    // Paper.
    e("paper", "paper", 0.36, "office paper"),
    e("paper", "cardboard", 0.6, "brown box board with faint flutes"),
    e("paper", "parchment", 0.4, "old stained parchment"),
    // Glass and liquid.
    e("glass and liquid", "glass", 0.3, "clear glass"),
    e("glass and liquid", "frosted_glass", 0.5, "etched glass"),
    e("glass and liquid", "tinted_glass", 0.8, "coloured glass; color= the tint"),
    e("glass and liquid", "water", 1.0, "clear water with small waves"),
    e("glass and liquid", "gem", 0.03, "cut stone; color= ruby, emerald, sapphire"),
    e("glass and liquid", "amber", 0.05, "fossil resin with bubbles; honey, too"),
    // Organic.
    e("organic", "skin", 0.4, "human skin with pores and red areas"),
    e("organic", "reptile_scales", 0.8, "overlapping scales; color2= the belly shade between them"),
    e("organic", "alien_skin", 0.8, "wet hide with veins; color2= the veins"),
    e("organic", "chitin", 0.3, "glossy insect armour with a colour shift"),
    e("organic", "bone", 0.3, "old bone with fine cracks"),
    e("organic", "horn", 0.4, "horn and claw in lengthwise layers"),
    e("organic", "flesh", 0.4, "raw wet meat with fat"),
    e("organic", "slime", 0.4, "translucent wet slime"),
    e("organic", "leaf", 0.15, "leaf with veins; both sides show"),
    e("organic", "moss", 0.4, "dense moss cushions"),
    e("organic", "pearl", 0.02, "mother of pearl"),
    // Sci-fi.
    e("sci-fi", "sci_fi_panels", 3.0, "armour plates with seams and small hatches; color2= accents"),
    e("sci-fi", "heat_tiles", 2.0, "black shuttle heat-shield tiles"),
    e("sci-fi", "circuit_board", 0.15, "printed board with copper tracks"),
    e("sci-fi", "solar_cells", 1.7, "dark blue cells with silver lines"),
    e("sci-fi", "energy_core", 0.4, "glowing cells in a dark cage; color= the glow"),
    // Effects: light and see-through things.
    e("effect", "neon", 0.5, "lit tube; color= the light"),
    e("effect", "screen", 0.5, "display with scan lines; color= the light"),
    e("effect", "hologram", 0.5, "see-through projected light"),
];

/// The library's entry of a material (other spellings are accepted, too).
pub fn find(name: &str) -> Option<&'static Entry> {
    let key = name.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    let key = other_names(&key);
    LIBRARY.iter().find(|m| m.name == key)
}

/// Other spellings and trade names, and the material each means.
pub const OTHER_NAMES: &[(&str, &str)] = &[
    ("industrial_painted_steel", "painted_steel"),
    ("painted_metal", "painted_steel"),
    ("brushed_aluminum", "brushed_aluminium"),
    ("aluminium", "brushed_aluminium"),
    ("aluminum", "brushed_aluminium"),
    ("brushed_steel", "stainless_steel"),
    ("inox", "stainless_steel"),
    ("rusted_steel", "rusted_iron"),
    ("rusty_iron", "rusted_iron"),
    ("rust", "rusted_iron"),
    ("patina_copper", "oxidized_copper"),
    ("brass", "worn_brass"),
    ("iron", "cast_iron"),
    ("anodized_aluminum", "anodized_aluminium"),
    ("anodised_aluminium", "anodized_aluminium"),
    ("parkerized_steel", "gunmetal"),
    ("tread_plate", "diamond_plate"),
    ("checker_plate", "diamond_plate"),
    ("corrugated_steel", "corrugated_metal"),
    ("corrugated_iron", "corrugated_metal"),
    ("gold_foil", "foil"),
    ("patina_bronze", "aged_bronze"),
    ("carpaint", "car_paint"),
    ("metallic_paint", "car_paint"),
    ("peeling_paint", "chipped_paint"),
    ("white_marble", "marble"),
    ("jade", "onyx"),
    ("tarmac", "asphalt"),
    ("cracked_earth", "dry_earth"),
    ("dirt_ground", "soil"),
    ("earth", "soil"),
    ("bricks", "brick_wall"),
    ("tiles", "ceramic_tiles"),
    ("shingles", "roof_shingles"),
    ("rock", "granite"),
    ("stone", "granite"),
    ("wood", "weathered_wood"),
    ("burnt_wood", "charred_wood"),
    ("herringbone", "parquet"),
    ("chipboard", "osb"),
    ("jute", "burlap"),
    ("jeans", "denim"),
    ("tartan", "plaid"),
    ("camo", "camouflage"),
    ("plastic", "hard_plastic"),
    ("tyre_rubber", "tire_rubber"),
    ("carbon_fibre", "carbon_fiber"),
    ("porcelain", "ceramic"),
    ("scales", "reptile_scales"),
    ("gemstone", "gem"),
    ("crystal", "gem"),
    ("honey", "amber"),
    ("pcb", "circuit_board"),
    ("solar_panel", "solar_cells"),
];

/// The usual name of a material that has several.
pub(crate) fn other_names(key: &str) -> &str {
    OTHER_NAMES.iter().find(|(other, _)| *other == key).map_or(key, |(_, name)| name)
}

/// The names of a family, with commas.
pub fn names_of(family: &str) -> String {
    LIBRARY.iter().filter(|m| m.family == family).map(|m| m.name).collect::<Vec<_>>().join(", ")
}

/// How a recipe is asked for. Lengths in model units, colours in linear RGB.
#[derive(Debug, Clone, Copy)]
pub struct Ask {
    pub color: Option<[f32; 3]>,
    pub color2: Option<[f32; 3]>,
    /// Size of the object the features are proportioned to.
    pub scale: f64,
    /// Axis the grain runs along: 0 x, 1 y, 2 z.
    pub grain: usize,
    pub seed: u64,
    pub space: u8,
}

/// What a worn spot shows: linear colour, metallic, roughness.
pub(crate) type Bare = ([f32; 3], f32, f32);

/// A finished recipe.
pub(crate) struct Recipe {
    pub mat: Material,
    pub layers: Vec<Layer>,
    /// Usual wear, rust, dirt, scratches and dust.
    pub weather: [f64; 5],
    pub bare: Bare,
    pub primer: bool,
}

/// The tools a recipe is written with.
pub(crate) struct Kit<'a> {
    pub ask: &'a Ask,
    name: &'a str,
    /// Model units per millimetre.
    unit: f64,
    /// Did the recipe take the second colour, or the grain?
    uses: Cell<(bool, bool)>,
}

/// `0xRRGGBB` as a screen shows it, in linear RGB.
pub(crate) fn hex(h: u32) -> [f32; 3] {
    [(h >> 16) & 255, (h >> 8) & 255, h & 255].map(|c| srgb_to_linear(c as f32 / 255.0))
}

pub(crate) fn shade(c: [f32; 3], k: f32) -> [f32; 3] {
    c.map(|v| (v * k).clamp(0.0, 1.0))
}

pub(crate) fn blend(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

impl Kit<'_> {
    pub fn mm(&self, v: f64) -> f64 {
        v * self.unit
    }

    /// The main colour: asked for, or the usual one.
    pub fn main(&self, usual: u32) -> [f32; 3] {
        self.ask.color.unwrap_or(hex(usual))
    }

    /// As [`Kit::main`] with a measured linear colour.
    pub fn metal(&self, usual: [f32; 3]) -> [f32; 3] {
        self.ask.color.unwrap_or(usual)
    }

    pub fn second(&self, usual: [f32; 3]) -> [f32; 3] {
        self.uses.set((true, self.uses.get().1));
        self.ask.color2.unwrap_or(usual)
    }

    pub fn base(&self, c: [f32; 3], metallic: f32, roughness: f32) -> Material {
        let c = c.map(linear_to_srgb);
        Material { name: self.name.to_string(), color: [c[0], c[1], c[2], 1.0], metallic, roughness, ..Material::default() }
    }

    /// `m` with light effects beyond colour, metal and roughness.
    pub fn finish(&self, m: Material, set: impl FnOnce(&mut Finish, &mut MaterialMaps)) -> Material {
        let mut maps = MaterialMaps::default();
        let mut f = Finish::default();
        set(&mut f, &mut maps);
        maps.finish = f;
        Material { maps: Some(Arc::new(maps)), ..m }
    }

    pub fn coated(&self, m: Material, coat: f32, roughness: f32) -> Material {
        self.finish(m, |_, maps| (maps.clearcoat, maps.clearcoat_roughness) = (coat, roughness))
    }

    pub fn sheen(&self, m: Material, color: [f32; 3], roughness: f32) -> Material {
        self.finish(m, |f, _| (f.sheen, f.sheen_roughness) = (color, roughness))
    }

    /// A layer that changes nothing yet.
    pub fn layer(&self, masks: Vec<Mask>, opacity: f32) -> Layer {
        Layer { name: "base".into(), space: self.ask.space, masks, opacity, preset: true, ..Layer::default() }
    }

    pub fn paint(&self, masks: Vec<Mask>, c: [f32; 3], opacity: f32) -> Layer {
        Layer { color: Some(c), ..self.layer(masks, opacity) }
    }

    /// Darker or lighter by the factors of `c`, whatever lies below.
    pub fn stain(&self, masks: Vec<Mask>, c: [f32; 3], opacity: f32) -> Layer {
        Layer { color: Some(c), blend: Blend::Multiply, ..self.layer(masks, opacity) }
    }

    pub fn rough(&self, masks: Vec<Mask>, r: f32, opacity: f32) -> Layer {
        Layer { roughness: Some(r), ..self.layer(masks, opacity) }
    }

    /// Relief of `h` millimetres.
    pub fn bump(&self, masks: Vec<Mask>, h: f64) -> Layer {
        Layer { height: self.mm(h), ..self.layer(masks, 1.0) }
    }

    /// Roughness that varies a little keeps a surface from looking like plastic.
    pub fn uneven(&self, mm: f64, r: f32, k: u64) -> Layer {
        self.rough(vec![self.cloud(mm, 0.35, 0.75, k)], r, 0.7)
    }

    fn noise(&self, kind: NoiseKind, mm: f64, stretch: [f64; 3], octaves: u8, [lo, hi]: [f64; 2], k: u64) -> Mask {
        Mask::Noise { kind, scale: self.mm(mm), stretch, grain: None, octaves, lo, hi, world: false, seed: self.ask.seed ^ k.wrapping_mul(0x9e37_79b9) }
    }

    /// Soft clouds of `mm` size, from nothing at `lo` to full at `hi` (0.5 covers half).
    pub fn cloud(&self, mm: f64, lo: f64, hi: f64, k: u64) -> Mask {
        self.noise(NoiseKind::Fbm, mm, [1.0; 3], 5, [lo, hi], k)
    }

    /// Fine grain: two octaves are enough for what is hardly seen.
    pub fn fine(&self, mm: f64, k: u64) -> Mask {
        self.noise(NoiseKind::Fbm, mm, [1.0; 3], 2, [0.2, 0.8], k)
    }

    /// Clouds drawn out `times` along the grain.
    pub fn fibre(&self, mm: f64, times: f64, lo: f64, hi: f64, k: u64) -> Mask {
        self.noise(NoiseKind::Fbm, mm, self.along(times), 4, [lo, hi], k)
    }

    /// Clouds drawn out along x, y and z.
    pub fn drawn(&self, mm: f64, stretch: [f64; 3], lo: f64, hi: f64, k: u64) -> Mask {
        self.noise(NoiseKind::Fbm, mm, stretch, 4, [lo, hi], k)
    }

    /// Growth rings round the grain.
    pub fn rings(&self, mm: f64, lo: f64, hi: f64, k: u64) -> Mask {
        self.lengthwise(NoiseKind::Rings, mm, 14.0, lo, hi, k)
    }

    /// Bands across the grain, one every `mm`, `half` of it wide to each side.
    pub fn bands(&self, mm: f64, half: f64) -> Mask {
        self.lengthwise(NoiseKind::Bands, mm, 1.0, 1.0 - half * 2.2, 1.0 - half * 1.8, 0)
    }

    fn lengthwise(&self, kind: NoiseKind, mm: f64, times: f64, lo: f64, hi: f64, k: u64) -> Mask {
        let axis = [Vec3::X, Vec3::Y, Vec3::Z][self.grain()];
        match self.noise(kind, mm, [1.0; 3], 1, [lo, hi], k) {
            Mask::Noise { kind, scale, stretch, octaves, lo, hi, world, seed, .. } => Mask::Noise { kind, scale, stretch, grain: Some((axis, times)), octaves, lo, hi, world, seed },
            m => m,
        }
    }

    pub fn along(&self, times: f64) -> [f64; 3] {
        let mut s = [1.0; 3];
        s[self.grain()] = times;
        s
    }

    pub fn grain(&self) -> usize {
        self.uses.set((self.uses.get().0, true));
        self.ask.grain.min(2)
    }

    /// Cells of one random value each: the share above `lo`.
    pub fn cells(&self, mm: f64, lo: f64, hi: f64, k: u64) -> Mask {
        self.noise(NoiseKind::Cells, mm, [1.0; 3], 1, [lo, hi], k)
    }

    /// The gaps between the [`Kit::cells`] of the same size and number.
    pub fn gaps(&self, mm: f64, lo: f64, hi: f64, k: u64) -> Mask {
        self.noise(NoiseKind::Stones, mm, [1.0; 3], 1, [lo, hi], k)
    }

    /// Round bumps, one in each of the [`Kit::cells`] of the same size and number.
    pub fn pebbles(&self, mm: f64, lo: f64, hi: f64, k: u64) -> Mask {
        self.noise(NoiseKind::Pebbles, mm, [1.0; 3], 1, [lo, hi], k)
    }

    /// Winding crack lines.
    pub fn cracks(&self, mm: f64, lo: f64, hi: f64, k: u64) -> Mask {
        self.noise(NoiseKind::Cracks, mm, [1.0; 3], 1, [lo, hi], k)
    }

    pub fn veins(&self, mm: f64, lo: f64, hi: f64, k: u64) -> Mask {
        self.noise(NoiseKind::Ridged, mm, [1.0; 3], 1, [lo, hi], k)
    }

    /// A pattern of `mm` per repeat laid on each side.
    pub fn pat(&self, kind: PatternKind, mm: f64, width: f64) -> Mask {
        Mask::Pattern { kind, scale: self.mm(mm), tall: 1.0, angle: 0.0, width, mapping: Mapping::Box }
    }

    /// A fine pattern blended round corners, for cloth and grips.
    pub fn wrap(&self, kind: PatternKind, mm: f64, width: f64, angle: f64) -> Mask {
        Mask::Pattern { kind, scale: self.mm(mm), tall: 1.0, angle, width, mapping: Mapping::Triplanar }
    }

    /// Single pieces of a pattern, picked at random: from none at `lo` to all of a piece at `hi`.
    pub fn pick(&self, kind: PatternKind, mm: f64, lo: f64, hi: f64, k: u64) -> Mask {
        Mask::Pick { kind, scale: self.mm(mm), tall: 1.0, angle: 0.0, mapping: Mapping::Box, lo, hi, seed: self.ask.seed ^ k.wrapping_mul(0x9e37_79b9) }
    }

    pub fn recipe(&self, mat: Material, layers: Vec<Layer>, weather: [f64; 5], bare: Bare) -> Recipe {
        Recipe { mat, layers, weather, bare, primer: false }
    }
}

pub(crate) fn not(m: Mask) -> Mask {
    Mask::Not(Box::new(m))
}

/// The recipe of a library material that has one here, and whether it takes a second colour and has
/// a grain.
pub(crate) fn recipe(name: &str, ask: &Ask) -> Option<(Recipe, (bool, bool))> {
    let entry = LIBRARY.iter().find(|m| m.name == name)?;
    let kit = Kit { ask, name: entry.name, unit: ask.scale.fmax(1e-9) / (entry.real * 1000.0), uses: Cell::new((false, false)) };
    let made = metal::recipe(name, &kit)
        .or_else(|| stone::recipe(name, &kit))
        .or_else(|| ground::recipe(name, &kit))
        .or_else(|| wood::recipe(name, &kit))
        .or_else(|| cloth::recipe(name, &kit))
        .or_else(|| plastic::recipe(name, &kit))
        .or_else(|| organic::recipe(name, &kit))
        .or_else(|| scifi::recipe(name, &kit))?;
    Some((made, kit.uses.get()))
}
