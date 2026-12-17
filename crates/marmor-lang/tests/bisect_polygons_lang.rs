//! `symmetrize()` and `mirror(bisect=true)` cut a concave face the plane crosses into whole
//! polygons, as Blender's bisect does (QA round 4: a plate with a hole was fanned into slivers).

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

#[test]
fn symmetrize_keeps_cut_faces_whole() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        "a = box(2,2,0.5) | cut(cyl(0.4,2)) | symmetrize()\nb = box(2,2,0.5) | cut(cyl(0.4,2)) | mirror(x, bisect=true)",
    )
    .unwrap_or_else(|e| panic!("eval: {e}"));
    assert!(obs.ok, "{}", obs.text);
    for (name, faces) in [("a", 50), ("b", 50)] {
        let m = s.get_part(name).expect("part");
        let inv = MeshInvariants::compute(m);
        assert!(inv.is_valid() && inv.genus == 1, "{name}: {inv:?}");
        // Blender: 76 vertices; its boolean leaves each cap as two polygons (20 + 20), Marmor's as four
        // around the hole (four corner cuts, a symmetric layout: face_restore), so more faces here.
        assert_eq!((m.verts.len(), m.faces.len()), (76, faces), "{name}");
        let smallest = (0..m.faces.len()).map(|f| m.face_area(f)).fold(f64::MAX, f64::fmin);
        assert!(smallest > 1e-3, "{name}: a sliver of area {smallest}");
        // The top cap: the halves of the boolean's four cap polygons (Blender, from two: 7, 7, 16, 16).
        let mut top: Vec<usize> = m.faces.iter().filter(|f| f.verts.iter().all(|&v| (m.verts[v].z - 0.25).abs() < 1e-9)).map(|f| f.verts.len()).collect();
        top.sort_unstable();
        assert_eq!(top, vec![7, 7, 7, 7, 11, 11], "{name}");
    }
}

/// QA round 4 m7: `subsurf(1, crease=true)` on an L prism or a holed plate folds the concave cap
/// n-gon's fan (Blender too). The refusal names the cause and the way out, not bevel/shell.
#[test]
fn creased_subsurf_of_a_concave_ngon_names_the_fold() {
    for src in [
        "a = extrude2d([(0,0),(2,0),(2,0.6),(0.7,0.6),(0.7,1.5),(0,1.5)], 0, 0.5) | subsurf(1, crease=true)",
        "a = box(2,2,0.5) | cut(cyl(0.4,2)) | subsurf(1, crease=true)",
    ] {
        let mut s = Scene::new();
        s.strict_manifold = true;
        let err = match eval_script(&mut s, Dialect::Pipe, src) {
            Err(e) => e,
            Ok(o) => {
                assert!(!o.ok, "{src}: expected a refusal, got {}", o.text);
                o.text
            }
        };
        assert!(err.contains("subsurf") && err.contains("concave n-gon") && err.contains("triangulate(min_verts=5)"), "{src}: {err}");
        assert!(!err.contains("bevel/shell/solidify"), "{src}: {err}");
        // The way out it names works.
        let fixed = src.replace("| subsurf(", "| triangulate(min_verts=5) | subsurf(");
        let mut s2 = Scene::new();
        s2.strict_manifold = true;
        let obs = eval_script(&mut s2, Dialect::Pipe, &fixed).unwrap_or_else(|e| panic!("{fixed}: {e}"));
        assert!(obs.ok, "{fixed}: {}", obs.text);
    }
}
