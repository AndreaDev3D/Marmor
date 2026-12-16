//! Vertex-moving operations keep the faces they were given (quads stay quads, n-gons stay
//! n-gons, as in Blender); only a face that is no longer a valid polygon is split.

use marmor_core::deform::deform_simple;
use marmor_core::deformers::{self as df, DisplaceOpts, Influence, TexSpace, TextureOpts};
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh_tools::{cast, subdivide, CastShape};
use marmor_core::noise::Texture;
use marmor_core::validity::{polygon_is_valid, split_invalid_polygons};
use marmor_core::PolyMesh;

const BUDGET: usize = 1_000_000;

fn sub_box(sx: f64, sy: f64, sz: f64, levels: usize) -> PolyMesh {
    subdivide(&marmor_core::primitives::make_box(sx, sy, sz, 1), levels, BUDGET, 1).expect("test fixture is valid")
}

fn assert_solid(m: &PolyMesh) {
    let inv = MeshInvariants::compute(m);
    assert!(inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0 && inv.consistent_winding, "{inv:?}");
}

#[test]
fn deformers_keep_quads() {
    let b = sub_box(2.0, 2.0, 2.0, 2);
    assert_eq!(b.faces.len(), 96);
    let ball = cast(&b, CastShape::Sphere, 1.0, 'z', 0.0, 0, BUDGET, 2).unwrap();
    assert_solid(&ball);
    assert_eq!(ball.faces.len(), 96, "cast keeps every quad");
    assert!(ball.faces.iter().all(|f| f.verts.len() == 4));
    let b3 = sub_box(2.0, 2.0, 2.0, 3);
    let tw = deform_simple(&b3, "twist", 'z', 90.0, 0.0, 0, 2).unwrap();
    assert_solid(&tw);
    assert_eq!((tw.verts.len(), tw.faces.len()), (b3.verts.len(), 384), "a subdivided part is twisted as it is");
    let tex = TextureOpts { texture: Texture::parse("noise").unwrap(), scale: 3.0, space: TexSpace::Local, seed: 0 };
    let d = df::displace(&b3, &DisplaceOpts { strength: 0.1, ..Default::default() }, &tex, BUDGET, 2).unwrap();
    assert_eq!(d.faces.len(), 384);
    // Bend moves a bare box as it is (Blender's Simple Deform); subdivs= slices it so it can
    // curve, splitting the side quads into quads (never triangles).
    let bare = marmor_core::primitives::make_box(0.4, 0.4, 4.0, 1);
    let moved = deform_simple(&bare, "bend", 'z', 90.0, 0.0, 0, 2).unwrap();
    assert_eq!((moved.verts.len(), moved.faces.len()), (8, 6));
    let bent = deform_simple(&bare, "bend", 'z', 90.0, 0.0, 8, 2).unwrap();
    assert_solid(&bent);
    assert_eq!((bent.verts.len(), bent.faces.len()), (36, 34));
    assert!(bent.faces.iter().all(|f| f.verts.len() == 4));
    let _ = Influence::all();
}

#[test]
fn subsurf_after_a_deformer_matches_blender_counts() {
    // Blender: cube, 3 cuts, Cast 0.6, Subdivision 1 -> 386 vertices, 384 quads, volume 8.105932.
    let b = sub_box(2.0, 2.0, 2.0, 2);
    let ball = cast(&b, CastShape::Sphere, 0.6, 'z', 0.0, 0, BUDGET, 2).unwrap();
    let s = marmor_core::ops::subsurf_catmull_clark(&ball, 1, 3);
    assert_solid(&s);
    assert_eq!((s.verts.len(), s.faces.len()), (386, 384));
    assert!((s.signed_volume() - 8.105932).abs() < 1e-4, "{}", s.signed_volume());
}

#[test]
fn laplacian_smooth_preserves_blenders_volume_measure() {
    // Blender 5.1: cube of side 2, 7 cuts, Smooth Laplacian lambda 1, 5 repeats -> 2.134382
    // across, volume 8.004417 (shorter-diagonal split). Blender keeps the volume of the faces
    // fanned from their first corner; keeping the shorter-diagonal volume instead (the quads
    // are bent now) gave 2.13399 / 8.000001.
    let b = sub_box(2.0, 2.0, 2.0, 3);
    let opts = df::LaplacianSmoothOpts { lambda: 1.0, iterations: 5, ..Default::default() };
    let m = df::laplacian_smooth(&b, &opts).unwrap();
    assert_eq!(m.faces.len(), 384);
    let size = m.aabb().size().x;
    assert!((size - 2.134382).abs() < 1e-4, "{size}");
    assert!((m.signed_volume() - 8.004417).abs() < 1e-3, "{}", m.signed_volume());
}

#[test]
fn only_invalid_polygons_are_split() {
    // A bent quad (one corner lifted) is valid and kept.
    let mut m = PolyMesh::new();
    m.verts = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.3), Vec3::new(0.0, 1.0, 0.0)];
    m.add_face(vec![0, 1, 2, 3], 1, None);
    assert!(polygon_is_valid(&m, 0));
    let before = m.clone();
    assert_eq!(split_invalid_polygons(&before, &mut m), 0);
    assert_eq!(m.faces[0].verts.len(), 4);
    // A bow-tie (two corners swapped over) crosses itself: split into the triangles of its old layout.
    let mut bow = before.clone();
    bow.verts[2] = Vec3::new(0.0, 1.0, 0.0);
    bow.verts[3] = Vec3::new(1.0, 1.0, 0.0);
    assert!(!polygon_is_valid(&bow, 0));
    assert_eq!(split_invalid_polygons(&before, &mut bow), 1);
    assert_eq!(bow.faces.len(), 2);
    assert!(bow.faces.iter().all(|f| f.verts.len() == 3));
    // A pentagon folded over itself in projection.
    let mut p = PolyMesh::new();
    p.verts = vec![
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(2.0, 0.0, 0.0),
        Vec3::new(2.0, 2.0, 0.0),
        Vec3::new(1.0, -1.0, 0.0),
        Vec3::new(0.0, 2.0, 0.0),
    ];
    p.add_face(vec![0, 1, 2, 3, 4], 1, None);
    assert!(!polygon_is_valid(&p, 0));
}
