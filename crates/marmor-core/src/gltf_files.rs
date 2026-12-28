//! glTF as one `.glb`, or as a `.gltf` with its buffer and its images in files beside it. An engine
//! that imports pictures itself can then compress them and limit their size.

use crate::hash::HashSet;
use crate::texture::Texture;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// The folder for the images beside a `.gltf`.
#[cfg(not(target_arch = "wasm32"))]
const FOLDER: &str = "Textures";

/// Where a `.gltf` lists the images that Marmor made with it, in `asset.extras`.
pub(crate) const MADE: &str = "marmor_files";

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

/// `name` as a file name that every system takes, Windows too, at most 100 bytes long.
fn file_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let s = s.trim_start();
    let end = s.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|&end| end <= 100).last().unwrap_or(0);
    let s = s[..end].trim_end_matches([' ', '.']);
    let device = s.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |p: &str| device.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    match s {
        "" => "image".into(),
        _ if ["CON", "PRN", "AUX", "NUL"].contains(&device.as_str()) || numbered("COM") || numbered("LPT") => format!("_{s}"),
        _ => s.into(),
    }
}

/// How a model in separate files names them.
pub(crate) struct Apart<'a> {
    /// The URI of the buffer.
    pub bin: String,
    /// The folder for the images.
    pub folder: String,
    /// The file for this image when it wants this name: another name when it is on disk in other
    /// upper and lower case, none when the file is not free.
    pub file: &'a dyn Fn(&str, &Texture) -> Option<String>,
    /// Is that file made here, now or by an earlier export? Else it was there, with this very image.
    pub made: &'a dyn Fn(&str) -> bool,
}

/// The file of each image. No two differ in upper and lower case only: Windows takes them for one.
pub(crate) fn image_files(list: &[Arc<Texture>], file: &dyn Fn(&str, &Texture) -> Option<String>) -> Vec<String> {
    let mut used = HashSet::default();
    list.iter()
        .map(|t| {
            let (stem, ext) = (file_name(&t.name), if t.mime == "image/jpeg" { "jpg" } else { "png" });
            let mut name = format!("{stem}.{ext}");
            let mut n = 1;
            loop {
                if let Some(found) = Some(&name).filter(|n| !used.contains(&n.to_lowercase())).and_then(|n| file(n, t)) {
                    used.insert(name.to_lowercase());
                    return found;
                }
                n += 1;
                name = format!("{stem}_{n}.{ext}");
            }
        })
        .collect()
}

/// A file name as part of a URI.
pub(crate) fn uri(name: &str) -> String {
    name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The files a script has read. Copies of a scene share the list.
#[derive(Debug, Clone, Default)]
pub struct FilesRead(Arc<Mutex<BTreeSet<PathBuf>>>);

impl FilesRead {
    pub(crate) fn note(&self, file: &Path) {
        if let Ok(p) = std::fs::canonicalize(file) {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).insert(p);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn holds(&self, file: &Path) -> bool {
        std::fs::canonicalize(file).is_ok_and(|p| self.0.lock().unwrap_or_else(PoisonError::into_inner).contains(&p))
    }
}

/// The files a `.gltf` names, in lower case.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default, PartialEq, Eq, PartialOrd, Ord)]
struct Named {
    all: BTreeSet<String>,
    /// Those that Marmor made with it, and not the author of the model.
    made: BTreeSet<String>,
}

#[cfg(not(target_arch = "wasm32"))]
fn named_in(gltf: &Path) -> Option<Named> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(gltf).ok()?).ok()?;
    let uris = |k: &str| -> Vec<String> {
        let list = v.get(k).and_then(|l| l.as_array()).into_iter().flatten().filter_map(|i| i.get("uri")?.as_str());
        list.filter(|u| !u.starts_with("data:")).map(|u| decoded(u).trim_start_matches("./").to_lowercase()).collect()
    };
    let asset = |k: &str| v.get("asset").and_then(|a| a.get(k));
    let images = asset("extras").and_then(|e| e.get(MADE)?.as_array()).into_iter().flatten().filter_map(|f| f.as_str()).map(str::to_lowercase);
    let ours = asset("generator").and_then(|g| g.as_str()).is_some_and(|g| g.starts_with("Marmor"));
    let made = images.chain(if ours { uris("buffers") } else { Vec::new() }).collect();
    Some(Named { all: uris("images").into_iter().chain(uris("buffers")).collect(), made })
}

/// The name of the file `p` as it is on disk: where upper and lower case make no difference, a file
/// keeps the name it was made with.
#[cfg(not(target_arch = "wasm32"))]
fn name_on_disk(p: &Path) -> String {
    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if std::fs::symlink_metadata(p).is_err() {
        return name;
    }
    let names: Vec<String> = std::fs::read_dir(folder_of(p)).into_iter().flatten().filter_map(|f| Some(f.ok()?.file_name().to_string_lossy().into_owned())).collect();
    let low = name.to_lowercase();
    names.iter().find(|&n| *n == name).or_else(|| names.iter().find(|n| n.to_lowercase() == low)).cloned().unwrap_or(name)
}

