//! A bevelled edge that ends on a slanted face.
//!
//! The edge-by-edge rebuild once ended such an edge square to it, 90 degrees round the vertex.
//! Where the end face met the edge at an acute angle, that point lay past the end face's edge
//! and the band folded over it. `box(4,1,0.3)` with one end cut 7.5 or 20 degrees off square
//! then failed at every width ("does not fit ... even when reduced to 5%"); at an obtuse end
//! it ended with an extra corner. Blender's Bevel ends the band where its offset lines meet
//! the two edges next to it, so the band's end lies in the end face. Marmor now does the same,
//! and the result matches Blender 5.1 vertex for vertex.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str, name: &str) -> (PolyMesh, Vec<String>) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    (PolyMesh::clone(s.get_part(name).expect("part")), obs.warnings)
}

/// The end plane of `cut(box(2, 12, 4) | rot(0, 0, a) | move(cx, 0, 0))` that faces the part:
/// (normal, offset) with `normal . p = offset`.
fn end_plane(a_deg: f64, cx: f64) -> (Vec3, f64) {
    let a = a_deg.to_radians();
    let n = Vec3::new(a.fcos(), a.fsin(), 0.0);
    // The cutter's face towards the part is 1 from its centre, on the side of x = 0.
    let side = if cx < 0.0 { 1.0 } else { -1.0 };
    let n = n * side;
    (n, n.dot(Vec3::new(cx, 0.0, 0.0)) + 1.0)
}

/// A warning that the bevel did not get its full width somewhere (clamped, or a chain left
/// sharp). (A note about flat edges in the selection, left sharp by the angle limit, is not one.)
fn full_width_lost(w: &str) -> bool {
    w.contains("clamped") || (w.contains("left sharp") && !w.contains("flatter than"))
}

/// Checks a valid solid without a clamp, and that every vertex of the bevel band near each end
/// plane lies on it.
fn check(src: &str, planes: &[(Vec3, f64)], vol_in: f64) {
    let (m, warnings) = run(src, "r");
    let inv = MeshInvariants::compute(&m);
    assert!(inv.is_valid_solid() && inv.boundary_edges == 0, "{src}: not a clean solid");
    assert!(inv.signed_volume > 0.0 && inv.signed_volume < vol_in, "{src}: volume {} (part {vol_in})", inv.signed_volume);
    assert!(!warnings.iter().any(|w| full_width_lost(w)), "{src}: {warnings:?}");
    let mut ends = 0;
    for f in m.faces.iter().filter(|f| f.has_tag("bevel")) {
        for &v in &f.verts {
            let p = m.verts[v];
            for &(n, d) in planes {
                let off = n.dot(p) - d;
                if off.abs() < 0.12 {
                    ends += 1;
                    assert!(off.abs() < 1e-7, "{src}: band vertex {p:?} is {off:.3e} off the end plane");
                }
            }
        }
    }
    assert!(ends > 0, "{src}: the band does not reach an end plane");
}

fn slanted(a: f64) -> String {
    format!("b = box(4, 1, 0.3) | cut(box(2, 12, 4) | rot(0, 0, {a}) | move(-2.5, 0, 0))")
}

fn volume(src: &str) -> f64 {
    MeshInvariants::compute(&run(src, "b").0).signed_volume
}

#[test]
fn an_edge_ending_on_a_slanted_face_bevels_at_full_width_at_any_angle() {
    for step in -12..=12 {
        let a = 5.0 * f64::from(step);
        let base = slanted(a);
        let vol = volume(&base);
        let plane = end_plane(a, -2.5);
        for sel in ["y>0.49", "y<-0.49"] {
            for w in [0.02, 0.05, 0.1] {
                for segs in 1..=4 {
                    let src = format!("{base}\nr = b | bevel(\"boundary(top) and {sel}\", {w}, segs={segs})\n");
                    check(&src, &[plane], vol);
                }
            }
        }
    }
}

