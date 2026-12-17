//! Region inset (`marmor_core::bevel::inset_region` / `ops::inset_faces_opts`): flat and curved
//! regions, even border along the surface, depth, outset, individual mode.

use marmor_core::fmath::Fmath;
use marmor_core::bevel::inset_region;
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::ops::inset_faces_opts;
use marmor_core::primitives::{make_box, make_cylinder, make_loft};
use marmor_core::selector::FaceSelector;
use std::f64::consts::PI;

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid(), "{name}: not a valid solid: {inv:?}");
    assert_eq!(inv.components, 1, "{name}: expected one shell");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

fn sel(m: &PolyMesh, s: &str) -> Vec<usize> {
    FaceSelector::parse_simple(s).expect("selector").select(m)
}

fn tagged(m: &PolyMesh, tag: &str) -> Vec<usize> {
    (0..m.faces.len()).filter(|&f| m.faces[f].tags.iter().any(|t| t == tag)).collect()
}

fn area(m: &PolyMesh, faces: &[usize]) -> f64 {
    faces.iter().map(|&f| m.face_area(f)).sum()
}

#[test]
fn single_flat_face_matches_the_per_face_inset() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    let region = inset_region(&b, &sel(&b, "top"), 0.3, -0.2, false, 2).expect("region");
    assert_solid("region", &region);
    let single = inset_faces_opts(&b, &FaceSelector::Top, 0.3, -0.2, true, false, 2).expect("individual");
    assert!((region.signed_volume() - single.signed_volume()).abs() < 1e-12);
    // Sunk 0.2 with sloped rims: a 2x2 -> 1.4x1.4 frustum 0.2 deep is removed.
    let frustum = 0.2 / 3.0 * (4.0 + 1.96 + (4.0f64 * 1.96).sqrt());
    assert!((region.signed_volume() - (4.0 - frustum)).abs() < 1e-12, "{}", region.signed_volume());
    assert_eq!(tagged(&region, "rim").len(), 4);
    assert!((area(&region, &tagged(&region, "inner")) - 1.4 * 1.4).abs() < 1e-12);
}

#[test]
fn region_of_two_faces_gets_one_border() {
    // Top and +x side of a box as one region: the border runs round both, the shared edge stays.
    let b = make_box(1.0, 1.0, 1.0, 1);
    let faces = sel(&b, "top or right");
    assert_eq!(faces.len(), 2);
    let out = inset_region(&b, &faces, 0.1, 0.0, false, 2).expect("region");
    assert_solid("two faces", &out);
    assert!((out.signed_volume() - 1.0).abs() < 1e-12, "no depth: volume unchanged");
    // Inner region: (1 - 0.2) wide, 0.9 + 0.9 long across the fold.
    let inner = area(&out, &tagged(&out, "inner"));
    assert!((inner - 0.8 * 1.8).abs() < 1e-12, "{inner}");
    // Individual mode insets each face separately instead.
    let ind = inset_faces_opts(&b, &FaceSelector::parse_simple("top or right").unwrap(), 0.1, 0.0, true, false, 2).expect("ind");
    assert!((area(&ind, &tagged(&ind, "inner")) - 2.0 * 0.64).abs() < 1e-12);
}

#[test]
fn cylinder_band_inset_and_sunk() {
    // The whole side band of a cylinder: borders along the top and bottom rims.
    let c = make_cylinder(1.0, 2.0, 32, 1);
    let out = inset_region(&c, &sel(&c, "side"), 0.2, -0.1, false, 2).expect("band");
    assert_solid("band", &out);
    assert_eq!(tagged(&out, "inner").len(), 32);
    // The inner band is 2 - 0.4 tall and sunk by 0.1 (even thickness on every facet).
    let bb_inner = {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for &f in &tagged(&out, "inner") {
            for &v in out.faces[f].verts.iter() {
                lo = lo.fmin(out.verts[v].z);
                hi = hi.fmax(out.verts[v].z);
            }
        }
        (lo, hi)
    };
    assert!((bb_inner.0 + 0.8).abs() < 1e-9 && (bb_inner.1 - 0.8).abs() < 1e-9, "{bb_inner:?}");
    // Removed: the 1.6-tall prism ring between the two 32-gons plus, at each end, the 0.2-tall
    // ring between the outer prism and the frustum the sloped rim spans.
    let n = 32.0;
    let poly = |a: f64| n * a * a * (PI / n).ftan();
    let (a0, a1) = (poly((PI / n).fcos()), poly((PI / n).fcos() - 0.1));
    let groove = 1.6 * (a0 - a1) + 2.0 * (0.2 * a0 - 0.2 / 3.0 * (a0 + a1 + (a0 * a1).sqrt()));
    let removed = c.signed_volume() - out.signed_volume();
    assert!((removed - groove).abs() < 1e-9, "{removed} vs {groove}");
}

