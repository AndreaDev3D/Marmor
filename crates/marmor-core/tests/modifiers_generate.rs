//! Generate modifiers: merge by distance (G12), mirror / symmetrize (G6), array options (G1).

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::modifiers::{self as md, ArrayOpts, MergeMode, MirrorOpts, MirrorPlane};
use marmor_core::primitives::{make_box, make_cone, make_sphere};
use marmor_core::PolyMesh;

fn solid_ok(m: &PolyMesh) -> MeshInvariants {
    let inv = MeshInvariants::compute(m);
    assert!(!m.surface, "expected a solid");
    assert!(inv.is_valid_solid(), "{inv:?}");
    inv
}

fn boxed(sx: f64, sy: f64, sz: f64, at: Vec3) -> PolyMesh {
    let mut m = make_box(sx, sy, sz, 1);
    m.translate(at);
    m
}

#[test]
fn merge_joins_touching_boxes_into_one_solid() {
    let mut two = boxed(1.0, 1.0, 1.0, Vec3::ZERO);
    two.append_mesh(&boxed(1.0, 1.0, 1.0, Vec3::new(1.0, 0.0, 0.0)));
    assert_eq!(MeshInvariants::compute(&two).components, 2);
    let (out, rep) = md::merge_by_distance(&two, 1e-4, MergeMode::All).unwrap();
    assert_eq!(rep.merged_verts, 4);
    assert_eq!(rep.removed_faces, 2, "the two touching faces are an inner wall");
    let inv = solid_ok(&out);
    assert_eq!((inv.verts, inv.faces, inv.components), (12, 10, 1));
    assert!((inv.volume - 2.0).abs() < 1e-12);
    // Connected mode only collapses edges: the boxes share no edge, nothing merges.
    let (same, rep) = md::merge_by_distance(&two, 1e-4, MergeMode::Connected).unwrap();
    assert_eq!(rep.merged_verts, 0);
    assert_eq!(same.verts.len(), 16);
}

#[test]
fn merge_moves_clusters_to_their_mean_and_collapses_short_edges() {
    // A box whose top corner at +x+y is doubled by a 1e-3 sliver: connected mode collapses it.
    let mut m = boxed(1.0, 1.0, 1.0, Vec3::ZERO);
    let n = m.verts.len();
    m.append_mesh(&boxed(1.0, 1.0, 1.0, Vec3::new(1.0005, 0.0, 0.0)));
    let (out, rep) = md::merge_by_distance(&m, 1e-3, MergeMode::All).unwrap();
    assert_eq!(rep.merged_verts, 4);
    let inv = solid_ok(&out);
    assert_eq!(inv.components, 1);
    // Merged seam vertices sit halfway across the gap.
    assert!(out.verts.iter().any(|v| (v.x - 0.50025).abs() < 1e-12), "seam at the mean x");
    assert!(n == 8);
    // A distance that collapses the part is refused.
    let err = md::merge_by_distance(&boxed(1.0, 1.0, 1.0, Vec3::ZERO), 1.0, MergeMode::All).unwrap_err();
    assert!(err.contains("zero volume"), "{err}");
    assert!(md::merge_by_distance(&boxed(1.0, 1.0, 1.0, Vec3::ZERO), -1.0, MergeMode::All).is_err());
}

#[test]
fn merge_closes_a_surface_into_a_solid() {
    // Two open trays (no lid) facing each other: welding their rims gives a closed box.
    let tray = marmor_core::surface::delete_faces(&boxed(1.0, 1.0, 1.0, Vec3::ZERO), &marmor_core::FaceSelector::parse_simple("top").unwrap())
        .unwrap()
        .0;
    assert!(tray.surface);
    let mut lid = tray.clone();
    lid.scale(Vec3::new(1.0, 1.0, -1.0));
    lid.translate(Vec3::new(0.0, 0.0, 1.0));
    let mut pair = tray;
    pair.append_mesh(&lid);
    let (out, rep) = md::merge_by_distance(&pair, 1e-6, MergeMode::All).unwrap();
    assert_eq!(rep.merged_verts, 4);
    let inv = solid_ok(&out);
    assert!((inv.volume - 2.0).abs() < 1e-12, "{inv:?}");
}

