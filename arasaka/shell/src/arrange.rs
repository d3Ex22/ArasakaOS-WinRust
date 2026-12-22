//! What a right click on the rail offers beyond opening an app: new, renamed, hidden and deleted groups and
//! shortcuts, and the small window a name is typed in. Deletions ask for a second click and go to the Recycle Bin.
use crate::{
    bar::{BODY, FONT, solid},
    groups::{self, Group, OTHER},
    lang,
    skin::Skin,
};
use arasaka_ui::{DWRITE_FONT_WEIGHT_NORMAL, Dc, Gpu, Surface, Unfold, rect, rgba};
use winrust_common::theme::{self, Element, Slot};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::Once,
};
use windows::{
    Win32::{
        Foundation::{HGLOBAL, HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
        Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC},
        System::{
            DataExchange::{CloseClipboard, GetClipboardData, GetClipboardOwner, OpenClipboard},
            LibraryLoader::GetModuleHandleW,
            Memory::{GlobalLock, GlobalUnlock},
        },
        UI::{HiDpi::GetDpiForSystem, WindowsAndMessaging::*},
    },
    core::{Result, w},
};

#[derive(Clone, Copy)]
pub enum Act {
    NewGroup,
    Rename,
    Hide,
    Unhide,
    ShowGroups,
    Delete,
    Confirm,
}

/// A menu row: its label, whether it warns, and what it does.
pub type Row = (String, bool, Act);

/// A group button's menu: its title, its rows and the entry they act on, which holds the group's folder and, a line
/// each, the entries taken off its menu.
pub fn group_menu(g: &Group) -> (String, Vec<Row>, String) {
    let own = g.name != OTHER;
    let mut rows = vec![(lang::tr(lang::NEW_GROUP).to_string(), false, Act::NewGroup)];
    if own {
        rows.push((lang::tr(lang::RENAME).into(), false, Act::Rename));
        rows.push((lang::tr(lang::HIDE_GROUP).into(), false, Act::Hide));
    }
    if !g.hidden.is_empty() {
        rows.push((lang::fill(lang::UNHIDE, g.hidden.len()), false, Act::Unhide));
    }
    let hidden = groups::hidden_groups(&groups::apps()).len();
    if hidden > 0 {
        rows.push((lang::fill(lang::SHOW_GROUPS, hidden), false, Act::ShowGroups));
    }
    if own {
        rows.push((lang::tr(lang::DELETE_GROUP).into(), true, Act::Delete));
    }
    let entry = std::iter::once(g.dir.to_string_lossy()).chain(g.hidden.iter().map(Into::into)).collect::<Vec<_>>().join("\n");
    (g.name.clone(), rows, format!("group:{entry}"))
}

/// The rows an app of the rail's menu adds to the usual ones; it acts on the entry `app:<path>`.
pub fn app_rows(path: &Path) -> Vec<Row> {
    let mut rows = Vec::new();
    if path.is_file() {
        rows.push((lang::tr(lang::NEW_GROUP_WITH).to_string(), false, Act::NewGroup));
    }
    if groups::shortcut(path) {
        rows.push((lang::tr(lang::RENAME).into(), false, Act::Rename));
        rows.push((lang::tr(lang::DELETE_SHORTCUT).into(), true, Act::Delete));
    }
    rows
}

/// Runs a row picked on `entry`. A deletion only asks first: the menu returned holds the row that confirms it.
pub fn act(gpu: &Gpu, a: Act, entry: &str) -> Option<(String, Vec<Row>, String)> {
    let (kind, rest) = entry.split_once(':')?;
    let mut lines = rest.split('\n');
    let path = PathBuf::from(lines.next()?);
    let group = kind == "group";
    let name = if group { groups::label(&path.file_name()?.to_string_lossy()).to_string() } else { path.file_stem()?.to_string_lossy().into_owned() };
    let apps = groups::apps();
    let done = match a {
        Act::Delete => return Some((name, vec![(lang::tr(lang::TO_BIN).to_string(), true, Act::Confirm)], entry.to_string())),
        Act::Confirm => groups::delete(&apps, &path),
        Act::Hide => groups::set_hidden(Some(&path), &[]),
        Act::Unhide => groups::set_hidden(None, &lines.map(str::to_string).collect::<Vec<_>>()),
        Act::ShowGroups => groups::set_hidden(None, &groups::hidden_groups(&apps)),
        Act::Rename if group => return ask(gpu, lang::tr(lang::RENAME), &name, move |n| groups::rename_group(&apps, &path, n).map(drop)),
        Act::Rename => return ask(gpu, lang::tr(lang::RENAME), &name, move |n| groups::rename_item(&apps, &path, n).map(drop)),
        Act::NewGroup if group => return ask(gpu, lang::tr(lang::NEW_GROUP), "", move |n| groups::create_group(&apps, n).map(drop)),
        Act::NewGroup => return ask(gpu, lang::tr(lang::NEW_GROUP_WITH), &name, move |n| groups::create_group_with(&apps, n, &path)),
    };
    match done {
        Ok(()) => groups::reload(),
        Err(_) => refuse(),
    }
    None
}

