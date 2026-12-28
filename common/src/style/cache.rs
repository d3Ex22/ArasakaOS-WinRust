//! Settings of %ProgramData%\WinRust kept in memory: each file is read once, then again only after `reload()`.
use super::{data_dir, data_file, read_file, save, storage::read};
use std::{
    io,
    path::Path,
    sync::atomic::{AtomicU8, AtomicU32, Ordering::Relaxed},
};

static GEN: AtomicU32 = AtomicU32::new(1);

/// Bumped by `reload()`: caches made in another generation are stale.
pub(crate) fn generation() -> u32 {
    GEN.load(Relaxed)
}

/// Every cached setting reads its file again when next asked.
pub(super) fn forget() {
    GEN.fetch_add(1, Relaxed);
}

/// A small setting: a number, a flag or an index.
pub(super) struct Cached {
    val: AtomicU8,
    read_in: AtomicU32,
}

impl Cached {
    pub(super) const fn new() -> Cached {
        Cached { val: AtomicU8::new(0), read_in: AtomicU32::new(0) }
    }
    pub(super) fn get(&self, read: impl FnOnce() -> u8) -> u8 {
        let g = generation();
        if self.read_in.load(Relaxed) != g {
            self.val.store(read(), Relaxed);
            self.read_in.store(g, Relaxed);
        }
        self.val.load(Relaxed)
    }
    pub(super) fn set(&self, v: u8) {
        self.val.store(v, Relaxed);
        self.read_in.store(generation(), Relaxed);
    }
    pub(super) fn flag(&self, name: &str, default: impl FnOnce() -> bool) -> bool {
        self.get(|| read_file(name).map_or_else(default, |s| s.trim() == "1") as u8) == 1
    }
    pub(super) fn set_flag(&self, name: &str, on: bool) -> io::Result<()> {
        self.set(on as u8);
        save(name, if on { "1" } else { "0" })
    }
    /// Back to the default: the file goes, the next `get` asks the default again.
    pub(super) fn clear(&self, name: &str) {
        self.read_in.store(0, Relaxed);
        if let Some(f) = data_file(name) {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// A setting parsed from its file. `get_in` reads it from `dir` (tests).
pub(super) struct Parsed<T> {
    file: &'static str,
    val: std::sync::Mutex<(u32, T)>,
}

impl<T: Clone> Parsed<T> {
    pub(super) const fn new(file: &'static str, init: T) -> Parsed<T> {
        Parsed { file, val: std::sync::Mutex::new((0, init)) }
    }
    pub(super) fn get_in(&self, dir: Option<&Path>, parse: impl FnOnce(Option<&str>) -> T) -> T {
        let mut v = self.val.lock().unwrap_or_else(|e| e.into_inner());
        if v.0 != generation() {
            *v = (generation(), parse(read(dir.map(|d| d.join(self.file))).as_deref()));
        }
        v.1.clone()
    }
    pub(super) fn get(&self, parse: impl FnOnce(Option<&str>) -> T) -> T {
        self.get_in(data_dir().as_deref(), parse)
    }
    pub(super) fn store(&self, val: T) {
        *self.val.lock().unwrap_or_else(|e| e.into_inner()) = (generation(), val);
    }
    #[cfg(test)]
    pub(super) fn invalidate(&self) {
        self.val.lock().unwrap_or_else(|e| e.into_inner()).0 = 0;
    }
}
