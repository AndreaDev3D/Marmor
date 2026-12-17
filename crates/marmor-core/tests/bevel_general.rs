//! General multi-segment bevel (`marmor_core::bevel`): exact volumes on simple solids, curved edge
//! chains after booleans, corner patches, bevel ends, profile and width options.

use marmor_core::fmath::Fmath;
use marmor_core::bevel::{bevel, bevel_edge_list, BevelOptions, WidthMode};
use marmor_core::boolean::{boolean_op, has_self_intersections, BoolOp};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder, make_extrude_2d, make_loft, make_sphere};
use marmor_core::selector::EdgeSelector;
use std::f64::consts::PI;

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid(), "{name}: not a valid solid: {inv:?}");
    assert_eq!(inv.components, 1, "{name}: expected one shell");
    assert!(inv.signed_volume > 0.0, "{name}: inside out");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

fn opts(w: f64, segs: usize) -> BevelOptions {
    BevelOptions { width: w, segments: segs, clamp: false, ..Default::default() }
}

/// Area of the polygon inscribed in a quarter circle of radius r with `n` chords.
fn quarter_poly(r: f64, n: usize) -> f64 {
    0.5 * r * r * n as f64 * (PI / (2.0 * n as f64)).fsin()
}

fn sel_box(lo: Vec3, hi: Vec3, base: EdgeSelector) -> EdgeSelector {
    let mut s = base;
    for (axis, l, h) in [('x', lo.x, hi.x), ('y', lo.y, hi.y), ('z', lo.z, hi.z)] {
        s = EdgeSelector::And(Box::new(s), Box::new(EdgeSelector::CoordGt { axis, val: l }));
        s = EdgeSelector::And(Box::new(s), Box::new(EdgeSelector::CoordLt { axis, val: h }));
    }
    s
}

fn hull() -> PolyMesh {
    // Curved lofted hull along z: elliptical sections whose radii swell in the middle.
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
    make_loft(&secs, 48, 1).expect("loft")
}

/// Hull with a round hole (cylinder along x) through both curved walls.
fn hull_with_hole() -> PolyMesh {
    let mut c = make_cylinder(0.25, 4.0, 32, 1);
    c.rotate_deg(0.0, 90.0, 0.0);
    let cut = boolean_op(&hull(), &c, BoolOp::Difference, Some("hole"), 2).expect("cut");
    assert_solid("hull cut", &cut);
    cut
}

fn hole_rims(x_lo: f64, x_hi: f64) -> EdgeSelector {
    sel_box(Vec3::new(x_lo, -0.4, -0.4), Vec3::new(x_hi, 0.4, 0.4), EdgeSelector::Sharp { min_deg: 30.0 })
}

// ---------------------------------------------------------------------------------------------
// Boxes: exact volumes, corner patches, any segment count
// ---------------------------------------------------------------------------------------------

#[test]
fn box_all_edges_round_corners_match_volume() {
    let (a, b, c, r) = (1.0, 0.8, 0.6, 0.1);
    let m = make_box(a, b, c, 1);
    let res = bevel(&m, &EdgeSelector::All, &opts(r, 4), 2).expect("bevel");
    assert_solid("box", &res.mesh);
    assert_eq!(res.count, 12);
    assert!(res.warnings.is_empty(), "{:?}", res.warnings);
    // Smooth rounded box minus what the 4-chord arcs cut off along the 12 edges.
    let lens = 4.0 * ((a - 2.0 * r) + (b - 2.0 * r) + (c - 2.0 * r));
    let edge_loss = (PI * r * r / 4.0 - quarter_poly(r, 4)) * lens;
    let (x, y, z) = (a - 2.0 * r, b - 2.0 * r, c - 2.0 * r);
    let smooth = x * y * z + 2.0 * r * (x * y + y * z + x * z) + PI * r * r * (x + y + z) + 4.0 / 3.0 * PI * r.powi(3);
    let want = smooth - edge_loss;
    let got = res.mesh.signed_volume();
    // Only the 8 sphere-octant patches are polygonal beyond the edge formula: each within 8% of
    // its octant (the inscribed 4x4 patch), i.e. 0.06% of the part here.
    let corner_slack = 8.0 * PI / 6.0 * r.powi(3) * 0.08;
    assert!((got - want).abs() < corner_slack, "volume {got} vs {want}");
    // Corners are spherical (every corner vertex at distance r from its corner centre), not chamfers.
    let bb = res.mesh.aabb();
    assert!((bb.max.x - bb.min.x - a).abs() < 1e-9 && (bb.max.z - bb.min.z - c).abs() < 1e-9);
    let centre = Vec3::new(a / 2.0 - r, b / 2.0 - r, c / 2.0 - r);
    let near: Vec<Vec3> = res.mesh.verts.iter().copied().filter(|p| p.x > centre.x + 1e-9 && p.y > centre.y + 1e-9 && p.z > centre.z + 1e-9).collect();
    // 7 interior points of the 4x4 corner patch (its boundary points sit on the face planes).
    assert_eq!(near.len(), 7, "corner patch interior points");
    for p in near {
        assert!(((p - centre).len() - r).abs() < 1e-9, "corner point off the sphere: {p:?}");
    }
}

