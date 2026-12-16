//! Open cut lines (parity backlog E2): scored lines (open knife), connect path, connect vertex
//! pairs. The exact kernel's open constraint chains (slits) are exercised through them.

use marmor_core::boolean::has_self_intersections;
use marmor_core::groove::{groove_edges, groove_outlines, GrooveOptions, GrooveProfile};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::{make_box, make_cylinder, make_sphere};
use marmor_core::score::{connect_path, connect_verts, score_lines, ScoreOptions};
use marmor_core::selection::VertSelector;

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid() && inv.boundary_edges == 0, "{inv:?}");
    assert!(!has_self_intersections(m));
}

fn opts(dir: Vec3, through: bool) -> ScoreOptions {
    ScoreOptions { dir, tag: "score".into(), through }
}

/// Faces with a tag, as (centroid, normal).
fn tagged(m: &PolyMesh, tag: &str) -> Vec<(Vec3, Vec3)> {
    (0..m.faces.len()).filter(|&f| m.faces[f].has_tag(tag)).map(|f| (m.face_centroid(f), m.face_normal(f))).collect()
}

fn has_vert(m: &PolyMesh, p: Vec3) -> bool {
    m.verts.iter().any(|v| (*v - p).len() < 1e-9)
}

#[test]
fn line_across_the_top_splits_only_the_visible_face() {
    let b = make_box(2.0, 2.0, 2.0, 0);
    let (m, st) = score_lines(&b, &[vec![(-2.0, 0.0), (2.0, 0.0)]], &opts(Vec3::Z, false), 1).unwrap();
    assert_solid(&m);
    assert!((m.signed_volume() - 8.0).abs() < 1e-9);
    assert_eq!(m.faces.len(), 7, "only the top face is split");
    assert_eq!(m.verts.len(), 10);
    assert_eq!(st.scored_edges, 1);
    assert_eq!(st.links, 0);
    // Walking along +X seen from above, +Y is on the left.
    let l = tagged(&m, "score_l");
    let r = tagged(&m, "score_r");
    assert_eq!((l.len(), r.len()), (1, 1));
    assert!(l[0].0.y > 0.4 && l[0].1.z > 0.99);
    assert!(r[0].0.y < -0.4 && r[0].1.z > 0.99);

    // through=true scores the ring all around (top, bottom and both X sides).
    let (t, st) = score_lines(&b, &[vec![(-2.0, 0.0), (2.0, 0.0)]], &opts(Vec3::Z, true), 1).unwrap();
    assert_solid(&t);
    assert_eq!(t.faces.len(), 10);
    assert_eq!(t.verts.len(), 12);
    assert_eq!(st.scored_edges, 4);
}

#[test]
fn slit_ending_inside_a_face_keeps_its_ends() {
    let b = make_box(2.0, 2.0, 2.0, 0);
    let (m, st) = score_lines(&b, &[vec![(-0.5, 0.0), (0.5, 0.0)]], &opts(Vec3::Z, false), 1).unwrap();
    assert_solid(&m);
    assert!((m.signed_volume() - 8.0).abs() < 1e-9);
    assert!(has_vert(&m, Vec3::new(-0.5, 0.0, 1.0)) && has_vert(&m, Vec3::new(0.5, 0.0, 1.0)));
    assert_eq!(st.links, 2, "each end is linked to a corner");
    assert!(st.scored_edges >= 1);
    // Every face of the result is a simple polygon on the top or an untouched side.
    for f in 0..m.faces.len() {
        assert!(m.face_area(f) > 1e-6);
    }

    // A bent line with one end inside the face and one past the rim.
    let (m2, st2) = score_lines(&b, &[vec![(-2.0, 0.5), (0.0, 0.5), (0.3, -0.2)]], &opts(Vec3::Z, false), 1).unwrap();
    assert_solid(&m2);
    assert!(has_vert(&m2, Vec3::new(0.0, 0.5, 1.0)) && has_vert(&m2, Vec3::new(0.3, -0.2, 1.0)));
    assert_eq!(st2.links, 1);
    assert!(st2.scored_edges >= 2);
}

