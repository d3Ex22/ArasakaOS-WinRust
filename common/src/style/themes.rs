//! Saved look templates (themes.txt), shareable look codes, and bar settings reset.
use super::{
    Corners, Style, all, bar::reset_bar, bar_opacity, bar_style, batch, broadcast, colors_text, custom_colors, data_file,
    parse_colors, set_bar_opacity, set_corners, set_style, windows_looks, write_file,
};
use std::io;

/// A saved look (a "template"): the style, the user's colours, the bar's opacity and ArasakaOS's look.txt. One per
/// line of %ProgramData%\WinRust\themes.txt: `name<TAB>style<TAB>opacity<TAB>bg=RRGGBB;text=RRGGBB;<TAB>family=holo;...`.
/// A line without the last column, saved before look.txt, gets the look its style and colours migrate to.
#[derive(Clone, PartialEq, Debug)]
pub struct Theme {
    pub name: String,
    pub style: Style,
    pub colors: [u32; 7],
    pub opacity: u8,
    pub look: crate::theme::Setup,
}

impl Theme {
    pub(super) fn line(&self) -> String {
        format!("{}\t{}\t{}\t{}\t{}", self.name.replace(['\t', '\r', '\n'], " "), self.style.name(), self.opacity, colors_text(&self.colors, ";"), self.look.text(';'))
    }
    pub(super) fn parse(l: &str) -> Option<Theme> {
        let mut f = l.trim_end_matches('\r').splitn(5, '\t');
        let name = f.next().filter(|n| !n.trim().is_empty())?.to_string();
        let style = Style::parse(f.next()?);
        let opacity = f.next()?.trim().parse::<u8>().ok()?.min(100);
        let colors = parse_colors(f.next().unwrap_or(""));
        let look = f.next().map_or_else(|| crate::theme::migrate(style, colors), crate::theme::Setup::parse);
        Some(Theme { name, style, colors, opacity, look })
    }
    /// What is on screen now.
    pub fn current(name: &str) -> Theme {
        Theme { name: name.into(), style: bar_style(), colors: custom_colors().unwrap_or([u32::MAX; 7]), opacity: bar_opacity(), look: (*crate::theme::setup()).clone() }
    }
    /// Switches every WinRust window to this look.
    pub fn apply(&self) -> io::Result<()> {
        batch(|| all([set_bar_opacity(self.opacity), crate::theme::save(&self.look), set_style(self.style)]))
    }
    /// A single-line code that carries this look, for chat or Discord.
    pub fn share_code(&self) -> String {
        format!("{LOOK_CODE_PREFIX}{}", b64url_encode(self.line().as_bytes()))
    }
    /// Reads a code made by `share_code`; whitespace and text around it (such as backticks) are ignored.
    pub fn from_share_code(code: &str) -> Option<Theme> {
        let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        let start = compact.find(LOOK_CODE_PREFIX)? + LOOK_CODE_PREFIX.len();
        let data: String = compact[start..].chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '/' | '=')).collect();
        let bytes = b64url_decode(&data)?;
        Theme::parse(std::str::from_utf8(&bytes).ok()?)
    }
}

const LOOK_CODE_PREFIX: &str = "WINRUST-LOOK-1:";
const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub(super) fn b64url_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = ((chunk[0] as u32) << 16) | ((chunk.get(1).copied().unwrap_or(0) as u32) << 8) | chunk.get(2).copied().unwrap_or(0) as u32;
        out.push(B64URL[((n >> 18) & 63) as usize] as char);
        out.push(B64URL[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64URL[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(B64URL[(n & 63) as usize] as char);
        }
    }
    out
}

pub(super) fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let val = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'-' | b'+' => Some(62),
            b'_' | b'/' => Some(63),
            _ => None,
        }
    };
    let bytes: Vec<u8> = s.bytes().filter(|&b| b != b'=').collect();
    if bytes.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in bytes {
        acc = ((acc << 6) | val(b)?) & 0x00FF_FFFF;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1u32 << bits) - 1;
        }
    }
    if bits > 0 && acc != 0 {
        return None; // leftover bits must be zero padding
    }
    Some(out)
}

/// The saved templates, oldest first. An unreadable file is an error, not an empty list: saving that list back would
/// wipe every template.
pub fn themes() -> io::Result<Vec<Theme>> {
    let Some(f) = data_file("themes.txt") else { return Ok(Vec::new()) };
    Ok(crate::arasaka::read_for_change(&f)?.trim_start_matches('\u{feff}').lines().filter_map(Theme::parse).collect())
}

pub fn save_themes(t: &[Theme]) -> io::Result<()> {
    write_file("themes.txt", &t.iter().map(|t| t.line() + "\n").collect::<String>())?;
    windows_looks::reload();
    broadcast();
    Ok(())
}

/// The saved looks as text: one look per line, the same lines `themes.txt` carries — what an export writes and
/// an import reads, so a file of looks travels between machines and stays openable in an editor.
pub fn themes_text(t: &[Theme]) -> String {
    t.iter().map(|t| t.line() + "\n").collect()
}

/// The looks a text carries: every line that parses as one, in order (comments and anything else are left out).
pub fn themes_from_text(text: &str) -> Vec<Theme> {
    text.trim_start_matches('\u{FEFF}').lines().filter_map(Theme::parse).collect()
}

/// Everything the bar settings window sets, back to how a fresh install looks (the saved templates stay).
pub fn reset_all() -> io::Result<()> {
    batch(|| {
        let look = Theme { name: String::new(), style: Style::Normal, colors: [u32::MAX; 7], opacity: 100, look: crate::theme::Setup::default() };
        all([reset_bar(), set_corners(Corners::Style), look.apply()])
    })
}