/// The sound of an action Windows turned down.
pub fn refuse() {
    unsafe {
        let _ = PlaySoundW(w!("SystemHand"), None, SND_ALIAS | SND_ASYNC);
    }
}

/// The name window: a title, the name typed and, after a refused name, a line saying so.
struct Prompt {
    win: HWND,
    surface: Surface,
    title: String,
    text: String,
    /// The whole name is selected, as the window opens: typing replaces it.
    all: bool,
    scale: f32,
    refused: bool,
    apply: Box<dyn FnMut(&str) -> std::io::Result<()>>,
    /// The window in front before the prompt took the focus.
    prev: HWND,
}

thread_local! {
    static PROMPT: RefCell<Option<Prompt>> = const { RefCell::new(None) };
}

/// The prompt's sizes, in the menus' look.
fn dims() -> theme::PromptDims {
    theme::of(Element::Menus).prompt()
}

/// Opens the name window at the pointer with `text` selected; Enter hands the name to `apply`, which the window
/// outlives when it fails. Escape or a click elsewhere cancels.
fn ask(gpu: &Gpu, title: &str, text: &str, apply: impl FnMut(&str) -> std::io::Result<()> + 'static) -> Option<(String, Vec<Row>, String)> {
    close();
    if open(gpu, title, text, Box::new(apply)).is_err() {
        close();
    }
    None
}

fn open(gpu: &Gpu, title: &str, text: &str, apply: Box<dyn FnMut(&str) -> std::io::Result<()>>) -> Result<()> {
    static CLASS: Once = Once::new();
    unsafe {
        let inst = GetModuleHandleW(None)?;
        CLASS.call_once(|| {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("ArasakaPrompt"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        });
        let (scale, d) = (GetDpiForSystem() as f32 / USER_DEFAULT_SCREEN_DPI as f32, dims());
        let (w, h) = ((d.width * scale).round() as i32, (d.height * scale).round() as i32);
        let Some(at) = crate::cursor() else { return Ok(()) };
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut mi);
        let r = mi.rcWork;
        let (x, y) = ((at.x - w / 2).clamp(r.left, (r.right - w).max(r.left)), (at.y - h / 2).clamp(r.top, (r.bottom - h).max(r.top)));
        let win = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ArasakaPrompt"), &windows::core::HSTRING::from(title), WS_POPUP, x, y, w, h, None, None, Some(inst.into()), None)?;
        let surface = gpu.surface(win, w as u32, h as u32)?;
        PROMPT.with(|p| *p.borrow_mut() = Some(Prompt { win, surface, title: title.to_uppercase(), text: text.to_string(), all: true, scale, refused: false, apply, prev: GetForegroundWindow() }));
        paint(gpu)?;
        let frame = rect(0.0, 0.0, w as f32, h as f32);
        PROMPT.with(|p| p.borrow().as_ref().map_or(Ok(()), |p| Skin::of(Element::Menus).open(gpu, &p.surface, frame, Unfold::Down { from: (at.x - x) as f32 }, &[], |_| Ok(0.0), Slot::MenuOpen, scale)))?;
        let _ = ShowWindow(win, SW_SHOW);
        crate::take_keyboard(win);
    }
    Ok(())
}

pub fn asking() -> bool {
    PROMPT.with_borrow(Option::is_some)
}

