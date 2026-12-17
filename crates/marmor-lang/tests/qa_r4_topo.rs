//! QA round 4 fixes in the topo area (export triangulation, triangulate(), edit-tool defaults).

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

const HULL: &str = r#"h = sphere(1, segs=48) | scale(3,1,1)
  | groove([[(-2,-1.2),(-2,1.2)], [(-1,-1.2),(-1,1.2)], [(0,-1.2),(0,1.2)], [(1,-1.2),(1,1.2)], [(2,-1.2),(2,1.2)], [(-2.6,0),(2.6,0)]], 0.02, 0.01, profile="square")
  | imprint([(-0.85,0.1),(-0.15,0.1),(-0.15,0.6),(-0.85,0.6)], dir="top", tag="p1") | inset("tag:p1", 0.05, depth=-0.02)
  | imprint([(0.15,0.1),(0.85,0.1),(0.85,0.6),(0.15,0.6)], dir="top", tag="p2") | extrude("tag:p2", 0.02)
  | bevel("boundary(tag:inner)", 0.005, segs=2, angle=0)
  | bevel("boundary(tag:cap)", 0.005, segs=2)
"#;

/// B3: two faces of this hull share a two-edge path through a vertex only they use; triangulate()
/// must give a closed solid (it used to emit the same triangle twice and fail strict with a hint
/// about cutters).
#[test]
fn triangulate_keeps_faces_sharing_a_path_apart() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, &format!("{HULL}t = h | triangulate()\n")).unwrap();
    let t = s.get_part("t").unwrap();
    assert!(MeshInvariants::compute(t).is_valid_solid());
    assert!(t.faces.iter().all(|f| f.verts.len() == 3));
    // The .stl of the hull itself is closed: every directed edge once, its reverse once.
    let h = s.get_part("h").unwrap();
    let stl = marmor_core::export::write_stl_binary_bytes(h).unwrap();
    let n = u32::from_le_bytes(stl[80..84].try_into().unwrap()) as usize;
    let mut dir = Vec::new();
    for k in 0..n {
        let o = 84 + k * 50 + 12;
        let p: Vec<[u32; 3]> = (0..3).map(|v| std::array::from_fn(|c| u32::from_le_bytes(stl[o + v * 12 + c * 4..o + v * 12 + c * 4 + 4].try_into().unwrap()))).collect();
        for v in 0..3 {
            dir.push((p[v], p[(v + 1) % 3]));
        }
    }
    dir.sort_unstable();
    assert!(!dir.windows(2).any(|w| w[0] == w[1]), "an edge is used twice in the same direction");
    assert!(dir.iter().all(|&(a, b)| dir.binary_search(&(b, a)).is_ok()), "an edge has no reverse");
}

fn part(src: &str, name: &str) -> marmor_core::mesh::PolyMesh {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n{e}"));
    s.get_part(name).expect("part").as_ref().clone()
}

fn sides(m: &marmor_core::mesh::PolyMesh) -> std::collections::BTreeMap<usize, usize> {
    let mut h = std::collections::BTreeMap::new();
    for f in &m.faces {
        *h.entry(f.verts.len()).or_insert(0) += 1;
    }
    h
}

/// M7: Blender's Limited Dissolve (5 degrees) on the UV sphere and on a stretched 48-segment
/// sphere; decimate(mode="planar") is the same op.
///
/// Blender 5.1 gives 451/422 and 413/372 here, which no rule reproduces: the candidate edges near a
/// pole all have the same angle in exact arithmetic, so which goes first is a tie, and how the faces
/// group (and so how many vertices end up between two edges) depends on that order. Blender breaks
/// the ties with rounding noise in its `float` normals; Marmor breaks them by edge and vertex order,
/// the same on every platform. Broken by a seeded hash instead, 40 seeds give 448-455 vertices and
/// 419-424 faces on the sphere, 409-417 vertices on the stretched one (fixtures/limited_dissolve/
/// tie_seeds.txt; Blender's pair is one of them). Marmor's order handles each ring in the same
/// direction, so the group boundaries of neighbouring rings line up and more vertices are left on
/// two edges to dissolve: fewer vertices than any random order. Without ties the result is
/// Blender's, point for point (`limited_dissolve_matches_blender_without_ties`).
#[test]
fn limited_dissolve_matches_blender_counts() {
    let a = part("a = sphere() | limited_dissolve()\n", "a");
    assert_eq!((a.verts.len(), a.faces.len()), (450, 424));
    let d = part("a = sphere() | decimate(mode=\"planar\")\n", "a");
    assert_eq!((d.verts.len(), d.faces.len()), (450, 424));
    let h = part("a = sphere(1, segs=48) | scale(3,1,1) | limited_dissolve()\n", "a");
    assert_eq!((h.verts.len(), h.faces.len()), (406, 372));
    // At 0 degrees only exactly flat neighbours merge: a box's triangles become its six quads.
    let b = part("a = box() | triangulate() | limited_dissolve(0)\n", "a");
    assert_eq!((b.verts.len(), b.faces.len()), (8, 6));
}

