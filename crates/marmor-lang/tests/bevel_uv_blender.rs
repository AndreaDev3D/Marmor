//! Bevel band UVs follow Blender's bevel (`bmesh_bevel.cc`): each new corner reads its source
//! face's UV (mean-value interpolation in that face's plane), across a UV seam the rep face that
//! Blender's `choose_rep_face` prefers with the other side snapped onto the bevelled edge, the
//! corner patches by Blender's ring rules, and the corners at each new vertex averaged where their
//! source corners were UV-connected. Anchors are Blender 5.1 per corner (Bevel tool on the default
//! cube and cylinder, all edges selected unless said; the cylinder through the Bevel modifier).

use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

type Anchor = ([i64; 3], [i64; 3], (f64, f64));

fn part(src: &str) -> PolyMesh {
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, src).expect("runs");
    assert!(obs.ok, "{}", obs.text);
    let name = s.part_names().into_iter().next().expect("one part");
    (**s.get_part(&name).expect("the part")).clone()
}

/// Every corner keyed by its position and its face's vertex average, in thousandths.
fn check(src: &str, anchors: &[Anchor]) {
    let m = part(src);
    let r = |x: f64| (x * 1000.0).round() as i64;
    let mut k = std::collections::BTreeMap::new();
    for f in &m.faces {
        let n = f.verts.len() as f64;
        let c = f.verts.iter().fold([0.0; 3], |a, &v| [a[0] + m.verts[v].x / n, a[1] + m.verts[v].y / n, a[2] + m.verts[v].z / n]);
        for (ci, &v) in f.verts.iter().enumerate() {
            let p = m.verts[v];
            let uv = f.uvs.get(ci).expect("full UV map");
            k.insert(([r(p.x), r(p.y), r(p.z)], [r(c[0]), r(c[1]), r(c[2])]), (f64::from(uv[0]), f64::from(uv[1])));
        }
    }
    for (p, c, want) in anchors {
        let got = k.get(&(*p, *c)).unwrap_or_else(|| panic!("{src}: no corner at {p:?} on {c:?}"));
        assert!((got.0 - want.0).abs() < 1e-5 && (got.1 - want.1).abs() < 1e-5, "{src}: {p:?} on {c:?}: {got:?} vs Blender {want:?}");
    }
}

#[test]
fn one_segment_box_matches_blender() {
    check("a = box() | bevel(\"all\", 0.1, harden_normals=false)", &[
        ([-1000, -900, -900], [-950, -950, 0], (0.3875, 0.0125)),
        ([-1000, 900, -900], [-950, 950, 0], (0.3875, 0.2375)),
        ([-900, -1000, -900], [0, -950, -950], (0.1375, 0.75)),
        ([-900, -900, 1000], [-950, 0, 950], (0.625, 0.0125)),
        ([-900, 900, 1000], [-933, 933, 933], (0.625, 0.245833)),
        ([-900, 1000, 900], [0, 950, 950], (0.6125, 0.259375)),
        ([900, -900, -1000], [0, -950, -950], (0.3625, 0.7375)),
        ([900, 900, -1000], [933, 933, -933], (0.3625, 0.5125)),
        ([900, 1000, -900], [950, 950, 0], (0.375, 0.49375)),
        ([1000, -900, 900], [933, -933, 933], (0.6125, 0.740625)),
    ]);
}

/// Only the top edges: the top face is the selected one and wins the seam ties, as in Blender.
#[test]
fn top_edges_match_blender() {
    check("a = box() | bevel(\"z>0.5\", 0.1, harden_normals=false)", &[
        ([-1000, -1000, 900], [-950, 0, 950], (0.875, 0.75)),
        ([-1000, 1000, 900], [-950, 0, 950], (0.875, 0.5)),
        ([-900, -900, 1000], [-950, 0, 950], (0.8625, 0.7375)),
        ([-900, 900, 1000], [-950, 0, 950], (0.8625, 0.5125)),
        ([900, -900, 1000], [0, -950, 950], (0.6375, 0.7375)),
        ([900, 900, 1000], [0, 950, 950], (0.6375, 0.5125)),
        ([1000, -1000, 900], [0, -950, 950], (0.615625, 0.75)),
        ([1000, 1000, 900], [0, 950, 950], (0.615625, 0.5)),
    ]);
}

#[test]
fn even_segments_match_blender() {
    check("a = box() | bevel(\"all\", 0.1, segs=2, harden_normals=false)", &[
        ([-1000, -900, -900], [-985, -935, 0], (0.3875, 0.0125)),
        ([-971, -900, 971], [-985, 0, 935], (0.625, 0.0125)),
        ([-958, -958, 958], [-932, -975, 932], (0.625, 0.994717)),
        ([-900, -900, -1000], [0, -935, -985], (0.1375, 0.7375)),
        ([900, -1000, -900], [0, -985, -935], (0.3875, 0.7625)),
        ([900, 900, 1000], [932, 932, 975], (0.6375, 0.5125)),
        ([958, 958, -958], [975, 932, -932], (0.375, 0.501761)),
        ([971, 900, 971], [932, 932, 975], (0.625, 0.5125)),
    ]);
}

/// Three segments: Blender's corner patch sits a little differently (up to 0.005), so the anchors
/// are corners at the same place on both sides; there the ring rules give Blender's UVs.
#[test]
fn odd_segments_match_blender_where_the_corners_coincide() {
    check("a = box() | bevel(\"all\", 0.1, segs=3, harden_normals=false)", &[
        ([-1000, -900, -900], [-993, -925, 0], (0.3875, 0.0125)),
        ([-987, -900, 950], [-993, 0, 925], (0.618742, 0.0125)),
        ([-950, -900, -987], [-968, 0, -968], (0.131258, 0.7375)),
        ([-900, -1000, 900], [-925, -993, 0], (0.6125, 0.9875)),
        ([-900, 900, -1000], [-925, 0, -993], (0.1375, 0.5125)),
        ([-900, 1000, 900], [-925, 993, 0], (0.6125, 0.2625)),
        ([900, -900, -1000], [0, -925, -993], (0.3625, 0.7375)),
        ([900, 987, 950], [0, 968, 968], (0.618742, 0.4875)),
        ([950, 900, -987], [924, 924, -987], (0.368742, 0.5125)),
        ([987, -900, 950], [968, 0, 968], (0.618742, 0.7375)),
    ]);
}

/// The Bevel modifier's defaults (30 degree angle limit: the rims only) on the default cylinder.
#[test]
fn cylinder_rims_match_blender() {
    check("a = cyl() | bevel(\"all\", 0.1)", &[
        ([-1000, 0, -900], [-941, -93, -950], (0.51, 0.25)),
        ([-900, 0, -1000], [-941, -93, -950], (0.534116, 0.25)),
        ([-383, -924, -900], [-274, -904, -950], (0.658156, 0.028269)),
        ([-175, -882, -1000], [-274, -904, -950], (0.707883, 0.038264)),
        ([0, 900, -1000], [-93, 941, -950], (0.75, 0.465884)),
        ([195, -981, -900], [93, -941, -950], (0.796822, 0.014612)),
        ([831, -344, -1000], [904, -274, -950], (0.949451, 0.167385)),
        ([924, -383, -900], [904, -274, -950], (0.971731, 0.158156)),
    ]);
}