#[test]
fn line_between_two_corners_adds_no_vertex() {
    let b = make_box(2.0, 2.0, 2.0, 0);
    let (m, st) = score_lines(&b, &[vec![(-1.0, -1.0), (1.0, 1.0)]], &opts(Vec3::Z, false), 1).unwrap();
    assert_solid(&m);
    assert_eq!(m.verts.len(), 8);
    assert_eq!(m.faces.len(), 7);
    assert_eq!(st.scored_edges, 1);
    // Ending on an edge (not a corner) also works and adds just the edge points.
    let (e, _) = score_lines(&b, &[vec![(-1.0, 0.0), (1.0, 0.0)]], &opts(Vec3::Z, false), 1).unwrap();
    assert_solid(&e);
    assert_eq!(e.faces.len(), 7);
    assert!(has_vert(&e, Vec3::new(1.0, 0.0, 1.0)) && has_vert(&e, Vec3::new(-1.0, 0.0, 1.0)));
}

#[test]
fn lines_on_curved_parts() {
    let s = make_sphere(1.0, 24, 12, 0);
    let v0 = s.signed_volume();
    let (m, st) = score_lines(&s, &[vec![(-2.0, 0.1), (2.0, 0.1)]], &opts(Vec3::Z, false), 1).unwrap();
    assert_solid(&m);
    assert!((m.signed_volume() - v0).abs() < 1e-9 * v0);
    assert!(st.scored_edges >= 12, "{st:?}");
    // Only the upper half is scored.
    for (c, _) in tagged(&m, "score_l").iter().chain(tagged(&m, "score_r").iter()) {
        assert!(c.z > -1e-9);
    }
    // Side of a cylinder, seen from the front: an S-shaped line ending inside faces.
    let c = make_cylinder(1.0, 2.0, 32, 0);
    let (mc, stc) =
        score_lines(&c, &[vec![(-0.6, -0.4), (-0.2, 0.3), (0.2, -0.3), (0.6, 0.4)]], &opts(Vec3::new(0.0, -1.0, 0.0), false), 1).unwrap();
    assert_solid(&mc);
    assert!((mc.signed_volume() - c.signed_volume()).abs() < 1e-9);
    assert_eq!(stc.links, 2);
}

#[test]
fn connect_path_over_an_edge() {
    let b = make_box(2.0, 2.0, 2.0, 0);
    let pts = [Vec3::new(-0.5, 0.0, 1.0), Vec3::new(0.5, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.5), Vec3::new(1.0, 0.5, -0.5)];
    let (m, st) = connect_path(&b, &pts, "path", 1).unwrap();
    assert_solid(&m);
    assert!((m.signed_volume() - 8.0).abs() < 1e-9);
    // The ends and the bend are vertices; (0.5, 0, 1) lies on a straight run and is dissolved.
    for p in [pts[0], pts[2], pts[3]] {
        assert!(has_vert(&m, p), "path point {p:?} is a vertex");
    }
    assert!(has_vert(&m, Vec3::new(1.0, 0.0, 1.0)), "the path crosses the top edge at x = 1");
    assert!(st.scored_edges >= 3, "{st:?}");
    // From vertex to vertex across a face: one diagonal, nothing else.
    let (d, st) = connect_path(&b, &[Vec3::new(-1.0, -1.0, 1.0), Vec3::new(1.0, 1.0, 1.0)], "diag", 1).unwrap();
    assert_solid(&d);
    assert_eq!((d.verts.len(), d.faces.len(), st.scored_edges), (8, 7, 1));
    // Points off the surface are refused.
    assert!(connect_path(&b, &[Vec3::new(0.0, 0.0, 3.0), Vec3::new(0.0, 1.0, 1.0)], "x", 1).unwrap_err().contains("away from the surface"));
}

fn gopts(width: f64, depth: f64, profile: GrooveProfile) -> GrooveOptions {
    GrooveOptions::new(width, depth, profile, "groove")
}

