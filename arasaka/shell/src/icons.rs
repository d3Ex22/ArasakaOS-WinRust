//! Icons: the chosen icon set or the wire-frame set of the ArasakaOS look for the base apps and system buttons, Windows'
//! own icon for the other apps.
use arasaka_ui::{Gpu, ID2D1Bitmap1};
use std::{collections::HashMap, sync::OnceLock};
use winrust_common::icon_sets::{self, Set};
use windows::{
    Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, ReleaseDC},
        UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY},
    },
    core::{HSTRING, Result},
};

pub fn ink() -> String { format!("#{:06x}", crate::bar::pal::ink()) }
pub fn red() -> String { format!("#{:06x}", crate::bar::pal::red()) }

/// An SVG on a 24-unit grid, lines in `colour`; parts marked `class="ac"` take the red accent.
pub fn line_art(paths: &str, colour: &str, width: f32) -> String {
    let red = red();
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="{colour}" stroke-width="{width}" stroke-linecap="square" stroke-linejoin="miter">{}</svg>"#,
        paths.replace(r#"class="ac""#, &format!(r#"stroke="{red}""#))
    )
}

pub const START: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#e0142f"><path d="M3 3h8v8H3zM13 3h8v8h-8zM3 13h8v8H3zM13 13h8v8h-8z"/></svg>"##;
pub const BIN: &str = r#"<path d="M5 7h14M9 7V4h6v3M7 7l1 13h8l1-13M10 11v6M14 11v6"/>"#;
pub const DOWNLOADS: &str = r#"<path d="M12 4v11M7 11l5 5 5-5M5 20h14"/>"#;
pub const CLOSE: &str = r#"<path d="M6 6l12 12M18 6L6 18"/>"#;
pub const HIDDEN: &str = r#"<path d="M6 15l6-6 6 6"/>"#;
pub const NETWORK: &str = r#"<path d="M2 9a15 15 0 0 1 20 0M5 12.5a10.5 10.5 0 0 1 14 0M8.5 16a5.5 5.5 0 0 1 7 0"/><path d="M11.4 19.6h1.2" stroke-width="3"/>"#;
pub const BLUETOOTH: &str = r#"<path d="M7 7l10 10-5 4V3l5 4L7 17"/>"#;
pub const SPEAKER: &str = r#"<path d="M3 9h4l5-4v14l-5-4H3z"/>"#;
pub const WAVES: &str = r#"<path d="M16 9a4 4 0 0 1 0 6M18.5 6.5a8 8 0 0 1 0 11"/>"#;
pub const GEAR: &str = r#"<circle cx="12" cy="12" r="3.2"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"/>"#;
pub const LOCK: &str = r#"<path d="M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 0 1 7 0v3"/>"#;
pub const MOON: &str = r#"<path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z"/>"#;
pub const RESTART: &str = r#"<path d="M20 12a8 8 0 1 1-2.3-5.7M20 4v5h-5"/>"#;
pub const POWER: &str = r#"<path d="M12 3v9M6.3 6.8a8 8 0 1 0 11.4 0"/>"#;
pub const TASK_VIEW: &str = r#"<path d="M3 8h13v11H3zM7 8V4h14v11h-5"/>"#;
pub const KEYBOARD: &str = r#"<path d="M2 6h20v12H2zM6 10h1M10 10h1M14 10h1M18 10h1M7 14h10"/>"#;
pub const SEARCH: &str = r#"<path d="M10.5 17a6.5 6.5 0 1 0 0-13 6.5 6.5 0 0 0 0 13zM15.5 15.5L21 21"/>"#;
pub const FOLDER: &str = r#"<path d="M3 6h7l2 2.5h9V19H3z"/>"#;
pub const CHEVRON_RIGHT: &str = r#"<path d="M9 6l6 6-6 6"/>"#;
pub const CHEVRON_DOWN: &str = r#"<path d="M6 9l6 6 6-6"/>"#;
pub const MUTED: &str = r#"<path d="M16 9l6 6M22 9l-6 6"/>"#;
pub const CHEVRON_LEFT: &str = r#"<path d="M15 6l-6 6 6 6"/>"#;
pub const WALLPAPER: &str = r#"<path d="M22 12a10 10 0 1 1-2.93-7.07M22 2v5.6h-5.6"/><path d="M7.5 8.5h9v7h-9zM8 15l3-3.5 2.5 2.5 1.5-1.5 1.5 2"/>"#;
pub const BELL: &str = r#"<path d="M6 17V11a6 6 0 0 1 12 0v6l1.5 2h-15zM10 21h4"/>"#;
pub const SIGN_OUT: &str = r#"<path d="M10 4H4v16h6M15 8l4 4-4 4M19 12H9"/>"#;

