//! The file manager on the render bench (tools/render-bench), with `ARASAKA_BENCH` set:
//!   rust-explorer --snapshot <dir>
//! writes a folder of the bench's files with one row chosen, the same window narrow, an empty folder, then the recycle
//! bin full and empty. The files are made in the sandbox's LOCALAPPDATA and shown under a fixed home, the drives and the
//! bin's items are fixed. Not drawing code.
#![allow(unsafe_op_in_unsafe_fn)] // Win32 calls throughout, as in main.rs
use super::*;
use std::{os::windows::fs::OpenOptionsExt, path::Path, time::{Duration, SystemTime}};

const HOME: &str = r"C:\Users\Arasaka";
/// 2026-11-02 09:30 UTC: every file is that old, so no date reads "today".
const WHEN: u64 = 1_793_611_800;
const GB: u64 = 1 << 30;
/// Narrow enough to fold the left pane away.
const NARROW: i32 = 720;

/// Folders first, then files and their sizes.
const DIRS: [&str; 2] = ["Contrats", "Photos 2026"];
const FILES: [(&str, u64); 6] = [
    ("Arasaka - rapport trimestriel.pdf", 1_248_311),
    ("budget-2027.xlsx", 48_204),
    ("notes.txt", 3_112),
    ("Night City - plan des quartiers, version annotée pour la réunion du conseil de sécurité.png", 2_412_090),
    ("sauvegarde.zip", 10_485_760),
    ("README.md", 812),
];

/// The sandbox's folders, which the window shows under the fixed home: the left pane's Home on the bench, wherever
/// the bench writes.
pub fn root() -> PathBuf {
    PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Bench")
}

/// `p` as the window shows it: the sandbox's folders under the fixed home.
pub fn shown(p: &Path) -> PathBuf {
    match p.strip_prefix(root()) {
        Ok(rest) if winrust_common::bench::on() => Path::new(HOME).join(rest),
        _ => p.to_path_buf(),
    }
}

/// The drives the left pane lists on the bench: a roomy system disk and a nearly full one.
pub fn drives() -> Vec<(String, u64, u64)> {
    vec![(format!("{} (C:)", t!("Локальный диск", "Local Disk", fr: "Disque local", ja: "ローカル ディスク", pt: "Disco local", zh: "本地磁盘")), 182 * GB, 476 * GB), ("Data (D:)".into(), 84 * GB, 931 * GB)]
}

/// The bin's items on the bench.
pub fn bin_items() -> Vec<recycle::Item> {
    let at = |days: u64| (WHEN - days * 86_400 + 11_644_473_600) * 10_000_000;
    [(r"Documents\brouillon.docx", 18_400, 1, false), (r"Desktop\capture 2026-10-30.png", 912_004, 3, false), (r"Downloads\pilotes", 48_300_000, 4, true), (r"Documents\Une très longue note de réunion qui ne tient pas dans sa colonne.txt", 2_048, 9, false)]
        .into_iter()
        .map(|(p, size, days, dir)| recycle::Item { info: PathBuf::new(), data: PathBuf::new(), orig: Path::new(HOME).join(p), size, deleted: at(days), dir, icon: -1 })
        .collect()
}

fn stamp(p: &Path) {
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(WHEN);
    if let Ok(f) = fs::OpenOptions::new().write(true).custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS).open(p) {
        let _ = f.set_modified(t);
    }
}

/// The bench's folder and an empty one beside it.
fn make() -> (PathBuf, PathBuf) {
    let (dir, empty) = (root().join("Projets"), root().join("Vide"));
    let _ = fs::create_dir_all(&empty);
    for d in DIRS {
        let _ = fs::create_dir_all(dir.join(d));
        let _ = fs::write(dir.join(d).join("a.txt"), "x");
        stamp(&dir.join(d).join("a.txt"));
        stamp(&dir.join(d));
    }
    for (name, size) in FILES {
        if let Ok(f) = fs::File::create(dir.join(name)) {
            let _ = f.set_len(size);
        }
        stamp(&dir.join(name));
    }
    stamp(&dir);
    stamp(&empty);
    (dir, empty)
}

fn settle() {
    winrust_common::bench::settle(Duration::from_millis(400), Duration::from_secs(8));
}

unsafe fn resize(h: HWND, w: i32) {
    let mut r: RECT = std::mem::zeroed();
    GetWindowRect(h, &mut r);
    SetWindowPos(h, ptr::null_mut(), 0, 0, w, r.bottom - r.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    settle();
}

/// The whole run: the main window `h`, hidden, then the bin.
pub unsafe fn shoot(h: HWND, out: &str) {
    let (dir, empty) = make();
    winrust_common::bench::lay_out(h);
    load(h, dir);
    settle();
    let list = ST.with_borrow(|st| st.list);
    let mut chosen: LVITEMW = std::mem::zeroed();
    (chosen.stateMask, chosen.state) = (LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    put(list, LVM_SETITEMSTATE, 2, &chosen as *const _ as isize);
    settle();
    winrust_common::bench::shoot(h, out, "explorer-folder");
    let mut r: RECT = std::mem::zeroed();
    GetWindowRect(h, &mut r);
    resize(h, ui::sc(NARROW));
    winrust_common::bench::shoot(h, out, "explorer-narrow");
    resize(h, r.right - r.left);
    load(h, empty);
    settle();
    winrust_common::bench::shoot(h, out, "explorer-empty");
    recycle::run();
}
