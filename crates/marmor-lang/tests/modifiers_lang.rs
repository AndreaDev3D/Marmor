//! Generate modifiers in Marmor-Pipe: merge, mirror / symmetrize options, array options.

use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn run(src: &str) -> Scene {
    let mut s = strict();
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n{e}"));
    assert!(obs.ok, "{}", obs.text);
    s
}

fn inv(s: &Scene, name: &str) -> MeshInvariants {
    let m = s.get_part(name).unwrap_or_else(|_| panic!("no part {name}"));
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid(), "{name}: {inv:?}");
    inv
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn merge_by_distance() {
    let s = run(
        "b = box(1,1,1) | array(3, (1,0,0), union=false) | merge(0.001)\n\
         c = box(1,1,1) | array(3, (1.0005,0,0), union=false) | merge(distance=0.001, mode=\"connected\")\n\
         tray = plane(1) | extrude_edges((0,0,0.5))\n\
         shut = tray | mirror(z, point=(0,0,0.5), merge=0.001) | merge()\n\
         f = merge(box(1,1,1) | array(2, (1,0,0), union=false), 0.001)",
    );
    let b = inv(&s, "b");
    assert_eq!((b.verts, b.faces, b.components), (16, 14, 1));
    assert!(close(b.volume, 3.0));
    assert_eq!(inv(&s, "c").components, 3, "connected mode joins no separate shells");
    let shut = inv(&s, "shut");
    assert!(!shut.surface && shut.watertight && close(shut.volume, 1.0), "{shut:?}");
    assert_eq!(inv(&s, "f").components, 1);
}

#[test]
fn mirror_options() {
    let s = run(
        "old = box(1,1,1, at=(0.5,0,0)) | mirror(x)\n\
         q = box(1,1,1, at=(0.5,0.5,0)) | mirror(x, y)\n\
         q2 = box(1,1,1, at=(0.5,0.5,0)) | mirror(\"xy\")\n\
         h = box(1.4,1,1, at=(0.5,0,0)) | mirror(x, bisect=true)\n\
         hf = box(1.4,1,1, at=(0.5,0,0)) | mirror(x, bisect=true, flip=true)\n\
         w = box(1,1,1) | mirror(normal=(1,1,0), point=(2,0,0))\n\
         gap = box(1,1,1, at=(0.52,0,0)) | mirror(x, merge=0.05)\n\
         g = grid(2, 2, nx=4) | move(1,1,0) | mirror(\"xy\", merge=0.001)\n\
         s1 = cone(1, 0.2, 2, at=(0.3,0,0)) | symmetrize(\"x\")\n\
         s2 = cone(1, 0.2, 2, at=(0.3,0,0)) | symmetrize(x, side=\"+\")",
    );
    assert!(close(inv(&s, "old").volume, 2.0));
    for n in ["q", "q2"] {
        let q = inv(&s, n);
        assert!(close(q.volume, 4.0) && q.bbox_min[..2] == [-1.0, -1.0], "{n}: {q:?}");
    }
    assert!(close(inv(&s, "h").volume, 2.4));
    assert!(close(inv(&s, "hf").volume, 0.4));
    let w = inv(&s, "w");
    assert!(close(w.bbox_max[0], 2.5) && close(w.bbox_max[1], 2.5));
    let gap = inv(&s, "gap");
    assert!(gap.components == 1 && close(gap.volume, 2.04), "{gap:?}");
    let g = inv(&s, "g");
    assert!(g.surface && close(g.surface_area, 16.0) && g.boundary_loops == 1, "{g:?}");
    assert!(close(inv(&s, "s1").bbox_max[0], 0.7));
    assert!(close(inv(&s, "s2").bbox_max[0], 1.3));
}

