//! Generate modifiers, part 2: screw (G8), poke / tris_to_quads / beautify (G11), decimate
//! un-subdivide (G3), edge split (G4), skin (G9).

use marmor_core::fmath::Fmath;
use marmor_core::facetools as ft;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh_tools::{subdivide, triangulate};
use marmor_core::primitives::{make_box, make_cylinder, make_sphere};
use marmor_core::screw::{screw, ScrewOpts};
use marmor_core::skin::{skin, SkinOpts};
use marmor_core::PolyMesh;
use std::f64::consts::PI;

fn solid_ok(m: &PolyMesh) -> MeshInvariants {
    let inv = MeshInvariants::compute(m);
    assert!(!m.surface, "expected a solid");
    assert!(inv.is_valid_solid(), "{inv:?}");
    inv
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn screw_closed_profile_makes_a_torus_and_a_coil() {
    // A square ring section, centre radius 2, side 0.5: a full turn closes on itself.
    let sq: Vec<Vec3> = [(1.75, -0.25), (2.25, -0.25), (2.25, 0.25), (1.75, 0.25), (1.75, -0.25)]
        .iter()
        .map(|&(x, z)| Vec3::new(x, 0.0, z))
        .collect();
    let opts = ScrewOpts { steps: 64, ..Default::default() };
    let ring = screw(&sq, &opts, 1).unwrap();
    let inv = solid_ok(&ring);
    assert_eq!(inv.genus, 1);
    // A 64-gon annulus between radii 1.75 and 2.25, 0.5 high.
    let expected = 32.0 * (2.0 * PI / 64.0).fsin() * 0.5 * (2.25f64.powi(2) - 1.75f64.powi(2));
    assert!(close(inv.volume, expected, 1e-9), "{} vs {expected}", inv.volume);

    // Three turns rising 1.0 per turn: an open-ended coil with two caps.
    let coil = screw(&sq, &ScrewOpts { screw: 1.0, iterations: 3, steps: 48, ..Default::default() }, 1).unwrap();
    let inv = solid_ok(&coil);
    assert_eq!(inv.genus, 0);
    assert_eq!(coil.faces.iter().filter(|f| f.tags.iter().any(|t| t == "cap")).count(), 2);
    assert!(close(inv.size[2], 3.5, 1e-9), "{:?}", inv.size);

    // Too little rise per turn: the turns would overlap.
    let err = screw(&sq, &ScrewOpts { screw: 0.3, iterations: 2, ..Default::default() }, 1).unwrap_err();
    assert!(err.contains("passes through itself"), "{err}");
    // More than a full turn without rise is refused.
    assert!(screw(&sq, &ScrewOpts { angle_deg: 400.0, ..Default::default() }, 1).is_err());
}

#[test]
fn screw_open_profile_is_a_surface_unless_it_meets_the_axis() {
    // Open line away from the axis: a band (open surface).
    let line = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 1.0)];
    let band = screw(&line, &ScrewOpts { steps: 32, ..Default::default() }, 1).unwrap();
    assert!(band.surface);
    let inv = MeshInvariants::compute(&band);
    assert!(inv.is_valid_surface());
    assert_eq!(inv.boundary_loops, 2);
    // A half turn about X of a profile that starts and ends on the axis: open (a half shell).
    let arc: Vec<Vec3> = (0..=8).map(|i| {
        let a = PI * i as f64 / 8.0;
        Vec3::new(-a.fcos(), 0.0, a.fsin())
    }).collect();
    let half = screw(&arc, &ScrewOpts { axis: Vec3::X, angle_deg: 180.0, steps: 16, ..Default::default() }, 1).unwrap();
    assert!(half.surface);
    // The full turn closes into a sphere-like solid.
    let ball = screw(&arc, &ScrewOpts { axis: Vec3::X, steps: 32, ..Default::default() }, 1).unwrap();
    let inv = solid_ok(&ball);
    assert!(inv.volume > 3.8 && inv.volume < 4.0 * PI / 3.0, "{}", inv.volume);
    // Off-origin axis: the same band around a vertical axis through (5, 0, 0).
    let o = ScrewOpts { origin: Vec3::new(5.0, 0.0, 0.0), steps: 32, ..Default::default() };
    let moved = screw(&[Vec3::new(6.0, 0.0, 0.0), Vec3::new(6.0, 0.0, 1.0)], &o, 1).unwrap();
    let bb = MeshInvariants::compute(&moved);
    assert!(close(bb.bbox_min[0], 4.0, 1e-9) && close(bb.bbox_max[0], 6.0, 1e-9), "{:?}", bb.bbox_min);
}

