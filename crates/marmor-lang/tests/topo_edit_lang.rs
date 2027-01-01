//! Edit-mode topology in Marmor-Pipe: split, rip, separate by selection, join,
//! grid_fill, beauty fill, edge-selection fill/bridge/extrude_edges, delete
//! verts/edges, collapse, delete_edge_loop, snap_to_symmetry and pivot modes.

use marmor_core::fmath::Fmath;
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

fn solid(s: &Scene, name: &str) -> MeshInvariants {
    let m = part(s, name);
    let inv = MeshInvariants::compute(m);
    assert!(!m.surface && inv.is_valid_solid() && inv.boundary_edges == 0, "{name}: {inv:?}");
    inv
}

fn surface(s: &Scene, name: &str) -> MeshInvariants {
    let m = part(s, name);
    let inv = MeshInvariants::compute(m);
    assert!(m.surface && inv.is_valid_surface() && inv.boundary_edges > 0, "{name}: {inv:?}");
    inv
}

#[test]
fn split_rip_separate_join_in_scripts() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
sp = box(2, 2, 2) | split("top")
rp = box(2, 2, 2) | loop_cut((1, 0, 0.9)) | rip("y>-0.01 and y<0.01")
sl = grid(4, 4, 4, 4) | rip(verts="y>-0.01 and y<0.01 and x>-1.5 and x<1.5", ends="joined")
one = box(2, 2, 2) | rip("nearest((1, 0, 1))", ends="joined")
a = box(1, 1, 1)
b = box(1, 1, 1) | move(3, 0, 0)
j = a | join(b)
j2 = join(a, b, sphere(0.5) | move(0, 3, 0))
body = box(2, 2, 2)
separate("body", by="selection", faces="top", prefix="lid")
src = box(2, 2, 2)
separate("src", by="selection", faces="top or bottom", prefix="caps", keep=true)
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("split: 4 vertex(es) duplicated"), "{}", obs.text);
    assert!(obs.text.contains("rip: 4 edge(s) torn, +4 verts; 2 open loop(s)"), "{}", obs.text);
    assert!(obs.text.contains("rip: 1 edge(s) torn, +2 verts; 1 open loop(s)"), "{}", obs.text);
    assert!(obs.text.contains("join: 2 parts -> one part with 2 shell(s)"), "{}", obs.text);
    assert!(obs.text.contains("join: 3 parts -> one part with 3 shell(s)"), "{}", obs.text);

    let sp = surface(&s, "sp");
    assert_eq!(sp.components, 2);
    assert_eq!(part(&s, "sp").verts.len(), 12);
    assert_eq!(part(&s, "sp").faces.len(), 6);
    let rp = surface(&s, "rp");
    assert_eq!(rp.components, 2);
    let sl = surface(&s, "sl");
    assert_eq!(sl.components, 1);
    // Three vertices on the tear: the two ends stay joined, the middle one splits.
    assert_eq!(part(&s, "sl").verts.len(), 25 + 1);

    let j = solid(&s, "j");
    assert_eq!(j.components, 2);
    assert!((part(&s, "j").signed_volume() - 2.0).abs() < 1e-9);
    assert_eq!(solid(&s, "j2").components, 3);

    let body = surface(&s, "body");
    assert_eq!(body.components, 1);
    assert_eq!(part(&s, "body").faces.len(), 5);
    surface(&s, "lid");
    assert_eq!(part(&s, "lid").faces.len(), 1);
    // keep=true copies the faces (Duplicate + Separate) and leaves the part alone.
    solid(&s, "src");
    assert_eq!(part(&s, "src").faces.len(), 6);
    assert_eq!(surface(&s, "caps").components, 2);
    assert_eq!(part(&s, "caps").faces.len(), 2);
    // The source parts are untouched.
    solid(&s, "a");
    solid(&s, "b");
}

