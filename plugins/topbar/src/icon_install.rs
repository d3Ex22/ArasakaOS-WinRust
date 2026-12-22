//! Installs an icon set of the catalogue (`winrust_common::icon_sets`) on request: downloads its pinned npm tarball over
//! HTTPS, checks its integrity hash, name and version, and keeps only the mapped SVGs and the LICENSE. Runs on a thread
//! of its own; the settings window shows its state.
use sha2::{Digest, Sha512};
use std::{
    io::{self, Read},
    path::Path,
    sync::Mutex,
};
use winrust_common::icon_sets::{Json, NAMES, Set};

const MAX_DOWNLOAD: usize = 100 << 20;
/// The tarball unpacked: Lucide's, the largest, is 60 MB.
const MAX_UNPACKED: u64 = 512 << 20;
const MAX_ICON: u64 = 1 << 20;

const MIT: &str = "Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the \"Software\"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:\r\n\r\nThe above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.\r\n\r\nTHE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.\r\n";

#[derive(Clone, PartialEq)]
pub enum State {
    Missing,
    Installed,
    /// Downloading, in percent.
    Busy(u8),
    Failed(String),
}

static STATES: Mutex<Vec<(String, State)>> = Mutex::new(Vec::new());

/// A set's state; the disk is looked at once per set, the window paints often.
pub fn state(set: &Set) -> State {
    let mut all = STATES.lock().unwrap();
    if let Some(s) = all.iter().find(|s| s.0 == set.id) {
        return s.1.clone();
    }
    let st = if set.installed() { State::Installed } else { State::Missing };
    all.push((set.id.clone(), st.clone()));
    st
}

fn set_state(id: &str, st: State) {
    let mut all = STATES.lock().unwrap();
    all.retain(|s| s.0 != id);
    all.push((id.to_string(), st));
}

/// Installs `set` on a thread of its own; `repaint` runs on that thread at every change of state.
pub fn install(set: &'static Set, repaint: impl Fn() + Send + 'static) {
    if matches!(state(set), State::Busy(_)) {
        return;
    }
    set_state(&set.id, State::Busy(0));
    std::thread::spawn(move || {
        let shown = std::cell::Cell::new(0);
        let r = run(set, &|pct| {
            if pct != shown.replace(pct) {
                set_state(&set.id, State::Busy(pct));
                repaint();
            }
        });
        set_state(&set.id, r.map_or_else(State::Failed, |_| State::Installed));
        repaint();
    });
}

/// Sends an installed set to the Recycle Bin.
pub fn remove(set: &Set) {
    use windows_sys::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW};
    let from: Vec<u16> = set.folder().as_os_str().to_string_lossy().encode_utf16().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: from.as_ptr(), fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16, ..unsafe { std::mem::zeroed() } };
    let st = match unsafe { SHFileOperationW(&mut op) } {
        0 if op.fAnyOperationsAborted == 0 => State::Missing,
        e => State::Failed(format!("Recycle Bin error {e}")),
    };
    set_state(&set.id, st);
}

fn run(set: &Set, progress: &dyn Fn(u8)) -> Result<(), String> {
    let archive = download(&set.url, progress)?;
    check_integrity(&archive, &set.integrity)?;
    let root = winrust_common::icon_sets::root();
    for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        if stale(&e.file_name().to_string_lossy(), alive) {
            let _ = std::fs::remove_dir_all(e.path()); // staging folders are ours and never shown
        }
    }
    let part = root.join(format!("{}.{}.part", set.id, std::process::id()));
    if part.exists() {
        std::fs::remove_dir_all(&part).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(&part).map_err(|e| e.to_string())?;
    let r = extract(set, &archive, &part).and_then(|()| put_in_place(&part, &set.folder(), winrust_common::groups::recycle));
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&part);
    }
    r
}

/// Moves the staged set to `folder`. A folder already there, such as an install left without its LICENSE, was visible as
/// a set: it goes to `discard`, the Recycle Bin, first.
fn put_in_place(part: &Path, folder: &Path, discard: impl FnOnce(&Path) -> io::Result<()>) -> Result<(), String> {
    if folder.exists() {
        discard(folder).map_err(|e| format!("old folder: {e}"))?;
    }
    std::fs::rename(part, folder).map_err(|e| e.to_string())
}

