//! Two parts cut from one surface share it exactly: `hull = skin | cut(groove)` and
//! `pad = block | cut(skin)` meet flush, with no point of one part inside the other.
//!
//! The boolean's coplanar clean-up used to take faces within about 0.08 degrees for one plane and
//! move new points across the crease between them. Neighbouring faces of a fine loft meet at
//! less than that, so the faces around a moved point left the skin, differently in each part:
//! an artist's hull and latch pad overlapped by 0.03 mm and lint called the pair intersecting.

use marmor_core::bvh::TriBvh;
use marmor_core::math::Vec3;
use marmor_core::{ContactKind, LintOptions, PolyMesh, Scene};
use marmor_lang::{eval_script, Dialect};

fn build(code: &str) -> Scene {
    let mut scene = Scene::new();
    let obs = eval_script(&mut scene, Dialect::Pipe, code).expect("script failed");
    assert!(obs.ok, "script not ok:\n{}", obs.text);
    scene
}

/// How far the faces of `part` that lie on `skin` stray from it: for every triangle whose three
/// corners are on the skin (within `on_tol`, and which faces along it), the largest distance from
/// the skin of its centroid and edge midpoints. A triangle spanning two skin faces that meet at a
/// crease has its corners on the skin but its middle off it. Returns the worst distance, the
/// number of triangles checked and the worst triangle.
fn off_skin(part: &PolyMesh, skin: &PolyMesh, on_tol: f64) -> (f64, usize, [Vec3; 3]) {
    let bvh = TriBvh::build(skin);
    let dist = |q| bvh.closest_point(q).map_or(f64::INFINITY, |h| h.dist);
    let (mut worst, mut checked, mut at) = (0.0f64, 0usize, [Vec3::ZERO; 3]);
    for fi in 0..part.faces.len() {
        let n = part.face_normal(fi);
        for [a, b, c] in part.triangulate_face(fi) {
            let p = [part.verts[a], part.verts[b], part.verts[c]];
            let on = |q| bvh.closest_point(q).is_some_and(|h| h.dist <= on_tol && h.normal.dot(n).abs() > 0.99);
            if !p.iter().all(|&q| on(q)) {
                continue;
            }
            checked += 1;
            let samples = [(p[0] + p[1] + p[2]) * (1.0 / 3.0), (p[0] + p[1]) * 0.5, (p[1] + p[2]) * 0.5, (p[2] + p[0]) * 0.5];
            for q in samples {
                if dist(q) > worst {
                    (worst, at) = (dist(q), p);
                }
            }
        }
    }
    (worst, checked, at)
}

/// Build `code` (which defines `_skin`, `hull` and `pad`), then check that both parts keep the
/// skin exactly where they lie on it and that lint calls the pair flush contact.
fn assert_shared_surface(name: &str, code: &str) {
    let scene = build(code);
    let skin_code: String = code.lines().filter(|l| !l.starts_with("hull") && !l.starts_with("pad")).chain(["skin = _skin"]).collect::<Vec<_>>().join("\n");
    let skin_scene = build(&skin_code);
    let skin = skin_scene.get_part("skin").expect("skin");
    let size = skin.aabb().size().len();
    // Points count as on the skin within 1e-9 of its size. The surfaces may differ by 1e-7 of it:
    // the fast kernel welds crossing points closer than 1e-6 of the operands' extent, which can
    // put a seam point a hair across a crease (a subdivided box: 4e-8). The old clean-up moved
    // points across loft creases by 2e-6 to 2e-5 of the size.
    for part in ["hull", "pad"] {
        let mesh = scene.get_part(part).expect(part);
        let (worst, checked, at) = off_skin(mesh, skin, 1e-9 * size);
        assert!(checked > 0, "{name}: no face of {part} lies on the skin");
        assert!(worst <= 1e-7 * size, "{name}: {part} leaves the skin by {worst:e} ({:e} of the size) over {checked} triangles on it, worst {at:?}", worst / size);
    }
    let report = scene.lint(LintOptions::default());
    let pair = report.contacts.iter().find(|c| (c.a == "hull" && c.b == "pad") || (c.a == "pad" && c.b == "hull"));
    let pair = pair.unwrap_or_else(|| panic!("{name}: no hull/pad contact in {:?}", report.contacts));
    assert_eq!(pair.kind, ContactKind::FlushContact, "{name}: {:?}", report.findings);
    assert_eq!(pair.min_distance, 0.0, "{name}");
    assert!(report.findings.iter().all(|f| f.code != "PART_INTERSECTION"), "{name}: {:?}", report.findings);
}

#[test]
fn loft_hull_and_pad_cut_from_one_loft_share_its_surface() {
    assert_shared_surface("loft (trimmed artist repro)", include_str!("fixtures/flush_loft_repro.marmor"));
}

#[test]
fn sphere_swept_and_subsurf_hulls_share_their_surface_with_a_pad() {
    let cases = [
        (
            "sphere",
            "_skin = sphere(50)\n\
             hull = _skin | cut(cyl(20.5, 20, at=(0, 0, 50)) | cut(cyl(19.5, 30, at=(0, 0, 50))))\n\
             pad = box(12, 8, 10, at=(14, 3, 49)) | cut(_skin)",
        ),
        (
            "sweep",
            "_skin = sweep([(-10, -5), (10, -5), (10, 5), (-10, 5)], bezier([(0, 0, 0), (30, 0, 3), (60, 0, 3), (90, 0, 0)], segs=300))\n\
             hull = _skin | cut(cyl(8.5, 20, at=(45, 0, 7)) | cut(cyl(7.5, 30, at=(45, 0, 7))))\n\
             pad = box(12, 8, 4, at=(52, 3, 7.5)) | cut(_skin)",
        ),
        (
            "subsurf",
            "_skin = box(40, 20, 10) | subsurf(3)\n\
             hull = _skin | cut(cyl(6.5, 20, at=(5, 0, 5)) | cut(cyl(5.5, 30, at=(5, 0, 5))))\n\
             pad = box(10, 6, 4, at=(9, 2, 5)) | cut(_skin)",
        ),
    ];
    for (name, code) in cases {
        assert_shared_surface(name, code);
    }
}

/// Lint steps in from a face's centroid by no more than half the triangle's inradius, so a sliver
/// on one part's flush face no longer lands in the part it only touches. A thin part that really
/// pokes into another, whose faces are slivers, is still an intersection.
#[test]
fn thin_parts_poking_into_a_box_are_still_intersecting() {
    let cases = [
        ("spike", "b = cone(0.01, 0, 2, segs=6) | move(0.3, 0.2, 0.4)"),
        ("blade", "b = box(0.002, 1, 2, at=(0.3, 0.2, 1.5))"),
        ("needle inside", "b = cyl(0.002, 1, segs=6) | move(0.3, 0.2, 0)"),
        ("wedge", "b = loft([(0.5, [(0, 0), (0.6, 0.001), (0.6, -0.001)]), (2, [(0, 0), (0.6, 0.001), (0.6, -0.001)])])"),
    ];
    for (name, b) in cases {
        let scene = build(&format!("a = box(2, 2, 2)\n{b}"));
        let report = scene.lint(LintOptions::default());
        assert_eq!(report.contacts.len(), 1, "{name}");
        assert_eq!(report.contacts[0].kind, ContactKind::Intersecting, "{name}");
        assert!(report.findings.iter().any(|f| f.code == "PART_INTERSECTION"), "{name}: {:?}", report.findings);
    }
}
