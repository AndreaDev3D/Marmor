//! Joining two clean solids must not leave a doubled-over sliver that hangs on the surface by one
//! point. The fast join did so where the seam passed beside a corner lying a hair off a straight
//! run: every edge had two faces, so nothing looked open, yet the part was not closed (`WT=BAD`).

use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

const CHAIN: &str = include_str!("fixtures/chain_on_band.marmor");

fn build(code: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let rep = eval_script(&mut s, Dialect::Pipe, code).expect("the parts join");
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    s
}

fn closed(s: &Scene, name: &str) -> MeshInvariants {
    let inv = MeshInvariants::compute(s.get_part(name).expect("part"));
    assert!(inv.watertight && inv.non_manifold_verts == 0 && inv.boundary_edges == 0, "{name}: {inv:?}");
    inv
}

#[test]
fn a_seam_beside_nearly_straight_corners_closes() {
    let code = format!("{CHAIN}overlap = band | intersect(plates)\nrest = band | cut(plates)\n");
    let s = build(&code);
    let [band, plates, chain, overlap, rest] = ["band", "plates", "chain", "overlap", "rest"].map(|n| closed(&s, n));
    // The three results share out the two solids exactly.
    assert!((chain.volume - (band.volume + plates.volume - overlap.volume)).abs() < 1e-6 * chain.volume, "{} {}", chain.volume, overlap.volume);
    assert!((rest.volume - (band.volume - overlap.volume)).abs() < 1e-6 * chain.volume, "{}", rest.volume);
    assert_eq!((chain.genus, chain.components), (1, 1));
}
