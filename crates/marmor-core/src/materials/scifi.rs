//! Science fiction, electronics and things that shine by themselves.

use super::{blend, hex, not, shade, Kit, Recipe};
use crate::paint::{Layer, PatternKind as P};
use crate::paint_presets::reveal;

pub(super) fn recipe(name: &str, k: &Kit<'_>) -> Option<Recipe> {
    let steel = reveal("steel").ok()?;
    let none = [0.0; 5];
    Some(match name {
        "sci_fi_panels" => {
            let c = k.main(0xAEB4B8);
            let accent = k.second(hex(0xD8702A));
            let each = |mm: f64, lo, hi, n| k.pick(P::Panels, mm, lo, hi, n);
            let seam = |mm: f64, w: f64| k.pat(P::Panels, mm, w);
            let ls = vec![
                k.stain(vec![each(620.0, 0.0, 1.0, 1)], [0.66, 0.68, 0.72], 0.85),
                k.paint(vec![each(620.0, 0.90, 0.902, 2)], accent, 1.0),
                k.paint(vec![each(620.0, 0.72, 0.722, 3)], hex(0x2C3136), 1.0),
                k.rough(vec![each(620.0, 0.0, 1.0, 4)], 0.30, 0.8),
                k.bump(vec![each(620.0, 0.55, 0.552, 5)], 5.0),
                // Small hatches on some of the plates only.
                Layer { height: k.mm(-2.5), ..k.stain(vec![seam(155.0, 0.030), each(620.0, 0.60, 0.602, 6)], [0.25, 0.26, 0.28], 0.9) },
                k.stain(vec![each(155.0, 0.4, 1.0, 7), each(620.0, 0.60, 0.602, 6)], [0.70, 0.71, 0.74], 0.8),
                Layer { height: k.mm(-7.0), roughness: Some(0.75), ..k.stain(vec![seam(620.0, 0.016)], [0.10, 0.10, 0.11], 0.97) },
                Layer { height: k.mm(-2.5), ..k.stain(vec![k.pat(P::Dots, 77.5, 0.085), seam(620.0, 0.20), not(seam(620.0, 0.13))], [0.35, 0.36, 0.38], 0.9) },
                k.uneven(130.0, 0.52, 8),
            ];
            Recipe { primer: false, ..k.recipe(k.base(c, 0.15, 0.42), ls, [0.22, 0.0, 0.25, 0.12, 0.05], steel) }
        }
        "heat_tiles" => {
            let c = k.main(0x1B1C1F);
            let each = |lo, hi, n| k.pick(P::Grid, 152.0, lo, hi, n);
            let ls = vec![
                k.paint(vec![each(0.0, 1.0, 1)], shade(c, 3.2), 0.7),
                k.paint(vec![each(0.90, 0.902, 2)], hex(0x6A6C6F), 0.7),
                k.bump(vec![each(0.0, 1.0, 3)], 1.0),
                k.paint(vec![k.drawn(40.0, [1.0, 1.0, 6.0], 0.55, 0.8, 4)], hex(0x8A857C), 0.4),
                Layer { height: k.mm(-4.0), roughness: Some(0.95), ..k.paint(vec![k.pat(P::Grid, 152.0, 0.022)], hex(0x4A4743), 1.0) },
                k.bump(vec![k.fine(1.6, 5)], 0.08),
            ];
            k.recipe(k.base(c, 0.0, 0.74), ls, [0.10, 0.0, 0.10, 0.0, 0.08], (hex(0xD8D4CA), 0.0, 0.95))
        }
        "circuit_board" => {
            let c = k.main(0x0F4A2C);
            let copper = k.second([0.82, 0.62, 0.30]);
            let ls = vec![
                // Tracks under the green lacquer, pads of bare metal on top.
                Layer { height: k.mm(0.035), ..k.paint(vec![k.pat(P::Circuit, 5.2, 0.17)], shade(blend(c, copper, 0.16), 1.35), 0.95) },
                Layer { height: k.mm(0.045), metallic: Some(1.0), roughness: Some(0.28), ..k.paint(vec![k.pat(P::Dots, 5.2, 0.34), k.pick(P::Grid, 5.2, 0.45, 0.46, 1)], copper, 1.0) },
                Layer { metallic: Some(0.0), roughness: Some(0.9), ..k.paint(vec![k.pat(P::Dots, 5.2, 0.13), k.pick(P::Grid, 5.2, 0.45, 0.46, 1)], [0.004, 0.004, 0.004], 1.0) },
                k.uneven(26.0, 0.34, 2),
            ];
            k.recipe(k.base(c, 0.0, 0.24), ls, [0.0, 0.0, 0.06, 0.0, 0.10], (copper, 1.0, 0.3))
        }
        "solar_cells" => {
            let c = k.main(0x0B1838);
            let ls = vec![
                k.paint(vec![k.cells(22.0, 0.0, 1.0, 1)], shade(c, 2.6), 0.55),
                Layer { metallic: Some(1.0), roughness: Some(0.35), ..k.paint(vec![k.pat(P::Stripes, 52.0, 0.035)], [0.62, 0.63, 0.65], 0.95) },
                Layer { metallic: Some(1.0), roughness: Some(0.40), ..k.paint(vec![crate::paint::Mask::Pattern { kind: P::Stripes, scale: k.mm(3.2), tall: 1.0, angle: 90.0, width: 0.06, mapping: crate::paint::Mapping::Box }], [0.55, 0.57, 0.60], 0.6) },
                k.paint(vec![k.pat(P::Grid, 156.0, 0.030)], hex(0xD9DDE0), 1.0),
            ];
            k.recipe(k.coated(k.base(c, 0.25, 0.34), 1.0, 0.03), ls, [0.0, 0.0, 0.05, 0.0, 0.12], steel)
        }
        "energy_core" => {
            let c = k.main(0x35C8FF);
            let ls = vec![
                Layer { emissive: Some(c.map(|v| v * 1.8)), ..k.paint(vec![k.cells(34.0, 0.0, 1.0, 1)], shade(c, 0.3), 1.0) },
                Layer { emissive: Some(blend(c, [1.0; 3], 0.35).map(|v| v * 3.0)), ..k.layer(vec![k.pebbles(34.0, 0.45, 0.9, 1)], 0.9) },
                Layer { emissive: Some([0.0; 3]), height: k.mm(3.0), metallic: Some(1.0), roughness: Some(0.38), ..k.paint(vec![k.gaps(34.0, 0.74, 0.80, 1)], [0.07, 0.072, 0.08], 1.0) },
                Layer { emissive: Some([0.0; 3]), height: k.mm(-0.6), ..k.stain(vec![k.gaps(34.0, 0.93, 0.98, 1)], [0.3, 0.3, 0.32], 0.8) },
            ];
            k.recipe(k.base(shade(c, 0.4), 0.0, 0.25), ls, none, steel)
        }
        "neon" => {
            let c = k.main(0xFF3FA4);
            let mut m = k.base(shade(c, 0.5), 0.0, 0.2);
            m.emissive = c.map(crate::export::linear_to_srgb);
            m.emissive_strength = 2.2;
            k.recipe(m, Vec::new(), none, steel)
        }
        "screen" => {
            let c = k.main(0x3FD8C0);
            let line = |mm: f64, w: f64| crate::paint::Mask::Pattern { kind: P::Stripes, scale: k.mm(mm), tall: 1.0, angle: 90.0, width: w, mapping: crate::paint::Mapping::Box };
            let ls = vec![
                Layer { emissive: Some(shade(c, 0.10)), ..k.layer(vec![k.cloud(260.0, 0.2, 0.8, 1)], 1.0) },
                Layer { emissive: Some(c.map(|v| v * 1.6)), ..k.layer(vec![line(12.0, 0.45), k.pick(P::Bricks, 62.0, 0.42, 0.43, 2)], 0.95) },
                Layer { emissive: Some(shade(c, 0.35)), ..k.layer(vec![k.pat(P::Grid, 50.0, 0.03)], 0.8) },
                Layer { emissive: Some([0.0; 3]), ..k.layer(vec![line(2.0, 0.35)], 0.55) },
            ];
            k.recipe(k.base([0.006, 0.007, 0.008], 0.0, 0.08), ls, [0.0, 0.0, 0.05, 0.04, 0.10], steel)
        }
        "hologram" => {
            let c = k.main(0x46C6FF);
            let mut m = k.base(c, 0.0, 0.4);
            m.color[3] = 0.22;
            m.emissive = c.map(crate::export::linear_to_srgb);
            m.emissive_strength = 0.8;
            m.double_sided = true;
            // Brighter at the rim, where a projection is seen edge on.
            m = k.finish(m, |f, maps| {
                (f.sheen, f.sheen_roughness) = (c, 0.25);
                maps.alpha = crate::texture::AlphaMode::Blend;
            });
            k.recipe(m, Vec::new(), none, steel)
        }
        _ => return None,
    })
}
