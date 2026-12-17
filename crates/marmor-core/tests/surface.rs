//! Open-surface parts (parity backlog F4): kind, invariants, consumers and surface ops.

use marmor_core::fmath::Fmath;
use marmor_core::invariants::MeshInvariants;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::primitives::make_box;
use marmor_core::scene::Scene;
use marmor_core::selector::FaceSelector;
use marmor_core::surface::{
    array_linear_surface, boundary_loops, bridge_loops, delete_faces, extrude_edges, fill_holes, make_circle,
    make_grid, make_plane, mirror_surface, EdgeExtrude, FillMode,
};
use std::f64::consts::PI;

fn inv(m: &PolyMesh) -> MeshInvariants {
    MeshInvariants::compute(m)
}

fn strict() -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    s
}

fn assert_surface(m: &PolyMesh, boundary: usize, loops: usize) -> MeshInvariants {
    let i = inv(m);
    assert!(m.surface && i.surface, "kind must be surface");
    assert!(i.is_valid_surface() && i.is_valid(), "{i:?}");
    assert_eq!(i.boundary_edges, boundary, "{i:?}");
    assert_eq!(i.boundary_loops, loops, "{i:?}");
    i
}

fn assert_solid(m: &PolyMesh, vol: f64, tol: f64) {
    let i = inv(m);
    assert!(!m.surface && !i.surface, "kind must be solid");
    assert!(i.is_valid_solid(), "{i:?}");
    assert!((i.volume - vol).abs() <= tol, "vol={} expected {vol}", i.volume);
}

#[test]
fn surface_primitives_have_surface_invariants() {
    let p = make_plane(2.0, 1.0, 1).unwrap();
    let i = assert_surface(&p, 4, 1);
    assert_eq!((i.verts, i.faces), (4, 1));
    assert!((i.surface_area - 2.0).abs() < 1e-12);
    assert_eq!(i.size, [2.0, 1.0, 0.0]);
    assert!(p.face_normal(0).z > 0.999, "plane faces +Z");
    assert!(p.materials.iter().all(|m| m.double_sided), "surfaces render double-sided");

    let g = make_grid(2.0, 3.0, 4, 6, 1).unwrap();
    let i = assert_surface(&g, 2 * (4 + 6), 1);
    assert_eq!((i.verts, i.faces), (5 * 7, 24));
    assert!((i.surface_area - 6.0).abs() < 1e-9);

    let n = make_circle(1.0, 32, FillMode::Ngon, 1).unwrap();
    let i = assert_surface(&n, 32, 1);
    assert_eq!(i.faces, 1);
    let polygon_area = 0.5 * 32.0 * (2.0 * PI / 32.0).fsin();
    assert!((i.surface_area - polygon_area).abs() < 1e-9);

    let f = make_circle(1.0, 32, FillMode::Fan, 1).unwrap();
    let i = assert_surface(&f, 32, 1);
    assert_eq!((i.verts, i.faces), (33, 32));
    assert!((i.surface_area - polygon_area).abs() < 1e-9);

    assert!(make_plane(0.0, 1.0, 1).is_err());
    assert!(make_grid(1.0, 1.0, 0, 3, 1).is_err());
    assert!(make_circle(1.0, 2, FillMode::Ngon, 1).is_err());
}