#[test]
fn mirror_welds_like_blender_merge() {
    let mut sc = strict();
    let obs = eval_script(
        &mut sc,
        Dialect::Pipe,
        "a = box(1,1,1, at=(0.5,0,0)) | mirror(x)\n\
         near = box(1,1,1, at=(0.5005,0,0)) | mirror(x)\n\
         sym = box(1,1,1) | mirror(x)\n\
         two = box(1,1,1, at=(1,0,0)) | mirror(x, union=false)\n\
         c = box(1,1,1, at=(0.3,0,0)) | mirror(x)",
    )
    .unwrap();
    assert!(obs.ok, "{}", obs.text);
    // Blender (Merge 0.001): 12 verts, the halves share the seam; Marmor also drops the in-plane wall.
    let a = inv(&sc, "a");
    assert!((a.verts, a.faces, a.components) == (12, 10, 1) && close(a.volume, 2.0), "{a:?}");
    let near = inv(&sc, "near");
    assert!((near.verts, near.faces) == (12, 10) && (near.volume - 2.001).abs() < 1e-9, "{near:?}");
    let sym = inv(&sc, "sym");
    assert!((sym.verts, sym.faces) == (8, 6) && close(sym.volume, 1.0), "{sym:?}");
    let two = inv(&sc, "two");
    assert!((two.verts, two.faces, two.components) == (16, 12, 2) && close(two.volume, 2.0), "{two:?}");
    // Crossing the plane: one box again, its flush faces merged and no T-vertices left.
    let c = inv(&sc, "c");
    assert!((c.verts, c.faces, c.components) == (8, 6, 1) && (c.volume - 1.6).abs() < 1e-9, "{c:?}");
    assert!(obs.text.contains("boolean union"), "{}", obs.text);
}

#[test]
fn crossing_copies_leave_no_t_vertices_touching_copies_keep_their_faces() {
    let s = run(
        "over = box(1,1,1) | array(3, (0.5,0,0))\n\
         touch = box(1,1,1) | array(3, (1,0,0))\n\
         flush = box(1,1,1) | add(box(1,1,1), at=(1,0,0))\n\
         tilt = box(1,1,1) | rotate(0,0,30) | move(0.2,0,0) | mirror(x)\n\
         col = box(1,1,1, at=(0.3,0,0)) | mat(\"red\", color=(1,0,0)) | mirror(x)",
    );
    // Overlapping copies: one 2 x 1 x 1 box.
    let over = inv(&s, "over");
    assert!((over.verts, over.faces) == (8, 6) && close(over.volume, 2.0), "{over:?}");
    // Touching copies are welded like Blender's Array with Merge: the faces stay per copy.
    let touch = inv(&s, "touch");
    assert!((touch.verts, touch.faces) == (16, 14) && close(touch.volume, 3.0), "{touch:?}");
    // A flush union keeps both operands' faces (as Blender's exact boolean); no T-vertices there.
    let flush = inv(&s, "flush");
    assert!((flush.verts, flush.faces) == (12, 10) && close(flush.volume, 2.0), "{flush:?}");
    for n in ["tilt", "col"] {
        let m = s.get_part(n).unwrap();
        let i = inv(&s, n);
        // Every vertex is a real corner: no vertex sits in the middle of a straight edge.
        let mut nb: Vec<Vec<usize>> = vec![Vec::new(); m.verts.len()];
        for f in &m.faces {
            for k in 0..f.verts.len() {
                let (a, b) = (f.verts[k], f.verts[(k + 1) % f.verts.len()]);
                nb[a].push(b);
                nb[b].push(a);
            }
        }
        for (v, l) in nb.iter_mut().enumerate() {
            l.sort_unstable();
            l.dedup();
            assert!(l.len() >= 3, "{n}: vertex {v} has {} neighbours: {i:?}", l.len());
        }
    }
}