fn mirror_opts(planes: Vec<MirrorPlane>) -> MirrorOpts {
    MirrorOpts { planes, union: true, bisect: false, flip: false, merge: None }
}

#[test]
fn mirror_several_axes_and_any_plane() {
    let quarter = boxed(1.0, 1.0, 1.0, Vec3::new(0.5, 0.5, 0.0));
    let planes = vec![MirrorPlane::axis('x', Vec3::ZERO).unwrap(), MirrorPlane::axis('y', Vec3::ZERO).unwrap()];
    let out = md::mirror(&quarter, &mirror_opts(planes), 1).unwrap();
    let inv = solid_ok(&out);
    assert!((inv.volume - 4.0).abs() < 1e-9, "{inv:?}");
    assert_eq!(inv.bbox_min, [-1.0, -1.0, -0.5]);
    assert_eq!(inv.components, 1);

    // Plane x + y = 2 (through (2,0,0), normal (1,1,0)): the copy's centre is (2,2,0).
    let b = boxed(1.0, 1.0, 1.0, Vec3::ZERO);
    let pl = MirrorPlane::new(Vec3::new(2.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0)).unwrap();
    let out = md::mirror(&b, &mirror_opts(vec![pl]), 1).unwrap();
    let inv = solid_ok(&out);
    assert_eq!(inv.components, 2);
    assert!((inv.volume - 2.0).abs() < 1e-9);
    for (got, want) in inv.bbox_max.iter().zip([2.5, 2.5, 0.5]) {
        assert!((got - want).abs() < 1e-9, "{:?}", inv.bbox_max);
    }
    // An edge contact with the plane would be non-manifold: refused, not returned broken.
    let pl = MirrorPlane::new(Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0)).unwrap();
    assert!(md::mirror(&b, &mirror_opts(vec![pl]), 1).is_err());
}

#[test]
fn mirror_bisect_flip_and_merge() {
    let s = make_sphere(1.0, 24, 12, 1);
    let v0 = MeshInvariants::compute(&s).volume;
    let mut o = mirror_opts(vec![MirrorPlane::axis('x', Vec3::ZERO).unwrap()]);
    o.bisect = true;
    let out = md::mirror(&s, &o, 1).unwrap();
    let inv = solid_ok(&out);
    assert!((inv.volume - v0).abs() < 1e-9, "a symmetric sphere is rebuilt exactly: {} vs {v0}", inv.volume);

    // Off-centre box: bisect keeps x >= 0 (0..1.2), flip keeps x <= 0 (-0.2..0).
    let b = boxed(1.4, 1.0, 1.0, Vec3::new(0.5, 0.0, 0.0));
    let out = md::mirror(&b, &o, 1).unwrap();
    let inv = solid_ok(&out);
    assert!((inv.bbox_max[0] - 1.2).abs() < 1e-12 && (inv.bbox_min[0] + 1.2).abs() < 1e-12);
    assert!((inv.volume - 2.4).abs() < 1e-9);
    o.flip = true;
    let inv = solid_ok(&md::mirror(&b, &o, 1).unwrap());
    assert!((inv.volume - 0.4).abs() < 1e-9, "{inv:?}");
    // Bisect that keeps nothing is an error.
    let far = boxed(1.0, 1.0, 1.0, Vec3::new(3.0, 0.0, 0.0));
    assert!(md::mirror(&far, &o, 1).unwrap_err().contains("flip=false"));

    // merge=0.05 closes a 0.02 gap to the plane: one shell 2 x 1.02 long.
    let gap = boxed(1.0, 1.0, 1.0, Vec3::new(0.52, 0.0, 0.0));
    let mut o = mirror_opts(vec![MirrorPlane::axis('x', Vec3::ZERO).unwrap()]);
    o.merge = Some(0.05);
    let inv = solid_ok(&md::mirror(&gap, &o, 1).unwrap());
    assert_eq!(inv.components, 1);
    assert!((inv.volume - 2.04).abs() < 1e-9, "{inv:?}");
}

