//! Shared sheets, laying images on surfaces, texel density, overlay renders and the topology report.

use marmor_core::fmath::Fmath;
use marmor_core::image::decode_image;
use marmor_core::math::Vec3;
use marmor_core::mesh::PolyMesh;
use marmor_core::noise::{fbm, fbm_tiled, perlin3_tiled, voronoi_tiled, VoronoiFeature};
use marmor_core::render::MeasuredSpec;
use marmor_core::scene::Scene;
use marmor_core::texel;
use marmor_core::texture::AlphaMode;
use marmor_lang::{eval_script, Dialect};

fn png(w: usize, h: usize) -> Vec<u8> {
    let rgb: Vec<u8> = (0..w * h).flat_map(|i| [(i % w * 255 / w) as u8, (i / w * 255 / h) as u8, 90]).collect();
    marmor_core::render::encode_png_rgb_bytes(w as u32, h as u32, &rgb)
}

/// A scene with a 1024 x 512 picture, a 512 x 512 trim picture and what `code` builds.
fn try_run(code: &str) -> Result<(Scene, String), String> {
    let mut s = Scene::new();
    s.insert_asset("label.png", png(1024, 512));
    s.insert_asset("trim.png", png(512, 512));
    let o = eval_script(&mut s, Dialect::Pipe, code)?;
    if o.ok { Ok((s, o.text)) } else { Err(o.text) }
}

fn run(code: &str) -> (Scene, String) {
    try_run(code).unwrap_or_else(|e| panic!("{e}\n{code}"))
}

fn fails(code: &str) -> String {
    try_run(code).err().unwrap_or_else(|| panic!("should fail: {code}"))
}

const LABEL: &str = "mat(\"l\", color_map=\"label.png\")";
const TRIM: &str = "trim_sheet(\"m\", color_map=\"trim.png\", strips=[(\"top\", 0, 128), (\"rail\", 128, 192)], size=2)\n";
const TILE: &str = "tile_sheet(\"n\", color_map=\"trim.png\", size=2)\n";

/// UVs of the corner nearest to `p` on faces that look along `n`.
fn uv(m: &PolyMesh, p: [f64; 3], n: [f64; 3]) -> [f64; 2] {
    let (p, n) = (Vec3::new(p[0], p[1], p[2]), Vec3::new(n[0], n[1], n[2]));
    let mut best = (f64::INFINITY, [0.0; 2]);
    for (fi, f) in m.faces.iter().enumerate().filter(|(fi, _)| m.face_normal(*fi).dot(n) > 0.7) {
        assert_eq!(f.uvs.len(), f.verts.len(), "face {fi} has no UVs");
        for (&v, t) in f.verts.iter().zip(&f.uvs) {
            let d = (m.verts[v] - p).len();
            if d < best.0 {
                best = (d, t.map(f64::from));
            }
        }
    }
    best.1
}

fn close(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
}

fn density(m: &PolyMesh) -> f64 {
    texel::measure([(m, None)], 2048).expect("some surface").median
}

const FRONT: [f64; 3] = [0.0, -1.0, 0.0];

#[test]
fn a_tiled_wall_shows_the_picture_at_its_real_size_and_runs_on_into_the_next() {
    let (s, _) = run(&format!("{TILE}a = box(4,0.2,3,at=(0,0,1.5)) | uv_tile(\"n\")\nb = box(2,0.2,3,at=(3,0,1.5)) | uv_tile(\"n\")"));
    let (a, b) = (s.get_part("a").unwrap(), s.get_part("b").unwrap());
    // 512 px over 2 m.
    assert!((density(a) - 256.0).abs() < 0.01 && (density(b) - 256.0).abs() < 0.01);
    let (l, r) = (uv(a, [-2.0, -0.1, 0.0], FRONT), uv(a, [2.0, -0.1, 0.0], FRONT));
    assert!((r[0] - l[0] - 2.0).abs() < 1e-5 && (r[1] - l[1]).abs() < 1e-5, "4 m are two repeats: {l:?} {r:?}");
    assert!(close(r, uv(b, [2.0, -0.1, 0.0], FRONT)), "the joint between two walls");
    // Seen from behind, left and right swap but the picture is not mirrored.
    let (l, r) = (uv(a, [2.0, 0.1, 0.0], [0.0, 1.0, 0.0]), uv(a, [-2.0, 0.1, 0.0], [0.0, 1.0, 0.0]));
    assert!(r[0] > l[0]);
}

#[test]
fn a_round_tank_shows_whole_repeats_with_the_seam_behind() {
    let (s, _) = run(&format!("{TILE}t = cyl(0.8, 2, segs=48, at=(0,0,1)) | bevel(\"rims\", 0.05, 2) | uv_tile(\"n\")"));
    let t = s.get_part("t").unwrap();
    let side: Vec<usize> = (0..t.faces.len()).filter(|&f| t.face_normal(f).z.abs() < 0.2).collect();
    let u: Vec<f64> = side.iter().flat_map(|&f| t.faces[f].uvs.iter().map(|p| f64::from(p[0]))).collect();
    let span = u.iter().cloned().fold(f64::NEG_INFINITY, f64::fmax) - u.iter().cloned().fold(f64::INFINITY, f64::fmin);
    // 5.03 m round, 2 m a repeat: three whole repeats (within the two facets at the seam).
    assert!((span - 3.0).abs() < 0.07, "{span}");
}