#[test]
fn strict_scene_accepts_surfaces_but_not_open_solids() {
    let mut s = strict();
    let i = s.set_part("sheet", make_plane(2.0, 2.0, 1).unwrap()).expect("surface accepted");
    assert!(i.surface && i.boundary_edges == 4);
    let obs = s.observe(0.0, None);
    assert!(obs.ok, "{}", obs.text);
    assert!(obs.text.contains("- sheet: kind=surface V=4 F=1 S=ok NM=0 B=4 loops=1 area=4.000"), "{}", obs.text);

    // The same open geometry without the surface kind is an accidentally opened solid: rejected.
    let mut open = make_plane(2.0, 2.0, 1).unwrap();
    open.surface = false;
    let err = s.set_part("broken", open).unwrap_err().to_string();
    assert!(err.contains("non-manifold result") && err.contains("B=4"), "{err}");

    // Surfaces still need manifold edges: a fin glued to a sheet's edge makes an edge with 3 faces.
    let mut fin = make_grid(2.0, 2.0, 2, 1, 1).unwrap();
    let a = fin.add_vert(Vec3::new(0.0, -1.0, 1.0));
    let b = fin.add_vert(Vec3::new(0.0, 0.0, 1.0));
    // vertices 1 and 4 are the middle column (x=0) of the 2x1 grid
    fin.add_face(vec![1, 4, b, a], 1, None);
    let err = s.set_part("fin", fin).unwrap_err().to_string();
    assert!(err.contains("invalid surface") && err.contains("NM=1"), "{err}");

    // Self-crossing sheets are rejected too.
    let mut cross = make_plane(2.0, 2.0, 1).unwrap();
    let mut other = make_plane(2.0, 2.0, 1).unwrap();
    other.rotate_deg(90.0, 0.0, 0.0);
    cross.append_mesh(&other);
    let err = s.set_part("cross", cross).unwrap_err().to_string();
    assert!(err.contains("self-intersecting surface"), "{err}");
}

#[test]
fn surfaces_export_render_and_refuse_solid_only_outputs() {
    let mut s = strict();
    s.set_part("sheet", make_grid(2.0, 1.0, 4, 2, 1).unwrap()).unwrap();
    for ext in ["glb", "obj", "stl", "png", "svg"] {
        let bytes = s.export_scene_bytes(ext).unwrap_or_else(|e| panic!("{ext}: {e}"));
        assert!(bytes.len() > 64, "{ext} too small");
    }
    let glb = s.export_scene_glb_bytes(true).unwrap();
    assert!(String::from_utf8_lossy(&glb).contains("\"doubleSided\":true"), "glTF material must be double-sided");
    for ext in ["step", "3mf"] {
        let err = s.export_scene_bytes(ext).unwrap_err().to_string();
        assert!(err.contains("open surface") && err.contains("solidify(t)"), "{ext}: {err}");
    }
    let mesh = s.merged_mesh(Some("sheet")).unwrap();
    assert!(s.export_mesh_bytes(&mesh, "step").unwrap_err().contains("open surface"));
    assert!(s.export_mesh_bytes(&mesh, "3mf").unwrap_err().contains("open surface"));
    assert!(s.export_mesh_bytes(&mesh, "stl").is_ok());

    let err = s.features(Some("sheet")).unwrap_err().to_string();
    assert!(err.contains("open surface"), "{err}");
    let part = s.observe_part("sheet").unwrap();
    assert!(part.contains("kind=surface") && part.contains("1 open boundary loop(s)"), "{part}");
    let svg = String::from_utf8(s.export_scene_bytes("svg").unwrap()).unwrap();
    assert!(svg.contains("OPEN SURFACE"), "blueprint title block names the kind");
    assert!(s.lint(marmor_core::LintOptions::default()).clean, "a clean surface lints clean");
}

#[test]
fn boundary_loops_are_directed_ordered_and_split_at_bow_ties() {
    let g = make_grid(2.0, 2.0, 2, 2, 1).unwrap();
    let loops = boundary_loops(&g);
    assert_eq!(loops.len(), 1);
    assert_eq!(loops[0].len(), 8);
    // Directed like the faces that own them: CCW seen from +Z for a +Z sheet.
    let lp = &loops[0];
    let mut area2 = 0.0;
    for i in 0..lp.len() {
        let (a, b) = (g.verts[lp[i]], g.verts[lp[(i + 1) % lp.len()]]);
        area2 += a.x * b.y - b.x * a.y;
    }
    assert!((area2 - 8.0).abs() < 1e-9, "signed area x2 = {area2}");

    // Two quads touching only at the centre vertex: two separate loops.
    let (bow, n) = delete_faces(&g, &FaceSelector::parse_simple("(x>0 and y<0) or (x<0 and y>0)").unwrap()).unwrap();
    assert_eq!(n, 2);
    let loops = boundary_loops(&bow);
    assert_eq!(loops.len(), 2);
    assert!(loops.iter().all(|l| l.len() == 4));
    assert_surface(&bow, 8, 2);
}