#[test]
fn box_chamfer_is_exact_and_more_segments_approach_round() {
    let w: f64 = 0.2;
    let m = make_box(1.0, 1.0, 1.0, 1);
    // One segment: 12 edge prisms and 8 corner pieces (the corner keeps x+y+z >= 2w).
    let chamfer = 1.0 - 6.0 * w * w * (1.0 - 2.0 * w) - 8.0 * (5.0 / 6.0) * w.powi(3);
    let mut last = 0.0;
    for segs in [1usize, 2, 3, 5, 12, 64] {
        let res = bevel(&m, &EdgeSelector::All, &opts(w, segs), 2).expect("bevel");
        assert_solid(&format!("box segs {segs}"), &res.mesh);
        let v = res.mesh.signed_volume();
        if segs == 1 {
            assert!((v - chamfer).abs() < 1e-12, "chamfer {v} vs {chamfer}");
        }
        assert!(v > last, "segs={segs}: volume {v} should grow towards the round limit");
        last = v;
    }
    let (x, r) = (1.0 - 2.0 * w, w);
    let smooth = x.powi(3) + 6.0 * r * x * x + 3.0 * PI * r * r * x + 4.0 / 3.0 * PI * r.powi(3);
    assert!(last < smooth && smooth - last < 1e-3, "segs=64 volume {last} vs smooth {smooth}");
}

#[test]
fn single_edge_ends_cleanly_in_the_end_faces() {
    // One top edge of a box: the round runs out into the two end faces (profile cut into them).
    let m = make_box(2.0, 1.0, 1.0, 1);
    let sel = sel_box(Vec3::new(-2.0, 0.4, 0.4), Vec3::new(2.0, 2.0, 2.0), EdgeSelector::All);
    let edges = sel.select(&m);
    assert_eq!(edges.len(), 1);
    let r = 0.25;
    let res = bevel_edge_list(&m, &edges, &opts(r, 6), 2).expect("bevel");
    assert_solid("one edge", &res.mesh);
    // Removed cross-section: the r x r corner square minus the polygon fanned from the arc centre.
    let removed = (r * r - quarter_poly(r, 6)) * 2.0;
    assert!((res.mesh.signed_volume() - (2.0 - removed)).abs() < 1e-12);
    // The end faces got the profile: 6 + 1 profile points on each of the two end faces.
    let ends = res.mesh.faces.iter().filter(|f| f.verts.len() == 4 + 6).count();
    assert_eq!(ends, 2, "end faces carry the profile");
}

#[test]
fn concave_and_convex_edges_mix_on_an_l_profile() {
    let l = [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0), (1.0, 2.0), (0.0, 2.0)];
    let m = make_extrude_2d(&l, 0.0, 1.0, 1).expect("L");
    let v0 = m.signed_volume();
    for segs in [1, 4] {
        let res = bevel(&m, &EdgeSelector::All, &opts(0.1, segs), 2).expect("bevel all");
        assert_solid(&format!("L all segs {segs}"), &res.mesh);
        assert!(res.mesh.signed_volume() < v0);
    }
    // Only the concave vertical edge: material is added (a fillet).
    let res = bevel(&m, &EdgeSelector::Concave { min_deg: 30.0 }, &opts(0.2, 8), 2).expect("concave");
    assert_solid("L concave", &res.mesh);
    let added = res.mesh.signed_volume() - v0;
    let want = 0.2 * 0.2 - quarter_poly(0.2, 8);
    assert!((added - want).abs() < 1e-12, "fillet adds {added}, want {want}");
}