#[test]
fn fills_bridge_and_edge_extrude_in_scripts() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
gf = cyl(1, 2, segs=24) | delete("top") | grid_fill(span=6)
gfe = cyl(1, 2, segs=24) | delete("top") | grid_fill(edges="z>0.9")
gfo = cyl(1, 2, segs=7) | delete("top") | grid_fill()
fb = sphere(1, segs=16) | delete("z>0.75") | fill(mode="beauty")
fe = cyl(1, 2, segs=12) | delete("top or bottom") | fill(edges="z>0.9")
br = circle(1, 12, fill="ngon") | bridge(circle(1, 12, fill="ngon") | move(0, 0, 1), edges="boundary")
ee = grid(2, 2, 2, 2) | extrude_edges(0.5, edges="x>0.9 and boundary")
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("grid_fill: 1 loop(s), 36 quads (last grid 6x6)"), "{}", obs.text);
    assert!(obs.text.contains("fill: beauty"), "{}", obs.text);

    assert!(obs.text.contains("+ 1 corner triangle(s)"), "{}", obs.text);
    for name in ["gf", "gfe", "gfo", "fb"] {
        assert_eq!(solid(&s, name).genus, 0, "{name}");
    }
    let gf = part(&s, "gf");
    assert_eq!(gf.faces.iter().filter(|f| f.has_tag("fill")).count(), 36);
    assert!(gf.faces.iter().filter(|f| f.has_tag("fill")).all(|f| f.verts.len() == 4));
    // The grid lies in the old cap plane: the volume of the full cylinder
    // (a 24-gon prism) is kept.
    let prism = 0.5 * 24.0 * (2.0 * std::f64::consts::PI / 24.0).fsin() * 2.0;
    assert!((gf.signed_volume() - prism).abs() < 1e-9, "{}", gf.signed_volume());
    // The beauty fill closes the cut sphere with triangles only.
    let fb = part(&s, "fb");
    assert!(fb.signed_volume() > 3.0 && fb.signed_volume() < 4.19);

    // fill(edges=) closed only the top loop of the open tube.
    let fe = surface(&s, "fe");
    assert_eq!(fe.boundary_edges, 12);
    // Two discs bridged into a closed 12-gon prism of height 1.
    let br = solid(&s, "br");
    assert!((br.size[2] - 1.0).abs() < 1e-9);
    assert!((br.signed_volume - 3.0).abs() < 1e-9, "{br:?}");
    let ee = surface(&s, "ee");
    assert!((ee.size[0] - 2.5).abs() < 1e-9, "{ee:?}");
}

#[test]
fn deletes_collapse_loops_symmetry_and_pivots_in_scripts() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
dv = box(2, 2, 2) | delete(verts="nearest((1, 1, 1))")
de = box(2, 2, 2) | delete(edges="nearest((1, 0, 1))")
col = box(2, 2, 2) | collapse(edges="nearest((1, 0, 1))")
del_loop = box(2, 2, 2) | loop_cut((1, 0, 0.9)) | delete_edge_loop("loop((1, 0, 0.5))")
dis = box(2, 2, 2) | loop_cut((1, 0, 0.9)) | dissolve(edges="loop((1, 0, 0.5))")
sym = box(2, 2, 2) | transform(verts="x>0.9", move=(0.003, 0, 0)) | snap_to_symmetry("x", "-x", 0.01, 1)
sym0 = box(2, 2, 2) | transform(verts="x>0.9", move=(0.03, 0, 0)) | snap_to_symmetry()
pv = box(2, 2, 2) | move(1, 0, 0) | pivot("center_of_volume")
pm = box(2, 2, 2) | move(0, 0, 1) | pivot("center_of_mass")
"#,
    )
    .expect("eval");
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("delete: removed 3 face(s); the part is an open surface"), "{}", obs.text);
    assert!(obs.text.contains("delete: removed 2 face(s)"), "{}", obs.text);
    assert!(obs.text.contains("snap_to_symmetry: 4 pair(s), 0 on the plane, 0 without a partner"), "{}", obs.text);

    assert_eq!(part(&s, "dv").faces.len(), 3);
    surface(&s, "dv");
    assert_eq!(part(&s, "de").faces.len(), 4);
    surface(&s, "de");
    solid(&s, "col");
    assert!((part(&s, "col").signed_volume() - 8.0).abs() > 1e-6);
    for name in ["del_loop", "dis"] {
        solid(&s, name);
        assert_eq!(part(&s, name).faces.len(), 6, "{name}");
        assert_eq!(part(&s, name).verts.len(), 8, "{name}");
        assert!((part(&s, name).signed_volume() - 8.0).abs() < 1e-9, "{name}");
    }
    // factor 1 copies the -X side: the box is exactly 2 wide again.
    assert!((solid(&s, "sym").size[0] - 2.0).abs() < 1e-12);
    // Blender's default threshold 0.05 pairs a 0.03 offset; factor 0.5 meets halfway.
    assert_eq!(obs.text.matches("snap_to_symmetry: 4 pair(s), 0 on the plane, 0 without a partner").count(), 2, "{}", obs.text);
    solid(&s, "pv");
    solid(&s, "pm");
}

