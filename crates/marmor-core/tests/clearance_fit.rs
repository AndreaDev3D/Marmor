use marmor_core::fmath::Fmath;
use marmor_core::{math::Vec3, primitives::make_box, spatial::clearance, PolyMesh};

fn bar(x: f64, y: f64, z: f64, at: Vec3) -> PolyMesh {
    let mut mesh = make_box(x, y, z, 0);
    mesh.translate(at);
    mesh
}

#[test]
fn transverse_face_piercing_has_a_shared_witness() {
    let mut a = bar(1.0, 0.08, 0.10, Vec3::ZERO);
    let mut b = bar(0.08, 1.0, 0.06, Vec3::new(0.08, 0.10, 0.005));
    for rotation in [0.0, 17.0, 82.0] {
        a.rotate_deg(rotation, 7.0, 3.0);
        b.rotate_deg(rotation, 7.0, 3.0);
        for (p, q) in [(&a, &b), (&b, &a)] {
            let hit = clearance(p, q);
            assert!(hit.intersecting);
            assert_eq!(hit.min_distance, 0.0);
            assert_eq!(hit.closest_a, hit.closest_b);
        }
    }
}

#[test]
fn contact_coplanar_and_positive_gap() {
    let a = bar(1.0, 0.08, 0.10, Vec3::ZERO);
    for (z, gap) in [(0.08, 0.0), (0.081, 0.001), (0.09, 0.01)] {
        let b = bar(0.08, 1.0, 0.06, Vec3::new(0.08, 0.10, z));
        let hit = clearance(&a, &b);
        assert_eq!((hit.touching, hit.intersecting), (gap == 0.0, false), "{z}");
        assert!((hit.min_distance - gap).abs() < 1e-10);
    }
}

#[test]
fn flush_parts_touch_and_only_shared_room_is_an_overlap() {
    let base = bar(1.0, 1.0, 0.1, Vec3::ZERO);
    let of = |m: &PolyMesh, n: &PolyMesh| { let c = clearance(m, n); let d = clearance(n, m); assert_eq!((c.touching, c.intersecting), (d.touching, d.intersecting)); (c.touching, c.intersecting) };
    let (touch, overlap) = ((true, false), (false, true));
    // On top, beside, edge on edge, corner on corner, and through a hole that fits.
    for at in [(0.2, 0.1, 0.1), (1.0, 0.0, 0.0), (1.0, 0.0, 0.1), (1.0, 1.0, 0.1)] {
        assert_eq!(of(&base, &bar(1.0, 1.0, 0.1, Vec3::new(at.0, at.1, at.2))), touch, "{at:?}");
    }
    let frame = marmor_core::boolean::boolean_op(&base, &bar(0.3, 0.3, 1.0, Vec3::ZERO), marmor_core::boolean::BoolOp::Difference, None, 1).expect("a frame");
    assert_eq!(of(&frame, &bar(0.3, 0.3, 0.6, Vec3::ZERO)), touch);
    assert_eq!(of(&frame, &bar(0.3, 0.32, 0.6, Vec3::ZERO)), overlap);
    // A millimetre deep is an overlap, the same part twice as well.
    assert_eq!(of(&base, &bar(0.4, 0.4, 0.1, Vec3::new(0.0, 0.0, 0.099))), overlap);
    assert_eq!(of(&base, &base), overlap);
    assert_eq!(of(&base, &bar(0.4, 0.4, 0.05, Vec3::new(0.0, 0.0, 0.025))), overlap, "inside, flush with the top");
    // Tilted, so that no axis tells them apart.
    let (mut a, mut b) = (base, bar(0.4, 0.4, 0.2, Vec3::new(0.0, 0.0, 0.15)));
    a.rotate_deg(31.0, 17.0, 5.0);
    b.rotate_deg(31.0, 17.0, 5.0);
    assert_eq!(of(&a, &b), touch);
}

#[test]
fn a_sheet_touches_what_it_lies_on_and_overlaps_what_it_cuts() {
    let solid = bar(1.0, 1.0, 1.0, Vec3::ZERO);
    let sheet = |half: f64, z: f64| {
        let mut m = PolyMesh::new();
        let v: Vec<usize> = [(-half, -half), (half, -half), (half, half), (-half, half)].iter().map(|p| m.add_vert(Vec3::new(p.0, p.1, z))).collect();
        m.add_face(v, 0, None);
        m.surface = true;
        m
    };
    for (half, z, touching, intersecting) in [(0.3, 0.5, true, false), (0.8, 0.5, true, false), (0.8, 0.2, false, true), (0.5, 0.2, false, true), (0.3, 0.2, false, true), (0.3, 0.6, false, false)] {
        for (p, q) in [(&solid, &sheet(half, z)), (&sheet(half, z), &solid)] {
            let hit = clearance(p, q);
            assert_eq!((hit.touching, hit.intersecting), (touching, intersecting), "{half} at {z}");
        }
    }
}

#[test]
fn contained_islands_are_independent_of_order() {
    let outer = bar(0.5, 0.5, 0.5, Vec3::ZERO);
    let inner = bar(0.03, 0.08, 0.01, Vec3::new(0.1, 0.1, 0.1));
    let mut islands = bar(0.05, 0.05, 0.05, Vec3::new(1.0, 0.0, 0.0));
    assert!(!clearance(&islands, &outer).intersecting);
    islands.append_mesh(&inner);
    assert!(clearance(&islands, &outer).intersecting);
    assert!(clearance(&outer, &islands).intersecting);
}

#[test]
fn empty_mesh_has_no_contact() {
    let empty = PolyMesh::new();
    let mesh = make_box(1.0, 1.0, 1.0, 0);
    for (a, b) in [(&empty, &mesh), (&mesh, &empty)] {
        let hit = clearance(a, b);
        assert!(!hit.intersecting);
        assert!(hit.min_distance.is_infinite());
    }
}

#[test]
fn translated_boxes_agree_with_analytical_distance() {
    let a = bar(0.9, 0.07, 0.11, Vec3::ZERO);
    for x in [-0.51_f64, -0.4, 0.0, 0.07, 0.49, 0.65] {
        for y in [-0.4_f64, 0.09, 0.6] {
            for z in [-0.16_f64, -0.02, 0.01, 0.09] {
                let b = bar(0.09, 0.83, 0.05, Vec3::new(x, y, z));
                let distance = Vec3::new(
                    (x.abs() - 0.495).fmax(0.0),
                    (y.abs() - 0.45).fmax(0.0),
                    (z.abs() - 0.08).fmax(0.0),
                )
                .len();
                let result = clearance(&a, &b);
                assert_eq!(result.intersecting, distance == 0.0);
                assert!((result.min_distance - distance).abs() < 1e-8);
            }
        }
    }
}
