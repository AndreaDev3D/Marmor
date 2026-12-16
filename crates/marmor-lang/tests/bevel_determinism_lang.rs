//! The same script gives the same part every run: vertex positions bit for bit, faces, tags,
//! stored marks and the shading normals the exports write. (Choices made in hash order once gave
//! different bevel bands and different shading from run to run.)

use marmor_core::mesh::PolyMesh;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};
use std::hash::{Hash, Hasher};

fn hash_of<T: Hash>(x: &T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}

/// (geometry, faces and tags, marks, shading normals)
fn hashes(m: &PolyMesh) -> [u64; 4] {
    let verts: Vec<[u64; 3]> = m.verts.iter().map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect();
    let faces: Vec<(Vec<usize>, Vec<String>)> = m.faces.iter().map(|f| (f.verts.to_vec(), f.tags.to_vec())).collect();
    let marks = (m.marks.sharp.clone(), m.marks.seams.clone(), m.smooth_angle_deg.map(f64::to_bits));
    let normals: Vec<Vec<[u64; 3]>> = m
        .compute_corner_normals()
        .iter()
        .map(|cs| cs.iter().map(|n| [n.x.to_bits(), n.y.to_bits(), n.z.to_bits()]).collect())
        .collect();
    [hash_of(&verts), hash_of(&faces), hash_of(&marks), hash_of(&normals)]
}

fn run(src: &str) -> [u64; 4] {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}\n-> {e}"));
    assert!(obs.ok, "{src}");
    hashes(s.get_part("h").expect("part h"))
}

const HULL: &str = "h = sphere(1, segs=48) | scale(3,1,1) | imprint([(-1,-0.4),(1,-0.4),(1,0.4),(-1,0.4)], dir=\"top\", tag=\"panel\")";

#[test]
fn panel_inset_bevel_fillet_and_groove_are_the_same_every_run() {
    let cases = [
        format!("{HULL} | inset(\"tag:panel\", 0.05, depth=-0.03)"),
        format!("{HULL} | inset(\"tag:panel\", 0.05, depth=0.03)"),
        format!("{HULL} | inset(\"tag:panel\", 0.05, depth=-0.03) | bevel(\"boundary(tag:rim)\", 0.01, segs=2)"),
        format!("{HULL} | inset(\"tag:panel\", 0.05, depth=-0.03) | bevel(\"boundary(tag:inner)\", 0.01, segs=2)"),
        format!("{HULL} | extrude(\"tag:panel\", 0.03) | fillet(0.01, edges=\"boundary(tag:cap)\", segs=4)"),
        format!("{HULL} | extrude(\"tag:panel\", -0.03) | bevel(\"boundary(tag:cap)\", 0.01, segs=2)"),
    ];
    let names = ["geometry", "faces", "marks", "shading normals"];
    for src in &cases {
        let first = run(src);
        for i in 1..10 {
            let h = run(src);
            for k in 0..4 {
                assert_eq!(h[k], first[k], "{src}\nrun {i}: the {} differ from run 0", names[k]);
            }
        }
    }
}