#[cfg(not(target_arch = "wasm32"))]
fn folder_of(p: &Path) -> &Path {
    p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// A URI without its `%20`.
#[cfg(not(target_arch = "wasm32"))]
fn decoded(uri: &str) -> String {
    let (b, mut out, mut i) = (uri.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        let hex = |k: usize| b.get(i + k).and_then(|c| char::from(*c).to_digit(16));
        match (b[i], hex(1), hex(2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Write `<name>.gltf`, `<name>.bin` and `Textures/<image name>.png`. No file with other contents is
/// written over unless an earlier export of this very `.gltf` made it: an image takes another name,
/// a buffer is an error. What the script has `read` is never written over. When one file cannot be
/// written, all are left as they were. Returns the bytes written.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn save(path: &Path, read: &FilesRead, make: impl FnOnce(&Apart<'_>) -> Result<Gltf, String>) -> Result<usize, String> {
    let fail = |p: &Path, e: std::io::Error| format!("cannot write '{}': {e}", p.display());
    let bin_name = name_on_disk(&path.with_extension("bin"));
    let bin = path.with_file_name(&bin_name);
    let folder = name_on_disk(&path.with_file_name(FOLDER));
    let dir = path.with_file_name(&folder);
    let before = named_in(path).unwrap_or_default().made;
    let others = std::cell::OnceCell::new();
    // Why `bytes` may not go to the file `p`, which a .gltf here calls `name`.
    let taken = |p: &Path, name: &str, bytes: &[u8]| -> Option<String> {
        if std::fs::symlink_metadata(p).is_err() || std::fs::read(p).is_ok_and(|old| old == bytes) {
            return None;
        }
        if read.holds(p) {
            return Some("this script reads it".into());
        }
        let name = name.to_lowercase();
        if !before.contains(&name) {
            return Some("no earlier export of this .gltf made it".into());
        }
        let other = others.get_or_init(|| neighbours(path)).iter().find(|o| o.1.all.contains(&name))?;
        Some(format!("{} uses it too", other.0))
    };
    let file = |name: &str, t: &Texture| taken(&dir.join(name), &format!("{folder}/{name}"), &t.bytes).is_none().then(|| name_on_disk(&dir.join(name)));
    // A picture that the script reads belongs to the author, even when it was made here once.
    let made = |file: &str| {
        let p = dir.join(file);
        std::fs::symlink_metadata(&p).is_err() || before.contains(&format!("{folder}/{file}").to_lowercase()) && !read.holds(&p)
    };
    let model = make(&Apart { bin: uri(&bin_name), folder: folder.clone(), file: &file, made: &made })?;
    if let Some(why) = taken(&bin, &bin_name, &model.bin) {
        return Err(format!("'{}' is there already and {why}: give the .gltf another name or a folder of its own", bin.display()));
    }
    let new_dir = !model.images.is_empty() && !dir.exists();
    if new_dir {
        std::fs::create_dir_all(&dir).map_err(|e| fail(&dir, e))?;
    }
    // The .gltf comes last: a program that watches the folder finds the rest in place.
    let images = model.images.iter().map(|(file, t)| (dir.join(file), t.bytes.as_slice()));
    let mut files: Vec<(PathBuf, &[u8])> = images.chain([(bin, model.bin.as_slice()), (path.to_path_buf(), model.json.as_bytes())]).collect();
    let size = files.iter().map(|f| f.1.len()).sum();
    files.retain(|(p, bytes)| p == path || !std::fs::read(p).is_ok_and(|old| old == *bytes));
    replace_all(&files).inspect_err(|_| {
        if new_dir {
            let _ = std::fs::remove_dir(&dir);
        }
    })?;
    Ok(size)
}

/// Write all of these files or none: the new ones are laid beside their places first, under names
/// that end in `.tmp`, and the old ones come back when one cannot take its place.
#[cfg(not(target_arch = "wasm32"))]
fn replace_all(files: &[(PathBuf, &[u8])]) -> Result<(), String> {
    static RUNS: AtomicU32 = AtomicU32::new(0);
    let run = format!("{}-{}", std::process::id(), RUNS.fetch_add(1, Ordering::Relaxed));
    let fail = |p: &Path, e: std::io::Error| format!("cannot write '{}': {e}", p.display());
    let beside = |p: &Path, kind: &str| {
        let mut name = p.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{run}.{kind}.tmp"));
        p.with_file_name(name)
    };
    // Where a file is a link, what it leads to is replaced.
    let jobs: Vec<(PathBuf, PathBuf, PathBuf, &[u8])> = files
        .iter()
        .map(|&(ref p, bytes)| {
            let p = std::fs::canonicalize(p).ok().filter(|_| p.is_symlink()).unwrap_or_else(|| p.clone());
            (beside(&p, "new"), beside(&p, "old"), p, bytes)
        })
        .collect();
    // A file that another program is reading cannot be renamed over, but often written.
    let put = |from: &Path, to: &Path| std::fs::rename(from, to).or_else(|_| std::fs::copy(from, to).map(drop));
    let same = |a: &Path, b: &Path| std::fs::read(a).is_ok_and(|a| std::fs::read(b).is_ok_and(|b| a == b));
    let mut placed = 0;
    let mut work = || -> Result<(), String> {
        for (new, old, p, bytes) in &jobs {
            std::fs::write(new, bytes).map_err(|e| fail(p, e))?;
            match std::fs::symlink_metadata(p) {
                Ok(m) if m.permissions().readonly() => return Err(format!("cannot write '{}': it is read-only", p.display())),
                Ok(_) => std::fs::copy(p, old).map(drop).map_err(|e| fail(p, e))?,
                Err(_) => {}
            }
        }
        for (new, _, p, _) in &jobs {
            placed += 1;
            put(new, p).map_err(|e| fail(p, e))?;
        }
        Ok(())
    };
    let mut done = work();
    let mut lost = Vec::new();
    if done.is_err() {
        for (_, old, p, _) in &jobs[..placed] {
            if !old.exists() {
                let _ = std::fs::remove_file(p);
            } else if !same(old, p) && put(old, p).is_err() {
                lost.push(old.clone());
            }
        }
    }
    for (new, old, ..) in &jobs {
        let _ = std::fs::remove_file(new);
        if !lost.contains(old) {
            let _ = std::fs::remove_file(old);
        }
    }
    if let (Err(e), false) = (&mut done, lost.is_empty()) {
        let names: Vec<String> = lost.iter().map(|p| p.display().to_string()).collect();
        e.push_str(&format!("; the old contents are in {}", names.join(", ")));
    }
    done
}

/// The other `.gltf` files beside `path`, by name, and the files they name.
#[cfg(not(target_arch = "wasm32"))]
fn neighbours(path: &Path) -> Vec<(String, Named)> {
    let own = std::fs::canonicalize(path).ok();
    let Ok(files) = std::fs::read_dir(folder_of(path)) else { return Vec::new() };
    let mut found: Vec<(String, Named)> = files
        .filter_map(|f| Some(f.ok()?.path()))
        .filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("gltf")))
        .filter(|f| own.is_none() || std::fs::canonicalize(f).ok() != own)
        .filter_map(|f| Some((f.file_name()?.to_string_lossy().into_owned(), named_in(&f)?)))
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_files_are_written_or_none() {
        let dir = std::env::temp_dir().join(format!("marmor_replace_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("taken")).expect("a folder");
        let at = |n: &str| dir.join(n);
        std::fs::write(at("old"), "one").expect("a file");
        let all = |files: &[(&str, &str)]| replace_all(&files.iter().map(|(n, b)| (at(n), b.as_bytes())).collect::<Vec<_>>());
        let here = || {
            let mut n: Vec<String> = std::fs::read_dir(&dir).expect("the folder").map(|f| f.expect("a file").file_name().to_string_lossy().into_owned()).collect();
            n.sort();
            n
        };
        // The last one cannot be written: a folder has its name.
        let e = all(&[("old", "two"), ("new", "two"), ("taken", "two")]).expect_err("a folder");
        assert!(e.contains("taken"), "{e}");
        assert_eq!((here(), std::fs::read_to_string(at("old")).expect("the old file")), (vec!["old".to_string(), "taken".into()], "one".into()));
        all(&[("old", "two"), ("new", "three")]).expect("both files");
        assert_eq!(here(), ["new", "old", "taken"]);
        assert_eq!((std::fs::read_to_string(at("old")).expect("old"), std::fs::read_to_string(at("new")).expect("new")), ("two".into(), "three".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_names_are_safe_and_unique_on_windows() {
        let named = |n: &str, k: u8| Arc::new(Texture::from_grey(n, 1, 1, &[k]));
        let list = [named("hull_AO", 0), named("Hull_ao", 1), named("a/b:c", 2), named("con", 3), named("Lpt1.old", 4), named(" .. ", 5), named("hull_ao_2", 6), named("comet", 7)];
        assert_eq!(image_files(&list, &|n, _| Some(n.into())), ["hull_AO.png", "Hull_ao_2.png", "a_b_c.png", "_con.png", "_Lpt1.old.png", "image.png", "hull_ao_2_2.png", "comet.png"]);
        // Cut between two letters, never within one.
        let long = |end: &str| named(&format!("{}{end}", "\u{e4}b".repeat(90)), 0);
        let cut = "\u{e4}b".repeat(33);
        assert_eq!(image_files(&[long("x"), long("y")], &|n, _| Some(n.into())), [format!("{cut}.png"), format!("{cut}_2.png")]);
        assert_eq!(uri("Lack #2 \u{e4}.png"), "Lack%20%232%20%C3%A4.png");
    }
}
