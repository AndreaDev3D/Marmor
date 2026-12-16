//! Blender operator options of the selection language (measured against Blender 5.1 in the
//! parity programme): Select More / Less face step, linked delimit marks, similar edge and
//! vertex types, nth skip / nth, multi-axis mirror, shortest-path options, pole count,
//! non-manifold flags, loop / ring delimit and loop-to-region bigger.

use marmor_core::marks::{set_edge_marks, EdgeMark};
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_sphere};
use marmor_core::selection::VertSelector;
use marmor_core::selector::{EdgeSelector, FaceSelector};
use marmor_core::shrinkwrap::subdivide_linear;

fn box4() -> PolyMesh {
    // 4 x 4 quads per side, like Blender's cube subdivided twice.
    subdivide_linear(&make_box(2.0, 2.0, 2.0, 1), 2, 1_000_000, 1).0
}

fn nf(m: &PolyMesh, s: &str) -> usize {
    FaceSelector::parse_simple(s).unwrap_or_else(|e| panic!("{s}: {e}")).select(m).len()
}

fn ne(m: &PolyMesh, s: &str) -> usize {
    EdgeSelector::parse_simple(s).unwrap_or_else(|e| panic!("{s}: {e}")).select(m).len()
}

fn nv(m: &PolyMesh, s: &str) -> usize {
    VertSelector::parse_simple(s).unwrap_or_else(|e| panic!("{s}: {e}")).select(m).len()
}

const TOP_CENTRE: &str = "in_box((-0.6,-0.6,0.9),(0.6,0.6,1.1))";

#[test]
fn more_less_face_step() {
    let b = box4();
    assert_eq!(nf(&b, &format!("grow({TOP_CENTRE})")), 16);
    assert_eq!(nf(&b, &format!("grow({TOP_CENTRE}, face_step=false)")), 12);
    assert_eq!(nv(&b, &format!("grow({TOP_CENTRE})")), 25);
    assert_eq!(nv(&b, &format!("grow({TOP_CENTRE}, face_step=false)")), 21);
    assert_eq!(ne(&b, &format!("grow({TOP_CENTRE})")), 40);
    assert_eq!(ne(&b, &format!("grow({TOP_CENTRE}, face_step=false)")), 24);
    assert_eq!(nv(&b, &format!("shrink(grow({TOP_CENTRE}))")), 9);
    assert!(FaceSelector::parse_simple("grow(top, 1, maybe)").is_err());
}

#[test]
fn delimit_marks_and_similar_marks() {
    let mut b = box4();
    let ring: Vec<(usize, usize)> = EdgeSelector::parse_simple("in_box((-2,-2,-0.01),(2,2,0.01))").unwrap().select(&b);
    assert_eq!(ring.len(), 16);
    set_edge_marks(&mut b, EdgeMark::Seam, Some(&ring), true);
    assert_eq!(nf(&b, "linked((0.25,0.25,1))"), 96);
    assert_eq!(nf(&b, "linked((0.25,0.25,1), seam)"), 48, "the seam ring splits the box in halves");
    assert_eq!(nv(&b, "linked((0.5,0.5,1), \"seam\")"), 57);
    assert_eq!(ne(&b, "similar((1,0.25,0), seam)"), 16);
    assert_eq!(ne(&b, "similar((1,0.25,0.5), seam)"), 176);
    // A loop crossing the seam stops at it; a ring stops after it.
    assert_eq!(ne(&b, "loop((1,0.5,0.25))"), 16);
    assert_eq!(ne(&b, "loop((1,0.5,0.25), delimit=seam)"), 8);
    assert_eq!(ne(&b, "ring((1,0.25,0.5), delimit=seam)"), 9);
    assert!(EdgeSelector::parse_simple("loop((1,0,0), delimit=mat)").is_err());
}

#[test]
fn similar_counts_and_angles() {
    let b = box4();
    // Every edge of a box has two faces; face angle 90 on the cube edges, 0 elsewhere.
    assert_eq!(ne(&b, "similar((1,0.25,0), faces)"), b.faces.len() * 2);
    assert_eq!(ne(&b, "similar((1,1,0.25), face_angle)"), 48);
    assert_eq!(nv(&b, "similar((1,1,1), faces)"), 8);
    assert!(EdgeSelector::parse_simple("similar((1,1,0), face_angle, 1, greater)").is_err());
}

#[test]
fn nth_mirror_path_and_poles() {
    let b = box4();
    // Blender's skip / nth spelling equals n = skip + nth, keep = nth.
    let a = FaceSelector::parse_simple("nth(top, skip=2, nth=1)").unwrap().select(&b);
    let c = FaceSelector::parse_simple("nth(top, 3)").unwrap().select(&b);
    assert_eq!(a, c);
    assert_eq!(nf(&b, "mirrored(in_box((0.3,0.3,0.9),(2,2,1.1)), xy)"), 1);
    assert_eq!(nf(&b, "mirrored(in_box((0.3,0.3,0.9),(2,2,1.1)), \"xy\", extend=true)"), 4);
    assert_eq!(nv(&b, "path((-1,-1,-1), (1,1,1), fill=true)"), 98);
    assert_eq!(nv(&b, "path((-1,-1,-1), (1,1,1), topology=true)"), 13);
    assert_eq!(nf(&b, "path((-0.75,-0.75,1), (0.75,0.75,-1))"), 12);
    assert_eq!(nf(&b, "path((-0.75,-0.75,1), (0.75,0.75,-1), face_step=true)"), 8);
    let s = make_sphere(1.0, 32, 16, 1);
    assert_eq!(nv(&s, "poles()"), 2, "the two 32-edge poles of a UV sphere");
    assert_eq!(nv(&s, "poles(5, greater)"), 2);
    assert_eq!(nv(&b, "poles(3, equal)"), 8);
    assert_eq!(nf(&b, "nsides!=4"), 0);
}

#[test]
fn non_manifold_flags_and_region_bigger() {
    let b = box4();
    assert_eq!(ne(&b, "non_manifold"), 0);
    let open = marmor_core::surface::delete_faces(&b, &FaceSelector::parse_simple("top").unwrap());
    if let Ok((open, _)) = open {
        assert_eq!(ne(&open, "non_manifold(boundary=true, multi_face=false)"), 16);
        assert_eq!(ne(&open, "non_manifold(boundary=false)"), 0);
    }
    let s = make_sphere(1.0, 32, 16, 1);
    assert_eq!(nf(&s, "region(loop((0.915,0.09,0.383)))"), 192);
    assert_eq!(nf(&s, "region(loop((0.915,0.09,0.383)), bigger=true)"), 320);
}

#[test]
fn side_of_direction() {
    let b = box4();
    // A direction instead of an axis letter: the diagonal half-space through the origin.
    let n = nv(&b, "side_of((0,0,0), (1,1,0), \"pos\")");
    let m = nv(&b, "side_of((0,0,0), (-1,-1,0), \"pos\")");
    assert_eq!(n, m);
    assert!(n > 0 && n < b.verts.len());
}
