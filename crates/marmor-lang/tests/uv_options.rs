//! Blender 5.1 option parity of the UV operators (round 3): projection direction / align / seams,
//! camera and orthographic views, Average Islands Scale shear and non-uniform scale, Minimize
//! Stretch blend, Pack Islands pins / merge overlap / UDIM source, unwrap importance weights,
//! Smart UV Project packing options and the UV layout export options.

use marmor_core::fmath::Fmath;
use marmor_core::mesh::PolyMesh;
use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};

fn run(src: &str) -> (Scene, String) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let obs = eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("eval: {e}"));
    assert!(obs.ok, "{}", obs.text);
    let text = obs.text;
    (s, text)
}

fn err(src: &str) -> String {
    let mut s = Scene::new();
    match eval_script(&mut s, Dialect::Pipe, src) {
        Ok(o) if o.ok => panic!("expected an error for {src}"),
        Ok(o) => o.text,
        Err(e) => e,
    }
}

fn part<'a>(s: &'a Scene, name: &str) -> &'a PolyMesh {
    s.get_part(name).expect("part exists")
}

fn uv_of(m: &PolyMesh, f: usize, c: usize) -> [f64; 2] {
    let p = m.faces[f].uvs[c];
    [p[0] as f64, p[1] as f64]
}

fn same_geometry(a: &PolyMesh, b: &PolyMesh) {
    assert_eq!(a.verts.len(), b.verts.len());
    for (p, q) in a.verts.iter().zip(&b.verts) {
        assert_eq!(p.to_array(), q.to_array());
    }
    for (f, g) in a.faces.iter().zip(&b.faces) {
        assert_eq!(f.verts, g.verts);
    }
}

fn bounds(m: &PolyMesh) -> [f64; 4] {
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for f in &m.faces {
        for p in &f.uvs {
            b = [b[0].fmin(p[0] as f64), b[1].fmin(p[1] as f64), b[2].fmax(p[0] as f64), b[3].fmax(p[1] as f64)];
        }
    }
    b
}

#[test]
fn polar_directions_follow_blenders_rotation() {
    // Equator view from the top (Blender's identity view matrix), so the pole is world Y and the
    // tube's v = (y - cy) / r / 2 + 0.5.
    let (s, _) = run("a = cyl(1, 2, segs=12, axis=y)\nb = a | uv_project(\"cylinder\", direction=\"equator\", view=\"top\")\nc = a | uv_project(\"cylinder\", direction=\"equator\", view=\"top\", radius=2)");
    let (a, b, c) = (part(&s, "a"), part(&s, "b"), part(&s, "c"));
    same_geometry(a, b);
    for (f, face) in b.faces.iter().enumerate() {
        for (k, &v) in face.verts.iter().enumerate() {
            let y = b.verts[v].y;
            assert!((uv_of(b, f, k)[1] - (y + 1.0) / 2.0).abs() < 1e-6);
            assert!((uv_of(c, f, k)[1] - (y / 2.0 + 1.0) / 2.0).abs() < 1e-6);
        }
    }
    // Align to object, polar ZY: (x, y) -> (-y, x) before the tube map, so u shifts a quarter turn.
    let (s, _) = run("a = cyl(1, 2, segs=8) | uv_project(\"cylinder\", direction=\"object\")\nb = cyl(1, 2, segs=8) | uv_project(\"cylinder\", direction=\"object\", align=\"zy\")");
    let (a, b) = (part(&s, "a"), part(&s, "b"));
    let side = (0..a.faces.len()).find(|&f| a.faces[f].verts.len() == 4).expect("side quad");
    let du = (uv_of(b, side, 0)[0] - uv_of(a, side, 0)[0]).rem_euclid(1.0);
    assert!((du - 0.25).abs() < 1e-6 || (du - 0.75).abs() < 1e-6, "{du}");
    assert!(err("b = box(1,1,1) | uv_project(\"cube\", direction=\"equator\")").contains("cylinder and sphere"));
    assert!(err("b = cyl(1,1) | uv_project(\"cylinder\", direction=\"sideways\")").contains("unknown direction"));
}

#[test]
fn preserve_seams_keeps_islands_continuous() {
    let (s, text) = run("b = sphere(1) | uv_project(\"cube\", size=1) | seams_from_islands() | uv_project(\"sphere\", seam=true)\nc = sphere(1) | uv_project(\"sphere\")");
    assert!(text.contains("uv_project[sphere]"), "{text}");
    let (b, c) = (part(&s, "b"), part(&s, "c"));
    // Islands are laid one unit apart, so u spans several units; without seams it stays near [0, 1].
    let (bb, cb) = (bounds(b), bounds(c));
    assert!(bb[2] - bb[0] > 2.0, "{bb:?}");
    assert!(cb[2] - cb[0] < 1.1, "{cb:?}");
}

