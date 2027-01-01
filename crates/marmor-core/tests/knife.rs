//! Knife family: outline imprint (knife project), solid imprint (intersect knife), plane knife.
//! Every result must keep the shape (volume to 1e-9), stay a closed manifold without
//! self-intersections, and tag exactly the region the curve encloses.

use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::knife::{imprint_outlines, imprint_solid, knife_plane, projection_frame, ImprintOptions};
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder, make_loft, make_sphere};
use std::f64::consts::PI;

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight, "{name}: not watertight: {inv:?}");
    assert!(inv.consistent_winding, "{name}: inconsistent winding");
    assert_eq!(inv.non_manifold_edges, 0, "{name}: non-manifold edges");
    assert_eq!(inv.boundary_edges, 0, "{name}: boundary edges");
    assert_eq!(inv.degenerate_faces, 0, "{name}: degenerate faces");
    assert_eq!(inv.components, 1, "{name}: expected one shell");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

fn assert_same_volume(name: &str, before: &PolyMesh, after: &PolyMesh) {
    let (v0, v1) = (before.signed_volume(), after.signed_volume());
    assert!((v1 - v0).abs() <= 1e-9 * v0.abs(), "{name}: volume changed {v0} -> {v1}");
}

/// Vector area of a (planar, simple) face.
fn area_vec(m: &PolyMesh, fi: usize) -> Vec3 {
    let f = &m.faces[fi].verts;
    let p0 = m.verts[f[0]];
    let mut a = Vec3::ZERO;
    for k in 1..f.len() - 1 {
        a += (m.verts[f[k]] - p0).cross(m.verts[f[k + 1]] - p0);
    }
    a * 0.5
}

/// Area of the tagged faces projected along `d` (signed: faces facing away count negative).
fn projected_tag_area(m: &PolyMesh, tag: &str, d: Vec3) -> f64 {
    (0..m.faces.len()).filter(|&fi| m.faces[fi].has_tag(tag)).map(|fi| area_vec(m, fi).dot(d)).sum()
}

fn tag_area(m: &PolyMesh, tag: &str) -> f64 {
    (0..m.faces.len()).filter(|&fi| m.faces[fi].has_tag(tag)).map(|fi| m.face_area(fi)).sum()
}

fn poly_area(o: &[(f64, f64)]) -> f64 {
    let n = o.len();
    0.5 * (0..n).map(|i| o[i].0 * o[(i + 1) % n].1 - o[(i + 1) % n].0 * o[i].1).sum::<f64>().abs()
}

fn circle(cx: f64, cy: f64, r: f64, n: usize) -> Vec<(f64, f64)> {
    (0..n).map(|i| {
        let a = 2.0 * PI * i as f64 / n as f64 + 0.1;
        (cx + r * a.fcos(), cy + r * a.fsin())
    })
    .collect()
}

fn opts(dir: Vec3, through: bool) -> ImprintOptions {
    ImprintOptions { dir, tag: "panel".into(), through }
}

#[test]
fn frame_matches_render_views() {
    let (r, u, d) = projection_frame(Vec3::Z).unwrap();
    assert!((r - Vec3::X).len() < 1e-12 && (u - Vec3::Y).len() < 1e-12 && (d - Vec3::Z).len() < 1e-12);
    let (r, u, _) = projection_frame(-Vec3::Y).unwrap();
    assert!((r - Vec3::X).len() < 1e-12 && (u - Vec3::Z).len() < 1e-12, "front view");
    let (r, u, _) = projection_frame(Vec3::X).unwrap();
    assert!((r - Vec3::Y).len() < 1e-12 && (u - Vec3::Z).len() < 1e-12, "right view");
    let (r, u, _) = projection_frame(-Vec3::Z).unwrap();
    assert!((r + Vec3::X).len() < 1e-12 && (u - Vec3::Y).len() < 1e-12, "bottom view");
}