#[test]
fn a_strip_fills_the_height_of_a_surface_and_follows_a_leaning_beam() {
    let (s, note) = run(&format!(
        "{TRIM}a = box(3,0.2,0.25) | uv_trim(\"m\",\"rail\")\nb = box(3,0.2,0.25) | rot(0,-30,0) | uv_trim(\"m\",\"rail\")\nc = box(0.25,0.2,3) | uv_trim(\"m\",\"rail\")"
    ));
    let a = s.get_part("a").unwrap();
    // Rows 128 to 192 of 512 from the top.
    let (top, low) = (uv(a, [-1.5, -0.1, 0.125], FRONT), uv(a, [-1.5, -0.1, -0.125], FRONT));
    assert!((top[1] - 0.75).abs() < 1e-5 && (low[1] - 0.625).abs() < 1e-5, "{top:?} {low:?}");
    for n in ["b", "c"] {
        let m = s.get_part(n).unwrap();
        let v: Vec<f64> = (0..m.faces.len()).filter(|&f| m.face_normal(f).y < -0.9).flat_map(|f| m.faces[f].uvs.iter().map(|p| f64::from(p[1]))).collect();
        assert!(v.iter().all(|v| (v - 0.75).abs() < 1e-4 || (v - 0.625).abs() < 1e-4), "{n}: the strip runs along the beam: {v:?}");
        assert!((density(m) / density(a) - 1.0).abs() < 0.05, "{n}");
    }
    assert!(!note.contains("enlarged"), "{note}");
    let (_, note) = run(&format!("{TRIM}a = box(3,0.2,1.5) | uv_trim(\"m\",\"rail\")"));
    assert!(note.contains("enlarged up to 6.0 times"), "{note}");
}

#[test]
fn uv_fit_puts_a_pixel_rectangle_on_a_face() {
    let (s, _) = run(&format!("a = box(2,0.2,1) | {LABEL} | uv_fit(\"front\", px=(256, 128, 512, 256))"));
    let a = s.get_part("a").unwrap();
    assert!(close(uv(a, [-1.0, -0.1, 0.5], FRONT), [0.25, 0.75]), "top left");
    assert!(close(uv(a, [1.0, -0.1, -0.5], FRONT), [0.75, 0.25]), "bottom right");
    // A quarter turn counter-clockwise: the picture's top runs down the left side.
    let (s, _) = run(&format!("a = box(1,0.2,2) | {LABEL} | uv_fit(\"front\", turn=90)"));
    let a = s.get_part("a").unwrap();
    assert!(close(uv(a, [-0.5, -0.1, -1.0], FRONT), [0.0, 1.0]), "{:?}", uv(a, [-0.5, -0.1, -1.0], FRONT));
    // A tilted plate takes the picture with it.
    let (s, _) = run(&format!("a = box(2,0.2,1) | rot(0,20,0) | {LABEL} | uv_fit(\"front\")"));
    let a = s.get_part("a").unwrap();
    let mut c: Vec<[i32; 2]> = (0..a.faces.len()).filter(|&f| a.face_normal(f).y < -0.9).flat_map(|f| a.faces[f].uvs.iter().map(|p| p.map(|v| (v * 1000.0).round() as i32))).collect();
    c.sort_unstable();
    assert_eq!(c, [[0, 0], [0, 1000], [1000, 0], [1000, 1000]]);
    let (_, note) = run(&format!("a = box(1,1,1) | {LABEL} | uv_fit(\"front\", px=(0,0,900,100))"));
    assert!(note.contains("out of proportion 9.0 times"), "{note}");
    assert!(fails(&format!("a = box(1,1,1) | {LABEL} | uv_fit(\"front\", px=(900,0,200,100))")).contains("inside the picture, which is 1024 x 512 px"));
}

#[test]
fn a_picture_round_a_cylinder_a_cone_and_a_hose_is_centred_and_straight() {
    for segs in [8, 9, 48] {
        let (s, _) = run(&format!("a = cyl(0.5, 1, segs={segs}) | {LABEL} | uv_fit(\"side\")"));
        let u = uv(s.get_part("a").unwrap(), [0.0, -0.5, 0.0], FRONT)[0];
        assert!((u - 0.5).abs() <= 0.51 / f64::from(segs), "{segs} sides: the front shows u = {u}");
    }
    let (s, _) = run(&format!("a = cone(0.6, 0.3, 1, at=(0,0,0.5)) | {LABEL} | uv_fit(\"side\")"));
    let a = s.get_part("a").unwrap();
    for f in (0..a.faces.len()).filter(|&f| a.face_normal(f).z.abs() < 0.9) {
        for (&v, t) in a.faces[f].verts.iter().zip(&a.faces[f].uvs) {
            assert!((f64::from(t[1]) - a.verts[v].z).abs() < 1e-3, "level rows on a cone");
        }
    }
    let (s, _) = run(&format!("{TILE}h = tube([(0,0,0),(0,0,1),(0.4,0,1.6),(1.6,0,1.6)], 0.2, segs=16) | uv_tile(\"n\", scale=0.25)"));
    let h = s.get_part("h").unwrap();
    let mut askew = 0;
    for f in &h.faces {
        if f.verts.len() == 4 {
            for i in 0..4 {
                let (a, b) = (f.uvs[i], f.uvs[(i + 1) % 4]);
                askew += usize::from((a[0] - b[0]).abs().fmin((a[1] - b[1]).abs()) > 0.02);
            }
        }
    }
    assert_eq!(askew, 0, "the rows run along the hose");
}

