use super::*;
use super::copy::not_carried;
use super::volume::{seek_penalty};
use super::walk::{Entry, JobError, JobProduct, free_name, spawn, walk};
use crate::exact as fs;
use std::{path::{Path, PathBuf}, sync::{atomic::{AtomicU64, Ordering::Relaxed}}};
use winrust_common::{t, tf};

// ---------- ZIP / 7z / TAR / RAR ----------

/// Files at most this big are compressed on worker threads in memory; bigger ones are streamed by the writer itself.
const PAR_MAX: u64 = 64 << 20;

pub fn zip(h: isize, from: Vec<PathBuf>, dest: PathBuf) -> bool {
    let what = tf!("Упаковка {}", "Packing {}", ar: "جارٍ حزم {}", ja: "{} を圧縮中", pt: "Compactando {}", zh: "正在压缩 {}", es: "Comprimiendo {}", de: "{} wird gepackt", fr: "Création de l’archive {}", tr: "{} paketleniyor", tw: "正在壓縮 {}", uk: "Пакування {}", dest.file_name().unwrap_or_default().to_string_lossy());
    spawn(h, what, move |p| {
        let r = zip_now(&from, &dest, p);
        if p.cancelled() { return Ok(JobProduct::None); }
        not_carried("Packed", &r?).map(|()| JobProduct::Invalidate).map_err(|message| JobError { message, invalidate_undo: true })
    })
}

