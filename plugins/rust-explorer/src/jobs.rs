//! Background file jobs, faster than the shell's: copying (several files at once on SSDs, unbuffered I/O for big files),
//! ZIP packing (files compressed on all cores, by our own deflate) and unpacking ZIP / 7z. Progress shows in the status line (`status_text`),
//! the end comes to the window as WM_JOB.
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed},
    },
    time::Instant,
};
use winrust_common::{t, tf};
use super::undo::UndoAction;

pub struct Progress {
    pub what: String, // "Copying", "Packing x.zip"...
    pub files: AtomicU64,
    pub total_files: AtomicU64,
    pub bytes: AtomicU64,
    pub total_bytes: AtomicU64,
    cancel: AtomicBool, // Esc: packing and unpacking stop at the next step
    started: Instant,
}

impl Progress {
    fn new(what: String) -> Arc<Progress> {
        Arc::new(Progress { what, files: 0.into(), total_files: 0.into(), bytes: 0.into(), total_bytes: 0.into(), cancel: false.into(), started: Instant::now() })
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
}

static JOB: Mutex<Option<Arc<Progress>>> = Mutex::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);
static NOTE: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// Shows `text` instead of the progress for a few seconds: something the running job had to turn away.
pub fn note(text: &str) {
    *NOTE.lock().unwrap() = Some((text.to_string(), Instant::now()));
}

/// The status line text while a job runs.
pub fn status_text() -> Option<String> {
    let p = JOB.lock().unwrap().clone()?;
    if let Some((text, at)) = NOTE.lock().unwrap().as_ref() && at.elapsed().as_secs() < 5 {
        return Some(text.clone());
    }
    let (b, tb, f, tf) = (p.bytes.load(Relaxed), p.total_bytes.load(Relaxed), p.files.load(Relaxed), p.total_files.load(Relaxed));
    let secs = p.started.elapsed().as_secs_f64().max(0.1);
    let mut s = p.what.clone();
    if tf > 0 {
        let count = tf!("файлов: {} из {}", "{} of {} files", ja: "{} 個中 {}", pt: "{} de {} arquivos", zh: "第 {} 个文件，共 {} 个", es: "{} de {} archivos", de: "{} von {} Dateien", fr: "{} sur {} fichiers", tr: "{} / {} dosya", tw: "第 {} 個檔案，共 {} 個", f, tf);
        s += &format!("  \u{00B7}  {count}");
    }
    if tb > 0 {
        s += &format!("  \u{00B7}  {}", tf!("{} из {} ({}%)  \u{00B7}  {}/с", "{} of {} ({}%)  \u{00B7}  {}/s", ja: "{}/{} ({}%)  \u{00B7}  {}/秒", pt: "{} de {} ({}%)  \u{00B7}  {}/s", zh: "{} / {}（{}%）  \u{00B7}  {}/秒", es: "{} de {} ({}%)  \u{00B7}  {}/s", de: "{} von {} ({}%)  ·  {}/s", fr: "{} sur {} ({} %)  ·  {}/s", tr: "{} / {} (%{})  ·  {}/sn", tw: "{} / {}（{}%）  \u{00B7}  {}/秒", super::size_text(b), super::size_text(tb), b * 100 / tb.max(1), super::size_text((b as f64 / secs) as u64)));
    }
    Some(s + "\u{2026}")
}

/// How far the running job is, 0 to 1: by bytes when it knows them, else by files.
pub fn progress() -> Option<f32> {
    let p = JOB.lock().unwrap().clone()?;
    let (b, tb, f, tf) = (p.bytes.load(Relaxed), p.total_bytes.load(Relaxed), p.files.load(Relaxed), p.total_files.load(Relaxed));
    share(b, tb).or_else(|| share(f, tf))
}

fn share(done: u64, total: u64) -> Option<f32> {
    (total > 0).then(|| (done as f64 / total as f64).clamp(0.0, 1.0) as f32)
}

pub fn busy() -> bool {
    RUNNING.load(Relaxed)
}

/// Asks the running pack / unpack to stop (a copy ignores it). The half-made archive or folder is removed.
pub fn cancel() {
    if let Some(p) = JOB.lock().unwrap().as_ref() {
        p.cancel.store(true, Relaxed);
    }
}

/// What a job posts back to the window as WM_JOB: the error (if any), an undo record for a finished file
/// operation, and whether a failed job already changed the disk (so older undo entries must be blocked).
pub(super) struct JobDone { pub err: Option<String>, pub undo: Option<UndoAction>, pub invalidate_undo: bool }

pub(super) enum JobProduct { Undo(UndoAction), Invalidate, None }

struct JobError { message: String, invalidate_undo: bool }

impl From<String> for JobError {
    fn from(message: String) -> Self { Self { message, invalidate_undo: false } }
}

/// Runs `f` on a worker thread; its error and undo record are posted to `h` as WM_JOB (wp = Box<JobDone>).
fn spawn(h: isize, what: String, f: impl FnOnce(&Progress) -> Result<JobProduct, JobError> + Send + 'static) -> bool {
    if RUNNING.swap(true, Relaxed) {
        return false;
    }
    let p = Progress::new(what);
    *JOB.lock().unwrap() = Some(p.clone());
    let ticker = std::thread::spawn({
        let p = p.clone();
        move || {
            // repaint the status line a few times a second while the job runs
            while RUNNING.load(Relaxed) {
                unsafe { super::ui::status_dirty(h as _) };
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            drop(p);
        }
    });
    std::thread::spawn(move || {
        let r = f(&p);
        *JOB.lock().unwrap() = None;
        RUNNING.store(false, Relaxed);
        let _ = ticker.join();
        let (err, undo, invalidate_undo) = match r {
            Ok(JobProduct::Undo(undo)) => (None, Some(undo), false),
            Ok(JobProduct::Invalidate) => (None, None, true),
            Ok(JobProduct::None) => (None, None, false),
            Err(e) => (Some(e.message), None, e.invalidate_undo),
        };
        let msg = Box::new(JobDone { err, undo, invalidate_undo });
        let raw = Box::into_raw(msg);
        unsafe {
            if windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(h as _, super::WM_JOB, raw as usize, 0) == 0 {
                drop(Box::from_raw(raw)); // the window is gone: reclaim the payload instead of leaking it
            }
        }
    });
    true
}

// ---------- walking ----------

/// A file or folder to create: (source, path relative to the destination, size; None = folder).
type Entry = (PathBuf, PathBuf, Option<u64>);

/// Everything under `src`, folders before their contents. Links and junctions to folders are not followed (no loops):
/// they go to `links` instead.
fn walk(src: &Path, rel: PathBuf, out: &mut Vec<Entry>, links: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let md = fs::symlink_metadata(src)?;
    if md.is_dir() {
        out.push((src.to_path_buf(), rel.clone(), None));
        for e in fs::read_dir(src)? {
            let e = e?;
            walk(&e.path(), rel.join(e.file_name()), out, links)?;
        }
    } else if md.file_type().is_symlink() && fs::metadata(src).is_ok_and(|m| m.is_dir()) {
        links.push(src.to_path_buf());
    } else {
        out.push((src.to_path_buf(), rel, Some(fs::metadata(src).map_or(md.len(), |m| m.len()))));
    }
    Ok(())
}

/// `name`, or "name (2).ext", "name (3).ext"... the first that does not exist in `dir`.
pub fn free_name(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    free_name_besides(dir, name, is_dir, &HashSet::new())
}

/// `free_name`, also skipping the names in `taken` (lowercase: Windows names ignore case), which are not on disk yet.
fn free_name_besides(dir: &Path, name: &str, is_dir: bool, taken: &HashSet<String>) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !is_dir && !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    (1..).map(|n| if n == 1 { name.to_string() } else { format!("{stem} ({n}){ext}") })
        .find(|n| !taken.contains(&n.to_lowercase()) && fs::symlink_metadata(dir.join(n)).is_err())
        .map(|n| dir.join(n))
        .unwrap()
}

