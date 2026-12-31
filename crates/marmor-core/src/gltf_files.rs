//! glTF as one `.glb`, or as a `.gltf` with its buffer and its images in files beside it. An engine
//! that imports pictures itself can then compress them and limit their size.

use crate::hash::HashSet;
use crate::texture::Texture;
use serde_json::Value;
use std::collections::BTreeSet;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{Read, Write};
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

/// The path in a URI of a `.gltf`, below the folder of the file.
fn beside(uri: &str) -> Result<PathBuf, String> {
    let wrong = || format!("the .gltf names a file outside its own folder, or none that can be read: '{}'", uri.chars().take(80).collect::<String>());
    let (b, mut out, mut i) = (uri.as_bytes(), Vec::with_capacity(uri.len()), 0);
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit)).and_then(|h| std::str::from_utf8(h).ok());
            out.push(hex.and_then(|h| u8::from_str_radix(h, 16).ok()).ok_or_else(wrong)?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    let path = String::from_utf8(out).map_err(|_| wrong())?;
    if path.is_empty() || path.contains([':', '\\', '\0']) || path.starts_with('/') || path.split('/').any(|p| p == "..") {
        return Err(wrong());
    }
    Ok(PathBuf::from(path))
}

/// A `.gltf` with the files beside it as one `.glb`, and the files that were read.
pub(crate) fn as_glb(file: &Path) -> Result<(Vec<u8>, Vec<PathBuf>), String> {
    let folder = file.parent().unwrap_or(Path::new(""));
    let most = crate::import::MAX_GLB_BYTES;
    let mut files = vec![file.to_path_buf()];
    let mut read = |path: PathBuf, so_far: usize| -> Result<Vec<u8>, String> {
        let len = std::fs::metadata(&path).map_err(|e| format!("cannot read '{}' of the .gltf: {e}", path.display()))?.len();
        if len > most.saturating_sub(so_far) as u64 {
            return Err(format!("the .gltf and its files exceed the max size ({most} bytes)"));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("cannot read '{}' of the .gltf: {e}", path.display()))?;
        files.push(path);
        Ok(bytes)
    };
    // A link in the folder may not lead out of it.
    let inside = |uri: &str| -> Result<PathBuf, String> {
        let path = folder.join(beside(uri)?);
        let home = std::fs::canonicalize(if folder.as_os_str().is_empty() { Path::new(".") } else { folder });
        match (std::fs::canonicalize(&path), home) {
            (Ok(p), Ok(home)) if !p.starts_with(&home) => Err(format!("the .gltf names a file outside its own folder: '{uri}'")),
            _ => Ok(path),
        }
    };
    let json = read(file.to_path_buf(), 0)?;
    let mut g: Value = serde_json::from_slice(&json).map_err(|e| format!("glTF JSON parse: {e}"))?;
    let mut bin: Vec<u8> = Vec::new();
    let mut starts = Vec::new();
    for b in g.get("buffers").and_then(Value::as_array).into_iter().flatten() {
        let uri = b.get("uri").and_then(Value::as_str).ok_or("a buffer of the .gltf names no file")?;
        starts.push(bin.len());
        bin.extend(read(inside(uri)?, bin.len())?);
        bin.resize(bin.len().next_multiple_of(4), 0);
    }
    for v in g.get_mut("bufferViews").and_then(Value::as_array_mut).into_iter().flatten() {
        let from = v.get("buffer").and_then(Value::as_u64).and_then(|i| starts.get(i as usize)).ok_or("a view of the .gltf names no buffer")?;
        let at = v.get("byteOffset").and_then(Value::as_u64).unwrap_or(0).saturating_add(*from as u64);
        v["buffer"] = 0.into();
        v["byteOffset"] = at.into();
    }
    let mut views = Vec::new();
    let first = g.get("bufferViews").and_then(Value::as_array).map_or(0, Vec::len);
    for image in g.get_mut("images").and_then(Value::as_array_mut).into_iter().flatten() {
        let Some(uri) = image.get("uri").and_then(Value::as_str).map(str::to_string) else { continue };
        let bytes = read(inside(&uri)?, bin.len())?;
        let jpeg = bytes.starts_with(&[0xFF, 0xD8]);
        if let Some(o) = image.as_object_mut() {
            o.remove("uri");
            o.insert("bufferView".into(), (first + views.len()).into());
            o.insert("mimeType".into(), if jpeg { "image/jpeg" } else { "image/png" }.into());
        }
        views.push(serde_json::json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() }));
        bin.extend(bytes);
        bin.resize(bin.len().next_multiple_of(4), 0);
    }
    if !views.is_empty() {
        match g.get_mut("bufferViews").and_then(Value::as_array_mut) {
            Some(l) => l.extend(views),
            None => g["bufferViews"] = views.into(),
        }
    }
    g["buffers"] = serde_json::json!([{ "byteLength": bin.len() }]);
    Ok((Gltf { json: g.to_string(), bin, images: Vec::new() }.glb(), files))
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

