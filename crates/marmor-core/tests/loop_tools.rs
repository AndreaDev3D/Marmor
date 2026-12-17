//! Loop tools (parity backlog E1): loop_cut, subdivide_edge_ring, offset_edge_loops, edge_slide,
//! vert_slide.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::{boolean_op, has_self_intersections, BoolOp};
use marmor_core::invariants::MeshInvariants;
use marmor_core::ring_interp::RingShape;
use marmor_core::loop_tools::{edge_slide, loop_cut, offset_edge_loops, subdivide_edge_ring, vert_slide, LoopCutOpts};
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder};
use marmor_core::selection::VertSelector;
use marmor_core::selector::EdgeSelector;
use marmor_core::surface::make_grid;

fn esel(s: &str) -> EdgeSelector {
    EdgeSelector::parse_simple(s).expect("edge selector")
}

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid() && inv.boundary_edges == 0, "{inv:?}");
    assert!(!has_self_intersections(m));
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// Vertices with a given coordinate.
fn count_at(m: &PolyMesh, f: impl Fn(Vec3) -> bool) -> usize {
    m.verts.iter().filter(|&&p| f(p)).count()
}

#[test]
fn loop_cut_around_a_box_keeps_the_shape() {
    let b = make_box(2.0, 2.0, 2.0, 0);
    // Seed: the top edge of the +X face (runs along Y); the ring goes round +X, bottom, -X, top.
    let (m, st) = loop_cut(&b, &esel("nearest((1, 0, 0.9))"), LoopCutOpts::default(), 1).unwrap();
    assert_solid(&m);
    assert_eq!(st.rings, 1);
    assert_eq!(st.split_faces, 4);
    assert_eq!(m.verts.len(), 12);
    assert_eq!(m.faces.len(), 10);
    assert!(near(m.signed_volume(), 8.0));
    // The new loop lies in the plane y = 0.
    assert_eq!(count_at(&m, |p| p.y.abs() < 1e-12), 4);

    let (m3, _) = loop_cut(&b, &esel("nearest((1, 0, 0.9))"), LoopCutOpts { cuts: 3, ..Default::default() }, 1).unwrap();
    assert_solid(&m3);
    assert_eq!(m3.faces.len(), 6 + 4 * 3);
    for y in [-0.5, 0.0, 0.5] {
        assert_eq!(count_at(&m3, |p| (p.y - y).abs() < 1e-12), 4, "loop at y={y}");
    }

    // factor 0.5 slides the single cut to 3/4 of the seed edge, toward +Y (its higher end).
    let (mf, _) = loop_cut(&b, &esel("nearest((1, 0, 0.9))"), LoopCutOpts { factor: 0.5, ..Default::default() }, 1).unwrap();
    assert_eq!(count_at(&mf, |p| (p.y - 0.5).abs() < 1e-12), 4);
    let (mn, _) = loop_cut(&b, &esel("nearest((1, 0, 0.9))"), LoopCutOpts { factor: -0.5, ..Default::default() }, 1).unwrap();
    assert_eq!(count_at(&mn, |p| (p.y + 0.5).abs() < 1e-12), 4);
}

#[test]
fn loop_cut_on_a_cylinder_rings_and_ngon_caps() {
    let c = make_cylinder(1.0, 2.0, 12, 0);
    // A vertical side edge: the ring runs round all 12 side quads (a horizontal loop).
    let side = esel("nearest((1, 0, 0))");
    let (m, st) = loop_cut(&c, &side, LoopCutOpts::default(), 1).unwrap();
    assert_solid(&m);
    assert_eq!(st.split_faces, 12);
    assert_eq!(m.faces.len(), 14 + 12);
    assert!(near(m.signed_volume(), c.signed_volume()));
    assert_eq!(count_at(&m, |p| p.z.abs() < 1e-12), 12);
    // A rim edge: the ring crosses one side quad and stops at the n-gon caps, which get the new
    // points in their outline (Blender behaviour).
    let a = std::f64::consts::PI / 12.0;
    let rim = esel(&format!("nearest(({}, {}, 1))", a.fcos(), a.fsin()));
    let (r, st) = loop_cut(&c, &rim, LoopCutOpts::default(), 1).unwrap();
    assert_solid(&r);
    assert_eq!(st.split_faces, 1);
    assert_eq!(r.faces.len(), 15);
    let caps: Vec<usize> = r.faces.iter().filter(|f| f.verts.len() > 4).map(|f| f.verts.len()).collect();
    assert_eq!(caps, vec![13, 13]);
    assert!(near(r.signed_volume(), c.signed_volume()));
}