#[test]
fn edit_topology_errors() {
    for (src, want) in [
        ("box(2,2,2) | split()", "missing faces selector"),
        ("box(2,2,2) | split(\"all\")", "every face is selected"),
        ("box(2,2,2) | join()", "at least two parts"),
        ("box(2,2,2) | join(3)", "join() takes parts"),
        ("cyl(1, 2, segs=24) | delete(\"top\") | grid_fill(span=12)", "span must be"),
        ("box(2,2,2) | grid_fill()", "no open boundary"),
        ("box(2,2,2) | delete(\"top\") | fill(mode=\"beauty\", sides=3)", "sides= does not apply"),
        ("box(2,2,2) | delete(\"top\") | fill(loops=[0], edges=\"boundary\")", "not both"),
        ("box(2,2,2) | delete(verts=\"all\")", "nothing would be left"),
        ("box(2,2,2) | delete(\"top\", verts=\"all\")", "give one selection"),
        ("box(2,2,2) | delete_edge_loop()", "missing edges selector"),
        ("box(2,2,2) | snap_to_symmetry(\"w\")", "unknown axis"),
        ("box(2,2,2) | snap_to_symmetry(\"x\", \"up\")", "direction must name the source side"),
        ("box(2,2,2) | snap_to_symmetry(\"x\", \"-x\", 0.01, 2)", "factor must be 0..1"),
        ("box(2,2,2) | pivot(\"centroid_of_doom\")", "center_of_volume"),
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
    // separate by selection needs faces=.
    let mut s = strict();
    let r = eval_script(&mut s, Dialect::Pipe, "body = box(2,2,2)\nseparate(\"body\", by=\"selection\")");
    let text = match r {
        Ok(o) => {
            assert!(!o.ok);
            o.text
        }
        Err(e) => e,
    };
    assert!(text.contains("by=\"selection\" needs faces="), "{text}");
    for (src, want) in [
        ("body = box(2,2,2)\nseparate(\"body\", faces=\"top\")", "apply to by=\"selection\""),
        ("body = box(2,2,2)\nseparate(\"body\", by=\"selection\", faces=\"top\", prefix=\"body\")", "must name a new part"),
        ("body = box(2,2,2)\nseparate(\"body\", by=\"selection\", faces=\"top\", keep=1)", "keep= must be true or false"),
    ] {
        let mut s = strict();
        let text = match eval_script(&mut s, Dialect::Pipe, src) {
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
fn topo_topic_lists_edit_tools() {
    let t = spec_topic("topo").unwrap();
    for w in ["split(", "rip(", "join(", "by=\\\"selection\\\"", "grid_fill(", "mode=\\\"beauty\\\"", "delete_edge_loop(", "collapse(", "snap_to_symmetry(", "center_of_volume"] {
        let w = w.replace("\\\"", "\"");
        assert!(t.contains(&w), "topic lacks {w}");
    }
}

#[test]
fn join_keeps_parts_that_reach_into_each_other_when_asked() {
    let parts = "a = box(2, 2, 2)\nb = cyl(0.4, 3) | move(0.3, 0.1, 0.9)\n";
    let e = eval_script(&mut strict(), Dialect::Pipe, &format!("{parts}j = join(a, b)")).unwrap_err().to_string();
    assert!(e.contains("overlap in volume"), "{e}");
    let mut s = strict();
    eval_script(&mut s, Dialect::Pipe, &format!("{parts}j = join(a, b, overlap=true)\nk = join([a, b], overlap=true)")).expect("overlap=true keeps both shells");
    for n in ["j", "k"] {
        assert_eq!(MeshInvariants::compute(part(&s, n)).components, 2, "{n}");
    }
}