/// A staging folder `<id>.<pid>.part` whose process is gone; one without a pid is stale too.
fn stale(name: &str, alive: impl Fn(u32) -> bool) -> bool {
    name.strip_suffix(".part").is_some_and(|stem| stem.rsplit_once('.').and_then(|(_, pid)| pid.parse().ok()).is_none_or(|pid| !alive(pid)))
}

fn alive(pid: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError, STILL_ACTIVE},
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0;
        let live = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE as u32;
        CloseHandle(h);
        live
    }
}

/// The npm package a registry tarball URL names: `https://registry.npmjs.org/@scope/name/-/name-1.0.0.tgz`.
fn npm_name(url: &str) -> Option<&str> {
    let path = url.strip_prefix("https://registry.npmjs.org/")?;
    Some(&path[..path.find("/-/")?])
}

fn check_integrity(data: &[u8], integrity: &str) -> Result<(), String> {
    if integrity.is_empty() {
        return Err("no integrity hash".into());
    }
    let want = integrity.strip_prefix("sha512-").ok_or("unknown integrity hash")?;
    (base64(&Sha512::digest(data)) == want).then_some(()).ok_or_else(|| "integrity check failed".to_string())
}

fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = c.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= c.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Writes the mapped icons as `<name>.svg` and the LICENSE into `to`, checking the package's name and version.
fn extract(set: &Set, archive: &[u8], to: &Path) -> Result<(), String> {
    let wanted: Vec<(String, &str)> = NAMES.iter().filter_map(|&n| Some((format!("{}/{}", set.dir, set.source(n)?), n))).collect();
    let (mut package, mut license, mut found) = (None, None, 0);
    let gz = flate2::read::GzDecoder::new(archive).take(MAX_UNPACKED);
    tar_files(gz, |path, file| {
        let names: Vec<&str> = wanted.iter().filter(|w| w.0 == path).map(|w| w.1).collect();
        let licence_file = path.strip_prefix("package/").is_some_and(|f| !f.contains('/') && (f.to_ascii_lowercase().starts_with("license") || f.to_ascii_lowercase().starts_with("licence")));
        if names.is_empty() && !licence_file && path != "package/package.json" {
            return Ok(());
        }
        let mut text = String::new();
        file.take(MAX_ICON).read_to_string(&mut text)?;
        if path == "package/package.json" {
            package = Some(text);
        } else if licence_file {
            license = Some(text);
        } else {
            for n in names {
                std::fs::write(to.join(format!("{n}.svg")), &text)?;
                found += 1;
            }
        }
        Ok(())
    })
    .map_err(|e| format!("archive: {e}"))?;
    let package = package.as_deref().and_then(Json::parse).ok_or("no package.json")?;
    let field = |k: &str| package.get(k).and_then(Json::str);
    if npm_name(&set.url).is_some_and(|n| field("name") != Some(n)) || field("version") != Some(&set.version) {
        return Err("unexpected package".into());
    }
    if found == 0 {
        return Err("no icon found".into());
    }
    let license = match (license, &set.copyright) {
        (Some(l), _) => l,
        (None, Some(c)) if set.license == "MIT" => format!("MIT License\r\n\r\n{c}\r\n\r\n{MIT}"),
        _ => return Err("no license".into()),
    };
    std::fs::write(to.join("LICENSE"), license).map_err(|e| e.to_string())
}

/// A path inside a tarball, kept only when it stays inside: no absolute path, drive, `..` or empty part.
fn safe_path(raw: &str) -> Option<String> {
    let p = raw.replace('\\', "/");
    let p = p.strip_prefix("./").unwrap_or(&p);
    let parts: Vec<&str> = p.trim_end_matches('/').split('/').collect();
    let bad = p.starts_with('/') || p.contains(':') || parts.iter().any(|s| s.is_empty() || *s == "." || *s == "..");
    (!bad).then(|| parts.join("/"))
}

