//! Panel-line grooves in Marmor-Pipe: several paths per call, grooves over grooves, sharp
//! corners, top-edge bevels and the wall / floor tags.

use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, spec_topic, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn assert_solid(name: &str, m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid() && inv.boundary_edges == 0, "{name}: {inv:?}");
    assert!(!has_self_intersections(m), "{name}: self-intersecting");
}

#[test]
fn crossing_grooves_grids_and_corners_in_scripts() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
C = [(0.5*cos(2*pi*i/40), 0.5*sin(2*pi*i/40)) for i in range(40)]
two = sphere(1, segs=48) | groove(C, 0.04, 0.02, profile="u", dir=(0,0,-1)) | groove([(-0.9,0.1),(0.9,0.12)], 0.03, 0.015, closed=false, dir=(0,0,-1))
one = sphere(1, segs=48) | groove([C, [(-0.9,0.1),(0.9,0.12)]], 0.04, 0.02, profile="u", dir=(0,0,-1))
flags = sphere(1, segs=48) | groove([C, [(-0.9,0.1),(0.9,0.12)]], 0.04, 0.02, closed=[true, false])
grid = sphere(1, segs=48) | groove([[(-0.6, 0.3*i - 0.3), (0.6, 0.3*i - 0.3)] for i in range(3)], 0.03, 0.015) | groove([[(0.3*i - 0.3, -0.6), (0.3*i - 0.3, 0.6)] for i in range(3)], 0.03, 0.015)
S = [(0.5*k - 1.5, [((1 - 0.15*(0.5*k-1.5)*(0.5*k-1.5)) * 1.2 * cos(2*pi*i/32), (1 - 0.15*(0.5*k-1.5)*(0.5*k-1.5)) * 0.7 * sin(2*pi*i/32)) for i in range(32)]) for k in range(7)]
hull = loft(S) | groove([[(-1.0, 0.6*i - 0.6), (1.0, 0.6*i - 0.6)] for i in range(3)], 0.03, 0.015, profile="u", dir="front") | groove([[(0.5*i - 0.5, -1.2), (0.5*i - 0.5, 1.2)] for i in range(3)], 0.03, 0.015, profile="u", dir="front")
sq = sphere(1, segs=48) | groove([(-0.4,-0.4),(0.4,-0.4),(0.4,0.4),(-0.4,0.4)], 0.08, 0.03, profile="square")
plate = box(2, 2, 0.4) | groove([[(-0.9, 0), (0.9, 0)], [(0, -0.9), (0, 0.9)]], 0.12, 0.06, profile="square", edge_bevel=0.02, edge_segs=3) | mat("dark", color=(0.1, 0.1, 0.1), faces="groove_floor")
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    for name in ["two", "one", "flags", "grid", "hull", "sq", "plate"] {
        assert_solid(name, part(&s, name));
    }
    assert!(obs.text.contains("groove: 2 path(s)"), "{}", obs.text);
    assert!(obs.text.contains("(boolean gave "), "{}", obs.text);
    let plate = part(&s, "plate");
    let floor: Vec<_> = plate.faces.iter().filter(|f| f.has_tag("groove_floor")).collect();
    assert!(!floor.is_empty());
    let dark = floor[0].mat_id;
    assert!(floor.iter().all(|f| f.mat_id == dark));
    assert!(plate.faces.iter().filter(|f| !f.has_tag("groove_floor")).all(|f| f.mat_id != dark));
    assert!(plate.faces.iter().any(|f| f.has_tag("groove_bevel")));
    assert!(plate.faces.iter().any(|f| f.has_tag("groove_wall")));
}

