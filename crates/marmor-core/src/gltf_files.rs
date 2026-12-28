//! glTF as one `.glb`, or as a `.gltf` with its buffer and its images in files beside it. An engine
//! that imports pictures itself can then compress them and limit their size.

use crate::hash::HashSet;
use crate::texture::Texture;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::sync::Arc;

/// The folder for the images beside a `.gltf`.
const FOLDER: &str = "Textures";

/// Why there is no `.gltf` in memory or in a browser.
pub(crate) const NEEDS_FILES: &str = "a .gltf keeps its buffer and its images in files beside it, which only the native program writes; use .glb, which holds them";

/// A written glTF model.
pub(crate) struct Gltf {
    pub json: String,
    pub bin: Vec<u8>,
    /// The images that are not in `bin`: their files, in the folder [`FOLDER`].
    #[cfg_attr(target_arch = "wasm32", expect(dead_code, reason = "only the native program writes several files"))]
    pub images: Vec<(String, Arc<Texture>)>,
}

impl Gltf {
    /// The model as a `.glb`.
    pub fn glb(self) -> Vec<u8> {
        let (mut json, bin) = (self.json.into_bytes(), self.bin);
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        for (kind, chunk) in [(b"JSON", &json), (b"BIN\0", &bin)] {
            out.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(chunk);
        }
        out
    }
}

/// `name` as a file name that every system takes, Windows too.
fn file_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let s = s.trim_start().trim_end_matches([' ', '.']);
    let device = s.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |p: &str| device.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    match s {
        "" => "image".into(),
        _ if ["CON", "PRN", "AUX", "NUL"].contains(&device.as_str()) || numbered("COM") || numbered("LPT") => format!("_{s}"),
        _ => s.into(),
    }
}

/// The file of each image. No two differ in upper and lower case only: Windows takes them for one.
pub(crate) fn image_files(list: &[Arc<Texture>]) -> Vec<String> {
    let mut used = HashSet::default();
    list.iter()
        .map(|t| {
            let (stem, ext) = (file_name(&t.name), if t.mime == "image/jpeg" { "jpg" } else { "png" });
            let mut name = format!("{stem}.{ext}");
            let mut n = 1;
            while !used.insert(name.to_lowercase()) {
                n += 1;
                name = format!("{stem}_{n}.{ext}");
            }
            name
        })
        .collect()
}

/// A file name as part of a URI.
pub(crate) fn uri(name: &str) -> String {
    name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The URI of an image file of [`image_files`].
pub(crate) fn image_uri(file: &str) -> String {
    format!("{FOLDER}/{}", uri(file))
}

/// Write `<name>.gltf`, `<name>.bin` and `Textures/<image name>.png`. `make` gets the URI of the
/// buffer. Returns the bytes written.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn save(path: &Path, make: impl FnOnce(&str) -> Result<Gltf, String>) -> Result<usize, String> {
    let fail = |p: &Path, e: std::io::Error| format!("cannot write '{}': {e}", p.display());
    let bin = path.with_extension("bin");
    let model = make(&uri(&bin.file_name().unwrap_or_default().to_string_lossy()))?;
    let dir = path.with_file_name(FOLDER);
    for (file, t) in &model.images {
        let p = dir.join(file);
        if std::fs::read(&p).is_ok_and(|old| old != t.bytes) {
            if let Some(other) = other_owner(path, &image_uri(file)) {
                return Err(format!("'{}' belongs to {other} too, with another image: write each model to a folder of its own, or give the assets names of their own (name=)", p.display()));
            }
        }
    }
    if !model.images.is_empty() {
        std::fs::create_dir_all(&dir).map_err(|e| fail(&dir, e))?;
    }
    // The .gltf comes last: a program that watches the folder finds the rest in place.
    let mut size = 0;
    let images = model.images.iter().map(|(file, t)| (dir.join(file), t.bytes.as_slice()));
    for (p, bytes) in images.chain([(bin, model.bin.as_slice()), (path.to_path_buf(), model.json.as_bytes())]) {
        std::fs::write(&p, bytes).map_err(|e| fail(&p, e))?;
        size += bytes.len();
    }
    Ok(size)
}

/// Another `.gltf` beside `path` that shows the image at `uri`.
#[cfg(not(target_arch = "wasm32"))]
fn other_owner(path: &Path, uri: &str) -> Option<String> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let word = format!("\"{uri}\"").to_lowercase();
    let own = std::fs::canonicalize(path).ok();
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|f| Some(f.ok()?.path()))
        .filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("gltf")))
        .filter(|f| own.is_none() || std::fs::canonicalize(f).ok() != own)
        .filter(|f| std::fs::read_to_string(f).is_ok_and(|s| s.to_lowercase().contains(&word)))
        .filter_map(|f| Some(f.file_name()?.to_string_lossy().into_owned()))
        .collect();
    found.sort();
    found.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_names_are_safe_and_unique_on_windows() {
        let named = |n: &str, k: u8| Arc::new(Texture::from_grey(n, 1, 1, &[k]));
        let list = [named("hull_AO", 0), named("Hull_ao", 1), named("a/b:c", 2), named("con", 3), named("Lpt1.old", 4), named(" .. ", 5), named("hull_ao_2", 6), named("comet", 7)];
        assert_eq!(image_files(&list), ["hull_AO.png", "Hull_ao_2.png", "a_b_c.png", "_con.png", "_Lpt1.old.png", "image.png", "hull_ao_2_2.png", "comet.png"]);
        assert_eq!(image_uri("Lack #2 \u{e4}.png"), "Textures/Lack%20%232%20%C3%A4.png");
    }
}
