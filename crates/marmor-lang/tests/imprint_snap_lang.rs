//! `imprint(..., snap=d)` and the messages that point to it. An outline corner a few hundredths
//! of a millimetre from an edge of the part (or a diagonal of one of its faces, which the cut
//! works on) leaves an edge that short; a later `thicken` turns over there. Without `snap` the
//! imprint stays exact and says so in a note, and the `thicken` error names the edge; with it the
//! corner moves onto the edge. Also the `shell` message for faces that turn over.

use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

/// The tent canvas: a subdivided hull pulled in at the walls and the roof.
const FORM: &str = r#"units("mm")
canvas_form = convex_hull([(738.108108,736.824324,85), (580,600,835), (236,331,1128), (62,82,1198), (738.108108,-733.083832,85), (580,-600,835), (236,-331,1128), (62,-82,1198), (400,-862.42515,760), (200,-895.958084,935), (-738.108108,736.824324,85), (-580,600,835), (-236,331,1128), (-62,82,1198), (-738.108108,-733.083832,85), (-580,-600,835), (-236,-331,1128), (-62,-82,1198), (-400,-862.42515,760), (-200,-895.958084,935)], planar=true)
  | subdivide(3)
  | transform(verts="nearest((654.837838,330,480))", move=(-21.5268599,0,-4.53809478), falloff=330)
  | transform(verts="nearest((654.837838,-330,480))", move=(-21.5268599,0,-4.53809478), falloff=330)
  | transform(verts="nearest((580,0,835))", move=(10.7264059,0,-50.8816688), falloff=270)
  | transform(verts="nearest((431.481229,0,961.5))", move=(-9.0778654,0,-10.6579717), falloff=230)
  | transform(verts="nearest((-654.837838,330,480))", move=(21.5268599,0,-4.53809478), falloff=330)
  | transform(verts="nearest((-654.837838,-330,480))", move=(21.5268599,0,-4.53809478), falloff=330)
  | transform(verts="nearest((-580,0,835))", move=(-10.7264059,0,-50.8816688), falloff=270)
  | transform(verts="nearest((-431.481229,0,961.5))", move=(9.0778654,0,-10.6579717), falloff=230)
  | transform(verts="nearest((330,664.763514,480))", move=(0,-21.6427944,-3.94834763), falloff=330)
  | transform(verts="nearest((-330,664.763514,480))", move=(0,-21.6427944,-3.94834763), falloff=330)
  | transform(verts="nearest((0,600,835))", move=(0,9.33245804,-51.1556959), falloff=270)"#;

fn strap(snap: &str) -> String {
    format!(
        r#"{FORM}
strap = canvas_form | imprint([(-28,622), (28,622), (28,1138), (14,1164), (-14,1164), (-28,1138)], dir="back", tag="strap_b"{snap})
separate("strap", by="selection", faces="tag:strap_b", keep=true, prefix="strap_b")
"#
    )
}

/// The strap's bottom corners pass 0.018 mm from a diagonal of the face under them: without
/// `snap` the cut stays exact, a note says so, and `thicken` refuses, naming the 0.021 edge.
#[test]
fn a_corner_near_a_face_diagonal_is_noted_and_thicken_names_the_edge() {
    let mut s = strict();
    let obs = eval_script(&mut s, Dialect::Pipe, &strap("")).expect("script runs");
    assert!(obs.ok, "{}", obs.text);
    assert!(
        obs.text.contains("an outline corner passes 0.018 from a mesh face diagonal near (28.008, 637.418, 622.016) and leaves an edge 0.021 long")
            && obs.text.contains("snap=0.05 would put it on the face diagonal (1 more corner(s) like it)"),
        "{}",
        obs.text
    );
    let err = match eval_script(&mut s, Dialect::Pipe, "strap_b = strap_b | thicken(10, offset=1)\n") {
        Ok(o) => {
            assert!(!o.ok, "thicken built it: {}", o.text);
            o.text
        }
        Err(e) => e,
    };
    assert!(
        err.contains("boundary edge only 0.021 long at (-28.000, 637.419, 622.010)") && err.contains("imprint(..., snap=0.05)"),
        "{err}"
    );
}

/// With `snap=0.05` both corners move onto the diagonal and the strap thickens.
#[test]
fn snap_puts_the_corners_on_the_diagonal_and_the_strap_thickens() {
    let mut s = strict();
    let src = format!("{}strap_b = strap_b | thicken(10, offset=1)\n", strap(", snap=0.05"));
    let obs = eval_script(&mut s, Dialect::Pipe, &src).expect("script runs");
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("snap=0.05 moved 2 corner(s) onto the part's vertices or edges (largest move 0.0179)"), "{}", obs.text);
    assert!(!obs.text.contains("corner passes"), "{}", obs.text);
    let inv = MeshInvariants::compute(s.get_part("strap_b").expect("strap_b"));
    assert!(inv.is_valid_solid() && inv.boundary_edges == 0, "{inv:?}");
}

