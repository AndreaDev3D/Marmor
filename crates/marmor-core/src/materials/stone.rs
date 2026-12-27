//! Stone, and walls and floors built of it.

use super::{blend, hex, not, shade, Bare, Kit, Recipe};
use crate::paint::{Layer, PatternKind};
use PatternKind as P;

pub(super) fn recipe(name: &str, k: &Kit<'_>) -> Option<Recipe> {
    // Broken stone and cement are paler than their weathered skin.
    let raw = |c: [f32; 3]| -> Bare { (blend(c, [0.6, 0.58, 0.54], 0.45), 0.0, 0.9) };
    let polished = [0.0, 0.0, 0.12, 0.04, 0.06];
    let outdoor = [0.0, 0.0, 0.30, 0.0, 0.12];
    Some(match name {
        "marble" => {
            let c = k.metal([0.83, 0.79, 0.753]);
            let vein = k.second([0.16, 0.165, 0.175]);
            let ls = vec![
                k.paint(vec![k.cloud(330.0, 0.42, 0.85, 1)], blend(c, vein, 0.35), 0.8),
                k.paint(vec![k.veins(420.0, 0.72, 1.0, 2), k.cloud(200.0, 0.38, 0.62, 3)], vein, 0.55),
                k.paint(vec![k.veins(420.0, 0.955, 1.0, 2), k.cloud(200.0, 0.34, 0.55, 3)], vein, 0.85),
                k.paint(vec![k.veins(130.0, 0.95, 1.0, 4), k.cloud(260.0, 0.48, 0.66, 5)], vein, 0.5),
                k.uneven(120.0, 0.14, 6),
            ];
            k.recipe(k.base(c, 0.0, 0.09), ls, polished, raw(c))
        }
        "black_marble" => {
            let c = k.main(0x17171A);
            let vein = k.second([0.62, 0.58, 0.52]);
            let ls = vec![
                k.paint(vec![k.cloud(260.0, 0.45, 0.85, 1)], shade(c, 2.4), 0.7),
                k.paint(vec![k.veins(380.0, 0.965, 0.995, 2), k.cloud(170.0, 0.42, 0.6, 3)], vein, 0.9),
                k.paint(vec![k.veins(120.0, 0.96, 1.0, 4), k.cloud(230.0, 0.52, 0.66, 5)], vein, 0.6),
                k.paint(vec![k.veins(520.0, 0.978, 1.0, 6), k.cloud(300.0, 0.45, 0.62, 7)], hex(0xB08443), 0.85),
                k.uneven(120.0, 0.13, 8),
            ];
            k.recipe(k.base(c, 0.0, 0.08), ls, polished, raw(c))
        }
        "limestone" => {
            let c = k.main(0xD3C9B2);
            let ls = vec![
                k.stain(vec![k.cloud(240.0, 0.35, 0.8, 1)], [0.80, 0.77, 0.70], 0.8),
                k.paint(vec![k.cells(9.0, 0.80, 0.86, 2), k.cloud(6.0, 0.45, 0.6, 3)], shade(c, 1.2), 0.7),
                Layer { height: k.mm(-1.2), ..k.stain(vec![k.pebbles(14.0, 0.72, 0.80, 4), k.cells(14.0, 0.62, 0.63, 4)], [0.5, 0.46, 0.4], 0.8) },
                k.bump(vec![k.cloud(16.0, 0.2, 0.8, 5)], 0.7),
            ];
            k.recipe(k.base(c, 0.0, 0.84), ls, outdoor, raw(c))
        }
        "slate" => {
            let c = k.main(0x4A5058);
            // Split along the bed: flat steps with ragged borders.
            let step = |cut: f64, seed: u64| k.drawn(170.0, [1.3, 1.0, 1.0], cut, cut + 0.012, seed);
            let ls = vec![
                k.stain(vec![k.cloud(150.0, 0.35, 0.8, 1)], [0.72, 0.74, 0.80], 0.8),
                Layer { height: k.mm(1.4), ..k.stain(vec![step(0.42, 2)], [1.0, 0.99, 0.97], 0.4) },
                k.bump(vec![step(0.52, 2)], 1.2),
                k.bump(vec![step(0.63, 2)], 1.6),
                k.paint(vec![k.cloud(90.0, 0.62, 0.8, 3)], hex(0x6E5A45), 0.45),
                k.bump(vec![k.drawn(9.0, [4.0, 1.0, 1.0], 0.3, 0.7, 4)], 0.25),
                k.uneven(40.0, 0.70, 5),
            ];
            k.recipe(k.base(c, 0.0, 0.56), ls, outdoor, raw(c))
        }
        "basalt" => {
            let c = k.main(0x3A3A3C);
            let ls = vec![
                k.stain(vec![k.cloud(200.0, 0.35, 0.8, 1)], [0.62, 0.62, 0.64], 0.8),
                k.bump(vec![k.cloud(140.0, 0.2, 0.8, 2)], 9.0),
                k.bump(vec![k.cloud(12.0, 0.2, 0.8, 3)], 0.9),
                // Gas holes.
                Layer { height: k.mm(-2.6), ..k.stain(vec![k.pebbles(18.0, 0.62, 0.78, 4), k.cells(18.0, 0.45, 0.46, 4)], [0.35, 0.35, 0.36], 0.85) },
                k.paint(vec![k.cells(3.0, 0.93, 0.95, 5)], shade(c, 2.6), 0.6),
            ];
            k.recipe(k.base(c, 0.0, 0.86), ls, outdoor, raw(c))
        }
        "travertine" => {
            let c = k.main(0xDCCBAA);
            let bed = [9.0, 9.0, 1.0];
            let ls = vec![
                k.stain(vec![k.drawn(48.0, bed, 0.35, 0.65, 1)], [0.80, 0.70, 0.56], 0.75),
                k.paint(vec![k.drawn(15.0, [14.0, 14.0, 1.0], 0.52, 0.72, 2)], shade(c, 1.22), 0.6),
                Layer { height: k.mm(-1.8), roughness: Some(0.9), ..k.stain(vec![k.drawn(6.0, [5.0, 5.0, 1.0], 0.66, 0.70, 3), k.drawn(60.0, bed, 0.45, 0.6, 4)], [0.40, 0.33, 0.24], 0.9) },
                k.uneven(90.0, 0.34, 5),
            ];
            k.recipe(k.base(c, 0.0, 0.24), ls, polished, raw(c))
        }
        "terrazzo" => {
            let c = k.main(0xCFCBC2);
            let chip = k.second(hex(0x8C4A3A));
            // Round chips of three stones; the gaps stay cement.
            let grain = |mm: f64, lo: f64, seed: u64, c: [f32; 3]| k.paint(vec![k.cells(mm, lo, lo + 0.004, seed), not(k.gaps(mm, 0.80, 0.84, seed))], c, 1.0);
            let ls = vec![
                k.stain(vec![k.cloud(300.0, 0.4, 0.8, 1)], [0.90, 0.89, 0.86], 0.7),
                grain(9.0, 0.60, 2, hex(0x5C5A58)),
                grain(13.0, 0.62, 3, hex(0xF2EEE6)),
                grain(17.0, 0.66, 4, chip),
                grain(21.0, 0.78, 5, blend(chip, [0.5, 0.42, 0.3], 0.5)),
                k.uneven(150.0, 0.18, 6),
            ];
            k.recipe(k.base(c, 0.0, 0.12), ls, polished, raw(c))
        }
        "onyx" => {
            let c = k.main(0xC9A46B);
            let dark = k.second(shade(c, 0.30));
            let ls = vec![
                k.paint(vec![k.drawn(48.0, [4.0, 4.0, 1.0], 0.44, 0.48, 1)], dark, 0.75),
                k.paint(vec![k.drawn(48.0, [4.0, 4.0, 1.0], 0.53, 0.60, 1)], blend(c, [0.9, 0.86, 0.76], 0.7), 0.85),
                k.paint(vec![k.drawn(20.0, [6.0, 6.0, 1.0], 0.56, 0.70, 2)], blend(c, [0.9, 0.86, 0.76], 0.5), 0.6),
                k.paint(vec![k.cloud(30.0, 0.6, 0.85, 3)], [0.88, 0.85, 0.78], 0.5),
            ];
            k.recipe(k.base(c, 0.0, 0.07), ls, [0.0, 0.0, 0.08, 0.03, 0.03], raw(c))
        }
        "obsidian" => {
            let c = k.main(0x0C0B0D);
            let ls = vec![
                k.paint(vec![k.drawn(30.0, [3.0, 1.0, 1.0], 0.55, 0.75, 1)], shade(c, 5.0), 0.5),
                // Shell-like fracture.
                k.bump(vec![k.pebbles(60.0, 0.0, 1.0, 2)], -5.0),
                k.uneven(30.0, 0.10, 3),
            ];
            k.recipe(k.base(c, 0.0, 0.04), ls, [0.0, 0.0, 0.05, 0.05, 0.08], ([0.06, 0.06, 0.065], 0.0, 0.3))
        }
        "lava" => {
            let c = k.main(0x1A1614);
            let glow = k.second([1.0, 0.16, 0.012]);
            let crack = |lo: f64, hi: f64| k.cracks(520.0, lo, hi, 1);
            let ls = vec![
                k.bump(vec![k.cloud(260.0, 0.2, 0.8, 2)], 45.0),
                k.bump(vec![k.drawn(60.0, [1.0, 3.0, 1.0], 0.2, 0.8, 3)], 12.0),
                k.paint(vec![k.cloud(180.0, 0.4, 0.8, 4)], shade(c, 2.6), 0.6),
                Layer { height: k.mm(-60.0), emissive: Some(shade(glow, 0.35)), ..k.paint(vec![crack(0.70, 0.95)], [0.03, 0.004, 0.0], 0.9) },
                Layer { emissive: Some(glow.map(|v| v * 1.6)), ..k.layer(vec![crack(0.88, 0.99)], 1.0) },
                Layer { emissive: Some(blend(glow, [1.0, 0.50, 0.08], 0.55).map(|v| v * 2.6)), ..k.layer(vec![crack(0.95, 1.0), k.cloud(400.0, 0.35, 0.6, 5)], 1.0) },
            ];
            k.recipe(k.base(c, 0.0, 0.82), ls, [0.0, 0.0, 0.0, 0.0, 0.08], raw(c))
        }
        "brick_wall" => {
            let c = k.main(0x9C4A34);
            let mortar = k.second(hex(0xB9B2A5));
            let brick = |lo, hi, n| k.pick(P::Bricks, 225.0, lo, hi, n);
            let ls = vec![
                k.stain(vec![brick(0.30, 0.95, 1)], [0.48, 0.44, 0.46], 0.85),
                k.paint(vec![brick(0.62, 1.0, 2)], hex(0xC47A50), 0.55),
                k.stain(vec![k.cloud(60.0, 0.4, 0.8, 3)], [0.70, 0.66, 0.64], 0.75),
                k.paint(vec![k.cloud(8.0, 0.55, 0.8, 4)], shade(c, 1.5), 0.35),
                k.bump(vec![k.cloud(20.0, 0.2, 0.8, 5)], 2.2),
                k.bump(vec![brick(0.0, 1.0, 6)], 3.0),
                Layer { height: k.mm(-7.0), roughness: Some(0.95), ..k.paint(vec![k.pat(P::Bricks, 225.0, 0.17)], mortar, 1.0) },
                k.stain(vec![k.pat(P::Bricks, 225.0, 0.17), k.cloud(120.0, 0.4, 0.7, 7)], [0.62, 0.60, 0.57], 0.8),
            ];
            k.recipe(k.base(c, 0.0, 0.86), ls, [0.0, 0.0, 0.30, 0.0, 0.08], raw(c))
        }
        "stone_wall" => {
            let c = k.main(0x8D857A);
            let mortar = k.second(hex(0xA9A294));
            let ls = vec![
                k.stain(vec![k.pick(P::Rubble, 230.0, 0.10, 0.95, 1)], [0.50, 0.49, 0.50], 0.85),
                k.paint(vec![k.pick(P::Rubble, 230.0, 0.70, 0.74, 1)], hex(0x9A7B5C), 0.6),
                k.stain(vec![k.cloud(90.0, 0.35, 0.8, 2)], [0.68, 0.66, 0.62], 0.8),
                k.bump(vec![k.pat(P::Cobbles, 230.0, 0.08)], 26.0),
                k.bump(vec![k.cloud(70.0, 0.2, 0.8, 3)], 14.0),
                k.stain(vec![k.cloud(16.0, 0.5, 0.85, 5)], [0.74, 0.73, 0.70], 0.6),
                k.bump(vec![k.cloud(11.0, 0.2, 0.8, 6)], 1.6),
                Layer { height: k.mm(-22.0), roughness: Some(0.95), flatten: 0.6, ..k.paint(vec![k.pat(P::Rubble, 230.0, 0.10)], mortar, 1.0) },
                k.stain(vec![k.pat(P::Rubble, 230.0, 0.13), k.cloud(140.0, 0.42, 0.7, 4)], [0.55, 0.53, 0.50], 0.8),
            ];
            k.recipe(k.base(c, 0.0, 0.88), ls, [0.0, 0.0, 0.25, 0.0, 0.08], raw(c))
        }
        "cobblestone" => {
            let c = k.main(0x7E7A74);
            let earth = k.second(hex(0x4A4036));
            let ls = vec![
                k.stain(vec![k.pick(P::Rubble, 110.0, 0.05, 0.95, 1)], [0.52, 0.53, 0.56], 0.85),
                k.stain(vec![k.cloud(35.0, 0.35, 0.8, 2)], [0.72, 0.70, 0.68], 0.7),
                k.bump(vec![k.pat(P::Cobbles, 110.0, 0.06)], 24.0),
                k.bump(vec![k.cloud(14.0, 0.2, 0.8, 3)], 1.4),
                Layer { height: k.mm(-6.0), roughness: Some(0.97), ..k.paint(vec![k.pat(P::Rubble, 110.0, 0.13)], earth, 1.0) },
                k.rough(vec![k.pat(P::Cobbles, 110.0, 0.40)], 0.55, 0.7),
            ];
            k.recipe(k.base(c, 0.0, 0.78), ls, [0.0, 0.0, 0.15, 0.0, 0.05], raw(c))
        }
        "flagstone" => {
            let c = k.main(0x9A9083);
            let joint = k.second(hex(0x5B5348));
            let ls = vec![
                k.stain(vec![k.pick(P::Rubble, 480.0, 0.05, 0.95, 1)], [0.62, 0.62, 0.66], 0.85),
                k.paint(vec![k.pick(P::Rubble, 480.0, 0.66, 0.70, 1)], hex(0xA58A6C), 0.5),
                k.stain(vec![k.cloud(160.0, 0.35, 0.8, 2)], [0.74, 0.72, 0.68], 0.8),
                k.bump(vec![k.drawn(110.0, [2.0, 1.2, 1.0], 0.3, 0.7, 3)], 5.0),
                k.bump(vec![k.cloud(12.0, 0.2, 0.8, 4)], 0.8),
                Layer { height: k.mm(-14.0), roughness: Some(0.96), flatten: 0.5, ..k.paint(vec![k.pat(P::Rubble, 480.0, 0.045)], joint, 1.0) },
            ];
            k.recipe(k.base(c, 0.0, 0.80), ls, [0.0, 0.0, 0.18, 0.0, 0.10], raw(c))
        }
        "cast_concrete" => {
            let c = k.main(0xA3A29D);
            let joint = |w: f64| k.pat(P::Grid, 1200.0, w);
            let ls = vec![
                // Every panel cured a little differently.
                k.stain(vec![k.pick(P::Grid, 1200.0, 0.0, 1.0, 1)], [0.84, 0.84, 0.85], 0.8),
                k.stain(vec![k.cloud(520.0, 0.35, 0.8, 2)], [0.78, 0.77, 0.75], 0.75),
                k.stain(vec![k.drawn(70.0, [1.0, 1.0, 7.0], 0.52, 0.75, 3)], [0.76, 0.75, 0.73], 0.5),
                Layer { height: k.mm(-2.0), ..k.stain(vec![k.pebbles(26.0, 0.80, 0.86, 4), k.cells(26.0, 0.55, 0.56, 4)], [0.45, 0.45, 0.44], 0.85) },
                k.bump(vec![k.cloud(30.0, 0.2, 0.8, 5)], 0.5),
                Layer { height: k.mm(-9.0), ..k.stain(vec![joint(0.010)], [0.30, 0.30, 0.30], 0.95) },
                Layer { height: k.mm(-14.0), ..k.stain(vec![k.pat(P::Dots, 600.0, 0.042)], [0.36, 0.36, 0.36], 0.95) },
            ];
            k.recipe(k.base(c, 0.0, 0.74), ls, [0.08, 0.0, 0.25, 0.0, 0.08], ([0.42, 0.41, 0.38], 0.0, 0.9))
        }
        "plaster" => {
            let c = k.main(0xE6E1D6);
            let ls = vec![k.stain(vec![k.cloud(480.0, 0.4, 0.85, 1)], [0.90, 0.88, 0.84], 0.8), k.bump(vec![k.drawn(110.0, [2.5, 2.5, 1.0], 0.25, 0.75, 2)], 0.9), k.bump(vec![k.cloud(7.0, 0.2, 0.8, 3)], 0.16)];
            k.recipe(k.base(c, 0.0, 0.88), ls, [0.10, 0.0, 0.16, 0.0, 0.03], ([0.60, 0.57, 0.52], 0.0, 0.95))
        }
        "stucco" => {
            let c = k.main(0xD9CDB6);
            let ls = vec![
                k.stain(vec![k.cloud(380.0, 0.4, 0.85, 1)], [0.84, 0.80, 0.74], 0.8),
                k.bump(vec![k.pebbles(9.0, 0.15, 0.85, 2)], 2.4),
                k.bump(vec![k.cloud(16.0, 0.35, 0.7, 3)], 2.0),
                k.stain(vec![k.gaps(9.0, 0.7, 1.0, 2)], [0.80, 0.78, 0.74], 0.6),
            ];
            k.recipe(k.base(c, 0.0, 0.93), ls, [0.0, 0.0, 0.25, 0.0, 0.05], raw(c))
        }
        "old_plaster" => {
            let c = k.main(0xD8CCB2);
            let brick = k.second(hex(0x96503C));
            // The same clouds decide where the plaster is gone and where its broken rim shows.
            let gone = |lo: f64| k.cloud(520.0, lo, lo + 0.006, 1);
            let joints = || k.pat(P::Bricks, 225.0, 0.17);
            let ls = vec![
                k.stain(vec![k.cloud(300.0, 0.35, 0.8, 2)], [0.76, 0.72, 0.64], 0.85),
                k.stain(vec![k.drawn(60.0, [1.0, 1.0, 8.0], 0.5, 0.75, 3)], [0.70, 0.66, 0.58], 0.6),
                k.bump(vec![k.cloud(60.0, 0.2, 0.8, 4)], 1.4),
                Layer { height: k.mm(-1.0), ..k.stain(vec![k.cracks(330.0, 0.965, 0.99, 5)], [0.30, 0.27, 0.23], 0.8) },
                Layer { height: k.mm(-5.0), roughness: Some(0.96), ..k.paint(vec![gone(0.53)], hex(0xA89F8E), 1.0) },
                Layer { height: k.mm(-7.0), flatten: 0.7, roughness: Some(0.9), ..k.paint(vec![gone(0.548)], brick, 1.0) },
                k.stain(vec![gone(0.548), k.pick(P::Bricks, 225.0, 0.2, 1.0, 6)], [0.50, 0.46, 0.46], 0.85),
                k.bump(vec![gone(0.548), k.cloud(18.0, 0.2, 0.8, 7)], 2.0),
                Layer { height: k.mm(-7.0), roughness: Some(0.95), ..k.paint(vec![gone(0.548), joints()], hex(0xA39B8C), 1.0) },
            ];
            k.recipe(k.base(c, 0.0, 0.90), ls, [0.0, 0.0, 0.32, 0.0, 0.08], raw(c))
        }
        "adobe" => {
            let c = k.main(0xB98A60);
            let ls = vec![
                k.stain(vec![k.cloud(420.0, 0.35, 0.8, 1)], [0.76, 0.72, 0.68], 0.8),
                k.bump(vec![k.cloud(230.0, 0.2, 0.8, 2)], 14.0),
                k.bump(vec![k.cloud(30.0, 0.2, 0.8, 3)], 2.5),
                // Straw.
                Layer { height: k.mm(0.8), ..k.paint(vec![k.drawn(5.0, [9.0, 1.0, 1.0], 0.70, 0.74, 4)], hex(0xD9BE84), 0.8) },
                Layer { height: k.mm(-1.5), ..k.stain(vec![k.cracks(300.0, 0.955, 0.99, 5), k.cloud(500.0, 0.4, 0.6, 6)], [0.45, 0.40, 0.35], 0.85) },
            ];
            k.recipe(k.base(c, 0.0, 0.95), ls, [0.0, 0.0, 0.20, 0.0, 0.10], raw(c))
        }
        "ceramic_tiles" => {
            let c = k.main(0xE9EDEA);
            let grout = k.second(hex(0x8E8B84));
            let tile = |lo, hi, n| k.pick(P::Grid, 150.0, lo, hi, n);
            let ls = vec![
                k.stain(vec![tile(0.1, 1.0, 1)], [0.90, 0.92, 0.93], 0.9),
                k.bump(vec![tile(0.0, 1.0, 2)], 0.35),
                k.bump(vec![k.cloud(60.0, 0.2, 0.8, 3)], 0.25),
                k.uneven(80.0, 0.12, 4),
                // The glaze rounds off towards the joint.
                k.bump(vec![k.pat(P::Grid, 150.0, 0.055)], -0.7),
                Layer { height: k.mm(-1.2), roughness: Some(0.92), flatten: 0.8, ..k.paint(vec![k.pat(P::Grid, 150.0, 0.026)], grout, 1.0) },
                k.stain(vec![k.pat(P::Grid, 150.0, 0.026), k.cloud(120.0, 0.4, 0.75, 5)], [0.48, 0.45, 0.40], 0.8),
            ];
            k.recipe(k.base(c, 0.0, 0.07), ls, [0.0, 0.0, 0.10, 0.0, 0.03], ([0.52, 0.42, 0.33], 0.0, 0.85))
        }
        "checker_tiles" => {
            let c = k.main(0xECE7DC);
            let other = k.second(hex(0x1B1B1D));
            let ls = vec![
                k.paint(vec![k.pat(P::Checker, 600.0, 0.5)], other, 1.0),
                k.stain(vec![k.cloud(120.0, 0.4, 0.8, 1)], [0.84, 0.83, 0.82], 0.7),
                k.paint(vec![k.veins(160.0, 0.93, 1.0, 2), k.cloud(140.0, 0.45, 0.62, 3)], [0.42, 0.41, 0.40], 0.45),
                k.uneven(160.0, 0.17, 4),
                Layer { height: k.mm(-0.8), roughness: Some(0.9), ..k.paint(vec![k.pat(P::Grid, 300.0, 0.010)], hex(0x6F6B64), 1.0) },
            ];
            k.recipe(k.base(c, 0.0, 0.10), ls, [0.0, 0.0, 0.12, 0.05, 0.05], raw(c))
        }
        "roof_tiles" => {
            let c = k.main(0xA9573A);
            let ls = vec![
                k.stain(vec![k.pick(P::Scales, 200.0, 0.1, 1.0, 1)], [0.52, 0.48, 0.48], 0.85),
                k.paint(vec![k.pick(P::Scales, 200.0, 0.72, 0.9, 2)], hex(0xC98A5E), 0.5),
                k.stain(vec![k.cloud(90.0, 0.35, 0.8, 3)], [0.70, 0.67, 0.64], 0.8),
                k.bump(vec![k.pat(P::Scales, 200.0, 0.5)], 28.0),
                k.bump(vec![k.cloud(22.0, 0.2, 0.8, 4)], 1.5),
                k.stain(vec![not(k.pat(P::Scales, 200.0, 0.5))], [0.35, 0.32, 0.30], 0.7),
                k.paint(vec![k.cloud(130.0, 0.60, 0.72, 5)], hex(0x8C8A6A), 0.5),
            ];
            k.recipe(k.base(c, 0.0, 0.85), ls, [0.0, 0.0, 0.22, 0.0, 0.10], raw(c))
        }
        "roof_shingles" => {
            let c = k.main(0x55585E);
            let ls = vec![
                k.stain(vec![k.pick(P::Shingles, 240.0, 0.0, 1.0, 1)], [0.55, 0.55, 0.58], 0.85),
                k.paint(vec![k.pick(P::Shingles, 240.0, 0.74, 0.9, 2)], hex(0x6E6459), 0.55),
                k.stain(vec![k.drawn(30.0, [1.0, 1.0, 5.0], 0.4, 0.75, 3)], [0.76, 0.75, 0.74], 0.6),
                k.bump(vec![k.pat(P::Shingles, 240.0, 0.04)], 12.0),
                k.bump(vec![k.drawn(16.0, [1.0, 1.0, 4.0], 0.2, 0.8, 4)], 1.0),
                k.stain(vec![not(k.pat(P::Shingles, 240.0, 0.04))], [0.30, 0.30, 0.31], 0.6),
            ];
            k.recipe(k.base(c, 0.0, 0.78), ls, [0.0, 0.0, 0.18, 0.0, 0.10], raw(c))
        }
        _ => return None,
    })
}
