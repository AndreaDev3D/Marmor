//! Selection behaviours measured against Blender 5.1: exact random counts, keyword arguments,
//! checker deselect from a start element, similar thresholds and compare modes, side of active,
//! interior / loose faces, boundary loops on open surfaces and loop inner-region.

use marmor_core::math::Vec3;
use marmor_core::mesh::{Material, PolyMesh};
use marmor_core::primitives::{make_box, make_cylinder};
use marmor_core::selection::VertSelector;
use marmor_core::selector::{EdgeSelector, FaceSelector};
use marmor_core::shrinkwrap::subdivide_linear;

fn bx() -> PolyMesh {
    make_box(1.0, 1.0, 1.0, 1)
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

fn ferr(s: &str) -> String {
    FaceSelector::parse_simple(s).expect_err(s)
}

/// A flat n x n grid of unit quads in the XY plane (an open surface).
fn grid(n: usize) -> PolyMesh {
    let mut m = PolyMesh::new();
    for j in 0..=n {
        for i in 0..=n {
            m.add_vert(Vec3::new(i as f64, j as f64, 0.0));
        }
    }
    let id = |i: usize, j: usize| j * (n + 1) + i;
    for j in 0..n {
        for i in 0..n {
            m.add_face(vec![id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1)], 1, None);
        }
    }
    m
}

#[test]
fn random_keeps_exactly_blenders_count() {
    let b = bx();
    // Blender: floor(count * ratio) in single precision.
    for (ratio, want) in [(0.0, 0), (0.33, 1), (0.4, 2), (0.5, 3), (0.66, 3), (0.99, 5), (1.0, 6)] {
        assert_eq!(nf(&b, &format!("random(all, {ratio}, 4)")), want, "ratio {ratio}");
    }
    assert_eq!(nf(&b, "random(top, 0.99)"), 0, "one face, ratio below 1");
    assert_eq!(nf(&b, "random(top, 1)"), 1);
    let (g, _) = subdivide_linear(&b, 2, 1 << 20, 1);
    for seed in 0..5 {
        assert_eq!(nf(&g, &format!("random(all, 0.5, {seed})")), 48);
        assert_eq!(nv(&g, &format!("random(all, 0.25, {seed})")), (g.verts.len() as f32 * 0.25) as usize);
    }
    assert!(ferr("random(all, 0.5, 1.5)").contains("whole"), "fractional seed");
}

#[test]
fn selector_functions_take_keyword_arguments() {
    let b = bx();
    let (g, _) = subdivide_linear(&b, 2, 1 << 20, 1);
    assert_eq!(nf(&g, "random(all, ratio=0.5, seed=3)"), 48);
    assert_eq!(
        FaceSelector::parse_simple("random(all, 0.5, seed=3)").unwrap().select(&g),
        FaceSelector::parse_simple("random(all, 0.5, 3)").unwrap().select(&g)
    );
    assert_eq!(nf(&b, "grow(top, steps=2)"), 6);
    assert_eq!(nf(&b, "grow(sel=top, n=1)"), 5);
    assert_eq!(nf(&b, "similar(top, mode=area, tol=0)"), 6);
    assert_eq!(nf(&b, "in_sphere(center=(0,0,0.5), r=0.1)"), 1);
    let c = make_cylinder(1.0, 2.0, 16, 1);
    assert_eq!(nf(&c, "nth(sides, every=2)"), 8);
    for (s, needle) in [
        ("random(all, 0.5, sed=1)", "random() has no argument 'sed' (arguments: sel, ratio, seed)"),
        ("grow(top, n=1, steps=2)", "given twice"),
        ("random(all, ratio=0.5, 1)", "after a keyword argument"),
        ("in_poly((0,0), (1,0), (0,1), z=1)", "positional arguments only"),
        ("similar(top, aera)", "unknown mode 'aera'"),
        ("side_of((0,0,0), w)", "axis must be \"x\", \"y\" or \"z\""),
        ("similar(top, sides, compare=bigger)", "compare"),
    ] {
        let err = ferr(s);
        assert!(err.contains(needle), "{s}: {err}");
    }
}