#[test]
fn edge_contacts_within_weld_tolerance_are_touches() {
    // QA: the edge of a 45-degree box sits ~1e-9 past the mirror plane, so the two copies' faces
    // overlap in a strip a few 1e-9 wide along the edge. Blender: 16 verts, 12 faces, two shells.
    let s = run("b = box(1,1,1) | rotate(0,45,0) | move(0.70710678,0,0) | mirror(x, union=false)");
    let b = inv(&s, "b");
    assert!((b.verts, b.faces, b.components) == (16, 12, 2) && (b.volume - 2.0).abs() < 1e-6, "{b:?}");
    // A real shared area (wider than the weld tolerance) is still refused.
    for src in [
        "w = box(1,1,1, at=(0.5,0,0)) | mirror(x, union=false)",
        "w = box(1,1,1) | rotate(0,45,0) | move(0.7,0,0) | mirror(x, union=false)",
    ] {
        let err = eval_script(&mut strict(), Dialect::Pipe, src).expect_err(src);
        assert!(err.contains("share a wall") || err.contains("overlap"), "{src}\n{err}");
    }
}

#[test]
fn subsurf_limit_surface_and_sphere_rings() {
    // Blender 5.1: Subdivision Surface with Use Limit Surface on a 2 x 2 x 2 cube whose top rim has
    // crease 0.5 (sharpness 2.5, refined past the last level) and 1 (sharp).
    let s = run(
        "c5 = box(2,2,2) | crease(\"top_rim\", 0.5) | subsurf(1, limit_surface=true)\n\
         c10 = box(2,2,2) | crease(\"top_rim\", 1) | subsurf(1, limit_surface=true)\n\
         c3 = box(2,2,2) | crease(\"top_rim\", 0.3) | subsurf(2, limit_surface=true)\n\
         off = box(2,2,2) | subsurf(1, limit_surface=false)\n\
         uv = sphere(1, rings=8)\n\
         t = torus(1, 0.25, 48, rings=12)",
    );
    let has = |name: &str, p: [f64; 3]| {
        let m = s.get_part(name).unwrap();
        m.verts.iter().any(|v| (v.x - p[0]).abs() < 1e-5 && (v.y - p[1]).abs() < 1e-5 && (v.z - p[2]).abs() < 1e-5)
    };
    for (name, pts) in [
        ("c5", [[0.656576, 0.656576, 0.90625], [0.859375, 0.0, 0.9375], [0.0, 0.0, 1.0]]),
        ("c10", [[0.666667, 0.666667, 1.0], [0.916667, 0.0, 1.0], [0.0, 0.0, 1.0]]),
        ("c3", [[0.603125, 0.603125, 0.725], [0.428627, 0.0, 0.959433], [0.0, 0.0, 0.983951]]),
        ("off", [[0.555556, 0.555556, 0.555556], [0.0, 0.0, 1.0], [0.75, 0.0, 0.75]]),
    ] {
        for p in pts {
            assert!(has(name, p), "{name}: no vertex at Blender's {p:?}");
        }
    }
    let uv = inv(&s, "uv");
    assert_eq!((uv.verts, uv.faces), (32 * 7 + 2, 32 * 8));
    let t = inv(&s, "t");
    assert_eq!((t.verts, t.faces), (576, 576), "Blender's default torus");
}