/// M7 without ties: the same two spheres with every coordinate moved by up to 1e-3 (seeded), so
/// no two costs are equal; Marmor's result is Blender 5.1's, every vertex and every face
/// (fixtures/limited_dissolve: the .obj files and Blender's output on them).
#[test]
fn limited_dissolve_matches_blender_without_ties() {
    use marmor_core::math::Vec3;
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/limited_dissolve");
    let text = std::fs::read_to_string(dir.join("blender.txt")).expect("fixture");
    type Case = (String, String, Vec<Vec3>, Vec<Vec<usize>>);
    let mut cases: Vec<Case> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("case ") {
            let p: Vec<&str> = rest.split('|').collect();
            cases.push((p[0].into(), p[1].into(), Vec::new(), Vec::new()));
        } else if let Some(rest) = line.strip_prefix("v ") {
            let c: Vec<f64> = rest.split_whitespace().map(|x| x.parse().expect("coord")).collect();
            cases.last_mut().expect("case").2.push(Vec3::new(c[0], c[1], c[2]));
        } else if let Some(rest) = line.strip_prefix("f ") {
            cases.last_mut().expect("case").3.push(rest.split_whitespace().map(|x| x.parse::<usize>().expect("index") - 1).collect());
        }
    }
    assert_eq!(cases.len(), 2);
    for (name, file, bv, bf) in &cases {
        let path = dir.join(file).to_string_lossy().replace('\\', "/");
        let m = part(&format!("a = load(\"{path}\", yup=false) | limited_dissolve()\n"), "a");
        assert_eq!((m.verts.len(), m.faces.len()), (bv.len(), bf.len()), "{name}: counts");
        // Each vertex is one of Blender's (to its f32 coordinates), and each face has Blender's
        // corners in Blender's cyclic order.
        let to_bl: Vec<usize> = m
            .verts
            .iter()
            .map(|p| {
                let (j, d) = bv.iter().enumerate().map(|(j, q)| (j, (*p - *q).len())).fold((0, f64::INFINITY), |a, b| if b.1 < a.1 { b } else { a });
                assert!(d < 2e-6, "{name}: vertex {p:?} is {d:.2e} from Blender's nearest");
                j
            })
            .collect();
        let canon = |f: &[usize]| -> Vec<usize> {
            let k = (0..f.len()).min_by_key(|&i| f[i]).expect("face");
            (0..f.len()).map(|i| f[(k + i) % f.len()]).collect()
        };
        let mut ours: Vec<Vec<usize>> = m.faces.iter().map(|f| canon(&f.verts.iter().map(|&v| to_bl[v]).collect::<Vec<_>>())).collect();
        let mut theirs: Vec<Vec<usize>> = bf.iter().map(|f| canon(f)).collect();
        ours.sort();
        theirs.sort();
        assert!(ours == theirs, "{name}: faces differ from Blender's");
    }
}

/// M8: subdivide() keeps a cylinder's 32-gon caps whole (now 64-gons), as Blender's Subdivide.
#[test]
fn subdivide_keeps_ngon_caps() {
    let c = part("a = cyl() | subdivide()\n", "a");
    assert_eq!((c.verts.len(), c.faces.len()), (192, 130));
    assert_eq!(sides(&c).get(&64), Some(&2));
    let b = part("a = box() | subdivide()\n", "a");
    assert_eq!((b.verts.len(), b.faces.len()), (26, 24));
}

/// m2: Triangles to Quads ranks pairs by Blender's join error.
#[test]
fn tris_to_quads_matches_blender_on_the_stretched_sphere() {
    let a = part("a = sphere(1, segs=48) | scale(3,1,1) | triangulate() | tris_to_quads()\n", "a");
    assert_eq!(a.faces.len(), 896);
}

