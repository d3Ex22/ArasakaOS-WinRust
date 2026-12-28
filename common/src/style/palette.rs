//! Built-in style palettes, custom colour overrides, and colour mixing helpers.
use super::{all, batch, read_file, set_bar_opacity};
use std::io;

/// Colours of one style, as COLORREF (0x00BBGGRR) like GDI wants them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pal {
    pub bg: u32,
    pub line: u32,
    pub hover: u32,
    pub active: u32,
    pub accent: u32,
    pub text: u32,
    pub dim: u32,
}

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

pub const WHITE: u32 = rgb(u8::MAX, u8::MAX, u8::MAX);

/// A COLORREF's red and blue swapped: the pixel order of a 32-bit DIB.
pub const fn bgr(c: u32) -> u32 {
    (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

/// Black and white, for a mark that must show on any colour.
pub const INK: [u32; 2] = [rgb(0, 0, 0), rgb(255, 255, 255)];

/// `#RRGGBB`, `RRGGBB` or `#RGB` as a COLORREF.
pub fn parse_hex(s: &str) -> Option<u32> {
    let h = s.trim().trim_start_matches('#');
    let h: String = match h.len() {
        3 => h.chars().flat_map(|c| [c, c]).collect(),
        6 => h.into(),
        _ => return None,
    };
    let v = u32::from_str_radix(&h, 16).ok()?;
    Some(rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// A COLORREF as hue (degrees), saturation and value (0-1).
pub fn hsv(c: u32) -> [f32; 3] {
    let [r, g, b] = [c & 255, (c >> 8) & 255, (c >> 16) & 255].map(|v| v as f32 / 255.0);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let d = mx - mn;
    let h = if d == 0.0 {
        0.0
    } else if mx == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if mx == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [h * 60.0, if mx == 0.0 { 0.0 } else { d / mx }, mx]
}

/// A COLORREF's HSL lightness, 0-1.
pub fn lightness(c: u32) -> f32 {
    let [_, s, v] = hsv(c);
    v * (1.0 - s / 2.0)
}

/// `c` at HSL lightness `l`, its hue and HSL saturation kept.
pub fn at_lightness(c: u32, l: f32) -> u32 {
    let [h, s, v] = hsv(c);
    let was = v * (1.0 - s / 2.0);
    let room = |l: f32| l.min(1.0 - l);
    let sat = if room(was) > 0.0 { (v - was) / room(was) } else { 0.0 };
    let v = l + sat * room(l);
    from_hsv([h, if v > 0.0 { 2.0 * (1.0 - l / v) } else { 0.0 }, v])
}

pub fn from_hsv([h, s, v]: [f32; 3]) -> u32 {
    let f = |n: f32| {
        let k = (n + h / 60.0) % 6.0;
        ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8
    };
    rgb(f(5.0), f(3.0), f(1.0))
}

/// In the order of `ALL`.
pub const PALS: [Pal; 14] = [
    // arasaka
    Pal { bg: rgb(10, 10, 12), line: rgb(88, 14, 26), hover: rgb(28, 28, 32), active: rgb(40, 12, 18), accent: rgb(224, 20, 47), text: rgb(233, 229, 220), dim: rgb(141, 139, 134) },
    // arasaka terminal
    Pal { bg: rgb(7, 4, 5), line: rgb(58, 11, 18), hover: rgb(22, 7, 9), active: rgb(34, 9, 14), accent: rgb(255, 42, 61), text: rgb(242, 198, 203), dim: rgb(154, 90, 98) },
    // orbital
    Pal { bg: rgb(14, 16, 19), line: rgb(44, 48, 56), hover: rgb(26, 29, 34), active: rgb(36, 40, 47), accent: rgb(224, 20, 47), text: rgb(230, 232, 235), dim: rgb(138, 144, 153) },
    // saburo
    Pal { bg: rgb(11, 11, 11), line: rgb(58, 51, 38), hover: rgb(26, 24, 20), active: rgb(38, 34, 26), accent: rgb(217, 164, 65), text: rgb(236, 230, 216), dim: rgb(140, 132, 116) },
    // bone
    Pal { bg: rgb(239, 235, 227), line: rgb(214, 207, 194), hover: rgb(228, 223, 213), active: rgb(220, 212, 198), accent: rgb(200, 16, 46), text: rgb(20, 20, 22), dim: rgb(110, 106, 99) },
    // crimson
    Pal { bg: rgb(26, 5, 8), line: rgb(76, 14, 24), hover: rgb(46, 10, 16), active: rgb(60, 12, 21), accent: rgb(255, 46, 68), text: rgb(246, 233, 234), dim: rgb(176, 122, 130) },
    // ghost
    Pal { bg: rgb(0, 0, 0), line: rgb(42, 42, 42), hover: rgb(18, 18, 18), active: rgb(30, 30, 30), accent: rgb(242, 242, 242), text: rgb(242, 242, 242), dim: rgb(122, 122, 122) },
    // neon
    Pal { bg: rgb(10, 7, 12), line: rgb(64, 16, 40), hover: rgb(22, 14, 26), active: rgb(34, 16, 38), accent: rgb(255, 31, 90), text: rgb(240, 232, 242), dim: rgb(140, 120, 146) },
    // win7-dark: sleek charcoal surfaces with a cool blue accent (the dark look #1422 was merged with)
    Pal { bg: rgb(18, 20, 26), line: rgb(46, 51, 63), hover: rgb(33, 37, 47), active: rgb(45, 51, 65), accent: rgb(88, 156, 255), text: rgb(243, 245, 249), dim: rgb(150, 158, 174) },
    // Windows 11 light: neutral surfaces, subtle borders, and the system blue accent
    Pal { bg: rgb(243, 243, 243), line: rgb(229, 229, 229), hover: rgb(234, 234, 234), active: rgb(214, 214, 214), accent: rgb(0, 103, 192), text: rgb(26, 26, 26), dim: rgb(97, 97, 97) },
    // Windows 11 dark: charcoal surfaces and the brighter dark-mode system accent
    Pal { bg: rgb(32, 32, 32), line: rgb(59, 59, 59), hover: rgb(42, 42, 42), active: rgb(51, 51, 51), accent: rgb(96, 205, 255), text: rgb(255, 255, 255), dim: rgb(157, 157, 157) },
    // macos: dark vibrancy. Window graphite, separator grey, the system blue, label white and secondary label grey
    Pal { bg: rgb(30, 30, 32), line: rgb(62, 62, 66), hover: rgb(50, 50, 54), active: rgb(64, 64, 68), accent: rgb(10, 132, 255), text: rgb(242, 242, 247), dim: rgb(152, 152, 158) },
    // sakura: blush paper, raspberry accent, plum-brown text
    Pal { bg: rgb(253, 240, 245), line: rgb(243, 205, 220), hover: rgb(249, 226, 236), active: rgb(244, 212, 226), accent: rgb(214, 51, 121), text: rgb(58, 24, 40), dim: rgb(142, 92, 112) },
    // lagoon: deep sea green, a bright turquoise accent, foam-white text
    Pal { bg: rgb(6, 30, 34), line: rgb(24, 74, 80), hover: rgb(12, 48, 54), active: rgb(18, 62, 69), accent: rgb(45, 212, 191), text: rgb(226, 250, 247), dim: rgb(128, 176, 178) },
];

/// Status colours: the palette's `ok`, `warn` and `danger` roles.
pub fn good() -> u32 {
    crate::theme::of(crate::theme::Element::Apps).roles.ok
}

pub fn warn() -> u32 {
    crate::theme::of(crate::theme::Element::Apps).roles.warn
}

pub fn bad() -> u32 {
    crate::theme::of(crate::theme::Element::Apps).roles.danger
}

/// The Arasaka palette's `danger`, for code that needs a constant; `bad()` follows the palette.
pub const BAD: u32 = rgb(255, 69, 58);

/// The apps' look as WinRust's seven colours.
pub fn pal() -> &'static Pal {
    crate::theme::apps_pal()
}

/// A WinRust style's palette with colors.txt on top, as the migration to look.txt reads them. Lines, hover and pressed colours that were not set follow the
/// background and text colours, so changing just the background still gives a consistent bar.
pub(crate) fn custom_pal(base: &Pal, o: [u32; 7]) -> Pal {
    let get = |i: usize, d: u32| if o[i] == u32::MAX { d } else { o[i] };
    let bg = get(0, base.bg);
    let text = get(5, base.text);
    let derive = o[0] != u32::MAX || o[5] != u32::MAX;
    Pal {
        bg,
        line: get(1, if derive { mix(bg, text, 0.12) } else { base.line }),
        hover: get(2, if derive { mix(bg, text, 0.07) } else { base.hover }),
        active: get(3, if derive { mix(bg, text, 0.12) } else { base.active }),
        accent: get(4, base.accent),
        text,
        dim: get(6, if derive { mix(bg, text, 0.55) } else { base.dim }),
    }
}

/// The macOS style's light colours (light glass, dark text).
pub const MAC_LIGHT: Pal = Pal { bg: rgb(236, 238, 242), line: rgb(204, 206, 212), hover: rgb(224, 226, 231), active: rgb(212, 215, 221), accent: rgb(0, 122, 255), text: rgb(28, 28, 30), dim: rgb(98, 100, 108) };

/// Names of the colours the user can set, in the order of `Pal`'s fields (bg, line, hover, active, accent, text, dim).
pub const COLOR_NAMES: [&str; 7] = ["bg", "line", "hover", "active", "accent", "text", "dim"];

/// colors.txt, which look.txt replaced, or what is left of it (`name`).
pub(crate) fn read_colors(name: &str) -> [u32; 7] {
    parse_colors(&read_file(name).unwrap_or_default())
}

/// `bg=RRGGBB` pairs, one per line or separated by `;` (colors.txt and the templates); unknown names and junk are skipped.
pub(super) fn parse_colors(text: &str) -> [u32; 7] {
    let mut o = [u32::MAX; 7];
    for l in text.split(['\n', ';']) {
        if let Some((k, v)) = l.split_once('=') {
            if let (Some(i), Ok(v)) = (COLOR_NAMES.iter().position(|n| *n == k.trim()), u32::from_str_radix(v.trim(), 16)) {
                if v <= 0xFFFFFF { o[i] = rgb((v >> 16) as u8, (v >> 8) as u8, v as u8); }
            }
        }
    }
    o
}

pub(super) fn colors_text(c: &[u32; 7], sep: &str) -> String {
    c.iter().enumerate().filter(|(_, v)| **v != u32::MAX).map(|(i, v)| format!("{}={:02X}{:02X}{:02X}{sep}", COLOR_NAMES[i], v & 255, (v >> 8) & 255, (v >> 16) & 255)).collect()
}

/// The look.txt role behind each of `COLOR_NAMES`; hover and active are derived from the surface and the accent.
const COLOR_ROLES: [Option<&str>; 7] = [Some("bg"), Some("line"), None, None, Some("accent"), Some("text"), Some("dim")];

/// The user's colours (one per `COLOR_NAMES`, u32::MAX = not set), None when none is set.
pub fn custom_colors() -> Option<[u32; 7]> {
    let s = crate::theme::setup();
    let c = COLOR_ROLES.map(|r| r.and_then(|r| s.roles[crate::theme::ROLES.iter().position(|n| *n == r).unwrap()]).unwrap_or(u32::MAX));
    c.iter().any(|v| *v != u32::MAX).then_some(c)
}

/// Sets colour `i` of `COLOR_NAMES` (COLORREF; None = back to the palette's own) as its look.txt role. Hover and
/// active have no role of their own: they follow the surface and the accent.
pub fn set_custom_color(i: usize, c: Option<u32>) -> io::Result<()> {
    let role = COLOR_ROLES[i].ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{} follows the other colours", COLOR_NAMES[i])))?;
    crate::theme::set(&format!("role.{role}"), c.map(crate::theme::color_text).as_deref())
}

/// Back to the palette's own colours and a solid bar.
pub fn reset_custom() -> io::Result<()> {
    let mut s = (*crate::theme::setup()).clone();
    s.roles = Default::default();
    batch(|| all([crate::theme::save(&s), set_bar_opacity(100)]))
}

/// A raised surface: a card, a tile.
pub fn card() -> u32 {
    crate::theme::of(crate::theme::Element::Apps).roles.raised
}

/// Text and glyphs drawn on an accent fill.
pub fn on_accent() -> u32 {
    crate::theme::of(crate::theme::Element::Apps).on_accent
}

/// `a` moved toward `b` by `t` (0..1), per channel.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 255) as f32, ((b >> s) & 255) as f32);
        (x + (y - x) * t.clamp(0.0, 1.0)).round() as u32
    };
    ch(0) | ch(8) << 8 | ch(16) << 16
}