/// The catalogue name of a base app's icon, by process name.
fn app(process: &str) -> Option<&'static str> {
    Some(match process.to_ascii_lowercase().as_str() {
        "explorer" | "rust-explorer" => "explorer",
        "opera" | "chrome" | "msedge" | "firefox" | "librewolf" | "brave" | "vivaldi" | "chrome-rs" => "browser",
        "windowsterminal" | "wt" | "cmd" | "powershell" | "pwsh" => "terminal",
        "code" | "cursor" => "editor",
        "notepad" | "notepad++" => "notepad",
        "systemsettings" | "rust-settings" => "settings",
        "spotify" => "music",
        "calculatorapp" | "calc" => "calculator",
        "photos" | "photoview" => "photos",
        "mspaint" | "paint" => "paint",
        "taskmgr" | "rtaskmgr-win32" => "task-manager",
        "snippingtool" | "screenclippinghost" => "snipping",
        "wiztree" | "rs-du" => "this-pc",
        "outlook" | "olk" | "hxoutlook" | "thunderbird" => "mail",
        "control" => "control-panel",
        _ => return None,
    })
}

/// The wire-frame icon of a base app; the others keep Windows' icon when no set has one.
fn glyph(app: &str) -> Option<&'static str> {
    Some(match app {
        "explorer" => r#"<path d="M3 5.5h6.5l2 2.5H21v11.5H3z"/><path class="ac" d="M3 11.5h18"/>"#,
        "browser" => r#"<circle cx="12" cy="12" r="9"/><path d="M12 3c3.2 3.2 3.2 14.8 0 18M12 3c-3.2 3.2-3.2 14.8 0 18"/><path class="ac" d="M3 12h18"/>"#,
        "terminal" => r#"<path d="M3 4h18v16H3z"/><path class="ac" d="M7 9l3.5 3-3.5 3"/><path d="M12.5 15.5H17"/>"#,
        "editor" => r#"<path d="M8.5 7L3.5 12l5 5M15.5 7l5 5-5 5"/><path class="ac" d="M13.5 4.5l-3 15"/>"#,
        "music" => r#"<path d="M9 17.5V5l11-2v12.5"/><path class="ac" d="M4 15.5h5v4H4zM15 13.5h5v4h-5z"/>"#,
        "photos" => r#"<path d="M3 5h18v14H3z"/><path d="M3 16.5l5-5 4 4 3-3 6 5"/><path class="ac" d="M15.5 8h2.5v2.5h-2.5z"/>"#,
        "settings" => r#"<path d="M12 2.8l7.8 4.5v9.4L12 21.2l-7.8-4.5V7.3z"/><circle class="ac" cx="12" cy="12" r="3"/>"#,
        "calculator" => r#"<path d="M5 3h14v18H5z"/><path class="ac" d="M8 6.5h8v3.5H8z"/><path d="M8 14h2M14 14h2M8 17.5h2M14 17.5h2"/>"#,
        "notepad" => r#"<path d="M5 3h10.5L19 6.5V21H5z"/><path d="M8.5 10h7M8.5 13.5h7"/><path class="ac" d="M8.5 17h4"/>"#,
        _ => return None,
    })
}

/// A known app's icon, by process name: from the chosen icon set, else the wire-frame one with its red accent.
pub fn app_art(process: &str, colour: &str, width: f32) -> Option<String> {
    let app = app(process)?;
    from_set(app, colour, width).or_else(|| Some(line_art(glyph(app)?, colour, width)))
}

/// The chosen icon set's icon `name`, else the wire-frame `paths`.
pub fn named(name: &str, paths: &str, colour: &str, width: f32) -> String {
    from_set(name, colour, width).unwrap_or_else(|| line_art(paths, colour, width))
}

/// The system glyphs above that an icon set can stand in for, by catalogue name.
const SYSTEM: [(&str, &str); 7] = [("downloads", DOWNLOADS), ("settings", GEAR), ("lock", LOCK), ("sleep", MOON), ("restart", RESTART), ("shutdown", POWER), ("wallpaper-next", WALLPAPER)];

/// `paths` as `line_art` draws them, or the chosen icon set's icon when `paths` is one of `SYSTEM`.
pub fn art(paths: &str, colour: &str, width: f32) -> String {
    match SYSTEM.iter().find(|s| s.1 == paths) {
        Some(s) => named(s.0, paths, colour, width),
        None => line_art(paths, colour, width),
    }
}

/// The chosen icon set and its icons, read once: the shell starts again when the settings change.
static SET: OnceLock<Option<(&'static Set, HashMap<&'static str, String>)>> = OnceLock::new();

