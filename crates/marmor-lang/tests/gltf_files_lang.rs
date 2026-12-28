//! `--out model.gltf`: the same model as in the `.glb`, with its buffer and its images in files.

use marmor_core::scene::Scene;
use marmor_lang::{eval_script, Dialect};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn run(code: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    let o = eval_script(&mut s, Dialect::Pipe, code).expect(code);
    assert!(o.ok, "{}", o.text);
    s
}

/// An empty folder that is gone after the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("marmor_gltf_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("a folder");
        Self(p)
    }
    fn files(&self, sub: &str) -> Vec<String> {
        let mut l: Vec<String> = std::fs::read_dir(self.0.join(sub)).expect(sub).map(|f| f.expect("a file").file_name().to_string_lossy().into_owned()).collect();
        l.sort();
        l
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn chunks(glb: &[u8]) -> (Value, Vec<u8>) {
    let len = |at: usize| u32::from_le_bytes(glb[at..at + 4].try_into().expect("four bytes")) as usize;
    let n = len(12);
    (serde_json::from_slice(&glb[20..20 + n]).expect("JSON"), glb[28 + n..28 + n + len(20 + n)].to_vec())
}

fn decoded(uri: &str) -> String {
    let (b, mut out, mut i) = (uri.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| u8::from_str_radix(&uri[i + 1..i + 3], 16).expect("hex"));
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).expect("UTF-8")
}

/// The files of a `.gltf` put back into the chunks of a `.glb`.
fn together(path: &Path) -> (Value, Vec<u8>) {
    let mut g: Value = serde_json::from_slice(&std::fs::read(path).expect("the .gltf")).expect("JSON");
    let read = |uri: &Value| std::fs::read(path.with_file_name(decoded(uri.as_str().expect("a URI")))).expect("a file beside it");
    let mut bin = read(&g["buffers"][0]["uri"]);
    assert_eq!(g["buffers"][0]["byteLength"], bin.len());
    let count = g["images"].as_array().map_or(0, Vec::len);
    for i in 0..count {
        let bytes = read(&g["images"][i]["uri"]);
        let views = g["bufferViews"].as_array_mut().expect("views");
        views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len()}));
        let view = views.len() - 1;
        g["images"][i] = json!({"bufferView": view, "mimeType": "image/png", "name": g["images"][i]["name"]});
        bin.extend(bytes);
        bin.resize(bin.len().next_multiple_of(4), 0);
    }
    g["buffers"] = json!([{ "byteLength": bin.len() }]);
    (g, bin)
}

const TWO: &str = "a = box(1, 1, 1) | mat(\"m\", color=\"#805030\") | noise_paint | bake(64, name=\"Hull\")\n\
    b = box(1, 1, 1, at=(3, 0, 0)) | mat(\"m\", color=\"#305080\") | noise_paint | bake(64, name=\"hull\") | joint(\"a\", \"revolute\", axis=\"z\", limits=(0, 90), pivot=(3, 0, 0))\n\
    animate(\"open\", \"b\", [(0, 0), (1, 90)])\n";

fn two() -> String {
    TWO.replace("noise_paint", "paint(\"#111111\", mask=\"noise\", scale=0.3)")
}

#[test]
fn the_files_hold_what_the_glb_holds() {
    let s = run(&two());
    for scene in [true, false] {
        let dir = Folder::new(if scene { "scene" } else { "part" });
        let path = |ext: &str| dir.0.join(format!("my box #1.{ext}"));
        let write = |p: &Path| if scene { s.export_scene_path(p).map(|_| ()) } else { s.export(p, Some("b")).map(|_| ()) };
        write(&path("glb")).expect("a .glb");
        write(&path("gltf")).expect("a .gltf");
        let glb = std::fs::read(path("glb")).expect("the .glb");
        let (from_files, from_glb) = (together(&path("gltf")), chunks(&glb));
        assert_eq!(from_files.0, from_glb.0);
        assert!(from_files.1 == from_glb.1, "the buffers differ");
        assert_eq!(from_glb.0["animations"].is_array(), scene);
        // No image is left in the buffer.
        let bin = std::fs::metadata(path("bin")).expect("the .bin").len() as usize;
        assert!(bin < from_glb.1.len());
    }
}

#[test]
fn images_of_one_name_get_files_of_their_own_and_a_shared_image_one() {
    let dir = Folder::new("names");
    run(&two()).export_scene_path(&dir.0.join("two.gltf")).expect("a .gltf");
    let files = dir.files("Textures");
    let mut low: Vec<String> = files.iter().map(|f| f.to_lowercase()).collect();
    low.dedup();
    assert!(low.len() == files.len() && files.iter().any(|f| f.starts_with("Hull_")) && files.iter().any(|f| f.starts_with("hull_") && f.contains("_2.")), "{files:?}");
    // Both parts wear one atlas: its images are there once.
    let shared = Folder::new("shared");
    let s = run("a = box(1, 1, 1) | mat(\"m\", color=\"#805030\")\nb = box(1, 1, 2, at=(3, 0, 0)) | mat(\"n\", color=\"#305080\")\nbake(64, name=\"kit\")\n");
    s.export_scene_path(&shared.0.join("kit.gltf")).expect("a .gltf");
    let files = shared.files("Textures");
    assert!(!files.is_empty() && !files.iter().any(|f| f.contains("_2.")), "{files:?}");
    // Without images there is no folder for them.
    let plain = Folder::new("plain");
    run("a = box(1, 1, 1)").export(&plain.0.join("a.gltf"), None).expect("a .gltf");
    assert_eq!(plain.files(""), ["a.bin", "a.gltf"]);
}

#[test]
fn a_model_does_not_take_the_images_of_its_neighbour() {
    let dir = Folder::new("neighbour");
    let model = |color: &str| run(&format!("a = box(1, 1, 1) | mat(\"m\", color=\"{color}\") | bake(64, name=\"kit\")"));
    let (red, blue) = (model("#C03020"), model("#2030C0"));
    red.export_scene_path(&dir.0.join("one.gltf")).expect("the first");
    let e = blue.export_scene_path(&dir.0.join("two.gltf")).expect_err("the image is taken").to_string();
    assert!(e.contains("belongs to one.gltf too") && e.contains("name="), "{e}");
    assert!(!dir.0.join("two.gltf").exists() && !dir.0.join("two.bin").exists());
    // The same image may serve both, and a model may replace its own.
    red.export_scene_path(&dir.0.join("two.gltf")).expect("the same image");
    std::fs::remove_file(dir.0.join("two.gltf")).expect("removed");
    blue.export_scene_path(&dir.0.join(if cfg!(windows) { "ONE.gltf" } else { "one.gltf" })).expect("its own image");
}

#[test]
fn a_gltf_without_files_is_refused_with_the_way_out() {
    let s = run("a = box(1, 1, 1)");
    let mesh = s.merged_mesh(None).expect("a");
    for e in [s.export_scene_bytes("gltf").expect_err("a scene").to_string(), s.export_mesh_bytes(&mesh, "gltf").expect_err("a part")] {
        assert!(e.contains("only the native program writes; use .glb"), "{e}");
    }
}
