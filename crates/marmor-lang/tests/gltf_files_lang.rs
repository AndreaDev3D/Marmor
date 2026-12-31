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
    g["asset"]["extras"].as_object_mut().expect("extras").remove("marmor_files").expect("the list of images made here");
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
    let one = together(&dir.0.join("one.gltf"));
    let files = dir.files("Textures");
    blue.export_scene_path(&dir.0.join("two.gltf")).expect("the second");
    assert!(together(&dir.0.join("one.gltf")) == one, "the first model changed");
    assert!(together(&dir.0.join("two.gltf")).1 == chunks(&blue.export_scene_glb_bytes(true).expect("a .glb")).1);
    assert!(dir.files("Textures").contains(&"kit_BaseColor_2.png".to_string()));
    // Alone in the folder a model replaces its own images, under the same names.
    std::fs::remove_file(dir.0.join("two.gltf")).expect("removed");
    std::fs::remove_file(dir.0.join("Textures/kit_BaseColor_2.png")).expect("removed");
    blue.export_scene_path(&dir.0.join(if cfg!(windows) { "ONE.gltf" } else { "one.gltf" })).expect("its own images");
    assert_eq!(dir.files("Textures"), files);
    assert!(together(&dir.0.join("one.gltf")).1 != one.1);
}

/// Every file of a folder with its contents.
fn contents(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for f in std::fs::read_dir(dir).expect("a folder").map(|f| f.expect("a file").path()) {
        if f.is_dir() { out.extend(contents(&f)) } else { out.push((f.clone(), std::fs::read(&f).expect("a file"))) }
    }
    out.sort();
    out
}

/// A folder with pictures of the author's own, each of another grey.
fn own_pictures(name: &str, files: &[&str]) -> Folder {
    let dir = Folder::new(name);
    for (k, f) in files.iter().enumerate() {
        let p = dir.0.join(f);
        std::fs::create_dir_all(p.parent().expect("a folder")).expect("a folder");
        std::fs::write(p, marmor_core::texture::Texture::from_grey("x", 4, 4, &[20 * (k as u8 + 1); 16]).bytes).expect("a picture");
    }
    dir
}

/// Runs a script that reads files, `DIR` being the folder, and exports it there.
fn export(dir: &Folder, code: &str, to: &str) -> Result<(), String> {
    let mut s = Scene::new();
    (s.strict_manifold, s.allow_fs_import) = (true, true);
    let code = code.replace("DIR", &dir.0.to_string_lossy().replace('\\', "/"));
    eval_script(&mut s, Dialect::Pipe, &code).expect(&code);
    s.export_scene_path(&dir.0.join(to)).map_err(|e| e.to_string())?;
    shows(&dir.0.join(to), &s);
    Ok(())
}

/// The files show what the `.glb` shows.
fn shows(gltf: &Path, s: &Scene) {
    let (files, glb) = (together(gltf), chunks(&s.export_scene_glb_bytes(true).expect("a .glb")));
    assert!(files.0 == glb.0 && files.1 == glb.1, "{} is not the model", gltf.display());
}

