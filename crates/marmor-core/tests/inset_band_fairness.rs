//! The rim of a raised or sunk inset on an imprinted curved panel must be a fair band: faces
//! spanning the border and the inner curve, each facing like the ideal ruled band at its centre,
//! no thin slivers, and a gentle turn between neighbouring faces along the band.

use marmor_core::fmath::Fmath;
use marmor_core::bevel::inset_region;
use marmor_core::invariants::MeshInvariants;
use marmor_core::knife::{imprint_outlines, ImprintOptions};
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_loft, make_sphere};
use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;

struct Fairness {
    /// Largest angle (deg) between a rim face's normal and the ideal band normal at its centre.
    normal_dev: f64,
    /// Largest longest-edge^2 / (2 area) of a rim face (1.15 for an equilateral triangle).
    aspect: f64,
    /// Largest angle (deg) between neighbouring rim faces.
    dihedral: f64,
    /// Rim faces that do not touch both the border and the inner curve.
    not_spanning: usize,
}

fn closest_on(segs: &[(Vec3, Vec3)], p: Vec3) -> (Vec3, Vec3) {
    let mut best = (f64::INFINITY, Vec3::ZERO, Vec3::ZERO);
    for &(a, b) in segs {
        let e = b - a;
        let t = ((p - a).dot(e) / e.len_sq()).clamp(0.0, 1.0);
        let q = a + e * t;
        let d = (p - q).len();
        if d < best.0 {
            best = (d, q, e.normalized());
        }
    }
    (best.1, best.2)
}

fn fairness(out: &PolyMesh, surface_normal: &dyn Fn(Vec3) -> Vec3) -> Fairness {
    let rim: HashSet<usize> = (0..out.faces.len()).filter(|&f| out.faces[f].has_tag("rim")).collect();
    let mut owner: HashMap<(usize, usize), usize> = HashMap::new();
    for (fi, f) in out.faces.iter().enumerate() {
        let k = f.verts.len();
        for i in 0..k {
            owner.insert((f.verts[i], f.verts[(i + 1) % k]), fi);
        }
    }
    let (mut border, mut curve) = (Vec::new(), Vec::new());
    let (mut on_border, mut on_curve) = (HashSet::new(), HashSet::new());
    let mut dihedral: f64 = 0.0;
    let mut pairs = Vec::new();
    for &fi in &rim {
        let f = &out.faces[fi];
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            let g = owner[&(b, a)];
            if rim.contains(&g) {
                pairs.push((fi, g));
            } else if out.faces[g].has_tag("inner") {
                curve.push((out.verts[a], out.verts[b]));
                on_curve.extend([a, b]);
            } else {
                border.push((out.verts[a], out.verts[b]));
                on_border.extend([a, b]);
            }
        }
    }
    let (mut normal_dev, mut aspect, mut not_spanning): (f64, f64, usize) = (0.0, 0.0, 0);
    // The ideal band at a face runs along the face's own edge on the border or the curve (a
    // polygonal outline turns at its vertices) and across from the border to the curve.
    let along = |fi: usize| -> Option<Vec3> {
        let f = &out.faces[fi];
        let k = f.verts.len();
        (0..k).find_map(|i| {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            let both = |s: &HashSet<usize>| s.contains(&a) && s.contains(&b);
            (both(&on_border) || both(&on_curve)).then(|| (out.verts[b] - out.verts[a]).normalized())
        })
    };
    let ideal_at = |fi: usize| {
        let g = out.face_centroid(fi);
        let (b, t) = closest_on(&border, g);
        let t = along(fi).unwrap_or(t);
        let (c, _) = closest_on(&curve, g);
        let mut ideal = t.cross(c - b).normalized();
        if ideal.dot(surface_normal(b)) < 0.0 {
            ideal = ideal * -1.0;
        }
        ideal
    };
    // Turn between neighbours, beyond the turn of the ideal band there (corners of a square
    // panel are creases of the ideal band too).
    let ang = |a: Vec3, b: Vec3| a.normalized().dot(b.normalized()).clamp(-1.0, 1.0).facos().to_degrees();
    for &(f, g) in &pairs {
        let excess = ang(out.face_normal(f), out.face_normal(g)) - ang(ideal_at(f), ideal_at(g));
        dihedral = dihedral.fmax(excess);
    }
    for &fi in &rim {
        let f = &out.faces[fi];
        if !f.verts.iter().any(|v| on_border.contains(v)) || !f.verts.iter().any(|v| on_curve.contains(v)) {
            not_spanning += 1;
        }
        let ideal = ideal_at(fi);
        let n = out.face_normal(fi).normalized();
        let dev = n.dot(ideal).clamp(-1.0, 1.0).facos().to_degrees();
        normal_dev = normal_dev.fmax(dev);
        let k = f.verts.len();
        let longest = (0..k).map(|i| (out.verts[f.verts[(i + 1) % k]] - out.verts[f.verts[i]]).len()).fold(0.0, f64::fmax);
        let asp = longest * longest / (2.0 * out.face_area(fi));
        aspect = aspect.fmax(asp);
    }
    Fairness { normal_dev, aspect, dihedral, not_spanning }
}