/// An error when the file cannot be read; one that is no glTF names nothing.
#[cfg(not(target_arch = "wasm32"))]
fn named_in(gltf: &Path) -> std::io::Result<Named> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(gltf)?).unwrap_or_default();
    let uris = |k: &str| -> Vec<String> {
        let list = v.get(k).and_then(|l| l.as_array()).into_iter().flatten().filter_map(|i| i.get("uri")?.as_str());
        list.filter(|u| !u.starts_with("data:")).map(|u| decoded(u).trim_start_matches("./").to_lowercase()).collect()
    };
    let asset = |k: &str| v.get("asset").and_then(|a| a.get(k));
    let images = asset("extras").and_then(|e| e.get(MADE)?.as_array()).into_iter().flatten().filter_map(|f| f.as_str()).map(str::to_lowercase);
    let ours = asset("generator").and_then(|g| g.as_str()).is_some_and(|g| g.starts_with("Marmor"));
    let made = images.chain(if ours { uris("buffers") } else { Vec::new() }).collect();
    Ok(Named { all: uris("images").into_iter().chain(uris("buffers")).collect(), made })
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
    let before = match named_in(path) {
        Ok(named) => named.made,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => return Err(fail(path, e)),
    };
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
    replace_all(path, &files).inspect_err(|_| {
        if new_dir {
            let _ = std::fs::remove_dir(&dir);
        }
    })?;
    Ok(size)
}

/// Write all of these files of the model `gltf` or none: the new ones are laid beside their places
/// first, under names that end in `.tmp`, and the old ones come back when one cannot take its place.
/// What an export that was killed left behind goes with the next one that succeeds.
#[cfg(not(target_arch = "wasm32"))]
fn replace_all(gltf: &Path, files: &[(PathBuf, &[u8])]) -> Result<(), String> {
    static RUNS: AtomicU32 = AtomicU32::new(0);
    let (run, list, held) = loop {
        let run = format!("{}-{}", std::process::id(), RUNS.fetch_add(1, Ordering::Relaxed));
        let list = gltf.with_file_name(format!("{}.{run}{LIST}", name_on_disk(gltf)));
        match hold(&list, true) {
            // Of an earlier program with the same number.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            held => break (run, list, held.ok()),
        }
    };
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
    if let Some(mut f) = held.as_ref() {
        let names: Vec<_> = jobs.iter().flat_map(|j| [&j.0, &j.1]).map(|p| p.strip_prefix(folder_of(gltf)).unwrap_or(p).to_string_lossy()).collect();
        let _ = f.write_all(serde_json::json!(names).to_string().as_bytes());
    }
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
    if held.is_some() {
        drop(held);
        let _ = std::fs::remove_file(&list);
    }
    if done.is_ok() {
        clear_leftovers(gltf);
    }
    if let (Err(e), false) = (&mut done, lost.is_empty()) {
        let names: Vec<String> = lost.iter().map(|p| p.display().to_string()).collect();
        e.push_str(&format!("; the old contents are in {}", names.join(", ")));
    }
    done
}

/// The end of the name of the file that lists the temporary files of one export, `k.gltf.<run>` and
/// this. The export holds it until it is over; the system lets go of it when the program is killed.
#[cfg(not(target_arch = "wasm32"))]
const LIST: &str = ".list.tmp";