#[test]
fn symmetrize_keeps_the_chosen_side() {
    let mut c = make_cone(1.0, 0.2, 2.0, 32, 1);
    c.translate(Vec3::new(0.3, 0.0, 0.0));
    let pl = MirrorPlane::axis('x', Vec3::ZERO).unwrap();
    let neg = solid_ok(&md::symmetrize(&c, pl, -1.0, 1).unwrap());
    assert!((neg.bbox_min[0] + 0.7).abs() < 1e-9 && (neg.bbox_max[0] - 0.7).abs() < 1e-9, "{neg:?}");
    let pos = solid_ok(&md::symmetrize(&c, pl, 1.0, 1).unwrap());
    assert!((pos.bbox_min[0] + 1.3).abs() < 1e-9 && (pos.bbox_max[0] - 1.3).abs() < 1e-9, "{pos:?}");
}

#[test]
fn mirror_surface_with_bisect_stays_a_surface() {
    let g = marmor_core::surface::make_grid(2.0, 2.0, 4, 4, 1).unwrap();
    let mut o = mirror_opts(vec![MirrorPlane::axis('x', Vec3::new(0.5, 0.0, 0.0)).unwrap()]);
    o.bisect = true;
    let out = md::mirror(&g, &o, 1).unwrap();
    let inv = MeshInvariants::compute(&out);
    assert!(out.surface && inv.is_valid_surface(), "{inv:?}");
    // Keeps x in 0.5..1, mirrored to 0..0.5: a 1 x 2 strip.
    assert!((inv.surface_area - 2.0).abs() < 1e-9 && (inv.bbox_min[0]).abs() < 1e-12, "{inv:?}");
    assert_eq!(inv.boundary_loops, 1);
}

fn arr(count: usize, step: Vec3) -> ArrayOpts {
    ArrayOpts { count: Some(count), step, ..ArrayOpts::default() }
}

#[test]
fn array_per_step_rotation_and_scale() {
    let b = boxed(1.0, 1.0, 1.0, Vec3::ZERO);
    let mut o = arr(4, Vec3::new(2.0, 0.0, 0.0));
    o.rot_deg = Vec3::new(0.0, 0.0, 90.0);
    let (out, n) = md::array(&b, &o, 1).unwrap();
    assert_eq!(n, 4);
    let inv = solid_ok(&out);
    // Centres (0,0), (2,0), (2,2), (0,2): a square of four boxes.
    assert_eq!(inv.components, 4);
    for (got, want) in inv.bbox_min.iter().zip([-0.5, -0.5, -0.5]).chain(inv.bbox_max.iter().zip([2.5, 2.5, 0.5])) {
        assert!((got - want).abs() < 1e-9, "{inv:?}");
    }
    let mut o = arr(3, Vec3::new(1.0, 0.0, 0.0));
    o.scale = Vec3::splat(0.5);
    let inv = solid_ok(&md::array(&b, &o, 1).unwrap().0);
    assert!((inv.volume - (1.0 + 0.125 + 0.015625)).abs() < 1e-12, "{inv:?}");
    assert!((inv.bbox_max[0] - 1.625).abs() < 1e-12);
}

#[test]
fn array_fit_relative_merge_and_caps() {
    let b = boxed(0.5, 0.5, 0.5, Vec3::ZERO);
    let o = ArrayOpts { fit_length: Some(4.0), step: Vec3::new(1.0, 0.0, 0.0), ..ArrayOpts::default() };
    let (_, n) = md::array(&b, &o, 1).unwrap();
    assert_eq!(n, 5, "Blender: floor(length / step) + 1");

    let bar = boxed(1.0, 0.3, 0.3, Vec3::ZERO);
    let o = ArrayOpts { count: Some(3), relative: Vec3::new(1.0, 0.0, 0.0), merge: Some(1e-4), ..ArrayOpts::default() };
    let inv = solid_ok(&md::array(&bar, &o, 1).unwrap().0);
    assert_eq!((inv.verts, inv.faces, inv.components), (16, 14, 1));
    assert!((inv.volume - 0.27).abs() < 1e-12);

    let cap = boxed(1.0, 0.6, 0.6, Vec3::ZERO);
    let o = ArrayOpts {
        count: Some(3),
        relative: Vec3::new(1.0, 0.0, 0.0),
        start_cap: Some(cap.clone()),
        end_cap: Some(cap),
        ..ArrayOpts::default()
    };
    let inv = solid_ok(&md::array(&bar, &o, 1).unwrap().0);
    // Caps at -1 and +3: the whole thing spans -1.5 .. 3.5 and is one solid (touching caps unite).
    assert!((inv.bbox_min[0] + 1.5).abs() < 1e-9 && (inv.bbox_max[0] - 3.5).abs() < 1e-9, "{inv:?}");
    assert!((inv.volume - (0.27 + 2.0 * 0.36)).abs() < 1e-9, "{inv:?}");
    assert!(md::array(&bar, &ArrayOpts { count: Some(2), fit_length: Some(3.0), step: Vec3::X, ..ArrayOpts::default() }, 1).is_err());
}