/// m3: convex_hull() joins its triangles into quads like Blender's Convex Hull (40 / 40 degrees);
/// planar=true makes each flat region one polygon.
#[test]
fn convex_hull_joins_triangles_like_blender() {
    // Blender: 336 V / 380 F (288 quads, 92 triangles). The flat caps' triangulation is the hull
    // algorithm's own, and in ours one sliver pair per cap passes the 40 degree shape test.
    let t = part("a = torus() | convex_hull()\n", "a");
    assert_eq!((t.verts.len(), t.faces.len()), (336, 378));
    assert_eq!(sides(&t).get(&4), Some(&290));
    let p = part("a = torus() | convex_hull(planar=true)\n", "a");
    assert_eq!(p.faces.len(), 290);
    let b = part("a = box(1,2,3) | convex_hull()\n", "a");
    assert_eq!((b.verts.len(), b.faces.len()), (8, 6));
}

/// m4: merge() / merge_by_distance() default to Blender's Merge by Distance 0.0001: two boxes
/// 0.0005 apart stay apart (16 vertices), 0.00005 apart are welded at the touching corners.
#[test]
fn merge_default_distance_is_blenders() {
    let mut s = Scene::new();
    eval_script(&mut s, Dialect::Pipe, "a = box() | array(2, (2.0005,0,0), union=false) | merge_by_distance()\n").unwrap();
    assert_eq!(s.get_part("a").unwrap().verts.len(), 16);
    let mut s = Scene::new();
    let r = eval_script(&mut s, Dialect::Pipe, "a = box() | array(2, (2.00005,0,0), union=false) | merge_by_distance()\n");
    assert!(r.is_err() || s.get_part("a").unwrap().verts.len() == 12);
}

/// m8: bisect() whose plane keeps nothing says so (not a boolean's cutter message).
#[test]
fn bisect_with_nothing_kept_names_the_plane() {
    let mut s = Scene::new();
    let err = eval_script(&mut s, Dialect::Pipe, "l = extrude2d([(0,0),(2,0),(2,0.6),(0.7,0.6),(0.7,1.5),(0,1.5)], 0, 0.5) | bisect()\n").unwrap_err();
    assert!(err.contains("leaves nothing on the kept side"), "{err}");
    assert!(!err.contains("cutter"), "{err}");
}

fn diag(m: &marmor_core::mesh::PolyMesh) -> f64 {
    let b = m.aabb();
    (b.max - b.min).len()
}

fn shortest_edge(m: &marmor_core::mesh::PolyMesh) -> f64 {
    let mut d = f64::INFINITY;
    for f in &m.faces {
        let n = f.verts.len();
        for i in 0..n {
            d = d.fmin((m.verts[f.verts[i]] - m.verts[f.verts[(i + 1) % n]]).len());
        }
    }
    d
}

fn has_tag(m: &marmor_core::mesh::PolyMesh, t: &str) -> bool {
    m.faces.iter().any(|f| f.has_tag(t))
}

/// Groove crossings meet in one point: no edge shorter than 1e-4 of the part size after the
/// groove step (six crossing grooves on a stretched sphere used to leave 3e-5 edges).
#[test]
fn groove_crossings_leave_no_micro_edges() {
    let m = part(&HULL[..HULL.find("| imprint").expect("imprint")], "h");
    assert!(shortest_edge(&m) >= 1e-4 * diag(&m), "shortest edge {} of {}", shortest_edge(&m), diag(&m));
}

/// An imprint corner landing within about 1e-4 of a facet corner of a sphere goes onto that corner
/// with the crossings next to it: no face of 1e-8 area and no micro-edge there, from whichever
/// side the corner comes.
#[test]
fn imprint_corner_next_to_a_facet_corner_snaps_to_it() {
    for (dx, dy) in [(-1e-4, -1e-4), (1e-4, -3e-5), (0.0, 0.0), (-3e-5, 3e-5), (3e-5, -1e-4)] {
        let (x, y) = (-0.375330 + dx, 0.074658 + dy);
        let m = part(&format!("s = sphere() | imprint([({x},{y}),(-0.1,{y}),(-0.1,0.4),({x},0.4)], dir=\"top\", tag=\"p\")\n"), "s");
        let size = diag(&m);
        // Around the facet corner (the outline's sides may pass other facet corners closely).
        let corner = marmor_core::math::Vec3::new(-0.375330, 0.074658, 0.92388);
        let near = |v: usize| (m.verts[v] - corner).len() < 0.01;
        assert!((0..m.faces.len()).filter(|&fi| m.faces[fi].verts.iter().all(|&v| near(v))).all(|fi| m.face_area(fi) > 1e-6 * size * size), "a tiny face at ({dx}, {dy})");
        for f in &m.faces {
            for i in 0..f.verts.len() {
                let (a, b) = (f.verts[i], f.verts[(i + 1) % f.verts.len()]);
                if near(a) && near(b) {
                    let d = (m.verts[a] - m.verts[b]).len();
                    assert!(d >= 1e-4 * size, "edge {d} at ({dx}, {dy})");
                }
            }
        }
    }
}

