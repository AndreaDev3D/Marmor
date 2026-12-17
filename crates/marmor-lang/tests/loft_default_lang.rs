//! `loft` keeps each section's own points when every section has the same count (an octagonal
//! pocket keeps its corners); `segs=` resamples as before. And a linear array refuses a step that
//! is not finite instead of filling the copies with NaN.

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn part(src: &str) -> PolyMesh {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, &format!("p = {src}")).unwrap_or_else(|e| panic!("{src}: {e}"));
    assert!(obs.ok, "{src}: {}", obs.text);
    s.get_part("p").unwrap_or_else(|e| panic!("{e}")).as_ref().clone()
}

const OCT: &str = "[(cos(2*pi*k/8 + pi/8), sin(2*pi*k/8 + pi/8)) for k in range(8)]";

#[test]
fn octagon_loft_keeps_its_corners() {
    let m = part(&format!("loft([(0, {OCT}), (1, {OCT})])"));
    assert_eq!(m.verts.len(), 16, "an octagonal prism has 16 vertices");
    for k in 0..8 {
        let a = std::f64::consts::TAU * k as f64 / 8.0 + std::f64::consts::PI / 8.0;
        for z in [0.0, 1.0] {
            let c = Vec3::new(a.fcos(), a.fsin(), z);
            assert!(m.verts.iter().any(|v| (*v - c).len() < 1e-9), "corner {k} at z={z} missing");
        }
    }
    // The old result: every section resampled to 24 points.
    assert_eq!(part(&format!("loft([(0, {OCT}), (1, {OCT})], segs=24)")).verts.len(), 48);
    assert_eq!(part(&format!("loft([(0, {OCT}), (1, {OCT})], exact=false)")).verts.len(), 48);
}

#[test]
fn different_counts_still_resample() {
    let m = part("loft([(0, [(-1,-1),(1,-1),(1,1),(-1,1)]), (1, [(cos(2*pi*k/6), sin(2*pi*k/6)) for k in range(6)])])");
    assert_eq!(m.verts.len(), 48);
}

#[test]
fn array_refuses_a_non_finite_step() {
    let m = part("box(1, 1, 1)");
    for step in [Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(0.0, f64::INFINITY, 0.0)] {
        let e = marmor_core::ops::array_linear(&m, 2, step, false, 1).err().unwrap_or_default();
        assert!(e.contains("finite"), "{e}");
    }
}
