//! Metals and painted metals. The colours of bare metals are measured reflectances
//! (physicallybased.info, CC0), darkened where a real surface is dull.

use super::{hex, not, shade, Kit, Recipe};
use crate::paint::{Layer, NoiseKind, PatternKind};
use crate::paint_presets::reveal;

pub(super) fn recipe(name: &str, k: &Kit<'_>) -> Option<Recipe> {
    let steel = reveal("steel").ok()?;
    // Edges under a dark finish shine less than fresh steel.
    let worn_steel = ([0.27, 0.27, 0.28], 1.0, 0.36);
    let iron = reveal("iron").ok()?;
    let dark = [0.020, 0.019, 0.019];
    Some(match name {
        "steel" => {
            let c = k.metal([0.53, 0.513, 0.494]);
            let ls = vec![k.stain(vec![k.cloud(90.0, 0.4, 0.8, 1)], [0.86, 0.87, 0.90], 0.7), k.uneven(60.0, 0.40, 2), k.rough(vec![k.fibre(0.8, 40.0, 0.4, 0.8, 3)], 0.36, 0.6)];
            k.recipe(k.base(c, 1.0, 0.26), ls, [0.08, 0.0, 0.12, 0.2, 0.05], steel)
        }
        "stainless_steel" => {
            let c = k.metal([0.669, 0.639, 0.598]);
            let ls = vec![
                Layer { roughness: Some(0.42), ..k.stain(vec![k.fibre(0.7, 70.0, 0.3, 0.8, 1)], [0.80, 0.80, 0.81], 0.8) },
                k.bump(vec![k.fibre(0.5, 80.0, 0.3, 0.75, 2)], 0.012),
                k.uneven(140.0, 0.33, 3),
            ];
            let m = k.finish(k.base(c, 1.0, 0.27), |f, _| (f.anisotropy, f.anisotropy_turn) = (0.6, if k.grain() == 0 { 0.0 } else { 90.0 }));
            k.recipe(m, ls, [0.0, 0.0, 0.10, 0.14, 0.05], steel)
        }
        "gunmetal" => {
            let c = k.metal([0.060, 0.061, 0.066]);
            let ls = vec![k.stain(vec![k.cloud(40.0, 0.35, 0.8, 1)], [0.72, 0.72, 0.75], 0.7), k.uneven(25.0, 0.60, 2), k.bump(vec![k.fine(0.5, 3)], 0.02)];
            k.recipe(k.base(c, 0.9, 0.46), ls, [0.16, 0.0, 0.12, 0.12, 0.06], worn_steel)
        }
        "cast_iron" => {
            let c = k.metal([0.105, 0.098, 0.092]);
            let ls = vec![
                k.stain(vec![k.cloud(50.0, 0.35, 0.8, 1)], [0.6, 0.58, 0.56], 0.8),
                k.uneven(20.0, 0.78, 2),
                k.bump(vec![k.cloud(5.0, 0.2, 0.8, 3)], 0.35),
                k.bump(vec![k.fine(1.4, 4)], 0.12),
            ];
            k.recipe(k.base(c, 0.9, 0.60), ls, [0.25, 0.10, 0.25, 0.0, 0.10], iron)
        }
        "heat_tinted_steel" => {
            let c = k.metal([0.53, 0.513, 0.494]);
            // One heat, four colours: each needs a little more of it than the last.
            let band = |lo: f64, c: [f32; 3], o: f32| k.paint(vec![k.cloud(150.0, lo, lo + 0.10, 1)], c, o);
            let ls = vec![
                band(0.34, [0.62, 0.46, 0.20], 0.9),
                band(0.44, [0.42, 0.20, 0.13], 0.9),
                band(0.51, [0.25, 0.11, 0.33], 0.95),
                band(0.58, [0.07, 0.14, 0.46], 0.95),
                band(0.72, [0.30, 0.42, 0.52], 0.9),
                k.uneven(30.0, 0.36, 2),
            ];
            k.recipe(k.base(c, 1.0, 0.24), ls, [0.10, 0.0, 0.10, 0.18, 0.04], steel)
        }
        "damascus_steel" => {
            let c = k.metal([0.42, 0.41, 0.40]);
            let ls = vec![
                // Layers of two steels, folded and twisted: the acid bites one of them.
                Layer { roughness: Some(0.46), height: k.mm(-0.03), ..k.paint(vec![k.lengthwise(NoiseKind::Rings, 4.5, 2.6, 0.22, 0.34, 1)], [0.085, 0.085, 0.090], 0.95) },
                Layer { roughness: Some(0.38), ..k.paint(vec![k.lengthwise(NoiseKind::Rings, 1.7, 3.4, 0.45, 0.65, 2), k.cloud(30.0, 0.40, 0.62, 3)], [0.13, 0.13, 0.135], 0.8) },
            ];
            k.recipe(k.base(c, 1.0, 0.24), ls, [0.10, 0.0, 0.0, 0.10, 0.0], steel)
        }
        "knurled_steel" => {
            let c = k.metal([0.45, 0.44, 0.43]);
            let grip = || k.wrap(PatternKind::Knurl, 1.6, 0.5, 0.0);
            let ls = vec![k.stain(vec![super::not(grip())], [0.35, 0.35, 0.36], 0.8), k.bump(vec![grip()], 0.45), k.uneven(12.0, 0.42, 2)];
            k.recipe(k.base(c, 1.0, 0.30), ls, [0.15, 0.0, 0.35, 0.0, 0.05], steel)
        }
        "hammered_metal" => {
            let c = k.metal([0.62, 0.55, 0.47]);
            // Every blow leaves a shallow bowl.
            let ls = vec![k.bump(vec![k.pebbles(16.0, 0.1, 0.95, 1)], -0.9), k.stain(vec![k.gaps(16.0, 0.75, 1.0, 1)], [0.62, 0.60, 0.58], 0.5), k.uneven(40.0, 0.36, 2)];
            k.recipe(k.base(c, 1.0, 0.24), ls, [0.10, 0.0, 0.25, 0.08, 0.04], ([0.80, 0.74, 0.66], 1.0, 0.2))
        }
        "diamond_plate" => {
            let c = k.metal([0.56, 0.56, 0.56]);
            let bars = || k.pat(PatternKind::TreadPlate, 36.0, 0.36);
            let ls = vec![
                k.stain(vec![k.cloud(200.0, 0.35, 0.8, 1)], [0.72, 0.73, 0.75], 0.7),
                k.uneven(60.0, 0.55, 2),
                k.stain(vec![not(bars())], [0.60, 0.61, 0.63], 0.7),
                k.bump(vec![bars()], 2.4),
                // Boots polish the bars.
                Layer { roughness: Some(0.24), ..k.paint(vec![bars(), k.cloud(260.0, 0.3, 0.6, 3)], shade(c, 1.3), 0.7) },
            ];
            k.recipe(k.base(c, 1.0, 0.40), ls, [0.12, 0.03, 0.32, 0.18, 0.12], steel)
        }
        "corrugated_metal" => {
            let c = k.metal([0.50, 0.52, 0.53]);
            let wave = || k.pat(PatternKind::Waves, 76.0, 0.5);
            let ls = vec![
                k.stain(vec![k.cloud(260.0, 0.35, 0.8, 1)], [0.74, 0.74, 0.75], 0.7),
                k.rough(vec![k.cells(14.0, 0.2, 0.9, 2)], 0.52, 0.7),
                k.stain(vec![super::not(wave())], [0.70, 0.68, 0.66], 0.5),
                k.bump(vec![wave()], 17.0),
            ];
            k.recipe(k.base(c, 1.0, 0.40), ls, [0.10, 0.18, 0.25, 0.06, 0.12], steel)
        }
        "mirror" => {
            let c = k.metal([0.955, 0.958, 0.955]);
            k.recipe(k.base(c, 1.0, 0.02), vec![k.rough(vec![k.cloud(180.0, 0.5, 0.9, 1)], 0.07, 0.4)], [0.0, 0.0, 0.0, 0.0, 0.0], steel)
        }
        "copper" => {
            let c = k.metal([0.86, 0.50, 0.37]);
            let ls = vec![Layer { roughness: Some(0.40), ..k.stain(vec![k.cloud(70.0, 0.4, 0.8, 1)], [0.62, 0.50, 0.45], 0.7) }, k.uneven(40.0, 0.34, 2)];
            k.recipe(k.base(c, 1.0, 0.22), ls, [0.12, 0.0, 0.18, 0.15, 0.03], ([0.93, 0.62, 0.52], 1.0, 0.2))
        }
        "bronze" => {
            let c = k.metal([0.60, 0.38, 0.19]);
            let ls = vec![Layer { roughness: Some(0.50), ..k.stain(vec![k.cloud(60.0, 0.35, 0.75, 1)], [0.45, 0.38, 0.33], 0.75) }, k.uneven(25.0, 0.44, 2)];
            k.recipe(k.base(c, 1.0, 0.32), ls, [0.35, 0.0, 0.30, 0.10, 0.05], ([0.82, 0.58, 0.33], 1.0, 0.24))
        }
        "aged_bronze" => {
            let c = k.metal([0.075, 0.048, 0.028]);
            let green = k.second(hex(0x5E9C86));
            let ls = vec![
                k.paint(vec![k.cloud(180.0, 0.35, 0.75, 1)], shade(c, 1.9), 0.7),
                // Rain draws the patina down.
                Layer { metallic: Some(0.0), roughness: Some(0.90), height: k.mm(0.25), ..k.paint(vec![k.drawn(45.0, [1.0, 1.0, 7.0], 0.53, 0.72, 2)], green, 0.8) },
                Layer { metallic: Some(0.0), roughness: Some(0.92), ..k.paint(vec![k.drawn(16.0, [1.0, 1.0, 14.0], 0.58, 0.72, 3)], shade(green, 1.5), 0.7) },
            ];
            k.recipe(k.base(c, 0.7, 0.48), ls, [0.26, 0.0, 0.25, 0.0, 0.08], ([0.52, 0.35, 0.18], 1.0, 0.32))
        }
        "gold" => {
            let c = k.metal([1.0, 0.773, 0.307]);
            let ls = vec![k.uneven(14.0, 0.24, 1), k.stain(vec![k.cloud(22.0, 0.5, 0.9, 2)], [0.86, 0.74, 0.58], 0.5)];
            k.recipe(k.base(c, 1.0, 0.13), ls, [0.0, 0.0, 0.22, 0.12, 0.0], ([1.0, 0.80, 0.36], 1.0, 0.12))
        }
        "silver" => {
            let c = k.metal([0.96, 0.945, 0.915]);
            let ls = vec![Layer { roughness: Some(0.34), ..k.stain(vec![k.cloud(26.0, 0.48, 0.85, 1)], [0.50, 0.42, 0.34], 0.65) }, k.uneven(18.0, 0.24, 2)];
            k.recipe(k.base(c, 1.0, 0.14), ls, [0.0, 0.0, 0.40, 0.14, 0.0], ([0.97, 0.96, 0.94], 1.0, 0.12))
        }
        "titanium" => {
            let c = k.metal([0.441, 0.400, 0.361]);
            let ls = vec![k.bump(vec![k.fine(0.7, 1)], 0.02), k.uneven(50.0, 0.48, 2)];
            k.recipe(k.base(c, 1.0, 0.38), ls, [0.10, 0.0, 0.08, 0.10, 0.04], ([0.55, 0.51, 0.47], 1.0, 0.28))
        }
        "lead" => {
            let c = k.metal([0.34, 0.345, 0.36]);
            let ls = vec![k.stain(vec![k.cloud(60.0, 0.35, 0.75, 1)], [0.60, 0.61, 0.64], 0.8), k.bump(vec![k.cloud(35.0, 0.2, 0.8, 2)], 0.8), k.uneven(20.0, 0.72, 3)];
            k.recipe(k.base(c, 1.0, 0.56), ls, [0.18, 0.0, 0.25, 0.12, 0.10], ([0.60, 0.61, 0.66], 1.0, 0.32))
        }
        "anodized_aluminium" => {
            let c = k.main(0xC8362B);
            let ls = vec![k.bump(vec![k.fine(0.35, 1)], 0.008), k.uneven(35.0, 0.40, 2)];
            k.recipe(k.base(c, 1.0, 0.31), ls, [0.16, 0.0, 0.06, 0.12, 0.04], ([0.916, 0.923, 0.924], 1.0, 0.24))
        }
        "foil" => {
            let c = k.metal([1.0, 0.72, 0.30]);
            // Flat creased facets: cones of three sizes cross each other.
            let ls = vec![k.bump(vec![k.pebbles(70.0, 0.0, 1.0, 1)], 9.0), k.bump(vec![k.pebbles(28.0, 0.0, 1.0, 2)], -4.0), k.bump(vec![k.cracks(45.0, 0.55, 1.0, 3)], 3.0), k.uneven(50.0, 0.26, 4)];
            k.recipe(k.base(c, 1.0, 0.16), ls, [0.0; 5], steel)
        }
        "car_paint" => {
            let c = k.main(0x8E1420);
            let ls = vec![
                // Aluminium flakes, each at its own angle.
                Layer { metallic: Some(1.0), roughness: Some(0.30), ..k.paint(vec![k.cells(0.5, 0.55, 0.95, 1)], shade(super::blend(c, [0.8, 0.8, 0.8], 0.16), 1.5), 0.55) },
                k.bump(vec![k.cloud(7.0, 0.2, 0.8, 2)], 0.006),
            ];
            let m = k.coated(k.base(c, 0.55, 0.42), 1.0, 0.04);
            Recipe { primer: true, ..k.recipe(m, ls, [0.0, 0.0, 0.08, 0.06, 0.10], steel) }
        }
        "powder_coat" => {
            let c = k.main(0x2F3439);
            let ls = vec![k.bump(vec![k.cloud(2.2, 0.2, 0.8, 1)], 0.05), k.uneven(60.0, 0.64, 2)];
            k.recipe(k.base(c, 0.0, 0.54), ls, [0.14, 0.0, 0.12, 0.05, 0.10], steel)
        }
        "chipped_paint" => {
            let c = k.main(0x3E7C86);
            let old = k.second(hex(0xC9B78C));
            let chip = |lo: f64| k.cloud(110.0, lo, lo + 0.015, 1);
            let ls = vec![
                k.stain(vec![k.cloud(200.0, 0.35, 0.8, 2)], [0.78, 0.76, 0.72], 0.8),
                k.uneven(50.0, 0.68, 3),
                Layer { height: k.mm(-0.25), roughness: Some(0.62), ..k.paint(vec![chip(0.53)], old, 1.0) },
                Layer { height: k.mm(-0.25), roughness: Some(0.80), ..k.paint(vec![chip(0.565)], [0.24, 0.075, 0.045], 1.0) },
                Layer { height: k.mm(-0.10), roughness: Some(0.88), ..k.paint(vec![chip(0.585)], [0.165, 0.052, 0.016], 1.0) },
                Layer { metallic: Some(0.8), roughness: Some(0.60), ..k.paint(vec![chip(0.62), k.cloud(12.0, 0.35, 0.6, 4)], [0.20, 0.17, 0.15], 0.8) },
            ];
            Recipe { primer: true, ..k.recipe(k.base(c, 0.0, 0.50), ls, [0.55, 0.12, 0.35, 0.10, 0.15], steel) }
        }
        "enamel" => {
            let c = k.main(0xF1EEE4);
            let ls = vec![k.bump(vec![k.cloud(30.0, 0.2, 0.8, 1)], 0.10), k.uneven(40.0, 0.16, 2), k.stain(vec![k.cloud(80.0, 0.45, 0.85, 3)], [0.93, 0.90, 0.82], 0.6)];
            k.recipe(k.base(c, 0.0, 0.10), ls, [0.22, 0.0, 0.14, 0.03, 0.05], (dark, 0.4, 0.5))
        }
        _ => return None,
    })
}