// ---------------------------------------------------------------------------------------------
// Curved chains after booleans and lofts
// ---------------------------------------------------------------------------------------------

#[test]
fn hole_rims_through_a_curved_lofted_wall() {
    let cut = hull_with_hole();
    let v0 = cut.signed_volume();
    let both = hole_rims(-3.0, 3.0);
    // 64 rim points where the hole's edges cross the wall, 32 where the wall's edges and the
    // diagonals of its warped quads cross the hole (the boolean's clean-up keeps the points on
    // those diagonals, so the rim stays on the loft): the exact rim of
    // fixtures/lofted_hole_rim (truth.py, checked point by point in boolean_warped_crossings.rs).
    // It was 100 on Windows and 99 on Linux, both wrong: crossings put on the plane of the wrong
    // triangle of a warped quad, depending on the last bits of the input.
    assert_eq!(both.select(&cut).len(), 96);
    let mut removed = Vec::new();
    for segs in [1, 3, 8] {
        let res = bevel(&cut, &both, &opts(0.05, segs), 3).unwrap_or_else(|e| panic!("segs {segs}: {e}"));
        assert_solid(&format!("hull rims segs {segs}"), &res.mesh);
        assert!(res.warnings.is_empty(), "{:?}", res.warnings);
        assert!(res.mesh.faces.iter().any(|f| f.tags.iter().any(|t| t == "bevel")));
        removed.push(v0 - res.mesh.signed_volume());
    }
    // Convex rims lose material; the round keeps more than the chamfer, close to (1 - pi/4) / (1/2).
    assert!(removed.iter().all(|&d| d > 0.0), "{removed:?}");
    assert!(removed[0] > removed[1] && removed[1] > removed[2], "{removed:?}");
    let ratio = removed[2] / removed[0];
    assert!((ratio - (1.0 - PI / 4.0) * 2.0).abs() < 0.06, "round/chamfer {ratio}");
    // Constant width: the removed volume scales with the width squared.
    let one = hole_rims(0.0, 3.0);
    let d = |w: f64| v0 - bevel(&cut, &one, &opts(w, 4), 3).expect("one rim").mesh.signed_volume();
    let q = d(0.04) / d(0.02);
    assert!((q - 4.0).abs() < 0.4, "width scaling {q}");
}

#[test]
fn pocket_rim_on_a_sphere_matches_the_round_formula() {
    let s = make_sphere(1.0, 32, 16, 1);
    let mut pc = make_cylinder(0.3, 1.0, 32, 1);
    pc.translate(Vec3::new(0.0, 0.0, 1.1));
    let pocket = boolean_op(&s, &pc, BoolOp::Difference, Some("pocket"), 2).expect("pocket");
    assert_solid("pocket", &pocket);
    let rim = sel_box(Vec3::new(-2.0, -2.0, 0.75), Vec3::new(2.0, 2.0, 2.0), EdgeSelector::Convex { min_deg: 30.0 });
    assert_eq!(rim.select(&pocket).len(), 32);
    let d = 0.05;
    let res = bevel(&pocket, &rim, &opts(d, 16), 3).expect("rim");
    assert_solid("pocket rim", &res.mesh);
    let removed = pocket.signed_volume() - res.mesh.signed_volume();
    // Round of tangent length d on an edge with material angle a: d^2 (tan(a/2) - tan^2(a/2) (pi - a) / 2)
    // per unit length; the rim is a circle of radius 0.3 where the wall meets the sphere (a ~ 72.5 deg).
    let a = PI - (-0.3f64).facos();
    let t = (a / 2.0).ftan();
    let want = d * d * (t - t * t * (PI - a) / 2.0) * 2.0 * PI * 0.3;
    assert!((removed - want).abs() < 0.12 * want, "removed {removed} vs {want}");
}

