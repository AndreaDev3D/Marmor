//! Open imprint lines that end exactly on a vertex of the part (a hull corner, a knife seam
//! point). The exact kernel breaks ties by shifting the line a few grid steps, which put such an
//! end just inside a triangle at no distance from the vertex; with no rim point left to join it
//! to, every exact attempt failed and the nudged retry left duplicate points 0.0006 to 0.003 mm
//! from the vertex (a later `shell` failed, a closed outline next to them came back as two
//! faces, several lines in one call could not be cut).

use marmor_core::fmath::Fmath;
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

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

fn shortest_edge(m: &PolyMesh) -> f64 {
    let mut best = f64::INFINITY;
    for f in &m.faces {
        let n = f.verts.len();
        for i in 0..n {
            best = best.fmin((m.verts[f.verts[i]] - m.verts[f.verts[(i + 1) % n]]).len());
        }
    }
    best
}

const HULL: &str = "convex_hull([(738,737,85), (580,600,835), (236,331,1128), (738,-737,85), (580,-600,835), (236,-331,1128), (-738,737,85), (-580,600,835), (-236,331,1128), (-738,-737,85), (-580,-600,835), (-236,-331,1128)], planar=true)";

/// A line from a hull corner to the point a knife left on an edge joins both: no new points, one
/// scored edge, no end link, and the part shells.
#[test]
fn a_line_from_corner_to_seam_point_adds_no_points() {
    let mut s = strict();
    let src = format!(
        r#"units("mm")
g = {HULL} | knife(normal=(0,1,0), offset=0)
f = g | imprint([(331,1128), (0,835)], dir="right", tag="rf", closed=false)
s = f | shell(14)
"#
    );
    let obs = eval_script(&mut s, Dialect::Pipe, &src).expect("script runs");
    assert!(obs.ok, "{}", obs.text);
    let (g, f) = (part(&s, "g"), part(&s, "f"));
    assert_eq!(f.verts.len(), g.verts.len(), "the line ends on existing points");
    assert_eq!(f.faces.len(), g.faces.len() + 1, "one face split in two");
    assert!(shortest_edge(f) > 1.0, "shortest edge {:e}", shortest_edge(f));
    assert!(obs.text.contains("1 scored edge(s);"), "{}", obs.text);
    assert_solid("shell", part(&s, "s"));
}

/// `connect()` along the same diagonal, from the corner to the seam point, joins both too.
#[test]
fn connect_from_corner_to_seam_point_adds_no_points() {
    let mut s = strict();
    let src = format!(
        r#"units("mm")
g = {HULL} | knife(normal=(0,1,0), offset=0)
f = g | connect([(236,331,1128), (580,0,835)], tag="rf")
s = f | shell(14)
"#
    );
    let obs = eval_script(&mut s, Dialect::Pipe, &src).expect("script runs");
    assert!(obs.ok, "{}", obs.text);
    let (g, f) = (part(&s, "g"), part(&s, "f"));
    assert_eq!((f.verts.len(), f.faces.len()), (g.verts.len(), g.faces.len() + 1));
    assert!(shortest_edge(f) > 1.0, "shortest edge {:e}", shortest_edge(f));
    assert_solid("shell", part(&s, "s"));
}

/// Six fold lines seen from the back of a hull, three of them ending on its corners and two
/// meeting at shared points: all are scored in one call. Two lines end on the edge between the
/// back wall and the roof, which is also seen from the back: they stop on that edge (they used to
/// be carried 1e-5 of the part past it, onto the roof, leaving edges of 0.009 to 0.03 mm).
///
/// The count, worked out by hand. Seen from the back (u = -x, v = z) the wall W is the trapezoid
/// B(-736,95) B'(736,95) A'(580,835) A(-580,835) and the roof R1 above it runs from A A' up to
/// E(-236,1119) E'(236,1119). The lines: L1 A-P-B, L2 C-P-D, L3 A'-P'-B', L4 C'-P'-D, L5 E-C,
/// L6 E'-C', with P(-340,470), P'(340,470), C(-95,835), C'(95,835), D(0,95); new points P, P', C,
/// C', D (+5). W splits into 7 faces (A-P-B, A-C-P, P-D-B, the middle C-P-D-P'-C', and the three
/// mirrored), R1 into 3 (A-C-E, C-C'-E'-E, C'-A'-E'): 22 -> 30 faces. Walking each line, its left
/// side gets `_l`, its right side `_r`; the faces with both are A-C-P and P-D-B (L1 left, L2
/// right), their mirrors (L4 left, L3 right), the middle wall face (L2 left, L4 right) and the
/// middle roof face (L5 left, L6 right). Their edges, each counted once: 3 + 3 + 3 (the middle
/// wall face adds D-P', P'-C', C'-C) + 2 + 2 (the mirrors add their wall-top and bottom pieces and
/// L3) + 3 (the middle roof face adds C'-E', E'-E, E-C) = 16 scored edges. The other faces
/// touching the lines carry one tag, and an edge between two faces of the same single tag does
/// not count. (Main gave 17 and the first fix 14: L4 was lost, see the test below.)
#[test]
fn fold_lines_ending_on_corners_cut_in_one_call() {
    let mut s = strict();
    let src = r#"canvas_form = convex_hull([(736,735,95), (580,600,835), (236,331,1119), (62,82,1205), (736,-735,95), (580,-600,835), (236,-331,1119), (62,-82,1205), (400,-870.389222,760), (200,-907.646707,943), (-736,735,95), (-580,600,835), (-236,331,1119), (-62,82,1205), (-736,-735,95), (-580,-600,835), (-236,-331,1119), (-62,-82,1205), (-400,-870.389222,760), (-200,-907.646707,943)], planar=true)
  | imprint([[(-580,835), (-340,470), (-736,95)], [(-95,835), (-340,470), (0,95)], [(580,835), (340,470), (736,95)], [(95,835), (340,470), (0,95)], [(-236,1119), (-95,835)], [(236,1119), (95,835)]], closed=false, dir="back", tag="fold_b")
"#;
    let obs = eval_script(&mut s, Dialect::Pipe, src).expect("script runs");
    assert!(obs.ok, "{}", obs.text);
    let m = part(&s, "canvas_form");
    assert_solid("canvas_form", m);
    let tagged = |t: &str| m.faces.iter().filter(|f| f.has_tag(t)).count();
    assert!(tagged("fold_b_l") > 0 && tagged("fold_b_r") > 0);
    assert!(obs.text.contains("faces 22->30 (+5 verts), 16 scored edge(s);"), "{}", obs.text);
    assert!(shortest_edge(m) > 100.0, "shortest edge {:e}", shortest_edge(m));
}

