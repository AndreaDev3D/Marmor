//! Shape keys: Relative To and absolute keys (Blender's use_relative off), checked against
//! numbers measured in Blender 5.1 (cube, key A = z + 1, key B = z + 3).

use marmor_core::math::Vec3;
use marmor_core::primitives::make_box;
use marmor_core::shape_keys as sk;

fn cube() -> marmor_core::mesh::PolyMesh {
    let mut m = make_box(2.0, 2.0, 2.0, 1);
    let n = m.verts.len();
    sk::set_shape_key(&mut m, "A", &vec![Vec3::new(0.0, 0.0, 1.0); n]).expect("key A");
    sk::set_shape_key(&mut m, "B", &vec![Vec3::new(0.0, 0.0, 3.0); n]).expect("key B");
    m
}

fn dz(a: &marmor_core::mesh::PolyMesh, b: &marmor_core::mesh::PolyMesh) -> f64 {
    b.verts[0].z - a.verts[0].z
}

#[test]
fn absolute_keys_interpolate_between_frames_like_blender() {
    let m = cube();
    assert_eq!(sk::frames(&m).iter().map(|f| f.1).collect::<Vec<_>>(), vec![0.0, 10.0, 20.0]);
    // Blender 5.1: eval_time 0, 5, 10, 15, 20, 25, 30 -> 0, 0.5, 1, 2, 3, 3, 3.
    for (t, want) in [(0.0, 0.0), (5.0, 0.5), (10.0, 1.0), (15.0, 2.0), (20.0, 3.0), (25.0, 3.0), (-4.0, 0.0)] {
        let out = sk::mix_absolute(&m, t).unwrap();
        assert!((dz(&m, &out) - want).abs() < 1e-6, "t {t}: {}", dz(&m, &out));
    }
    // Own frames reorder the keys: B at 5 comes before A at 10.
    let mut m2 = m;
    sk::set_meta(&mut m2, "B", None, Some(5.0)).unwrap();
    let out = sk::mix_absolute(&m2, 7.5).unwrap();
    assert!((dz(&m2, &out) - 2.0).abs() < 1e-6, "{}", dz(&m2, &out));
}

#[test]
fn relative_to_another_key_mixes_the_difference() {
    let mut m = cube();
    sk::set_meta(&mut m, "B", Some(Some("A".into())), None).unwrap();
    // Blender 5.1: B relative to A at 0.5 -> 1.0; with A = 1 as well -> 2.0.
    let out = sk::mix(&m, &[("B".into(), 0.5)]).unwrap();
    assert!((dz(&m, &out) - 1.0).abs() < 1e-6);
    let out = sk::mix(&m, &[("A".into(), 1.0), ("B".into(), 0.5)]).unwrap();
    assert!((dz(&m, &out) - 2.0).abs() < 1e-6);
    // Back to the basis.
    sk::set_meta(&mut m, "B", Some(None), None).unwrap();
    let out = sk::mix(&m, &[("B".into(), 0.5)]).unwrap();
    assert!((dz(&m, &out) - 1.5).abs() < 1e-6);
    // Cycles and missing keys are refused.
    sk::set_meta(&mut m, "B", Some(Some("A".into())), None).unwrap();
    assert!(sk::set_meta(&mut m, "A", Some(Some("B".into())), None).unwrap_err().contains("cycle"));
    assert!(sk::set_meta(&mut m, "A", Some(Some("C".into())), None).is_err());
    assert!(sk::set_meta(&mut m, "A", Some(Some("A".into())), None).unwrap_err().contains("cycle"));
}