/// Corners on a vertex or a diagonal, or far from any edge, give no note; `snap` moves a corner
/// near an edge onto it.
#[test]
fn clean_outlines_print_nothing_and_snap_moves_onto_an_edge() {
    let mut s = strict();
    let src = r#"b = box(4, 4, 2)
o = b | imprint([(-1, -1), (1, -1), (1, 1)], dir="top", tag="o")
p = b | imprint([(-1, -1), (1, -1), (1, 1.99)], dir="top", tag="p", snap=0.05)
"#;
    let obs = eval_script(&mut s, Dialect::Pipe, src).expect("script runs");
    assert!(obs.ok, "{}", obs.text);
    assert!(!obs.text.contains("corner passes"), "{}", obs.text);
    assert!(obs.text.contains("snap=0.05 moved 1 corner(s)"), "{}", obs.text);
    assert!(obs.text.contains("tag 'p' on 1 faces, area 3.0000"), "{}", obs.text);
}

/// Two corners that would land on the same point are refused, naming them.
#[test]
fn snap_refuses_two_corners_on_one_point() {
    let mut s = strict();
    let src = r#"r = box(4, 4, 2) | imprint([(1.9, 1.9), (1.97, 1.9), (1.97, 1.97)], dir="top", tag="o", snap=0.2)
"#;
    let msg = match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) => {
            assert!(!o.ok, "{}", o.text);
            o.text
        }
        Err(e) => e,
    };
    assert!(msg.contains("snap=0.2 puts corners 1 and 2 of outline on the same point (2.0000, 2.0000)"), "{msg}");
}

/// Fold diamonds whose corners crowd together leave small tilted faces that turn over under a
/// 14 mm shell: the error counts them, says where, how thick the plain offset can go, and gives
/// the clamped call, which builds.
#[test]
fn shell_names_the_faces_that_turn_over_and_the_clamped_call() {
    let form = r#"units("mm")
canvas_form = convex_hull([(738.108108,736.824324,85), (580,600,835), (236,331,1128), (62,82,1198), (738.108108,-733.083832,85), (580,-600,835), (236,-331,1128), (62,-82,1198), (400,-862.42515,760), (200,-895.958084,935), (-738.108108,736.824324,85), (-580,600,835), (-236,331,1128), (-62,82,1198), (-738.108108,-733.083832,85), (-580,-600,835), (-236,-331,1128), (-62,-82,1198), (-400,-862.42515,760), (-200,-895.958084,935)], planar=true)
  | knife(normal=(0,1,0), offset=0) | knife(normal=(1,0,0), offset=0)
  | imprint([(331,1128), (0,835)], dir="right", tag="rooffold", closed=false)
  | imprint([(-331,1128), (0,835)], dir="right", tag="rooffold", closed=false)
  | imprint([(331,1128), (0,835)], dir="left", tag="rooffold", closed=false)
  | imprint([(-331,1128), (0,835)], dir="left", tag="rooffold", closed=false)
  | dissolve_degenerate(0.2)
  | transform(verts="nearest((580,0,835))", move=(12.3766221,0,-58.7096178))
  | transform(verts="nearest((-580,0,835))", move=(-12.3766221,0,-58.7096178))
  | imprint([(-530,762), (-362.305274,510.773547), (-195,420), (-282.294726,589.146453)], dir="left", tag="fold11") | dissolve("tag:fold11") | poke(faces="tag:fold11", offset=-24)
  | imprint([(-510,798), (-380.637738,699.03763), (-280,680), (-354.162262,750.64237)], dir="left", tag="fold12") | dissolve("tag:fold12") | poke(faces="tag:fold12", offset=-12)
  | imprint([(-60,700), (-214.680754,657.059758), (-290,590), (-190.519246,606.540242)], dir="left", tag="fold14") | dissolve("tag:fold14") | poke(faces="tag:fold14", offset=12)"#;
    let mut s = strict();
    let msg = match eval_script(&mut s, Dialect::Pipe, &format!("{form}\ns = canvas_form | shell(14)\n")) {
        Ok(o) => {
            assert!(!o.ok, "{}", o.text);
            o.text
        }
        Err(e) => e,
    };
    assert!(
        msg.contains("3 face(s) of area 2.754 to 69.741 turn over near (-632.711, 273.158, 597.702); the plain offset works up to 2.932; solidify(14, offset=-1, even=true, clamp=1) builds it, with the wall thinner there"),
        "{msg}"
    );
    let mut s = strict();
    let obs = eval_script(&mut s, Dialect::Pipe, &format!("{form}\ns = canvas_form | solidify(14, offset=-1, even=true, clamp=1)\n")).expect("script runs");
    assert!(obs.ok, "{}", obs.text);
    let inv = MeshInvariants::compute(s.get_part("s").expect("s"));
    assert!(inv.is_valid_solid() && inv.boundary_edges == 0, "{inv:?}");
}