#[test]
fn poke_adds_a_centre_vertex_per_face() {
    let cube = make_box(2.0, 2.0, 2.0, 1);
    let (out, rep) = ft::poke(&cube, &(0..6).collect::<Vec<_>>(), 0.0, 2).unwrap();
    let inv = solid_ok(&out);
    assert_eq!((inv.verts, inv.faces, rep.changed), (14, 24, 6));
    assert!(close(inv.volume, 8.0, 1e-12));
    // Offset outward: six pyramids on the cube.
    let (spiky, _) = ft::poke(&cube, &(0..6).collect::<Vec<_>>(), 1.0, 2).unwrap();
    let inv = solid_ok(&spiky);
    assert!(close(inv.volume, 8.0 + 6.0 * 4.0 / 3.0, 1e-9), "{}", inv.volume);
    assert!(close(inv.size[0], 4.0, 1e-12));
    // Inward far enough to pass through the opposite pyramid: refused.
    assert!(ft::poke(&cube, &(0..6).collect::<Vec<_>>(), -1.5, 2).is_err());
}

#[test]
fn tris_to_quads_rejoins_a_triangulated_box() {
    let cube = make_box(1.0, 2.0, 3.0, 1);
    let tris = triangulate(&cube, 4).unwrap();
    assert_eq!(tris.faces.len(), 12);
    let (out, rep) = ft::tris_to_quads(&tris, 40.0, 40.0, None).unwrap();
    let inv = solid_ok(&out);
    assert_eq!((rep.changed, inv.faces), (6, 6));
    assert!(out.faces.iter().all(|f| f.verts.len() == 4));
    assert!(close(inv.volume, 6.0, 1e-12));
    // A 0 degree shape limit allows only rectangles; the box's halves are rectangles.
    let (_, rep) = ft::tris_to_quads(&tris, 0.0, 0.0, None).unwrap();
    assert_eq!(rep.changed, 6);
    assert!(ft::tris_to_quads(&tris, 200.0, 40.0, None).is_err());
}