/// Calls `f` with the path and the content of every regular file of a tar stream (ustar, with PAX and GNU long names).
/// A path that would leave the archive's folder stops the read.
fn tar_files(mut r: impl Read, mut f: impl FnMut(&str, &mut dyn Read) -> io::Result<()>) -> io::Result<()> {
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
    let mut long: Option<String> = None;
    loop {
        let mut h = [0u8; 512];
        r.read_exact(&mut h)?;
        if h.iter().all(|&b| b == 0) {
            return Ok(());
        }
        let field = |a: usize, b: usize| String::from_utf8_lossy(&h[a..b]).trim_end_matches('\0').to_string();
        let size = u64::from_str_radix(field(124, 136).trim_matches([' ', '\0']), 8).map_err(|_| bad("bad size"))?;
        let mut body = (&mut r).take(size);
        match h[156] {
            b'x' | b'L' => {
                let mut text = String::new();
                (&mut body).take(64 << 10).read_to_string(&mut text)?;
                long = if h[156] == b'L' { Some(text.trim_end_matches('\0').to_string()) } else { pax_path(&text) };
            }
            b'0' | 0 => {
                let name = long.take().unwrap_or_else(|| match field(257, 262).as_str() {
                    "ustar" if h[345] != 0 => format!("{}/{}", field(345, 500), field(0, 100)),
                    _ => field(0, 100),
                });
                f(&safe_path(&name).ok_or_else(|| bad("unsafe path"))?, &mut body)?;
            }
            _ => long = None,
        }
        io::copy(&mut body, &mut io::sink())?;
        io::copy(&mut (&mut r).take((512 - size % 512) % 512), &mut io::sink())?;
    }
}

/// The `path` record of a PAX header: lines of `<length> <key>=<value>`.
fn pax_path(text: &str) -> Option<String> {
    text.lines().find_map(|l| l.split_once(' ')?.1.strip_prefix("path=").map(str::to_string))
}