#[test]
fn the_slanted_end_matches_blender() {
    // Blender 5.1, bmesh.ops.bevel(offset=0.05, offset_type='OFFSET', profile=0.5,
    // affect='EDGES') on the same part (scratch script bl_slant.py): every vertex.
    let cases: [(f64, &str, usize, &[[f64; 3]]); 4] = [
        (20.0, "y>0.49", 2, &[
            [-1.253837, -0.5, -0.15], [2.0, -0.5, -0.15], [-1.253837, -0.5, 0.15], [2.0, -0.5, 0.15],
            [-1.617807, 0.5, -0.15], [2.0, 0.5, -0.15], [-1.599609, 0.45, 0.15], [-1.617807, 0.5, 0.1],
            [-1.612477, 0.485355, 0.135355], [2.0, 0.5, 0.1], [2.0, 0.45, 0.15], [2.0, 0.485355, 0.135355],
        ]),
        (20.0, "y<-0.49", 3, &[
            [-1.253837, -0.5, -0.15], [2.0, -0.5, -0.15], [-1.617807, 0.5, -0.15], [2.0, 0.5, -0.15],
            [-1.617807, 0.5, 0.15], [2.0, 0.5, 0.15], [-1.253837, -0.5, 0.1], [-1.272036, -0.45, 0.15],
            [-1.256275, -0.493301, 0.125], [-1.262936, -0.475, 0.143301], [2.0, -0.45, 0.15], [2.0, -0.5, 0.1],
            [2.0, -0.475, 0.143301], [2.0, -0.493301, 0.125],
        ]),
        (-40.0, "y>0.49", 1, &[
            [-1.614143, -0.5, -0.15], [2.0, -0.5, -0.15], [-1.614143, -0.5, 0.15], [2.0, -0.5, 0.15],
            [-0.775043, 0.5, -0.15], [2.0, 0.5, -0.15], [-0.816998, 0.45, 0.15], [-0.775043, 0.5, 0.1],
            [2.0, 0.5, 0.1], [2.0, 0.45, 0.15],
        ]),
        (60.0, "y>0.49", 2, &[
            [0.366025, -0.5, -0.15], [2.0, -0.5, -0.15], [0.366025, -0.5, 0.15], [2.0, -0.5, 0.15],
            [-1.366025, 0.5, -0.15], [2.0, 0.5, -0.15], [-1.279423, 0.45, 0.15], [-1.366025, 0.5, 0.1],
            [-1.34066, 0.485355, 0.135355], [2.0, 0.5, 0.1], [2.0, 0.45, 0.15], [2.0, 0.485355, 0.135355],
        ]),
    ];
    for (a, sel, segs, blender) in cases {
        let src = format!("{}\nr = b | bevel(\"boundary(top) and {sel}\", 0.05, segs={segs})\n", slanted(a));
        let (m, _) = run(&src, "r");
        assert_eq!(m.verts.len(), blender.len(), "{src}: vertex count");
        let bl: Vec<Vec3> = blender.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
        let nearest = |p: Vec3, set: &[Vec3]| set.iter().map(|q| (*q - p).len()).fold(f64::INFINITY, f64::fmin);
        for &p in &m.verts {
            assert!(nearest(p, &bl) < 2e-6, "{src}: Marmor vertex {p:?} is not Blender's");
        }
        for &q in &bl {
            assert!(nearest(q, &m.verts) < 2e-6, "{src}: Blender vertex {q:?} is missing");
        }
    }
}

#[test]
fn edges_starting_on_or_running_between_slanted_faces_bevel_at_full_width() {
    for a in [-20.0, -7.5, 7.5, 20.0] {
        // The slanted face at the edge's other end (+x).
        let start = format!("b = box(4, 1, 0.3) | cut(box(2, 12, 4) | rot(0, 0, {a}) | move(2.5, 0, 0))");
        let vol = volume(&start);
        for sel in ["y>0.49", "y<-0.49"] {
            check(&format!("{start}\nr = b | bevel(\"boundary(top) and {sel}\", 0.05, segs=2)\n"), &[end_plane(a, 2.5)], vol);
        }
        // A parallelogram plate: slanted faces at both ends, one edge or both long top edges.
        let par = format!("{} | cut(box(2, 12, 4) | rot(0, 0, {a}) | move(2.5, 0, 0))", slanted(a));
        let vol = volume(&par);
        let planes = [end_plane(a, -2.5), end_plane(a, 2.5)];
        for sel in ["y>0.49", "y<-0.49", "(y>0.49 or y<-0.49)"] {
            check(&format!("{par}\nr = b | bevel(\"boundary(top) and {sel}\", 0.05, segs=3)\n"), &planes, vol);
        }
    }
}

#[test]
fn the_rails_of_a_clipped_strip_bevel_at_full_width() {
    // A swept strip clipped 7.5 degrees off square to its path (the clip face is x = 1): its two
    // top rails end on the clip face, or one edge short of it.
    let strip = "b = sweep([(0.4, 0), (0.4, 0.3), (-0.4, 0.3), (-0.4, 0)], [(5*cos(pi*i/12), 5*sin(pi*i/12), 0) for i in range(13)]) \
                 | intersect(box(6, 12, 2) | move(4, 0, 0))";
    let vol = volume(strip);
    let clip = (Vec3::new(-1.0, 0.0, 0.0), -1.0);
    for w in [0.02, 0.05, 0.1] {
        check(&format!("{strip}\nr = b | bevel(\"z>0.29 and not boundary(left)\", {w}, segs=2)\n"), &[clip], vol);
        let (m, warnings) = run(&format!("{strip}\nr = b | bevel(\"z>0.29 and x>1.001\", {w}, segs=2)\n"), "r");
        let inv = MeshInvariants::compute(&m);
        assert!(inv.is_valid_solid() && inv.signed_volume < vol, "rails one edge short, w={w}");
        assert!(!warnings.iter().any(|w| full_width_lost(w)), "rails one edge short, w={w}: {warnings:?}");
    }
}
