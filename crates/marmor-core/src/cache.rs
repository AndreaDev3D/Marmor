//! Results of slow steps, kept on disk: a script that runs again for another view, another file or
//! a change elsewhere does not bake the same textures twice.
//!
//! A result is filed under a hash of everything the step reads and of the program itself, so a
//! change to any of it makes a new entry, and nothing is ever out of date. The library keeps
//! nothing by itself; a program asks for it with [`open`]. A file that cannot be read or written,
//! or that is damaged, only costs the time to work the result out again.

use crate::hash::Mix;
use std::fmt::Write as _;
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

/// Room for results on disk; the ones unused for longest go first.
const MOST: u64 = 2 << 30;
const MAGIC: &[u8; 8] = b"marmor01";
const EXT: &str = "kept";

static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Keep results in `dir` from now on; `None` stops it.
pub fn open(dir: Option<PathBuf>) {
    *DIR.lock().unwrap_or_else(|e| e.into_inner()) = dir;
}

/// The folder in use.
pub fn folder() -> Option<PathBuf> {
    DIR.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Where a program keeps its results: the folder in `MARMOR_CACHE`, or the user's cache folder.
/// `None` with `MARMOR_CACHE=off`, or without such a folder.
pub fn usual_folder() -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = var("MARMOR_CACHE") {
        let off = d.to_str().is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "off" | "0" | "no" | "false"));
        return (!off).then_some(d);
    }
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Caches"))
    } else {
        var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")))
    };
    base.filter(|b| b.is_absolute()).map(|b| b.join("marmor"))
}

/// Everything a step reads, as one number.
pub struct Key([Mix; 2]);

impl Key {
    pub fn word(&mut self, x: u64) {
        self.0.iter_mut().for_each(|h| h.write_u64(x));
    }
    /// All of a value: its `Debug` text names every field, and shows numbers to their last digit.
    pub fn all(&mut self, v: &impl std::fmt::Debug) {
        // Writing into a hash cannot fail.
        let _ = write!(self, "{v:?}");
    }
}

impl std::fmt::Write for Key {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.iter_mut().for_each(|h| h.write(s.as_bytes()));
        Ok(())
    }
}

/// The program that computes: another build may compute differently.
fn program() -> u64 {
    static ID: OnceLock<u64> = OnceLock::new();
    *ID.get_or_init(|| {
        let mut h = Mix::default();
        h.write(env!("CARGO_PKG_VERSION").as_bytes());
        if let Ok(m) = std::env::current_exe().and_then(|p| p.metadata()) {
            h.write_u64(m.len());
            let age = m.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
            h.write_u128(age.map_or(0, |d| d.as_nanos()));
        }
        h.finish()
    })
}

/// The key of a step, or `None` when nothing is kept.
pub fn key(step: &str, read: impl FnOnce(&mut Key)) -> Option<u128> {
    folder()?;
    let mut k = Key([Mix::default(), Mix::default()]);
    k.0[1].write_u64(0x6d61_726d_6f72_2121);
    k.word(program());
    k.all(&step);
    read(&mut k);
    Some(u128::from(k.0[0].finish()) << 64 | u128::from(k.0[1].finish()))
}

fn sum(bytes: &[u8]) -> u64 {
    let mut h = Mix::default();
    h.write(bytes);
    h.finish()
}

fn file(dir: &Path, step: &str, key: u128) -> PathBuf {
    dir.join(format!("{step}-{key:032x}.{EXT}"))
}

/// What was kept under this key.
pub fn load(step: &str, key: u128) -> Option<Vec<u8>> {
    let path = file(&folder()?, step, key);
    let mut bytes = std::fs::read(&path).ok()?;
    let whole = bytes.len() >= 16 && bytes.starts_with(MAGIC) && bytes[8..16] == sum(&bytes[16..]).to_le_bytes();
    if !whole {
        return None;
    }
    // Used now, so it stays.
    if let Ok(f) = std::fs::File::options().append(true).open(&path) {
        let _ = f.set_modified(SystemTime::now());
    }
    bytes.drain(..16);
    Some(bytes)
}

/// Keep `bytes`. Another program may do the same at the same moment, so the file is written under
/// a name of its own first and then moved into place.
pub fn save(step: &str, key: u128, bytes: &[u8]) {
    let Some(dir) = folder() else { return };
    let _ = keep(&dir, &file(&dir, step, key), bytes);
}