pub fn close() {
    let Some(p) = PROMPT.with(|p| p.borrow_mut().take()) else { return };
    let had = unsafe { GetForegroundWindow() } == p.win;
    unsafe {
        let _ = DestroyWindow(p.win);
    }
    if had {
        crate::apps::give_back(p.prev);
    }
}

/// Enter: the name goes to its action; the window stays, saying so, when the action fails.
fn enter(gpu: &Gpu) -> Result<()> {
    let Some(text) = PROMPT.with(|p| p.borrow().as_ref().map(|p| p.text.clone())) else { return Ok(()) };
    match PROMPT.with(|p| p.borrow_mut().as_mut().map(|p| (p.apply)(&text))) {
        Some(Ok(())) => {
            groups::reload();
            close();
            Ok(())
        }
        Some(Err(_)) => {
            refuse();
            PROMPT.with(|p| p.borrow_mut().as_mut().map(|p| p.refused = true));
            paint(gpu)
        }
        None => Ok(()),
    }
}

/// The name after the character `c` was typed into `text`, `all` of it selected or not: Backspace, Ctrl+Backspace
/// (a word), Ctrl+A (all) and Ctrl+V (`paste`) as a text field has them. `None`: nothing changes.
fn typed(text: &str, all: bool, c: u32, paste: impl FnOnce() -> String) -> Option<(String, bool)> {
    let base = if all { "" } else { text };
    let mut out = match c {
        1 => return (!all).then(|| (text.to_string(), true)),
        8 if all => String::new(),
        8 => {
            let mut t = text.to_string();
            t.pop()?;
            t
        }
        0x7F if all => String::new(),
        0x7F => {
            let kept = text.trim_end();
            kept[..kept.rfind(char::is_whitespace).map_or(0, |i| i + 1)].to_string()
        }
        0x16 => base.to_string() + paste().lines().next().unwrap_or(""),
        c => base.to_string() + &char::from_u32(c).filter(|ch| !ch.is_control())?.to_string(),
    };
    let max = dims().max;
    if out.chars().count() > max {
        out = out.chars().take(max).collect();
    }
    Some((out, false))
}

