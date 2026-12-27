//! Cloth and hides. Real threads are far finer than a texel on a sofa, so every weave fades to its
//! average where the bake cannot draw it.

use super::{blend, hex, not, shade, Bare, Kit, Recipe};
use crate::paint::{Layer, Mask, PatternKind as P};

pub(super) fn recipe(name: &str, k: &Kit<'_>) -> Option<Recipe> {
    let used = [0.10, 0.0, 0.18, 0.0, 0.08];
    let worn = |c: [f32; 3]| -> Bare { (blend(c, [0.62, 0.60, 0.56], 0.35), 0.0, 0.95) };
    // Threads: raised on top, darker between; then folds of colour.
    let woven = |kind: P, mm: f64, deep: f64, dark: f32| {
        vec![
            k.stain(vec![not(k.wrap(kind, mm, 0.5, 0.0))], [dark; 3], 0.85),
            k.bump(vec![k.wrap(kind, mm, 0.5, 0.0)], deep),
            k.stain(vec![k.cloud(130.0, 0.4, 0.85, 1)], [0.84, 0.84, 0.84], 0.7),
        ]
    };
    let soft = |c: [f32; 3], rough: f32, sheen: f32| k.sheen(k.base(c, 0.0, rough), blend(c, [1.0; 3], 0.35).map(|v| v * sheen), 0.55);
    Some(match name {
        "cotton" => {
            let c = k.main(0xD8D3C8);
            k.recipe(soft(c, 0.92, 0.25), woven(P::Weave, 0.9, 0.16, 0.62), used, worn(c))
        }
        "linen" => {
            let c = k.main(0xC4B494);
            let mut ls = woven(P::Weave, 1.3, 0.26, 0.55);
            // Slubs: threads that swell and thin out.
            ls.push(k.stain(vec![k.drawn(1.6, [40.0, 1.0, 1.0], 0.55, 0.8, 2)], [0.72, 0.68, 0.60], 0.6));
            ls.push(k.paint(vec![k.drawn(1.6, [1.0, 1.0, 40.0], 0.56, 0.8, 3)], shade(c, 1.3), 0.5));
            k.recipe(soft(c, 0.92, 0.2), ls, used, worn(c))
        }
        "canvas" => {
            let c = k.main(0x8A8468);
            let mut ls = woven(P::Weave, 2.4, 0.55, 0.50);
            ls.push(k.stain(vec![k.cloud(320.0, 0.4, 0.75, 4)], [0.78, 0.75, 0.70], 0.7));
            k.recipe(soft(c, 0.94, 0.12), ls, [0.09, 0.0, 0.28, 0.0, 0.12], worn(c))
        }
        "burlap" => {
            let c = k.main(0xA98658);
            let mut ls = woven(P::Weave, 5.5, 1.6, 0.26);
            ls.push(k.stain(vec![k.drawn(3.0, [16.0, 1.0, 1.0], 0.45, 0.75, 2)], [0.66, 0.60, 0.52], 0.6));
            ls.push(k.paint(vec![k.drawn(1.2, [6.0, 3.0, 1.0], 0.70, 0.74, 3)], shade(c, 1.6), 0.6));
            k.recipe(soft(c, 0.97, 0.10), ls, [0.10, 0.0, 0.30, 0.0, 0.12], worn(c))
        }
        "denim" => {
            let c = k.main(0x2E476E);
            let white = k.second(hex(0xB9C2CC));
            let twill = || k.wrap(P::Twill, 2.2, 0.62, 0.0);
            let ls = vec![
                k.paint(vec![not(twill())], white, 0.55),
                k.bump(vec![twill()], 0.30),
                k.stain(vec![k.drawn(1.8, [1.0, 1.0, 36.0], 0.45, 0.8, 1)], [0.70, 0.72, 0.76], 0.6),
                // Washed out where it rubs.
                k.paint(vec![k.cloud(190.0, 0.50, 0.85, 2)], blend(c, white, 0.45), 0.65),
            ];
            k.recipe(soft(c, 0.93, 0.15), ls, [0.42, 0.0, 0.15, 0.0, 0.05], (blend(c, white, 0.75), 0.0, 0.95))
        }
        "wool" => {
            let c = k.main(0x5C5A60);
            let mut ls = woven(P::Twill, 5.0, 0.9, 0.52);
            ls.push(k.paint(vec![k.fine(1.2, 2), k.cells(1.6, 0.72, 0.8, 3)], shade(c, 1.8), 0.6));
            ls.push(k.bump(vec![k.fine(1.0, 4)], 0.25));
            k.recipe(soft(c, 0.97, 0.45), ls, used, worn(c))
        }
        "felt" => {
            let c = k.main(0x3F6B4A);
            let ls = vec![
                k.stain(vec![k.cloud(8.0, 0.35, 0.8, 1)], [0.76, 0.76, 0.76], 0.8),
                k.paint(vec![k.drawn(1.0, [7.0, 1.0, 1.0], 0.60, 0.80, 2)], shade(c, 1.5), 0.5),
                k.paint(vec![k.drawn(1.0, [1.0, 7.0, 3.0], 0.60, 0.80, 3)], shade(c, 1.4), 0.5),
                k.bump(vec![k.fine(1.5, 4)], 0.35),
            ];
            k.recipe(soft(c, 0.98, 0.5), ls, used, worn(c))
        }
        "knit" => {
            let c = k.main(0xB8A98C);
            let ls = vec![
                k.stain(vec![not(k.wrap(P::Knit, 6.0, 0.5, 0.0))], [0.22, 0.22, 0.22], 0.9),
                k.bump(vec![k.wrap(P::Knit, 6.0, 0.5, 0.0)], 2.2),
                k.stain(vec![k.cloud(160.0, 0.4, 0.85, 1)], [0.84, 0.84, 0.84], 0.7),
                k.bump(vec![k.fine(0.9, 2)], 0.2),
            ];
            k.recipe(soft(c, 0.97, 0.4), ls, used, worn(c))
        }
        "silk" => {
            let c = k.main(0xA52A3C);
            let ls = vec![
                k.rough(vec![k.fibre(1.0, 60.0, 0.35, 0.8, 1)], 0.50, 0.7),
                k.stain(vec![k.fibre(1.0, 60.0, 0.4, 0.85, 1)], [0.86, 0.86, 0.86], 0.6),
                k.bump(vec![k.cloud(120.0, 0.2, 0.8, 2)], 1.2),
            ];
            let m = k.finish(k.base(c, 0.0, 0.34), |f, _| {
                (f.sheen, f.sheen_roughness) = (blend(c, [1.0; 3], 0.4).map(|v| v * 0.6), 0.35);
                (f.anisotropy, f.anisotropy_turn) = (0.7, if k.grain() == 0 { 0.0 } else { 90.0 });
            });
            k.recipe(m, ls, [0.0, 0.0, 0.05, 0.0, 0.03], worn(c))
        }
        "velvet" => {
            let c = k.main(0x4E1230);
            let ls = vec![
                // Stroked one way it is light, the other way dark.
                k.stain(vec![k.cloud(170.0, 0.42, 0.58, 1)], [0.48, 0.48, 0.48], 0.8),
                k.paint(vec![k.cloud(240.0, 0.56, 0.75, 2)], shade(c, 1.7), 0.5),
                k.bump(vec![k.fine(0.8, 3)], 0.12),
            ];
            let m = k.sheen(k.base(c, 0.0, 0.92), blend(c, [1.0; 3], 0.45), 0.32);
            k.recipe(m, ls, [0.08, 0.0, 0.08, 0.0, 0.10], worn(c))
        }
        "nylon" => {
            let c = k.main(0xC7622B);
            let rib = |w: f64| k.wrap(P::Grid, 6.0, w, 0.0);
            let ls = vec![
                k.stain(vec![k.wrap(P::Weave, 0.5, 0.5, 0.0)], [0.88, 0.88, 0.88], 0.6),
                Layer { height: k.mm(0.18), ..k.paint(vec![rib(0.13)], shade(c, 1.18), 0.8) },
                k.bump(vec![k.cloud(70.0, 0.2, 0.8, 1)], 1.0),
                k.uneven(60.0, 0.56, 2),
            ];
            k.recipe(soft(c, 0.44, 0.15), ls, [0.08, 0.0, 0.16, 0.0, 0.08], worn(c))
        }
        "carpet" => {
            let c = k.main(0x6E6A74);
            let ls = vec![
                k.stain(vec![k.gaps(7.0, 0.55, 1.0, 1)], [0.24, 0.24, 0.24], 0.9),
                k.bump(vec![k.pebbles(7.0, 0.1, 0.95, 1)], 4.5),
                k.stain(vec![k.cells(7.0, 0.0, 1.0, 1)], [0.66, 0.66, 0.67], 0.8),
                k.stain(vec![k.cloud(420.0, 0.4, 0.7, 2)], [0.82, 0.81, 0.80], 0.7),
                k.bump(vec![k.fine(1.6, 3)], 0.8),
            ];
            k.recipe(soft(c, 0.98, 0.35), ls, [0.0, 0.0, 0.20, 0.0, 0.10], worn(c))
        }
        "plaid" => {
            let c = k.main(0x8E1E22);
            let other = k.second(hex(0x16241C));
            let band = |angle: f64, w: f64| Mask::Pattern { kind: P::Stripes, scale: k.mm(120.0), tall: 1.0, angle, width: w, mapping: crate::paint::Mapping::Box };
            let thin = |angle: f64| Mask::Pattern { kind: P::Stripes, scale: k.mm(60.0), tall: 1.0, angle, width: 0.045, mapping: crate::paint::Mapping::Box };
            let mut ls = vec![
                // Where the bands cross both threads are dark; elsewhere every second one.
                k.paint(vec![band(0.0, 0.42)], other, 0.58),
                k.paint(vec![band(90.0, 0.42)], other, 0.58),
                k.paint(vec![thin(0.0)], hex(0xD9C46A), 0.75),
                k.paint(vec![thin(90.0)], hex(0xD9C46A), 0.75),
            ];
            ls.extend(woven(P::Twill, 2.6, 0.4, 0.55));
            k.recipe(soft(c, 0.95, 0.35), ls, used, worn(c))
        }
        "camouflage" => {
            let c = k.main(0x7C7A52);
            let blot = |n: u64, cut: f64, c: [f32; 3]| k.paint(vec![k.drawn(135.0, [1.7, 1.7, 1.0], cut, cut + 0.012, n)], c, 1.0);
            let mut ls = vec![
                blot(1, 0.52, k.second(hex(0x3F4A2C))),
                blot(2, 0.57, hex(0x5B4630)),
                blot(3, 0.64, hex(0x1D1F1A)),
            ];
            ls.extend(woven(P::Twill, 1.5, 0.2, 0.66));
            k.recipe(soft(c, 0.94, 0.12), ls, [0.18, 0.0, 0.20, 0.0, 0.10], worn(c))
        }
        "suede" => {
            let c = k.main(0x9A6E48);
            let ls = vec![
                k.stain(vec![k.cloud(90.0, 0.30, 0.80, 1)], [0.80, 0.79, 0.78], 0.6),
                k.paint(vec![k.cloud(16.0, 0.45, 0.85, 2)], shade(c, 1.2), 0.35),
                k.bump(vec![k.fine(0.9, 3)], 0.16),
            ];
            k.recipe(soft(c, 0.97, 0.45), ls, [0.22, 0.0, 0.20, 0.0, 0.06], (shade(c, 0.45), 0.0, 0.7))
        }
        _ => return None,
    })
}
