//! The Arasaka look shared by the WinRust programs: the family's faces, its shapes, its chosen and hovered rows, the
//! window frame and the French of our own texts. Colours come from `style::pal()` and `theme`; this module only draws.
use crate::{style::{self, pal}, theme::{self, Element, Face, Family, Shape}};
use std::{os::windows::ffi::OsStrExt, sync::Mutex};
use windows_sys::Win32::{Foundation::{HWND, LPARAM, RECT, WPARAM}, Graphics::{Dwm::*, Gdi::*, GdiPlus::*}, UI::WindowsAndMessaging::{GetClientRect, WM_PRINTCLIENT}};

/// The faces asked for and whether this process can use them; cleared when fonts are loaded.
static FACES: Mutex<Vec<(&'static str, bool)>> = Mutex::new(Vec::new());

/// Every face in ArasakaOS's `fonts` folder, for this process only: next to the exe once installed, in the source tree
/// beside `target\release` while developing, as arasaka-shell finds them.
pub fn load_fonts() {
    let Some(exe) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())) else { return };
    let Some(dir) = [exe.join("fonts"), exe.join(r"..\..\arasaka\fonts")].into_iter().find(|p| p.is_dir()) else { return };
    for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf")) {
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            unsafe { AddFontResourceExW(wide.as_ptr(), FR_PRIVATE, std::ptr::null()) };
        }
    }
    FACES.lock().unwrap().clear();
}

fn installed(face: &'static str) -> bool {
    unsafe extern "system" fn found(_: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, _: LPARAM) -> i32 {
        0
    }
    let mut faces = FACES.lock().unwrap();
    if let Some(&(_, on)) = faces.iter().find(|f| f.0 == face) {
        return on;
    }
    let mut lf: LOGFONTW = unsafe { std::mem::zeroed() };
    lf.lfCharSet = DEFAULT_CHARSET as u8;
    for (d, c) in lf.lfFaceName.iter_mut().zip(face.encode_utf16().take(31)) {
        *d = c;
    }
    let on = unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let more = EnumFontFamiliesExW(dc, &lf, Some(found), 0, 0);
        ReleaseDC(std::ptr::null_mut(), dc);
        more == 0
    };
    faces.push((face, on));
    on
}

/// A family's face as this process can draw it: the face, the face named with its weight (GDI names a weight other than
/// regular and bold apart: "Barlow Medium"), its fallback, else Consolas for a monospaced one and the system's sans.
pub fn face(f: Face) -> &'static str {
    let weight = match f.weight {
        100 => "Thin",
        200 => "ExtraLight",
        300 => "Light",
        500 => "Medium",
        600 => "SemiBold",
        800 => "ExtraBold",
        900 => "Black",
        _ => "",
    };
    let named = (!weight.is_empty()).then(|| intern(format!("{} {weight}", f.family)));
    [Some(f.family), named, Some(f.fallback)].into_iter().flatten().find(|&n| installed(n)).unwrap_or(if f.family.contains("Mono") { "Consolas" } else { style::sans_face() })
}

/// One copy of each face name for the life of the process.
fn intern(s: String) -> &'static str {
    static NAMES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut names = NAMES.lock().unwrap();
    if let Some(&n) = names.iter().find(|&&n| n == s) {
        return n;
    }
    let n: &'static str = Box::leak(s.into_boxed_str());
    names.push(n);
    n
}

/// The apps' family.
pub fn family() -> Family {
    theme::of(Element::Apps).family
}

/// The corner of a `cut` box `h` px tall in the apps' family, in px.
pub fn corner(cut: theme::Cut, h: i32) -> i32 {
    let scale = crate::caption::scale();
    (theme::of(Element::Apps).tokens.corner(cut, h as f32 / scale) * scale).round() as i32
}

/// The edge of a field or a panel in the apps' family: the dock's plate edge over the background.
pub fn edge() -> u32 {
    let l = theme::of(Element::Apps);
    let (c, a) = l.plate(1.0).edge;
    style::mix(l.roles.bg, c, a)
}

/// The body face of the apps' family: what lists, fields and buttons are written in.
pub fn ui_face() -> &'static str {
    face(theme::tokens(family()).body)
}

/// The head face of the apps' family and its weight: titles and the labels in capitals.
pub fn head_face() -> (&'static str, i32) {
    let f = theme::tokens(family()).head;
    (face(f), f.weight as i32)
}

/// ArasakaOS speaks French: WinRust's language is French, picked or followed from Windows.
pub fn fr() -> bool {
    crate::lang() == crate::Lang::Fr
}

pub fn tr(en: &'static str, fr_text: &'static str) -> &'static str {
    if fr() { fr_text } else { en }
}