#[test]
fn concave_seam_between_a_boss_and_a_sphere() {
    let s = make_sphere(1.0, 32, 16, 1);
    let mut boss = make_cylinder(0.3, 1.0, 32, 1);
    boss.translate(Vec3::new(0.0, 0.0, 1.2));
    let joined = boolean_op(&s, &boss, BoolOp::Union, Some("boss"), 2).expect("union");
    assert_solid("boss", &joined);
    let seam = EdgeSelector::Concave { min_deg: 30.0 };
    assert_eq!(seam.select(&joined).len(), 32);
    let v0 = joined.signed_volume();
    let mut added = Vec::new();
    for segs in [1, 6] {
        let res = bevel(&joined, &seam, &opts(0.05, segs), 3).expect("seam");
        assert_solid(&format!("seam segs {segs}"), &res.mesh);
        added.push(res.mesh.signed_volume() - v0);
    }
    assert!(added[0] > added[1] && added[1] > 0.0, "{added:?}");
}

#[test]
fn rim_of_a_lofted_part() {
    // The top rim of the hull: a chain of 48 edges on a doubly curved loft.
    let h = hull();
    let rim = sel_box(Vec3::new(-3.0, -3.0, 1.9), Vec3::new(3.0, 3.0, 3.0), EdgeSelector::Sharp { min_deg: 30.0 });
    assert_eq!(rim.select(&h).len(), 48);
    let res = bevel(&h, &rim, &opts(0.08, 5), 2).expect("loft rim");
    assert_solid("loft rim", &res.mesh);
    assert!(res.mesh.signed_volume() < h.signed_volume());
    let bb = res.mesh.aabb();
    assert!((bb.max.z - 2.0).abs() < 1e-9, "top stays at z=2");
}

// ---------------------------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------------------------

#[test]
fn profile_shapes_the_cross_section() {
    let m = make_box(1.0, 1.0, 1.0, 1);
    let vol = |p: f64| {
        let o = BevelOptions { profile: p, ..opts(0.2, 6) };
        let res = bevel(&m, &EdgeSelector::Vertical, &o, 2).expect("profile");
        assert_solid(&format!("profile {p}"), &res.mesh);
        res.mesh.signed_volume()
    };
    // 0.25 is a straight chamfer, 0.5 round, towards 1 a square-ish corner, towards 0 a cove.
    let chamfer = 1.0 - 4.0 * 0.5 * 0.2 * 0.2;
    assert!((vol(0.25) - chamfer).abs() < 1e-12);
    let (cove, round, square) = (vol(0.1), vol(0.5), vol(0.9));
    assert!(cove < chamfer && chamfer < round && round < square && square < 1.0, "{cove} {round} {square}");
}

#[test]
fn width_modes_measure_the_same_chamfer() {
    let m = make_box(1.0, 1.0, 1.0, 1);
    let base = bevel(&m, &EdgeSelector::All, &opts(0.2, 1), 2).expect("offset").mesh.signed_volume();
    let s2 = 2f64.sqrt();
    for (mode, w) in [(WidthMode::Width, 0.2 * s2), (WidthMode::Depth, 0.2 / s2), (WidthMode::Percent, 20.0)] {
        let o = BevelOptions { mode, ..opts(w, 1) };
        let res = bevel(&m, &EdgeSelector::All, &o, 2).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
        assert_solid(&format!("{mode:?}"), &res.mesh);
        assert!((res.mesh.signed_volume() - base).abs() < 1e-9, "{mode:?}: {} vs {base}", res.mesh.signed_volume());
    }
    // Radius mode (used by fillet): a 90-degree edge with radius r has tangent length r.
    let o = BevelOptions { mode: WidthMode::Radius, ..opts(0.2, 1) };
    let res = bevel(&m, &EdgeSelector::All, &o, 2).expect("radius");
    assert!((res.mesh.signed_volume() - base).abs() < 1e-9);
}

#[test]
fn vertex_bevel_cuts_the_corners() {
    let w: f64 = 0.2;
    let m = make_box(1.0, 1.0, 1.0, 1);
    let o = BevelOptions { vertices: true, ..opts(w, 1) };
    let res = bevel(&m, &EdgeSelector::All, &o, 2).expect("vertex bevel");
    assert_solid("vertex chamfer", &res.mesh);
    assert_eq!(res.count, 8);
    assert!((res.mesh.signed_volume() - (1.0 - 8.0 * w.powi(3) / 6.0)).abs() < 1e-12);
    let o = BevelOptions { vertices: true, ..opts(w, 4) };
    let round = bevel(&m, &EdgeSelector::All, &o, 2).expect("vertex round");
    assert_solid("vertex round", &round.mesh);
    let v = round.mesh.signed_volume();
    assert!(v > res.mesh.signed_volume() && v < 1.0);
}