#[test]
fn array_options() {
    let s = run(
        "old = box(1,1,1) | array(3, (2,0,0))\n\
         sq = box(1,1,1) | array(4, (2,0,0), rot=(0,0,90))\n\
         sh = box(1,1,1) | array(3, (1,0,0), scale=0.5)\n\
         fit = box(0.5,0.5,0.5) | array(step=(1,0,0), fit=4)\n\
         rel = box(1,0.3,0.3) | array(3, relative=(1,0,0), merge=0.0001)\n\
         caps = box(1,0.3,0.3) | array(3, relative=(1,0,0), start_cap=box(1,0.6,0.6), end_cap=box(1,0.6,0.6))\n\
         rail = box(0.5,0.2,0.2) | array(step=(1,0,0), along=[(0,0,0),(10,0,0)])\n\
         sheet = plane(1) | array(3, relative=(1,0,0), rot=(0,0,0))",
    );
    assert!(close(inv(&s, "old").volume, 3.0));
    let sq = inv(&s, "sq");
    assert!(sq.components == 4 && close(sq.bbox_max[0], 2.5) && close(sq.bbox_max[1], 2.5), "{sq:?}");
    assert!(close(inv(&s, "sh").volume, 1.140625));
    assert!(close(inv(&s, "fit").volume, 5.0 * 0.125));
    let rel = inv(&s, "rel");
    assert!(rel.components == 1 && rel.faces == 14);
    let caps = inv(&s, "caps");
    assert!(close(caps.bbox_min[0], -1.5) && close(caps.bbox_max[0], 3.5), "{caps:?}");
    let rail = inv(&s, "rail");
    assert!(close(rail.volume, 0.2) && rail.components == 10, "{rail:?}");
    let sheet = inv(&s, "sheet");
    assert!(sheet.surface && close(sheet.surface_area, 3.0) && sheet.boundary_loops == 1, "{sheet:?}");
}

#[test]
fn wireframe_struts() {
    // boundary=true: the grid's open edges get struts too, so the net is a closed solid
    // (Blender's default leaves them out).
    let s = run(
        "w = box(1,1,1) | wireframe(0.1)\n\
         ico = icosphere(1, subdivs=1) | wireframe(0.05, offset=1)\n\
         net = grid(2, 2, nx=3) | wireframe(t=0.05, boundary=true)\n\
         full = box(1,1,1) | wireframe(0.1, replace=false)",
    );
    assert_eq!(inv(&s, "w").genus, 5);
    let ico = inv(&s, "ico");
    assert_eq!(ico.genus, 19, "icosahedron: 30 edges, 12 vertices");
    assert!(ico.bbox_max[2] > 1.04, "offset=1 puts the struts outside the sphere: {ico:?}");
    let net = inv(&s, "net");
    assert!(!net.surface && net.genus == 9, "{net:?}");
    assert!(inv(&s, "full").volume > 1.0);
}

#[test]
fn modifier_usage_errors() {
    for (src, needle) in [
        ("p = box(1,1,1) | merge(-1)", "distance must be"),
        ("p = box(1,1,1) | merge(1.0)", "zero volume"),
        ("p = box(1,1,1) | merge(0.1, \"fuzzy\")", "unknown merge mode"),
        // No "missing axis" case: mirror() defaults to x since 2026-12-12, as Blender.
        ("p = box(1,1,1) | mirror(x, normal=(1,0,0), bisect=true)", "not both"),
        ("p = box(1,1,1) | mirror(\"xw\")", "invalid mirror axis"),
        ("p = box(1,1,1, at=(3,0,0)) | mirror(x, bisect=true, flip=true)", "keeps nothing"),
        ("p = box(1,1,1) | mirror(normal=(1,1,0), point=(1,0,0))", "not valid"),
        ("p = box(1,1,1) | symmetrize(x, side=\"up\")", "side must be"),
        // No "missing step" case: array() without a step is Blender's relative offset since 2026-12-12.
        ("p = box(1,1,1) | array(3, (1,0,0), fit=4)", "not both"),
        ("p = box(1,1,1) | array(step=(0,0,0), fit=4)", "non-zero step"),
        ("p = box(1,1,1) | array(3, (1,0,0), scale=0)", "non-zero"),
        // No "missing thickness" case: wireframe() is Blender's default (thickness 0.02) since 2026-12-12.
        ("p = box(1,1,1) | wireframe(0.1, offset=3)", "between -1 and 1"),
        ("p = plane(1) | wireframe(0.1, replace=false)", "open surface"),
    ] {
        let err = eval_script(&mut strict(), Dialect::Pipe, src).expect_err(src);
        assert!(err.contains(needle), "{src}\n{err}");
    }
}
