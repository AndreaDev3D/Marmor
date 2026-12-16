//! Dual Mesh, Scale Elements and Flip Faces (parity backlog N4).

use marmor_core::element_ops::{self as eo, ScaleMode};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::primitives::{make_box, make_sphere};
use marmor_core::surface::make_grid;

fn solid(m: &marmor_core::PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid(), "NM={} B={}", inv.non_manifold_edges, inv.boundary_edges);
}

#[test]
fn dual_of_a_cube_is_an_octahedron_and_dual_of_dual_restores_counts() {
    let cube = make_box(2.0, 2.0, 2.0, 1);
    let oct = eo::dual_mesh(&cube, 2).unwrap();
    solid(&oct);
    assert_eq!((oct.verts.len(), oct.faces.len()), (6, 8));
    assert!(oct.faces.iter().all(|f| f.verts.len() == 3));
    // Octahedron with vertices at distance 1 from the centre: volume 4/3.
    assert!((oct.signed_volume() - 4.0 / 3.0).abs() < 1e-9);
    let back = eo::dual_mesh(&oct, 3).unwrap();
    solid(&back);
    assert_eq!((back.verts.len(), back.faces.len()), (8, 6));
    assert!(back.faces.iter().all(|f| f.verts.len() == 4));
    // Face centres of the octahedron: a cube of half-size 1/3.
    assert!((back.signed_volume() - (2.0f64 / 3.0).powi(3)).abs() < 1e-9);
}

#[test]
fn dual_keeps_euler_characteristic_on_a_sphere() {
    let s = make_sphere(1.0, 16, 8, 1);
    let d = eo::dual_mesh(&s, 2).unwrap();
    solid(&d);
    assert_eq!(d.verts.len(), s.faces.len());
    assert_eq!(d.faces.len(), s.verts.len());
    let chi = |m: &marmor_core::PolyMesh| {
        let e: usize = m.faces.iter().map(|f| f.verts.len()).sum::<usize>() / 2;
        m.verts.len() as i64 - e as i64 + m.faces.len() as i64
    };
    assert_eq!(chi(&d), 2);
}

#[test]
fn dual_of_an_open_grid_uses_interior_vertices_only() {
    let g = make_grid(3.0, 3.0, 3, 3, 1).unwrap();
    let d = eo::dual_mesh(&g, 2).unwrap();
    // 3x3 cells -> 2x2 interior vertices -> 4 dual faces over 9 face centres.
    assert_eq!(d.faces.len(), 4);
    assert_eq!(d.verts.len(), 9);
    assert!(d.surface);
    let inv = MeshInvariants::compute(&d);
    assert!(inv.is_valid_surface());
}

#[test]
fn scale_elements_scales_each_group_about_its_centre() {
    let mut m = make_box(2.0, 2.0, 1.0, 1);
    let top: Vec<usize> = (0..m.faces.len()).filter(|&f| m.face_normal(f).z > 0.9).collect();
    let els: Vec<Vec<usize>> = top.iter().map(|&f| m.faces[f].verts.to_vec()).collect();
    let g = eo::scale_elements(&mut m, &els, 0.5, ScaleMode::Uniform).unwrap();
    assert_eq!(g, 1);
    eo::check_valid("t", &m).unwrap();
    // Frustum: h/3 (A1 + A2 + sqrt(A1 A2)) = 1/3 (4 + 1 + 2).
    assert!((m.signed_volume() - 7.0 / 3.0).abs() < 1e-9);
    // Along one axis only.
    let mut m = make_box(2.0, 2.0, 1.0, 1);
    let els: Vec<Vec<usize>> = top.iter().map(|&f| m.faces[f].verts.to_vec()).collect();
    eo::scale_elements(&mut m, &els, 0.5, ScaleMode::Axis(Vec3::new(1.0, 0.0, 0.0))).unwrap();
    assert!((m.signed_volume() - 3.0).abs() < 1e-9);
    let bb = m.aabb();
    assert!((bb.max.y - 1.0).abs() < 1e-12);
}

#[test]
fn scale_elements_keeps_separate_groups_apart() {
    // Two opposite faces of a box are two groups: each shrinks about its own centre.
    let mut m = make_box(2.0, 2.0, 2.0, 1);
    let sel: Vec<usize> = (0..m.faces.len()).filter(|&f| m.face_normal(f).z.abs() > 0.9).collect();
    let els: Vec<Vec<usize>> = sel.iter().map(|&f| m.faces[f].verts.to_vec()).collect();
    let g = eo::scale_elements(&mut m, &els, 0.5, ScaleMode::Uniform).unwrap();
    assert_eq!(g, 2);
    for v in &m.verts {
        assert!((v.z.abs() - 1.0).abs() < 1e-12);
        assert!((v.x.abs() - 0.5).abs() < 1e-12);
    }
}

#[test]
fn flip_faces_reverses_whole_surface_pieces_and_refuses_solids() {
    let g = make_grid(2.0, 2.0, 2, 2, 1).unwrap();
    let n0 = g.face_normal(0);
    let (f, n) = eo::flip_faces(&g, Some(&[0])).unwrap();
    assert_eq!(n, 4, "the connected piece flips as a whole");
    assert!((f.face_normal(0) + n0).len() < 1e-12);
    assert!(MeshInvariants::compute(&f).is_valid_surface());
    assert!(eo::flip_faces(&make_box(1.0, 1.0, 1.0, 1), None).is_err());
}
