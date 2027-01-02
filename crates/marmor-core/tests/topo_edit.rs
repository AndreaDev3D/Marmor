//! Split / rip / separate / join (E7), grid fill and beauty fill (E6), delete by vertices and
//! edges, delete edge loops (E5), snap to symmetry and origin modes (E8).

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder, make_sphere};
use marmor_core::selection::VertSelector;
use marmor_core::selector::{EdgeSelector, FaceSelector};
use marmor_core::surface::{boundary_loops, delete_faces, make_grid};

fn esel(s: &str) -> EdgeSelector {
    EdgeSelector::parse_simple(s).expect("edge selector")
}
fn fsel(s: &str) -> FaceSelector {
    FaceSelector::parse_simple(s).expect("face selector")
}
fn vsel(s: &str) -> VertSelector {
    VertSelector::parse_simple(s).expect("vertex selector")
}

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(!m.surface && inv.is_valid_solid() && inv.boundary_edges == 0, "{inv:?}");
}

fn assert_surface(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(m.surface && inv.is_valid_surface(), "{inv:?}");
}

#[test]
fn split_rip_separate_join() {
    use marmor_core::split_join::*;
    let b = make_box(2.0, 2.0, 2.0, 0);
    // Split the top face off: its 4 corners are duplicated, two open loops.
    let (s, n) = split_faces(&b, &fsel("top")).unwrap();
    assert_surface(&s);
    assert_eq!(n, 4);
    assert_eq!(s.verts.len(), 12);
    assert_eq!(boundary_loops(&s).len(), 2);
    assert_eq!(MeshInvariants::compute(&s).components, 2);

    // Rip a ring all the way round a loop-cut box: two open halves.
    let (lc, _) = marmor_core::loop_tools::loop_cut(&b, &esel("nearest((1, 0, 0.9))"), Default::default(), 1).unwrap();
    let (r, st) = rip_edges(&lc, &esel("y>-0.01 and y<0.01"), &RipOpts::default()).unwrap();
    assert_surface(&r);
    assert_eq!((st.ripped_edges, st.new_verts, st.openings), (4, 4, 2));
    assert_eq!(MeshInvariants::compute(&r).components, 2);
    // ends="joined" (Marmor's rip before 2026-12-13).
    let joined = RipOpts { ends: RipEnds::Joined, ..Default::default() };
    // A slit in a grid: three edges in a row, the middle vertices torn apart, ends joined.
    let g = make_grid(4.0, 4.0, 4, 4, 0).unwrap();
    let (rg, st) = rip_verts(&g, &vsel("y>-0.01 and y<0.01 and x>-1.5 and x<1.5"), &joined).unwrap();
    assert_surface(&rg);
    assert_eq!((st.ripped_edges, st.new_verts), (2, 1));
    assert_eq!(boundary_loops(&rg).len(), 2, "outer rim + the slit");
    // A single interior edge opens at a new midpoint into a zero-width slit: two copies of the
    // midpoint, ends joined.
    let (r1, st) = rip_edges(&g, &esel("nearest((0.5, 0, 0))"), &joined).unwrap();
    assert_surface(&r1);
    assert_eq!((st.ripped_edges, st.new_verts), (1, 2));
    assert_eq!(boundary_loops(&r1).len(), 2, "outer rim + the slit");
    let mids = r1.verts.iter().filter(|p| (p.x - 0.5).abs() < 1e-12 && p.y.abs() < 1e-12).count();
    assert_eq!(mids, 2);
    assert!((r1.verts.len(), r1.faces.len()) == (g.verts.len() + 2, g.faces.len()));
    // On a closed box too: the part opens along that edge.
    let (rb, st) = rip_edges(&b, &esel("nearest((1, 0, 1))"), &joined).unwrap();
    assert_surface(&rb);
    assert_eq!(st.openings, 1);

    // Blender's ends (default; Blender 5.1 Rip measured through its GUI): the tear goes one edge
    // further at each end inside the part, whose end vertices split; the far ends stay joined.
    let (rg, st) = rip_verts(&g, &vsel("y>-0.01 and y<0.01 and x>-1.5 and x<1.5"), &RipOpts::default()).unwrap();
    assert_eq!((st.ripped_edges, st.new_verts, rg.verts.len()), (4, 3, 28));
    let (r1, st) = rip_edges(&g, &esel("nearest((0.5, 0, 0))"), &RipOpts::default()).unwrap();
    assert_eq!((st.ripped_edges, st.new_verts, r1.verts.len()), (3, 2, 27));
    // Rip Fill with a move: the moving side goes along, the gap gets faces (quads along the tear,
    // triangles at the far ends); a box edge rip with fill closes again (Blender: F 24 -> 28 on a
    // subdivided cube, no open edge).
    let fill = RipOpts { offset: Some(Vec3::new(0.0, 0.2, 0.0)), fill: true, ..Default::default() };
    let (rf, st) = rip_verts(&g, &vsel("y>-0.01 and y<0.01 and x>-1.5 and x<1.5"), &fill).unwrap();
    assert_eq!((st.fill_faces, st.moved_verts, rf.faces.len()), (4, 3, 20));
    assert!(rf.verts.iter().filter(|p| (p.y - 0.2).abs() < 1e-12).count() == 3, "the +y side moved");
    let (bf, st) = rip_edges(&b, &esel("nearest((1, 0, 1))"), &RipOpts { offset: Some(Vec3::new(0.1, 0.0, 0.1)), fill: true, ..Default::default() }).unwrap();
    assert!(!bf.surface && st.fill_faces == 3 && bf.faces.len() == 9, "{st:?}");
    assert!(rip_edges(&g, &esel("nearest((0.5, 0, 0))"), &RipOpts { fill: true, ..Default::default() }).unwrap_err().contains("move="));

    // Separate the top: a closed rest is impossible, both pieces are surfaces.
    let (rest, top) = separate_faces(&b, &fsel("top")).unwrap();
    assert_surface(&rest);
    assert_surface(&top);
    assert_eq!((rest.faces.len(), top.faces.len()), (5, 1));

    // Join two separate boxes: two closed shells, volume adds up.
    let mut b2 = make_box(1.0, 1.0, 1.0, 0);
    b2.translate(Vec3::new(3.0, 0.0, 0.0));
    let (j, st) = join_parts(&[&b, &b2]).unwrap();
    assert_solid(&j);
    assert_eq!(st.shells, 2);
    assert!(!st.overlapping);
    assert!((j.signed_volume() - 9.0).abs() < 1e-9);
    let mut b3 = make_box(1.0, 1.0, 1.0, 0);
    b3.translate(Vec3::new(0.8, 0.0, 0.0));
    assert!(join_parts(&[&b, &b3]).unwrap().1.overlapping);
    // A part that is flawed before the join (a face is missing, but it calls itself solid) does not stop it.
    let mut torn = b2.clone();
    torn.faces.pop();
    torn.surface = false;
    assert_eq!(join_parts(&[&b, &torn]).unwrap().0.faces.len(), b.faces.len() + torn.faces.len());
}

