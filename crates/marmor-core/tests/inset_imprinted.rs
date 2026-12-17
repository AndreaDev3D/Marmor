//! Region inset on imprinted panels: the border of an imprinted region is full of short edges and
//! slivers where the outline cut the tessellation, so the inset width must not depend on them.
//! Curved panels (sphere, doubly curved hull), panels across a sharp crease, an amount sweep, and
//! the fillet fallback on an extruded panel.

use marmor_core::fmath::Fmath;
use marmor_core::bevel::{fillet_any, inset_region};
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::knife::{imprint_outlines, ImprintOptions};
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_loft, make_sphere};
use marmor_core::selector::EdgeSelector;
use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid(), "{name}: not a valid solid: {inv:?}");
    assert_eq!(inv.components, 1, "{name}: expected one shell");
    assert!(inv.degenerate_faces == 0, "{name}: degenerate faces");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

fn panel(m: &PolyMesh, outline: &[(f64, f64)], dir: Vec3) -> (PolyMesh, Vec<usize>) {
    let opts = ImprintOptions { dir, tag: "panel".into(), through: false };
    let (p, _) = imprint_outlines(m, &[outline.to_vec()], &opts, 2).expect("imprint");
    let sel: Vec<usize> = (0..p.faces.len()).filter(|&f| p.faces[f].has_tag("panel")).collect();
    assert!(!sel.is_empty());
    (p, sel)
}

fn tagged_area(m: &PolyMesh, tag: &str) -> f64 {
    (0..m.faces.len()).filter(|&f| m.faces[f].has_tag(tag)).map(|f| m.face_area(f)).sum()
}

/// Border segments of a face set.
fn border(m: &PolyMesh, sel: &[usize]) -> Vec<(Vec3, Vec3)> {
    let set: HashSet<usize> = sel.iter().copied().collect();
    let mut owner = HashMap::new();
    for (fi, f) in m.faces.iter().enumerate() {
        for i in 0..f.verts.len() {
            owner.insert((f.verts[i], f.verts[(i + 1) % f.verts.len()]), fi);
        }
    }
    let mut out = Vec::new();
    for &f in sel {
        let fv = &m.faces[f].verts;
        for i in 0..fv.len() {
            let (a, b) = (fv[i], fv[(i + 1) % fv.len()]);
            if !set.contains(&owner[&(b, a)]) {
                out.push((m.verts[a], m.verts[b]));
            }
        }
    }
    out
}

fn shortest(segs: &[(Vec3, Vec3)]) -> f64 {
    segs.iter().map(|&(a, b)| (b - a).len()).fold(f64::INFINITY, f64::fmin)
}

/// Distances from the new inner border (vertices shared by rim and inner faces) to the old border.
fn ring_widths(out: &PolyMesh, old: &[(Vec3, Vec3)]) -> Vec<f64> {
    let inner: HashSet<usize> = (0..out.faces.len()).filter(|&f| out.faces[f].has_tag("inner")).flat_map(|f| out.faces[f].verts.clone()).collect();
    let rim: HashSet<usize> = (0..out.faces.len()).filter(|&f| out.faces[f].has_tag("rim")).flat_map(|f| out.faces[f].verts.clone()).collect();
    let mut ds: Vec<f64> = inner
        .intersection(&rim)
        .map(|&v| {
            let p = out.verts[v];
            old.iter()
                .map(|&(a, b)| {
                    let e = b - a;
                    let t = ((p - a).dot(e) / e.dot(e)).clamp(0.0, 1.0);
                    (p - (a + e * t)).len()
                })
                .fold(f64::INFINITY, f64::fmin)
        })
        .collect();
    ds.sort_by(|a, b| a.total_cmp(b));
    ds
}

/// Ring width checks: at least `share` of the sampled points within 5% of `amt`, none off by
/// more than `worst` (facet sagitta and 3D chords make single points differ slightly).
fn check_widths(name: &str, out: &PolyMesh, old: &[(Vec3, Vec3)], amt: f64, share: f64, worst: f64) {
    let ds = ring_widths(out, old);
    assert!(ds.len() >= 8, "{name}: only {} border points", ds.len());
    let ok = ds.iter().filter(|&&d| (d - amt).abs() <= 0.05 * amt).count();
    assert!(ok as f64 >= share * ds.len() as f64, "{name}: {ok} of {} points within 5% of {amt} ({:?}..{:?})", ds.len(), ds.first(), ds.last());
    for &d in &ds {
        assert!((d - amt).abs() <= worst * amt, "{name}: ring width {d} vs {amt}");
    }
}

