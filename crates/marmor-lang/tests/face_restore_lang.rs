//! Boolean-backed operations give polygons back: untouched faces exactly as they were, cut faces
//! as one polygon per flat piece (two around a hole), no triangle fans.

use marmor_core::attributes::Domain;
use marmor_core::boolean::has_self_intersections;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};
use std::collections::{BTreeMap, HashSet};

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

/// Face sizes: number of corners -> count.
fn sides(m: &PolyMesh) -> BTreeMap<usize, usize> {
    let mut h = BTreeMap::new();
    for f in &m.faces {
        *h.entry(f.verts.len()).or_insert(0) += 1;
    }
    h
}

fn bits(p: Vec3) -> [u64; 3] {
    [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]
}

/// A face as its corner positions, rotated to start at the smallest (same loop, same direction).
fn loop_key(m: &PolyMesh, fi: usize) -> Vec<[u64; 3]> {
    let mut k: Vec<[u64; 3]> = m.faces[fi].verts.iter().map(|&v| bits(m.verts[v])).collect();
    let s = (0..k.len()).min_by_key(|&i| k[i]).unwrap_or(0);
    k.rotate_left(s);
    k
}

/// Faces of `before` that come back in `after` with exactly the same vertex loop.
fn kept_faces(before: &PolyMesh, after: &PolyMesh) -> Vec<(usize, usize)> {
    let mut idx = std::collections::HashMap::new();
    for fi in 0..after.faces.len() {
        idx.insert(loop_key(after, fi), fi);
    }
    (0..before.faces.len()).filter_map(|fi| idx.get(&loop_key(before, fi)).map(|&g| (fi, g))).collect()
}

#[test]
fn pocket_plate_mirror_and_bisect_keep_their_polygons() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
base = box(2,2,1) | subdivide(1)
pocket = base | extrude("top and x>0 and y>0", -0.2)
plain = box(2,2,0.4)
plate = plain | cut(cyl(0.4,1))
mir = box(1,1,1) | move(0.5,0,0) | mirror("x")
ball = sphere(1)
half = ball | bisect(normal=(1,0,0))
whole = half | mirror(x, merge=0.001)
"#,
    )
    .expect("script");
    assert!(obs.ok, "{}", obs.text);
    for n in ["pocket", "plate", "mir", "half", "whole"] {
        assert_solid(n, part(&s, n));
    }

    // Pocket in a corner of the subdivided box: 24 quads and the two side quads the notch
    // reaches into as pentagons (Blender: 30 vertices, 28 quads with overlapping walls).
    let (base, pocket) = (part(&s, "base"), part(&s, "pocket"));
    assert_eq!((pocket.verts.len(), pocket.faces.len()), (29, 26));
    assert_eq!(sides(pocket), BTreeMap::from([(4, 24), (5, 2)]));
    assert!((pocket.signed_volume() - 3.8).abs() < 1e-12);
    // Every face of the box away from the corner comes back with the same vertex loop.
    let kept = kept_faces(base, pocket);
    assert_eq!(kept.len(), 19, "{kept:?}");
    for &(fi, g) in &kept {
        assert_eq!(base.faces[fi].tags, pocket.faces[g].tags);
        assert_eq!(base.faces[fi].mat_id, pocket.faces[g].mat_id);
    }

    // Plate with a hole: sides stay quads, the hole wall is 32 quads, each cap four polygons
    // around the hole, one per corner (Blender: the same 72 vertices, each cap two polygons, 40
    // faces; Marmor's four corner cuts keep the plate's symmetry).
    let (plain, plate) = (part(&s, "plain"), part(&s, "plate"));
    assert_eq!((plate.verts.len(), plate.faces.len()), (72, 44));
    assert_eq!(sides(plate).get(&4), Some(&36));
    assert_eq!(kept_faces(plain, plate).len(), 4);
    for z in [0.2, -0.2] {
        let caps: Vec<usize> = (0..plate.faces.len())
            .filter(|&fi| plate.faces[fi].verts.iter().all(|&v| (plate.verts[v].z - z).abs() < 1e-12))
            .collect();
        assert_eq!(caps.len(), 4, "cap at z={z}");
        let corners: usize = caps.iter().map(|&fi| plate.faces[fi].verts.len()).sum();
        // 4 box corners and 32 rim points, with the four cuts' eight ends counted twice.
        assert_eq!(corners, 36 + 8, "cap at z={z}");
    }

    // Mirror with the default union: the two touching boxes become one box of 10 quads.
    let mir = part(&s, "mir");
    assert_eq!((mir.verts.len(), mir.faces.len()), (12, 10));
    assert_eq!(sides(mir), BTreeMap::from([(4, 10)]));

    // Bisect keeps the sphere's quads and the cap is one polygon; mirrored back it is the
    // sphere again.
    let (ball, half, whole) = (part(&s, "ball"), part(&s, "half"), part(&s, "whole"));
    assert_eq!(half.faces.len(), ball.faces.len() / 2 + 1);
    assert_eq!(half.faces.iter().filter(|f| f.verts.len() > 4).count(), 1);
    assert_eq!((whole.verts.len(), whole.faces.len()), (ball.verts.len(), ball.faces.len()));
    assert_eq!(sides(whole), sides(ball));
}