#[test]
fn curved_hull_region_inset_then_raised_and_sunk() {
    // A patch of a doubly curved loft: the border is an even 0.05 along the surface.
    let mut secs = Vec::new();
    for i in 0..=8 {
        let z = -2.0 + 0.5 * i as f64;
        let rx = 0.8 + 0.35 * (z * PI / 4.0).fcos();
        let ry = 0.6 + 0.25 * (z * PI / 4.0).fcos();
        let ring: Vec<(f64, f64)> = (0..48)
            .map(|k| {
                let a = 2.0 * PI * k as f64 / 48.0;
                (rx * a.fcos(), ry * a.fsin())
            })
            .collect();
        secs.push((z, ring));
    }
    let h = make_loft(&secs, 48, 1).expect("loft");
    let patch: Vec<usize> = (0..h.faces.len())
        .filter(|&f| {
            let c = h.face_centroid(f);
            c.x > 0.6 && c.z.abs() < 0.8 && c.y.abs() < 0.5
        })
        .collect();
    assert!(patch.len() > 20, "{}", patch.len());
    let v0 = h.signed_volume();
    let flat = inset_region(&h, &patch, 0.05, 0.0, false, 2).expect("inset");
    assert_solid("hull inset", &flat);
    // No depth: the surface keeps its shape (only the loft's slightly non-planar quads are re-split).
    assert!((flat.signed_volume() - v0).abs() < 1e-5 * v0, "{} vs {v0}", flat.signed_volume());
    let up = inset_region(&h, &patch, 0.05, 0.04, false, 2).expect("raise");
    assert_solid("hull raise", &up);
    assert!(up.signed_volume() > v0);
    let down = inset_region(&h, &patch, 0.05, -0.04, false, 2).expect("sink");
    assert_solid("hull sink", &down);
    assert!(down.signed_volume() < v0);
    // Every inner-border vertex is 0.05 from the region border (measured to the border's edges).
    let border: Vec<(Vec3, Vec3)> = {
        let set: std::collections::HashSet<usize> = patch.iter().copied().collect();
        let mut e = Vec::new();
        for &f in &patch {
            let fv = &h.faces[f].verts;
            for i in 0..fv.len() {
                let (a, b) = (fv[i], fv[(i + 1) % fv.len()]);
                let twin = (0..h.faces.len()).find(|&g| {
                    let gv = &h.faces[g].verts;
                    (0..gv.len()).any(|j| gv[j] == b && gv[(j + 1) % gv.len()] == a)
                });
                if twin.is_some_and(|g| !set.contains(&g)) {
                    e.push((h.verts[a], h.verts[b]));
                }
            }
        }
        e
    };
    let rim_inner: std::collections::HashSet<usize> = tagged(&flat, "rim")
        .iter()
        .flat_map(|&f| flat.faces[f].verts.iter().copied())
        .filter(|&v| v >= h.verts.len())
        .collect();
    assert!(!rim_inner.is_empty());
    // 0.05 along straight and convex stretches; at the region's reflex corners (where its steps
    // turn) the corner point sits 0.05 off both edges, so sqrt(2)*0.05 from the corner itself.
    let mut exact = 0;
    let total = rim_inner.len();
    for v in rim_inner {
        let p = flat.verts[v];
        let d = border
            .iter()
            .map(|&(a, b)| {
                let e = b - a;
                let t = ((p - a).dot(e) / e.dot(e)).clamp(0.0, 1.0);
                (p - (a + e * t)).len()
            })
            .fold(f64::INFINITY, f64::fmin);
        assert!(d > 0.05 * 0.9 && d < 0.05 * 1.45, "border distance {d}");
        if (d - 0.05).abs() < 0.05 * 0.05 {
            exact += 1;
        }
    }
    assert!(exact * 10 >= total * 7, "{exact} of {total} inner border points are 0.05 from the border");
}

