//! `loft(..., exact=true)` in Marmor-Pipe.

use marmor_core::scene::Scene;
use marmor_lang::pipeline::eval_pipe;

#[test]
fn exact_loft_keeps_section_vertices() {
    let mut s = Scene::new();
    eval_pipe(
        &mut s,
        r#"
sharp = loft([(0, [(-1,-1),(1,-1),(1,1),(-1,1)]), (1, [(-0.5,-0.5),(0.5,-0.5),(0.5,0.5),(-0.5,0.5)])], exact=true)
plain = loft([(0, [(-1,-1),(1,-1),(1,1),(-1,1)]), (1, [(-0.5,-0.5),(0.5,-0.5),(0.5,0.5),(-0.5,0.5)])])
soft = loft([(0, [(-1,-1),(1,-1),(1,1),(-1,1)]), (1, [(-0.5,-0.5),(0.5,-0.5),(0.5,0.5),(-0.5,0.5)])], exact=false)
"#,
    )
    .unwrap();
    let sharp = s.get_part("sharp").expect("sharp");
    assert_eq!(sharp.verts.len(), 8);
    assert!((sharp.signed_volume() - 7.0 / 3.0).abs() < 1e-9);
    // Same point count in every section: the default keeps the points, as `exact=true`.
    let plain = s.get_part("plain").expect("plain");
    assert_eq!(plain.verts.len(), 8);
    assert!((plain.signed_volume() - 7.0 / 3.0).abs() < 1e-9);
    // `exact=false` resamples each section (the old default).
    assert!(s.get_part("soft").expect("soft").verts.len() > 8);
}

#[test]
fn exact_loft_errors_are_reported() {
    let mut s = Scene::new();
    let err = eval_pipe(&mut s, "a = loft([(0, [(0,0),(1,0),(0,1)]), (1, [(0,0),(1,0),(1,1),(0,1)])], exact=true)")
        .unwrap_err();
    assert!(err.contains("same number of points"), "{err}");
    let err = eval_pipe(&mut s, "b = loft([(0, [(0,0),(1,0),(0,1)]), (1, [(0,0),(1,0),(0,1)])], t=0.1, exact=true)")
        .unwrap_err();
    assert!(err.contains("exact=true"), "{err}");
}
