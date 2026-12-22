//! The explorer's Arasaka side: its derived field colour and the dock and app groups of arasaka-shell. The face, the
//! French and the cut corner come from `winrust_common::look`.
use winrust_common::{arasaka, style::{self, Pal, mix}};
pub use winrust_common::look::{load_fonts, tr, ui_face};

/// Inset boxes: the address pill, the search box.
pub fn field() -> u32 { mix(pal().bg, pal().text, crate::ui::dims().field) }

pub fn pal() -> &'static Pal { style::pal() }

/// A file the dock or a group can start.
pub fn launchable(p: &std::path::Path) -> bool {
    p.is_file() && p.extension().is_some_and(|e| ["exe", "lnk", "url", "appref-ms", "bat", "cmd"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// What a shortcut points at, for the dock to tell the program's windows apart.
fn lnk_target(p: &std::path::Path) -> Option<std::path::PathBuf> {
    use windows::{Win32::{Storage::FileSystem::WIN32_FIND_DATAW, System::Com::*, UI::Shell::*}, core::{HSTRING, Interface}};
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(p.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 260];
        link.GetPath(&mut buf, std::ptr::null_mut::<WIN32_FIND_DATAW>(), 0).ok()?;
        let s = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
        (!s.is_empty()).then(|| s.into())
    }
}

/// Adds `p` to arasaka-shell's dock (`dock.txt`), which picks the change up by itself.
pub fn pin_to_dock(p: &std::path::Path) -> std::io::Result<()> {
    let file = arasaka::dir().join("dock.txt");
    let mut text = arasaka::read_for_change(&file)?;
    let target = p.to_string_lossy();
    if text.lines().any(|l| l.split('|').nth(1).is_some_and(|t| t.trim().eq_ignore_ascii_case(&target))) {
        return Ok(());
    }
    let is_lnk = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
    let program = if is_lnk { lnk_target(p) } else { Some(p.to_path_buf()) };
    let process = program.filter(|t| t.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))).and_then(|t| t.file_stem().map(|s| s.to_string_lossy().into_owned())).unwrap_or_default();
    let name = p.file_stem().unwrap_or_default().to_string_lossy().replace('|', " ");
    if !text.is_empty() && !text.ends_with('\n') {
        text.push_str("\r\n");
    }
    text.push_str(&format!("{name}|{target}|{process}\r\n"));
    arasaka::write_whole(&file, &text)
}

/// The app groups: the folders of `Apps`, by their order number, labelled without it.
pub fn groups() -> Vec<(String, std::path::PathBuf)> {
    let mut dirs: Vec<std::path::PathBuf> = std::fs::read_dir(arasaka::dir().join("Apps")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort_by_key(|d| d.to_string_lossy().to_lowercase());
    dirs.into_iter().map(|d| (d.file_name().unwrap_or_default().to_string_lossy().trim_start_matches(|c: char| c.is_ascii_digit()).trim_start().to_string(), d)).collect()
}

/// Puts `p` in a group: a shortcut or web link is copied, anything else gets a new shortcut.
pub fn add_to_group(p: &std::path::Path, group: &std::path::Path) -> windows::core::Result<()> {
    use windows::{Win32::{System::Com::*, UI::Shell::*}, core::{HSTRING, Interface}};
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url")) {
        let to = crate::jobs::free_name(group, &p.file_name().unwrap_or_default().to_string_lossy(), false);
        return std::fs::copy(p, to).map(|_| ()).map_err(|e| windows::core::Error::new(windows::core::HRESULT(e.raw_os_error().unwrap_or(1)), e.to_string()));
    }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(p.as_os_str()))?;
        if let Some(dir) = p.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        let to = crate::jobs::free_name(group, &format!("{}.lnk", p.file_stem().unwrap_or_default().to_string_lossy()), false);
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(to.as_os_str()), true)
    }
}