#[test]
fn a_baked_tile_repeats_without_a_seam() {
    let (s, note) = run("_w = box(1.2,0.1,1.2) | smart_mat(\"rusted_iron\", scale=0.5)\ntile_sheet(\"iron\", \"_w\", size=1, resolution=128, samples=1)\nw = box(3,0.1,2) | uv_tile(\"iron\")");
    assert!(note.contains("128 px per m"), "{note}");
    let m = s.get_part("w").unwrap();
    let img = m.materials.iter().find_map(|x| x.maps.as_ref()?.base_color.clone()).unwrap();
    let img = img.image().unwrap();
    let px = |x: usize, y: usize| (0..3).map(|k| f64::from(img.rgba[(y * 128 + x) * 4 + k])).sum::<f64>();
    let step = |f: &dyn Fn(usize) -> f64| (0..128).map(f).sum::<f64>() / 128.0;
    let inner = (0..127).map(|x| step(&|y| (px(x, y) - px(x + 1, y)).abs())).fold(0.0, f64::fmax);
    let (lr, tb) = (step(&|y| (px(0, y) - px(127, y)).abs()), step(&|x| (px(x, 0) - px(x, 127)).abs()));
    assert!(lr <= inner && tb <= inner * 1.2, "across the edges {lr} {tb}, inside at most {inner}");
}

#[test]
fn a_baked_trim_sheet_has_its_strips_in_order_and_cutouts_are_holes() {
    let (s, note) = run(
        "_plate = box(1.4,0.05,0.3) | paint(\"#cc2020\")\n_bars = box(1.4,0.05,0.03,at=(0,0,0.085)) | add(box(1.4,0.05,0.03,at=(0,0,-0.085))) | add(box(0.03,0.05,0.2),at=[(-0.625+i*0.125,0,0) for i in range(11)]) | paint(\"#2020cc\")\n\
         trim_sheet(\"m\", [\"_plate\",\"_bars\"], size=1, resolution=256, cutout=true, samples=1)\na = box(2,0.1,0.3) | uv_trim(\"m\",\"_plate\")",
    );
    assert!(note.contains("2 strips: plate 0.3, bars 0.2"), "{note}");
    let a = s.get_part("a").unwrap();
    let maps = a.materials.iter().find_map(|m| m.maps.clone()).unwrap();
    assert!(matches!(maps.alpha, AlphaMode::Mask(_)));
    let img = maps.base_color.as_ref().unwrap().image().unwrap().clone();
    let v = uv(a, [0.0, -0.05, 0.15], FRONT)[1] - 0.05;
    let at = |v: f64| { let y = ((1.0 - v) * 256.0) as usize; img.rgba[(y * 256 + 60) * 4..][..4].to_vec() };
    assert!(at(v)[0] > 150 && at(v)[3] == 255, "the plate is red: {:?}", at(v));
    assert!(img.rgba.chunks_exact(4).any(|p| p[3] == 0) && img.rgba.chunks_exact(4).any(|p| p[2] > 150 && p[3] == 255), "blue bars with gaps");
}

#[test]
fn texel_density_is_measured_and_set() {
    let (s, note) = run(&format!("a = box(2,2,2) | {LABEL} | texel_density(400)\ntexel_density()"));
    assert!((density(s.get_part("a").unwrap()) - 400.0).abs() < 0.5);
    assert!(note.contains("400 px per m") && note.contains("2.3 m"), "{note}");
    // The rule the notes use: one texture pixel per screen pixel.
    assert!((texel::sharp_from(935.307) - 1.0).abs() < 1e-3);
    let mut mm = Scene::new();
    let o = eval_script(&mut mm, Dialect::Pipe, "units(\"mm\")\na = box(200,200,200) | smart_project() | texel_density(512)\ntexel_density()").unwrap();
    assert!(o.text.contains("512 px per m"), "per metre in a millimetre model: {}", o.text);
}

