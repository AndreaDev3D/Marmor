//! The shared post-check for vertex-moving operations (`marmor_core::validity`): every op that
//! moves vertices refuses results that fold, collapse faces, stack vertices or pass through
//! themselves, with the same message shape; valid moves still pass unchanged.
use marmor_core::fmath::Fmath;
use marmor_core::boolean::{check_self_intersections, OverlapCheck};
use marmor_core::deform::{deform_curve, deform_lattice, deform_simple};
use marmor_core::math::Vec3;
use marmor_core::primitives::make_box;
use marmor_core::validity::check_moved;

#[test]
fn bend_across_the_thin_side_is_refused_instead_of_folding() {
    // 0.6 wide, 3 long: a 60 degree bend about x on the thin side used to fold through itself
    // and pass (deform_simple never validated); it must now be refused.
    let b = make_box(0.6, 0.6, 3.0, 1);
    let mut refused = 0;
    for axis in ['x', 'y'] {
        match deform_simple(&b, "bend", axis, 60.0, 0.4, 0, 2) {
            Ok(m) => assert_ne!(check_self_intersections(&m, 4_000_000), OverlapCheck::Overlap, "bend {axis} passed but folds"),
            Err(e) => {
                assert!(e.contains("deform(\"bend\")") && e.contains("passes through itself"), "{e}");
                refused += 1;
            }
        }
    }
    assert!(refused > 0, "a folding bend must be refused");
    // A gentle bend along the long axis still works and is unchanged.
    let ok = deform_simple(&b, "bend", 'z', 45.0, 0.0, 12, 2).expect("gentle bend");
    assert_ne!(check_self_intersections(&ok, 4_000_000), OverlapCheck::Overlap);
}

#[test]
fn lattice_that_pinches_the_part_is_refused() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    // Top corners all pulled onto one point: every top face collapses.
    let c = Vec3::new(0.0, 0.0, 0.5);
    let corners = [
        Vec3::new(-0.5, -0.5, -0.5),
        Vec3::new(0.5, -0.5, -0.5),
        Vec3::new(-0.5, 0.5, -0.5),
        Vec3::new(0.5, 0.5, -0.5),
        c,
        c,
        c,
        c,
    ];
    let e = deform_lattice(&b, &corners, 2).expect_err("collapsed lattice");
    assert!(e.starts_with("deform(\"lattice\")"), "{e}");
    assert!(e.contains("collapsed") || e.contains("on top of each other"), "{e}");
    // Pushing the top layer through the bottom one turns the box inside out locally.
    let through = [
        Vec3::new(-0.5, -0.5, -0.5),
        Vec3::new(0.5, -0.5, -0.5),
        Vec3::new(-0.5, 0.5, -0.5),
        Vec3::new(0.5, 0.5, -0.5),
        Vec3::new(-0.5, -0.5, -1.0),
        Vec3::new(0.5, -0.5, 0.5),
        Vec3::new(-0.5, 0.5, 0.5),
        Vec3::new(0.5, 0.5, 0.5),
    ];
    let e = deform_lattice(&b, &through, 2).expect_err("folded lattice");
    assert!(e.starts_with("deform(\"lattice\")"), "{e}");
}

#[test]
fn curve_deform_around_a_hairpin_is_refused() {
    // A thick bar bent around a hairpin tighter than its own width folds through itself.
    let bar = make_box(4.0, 1.0, 1.0, 1);
    let path = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.2, 0.0), Vec3::new(0.0, 0.2, 0.0)];
    let e = deform_curve(&bar, &path, 'x', 2).expect_err("hairpin");
    assert!(e.starts_with("deform(\"curve\")"), "{e}");
    // A gentle arc is fine.
    let arc: Vec<Vec3> = (0..=8).map(|i| {
        let a = i as f64 / 8.0 * std::f64::consts::FRAC_PI_2;
        Vec3::new(6.0 * a.fsin(), 6.0 * (1.0 - a.fcos()), 0.0)
    }).collect();
    deform_curve(&bar, &arc, 'x', 2).expect("gentle arc");
}

#[test]
fn the_gate_tolerates_defects_the_input_already_had() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    check_moved(&b, &b, "noop", "hint").expect("unchanged mesh passes");
    let mut flat = b.clone();
    for v in &mut flat.verts {
        v.z = 0.0;
    }
    let e = check_moved(&b, &flat, "squash", "use less").expect_err("flattened");
    assert!(e.starts_with("squash: ") && e.ends_with("use less"), "{e}");
    // The flattened box compared with itself has nothing new to blame.
    check_moved(&flat, &flat, "noop", "hint").expect("pre-existing defects are not blamed");
    let mut nan = b.clone();
    nan.verts[0].x = f64::NAN;
    assert!(check_moved(&b, &nan, "nan", "h").unwrap_err().contains("non-finite"));
}