/// Reads the chosen icon set off the UI thread; the first icon drawn waits for it if it is not done yet.
pub fn preload() {
    std::thread::spawn(|| SET.get_or_init(load_set));
}

fn load_set() -> Option<(&'static Set, HashMap<&'static str, String>)> {
    let set = icon_sets::active(&crate::config::theme())?;
    let dir = set.folder();
    Some((set, icon_sets::NAMES.iter().filter_map(|&n| Some((n, std::fs::read_to_string(dir.join(format!("{n}.svg"))).ok()?))).collect()))
}

fn from_set(name: &str, colour: &str, width: f32) -> Option<String> {
    let (set, icons) = SET.get_or_init(load_set).as_ref()?;
    icon_sets::restyle(icons.get(name)?, &set.view_box, set.stroke, colour, width)
}

/// The chosen icon set's icon `name`, else the wire-frame one of that name, if there is one.
fn by_name(name: &str, colour: &str, width: f32) -> Option<String> {
    from_set(name, colour, width)
        .or_else(|| glyph(name).map(|g| line_art(g, colour, width)))
        .or_else(|| SYSTEM.iter().find(|s| s.0 == name).map(|s| line_art(s.1, colour, width)))
}

/// An SVG icon drawn once on a bitmap `px` square.
pub fn picture(gpu: &Gpu, svg: &str, px: f32) -> Result<ID2D1Bitmap1> {
    let n = px.round().max(1.0) as u32;
    let doc = gpu.svg(svg, n as f32)?;
    gpu.offscreen(n, n, |dc| Ok(crate::bar::draw_svg(dc, &doc, 0.0, 0.0)))
}

/// An element's own icon, as the settings chose it in icons.json, `px` square: `set:` an icon of the set, `file:` a
/// picture of the `Icons` folder, centred with its aspect kept.
pub fn own(gpu: &Gpu, choice: &str, px: f32) -> Option<ID2D1Bitmap1> {
    use windows::{Win32::Graphics::Imaging::IWICBitmapSource, core::Interface};
    if let Some(name) = choice.strip_prefix("set:") {
        return picture(gpu, &by_name(name, &ink(), 1.8)?, px).ok();
    }
    let n = px.round().max(1.0) as u32;
    let file = winrust_common::groups::icon_file(&winrust_common::groups::apps(), choice)?;
    let wic = crate::wall::wic().ok()?;
    let picture: IWICBitmapSource = crate::wall::decode(&wic, &std::fs::read(file).ok()?).ok()?.cast().ok()?;
    let (mut w, mut h) = (0, 0);
    unsafe { picture.GetSize(&mut w, &mut h) }.ok()?;
    let (w, h) = winrust_common::groups::fit(w, h, n);
    let small = crate::wall::scaled(&wic, &picture, w, h).ok()?;
    gpu.bitmap(n, n, &winrust_common::groups::centred(&small, w, h, n)).ok()
}

/// Windows' icon for a pin target (an exe or shortcut path, a `::{CLSID}` folder, or a Store app id `Family!App`), as a
/// `px`-pixel bitmap. Needs COM on the calling thread.
pub fn shell_icon(gpu: &Gpu, target: &str, px: i32) -> Result<ID2D1Bitmap1> {
    gpu.bitmap(px as u32, px as u32, &icon_pixels(target, px)?)
}

/// The icon file an Internet shortcut names: Steam's game shortcuts point at a `steam:` link, whose icon is Steam's.
fn url_icon(target: &str) -> Option<String> {
    let lower = target.to_ascii_lowercase();
    let text = lower.ends_with(".url").then(|| std::fs::read_to_string(target).ok()).flatten()?;
    let file = text.lines().find_map(|l| l.strip_prefix("IconFile=")).map(str::trim)?;
    std::path::Path::new(file).is_file().then(|| file.to_string())
}

/// The same icon as premultiplied BGRA pixels, for a thread without the GPU.
pub fn icon_pixels(target: &str, px: i32) -> Result<Vec<u8>> {
    let name = if target.contains('!') && !target.contains('\\') { format!(r"shell:AppsFolder\{target}") } else { url_icon(target).unwrap_or_else(|| target.to_string()) };
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(name), None)?;
        let hbmp = factory.GetImage(SIZE { cx: px, cy: px }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)?;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: px, biHeight: -px, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (px * px * 4) as usize];
        let dc = GetDC(None);
        let rows = GetDIBits(dc, hbmp, 0, px as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(hbmp.into());
        if rows == 0 {
            return Err(windows::core::Error::from_thread());
        }
        Ok(pixels)
    }
}
