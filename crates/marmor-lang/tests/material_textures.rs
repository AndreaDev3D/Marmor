//! `mat()` image textures: packing, `.glb` embedding, round trip, preview and limits.

use marmor_core::fmath::Fmath;
use marmor_core::image::{decode_image, RgbaImage};
use marmor_core::render::{encode_png_rgb_bytes, encode_png_rgba, render_view_png_bytes};
use marmor_core::texture::{AlphaMode, UvTransform};
use marmor_core::{PolyMesh, Scene, Unit};
use marmor_lang::{eval_script, Dialect};
use serde_json::Value;

/// `w x h` opaque PNG from a pixel function.
fn png(w: usize, h: usize, px: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
    let rgb: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| px(x, y)).collect();
    encode_png_rgb_bytes(w as u32, h as u32, &rgb)
}

/// Red, green / blue, white quarters (top row first).
fn quarters() -> Vec<u8> {
    png(16, 16, |x, y| match (x < 8, y < 8) {
        (true, true) => [255, 0, 0],
        (false, true) => [0, 255, 0],
        (true, false) => [0, 0, 255],
        (false, false) => [255, 255, 255],
    })
}

/// A scene without file access holding `assets`.
fn scene(assets: &[(&str, Vec<u8>)]) -> Scene {
    let mut s = Scene::new();
    s.allow_fs_import = false;
    for (n, b) in assets {
        s.insert_asset(*n, b.clone());
    }
    s
}