#[test]
fn wireframe_makes_one_strut_per_edge() {
    use marmor_core::wireframe::wireframe;
    let b = boxed(1.0, 1.0, 1.0, Vec3::ZERO);
    let w = wireframe(&b, 0.1, 0.0, true, 1).unwrap();
    let inv = solid_ok(&w);
    // 12 struts joined at 8 corners: genus E - V + 1 = 5, four quads per strut.
    assert_eq!((inv.genus, inv.components, inv.faces), (5, 1, 48));
    // Ridges sit 0.05 along the corner normals: the box grows by 0.05/sqrt(3) per side.
    let grow = 0.05 / 3f64.sqrt();
    assert!((inv.bbox_max[0] - (0.5 + grow)).abs() < 1e-12, "{inv:?}");
    assert!(inv.volume < 0.1 * 12.0 * 0.1, "struts, not a filled box: {}", inv.volume);
    // offset=1 puts the struts outside: nothing below the original surface along the normals.
    let out = wireframe(&b, 0.1, 1.0, true, 1).unwrap();
    assert!((MeshInvariants::compute(&out).bbox_max[0] - (0.5 + 0.1 / 3f64.sqrt())).abs() < 1e-12);
    // A surface grid gets walls on its open edges and becomes a closed solid.
    let g = marmor_core::surface::make_grid(2.0, 2.0, 3, 3, 1).unwrap();
    let inv = solid_ok(&wireframe(&g, 0.05, 0.0, true, 1).unwrap());
    assert_eq!(inv.genus, 9, "24 edges, 16 vertices");
    // replace=false keeps the box: volume above 1.
    let keep = solid_ok(&wireframe(&b, 0.1, 0.0, false, 1).unwrap());
    assert!(keep.volume > 1.0 && keep.components == 1, "{keep:?}");
    assert!(wireframe(&b, 0.0, 0.0, true, 1).is_err());
    assert!(wireframe(&b, 0.1, 2.0, true, 1).is_err());
    assert!(wireframe(&g, 0.1, 0.0, false, 1).is_err(), "a surface has nothing to keep");
}

#[test]
fn array_along_a_path() {
    let b = boxed(0.5, 0.2, 0.2, Vec3::ZERO);
    let straight = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)];
    let o = ArrayOpts { step: Vec3::new(1.0, 0.0, 0.0), along: Some(straight), ..ArrayOpts::default() };
    let (out, n) = md::array(&b, &o, 1).unwrap();
    assert_eq!(n, 10, "(10 - 0.5) / 1 + 1 copies fit");
    let inv = solid_ok(&out);
    assert!(inv.bbox_min[0].abs() < 1e-6 && (inv.bbox_max[0] - 9.5).abs() < 1e-6, "{inv:?}");
    assert!((inv.volume - 10.0 * 0.02).abs() < 1e-9);

    // A quarter circle of radius 5: every vertex stays within the bar's half-width of the arc.
    let arc: Vec<Vec3> = (0..=32).map(|i| {
        let a = std::f64::consts::FRAC_PI_2 * i as f64 / 32.0;
        Vec3::new(5.0 * a.fsin(), 5.0 - 5.0 * a.fcos(), 0.0)
    }).collect();
    let o = ArrayOpts { step: Vec3::new(0.6, 0.0, 0.0), along: Some(arc), ..ArrayOpts::default() };
    let (out, _) = md::array(&b, &o, 1).unwrap();
    solid_ok(&out);
    for v in &out.verts {
        let r = (v.x * v.x + (v.y - 5.0) * (v.y - 5.0)).sqrt();
        assert!((r - 5.0).abs() < 0.11, "vertex {v:?} is {r} from the arc centre");
    }
}