fn panel(m: &PolyMesh, outline: Vec<(f64, f64)>, dir: Vec3) -> (PolyMesh, Vec<usize>) {
    let opts = ImprintOptions { dir, tag: "panel".into(), through: false };
    let (p, _) = imprint_outlines(m, &[outline], &opts, 2).expect("imprint");
    let sel = (0..p.faces.len()).filter(|&f| p.faces[f].has_tag("panel")).collect();
    (p, sel)
}

fn check(name: &str, p: &PolyMesh, sel: &[usize], amt: f64, depth: f64, surface_normal: &dyn Fn(Vec3) -> Vec3) {
    let out = inset_region(p, sel, amt, depth, false, 3).unwrap_or_else(|e| panic!("{name}: {e}"));
    let inv = MeshInvariants::compute(&out);
    assert!(inv.is_valid_solid(), "{name}: {inv:?}");
    let f = fairness(&out, surface_normal);
    eprintln!("{name}: normal {:.2} deg, aspect {:.1}, dihedral {:.2} deg, not spanning {}", f.normal_dev, f.aspect, f.dihedral, f.not_spanning);
    assert_eq!(f.not_spanning, 0, "{name}: rim faces that do not span the band");
    assert!(f.normal_dev <= 4.0, "{name}: rim face normal off the band by {:.2} deg", f.normal_dev);
    assert!(f.aspect <= 16.0, "{name}: rim sliver (aspect {:.1})", f.aspect);
    assert!(f.dihedral <= 3.0, "{name}: rim faces turn {:.2} deg", f.dihedral);
}

fn circle(n: usize, r: f64, cx: f64, cy: f64) -> Vec<(f64, f64)> {
    (0..n).map(|i| { let a = 2.0 * PI * i as f64 / n as f64; (r * a.fcos() + cx, r * a.fsin() + cy) }).collect()
}

#[test]
fn sphere_panel_rims_are_fair_bands() {
    let sphere = make_sphere(1.0, 48, 24, 1);
    let radial = |p: Vec3| p.normalized();
    let down = Vec3::new(0.0, 0.0, -1.0);
    let (p, sel) = panel(&sphere, circle(24, 0.3, 0.05, 0.02), down);
    check("circle sunk", &p, &sel, 0.03, -0.02, &radial);
    check("circle raised", &p, &sel, 0.03, 0.02, &radial);
    let (p, sel) = panel(&sphere, vec![(-0.3, -0.3), (0.3, -0.3), (0.3, 0.3), (-0.3, 0.3)], down);
    check("square sunk", &p, &sel, 0.04, -0.03, &radial);
    check("square raised", &p, &sel, 0.04, 0.03, &radial);
}

#[test]
fn hull_panel_rims_are_fair_bands() {
    let mut secs = Vec::new();
    for i in 0..=16 {
        let z = -2.0 + 0.25 * i as f64;
        let (rx, ry) = (0.8 + 0.3 * (z * 0.7).fcos(), 0.6 + 0.2 * (z * 0.7).fcos());
        secs.push((z, (0..48).map(|k| { let a = 2.0 * PI * k as f64 / 48.0; (rx * a.fcos(), ry * a.fsin()) }).collect::<Vec<_>>()));
    }
    let hull = make_loft(&secs, 48, 1).expect("loft");
    let (p, sel) = panel(&hull, circle(64, 0.35, 0.0, 0.1).into_iter().map(|(y, z)| (y, 2.0 * (z - 0.1) + 0.1)).collect(), Vec3::new(1.0, 0.0, 0.0));
    let bvh = marmor_core::bvh::TriBvh::build(&hull);
    let normal = move |q: Vec3| bvh.closest_point(q).map(|h| h.normal.normalized()).unwrap_or(Vec3::new(1.0, 0.0, 0.0));
    check("hull sunk", &p, &sel, 0.05, -0.03, &normal);
    check("hull raised", &p, &sel, 0.05, 0.03, &normal);
}
