//! The frame DWM draws for a held window: its edge, caption and title in the theme, its corners, the caption in glass.
//! Only what the style sets is written; what it sets no more goes back to the program's own choice, so that an app's
//! backdrop or colours stay wherever the theme has no say. A window drawing its contour itself (`contour`) has no
//! system edge in its way.
use crate::{band, contour, style};
use arasaka_winfx::{NONE, Style, flag};
use std::sync::Mutex;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Dwm::{DWMSBT_NONE, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_COLOR_NONE, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TEXT_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DwmGetWindowAttribute, DwmSetWindowAttribute},
    UI::WindowsAndMessaging::{GetForegroundWindow, WM_NCACTIVATE},
};

/// The attributes the frame may set, and what each is when no one asked: the system's colours, corners and backdrop.
const ATTRS: [i32; 5] = [DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWA_SYSTEMBACKDROP_TYPE];
const SYSTEM: [u32; 5] = [NONE, NONE, NONE, 0, 0];
const BORDER: usize = 0;
const TEXT: usize = 2;

/// A held window's attributes: those the frame set, and the program's own value of each, when known.
#[derive(Default)]
struct Held {
    hwnd: usize,
    ours: [bool; 5],
    app: [Option<u32>; 5],
}

static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());

impl Held {
    /// The writes that give the window `want`, among the attributes `pick` takes, the program's value of one about to
    /// be set first read by `read` when not known yet.
    fn plan(&mut self, want: [Option<u32>; 5], pick: impl Fn(usize) -> bool, read: impl Fn(usize) -> Option<u32>) -> [Option<u32>; 5] {
        let mut out = [None; 5];
        for i in (0..5).filter(|&i| pick(i)) {
            match want[i] {
                Some(v) => {
                    if !self.ours[i] && self.app[i].is_none() {
                        self.app[i] = read(i);
                    }
                    self.ours[i] = true;
                    out[i] = Some(v);
                }
                None if self.ours[i] => {
                    self.ours[i] = false;
                    out[i] = Some(self.app[i].unwrap_or(SYSTEM[i]));
                }
                None => {}
            }
        }
        out
    }
}

fn set(h: HWND, attr: i32, v: u32) {
    unsafe { DwmSetWindowAttribute(h, attr as u32, (&raw const v).cast(), 4) };
}

/// The value of `attr` on `h`, for those DWM tells: the corners and the backdrop, not the colours.
fn get(h: HWND, attr: i32) -> Option<u32> {
    let mut v = 0u32;
    (unsafe { DwmGetWindowAttribute(h, attr as u32, (&raw mut v).cast(), 4) } >= 0).then_some(v)
}

/// What style `s` sets of `ATTRS` for a window, active or not, drawing its contour or not, in its band or not: `None`
/// where it has no say.
fn attributes(s: &Style, active: bool, drawn: bool, outside: bool) -> [Option<u32>; 5] {
    let framed = s.has(flag::FRAME);
    let glass = framed && s.has(flag::GLASS);
    let colour = |v: u32| (framed && v != NONE).then_some(v);
    [
        if framed && drawn { Some(DWMWA_COLOR_NONE) } else { colour(if active { s.border } else { s.border_inactive }) },
        // glass shows the backdrop through the caption: no colour over it
        if glass { Some(NONE) } else { colour(s.caption) },
        colour(if active { s.text } else { s.text_inactive }),
        (framed && s.corner != 0).then_some(s.corner),
        // DWM lays the backdrop under all of the window: it would fill the band's see-through gap
        glass.then_some(if outside { DWMSBT_NONE as u32 } else { s.backdrop }),
    ]
}

/// Gives `h` the attributes of `want` that `pick` takes.
fn apply(h: HWND, want: [Option<u32>; 5], pick: impl Fn(usize) -> bool) {
    let writes = {
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        let at = match held.iter().position(|w| w.hwnd == h as usize) {
            Some(at) => at,
            None => {
                held.push(Held { hwnd: h as usize, ..Held::default() });
                held.len() - 1
            }
        };
        held[at].plan(want, pick, |i| get(h, ATTRS[i]))
    };
    for (i, v) in writes.into_iter().enumerate() {
        if let Some(v) = v {
            set(h, ATTRS[i], v);
        }
    }
}

pub(crate) fn paint(h: HWND) {
    let active = unsafe { GetForegroundWindow() } == h;
    apply(h, attributes(&style(), active, contour::hides_edge(h), band::holds(h)), |_| true);
}

/// Whether the frame set `attr` on `h`: the program's own call for it is refused.
pub(crate) fn ours(h: HWND, attr: u32) -> bool {
    let Some(i) = ATTRS.iter().position(|&a| a as u32 == attr) else { return false };
    HELD.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|w| w.hwnd == h as usize && w.ours[i])
}