#[test]
fn outset_grows_the_rim_outside_the_region() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    // A middle patch of the top: imprint it by insetting the top first, then outset the inner face.
    let first = inset_region(&b, &sel(&b, "top"), 0.5, 0.0, false, 2).expect("first");
    let inner: Vec<usize> = tagged(&first, "inner");
    assert_eq!(inner.len(), 1);
    let out = inset_region(&first, &inner, 0.2, 0.3, true, 3).expect("outset");
    assert_solid("outset", &out);
    // The 1x1 inner face stays 1x1 and rises 0.3; the rim (0.2 wide outside it) slopes up to it.
    let top = out.aabb().max.z;
    assert!((top - 0.8).abs() < 1e-12, "{top}");
    let raised: f64 = 0.3 * (1.0 + (1.4 * 1.4 + 1.4 * 1.0 + 1.0) / 3.0 - 1.0);
    // Volume added: the 1x1 block plus the frustum-like rim ring of 0.2 around it.
    let added = out.signed_volume() - 4.0;
    let frustum = 0.3 / 3.0 * (1.4 * 1.4 + 1.0 + 1.4) - 0.3;
    assert!((added - (0.3 + frustum)).abs() < 1e-9, "{added} vs {}", 0.3 + frustum);
    let _ = raised;
}

#[test]
fn boolean_cap_with_a_hole_and_sliver_fans_is_inset_cleanly() {
    // The cut leaves the top as thin triangles fanned from the corners to the hole: cutting or
    // sliding them folds, so the flat region is rebuilt from its offset outline (with the hole).
    let b = make_box(2.0, 2.0, 0.4, 1);
    let c = make_cylinder(0.4, 1.0, 32, 1);
    let plate = marmor_core::boolean::boolean_op(&b, &c, marmor_core::boolean::BoolOp::Difference, Some("c"), 2).unwrap();
    let top = sel(&plate, "top");
    // (The boolean now gives the top back as polygons: two around the hole.)
    assert!(!top.is_empty());
    let v0 = plate.signed_volume();
    let flat = inset_region(&plate, &top, 0.1, 0.0, false, 3).expect("flat");
    assert_solid("plate flat", &flat);
    assert!((flat.signed_volume() - v0).abs() < 1e-12);
    // Inner region: the 1.8 square minus the hole grown by 0.1 (32-gon, apothem + 0.1).
    let apo = 0.4 * (PI / 32.0).fcos() + 0.1;
    let inner_area = 1.8 * 1.8 - 32.0 * apo * apo * (PI / 32.0).ftan();
    assert!((area(&flat, &tagged(&flat, "inner")) - inner_area).abs() < 1e-9);
    let sunk = inset_region(&plate, &top, 0.1, -0.05, false, 3).expect("sunk");
    assert_solid("plate sunk", &sunk);
    // The block under the inner region plus the material above the two sloped rims (frustums).
    let h = 0.05;
    let frustum = |a: f64, b: f64| h / 3.0 * (a + b + (a * b).sqrt());
    let apo0 = 0.4 * (PI / 32.0).fcos();
    let (a0, a1) = (32.0 * apo0 * apo0 * (PI / 32.0).ftan(), 32.0 * apo * apo * (PI / 32.0).ftan());
    let removed = h * inner_area + (frustum(4.0, 3.24) - h * 3.24) + (h * a1 - frustum(a0, a1));
    assert!((v0 - sunk.signed_volume() - removed).abs() < 1e-9, "{} vs {removed}", v0 - sunk.signed_volume());
}

#[test]
fn bad_amounts_are_refused_clearly() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    let e = inset_region(&b, &sel(&b, "top"), 5.0, 0.0, false, 2).unwrap_err();
    assert!(e.contains("does not fit"), "{e}");
    let e = inset_region(&b, &sel(&b, "top"), 0.0, 0.0, false, 2).unwrap_err();
    assert!(e.contains("inset: amount"), "{e}");
    let e = inset_region(&b, &sel(&b, "all"), 0.1, 0.0, false, 2).unwrap_err();
    assert!(e.contains("whole closed surface"), "{e}");
    let e = inset_faces_opts(&b, &FaceSelector::Top, 0.1, 0.0, true, true, 2).unwrap_err();
    assert!(e.contains("outset"), "{e}");
    let e = inset_region(&b, &sel(&b, "top"), 0.3, -1.5, false, 2).unwrap_err();
    assert!(e.contains("depth"), "{e}");
}