#[test]
fn pictures_of_the_author_are_never_written_over() {
    let own = ["Textures/paint.png", "Textures/rough.png", "Textures/orm.png", "Textures/arm_orm.png", "Textures/brick.png", "other/brick.png", "other/paint.png"];
    let dir = own_pictures("own", &own);
    let before = contents(&dir.0);
    let kept = || before.iter().all(|(p, b)| std::fs::read(p).expect("still there") == *b);
    let lamp = "arm = box(1, 1, 1) | unwrap() | mat(\"arm\", color_map=\"DIR/Textures/paint.png\", roughness_map=\"DIR/Textures/rough.png\")\n\
        base = box(1, 1, 1) | move(2, 0, 0) | unwrap() | mat(\"base\", color=(0.6, 0.6, 0.6), orm_map=\"DIR/Textures/orm.png\")\n\
        wall = box(1, 1, 1) | move(4, 0, 0) | unwrap() | mat(\"wall\", color_map=\"DIR/other/brick.png\")\n\
        step = box(1, 1, 1) | move(6, 0, 0) | unwrap() | mat(\"step\", color_map=\"DIR/Textures/brick.png\")\n";
    export(&dir, lamp, "lamp.gltf").expect("the lamp");
    assert!(kept());
    let all = contents(&dir.0);
    let made: Vec<String> = dir.files("Textures").into_iter().filter(|f| !own.contains(&format!("Textures/{f}").as_str())).collect();
    assert_eq!(made, ["arm_orm_2.png", "brick_2.png"]);
    // The same script gives the same files again.
    export(&dir, lamp, "lamp.gltf").expect("the lamp again");
    assert!(contents(&dir.0) == all, "{:?}", dir.files("Textures"));
    // A picture that the script does not read any more is still the author's, though the last .gltf shows it.
    export(&dir, &lamp.replace("Textures/paint", "other/paint"), "lamp.gltf").expect("other paint");
    assert!(kept() && dir.files("Textures").contains(&"paint_2.png".to_string()));
    // What the export made it replaces.
    let files = dir.files("Textures");
    export(&dir, &lamp.replace("Textures/paint", "other/paint").replace("Textures/rough", "other/brick"), "lamp.gltf").expect("another roughness");
    assert!(kept() && dir.files("Textures") == files, "{:?}", dir.files("Textures"));
    // One part alone goes the same way.
    let mut s = Scene::new();
    (s.strict_manifold, s.allow_fs_import) = (true, true);
    eval_script(&mut s, Dialect::Pipe, &lamp.replace("DIR", &dir.0.to_string_lossy().replace('\\', "/"))).expect("the lamp");
    s.export(&dir.0.join("arm.gltf"), Some("arm")).expect("the arm");
    assert!(kept());
}

#[test]
fn an_image_that_the_script_came_to_read_is_never_written_over() {
    let dir = own_pictures("came", &["src/paint.png", "alt/paint.png"]);
    let cube = |file: &str| format!("a = box(1, 1, 1) | unwrap() | mat(\"m\", color_map=\"DIR/{file}\")");
    export(&dir, &cube("src/paint.png"), "k.gltf").expect("a cube");
    let paint = std::fs::read(dir.0.join("Textures/paint.png")).expect("the copy");
    // Now the copy is the only one, and the script reads it.
    std::fs::remove_dir_all(dir.0.join("src")).expect("the folder");
    export(&dir, &cube("Textures/paint.png"), "k.gltf").expect("the copy");
    export(&dir, &cube("alt/paint.png"), "k.gltf").expect("another picture");
    assert!(std::fs::read(dir.0.join("Textures/paint.png")).expect("still there") == paint);
    assert_eq!(dir.files("Textures"), ["paint.png", "paint_2.png"]);
}

#[test]
fn the_gltf_names_its_files_as_they_are_on_disk() {
    let dir = Folder::new("case");
    std::fs::create_dir(dir.0.join("textures")).expect("a folder");
    let cube = |name: &str, color: &str| format!("a = box(1, 1, 1) | mat(\"m\", color=\"{color}\") | paint(\"#111111\", mask=\"noise\") | bake(64, name=\"{name}\")");
    for (name, color, to) in [("kit", "#803020", "k.gltf"), ("KIT", "#208030", "k.gltf"), ("Kit", "#A08030", "K.gltf")] {
        export(&dir, &cube(name, color), to).expect(name);
        let g: Value = serde_json::from_slice(&std::fs::read(dir.0.join(to)).expect("the .gltf")).expect("JSON");
        let uris: Vec<&Value> = g["images"].as_array().expect("images").iter().chain(g["buffers"].as_array().expect("a buffer")).map(|f| &f["uri"]).collect();
        assert!(uris.len() > 2, "{uris:?}");
        for uri in uris {
            // Windows opens the file under any case, so look at the names.
            let uri = decoded(uri.as_str().expect("a URI"));
            let (folder, file) = uri.rsplit_once('/').unwrap_or(("", &uri));
            assert!(dir.files("").iter().any(|f| f == folder) || folder.is_empty(), "{uri}: {:?}", dir.files(""));
            assert!(dir.files(folder).iter().any(|f| f == file), "{uri}: {:?}", dir.files(folder));
        }
    }
}