#[test]
fn camera_and_orthographic_views() {
    // A point on the camera axis lands in the frame centre; with shift it moves by shift * aspect.
    let (s, _) = run("b = box(1,1,1) | uv_project(\"view\", camera=((0,-5,0),(90,0,0)), camera_bounds=false)\nc = box(1,1,1) | uv_project(\"view\", orthographic=true, view=\"top\")");
    let (b, c) = (part(&s, "b"), part(&s, "c"));
    let bb = bounds(b);
    assert!(((bb[0] + bb[2]) / 2.0 - 0.5).abs() < 1e-6 && ((bb[1] + bb[3]) / 2.0 - 0.5).abs() < 1e-6, "{bb:?}");
    // Orthographic: the view's right / up coordinates, uncentred and unscaled.
    let cb = bounds(c);
    assert!((cb[0] + 0.5).abs() < 1e-6 && (cb[2] - 0.5).abs() < 1e-6, "{cb:?}");
    assert!(err("b = box(1,1,1) | uv_project(\"view\", fov=40)").contains("needs camera="));
    assert!(err("b = box(1,1,1) | uv_project(\"cube\", camera=((0,-5,0),(90,0,0)))").contains("applies to uv_project(\"view\")"));
}

#[test]
fn average_island_scale_shear_and_non_uniform() {
    let src = "a = icosphere(1) | uv_project(\"cube\", size=1) | uv_warp(scale=(1.6,0.7), rotate=15)\n";
    let (s, text) = run(&format!("{src}b = a | average_island_scale()\nc = a | average_island_scale(scale_uv=true, shear=true)"));
    assert!(text.contains("average_island_scale: 6 island(s)"), "{text}");
    let ang = |m: &PolyMesh| marmor_core::uv_unwrap::Distortion::report(m, &(0..m.faces.len()).collect::<Vec<_>>()).0;
    let (b, c) = (part(&s, "b"), part(&s, "c"));
    same_geometry(b, c);
    assert!(ang(c) < 0.5 * ang(b), "shear + non-uniform scale straighten the islands: {} vs {}", ang(c), ang(b));
}

#[test]
fn minimize_stretch_blend_and_fill_holes() {
    let (s, _) = run("a = sphere(1) | uv_project(\"cylinder\")\nb = a | minimize_stretch(5, blend=1)\nc = a | minimize_stretch(5, fill_holes=true, blend=0.5)");
    let (a, b) = (part(&s, "a"), part(&s, "b"));
    for (f, g) in a.faces.iter().zip(&b.faces) {
        for (p, q) in f.uvs.iter().zip(&g.uvs) {
            assert!((p[0] - q[0]).abs() < 1e-5 && (p[1] - q[1]).abs() < 1e-5, "blend=1 keeps the old UVs");
        }
    }
    assert!(err("b = sphere(1) | uv_project(\"cylinder\") | minimize_stretch(blend=2)").contains("blend must be"));
}

#[test]
fn pack_islands_pins_merge_and_udim() {
    // Locked pinned island stays exactly; the others avoid it.
    let (s, text) = run("a = box(2,1,1) | uv_project(\"cube\", size=8)\nb = a | uv_pin(\"top\") | pack_islands(pin=true)");
    assert!(text.contains("uv_pin: pinned 4 UV corner(s)"), "{text}");
    let (a, b) = (part(&s, "a"), part(&s, "b"));
    let top = (0..a.faces.len()).find(|&f| a.face_normal(f).z > 0.9).expect("top");
    assert_eq!(a.faces[top].uvs, b.faces[top].uvs, "the pinned island did not move");
    // Merge overlap: a cube projection's opposite faces coincide; packed together they still do.
    let (s, _) = run("b = box(1,1,1) | uv_project(\"cube\", size=1) | pack_islands(merge_overlap=true)");
    let b = part(&s, "b");
    let pos_x = (0..b.faces.len()).find(|&f| b.face_normal(f).x > 0.9).expect("+x");
    let neg_x = (0..b.faces.len()).find(|&f| b.face_normal(f).x < -0.9).expect("-x");
    let set = |f: usize| {
        let mut v: Vec<(i64, i64)> = b.faces[f].uvs.iter().map(|p| ((p[0] * 1e5).round() as i64, (p[1] * 1e5).round() as i64)).collect();
        v.sort_unstable();
        v
    };
    assert_eq!(set(pos_x), set(neg_x), "overlapping islands keep their overlap");
    // CLOSEST_UDIM packs into the tile holding the islands' centre; ORIGINAL_AABB inside their bounds.
    let (s, _) = run("b = box(2,1,1) | uv_project(\"cylinder\") | uv_warp(offset=(2.2, 0)) | pack_islands()\nc = box(2,1,1) | uv_project(\"cylinder\") | uv_warp(scale=0.4, offset=(0.1, 0.2)) | pack_islands(udim_source=\"original_aabb\")\nd = box(2,1,1) | uv_project(\"cylinder\") | pack_islands(udim_source=\"custom_region\", region=((1,1),(1.5,2)))");
    let bb = bounds(part(&s, "b"));
    assert!(bb[0] >= 2.0 - 1e-6 && bb[2] <= 3.0 + 1e-6, "{bb:?}");
    let cb = bounds(part(&s, "c"));
    assert!(cb[0] >= 0.1 - 1e-6 && cb[2] <= 0.1 + 0.4 * 1.0 + 0.4 && cb[1] >= 0.2 - 1e-6, "{cb:?}");
    let db = bounds(part(&s, "d"));
    assert!(db[0] >= 1.0 - 1e-6 && db[2] <= 1.5 + 1e-6 && db[1] >= 1.0 - 1e-6 && db[3] <= 2.0 + 1e-6, "{db:?}");
    assert!(err("b = box(1,1,1) | uv_project(\"cube\") | pack_islands(pin_method=\"scale\")").contains("needs pin=true"));
    assert!(err("b = box(1,1,1) | uv_project(\"cube\") | pack_islands(udim_source=\"active_udim\")").contains("image editor"));
}