/// Open a file so that no other export can hold it at the same time.
#[cfg(not(target_arch = "wasm32"))]
fn hold(p: &Path, new: bool) -> std::io::Result<std::fs::File> {
    let mut how = std::fs::OpenOptions::new();
    how.read(true).write(true).create_new(new);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut how, 0);
    let file = how.open(p)?;
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn flock(fd: i32, operation: i32) -> i32;
        }
        const EXCLUSIVE_AT_ONCE: i32 = 2 | 4;
        // SAFETY: the C library's `flock` takes a file descriptor, which `file` keeps open, and a number.
        if unsafe { flock(std::os::fd::AsRawFd::as_raw_fd(&file), EXCLUSIVE_AT_ONCE) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(file)
}

/// Remove the temporary files that killed exports of this `.gltf` left: those on their lists. A list
/// that is still held belongs to an export at work.
#[cfg(not(target_arch = "wasm32"))]
fn clear_leftovers(gltf: &Path) {
    let start = format!("{}.", name_on_disk(gltf));
    for file in std::fs::read_dir(folder_of(gltf)).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let Some(run) = name.strip_prefix(&start).and_then(|n| n.strip_suffix(LIST)) else { continue };
        let Ok(mut held) = hold(&file.path(), false) else { continue };
        let mut text = String::new();
        if held.read_to_string(&mut text).is_err() {
            continue;
        }
        // A list that is cut off is older than the files on it.
        let names: Vec<String> = serde_json::from_str(&text).unwrap_or_default();
        let ours = [format!(".{run}.new.tmp"), format!(".{run}.old.tmp")];
        let gone = names.iter().filter(|n| ours.iter().any(|end| n.ends_with(end))).map(|n| gltf.with_file_name(n)).fold(true, |all, p| {
            let gone = std::fs::remove_file(&p).is_ok() || std::fs::symlink_metadata(&p).is_err();
            all && gone
        });
        drop(held);
        if gone {
            let _ = std::fs::remove_file(file.path());
        }
    }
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
        .filter_map(|f| Some((f.file_name()?.to_string_lossy().into_owned(), named_in(&f).ok()?)))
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
        let all = |files: &[(&str, &str)]| replace_all(&at("k.gltf"), &files.iter().map(|(n, b)| (at(n), b.as_bytes())).collect::<Vec<_>>());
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
    fn what_a_killed_export_left_goes_with_the_next_one() {
        let dir = std::env::temp_dir().join(format!("marmor_leftovers_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(FOLDER)).expect("a folder");
        let at = |n: &str| dir.join(n);
        // Three exports: one of this model and one of another are dead, the second is at work.
        let left = |gltf: &str, run: &str| {
            let files = [format!("Textures/a.png.{run}.new.tmp"), format!("{gltf}.{run}.old.tmp"), "Textures/mine.tmp".into(), "Textures/a.png".into()];
            files.iter().for_each(|f| std::fs::write(at(f), run).expect("a file"));
            let list = format!("{gltf}.{run}{LIST}");
            std::fs::write(at(&list), serde_json::json!(files).to_string()).expect("a list");
            [&files[..2], &[list]].concat()
        };
        let (dead, busy, other) = (left("k.gltf", "1-0"), left("k.gltf", "1-1"), left("m.gltf", "1-2"));
        let held = hold(&at(&busy[2]), false).expect("nobody holds it");
        assert!(hold(&at(&busy[2]), false).is_err(), "two hold one list");
        let export = || replace_all(&at("k.gltf"), &[(at("k.gltf"), b"{}".as_slice())]).expect("an export");
        let here = |files: &[String]| files.iter().map(|f| at(f).exists()).collect::<Vec<_>>();
        export();
        assert_eq!([here(&dead), here(&busy), here(&other)], [[false; 3], [true; 3], [true; 3]]);
        assert!(at("Textures/mine.tmp").exists() && at("Textures/a.png").exists(), "only temporary files of that export go");
        drop(held);
        export();
        assert_eq!([here(&busy), here(&other)], [[false; 3], [true; 3]]);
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
