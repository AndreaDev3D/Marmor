//! Extended selection language: regions, nearest, grow / shrink, linked, loops and rings,
//! region boundaries, nth / checker, random, similar, mirrored, path, comparisons, materials,
//! element-kind conversions and vertex selectors.

use marmor_core::math::Vec3;
use marmor_core::mesh::{Material, PolyMesh};
use marmor_core::primitives::{make_box, make_cylinder, make_sphere};
use marmor_core::selection::VertSelector;
use marmor_core::selector::{EdgeSelector, FaceSelector};
use marmor_core::shrinkwrap::subdivide_linear;

fn bx() -> PolyMesh {
    make_box(1.0, 1.0, 1.0, 1)
}

fn cyl() -> PolyMesh {
    make_cylinder(1.0, 2.0, 16, 1)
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

#[test]
fn regions_and_nearest() {
    let b = bx();
    assert_eq!(nf(&b, "in_box((-1,-1,0.4), (1,1,1))"), 1);
    assert_eq!(nf(&b, "in_sphere((0,0,0.5), 0.1)"), 1);
    assert_eq!(nf(&b, "in_cyl((0,0,0), 0.1)"), 2, "infinite Z cylinder: top and bottom centroids");
    assert_eq!(nf(&b, "in_cyl((0,0,0), (0,0,1), 0.1)"), 1, "finite cylinder from z=0 up");
    assert_eq!(ne(&b, "in_box((0.4,-1,-1), (1,1,1))"), 4, "edge midpoints on the +x side");
    assert_eq!(nv(&b, "in_sphere((0.5,0.5,0.5), 0.1)"), 1);
    let right = FaceSelector::parse_simple("nearest((0.9, 0.1, 0))").expect("parse").select(&b);
    assert_eq!(right.len(), 1);
    assert!(b.faces[right[0]].has_tag("right"));
    assert_eq!(ne(&b, "nearest((0.5, 0.5, 0))"), 1);
    assert_eq!(nv(&b, "nearest((0.4, 0.4, 0.4))"), 1);
    assert_eq!(nf(&b, "in_poly((-1,-1), (1,-1), (0,0.3))"), 3, "top, bottom and front centroids lie inside the lasso seen from the top");
    assert_eq!(nv(&b, "in_poly((-1,-1), (1,-1), (0,0.3))"), 4);
    // Combines with the rest of the language, spaces inside the call are fine.
    assert_eq!(nf(&b, "in_sphere( (0, 0, 0), 0.6 ) and not (top or bottom)"), 4);
}

#[test]
fn grow_shrink_and_linked() {
    let b = bx();
    assert_eq!(nf(&b, "grow(top)"), 5);
    assert_eq!(nf(&b, "grow(top, 2)"), 6);
    assert_eq!(nf(&b, "shrink(not bottom)"), 1);
    // Blender's default Face Step: a corner's three faces, an edge's four faces.
    assert_eq!(nv(&b, "grow(nearest((0.5,0.5,0.5)))"), 7);
    assert_eq!(ne(&b, "grow(nearest((0.5,0.5,0.5)))"), 11);
    assert_eq!(nv(&b, "grow(nearest((0.5,0.5,0.5)), face_step=false)"), 4);
    assert_eq!(ne(&b, "grow(nearest((0.5,0.5,0.5)), 1, false)"), 5, "an edge plus the four touching its ends");
    // Two shells in one part: linked keeps one.
    let mut two = bx();
    let mut other = bx();
    other.translate(Vec3::new(3.0, 0.0, 0.0));
    two.append_mesh(&other);
    assert_eq!(nf(&two, "linked((3,0,0.5))"), 6);
    assert_eq!(nf(&two, "linked(right)"), 12, "both right faces seed both shells");
    assert_eq!(nv(&two, "linked((0,0,0))"), 8);
    // Delimit by angle: flat-linked faces.
    assert_eq!(nf(&b, "linked(top, 30)"), 1);
    let c = cyl();
    assert_eq!(nf(&c, "linked(nearest((1,0,0)), 30)"), 16, "the curved side, not the caps");
}

#[test]
fn loops_and_rings() {
    let c = cyl();
    assert_eq!(ne(&c, "ring(nearest((1,0,0)))"), 16, "vertical edges all round");
    assert_eq!(nf(&c, "ring(nearest((1,0,0)))"), 16, "the face loop crossed by the ring");
    assert_eq!(ne(&c, "loop(nearest((1,0.05,1)))"), 16, "rim loop follows the cap n-gon");
    assert_eq!(nv(&c, "loop(nearest((1,0.05,1)))"), 16);
    assert_eq!(nf(&c, "loop(nearest((1,0.05,1)))"), 17, "faces along the rim: the cap and 16 sides");
    let s = make_sphere(1.0, 16, 8, 1);
    // A latitude loop on the UV sphere, through the edge nearest a point on the equator.
    let eq = EdgeSelector::parse_simple("loop((1,0.05,0))").expect("parse").select(&s);
    assert_eq!(eq.len(), 16);
    assert!(eq.iter().all(|&(u, v)| s.verts[u].z.abs() < 1e-9 && s.verts[v].z.abs() < 1e-9));
    // A meridian loop runs pole to pole (stops at the poles).
    assert_eq!(ne(&s, "loop(nearest((0.7,0,0.7)))"), 8);
    // A seed selector: every vertical side edge seeds the same ring.
    assert_eq!(ne(&c, "ring(dir:(0,0,1))"), 16);
}

#[test]
fn region_boundary_and_inside() {
    let b = bx();
    assert_eq!(ne(&b, "boundary(top)"), 4);
    assert_eq!(ne(&b, "boundary(top or sides)"), 4, "the bottom rim");
    assert_eq!(nv(&b, "boundary(top)"), 4);
    assert_eq!(nf(&b, "boundary(top or sides)"), 4, "the region faces on its outline");
    assert_eq!(nf(&b, "region(boundary(top))"), 1, "the smaller side of the loop");
    let c = cyl();
    assert_eq!(nf(&c, "region(loop(nearest((1,0.05,1))))"), 1, "inside the top rim loop: the cap");
}

#[test]
fn nth_checker_and_random() {
    let c = cyl();
    assert_eq!(nf(&c, "nth(sides, 2)"), 8);
    assert_eq!(nf(&c, "checker(sides)"), 8);
    assert_eq!(nf(&c, "nth(sides, 4, 1)"), 4);
    // Checkerboard on a subdivided box top: a 4 x 4 grid keeps 8.
    let (g, _) = subdivide_linear(&bx(), 2, 1 << 20, 1);
    assert_eq!(nf(&g, "top"), 16);
    let picked = FaceSelector::parse_simple("checker(top)").expect("parse").select(&g);
    assert_eq!(picked.len(), 8);
    // No two picked faces share an edge.
    let adj = g.build_adjacency();
    for fs in adj.edge_faces.values() {
        assert!(!(fs.len() == 2 && picked.contains(&fs[0]) && picked.contains(&fs[1])));
    }
    let r1 = FaceSelector::parse_simple("random(all, 0.5, 7)").expect("parse").select(&g);
    let r2 = FaceSelector::parse_simple("random(all, 0.5, 7)").expect("parse").select(&g);
    let r3 = FaceSelector::parse_simple("random(all, 0.5, 8)").expect("parse").select(&g);
    assert_eq!(r1, r2, "seeded");
    assert_ne!(r1, r3, "another seed, another pick");
    assert_eq!(r1.len(), 48, "exactly half of 96, as Blender");
    assert_eq!(nf(&g, "random(top, 0)"), 0);
    assert_eq!(nf(&g, "random(top, 1)"), 16);
}

#[test]
fn similar_mirrored_path_and_comparisons() {
    let b = bx();
    assert_eq!(nf(&b, "similar(top, normal)"), 1);
    assert_eq!(nf(&b, "similar(top, normal, 91)"), 5);
    assert_eq!(nf(&b, "similar(top, area)"), 6);
    let (g, _) = subdivide_linear(&b, 1, 1 << 20, 1);
    assert_eq!(nf(&g, "similar(nearest((0.2,0.2,0.5)), coplanar)"), 4, "the four quads of the top");
    assert_eq!(nf(&g, "similar(nearest((0.2,0.2,0.5)), normal)"), 4);
    let c = cyl();
    assert_eq!(nf(&c, "similar(nearest((1,0,0)), sides)"), 16);
    assert_eq!(nf(&c, "similar(top, sides)"), 2);
    assert_eq!(ne(&c, "similar(nearest((1,0,0)), dir)"), 16, "vertical edges");
    assert_eq!(nv(&c, "similar(nearest((1,0,1)), valence)"), 32);
    let m = FaceSelector::parse_simple("mirrored(right, x)").expect("parse").select(&b);
    assert_eq!(m.len(), 1);
    assert!(b.faces[m[0]].has_tag("left"));
    assert_eq!(nf(&b, "right or mirrored(right, x)"), 2);
    assert_eq!(ne(&b, "path((-0.5,-0.5,-0.5), (0.5,0.5,0.5))"), 3);
    assert_eq!(nv(&b, "path((-0.5,-0.5,-0.5), (0.5,0.5,0.5))"), 4);
    assert_eq!(nf(&c, "nsides=4"), 16);
    assert_eq!(nf(&c, "nsides>4"), 2);
    assert_eq!(nf(&c, "nsides >= 16"), 2);
    assert_eq!(nf(&b, "area>0.99 and area<1.01"), 6);
    assert_eq!(nf(&b, "perim=4"), 6);
    assert_eq!(ne(&c, "length>1.9"), 16, "the side edges are 2 long");
    assert_eq!(nv(&b, "valence=3"), 8);
}

#[test]
fn materials_tags_and_conversions() {
    let mut b = bx();
    b.assign_material(Material { name: "steel".into(), ..Default::default() }, Some("top"));
    assert_eq!(nf(&b, "mat:steel"), 1);
    assert_eq!(nf(&b, "mat:default"), 5);
    assert_eq!(nf(&b, "similar(top, mat)"), 1);
    assert_eq!(ne(&b, "mat:steel"), 4);
    let b = bx();
    assert_eq!(ne(&b, "tag:top"), 4, "edges of faces tagged top");
    assert_eq!(ne(&b, "faces(top)"), 4);
    assert_eq!(nv(&b, "edges(vertical)"), 8);
    assert_eq!(nf(&b, "verts(z>0.4)"), 1, "faces whose vertices are all selected");
    assert_eq!(nf(&b, "edges(top_rim)"), 1);
    assert_eq!(nv(&b, "top"), 4, "face words select their vertices");
    assert_eq!(nv(&b, "max_z"), 4);
    assert_eq!(nv(&b, "normal:(1,1,1):10"), 1);
    assert_eq!(ne(&b, "normal:(0,1,1):10"), 1, "the edge between the top and back faces");
    assert_eq!(ne(&b, "dir:(0,0,1)"), 4);
    assert_eq!(ne(&b, "dir:x:5 and z>0"), 2);
}

#[test]
fn old_selectors_are_unchanged_and_errors_are_named() {
    let b = bx();
    // Plain selectors keep their per-element path and results.
    assert_eq!(nf(&b, "top"), 1);
    assert_eq!(nf(&b, "boundary"), 0, "bare 'boundary' is still a tag name for faces");
    assert_eq!(ne(&b, "boundary"), 0, "and open edges for edges");
    assert!(matches!(FaceSelector::parse_simple("cap").expect("tag"), FaceSelector::Tag(t) if t == "cap"));
    for (s, needle) in [
        ("in_box((0,0,0))", "usage: in_box"),
        ("in_sphere((0,0,0), -1)", "radius must be > 0"),
        ("grow(top, 1.5)", "whole number"),
        ("nth(top, 0)", "n must be >= 1"),
        ("random(top, 2)", "ratio must be in 0..=1"),
        ("similar(top, length)", "not a face property"),
        ("mirrored(top, w)", "axis must be letters from \"xyz\""),
        ("nsides=abc", "is not a number"),
        ("in_sphere((0,0), 1)", "3 numbers"),
    ] {
        let err = FaceSelector::parse_simple(s).expect_err(s);
        assert!(err.contains(needle), "{s}: {err}");
    }
}