/// U grooves no deeper than half their width on a faceted lofted hull, for every ring size from
/// 24 to 64 points. The cutter's rim points used to lie exactly in the hull's facets, which left
/// the seam as a chain of zero-area slivers; 18 of these sizes (N = 25, 27, 29, 30, 32, ...)
/// folded and were refused under strict. With the rims fixed, the middle groove (its path runs
/// along the ring at z = 0) still folded at N = 32 and 37: the exact kernel's sliver flips split a
/// triangle at a seam point lying a hair beyond its edge.
#[test]
fn u_grooves_on_a_lofted_hull_at_every_ring_size() {
    for n in 24..=64 {
        let mut s = strict();
        let src = format!(
            r#"
N = {n}
S = [(0.5*k - 1.5, [((1 - 0.15*(0.5*k-1.5)*(0.5*k-1.5)) * 1.2 * cos(2*pi*i/N), (1 - 0.15*(0.5*k-1.5)*(0.5*k-1.5)) * 0.7 * sin(2*pi*i/N)) for i in range(N)]) for k in range(7)]
h = loft(S, exact=true) | groove([[(-1.0, 0.6*i - 0.6), (1.0, 0.6*i - 0.6)] for i in range(3)], 0.03, 0.015, profile="u", dir="front")
"#
        );
        let obs = eval_script(&mut s, Dialect::Pipe, &src).unwrap_or_else(|e| panic!("N={n}: {e}"));
        assert!(obs.ok, "N={n}: {}", obs.text);
        let h = part(&s, "h");
        assert_solid(&format!("hull N={n}"), h);
        // The old cutter left 57 to 88 zero-area faces along the rims at most sizes; one or two
        // remain at a few sizes (N = 27, 35) from the crossing points themselves.
        let inv = MeshInvariants::compute(h);
        assert!(inv.degenerate_faces <= 2, "N={n}: {} zero-area faces along the groove rims", inv.degenerate_faces);
    }
}

/// The same hull with bevelled groove edges (the bevel's outer point used to lie in the facets too).
#[test]
fn bevelled_grooves_on_a_lofted_hull() {
    // Ring sizes where the old cutter failed (29) or left zero-area faces.
    for n in [28, 29, 30, 40, 41, 45, 49, 51, 62] {
        let mut s = strict();
        let src = format!(
            r#"
N = {n}
S = [(0.5*k - 1.5, [((1 - 0.15*(0.5*k-1.5)*(0.5*k-1.5)) * 1.2 * cos(2*pi*i/N), (1 - 0.15*(0.5*k-1.5)*(0.5*k-1.5)) * 0.7 * sin(2*pi*i/N)) for i in range(N)]) for k in range(7)]
h = loft(S, exact=true) | groove([[(-1.0, 0.6*i - 0.6), (1.0, 0.6*i - 0.6)] for i in range(3)], 0.06, 0.03, profile="square", edge_bevel=0.01, edge_segs=3, dir="front")
"#
        );
        let obs = eval_script(&mut s, Dialect::Pipe, &src).unwrap_or_else(|e| panic!("N={n}: {e}"));
        assert!(obs.ok, "N={n}: {}", obs.text);
        let h = part(&s, "h");
        assert_solid(&format!("bevelled hull N={n}"), h);
        assert_eq!(MeshInvariants::compute(h).degenerate_faces, 0, "N={n}: zero-area faces along the groove rims");
    }
}

#[test]
fn groove_option_errors() {
    for (src, want) in [
        ("box(2,2,2) | groove([(-1.5, 0), (1.5, 0)], 0.2, 0.1, edge_segs=0)", "edge_segs must be"),
        ("box(2,2,2) | groove([(-1.5, 0), (1.5, 0)], 0.2, 0.1, edge_bevel=0.5)", "edge_bevel is too large"),
        ("box(2,2,2) | groove([[(-1.5, 0), (1.5, 0)], [(0, -1.5), (0, 1.5)]], 0.2, 0.1, closed=[false])", "one per path"),
        ("sphere(1, segs=48) | groove([(-0.6,-0.05),(0.5,0),(-0.6,0.05)], 0.04, 0.02, closed=false)", "sharper than"),
    ] {
        let mut s = strict();
        let r = eval_script(&mut s, Dialect::Pipe, &format!("x = {src}"));
        let text = match r {
            Ok(o) => {
                assert!(!o.ok, "{src} should fail");
                o.text
            }
            Err(e) => e,
        };
        assert!(text.contains(want), "{src}: expected '{want}' in {text}");
    }
}

#[test]
fn topic_describes_panel_lines() {
    let t = spec_topic("topo").unwrap();
    for w in ["edge_bevel", "groove_floor", "one flag per path"] {
        assert!(t.contains(w), "topic lacks {w}");
    }
}
