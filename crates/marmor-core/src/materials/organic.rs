//! Skin, bone, plants and other grown things.

use super::{blend, hex, not, shade, Bare, Kit, Recipe};
use crate::mesh::Material;
use crate::paint::{Layer, PatternKind as P};

pub(super) fn recipe(name: &str, k: &Kit<'_>) -> Option<Recipe> {
    let none = [0.0; 5];
    let bare = |c: [f32; 3]| -> Bare { (shade(c, 1.4), 0.0, 0.8) };
    Some(match name {
        "skin" => {
            let c = k.metal([0.62, 0.39, 0.28]);
            // Blood under the skin: redder in patches, greyer where it is thin.
            let red = k.second([c[0] * 0.98, c[1] * 0.60, c[2] * 0.52]);
            let ls = vec![
                k.paint(vec![k.cloud(90.0, 0.42, 0.85, 1)], red, 0.55),
                k.paint(vec![k.cloud(55.0, 0.48, 0.85, 2)], [c[0] * 0.90, c[1] * 0.92, c[2] * 0.78], 0.5),
                k.stain(vec![k.cloud(9.0, 0.42, 0.8, 3)], [0.90, 0.82, 0.80], 0.6),
                // Freckles, pores and the fine net of lines between them.
                k.stain(vec![k.cells(4.0, 0.955, 0.96, 4), k.pebbles(4.0, 0.45, 0.7, 4), k.cloud(120.0, 0.45, 0.65, 5)], [0.62, 0.46, 0.38], 0.55),
                Layer { height: k.mm(-0.10), ..k.stain(vec![k.pebbles(1.3, 0.62, 0.86, 6)], [0.86, 0.78, 0.76], 0.7) },
                k.bump(vec![k.gaps(1.3, 0.78, 1.0, 6)], -0.035),
                k.rough(vec![k.cloud(60.0, 0.40, 0.75, 7)], 0.40, 0.7),
            ];
            let m = k.finish(k.base(c, 0.0, 0.54), |f, _| f.specular = 0.7);
            k.recipe(Material { ior: 1.4, ..m }, ls, none, bare(c))
        }
        "reptile_scales" => {
            let c = k.main(0x4C6B34);
            let under = k.second(hex(0xA89A62));
            let each = |lo, hi, n| k.pick(P::Scales, 26.0, lo, hi, n);
            let scale = || k.pat(P::Scales, 26.0, 0.5);
            let ls = vec![
                k.paint(vec![k.cloud(210.0, 0.46, 0.60, 1)], shade(c, 0.42), 0.85),
                k.stain(vec![each(0.0, 1.0, 2)], [0.66, 0.68, 0.62], 0.8),
                k.paint(vec![each(0.86, 0.9, 3)], hex(0xB59A3A), 0.5),
                k.bump(vec![scale()], 2.6),
                k.paint(vec![not(scale()), not(k.cloud(60.0, 0.4, 0.8, 4))], under, 0.45),
                k.stain(vec![not(scale())], [0.36, 0.34, 0.30], 0.65),
                k.uneven(40.0, 0.52, 5),
            ];
            k.recipe(k.base(c, 0.0, 0.36), ls, [0.0, 0.0, 0.18, 0.0, 0.05], bare(c))
        }
        "alien_skin" => {
            let c = k.main(0x4A4F5E);
            let vein = k.second(hex(0x7A2E5A));
            let ls = vec![
                k.paint(vec![k.cloud(170.0, 0.42, 0.75, 1)], blend(c, hex(0x8C7A8E), 0.6), 0.75),
                k.bump(vec![k.pebbles(17.0, 0.2, 0.9, 2)], 2.2),
                k.stain(vec![k.gaps(17.0, 0.62, 1.0, 2)], [0.45, 0.42, 0.48], 0.8),
                Layer { height: k.mm(1.6), ..k.paint(vec![k.veins(120.0, 0.86, 1.0, 3)], vein, 0.65) },
                Layer { height: k.mm(0.8), ..k.paint(vec![k.veins(46.0, 0.90, 1.0, 4), k.cloud(130.0, 0.42, 0.6, 5)], vein, 0.6) },
                k.rough(vec![k.cloud(50.0, 0.35, 0.7, 6)], 0.18, 0.8),
            ];
            let m = k.finish(k.base(c, 0.0, 0.44), |f, _| (f.iridescence, f.iridescence_thickness) = (0.35, 380.0));
            k.recipe(m, ls, none, bare(c))
        }
        "chitin" => {
            let c = k.main(0x23170F);
            let ls = vec![
                k.paint(vec![k.cloud(70.0, 0.42, 0.75, 1)], hex(0x5C3A17), 0.75),
                k.bump(vec![k.cloud(26.0, 0.2, 0.8, 2)], 0.8),
                k.bump(vec![k.pebbles(3.0, 0.55, 0.85, 3)], -0.14),
                k.uneven(18.0, 0.32, 4),
            ];
            let m = k.finish(k.base(c, 0.0, 0.30), |f, maps| {
                (f.iridescence, f.iridescence_thickness) = (0.8, 430.0);
                (maps.clearcoat, maps.clearcoat_roughness) = (0.8, 0.10);
            });
            k.recipe(m, ls, [0.10, 0.0, 0.14, 0.03, 0.05], (hex(0x7A5A34), 0.0, 0.55))
        }
        "bone" => {
            let c = k.metal([0.72, 0.64, 0.48]);
            let ls = vec![
                k.stain(vec![k.cloud(75.0, 0.38, 0.8, 1)], [0.80, 0.68, 0.50], 0.8),
                k.stain(vec![k.fibre(3.0, 14.0, 0.50, 0.78, 2)], [0.84, 0.76, 0.64], 0.45),
                // Hairlines from drying.
                Layer { height: k.mm(-0.2), ..k.stain(vec![k.drawn(9.0, k.along(12.0), 0.80, 0.82, 3)], [0.55, 0.45, 0.34], 0.6) },
                // Open pores near the ends.
                Layer { height: k.mm(-0.4), ..k.stain(vec![k.pebbles(2.6, 0.62, 0.78, 4), k.cloud(50.0, 0.64, 0.80, 5)], [0.50, 0.40, 0.28], 0.7) },
                k.bump(vec![k.cloud(16.0, 0.2, 0.8, 6)], 0.6),
                k.uneven(30.0, 0.56, 7),
            ];
            k.recipe(k.base(c, 0.0, 0.68), ls, [0.0, 0.0, 0.38, 0.0, 0.0], bare(c))
        }
        "horn" => {
            let c = k.main(0x6A5440);
            let ls = vec![
                k.paint(vec![k.fibre(40.0, 14.0, 0.35, 0.80, 1)], hex(0x2A2019), 0.6),
                k.paint(vec![k.fibre(9.0, 26.0, 0.50, 0.90, 2)], hex(0x9C835F), 0.45),
                k.bump(vec![k.fibre(5.0, 12.0, 0.25, 0.75, 3)], 0.45),
                k.stain(vec![k.cloud(60.0, 0.38, 0.75, 4)], [0.56, 0.50, 0.46], 0.7),
                k.uneven(24.0, 0.56, 5),
            ];
            k.recipe(k.base(c, 0.0, 0.40), ls, [0.10, 0.0, 0.20, 0.0, 0.05], bare(c))
        }
        "flesh" => {
            let c = k.main(0x8E2A26);
            let fat = k.second(hex(0xE3C4A2));
            let ls = vec![
                k.stain(vec![k.fibre(6.0, 11.0, 0.35, 0.72, 1)], [0.52, 0.40, 0.40], 0.85),
                k.bump(vec![k.fibre(6.0, 11.0, 0.25, 0.75, 1)], 1.0),
                Layer { height: k.mm(0.6), ..k.paint(vec![k.veins(70.0, 0.84, 0.95, 2), k.cloud(60.0, 0.40, 0.58, 3)], fat, 0.9) },
                k.paint(vec![k.cloud(55.0, 0.58, 0.72, 4)], shade(c, 0.45), 0.7),
                k.rough(vec![k.cloud(22.0, 0.35, 0.65, 5)], 0.12, 0.85),
            ];
            k.recipe(k.coated(k.base(c, 0.0, 0.40), 0.6, 0.12), ls, none, bare(c))
        }
        "slime" => {
            let c = k.main(0x5FA524);
            let ls = vec![
                k.paint(vec![k.cloud(110.0, 0.40, 0.75, 1)], shade(c, 0.38), 0.75),
                k.paint(vec![k.pebbles(17.0, 0.62, 0.80, 2), k.cells(17.0, 0.55, 0.56, 2)], shade(c, 1.9), 0.65),
                k.bump(vec![k.drawn(48.0, [1.0, 1.0, 2.6], 0.2, 0.8, 3)], 7.0),
                k.bump(vec![k.pebbles(17.0, 0.45, 0.9, 2), k.cells(17.0, 0.55, 0.56, 2)], 1.6),
            ];
            let mut m = k.finish(k.base(c, 0.0, 0.08), |f, maps| {
                (f.thickness, f.tint, f.tint_distance) = (k.mm(20.0) as f32, c, k.mm(30.0) as f32);
                (maps.clearcoat, maps.clearcoat_roughness) = (1.0, 0.03);
            });
            m.ior = 1.38;
            k.recipe(m, ls, none, bare(c))
        }
        "leaf" => {
            let c = k.main(0x4C7A2A);
            let vein = k.second(hex(0xA9BE6A));
            let ls = vec![
                k.paint(vec![k.cloud(42.0, 0.40, 0.8, 1)], shade(c, 0.62), 0.75),
                k.paint(vec![k.cloud(28.0, 0.62, 0.76, 2)], hex(0xA99A3A), 0.45),
                Layer { height: k.mm(-0.12), ..k.paint(vec![k.cracks(13.0, 0.84, 0.97, 3)], vein, 0.55) },
                Layer { height: k.mm(-0.05), ..k.paint(vec![k.cracks(3.6, 0.80, 0.97, 4)], vein, 0.28) },
                k.uneven(12.0, 0.58, 5),
            ];
            let m = k.base(c, 0.0, 0.44);
            k.recipe(Material { double_sided: true, ..m }, ls, [0.0, 0.0, 0.05, 0.0, 0.06], (hex(0x8C7A34), 0.0, 0.8))
        }
        "moss" => {
            let c = k.main(0x4C5A2A);
            let ls = vec![
                k.paint(vec![k.cloud(38.0, 0.35, 0.80, 1)], hex(0x6C8038), 0.7),
                k.bump(vec![k.pebbles(36.0, 0.0, 0.95, 2)], 9.0),
                k.bump(vec![k.cloud(5.0, 0.2, 0.8, 5)], 2.4),
                k.stain(vec![k.gaps(36.0, 0.60, 1.0, 2)], [0.42, 0.44, 0.38], 0.8),
                k.stain(vec![k.cloud(5.0, 0.50, 0.75, 5)], [0.46, 0.47, 0.38], 0.8),
                k.paint(vec![k.cloud(3.0, 0.56, 0.70, 3), k.cloud(14.0, 0.45, 0.7, 4)], hex(0x93A05C), 0.55),
            ];
            k.recipe(k.sheen(k.base(c, 0.0, 0.96), [0.10, 0.14, 0.05], 0.5), ls, none, (hex(0x4B3626), 0.0, 0.95))
        }
        "pearl" => {
            let c = k.metal([0.80, 0.75, 0.70]);
            let ls = vec![k.paint(vec![k.cloud(7.0, 0.42, 0.75, 1)], [0.78, 0.70, 0.74], 0.6), k.paint(vec![k.cloud(5.0, 0.52, 0.8, 2)], [0.70, 0.78, 0.76], 0.55), k.bump(vec![k.cloud(3.0, 0.2, 0.8, 3)], 0.02)];
            let m = k.finish(k.base(c, 0.0, 0.26), |f, maps| {
                (f.iridescence, f.iridescence_ior, f.iridescence_thickness) = (1.0, 1.4, 420.0);
                (maps.clearcoat, maps.clearcoat_roughness) = (0.6, 0.12);
            });
            k.recipe(Material { ior: 1.68, ..m }, ls, none, bare(c))
        }
        _ => return None,
    })
}
