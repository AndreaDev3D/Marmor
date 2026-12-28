//! Woods. The figure is cut from a solid log: growth rings run round the grain, so boards show
//! arches on their faces and rings at their ends.

use super::{blend, hex, not, shade, Bare, Kit, Recipe};
use crate::paint::{Layer, NoiseKind, PatternKind as P};

/// The look of a sawn board: early and late wood, fibres, pores and colour that wanders.
struct Timber {
    /// Late wood as a share of the main colour, and how strongly it shows.
    late: [f32; 3],
    strength: f32,
    /// Ring width in millimetres.
    ring: f64,
    /// Open pores: 0 none, 1 as oak.
    pores: f32,
}

fn board(k: &Kit<'_>, c: [f32; 3], t: &Timber) -> Vec<Layer> {
    let mut ls = vec![
        k.stain(vec![k.fibre(120.0, 4.0, 0.35, 0.8, 1)], [0.80, 0.76, 0.72], 0.7),
        k.stain(vec![k.rings(t.ring, 0.10, 0.95, 2)], t.late, t.strength),
        k.stain(vec![k.fibre(2.2, 26.0, 0.40, 0.75, 3)], [0.74, 0.70, 0.66], 0.6),
        k.paint(vec![k.fibre(5.0, 20.0, 0.58, 0.85, 4)], shade(c, 1.35), 0.4),
        k.bump(vec![k.rings(t.ring, 0.10, 0.95, 2)], 0.10),
    ];
    if t.pores > 0.0 {
        let pore = Layer { height: k.mm(-0.22), ..k.stain(vec![k.fibre(0.9, 22.0, 0.62, 0.72, 5)], [0.42, 0.36, 0.32], 0.85 * t.pores) };
        ls.push(pore);
    }
    ls
}