#[test]
fn delete_then_fill_returns_to_the_same_solid() {
    let cube = make_box(1.0, 1.0, 1.0, 1);
    let (open, n) = delete_faces(&cube, &FaceSelector::Top).unwrap();
    assert_eq!(n, 1);
    assert_surface(&open, 4, 1);
    assert!(delete_faces(&cube, &FaceSelector::All).is_err());
    assert!(delete_faces(&cube, &FaceSelector::parse_simple("z>5").unwrap()).is_err());

    let (closed, rep) = fill_holes(&open, FillMode::Ngon, 0, None, 2).unwrap();
    assert_eq!((rep.filled, rep.open_loops), (1, 0));
    assert_solid(&closed, 1.0, 1e-12);
    assert_eq!(closed.faces.iter().filter(|f| f.has_tag("fill")).count(), 1);
    let top = closed.faces.iter().position(|f| f.has_tag("fill")).unwrap();
    assert!(closed.face_normal(top).z > 0.999, "the fill faces outward");

    let (fan, _) = fill_holes(&open, FillMode::Fan, 0, None, 2).unwrap();
    assert_solid(&fan, 1.0, 1e-12);
    assert_eq!(fan.faces.iter().filter(|f| f.has_tag("fill")).count(), 4);

    // sides= filters loops by size; a solid has nothing to fill.
    assert!(fill_holes(&open, FillMode::Ngon, 3, None, 2).unwrap_err().contains("sides=3"));
    assert!(fill_holes(&cube, FillMode::Ngon, 0, None, 2).is_err());

    // Filling one of two holes leaves a surface.
    let (two, _) = delete_faces(&cube, &FaceSelector::parse_simple("top or bottom").unwrap()).unwrap();
    let (one, rep) = fill_holes(&two, FillMode::Ngon, 0, Some(&[0]), 2).unwrap();
    assert_eq!((rep.filled, rep.open_loops), (1, 1));
    assert_surface(&one, 4, 1);
    assert!(fill_holes(&two, FillMode::Ngon, 0, Some(&[5]), 2).unwrap_err().contains("out of range"));
}

#[test]
fn extrude_edges_offset_and_outward() {
    let p = make_plane(2.0, 2.0, 1).unwrap();
    let (tray, n) = extrude_edges(&p, EdgeExtrude::Offset(Vec3::new(0.0, 0.0, 0.5)), None, 2).unwrap();
    assert_eq!(n, 1);
    let i = assert_surface(&tray, 4, 1);
    assert!((i.surface_area - (4.0 + 4.0 * 2.0 * 0.5)).abs() < 1e-9);
    assert_eq!(i.size, [2.0, 2.0, 0.5]);
    // Walls continue the sheet's winding: closing the top gives an outward solid box.
    let (cup, _) = fill_holes(&tray, FillMode::Ngon, 0, None, 3).unwrap();
    assert_solid(&cup, 2.0, 1e-9);

    let (brim, _) = extrude_edges(&p, EdgeExtrude::Outward(0.25), None, 2).unwrap();
    let i = assert_surface(&brim, 4, 1);
    assert!((i.surface_area - 2.5 * 2.5).abs() < 1e-9, "area {}", i.surface_area);
    assert_eq!(i.size, [2.5, 2.5, 0.0]);

    assert!(extrude_edges(&make_box(1.0, 1.0, 1.0, 1), EdgeExtrude::Outward(0.1), None, 2).is_err());
    assert!(extrude_edges(&p, EdgeExtrude::Offset(Vec3::ZERO), None, 2).is_err());
}

#[test]
fn solidify_turns_a_surface_into_a_valid_solid() {
    let g = make_grid(2.0, 1.0, 4, 2, 1).unwrap();
    let slab = marmor_core::deform::solidify_mesh(&g, 0.1, -1.0, false, 2).unwrap();
    assert_solid(&slab, 0.2, 1e-9);
    let bb = slab.aabb();
    assert!((bb.min.z + 0.1).abs() < 1e-12 && bb.max.z.abs() < 1e-12, "offset -1 grows behind the sheet");
    let mut s = strict();
    s.set_part("slab", slab).expect("a thickened surface passes strict solid checks");
}