#[test]
fn grid_and_beauty_fill() {
    use marmor_core::fill_tools::*;
    // A box without its top: a 4-edge hole, grid filled with one quad -> solid again.
    let (open, _) = delete_faces(&make_box(2.0, 2.0, 2.0, 0), &fsel("top")).unwrap();
    let (f, st) = grid_fill(&open, None, None, 0, 1).unwrap();
    assert_solid(&f);
    assert_eq!(st.quads, 1);
    assert!((f.signed_volume() - 8.0).abs() < 1e-9);
    // A cylinder without its top cap (24 edges): span 6 -> 6 x 6 grid.
    let c = make_cylinder(1.0, 2.0, 24, 0);
    let (oc, _) = delete_faces(&c, &fsel("top")).unwrap();
    let (fc, st) = grid_fill(&oc, None, Some(6), 0, 1).unwrap();
    assert_solid(&fc);
    assert_eq!((st.quads, st.grid), (36, (6, 6)));
    // The grid lies in the cap plane, inside the rim.
    let top: Vec<&Vec3> = fc.verts.iter().filter(|p| (p.z - 1.0).abs() < 1e-9).collect();
    assert_eq!(top.len(), 24 + 25);
    assert!(top.iter().all(|p| p.x.fhypot(p.y) <= 1.0 + 1e-9));
    assert!((fc.signed_volume() - c.signed_volume()).abs() < 1e-9);
    assert!(grid_fill(&oc, None, Some(12), 0, 1).unwrap_err().contains("span must be"));
    // An odd loop: one corner of the grid is a triangle, the rest quads; closed again.
    let c7 = make_cylinder(1.0, 2.0, 7, 0);
    let (o7, _) = delete_faces(&c7, &fsel("top")).unwrap();
    let (f7, st) = grid_fill(&o7, None, None, 0, 1).unwrap();
    assert_eq!(st.tris, 1);
    assert!(st.quads >= 2);
    let inv = MeshInvariants::compute(&f7);
    assert!(inv.is_valid_solid() && inv.boundary_edges == 0, "{inv:?}");
    assert!((f7.signed_volume() - c7.signed_volume()).abs() < 1e-9);
    // Every odd size from a triangle up, at every offset.
    for segs in [3usize, 5, 9, 11] {
        let c = make_cylinder(1.0, 2.0, segs, 0);
        let (o, _) = delete_faces(&c, &fsel("top")).unwrap();
        for off in 0..segs {
            let (f, st) = grid_fill(&o, None, None, off, 1).unwrap();
            assert_eq!(st.tris, 1, "{segs} {off}");
            assert!(MeshInvariants::compute(&f).is_valid_solid(), "{segs} {off}");
            assert!((f.signed_volume() - c.signed_volume()).abs() < 1e-9, "{segs} {off}");
        }
    }

    // Beauty fill of a non-flat hole: a sphere with its top cap fan removed and a bent rim.
    let s = make_sphere(1.0, 16, 8, 0);
    let (os, _) = delete_faces(&s, &fsel("z>0.75")).unwrap();
    let (fs, tris) = fill_beauty(&os, None, 1).unwrap();
    assert_solid(&fs);
    assert_eq!(tris, 16 - 2);
    // Edge-selection form: loops touched by the selection.
    let two = {
        let (a, _) = delete_faces(&c, &fsel("top or bottom")).unwrap();
        a
    };
    assert_eq!(loops_of_edges(&two, &esel("z>0.9"), "fill").unwrap().len(), 1);
    // Extrude an open chain of boundary edges (part of the grid's rim).
    let g = make_grid(2.0, 2.0, 2, 2, 0).unwrap();
    let (eg, chains) = extrude_edge_chains(&g, &esel("x>0.9 and boundary"), marmor_core::surface::EdgeExtrude::Outward(0.5), 1).unwrap();
    assert_surface(&eg);
    assert_eq!(chains, 1);
    assert_eq!(eg.faces.len(), 4 + 2);
}