const BACK_HULL: &str = "convex_hull([(736,735,95), (580,600,835), (236,331,1119), (62,82,1205), (736,-735,95), (580,-600,835), (236,-331,1119), (62,-82,1205), (400,-870.389222,760), (200,-907.646707,943), (-736,735,95), (-580,600,835), (-236,331,1119), (-62,82,1205), (-736,-735,95), (-580,-600,835), (-236,-331,1119), (-62,-82,1205), (-400,-870.389222,760), (-200,-907.646707,943)], planar=true)";

/// A line from inside a face to a point an earlier line left on an edge, running 4 degrees off a
/// diagonal of the face: the tie-breaking shift put its end on the diagonal 2e-7 of it from that
/// point, the line and its end link then enclosed nothing, and the cut came back as the face it
/// was, with no error (+0 points). The end is the point: the face splits in two.
#[test]
fn a_line_to_a_seam_point_along_a_diagonal_is_cut() {
    let mut s = strict();
    let src = format!(
        r#"a = {BACK_HULL} | imprint([(-340,470), (0,95)], closed=false, dir="back", tag="a")
b = a | imprint([(340,470), (0,95)], closed=false, dir="back", tag="b")
c = a | connect([(0,735,95), (-340,666.587838,470)], tag="c")
"#
    );
    let obs = eval_script(&mut s, Dialect::Pipe, &src).expect("script runs");
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("imprint: faces 23->24 (+1 verts), 1 scored edge(s) + 1 end link(s)"), "{}", obs.text);
    assert!(obs.text.contains("connect: faces 23->24 (+1 verts), 1 scored edge(s) + 1 end link(s)"), "{}", obs.text);
    for name in ["b", "c"] {
        assert_solid(name, part(&s, name));
    }
}
/// A closed outline inside one flat face, next to four roof lines that end on corners and seam
/// points, is one face.
#[test]
fn an_outline_beside_lines_ending_on_corners_is_one_face() {
    let mut s = strict();
    let src = r#"units("mm")
canvas_form = convex_hull([(738.108108,736.824324,85), (580,600,835), (236,331,1128), (62,82,1198), (738.108108,-733.083832,85), (580,-600,835), (236,-331,1128), (62,-82,1198), (400,-862.42515,760), (200,-895.958084,935), (-738.108108,736.824324,85), (-580,600,835), (-236,331,1128), (-62,82,1198), (-738.108108,-733.083832,85), (-580,-600,835), (-236,-331,1128), (-62,-82,1198), (-400,-862.42515,760), (-200,-895.958084,935)], planar=true)
  | knife(normal=(0,1,0), offset=0) | knife(normal=(1,0,0), offset=0)
  | imprint([(331,1128), (0,835)], dir="right", tag="rooffold", closed=false)
  | imprint([(-331,1128), (0,835)], dir="right", tag="rooffold", closed=false)
  | imprint([(331,1128), (0,835)], dir="left", tag="rooffold", closed=false)
  | imprint([(-331,1128), (0,835)], dir="left", tag="rooffold", closed=false)
  | transform(verts="nearest((580,0,835))", move=(12.3766221,0,-58.7096178))
  | transform(verts="nearest((-580,0,835))", move=(-12.3766221,0,-58.7096178))
  | imprint([(-382.732384,460.915764), (-205,335), (-290.987616,535.124236), (-552,764)], dir="right", tag="fold0")
"#;
    let obs = eval_script(&mut s, Dialect::Pipe, src).expect("script runs");
    assert!(obs.ok, "{}", obs.text);
    let m = part(&s, "canvas_form");
    assert_solid("canvas_form", m);
    assert_eq!(m.faces.iter().filter(|f| f.has_tag("fold0")).count(), 1);
    assert!(shortest_edge(m) > 1.0, "shortest edge {:e}", shortest_edge(m));
}