/// Plain paths on a drive (not shell items like a phone or a library), and the destination not inside a source.
pub fn can_fast_copy(from: &[PathBuf], to: &Path) -> bool {
    to.is_dir() && to.has_root() && !from.is_empty() && from.iter().all(|p| p.has_root() && fs::symlink_metadata(p).is_ok() && !inside(to, p))
}

/// `p` is `dir` or under it, ignoring case as Windows does.
fn inside(p: &Path, dir: &Path) -> bool {
    let parts = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    parts(p).starts_with(&parts(dir))
}

/// `p` is the very item sitting at `dst` (same folder, maybe spelled differently: clipboard and address bar can differ).
fn is_itself(p: &Path, dst: &Path) -> bool {
    fs::canonicalize(p).ok().zip(fs::canonicalize(dst).ok()).is_some_and(|(a, b)| a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
}

/// Some source's name is already taken in `to` by another item. Copying a file into the folder it sits in is no clash:
/// our copier gives the new file " (2)" (Explorer's " - Copy"), while the shell refuses with "source and destination names
/// are the same". A file from elsewhere with a taken name still goes to the shell, which asks what to do (#433).
pub fn clashes(from: &[PathBuf], to: &Path) -> bool {
    from.iter().any(|p| {
        let Some(name) = p.file_name() else { return false };
        let dst = to.join(name);
        fs::symlink_metadata(&dst).is_ok() && !is_itself(p, &dst)
    })
}

/// The destination accepts new files without elevation (otherwise the shell copy asks for it).
pub fn writable(dir: &Path) -> bool {
    let t = dir.join(format!(".winrust-{}.tmp", std::process::id()));
    let ok = fs::File::create(&t).is_ok();
    let _ = fs::remove_file(&t);
    ok
}

/// Same volume: a move is a rename there, the shell does that instantly.
pub fn same_volume(a: &Path, b: &Path) -> bool {
    let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase());
    root(a).is_some() && root(a) == root(b)
}

// ---------- copying ----------

static SEEK_CACHE: [AtomicU8; 26] = [const { AtomicU8::new(0) }; 26]; // 0 unknown, 1 SSD, 2 spinning HDD

fn drive_slot(p: &Path) -> Option<usize> {
    use std::path::{Component, Prefix};
    let b = match p.components().next()? {
        Component::Prefix(pre) => match pre.kind() {
            Prefix::Disk(b) | Prefix::VerbatimDisk(b) => b,
            _ => return None,
        },
        _ => return None,
    };
    let u = b.to_ascii_uppercase();
    u.is_ascii_uppercase().then(|| (u - b'A') as usize)
}

/// Drops cached seek-penalty results (e.g. when drives arrive or leave).
pub(crate) fn clear_seek_cache() {
    for c in &SEEK_CACHE {
        c.store(0, Relaxed);
    }
}

/// Whether the volume of `p` is a spinning disk (seeking costs time: avoid parallel I/O and background tree walks).
pub(crate) fn seek_penalty(p: &Path) -> bool {
    use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*, System::{IO::DeviceIoControl, Ioctl::*}};
    let Some(slot) = drive_slot(p) else { return false };
    match SEEK_CACHE[slot].load(Relaxed) {
        1 => return false,
        2 => return true,
        _ => {}
    }
    let letter = (b'A' + slot as u8) as char;
    let dev: Vec<u16> = format!(r"\\.\{letter}:").encode_utf16().chain([0]).collect();
    unsafe {
        let h = CreateFileW(dev.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
        if h == INVALID_HANDLE_VALUE {
            return false;
        }
        let q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceSeekPenaltyProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
        let mut d: DEVICE_SEEK_PENALTY_DESCRIPTOR = std::mem::zeroed();
        let mut n = 0u32;
        let ok = DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, &q as *const _ as _, size_of::<STORAGE_PROPERTY_QUERY>() as u32, &mut d as *mut _ as _, size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32, &mut n, std::ptr::null_mut()) != 0;
        CloseHandle(h);
        if ok {
            SEEK_CACHE[slot].store(if d.IncursSeekPenalty { 2 } else { 1 }, Relaxed);
            d.IncursSeekPenalty
        } else {
            false
        }
    }
}

const BIG: u64 = 256 << 20;