/// Archive name of an entry: forward slashes, as ZIP wants.
pub(super) fn zip_name(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// Packs `from` into `dest`; gives the folder links and junctions it left out.
pub(super) fn zip_now(from: &[PathBuf], dest: &Path, p: &Progress) -> Result<Vec<PathBuf>, String> {
    let (mut entries, mut links) = (vec![], vec![]);
    let mut taken = std::collections::HashSet::new(); // lowercased: Windows unpacks names that differ in case onto one file
    for src in from {
        let name = src.file_name().ok_or_else(|| format!("{}: no name", src.display()))?.to_string_lossy();
        // search results and the desktop can hold same-named items from different folders: "x.txt", "x (2).txt"...
        let is_dir = fs::is_dir(src);
        let name = (1..).map(|n| crate::new_entry_name(&name, is_dir, n)).find(|n| taken.insert(n.to_lowercase())).unwrap();
        walk(src, PathBuf::from(name), &mut entries, &mut links).map_err(|e| format!("{}: {e}", src.display()))?;
    }
    entries.retain(|e| e.0 != dest); // packing the folder the archive is written into
    p.total_files.store(entries.iter().filter(|e| e.2.is_some()).count() as u64, Relaxed);
    p.total_bytes.store(entries.iter().filter_map(|e| e.2).sum(), Relaxed);
    // only a file this job made is written and, on failure, removed: the name may have been taken since it was chosen (#2594)
    let file = fs::File::create_new(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    write_zip(file, from, dest, &entries, p).inspect_err(|_| _ = fs::remove_file(dest))?;
    Ok(links)
}

fn write_zip(file: std::fs::File, from: &[PathBuf], dest: &Path, entries: &[Entry], p: &Progress) -> Result<(), String> {
    use crate::zipx::{self, Prepared, Writer};
    let cancelled = || t!("Отменено", "Cancelled", ar: "أُلغي", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消", uk: "Скасовано").to_string();
    let mut w = Writer::new(std::io::BufWriter::with_capacity(1 << 20, file));
    let err = |e: &dyn std::fmt::Display, path: &Path| format!("{}: {e}", path.display());
    for (src, rel, size) in entries {
        if size.is_none() {
            w.add_dir(&zip_name(rel), zipx::dos_time(src)).map_err(|e| err(&e, src))?;
        }
    }
    let small: Vec<&Entry> = entries.iter().filter(|e| e.2.is_some_and(|s| s <= PAR_MAX)).collect();
    let hdd = from.iter().any(|p| seek_penalty(p)) || seek_penalty(dest);
    let threads = if hdd { 1 } else { std::thread::available_parallelism().map_or(4, |n| n.get()) };
    let next = AtomicU64::new(0);
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<Prepared, String>>(threads * 2); // bounded: memory stays small
    let written: Result<(), String> = std::thread::scope(|s| {
        for _ in 0..threads {
            let tx = tx.clone();
            let (small, next) = (&small, &next);
            s.spawn(move || {
                while let Some(e) = small.get(next.fetch_add(1, Relaxed) as usize) {
                    if !p.wait() { break; }
                    let r = zipx::prepare(zip_name(&e.1), &e.0).map_err(|x| format!("{}: {x}", e.0.display()));
                    if tx.send(r).is_err() {
                        break; // the writer gave up
                    }
                }
            });
        }
        drop(tx);
        for r in rx {
            if !p.wait() { return Err(cancelled()); }
            let f = r?;
            let n = f.uncompressed_size();
            w.add_prepared(f).map_err(|e| e.to_string())?;
            p.bytes.fetch_add(n, Relaxed);
            p.files.fetch_add(1, Relaxed);
        }
        Ok(())
    });
    written?;
    for (src, rel, _) in entries.iter().filter(|e| e.2.is_some_and(|s| s > PAR_MAX)) {
        if !p.wait() { return Err(cancelled()); }
        p.set_current(rel);
        w.add_stream(zip_name(rel), src, |n| { p.bytes.fetch_add(n, Relaxed); p.wait() }).map_err(|e| err(&e, src))?;
        p.files.fetch_add(1, Relaxed);
    }
    if !p.wait() { return Err(cancelled()); } // the workers only stop: without this an empty archive would stay
    w.finish().map(drop).map_err(|e| err(&e, dest))
}

pub fn is_archive(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip") || e.eq_ignore_ascii_case("7z")) || tar_rar::stem(p).is_some()
}

/// Unpacks each archive into a new folder named after it, in the folder given with it.
pub fn extract(h: isize, archives: Vec<(PathBuf, PathBuf)>) -> bool {
    let what = tf!("Распаковка {}", "Extracting {}", ar: "جارٍ استخراج {}", ja: "{} を展開中", pt: "Extraindo {}", zh: "正在解压 {}", es: "Extrayendo {}", de: "{} wird entpackt", fr: "Extraction de {}", tr: "{} çıkarılıyor", tw: "正在解壓縮 {}", uk: "Розпакування {}", archives.iter().map(|(a, _)| a.file_name().unwrap_or_default().to_string_lossy()).collect::<Vec<_>>().join(", "));
    spawn(h, what, move |p| {
        p.total_files.store(archives.len() as u64, Relaxed);
        let mut failed = Vec::new(); // one bad archive does not keep the others packed
        for (a, dir) in &archives {
            if !p.wait() { return Ok(JobProduct::None); }
            p.set_current(a);
            let stem = tar_rar::stem(a).unwrap_or_else(|| a.file_stem().unwrap_or_default().to_string_lossy().into_owned());
            let out = free_name(dir, &stem, true);
            let r = extract_with(a, &out, p);
            if r.is_err() && p.cancelled() {
                return Ok(JobProduct::None);
            }
            if let Err(e) = r { failed.push(format!("{}: {e}", a.display())); }
            p.files.fetch_add(1, Relaxed);
        }
        if failed.is_empty() { return Ok(JobProduct::Invalidate); }
        Err(JobError { message: failed.join("\n"), invalidate_undo: failed.len() < archives.len() })
    })
}

/// Takes the chosen things of a browsed archive out into `out`, a folder that does not exist yet.
pub fn extract_names(h: isize, archive: PathBuf, names: Vec<String>, out: PathBuf) -> bool {
    let what = tf!("Распаковка {}", "Extracting {}", ar: "جارٍ استخراج {}", ja: "{} を展開中", pt: "Extraindo {}", zh: "正在解压 {}", es: "Extrayendo {}", de: "{} wird entpackt", fr: "Extraction de {}", tr: "{} çıkarılıyor", tw: "正在解壓縮 {}", uk: "Розпакування {}", archive.file_name().unwrap_or_default().to_string_lossy());
    spawn(h, what, move |p| {
        p.set_current(&archive);
        let r = crate::zipx::extract_some_with(&archive, &names, &out, |t| _ = p.total_bytes.fetch_add(t, Relaxed), |n| { p.bytes.fetch_add(n, Relaxed); p.wait() });
        if r.is_err() && p.cancelled() { return Ok(JobProduct::None); }
        r.map_err(|e| format!("{}: {e}", archive.display()))?;
        Ok(JobProduct::Invalidate)
    })
}

/// Takes `names` out of a .zip into the new temp folder `out`, to open the file or for the clipboard.
pub fn take_out(h: isize, archive: PathBuf, names: Vec<String>, out: PathBuf, open: bool) -> bool {
    let what = tf!("Распаковка {}", "Extracting {}", ar: "جارٍ استخراج {}", ja: "{} を展開中", pt: "Extraindo {}", zh: "正在解压 {}", es: "Extrayendo {}", de: "{} wird entpackt", fr: "Extraction de {}", tr: "{} çıkarılıyor", tw: "正在解壓縮 {}", uk: "Розпакування {}", archive.file_name().unwrap_or_default().to_string_lossy());
    spawn(h, what, move |p| {
        p.set_current(&archive);
        let r = crate::zipx::extract_some_with(&archive, &names, &out, |t| _ = p.total_bytes.fetch_add(t, Relaxed), |n| { p.bytes.fetch_add(n, Relaxed); p.wait() });
        if r.is_err() { let _ = fs::remove_dir_all(&out); } // made just now, for this
        if p.cancelled() { return Ok(JobProduct::None); }
        r.map_err(|e| format!("{}: {e}", archive.display()))?;
        Ok(JobProduct::Taken(crate::taken_out(&out, &names), open))
    })
}

/// Entry names that would land outside `out` are refused (zip-slip).
#[cfg(test)]
pub(super) fn extract_one(archive: &Path, out: &Path) -> Result<(), String> {
    extract_with(archive, out, &Progress::new(String::new()))
}

pub(super) fn extract_with(archive: &Path, out: &Path, p: &Progress) -> Result<(), String> {
    if !p.wait() { return Err(t!("Отменено", "Cancelled", ar: "أُلغي", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消", uk: "Скасовано").to_string()); }
    if tar_rar::stem(archive).is_some() { return tar_rar::extract(archive, out, p); }
    let is7z = archive.extension().is_some_and(|e| e.eq_ignore_ascii_case("7z"));
    if is7z {
        return extract_7z(archive, out, p);
    }
    crate::zipx::extract(archive, out, |t| _ = p.total_bytes.fetch_add(t, Relaxed), |n| { p.bytes.fetch_add(n, Relaxed); p.wait() })
}

fn extract_7z(archive: &Path, out: &Path, p: &Progress) -> Result<(), String> {
    use crate::zipx::{Made, safe_path, unused};
    use sevenz_rust2::Error;
    use std::io::{Read, Write};
    let mut r = sevenz_rust2::ArchiveReader::open(archive, sevenz_rust2::Password::empty()).map_err(|e| e.to_string())?;
    p.total_bytes.fetch_add(r.archive().files.iter().map(|f| f.size()).sum(), Relaxed);
    let mut made = Made::default();
    made.add(out);
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut buf = vec![0u8; 1 << 16];
    let mut one = |e: &sevenz_rust2::ArchiveEntry, data: &mut dyn Read| -> Result<(), String> {
        let Some(path) = safe_path(out, e.name())? else { return Ok(()) };
        let err = |x: std::io::Error| format!("{}: {x}", e.name());
        let path = if e.is_directory() { path } else { unused(path) };
        made.add(&path);
        if e.is_directory() {
            return fs::create_dir_all(&path).map_err(err);
        }
        if let Some(d) = path.parent() {
            fs::create_dir_all(d).map_err(err)?;
        }
        let mut f = fs::File::create_new(&path).map_err(err)?;
        let copied = loop {
            if !p.wait() {
                break Err(t!("Отменено", "Cancelled", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消").to_string());
            }
            match data.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    if let Err(x) = f.write_all(&buf[..n]) {
                        break Err(err(x));
                    }
                    p.bytes.fetch_add(n as u64, Relaxed);
                }
                Err(x) => break Err(err(x)),
            }
        };
        if copied.is_err() {
            drop(f);
            let _ = fs::remove_file(&path);
            return copied;
        }
        // NT time: 100 ns steps since 1601
        let since_1970 = u64::from(e.last_modified_date()).checked_sub(116_444_736_000_000_000).filter(|_| e.has_last_modified_date);
        if let Some(t) = since_1970.and_then(|t| std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_nanos(t.saturating_mul(100)))) {
            let _ = f.set_modified(t);
        }
        Ok(())
    };
    let done = r.for_each_entries(|e, data| one(e, data).map(|_| true).map_err(|m| Error::Other(m.into())));
    if p.cancelled() { made.remove(); }
    done.map_err(|e| match e {
        Error::Other(m) => m.into_owned(),
        e => e.to_string(),
    })
}