#[test]
fn loop_cut_on_a_surface_and_even_mode() {
    let g = make_grid(2.0, 2.0, 4, 4, 0).unwrap();
    let (m, st) = loop_cut(&g, &esel("nearest((-0.75, 0.5, 0))"), LoopCutOpts { cuts: 2, ..Default::default() }, 1).unwrap();
    assert!(m.surface);
    assert!(MeshInvariants::compute(&m).is_valid_surface());
    assert_eq!(st.split_faces, 4);
    assert_eq!(m.faces.len(), 16 + 8);
    // A tapered ring: with `even` every cut sits at the same distance from the low side.
    let mut wedge = make_box(2.0, 2.0, 2.0, 0);
    for v in &mut wedge.verts {
        if v.x > 0.0 {
            v.y *= 0.5;
        }
    }
    let seed = esel("nearest((-1, 0, 0.99))");
    let (e, _) = loop_cut(&wedge, &seed, LoopCutOpts { factor: -0.5, even: true, ..Default::default() }, 1).unwrap();
    assert_solid(&e);
    // Seed edge (x=-1, z=1) has length 2 and runs along Y: the cut is 0.5 from its low end.
    assert!(e.verts.iter().any(|p| near(p.x, -1.0) && near(p.y, -0.5) && near(p.z, 1.0)));
    // On the short (length 1) edges at x=+1 the cut sits 0.5 from the low end too: y = 0.
    assert!(e.verts.iter().any(|p| near(p.x, 1.0) && near(p.y, 0.0)));
}

#[test]
fn loop_cut_refuses_triangulated_regions_with_a_hint() {
    let a = make_box(2.0, 2.0, 2.0, 0);
    let mut b = make_cylinder(0.4, 3.0, 16, 0);
    b.translate(Vec3::new(0.3, 0.1, 0.0));
    let holed = boolean_op(&a, &b, BoolOp::Difference, None, 1).unwrap();
    let tri = holed.triangulated();
    let err = loop_cut(&tri, &esel("nearest((1, 0.3, 0.2))"), LoopCutOpts::default(), 2).unwrap_err();
    assert!(err.contains("tris_to_quads") && err.contains("knife"), "{err}");
}

#[test]
fn subdivide_edge_ring_cuts_only_between_selected_edges() {
    let b = make_box(2.0, 2.0, 2.0, 0);
    let (m, st) = subdivide_edge_ring(&b, &esel("ring((1, 0, 1))"), 2, RingShape::default(), 1).unwrap();
    assert_solid(&m);
    assert_eq!(st.split_faces, 4);
    assert_eq!(m.verts.len(), 16);
    assert!(near(m.signed_volume(), 8.0));
    // A profile factor scales the new loops out: more volume, still a clean solid.
    let bulge = RingShape { factor: 0.5, ..RingShape::default() };
    let (s, _) = subdivide_edge_ring(&b, &esel("ring((1, 0, 1))"), 3, bulge, 1).unwrap();
    assert_solid(&s);
    assert!(s.signed_volume() > 8.5, "{}", s.signed_volume());
    // Only two opposite edges of one quad selected: just that quad is cut.
    let (one, st) = subdivide_edge_ring(&b, &esel("nearest((1, 0, 1)) or nearest((1, 0, -1))"), 1, RingShape::default(), 1).unwrap();
    assert_solid(&one);
    assert_eq!(st.split_faces, 1);
}

#[test]
fn edge_slide_and_offset_loops() {
    let b = make_box(2.0, 2.0, 2.0, 0);
    let (lc, _) = loop_cut(&b, &esel("nearest((1, 0, 0.9))"), LoopCutOpts::default(), 1).unwrap();
    // The new loop (y = 0) slides half way to y = +1: positive factor goes toward +Y here.
    let (s, st) = edge_slide(&lc, &esel("loop((1, 0, 0))"), 0.5, false, false).unwrap();
    assert_solid(&s);
    assert_eq!(st.moved, 4);
    assert_eq!(count_at(&s, |p| near(p.y, 0.5)), 4);
    assert!(near(s.signed_volume(), 8.0));
    let (s2, _) = edge_slide(&lc, &esel("loop((1, 0, 0))"), -0.25, false, false).unwrap();
    assert_eq!(count_at(&s2, |p| near(p.y, -0.25)), 4);
    assert!(edge_slide(&lc, &esel("loop((1, 0, 0))"), 1.0, false, false).is_err());

    // Offset: two loops at 0.25 of the side edges, on both sides of y = 0.
    let (o, st) = offset_edge_loops(&lc, &esel("loop((1, 0, 0))"), 0.25, false, 2).unwrap();
    assert_solid(&o);
    assert_eq!(st.rings, 2);
    assert_eq!(o.verts.len(), 20);
    assert_eq!(count_at(&o, |p| near(p.y, 0.25)), 4);
    assert_eq!(count_at(&o, |p| near(p.y, -0.25)), 4);
    assert!(near(o.signed_volume(), 8.0));
}

#[test]
fn vert_slide_moves_along_the_chosen_edge() {
    let b = make_box(2.0, 2.0, 2.0, 0);
    let (m, st) = vert_slide(&b, &VertSelector::parse_simple("nearest((1,1,1))").unwrap(), 0.25, Vec3::new(0.0, 0.0, -1.0), false).unwrap();
    assert_solid(&m);
    assert_eq!(st.moved, 1);
    assert!(m.verts.iter().any(|p| near(p.x, 1.0) && near(p.y, 1.0) && near(p.z, 0.5)));
    // The top face bent and was split: volume loses the tetrahedron under the moved corner.
    assert!(near(m.signed_volume(), 8.0 - 0.5 * 2.0 * 2.0 * 0.5 / 3.0));
}