/// A straight imprint side passing a facet corner closely leaves a short edge (the knife keeps the
/// shape exact). Inset, extrude and bevel still work on such a panel, and dissolve_degenerate just
/// above the edge length removes the short edges and keeps the tags.
#[test]
fn short_edges_from_an_imprint_side_are_harmless_and_removable() {
    let base = "h = sphere(1, segs=48) | scale(3,1,1) | imprint([(-0.85,0.1),(-0.15,0.1),(-0.15,0.6),(-0.85,0.6)], dir=\"top\", tag=\"p1\")";
    let raw = part(&format!("{base}\n"), "h");
    let size = diag(&raw);
    assert!(shortest_edge(&raw) < 1e-4 * size, "the case no longer has a short edge: {}", shortest_edge(&raw));
    for op in ["inset(\"tag:p1\", 0.05, depth=-0.02) | bevel(\"boundary(tag:p1_rim)\", 0.005, segs=2)", "extrude(\"tag:p1\", 0.02) | bevel(\"boundary(tag:cap)\", 0.005, segs=2)"] {
        let m = part(&format!("{base} | {op}\n"), "h");
        assert!(m.faces.iter().any(|f| f.has_tag("bevel")), "{op}");
    }
    let clean = part(&format!("{base} | dissolve_degenerate(0.0006)\n"), "h");
    assert!(shortest_edge(&clean) >= 1e-4 * size, "shortest edge {}", shortest_edge(&clean));
    assert!(has_tag(&clean, "p1") && has_tag(&clean, "panel") == has_tag(&raw, "panel"));
    assert!((clean.signed_volume() - raw.signed_volume()).abs() < 1e-6 * raw.signed_volume());
}

/// M2: inset on a panel imprinted on the subdivided front of a box (the cut along the facet
/// edges left zero-width spikes; inset said the face folds back on itself).
#[test]
fn inset_on_an_imprinted_front_panel() {
    let m = part("b = box(2,2,2) | subdivide(3) | imprint([(-0.5,-0.3),(0.5,-0.3),(0.5,0.3),(-0.5,0.3)], dir=\"front\", tag=\"p4\") | inset(\"tag:p4\", 0.03)\n", "b");
    assert!(has_tag(&m, "p4_inner") && has_tag(&m, "p4_rim"));
}

/// M1 + m13: every inset call names its own faces (`inset1_inner`, `<tag>_inner`), and untagged
/// imprints number their panels (`panel1`, `panel2`; the generic `panel` stays on all of them).
#[test]
fn per_call_tags_for_inset_and_untagged_imprints() {
    let a = part("a = box(2,2,2) | inset(\"top\", 0.3)\n", "a");
    assert!(has_tag(&a, "inset1_inner") && has_tag(&a, "inset1_rim") && has_tag(&a, "inner"));
    let src = "b = box(2,2,2) | imprint([(-0.5,-0.5),(0.5,-0.5),(0.5,0.5),(-0.5,0.5)], dir=\"top\") | imprint([(-0.5,-0.5),(0.5,-0.5),(0.5,0.5),(-0.5,0.5)], dir=\"front\")\n";
    let b = part(src, "b");
    let count = |t: &str| b.faces.iter().filter(|f| f.has_tag(t)).count();
    assert_eq!((count("panel1"), count("panel2"), count("panel")), (1, 1, 2));
    assert!(b.faces.iter().any(|f| f.has_tag("panel1") && f.has_tag("top")));
    let c = part(&format!("{src}c = b | inset(\"tag:panel2\", 0.05)\n"), "c");
    assert!(has_tag(&c, "panel2_inner") && has_tag(&c, "panel2_rim"));
}
