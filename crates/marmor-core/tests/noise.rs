//! Deterministic random numbers and procedural noise (parity backlog F5).

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::noise::{self as nz, Texture, VoronoiFeature};

#[test]
fn random_is_deterministic_and_uniform() {
    assert_eq!(nz::random(1.0).to_bits(), nz::random(1.0).to_bits());
    assert_eq!(nz::random(0.0).to_bits(), nz::random(-0.0).to_bits());
    assert_ne!(nz::random(1.0), nz::random(2.0));
    assert_ne!(nz::random(0.5), nz::random(1.5));
    let n = 20_000;
    let mut sum = 0.0;
    let mut buckets = [0usize; 10];
    for i in 0..n {
        let r = nz::random(i as f64);
        assert!((0.0..1.0).contains(&r), "random({i}) = {r}");
        sum += r;
        buckets[(r * 10.0) as usize] += 1;
    }
    let mean = sum / n as f64;
    assert!((mean - 0.5).abs() < 0.01, "mean {mean}");
    for (k, &b) in buckets.iter().enumerate() {
        assert!((1700..2300).contains(&b), "bucket {k} has {b} of {n}");
    }
}

/// Golden values: these exact bits must come out on every platform (native and WASM).
#[test]
fn golden_values_are_bit_exact() {
    let got = [
        nz::random(0.0),
        nz::random(42.0),
        nz::random(0.25),
        nz::perlin3(Vec3::new(0.3, 1.7, -2.2), 0),
        nz::fbm(Vec3::new(0.3, 1.7, -2.2), 4, 0.5, 7),
        nz::voronoi(Vec3::new(0.3, 1.7, -2.2), VoronoiFeature::F1, 3),
        nz::voronoi(Vec3::new(0.3, 1.7, -2.2), VoronoiFeature::Cell, 3),
        Texture::parse("marble").unwrap().sample(Vec3::new(0.3, 1.7, -2.2), 1),
        nz::det_sin(1.0),
    ];
    let bits: Vec<u64> = got.iter().map(|v| v.to_bits()).collect();
    let want: [u64; 9] = GOLDEN;
    assert_eq!(bits, want, "values {got:?}");
}

const GOLDEN: [u64; 9] = [
    4595779140607057156,
    4606138813507575312,
    4589244641317336664,
    13798849152347078912,
    4603049819899358743,
    4601970059497140324,
    4603238428681304389,
    4582511343512279664,
    4605754516372524245,
];

#[test]
fn perlin_is_zero_on_lattice_and_continuous() {
    for (i, j, k) in [(0, 0, 0), (1, -2, 3), (-5, 7, 11)] {
        let v = nz::perlin3(Vec3::new(i as f64, j as f64, k as f64), 9);
        assert_eq!(v, 0.0);
    }
    let mut max_abs: f64 = 0.0;
    let mut nonzero = 0;
    for s in 0..2000 {
        let p = Vec3::new(nz::random(s as f64) * 10.0 - 5.0, nz::random(s as f64 + 0.5) * 10.0 - 5.0, nz::random(-(s as f64) - 1.0) * 10.0);
        let a = nz::perlin3(p, 1);
        let b = nz::perlin3(p + Vec3::new(1e-6, 1e-6, 1e-6), 1);
        assert!((a - b).abs() < 1e-4, "jump at {p:?}: {a} vs {b}");
        max_abs = max_abs.fmax(a.abs());
        if a.abs() > 0.05 {
            nonzero += 1;
        }
    }
    assert!(max_abs <= 1.1 && max_abs > 0.3, "range {max_abs}");
    assert!(nonzero > 1000, "noise is mostly flat ({nonzero} of 2000 samples above 0.05)");
    // Different seeds give different fields.
    let p = Vec3::new(0.37, 0.61, 0.13);
    assert_ne!(nz::perlin3(p, 1), nz::perlin3(p, 2));
}

#[test]
fn fbm_stays_in_unit_range_around_half() {
    let mut sum = 0.0;
    let n = 3000;
    for s in 0..n {
        let p = Vec3::new(s as f64 * 0.173, s as f64 * 0.311, s as f64 * 0.071);
        let v = nz::fbm(p, 5, 0.5, 4);
        assert!((0.0..=1.0).contains(&v));
        sum += v;
    }
    let mean = sum / n as f64;
    assert!((mean - 0.5).abs() < 0.05, "mean {mean}");
    // More octaves add detail: the 1-octave and 6-octave fields differ.
    let p = Vec3::new(1.37, 2.11, 0.4);
    assert_ne!(nz::fbm(p, 1, 0.5, 0), nz::fbm(p, 6, 0.5, 0));
}

#[test]
fn voronoi_features_are_consistent() {
    for s in 0..500 {
        let p = Vec3::new(nz::random(s as f64) * 8.0, nz::random(s as f64 + 0.25) * 8.0, nz::random(s as f64 + 0.75) * 8.0);
        let f1 = nz::voronoi(p, VoronoiFeature::F1, 0);
        let f2 = nz::voronoi(p, VoronoiFeature::F2, 0);
        let e = nz::voronoi(p, VoronoiFeature::Edge, 0);
        let c = nz::voronoi(p, VoronoiFeature::Cell, 0);
        assert!(f1 >= 0.0 && f1 <= 3f64.sqrt(), "f1 {f1}");
        assert!(f2 >= f1, "f2 {f2} < f1 {f1}");
        assert!((e - (f2 - f1)).abs() < 1e-12);
        assert!((0.0..1.0).contains(&c));
    }
    // F1 is continuous; the cell value is flat inside a cell.
    let p = Vec3::new(2.3, 4.1, 0.7);
    let d = Vec3::new(1e-7, 0.0, 0.0);
    assert!((nz::voronoi(p, VoronoiFeature::F1, 0) - nz::voronoi(p + d, VoronoiFeature::F1, 0)).abs() < 1e-6);
    assert_eq!(nz::voronoi(p, VoronoiFeature::Cell, 0), nz::voronoi(p + d, VoronoiFeature::Cell, 0));
}

#[test]
fn det_sin_matches_std_sin() {
    for i in -2000..2000 {
        let x = i as f64 * 0.0137;
        assert!((nz::det_sin(x) - x.fsin()).abs() < 1e-9, "x={x}");
    }
    assert!((nz::det_sin(1000.0) - 1000f64.fsin()).abs() < 1e-9);
}

#[test]
fn textures_parse_and_sample_in_unit_range() {
    for name in ["noise", "clouds", "voronoi", "random", "marble", "wood", "blend"] {
        let t = Texture::parse(name).unwrap();
        for s in 0..200 {
            let p = Vec3::new(s as f64 * 0.37 - 30.0, s as f64 * 0.11, -(s as f64) * 0.23);
            let v = t.sample(p, 5);
            assert!((0.0..=1.0).contains(&v), "{name} at {p:?} = {v}");
        }
    }
    assert!(Texture::parse("plasma").unwrap_err().contains("unknown texture"));
    assert_eq!(VoronoiFeature::parse("edge").unwrap(), VoronoiFeature::Edge);
}