pub(crate) fn argb(c: u32) -> u32 {
    0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

/// A box in the apps' family shape: Corpo cuts its top-left and bottom-right corners at 45 degrees, `cut` px each,
/// Neon Street and Holo round them `cut` px, Netrunner keeps them square; anti-aliased. `cut` 0: a plain rectangle.
/// Needs GDI+ started by the program; without it the box is square.
pub unsafe fn chamfer(dc: HDC, r: RECT, c: u32, cut: i32) {
    unsafe { cut_box(dc, r, c, cut as f32) }
}

/// A cut box with an edge `w` px wide in `edge` around `fill`. The inner cut is `(2 - sqrt 2) w` shorter than the outer
/// one, so the diagonal edge is as thick as the straight ones.
pub unsafe fn outline(dc: HDC, r: RECT, edge: u32, fill: u32, cut: i32, w: i32) {
    unsafe {
        cut_box(dc, r, edge, cut as f32);
        cut_box(dc, RECT { left: r.left + w, top: r.top + w, right: r.right - w, bottom: r.bottom - w }, fill, inner_cut(cut as f32, w as f32));
    }
}

fn inner_cut(cut: f32, w: f32) -> f32 {
    (cut - (2.0 - std::f32::consts::SQRT_2) * w).max(0.0)
}

unsafe fn cut_box(dc: HDC, r: RECT, c: u32, cut: f32) {
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let shape = theme::tokens(family()).shape;
    let mut g: *mut GpGraphics = std::ptr::null_mut();
    if cut <= 0.0 || shape == Shape::Square || unsafe { GdipCreateFromHDC(dc, &mut g) } != 0 || g.is_null() {
        unsafe { fill(dc, r, c) };
        return;
    }
    let (x, y, k) = (r.left as f32, r.top as f32, cut.min(w / 2.0).min(h / 2.0));
    unsafe {
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipSetPixelOffsetMode(g, PixelOffsetModeHalf); // pixel i spans [i, i+1): straight edges stay crisp
        let mut br: *mut GpSolidFill = std::ptr::null_mut();
        GdipCreateSolidFill(argb(c), &mut br);
        if shape == Shape::Round {
            let path = round_path(x, y, w, h, 2.0 * k);
            GdipFillPath(g, br as *mut GpBrush, path);
            GdipDeletePath(path);
        } else {
            let pts = [PointF { X: x + k, Y: y }, PointF { X: x + w, Y: y }, PointF { X: x + w, Y: y + h - k }, PointF { X: x + w - k, Y: y + h }, PointF { X: x, Y: y + h }, PointF { X: x, Y: y + k }];
            GdipFillPolygon(g, br as *mut GpBrush, pts.as_ptr(), pts.len() as i32, FillModeAlternate);
        }
        GdipDeleteBrush(br as *mut GpBrush);
        GdipDeleteGraphics(g);
    }
}

/// A box `w` x `h` at (`x`, `y`) with corners rounded on circles `d` across; the caller deletes the path.
pub(crate) unsafe fn round_path(x: f32, y: f32, w: f32, h: f32, d: f32) -> *mut GpPath {
    const QUARTER: f32 = std::f32::consts::FRAC_PI_2.to_degrees();
    let d = d.min(w).min(h).max(f32::EPSILON);
    let mut path = std::ptr::null_mut();
    unsafe {
        GdipCreatePath(FillModeAlternate, &mut path);
        for (i, (ax, ay)) in [(x, y), (x + w - d, y), (x + w - d, y + h - d), (x, y + h - d)].into_iter().enumerate() {
            GdipAddPathArc(path, ax, ay, d, d, QUARTER * ((i as f32 + 2.0) % 4.0), QUARTER);
        }
        GdipClosePathFigure(path);
    }
    path
}

/// How long a hover takes to sweep across a row, as arasaka-shell's tiles.
pub const SWEEP_MS: f32 = theme::def(theme::Tok::Lift);

/// The eased share of a sweep `ms` after it started.
pub fn swept(ms: f32) -> f32 {
    1.0 - (1.0 - (ms / SWEEP_MS).clamp(0.0, 1.0)).powi(3)
}

/// A hovered row over `under`: the family's light veil sweeping in from the left, `t` (0..1) of the way, with Corpo's
/// and Netrunner's accent mark on its left edge.
pub unsafe fn sweep(dc: HDC, r: RECT, under: u32, t: f32) {
    let l = theme::of(Element::Apps);
    let w = ((r.right - r.left) as f32 * t.clamp(0.0, 1.0)).round() as i32;
    unsafe {
        fill(dc, RECT { right: r.left + w, ..r }, l.hovered(under));
        if matches!(l.family, Family::Corpo | Family::Netrunner) {
            fill(dc, RECT { right: r.left + ((r.bottom - r.top) / 16).max(2), ..r }, l.roles.accent);
        }
    }
}

/// A chosen row over `under`, cut or rounded `k` px, as the apps' family marks it: Corpo's veil and accent mark on the
/// left edge, Netrunner's veil between brackets, Neon's lit tube, Holo's light veil with a pale rim. `focus` off dims
/// the mark.
pub unsafe fn chosen(dc: HDC, r: RECT, under: u32, k: i32, focus: bool) {
    let l = theme::of(Element::Apps);
    let (veil, mark) = l.chosen(under);
    let mark = if focus { mark } else { style::mix(under, mark, 0.45) };
    let th = ((r.bottom - r.top) / 16).max(2);
    unsafe {
        match l.family {
            Family::Corpo => {
                chamfer(dc, r, veil, k);
                fill(dc, RECT { left: r.left, top: r.top + k / 2, right: r.left + th, bottom: r.bottom - k / 2 }, mark);
            }
            Family::Netrunner => {
                fill(dc, r, veil);
                let (arm, t) = ((r.bottom - r.top) / 4, 1);
                let RECT { left: x0, top: y0, right: x1, bottom: y1 } = r;
                for b in [(x0, y0, x0 + arm, y0 + t), (x0, y0, x0 + t, y0 + arm), (x1 - arm, y0, x1, y0 + t), (x1 - t, y0, x1, y0 + arm), (x0, y1 - t, x0 + arm, y1), (x0, y1 - arm, x0 + t, y1), (x1 - arm, y1 - t, x1, y1), (x1 - t, y1 - arm, x1, y1)] {
                    fill(dc, RECT { left: b.0, top: b.1, right: b.2, bottom: b.3 }, mark);
                }
            }
            Family::NeonStreet => outline(dc, r, mark, veil, k, 2),
            Family::Holo => outline(dc, r, mark, veil, k, 1),
        }
    }
}

unsafe fn fill(dc: HDC, r: RECT, c: u32) {
    unsafe {
        let b = CreateSolidBrush(c);
        FillRect(dc, &r, b);
        DeleteObject(b);
    }
}

/// A window's paint: `BeginPaint`'s DC, or the one `WM_PRINTCLIENT` brings (the render bench draws hidden windows so).
pub struct Painting {
    begun: HWND,
    ps: PAINTSTRUCT,
    pub dc: HDC,
}

impl Painting {
    pub unsafe fn new(h: HWND, printed: HDC) -> Painting {
        let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
        if printed.is_null() {
            let dc = unsafe { BeginPaint(h, &mut ps) };
            return Painting { begun: h, ps, dc };
        }
        unsafe { GetClientRect(h, &mut ps.rcPaint) };
        Painting { begun: std::ptr::null_mut(), ps, dc: printed }
    }

    /// What needs painting.
    pub fn area(&self) -> RECT {
        self.ps.rcPaint
    }
}

impl Drop for Painting {
    fn drop(&mut self) {
        if !self.begun.is_null() {
            unsafe { EndPaint(self.begun, &self.ps) };
        }
    }
}

/// The DC a paint message brings: `WM_PRINTCLIENT`'s, none for `WM_PAINT`.
pub fn printed(m: u32, wp: WPARAM) -> HDC {
    if m == WM_PRINTCLIENT { wp as HDC } else { std::ptr::null_mut() }
}

/// The window frame through DWM (Windows 11; older Windows keeps its own): caption in `caption`, the style's text, square
/// corners, and the border in the accent while `active`.
pub fn frame(h: HWND, caption: u32, active: bool) {
    let p = pal();
    let set = |attr: DWMWINDOWATTRIBUTE, v: u32| unsafe { DwmSetWindowAttribute(h, attr as u32, &v as *const u32 as _, size_of::<u32>() as u32) };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, !style::style().light() as u32);
    set(DWMWA_CAPTION_COLOR, caption);
    set(DWMWA_TEXT_COLOR, p.text);
    set(DWMWA_BORDER_COLOR, if active { p.accent } else { p.line });
    set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND as u32);
}

#[cfg(test)]
mod tests {
    #[test]
    fn colorref_becomes_opaque_argb() {
        assert_eq!(super::argb(0x0012_3456), 0xFF56_3412);
    }

    #[test]
    fn the_inner_cut_keeps_the_diagonal_edge_as_thick_as_the_sides() {
        for (k, w) in [(9.0f32, 1.0f32), (12.0, 2.0), (5.0, 1.5)] {
            // the outer diagonal is x + y = k, the inner one starts at (w, w): their distance must be w
            let gap = (2.0 * w + super::inner_cut(k, w) - k) / std::f32::consts::SQRT_2;
            assert!((gap - w).abs() < 1e-4);
        }
        assert_eq!(super::inner_cut(0.5, 2.0), 0.0);
    }

    #[test]
    fn sweep_eases_out_and_stops_at_one() {
        assert_eq!(super::swept(0.0), 0.0);
        assert_eq!(super::swept(super::SWEEP_MS * 2.0), 1.0);
        assert!(super::swept(super::SWEEP_MS / 2.0) > 0.5);
    }
}