#[test]
fn square_panel_on_a_box_top() {
    let b = make_box(2.0, 2.0, 1.0, 1);
    let sq = vec![(-0.4, -0.3), (0.5, -0.3), (0.5, 0.4), (-0.4, 0.4)];
    let (m, stats) = imprint_outlines(&b, std::slice::from_ref(&sq), &opts(Vec3::Z, false), 2).expect("imprint");
    assert_solid("box panel", &m);
    assert_same_volume("box panel", &b, &m);
    assert!((tag_area(&m, "panel") - poly_area(&sq)).abs() < 1e-12, "tagged area {}", tag_area(&m, "panel"));
    assert_eq!(stats.tagged_faces, 1, "the panel is one quad face");
    let fi = (0..m.faces.len()).find(|&i| m.faces[i].has_tag("panel")).unwrap();
    assert_eq!(m.faces[fi].verts.len(), 4, "panel stays a quad");
    assert!(m.faces[fi].has_tag("top"), "keeps the source face's tags");
    // Only the top face was cut: the sides and bottom are untouched quads.
    assert!(m.faces.iter().filter(|f| !f.has_tag("top")).all(|f| f.verts.len() == 4));
    assert_eq!(m.verts.len(), 12, "4 seam corners added, no stray seam points");
}

#[test]
fn outline_corner_on_the_diagonal_of_a_box_top() {
    // Corners exactly on existing vertices / the top face's diagonal: exact ties in the kernel.
    let b = make_box(2.0, 2.0, 1.0, 1);
    for sq in [
        vec![(0.0, 0.0), (0.6, 0.0), (0.6, 0.6), (0.0, 0.6)],
        vec![(-1.0, -1.0), (0.3, -1.0), (0.3, 0.3), (-1.0, 0.3)],
        vec![(-0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)],
    ] {
        let res = imprint_outlines(&b, std::slice::from_ref(&sq), &opts(Vec3::Z, false), 2);
        match res {
            Ok((m, _)) => {
                assert_solid("tie panel", &m);
                assert_same_volume("tie panel", &b, &m);
                assert!((tag_area(&m, "panel") - poly_area(&sq)).abs() < 1e-9, "tagged area {} vs {}", tag_area(&m, "panel"), poly_area(&sq));
            }
            Err(e) => assert!(e.contains("coplanar"), "unexpected error for {sq:?}: {e}"),
        }
    }
}

#[test]
fn strip_across_the_whole_box_leaves_the_sides_alone() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    let strip = vec![(-0.2, -1.0), (0.2, -1.0), (0.2, 1.0), (-0.2, 1.0)];
    let (m, _) = imprint_outlines(&b, &[strip], &opts(Vec3::Z, false), 2).expect("imprint");
    assert_solid("strip", &m);
    assert_same_volume("strip", &b, &m);
    assert!((tag_area(&m, "panel") - 0.4).abs() < 1e-12);
    // The prism also crossed the front and back faces; those cuts are not kept (not seen from +Z).
    let side_faces = m.faces.iter().filter(|f| f.has_tag("front") || f.has_tag("back")).count();
    assert_eq!(side_faces, 2, "front/back faces merged back");
    // through=true tags the strip on the bottom and the front/back walls too.
    let (t, _) = imprint_outlines(&b, &[vec![(-0.2, -1.0), (0.2, -1.0), (0.2, 1.0), (-0.2, 1.0)]], &opts(Vec3::Z, true), 2).unwrap();
    assert_solid("strip through", &t);
    assert!((tag_area(&t, "panel") - (0.4 + 0.4 + 0.4 + 0.4)).abs() < 1e-12, "through area {}", tag_area(&t, "panel"));
}

#[test]
fn circle_on_a_dense_sphere() {
    let s = make_sphere(1.0, 64, 32, 1);
    let c = circle(0.13, -0.07, 0.45, 48);
    let (m, stats) = imprint_outlines(&s, std::slice::from_ref(&c), &opts(Vec3::Z, false), 2).expect("imprint");
    assert_solid("sphere", &m);
    assert_same_volume("sphere", &s, &m);
    let proj = projected_tag_area(&m, "panel", Vec3::Z);
    assert!((proj - poly_area(&c)).abs() < 1e-9, "projected tagged area {proj} vs outline {}", poly_area(&c));
    assert!(m.faces.iter().filter(|f| f.has_tag("panel")).all(|f| f.verts.len() >= 3));
    // Every tagged face lies on the upper hemisphere.
    for (fi, f) in m.faces.iter().enumerate() {
        if f.has_tag("panel") {
            assert!(m.face_centroid(fi).z > 0.5, "tagged face below the cap");
        }
    }
    assert!(stats.tagged_faces > 10);
    // through=true: the same circle on the bottom as well.
    let (t, _) = imprint_outlines(&s, std::slice::from_ref(&c), &opts(Vec3::Z, true), 2).expect("imprint through");
    assert_solid("sphere through", &t);
    assert_same_volume("sphere through", &s, &t);
    let up = projected_tag_area(&t, "panel", Vec3::Z);
    let abs: f64 = (0..t.faces.len()).filter(|&fi| t.faces[fi].has_tag("panel")).map(|fi| area_vec(&t, fi).dot(Vec3::Z).abs()).sum();
    assert!(up.abs() < 1e-9, "top and bottom cancel: {up}");
    assert!((abs - 2.0 * poly_area(&c)).abs() < 1e-9, "both caps: {abs}");
}