#[test]
fn nth_and_checker_follow_blenders_checker_deselect() {
    let (g, _) = subdivide_linear(&bx(), 2, 1 << 20, 1);
    let corner = "(-0.375,-0.375,0.5)";
    // Steps from the corner face of the 4 x 4 top are i + j; kept when (offset + d) % n >= n - keep.
    assert_eq!(nf(&g, &format!("nth(top, 3, start={corner})")), 5);
    assert_eq!(nf(&g, &format!("nth(top, 3, keep=2, start={corner})")), 10);
    assert_eq!(nf(&g, &format!("checker(top, start={corner})")), 8);
    assert_eq!(nf(&g, &format!("checker(top, start={corner}) and nearest({corner})")), 0, "the start is dropped");
    assert_eq!(nf(&g, &format!("checker(top, 1, start={corner}) and nearest({corner})")), 1, "offset 1 keeps it");
    assert!(ferr("nth(top, 3, keep=4)").contains("keep"));
    // A closed ring is walked one way round: 16 side quads, steps 0..15.
    let c = make_cylinder(1.0, 2.0, 16, 1);
    assert_eq!(nf(&c, "nth(sides, 3)"), 5);
    assert_eq!(nf(&c, "nth(sides, 4, 1)"), 4);
}

#[test]
fn similar_uses_absolute_thresholds_and_compare_modes() {
    let b = make_box(1.0, 1.0, 2.0, 1);
    assert_eq!(nf(&b, "top"), 1);
    assert_eq!(nf(&b, "similar(top, area)"), 2, "top and bottom (area 1)");
    assert_eq!(nf(&b, "similar(top, area, 0.99)"), 2, "the sides differ by 1");
    assert_eq!(nf(&b, "similar(top, area, 1)"), 6);
    assert_eq!(nf(&b, "similar(top, area, compare=greater)"), 6);
    assert_eq!(nf(&b, "similar(right, area, compare=greater)"), 4, "the four sides (area 2)");
    assert_eq!(nf(&b, "similar(right, area, compare=less)"), 6);
    let c = make_cylinder(1.0, 2.0, 16, 1);
    // Whole-number properties compare strictly; the seeds stay selected.
    assert_eq!(nf(&c, "similar(nearest((1,0,0)), sides, compare=greater)"), 3);
    assert_eq!(nf(&c, "similar(top, sides, compare=less)"), 17);
    assert!(ferr("similar(top, mat, compare=greater)").contains("compare"));
}

#[test]
fn side_of_active_point() {
    let b = bx();
    // Blender's Select Side of Active tests vertices; faces follow when all their vertices do.
    assert_eq!(nf(&b, "side_of((0,0,0), z)"), 1, "only the top has every vertex above");
    assert_eq!(nf(&b, "side_of((0,0,0), z, neg)"), 1);
    assert_eq!(nf(&b, "side_of((0,0,0), z, align)"), 0);
    assert_eq!(nf(&b, "side_of((0,0,-0.5), z, align)"), 1, "the bottom lies on the level");
    assert_eq!(nf(&b, "side_of((0,0,0.2), z, pos)"), 1);
    assert_eq!(nv(&b, "side_of(at=(0,0,0), axis=x, sign=neg)"), 4);
    assert_eq!(ne(&b, "side_of((0,0,0), z)"), 4, "the top's edges");
    // QA round 3: UV sphere 16 x 8, Side of Active -Y from the vertex at (0, -0.383, 0.924):
    // Blender 16 faces (the old centre rule took 32).
    let s = marmor_core::primitives::make_sphere(1.0, 16, 8, 1);
    assert_eq!(nf(&s, "side_of((0,-0.38268343,0.92387953), y, neg)"), 16);
}

#[test]
fn non_manifold_faces_need_every_edge_non_manifold() {
    // Blender: Select Non-Manifold on an open grid selects its boundary edges and vertices, and
    // no face (QA round 3: Marmor took the 12 faces along the rim).
    let g = grid(4);
    assert_eq!(nf(&g, "non_manifold"), 0);
    assert_eq!(ne(&g, "non_manifold"), 16);
    assert_eq!(nv(&g, "non_manifold"), 16);
    // A lone quad: every edge open, so the face is selected.
    assert_eq!(nf(&grid(1), "non_manifold"), 1);
}

