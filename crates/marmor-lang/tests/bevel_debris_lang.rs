//! A bevel swept along a rim on a finely tessellated surface leaves no debris.
//!
//! The dispenser hull's panels are imprinted, sunk and their rims bevelled one after the other.
//! The rim of a panel runs across the hull's fine facets, so the bevel is swept along it and
//! imprinted: the swept profile crossed the facet edges right beside its own ring edges, which
//! left about 500 edges shorter than 1e-4 of the part on each rim (0.05 mm and less on a 0.5 mm
//! bevel). They are merged now (both ends new, less than a tenth of the width apart), and a face
//! a merged point bent is split into triangles.

use marmor_core::fmath::Fmath;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::Scene;
use marmor_lang::{eval_script, Dialect};
use std::collections::HashSet;

const HULL: &str = include_str!("fixtures/hull_panel_tube_bevel.marmor");

fn part(src: &str, name: &str) -> PolyMesh {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("-> {e}"));
    assert!(obs.ok, "script failed");
    s.get_part(name).map(|m| (**m).clone()).unwrap_or_else(|e| panic!("no part {name}: {e:?}"))
}

fn key(p: Vec3) -> (u64, u64, u64) {
    ((p.x + 0.0).to_bits(), (p.y + 0.0).to_bits(), (p.z + 0.0).to_bits())
}

#[test]
fn swept_rim_bevel_leaves_no_short_edges_and_flat_faces() {
    let before = part(&HULL.replace("  | bevel(\"boundary(tag:panel0l_rim)\", 0.5, segs=2)\n", ""), "hull_skin");
    let after = part(HULL, "hull_skin");
    assert!(after.faces.len() > before.faces.len(), "the rim was not bevelled");
    let bb = after.aabb();
    let size = bb.size().len();
    let old: HashSet<_> = before.verts.iter().map(|&p| key(p)).collect();
    // No edge shorter than 1e-4 of the part among the bevel's own edges (there were 425 here).
    let mut short = 0;
    for f in &after.faces {
        let k = f.verts.len();
        for i in 0..k {
            let (a, b) = (f.verts[i], f.verts[(i + 1) % k]);
            if a < b && !(old.contains(&key(after.verts[a])) && old.contains(&key(after.verts[b]))) && (after.verts[a] - after.verts[b]).len() < 1e-4 * size {
                short += 1;
            }
        }
    }
    assert_eq!(short, 0, "edges shorter than 1e-4 of the part along the bevel");
    // Every face the bevel made or cut is flat (a merged point does not bend a face).
    for fi in 0..after.faces.len() {
        let f = &after.faces[fi];
        if f.verts.len() <= 3 || f.verts.iter().all(|&v| old.contains(&key(after.verts[v]))) {
            continue;
        }
        let n = after.face_normal(fi);
        let c = after.face_centroid(fi);
        let bent = f.verts.iter().map(|&v| (after.verts[v] - c).dot(n).abs()).fold(0.0, f64::fmax);
        assert!(bent < 1e-9 * size, "face {fi} ({} points) is bent by {bent:.2e}", f.verts.len());
    }
    // The volume changes by the bevel's own (two 0.5 mm bands round a 90 mm rim, one taking off,
    // one filling in; the merge moves points by under 0.05 mm).
    let d = (before.signed_volume() - after.signed_volume()).abs();
    assert!(d > 1e-3 && d < 50.0, "the bevel changed the volume by {d:.3} mm3");
}
