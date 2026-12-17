//! Insets on panels imprinted at different places on a stretched sphere (a hull): every width up
//! to the panel's half-width works, sunk, flush and raised, wherever the outline runs nearly along
//! a grid line (border steps a hair long whose ends sit on creases), with the rim width checked,
//! the same result every run, and rim bevels on the sunk panels.

use marmor_core::fmath::Fmath;
use marmor_core::bevel::{bevel, inset_region, BevelOptions};
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::knife::{imprint_outlines, ImprintOptions};
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::make_sphere;
use marmor_core::selector::EdgeSelector;
use std::collections::{HashMap, HashSet};

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid(), "{name}: not a valid solid: {inv:?}");
    assert_eq!(inv.components, 1, "{name}: expected one shell");
    assert!(inv.degenerate_faces == 0, "{name}: degenerate faces");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

fn hull() -> PolyMesh {
    let mut s = make_sphere(1.0, 48, 24, 1);
    for v in &mut s.verts {
        v.x *= 3.0;
    }
    s
}

fn panel(m: &PolyMesh, outline: &[(f64, f64)]) -> (PolyMesh, Vec<usize>) {
    let opts = ImprintOptions { dir: Vec3::new(0.0, 0.0, -1.0), tag: "panel".into(), through: false };
    let (p, _) = imprint_outlines(m, &[outline.to_vec()], &opts, 2).expect("imprint");
    let sel: Vec<usize> = (0..p.faces.len()).filter(|&f| p.faces[f].has_tag("panel")).collect();
    assert!(!sel.is_empty());
    (p, sel)
}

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

/// Distances from the new inner border (flat inset) to the old border.
fn ring_widths(out: &PolyMesh, old: &[(Vec3, Vec3)]) -> Vec<f64> {
    let tagged = |t: &str| -> HashSet<usize> { (0..out.faces.len()).filter(|&f| out.faces[f].has_tag(t)).flat_map(|f| out.faces[f].verts.clone()).collect() };
    let (inner, rim) = (tagged("inner"), tagged("rim"));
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

/// The thinnest face with `tag`: its longest edge over its height (area-based), triangles and
/// polygons alike (a polygon's height is twice its area over its longest edge).
fn worst_aspect(m: &PolyMesh, tag: &str) -> f64 {
    let mut worst: f64 = 0.0;
    for (fi, f) in m.faces.iter().enumerate() {
        if !f.has_tag(tag) {
            continue;
        }
        let k = f.verts.len();
        let longest = (0..k).map(|i| (m.verts[f.verts[(i + 1) % k]] - m.verts[f.verts[i]]).len()).fold(0.0, f64::fmax);
        let area = m.face_area(fi);
        if area > 0.0 {
            let a = longest * longest / (2.0 * area);
            worst = worst.fmax(a);
        } else {
            worst = f64::INFINITY;
        }
    }
    worst
}

/// Faces tagged `tag` whose smallest altitude (over their edges, the farthest point from the
/// edge's line) is below `min`, unless the chain edge nearest the face is itself shorter than
/// `min`: (face, altitude, that chain edge's length).
fn narrow_faces(m: &PolyMesh, tag: &str, min: f64, chain: &[(Vec3, Vec3)]) -> Vec<(usize, f64, f64)> {
    let seg = |p: Vec3, a: Vec3, b: Vec3| {
        let d = b - a;
        let t = if d.len_sq() > 0.0 { ((p - a).dot(d) / d.len_sq()).clamp(0.0, 1.0) } else { 0.0 };
        (p - (a + d * t)).len()
    };
    let mut out = Vec::new();
    for (fi, f) in m.faces.iter().enumerate() {
        if !f.has_tag(tag) {
            continue;
        }
        let k = f.verts.len();
        let p: Vec<Vec3> = f.verts.iter().map(|&v| m.verts[v]).collect();
        let alt = (0..k)
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % k]);
                let d = (b - a).normalized();
                p.iter().map(|&q| ((q - a) - d * (q - a).dot(d)).len()).fold(0.0, f64::fmax)
            })
            .fold(f64::INFINITY, f64::fmin);
        if alt >= min {
            continue;
        }
        let c = p.iter().fold(Vec3::new(0.0, 0.0, 0.0), |s, &q| s + q) / k as f64;
        let near = chain.iter().min_by(|x, y| seg(c, x.0, x.1).total_cmp(&seg(c, y.0, y.1))).map(|&(a, b)| (b - a).len()).unwrap_or(0.0);
        if near >= min {
            out.push((fi, alt, near));
        }
    }
    out
}

fn mesh_hash(m: &PolyMesh) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for v in &m.verts {
        v.x.to_bits().hash(&mut h);
        v.y.to_bits().hash(&mut h);
        v.z.to_bits().hash(&mut h);
    }
    for f in &m.faces {
        f.verts.as_slice().hash(&mut h);
        f.tags.hash(&mut h);
    }
    h.finish()
}

/// Off-centre panels (two of them with an outline side right beside a grid meridian), a side panel
/// and a centred one.
fn panels() -> Vec<(&'static str, Vec<(f64, f64)>)> {
    vec![
        ("p1", vec![(-0.85, 0.1), (-0.15, 0.1), (-0.15, 0.6), (-0.85, 0.6)]),
        ("p2", vec![(0.15, 0.1), (0.85, 0.1), (0.85, 0.6), (0.15, 0.6)]),
        ("side", vec![(1.5, -0.55), (2.3, -0.55), (2.3, -0.05), (1.5, -0.05)]),
        ("mid", vec![(-0.4, -0.3), (0.4, -0.3), (0.4, 0.3), (-0.4, 0.3)]),
    ]
}