#[cfg(windows)]
#[test]
fn a_model_that_another_program_has_locked_is_named_in_the_error() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = Folder::new("locked");
    let cube = |z: u8| format!("a = box(1, 1, {z}) | mat(\"m\") | bake(64)");
    export(&dir, &cube(1), "k.gltf").expect("a cube");
    let before = contents(&dir.0);
    let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.0.join("k.gltf")).expect("the .gltf");
    let e = export(&dir, &cube(2), "k.gltf").expect_err("a locked file");
    drop(lock);
    assert!(e.contains("k.gltf") && !e.contains("k.bin"), "{e}");
    assert!(contents(&dir.0) == before);
}

#[test]
fn a_foreign_buffer_is_an_error_and_stays() {
    let dir = Folder::new("bin");
    std::fs::write(dir.0.join("model.bin"), b"measurements").expect("a file");
    let e = export(&dir, "a = box(1, 1, 1) | mat(\"m\") | bake(64)", "model.gltf").expect_err("a file in the way");
    assert!(e.contains("model.bin' is there already") && e.contains("give the .gltf another name"), "{e}");
    assert_eq!(dir.files(""), ["model.bin"]);
    assert_eq!(std::fs::read(dir.0.join("model.bin")).expect("the file"), b"measurements");
    // Its own buffer a model replaces.
    export(&dir, "a = box(1, 1, 1) | mat(\"m\") | bake(64)", "box.gltf").expect("a box");
    export(&dir, "a = box(1, 1, 2) | mat(\"m\") | bake(64)", "box.gltf").expect("a taller box");
}

#[test]
fn a_gltf_without_files_is_refused_with_the_way_out() {
    let s = run("a = box(1, 1, 1)");
    let mesh = s.merged_mesh(None).expect("a");
    for e in [s.export_scene_bytes("gltf").expect_err("a scene").to_string(), s.export_mesh_bytes(&mesh, "gltf").expect_err("a part")] {
        assert!(e.contains("only the native program writes; use .glb"), "{e}");
    }
}

#[test]
fn a_gltf_reads_back_like_the_glb() {
    let dir = Folder::new("read_back");
    let s = run("units(\"cm\")\na = sphere(2, 24) | mat(\"p\", color=\"#884422\") | paint(\"#22AA44\", mask=\"noise\", scale=2)\ngame_ready(target_tris=200, texture_size=64, lods=[1], name=\"a\", collision=\"none\")");
    s.export_scene_path(&dir.0.join("a.gltf")).expect("the .gltf");
    s.export_scene_path(&dir.0.join("a.glb")).expect("the .glb");
    let load = |f: &str| {
        let p = dir.0.join(f).to_string_lossy().replace('\\', "/");
        run(&format!("units(\"cm\")\nb = load(\"{p}\")"))
    };
    let (g, b) = (load("a.gltf"), load("a.glb"));
    let (g, b) = (g.get_part("b").expect("b"), b.get_part("b").expect("b"));
    assert_eq!(g.verts.iter().map(|v| [v.x, v.y, v.z]).collect::<Vec<_>>(), b.verts.iter().map(|v| [v.x, v.y, v.z]).collect::<Vec<_>>());
    assert_eq!(g.faces.len(), b.faces.len());
    let images = |m: &marmor_core::mesh::PolyMesh| m.materials.iter().filter(|m| m.maps.is_some()).count();
    assert!(images(g) > 0 && images(g) == images(b));
    // No file outside the folder of the model.
    for bad in ["../a.bin", "/a.bin", "C:/a.bin", "%2e%2e/a.bin"] {
        let mut j: Value = serde_json::from_slice(&std::fs::read(dir.0.join("a.gltf")).expect("the .gltf")).expect("JSON");
        j["buffers"][0]["uri"] = bad.into();
        std::fs::write(dir.0.join("bad.gltf"), j.to_string()).expect("written");
        let e = marmor_core::import::import_mesh(&dir.0.join("bad.gltf")).expect_err(bad);
        assert!(e.contains("outside its own folder"), "{bad}: {e}");
    }
}