#[test]
fn several_outlines_and_side_views_on_a_sphere() {
    let s = make_sphere(1.0, 48, 24, 1);
    let a = circle(-0.3, 0.0, 0.2, 24);
    let b = circle(0.35, 0.1, 0.25, 24);
    let (m, _) = imprint_outlines(&s, &[a.clone(), b.clone()], &opts(-Vec3::Y, false), 2).expect("imprint front");
    assert_solid("two outlines", &m);
    assert_same_volume("two outlines", &s, &m);
    // Front view: outline (x, z) seen from -Y; projected area along -Y.
    let proj = projected_tag_area(&m, "panel", -Vec3::Y);
    assert!((proj - poly_area(&a) - poly_area(&b)).abs() < 1e-9, "projected {proj}");
    for (fi, f) in m.faces.iter().enumerate() {
        if f.has_tag("panel") {
            assert!(m.face_centroid(fi).y < -0.5, "front faces only");
        }
    }
}

fn hull() -> PolyMesh {
    // A lofted, curved hull lying along X.
    let sections: Vec<(f64, Vec<(f64, f64)>)> = [(0.0, 0.25), (0.8, 0.6), (2.0, 0.75), (3.2, 0.55), (4.0, 0.2)]
        .iter()
        .map(|&(z, r)| (z, (0..40).map(|i| { let a = 2.0 * PI * i as f64 / 40.0; (r * a.fcos(), 0.7 * r * a.fsin()) }).collect()))
        .collect();
    let mut h = make_loft(&sections, 24, 1).expect("loft");
    h.rotate_deg(0.0, 90.0, 0.0);
    h
}

#[test]
fn panels_on_a_lofted_hull() {
    let h = hull();
    assert_solid("hull input", &h);
    // A rectangular hatch and a slanted panel seen from the side of the hull.
    let hatch = vec![(-2.6, -0.25), (-1.6, -0.25), (-1.6, 0.2), (-2.6, 0.2)];
    let (m, stats) = imprint_outlines(&h, std::slice::from_ref(&hatch), &opts(Vec3::Y, false), 2).expect("hull hatch");
    assert_solid("hull hatch", &m);
    assert_same_volume("hull hatch", &h, &m);
    let (r, u, d) = projection_frame(Vec3::Y).unwrap();
    let _ = (r, u);
    let proj = projected_tag_area(&m, "panel", d);
    assert!((proj - poly_area(&hatch)).abs() < 1e-9, "hull projected {proj} vs {}", poly_area(&hatch));
    assert!(stats.tagged_area > proj, "curved panel is larger than its projection");
    // Top view: the outline crosses the hull's silhouette (the panel runs over the side).
    let band = vec![(-3.0, -0.1), (-1.0, -0.1), (-1.0, 1.0), (-3.0, 1.0)];
    let (t, _) = imprint_outlines(&h, &[band], &opts(Vec3::Z, false), 2).expect("hull band");
    assert_solid("hull band", &t);
    assert_same_volume("hull band", &h, &t);
}

