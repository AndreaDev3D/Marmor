//! Bevelled boxes against Blender 5.1.
//!
//! - A bevel clamped so that two bands meet across a face keeps Blender's all-quad topology:
//!   `box(2,2,0.2) | bevel("all", 0.3, segs=2)` clamps to 0.1 (half the slab), and Blender gives
//!   54 quads on 56 vertices, volume 0.753089. (The curve bevel once took over there, narrowing
//!   the side strips and filling the corners with triangles: V=56 F=78.)
//! - Smooth shading by angle of a bevelled box (`harden_normals=false`, Blender's default; Marmor
//!   hardens by default): the corner patches are bent quads, which Blender
//!   shades with their polygon (Newell) normal and corner angles measured in space; they were
//!   once shaded as triangles, 1.67 deg off Blender at the patch corners.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};
use std::collections::{HashMap, HashSet};

fn part(src: &str, name: &str) -> PolyMesh {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    PolyMesh::clone(s.get_part(name).expect("part"))
}

/// Blender's corner normals after Set Sharp by Angle + Shade Smooth: fans around each vertex split
/// at edges sharper than `angle_deg`, each face's Newell normal weighted by the corner's angle in
/// space.
fn blender_corner_normals(m: &PolyMesh, angle_deg: f64) -> Vec<Vec<Vec3>> {
    let fnorm: Vec<Vec3> = (0..m.faces.len()).map(|f| m.face_normal(f).normalized()).collect();
    let ct = angle_deg.to_radians().fcos();
    let mut ef: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (fi, f) in m.faces.iter().enumerate() {
        for i in 0..f.verts.len() {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % f.verts.len()]);
            ef.entry((a.min(b), a.max(b))).or_default().push(fi);
        }
    }
    let sharp: HashSet<(usize, usize)> =
        ef.iter().filter(|(_, fs)| fs.len() != 2 || fnorm[fs[0]].dot(fnorm[fs[1]]) < ct - 1e-9).map(|(e, _)| *e).collect();
    m.faces
        .iter()
        .enumerate()
        .map(|(fi, f)| {
            f.verts
                .iter()
                .map(|&v| {
                    let mut fan = vec![fi];
                    let mut i = 0;
                    while i < fan.len() {
                        let g = &m.faces[fan[i]].verts;
                        let k = g.iter().position(|&x| x == v).expect("the fan's faces hold the vertex");
                        for w in [g[(k + 1) % g.len()], g[(k + g.len() - 1) % g.len()]] {
                            let e = (v.min(w), v.max(w));
                            if sharp.contains(&e) {
                                continue;
                            }
                            for &h in &ef[&e] {
                                if !fan.contains(&h) {
                                    fan.push(h);
                                }
                            }
                        }
                        i += 1;
                    }
                    let mut acc = Vec3::ZERO;
                    for &g in &fan {
                        let gv = &m.faces[g].verts;
                        let k = gv.iter().position(|&x| x == v).expect("the fan's faces hold the vertex");
                        let p = m.verts[v];
                        let e1 = (m.verts[gv[(k + gv.len() - 1) % gv.len()]] - p).normalized();
                        let e2 = (m.verts[gv[(k + 1) % gv.len()]] - p).normalized();
                        acc += fnorm[g] * e1.dot(e2).clamp(-1.0, 1.0).facos();
                    }
                    acc.normalized()
                })
                .collect()
        })
        .collect()
}

#[test]
fn bevelled_box_shades_like_blender() {
    for src in [
        "b = box(2,1,0.5) | bevel(\"all\", 0.1, segs=2, harden_normals=false) | smooth(angle=40, weighted=false)",
        "b = box(2,1,0.5) | bevel(\"all\", 0.1, segs=3, harden_normals=false) | smooth(angle=40, weighted=false)",
        "b = box(2,1,0.5) | bevel(\"all\", 0.1, segs=4, harden_normals=false) | smooth(angle=60, weighted=false)",
    ] {
        let m = part(src, "b");
        let ours = m.compute_corner_normals();
        let theirs = blender_corner_normals(&m, if src.contains("60") { 60.0 } else { 40.0 });
        let mut worst = 0.0f64;
        for (a, b) in ours.iter().flatten().zip(theirs.iter().flatten()) {
            worst = worst.fmax(a.dot(*b).clamp(-1.0, 1.0).facos().to_degrees());
        }
        eprintln!("{src}: worst {worst:.5} deg");
        assert!(worst < 1e-3, "{src}: shading {worst} deg off Blender's rule");
    }
}

#[test]
fn clamped_slab_bevel_is_all_quads_like_blender() {
    let m = &part("p = box(2,2,0.2) | bevel(\"all\", 0.3, segs=2)", "p");
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0, "{inv:?}");
    let mut kinds = [0usize; 6];
    for f in &m.faces {
        kinds[f.verts.len().min(5)] += 1;
    }
    let tris = kinds[3];
    let quads = kinds[4];
    let ngons = kinds[5];
    eprintln!("V={} F={} tris={tris} quads={quads} ngons={ngons} vol={:.6}", m.verts.len(), m.faces.len(), inv.signed_volume);
    assert_eq!(m.verts.len(), 56);
    assert_eq!((tris, quads, ngons), (0, 54, 0), "face kinds (tris, quads, n-gons)");
    assert!((inv.signed_volume - 0.753089).abs() < 1e-4, "volume {} vs Blender 0.753089", inv.signed_volume);
}