#[test]
fn delete_and_delete_edge_loops() {
    use marmor_core::topo_misc::*;
    let b = make_box(2.0, 2.0, 2.0, 0);
    let (dv, n) = delete_verts(&b, &vsel("nearest((1, 1, 1))")).unwrap();
    assert_surface(&dv);
    assert_eq!((n, dv.faces.len(), dv.verts.len()), (3, 3, 7));
    let (de, n) = delete_edges(&b, &esel("nearest((1, 0, 1))")).unwrap();
    assert_surface(&de);
    assert_eq!(n, 2);
    // Loop cut then delete the loop: back to the plain box.
    let (lc, _) = marmor_core::loop_tools::loop_cut(&b, &esel("nearest((1, 0, 0.9))"), Default::default(), 1).unwrap();
    let (back, _) = delete_edge_loops(&lc, &esel("loop((1, 0, 0.5))"), 2).unwrap();
    assert_solid(&back);
    assert_eq!((back.verts.len(), back.faces.len()), (8, 6));
    // Delete loops on a cylinder side after two loop cuts.
    let c = make_cylinder(1.0, 2.0, 16, 0);
    let (c2, _) = marmor_core::loop_tools::loop_cut(&c, &esel("nearest((1, 0, 0))"), marmor_core::loop_tools::LoopCutOpts { cuts: 2, ..Default::default() }, 1).unwrap();
    let (c1, _) = delete_edge_loops(&c2, &esel("loop((0.99, 0.05, 0.3333333333))"), 2).unwrap();
    assert_solid(&c1);
    assert_eq!(c1.faces.len(), c.faces.len() + 16);
}

#[test]
fn snap_to_symmetry_pairs_and_centres() {
    use marmor_core::topo_misc::*;
    let mut b = make_box(2.0, 2.0, 2.0, 0);
    // Nudge the +X side slightly and one -X vertex off.
    for p in &mut b.verts {
        if p.x > 0.0 {
            p.x += 0.003;
        }
        if p.x < 0.0 && p.y > 0.0 && p.z > 0.0 {
            p.y += 0.002;
        }
    }
    let (m, st) = snap_to_symmetry(&b, 0, true, 0.01, 1.0).unwrap();
    assert_eq!((st.pairs, st.unmatched), (4, 0));
    for v in &m.verts {
        assert!(m.verts.iter().any(|w| (w.x + v.x).abs() < 1e-12 && (w.y - v.y).abs() < 1e-12 && (w.z - v.z).abs() < 1e-12));
    }
    // Half-way: both sides meet in the middle.
    let (h, _) = snap_to_symmetry(&b, 0, true, 0.01, 0.5).unwrap();
    assert!(h.verts.iter().all(|p| (p.x.abs() - 1.0015).abs() < 1e-12));
    // A vertex near the plane moves onto it.
    let mut c = make_cylinder(1.0, 2.0, 16, 0);
    c.verts[0].y += 1e-4;
    let (cc, _) = snap_to_symmetry(&c, 1, false, 1e-3, 0.5).unwrap();
    assert!(cc.verts.iter().all(|p| p.y.abs() < 1e-12 || p.y.abs() > 1e-3));
}
