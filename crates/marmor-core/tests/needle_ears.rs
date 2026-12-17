//! The modelling triangulation (earcut order) does not clip needles while another ear exists: a
//! needle is thinner than the weld tolerance, so the boolean's weld deletes it and the repair of
//! the hole it leaves can fold a neighbour over (old_latch: a bent hull wall sent every later cut
//! through the slow exact kernel).
use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::triangulate::{newell, triangulate_stable};

/// Checks that `tris` tile `pts` (n - 2 triangles, none turned against the face, areas adding up
/// to the face's) and returns the thinnest triangle's height over the face's size.
fn thinnest(pts: &[Vec3], tris: &[[usize; 3]]) -> f64 {
    assert_eq!(tris.len(), pts.len() - 2, "a polygon of {} corners needs {} triangles", pts.len(), pts.len() - 2);
    let n = newell(pts);
    let size = pts.iter().fold((pts[0], pts[0]), |(lo, hi), &p| (lo.min(p), hi.max(p)));
    let size = (size.1 - size.0).len();
    let mut area = Vec3::ZERO;
    let mut thinnest = f64::MAX;
    for t in tris {
        let (a, b, c) = (pts[t[0]], pts[t[1]], pts[t[2]]);
        let cr = (b - a).cross(c - a);
        assert!(cr.dot(n) > 0.0, "triangle {t:?} is turned against the face");
        area += cr;
        let long = (b - a).len().fmax((c - b).len()).fmax((a - c).len());
        thinnest = thinnest.fmin(cr.len() / long / size);
    }
    assert!((area - n).len() <= 1e-9 * n.len(), "triangles do not add up to the face");
    thinnest
}

/// A hull wall from old_latch: a band bent by 1e-7 whose lower edge is a run of five nearly
/// collinear corners (turning by about 1e-7 rad, some inwards).
#[test]
fn bent_wall_with_a_nearly_straight_run_gets_no_needles() {
    let pts: Vec<Vec3> = [
        (65.421619293986, -11.182942641750, 227.942597778949),
        (65.421619293986, -11.182942641750, 228.943622920284),
        (65.574809150711, -10.019350672865, 228.960000000000),
        (65.610167341914, -9.750779055663, 228.962170202426),
        (66.000000000000, -6.789706201609, 228.986105069628),
        (66.013580929310, -6.686548733208, 228.986938885818),
        (66.014575697741, -6.678992712151, 228.987000000000),
        (66.154938557108, -5.612829832949, 228.988915804226),
        (66.154938557108, -5.612829832949, 227.988873245717),
        (66.018262108876, -6.650990868946, 227.987000000000),
        (66.017020968244, -6.660418269095, 227.986923405643),
        (66.000000000000, -6.789705372719, 227.985874009301),
        (65.615103306088, -9.713286244563, 227.962142723863),
        (65.580339168556, -9.977346112026, 227.960000000000),
    ]
    .iter()
    .map(|&(x, y, z)| Vec3::new(x, y, z))
    .collect();
    let tris = triangulate_stable(&pts);
    let t = thinnest(&pts, &tris);
    // Before: three needles 1.7e-8 to 6.5e-7 mm high (down to 3e-9 of the face's size).
    assert!(t > 1e-6, "thinnest triangle {t:.2e} of the face's size");
}

/// A 10 x 1 face whose lower edge is a zigzag run of 21 corners off the line by 1e-9.
#[test]
fn zigzag_run_is_fanned_from_the_far_side() {
    let mut pts = vec![Vec3::new(10.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
    for k in 0..=20 {
        let dy = if k == 0 || k == 20 { 0.0 } else if k % 2 == 0 { 1e-9 } else { -1e-9 };
        pts.push(Vec3::new(k as f64 * 0.5, dy, 0.0));
    }
    let tris = triangulate_stable(&pts);
    let t = thinnest(&pts, &tris);
    assert!(t > 1e-3, "thinnest triangle {t:.2e} of the face's size");
}

/// When every ear is a needle (a sliver face), the needles still tile the face, none inverted.
#[test]
fn a_face_of_needles_still_tiles_without_folds() {
    let pts: Vec<Vec3> = [(0.0, 0.0), (1.0, 2e-9), (2.0, 3e-9), (3.0, 2e-9), (4.0, 0.0), (2.0, 8e-9)]
        .iter()
        .map(|&(x, y)| Vec3::new(x, y, 0.0))
        .collect();
    let tris = triangulate_stable(&pts);
    thinnest(&pts, &tris);
}