/// CopyFileExW; big files without the cache (faster for them, and they do not push everything else out of memory).
fn copy_file(src: &Path, dst: &Path, size: u64, p: &Progress) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{COPY_FILE_FAIL_IF_EXISTS, COPY_FILE_NO_BUFFERING, CopyFileExW};
    unsafe extern "system" fn cb(_total: i64, done: i64, _st: i64, _sd: i64, _id: u32, _r: u32, _s: *mut core::ffi::c_void, _d: *mut core::ffi::c_void, data: *const core::ffi::c_void) -> u32 {
        let (prog, last) = unsafe { &mut *(data as *mut (&Progress, u64)) };
        prog.bytes.fetch_add(done as u64 - *last, Relaxed);
        *last = done as u64;
        0 // PROGRESS_CONTINUE
    }
    let w = |p: &Path| -> Vec<u16> { std::os::windows::ffi::OsStrExt::encode_wide(p.as_os_str()).chain([0]).collect() };
    let mut state: (&Progress, u64) = (p, 0);
    let flags = COPY_FILE_FAIL_IF_EXISTS | if size >= BIG { COPY_FILE_NO_BUFFERING } else { 0 };
    let ok = unsafe { CopyFileExW(w(src).as_ptr(), w(dst).as_ptr(), Some(cb), &mut state as *mut _ as _, std::ptr::null_mut(), flags) } != 0;
    p.bytes.fetch_add(size.saturating_sub(state.1), Relaxed); // empty files and anything the callback did not report
    if ok { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// Copies `from` into `to` (names that exist there get " (2)"); `then_delete` = a move across drives: the sources go away
/// only when every file arrived.
pub fn copy(h: isize, from: Vec<PathBuf>, to: PathBuf, then_delete: bool) -> bool {
    let what = if then_delete { t!("Перемещение", "Moving", ja: "移動中", pt: "Movendo", zh: "正在移动", es: "Moviendo", de: "Verschieben", fr: "Déplacement", tr: "Taşınıyor", tw: "正在移動") } else { t!("Копирование", "Copying", ja: "コピー中", pt: "Copiando", zh: "正在复制", es: "Copiando", de: "Kopieren", fr: "Copie", tr: "Kopyalanıyor", tw: "正在複製") }.to_string();
    spawn(h, what, move |p| {
        let pairs = copy_now(&from, &to, then_delete, p).map_err(|(message, invalidate_undo)| JobError { message, invalidate_undo })?;
        Ok(JobProduct::Undo(if then_delete { UndoAction::Move(pairs) } else { UndoAction::Copy(pairs) }))
    })
}

fn copy_now(from: &[PathBuf], to: &Path, then_delete: bool, p: &Progress) -> Result<Vec<(PathBuf, PathBuf)>, (String, bool)> {
    let mutated = AtomicBool::new(false);
    let result = (|| -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let (mut entries, mut links, mut taken) = (vec![], vec![], HashSet::new());
    let mut tops = Vec::new();
    for src in from {
        let name = src.file_name().ok_or_else(|| format!("{}: no name", src.display()))?.to_string_lossy().into_owned();
        // two sources may share a name (search results): each gets its own destination
        let top = free_name_besides(to, &name, src.is_dir(), &taken);
        taken.insert(top.file_name().unwrap().to_string_lossy().to_lowercase());
        tops.push((src.clone(), top.clone()));
        walk(src, PathBuf::from(top.file_name().unwrap()), &mut entries, &mut links).map_err(|e| format!("{}: {e}", src.display()))?;
    }
    p.total_files.store(entries.iter().filter(|e| e.2.is_some()).count() as u64, Relaxed);
    p.total_bytes.store(entries.iter().filter_map(|e| e.2).sum(), Relaxed);
    for (_, rel, size) in &entries {
        if size.is_none() {
            fs::create_dir_all(to.join(rel)).map_err(|e| format!("{}: {e}", to.join(rel).display()))?;
            mutated.store(true, Relaxed);
        }
    }
    let mut files: Vec<&Entry> = entries.iter().filter(|e| e.2.is_some()).collect();
    files.sort_by_key(|e| std::cmp::Reverse(e.2)); // big ones first: the small ones fill the gaps at the end
    let threads = if seek_penalty(&from[0]) || seek_penalty(to) { 1 } else { std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8) };
    let next = AtomicU64::new(0);
    let errors: Mutex<Vec<String>> = Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(e) = files.get(next.fetch_add(1, Relaxed) as usize) {
                    let dst = to.join(&e.1);
                    match copy_file(&e.0, &dst, e.2.unwrap(), p) {
                        Ok(()) => {
                            mutated.store(true, Relaxed);
                            _ = p.files.fetch_add(1, Relaxed);
                        }
                        Err(err) => {
                            if fs::symlink_metadata(&dst).is_ok() { mutated.store(true, Relaxed); } // a partial file may remain
                            errors.lock().unwrap().push(format!("{}: {err}", e.0.display()));
                        }
                    }
                }
            });
        }
    });
    let errors = errors.into_inner().unwrap();
    if !errors.is_empty() {
        let more = if errors.len() > 5 { tf!("\n… и ещё {}", "\n… and {} more", ja: "\n… ほか {} 件", pt: "\n… e mais {}", zh: "\n… 还有 {} 个", es: "\n… y {} más", de: "\n… und {} weitere", fr: "\n… et {} de plus", tr: "\n… ve {} tane daha", tw: "\n… 還有 {} 個", errors.len() - 5) } else { String::new() };
        let kept = if then_delete { t!("\nИз источника ничего не удалено.", "\nNothing was deleted from the source.", ja: "\nコピー元からは何も削除されていません。", pt: "\nNada foi excluído da origem.", zh: "\n源位置未删除任何内容。", es: "\nNo se eliminó nada del origen.", de: "\nAus der Quelle wurde nichts gelöscht.", fr: "\nRien n’a été supprimé de la source.", tr: "\nKaynaktan hiçbir şey silinmedi.", tw: "\n來源未刪除任何項目。") } else { "" };
        return Err(tf!("Не скопировано файлов: {}\n{}{}{}", "{} file(s) were not copied:\n{}{}{}", ja: "{} 個のファイルをコピーできませんでした:\n{}{}{}", pt: "{} arquivo(s) não copiado(s):\n{}{}{}", zh: "{} 个文件未复制：\n{}{}{}", es: "{} archivo(s) sin copiar:\n{}{}{}", de: "{} Datei(en) nicht kopiert:\n{}{}{}", fr: "{} fichier(s) non copié(s) :\n{}{}{}", tr: "{} dosya kopyalanmadı:\n{}{}{}", tw: "{} 個檔案未複製：\n{}{}{}", errors.len(), errors[..errors.len().min(5)].join("\n"), more, kept));
    }
    if !then_delete {
        not_carried("Copied", &links)?;
        return Ok(tops);
    }
    // the folder links inside were not copied: deleting the source would lose them
    let linked: Vec<&PathBuf> = from.iter().filter(|s| links.iter().any(|l| l.starts_with(s))).collect();
    let grown = remove_listed(&entries, &linked)?;
    let mut msg = vec![];
    if !linked.is_empty() {
        msg.push(format!("Copied, but kept in place because they hold folder links or junctions, which are not carried to another drive:\n{}", lines(&linked)));
    }
    if !grown.is_empty() {
        msg.push(format!("Moved, but these folders were kept because files arrived in them during the move:\n{}", lines(&grown)));
    }
    if !msg.is_empty() {
        return Err(msg.join("\n\n"));
    }
    Ok(tops)
    })();
    result.map_err(|message| (message, mutated.load(Relaxed)))
}