fn keep(dir: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    let draft = path.with_extension(format!("{}.part", std::process::id()));
    let written = std::fs::File::create(&draft).and_then(|mut f| {
        f.write_all(MAGIC)?;
        f.write_all(&sum(bytes).to_le_bytes())?;
        f.write_all(bytes)
    });
    if let Err(e) = written.and_then(|()| std::fs::rename(&draft, path)) {
        let _ = std::fs::remove_file(&draft);
        return Err(e);
    }
    tidy(dir, MOST);
    Ok(())
}

/// The kept results in `dir`: file, size, last use. Nothing else in the folder is ever touched.
fn entries(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let Ok(all) = std::fs::read_dir(dir) else { return Vec::new() };
    all.flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == EXT))
        .filter_map(|e| e.metadata().ok().filter(|m| m.is_file()).map(|m| (e.path(), m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH))))
        .collect()
}

fn tidy(dir: &Path, most: u64) {
    let mut all = entries(dir);
    let mut size: u64 = all.iter().map(|e| e.1).sum();
    all.sort_by_key(|e| e.2);
    for (path, len, _) in all {
        if size <= most {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            size -= len;
        }
    }
}

/// How many results `dir` holds, and their size in bytes.
pub fn size(dir: &Path) -> (usize, u64) {
    let all = entries(dir);
    (all.len(), all.iter().map(|e| e.1).sum())
}

/// Delete the results in `dir`; how many and how many bytes.
pub fn clear(dir: &Path) -> (usize, u64) {
    entries(dir).into_iter().filter(|e| std::fs::remove_file(&e.0).is_ok()).fold((0, 0), |(n, b), e| (n + 1, b + e.1))
}

/// Writes values one after the other.
#[derive(Default)]
pub struct Pack(pub Vec<u8>);

impl Pack {
    pub fn num(&mut self, x: u64) {
        self.0.extend(x.to_le_bytes());
    }
    pub fn float(&mut self, x: f64) {
        self.num(x.to_bits());
    }
    pub fn singles(&mut self, v: &[f32]) {
        v.iter().for_each(|x| self.0.extend(x.to_le_bytes()));
    }
    pub fn bytes(&mut self, b: &[u8]) {
        self.num(b.len() as u64);
        self.0.extend(b);
    }
}

/// Reads them back in the same order; `None` once something is missing.
pub struct Unpack<'a>(pub &'a [u8]);

impl<'a> Unpack<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = (self.0.get(..n)?, self.0.get(n..)?);
        self.0 = b;
        Some(a)
    }
    pub fn num(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    pub fn count(&mut self) -> Option<usize> {
        usize::try_from(self.num()?).ok()
    }
    pub fn float(&mut self) -> Option<f64> {
        self.num().map(f64::from_bits)
    }
    pub fn single(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    pub fn singles<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for x in &mut out {
            *x = self.single()?;
        }
        Some(out)
    }
    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.count()?;
        self.take(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_finds_and_forgets() {
        let dir = std::env::temp_dir().join(format!("marmor-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = |k: u128| file(&dir, "step", k);
        for k in 0..4u128 {
            keep(&dir, &path(k), &[k as u8; 1000]).expect("written");
            let f = std::fs::File::options().append(true).open(path(k)).expect("there");
            f.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000 + k as u64)).expect("dated");
        }
        std::fs::write(dir.join("mine.txt"), "stays").expect("written");
        assert_eq!(size(&dir), (4, 4 * 1016));
        tidy(&dir, 2 * 1016);
        assert!(!path(0).exists() && !path(1).exists() && path(2).exists() && path(3).exists(), "the oldest go first");
        assert_eq!(clear(&dir), (2, 2 * 1016));
        assert!(dir.join("mine.txt").exists(), "other files are left alone");
        std::fs::remove_dir_all(&dir).expect("tidied up");
    }

    #[test]
    fn reads_back_what_it_wrote() {
        let mut p = Pack::default();
        p.num(7);
        p.float(-0.1);
        p.singles(&[1.5, f32::MIN_POSITIVE]);
        p.bytes(b"abc");
        let mut u = Unpack(&p.0);
        assert_eq!((u.num(), u.float(), u.singles::<2>(), u.bytes()), (Some(7), Some(-0.1), Some([1.5, f32::MIN_POSITIVE]), Some(&b"abc"[..])));
        assert_eq!((u.num(), Unpack(&[9, 0, 0, 0, 0, 0, 0, 0, 1]).bytes()), (None, None), "too short");
    }
}