/// The body of an HTTPS GET, at most `MAX_DOWNLOAD` bytes; `progress` gets the percentage when the size is known.
fn download(url: &str, progress: &dyn Fn(u8)) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Networking::WinHttp::*;
    let rest = url.strip_prefix("https://").ok_or("not https")?;
    let (host, path) = rest.split_at(rest.find('/').ok_or("bad url")?);
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
    let ok = |h: *mut core::ffi::c_void| if h.is_null() { Err(format!("network error {}", io::Error::last_os_error())) } else { Ok(Handle(h)) };
    unsafe {
        let session = ok(WinHttpOpen(w("ArasakaOS").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0))?;
        let conn = ok(WinHttpConnect(session.0, w(host).as_ptr(), 443, 0))?;
        let req = ok(WinHttpOpenRequest(conn.0, w("GET").as_ptr(), w(path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        if WinHttpSendRequest(req.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(req.0, std::ptr::null_mut()) == 0 {
            return Err(format!("network error {}", io::Error::last_os_error()));
        }
        let number = |what: u32| {
            let (mut v, mut len) = (0u32, 4u32);
            (WinHttpQueryHeaders(req.0, what | WINHTTP_QUERY_FLAG_NUMBER, std::ptr::null(), (&raw mut v).cast(), &mut len, std::ptr::null_mut()) != 0).then_some(v)
        };
        if number(WINHTTP_QUERY_STATUS_CODE) != Some(200) {
            return Err(format!("HTTP {}", number(WINHTTP_QUERY_STATUS_CODE).unwrap_or(0)));
        }
        let total = number(WINHTTP_QUERY_CONTENT_LENGTH).filter(|&n| n > 0).map(|n| n as usize);
        if total.is_some_and(|n| n > MAX_DOWNLOAD) {
            return Err("archive too large".into());
        }
        let mut out = Vec::with_capacity(total.unwrap_or(0));
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let mut read = 0u32;
            if WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read) == 0 {
                return Err(format!("network error {}", io::Error::last_os_error()));
            }
            if read == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buf[..read as usize]);
            if out.len() > MAX_DOWNLOAD {
                return Err("archive too large".into());
            }
            if let Some(t) = total {
                progress((out.len() * 100 / t).min(100) as u8);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(name: &str, kind: u8, size: usize) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
        h[156] = kind;
        h[257..262].copy_from_slice(b"ustar");
        h
    }

    fn entry(name: &str, kind: u8, body: &[u8]) -> Vec<u8> {
        let mut e = header(name, kind, body.len());
        e.extend_from_slice(body);
        e.resize(e.len().div_ceil(512) * 512, 0);
        e
    }

    fn files(tar: &[u8]) -> io::Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        tar_files(tar, |p, r| {
            let mut s = String::new();
            r.read_to_string(&mut s)?;
            out.push((p.to_string(), s));
            Ok(())
        })?;
        Ok(out)
    }

    #[test]
    fn archive_paths_stay_inside() {
        assert_eq!(safe_path("package/icons/a.svg").as_deref(), Some("package/icons/a.svg"));
        assert_eq!(safe_path("./package/a.svg").as_deref(), Some("package/a.svg"));
        for bad in ["/etc/passwd", "../a.svg", "package/../../a", "C:/Windows/a", "package//a", "package/./a", "\\\\server\\a", "package\\..\\a"] {
            assert_eq!(safe_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn tar_reads_files_long_names_and_stops_at_unsafe_paths() {
        let long = format!("package/{}/x.svg", "d".repeat(120));
        let mut tar = [entry("package/a.svg", b'0', b"<svg/>"), entry("package/dir", b'5', b""), entry("././@PaxHeader", b'x', format!("30 path={long}\n").as_bytes()), entry("short", b'0', b"long one")].concat();
        tar.extend_from_slice(&[0u8; 1024]);
        assert_eq!(files(&tar).unwrap(), vec![("package/a.svg".into(), "<svg/>".into()), (long, "long one".into())]);
        let evil = [entry("package/a.svg", b'0', b"1"), entry("../evil.txt", b'0', b"2"), vec![0; 1024]].concat();
        assert!(files(&evil).is_err());
        assert!(files(&tar[..700]).is_err()); // cut short
    }

    #[test]
    fn only_a_dead_process_staging_folder_is_stale() {
        let alive = |pid| pid == 7;
        assert!(!stale("lucide.7.part", alive));
        assert!(stale("lucide.8.part", alive));
        assert!(stale("lucide.part", alive));
        assert!(!stale("lucide", alive) && !stale("tabler.8", alive));
        assert!(super::alive(std::process::id()));
    }

    #[test]
    fn a_broken_install_is_replaced() {
        let dir = std::env::temp_dir().join(format!("icon_install_test.{}", std::process::id()));
        let (part, folder) = (dir.join("set.1.part"), dir.join("set"));
        for (d, f) in [(&part, "LICENSE"), (&folder, "old.svg")] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join(f), "x").unwrap();
        }
        put_in_place(&part, &folder, |p| std::fs::remove_dir_all(p)).unwrap();
        assert!(folder.join("LICENSE").is_file() && !folder.join("old.svg").exists() && !part.exists());
        std::fs::create_dir_all(&part).unwrap();
        assert!(put_in_place(&part, &folder, |_| Err(io::Error::other("locked"))).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn integrity_and_package_names() {
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"M"), "TQ==");
        let hash = format!("sha512-{}", base64(&Sha512::digest(b"tgz")));
        assert!(check_integrity(b"tgz", &hash).is_ok());
        assert!(check_integrity(b"tgZ", &hash).is_err());
        assert!(check_integrity(b"tgz", "").is_err());
        assert!(check_integrity(b"tgz", "sha1-abc").is_err());
        assert_eq!(npm_name("https://registry.npmjs.org/@tabler/icons/-/icons-3.57.0.tgz"), Some("@tabler/icons"));
        assert_eq!(npm_name("https://registry.npmjs.org/iconoir/-/iconoir-7.12.2.tgz"), Some("iconoir"));
        assert_eq!(npm_name("https://github.com/x/y/releases/download/v1/y.zip"), None);
    }
}