#[test]
fn imprint_of_another_solid() {
    let b = make_box(2.0, 2.0, 2.0, 1);
    let mut s = make_sphere(0.8, 48, 24, 1);
    s.translate(Vec3::new(1.0, 1.0, 1.0));
    let (m, stats) = imprint_solid(&b, &s, "dent", 2).expect("imprint solid");
    assert_solid("box+sphere", &m);
    assert_same_volume("box+sphere", &b, &m);
    // Three quarter-discs of radius ~0.8 on the three faces at the corner.
    let a = tag_area(&m, "dent");
    let quarter = 0.25 * PI * 0.8 * 0.8;
    assert!((a - 3.0 * quarter).abs() < 0.02 * 3.0 * quarter, "dent area {a}");
    assert!(stats.tagged_faces >= 3);
    for (fi, f) in m.faces.iter().enumerate() {
        if f.has_tag("dent") {
            assert!((m.face_centroid(fi) - Vec3::new(1.0, 1.0, 1.0)).len() < 0.8, "tagged face outside the sphere");
        }
    }
    // A curved part imprinted by a box: the box corner pokes into a sphere.
    let ball = make_sphere(1.0, 48, 24, 1);
    let mut cube = make_box(1.0, 1.0, 1.0, 1);
    cube.translate(Vec3::new(0.9, 0.11, 0.07));
    let (m2, _) = imprint_solid(&ball, &cube, "dent", 2).expect("imprint box into sphere");
    assert_solid("sphere+box", &m2);
    assert_same_volume("sphere+box", &ball, &m2);
    assert!(tag_area(&m2, "dent") > 0.05);
}

#[test]
fn plane_knife_keeps_one_solid() {
    // Equator vertices lie exactly on the plane.
    let s = make_sphere(1.0, 32, 16, 1);
    let (m, _) = knife_plane(&s, Vec3::Z, 0.0, Some("up"), Some("down"), 2).expect("knife sphere");
    assert_solid("sphere knife", &m);
    assert_same_volume("sphere knife", &s, &m);
    assert!((tag_area(&m, "up") - tag_area(&m, "down")).abs() < 1e-9);
    assert!(m.faces.iter().all(|f| f.has_tag("up") ^ f.has_tag("down")));
    // An oblique plane through a cylinder.
    let c = make_cylinder(0.5, 2.0, 32, 1);
    let (m, stats) = knife_plane(&c, Vec3::new(0.3, -0.2, 1.0), 0.1, Some("up"), None, 2).expect("knife cyl");
    assert_solid("cyl knife", &m);
    assert_same_volume("cyl knife", &c, &m);
    assert!(stats.faces_after > c.faces.len());
    let n = Vec3::new(0.3, -0.2, 1.0).normalized();
    for (fi, f) in m.faces.iter().enumerate() {
        let above = f.verts.iter().all(|&v| m.verts[v].dot(n) >= 0.1 / Vec3::new(0.3, -0.2, 1.0).len() - 1e-9);
        let below = f.verts.iter().all(|&v| m.verts[v].dot(n) <= 0.1 / Vec3::new(0.3, -0.2, 1.0).len() + 1e-9);
        assert!(above || below, "face {fi} straddles the plane");
        assert_eq!(f.has_tag("up"), above && !below || (above && below && m.face_normal(fi).dot(n) < 0.0));
    }
    // A plane through a box face changes nothing but the tags.
    let b = make_box(1.0, 1.0, 1.0, 1);
    let (m, _) = knife_plane(&b, Vec3::Z, 0.5, Some("up"), Some("down"), 2).expect("knife on face");
    assert_solid("box knife", &m);
    assert_eq!(m.faces.len(), 6);
    assert!(m.faces.iter().all(|f| f.has_tag("down")));
    // A plane missing the part.
    let (m, _) = knife_plane(&b, Vec3::Z, 3.0, Some("up"), Some("down"), 2).expect("knife miss");
    assert_eq!(m.faces.len(), 6);
    // A plane between two separate bodies of one part cuts neither; through one of them it cuts that one.
    let mut two = make_box(1.0, 1.0, 1.0, 1);
    let mut up = make_box(1.0, 1.0, 1.0, 1);
    up.verts.iter_mut().for_each(|v| v.z += 2.0);
    two.append_mesh(&up);
    let (m, _) = knife_plane(&two, Vec3::Z, 1.0, Some("up"), Some("down"), 2).expect("knife between bodies");
    assert_eq!(m.faces.len(), 12);
    assert_eq!(m.faces.iter().filter(|f| f.has_tag("up")).count(), 6);
    let (m, _) = knife_plane(&two, Vec3::Z, 2.0, None, None, 2).expect("knife one of two bodies");
    assert_eq!(m.faces.len(), 16);
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next()
    }
}