#[test]
fn game_ready_leaves_sheets_alone_on_every_level() {
    let (s, note) = run(&format!(
        "{TILE}wall = cyl(2,3,segs=64) | uv_tile(\"n\")\ncrate = box(0.5,0.5,0.5,at=(3,0,0)) | paint(\"#446633\")\ngame_ready(target_tris=200, texture_size=128, lods=[1.0,0.4], name=\"h\")"
    ));
    assert!(note.contains("shared sheets kept: n") && note.contains("2 draw call(s)"), "{note}");
    for l in ["h_LOD0", "h_LOD1"] {
        let m = s.get_part(l).unwrap();
        let sheet = m.materials.iter().position(|x| x.name == "n").unwrap();
        let faces: Vec<usize> = (0..m.faces.len()).filter(|&f| m.faces[f].mat_id as usize == sheet).collect();
        let d = texel::measure([(&**m, Some(&faces[..]))], 1).unwrap().median;
        assert!((d - 256.0).abs() < 40.0, "{l}: {d} px per m");
    }
    // With nothing left to bake there is no atlas.
    let (_, note) = run(&format!("{TILE}wall = box(4,1,3) | uv_tile(\"n\")\ngame_ready(target_tris=200, texture_size=128, name=\"h\")"));
    assert!(note.contains("all on shared sheets"), "{note}");
    let (_, note) = run(&format!("{TILE}wall = box(4,1,3) | uv_tile(\"n\") | dirt(0.5)\nbake(resolution=128)"));
    assert!(note.contains("wall wear(s) a shared sheet with paint over it"), "{note}");
}

#[test]
fn sheets_belong_to_the_transaction_and_errors_name_what_exists() {
    let mut s = Scene::new();
    s.insert_asset("trim.png", png(64, 64));
    eval_script(&mut s, Dialect::Pipe, &format!("{TILE}a = box(1,1,1) | uv_tile(\"nope\")")).unwrap_err();
    let e = eval_script(&mut s, Dialect::Pipe, "a = box(1,1,1) | uv_tile(\"n\")").unwrap_err();
    assert!(e.contains("no sheet 'n'"), "rolled back with its script: {e}");
    assert!(fails(&format!("{TRIM}a = box(1,1,1) | uv_trim(\"m\",\"edge\")")).contains("no strip 'edge' (it has top, rail)"));
    assert!(fails(&format!("{TRIM}a = box(1,1,1) | uv_tile(\"m\")")).contains("trim sheet"));
    assert!(fails("a = box(1,1,1) | uv_fit(\"front\", px=(0,0,10,10))").contains("needs the picture's size"));
    // uv_tile() makes the UVs that mat() found missing.
    let (_, note) = run(&format!("a = pipe(0.4,0.3,1) | {LABEL} | uv_tile(size=1)"));
    assert!(!note.contains("no UVs"), "{note}");
}

#[test]
fn noise_with_a_period_repeats_exactly_and_without_one_is_the_old_noise() {
    let q = [4i64, 8, 4];
    for i in 0..200 {
        let p = Vec3::new(f64::from(i) * 0.37 - 20.0, f64::from(i) * 0.11, f64::from(i) * 0.73);
        for (k, d) in [(0, Vec3::new(4.0, 0.0, 0.0)), (1, Vec3::new(0.0, -8.0, 0.0)), (2, Vec3::new(0.0, 0.0, 12.0))] {
            for f in [&|p| perlin3_tiled(p, 5, q), &|p| fbm_tiled(p, 4, 0.5, 5, q), &|p| voronoi_tiled(p, VoronoiFeature::Edge, 5, q)] as [&dyn Fn(Vec3) -> f64; 3] {
                assert!((f(p) - f(p + d)).abs() < 1e-9, "axis {k} at {p:?}");
            }
        }
        assert_eq!(fbm(p, 4, 0.5, 5), fbm_tiled(p, 4, 0.5, 5, [0; 3]));
    }
}

#[test]
fn overlays_draw_over_the_same_picture() {
    let (s, _) = run(&format!("a = box(1,1,1) | {LABEL}"));
    let shot = |v: &str| s.render_preview_view_bytes(None, 256, v).map(|b| decode_image(&b).unwrap()).map_err(|e| e.to_string());
    let (plain, wire, clay, heat) = (shot("iso").unwrap(), shot("iso+wire").unwrap(), shot("iso+clay").unwrap(), shot("iso+density").unwrap());
    let differ = |a: &marmor_core::image::RgbaImage, b: &marmor_core::image::RgbaImage| a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)).filter(|(p, q)| (0..3).any(|k| p[k].abs_diff(q[k]) > 12)).count();
    let n = differ(&plain, &wire);
    assert!(n > 100 && n < 256 * 256 / 8, "thin lines over the picture: {n} pixels");
    assert!(differ(&plain, &clay) > 5000 && differ(&clay, &heat) > 5000);
    assert!(differ(&shot("iso+tris").unwrap(), &wire) > 100, "triangles add the diagonals");
    assert!(shot("iso+sparkle").unwrap_err().contains("unknown overlay 'sparkle'"));
    assert!(shot("iso+clay+density").unwrap_err().contains("clay hides"));
    assert!(shot("iso+blur").unwrap_err().contains("eye camera"));
}