#[test]
fn grooves_on_flat_faces() {
    let b = make_box(2.0, 2.0, 2.0, 0);
    // Straight V groove right across the top: removed volume = triangle area * length.
    let (m, st) = groove_outlines(&b, &[vec![(-1.5, 0.0), (1.5, 0.0)]], Vec3::Z, false, &gopts(0.2, 0.1, GrooveProfile::V), 1).unwrap();
    assert_solid(&m);
    assert!((st.removed_volume - 0.5 * 0.2 * 0.1 * 2.0).abs() < 1e-9, "{st:?}");
    assert!(st.tagged_faces >= 2);
    // Square groove: width * depth * length.
    let (sq, st) = groove_outlines(&b, &[vec![(-1.5, 0.3), (1.5, 0.3)]], Vec3::Z, false, &gopts(0.2, 0.1, GrooveProfile::Square), 1).unwrap();
    assert_solid(&sq);
    assert!((st.removed_volume - 0.2 * 0.1 * 2.0).abs() < 1e-9, "{st:?}");
    // Closed square outline inside the top face: a ring channel with mitred corners.
    let ring = vec![(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)];
    let (r, st) = groove_outlines(&b, &[ring], Vec3::Z, true, &gopts(0.1, 0.05, GrooveProfile::Square), 1).unwrap();
    assert_solid(&r);
    // Centre line length 4, cross-section 0.1 x 0.05.
    assert!((st.removed_volume - 4.0 * 0.1 * 0.05).abs() < 1e-9, "{st:?}");
    assert_eq!(MeshInvariants::compute(&r).genus, 0);
    // A U groove removes between the V and the square.
    let (_, su) = groove_outlines(&b, &[vec![(-1.5, 0.0), (1.5, 0.0)]], Vec3::Z, false, &gopts(0.2, 0.1, GrooveProfile::U), 1).unwrap();
    assert!(su.removed_volume > 0.5 * 0.2 * 0.1 * 2.0 && su.removed_volume < 0.2 * 0.1 * 2.0, "{su:?}");
}

#[test]
fn grooves_on_curved_faces() {
    // Around a cylinder along a loop of edges (after a loop cut): a ring groove.
    let c = make_cylinder(1.0, 2.0, 32, 0);
    let (lc, _) = marmor_core::loop_tools::loop_cut(
        &c,
        &marmor_core::selector::EdgeSelector::parse_simple("nearest((1, 0, 0))").unwrap(),
        marmor_core::loop_tools::LoopCutOpts::default(),
        1,
    )
    .unwrap();
    let sel = marmor_core::selector::EdgeSelector::parse_simple("loop((1, 0.05, 0))").unwrap();
    let (g, st) = groove_edges(&lc, &sel, &gopts(0.1, 0.05, GrooveProfile::V), 2).unwrap();
    assert_solid(&g);
    assert_eq!(st.paths, 1);
    // About 2*pi*r * cross-section (the polygon's perimeter is a bit shorter).
    let expect = 2.0 * std::f64::consts::PI * 0.5 * 0.1 * 0.05;
    assert!((st.removed_volume - expect).abs() < 0.05 * expect, "{st:?} vs {expect}");
    // Over a sphere, seen from the top: the projected line is resampled to follow the surface.
    let s = make_sphere(1.0, 32, 16, 0);
    let (gs, st) = groove_outlines(&s, &[vec![(-0.6, 0.0), (0.6, 0.0)]], Vec3::Z, false, &gopts(0.08, 0.04, GrooveProfile::U), 1).unwrap();
    assert_solid(&gs);
    assert!(st.points > 4, "{st:?}");
    // Misses are refused.
    assert!(groove_outlines(&b_box(), &[vec![(3.0, 3.0), (4.0, 3.0)]], Vec3::Z, false, &gopts(0.1, 0.1, GrooveProfile::V), 1)
        .unwrap_err()
        .contains("misses"));
}

fn b_box() -> PolyMesh {
    make_box(2.0, 2.0, 2.0, 0)
}

#[test]
fn connect_vertex_pairs() {
    let b = make_box(2.0, 2.0, 2.0, 0);
    let sel = VertSelector::parse_simple("nearest((1, 1, 1)) or nearest((-1, -1, 1))").unwrap();
    let (m, n) = connect_verts(&b, &sel, 1).unwrap();
    assert_solid(&m);
    assert_eq!(n, 1);
    assert_eq!(m.faces.len(), 7);
    // Adjacent corners only: nothing to connect.
    let adj = VertSelector::parse_simple("nearest((1, 1, 1)) or nearest((-1, 1, 1))").unwrap();
    assert!(connect_verts(&b, &adj, 1).unwrap_err().contains("no face holds"));
}
