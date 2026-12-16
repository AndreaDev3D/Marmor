//! Selector language: `and` / `or` / `not` / parentheses, edge coordinate tests, normal selector.

use marmor_core::fillet::fillet_edges;
use marmor_core::invariants::MeshInvariants;
use marmor_core::primitives::make_box;
use marmor_core::selector::{EdgeSelector, FaceSelector};
use std::f64::consts::PI;

fn faces(sel: &str) -> usize {
    let m = make_box(1.0, 1.0, 1.0, 1);
    FaceSelector::parse_simple(sel).unwrap_or_else(|e| panic!("{sel}: {e}")).select(&m).len()
}

fn edges(sel: &str) -> usize {
    let m = make_box(1.0, 1.0, 1.0, 1);
    EdgeSelector::parse_simple(sel).unwrap_or_else(|e| panic!("{sel}: {e}")).select(&m).len()
}

#[test]
fn face_combinators_on_a_box() {
    assert_eq!(faces("top"), 1);
    assert_eq!(faces("not top"), 5);
    assert_eq!(faces("top or bottom"), 2);
    assert_eq!(faces("sides and x>0.4"), 1);
    assert_eq!(faces("sides and not (x>0.4 or x<-0.4)"), 2);
    assert_eq!(faces("(front or back) and not y>0"), 1);
    assert_eq!(faces("NOT sides AND z > 0"), 1, "keywords are case-insensitive, spaces around > are fine");
    assert_eq!(faces("all and not all"), 0);
    // Precedence: not > and > or.
    assert_eq!(faces("top or bottom and x>0"), 1, "and binds tighter than or");
    assert_eq!(faces("(top or bottom) and z<0"), 1);
}

#[test]
fn normal_selector_with_tolerance() {
    assert_eq!(faces("normal:(1,0,0)"), 1);
    assert_eq!(faces("normal:(0, 0, -2)"), 1, "direction is normalised");
    assert_eq!(faces("normal:(1,1,0):50"), 2, "right and back are 45 deg away");
    assert_eq!(faces("normal:(1,1,0):40"), 0);
    assert_eq!(faces("normal:-z"), 1);
    assert_eq!(faces("normal:+x:95"), 5, "everything but the opposite face");
    assert_eq!(faces("normal:(0,0,1) or normal:(0,0,-1)"), 2);
}

#[test]
fn edge_combinators_and_coordinate_tests() {
    assert_eq!(edges("sharp"), 12);
    assert_eq!(edges("sharp and not vertical"), 8);
    assert_eq!(edges("z>0.4"), 4, "edge midpoint test: the four top edges");
    assert_eq!(edges("vertical and x>0"), 2);
    assert_eq!(edges("vertical and x>0 and y<0"), 1);
    assert_eq!(edges("convex or concave"), 12);
    assert_eq!(edges("concave"), 0);
    assert_eq!(edges("top_rim or bottom_rim"), 8);
}

#[test]
fn single_atoms_parse_as_before() {
    assert!(matches!(FaceSelector::parse_simple("cap").unwrap(), FaceSelector::Tag(t) if t == "cap"));
    assert!(matches!(FaceSelector::parse_simple("tag:wall").unwrap(), FaceSelector::Tag(t) if t == "wall"));
    assert!(matches!(FaceSelector::parse_simple("z>0.4").unwrap(), FaceSelector::CoordGt { axis: 'z', .. }));
    assert!(matches!(FaceSelector::parse_simple(" z > 0.4 ").unwrap(), FaceSelector::CoordGt { axis: 'z', .. }));
    assert!(matches!(EdgeSelector::parse_simple("convex:40").unwrap(), EdgeSelector::Convex { min_deg } if min_deg == 40.0));
    assert!(matches!(EdgeSelector::parse_simple("x<0").unwrap(), EdgeSelector::CoordLt { axis: 'x', .. }));
}

#[test]
fn malformed_selectors_are_named_errors() {
    for (sel, needle) in [
        ("top and", "expected a selector after the last operator"),
        ("(top or bottom", "missing ')'"),
        ("top z>0.4", "unexpected 'z>0.4'"),
        ("z>abc", "is not a number"),
        ("normal:(1,0)", "expected 3 components"),
        ("normal:(0,0,0)", "must not be zero"),
        ("normal:(0,0,1):200", "0..=180"),
    ] {
        let err = FaceSelector::parse_simple(sel).expect_err(sel);
        assert!(err.contains(needle), "{sel}: {err}");
    }
    let err = EdgeSelector::parse_simple("sharp and wobbly").expect_err("unknown atom");
    assert!(err.contains("unknown edge selector 'wobbly'"), "{err}");
}

#[test]
fn combined_edge_selector_drives_fillet() {
    // Round only the 8 horizontal edges: each loses (1 - pi/4) r^2 per unit length.
    let m = make_box(1.0, 1.0, 1.0, 1);
    let sel = EdgeSelector::parse_simple("sharp and not vertical").unwrap();
    let res = fillet_edges(&m, &sel, 0.1, 16, 2).expect("fillet");
    assert_eq!(res.segments, 8);
    let inv = MeshInvariants::compute(&res.mesh);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.components == 1, "{inv:?}");
    let want = 1.0 - 8.0 * (1.0 - PI / 4.0) * 0.01;
    let got = res.mesh.signed_volume();
    assert!((got - want).abs() < 2e-3 * want, "volume {got} vs {want}");
}