#[test]
fn beautify_flips_long_diagonals() {
    // A flat quad split along the diagonal 0-2, which leaves a sliver; 1-3 is the better one.
    let mut m = PolyMesh::new();
    let p = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(4.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
    for v in p {
        m.add_vert(v);
    }
    m.add_face(vec![0, 1, 2], 1, None);
    m.add_face(vec![0, 2, 3], 1, None);
    marmor_core::surface::mark_surface(&mut m);
    let (out, rep) = ft::beautify(&m, 180.0, None).unwrap();
    assert_eq!(rep.changed, 1);
    let mut diag = false;
    for f in &out.faces {
        diag |= f.verts.contains(&1) && f.verts.contains(&3);
    }
    assert!(diag, "flipped to 1-3");
    assert!(MeshInvariants::compute(&out).is_valid_surface());
    // On a closed triangulated sphere, every flip keeps a valid solid.
    let ball = triangulate(&make_sphere(1.0, 16, 8, 1), 4).unwrap();
    let (out, _) = ft::beautify(&ball, 30.0, None).unwrap();
    solid_ok(&out);
}

#[test]
fn edge_split_cuts_along_sharp_edges_only() {
    let cube = make_box(1.0, 1.0, 1.0, 1);
    let (out, rep) = ft::edge_split(&cube, Some(30.0), &[]).unwrap();
    assert_eq!(rep.changed, 12);
    assert!(out.surface);
    let inv = MeshInvariants::compute(&out);
    assert!(inv.is_valid_surface());
    assert_eq!((inv.verts, inv.components, inv.boundary_loops), (24, 6, 6));
    // A cylinder splits at the rims only: side, top and bottom come apart.
    let cyl = make_cylinder(1.0, 2.0, 24, 1);
    let (out, rep) = ft::edge_split(&cyl, Some(30.0), &[]).unwrap();
    assert_eq!(rep.changed, 48);
    assert_eq!(MeshInvariants::compute(&out).components, 3);
    // Nothing sharper than 100 degrees: unchanged solid.
    let (same, rep) = ft::edge_split(&cube, Some(100.0), &[]).unwrap();
    assert_eq!(rep.changed, 0);
    assert!(!same.surface);
}

#[test]
fn unsubdivide_undoes_subdivide() {
    let cube = make_box(2.0, 2.0, 2.0, 1);
    let sub2 = subdivide(&cube, 2, 100_000, 1).unwrap();
    assert_eq!(sub2.faces.len(), 96);
    let (one, rep) = ft::unsubdivide(&sub2, 1).unwrap();
    assert_eq!((rep.changed, one.faces.len(), one.verts.len()), (1, 24, 26));
    let (back, rep) = ft::unsubdivide(&sub2, 4).unwrap();
    assert_eq!(rep.changed, 2, "stops when the pattern runs out");
    let inv = solid_ok(&back);
    assert_eq!((inv.faces, inv.verts), (6, 8));
    assert!(close(inv.volume, 8.0, 1e-12));
    // A plain box has no subdivision pattern.
    assert!(ft::unsubdivide(&cube, 1).is_err());
}

#[test]
fn skin_wraps_a_branching_graph_in_one_solid() {
    // A Y: trunk up the z axis, two branches.
    let o = SkinOpts {
        points: vec![Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.6, 0.0, 1.6), Vec3::new(-0.6, 0.0, 1.6)],
        edges: vec![(0, 1), (1, 2), (1, 3)],
        radii: vec![0.25, 0.2, 0.12, 0.12],
        voxel: None,
    };
    let (m, rep) = skin(&o, 1).unwrap();
    let inv = solid_ok(&m);
    assert_eq!((inv.components, inv.genus, rep.shells), (1, 0, 1));
    // Bounding box: the round ends reach one radius beyond the end points.
    assert!(close(inv.bbox_min[2], -0.25, 0.03), "{:?}", inv.bbox_min);
    assert!(close(inv.bbox_max[2], 1.72, 0.03), "{:?}", inv.bbox_max);
    assert!(close(inv.bbox_max[0], 0.72, 0.03), "{:?}", inv.bbox_max);
    // A closed loop of edges gives a ring (genus 1).
    let sq = SkinOpts {
        points: vec![Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
        edges: vec![(0, 1), (1, 2), (2, 3), (3, 0)],
        radii: vec![0.1; 4],
        voxel: None,
    };
    let (ring, _) = skin(&sq, 1).unwrap();
    assert_eq!(solid_ok(&ring).genus, 1);
    // Bad input is refused.
    let bad = SkinOpts { edges: vec![(0, 9)], ..sq.clone() };
    assert!(skin(&bad, 1).unwrap_err().contains("does not exist"));
    let bad = SkinOpts { radii: vec![0.1, 0.0, 0.1, 0.1], ..sq };
    assert!(skin(&bad, 1).is_err());
}

#[test]
fn remesh_blocks_smooth_and_sharp() {
    use marmor_core::remesh_modes::{cell_size, remesh_mode, RemeshMode};
    let cube = make_box(2.0, 1.5, 1.0, 1);
    let h = cell_size(&cube, 4, 0.9).unwrap();
    assert!(close(h, 2.0 / (0.9 * 16.0), 1e-12));
    // Blocks: axis-aligned voxel faces on a lattice, every vertex a lattice point.
    let blocks = remesh_mode(&cube, RemeshMode::Blocks, h, 1).unwrap();
    let inv = solid_ok(&blocks);
    assert_eq!(inv.genus, 0);
    for fi in 0..blocks.faces.len() {
        let n = blocks.face_normal(fi);
        assert!(close(n.x.abs() + n.y.abs() + n.z.abs(), 1.0, 1e-12), "axis-aligned faces");
    }
    // Sharp keeps the box corners; smooth rounds them (less volume).
    let sharp = remesh_mode(&cube, RemeshMode::Sharp, h / 2.0, 1).unwrap();
    let si = solid_ok(&sharp);
    assert!(close(si.volume, 3.0, 0.01), "{}", si.volume);
    assert!(close(si.size[0], 2.0, 1e-6) && close(si.size[2], 1.0, 1e-6), "{:?}", si.size);
    let smooth = remesh_mode(&cube, RemeshMode::Smooth, h / 2.0, 1).unwrap();
    let mi = solid_ok(&smooth);
    assert!(mi.volume < si.volume - 0.005, "{} vs {}", mi.volume, si.volume);
    // A ring keeps its hole.
    let ring = marmor_core::primitives::make_torus(1.0, 0.3, 48, 16, 1);
    let r = remesh_mode(&ring, RemeshMode::Sharp, 0.08, 1).unwrap();
    assert_eq!(solid_ok(&r).genus, 1);
    assert!(cell_size(&cube, 9, 0.9).is_err());
    assert!(cell_size(&cube, 4, 1.5).is_err());
}