#[test]
fn interior_loose_and_ungrouped() {
    let b = bx();
    assert_eq!(nf(&b, "interior"), 0);
    assert_eq!(nf(&b, "loose"), 0);
    assert_eq!(nv(&b, "loose"), 0);
    assert_eq!(nv(&b, "ungrouped"), 8, "no vertex groups");
    // Two cubes sharing a middle wall: the wall's edges each have three faces.
    let mut m = PolyMesh::new();
    let mut v = |x: f64, y: f64, z: f64| m.add_vert(Vec3::new(x, y, z));
    let p: Vec<usize> = (0..12).map(|i| v((i % 3) as f64, ((i / 3) % 2) as f64, (i / 6) as f64)).collect();
    let q = |x: usize, y: usize, z: usize| p[z * 6 + y * 3 + x];
    let faces = [
        [q(0, 0, 0), q(0, 1, 0), q(1, 1, 0), q(1, 0, 0)],
        [q(1, 0, 0), q(1, 1, 0), q(2, 1, 0), q(2, 0, 0)],
        [q(0, 0, 1), q(1, 0, 1), q(1, 1, 1), q(0, 1, 1)],
        [q(1, 0, 1), q(2, 0, 1), q(2, 1, 1), q(1, 1, 1)],
        [q(0, 0, 0), q(1, 0, 0), q(1, 0, 1), q(0, 0, 1)],
        [q(1, 0, 0), q(2, 0, 0), q(2, 0, 1), q(1, 0, 1)],
        [q(0, 1, 0), q(0, 1, 1), q(1, 1, 1), q(1, 1, 0)],
        [q(1, 1, 0), q(1, 1, 1), q(2, 1, 1), q(2, 1, 0)],
        [q(0, 0, 0), q(0, 0, 1), q(0, 1, 1), q(0, 1, 0)],
        [q(2, 0, 0), q(2, 1, 0), q(2, 1, 1), q(2, 0, 1)],
        [q(1, 0, 0), q(1, 1, 0), q(1, 1, 1), q(1, 0, 1)],
    ];
    for f in faces {
        m.add_face(f.to_vec(), 1, None);
    }
    let wall = FaceSelector::parse_simple("interior").unwrap().select(&m);
    assert_eq!(wall, vec![10]);
    // A loose vertex and a loose quad beside a box.
    let mut l = bx();
    l.add_vert(Vec3::new(5.0, 0.0, 0.0));
    let a = l.add_vert(Vec3::new(3.0, 0.0, 0.0));
    let b2 = l.add_vert(Vec3::new(4.0, 0.0, 0.0));
    let c = l.add_vert(Vec3::new(4.0, 1.0, 0.0));
    let d = l.add_vert(Vec3::new(3.0, 1.0, 0.0));
    l.add_face(vec![a, b2, c, d], 1, None);
    assert_eq!(nf(&l, "loose"), 1);
    assert_eq!(nv(&l, "loose"), 1, "the vertex in no edge or face");
}

#[test]
fn boundary_loops_rims_and_inner_region() {
    let g = grid(3);
    // Open border: the walk stops at the corners.
    assert_eq!(ne(&g, "loop((1.5,0,0))"), 3);
    // Across the grid through four-edge vertices, stopping at the border.
    assert_eq!(ne(&g, "loop((1.5,1,0))"), 3);
    assert_eq!(nf(&g, "ring((1.5,1,0))"), 3, "the face loop across the grid");
    // Loop inner-region: one edge separates nothing, so the whole piece (Blender).
    assert_eq!(nf(&bx(), "region(nearest((0.5,0.5,0)))"), 6);
    let c = make_cylinder(1.0, 2.0, 16, 1);
    assert_eq!(nf(&c, "region(loop(nearest((1,0.05,1))))"), 1);
    // Linked with material delimit.
    let mut b = bx();
    b.assign_material(Material { name: "steel".into(), ..Default::default() }, Some("top"));
    assert_eq!(nf(&b, "linked(bottom, mat)"), 5);
    assert_eq!(nf(&b, "linked(top, \"mat\")"), 1);
    assert_eq!(nf(&b, "linked(top, 30+mat)"), 1);
    assert_eq!(nf(&b, "linked(bottom, 100+mat)"), 5);
}