/// Inset flat then with depth; checks invariants, areas, widths and the volume change.
fn inset_and_check(name: &str, p: &PolyMesh, sel: &[usize], amt: f64, depth: f64, worst: f64) -> PolyMesh {
    let old = border(p, sel);
    let flat = inset_region(p, sel, amt, 0.0, false, 3).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_solid(name, &flat);
    assert!((flat.signed_volume() - p.signed_volume()).abs() < 1e-9 * p.signed_volume().abs(), "{name}: flat inset changed the volume");
    let (a_in, a_rim) = (tagged_area(&flat, "inner"), tagged_area(&flat, "rim"));
    let a_sel: f64 = sel.iter().map(|&f| p.face_area(f)).sum();
    // Loft faces are not quite planar, so their pieces add up only approximately.
    assert!((a_in + a_rim - a_sel).abs() < 1e-4 * a_sel, "{name}: areas {a_in} + {a_rim} != {a_sel}");
    check_widths(name, &flat, &old, amt, 0.9, worst);
    let moved = inset_region(p, sel, amt, depth, false, 3).unwrap_or_else(|e| panic!("{name} depth {depth}: {e}"));
    assert_solid(name, &moved);
    // Volume change: the inner region (mean of its area before and after) times the depth,
    // plus the rim's wedge (half its area times the depth).
    let est = depth * (0.5 * (a_in + tagged_area(&moved, "inner")) + 0.5 * a_rim);
    let dv = moved.signed_volume() - p.signed_volume();
    assert!((dv - est).abs() <= 0.02 * est.abs(), "{name}: volume change {dv} vs about {est}");
    moved
}

fn square() -> Vec<(f64, f64)> {
    vec![(-0.3, -0.3), (0.3, -0.3), (0.3, 0.3), (-0.3, 0.3)]
}

#[test]
fn sphere_panels_with_short_border_edges() {
    let down = Vec3::new(0.0, 0.0, -1.0);
    let (p, sel) = panel(&make_sphere(1.0, 32, 16, 1), &square(), down);
    inset_and_check("sphere32", &p, &sel, 0.04, -0.03, 0.07);
    let (p, sel) = panel(&make_sphere(1.0, 64, 32, 1), &square(), down);
    inset_and_check("sphere64", &p, &sel, 0.03, -0.03, 0.07);
    let circle: Vec<(f64, f64)> = (0..24)
        .map(|i| {
            let a = 2.0 * PI * i as f64 / 24.0;
            (0.3 * a.fcos() + 0.05, 0.3 * a.fsin() + 0.02)
        })
        .collect();
    let (p, sel) = panel(&make_sphere(1.0, 48, 24, 1), &circle, down);
    let old = border(&p, &sel);
    assert!(shortest(&old) < 0.03 / 3.0, "{}", shortest(&old));
    inset_and_check("sphere48 circle", &p, &sel, 0.03, -0.02, 0.08);
    // Raised as well.
    let up = inset_region(&p, &sel, 0.03, 0.02, false, 3).expect("raise");
    assert_solid("raised", &up);
    assert!(up.signed_volume() > p.signed_volume());
}

#[test]
fn amount_sweep_is_limited_only_by_the_region() {
    let (p, sel) = panel(&make_sphere(1.0, 48, 24, 1), &[(-0.31, -0.3), (0.3, -0.29), (0.3, 0.31), (-0.3, 0.3)], Vec3::new(0.0, 0.0, -1.0));
    let e = shortest(&border(&p, &sel));
    let mut amts: Vec<f64> = [0.25, 0.5, 1.0, 2.0, 3.0, 4.0].iter().map(|k| k * e).collect();
    amts.extend([0.01, 0.02, 0.04, 0.08, 0.12, 0.16, 0.2, 0.24, 0.27]);
    for amt in amts {
        let out = inset_region(&p, &sel, amt, -0.5 * amt.fmin(0.05), false, 3).unwrap_or_else(|err| panic!("amt {amt} (shortest edge {e}): {err}"));
        assert_solid(&format!("amt {amt}"), &out);
    }
    // Wider than the panel's half-width (about 0.3): refused because of the region itself.
    let err = inset_region(&p, &sel, 0.34, 0.0, false, 3).unwrap_err();
    assert!(err.contains("does not fit") && (err.contains("too small") || err.contains("too narrow") || err.contains("no inner region")), "{err}");
}

