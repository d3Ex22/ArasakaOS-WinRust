//! Virtual files dropped from another program (an Outlook attachment, a browser download, a file inside an archive),
//! written by a job.
use super::*;
use super::walk::{JobError, JobProduct, free_name_beside, spawn};
use crate::exact as fs;
use std::{collections::{HashMap, HashSet}, io::{Read, Write}, path::{Path, PathBuf}, sync::atomic::Ordering::Relaxed};
use winrust_common::t;

/// One thing a virtual-file drop brings (an Outlook attachment, a browser download, a file inside an archive): its name
/// as the source gave it, a relative path, and for a file its size and time when the source tells them.
#[derive(Debug)]
pub struct Incoming {
    pub name: String,
    pub dir: bool,
    pub size: Option<u64>,
    pub time: Option<std::time::SystemTime>,
}

/// Reads the data of incoming item `i`.
pub type Open<'a> = &'a mut dyn FnMut(usize) -> std::io::Result<Box<dyn Read>>;

/// A name from another program as a path under the target folder. None for one that could land elsewhere or mean
/// something else to Windows: a root or drive, `..`, a stream (`:`), a device (CON, NUL, COM1...), a forbidden character.
pub(super) fn safe_rel(name: &str) -> Option<PathBuf> {
    if name.starts_with(['\\', '/']) {
        return None;
    }
    let mut p = PathBuf::new();
    for c in name.split(['\\', '/']).filter(|c| !c.is_empty()) {
        if !safe_part(c) {
            return None;
        }
        p.push(c);
    }
    (!p.as_os_str().is_empty()).then_some(p)
}

/// One part of a path from elsewhere (another program, an archive) that is an ordinary name: not `.` or `..`, no stream,
/// device or forbidden character.
fn safe_part(c: &str) -> bool {
    const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    if c.trim_matches(['.', ' ']).is_empty() || c.chars().any(|ch| ch < ' ' || "<>:\"|?*\\/".contains(ch)) {
        return false;
    }
    // Windows ignores an extension and trailing spaces here: "nul.txt" and "COM1 " are devices too
    let stem = c.split('.').next().unwrap_or(c).trim_end().to_ascii_uppercase();
    let numbered = ["COM", "LPT"].iter().any(|d| stem.strip_prefix(d).is_some_and(|n| n.chars().count() == 1 && n.chars().all(|ch| ch.is_ascii_digit() || "\u{B9}\u{B2}\u{B3}".contains(ch))));
    !numbered && !DEVICES.contains(&stem.as_str())
}

/// Where each incoming item lands under `to`; None = a refused name. A top-level name that exists there gets " (2)",
/// and what is under it follows.
pub(super) fn incoming_paths(to: &Path, items: &[Incoming]) -> Vec<Option<PathBuf>> {
    let (mut tops, mut taken) = (HashMap::<String, String>::new(), HashSet::new());
    items.iter().map(|it| {
        let rel = safe_rel(&it.name)?;
        let mut parts = rel.components();
        let first = parts.next()?.as_os_str().to_string_lossy().into_owned();
        let top = tops.entry(first.to_lowercase()).or_insert_with(|| {
            let is_dir = it.dir || parts.clone().next().is_some();
            free_name_beside(to, &first, is_dir, &mut taken).file_name().unwrap().to_string_lossy().into_owned()
        });
        let mut path = to.join(&*top);
        path.extend(parts);
        Some(path)
    }).collect()
}

/// Writes the items of a virtual-file drop into `to`, as a job with progress. `source` runs on the worker: it gets
/// ready to read the data (COM, for the shell), calls the writer with its reader, and gives back the writer's result.
pub fn receive<F>(h: isize, to: PathBuf, items: Vec<Incoming>, source: F) -> bool
where
    F: FnOnce(&mut dyn FnMut(Open) -> Result<(), String>) -> Result<(), String> + Send + 'static,
{
    let what = t!("Копирование", "Copying", fr: "Copie", ja: "コピー中", pt: "Copiando", zh: "正在复制").to_string();
    spawn(h, what, move |p| match source(&mut |open| receive_now(&to, &items, open, p)) {
        Err(message) if !p.cancelled() => Err(JobError { message, invalidate_undo: true }),
        _ => Ok(JobProduct::Invalidate),
    })
}

pub(super) fn receive_now(to: &Path, items: &[Incoming], open: Open, p: &Progress) -> Result<(), String> {
    let paths = incoming_paths(to, items);
    p.total_files.store(items.iter().filter(|it| !it.dir).count() as u64, Relaxed);
    p.total_bytes.store(items.iter().filter_map(|it| it.size).sum(), Relaxed);
    let mut refused = vec![];
    let mut buf = vec![0u8; 1 << 16];
    for (i, (it, path)) in items.iter().zip(&paths).enumerate() {
        let Some(path) = path else {
            refused.push(it.name.as_str());
            continue;
        };
        let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        if it.dir {
            fs::create_dir_all(path).map_err(|e| err(&e))?;
            continue;
        }
        if let Some(d) = path.parent() {
            fs::create_dir_all(d).map_err(|e| err(&e))?;
        }
        let mut r = open(i).map_err(|e| err(&e))?.take(it.size.unwrap_or(u64::MAX)); // a memory block may be longer than the file
        let mut f = fs::File::create_new(path).map_err(|e| err(&e))?;
        let copied = loop {
            if !p.wait() {
                break Err(t!("Отменено", "Cancelled", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消").to_string());
            }
            match r.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    if let Err(e) = f.write_all(&buf[..n]) {
                        break Err(err(&e));
                    }
                    p.bytes.fetch_add(n as u64, Relaxed);
                }
                Err(e) => break Err(err(&e)),
            }
        };
        if let Err(e) = copied {
            drop(f);
            let _ = fs::remove_file(path); // half a file is worse than none
            return Err(e);
        }
        if let Some(t) = it.time {
            let _ = f.set_modified(t);
        }
        p.files.fetch_add(1, Relaxed);
    }
    if !refused.is_empty() {
        return Err(format!("{} item(s) were not saved, their names are not allowed here:\n{}", refused.len(), refused.join("\n")));
    }
    Ok(())
}
