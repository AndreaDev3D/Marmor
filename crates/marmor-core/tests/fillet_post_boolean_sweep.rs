//! Rolling-ball fillets on post-boolean parts over a range of radii: every radius that fits gives
//! a clean solid (no pinched vertex where two wedge cutters meet), not about half of them.

use marmor_core::boolean::{boolean_op, has_self_intersections, BoolOp};
use marmor_core::fillet::fillet_edges;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder};
use marmor_core::selector::EdgeSelector;

fn problem(m: &PolyMesh) -> Option<String> {
    let inv = MeshInvariants::compute(m);
    if !inv.watertight || inv.non_manifold_edges > 0 || inv.non_manifold_verts > 0 || inv.components != 1 {
        return Some(format!("{inv:?}"));
    }
    has_self_intersections(m).then(|| "self-intersecting".to_string())
}

fn sweep(name: &str, m: &PolyMesh, min_deg: f64) {
    assert!(problem(m).is_none(), "{name}: input {:?}", problem(m));
    let mut bad = Vec::new();
    for i in 30..=50 {
        let r = f64::from(i) / 1000.0;
        match fillet_edges(m, &EdgeSelector::Sharp { min_deg }, r, 8, 6) {
            Ok(res) => {
                if let Some(p) = problem(&res.mesh) {
                    bad.push(format!("r={r}: {p}"));
                } else if res.mesh.signed_volume() >= m.signed_volume() {
                    bad.push(format!("r={r}: volume did not drop"));
                }
            }
            Err(e) => bad.push(format!("r={r}: {e}")),
        }
    }
    assert!(bad.is_empty(), "{name}: {} of 21 radii fail: {bad:#?}", bad.len());
}

#[test]
fn plate_with_slot_and_boss() {
    let mut plate = make_box(2.0, 1.0, 0.3, 1);
    plate.translate(Vec3::new(0.0, 0.0, 0.15));
    let mut slot = make_box(0.8, 0.3, 1.0, 2);
    slot.translate(Vec3::new(-0.4, 0.0, 0.0));
    let mut boss = make_cylinder(0.25, 0.5, 32, 3);
    boss.translate(Vec3::new(0.6, 0.0, 0.25));
    let m = boolean_op(&plate, &slot, BoolOp::Difference, None, 4).expect("slot");
    let m = boolean_op(&m, &boss, BoolOp::Union, None, 5).expect("boss");
    sweep("plate + slot + boss", &m, 60.0);
}

#[test]
fn box_with_through_hole() {
    let b = make_box(1.5, 1.0, 0.6, 1);
    let mut hole = make_cylinder(0.2, 2.0, 32, 2);
    hole.translate(Vec3::new(0.2, 0.0, 0.0));
    let m = boolean_op(&b, &hole, BoolOp::Difference, None, 3).expect("hole");
    sweep("box + hole", &m, 60.0);
}

#[test]
fn plate_with_two_bosses() {
    let mut plate = make_box(2.0, 1.0, 0.3, 1);
    plate.translate(Vec3::new(0.0, 0.0, 0.15));
    let mut a = make_cylinder(0.2, 0.5, 32, 2);
    a.translate(Vec3::new(-0.5, 0.0, 0.25));
    let mut b = make_cylinder(0.25, 0.6, 24, 3);
    b.translate(Vec3::new(0.5, 0.1, 0.3));
    let m = boolean_op(&plate, &a, BoolOp::Union, None, 4).expect("boss a");
    let m = boolean_op(&m, &b, BoolOp::Union, None, 5).expect("boss b");
    sweep("plate + two bosses", &m, 60.0);
}