#[test]
fn random_outlines_planes_and_tools() {
    let mut rng = Lcg(0x5eed);
    let shapes: Vec<(&str, PolyMesh)> = vec![
        ("sphere", make_sphere(1.0, 40, 20, 1)),
        ("cyl", make_cylinder(0.8, 2.0, 24, 1)),
        ("box", make_box(1.6, 1.2, 1.0, 1)),
        ("hull", hull()),
    ];
    let dirs = [Vec3::Z, -Vec3::Y, Vec3::X, Vec3::new(0.3, -0.5, 0.8), -Vec3::Z];
    for case in 0..60 {
        let (name, shape) = &shapes[case % shapes.len()];
        let d = dirs[(case / shapes.len()) % dirs.len()];
        let through = case % 3 == 0;
        // A star-shaped outline (concave) of random size around a random centre.
        let n = 5 + (case % 9);
        let (cx, cy) = (rng.range(-0.4, 0.4), rng.range(-0.4, 0.4));
        let r0 = rng.range(0.15, 0.6);
        let o: Vec<(f64, f64)> = (0..2 * n)
            .map(|i| {
                let a = PI * i as f64 / n as f64 + rng.range(0.0, 0.2);
                let r = if i % 2 == 0 { r0 } else { r0 * rng.range(0.4, 0.9) };
                (cx + r * a.fcos(), cy + r * a.fsin())
            })
            .collect();
        let what = format!("case {case}: {name} dir={d:?} through={through}");
        let (m, _) = imprint_outlines(shape, std::slice::from_ref(&o), &ImprintOptions { dir: d, tag: "panel".into(), through }, 2)
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_solid(&what, &m);
        assert_same_volume(&what, shape, &m);
        if !through {
            let (_, _, dd) = projection_frame(d).unwrap();
            let proj = projected_tag_area(&m, "panel", dd);
            assert!(proj <= poly_area(&o) + 1e-9, "{what}: projected tag area {proj} exceeds outline {}", poly_area(&o));
        }
        // A random plane through the same shape.
        let nrm = Vec3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0));
        let off = rng.range(-0.3, 0.3);
        let (k, _) = knife_plane(shape, nrm, off, Some("up"), Some("down"), 2).unwrap_or_else(|e| panic!("{what} knife: {e}"));
        assert_solid(&format!("{what} knife"), &k);
        assert_same_volume(&format!("{what} knife"), shape, &k);
    }
    // Random tools pressed into a sphere.
    let ball = make_sphere(1.0, 40, 20, 1);
    for case in 0..12 {
        let mut tool = if case % 2 == 0 { make_box(0.7, 0.5, 0.6, 1) } else { make_cylinder(0.3, 1.0, 20, 1) };
        tool.rotate_deg(rng.range(0.0, 90.0), rng.range(0.0, 90.0), rng.range(0.0, 90.0));
        let dirv = Vec3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)).normalized();
        tool.translate(dirv * 1.0);
        let what = format!("tool case {case}");
        let (m, _) = imprint_solid(&ball, &tool, "dent", 2).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_solid(&what, &m);
        assert_same_volume(&what, &ball, &m);
        assert!(tag_area(&m, "dent") > 0.0, "{what}: nothing tagged");
    }
}

#[test]
fn bad_outlines_are_rejected() {
    let b = make_box(1.0, 1.0, 1.0, 1);
    let bowtie = vec![(0.0, 0.0), (0.3, 0.3), (0.3, 0.0), (0.0, 0.3)];
    let e = imprint_outlines(&b, &[bowtie], &opts(Vec3::Z, false), 2).unwrap_err();
    assert!(e.contains("crosses itself"), "{e}");
    let e = imprint_outlines(&b, &[vec![(0.0, 0.0), (0.1, 0.0)]], &opts(Vec3::Z, false), 2).unwrap_err();
    assert!(e.contains("at least 3"), "{e}");
    let e = imprint_outlines(&b, &[vec![(0.0, 0.0), (0.1, 0.0), (0.2, 0.0)]], &opts(Vec3::Z, false), 2).unwrap_err();
    assert!(e.contains("no area"), "{e}");
    let e = imprint_outlines(&b, &[vec![(-0.2, -0.2), (0.2, -0.2), (0.2, 0.2)]], &opts(Vec3::ZERO, false), 2).unwrap_err();
    assert!(e.contains("dir"), "{e}");
    // Outline edge exactly along a side face: coplanar cut.
    let e = imprint_outlines(&b, &[vec![(-0.5, -0.2), (0.2, -0.2), (0.2, 0.2), (-0.5, 0.2)]], &opts(Vec3::Z, false), 2).unwrap_err();
    assert!(e.contains("coplanar"), "{e}");
}