/// The text on the clipboard, if any.
fn clipboard() -> String {
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        // a text not rendered yet is asked of its owner
        if IsHungAppWindow(GetClipboardOwner().unwrap_or_default()).as_bool() || OpenClipboard(None).is_err() {
            return String::new();
        }
        let mut out = String::new();
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT) {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                let n = (0..).take_while(|&i| *p.add(i) != 0).count();
                out = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

/// A character typed in the prompt.
fn key(gpu: &Gpu, c: u32) -> Result<()> {
    match char::from_u32(c) {
        Some('\r') => return enter(gpu),
        Some('\x1b') => return Ok(close()),
        _ => {}
    }
    let changed = PROMPT.with(|p| {
        let mut p = p.borrow_mut();
        let p = p.as_mut()?;
        (p.text, p.all) = typed(&p.text, p.all, c, clipboard)?;
        p.refused = false;
        Some(())
    });
    if changed.is_some() { paint(gpu) } else { Ok(()) }
}

fn paint(gpu: &Gpu) -> Result<()> {
    PROMPT.with(|p| {
        let p = p.borrow();
        let Some(p) = p.as_ref() else { return Ok(()) };
        gpu.frame(&p.surface, |dc| draw(gpu, dc, (&p.title, &p.text, p.all, p.refused), p.scale, (p.surface.w as f32, p.surface.h as f32)))
    })
}

/// The prompt as it opens on `text`, refused or not, as raw BGRA, for `--snapshot`.
pub fn snapshot(gpu: &Gpu, title: &str, text: &str, refused: bool, scale: f32) -> Result<(u32, u32, Vec<u8>)> {
    let d = dims();
    let (w, h) = ((d.width * scale).round() as u32, (d.height * scale).round() as u32);
    Ok((w, h, gpu.snapshot(w, h, |dc| draw(gpu, dc, (&title.to_uppercase(), text, true, refused), scale, (w as f32, h as f32)))?))
}

/// `shown`: the title, the name, whether all of it is selected and whether it was refused.
fn draw(gpu: &Gpu, dc: &Dc, shown: (&str, &str, bool, bool), scale: f32, (w, h): (f32, f32)) -> Result<()> {
    let (title, text, all, refused) = shown;
    let s = |v: f32| v * scale;
    let skin = Skin::of(Element::Menus);
    let d = skin.look.prompt();
    let title = gpu.text(title, FONT, s(d.title), DWRITE_FONT_WEIGHT_NORMAL, s(d.title_track))?;
    let name = gpu.text(text, BODY, s(d.name), DWRITE_FONT_WEIGHT_NORMAL, 0.0)?;
    let warn = refused.then(|| gpu.text(lang::tr(lang::BAD_NAME), BODY, s(d.warn), DWRITE_FONT_WEIGHT_NORMAL, 0.0)).transpose()?;
    let lit = solid(gpu, rgba(skin.accent(), 1.0))?;
    unsafe {
        skin.frame(gpu, dc, rect(0.0, 0.0, w, h), scale)?;
        title.draw(dc, s(d.x), s(d.title_y), &solid(gpu, rgba(skin.ink(), 1.0))?);
        let field = rect(s(d.field_x), s(d.field_y), w - s(d.field_x) * 2.0, s(d.field_h));
        dc.FillRectangle(&field, &solid(gpu, rgba(skin.field(), 1.0))?);
        dc.FillRectangle(&rect(field.left, field.bottom - s(1.0), field.right - field.left, s(1.0)), &lit);
        let room = rect(field.left + s(d.text_x), field.top, field.right - field.left - s(d.text_x) * 2.0, field.bottom - field.top);
        // a long name shows its end, where the typing is
        let x = room.left + (room.right - room.left - name.w - s(d.caret_room)).min(0.0);
        let y = (field.top + field.bottom - name.h) / 2.0;
        dc.PushAxisAlignedClip(&room, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED);
        if all && !text.is_empty() {
            dc.FillRectangle(&rect(x, y, name.w, name.h), &solid(gpu, rgba(skin.accent(), d.select_alpha))?);
        }
        name.draw(dc, x, y, &solid(gpu, rgba(skin.text(), 1.0))?);
        dc.FillRectangle(&rect(x + name.w + s(1.0), y + s(2.0), s(2.0).max(1.0), name.h - s(2.0) * 2.0), &lit);
        dc.PopAxisAlignedClip();
        if let Some(t) = &warn {
            t.draw(dc, s(d.x), s(d.warn_y), &solid(gpu, rgba(crate::skin::hex(theme::legible(skin.look.roles.danger, &skin.look.roles)), 1.0))?);
        }

    }
    Ok(())
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CHAR => {
            crate::with_app(|a| key(&a.gpu, wp.0 as u32));
            return LRESULT(0);
        }
        // a click elsewhere cancels; the window's own end sends it too, after which the post finds no window
        WM_ACTIVATE if wp.0 & 0xFFFF == WA_INACTIVE as usize => unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        WM_CLOSE => {
            if PROMPT.with(|p| p.borrow().as_ref().is_some_and(|p| p.win == hwnd)) {
                close();
            }
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_typed_as_in_a_text_field() {
        let none = || String::new();
        assert_eq!(typed("Jeux", true, 'W' as u32, none), Some(("W".into(), false)));
        assert_eq!(typed("Jeux", false, 's' as u32, none), Some(("Jeuxs".into(), false)));
        assert_eq!(typed("Jeux", false, 8, none), Some(("Jeu".into(), false)));
        assert_eq!(typed("", false, 8, none), None);
        assert_eq!(typed("Jeux video", false, 0x7F, none), Some(("Jeux ".into(), false)));
        assert_eq!(typed("Jeux", false, 1, none), Some(("Jeux".into(), true)));
        assert_eq!(typed("Jeux", true, 1, none), None);
        assert_eq!(typed("Jeux", true, 0x16, || "Outils\r\nautre".into()), Some(("Outils".into(), false)));
        assert_eq!(typed("Jeux", false, 3, none), None);
        assert_eq!(typed("", false, 'a' as u32, none).map(|t| t.0.len()), Some(1));
        assert_eq!(typed(&"a".repeat(dims().max), false, 'b' as u32, none).map(|t| t.0.len()), Some(dims().max));
    }
}