#[test]
fn bridge_closes_two_discs_into_a_solid_and_zips_unequal_loops() {
    let bottom = make_circle(1.0, 24, FillMode::Ngon, 1).unwrap();
    let mut top = make_circle(1.0, 24, FillMode::Ngon, 1).unwrap();
    top.translate(Vec3::new(0.0, 0.0, 2.0));
    // Both discs face +Z: the separate top disc is flipped so the result is a closed cylinder.
    let cyl = bridge_loops(&bottom, Some(&top), None, 0, 2).unwrap();
    let area24 = 0.5 * 24.0 * (2.0 * PI / 24.0).fsin();
    assert_solid(&cyl, area24 * 2.0, 1e-9);
    assert_eq!(cyl.faces.iter().filter(|f| f.has_tag("bridge")).count(), 24);

    let rings = bridge_loops(&bottom, Some(&top), None, 3, 2).unwrap();
    assert_solid(&rings, area24 * 2.0, 1e-9);
    assert_eq!(rings.faces.iter().filter(|f| f.has_tag("bridge")).count(), 24 * 4);

    let mut small = make_circle(0.5, 12, FillMode::Fan, 1).unwrap();
    small.translate(Vec3::new(0.0, 0.0, 1.0));
    let cone = bridge_loops(&bottom, Some(&small), None, 0, 2).unwrap();
    let i = inv(&cone);
    assert!(i.is_valid_solid(), "{i:?}");
    assert_eq!(cone.faces.iter().filter(|f| f.has_tag("bridge")).count(), 24 + 12);
    assert!(bridge_loops(&bottom, Some(&small), None, 2, 2).unwrap_err().contains("same number of edges"));

    // Loop picking errors: the same loop twice, or a part without exactly two loops.
    let (tube, _) = delete_faces(&make_box(1.0, 1.0, 1.0, 1), &FaceSelector::parse_simple("top or bottom").unwrap()).unwrap();
    assert!(bridge_loops(&tube, None, Some((0, 0)), 0, 2).is_err());
    assert!(bridge_loops(&make_plane(1.0, 1.0, 1).unwrap(), None, None, 0, 2).unwrap_err().contains("exactly two"));
}

#[test]
fn surface_mirror_and_array_weld_their_seams() {
    let mut half = make_plane(1.0, 1.0, 1).unwrap();
    half.translate(Vec3::new(0.5, 0.0, 0.0));
    let m = mirror_surface(&half, 'x', true).unwrap();
    let i = assert_surface(&m, 6, 1);
    assert_eq!((i.verts, i.faces, i.components), (6, 2, 1));
    assert!((0..2).all(|f| m.face_normal(f).z > 0.999), "mirror keeps the facing side");
    let apart = mirror_surface(&half, 'x', false).unwrap();
    assert!(apart.surface && apart.aabb().max.x.abs() < 1e-12);

    let row = array_linear_surface(&make_plane(1.0, 1.0, 1).unwrap(), 4, Vec3::new(1.0, 0.0, 0.0), true, 0).unwrap();
    let i = assert_surface(&row, 10, 1);
    assert_eq!((i.verts, i.components), (10, 1));
    let loose = array_linear_surface(&make_plane(1.0, 1.0, 1).unwrap(), 4, Vec3::new(1.0, 0.0, 0.0), false, 0).unwrap();
    assert_eq!(inv(&loose).components, 4);
}

#[test]
fn subsurf_and_deform_keep_a_valid_surface_with_its_winding() {
    let g = make_grid(2.0, 2.0, 2, 2, 1).unwrap();
    let mut ss = marmor_core::ops::subsurf_catmull_clark(&g, 2, 2);
    marmor_core::surface::mark_surface(&mut ss);
    let i = assert_surface(&ss, 32, 1);
    assert!(i.surface_area < 4.0 && i.surface_area > 3.0);

    // A sheet below the origin has negative "signed volume"; deform must not flip it.
    let mut low = make_grid(4.0, 1.0, 8, 2, 1).unwrap();
    low.translate(Vec3::new(0.0, 0.0, -3.0));
    let bent = marmor_core::deform::deform_simple(&low, "bend", 'x', 60.0, 0.5, 0, 2).unwrap();
    assert!(bent.surface);
    let up = (0..bent.faces.len()).map(|f| bent.face_normal(f).z).sum::<f64>();
    assert!(up > 0.0, "bent sheet still faces +Z on average");
    assert!(inv(&bent).is_valid_surface());
}