pub(super) fn recipe(name: &str, k: &Kit<'_>) -> Option<Recipe> {
    let indoor = [0.10, 0.0, 0.14, 0.05, 0.05];
    let raw = |c: [f32; 3]| -> Bare { (blend(c, [0.55, 0.38, 0.22], 0.55), 0.0, 0.8) };
    let sawn = |c: [f32; 3], rough: f32, t: Timber| {
        let mut ls = board(k, c, &t);
        ls.push(k.uneven(60.0, rough + 0.12, 9));
        k.recipe(k.base(c, 0.0, rough), ls, indoor, raw(c))
    };
    Some(match name {
        "oak" => sawn(k.main(0xB98A56), 0.52, Timber { late: [0.60, 0.50, 0.40], strength: 0.75, ring: 5.5, pores: 1.0 }),
        "birch" => sawn(k.main(0xDDBF92), 0.50, Timber { late: [0.84, 0.78, 0.70], strength: 0.55, ring: 7.0, pores: 0.0 }),
        "walnut" => sawn(k.main(0x6B4630), 0.46, Timber { late: [0.48, 0.42, 0.40], strength: 0.85, ring: 6.5, pores: 0.8 }),
        "mahogany" => sawn(k.main(0x8A4329), 0.38, Timber { late: [0.68, 0.58, 0.54], strength: 0.6, ring: 9.0, pores: 0.7 }),
        "ebony" => sawn(k.main(0x241C19), 0.32, Timber { late: [0.45, 0.42, 0.42], strength: 0.7, ring: 4.0, pores: 0.4 }),
        "pine" => {
            let c = k.main(0xDDB57A);
            let mut ls = board(k, c, &Timber { late: [0.66, 0.44, 0.27], strength: 0.8, ring: 8.0, pores: 0.0 });
            // Knots: dark hearts with a ring, one here and there.
            let knot = |lo: f64, hi: f64| vec![k.pebbles(190.0, lo, hi, 6), k.cells(190.0, 0.58, 0.585, 6)];
            ls.push(k.stain(knot(0.72, 0.90), [0.55, 0.34, 0.20], 0.9));
            ls.push(k.stain(knot(0.86, 0.89), [0.42, 0.28, 0.20], 0.9));
            ls.push(k.uneven(60.0, 0.66, 9));
            k.recipe(k.base(c, 0.0, 0.56), ls, indoor, raw(c))
        }
        "varnished_wood" => {
            let c = k.main(0x9A5A2C);
            let mut ls = board(k, c, &Timber { late: [0.50, 0.38, 0.30], strength: 0.8, ring: 6.5, pores: 0.0 });
            // Under lacquer the wood is smooth.
            ls.iter_mut().for_each(|l| l.height = 0.0);
            ls.push(k.bump(vec![k.cloud(28.0, 0.2, 0.8, 7)], 0.05));
            let m = k.coated(k.base(c, 0.0, 0.40), 1.0, 0.06);
            k.recipe(m, ls, [0.08, 0.0, 0.08, 0.10, 0.06], raw(c))
        }
        "painted_wood" => {
            let c = k.main(0x6F9A8D);
            let wood = k.second(hex(0x9A8A76));
            let gone = |lo: f64| k.fibre(26.0, 6.0, lo, lo + 0.02, 1);
            let ls = vec![
                k.stain(vec![k.cloud(220.0, 0.35, 0.8, 2)], [0.82, 0.82, 0.80], 0.7),
                k.bump(vec![k.fibre(6.0, 18.0, 0.3, 0.75, 3)], 0.3),
                // Cracks along the grain, then flakes off the wood below.
                Layer { height: k.mm(-0.2), ..k.stain(vec![k.fibre(7.0, 16.0, 0.68, 0.72, 4)], [0.40, 0.38, 0.36], 0.85) },
                Layer { height: k.mm(-0.3), roughness: Some(0.88), ..k.paint(vec![gone(0.55)], blend(c, [0.8, 0.8, 0.76], 0.6), 1.0) },
                Layer { height: k.mm(-0.3), roughness: Some(0.90), ..k.paint(vec![gone(0.575)], wood, 1.0) },
                k.stain(vec![gone(0.575), k.fibre(3.0, 22.0, 0.42, 0.7, 5)], [0.52, 0.47, 0.42], 0.85),
            ];
            k.recipe(k.base(c, 0.0, 0.62), ls, [0.35, 0.0, 0.28, 0.0, 0.10], (wood, 0.0, 0.88))
        }
        "charred_wood" => {
            let c = k.main(0x141313);
            let ls = vec![
                k.paint(vec![k.cloud(80.0, 0.45, 0.8, 2)], hex(0x2C2926), 0.6),
                // Char breaks into blocks like alligator skin.
                k.bump(vec![k.pat(P::Cobbles, 30.0, 0.06)], 4.0),
                k.stain(vec![k.pick(P::Rubble, 30.0, 0.0, 1.0, 3)], [0.55, 0.55, 0.55], 0.7),
                k.bump(vec![k.fibre(4.0, 12.0, 0.3, 0.75, 4)], 0.8),
                Layer { height: k.mm(-5.0), ..k.paint(vec![k.pat(P::Rubble, 30.0, 0.10)], [0.002, 0.002, 0.002], 0.95) },
                // Ash on the ridges.
                k.paint(vec![k.pat(P::Cobbles, 30.0, 0.45), k.cloud(60.0, 0.45, 0.75, 5)], hex(0x77736E), 0.30),
                k.uneven(20.0, 0.50, 6),
            ];
            k.recipe(k.base(c, 0.0, 0.78), ls, [0.0; 5], ([0.05, 0.045, 0.04], 0.0, 0.9))
        }
        "planks" => {
            let c = k.main(0x9C7A54);
            let each = |lo, hi, n| k.pick(P::Planks, 140.0, lo, hi, n);
            let mut ls = vec![
                k.stain(vec![each(0.0, 1.0, 11)], [0.60, 0.56, 0.52], 0.85),
                k.paint(vec![each(0.6, 1.0, 12)], shade(c, 1.35), 0.5),
                k.bump(vec![each(0.0, 1.0, 13)], 2.0),
            ];
            // Boards of this pattern run up on walls and along y on floors.
            let up = |mm: f64, times: f64, lo: f64, hi: f64, n: u64| k.drawn(mm, [1.0, times, times], lo, hi, n);
            ls.extend([
                k.stain(vec![up(16.0, 14.0, 0.40, 0.72, 1)], [0.62, 0.55, 0.48], 0.75),
                k.stain(vec![up(2.6, 26.0, 0.42, 0.75, 2)], [0.70, 0.65, 0.60], 0.6),
                k.bump(vec![up(3.0, 22.0, 0.3, 0.75, 3)], 0.4),
                Layer { height: k.mm(-7.0), ..k.stain(vec![k.pat(P::Planks, 140.0, 0.10)], [0.10, 0.09, 0.08], 0.96) },
                k.uneven(80.0, 0.80, 4),
            ]);
            k.recipe(k.base(c, 0.0, 0.68), ls, [0.12, 0.0, 0.25, 0.05, 0.12], raw(c))
        }
        "parquet" => {
            let c = k.main(0xA9743F);
            let each = |lo, hi, n| k.pick(P::Herringbone, 90.0, lo, hi, n);
            let mut ls = vec![k.stain(vec![each(0.0, 1.0, 1)], [0.56, 0.48, 0.42], 0.85), k.paint(vec![each(0.55, 1.0, 2)], shade(c, 1.4), 0.55)];
            ls.extend([
                k.stain(vec![k.drawn(3.0, [9.0, 1.0, 1.0], 0.42, 0.75, 3)], [0.74, 0.68, 0.62], 0.5),
                k.stain(vec![k.drawn(3.0, [1.0, 9.0, 1.0], 0.45, 0.75, 4)], [0.76, 0.70, 0.64], 0.45),
                Layer { height: k.mm(-0.6), ..k.stain(vec![k.pat(P::Herringbone, 90.0, 0.028)], [0.22, 0.18, 0.15], 0.9) },
                k.uneven(200.0, 0.34, 5),
            ]);
            let m = k.coated(k.base(c, 0.0, 0.42), 0.7, 0.16);
            k.recipe(m, ls, [0.0, 0.0, 0.12, 0.08, 0.08], raw(c))
        }
        "plywood" => {
            let c = k.main(0xD9B987);
            let mut ls = board(k, c, &Timber { late: [0.78, 0.68, 0.56], strength: 0.75, ring: 16.0, pores: 0.2 });
            // Layers of the edge, seen from the sides only.
            let side = || not(Mask::Facing { dir: crate::math::Vec3::Z, lo: 0.6, hi: 0.7 });
            use crate::paint::{Mapping, Mask};
            ls.push(k.stain(vec![side(), not(Mask::Facing { dir: -crate::math::Vec3::Z, lo: 0.6, hi: 0.7 }), Mask::Pattern { kind: P::Stripes, scale: k.mm(3.2), tall: 1.0, angle: 90.0, width: 0.42, mapping: Mapping::Box }], [0.55, 0.42, 0.32], 0.8));
            ls.push(k.uneven(70.0, 0.74, 9));
            k.recipe(k.base(c, 0.0, 0.64), ls, [0.14, 0.0, 0.14, 0.04, 0.06], raw(c))
        }
        "osb" => {
            let c = k.main(0xC99F62);
            let ls = vec![
                k.stain(vec![k.pick(P::Strands, 60.0, 0.0, 1.0, 1)], [0.58, 0.49, 0.40], 0.85),
                k.paint(vec![k.pick(P::Strands, 60.0, 0.70, 0.80, 2)], hex(0xDDBE88), 0.75),
                k.bump(vec![k.pat(P::Strands, 60.0, 0.5)], 1.6),
                k.stain(vec![not(k.pat(P::Strands, 60.0, 0.5))], [0.50, 0.42, 0.34], 0.6),
                k.stain(vec![k.fibre(2.0, 12.0, 0.45, 0.75, 6)], [0.72, 0.64, 0.56], 0.5),
                k.uneven(30.0, 0.66, 7),
            ];
            k.recipe(k.base(c, 0.0, 0.76), ls, [0.10, 0.0, 0.14, 0.0, 0.08], raw(c))
        }
        "bamboo" => {
            let c = k.main(0xC9B26A);
            // A node every third of a metre along the grain.
            let node = |half: f64| k.bands(330.0, half);
            let ls = vec![
                k.paint(vec![k.fibre(60.0, 6.0, 0.45, 0.8, 1)], hex(0x9AA050), 0.6),
                k.stain(vec![k.fibre(1.6, 60.0, 0.38, 0.75, 2)], [0.72, 0.68, 0.56], 0.7),
                k.bump(vec![k.fibre(1.6, 60.0, 0.3, 0.75, 2)], 0.06),
                Layer { height: k.mm(1.6), ..k.stain(vec![node(0.028)], [0.70, 0.60, 0.44], 0.85) },
                Layer { height: k.mm(-1.0), ..k.stain(vec![node(0.007)], [0.35, 0.27, 0.18], 0.9) },
                k.uneven(40.0, 0.48, 3),
            ];
            k.recipe(k.base(c, 0.0, 0.36), ls, [0.08, 0.0, 0.16, 0.05, 0.05], raw(c))
        }
        "bark" => {
            let c = k.main(0x5E4A3A);
            // Plates drawn out along the trunk, with furrows between them.
            let plates = |lo: f64, hi: f64| k.noise(NoiseKind::Stones, 34.0, k.along(3.6), 1, [lo, hi], 1);
            let ls = vec![
                k.paint(vec![k.fibre(14.0, 6.0, 0.45, 0.8, 2)], hex(0x7A6A5A), 0.6),
                k.stain(vec![k.noise(NoiseKind::Cells, 34.0, k.along(3.6), 1, [0.0, 1.0], 1)], [0.70, 0.68, 0.66], 0.7),
                k.bump(vec![not(plates(0.35, 1.0))], 14.0),
                k.bump(vec![k.drawn(11.0, k.along(2.0), 0.25, 0.75, 3)], 4.0),
                k.bump(vec![k.cloud(5.0, 0.2, 0.8, 4)], 1.0),
                k.stain(vec![plates(0.68, 0.96)], [0.14, 0.12, 0.10], 0.95),
                k.paint(vec![k.cloud(24.0, 0.64, 0.74, 5), not(plates(0.5, 0.8))], hex(0x858C70), 0.40),
            ];
            k.recipe(k.base(c, 0.0, 0.94), ls, [0.0, 0.0, 0.10, 0.0, 0.05], raw(c))
        }
        "cork" => {
            let c = k.main(0xC49A6C);
            let ls = vec![
                k.stain(vec![k.cells(4.5, 0.0, 1.0, 1)], [0.62, 0.54, 0.46], 0.85),
                k.paint(vec![k.cells(4.5, 0.82, 0.84, 1)], shade(c, 1.35), 0.7),
                Layer { height: k.mm(-0.5), ..k.stain(vec![k.gaps(4.5, 0.82, 0.96, 1)], [0.45, 0.35, 0.28], 0.8) },
                Layer { height: k.mm(-0.9), ..k.stain(vec![k.cells(7.0, 0.90, 0.91, 2), k.pebbles(7.0, 0.5, 0.65, 2)], [0.25, 0.18, 0.14], 0.9) },
            ];
            k.recipe(k.base(c, 0.0, 0.88), ls, [0.10, 0.0, 0.18, 0.0, 0.05], raw(c))
        }
        _ => return None,
    })
}