/// The program asked for the value at `v` as `attr` of `h`: what it gets back once the frame lets go.
pub(crate) fn asked(h: HWND, attr: u32, v: *const u32) {
    let Some(i) = ATTRS.iter().position(|&a| a as u32 == attr) else { return };
    if let Some(w) = HELD.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().find(|w| w.hwnd == h as usize) {
        w.app[i] = Some(unsafe { v.read_unaligned() });
    }
}

/// The backdrop `h`'s program chose, as `DWMWA_SYSTEMBACKDROP_TYPE` takes it, under the one glass sets.
pub(crate) fn backdrop(h: HWND) -> u32 {
    const AT: usize = 4;
    let kept = HELD.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|w| w.hwnd == h as usize && w.ours[AT]).map(|w| w.app[AT]);
    kept.unwrap_or_else(|| get(h, ATTRS[AT])).unwrap_or(0)
}

/// The system's edge of `h` in `colour`, as the focus lights it.
pub(crate) fn edge(h: HWND, colour: u32) {
    if !contour::hides_edge(h) && ours(h, DWMWA_BORDER_COLOR as u32) {
        set(h, DWMWA_BORDER_COLOR, colour);
    }
}

/// Back to the program's own frame.
pub(crate) fn clear(h: HWND) {
    apply(h, [None; 5], |_| true);
    forget(h);
}

pub(crate) fn forget(h: HWND) {
    HELD.lock().unwrap_or_else(|e| e.into_inner()).retain(|w| w.hwnd != h as usize);
}

/// Messages of `h` the frame answers or follows: `Some` when answered.
pub(crate) fn message(h: HWND, msg: u32, wp: WPARAM, _: LPARAM) -> Option<LRESULT> {
    if msg == WM_NCACTIVATE {
        let s = style();
        // the focus lights the edge itself, from the inactive colour
        let lights = wp != 0 && s.focus.variant != arasaka_winfx::contour::focus::OFF;
        apply(h, attributes(&s, wp != 0, contour::hides_edge(h), band::holds(h)), |i| i == TEXT || (i == BORDER && !lights));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_leaves_the_caption_colour_to_the_backdrop() {
        let s = Style { flags: flag::ON | flag::FRAME | flag::GLASS, caption: 0x10, backdrop: 3, ..Style::default() };
        let a = attributes(&s, true, false, false);
        assert_eq!(a[1], Some(NONE));
        assert_eq!(a[4], Some(3));
        assert_eq!(attributes(&Style { flags: flag::ON, ..s }, true, true, false), [None; 5], "the frame off sets nothing");
        assert_eq!(attributes(&s, true, true, false)[BORDER], Some(DWMWA_COLOR_NONE), "a drawn contour has no system edge over it");
        assert_eq!(attributes(&Style { flags: flag::ON | flag::FRAME, ..s }, true, false, false)[4], None, "glass off leaves the app's backdrop");
        assert_eq!(attributes(&s, true, true, true)[4], Some(DWMSBT_NONE as u32), "no backdrop behind a band");
    }

    #[test]
    fn only_what_the_style_sets_is_written_and_given_back() {
        const MICA: u32 = 2;
        let framed = Style { flags: flag::ON | flag::FRAME, border: 0x10, border_inactive: 0x11, caption: 0x20, text: 0x30, text_inactive: 0x31, corner: 1, backdrop: 3, ..Style::default() };
        let glass = Style { flags: framed.flags | flag::GLASS, ..framed };
        let terminal = |i: usize| (i == 4).then_some(MICA);
        let mut w = Held::default();
        let first = w.plan(attributes(&framed, true, false, false), |_| true, terminal);
        assert_eq!(first, [Some(0x10), Some(0x20), Some(0x30), Some(1), None], "glass off, the app keeps its Mica");
        assert_eq!(w.plan(attributes(&glass, true, false, false), |_| true, terminal)[4], Some(3));
        assert_eq!(w.app[4], Some(MICA), "the app's backdrop read before the first write");
        w.app[1] = Some(0x99);
        let back = w.plan(attributes(&Style { flags: flag::ON, ..glass }, true, false, false), |_| true, |_| None);
        assert_eq!(back, [Some(NONE), Some(0x99), Some(NONE), Some(0), Some(MICA)], "each back to the app's own value, the system's when unknown");
        assert_eq!(w.ours, [false; 5]);
        assert_eq!(w.plan([None; 5], |_| true, |_| None), [None; 5], "what was never set is never written");
    }
}