#[test]
fn doubly_curved_hull_panel() {
    // Dense stations: the hull bends along its length and around its section.
    let mut secs = Vec::new();
    for i in 0..=16 {
        let z = -2.0 + 0.25 * i as f64;
        let (rx, ry) = (0.8 + 0.3 * (z * 0.7).fcos(), 0.6 + 0.2 * (z * 0.7).fcos());
        secs.push((z, (0..48).map(|k| { let a = 2.0 * PI * k as f64 / 48.0; (rx * a.fcos(), ry * a.fsin()) }).collect::<Vec<_>>()));
    }
    let hull = make_loft(&secs, 48, 1).expect("loft");
    // Seen from +x the outline axes are (y, z).
    let outline: Vec<(f64, f64)> = (0..32)
        .map(|i| {
            let a = 2.0 * PI * i as f64 / 32.0;
            (0.35 * a.fcos(), 0.7 * a.fsin() + 0.1)
        })
        .collect();
    let (p, sel) = panel(&hull, &outline, Vec3::new(1.0, 0.0, 0.0));
    let e = shortest(&border(&p, &sel));
    let amt = (3.0 * e).fmax(0.05);
    assert!(amt >= 3.0 * e);
    inset_and_check("hull sunk", &p, &sel, amt, -0.03, 0.08);
    let up = inset_region(&p, &sel, amt, 0.03, false, 3).expect("raise");
    assert_solid("hull raised", &up);
    assert!(up.signed_volume() > p.signed_volume());
}

#[test]
fn panel_across_a_sharp_crease() {
    // Seen from (1,0,1) the outline straddles the box's top-right edge.
    let (p, sel) = panel(&make_box(2.0, 2.0, 2.0, 1), &[(-0.4, -0.4), (0.4, -0.4), (0.4, 0.4), (-0.4, 0.4)], Vec3::new(1.0, 0.0, 1.0));
    let normals: HashSet<(i64, i64, i64)> = sel
        .iter()
        .map(|&f| {
            let n = p.face_normal(f);
            ((n.x * 10.0).round() as i64, (n.y * 10.0).round() as i64, (n.z * 10.0).round() as i64)
        })
        .collect();
    assert_eq!(normals.len(), 2, "the panel spans the top and the right face");
    let flat = inset_region(&p, &sel, 0.08, 0.0, false, 3).expect("flat");
    assert_solid("crease flat", &flat);
    assert!((flat.signed_volume() - 8.0).abs() < 1e-9);
    // Points away from the crease sit 0.08 from the border.
    let old = border(&p, &sel);
    let ds = ring_widths(&flat, &old);
    let near = ds.iter().filter(|&&d| (d - 0.08).abs() <= 0.05 * 0.08).count();
    assert!(near * 10 >= ds.len() * 7, "{near} of {}", ds.len());
    let sunk = inset_region(&p, &sel, 0.08, -0.05, false, 3).expect("sunk");
    assert_solid("crease sunk", &sunk);
    assert!(sunk.signed_volume() < 8.0);
    let raised = inset_region(&p, &sel, 0.08, 0.05, false, 3).expect("raised");
    assert_solid("crease raised", &raised);
    assert!(raised.signed_volume() > 8.0);
}

#[test]
fn fillet_fallback_rounds_an_extruded_panel_like_bevel() {
    let (p, sel) = panel(&make_sphere(1.0, 48, 24, 1), &[(-0.31, -0.3), (0.3, -0.29), (0.3, 0.31), (-0.3, 0.3)], Vec3::new(0.0, 0.0, -1.0));
    let selector = marmor_core::selector::FaceSelector::parse_simple("tag:panel").unwrap();
    let raised = marmor_core::ops::extrude_faces_mode(&p, &selector, 0.04, marmor_core::extrude::ExtrudeMode::Normals, None, 3).expect("extrude");
    let _ = sel;
    let edges = EdgeSelector::parse_simple("convex and z<-0.5").expect("edges");
    let res = fillet_any(&raised, &edges, 0.01, 3, 4).expect("fillet");
    assert_solid("filleted panel", &res.mesh);
    assert!(res.mesh.faces.iter().any(|f| f.has_tag("bevel")));
}
