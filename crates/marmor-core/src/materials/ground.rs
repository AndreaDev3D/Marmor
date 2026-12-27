//! What lies underfoot.

use super::{blend, hex, not, shade, Bare, Kit, Recipe};
use crate::paint::{Layer, PatternKind as P};

pub(super) fn recipe(name: &str, k: &Kit<'_>) -> Option<Recipe> {
    let none = [0.0; 5];
    let bare = |c: [f32; 3]| -> Bare { (shade(c, 1.4), 0.0, 0.95) };
    Some(match name {
        "asphalt" => {
            let c = k.main(0x3B3B3D);
            let ls = vec![
                k.stain(vec![k.cloud(500.0, 0.35, 0.8, 1)], [0.74, 0.74, 0.75], 0.8),
                // Stones in the tar, worn free on top.
                k.paint(vec![k.cells(11.0, 0.45, 0.95, 2), not(k.gaps(11.0, 0.62, 0.82, 2))], hex(0x8B8984), 0.8),
                k.bump(vec![not(k.gaps(11.0, 0.35, 0.95, 2))], 2.6),
                k.bump(vec![k.cells(11.0, 0.0, 1.0, 2)], 1.2),
                k.uneven(9.0, 0.70, 3),
                Layer { height: k.mm(-5.0), ..k.stain(vec![k.cracks(900.0, 0.985, 0.996, 4), k.cloud(900.0, 0.45, 0.6, 5)], [0.25, 0.25, 0.25], 0.9) },
            ];
            k.recipe(k.base(c, 0.0, 0.88), ls, [0.0, 0.0, 0.10, 0.0, 0.18], bare(c))
        }
        "gravel" => {
            let c = k.main(0x8F887C);
            let ls = vec![
                k.stain(vec![k.cells(34.0, 0.0, 1.0, 1)], [0.45, 0.45, 0.48], 0.9),
                k.paint(vec![k.cells(34.0, 0.78, 0.80, 1)], hex(0xB9A78A), 0.8),
                k.paint(vec![k.cells(34.0, 0.10, 0.08, 1)], hex(0x5A5250), 0.8),
                k.stain(vec![k.cloud(12.0, 0.35, 0.8, 2)], [0.76, 0.75, 0.73], 0.7),
                k.bump(vec![not(k.gaps(34.0, 0.35, 1.0, 1))], 13.0),
                k.bump(vec![k.cells(34.0, 0.0, 1.0, 1)], 7.0),
                k.stain(vec![k.gaps(34.0, 0.76, 0.97, 1)], [0.14, 0.13, 0.12], 0.95),
            ];
            k.recipe(k.base(c, 0.0, 0.84), ls, [0.0, 0.0, 0.0, 0.0, 0.08], bare(c))
        }
        "sand" => {
            let c = k.metal([0.44, 0.35, 0.215]);
            let ls = vec![
                k.stain(vec![k.cloud(420.0, 0.35, 0.8, 1)], [0.84, 0.81, 0.77], 0.7),
                // Ripples across the wind.
                k.bump(vec![k.drawn(75.0, [1.0, 7.0, 1.0], 0.25, 0.75, 2)], 11.0),
                k.stain(vec![k.drawn(75.0, [1.0, 7.0, 1.0], 0.55, 0.30, 2)], [0.82, 0.79, 0.75], 0.6),
                k.paint(vec![k.cells(1.6, 0.88, 0.92, 3)], shade(c, 1.7), 0.6),
                k.stain(vec![k.cells(1.8, 0.88, 0.92, 4)], [0.42, 0.38, 0.34], 0.6),
                k.bump(vec![k.fine(2.0, 5)], 0.4),
            ];
            k.recipe(k.base(c, 0.0, 0.93), ls, none, bare(c))
        }
        "soil" => {
            let c = k.main(0x4B3626);
            let ls = vec![
                k.stain(vec![k.cloud(260.0, 0.35, 0.8, 1)], [0.62, 0.60, 0.58], 0.8),
                k.bump(vec![k.cloud(120.0, 0.2, 0.8, 2)], 22.0),
                k.bump(vec![k.pebbles(22.0, 0.25, 0.9, 3)], 9.0),
                k.bump(vec![k.pebbles(8.0, 0.25, 0.9, 4)], 3.0),
                k.stain(vec![k.gaps(22.0, 0.72, 1.0, 3)], [0.42, 0.40, 0.38], 0.8),
                k.paint(vec![k.cells(16.0, 0.93, 0.94, 5), k.pebbles(16.0, 0.55, 0.65, 5)], hex(0x8C8378), 0.9),
            ];
            k.recipe(k.base(c, 0.0, 0.96), ls, none, bare(c))
        }
        "mud" => {
            let c = k.main(0x54402D);
            let hollow = |lo: f64, hi: f64| k.cloud(330.0, hi, lo, 1);
            let ls = vec![
                k.bump(vec![k.cloud(330.0, 0.2, 0.8, 1)], 45.0),
                k.bump(vec![k.cloud(40.0, 0.2, 0.8, 2)], 7.0),
                k.rough(vec![k.cloud(120.0, 0.35, 0.65, 3)], 0.22, 0.9),
                k.stain(vec![hollow(0.36, 0.52)], [0.52, 0.50, 0.48], 0.85),
                // Water stands level in the hollows.
                Layer { roughness: Some(0.03), flatten: 1.0, height: k.mm(7.0), ..k.stain(vec![hollow(0.375, 0.39)], [0.60, 0.60, 0.60], 0.98) },
            ];
            k.recipe(k.base(c, 0.0, 0.52), ls, none, bare(c))
        }
        "dry_earth" => {
            let c = k.main(0xA88F6E);
            let ls = vec![
                k.stain(vec![k.cloud(260.0, 0.35, 0.8, 2)], [0.78, 0.75, 0.71], 0.8),
                k.bump(vec![k.cloud(20.0, 0.2, 0.8, 3)], 1.4),
                // The plates curl up at their rims.
                k.bump(vec![k.pat(P::Crackle, 190.0, 0.30)], 3.0),
                k.paint(vec![k.pat(P::Crackle, 190.0, 0.16)], shade(c, 1.2), 0.35),
                k.stain(vec![k.pick(P::Crackle, 190.0, 0.2, 1.0, 5)], [0.80, 0.79, 0.77], 0.7),
                Layer { height: k.mm(-26.0), ..k.paint(vec![k.pat(P::Crackle, 190.0, 0.055)], shade(c, 0.12), 0.96) },
            ];
            k.recipe(k.base(c, 0.0, 0.94), ls, [0.0, 0.0, 0.0, 0.0, 0.10], bare(c))
        }
        "forest_floor" => {
            let c = k.main(0x3C2C1E);
            // Leaves of one autumn; every leaf has one colour.
            let leaf = |share: f64, c: [f32; 3]| Layer { roughness: Some(0.74), ..k.paint(vec![k.pick(P::Leaves, 48.0, share, share + 0.004, 3)], c, 1.0) };
            let ls = vec![
                k.bump(vec![k.cloud(200.0, 0.2, 0.8, 1)], 18.0),
                k.bump(vec![k.pebbles(12.0, 0.25, 0.9, 2)], 4.0),
                leaf(0.0, hex(0x5A3A22)),
                leaf(0.22, hex(0x7C5228)),
                leaf(0.48, hex(0x9A6A2E)),
                leaf(0.74, hex(0x8C4427)),
                leaf(0.88, hex(0x6B7038)),
                k.bump(vec![k.pat(P::Leaves, 48.0, 0.5)], 9.0),
                k.stain(vec![not(k.pat(P::Leaves, 48.0, 0.5))], [0.10, 0.09, 0.08], 0.95),
                k.stain(vec![k.cloud(20.0, 0.35, 0.8, 8)], [0.66, 0.64, 0.62], 0.7),
            ];
            k.recipe(k.base(c, 0.0, 0.95), ls, none, bare(c))
        }
        "snow" => {
            let c = k.metal([0.85, 0.86, 0.88]);
            let ls = vec![
                k.bump(vec![k.cloud(420.0, 0.2, 0.8, 1)], 40.0),
                k.bump(vec![k.cloud(24.0, 0.2, 0.8, 2)], 1.6),
                k.stain(vec![k.cloud(420.0, 0.55, 0.25, 1)], [0.80, 0.88, 0.97], 0.7),
                // Single crystals catch the light.
                k.rough(vec![k.cells(2.5, 0.965, 0.97, 3)], 0.12, 1.0),
            ];
            let m = k.sheen(k.base(c, 0.0, 0.72), [0.25, 0.28, 0.33], 0.6);
            k.recipe(m, ls, none, ([0.8, 0.85, 0.9], 0.0, 0.7))
        }
        "ice" => {
            let c = k.main(0x9CC4D6);
            let white = k.second([0.86, 0.92, 0.95]);
            let ls = vec![
                k.paint(vec![k.cloud(600.0, 0.40, 0.75, 1)], hex(0x3F7E9C), 0.8),
                k.paint(vec![k.cloud(210.0, 0.58, 0.85, 2)], white, 0.55),
                k.paint(vec![k.cracks(520.0, 0.93, 0.99, 3)], white, 0.55),
                k.paint(vec![k.cracks(520.0, 0.978, 0.995, 3)], white, 0.95),
                k.paint(vec![k.cracks(170.0, 0.97, 0.995, 4), k.cloud(500.0, 0.45, 0.6, 5)], white, 0.7),
                // Gas bubbles frozen in.
                k.paint(vec![k.pebbles(36.0, 0.70, 0.76, 6), k.cells(36.0, 0.80, 0.81, 6)], white, 0.7),
                k.uneven(140.0, 0.22, 7),
            ];
            let m = k.finish(k.base(blend(c, white, 0.1), 0.0, 0.06), |_, _| ());
            k.recipe(crate::mesh::Material { ior: 1.31, ..m }, ls, [0.0, 0.0, 0.0, 0.12, 0.0], (white, 0.0, 0.4))
        }
        _ => return None,
    })
}