const WIDTHS: [f64; 11] = [0.005, 0.01, 0.015, 0.02, 0.025, 0.03, 0.035, 0.04, 0.05, 0.07, 0.1];

#[test]
fn every_width_fits_every_hull_panel() {
    let h = hull();
    for (name, outline) in panels() {
        let (p, sel) = panel(&h, &outline);
        let old = border(&p, &sel);
        for w in WIDTHS {
            let flat = inset_region(&p, &sel, w, 0.0, false, 3).unwrap_or_else(|e| panic!("{name} w={w} flush: {e}"));
            assert_solid(&format!("{name} w={w} flush"), &flat);
            let ds = ring_widths(&flat, &old);
            let ok = ds.iter().filter(|&&d| (d - w).abs() <= 0.05 * w).count();
            assert!(ok * 10 >= ds.len() * 9, "{name} w={w}: {ok} of {} points within 5% ({:?}..{:?})", ds.len(), ds.first(), ds.last());
            for &d in &ds {
                assert!((d - w).abs() <= 0.15 * w, "{name} w={w}: ring width {d}");
            }
            for depth in [-0.02, 0.02] {
                let out = inset_region(&p, &sel, w, depth, false, 3).unwrap_or_else(|e| panic!("{name} w={w} depth={depth}: {e}"));
                assert_solid(&format!("{name} w={w} depth={depth}"), &out);
                assert_eq!(out.signed_volume() > p.signed_volume(), depth > 0.0, "{name} w={w} depth={depth}");
            }
        }
    }
}

#[test]
fn hull_panel_insets_are_the_same_every_run() {
    let h = hull();
    let (p, sel) = panel(&h, &panels()[0].1);
    for w in [0.005, 0.01, 0.03] {
        let first = mesh_hash(&inset_region(&p, &sel, w, -0.02, false, 3).expect("inset"));
        for _ in 0..9 {
            assert_eq!(mesh_hash(&inset_region(&p, &sel, w, -0.02, false, 3).expect("inset")), first, "w={w}");
        }
    }
}

#[test]
fn rims_of_sunk_hull_panels_bevel() {
    let h = hull();
    for (name, outline) in panels() {
        let (p, sel) = panel(&h, &outline);
        for w in [0.01, 0.03] {
            let sunk = inset_region(&p, &sel, w, -0.02, false, 3).unwrap_or_else(|e| panic!("{name} w={w}: {e}"));
            for (sel_s, amt) in [("boundary(tag:rim)", 0.005), ("boundary(tag:inner)", 0.005)] {
                let edges = EdgeSelector::parse_simple(sel_s).expect("edges");
                let opts = BevelOptions { width: amt, segments: 2, angle_deg: 0.0, clamp: false, ..BevelOptions::default() };
                let res = bevel(&sunk, &edges, &opts, 4).unwrap_or_else(|e| panic!("{name} w={w} {sel_s}: {e}"));
                assert_solid(&format!("{name} w={w} {sel_s}"), &res.mesh);
                assert!(res.mesh.faces.iter().any(|f| f.has_tag("bevel")), "{name} w={w} {sel_s}: no bevel faces");
                // No needles. Measured: 9.8 at most on one loop; 39 where both rim loops of a 0.03
                // rim are bevelled at once (a corner of the wall between them). They were up to
                // 2000: cut points a hair from the curve's own points, left at creases and corners.
                // On the inner loop of p1 / p2 at w=0.03: 24.1, a band strip along a chain edge
                // 0.11 long at the 0.005 width. Where several unbevelled hull edges meet a chain
                // vertex between two bevelled ones, the corner is one point for them all, as
                // Blender's (it was 8.8 / 6.2 when every such edge was cut, which split the strip).
                let worst = worst_aspect(&res.mesh, "bevel");
                let limit = if sel_s.contains("rim") && w > 0.02 {
                    45.0
                } else if w > 0.02 {
                    26.0
                } else {
                    12.0
                };
                assert!(worst <= limit, "{name} w={w} {sel_s}: band sliver (aspect {worst:.1})");
                // The loose bound above must not hide a needle: a floor on every band face's smallest
                // altitude (unless the chain edge it runs along is shorter still). Measured: 0.00017
                // on p1 / p2 w=0.03 rims, 0.0007-0.001 elsewhere: the curve bevel's band rows follow
                // the hull's facets, and a row point a short step from the last makes a narrow fan
                // triangle (open: row layout). On the inner loop of p1 / p2 at w=0.03, where one
                // corner per gap now makes the edge-by-edge rebuild hold, the band is clean: at
                // least 0.002 (it had 87 / 77 triangles under half the step).
                let chain: Vec<(Vec3, Vec3)> = edges.select(&sunk).iter().map(|&(a, b)| (sunk.verts[a], sunk.verts[b])).collect();
                let floor = if (name == "p1" || name == "p2") && w > 0.02 && sel_s.contains("inner") { 0.002 } else { 0.00015 };
                let thin = narrow_faces(&res.mesh, "bevel", floor, &chain);
                assert!(thin.is_empty(), "{name} w={w} {sel_s}: band faces narrower than {floor}: {thin:?}");
            }
        }
    }
}
