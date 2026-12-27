//! Plastics, rubber, wax, paper, glass and liquids.

use super::{hex, shade, Bare, Kit, Recipe};
use crate::mesh::Material;
use crate::paint::{Layer, PatternKind as P};

pub(super) fn recipe(name: &str, k: &Kit<'_>) -> Option<Recipe> {
    let scuffed = |c: [f32; 3]| -> Bare { (c.map(|v| v * 0.6 + 0.22), 0.0, 0.6) };
    // Glass is drawn by the engine, not baked: only its values count.
    let clear = |c: [f32; 3], rough: f32, ior: f32, alpha: f32, depth: f64| {
        let mut m = k.finish(k.base(c, 0.0, rough), |f, _| {
            f.thickness = k.mm(depth) as f32;
            f.tint = c;
            f.tint_distance = k.mm(depth * 1.5) as f32;
        });
        m.transmission = 0.96;
        m.ior = ior;
        m.color[3] = alpha;
        k.recipe(m, Vec::new(), [0.0; 5], ([0.8; 3], 0.0, 0.5))
    };
    Some(match name {
        "glossy_plastic" => {
            let c = k.main(0xC9302C);
            let ls = vec![k.uneven(60.0, 0.17, 1), k.bump(vec![k.cloud(26.0, 0.2, 0.8, 2)], 0.02)];
            k.recipe(k.base(c, 0.0, 0.11), ls, [0.06, 0.0, 0.06, 0.12, 0.08], scuffed(c))
        }
        "polymer_grip" => {
            let c = k.main(0x222326);
            let ls = vec![k.bump(vec![k.pebbles(1.5, 0.35, 0.85, 1)], 0.35), k.stain(vec![k.gaps(1.5, 0.6, 1.0, 1)], [0.6, 0.6, 0.6], 0.6), k.uneven(20.0, 0.78, 2)];
            k.recipe(k.base(c, 0.0, 0.66), ls, [0.14, 0.0, 0.18, 0.06, 0.10], scuffed(c))
        }
        "tire_rubber" => {
            let c = k.metal([0.023, 0.023, 0.024]);
            let ls = vec![
                k.paint(vec![k.cloud(130.0, 0.42, 0.85, 1)], [0.060, 0.057, 0.054], 0.7),
                k.uneven(30.0, 0.94, 2),
                k.bump(vec![k.cloud(3.0, 0.2, 0.8, 3)], 0.10),
                k.stain(vec![k.cracks(26.0, 0.96, 0.995, 4), k.cloud(160.0, 0.5, 0.65, 5)], [0.4, 0.4, 0.4], 0.7),
            ];
            k.recipe(k.base(c, 0.0, 0.78), ls, [0.20, 0.0, 0.25, 0.0, 0.35], ([0.075, 0.074, 0.072], 0.0, 0.9))
        }
        "silicone" => {
            let c = k.main(0x4FB3A5);
            let ls = vec![k.uneven(30.0, 0.54, 1), k.bump(vec![k.fine(0.6, 2)], 0.012)];
            k.recipe(k.base(c, 0.0, 0.44), ls, [0.0, 0.0, 0.05, 0.0, 0.18], scuffed(c))
        }
        "foam" => {
            let c = k.main(0xE3C75A);
            let ls = vec![
                k.stain(vec![k.pebbles(3.2, 0.45, 0.8, 1)], [0.42, 0.40, 0.36], 0.85),
                k.bump(vec![k.pebbles(3.2, 0.3, 0.85, 1)], -1.5),
                k.stain(vec![k.pebbles(7.0, 0.62, 0.8, 2), k.cells(7.0, 0.7, 0.71, 2)], [0.30, 0.28, 0.25], 0.8),
                k.stain(vec![k.cloud(130.0, 0.4, 0.85, 3)], [0.90, 0.84, 0.72], 0.7),
            ];
            k.recipe(k.base(c, 0.0, 0.97), ls, [0.0, 0.0, 0.15, 0.0, 0.05], scuffed(c))
        }
        "vinyl" => {
            let c = k.main(0x2B2D33);
            let ls = vec![
                Layer { height: k.mm(-0.22), roughness: Some(0.62), ..k.stain(vec![k.gaps(3.4, 0.72, 0.98, 1)], [0.6, 0.6, 0.6], 0.8) },
                k.bump(vec![k.cloud(90.0, 0.2, 0.8, 2)], 1.0),
                k.uneven(70.0, 0.50, 3),
            ];
            k.recipe(k.base(c, 0.0, 0.40), ls, [0.10, 0.0, 0.14, 0.05, 0.08], scuffed(c))
        }
        "epoxy" => {
            let c = k.main(0x6E7F86);
            let ls = vec![
                k.paint(vec![k.cloud(620.0, 0.42, 0.7, 1)], shade(c, 1.3), 0.6),
                k.stain(vec![k.cloud(210.0, 0.35, 0.85, 2)], [0.86, 0.87, 0.88], 0.6),
                k.bump(vec![k.cloud(300.0, 0.2, 0.8, 4)], 0.5),
                k.uneven(260.0, 0.13, 5),
            ];
            k.recipe(k.base(c, 0.0, 0.07), ls, [0.0, 0.0, 0.10, 0.10, 0.10], scuffed(c))
        }
        "wax" => {
            let c = k.main(0xEADFC4);
            let ls = vec![
                k.paint(vec![k.cloud(45.0, 0.45, 0.85, 1)], shade(c, 1.12), 0.6),
                k.stain(vec![k.cloud(80.0, 0.45, 0.85, 2)], [0.93, 0.86, 0.72], 0.7),
                k.bump(vec![k.drawn(14.0, [1.0, 1.0, 4.0], 0.2, 0.8, 3)], 0.5),
                k.uneven(20.0, 0.46, 4),
            ];
            k.recipe(k.base(c, 0.0, 0.34), ls, [0.10, 0.0, 0.10, 0.04, 0.08], (shade(c, 1.1), 0.0, 0.6))
        }
        "paper" => {
            let c = k.metal([0.794, 0.80, 0.80]);
            let ls = vec![k.stain(vec![k.cloud(3.0, 0.35, 0.8, 1)], [0.955, 0.955, 0.95], 0.7), k.bump(vec![k.fine(0.6, 2)], 0.010), k.bump(vec![k.cloud(130.0, 0.2, 0.8, 3)], 0.4)];
            k.recipe(k.base(c, 0.0, 0.86), ls, [0.0, 0.0, 0.05, 0.0, 0.0], ([0.72, 0.70, 0.66], 0.0, 0.95))
        }
        "cardboard" => {
            let c = k.main(0xB58C5E);
            let ls = vec![
                // The flutes show through the liner.
                k.stain(vec![k.pat(P::Waves, 6.5, 0.5)], [0.92, 0.91, 0.90], 0.7),
                k.bump(vec![k.pat(P::Waves, 6.5, 0.5)], 0.10),
                k.stain(vec![k.drawn(1.6, [8.0, 1.0, 1.0], 0.5, 0.8, 1)], [0.78, 0.74, 0.70], 0.5),
                k.stain(vec![k.cloud(160.0, 0.4, 0.8, 2)], [0.88, 0.85, 0.81], 0.7),
            ];
            k.recipe(k.base(c, 0.0, 0.88), ls, [0.25, 0.0, 0.14, 0.0, 0.05], (hex(0xD0B088), 0.0, 0.95))
        }
        "parchment" => {
            let c = k.main(0xDCC596);
            let ls = vec![
                k.stain(vec![k.cloud(120.0, 0.35, 0.8, 1)], [0.80, 0.70, 0.54], 0.8),
                k.stain(vec![k.cloud(36.0, 0.60, 0.68, 2)], [0.66, 0.52, 0.36], 0.6),
                k.stain(vec![k.cloud(5.0, 0.5, 0.85, 3)], [0.86, 0.80, 0.70], 0.6),
                k.bump(vec![k.cloud(50.0, 0.2, 0.8, 4)], 0.8),
                k.bump(vec![k.cracks(40.0, 0.92, 1.0, 5)], 0.10),
            ];
            k.recipe(k.base(c, 0.0, 0.80), ls, [0.32, 0.0, 0.25, 0.0, 0.0], (hex(0x8A6A42), 0.0, 0.95))
        }
        "frosted_glass" => clear(k.metal([0.92, 0.95, 0.95]), 0.48, 1.5, 0.62, 5.0),
        "tinted_glass" => clear(k.main(0x3E5A50), 0.03, 1.5, 0.50, 6.0),
        "water" => clear(k.metal([0.80, 0.92, 0.94]), 0.02, 1.333, 0.35, 260.0),
        "gem" => {
            let r = clear(k.main(0xB0122E), 0.0, 1.77, 0.78, 4.0);
            Recipe { mat: Material { double_sided: true, ..r.mat }, ..r }
        }
        "amber" => clear(k.main(0xD9861A), 0.05, 1.54, 0.80, 12.0),
        _ => return None,
    })
}