fn run(s: &mut Scene, src: &str) -> marmor_core::Observation {
    eval_script(s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{src}: {e}"))
}

fn part(s: &Scene, n: &str) -> PolyMesh {
    PolyMesh::clone(s.get_part(n).expect("part"))
}

fn split(glb: &[u8]) -> (Value, Vec<u8>) {
    let n = u32::from_le_bytes(glb[12..16].try_into().expect("valid glb")) as usize;
    (serde_json::from_slice(&glb[20..20 + n]).expect("valid glb"), glb[28 + n..].to_vec())
}

fn image_bytes(json: &Value, bin: &[u8], i: usize) -> Vec<u8> {
    let bv = &json["bufferViews"][json["images"][i]["bufferView"].as_u64().expect("valid glb") as usize];
    let off = bv["byteOffset"].as_u64().expect("valid glb") as usize;
    assert_eq!(off % 4, 0);
    bin[off..off + bv["byteLength"].as_u64().expect("valid glb") as usize].to_vec()
}

fn glb(m: &PolyMesh) -> (Value, Vec<u8>, Vec<u8>) {
    let raw = marmor_core::export::write_glb_bytes(m, true).expect("valid glb");
    let (j, b) = split(&raw);
    (j, b, raw)
}

#[test]
fn colour_map_is_embedded_unchanged_and_used_as_it_is() {
    let q = quarters();
    let mut s = scene(&[("q.png", q.clone())]);
    let o = run(&mut s, "p = box(1,1,1) | mat(\"m\", color_map=\"q.png\")");
    assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    let (j, b, _) = glb(&part(&s, "p"));
    let m = &j["materials"][0];
    let ti = m["pbrMetallicRoughness"]["baseColorTexture"]["index"].as_u64().unwrap() as usize;
    let img = j["textures"][ti]["source"].as_u64().unwrap() as usize;
    assert_eq!(image_bytes(&j, &b, img), q);
    assert_eq!(j["images"][img]["mimeType"], "image/png");
    assert_eq!(m["pbrMetallicRoughness"]["baseColorFactor"], serde_json::json!([1.0, 1.0, 1.0, 1.0]));
    assert!(m.get("alphaMode").is_none());
    assert!(j["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"].is_u64());
    assert_eq!(j["buffers"][0]["byteLength"].as_u64().unwrap() as usize, b.len());
}

#[test]
fn separate_maps_are_packed_into_one_orm_image() {
    let mut s = scene(&[
        ("r.png", png(4, 4, |x, _| [40 * x as u8; 3])),
        ("m.png", png(4, 4, |_, y| [50 * y as u8; 3])),
        ("ao.png", png(8, 8, |_, _| [200; 3])),
    ]);
    run(&mut s, "p = box(1,1,1) | mat(\"m\", roughness_map=\"r.png\", metallic_map=\"m.png\", ao_map=\"ao.png\", ao_strength=0.5)");
    let (j, b, _) = glb(&part(&s, "p"));
    let m = &j["materials"][0];
    assert_eq!(j["images"].as_array().unwrap().len(), 1);
    assert_eq!(m["occlusionTexture"]["index"], m["pbrMetallicRoughness"]["metallicRoughnessTexture"]["index"]);
    assert_eq!(m["occlusionTexture"]["strength"], 0.5);
    assert_eq!((&m["pbrMetallicRoughness"]["metallicFactor"], &m["pbrMetallicRoughness"]["roughnessFactor"]), (&1.0.into(), &1.0.into()));
    let i = decode_image(&image_bytes(&j, &b, 0)).unwrap();
    // The largest source sets the size; the centre of texel 3 of 4 lies between texels 6 and 7 of 8.
    assert_eq!((i.width, i.height), (8, 8));
    assert_eq!(i.get(0, 0), [200, 0, 0, 255]);
    assert_eq!(i.get(7, 7), [200, 120, 150, 255]);

    let e = eval_script(&mut s, Dialect::Pipe, "p = box(1,1,1) | mat(\"m\", orm_map=\"ao.png\", ao_map=\"ao.png\")").unwrap_err();
    assert!(e.contains("orm_map already holds"), "{e}");
}

#[test]
fn opacity_and_alpha_modes() {
    let mut s = scene(&[("q.png", quarters()), ("o.png", png(16, 16, |x, _| [if x < 8 { 0 } else { 255 }; 3]))]);
    let mode = |s: &mut Scene, args: &str| {
        run(s, &format!("p = box(1,1,1) | mat(\"m\", {args})"));
        let (j, b, _) = glb(&part(s, "p"));
        (j["materials"][0].clone(), j, b)
    };
    let (m, j, b) = mode(&mut s, "color_map=\"q.png\", opacity_map=\"o.png\"");
    assert_eq!(m["alphaMode"], "BLEND");
    let i = decode_image(&image_bytes(&j, &b, 0)).unwrap();
    assert_eq!((i.get(0, 0), i.get(15, 0)), ([255, 0, 0, 0], [0, 255, 0, 255]));
    let (m, ..) = mode(&mut s, "color_map=\"q.png\", opacity_map=\"o.png\", alpha_cutoff=0.25");
    assert_eq!((&m["alphaMode"], &m["alphaCutoff"]), (&"MASK".into(), &0.25.into()));
    let (m, ..) = mode(&mut s, "color_map=\"q.png\", opacity_map=\"o.png\", alpha_mode=\"opaque\"");
    assert!(m.get("alphaMode").is_none());
    let (m, ..) = mode(&mut s, "color=(1,1,1,0.5), color_map=\"q.png\"");
    assert_eq!(m["alphaMode"], "BLEND");
}

#[test]
fn directx_normals_are_flipped_and_clearcoat_is_written() {
    let mut s = scene(&[("n.png", png(2, 2, |_, _| [128, 200, 230]))]);
    run(&mut s, "p = box(1,1,1) | mat(\"m\", normal=\"n.png\", normal_format=\"directx\", normal_strength=0.5, clearcoat=0.75)");
    let (j, b, _) = glb(&part(&s, "p"));
    let m = &j["materials"][0];
    assert_eq!(m["normalTexture"]["scale"], 0.5);
    assert_eq!(decode_image(&image_bytes(&j, &b, 0)).unwrap().get(0, 0), [128, 55, 230, 255]);
    assert_eq!(m["extensions"]["KHR_materials_clearcoat"]["clearcoatFactor"], 0.75);
    assert!(j["extensionsUsed"].as_array().unwrap().contains(&"KHR_materials_clearcoat".into()));
}

#[test]
fn uv_transform_matches_gltf_at_every_corner() {
    let t = UvTransform { scale: [2.0, 3.0], offset: [0.25, -0.5], rotate_deg: 30.0 };
    let g = t.to_gltf();
    let f = |k: &str, i: usize| g[k][i].as_f64().unwrap();
    let (s, c) = g["rotation"].as_f64().unwrap().fsin_cos();
    for uv in [[0.0f32, 0.0], [1.0, 0.0], [0.3, 0.8]] {
        // KHR_texture_transform on the exported (top-left origin) coordinate.
        let (u, v) = (uv[0] as f64 * f("scale", 0), (1.0 - uv[1] as f64) * f("scale", 1));
        let got = [c * u + s * v + f("offset", 0), 1.0 - (-s * u + c * v + f("offset", 1))];
        let want = t.apply(uv);
        assert!((got[0] - want[0] as f64).abs() < 1e-5 && (got[1] - want[1] as f64).abs() < 1e-5, "{uv:?}: {got:?} vs {want:?}");
    }
    let back = UvTransform::from_gltf(&g);
    assert!((back.offset[0] - 0.25).abs() < 1e-5 && (back.offset[1] + 0.5).abs() < 1e-5 && (back.rotate_deg - 30.0).abs() < 1e-3, "{back:?}");
}

#[test]
fn textured_glb_round_trip_keeps_images_uvs_and_factors() {
    let mut s = scene(&[("q.png", quarters()), ("n.png", png(2, 2, |_, _| [128, 128, 255]))]);
    run(&mut s, "p = box(1,2,3) | mat(\"m\", color=\"#FF8000\", color_map=\"q.png\", normal_map=\"n.png\", orm_map=\"n.png\", roughness=0.4, uv_scale=2, uv_rotate=90, alpha_cutoff=0.3)");
    let (j, _, raw) = glb(&part(&s, "p"));
    s.insert_asset("x.glb", raw);
    run(&mut s, "r = load(\"x.glb\")");
    let back = part(&s, "r");
    let (a, b) = (part(&s, "p").materials[0].maps.clone().unwrap(), back.materials[0].maps.clone().unwrap());
    assert_eq!((&a.base_color, &a.normal, &a.metallic_roughness, &a.occlusion), (&b.base_color, &b.normal, &b.metallic_roughness, &b.occlusion));
    assert_eq!(b.alpha, AlphaMode::Mask(0.3));
    assert!((back.materials[0].roughness - 0.4).abs() < 1e-6);
    assert!((back.materials[0].color[1] - 128.0 / 255.0).abs() < 1e-4);
    assert!(back.faces.iter().all(|f| f.uvs.len() == 3));
    let (j2, _, _) = glb(&back);
    for k in ["images", "textures", "samplers"] {
        assert_eq!(j[k].as_array().unwrap().len(), j2[k].as_array().unwrap().len(), "{k}");
    }
    let xf = |j: &Value| j["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]["extensions"]["KHR_texture_transform"].clone();
    for i in 0..2 {
        assert!((xf(&j)["offset"][i].as_f64().unwrap() - xf(&j2)["offset"][i].as_f64().unwrap()).abs() < 1e-5);
    }
}

#[test]
fn an_untextured_glb_loads_with_its_own_uvs() {
    let mut s = scene(&[]);
    run(&mut s, "p = box(1,1,1) | mat(\"m\", color=(1,0,0))");
    let (j, _, raw) = glb(&part(&s, "p"));
    assert!(j.get("images").is_none() && j.get("samplers").is_none());
    s.insert_asset("x.glb", raw);
    run(&mut s, "r = load(\"x.glb\")");
    let r = part(&s, "r");
    assert!(r.faces.iter().all(|f| f.uvs.len() == 3) && r.materials[0].maps.is_none());
    // A picture put on it later lands where the file's UVs say: every corner kept its own.
    let corners = |m: &PolyMesh| {
        let (j, b, _) = glb(m);
        let prim = &j["meshes"][0]["primitives"][0]["attributes"];
        let floats = |name: &str, width: usize| {
            let acc = &j["accessors"][prim[name].as_u64().expect(name) as usize];
            let view = &j["bufferViews"][acc["bufferView"].as_u64().expect("view") as usize];
            let from = view["byteOffset"].as_u64().unwrap_or(0) as usize;
            let n = acc["count"].as_u64().expect("count") as usize * width;
            let at = |i: usize| f32::from_le_bytes(b[from + 4 * i..from + 4 * i + 4].try_into().expect("float"));
            (0..n).map(|i| (at(i) * 1e4).round() as i64).collect::<Vec<_>>()
        };
        let (p, uv) = (floats("POSITION", 3), floats("TEXCOORD_0", 2));
        p.chunks(3).zip(uv.chunks(2)).map(|(p, t)| (p.to_vec(), t.to_vec())).collect::<std::collections::BTreeSet<_>>()
    };
    let kept = corners(&r);
    assert!(kept.len() > 8, "{} corners", kept.len());
    assert_eq!(kept, corners(&part(&s, "p")));
}

#[test]
fn a_scene_embeds_a_shared_image_once() {
    let mut s = scene(&[("q.png", quarters())]);
    run(&mut s, "a = box(1,1,1) | mat(\"one\", color_map=\"q.png\")\nb = sphere(1) | move(4,0,0) | mat(\"two\", color_map=\"q.png\", roughness=0.1)\nc = box(1,1,1) | move(8,0,0) | mat(\"one\", color=\"#CCCCCC\")\nd = box(1,1,1) | move(12,0,0) | mat(\"one\", color_map=\"q.png\")");
    let arcs: Vec<_> = ["a", "b", "c", "d"].iter().map(|n| (*n, std::sync::Arc::new(part(&s, n)), [0.0; 3])).collect();
    let nodes: Vec<_> = arcs.iter().map(|(n, m, t)| (*n, m, *t)).collect();
    let (j, b) = split(&marmor_core::export::write_scene_glb_bytes_with_unit(&nodes, true, Unit::Meter).unwrap());
    assert_eq!(j["images"].as_array().unwrap().len(), 1);
    assert_eq!(j["materials"].as_array().unwrap().len(), 3, "a textured and a plain material of one name stay apart");
    assert_eq!(image_bytes(&j, &b, 0), quarters());
    assert_eq!(j["buffers"][0]["byteLength"].as_u64().unwrap() as usize, b.len());
}

/// The preview shows the image the right way up: seen from the top, +V is up the picture.
#[test]
fn preview_shows_the_image_upright() {
    let mut s = scene(&[("q.png", quarters())]);
    run(&mut s, "p = plane(2) | mat(\"m\", color_map=\"q.png\")");
    let img = decode_image(&render_view_png_bytes(&part(&s, "p"), 256, "top").unwrap()).unwrap();
    let strongest = |x: usize, y: usize| {
        let p = img.get(x, y).map(u32::from);
        (p[0] > 2 * p[1].max(p[2]), p[1] > 2 * p[0].max(p[2]), p[2] > 2 * p[0].max(p[1]))
    };
    assert_eq!(strongest(80, 90), (true, false, false), "top left is red: {:?}", img.get(80, 90));
    assert_eq!(strongest(176, 90), (false, true, false), "top right is green");
    assert_eq!(strongest(80, 180), (false, false, true), "bottom left is blue");
}

#[test]
fn preview_cuts_masked_texels_and_bends_light_with_the_normal_map() {
    let hole = encode_png_rgba(2, 1, &[255, 0, 0, 255, 255, 0, 0, 0]);
    let mut s = scene(&[("h.png", hole), ("n.png", png(2, 2, |_, _| [250, 128, 160]))]);
    run(&mut s, "p = plane(2) | mat(\"m\", color_map=\"h.png\", alpha_mode=\"mask\")\nf = plane(2) | mat(\"f\")\nn = plane(2) | mat(\"n\", normal_map=\"n.png\")");
    let view = |n: &str| -> RgbaImage { decode_image(&render_view_png_bytes(&part(&s, n), 256, "top").unwrap()).unwrap() };
    let p = view("p");
    assert!(p.get(80, 130)[2] < 80 && p.get(176, 130)[2] > 200, "left kept {:?}, right cut {:?}", p.get(80, 130), p.get(176, 130));
    assert_ne!(view("f").get(80, 130), view("n").get(80, 130));
}

#[test]
fn problems_are_named() {
    let mut huge = png(1, 1, |_, _| [0; 3]);
    huge[16..20].copy_from_slice(&20000u32.to_be_bytes());
    let mut s = scene(&[("q.png", quarters()), ("t.png", b"not an image".to_vec()), ("huge.png", huge)]);
    let err = |s: &mut Scene, args: &str| eval_script(s, Dialect::Pipe, &format!("p = box(1,1,1) | mat(\"m\", {args})")).unwrap_err();
    for (args, want) in [
        ("color_map=\"none.png\"", "attach the texture file"),
        ("color_map=\"t.png\"", "expected PNG or baseline JPEG"),
        ("color_map=\"huge.png\"", "larger than 8192 px"),
        ("color_map=\"q.png\", alpha_mode=\"cut\"", "alpha_mode 'cut'"),
        ("normal_format=\"directx\"", "needs normal_map="),
        ("color=\"#12\"", "is not a colour"),
    ] {
        let e = err(&mut s, args);
        assert!(e.contains(want), "{args}: {e}");
    }
    let o = run(&mut s, "b = box(1,1,1,calc_uvs=false) | mat(\"m\", color_map=\"q.png\")");
    assert!(o.warnings.iter().any(|w| w.contains("6 of 6 textured faces have no UVs")), "{:?}", o.warnings);
}

/// A tiny file that inflates to far more than its image needs is refused instead of filling memory.
#[test]
fn an_oversized_png_stream_is_refused() {
    let mut big = png(2000, 2000, |_, _| [0; 3]);
    big[16..20].copy_from_slice(&1u32.to_be_bytes());
    big[20..24].copy_from_slice(&1u32.to_be_bytes());
    let e = decode_image(&big).unwrap_err();
    assert!(e.contains("longer than the image needs"), "{e}");
}