#[test]
fn loop_cut_works_after_booleans() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
b = box(2,2,1) | subdivide(1) | extrude("top and x>0 and y>0", -0.2)
b1 = b | loop_cut((-1,-1,-0.25), cuts=1)
b2 = b | loop_cut((-0.5,-1,-0.5), cuts=2)
p = box(2,2,0.4) | cut(cyl(0.4,1))
p1 = p | loop_cut((-1,-1,0), cuts=1)
p2 = p | loop_cut((0.4,0,0), cuts=1)
"#,
    )
    .expect("loop cuts after booleans");
    for n in ["b1", "b2", "p1", "p2"] {
        let m = part(&s, n);
        assert_solid(n, m);
        let v0 = part(&s, if n.starts_with('b') { "b" } else { "p" }).signed_volume();
        assert!((m.signed_volume() - v0).abs() < 1e-9, "{n}");
    }
    // Around the box sides (8 quads), down the hole wall (32 quads).
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("8 faces split"), "{}", obs.text);
    assert!(obs.text.contains("32 faces split"), "{}", obs.text);
}

#[test]
fn sphere_cut_keeps_untouched_quads_and_layers() {
    let mut s = strict();
    let obs = eval_script(
        &mut s,
        Dialect::Pipe,
        r#"
ball = sphere(1, segs=48)
cut1 = ball | cut(box(1,1,1) | move(0.7,0.7,0.7))
lay = box(2,2,1) | subdivide(1) | attr("fid", expr="index", domain="face", type="int") | attr("w", expr="x + 2*y", domain="point")
lay2 = lay | extrude("top and x>0 and y>0", -0.2)
"#,
    )
    .expect("script");
    assert!(obs.ok, "{}", obs.text);
    let (ball, cut1) = (part(&s, "ball"), part(&s, "cut1"));
    assert_solid("cut1", cut1);
    // Every sphere face the box does not reach comes back as it was.
    let lo = Vec3::new(0.2, 0.2, 0.2);
    let reached: HashSet<usize> = (0..ball.faces.len())
        .filter(|&fi| ball.faces[fi].verts.iter().any(|&v| {
            let p = ball.verts[v];
            p.x > lo.x - 0.1 && p.y > lo.y - 0.1 && p.z > lo.z - 0.1
        }))
        .collect();
    let kept: HashSet<usize> = kept_faces(ball, cut1).into_iter().map(|(f, _)| f).collect();
    for fi in 0..ball.faces.len() {
        if !reached.contains(&fi) {
            assert!(kept.contains(&fi), "untouched sphere face {fi} changed");
        }
    }
    assert!(cut1.faces.len() < ball.faces.len(), "{} faces", cut1.faces.len());

    // Layers: faces copy their source face's value, points interpolate (w is linear).
    let (lay, lay2) = (part(&s, "lay"), part(&s, "lay2"));
    let layer = |m: &PolyMesh, n: &str| m.attrs.layers.iter().find(|l| l.name == n).cloned().unwrap_or_else(|| panic!("layer {n}"));
    let (f0, f1) = (layer(lay, "fid"), layer(lay2, "fid"));
    assert_eq!(f1.domain, Domain::Face);
    for (fi, g) in kept_faces(lay, lay2) {
        assert_eq!(f0.get(fi), f1.get(g), "face {fi}");
    }
    let w = layer(lay2, "w");
    for (vi, p) in lay2.verts.iter().enumerate() {
        assert!((w.get(vi)[0] as f64 - (p.x + 2.0 * p.y)).abs() < 1e-5, "w at {p:?}");
    }
}