#[test]
fn unwrap_weights_and_options() {
    // Heavily weighted faces get more UV area than unweighted ones (one island, a flat grid).
    let (s, _) = run(
        "a = grid(2,2,8,8) | vgroup(\"w\", weight=1, sel=\"x>0\")\nb = a | unwrap(method=\"minimum_stretch\", weights=\"w\", weight_factor=3)\nc = a | unwrap(method=\"minimum_stretch\")",
    );
    let share = |m: &PolyMesh| {
        let area = |f: usize| {
            let u = &m.faces[f].uvs;
            (0..u.len()).map(|i| (u[i][0] * u[(i + 1) % u.len()][1] - u[(i + 1) % u.len()][0] * u[i][1]) as f64).sum::<f64>().abs() / 2.0
        };
        let heavy: f64 = (0..m.faces.len()).filter(|&f| m.face_centroid(f).x > 0.0).map(area).sum();
        heavy / (0..m.faces.len()).map(area).sum::<f64>()
    };
    let (wb, wc) = (share(part(&s, "b")), share(part(&s, "c")));
    assert!((wc - 0.5).abs() < 0.02 && wb > 0.6, "weighted half {wb}, unweighted {wc}");
    assert!(err("b = box(1,1,1) | unwrap(method=\"minimum_stretch\", weights=\"nope\")").contains("no such vertex group"));
    assert!(err("b = box(1,1,1) | unwrap(use_subsurf_data=true)").contains("Subdivision Surface"));
    run("b = box(1,1,1) | unwrap(no_flip=true)");
}

#[test]
fn smart_project_packing_options() {
    let (s, text) = run("b = cyl(1, 1, segs=16) | smart_project(rotate_method=\"axis_aligned_y\", margin_method=\"add\", margin=0.02)");
    assert!(text.contains("smart_project:"), "{text}");
    let bb = bounds(part(&s, "b"));
    assert!(bb[0] >= -1e-6 && bb[3] <= 1.0 + 1e-6);
    assert!(err("b = box(1,1,1) | smart_project(rotate_method=\"cardinal\")").contains("smart_project's rotate_method"));
    // Blender's direction search: the cone gives 6 islands (4 side groups + 2 caps) as in 5.1.
    let (_, text) = run("b = cone(1, 0.3, 2) | smart_project(66, margin=0.03)");
    assert!(text.contains("6 island"), "{text}");
}

#[test]
fn pack_margin_on_every_side_as_in_blender() {
    // Two islands, fraction margin 0.05: Blender 5.1 puts them 0.1 apart and 0.05 from the edge,
    // one above the other (measured: islands 0.4 tall at v 0.05..0.45 and 0.55..0.95).
    let (s, _) = run("b = box(1,1,1) | uv_project(\"cube\") | pack_islands(margin=0.05, margin_method=\"fraction\", rotate=false, shape=\"aabb\")");
    let bb = bounds(part(&s, "b"));
    for (got, want) in bb.iter().zip([0.05, 0.05, 0.45, 0.95]) {
        assert!((got - want).abs() < 2e-3, "{bb:?}");
    }
}