#[test]
fn angle_limit_skips_flat_edges() {
    let c = make_cylinder(0.5, 1.0, 32, 1);
    let res = bevel(&c, &EdgeSelector::All, &opts(0.05, 3), 2).expect("cyl");
    assert_solid("cyl rims", &res.mesh);
    assert_eq!(res.count, 64, "only the two rims are sharper than 30 degrees");
    assert!(res.warnings.iter().any(|w| w.contains("left sharp")), "{:?}", res.warnings);
}

#[test]
fn width_that_does_not_fit_is_clamped_or_refused() {
    let m = make_box(1.0, 1.0, 1.0, 1);
    let err = bevel(&m, &EdgeSelector::All, &opts(0.8, 3), 2).unwrap_err();
    assert!(err.contains("does not fit") && err.contains("largest width"), "{err}");
    let o = BevelOptions { clamp: true, ..opts(0.8, 3) };
    let res = bevel(&m, &EdgeSelector::All, &o, 2).expect("clamped");
    assert_solid("clamped", &res.mesh);
    // Blender's limit (`bevel_limit_offset`): half the edge, where the bands meet.
    assert!(res.width_used <= 0.5 && res.width_used > 0.4, "{}", res.width_used);
    assert!(res.warnings.iter().any(|w| w.contains("clamped to")), "{:?}", res.warnings);
}

#[test]
fn bad_options_are_refused() {
    let m = make_box(1.0, 1.0, 1.0, 1);
    for (o, needle) in [
        (opts(0.0, 2), "width"),
        (opts(0.1, 0), "segs"),
        (opts(0.1, 65), "segs"),
        (BevelOptions { profile: 1.5, ..opts(0.1, 2) }, "profile"),
        (BevelOptions { angle_deg: 200.0, ..opts(0.1, 2) }, "angle"),
    ] {
        let e = bevel(&m, &EdgeSelector::All, &o, 2).unwrap_err();
        assert!(e.contains(needle), "{e}");
    }
}

#[test]
fn a_fault_elsewhere_in_the_part_does_not_stop_a_bevel() {
    // A zero-area triangle on the top of a box (a point set into a top edge, and the sliver
    // between it and the edge's ends made a face), far from the bottom edge bevelled. The bevel
    // checks the faces it makes or changes (against the whole part, so a band that runs into
    // distant geometry is still caught) and leaves the old fault as it was: it is the part's own
    // check that reports it, not this bevel. (It once failed here: its checks covered every face.)
    let mut m = make_box(2.0, 1.0, 1.0, 1);
    let top = (0..m.faces.len()).find(|&f| m.face_normal(f).z > 0.9).expect("top face");
    let k = m.faces[top].verts.len();
    let (a, b) = (0..k)
        .map(|i| (m.faces[top].verts[i], m.faces[top].verts[(i + 1) % k]))
        .find(|&(a, b)| m.verts[a].y > 0.4 && m.verts[b].y > 0.4)
        .expect("top edge at y = 0.5");
    let mid = m.add_vert((m.verts[a] + m.verts[b]) * 0.5);
    let side = (0..m.faces.len())
        .find(|&f| {
            let v = &m.faces[f].verts;
            (0..v.len()).any(|i| v[i] == b && v[(i + 1) % v.len()] == a)
        })
        .expect("side face");
    let at = m.faces[side].verts.iter().position(|&v| v == b).expect("b") + 1;
    m.faces[side].verts.insert(at, mid);
    m.faces[side].uvs.clear();
    m.add_face(vec![b, a, mid], 1, None);
    let inv = MeshInvariants::compute(&m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.degenerate_faces == 1, "{inv:?}");
    let sel = sel_box(Vec3::new(-2.0, -2.0, -2.0), Vec3::new(2.0, -0.4, -0.4), EdgeSelector::All);
    let edges = sel.select(&m);
    assert_eq!(edges.len(), 1);
    let res = bevel_edge_list(&m, &edges, &opts(0.1, 2), 2).expect("a bevel far from the fault");
    let inv = MeshInvariants::compute(&res.mesh);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    assert_eq!(inv.degenerate_faces, 1, "the old fault is left as it was (neither mended nor hidden)");
    assert!(res.mesh.signed_volume() < 2.0 - 1e-4, "the edge was not bevelled");
}