/// The folder links and junctions a copy or a pack left out, as the job's message.
fn not_carried(done: &str, links: &[PathBuf]) -> Result<(), String> {
    if links.is_empty() {
        return Ok(());
    }
    Err(format!("{done}, but these folder links or junctions were not carried:\n{}", lines(links)))
}

fn lines<P: AsRef<Path>>(paths: &[P]) -> String {
    paths.iter().map(|p| p.as_ref().display().to_string()).collect::<Vec<_>>().join("\n")
}

/// Removes the sources of a move: only what was listed before the copy, so files that arrived meanwhile (a download
/// finishing into the folder) are not lost. Sources under `skip` stay whole. Returns the folders left because they
/// are not empty.
fn remove_listed(entries: &[Entry], skip: &[&PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut grown: Vec<PathBuf> = vec![];
    let listed = entries.iter().filter(|e| !skip.iter().any(|s| e.0.starts_with(s)));
    // files first, then folders deepest first (walk lists a folder before its contents)
    for (src, _, size) in listed.clone().filter(|e| e.2.is_some()).chain(listed.rev().filter(|e| e.2.is_none())) {
        let r = if size.is_some() { fs::remove_file(src) } else { fs::remove_dir(src) };
        let Err(e) = r else { continue };
        if size.is_none() && fs::read_dir(src).is_ok_and(|mut d| d.next().is_some()) {
            if !grown.iter().any(|g| g.starts_with(src)) {
                grown.push(src.clone());
            }
            continue;
        }
        return Err(tf!("Скопировано, но не удалось удалить {}: {}", "Copied, but {} could not be removed: {}", ja: "コピーしましたが、{} を削除できませんでした: {}", pt: "Copiado, mas não foi possível remover {}: {}", zh: "已复制，但无法删除 {}：{}", es: "Copiado, pero no se pudo eliminar {}: {}", de: "Kopiert, aber {} konnte nicht entfernt werden: {}", fr: "Copié, mais impossible de supprimer {} : {}", tr: "Kopyalandı, ancak {} kaldırılamadı: {}", tw: "已複製，但無法刪除 {}：{}", src.display(), e));
    }
    Ok(grown)
}

// ---------- virtual files ----------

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
pub type Open<'a> = &'a mut dyn FnMut(usize) -> std::io::Result<Box<dyn std::io::Read>>;

/// A name from another program as a path under the target folder. None for one that could land elsewhere or mean
/// something else to Windows: a root or drive, `..`, a stream (`:`), a device (CON, NUL, COM1...), a forbidden character.
fn safe_rel(name: &str) -> Option<PathBuf> {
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
pub fn safe_part(c: &str) -> bool {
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
fn incoming_paths(to: &Path, items: &[Incoming]) -> Vec<Option<PathBuf>> {
    let (mut tops, mut taken) = (std::collections::HashMap::<String, String>::new(), HashSet::new());
    items.iter().map(|it| {
        let rel = safe_rel(&it.name)?;
        let mut parts = rel.components();
        let first = parts.next()?.as_os_str().to_string_lossy().into_owned();
        let top = tops.entry(first.to_lowercase()).or_insert_with(|| {
            let is_dir = it.dir || parts.clone().next().is_some();
            let n = free_name_besides(to, &first, is_dir, &taken).file_name().unwrap().to_string_lossy().into_owned();
            taken.insert(n.to_lowercase());
            n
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

fn receive_now(to: &Path, items: &[Incoming], open: Open, p: &Progress) -> Result<(), String> {
    use std::io::{Read, Write};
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
            if p.cancelled() {
                break Err(t!("Отменено", "Cancelled", fr: "Annulé", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消").to_string());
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

// ---------- ZIP / 7z ----------

/// Files at most this big are compressed on worker threads in memory; bigger ones are streamed by the writer itself.
const PAR_MAX: u64 = 64 << 20;

pub fn zip(h: isize, from: Vec<PathBuf>, dest: PathBuf) -> bool {
    let what = tf!("Упаковка {}", "Packing {}", ja: "{} を圧縮中", pt: "Compactando {}", zh: "正在压缩 {}", es: "Comprimiendo {}", de: "{} wird gepackt", fr: "Création de l’archive {}", tr: "{} paketleniyor", tw: "正在壓縮 {}", dest.file_name().unwrap_or_default().to_string_lossy());
    spawn(h, what, move |p| match zip_now(&from, &dest, p) {
        Ok(links) => not_carried("Packed", &links).map(|()| JobProduct::Invalidate).map_err(|message| JobError { message, invalidate_undo: true }),
        Err(e) => {
            let _ = fs::remove_file(&dest);
            if p.cancelled() { Ok(JobProduct::None) } else { Err(e.into()) }
        }
    })
}

/// Archive name of an entry: forward slashes, as ZIP wants.
fn zip_name(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// Packs `from` into `dest`; gives the folder links and junctions it left out.
fn zip_now(from: &[PathBuf], dest: &Path, p: &Progress) -> Result<Vec<PathBuf>, String> {
    use crate::zipx::{self, Prepared, Writer};
    let (mut entries, mut links) = (vec![], vec![]);
    for src in from {
        let name = src.file_name().ok_or_else(|| format!("{}: no name", src.display()))?;
        walk(src, PathBuf::from(name), &mut entries, &mut links).map_err(|e| format!("{}: {e}", src.display()))?;
    }
    p.total_files.store(entries.iter().filter(|e| e.2.is_some()).count() as u64, Relaxed);
    p.total_bytes.store(entries.iter().filter_map(|e| e.2).sum(), Relaxed);
    let file = fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut w = Writer::new(std::io::BufWriter::with_capacity(1 << 20, file));
    let err = |e: &dyn std::fmt::Display, path: &Path| format!("{}: {e}", path.display());
    for (src, rel, size) in &entries {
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
                    let r = zipx::prepare(zip_name(&e.1), &e.0).map_err(|x| format!("{}: {x}", e.0.display()));
                    if tx.send(r).is_err() {
                        break; // the writer gave up
                    }
                }
            });
        }
        drop(tx);
        for r in rx {
            if p.cancelled() {
                return Err(t!("Отменено", "Cancelled", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消").to_string());
            }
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
        w.add_stream(zip_name(rel), src, |n| { p.bytes.fetch_add(n, Relaxed); !p.cancelled() }).map_err(|e| err(&e, src))?;
        p.files.fetch_add(1, Relaxed);
    }
    w.finish().map_err(|e| err(&e, dest))?;
    Ok(links)
}

pub fn is_archive(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip") || e.eq_ignore_ascii_case("7z"))
}

/// Unpacks each archive into a new folder named after it, next to it.
pub fn extract(h: isize, archives: Vec<PathBuf>, dir: PathBuf) -> bool {
    let what = tf!("Распаковка {}", "Extracting {}", ja: "{} を展開中", pt: "Extraindo {}", zh: "正在解压 {}", es: "Extrayendo {}", de: "{} wird entpackt", fr: "Extraction de {}", tr: "{} çıkarılıyor", tw: "正在解壓縮 {}", archives.iter().map(|a| a.file_name().unwrap_or_default().to_string_lossy()).collect::<Vec<_>>().join(", "));
    spawn(h, what, move |p| {
        p.total_files.store(archives.len() as u64, Relaxed);
        for a in &archives {
            let stem = a.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let out = free_name(&dir, &stem, true);
            let r = extract_with(a, &out, p);
            if r.is_err() && p.cancelled() {
                let _ = fs::remove_dir_all(&out); // the folder is the one just made for this archive
                return Ok(JobProduct::None);
            }
            r.map_err(|e| format!("{}: {e}", a.display()))?;
            p.files.fetch_add(1, Relaxed);
        }
        Ok(JobProduct::Invalidate)
    })
}

/// Takes `names` (archive paths) out of the .zip `arc` into the new folder `out`: "Extract here" inside an archive.
pub fn extract_some(h: isize, arc: PathBuf, names: Vec<String>, out: PathBuf) -> bool {
    let what = tf!("Распаковка {}", "Extracting {}", fr: "Extraction de {}", ja: "{} を展開中", pt: "Extraindo {}", zh: "正在解压 {}", arc.file_name().unwrap_or_default().to_string_lossy());
    spawn(h, what, move |p| {
        let r = crate::zipx::extract_some(&arc, &names, &out, |t| _ = p.total_bytes.fetch_add(t, Relaxed), |n| { p.bytes.fetch_add(n, Relaxed); !p.cancelled() });
        if r.is_err() && p.cancelled() {
            let _ = fs::remove_dir_all(&out); // the folder is the one just made for this
            return Ok(JobProduct::None);
        }
        r.map(|()| JobProduct::Invalidate).map_err(|e| format!("{}: {e}", arc.display()).into())
    })
}

/// Entry names that would land outside `out` are refused (zip-slip).
#[cfg(test)]
fn extract_one(archive: &Path, out: &Path) -> Result<(), String> {
    extract_with(archive, out, &Progress::new(String::new()))
}

fn extract_with(archive: &Path, out: &Path, p: &Progress) -> Result<(), String> {
    let is7z = archive.extension().is_some_and(|e| e.eq_ignore_ascii_case("7z"));
    if is7z {
        return extract_7z(archive, out, p);
    }
    crate::zipx::extract(archive, out, |t| _ = p.total_bytes.fetch_add(t, Relaxed), |n| { p.bytes.fetch_add(n, Relaxed); !p.cancelled() })
}

fn extract_7z(archive: &Path, out: &Path, p: &Progress) -> Result<(), String> {
    use sevenz_rust2::Error;
    use std::io::{Read, Write};
    let mut r = sevenz_rust2::ArchiveReader::open(archive, sevenz_rust2::Password::empty()).map_err(|e| e.to_string())?;
    p.total_bytes.fetch_add(r.archive().files.iter().map(|f| f.size()).sum(), Relaxed);
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut buf = vec![0u8; 1 << 16];
    let mut one = |e: &sevenz_rust2::ArchiveEntry, data: &mut dyn Read| -> Result<(), String> {
        let Some(path) = crate::zipx::safe_path(out, e.name())? else { return Ok(()) };
        let err = |x: std::io::Error| format!("{}: {x}", e.name());
        if e.is_directory() {
            return fs::create_dir_all(&path).map_err(err);
        }
        if let Some(d) = path.parent() {
            fs::create_dir_all(d).map_err(err)?;
        }
        let mut f = fs::File::create(&path).map_err(err)?;
        let copied = loop {
            if p.cancelled() {
                break Err(t!("Отменено", "Cancelled", fr: "Annulé", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消").to_string());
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
    r.for_each_entries(|e, data| one(e, data).map(|_| true).map_err(|m| Error::Other(m.into()))).map_err(|e| match e {
        Error::Other(m) => m.into_owned(),
        e => e.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt; // creation_flags: the test exe has no console, so a console child would open a window

    #[test]
    fn the_gauge_is_a_share_of_a_known_total() {
        assert_eq!(share(0, 0), None);
        assert_eq!(share(5, 10), Some(0.5));
        assert_eq!(share(12, 10), Some(1.0));
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rx-jobs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn tree(root: &Path) {
        fs::create_dir_all(root.join("src/a/b")).unwrap();
        fs::write(root.join("src/one.txt"), "hello").unwrap();
        fs::write(root.join("src/a/two.bin"), vec![7u8; 300_000]).unwrap();
        fs::write(root.join("src/a/b/empty"), "").unwrap();
    }

    #[test]
    fn free_names() {
        let d = tmp("names");
        fs::write(d.join("x.txt"), "").unwrap();
        fs::create_dir(d.join("dir.v2")).unwrap();
        assert_eq!(free_name(&d, "x.txt", false), d.join("x (2).txt"));
        assert_eq!(free_name(&d, "y.txt", false), d.join("y.txt"));
        assert_eq!(free_name(&d, "dir.v2", true), d.join("dir.v2 (2)"));
        assert_eq!(free_name(&d, ".gitignore", false), d.join(".gitignore"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_taken_name_is_a_clash() {
        let (src, dst) = (tmp("clash-src"), tmp("clash-dst"));
        fs::write(src.join("a.txt"), "src").unwrap();
        fs::write(src.join("b.txt"), "b").unwrap();
        fs::create_dir(src.join("sub")).unwrap();
        assert!(!clashes(&[src.join("a.txt"), src.join("b.txt"), src.join("sub")], &dst), "an empty destination");
        fs::write(dst.join("A.TXT"), "dst").unwrap(); // names are compared the way NTFS does: case aside
        assert!(clashes(&[src.join("b.txt"), src.join("a.txt")], &dst));
        assert!(!clashes(&[src.join("b.txt")], &dst));
        fs::create_dir(dst.join("sub")).unwrap();
        assert!(clashes(&[src.join("sub")], &dst), "a folder of the same name");
        assert!(!clashes(&[src.join("b.txt"), src.join("sub")], &src), "a paste into the folder it came from is not a clash");
        assert!(clashes(&[dst.join("A.TXT")], &src), "another folder's file of the same name is");
        let _ = (fs::remove_dir_all(&src), fs::remove_dir_all(&dst));
    }

    #[test]
    fn a_copy_in_its_own_folder_gets_a_free_name() {
        let d = tmp("in-place");
        fs::write(d.join("a.txt"), "x").unwrap();
        fs::write(d.join("b.txt"), "y").unwrap();
        let from = vec![d.join("a.txt"), d.join("b.txt")];
        assert!(!clashes(&from, &d));
        copy_now(&from, &d, false, &Progress::new(String::new())).unwrap();
        assert_eq!((fs::read_to_string(d.join("a.txt")).unwrap(), fs::read_to_string(d.join("b.txt")).unwrap()), ("x".into(), "y".into()));
        assert_eq!((fs::read_to_string(d.join("a (2).txt")).unwrap(), fs::read_to_string(d.join("b (2).txt")).unwrap()), ("x".into(), "y".into()));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn copies_a_tree_and_moves_it() {
        let d = tmp("copy");
        tree(&d);
        fs::create_dir(d.join("dst")).unwrap();
        let p = Progress::new(String::new());
        copy_now(&[d.join("src")], &d.join("dst"), false, &p).unwrap();
        assert_eq!(fs::read_to_string(d.join("dst/src/one.txt")).unwrap(), "hello");
        assert_eq!(fs::read(d.join("dst/src/a/two.bin")).unwrap().len(), 300_000);
        assert!(d.join("dst/src/a/b/empty").is_file());
        assert_eq!((p.files.load(Relaxed), p.total_files.load(Relaxed)), (3, 3));
        assert_eq!(p.bytes.load(Relaxed), p.total_bytes.load(Relaxed));
        // again: the existing name gets " (2)", and as a move the source goes away
        copy_now(&[d.join("src")], &d.join("dst"), true, &Progress::new(String::new())).unwrap();
        assert!(d.join("dst/src (2)/a/two.bin").is_file() && !d.join("src").exists());
        assert!(!can_fast_copy(&[d.join("dst")], &d.join("dst/src")), "into itself");
        assert!(!can_fast_copy(&[d.join("DST")], &d.join("dst/src")), "into itself, whatever the case");
        assert!(can_fast_copy(&[d.join("dst/src (2)")], &d.join("dst/src")));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn names_from_other_programs_stay_inside_the_folder() {
        for bad in ["..", r"a\..\b", r"\x", "/x", r"C:\x", "c:x", "a:stream", "x\u{1}", "a/<b>", "nul", "NUL.txt", r"dir\con", "com1", "LPT9.log", "COM\u{B9}", "aux ", "...", " . "] {
            assert_eq!(safe_rel(bad), None, "{bad}");
        }
        assert_eq!(safe_rel(r"a\b/c.txt"), Some(PathBuf::from(r"a\b\c.txt")));
        assert_eq!(safe_rel(r"a\\b\"), Some(PathBuf::from(r"a\b")), "empty parts are dropped");
        for ok in ["console.txt", "com10", "nullish", "..hidden", "a.b.c"] {
            assert!(safe_rel(ok).is_some(), "{ok}");
        }
    }

    #[test]
    fn a_virtual_drop_maps_its_names_and_writes_them() {
        let d = tmp("virt");
        fs::write(d.join("report.pdf"), "old").unwrap();
        let it = |name: &str, dir: bool, data: &str| Incoming { name: name.into(), dir, size: (!dir).then_some(data.len() as u64), time: None };
        let items = [it("dir", true, ""), it(r"dir\sub\a.txt", false, "AAA"), it("report.pdf", false, "new"), it(r"..\evil.txt", false, "x"), it("Dir2/b.txt", false, "B")];
        let paths = incoming_paths(&d, &items);
        assert_eq!(paths, [Some(d.join("dir")), Some(d.join(r"dir\sub\a.txt")), Some(d.join("report (2).pdf")), None, Some(d.join(r"Dir2\b.txt"))]);
        let data = ["", "AAA", "new", "x", "B"];
        let mut open = |i: usize| -> std::io::Result<Box<dyn std::io::Read>> { Ok(Box::new(std::io::Cursor::new(format!("{}trailing", data[i]).into_bytes()))) };
        let p = Progress::new(String::new());
        let e = receive_now(&d, &items, &mut open, &p).unwrap_err();
        assert!(e.contains("1 item(s)") && e.contains("evil"), "{e}");
        assert_eq!(fs::read_to_string(d.join(r"dir\sub\a.txt")).unwrap(), "AAA", "cut at the size the descriptor gives");
        assert_eq!(fs::read_to_string(d.join("report (2).pdf")).unwrap(), "new");
        assert_eq!(fs::read_to_string(d.join("report.pdf")).unwrap(), "old", "nothing is replaced");
        assert_eq!(fs::read_to_string(d.join(r"Dir2\b.txt")).unwrap(), "B");
        assert!(!d.parent().unwrap().join("evil.txt").exists());
        assert_eq!(p.files.load(Relaxed), 3);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_move_keeps_files_that_arrived_after_the_listing() {
        let d = tmp("grown");
        tree(&d);
        let mut entries = vec![];
        walk(&d.join("src"), PathBuf::from("src"), &mut entries, &mut vec![]).unwrap();
        fs::write(d.join("src/a/late.part"), "download").unwrap();
        let grown = remove_listed(&entries, &[]).unwrap();
        assert_eq!(grown, [d.join("src/a")]);
        assert_eq!(fs::read_to_string(d.join("src/a/late.part")).unwrap(), "download");
        assert!(!d.join("src/one.txt").exists() && !d.join("src/a/two.bin").exists() && !d.join("src/a/b").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn sources_with_the_same_name_get_their_own_destination() {
        let d = tmp("same");
        // search results from two folders; names differ only in case, as Windows ignores it
        for (dir, name, text) in [("one", "X.txt", "1"), ("two", "x.txt", "2")] {
            fs::create_dir_all(d.join(dir)).unwrap();
            fs::write(d.join(dir).join(name), text).unwrap();
        }
        fs::create_dir(d.join("dst")).unwrap();
        copy_now(&[d.join("one/X.txt"), d.join("two/x.txt")], &d.join("dst"), false, &Progress::new(String::new())).unwrap();
        assert_eq!(fs::read_to_string(d.join("dst/X.txt")).unwrap(), "1");
        assert_eq!(fs::read_to_string(d.join("dst/x (2).txt")).unwrap(), "2");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_move_keeps_a_source_holding_a_folder_link() {
        let d = tmp("link");
        tree(&d);
        fs::create_dir_all(d.join("target")).unwrap();
        fs::write(d.join("target/kept.txt"), "x").unwrap();
        let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(d.join(r"src\a\junction")).arg(d.join("target")).output().unwrap().status.success();
        assert!(ok, "mklink /J");
        fs::create_dir(d.join("dst")).unwrap();
        let e = copy_now(&[d.join("src")], &d.join("dst"), true, &Progress::new(String::new())).unwrap_err().0;
        assert!(e.contains("kept in place"), "{e}");
        assert!(d.join("dst/src/a/two.bin").is_file() && !d.join("dst/src/a/junction").exists());
        assert!(d.join("src/a/junction/kept.txt").is_file() && d.join("src/one.txt").is_file());
        // a copy and a pack say what they left out
        let e = copy_now(&[d.join("src")], &d.join("dst"), false, &Progress::new(String::new())).unwrap_err().0;
        assert!(e.starts_with("Copied, but") && e.contains("junction"), "{e}");
        let links = zip_now(&[d.join("src")], &d.join("o.zip"), &Progress::new(String::new())).unwrap();
        assert_eq!(links, [d.join(r"src\a\junction")]);
        let _ = fs::remove_dir(d.join("src/a/junction"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_move_with_a_folder_link_keeps_the_source() {
        let d = tmp("movelink");
        tree(&d);
        fs::create_dir_all(d.join("dst")).unwrap();
        fs::create_dir_all(d.join("elsewhere")).unwrap();
        let ok = std::process::Command::new("cmd").creation_flags(0x0800_0000).args(["/c", "mklink", "/J"]).arg(d.join("src").join("a").join("link")).arg(d.join("elsewhere")).output().unwrap().status.success();
        assert!(ok, "mklink /J");
        let failed = copy_now(&[d.join("src")], &d.join("dst"), true, &Progress::new(String::new())).unwrap_err();
        assert!(failed.1, "a partial copy must invalidate older undo entries");
        assert!(d.join("src/one.txt").is_file() && d.join("dst/src/one.txt").is_file());
        let _ = fs::remove_dir(d.join("src/a/link"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn zip_round_trip() {
        let d = tmp("zip");
        tree(&d);
        let z = d.join("out.zip");
        zip_now(&[d.join("src")], &z, &Progress::new(String::new())).unwrap();
        extract_one(&z, &d.join("back")).unwrap();
        assert_eq!(fs::read_to_string(d.join("back/src/one.txt")).unwrap(), "hello");
        assert_eq!(fs::read(d.join("back/src/a/two.bin")).unwrap(), vec![7u8; 300_000]);
        assert!(d.join("back/src/a/b/empty").is_file());
        assert!(extract_one(&d.join("src/one.txt"), &d.join("bad")).is_err(), "not an archive");
        let _ = fs::remove_dir_all(&d);
    }

    /// Our ZIP against an independent implementation, both ways, and against Windows' own tar.
    #[test]
    fn zip_agrees_with_other_implementations() {
        use std::io::{Read, Write};
        let d = tmp("xzip");
        tree(&d);
        let z = d.join("ours.zip");
        zip_now(&[d.join("src")], &z, &Progress::new(String::new())).unwrap();
        let mut a = zip::ZipArchive::new(fs::File::open(&z).unwrap()).unwrap();
        let mut two = vec![];
        a.by_name("src/a/two.bin").unwrap().read_to_end(&mut two).unwrap(); // the crate checks the CRC itself
        assert_eq!(two, vec![7u8; 300_000]);
        assert!(a.by_name("src/a/b/").is_ok() && a.by_name("src/one.txt").is_ok());
        let t = std::process::Command::new("tar").creation_flags(0x0800_0000).arg("-xf").arg(&z).arg("-C").arg(&d).current_dir(&d).status();
        if let Ok(t) = t {
            assert!(t.success(), "tar could not read our zip");
            assert_eq!(fs::read(d.join("src/a/two.bin")).unwrap().len(), 300_000);
        }
        // theirs, with deflate and with stored entries
        let theirs = d.join("theirs.zip");
        let mut w = zip::ZipWriter::new(fs::File::create(&theirs).unwrap());
        let (def, sto) = (zip::write::SimpleFileOptions::default(), zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored));
        w.start_file("a/x.txt", def).unwrap();
        w.write_all(&b"hello hello hello ".repeat(5000)).unwrap();
        w.start_file("raw.bin", sto).unwrap();
        w.write_all(&[1, 2, 3]).unwrap();
        w.add_directory("empty/", def).unwrap();
        w.finish().unwrap();
        extract_one(&theirs, &d.join("theirs")).unwrap();
        assert_eq!(fs::read(d.join("theirs/a/x.txt")).unwrap().len(), 90_000);
        assert_eq!(fs::read(d.join("theirs/raw.bin")).unwrap(), [1, 2, 3]);
        assert!(d.join("theirs/empty").is_dir());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn unpacks_7z() {
        let d = tmp("7z");
        tree(&d);
        let a = d.join("t.7z");
        sevenz_rust2::compress_to_path(d.join("src"), &a).unwrap();
        extract_one(&a, &d.join("back")).unwrap();
        let found: Vec<PathBuf> = {
            let mut v = vec![];
            walk(&d.join("back"), PathBuf::new(), &mut v, &mut vec![]).unwrap();
            v.into_iter().filter(|e| e.2.is_some()).map(|e| e.1).collect()
        };
        assert_eq!(found.len(), 3, "{found:?}");
        let two = found.iter().find(|p| p.ends_with("two.bin")).unwrap();
        assert_eq!(fs::read(d.join("back").join(two)).unwrap(), vec![7u8; 300_000]);
        let p = Progress::new(String::new());
        extract_with(&a, &d.join("counted"), &p).unwrap();
        assert_eq!((p.bytes.load(Relaxed), p.total_bytes.load(Relaxed)), (300_005, 300_005));
        let p = Progress::new(String::new());
        p.cancel.store(true, Relaxed);
        assert!(extract_with(&a, &d.join("stopped"), &p).is_err(), "Esc stops it");
        let _ = fs::remove_dir_all(&d);
    }

    /// By hand, on real data: `set RX_LIVE=<folder>` then `cargo test -p rust-explorer --release live_zip -- --ignored --nocapture`.
    /// Packs the folder with our engine, unpacks it with Windows' tar, PowerShell's Expand-Archive and our own, and compares every file.
    #[test]
    #[ignore]
    fn live_zip() {
        let Some(src) = std::env::var_os("RX_LIVE").map(PathBuf::from) else { return };
        let d = tmp("live");
        let z = d.join("live.zip");
        let t = Instant::now();
        zip_now(std::slice::from_ref(&src), &z, &Progress::new(String::new())).unwrap();
        let mut files = vec![];
        walk(&src, PathBuf::new(), &mut files, &mut vec![]).unwrap();
        let raw: u64 = files.iter().filter_map(|e| e.2).sum();
        println!("LIVE packed {} files, {} -> {} bytes in {:?}", files.iter().filter(|e| e.2.is_some()).count(), raw, fs::metadata(&z).unwrap().len(), t.elapsed());
        let name = src.file_name().unwrap();
        let (a, b, c) = (d.join("tar"), d.join("ps"), d.join("ours"));
        for o in [&a, &b] {
            fs::create_dir_all(o).unwrap();
        }
        let t = Instant::now();
        assert!(std::process::Command::new("tar").creation_flags(0x0800_0000).arg("-xf").arg(&z).arg("-C").arg(&a).status().unwrap().success());
        println!("LIVE tar unpacked in {:?}", t.elapsed());
        let t = Instant::now();
        let ps = std::process::Command::new("powershell").creation_flags(0x0800_0000).args(["-NoProfile", "-Command", &format!("Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force", z.display(), b.display())]).status().unwrap();
        println!("LIVE Expand-Archive {} in {:?}", ps.success(), t.elapsed());
        assert!(ps.success());
        let t = Instant::now();
        extract_one(&z, &c).unwrap();
        println!("LIVE ours unpacked in {:?}", t.elapsed());
        let mut bad = 0;
        for (path, rel, size) in &files {
            if size.is_none() {
                continue;
            }
            let want = fs::read(path).unwrap();
            for root in [&a, &b, &c] {
                let got = fs::read(root.join(name).join(rel.strip_prefix(name).unwrap_or(rel)));
                let got = got.or_else(|_| fs::read(root.join(rel)));
                if got.as_deref().ok() != Some(&want[..]) {
                    bad += 1;
                    println!("LIVE MISMATCH {} in {}", rel.display(), root.display());
                }
            }
        }
        println!("LIVE compared {} files x 3 unpackers, {bad} mismatches", files.iter().filter(|e| e.2.is_some()).count());
        let _ = fs::remove_dir_all(&d);
        assert_eq!(bad, 0);
    }

    /// Old path (IFileOperation, Explorer's engine) against ours on the same data. By hand:
    /// `set RX_BENCH=<empty dir on the disk to test>` and `cargo test -p rust-explorer --release bench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench() {
        let Some(root) = std::env::var_os("RX_BENCH").map(PathBuf::from) else { return };
        let small = root.join("small");
        fs::create_dir_all(&small).unwrap();
        for i in 0..5000 {
            fs::write(small.join(format!("f{i}.bin")), vec![(i % 251) as u8; 4096 + (i * 37) % 60_000]).unwrap();
        }
        let big = root.join("big");
        fs::create_dir_all(&big).unwrap();
        let chunk: Vec<u8> = (0..1u32 << 20).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        let mut f = fs::File::create(big.join("1gb.bin")).unwrap();
        for _ in 0..1024 {
            std::io::Write::write_all(&mut f, &chunk).unwrap();
        }
        drop(f);
        super::super::sh::init();
        for src in [&small, &big] {
            let dst_old = root.join("out-old");
            let dst_new = root.join("out-new");
            let _ = fs::remove_dir_all(&dst_old);
            let _ = fs::remove_dir_all(&dst_new);
            fs::create_dir_all(&dst_old).unwrap();
            fs::create_dir_all(&dst_new).unwrap();
            let t = Instant::now();
            assert!(matches!(super::super::sh::fileop(std::ptr::null_mut(), super::super::sh::Op::Copy, std::slice::from_ref(src), &dst_old), super::super::sh::Outcome::Done));
            let old = t.elapsed();
            let t = Instant::now();
            copy_now(std::slice::from_ref(src), &dst_new, false, &Progress::new(String::new())).unwrap();
            let new = t.elapsed();
            println!("BENCH copy {}: IFileOperation {:.2} s, ours {:.2} s", src.file_name().unwrap().to_string_lossy(), old.as_secs_f64(), new.as_secs_f64());
        }
        let t = Instant::now();
        zip_now(std::slice::from_ref(&small), &root.join("ours.zip"), &Progress::new(String::new())).unwrap();
        println!("BENCH zip small: ours {:.2} s", t.elapsed().as_secs_f64());
    }

    #[test]
    fn volumes_and_names() {
        assert!(same_volume(Path::new(r"C:\a"), Path::new(r"c:\b\c")));
        assert!(!same_volume(Path::new(r"C:\a"), Path::new(r"D:\a")));
        assert_eq!(zip_name(Path::new(r"a\b\c.txt")), "a/b/c.txt");
        assert!(is_archive(Path::new("x.ZIP")) && is_archive(Path::new("y.7z")) && !is_archive(Path::new("z.rar")));
    }

    #[test]
    fn drive_slot_and_seek_cache() {
        assert_eq!(drive_slot(Path::new(r"C:\Windows")), Some(2));
        assert_eq!(drive_slot(Path::new(r"d:\Games")), Some(3));
        assert_eq!(drive_slot(Path::new(r"\\?\E:\data")), Some(4));
        assert_eq!(drive_slot(Path::new(r"\\server\share\file")), None);
        assert_eq!(drive_slot(Path::new(r"relative\path")), None);
        SEEK_CACHE[3].store(2, Relaxed);
        assert!(seek_penalty(Path::new(r"D:\Games")));
        clear_seek_cache();
        assert_eq!(SEEK_CACHE[3].load(Relaxed), 0);
    }
}