#[test]
fn the_eye_camera_sees_in_perspective_and_shows_blur() {
    let (s, _) = run(&format!("{TILE}floor = box(40,40,0.1) | uv_tile(\"n\")\npost = box(0.2,0.2,2,at=(0,5,1))"));
    let shot = |json: &str| {
        let spec = MeasuredSpec::from_json(&serde_json::from_str(json).unwrap())?;
        s.render_measured_bytes(None, true, &spec).map(|b| decode_image(&b).unwrap()).map_err(|e| e.to_string())
    };
    let a = shot(r#"{"eye":[0,0,1.7],"look":[0,5,1.2],"fov":60,"size":[320,180]}"#).unwrap();
    assert_eq!((a.width, a.height), (320, 180));
    // 256 px per m look sharp from 3.7 m: the floor at the feet is blurred, further off it is not.
    let b = shot(r#"{"eye":[0,0,1.7],"look":[0,5,1.2],"fov":60,"size":[1920,1080],"mode":"blur"}"#).unwrap();
    let at = |x: usize, y: usize| { let i = (y * 1920 + x) * 4; [b.rgba[i], b.rgba[i + 1], b.rgba[i + 2]].map(i32::from) };
    let (near, far) = (at(300, 1070), at(300, 640));
    assert!(near[0] - near[1] > far[0] - far[1] + 40, "near {near:?} far {far:?}");
    assert!(shot(r#"{"eye":[0,0,1],"size":[64,64]}"#).unwrap_err().contains("needs look"));
    assert!(shot(r#"{"eye":[0,0,1],"look":[0,5,1],"size":[64,64],"mode":"photo@open:0.6"}"#).unwrap_err().contains("view \"iso+photo@open:0.6\""));
    assert!(shot(r#"{"view":"front","scale":10,"center":[0,0,0],"size":[64,64],"mode":"blur"}"#).unwrap_err().contains("eye camera"));
}

/// The two triangles of a bent quad may face different ways: at a turning edge one of them was left
/// out with the quad's normal, and the background showed through.
#[test]
fn no_background_shows_through_a_closed_mesh_of_bent_quads() {
    let ring = |more: &str| run(&format!("a = torus(1, 0.45, 26, rings=11) | set_position(\"(x + 0.15*sin(4*z+3*y), y + 0.12*sin(5*x), z + 0.25*sin(3*y+2*x))\") | mat(\"m\", color=\"#802010\"{more})")).0;
    let (plain, both) = (ring(""), ring(", double_sided=true"));
    let holes = |shot: &dyn Fn(&Scene) -> Vec<u8>| {
        let (a, b) = (decode_image(&shot(&plain)).unwrap(), decode_image(&shot(&both)).unwrap());
        assert_eq!(a.width, b.width);
        // The background is light blue, the ring is dark red.
        a.rgba.chunks(4).zip(b.rgba.chunks(4)).filter(|(p, q)| p[2] > 100 && q[2] <= 100).count()
    };
    for view in ["iso", "front", "quad"] {
        assert_eq!(holes(&|s| s.render_preview_scene_view_bytes(800, view).unwrap()), 0, "{view}");
    }
    for camera in [r#"{"eye":[0.5,4,1],"look":[0,0,0],"fov":40,"size":[500,500]}"#, r#"{"eye":[3,-4,1.5],"look":[0,0,0],"fov":40,"size":[500,500]}"#, r#"{"right":"-y","up":"x","scale":160,"center":[0,0,0],"size":[500,500]}"#] {
        let spec = MeasuredSpec::from_json(&serde_json::from_str(camera).unwrap()).unwrap();
        assert_eq!(holes(&|s| s.render_measured_bytes(None, true, &spec).unwrap()), 0, "{camera}");
    }
}

#[test]
fn the_part_report_counts_faces_poles_and_slivers() {
    let (_, note) = run("a = box(1,1,1)\nfeatures(a)");
    assert!(note.contains("topology: quads=6 (100%) tris=0 ngons=0 | poles 3:8 5:0 6+:0 | drawn as 12 triangles, 0 slivers under 5deg (0%), sharpest 45.0deg | edge min=1.0000 med=1.0000 max=1.0000"), "{note}");
    let (_, note) = run("p = box(2,1,0.1) | cut(cyl(0.2,1), at=[(-0.6,0,0),(0.6,0,0)])\nfeatures(p)");
    assert!(note.contains("128 slivers under 5deg (46%)") && note.contains("(up to 50 sides)"), "{note}");
}

#[test]
fn a_symmetric_quad_remesh_has_the_faces_asked_for_and_a_lost_limb_is_told() {
    let (s, _) = run("a = sphere(1) | remesh(mode=\"quad\", faces=800, symmetry=\"x\")");
    let n = s.get_part("a").unwrap().faces.len();
    assert!((720..=880).contains(&n), "{n} faces");
    let body = "b = sdf(sphere(1)) | sdf_union(tube([(0,0,-0.8),(0,0,-1.9)], r=0.12, cap=\"round\"), blend=0.1) | to_mesh(voxel=0.06, threshold=0)\n";
    let (_, note) = run(&format!("{body}a = b | remesh(mode=\"quad\", faces=30)"));
    assert!(note.contains("too large for a feature near") && note.contains("changed the shape: ") && note.contains("size z"), "{note}");
    let (_, note) = run("a = sphere(1) | remesh(mode=\"quad\", faces=1500)");
    assert!(!note.contains("changed the shape") && !note.contains("too large"), "{note}");
}

#[test]
fn a_bake_does_not_reuse_the_scraps_of_uvs_a_remesh_leaves() {
    let (s, note) = run("a = icosphere(1, subdivs=5) | remesh(mode=\"quad\", faces=600) | mat(\"m\", color=\"#808080\") | bake(64)");
    assert!(s.get_part("a").unwrap().faces.iter().all(|f| f.uvs.len() == f.verts.len()));
    assert!(!note.contains("own UVs kept") && !note.contains("old UV islands"), "{note}");
    let (_, note) = run(&format!("a = sphere(1) | {LABEL} | remesh(mode=\"quad\", faces=400)"));
    assert!(note.contains("do not follow the old UV islands"), "{note}");
}

#[test]
fn lower_levels_keep_plain_walls_and_flat_parts_do_not_stop_the_collision_shape() {
    let door = "wall = box(6, 0.2, 3, z0=0) | cut(box(1, 1, 2.2, z0=-0.1))\nback = box(6, 0.2, 3, z0=0, at=(0, 5, 0))\nline = plane(0.2, 6) | move(0, 2, 0.01)\n";
    let (s, note) = run(&format!("{door}game_ready(name=\"r\", target_tris=400, texture_size=64, lods=[1.0, 0.5], collision=\"convex_parts\")"));
    let vol = |n: &str| s.get_part(n).unwrap().signed_volume();
    assert!((vol("r_LOD1") - vol("r_LOD0")).abs() < 0.2 * vol("r_LOD0"), "{} {}", vol("r_LOD0"), vol("r_LOD1"));
    assert!(note.contains("flat part(s) left out of the collision shape: line"), "{note}");
}

#[test]
fn a_second_unnamed_set_of_instances_does_not_replace_the_first() {
    let set = "_w = box(1, 1, 1)\ninst(_w, at=[(0,0,0), (4,0,0)])\ninst(_w, at=[(0,5,0), (4,5,0)])\n";
    let (s, _) = run(set);
    assert_eq!(s.total_instance_count(), 4);
}

#[test]
fn loaded_models_keep_their_uvs() {
    let obj = b"v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0.1 0.2\nvt 0.9 0.2\nvt 0.9 0.8\nvt 0.1 0.8\nf 1/1 2/2 3/3 4/4\n";
    let m = marmor_core::import::read_obj_bytes(obj).unwrap();
    assert_eq!(m.faces[0].uvs.len(), 4);
    assert!(close(uv(&m, [1.0, 1.0, 0.0], [0.0, 0.0, 1.0]), [0.9, 0.8]));
    let (s, _) = run("a = box(1,1,1) | uv_tile(size=0.5)");
    let glb = marmor_core::export::write_glb_bytes(s.get_part("a").unwrap(), true).unwrap();
    let back = marmor_core::import::read_glb_bytes(&glb).unwrap();
    assert!(back.faces.iter().all(|f| f.uvs.len() == f.verts.len()), "UVs without an image");
    assert!((density(&back) - 4096.0).abs() < 1.0);
}

/// A flat face that a join puts together from several old ones reads each corner from the old face
/// under it; corners outside its origin used to take their neighbour's coordinates.
#[test]
fn a_join_does_not_stretch_a_tiled_face() {
    let cuts: String = (0..4).map(|i| format!(" | cut(box(1.1,0.35,0.3) | move(1.2,0,0.15) | rot(0,0,{}))", 90.0 * i as f64 + 22.5)).collect();
    let src = format!(
        "units(\"m\")\n_s = box(2.6,0.2,2.6) | mat(\"base\", color=\"#888888\")\ntile_sheet(\"a\", \"_s\", size=2, resolution=64)\n\
         d = box(4.4,3.9,0.2){cuts} | uv_tile(\"a\") | add(cyl(0.62,0.6,segs=28) | uv_tile(\"a\"), material_mode=\"transfer\")"
    );
    let (s, _) = run(&src);
    let m = s.get_part("d").unwrap();
    let mut checked = 0;
    for (fi, f) in m.faces.iter().enumerate() {
        if m.face_normal(fi).z < 0.999 {
            continue;
        }
        for t in m.triangulate_face_corners(fi) {
            let [a, b, c] = t.map(|i| m.verts[f.verts[i]]);
            let [p, q, r] = t.map(|i| f.uvs[i]);
            let real = (b - a).cross(c - a).len();
            let laid = ((q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])).abs() as f64 * 4.0;
            assert!((laid - real).abs() < 1e-3 * real.fmax(0.01), "face {fi}: {laid} for {real}");
            checked += 1;
        }
    }
    assert!(checked > 20, "{checked}");
}

const ROOM: &str = "floor = box(6,6,0.2,at=(0,0,-0.1)) | uv_tile(\"n\")\nwall = box(6,0.2,3,at=(0,3,1.5)) | uv_tile(\"n\")\n\
    door = box(1,0.1,2,at=(0,2.8,1)) | uv_tile(\"n\") | joint(pivot=(-0.5,2.8,0), axis=(0,0,1), type=\"hinge\")\n\
    crate = box(0.8,0.8,0.8,at=(2,1,0.4)) | paint(\"#446633\")\n";

fn glb_json(bytes: &[u8]) -> serde_json::Value {
    let n = u32::from_le_bytes(bytes[12..16].try_into().expect("4 bytes")) as usize;
    serde_json::from_slice(&bytes[20..20 + n]).expect("glb json")
}

/// The materials of the repeating sheet read one image on the second UV set, in the file as well.
#[test]
fn a_model_with_sheets_gets_one_occlusion_map_on_the_second_uv_set() {
    let game = |more: &str| run(&format!("units(\"m\")\n{TILE}{ROOM}game_ready(name=\"r\", target_tris=400, texture_size=64, lods=[1.0, 0.5]{more})"));
    let (s, note) = game("");
    assert!(note.contains("ambient occlusion map on the second UV set") && note.contains("shadows reach"), "{note}");
    let j = glb_json(&s.export_scene_glb_bytes(true).unwrap());
    let (mut second, mut own) = (std::collections::BTreeSet::new(), 0);
    for m in j["materials"].as_array().unwrap() {
        let o = &m["occlusionTexture"];
        match o["texCoord"].as_u64() {
            Some(1) => {
                assert!(m["pbrMetallicRoughness"]["baseColorTexture"]["texCoord"].as_u64().unwrap_or(0) == 0, "{m}");
                second.insert(j["textures"][o["index"].as_u64().unwrap() as usize]["source"].as_u64().unwrap());
            }
            _ => own += usize::from(!o.is_null()),
        }
    }
    assert_eq!(second.len(), 2, "one image per level: {}", j["materials"]);
    assert!(own > 0, "the crate keeps the atlas' own");
    for p in j["meshes"].as_array().unwrap().iter().flat_map(|m| m["primitives"].as_array().unwrap()) {
        let Some(m) = p["material"].as_u64() else { continue };
        if j["materials"][m as usize]["occlusionTexture"]["texCoord"] == 1 {
            assert!(!p["attributes"]["TEXCOORD_1"].is_null() && !p["attributes"]["TEXCOORD_0"].is_null(), "{p}");
        }
    }
    // The wall is dark at its foot and light in the middle; the open door leaves no shadow on it.
    let m = s.get_part("r_LOD0").unwrap();
    let shade = |p: [f64; 3], n: [f64; 3]| -> f32 {
        let uvs = marmor_core::marks::second_uvs(m).unwrap();
        let (p, n) = (Vec3::new(p[0], p[1], p[2]), Vec3::new(n[0], n[1], n[2]));
        let (mut near, mut sum) = (f64::INFINITY, 0.0);
        for (fi, f) in m.faces.iter().enumerate().filter(|(fi, _)| m.face_normal(*fi).dot(n) > 0.9) {
            let img = m.materials[f.mat_id as usize].maps.as_ref().unwrap().occlusion.as_ref().unwrap();
            for t in m.triangulate_face_corners(fi) {
                for i in 0..=24 {
                    for k in 0..=24 - i {
                        let w = [i as f64 / 24.0, k as f64 / 24.0, (24 - i - k) as f64 / 24.0];
                        let q = (0..3).fold(Vec3::ZERO, |a, c| a + m.verts[f.verts[t[c]]] * w[c]);
                        if (q - p).len() < near && !uvs[fi].is_empty() {
                            near = (q - p).len();
                            sum = img.sample(std::array::from_fn(|a| (0..3).map(|c| uvs[fi][t[c]][a] * w[c] as f32).sum()), 0)[0];
                        }
                    }
                }
            }
        }
        assert!(near < 0.3, "{near}");
        sum
    };
    let (foot, middle) = (shade([-2.0, 2.9, 0.05], FRONT), shade([-2.0, 2.9, 2.0], FRONT));
    assert!(foot < middle - 0.15 && middle > 0.9, "{foot} {middle}");

    let (s, note) = game(", ao_map=false");
    assert!(!note.contains("second UV set"), "{note}");
    assert!(!glb_json(&s.export_scene_glb_bytes(true).unwrap()).to_string().contains("TEXCOORD_1"));
    let (_, note) = game(", ao_map_size=512");
    assert!(note.contains("second UV set: 512x512 px"), "{note}");
    // Nothing repeats, so the atlas holds the shadows and no second set is needed.
    let (_, note) = run("crate = box(1,1,1) | paint(\"#446633\")\ngame_ready(name=\"c\", target_tris=100, texture_size=64)");
    assert!(!note.contains("second UV set"), "{note}");
}

#[test]
fn the_main_mesh_shades_a_group_on_its_occlusion_map() {
    let darkest = |more: &str| {
        let (s, note) = run(&format!(
            "units(\"m\")\n{TILE}slab = box(4,4,0.2) | uv_tile(\"n\")\npad = box(1.2,1.2,0.1,at=(0,0,0.3)) | mat(\"armour\", color=\"#444444\")\n\
             game_ready(name=\"a\", target_tris=400, texture_size=64, lods=[1.0], collision=\"none\", ao_distance=1, groups=[(\"cloth\", [\"slab\"])]{more})"
        ));
        assert!(note.contains("ambient occlusion map of a_cloth on the second UV set"), "{note}");
        let m = s.get_part("a_cloth_LOD0").unwrap();
        let img = m.materials.iter().find_map(|m| m.maps.as_ref()?.occlusion.clone()).expect("a map");
        (0..4096).map(|i| img.sample([(i % 64) as f32 / 64.0, (i / 64) as f32 / 64.0], 0)[0]).fold(1.0, Fmath::fmin)
    };
    let (under, open) = (darkest(""), darkest(", ao_alone=[\"pad\"]"));
    assert!(under < 0.4 && open > 0.9, "{under} {open}");
}

#[test]
fn an_occlusion_map_on_the_second_uv_set_comes_back_from_a_file() {
    let (s, _) = run(&format!("{TILE}{ROOM}game_ready(name=\"r\", target_tris=400, texture_size=64, lods=[1.0], collision=\"none\")"));
    let old = s.get_part("r_LOD0").unwrap();
    let back = marmor_core::import::read_glb_bytes(&marmor_core::export::write_glb_bytes(old, true).unwrap()).unwrap();
    let (a, b) = (old.materials.iter().find(|m| m.name == "n").unwrap(), back.materials.iter().find(|m| m.name == "n").unwrap());
    let (a, b) = (a.maps.as_ref().unwrap(), b.maps.as_ref().unwrap());
    assert!(a.occlusion_uv2 && b.occlusion_uv2);
    assert_eq!(a.occlusion.as_ref().unwrap().key(), b.occlusion.as_ref().unwrap().key());
    // Every face reads the same spot of the map as before.
    let spots = |m: &PolyMesh| {
        let uvs = marmor_core::marks::second_uvs(m).unwrap();
        let mut v: Vec<[i64; 5]> = Vec::new();
        for (f, u) in m.faces.iter().zip(uvs).filter(|(f, _)| m.materials[f.mat_id as usize].name == "n") {
            v.extend(f.verts.iter().zip(u).map(|(&p, t)| [m.verts[p].x, m.verts[p].y, m.verts[p].z, f64::from(t[0]), f64::from(t[1])].map(|x| (x * 1000.0).round() as i64)));
        }
        v.sort_unstable();
        v.dedup();
        v
    };
    let (a, b) = (spots(old), spots(&back));
    assert!(!a.is_empty() && a.len() == b.len(), "{} {}", a.len(), b.len());

    let dir = std::env::temp_dir().join(format!("marmor_ao_{}", std::process::id()));
    let files = s.write_texture_folder(&dir.join("unity.textures")).unwrap().0;
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(files.iter().filter(|f| f.ends_with("_AO_UV2.png")).count(), 1, "{files:?}");
}

#[test]
fn a_strip_follows_a_ribbon_that_bends() {
    // A ribbon 4 wide over an arc of 90 degrees, r = 40, in 9 steps of 2 quads.
    let code = format!(
        "units(\"cm\")\n{}_p = [((40*sin(90*k/9*pi/180)), 2*j - 2, 40*cos(90*k/9*pi/180)) for k in range(10) for j in range(3)]\n\
         tape = polyhedron(_p, [[k*3+j, k*3+3+j, k*3+4+j, k*3+1+j] for k in range(9) for j in range(2)]) | uv_trim(\"m\", \"rail\", along=\"grid\")",
        TRIM.replace("size=2", "size=32")
    );
    let (s, text) = run(&code);
    assert!(!text.contains("enlarged"), "{text}");
    let m = s.get_part("tape").expect("tape");
    let all: Vec<[f32; 2]> = m.faces.iter().flat_map(|f| f.uvs.iter().copied()).collect();
    let span = |k: usize| (all.iter().map(|t| f64::from(t[k])).fold(f64::INFINITY, |a, b| a.fmin(b)), all.iter().map(|t| f64::from(t[k])).fold(f64::NEG_INFINITY, |a, b| a.fmax(b)));
    // The strip lies in rows 128 to 192 of 512, and the ribbon fills just that.
    let (low, high) = span(1);
    assert!((low - 0.625).abs() < 1e-4 && (high - 0.75).abs() < 1e-4, "{low} {high}");
    // As long as the ribbon: nine chords of 10 degrees. The strip is 4 high, so it has its real size.
    let (from, to) = span(0);
    let long = 9.0 * 2.0 * 40.0 * 5.0f64.to_radians().fsin();
    assert!(((to - from) - long / 32.0).abs() < 1e-3, "{from} {to}");
    // Every quad stands the right way round in the picture.
    for f in &m.faces {
        let t = &f.uvs;
        let area: f32 = (0..4).map(|i| t[i][0] * t[(i + 1) % 4][1] - t[(i + 1) % 4][0] * t[i][1]).sum();
        assert!(area > 0.0);
    }
    // A closed band has no beginning.
    let e = fails(&format!("{TRIM}_p = [(cos(k*pi/4), sin(k*pi/4), z) for k in range(8) for z in (0, 0.3)]\n\
         a = polyhedron(_p, [[k*2, (k*2+2) % 16, (k*2+3) % 16, k*2+1] for k in range(8)]) | uv_trim(\"m\", \"rail\", along=\"grid\")"));
    assert!(e.contains("no grid that lies flat"), "{e}");
}