#[test]
fn uv_layout_export_options_from_the_name() {
    use marmor_core::uv_layout::{layout_spec, LayoutOptions};
    use std::path::Path;
    assert_eq!(layout_spec(Path::new("a/p.uv.png")).map(|(k, o)| (k, o.ok())), Some(("png", Some(LayoutOptions::default()))));
    let (k, o) = layout_spec(Path::new("p.UV-2048x512-o0.5.svg")).expect("layout");
    assert_eq!((k, o.expect("ok")), ("svg", LayoutOptions { width: 2048, height: 512, opacity: 0.5, ..Default::default() }));
    assert!(layout_spec(Path::new("p.uv-9x9.png")).expect("layout").1.is_err());
    assert!(layout_spec(Path::new("p.uv.eps")).is_some_and(|(k, _)| k == "eps"));
    assert!(layout_spec(Path::new("render.png")).is_none());
    let (s, _) = run("b = box(1,1,1) | uv_project(\"cube\", size=1)");
    let m = part(&s, "b");
    let eps = marmor_core::uv_layout::layout_eps(&[("b", m)], &LayoutOptions { width: 300, height: 200, opacity: 0.5, ..Default::default() }).expect("eps");
    assert!(eps.starts_with("%!PS-Adobe-3.0 EPSF-3.0") && eps.contains("%%BoundingBox: 0 0 300 200") && eps.matches("closepath").count() == 6);
    let rgba = marmor_core::uv_layout::layout_rgba_opts(&[("b", m)], &LayoutOptions { width: 64, height: 32, opacity: 1.0, ..Default::default() }).expect("png");
    assert_eq!(rgba.len(), 64 * 32 * 4);
}

/// Export Tiles: Blender 5.1 writes the same tile sets for these maps (a corner on a tile's
/// right or upper edge belongs to the lower tile), and each file is the layout moved by -tile.
#[test]
fn uv_layout_export_tiles_as_in_blender() {
    use marmor_core::uv_layout::{layout_spec, layout_svg_opts, tiles_to_export, write_layout, LayoutOptions, LayoutTiles};
    let tiles = |su: f64, sv: f64, ou: f64, ov: f64| {
        let (s, _) = run(&format!("a = box(2,2,2) | uv_transform(scale=({su},{sv}), pivot=(0,0)) | uv_transform(offset=({ou},{ov}))"));
        tiles_to_export(&[("a", part(&s, "a"))])
    };
    assert_eq!(tiles(2.5, 1.5, -0.3, 0.0), vec![(0, 0), (0, 1), (1, 0), (1, 1)]);
    assert_eq!(tiles(2.0, 1.0, 0.0, 0.0), vec![(0, 0), (1, 0)]);
    assert_eq!(tiles(2.0, 2.0, -1.0, 0.0), vec![(0, 0), (0, 1)]);
    assert_eq!(tiles(1.0, 1.0, 1.0, 1.0), vec![(1, 0), (1, 1)]);
    let (_, o) = layout_spec(std::path::Path::new("a.uv-128-udim.svg")).expect("layout");
    assert_eq!(o.expect("ok").tiles, LayoutTiles::Udim);
    let (s, _) = run("a = box(2,2,2) | uv_transform(scale=(2,1), pivot=(0,0))");
    let (s1, _) = run("a = box(2,2,2) | uv_transform(scale=(2,1), pivot=(0,0)) | uv_transform(offset=(-1,0))");
    let dir = std::env::temp_dir().join(format!("marmor_uv_tiles_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let parts = [("a", part(&s, "a"))];
    assert!(write_layout(&parts, &dir.join("a.uv-128-udim.svg")).expect("udim") > 0);
    assert!(write_layout(&parts, &dir.join("a.uv-128-uvtile.svg")).expect("uvtile") > 0);
    let mut names: Vec<String> = std::fs::read_dir(&dir).expect("ls").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["a.uv-128-udim.1001.svg", "a.uv-128-udim.1002.svg", "a.uv-128-uvtile.u1_v1.svg", "a.uv-128-uvtile.u2_v1.svg"]);
    let o = LayoutOptions { width: 128, height: 128, ..Default::default() };
    let moved = layout_svg_opts(&[("a", part(&s1, "a"))], &o).expect("svg");
    assert_eq!(std::fs::read_to_string(dir.join("a.uv-128-udim.1002.svg")).expect("read"), moved);
    assert!(write_layout(&parts, &dir.join("p.uv-128-udim.png")).expect("png") > 0);
    let png = marmor_core::uv_layout::layout_png(&[("a", part(&s1, "a"))], 128).expect("png");
    assert_eq!(std::fs::read(dir.join("p.uv-128-udim.1002.png")).expect("read"), png);
    std::fs::remove_dir_all(&dir).expect("clean");
    let (s, _) = run("a = box(2,2,2) | uv_transform(offset=(-2,0))");
    assert!(write_layout(&[("a", part(&s, "a"))], std::path::Path::new("never.uv-udim.svg")).is_err());
}
