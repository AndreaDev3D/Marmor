//! Imprinting (adding edges without changing the shape) must not change how a smooth part shades:
//! the exported corner normal at every vertex of the imprinted part matches the plain part's
//! shading normal at that position (its corner normals interpolated over the face triangle there).

use marmor_core::fmath::Fmath;
use marmor_core::bvh::TriBvh;
use marmor_core::knife::{imprint_outlines, ImprintOptions};
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_loft, make_sphere};
use std::f64::consts::PI;

/// The plain part's interpolated shading normal at `p` (a point on its surface).
fn plain_normal(plain: &PolyMesh, bvh: &TriBvh, cn: &[Vec<Vec3>], p: Vec3) -> Vec3 {
    let hit = bvh.closest_point(p).expect("closest point");
    let fi = hit.face_idx;
    let f = &plain.faces[fi];
    let mut best: Option<(f64, Vec3)> = None;
    for [a, b, c] in plain.triangulate_face_corners(fi) {
        let (pa, pb, pc) = (plain.verts[f.verts[a]], plain.verts[f.verts[b]], plain.verts[f.verts[c]]);
        let n = (pb - pa).cross(pc - pa);
        let area = n.len_sq();
        if area <= 0.0 {
            continue;
        }
        let q = hit.point;
        let wa = (pb - q).cross(pc - q).dot(n) / area;
        let wb = (pc - q).cross(pa - q).dot(n) / area;
        let wc = 1.0 - wa - wb;
        let worst = wa.fmin(wb).fmin(wc);
        let v = cn[fi][a] * wa + cn[fi][b] * wb + cn[fi][c] * wc;
        if best.is_none_or(|b| worst > b.0) {
            best = Some((worst, v.normalized()));
        }
    }
    best.expect("a triangle").1
}

/// Largest angle (degrees) between the imprinted part's corner normals and the plain shading.
fn worst_turn(plain: &PolyMesh, cut: &PolyMesh) -> (f64, Vec3) {
    let bvh = TriBvh::build(plain);
    let pcn = plain.compute_corner_normals();
    let ccn = cut.compute_corner_normals();
    let mut worst = (0.0, Vec3::ZERO);
    for (fi, f) in cut.faces.iter().enumerate() {
        for (ci, &v) in f.verts.iter().enumerate() {
            // Probe a hair inside the face, so points on a sharp edge read the right side.
            let p = cut.verts[v];
            let want = plain_normal(plain, &bvh, &pcn, p + (cut.face_centroid(fi) - p) * 1e-6);
            let t = ccn[fi][ci].dot(want).clamp(-1.0, 1.0).facos().to_degrees();
            if t > worst.0 {
                worst = (t, p);
            }
        }
    }
    worst
}

fn imprint(m: &PolyMesh, outline: Vec<(f64, f64)>, dir: Vec3) -> PolyMesh {
    let opts = ImprintOptions { dir, tag: "panel".into(), through: false };
    imprint_outlines(m, &[outline], &opts, 2).expect("imprint").0
}

fn circle(n: usize, r: f64, cx: f64, cy: f64) -> Vec<(f64, f64)> {
    (0..n).map(|i| {
        let a = 2.0 * PI * i as f64 / n as f64;
        (r * a.fcos() + cx, r * a.fsin() + cy)
    })
    .collect()
}

#[test]
fn imprinted_sphere_shades_like_the_plain_sphere() {
    let plain = make_sphere(1.0, 48, 24, 1);
    let down = Vec3::new(0.0, 0.0, -1.0);
    for outline in [circle(24, 0.3, 0.05, 0.02), vec![(-0.3, -0.3), (0.3, -0.3), (0.3, 0.3), (-0.3, 0.3)], vec![(-0.31, -0.3), (0.3, -0.29), (0.3, 0.31), (-0.3, 0.3)]] {
        let cut = imprint(&plain, outline, down);
        assert!(cut.faces.len() > plain.faces.len());
        let (t, at) = worst_turn(&plain, &cut);
        assert!(t <= 0.1, "corner normal off by {t:.2} deg at {at:?}");
    }
}

#[test]
fn imprinted_hull_shades_like_the_plain_hull() {
    let mut secs = Vec::new();
    for i in 0..=16 {
        let z = -2.0 + 0.25 * i as f64;
        let (rx, ry) = (0.8 + 0.3 * (z * 0.7).fcos(), 0.6 + 0.2 * (z * 0.7).fcos());
        secs.push((z, (0..48).map(|k| { let a = 2.0 * PI * k as f64 / 48.0; (rx * a.fcos(), ry * a.fsin()) }).collect::<Vec<_>>()));
    }
    let plain = make_loft(&secs, 48, 1).expect("loft");
    let cut = imprint(&plain, circle(32, 0.35, 0.0, 0.1).into_iter().map(|(y, z)| (y, 2.0 * (z - 0.1) + 0.1)).collect(), Vec3::new(1.0, 0.0, 0.0));
    assert!(cut.faces.len() > plain.faces.len());
    let (t, at) = worst_turn(&plain, &cut);
    assert!(t <= 0.1, "corner normal off by {t:.2} deg at {at:?}");
}
