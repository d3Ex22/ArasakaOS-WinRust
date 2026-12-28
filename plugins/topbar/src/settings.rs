//! topbar: the bar's settings window (the gear, "Bar settings" in the bar's right-click menu): sections on the left, the
//! rows of the chosen one on the right, drawn like rust-settings in the WinRust style. Every change applies at once.
//! Keys: Up/Down move, Left/Right pick in a row of choices, Enter/Space switch, Tab goes between the two sides, Esc closes.
use super::*;
use std::rc::Rc;
#[path = "manage.rs"]
mod manage;
#[path = "pictures.rs"]
mod pictures;
#[path = "studio.rs"]
mod studio;
#[path = "bench.rs"]
pub(crate) mod bench;
pub(crate) mod clock_format;

const CLASS: &str = "WinRustBarSettings"; // fg_covers() never takes it for a fullscreen app
const T_SWEEP: usize = 1;
const LAYOUT: usize = 12; // the section of the screen layout
const ESSENTIALS: usize = 13;
const BARS: usize = 14; // the dock's and the status bar's advanced settings
const DESK: usize = BARS + 1; // the desktop widgets' advanced settings
const ISLAND: usize = DESK + 1;
const SHOTS: usize = ISLAND + 1;
const BARMENU: usize = SHOTS + 1; // the bar's right-click menu: WinRust's bar only
const SEARCHING: usize = usize::MAX; // the row `EDIT` holds while the search field at the top of the list is typed in

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Search,
    Side(usize),
    Row(usize),
    MenuRow(usize), // a row of the Bar menu editor's picture of the menu
    Chip(usize, usize),
    Swatch(usize, usize),
    Btn(usize, usize),
    Field(usize),
    Slider(usize),
    Wheel(usize),
    Reset, // the section's reset, at the top right corner of the content
}

/// A picture to pick in a grid: a family, a palette, a layout.
struct Tile {
    name: String,
    sub: String,
    on: bool,
    art: Rc<dyn Fn(HDC, RECT)>,
}

enum Kind {
    Head,
    Sub, // a sub-section's caption inside an open section's card
    MenuList, // the Bar menu editor's picture of the menu: it grows to fit the menu it draws
    Radio(bool),
    Toggle(bool),
    Choice(Vec<String>, Option<usize>), // chips at the right end, the current one lit
    Action,
    Note, // a line to read: no click, no chevron
    Fold(bool), // an action that shows or hides the rows under it
    Danger,
    Tiles(Vec<Tile>, usize, i32), // columns, tile height; a click on tile k runs the row with k
    Slider { min: i32, max: i32, step: i32, v: i32, show: Rc<dyn Fn(i32) -> String> }, // runs the row with the value on release
    Preview,
    Wheel(u32), // runs the row with the colour on release
}

/// A small button at the right end of a row: a Segoe glyph or a short text.
struct Btn {
    label: String,
    on: bool,
    act: Rc<dyn Fn()>,
}

struct Row {
    label: String,
    hint: String,
    kind: Kind,
    swatch: Option<u32>,
    confirm: bool, // a second click does it ("click again")
    act: Rc<dyn Fn(usize)>, // the chip's index for a Choice, 0 otherwise
    pics: Vec<Option<Rc<[u8]>>>, // a picture before the label, or one per chip of a Choice
    h: i32, // logical px
    el: Option<winrust_common::theme::Element>, // outlined in the preview while the row is hovered
    colors: Option<(Vec<u32>, Option<usize>, Rc<dyn Fn(u32)>)>, // swatches to pick from, the current one lit
    field: Option<(String, Rc<dyn Fn(&str)>)>, // a line to type in, given back on Enter
    btns: Vec<Btn>,
    key: String, // the look.txt token it sets
    set: bool,   // set apart from the default: marked
    below: bool, // a Choice's chips always on lines under the label
    off: bool,   // greyed: another setting keeps it from doing anything, the hint says which
    inside: bool, // a note that belongs to the setting above it, in its card
}

impl Row {
    fn new(label: impl Into<String>, kind: Kind, act: impl Fn(usize) + 'static) -> Row {
        let h = match &kind {
            Kind::Tiles(t, cols, th) => studio::tiles_h(t, *cols, *th),
            Kind::Preview => lpx(dims().preview),
            Kind::Wheel(_) => lpx(dims().wheel_row),
            Kind::Sub => lpx(dims().sub),
            _ => lpx(dims().row),
        };
        Row { label: label.into(), hint: String::new(), kind, swatch: None, confirm: false, act: Rc::new(act), pics: Vec::new(), h, el: None, colors: None, field: None, btns: Vec::new(), key: String::new(), set: false, below: false, off: false, inside: false }
    }
    fn el(mut self, e: winrust_common::theme::Element) -> Row {
        self.el = Some(e);
        self
    }
    fn colors(mut self, c: Vec<u32>, cur: Option<usize>, f: impl Fn(u32) + 'static) -> Row {
        self.colors = Some((c, cur, Rc::new(f)));
        self
    }
    fn field(mut self, text: impl Into<String>, f: impl Fn(&str) + 'static) -> Row {
        self.field = Some((text.into(), Rc::new(f)));
        self
    }
    fn btn(mut self, label: impl Into<String>, on: bool, f: impl Fn() + 'static) -> Row {
        self.btns.push(Btn { label: label.into(), on, act: Rc::new(f) });
        self
    }
    fn hint(mut self, h: impl Into<String>) -> Row {
        self.hint = h.into();
        self
    }
    fn swatch(mut self, c: u32) -> Row {
        self.swatch = Some(c);
        self
    }
    fn below(mut self) -> Row {
        self.below = true;
        self
    }
    fn inside(mut self) -> Row {
        self.inside = true;
        self
    }
    fn pics(mut self, p: Vec<Option<Rc<[u8]>>>) -> Row {
        self.pics = p;
        self
    }
    /// Greyed, with why in its hint, while `why` says another setting keeps it from doing anything.
    fn unless(mut self, why: Option<&str>) -> Row {
        if let Some(w) = why {
            (self.off, self.hint) = (true, w.into());
        }
        self
    }
    /// A setting, greyed or not.
    fn setting(&self) -> bool {
        !matches!(self.kind, Kind::Head | Kind::Note | Kind::Sub)
    }
    fn live(&self) -> bool {
        self.setting() && !self.off
    }
    /// In the card of the rows around it.
    fn carded(&self) -> bool {
        self.setting() || self.inside || matches!(self.kind, Kind::Sub)
    }
}

/// A search result's label: the element or caption it stands under, the sub-section too when only it was matched.
fn found_label(under: &str, part: &str, label: &str, words: &[String]) -> String {
    let matched = |t: &str| words.iter().any(|w| t.to_lowercase().contains(w.as_str()));
    let part = (!part.is_empty() && !matched(label) && matched(part)).then_some(part);
    [(!under.is_empty()).then_some(under), part, Some(label)].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn head(label: &str) -> Row {
    Row::new(label, Kind::Head, |_| {})
}
fn sub(label: &str) -> Row {
    Row::new(label, Kind::Sub, |_| {})
}
fn radio(label: impl Into<String>, on: bool, f: impl Fn() + 'static) -> Row {
    Row::new(label, Kind::Radio(on), move |_| f())
}
fn toggle(label: impl Into<String>, on: bool, f: impl Fn() + 'static) -> Row {
    Row::new(label, Kind::Toggle(on), move |_| f())
}

/// A row picking one of `opts` for `key` in theme.json's `section`: `opts[default]` when it names none.
fn theme_choice(json: &str, section: &'static str, key: &'static str, label: &str, opts: &[(&'static str, &str)], default: usize, then: fn()) -> Row {
    let set = winrust_common::arasaka::theme_value(json, Some(section), key);
    let cur = opts.iter().map(|o| o.0).find(|v| set.as_deref().is_some_and(|s| s.trim_matches('"') == *v)).unwrap_or(opts[default].0);
    let opts: Vec<_> = opts.iter().map(|&(v, l)| (v, l.to_string())).collect();
    choice(label, &opts, cur, move |v| {
        report(winrust_common::arasaka::set_theme_value(Some(section), key, &format!("\"{v}\"")));
        then();
    })
}

fn choice<T: Copy + PartialEq + 'static>(label: &str, opts: &[(T, String)], cur: T, f: impl Fn(T) + 'static) -> Row {
    let vals: Vec<T> = opts.iter().map(|o| o.0).collect();
    Row::new(label, Kind::Choice(opts.iter().map(|o| o.1.clone()).collect(), vals.iter().position(|&v| v == cur)), move |i| {
        if let Some(&v) = vals.get(i) {
            f(v)
        }
    })
}
fn flip(o: Opt) {
    crate::set_opt(o, (crate::opt(o) == 0) as u32);
}

/// The timer of the middle button's autoscroll.
const MID_TIMER: usize = 2;

/// Middle-button autoscroll, the way the browser does it: a middle click anchors a mark, the pointer's
/// distance from it scrolls the rows at that speed, any button or key lets go again.
unsafe fn autoscroll(h: HWND, on: bool, x: i32, y: i32) {
    if on && !MID_ON.get() {
        MID_ON.set(true);
        MIDS.set((x, y));
        MID_V.set(0);
        SetCapture(h);
        SetTimer(h, MID_TIMER, 16, None);
        InvalidateRect(h, null(), 0);
    } else if !on && MID_ON.get() {
        MID_ON.set(false);
        ReleaseCapture();
        KillTimer(h, MID_TIMER);
        InvalidateRect(h, null(), 0);
    }
}

/// The sections with a reset of their own at the top right corner: the bar's plain settings. The look's sections
/// are the theme's, which keeps its own history, and the Reset section is all reset.
fn resettable(s: usize) -> bool {
    matches!(s, 2 | 3 | 4 | 5 | ISLAND | SHOTS | BARMENU)
}

/// Puts every setting of section `s` back to what a fresh install shows there.
unsafe fn reset_section(h: HWND, s: usize) {
    use i18n::style::{self as st, Side};
    RESET_ARMED.set(false);
    InvalidateRect(h, null(), 0);
    if bar_settings_locked() && s != 5 {
        return; // the policy forbids changing bar settings: their reset too, as in `activate`
    }
    macro_rules! off {
        ($($o:expr),*) => {{ $(crate::set_opt($o, 0));* }};
    }
    run(h, || match s {
        2 => {
            report(st::set_side(Side::Bottom));
            report(st::set_bar_size(1));
            report(st::set_icon_size(60));
            report(st::set_autohide_mode(st::AutoHide::Off));
            report(st::set_floating(false));
            off!(Opt::HideDelay, Opt::FitContent, Opt::AppIconPx, Opt::NavigationIconPx, Opt::NoIconContrast, Opt::IndicatorStyle, Opt::FontPct, Opt::FloatDock, Opt::Spacing, Opt::TrayIconPx);
            reload_icons();
            refresh_buttons();
            second::invalidate();
            relook(true);
        }
        3 => {
            report(st::set_align_left(!i18n::win11()));
            report(st::set_start_left(false));
            report(st::set_tray_all(false));
            off!(Opt::StartFirst, Opt::NeverCombine, Opt::NoSearch, Opt::SearchPill, Opt::NoTaskView, Opt::NoStore, Opt::StartGrid, Opt::StartAll, Opt::StartRecent, Opt::NoDiscordCount, Opt::Keyboard, Opt::NoGear, Opt::NoStartPins, Opt::RecycleBin, Opt::PowerOrder, Opt::CpuWidget, Opt::MemWidget, Opt::GpuWidget, Opt::NetWidget, Opt::CompactStats);
            crate::set_power_shown(true);
            refresh_buttons();
            second::invalidate();
            relook(true);
        }
        4 => {
            crate::set_stick(false);
            report(st::set_alttab_per_monitor(false));
            off!(Opt::OwnMonitor, Opt::MenuClick, Opt::GroupClick, Opt::MidNew, Opt::DragCancel, Opt::NoDragSnap, Opt::NoKill, Opt::BigAltTab, Opt::NoAltHover, Opt::NoToasts, Opt::GameWinOff, Opt::SecondNoStart, Opt::SecondNoPins, Opt::SecondNoTray, Opt::SecondNoClock);
            crate::barmon::set_chosen("");
            second::set_enabled(true);
            second::invalidate();
            crate::refresh_windows();
            relook(false);
        }
        5 => {
            // the default is Windows' own display language: the choice file goes away, the reload follows Windows
            _ = std::fs::remove_file(i18n::lang_dir().join("lang.txt"));
            i18n::reload_lang();
            InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0);
        }
        ISLAND => {
            off!(Opt::Island, Opt::IslandNotch, Opt::IslandStats, Opt::IslandSpeed, Opt::IslandDelay, Opt::IslandQuiet, Opt::IslandFullscreen);
            island::update();
        }
        SHOTS => off!(Opt::NoSnip, Opt::ShotAlways, Opt::PrtScRegion, Opt::ShotNoClip, Opt::ShotNoFile, Opt::ShotFormat, Opt::ShotQuality, Opt::ShotUpload, Opt::ShotKey, Opt::RecNoSound),
        BARMENU => {
            _ = std::fs::remove_file(crate::barmenu::file());
            _ = std::fs::remove_file(crate::arrange::lock_file());
            crate::arrange::LOCK.store(0xFF, Relaxed);
            off!(Opt::NoMenuHints);
        }
        _ => {}
    });
}

/// True when the "Prevent changes to Taskbar and Start Menu Settings" GPO is on: the bar's settings are read-only.
fn bar_settings_locked() -> bool {
    i18n::policy::read_shell_policy().no_set_taskbar
}

thread_local! {
    static WIN: Cell<HWND> = const { Cell::new(null_mut()) };
    static SEC: Cell<usize> = const { Cell::new(0) };
    static FOCUS: Cell<Option<usize>> = const { Cell::new(None) }; // the keyboard's row in the content
    static IN_SIDE: Cell<bool> = const { Cell::new(true) }; // the keyboard is in the section list
    static KEYS: Cell<bool> = const { Cell::new(false) }; // the last input was a key: the focus ring shows
    static HOVER: Cell<Option<Hit>> = const { Cell::new(None) };
    static HOVER_AT: Cell<Option<std::time::Instant>> = const { Cell::new(None) }; // the hover's sweep started then; None: no sweep
    static SCROLL: Cell<i32> = const { Cell::new(0) }; // logical px
    static ARMED: Cell<Option<usize>> = const { Cell::new(None) }; // the confirm row clicked once
    static RESET_ARMED: Cell<bool> = const { Cell::new(false) }; // the section reset was clicked once (it asks twice)
    static MID_ON: Cell<bool> = const { Cell::new(false) }; // the middle button's autoscroll is on
    static MIDS: Cell<(i32, i32)> = const { Cell::new((0, 0)) }; // its anchor (device px)
    static MID_V: Cell<i32> = const { Cell::new(0) }; // the last step it took (logical px a tick)
    static HITS: RefCell<Vec<(RECT, Hit)>> = const { RefCell::new(Vec::new()) }; // what the last paint drew where
    static JSON: RefCell<Option<String>> = const { RefCell::new(None) }; // theme.json as last read; None: read it again
    static LOOKS: RefCell<Option<Result<Vec<i18n::style::Theme>, String>>> = const { RefCell::new(None) }; // the saved looks, likewise
    static ERR: RefCell<String> = const { RefCell::new(String::new()) }; // the last failed write, shown in place of the section's subtitle
    static FONTS: Cell<Option<((u32, &'static str, u32), [HFONT; 5])>> = const { Cell::new(None) }; // made for this scale and face
    static DRAG: Cell<Option<(usize, i32)>> = const { Cell::new(None) }; // the slider held down and its value so far
    static EDIT: RefCell<Option<(usize, String)>> = const { RefCell::new(None) }; // the field being typed in and its text
    static SEARCH: RefCell<String> = const { RefCell::new(String::new()) };
    static LAID: RefCell<(i32, Vec<(String, i32)>)> = const { RefCell::new((0, Vec::new())) }; // the content width, and each row's label with the lines it took under it
    static PAINTED: RefCell<Option<Rc<Vec<Row>>>> = const { RefCell::new(None) }; // the rows the last paint drew
}

/// The painted rows may no longer be what `rows` gives: set by anything but the pointer and the paint itself, workers
/// included. A hover sweep paints at frame rate, and a section's rows take a millisecond or two to build, a search more.
static ROWS_STALE: AtomicBool = AtomicBool::new(true);

unsafe fn painted_rows() -> Rc<Vec<Row>> {
    if ROWS_STALE.swap(false, Relaxed) || PAINTED.with_borrow(Option::is_none) {
        PAINTED.set(Some(Rc::new(rows(SEC.get()))));
    }
    PAINTED.with_borrow(|p| p.clone().unwrap())
}

/// The window's look: the apps' element, which the settings follow live.
fn apps() -> winrust_common::theme::Look {
    winrust_common::theme::of(winrust_common::theme::Element::Apps)
}

/// The window's sizes and tints: the apps' look's settings dims.
fn dims() -> winrust_common::theme::SettingsDims {
    apps().settings()
}

/// A size of the dims in logical px.
fn lpx(v: f32) -> i32 {
    v.round() as i32
}

/// A size of the dims in device px.
fn dpx(v: f32) -> i32 {
    sc(lpx(v))
}

fn pal() -> winrust_common::style::Pal {
    apps().pal()
}

fn card() -> u32 {
    let (p, l) = (pal(), apps());
    if l.light { l.roles.raised } else { mix(p.bg, p.text, dims().card_tint) }
}

fn on_accent() -> u32 {
    apps().on_accent
}

/// Drops what was read from disk: the next paint reads it again.
fn refresh() {
    JSON.set(None);
    LOOKS.set(None);
    manage::forget();
}

/// Shows a failed write until the next action.
fn report(r: std::io::Result<()>) {
    if let Err(e) = r {
        ERR.set(format!("{}{e}", fr(t!("Не удалось сохранить: ", "Could not save: "), "Enregistrement impossible : ")));
    }
}

/// The saved looks, read once until the next refresh.
fn looks() -> Result<Vec<i18n::style::Theme>, String> {
    LOOKS.with_borrow_mut(|l| l.get_or_insert_with(|| i18n::style::themes().map_err(|e| e.to_string())).clone())
}

/// Body, title, small, caption and glyph fonts in the family's body and head faces, made again when the scale or the face
/// changes.
unsafe fn fonts() -> [HFONT; 5] {
    let key = (SCALE.get().to_bits(), winrust_common::look::ui_face(), dims().body.to_bits());
    if let Some((k, f)) = FONTS.get() {
        if k == key {
            return f;
        }
    }
    drop_fonts();
    let (head, weight) = winrust_common::look::head_face();
    let (face, head, gface) = (wide(key.1), wide(head), wide(winrust_common::style::icon_face()));
    let font = |f: &[u16], px: f32, wt: i32| CreateFontW(-dpx(px), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, CLEARTYPE_QUALITY as u32, 0, f.as_ptr());
    let d = dims();
    let f = [font(&face, d.body, FW_NORMAL as i32), font(&head, d.title, weight), font(&face, d.small, FW_NORMAL as i32), font(&head, d.caption, weight.max(FW_MEDIUM as i32)), font(&gface, d.glyph, FW_NORMAL as i32)];
    FONTS.set(Some((key, f)));
    f
}

unsafe fn drop_fonts() {
    if let Some((_, f)) = FONTS.take() {
        f.into_iter().for_each(|f| {
            DeleteObject(f);
        });
    }
}

/// French when WinRust's language is French: picked in lang.txt, or followed from Windows without one.
fn fr(s: &'static str, french: &'static str) -> &'static str {
    if lang!() == i18n::Lang::Fr { french } else { s }
}

/// What a search for `q` looks for: `q`, and its word in the other language, since the look.txt keys are English.
fn also(q: &str) -> Vec<String> {
    const SAME: &[(&str, &str)] = &[
        ("glass", "verre"), ("blur", "flou"), ("translucent", "translucide"), ("opacity", "opacité"), ("size", "taille"),
        ("color", "couleur"), ("spacing", "espacement"), ("corner", "coin"), ("line", "trait"), ("text", "texte"),
        ("speed", "vitesse"), ("bar", "barre"), ("height", "hauteur"), ("strength", "force"), ("wallpaper", "fond"),
        ("icon", "icône"),
    ];
    let mut v = vec![q.to_string()];
    let names = |w: &str| q.contains(w) || (q.chars().nth(2).is_some() && w.starts_with(q));
    for &(en, fr) in SAME {
        if names(en) {
            v.push(fr.into());
        }
        if names(fr) {
            v.push(en.into());
        }
    }
    v
}

fn arasaka() -> bool {
    BAR.load(Relaxed) == 0
}

/// The sections on the list: arasaka-shell's look, layout and motions first.
fn shown() -> Vec<usize> {
    if arasaka() { vec![ESSENTIALS, 0, LAYOUT, BARS, DESK, 7, 1, 8, 9, manage::GROUPS, manage::ACTIONS, 3, 4, 5, 6] } else { vec![0, 1, 2, 3, 4, ISLAND, SHOTS, BARMENU, 5, 6, 7, 8, 9] }
}

/// `fill`'s corner: the family's tile corner. A control's would make a capsule of a card in Neon.
const CUT: i32 = 1;

/// A box, square with `cut` 0, else in the family's tile corner.
unsafe fn fill(dc: HDC, r: RECT, c: u32, cut: i32) {
    winrust_common::look::chamfer(dc, r, c, if cut == 0 { 0 } else { winrust_common::look::corner(winrust_common::theme::Cut::Tile, r.bottom - r.top) });
}

/// A control (radio, toggle, chip, swatch) in the family's control shape.
unsafe fn ctl(dc: HDC, r: RECT, c: u32) {
    winrust_common::look::chamfer(dc, r, c, corner(r));
}

fn corner(r: RECT) -> i32 {
    winrust_common::look::corner(winrust_common::theme::Cut::Control, r.bottom - r.top)
}

fn snip_toggle_label(snip: i18n::shortcuts::Shortcut, shot: i18n::shortcuts::Shortcut) -> String {
    match (snip.is_none(), shot.is_none()) {
        (true, true) => t!("Перехватывать снимки экрана", "Intercept screenshots", ja: "スクリーンショットを横取り", pt: "Interceptar capturas de tela", zh: "接管截图", tw: "接管截圖").into(),
        (true, false) => tf!("Перехватывать {}", "Intercept {}", ja: "{} を横取り", pt: "Interceptar {}", zh: "接管 {}", tw: "接管 {}", shot.format()),
        (false, true) => tf!("Перехватывать {}", "Intercept {}", ja: "{} を横取り", pt: "Interceptar {}", zh: "接管 {}", tw: "接管 {}", snip.format()),
        (false, false) => tf!("Перехватывать {} / {}", "Intercept {} / {}", ja: "{} / {} を横取り", pt: "Interceptar {} / {}", zh: "接管 {} / {}", tw: "接管 {} / {}", snip.format(), shot.format()),
    }
}

pub unsafe fn invalidate() {
    let h = WIN.get();
    if !h.is_null() && IsWindow(h) != 0 {
        InvalidateRect(h, null(), 0);
    }
}

fn title() -> &'static str {
    fr(t!("Настройки ArasakaOS", "ArasakaOS settings"), "Paramètres d'ArasakaOS")
}

/// (glyph, name, what it holds) of each section, in order.
fn sections() -> [(&'static str, &'static str, &'static str); 19] {
    [
        ("\u{E790}", fr(t!("Стиль и цвета", "Style and colors"), "Style et couleurs"), fr(t!("Семейство, палитра, акценты и настройка каждого элемента", "A family, a palette, your accents, and a setting per element"), "Une famille, une palette, vos accents, et un réglage par élément")),
        ("\u{E8F1}", fr(t!("Мои стили", "My styles"), "Mes styles"), fr(t!("Свои наборы на любое настроение", "Your own looks for any mood", ja: "気分に合わせたオリジナルの外観", pt: "Suas próprias aparências para qualquer humor", zh: "随心保存自己的外观", es: "Tus propias apariencias para cada momento", de: "Eigene Designs für jede Stimmung", tr: "Her ruh hâline bir görünüm", tw: "依心情儲存自己的外觀", ko: "원하는 모양을 저장하고 다시 사용"), "Vos propres styles, selon l'humeur")),
        ("\u{E740}", fr(t!("Положение и размер", "Position and size", ja: "位置とサイズ", pt: "Posição e tamanho", zh: "位置与大小", es: "Posición y tamaño", de: "Position und Größe", tr: "Konum ve boyut", tw: "位置與大小", ko: "위치 및 크기"), "Position et taille"), fr(t!("У какого края экрана и насколько крупно", "Which edge of the screen, and how big", ja: "画面のどの端に置くか、どのくらいの大きさか", pt: "Em qual borda da tela e de que tamanho", zh: "位于屏幕哪一边，以及大小", es: "En qué borde de la pantalla y de qué tamaño", de: "An welchem Bildschirmrand und wie groß", tr: "Ekranın hangi kenarında, ne kadar büyük?", tw: "螢幕的哪一側，以及大小", ko: "작업 표시줄을 둘 화면 가장자리와 크기"), "Masquage et taille de la barre")),
        ("\u{E8A9}", fr(t!("Кнопки на панели", "Buttons on the bar", ja: "バーのボタン", pt: "Botões na barra", zh: "任务栏按钮", es: "Botones de la barra", de: "Schaltflächen in der Leiste", tr: "Çubuktaki düğmeler", tw: "工作列按鈕", ko: "작업 표시줄 버튼"), "Boutons de la barre"), fr(t!("Где они стоят и какие видны", "Where they sit and which are shown", ja: "ボタンの位置と表示するもの", pt: "Onde ficam e quais aparecem", zh: "按钮的位置以及显示哪些", es: "Dónde van y cuáles se muestran", de: "Wo sie stehen und welche angezeigt werden", tr: "Nerede duracaklar ve hangileri görünecek?", tw: "按鈕的位置與顯示項目", ko: "버튼 위치와 표시할 항목"), "Leur place et lesquels sont affichés")),
        ("\u{E7F4}", fr(t!("Окна и уведомления", "Windows and notifications", ja: "ウィンドウと通知", pt: "Janelas e notificações", zh: "窗口与通知", es: "Ventanas y notificaciones", de: "Fenster und Benachrichtigungen", tr: "Pencereler ve bildirimler", tw: "視窗與通知", ko: "창 및 알림"), "Fenêtres et notifications"), fr(t!("Как ведут себя окна, мониторы и уведомления", "How windows, monitors and notifications behave", ja: "ウィンドウ、モニター、通知の動作", pt: "Como janelas, monitores e notificações se comportam", zh: "窗口、显示器和通知的行为", es: "Cómo se comportan las ventanas, los monitores y las notificaciones", de: "Wie sich Fenster, Monitore und Benachrichtigungen verhalten", tr: "Pencereler, ekranlar ve bildirimler nasıl davransın?", tw: "視窗、顯示器與通知的運作方式", ko: "창, 모니터 및 알림 동작 설정"), "Le comportement des fenêtres, des écrans et des notifications")),
        ("\u{E774}", fr(t!("Язык", "Language", ja: "言語", pt: "Idioma", zh: "语言", es: "Idioma", de: "Sprache", tr: "Dil", tw: "語言", ko: "언어"), "Langue"), fr(t!("Язык всех программ WinRust", "The language of every WinRust program", ja: "すべての WinRust プログラムの言語", pt: "O idioma de todos os programas da WinRust", zh: "所有 WinRust 程序的语言", es: "El idioma de todos los programas de WinRust", de: "Die Sprache aller WinRust-Programme", tr: "Tüm WinRust programlarının dili", tw: "所有 WinRust 程式的語言", ko: "모든 WinRust 프로그램의 언어"), "La langue de tous les programmes WinRust")),
        ("\u{E777}", fr(t!("Сброс", "Reset", ja: "リセット", pt: "Restaurar", zh: "重置", es: "Restablecer", de: "Zurücksetzen", tr: "Sıfırla", tw: "重設", ko: "초기화"), "Réinitialiser"), fr(t!("Стиль, расположение, анимации, панель. Сохранённые стили останутся", "Style, layout, animations, bar. Saved styles stay", ja: "スタイル、レイアウト、アニメーション、バー。保存したスタイルは残ります", pt: "Estilo, disposição, animações, barra. Os estilos salvos permanecem", zh: "样式、布局、动画、任务栏。已保存的样式保留"), "Style, disposition, animations, barre. Les styles enregistrés restent")),
        ("\u{E768}", fr(t!("Анимации и ожидание", "Animations and idle"), "Animations et veille"), fr(t!("Движения ArasakaOS и умное ожидание", "ArasakaOS motions and smart idle"), "Les mouvements d'ArasakaOS et la veille intelligente")),
        ("\u{ECA5}", fr(t!("Виджеты", "Widgets", ja: "ウィジェット", pt: "Widgets", zh: "小组件", tr: "Araçlar", tw: "小工具", ko: "위젯"), "Widgets"), fr(t!("Что показывает рабочий стол ArasakaOS", "What the ArasakaOS desktop shows"), "Ce que le bureau d'ArasakaOS affiche")),
        ("\u{E8B9}", fr(t!("Значки", "Icons", ja: "アイコン", pt: "Ícones", zh: "图标", es: "Iconos", de: "Symbole", tr: "Simgeler", tw: "圖示", ko: "아이콘"), "Icônes"), fr(t!("Свободные наборы значков для дока и меню", "Free icon sets for the dock and menus"), "Des jeux d'icônes libres pour le dock et les menus")),
        ("\u{E71D}", fr(t!("Группы приложений", "App groups"), "Groupes d'applications"), fr(t!("Группы рельса, их приложения и значки", "The rail's groups, their apps and icons"), "Les groupes du rail, leurs applications et leurs icônes")),
        ("\u{E945}", fr(t!("Быстрые действия", "Quick actions"), "Actions rapides"), fr(t!("Кнопки внизу рабочего стола", "The buttons at the bottom of the desktop"), "Les boutons en bas du bureau")),
        ("\u{E80A}", fr(t!("Расположение", "Layout"), "Disposition"), fr(t!("Где стоят панели и виджеты", "Where the bars and widgets go"), "Où vont les barres et les widgets")),
        ("\u{E734}", fr("Essentials", "L'essentiel"), fr("The settings that matter most, and a search through all of them", "Les réglages qui comptent le plus, et une recherche dans tous")),
        ("\u{E8A1}", fr("Dock and status bar", "Dock et barre d'état"), fr("Every size, distance and style of the two bars, their hiding, and the fine-tuning", "Chaque taille, distance et style des deux barres, leur masquage, et les réglages fins")),
        ("\u{E80F}", fr("Desktop", "Bureau"), fr("The widgets' sizes, the Japanese script, and each widget's fine-tuning", "La taille des widgets, l'écriture japonaise, et les réglages fins de chaque widget")),
        ("\u{E7F8}", t!("Динамический остров", "Dynamic Island", ja: "ダイナミック アイランド", pt: "Ilha dinâmica", zh: "灵动岛", tw: "動態島"), t!("Капсула вверху экрана: часы, музыка, батарея", "A pill at the top of the screen: clock, music, battery", ja: "画面上部のピル: 時計、音楽、バッテリー", pt: "Uma cápsula no topo da tela: relógio, música, bateria", zh: "屏幕顶部的胶囊：时钟、音乐、电池", tw: "螢幕頂端的膠囊列：時鐘、音樂、電池")),
        ("\u{E722}", t!("Снимки экрана", "Screenshots", tw: "螢幕擷取畫面"), t!("Клавиша, куда сохранять, формат и загрузка", "Hotkey, where to save, format and upload", tw: "快速鍵、儲存位置、格式與上傳")),
        ("\u{E700}", t!("Меню панели", "Bar menu", ja: "バーのメニュー", pt: "Menu da barra", zh: "任务栏菜单", es: "Menú de la barra", de: "Leistenmenü", fr: "Menu de la barre", tr: "Çubuk menüsü", tw: "工作列選單", ko: "작업 표시줄 메뉴"), t!("Что открывает правый клик по панели, и в каком порядке", "What a right click on the bar opens, and in what order", ja: "バーを右クリックしたときの項目とその順序", pt: "O que um clique direito na barra abre, e em que ordem", zh: "右键点击任务栏打开的内容及其顺序", es: "Lo que abre un clic derecho en la barra, y en qué orden", de: "Was ein Rechtsklick auf die Leiste öffnet, und in welcher Reihenfolge", fr: "Ce qu'ouvre un clic droit sur la barre, et dans quel ordre", tr: "Çubuğa sağ tıklamanın açtığı şey ve sırası", tw: "右鍵點擊工作列會開啟的項目及其順序", ko: "작업 표시줄을 오른쪽 클릭했을 때 열리는 항목과 순서")),
    ]
}

/// arasaka-shell's theme.json as on disk; it reads it again within two seconds.
fn read_theme_json() -> String {
    std::fs::read_to_string(winrust_common::arasaka::dir().join("theme.json")).unwrap_or_default()
}

/// theme.json as last read, for drawing.
fn theme_json() -> String {
    JSON.with_borrow_mut(|j| j.get_or_insert_with(read_theme_json).clone())
}

/// Turns a flag of theme.json over; a missing one counts as on.
/// A file to save to (`save`) or to read from, the usual dialog; None when cancelled.
pub(crate) unsafe fn pick_file(owner: HWND, save: bool, filter_text: &str, extension: &str, default: &str) -> Option<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::{OFN_FILEMUSTEXIST, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW, GetOpenFileNameW, GetSaveFileNameW};
    let mut buf = [0u16; windows_sys::Win32::Foundation::MAX_PATH as usize];
    let name = wide(if save { default } else { "" });
    buf[..name.len()].copy_from_slice(&name);
    // the filter needs its second 0: `wide` appends one, the text itself carries the first
    let filter = wide(filter_text);
    let defext = wide(extension);
    let mut ofn: OPENFILENAMEW = zeroed();
    ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    if save {
        ofn.lpstrDefExt = defext.as_ptr();
        ofn.Flags = OFN_OVERWRITEPROMPT;
    } else {
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
    }
    ofn.Flags |= windows_sys::Win32::UI::Controls::Dialogs::OFN_NOCHANGEDIR;
    (if save { GetSaveFileNameW(&mut ofn) } else { GetOpenFileNameW(&mut ofn) } != 0).then(|| {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
        String::from_utf16_lossy(&buf[..end])
    })
}

pub(crate) unsafe fn is_open() -> bool {
    let w = WIN.get();
    !w.is_null() && IsWindow(w) != 0 && IsWindowVisible(w) != 0 && IsIconic(w) == 0
}

fn flip_theme(section: &str, key: &str) {
    let on = winrust_common::arasaka::theme_value(&read_theme_json(), Some(section), key).is_none_or(|v| v != "false");
    report(winrust_common::arasaka::set_theme_value(Some(section), key, if on { "false" } else { "true" }));
}

pub(crate) fn style_name(s: i18n::style::Style) -> &'static str {
    use i18n::style::Style::*;
    match s {
        Normal => "Arasaka",
        Terminal => "Arasaka Terminal",
        Dock => "Orbital",
        Tiling => "Saburo",
        Road => "Bone",
        Ruby => "Crimson",
        Win98 => "Ghost",
        Win7 => "Neon",
        Win7Dark | Win11Light | Win11Dark | Mac | Sakura | Lagoon => s.title(),
    }
}

pub(crate) fn side_name(s: i18n::style::Side) -> &'static str {
    use i18n::style::Side::*;
    match s {
        Bottom => t!("Снизу", "Bottom", ja: "下", pt: "Embaixo", zh: "底部", es: "Abajo", de: "Unten", fr: "Bas", tr: "Alt", tw: "底部", ko: "아래"),
        Top => t!("Сверху", "Top", ja: "上", pt: "Em cima", zh: "顶部", es: "Arriba", de: "Oben", fr: "Haut", tr: "Üst", tw: "頂端", ko: "위"),
        Left => t!("Слева", "Left", ja: "左", pt: "Esquerda", zh: "左侧", es: "Izquierda", de: "Links", fr: "Gauche", tr: "Sol", tw: "左側", ko: "왼쪽"),
        Right => t!("Справа", "Right", ja: "右", pt: "Direita", zh: "右侧", es: "Derecha", de: "Rechts", fr: "Droite", tr: "Sağ", tw: "右側", ko: "오른쪽"),
    }
}

pub(crate) fn size_name(n: u8) -> &'static str {
    match n {
        3 => t!("Очень маленькая", "Very small", ja: "極小", pt: "Muito pequena", zh: "极小", es: "Muy pequeña", de: "Sehr klein", fr: "Très petite", tr: "Çok küçük", tw: "極小", ko: "아주 작게"),
        0 => t!("Маленькая", "Small", ja: "小", pt: "Pequena", zh: "小", es: "Pequeña", de: "Klein", fr: "Petite", tr: "Küçük", tw: "小", ko: "작게"),
        2 => t!("Большая", "Large", ja: "大", pt: "Grande", zh: "大", es: "Grande", de: "Groß", fr: "Grande", tr: "Büyük", tw: "大", ko: "크게"),
        _ => t!("Обычная", "Normal", ja: "標準", pt: "Normal", zh: "正常", cs: "Normální", es: "Normal", de: "Normal", fr: "Normale", tr: "Normal", tw: "正常", ko: "보통"),
    }
}

/// Repaints the bar in the new look; `moved` = its place or size may have changed too.
pub(crate) unsafe fn relook(moved: bool) {
    let bar = BAR.load(Relaxed) as HWND;
    if bar.is_null() {
        // `--settings` on its own: arasaka-shell builds its dock again from these settings
        PostMessageW(HWND_BROADCAST, winrust_common::style::msg(), 0, 0);
        return;
    }
    place(bar);
    if moved {
        bar_anim(bar);
    }
    apply_opacity(bar);
    InvalidateRect(bar, null(), 0);
}

/// Bar transparency. Below 100 % only the background fades: the bar is then drawn with per-pixel alpha (see `present`).
pub(crate) unsafe fn apply_opacity(hwnd: HWND) {
    // a window of Liquid Glass shows its frames with UpdateLayeredWindow itself (liquid.rs)
    if !GetPropW(hwnd, crate::wide("liquid").as_ptr()).is_null() {
        return;
    }
    layer(hwnd, i18n::style::bar_opacity() < 100);
}

/// WinRust's own bar shows the processor, memory, graphics and network load; ArasakaOS has its gauges on the desktop
/// instead.
fn bar_widgets() -> [Row; 6] {
    let tb = |o: Opt| move || {
        flip(o);
        crate::widgets::poll();
        unsafe { relook(true) };
    };
    let cpu = [
        (0, t!("Выкл.", "Off", fr: "Désactivé", ja: "オフ", pt: "Desligado", zh: "关", tw: "關閉").to_string()),
        (1, "%".to_string()),
        (2, t!("График", "Graph", ja: "グラフ", pt: "Gráfico", zh: "波形", tw: "圖表").to_string()),
    ];
    [
        head(t!("Виджеты", "Widgets", ja: "ウィジェット", pt: "Widgets", zh: "小组件", tr: "Araçlar", tw: "小工具", ko: "위젯")),
        choice(t!("Загрузка процессора", "Processor load", ja: "CPU 使用率", pt: "Uso do processador", zh: "处理器占用", es: "Carga del procesador", de: "Prozessorauslastung", fr: "Charge du processeur", tr: "İşlemci yükü", tw: "處理器使用率", ko: "CPU 사용량"), &cpu, crate::opt(Opt::CpuWidget), |v| {
            crate::set_opt(Opt::CpuWidget, v);
            crate::widgets::poll();
            unsafe { relook(true) };
        }),
        toggle(t!("Занятая память", "Memory in use", ja: "メモリ使用率", pt: "Memória em uso", zh: "内存占用", es: "Memoria en uso", de: "Belegter Arbeitsspeicher", fr: "Mémoire utilisée", tr: "Kullanılan bellek", tw: "記憶體使用率", ko: "메모리 사용량"), crate::opt(Opt::MemWidget) != 0, tb(Opt::MemWidget)),
        toggle(t!("Загрузка видеокарты", "Graphics card load", ja: "GPU 使用率", pt: "Uso da placa de vídeo", zh: "显卡占用", es: "Carga de la GPU", de: "GPU-Auslastung", fr: "Charge du GPU", tr: "Ekran kartı yükü", tw: "GPU 使用率", ko: "GPU 사용량"), crate::opt(Opt::GpuWidget) != 0, tb(Opt::GpuWidget)),
        toggle(t!("Скорость сети", "Network speed", ja: "ネットワーク速度", pt: "Velocidade da rede", zh: "网速", es: "Velocidad de red", de: "Netzwerkgeschwindigkeit", fr: "Débit réseau", tr: "Ağ hızı", tw: "網路速度", ko: "네트워크 속도"), crate::opt(Opt::NetWidget) != 0, tb(Opt::NetWidget)),
        // compact: the two readings share one pill, CPU over RAM, instead of two pills of the row
        toggle(t!("CPU и RAM в одной кнопке", "Compact CPU and RAM", ja: "CPU と RAM を 1 枚に", pt: "CPU e RAM compactos", zh: "CPU 与 RAM 合并为一张卡片", es: "CPU y RAM compactos", de: "CPU und RAM kompakt", fr: "CPU et RAM compacts", tr: "Kompakt CPU ve RAM", tw: "CPU 與 RAM 合併為一張卡片", ko: "CPU·RAM 한 장으로"), crate::opt(Opt::CompactStats) != 0, || {
            flip(Opt::CompactStats);
            crate::widgets::poll();
            unsafe { relook(true) };
        }).hint(t!("одна кнопка: процессор над памятью", "one pill: the processor over the memory", ja: "1 枚に: CPU の上にメモリ", pt: "um cartão: CPU sobre a memória", zh: "一张卡片：处理器在上，内存在下", es: "una tarjeta: CPU sobre la memoria", de: "eine Karte: Prozessor über dem Speicher", fr: "une carte : CPU au-dessus de la mémoire", tr: "tek kart: işlemci belleğin üstünde", tw: "一張卡片：處理器在上，記憶體在下", ko: "한 장: CPU 위, 메모리 아래")),
    ]
}

fn pct(v: impl std::fmt::Display) -> String {
    format!("{v} %")
}

/// Marks a setting arasaka-shell only takes by starting again.
fn restarts(r: Row) -> Row {
    if arasaka() { r.hint(fr("restarts the desktop", "relance le bureau")) } else { r }
}

/// arasaka-shell's elevated key helper, off unless turned on, and what the key hooks measured: a session with it on
/// shows whether it ever held the keyboard up.
fn key_helper_rows() -> [Row; 2] {
    let stats = if winrust_common::bench::on() { None } else { winrust_common::arasaka::key_stats() };
    let diag = match stats {
        Some((_, true)) => fr(t!("Помощник устарел: снова запустите установку администратора", "Helper out of date: run the administrator install again"), "Assistant à mettre à jour : relancer l'installation administrateur").to_string(),
        Some(([ms, injected, late], false)) => tf!("Диагностика: клавиши ждали до {} мс · вставлено {} · сверх срока {}", "Diagnostic: keys waited up to {} ms · {} injected · {} past the timeout", fr: "Diagnostic : attente des touches jusqu'à {} ms · {} injectées · {} hors délai", ms, injected, late),
        None => fr(t!("Диагностика: нет измерений, ArasakaOS не запущена", "Diagnostic: nothing measured, ArasakaOS is not running"), "Diagnostic : aucune mesure, ArasakaOS n'est pas lancé").to_string(),
    };
    [
        toggle(fr(t!("Клавиши во время игры, запущенной от администратора", "Keys during a game run as administrator"), "Touches pendant un jeu lancé en administrateur"), crate::opt(Opt::ElevatedKeys) != 0, || flip(Opt::ElevatedKeys)).hint(fr(
            t!("Помощник администратора ловит Win, Alt+Tab и громкость. Нужна установка администратора", "An administrator helper catches Win, Alt+Tab and volume. Needs the administrator install"),
            "Un assistant administrateur capte Win, Alt+Tab et le volume. Demande l'installation administrateur",
        )),
        Row::new(diag, Kind::Note, |_| {}).inside(),
    ]
}

/// The bar hidden until needed, and how soon it hides: on its own page for WinRust's bar, with the bars for ArasakaOS.
fn hide_rows() -> [Row; 2] {
    use i18n::style::{self as st, AutoHide};
    let delays: Vec<_> = [500u32, 1000, 1500, 2000, 5000].into_iter().map(|ms| (ms, studio::shown(tf!("{} с", "{} s", ja: "{} 秒", pt: "{} s", zh: "{} 秒", tr: "{} sn", tw: "{} 秒", ko: "{}초", ms as f32 / 1000.0)))).collect();
    let mut modes = vec![
        (AutoHide::Off, fr(t!("Нет", "Off", ja: "オフ", pt: "Não", zh: "关闭", es: "No", de: "Aus", tr: "Kapalı", tw: "關閉", ko: "끔"), "Non").to_string()),
        (AutoHide::Always, fr(t!("Всегда", "Always", ja: "常に", pt: "Sempre", zh: "始终", es: "Siempre", de: "Immer", tr: "Her zaman", tw: "一律", ko: "항상"), "Toujours").to_string()),
    ];
    // hiding under windows is topbar's own: arasaka-shell's dock hides or stays
    if !arasaka() {
        modes.insert(1, (AutoHide::Smart, fr(t!("Под окном", "Under windows", ja: "重なる時", pt: "Sob janelas", zh: "被遮挡时", es: "Bajo ventanas", de: "Bei Fenstern", tr: "Pencerede", tw: "被遮擋時", ko: "창에 가릴 때"), "Sous fenêtre").to_string()));
    }
    [
        restarts(choice(fr(t!("Прятать панель, пока она не нужна", "Hide the bar until needed", ja: "必要なときだけバーを表示", pt: "Esconder a barra até ser necessária", zh: "不用时隐藏任务栏", es: "Ocultar la barra hasta que haga falta", de: "Leiste ausblenden, bis sie gebraucht wird", tr: "Gerekene kadar çubuğu gizle", tw: "不使用時自動隱藏工作列", ko: "필요할 때까지 작업 표시줄 숨기기"), "Masquer la barre jusqu'au besoin"), &modes, st::autohide_mode(), |m| {
            report(st::set_autohide_mode(m)); // the reserved strip comes or goes with it
            unsafe { relook(true) };
        })),
        choice(fr(t!("Прятать через", "Hide after", ja: "自動的に隠すまでの時間", pt: "Esconder após", zh: "隐藏延迟"), "Délai avant de masquer"), &delays, st::hide_delay(crate::opt(Opt::HideDelay), st::autohide() || !arasaka()), |ms| {
            crate::set_opt(Opt::HideDelay, ms);
            unsafe { relook(false) };
        })
        .hint(if arasaka() { fr(t!("И когда панель вызвана поверх приложения", "Also for a bar called back over an app", ja: "アプリの上に呼び出したバーにも適用", pt: "Também para uma barra chamada sobre um app", zh: "也适用于在应用上方唤出的任务栏"), "Aussi pour une barre rappelée par-dessus une app") } else { "" })
        .unless((!st::autohide() && !arasaka()).then(|| fr(t!("Только когда панель прячется", "Only while the bar hides"), "Seulement quand la barre se masque"))),
    ]
}

/// Height of the Bar menu editor's picture of the menu, in logical px: the menu's own paddings, its rows, and
/// the room a divider takes above the row it breaks.
fn menu_preview_h() -> i32 {
    let preview = crate::barmenu::shown(&crate::barmenu::order(), |_| true);
    12 + preview.iter().map(|(_, sep)| if *sep { 9 } else { 0 } + crate::fly::menu_row_h()).sum::<i32>()
}

/// The settings window while it waits for a new screenshot hotkey (0: it does not).
static RECORD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

thread_local! {
    /// Conflict message from the last rejected screenshot shortcut recording.
    static SHOT_CONFLICT: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Rejects a screenshot shortcut assignment if it collides with another active shortcut.
fn check_screenshot_shortcut(s: i18n::shortcuts::Shortcut, table: &i18n::shortcuts::Table, only_installed: bool) -> Result<(), i18n::shortcuts::Action> {
    match i18n::shortcuts::conflict_for(i18n::shortcuts::Action::BarScreenshot, s, table, only_installed) {
        Some(other) => Err(other),
        None => Ok(()),
    }
}

/// Formats the localized conflict message shown when a recorded screenshot shortcut is rejected.
fn shot_conflict_msg(other: i18n::shortcuts::Action) -> String {
    tf!("Конфликт: уже занято действием «{}» ({})", "Conflict: already used by \"{}\" ({})", ja: "競合: 「{}」({}) で使用中", pt: "Conflito: já usado por \"{}\" ({})", zh: "冲突：已被「{}」({}) 占用", tw: "衝突：已被「{}」({}) 使用",
        other.label(),
        other.tool().name()
    )
}

/// The keyboard hook's key press, while the settings wait for a new hotkey: true = taken. Esc keeps the old one.
pub(crate) unsafe fn record_key(vk: u32) -> bool {
    let h = RECORD.load(Relaxed) as HWND;
    // modifiers come with the key that follows them
    if h.is_null() || matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5 | 0xE8) {
        return false;
    }
    if GetForegroundWindow() != h {
        RECORD.store(0, Relaxed); // the window was left or closed: every key is the user's again
        return false;
    }
    if vk != VK_ESCAPE as u32 {
        let held = |k: u16| GetAsyncKeyState(k as i32) < 0;
        let set = [(VK_CONTROL, shotcfg::CTRL), (VK_SHIFT, shotcfg::SHIFT), (VK_MENU, shotcfg::ALT), (VK_LWIN, shotcfg::WIN), (VK_RWIN, shotcfg::WIN)].into_iter().filter(|&(k, _)| held(k)).fold(vk, |s, (_, bit)| s | bit);
        if !shotcfg::hotkey_allowed(set) {
            return true; // a letter alone: wait for a better one
        }
        let s = shotcfg::to_shortcut(set);
        let current = i18n::shortcuts::snapshot();
        if let Err(other) = check_screenshot_shortcut(s, &current, true) {
            SHOT_CONFLICT.with(|c| *c.borrow_mut() = Some(shot_conflict_msg(other)));
            RECORD.store(0, Relaxed);
            InvalidateRect(h, null(), 0);
            return true;
        }
        SHOT_CONFLICT.with(|c| *c.borrow_mut() = None);
        let _ = i18n::shortcuts::set(i18n::shortcuts::Action::BarScreenshot, s);
        crate::set_opt(Opt::ShotKey, 0);
    } else {
        SHOT_CONFLICT.with(|c| *c.borrow_mut() = None);
    }
    RECORD.store(0, Relaxed);
    ROWS_STALE.store(true, Relaxed);
    InvalidateRect(h, null(), 0);
    true
}

const SHOT_TEMPLATE: &str = "\
# WinRust screenshots. Save the file and the next screenshot uses it.
# folder = D:\\Screenshots
# name: %Y %m %d %H %M %S, %window (the program in front), %%
name = Screenshot %Y-%m-%d %H-%M-%S
#
# Upload (switched on in Bar settings > Screenshots). Nothing is sent while there is no url.
# method = POST            (GET, POST, PUT, PATCH)
# body = multipart         (multipart, form, json, xml, binary)
# file_field = file        (multipart: the field the picture goes in)
# field.NAME = value       (multipart and form fields; in form, %base64 is the picture)
# header.NAME = value
# template = {\"image\":\"%base64\",\"name\":\"%name\"}     (the json / xml body)
# link = attachments.0.url (where the address is in a JSON answer; empty: the whole answer is the address)
#
# catbox.moe:
# url = https://catbox.moe/user/api.php
# file_field = fileToUpload
# field.reqtype = fileupload
# field.userhash = your hash
#
# Discord webhook (keep ?wait=true, or Discord answers nothing):
# url = https://discord.com/api/webhooks/ID/TOKEN?wait=true
# link = attachments.0.url
";

/// topbar-shot.txt, or the commented template while there is none; an error when it cannot be read.
fn shot_text() -> std::io::Result<String> {
    let text = winrust_common::arasaka::read_for_change(&shot::cfg_file())?;
    Ok(if text.is_empty() { SHOT_TEMPLATE.replace('\n', "\r\n") } else { text })
}

/// Opens topbar-shot.txt in Notepad, in the user's own session (the bar runs elevated).
unsafe fn edit_shot_file() {
    let file = shot::cfg_file();
    if !file.is_file() {
        report(shot_text().and_then(|t| winrust_common::arasaka::write_whole(&file, &t)));
    }
    let notepad = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default()).join(r"System32\notepad.exe");
    i18n::launch::executable_args(&notepad, &[&file.to_string_lossy()]);
}

unsafe fn pick_folder(owner: HWND) -> Option<String> {
    use windows::Win32::{System::Com::*, UI::Shell::*};
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
    d.SetOptions(d.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
    d.Show(Some(windows::Win32::Foundation::HWND(owner as _))).ok()?;
    let path = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let out = path.to_string().ok();
    CoTaskMemFree(Some(path.0 as _));
    out
}

/// The "Screenshots" section.
unsafe fn shot_rows() -> Vec<Row> {
    let c = shot::cfg();
    let on = |o: Opt| crate::opt(o) == 0;
    let key = if RECORD.load(Relaxed) != 0 {
        t!("Нажмите клавиши… (Esc: отмена)", "Press the keys… (Esc cancels)", ja: "キーを押してください… (Esc で中止)", pt: "Pressione as teclas… (Esc cancela)", zh: "请按键…（Esc 取消）", tw: "請按下按鍵…（按 Esc 取消）").to_string()
    } else if let Some(msg) = SHOT_CONFLICT.with(|c| c.borrow().clone()) {
        msg
    } else {
        i18n::shortcuts::get(i18n::shortcuts::Action::BarScreenshot).display()
    };
    let mut v = vec![
        head(t!("Горячая клавиша", "Hotkey", ja: "ホットキー", pt: "Atalho", zh: "快捷键", tw: "快速鍵")),
        toggle(snip_toggle_label(i18n::shortcuts::get(i18n::shortcuts::Action::BarSnip), i18n::shortcuts::get(i18n::shortcuts::Action::BarScreenshot)), on(Opt::NoSnip), || flip(Opt::NoSnip)),
        Row::new(t!("Клавиша снимка (с Alt: только окно)", "Screenshot key (with Alt: the window only)", ja: "撮影キー (Alt 併用でウィンドウのみ)", pt: "Tecla de captura (com Alt: só a janela)", zh: "截图键（加 Alt 仅当前窗口）", tw: "截圖按鍵（搭配 Alt 僅擷取目前視窗）"), Kind::Action, |_| {
            SHOT_CONFLICT.with(|c| *c.borrow_mut() = None);
            RECORD.store(WIN.get() as usize, Relaxed);
        }).hint(key),
        toggle(t!("PrtSc и при запущенном Проводнике", "PrtSc under Explorer too", ja: "エクスプローラー起動中も PrtSc", pt: "PrtSc também com o Explorer", zh: "资源管理器运行时也接管 PrtSc", tw: "檔案總管執行時也接管 PrtSc"), !on(Opt::ShotAlways), || flip(Opt::ShotAlways)),
        toggle(t!("Клавиша снимка выбирает область", "The key captures a region", ja: "PrtSc で範囲を切り取る", pt: "PrtSc captura uma região", zh: "PrtSc 截取所选区域", es: "ImprPant captura una región", de: "PrtSc erfasst einen Bereich", fr: "PrtSc capture une zone", tr: "PrtSc bir bölgeyi yakalar", tw: "按 PrtSc 擷取選取區域", ko: "PrtSc 키로 선택 영역 캡처"), crate::prtsc_region(), || crate::set_opt(Opt::PrtScRegion, if crate::prtsc_region() { 2 } else { 1 })).hint(t!("Кнопка острова тоже", "Island button too", ja: "アイランドのボタンも", pt: "Botão da ilha também", zh: "岛按钮也适用", es: "También el botón de la isla", de: "Auch die Insel-Schaltfläche", fr: "Aussi le bouton de l’île", tr: "Ada düğmesi de", tw: "島嶼按鈕也適用", ko: "아일랜드 버튼도")),
        head(t!("Куда сохранять", "Where it goes", ja: "保存先", pt: "Destino", zh: "保存位置", tw: "儲存位置")),
        toggle(t!("В буфер обмена", "To the clipboard", ja: "クリップボードへ", pt: "Para a área de transferência", zh: "复制到剪贴板", tw: "複製到剪貼簿"), on(Opt::ShotNoClip), || {
            flip(Opt::ShotNoClip);
            if crate::opt(Opt::ShotNoClip) != 0 {
                crate::set_opt(Opt::ShotNoFile, 0); // a screenshot has to go somewhere
            }
        }),
        toggle(t!("В файл", "To a file", ja: "ファイルへ", pt: "Para um arquivo", zh: "保存为文件", tw: "儲存為檔案"), on(Opt::ShotNoFile), || {
            flip(Opt::ShotNoFile);
            if crate::opt(Opt::ShotNoFile) != 0 {
                crate::set_opt(Opt::ShotNoClip, 0);
            }
        }),
        Row::new(t!("Папка", "Folder", ja: "フォルダー", pt: "Pasta", zh: "文件夹", tw: "資料夾"), Kind::Action, |_| {
            if let Some(path) = pick_folder(WIN.get()) {
                report(shot_text().and_then(|t| winrust_common::arasaka::write_whole(&shot::cfg_file(), &shotcfg::with_line(&t, "folder", &path))));
            }
        }).hint(shot::folder(&c).to_string_lossy()),
        Row::new(t!("Шаблон имени и загрузка (текстовый файл)", "Name template and upload (text file)", ja: "ファイル名とアップロード (テキスト)", pt: "Nome do arquivo e envio (arquivo de texto)", zh: "文件名模板与上传（文本文件）", tw: "檔名範本與上傳（文字檔）"), Kind::Action, |_| edit_shot_file()).hint(if c.name.is_empty() { shotcfg::DEFAULT_NAME.to_string() } else { c.name.clone() }),
        head(t!("Формат", "Format", ja: "形式", pt: "Formato", zh: "格式", tw: "格式")),
        choice(t!("Формат файла", "File format", ja: "ファイル形式", pt: "Formato do arquivo", zh: "文件格式", tw: "檔案格式"), &[(0, "PNG".to_string()), (1, "JPG".to_string()), (2, "WEBP".to_string())], crate::opt(Opt::ShotFormat), |f| crate::set_opt(Opt::ShotFormat, f)),
    ];
    if crate::opt(Opt::ShotFormat) == 1 {
        let q: Vec<_> = [60u32, 75, 85, 90, 95, 100].into_iter().map(|q| (q, q.to_string())).collect();
        v.push(choice(t!("Качество JPG", "JPG quality", ja: "JPG の品質", pt: "Qualidade do JPG", zh: "JPG 质量", tw: "JPG 品質"), &q, match crate::opt(Opt::ShotQuality) { 0 => 90, q => q }, |q| crate::set_opt(Opt::ShotQuality, q)));
    }
    v.push(head(t!("Запись экрана", "Screen recording", ja: "画面録画", pt: "Gravação de tela", zh: "屏幕录制", cs: "Nahrávání obrazovky", es: "Grabación de pantalla", de: "Bildschirmaufnahme", fr: "Enregistrement d’écran", tr: "Ekran kaydı", tw: "螢幕錄影", ko: "화면 녹화")));
    v.push(toggle(t!("Записывать звук компьютера", "Record the computer's sound", ja: "PC の音声も録音", pt: "Gravar o som do computador", zh: "录制电脑声音", cs: "Nahrávat zvuk počítače", es: "Grabar el sonido del equipo", de: "Ton des Computers aufnehmen", fr: "Enregistrer le son de l’ordinateur", tr: "Bilgisayarın sesini kaydet", tw: "錄製電腦聲音", ko: "컴퓨터 소리 녹음"), on(Opt::RecNoSound), || flip(Opt::RecNoSound)).hint(i18n::shortcuts::get(i18n::shortcuts::Action::BarRecord).display()));
    v.push(head(t!("Загрузка на сервер", "Upload", ja: "アップロード", pt: "Envio", zh: "上传", tw: "上傳")));
    let url = if c.url.is_empty() { t!("Адрес не задан (в текстовом файле)", "No address yet (in the text file)", ja: "URL 未設定 (テキストファイル)", pt: "Sem endereço (no arquivo de texto)", zh: "未设置网址（见文本文件）", tw: "尚未設定網址（見文字檔）").to_string() } else { c.url.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or("").to_string() };
    v.push(toggle(t!("Загружать каждый снимок", "Upload every screenshot", ja: "撮影のたびにアップロード", pt: "Enviar cada captura", zh: "每次截图后上传", tw: "每次截圖後上傳"), !on(Opt::ShotUpload), || flip(Opt::ShotUpload)).hint(url));
    v
}

/// The "Dynamic Island" section.
unsafe fn island_rows() -> Vec<Row> {
    let shapes = [(0u32, t!("Остров (парит)", "Island (floating)", ja: "アイランド (浮遊)", pt: "Ilha (flutuante)", zh: "岛（悬浮）", tw: "動態島（懸浮）").to_string()), (1, t!("Вырез (у края)", "Notch (on the edge)", ja: "ノッチ (端に接する)", pt: "Entalhe (na borda)", zh: "刘海（贴边）", tw: "瀏海（貼齊邊緣）").to_string())];
    let rests = [(0u32, t!("Тонкая черта", "A tiny line", tw: "細線").to_string()), (1, t!("Ничего", "Nothing", tw: "無").to_string()), (2, t!("Часы", "The clock", tw: "時鐘").to_string())];
    vec![
        head(t!("Остров", "Island", ja: "アイランド", pt: "Ilha", zh: "岛", tw: "動態島")),
        toggle(t!("Показывать вверху экрана", "Show at the top of the screen", ja: "画面上部に表示", pt: "Mostrar no topo da tela", zh: "在屏幕顶部显示", tw: "顯示於螢幕頂端"), crate::opt(Opt::Island) != 0, || {
            flip(Opt::Island);
            island::update();
        }),
        choice(t!("Форма", "Shape", ja: "形", pt: "Forma", zh: "形状", tw: "形狀"), &shapes, crate::opt(Opt::IslandNotch), |v| {
            crate::set_opt(Opt::IslandNotch, v);
            island::update();
        }),
        choice(t!("В покое", "At rest", tw: "閒置時"), &rests, crate::opt(Opt::IslandRest), |v| {
            crate::set_opt(Opt::IslandRest, v);
            island::update();
        }),
        toggle(t!("Показывать на миг: громкость, яркость, Caps Lock, устройство звука, зарядку, новую песню", "Show for a moment: volume, brightness, Caps Lock, sound output, charger, new track", tw: "短暫顯示：音量、亮度、Caps Lock、音效輸出、充電狀態、新曲目"), crate::opt(Opt::IslandQuiet) == 0, || {
            flip(Opt::IslandQuiet);
            island::update();
        }),
        Row::new(t!("Задержите указатель у верхнего края экрана, чтобы раскрыть; клик удерживает его на десять секунд, правый клик закрывает; над полноэкранным приложением его нет", "Rest the pointer on the top edge of the screen to open it; a click keeps it open for ten seconds, a right click closes it; it stays away over a full-screen app"), Kind::Note, |_| {}).inside(),
    ]
}

/// The size picker of the taskbar buttons' own icons: "Auto" follows the app icons.
unsafe fn nav_icons_row(app_icons: &[(u32, String)]) -> Row {
    let mut nav_icons = app_icons.to_vec();
    nav_icons[0].1 = t!("Как у значков", "Use Icons", ja: "連動", pt: "Seguir ícones", zh: "跟随原设置", es: "Usar iconos", de: "Wie Symbole", fr: "Selon les icônes", tr: "Simgeler gibi", tw: "跟隨原設定", ko: "아이콘 기준").to_string();
    let nav = crate::opt(Opt::NavigationIconPx);
    choice(t!("Значки кнопок панели", "Taskbar button icons", ja: "タスク バーのボタン アイコン", pt: "Ícones dos botões", zh: "任务栏按钮图标", es: "Iconos de los botones", de: "Taskleistensymbole", fr: "Icônes des boutons", tr: "Görev çubuğu düğmeleri", tw: "工作列按鈕圖示", ko: "작업 표시줄 단추 아이콘"), &nav_icons, if crate::APP_ICON_SIZES.contains(&nav) { nav } else { 0 }, |v| {
        crate::set_opt(Opt::NavigationIconPx, v);
        second::invalidate();
        relook(false);
    })
}

/// The rows of section `s`, with what each one does.
unsafe fn rows(s: usize) -> Vec<Row> {
    use i18n::style::{self as st, ALL, PALS, Side, Style};
    let mut v = match s {
        0 => {
            let mut v = studio::style_rows();
            // WinRust's own bar keeps its styles and its transparency
            if !arasaka() {
                v.push(head(t!("Тема", "Theme", ja: "テーマ", pt: "Tema", zh: "主题", es: "Tema", de: "Design", fr: "Thème", tr: "Tema", tw: "佈景主題", ko: "테마")));
                for (k, &s) in ALL.iter().enumerate() {
                    v.push(radio(style_name(s), s == style(), move || {
                        // the bar draws look.txt's colours: the style goes there too
                        use winrust_common::theme;
                        report(theme::save(&theme::migrate(s, [u32::MAX; 7])));
                        report(st::set_style(s));
                        relook(false);
                    }).swatch(PALS[k].accent));
                }
                v.push(head(t!("Прозрачность", "Transparency", ja: "透明度", pt: "Transparência", zh: "透明度", es: "Transparencia", de: "Transparenz", fr: "Transparence", tr: "Saydamlık", tw: "透明度", ko: "투명도")));
                let opts: Vec<_> = st::OPACITIES.into_iter().map(|v| (v, pct(v))).collect();
                v.push(choice(t!("Непрозрачность панели", "Bar opacity", ja: "バーの不透明度", pt: "Opacidade da barra", zh: "任务栏不透明度", es: "Opacidad de la barra", de: "Deckkraft der Leiste", fr: "Opacité de la barre", tr: "Çubuk opaklığı", tw: "工作列不透明度", ko: "작업 표시줄 불투명도"), &opts, st::bar_opacity(), |v| {
                    report(st::set_bar_opacity(v));
                    relook(false);
                }));
                v.push(toggle(t!("Прозрачный фон превью окон", "Transparent preview background", ja: "プレビューの背景を透過", pt: "Fundo transparente nas prévias", zh: "透明预览背景", tw: "視窗預覽透明背景"), opt(Opt::PreviewGlass) != 0, || flip(Opt::PreviewGlass)));
            }
            v
        }
        1 => studio::theme_rows(),
        LAYOUT => studio::layout_rows(),
        ESSENTIALS => {
            let q = SEARCH.with_borrow(|q| q.to_lowercase());
            if q.is_empty() {
                studio::essential_rows()
            } else {
                let mut v = vec![Row::new(format!("{} « {} »", fr("Results for", "Résultats pour"), SEARCH.with_borrow(|q| q.clone())), Kind::Note, |_| {}).btn("\u{E711}", false, || SEARCH.take().clear())];
                let secs = sections();
                let words = also(&q);
                for s in shown().into_iter().filter(|&s| s != ESSENTIALS) {
                    // a row is found by its label, its look.txt key, or the caption it stands under, folded or not
                    // a found row says what it belongs to: the dock's glass and each widget's are not the same setting
                    let (mut under, mut part) = (String::new(), String::new());
                    let found: Vec<Row> = studio::unfolded(|| rows(s)).into_iter().filter_map(|mut r| {
                        match r.kind {
                            Kind::Head => (under, part) = (r.label.clone(), String::new()),
                            Kind::Sub => part = r.label.clone(),
                            _ => {}
                        }
                        if !r.setting() {
                            return None;
                        }
                        let seen = [r.label.to_lowercase(), r.key.clone(), under.to_lowercase(), part.to_lowercase()];
                        let hit = !matches!(r.kind, Kind::Danger) && words.iter().any(|w| seen.iter().any(|t| t.contains(w.as_str())));
                        if hit && !r.label.is_empty() {
                            r.label = found_label(&under, &part, &r.label, &words);
                        }
                        hit.then_some(r)
                    }).collect();
                    if !found.is_empty() {
                        v.push(head(secs[s].1));
                        v.extend(found);
                    }
                }
                if v.len() == 1 {
                    v.push(Row::new(fr("Nothing matches", "Aucun résultat"), Kind::Note, |_| {}));
                }
                v
            }
        }
        BARS => studio::bar_rows(),
        DESK => studio::desk_rows(),

        2 => {
            let sides: Vec<_> = [Side::Bottom, Side::Top, Side::Left, Side::Right].into_iter().map(|s| (s, side_name(s).to_string())).collect();
            let sizes: Vec<_> = st::BAR_SIZES.iter().map(|&n| (n, size_name(n).to_string())).collect();
            // 60 % of the picture is the normal size: the chips read against it
            let icons: Vec<_> = [50u8, 60, 70, 80, 90, 100].into_iter().map(|v| (v, pct((v as u32 * 100 + 30) / 60))).collect();
            let texts: Vec<_> = [85u32, 100, 110, 125].into_iter().map(|v| (v, pct(v))).collect();
            let mut app_icons = vec![(0u32, t!("Авто", "Auto", ja: "自動", pt: "Auto", zh: "自动", tw: "自動").to_string())];
            app_icons.extend(crate::APP_ICON_SIZES.iter().map(|&v| (v, format!("{v} px"))));
            // room around the app icons (SPACING_AIR), narrowest first
            let spacings: Vec<(u32, String)> = [
                (1, t!("Плотно", "Tight", ja: "狭い", pt: "Apertado", zh: "紧凑", es: "Estrecho", de: "Eng", fr: "Serré", tr: "Sıkı", tw: "緊密", ko: "좁게")),
                (2, t!("Чуть плотнее", "Tighter", ja: "やや狭い", pt: "Um pouco apertado", zh: "稍紧", es: "Algo estrecho", de: "Etwas enger", fr: "Plus serré", tr: "Biraz sıkı", tw: "稍緊", ko: "약간 좁게")),
                (0, t!("Обычно", "Normal", ja: "標準", pt: "Normal", zh: "正常", es: "Normal", de: "Normal", fr: "Normal", tr: "Normal", tw: "正常", ko: "보통")),
                (3, t!("Шире", "Wide", ja: "広い", pt: "Largo", zh: "宽", es: "Amplio", de: "Weit", fr: "Large", tr: "Geniş", tw: "寬", ko: "넓게")),
                (4, t!("Очень широко", "Very wide", ja: "とても広い", pt: "Muito largo", zh: "很宽", es: "Muy amplio", de: "Sehr weit", fr: "Très large", tr: "Çok geniş", tw: "很寬", ko: "아주 넓게")),
            ]
            .into_iter()
            .map(|(v, n)| (v, n.to_string()))
            .collect();
            let mut v = vec![
                head(fr(t!("Положение", "Position", ja: "位置", pt: "Posição", zh: "位置", es: "Posición", tr: "Konum", tw: "位置", ko: "위치"), "Position")),
            ];
            if !arasaka() {
                v.push(choice(t!("Где панель", "Where the bar is", ja: "バーの位置", pt: "Onde fica a barra", zh: "任务栏位置", es: "Dónde está la barra", de: "Wo die Leiste ist", fr: "Position de la barre", tr: "Çubuk nerede dursun?", tw: "工作列所在位置", ko: "작업 표시줄 위치"), &sides, st::side(), |s| {
                    report(st::set_side(s));
                    relook(true);
                }));
            }
            v.extend(hide_rows());

            // ArasakaOS sizes its bars with the tokens of Essentials and Dock and status bar
            if !arasaka() {
                v.extend([
                    head(fr(t!("Размер", "Size", ja: "サイズ", pt: "Tamanho", zh: "大小", es: "Tamaño", de: "Größe", fr: "Taille", tr: "Boyut", tw: "大小", ko: "크기"), "Taille")),
                    choice(fr(t!("Панель", "Bar", ja: "バー", pt: "Barra", zh: "任务栏", es: "Barra", de: "Leiste", tr: "Çubuk", tw: "工作列", ko: "작업 표시줄"), "Barre"), &sizes, st::bar_size(), |n| {
                        report(st::set_bar_size(n));
                        relook(true);
                    }),
                    toggle(t!("Длина по содержимому", "Length fits the contents", ja: "内容に合わせた幅", pt: "Comprimento conforme o conteúdo", zh: "宽度适应内容", fr: "Longueur selon le contenu", tw: "長度依內容自動調整"), crate::opt(Opt::FitContent) != 0, || {
                        flip(Opt::FitContent);
                        relook(true);
                    }),
                    choice(fr(t!("Значки", "Icons", ja: "アイコン", pt: "Ícones", zh: "图标", es: "Iconos", de: "Symbole", tr: "Simgeler", tw: "圖示", ko: "아이콘"), "Icônes"), &icons, st::icon_size(), |v| {
                        report(st::set_icon_size(v));
                        reload_icons();
                        second::invalidate();
                        relook(false);
                    }),
                    nav_icons_row(&app_icons),
                    choice(t!("Значки трея", "Tray icons", ja: "トレイ アイコン", pt: "Ícones da bandeja", zh: "托盘图标", es: "Iconos de la bandeja", de: "Infobereichsymbole", fr: "Icônes de notification", tr: "Sistem tepsisi simgeleri", tw: "系統匣圖示", ko: "트레이 아이콘"), &[(0u32, "16".to_string()), (18, "18".to_string()), (20, "20".to_string()), (22, "22".to_string())], crate::opt(Opt::TrayIconPx), |v| {
                        crate::set_opt(Opt::TrayIconPx, v);
                        second::invalidate();
                        let popup = TRAYFLY.get();
                        if !popup.is_null() {
                            InvalidateRect(popup, null(), 0);
                        }
                        relook(false);
                    }),
                    choice(t!("Значки программ", "App icons", ja: "アプリのアイコン", pt: "Ícones dos aplicativos", zh: "应用图标", tw: "應用程式圖示"), &app_icons, crate::opt(Opt::AppIconPx), |v| {
                        crate::set_opt(Opt::AppIconPx, v);
                        reload_icons(); // loaded again at exactly the new size: a stretched icon blurs
                        refresh_buttons();
                        second::invalidate();
                        relook(false);
                    }),
                    toggle(t!("Коррекция контраста значков", "Icon contrast correction", ja: "アイコンのコントラスト補正", pt: "Correção de contraste dos ícones", zh: "图标对比度校正", es: "Corrección de contraste de iconos", de: "Kontrastkorrektur für Symbole", fr: "Correction du contraste des icônes", tr: "Simge kontrast düzeltmesi", tw: "圖示對比度校正", ko: "아이콘 대비 보정"), crate::opt(Opt::NoIconContrast) == 0, || {
                        flip(Opt::NoIconContrast);
                        second::invalidate();
                        relook(false);
                    }).hint(t!("Меняются только одноцветные значки", "Only single-colour icons are adjusted", ja: "単色のアイコンのみ調整します", pt: "Somente ícones de uma cor são ajustados", zh: "仅调整单色图标", tw: "僅調整單色圖示")),
                    choice(t!("Расстояние между значками", "Space between icons", ja: "アイコンの間隔", pt: "Espaço entre os ícones", zh: "图标间距", es: "Espacio entre iconos", de: "Abstand zwischen Symbolen", fr: "Espace entre les icônes", tr: "Simgeler arası boşluk", tw: "圖示間距", ko: "아이콘 간격"), &spacings, crate::opt(Opt::Spacing), |v| {
                        crate::set_opt(Opt::Spacing, v);
                        second::invalidate();
                        relook(true); // a fitted bar changes length with it
                    }),
                    choice(t!("Метка запущенной программы", "Running app mark", ja: "実行中のアプリの印", pt: "Marca de app em execução", zh: "运行中应用的标记", tw: "執行中應用程式的標記"), &[
                        (0, t!("Полоска", "Pill", ja: "ピル", pt: "Pílula", zh: "短条", tw: "短條").to_string()),
                        (1, t!("Точка", "Dot", ja: "ドット", pt: "Ponto", zh: "圆点", tw: "圓點").to_string()),
                        (2, t!("Широкая", "Wide", ja: "ワイド", pt: "Larga", zh: "长条", tw: "寬條").to_string()),
                        (3, t!("Нет", "None", ja: "なし", pt: "Nenhuma", zh: "无", tw: "無").to_string()),
                    ], crate::opt(Opt::IndicatorStyle), |v| {
                        crate::set_opt(Opt::IndicatorStyle, v);
                        second::invalidate();
                        relook(false);
                    }),
                    choice(fr(t!("Текст", "Text", ja: "テキスト", pt: "Texto", zh: "文本", es: "Texto", tr: "Metin", tw: "文字", ko: "글자 크기"), "Texte"), &texts, match crate::opt(Opt::FontPct) { 0 => 100, p => p }, |v| {
                        crate::set_opt(Opt::FontPct, if v == 100 { 0 } else { v });
                        relook(false);
                    }),
                ]);
                if st::autohide() && !matches!(st::style(), Style::Dock | Style::Mac) {
                    v.push(toggle(t!("Floating bar", "Floating bar", ja: "フローティングバー", pt: "Barra flutuante", zh: "悬浮任务栏", fr: "Barre flottante", tw: "浮動工作列"), st::floating(), || {
                        report(st::set_floating(!st::floating()));
                        relook(true);
                    }));
                }
                // the floating dock works without auto-hide: windows keep the whole screen and the bar floats over them
                if !matches!(st::style(), Style::Dock | Style::Mac) && st::side() == Side::Bottom {
                    v.push(toggle(t!("Плавающий док: панель парит над окнами во весь экран", "Floating dock: the bar floats over full-screen windows", ja: "フローティングドック: 全画面ウィンドウの上にバーを浮かせる", pt: "Doca flutuante: a barra flutua sobre janelas em tela cheia", zh: "悬浮停靠栏：任务栏悬浮在占满全屏的窗口上方", es: "Dock flotante: la barra flota sobre ventanas a pantalla completa", fr: "Dock flottant : la barre flotte au-dessus des fenêtres plein écran", de: "Floating Dock: Leiste schwebt über bildfüllenden Fenstern", ko: "플로팅 도크: 전체 화면 창 위에 작업 표시줄이 떠 있음", tw: "浮動 Dock：工作列浮動於全螢幕視窗上方"), crate::opt(Opt::FloatDock) != 0, || {
                        flip(Opt::FloatDock);
                        relook(true);
                    }));
                }
            }
            v
        }
        3 => {
            let tb = |f: fn()| move || {
                f();
                relook(true);
            };
            let align = [(false, fr(t!("По центру, как в Windows 11", "Centered, like Windows 11", ja: "中央 (Windows 11 風)", pt: "No centro, como no Windows 11", zh: "居中，如同 Windows 11", es: "Al centro (Windows 11)", de: "Zentriert wie in Windows 11", tr: "Windows 11 gibi ortada", tw: "置中，如同 Windows 11", ko: "가운데 정렬 (Windows 11 방식)"), "Au centre, comme Windows 11").to_string()), (true, fr(t!("Слева, как в Windows 10", "On the left, like Windows 10", ja: "左 (Windows 10 風)", pt: "À esquerda, como no Windows 10", zh: "靠左，如同 Windows 10", es: "A la izquierda (Windows 10)", de: "Links wie in Windows 10", tr: "Windows 10 gibi solda", tw: "靠左，如同 Windows 10", ko: "왼쪽 정렬 (Windows 10 방식)"), "À gauche, comme Windows 10").to_string())];
            let start = [(false, fr(t!("Вместе с кнопками программ", "With the app buttons", ja: "アプリのボタンと一緒", pt: "Junto com os botões dos aplicativos", zh: "与应用按钮在一起", es: "Junto a los botones de las apps", de: "Zusammen mit den App-Schaltflächen", tr: "Uygulama düğmeleriyle birlikte", tw: "與應用程式按鈕在一起", ko: "앱 버튼과 함께 배치"), "Avec les boutons des applications").to_string()), (true, fr(t!("Отдельно, в самом углу", "On its own, in the corner", ja: "単独で隅に配置", pt: "Sozinho, no canto", zh: "单独放在角落", es: "Aparte, en la esquina", de: "Für sich, in der Ecke", tr: "Köşede tek başına", tw: "獨立放在角落", ko: "모서리에 따로 배치"), "Seul, dans le coin").to_string())];
            let mut v = vec![head(fr(t!("Где стоят", "Where they sit", ja: "配置", pt: "Onde ficam", zh: "位置", es: "Dónde van", de: "Wo sie stehen", tr: "Nerede dursunlar?", tw: "位置", ko: "배치"), "Emplacement"))];
            // ArasakaOS places its dock with the status bar, in Dock and status bar
            if !arasaka() {
                v.push(choice(t!("Кнопки программ", "App buttons", ja: "アプリのボタン", pt: "Botões dos aplicativos", zh: "应用按钮", es: "Botones de las apps", de: "App-Schaltflächen", fr: "Boutons des applications", tr: "Uygulama düğmeleri", tw: "應用程式按鈕", ko: "앱 버튼"), &align, st::align_left(), |on| {
                    report(st::set_align_left(on));
                    relook(true);
                }));
            }
            // ArasakaOS's dock: Start alone in the corner needs it centred, the status bar right and the bars across
            let (corner_free, across) = if arasaka() {
                use winrust_common::theme::{Element, Tok, layout, of};
                let d = of(Element::Dock);
                let across = matches!(layout().bar, Side::Bottom | Side::Top);
                (d.get(Tok::DockPlace) == 0.0 && d.get(Tok::BarPlace) == 0.0 && across, across)
            } else {
                (true, true)
            };
            let searched = crate::opt(Opt::NoSearch) == 0;
            v.extend([
                restarts(choice(fr(t!("Кнопка Пуск", "Start button", ja: "スタート ボタン", pt: "Botão Iniciar", zh: "开始按钮", es: "Botón Inicio", de: "Start-Schaltfläche", tr: "Başlat düğmesi", tw: "「開始」按鈕", ko: "시작 버튼"), "Bouton Démarrer"), &start, st::start_left(), |on| {
                    report(st::set_start_left(on));
                    relook(true);
                }))
                .unless((!corner_free).then(|| fr(t!("Только с доком по центру, строкой состояния справа и панелями внизу или вверху", "Only with the dock centred, the status bar right and the bars at the bottom or top"), "Seulement avec le dock au centre, la barre d'état à droite et les barres en haut ou en bas"))),
                toggle(fr(t!("Пуск перед поиском и задачами", "Start before Search and Task View", ja: "スタートを検索とタスク ビューの前に", pt: "Iniciar antes da Pesquisa e da Visão de Tarefas", zh: "开始按钮在搜索和任务视图之前", es: "Inicio antes de Buscar y Vista de tareas", de: "Start vor Suche und Aufgabenansicht", tr: "Başlat, Arama ve Görev Görünümü'nden önce", tw: "「開始」按鈕位於「搜尋」和「工作檢視」之前", ko: "시작 버튼을 검색 및 작업 보기 앞에 배치"), "Démarrer avant Rechercher et Affichage des tâches"), crate::opt(Opt::StartFirst) != 0, tb(|| flip(Opt::StartFirst)))
                    .unless(st::start_left().then(|| fr(t!("Уже так, когда Пуск стоит отдельно в углу", "Already so with Start on its own in the corner"), "Déjà le cas avec Démarrer seul dans le coin"))),
            ]);
            // the dock draws its own buttons: this one is topbar's
            if !arasaka() {
                v.push(toggle(fr(t!("Не группировать окна (показывать заголовки)", "Never combine taskbar buttons (show labels)", ja: "タスクバーのボタンを結合しない（ラベルを表示）", pt: "Nunca combinar botões (mostrar títulos)", zh: "从不合并任务栏按钮（显示标题）", es: "No combinar nunca los botones de la barra (mostrar etiquetas)", ko: "작업 표시줄 단추를 합치지 않음 (레이블 표시)", tw: "永不合併工作列按鈕（顯示標籤）"), "Ne jamais combiner les boutons (afficher les titres)"), crate::opt(Opt::NeverCombine) != 0, || {
                    flip(Opt::NeverCombine);
                    refresh_buttons();
                    second::invalidate();
                    relook(true);
                }));
            }
            v.extend([
                head(fr(t!("Какие видны", "Which are shown", ja: "表示するボタン", pt: "Quais aparecem", zh: "显示哪些", es: "Cuáles se muestran", de: "Welche angezeigt werden", tr: "Hangileri görünsün?", tw: "顯示項目", ko: "표시할 항목"), "Boutons affichés")),
                toggle(fr(t!("Поиск", "Search", ja: "検索", pt: "Pesquisa", zh: "搜索", es: "Buscar", de: "Suche", tr: "Ara", tw: "搜尋", ko: "검색"), "Rechercher"), searched, tb(|| flip(Opt::NoSearch))),
                toggle(fr(t!("Широкое поле поиска", "Wide search field", ja: "幅の広い検索ボックス", pt: "Campo de pesquisa largo", zh: "宽搜索框", es: "Campo de búsqueda ancho", de: "Breites Suchfeld", tr: "Geniş arama alanı", tw: "寬搜尋方塊", ko: "넓은 검색창"), "Champ de recherche large"), crate::opt(Opt::SearchPill) != 0, tb(|| flip(Opt::SearchPill)))
                    .unless((!searched || !across).then(|| fr(t!("Только с поиском и панелями внизу или вверху", "Only with Search shown and the bars at the bottom or top"), "Seulement avec Rechercher affiché et les barres en haut ou en bas"))),
                toggle(fr(t!("Представление задач", "Task View", ja: "タスク ビュー", pt: "Visão de Tarefas", zh: "任务视图", es: "Vista de tareas", de: "Aufgabenansicht", tr: "Görev Görünümü", tw: "工作檢視", ko: "작업 보기"), "Affichage des tâches"), crate::opt(Opt::NoTaskView) == 0, tb(|| flip(Opt::NoTaskView))),
                toggle(fr(t!("Кнопки перезагрузки и выключения", "Restart and shut down buttons", ja: "再起動とシャットダウンのボタン", pt: "Botões de reiniciar e desligar", zh: "重启和关机按钮", es: "Botones de reiniciar y apagar", de: "Schaltflächen für Neustart und Herunterfahren", tr: "Yeniden başlat ve kapat düğmeleri", tw: "重新啟動與關機按鈕", ko: "다시 시작 및 종료 버튼"), "Redémarrer et Arrêter dans le menu d'alimentation"), crate::power_shown(), tb(|| crate::set_power_shown(!crate::power_shown()))),
            ]);
            // topbar's Start menu, button badges and tray
            if !arasaka() {
                v.extend([
                    // six chips only fit as the buttons' first letters (full names would be over 1000 px wide at the default window width)
                    choice(t!("Порядок кнопок питания", "Power button order", tw: "電源按鈕順序"), &[
                        [POW_R, POW_H, POW_S],
                        [POW_R, POW_S, POW_H],
                        [POW_H, POW_R, POW_S],
                        [POW_H, POW_S, POW_R],
                        [POW_S, POW_H, POW_R],
                        [POW_S, POW_R, POW_H],
                    ].into_iter().enumerate().map(|(i, ks)| {
                        (i as u32, ks.iter().map(|&k| crate::power_name(k).chars().next().unwrap_or('?').to_string()).collect::<Vec<_>>().join(", "))
                    }).collect::<Vec<_>>(), crate::opt(Opt::PowerOrder), |v| {
                        crate::set_opt(Opt::PowerOrder, v);
                        relook(true);
                    }),
                    toggle(t!("Закреплённые приложения в меню Пуск", "Pinned apps in Start", ja: "スタートのピン留め済みアプリ", pt: "Aplicativos fixados no Iniciar", zh: "开始菜单中的固定应用", cs: "Připnuté aplikace v nabídce Start", es: "Aplicaciones ancladas en Inicio", de: "Angeheftete Apps in Start", fr: "Applications épinglées dans Démarrer", tr: "Başlat'ta sabitlenen uygulamalar", tw: "開始功能表中的釘選應用程式", ko: "시작 메뉴의 고정된 앱"), crate::opt(Opt::NoStartPins) == 0, tb(|| {
                        flip(Opt::NoStartPins);
                        unsafe { crate::fly::pinned_page_option_changed() };
                    })),
                    toggle(t!("Баннер магазина модов в Пуске", "Mod store banner in Start", ja: "スタートの MOD ストア バナー", pt: "Faixa da loja de mods no Iniciar", zh: "开始菜单里的模组商店横幅", es: "Banner de la tienda de mods en Inicio", de: "Mod-Store-Banner im Start", fr: "Bannière de la boutique de mods dans Démarrer", tr: "Başlat'ta mod mağazası afişi", tw: "「開始」功能表中的模組商店橫幅", ko: "시작 메뉴의 모드 스토어 배너"), crate::opt(Opt::NoStore) == 0, tb(|| flip(Opt::NoStore))),
                    toggle(t!("Пуск плиткой, как в Windows 11", "Start as a grid, like Windows 11", ja: "スタートをグリッド表示 (Windows 11 風)", pt: "Iniciar em grade, como no Windows 11", zh: "开始菜单网格布局，如同 Windows 11", tw: "「開始」功能表以格狀顯示，如同 Windows 11"), crate::opt(Opt::StartGrid) != 0, tb(|| flip(Opt::StartGrid))),
                    choice(t!("Недавние приложения в Пуске", "Recent apps in Start", zh: "开始菜单的最近应用", tw: "開始功能表的最近應用程式"), &[
                        (crate::StartRecentLayout::Off, t!("Выкл", "Off", zh: "关闭", tw: "關閉").into()),
                        (crate::StartRecentLayout::Horizontal, t!("Значки в ряд", "Horizontal icons", zh: "横排图标", tw: "橫排圖示").into()),
                        (crate::StartRecentLayout::Vertical, t!("Список", "Vertical list", zh: "竖排列表", tw: "直向清單").into()),
                    ], crate::start_recent_layout(), crate::fly::set_windows_recent_layout)
                        .hint(t!("Только приложения из этого меню. История очищается при выключении настройки или выходе панели.", "Only apps opened from this Start menu. Off or exiting the bar clears this session's history.", zh: "仅记录从此开始菜单打开的应用。关闭此设置或退出任务栏会清空本次记录。", tw: "僅記錄從此開始功能表開啟的應用程式。關閉此設定或結束工作列會清除這次的記錄。")),
                    // off: every shortcut of the Start menu folders, manuals and uninstallers too, as before
                    toggle(t!("Список приложений как в Пуске Windows", "App list like Windows' Start", ja: "Windows のスタートと同じアプリ一覧", pt: "Lista de apps como no Iniciar do Windows", zh: "应用列表与 Windows 开始菜单一致", es: "Lista de aplicaciones como en el Inicio de Windows", de: "App-Liste wie im Windows-Start", fr: "Liste d’applications comme dans Démarrer de Windows", tr: "Windows Başlat'taki gibi uygulama listesi", tw: "應用程式清單與 Windows 開始功能表一致", ko: "Windows 시작 메뉴와 같은 앱 목록"), crate::opt(Opt::StartAll) == 0, tb(|| {
                        flip(Opt::StartAll);
                        std::thread::spawn(crate::fly::load_apps); // the list follows at once
                    })),
                    toggle(t!("Число непрочитанных у Discord", "Discord's unread count", ja: "Discord の未読数", pt: "Contagem de não lidas do Discord", zh: "Discord 未读数", tw: "Discord 未讀數"), crate::opt(Opt::NoDiscordCount) == 0, tb(|| flip(Opt::NoDiscordCount))),
                ]);
            }
            v.push(toggle(fr(t!("Сенсорная клавиатура", "Touch keyboard", ja: "タッチ キーボード", pt: "Teclado virtual", zh: "触摸键盘", es: "Teclado táctil", de: "Touchtastatur", tr: "Dokunmatik klavye", tw: "觸控式鍵盤", ko: "터치 키보드"), "Clavier tactile"), crate::opt(Opt::Keyboard) != 0, tb(|| flip(Opt::Keyboard))));
            if !arasaka() {
                v.extend([
                    // Windows 10's "Always show all icons" is its default, Windows 11's per-icon choices seed the list instead
                    toggle(t!("Все значки трея на панели", "Every tray icon on the bar", ja: "すべてのトレイ アイコンをバーに表示", pt: "Todos os ícones da bandeja na barra", zh: "所有托盘图标都显示在任务栏上", tw: "在工作列上顯示所有系統匣圖示"), st::tray_all(), tb(|| report(st::set_tray_all(!st::tray_all())))),
                    // this window stays one right click on the bar away
                    toggle(t!("Шестерёнка", "Settings gear", ja: "設定の歯車", pt: "Engrenagem", zh: "设置齿轮", es: "Engranaje de configuración", de: "Zahnrad für Einstellungen", fr: "Engrenage des paramètres", tr: "Ayar dişlisi", tw: "設定齒輪圖示", ko: "설정 톱니바퀴"), crate::opt(Opt::NoGear) == 0, tb(|| flip(Opt::NoGear))).hint(t!("эти настройки есть и по ПКМ на панели", "also on right-click on the bar", ja: "バーの右クリックでも開けます", pt: "também no botão direito da barra", zh: "右键任务栏也可打开", es: "también con clic derecho en la barra", de: "auch per Rechtsklick auf die Leiste", fr: "également par clic droit sur la barre", tr: "çubuğun sağ tık menüsünde de var", tw: "在工作列上按右鍵也可開啟", ko: "작업 표시줄을 우클릭해도 열 수 있습니다")),
                    toggle(t!("Корзина на панели", "Recycle Bin button", ja: "ごみ箱ボタン", pt: "Botão da Lixeira", zh: "回收站按钮", es: "Botón de la Papelera", de: "Papierkorb-Schaltfläche", fr: "Bouton Corbeille", tr: "Geri Dönüşüm Kutusu düğmesi", tw: "資源回收筒按鈕", ko: "휴지통 버튼"), crate::opt(Opt::RecycleBin) != 0, tb(|| flip(Opt::RecycleBin))),
                    head(t!("Параметры", "Settings", ja: "設定", pt: "Configurações", zh: "设置", es: "Configuración", de: "Einstellungen", fr: "Paramètres", tw: "設定")),
                    choice(t!("Win+I открывает", "Win+I opens", ja: "Win+I で開くもの", pt: "Win+I abre", zh: "Win+I 打开", es: "Win+I abre", de: "Win+I öffnet", fr: "Win+I ouvre", tw: "按下 Win+I 時開啟"),
                        &[(false, t!("Параметры WinRust", "WinRust Settings", tw: "WinRust 設定").to_string()), (true, t!("Параметры Windows", "Windows Settings", ja: "Windows の設定", pt: "Configurações do Windows", zh: "Windows 设置", es: "Configuración de Windows", de: "Windows-Einstellungen", fr: "Paramètres Windows", tw: "Windows 設定").to_string())],
                        winrust_common::settings::native(), winrust_common::settings::set_native),
                    choice(t!("Сочетание Win+D (рабочий стол)", "Show desktop shortcut (Win+D)", ja: "デスクトップの表示ショートカット (Win+D)", pt: "Atalho Mostrar área de trabalho (Win+D)", zh: "显示桌面快捷键 (Win+D)", cs: "Zkratka Zobrazit plochu (Win+D)", es: "Atajo Mostrar escritorio (Win+D)", de: "Tastenkürzel Desktop anzeigen (Win+D)", fr: "Raccourci Afficher le bureau (Win+D)", tr: "Masaüstünü göster kısayolu (Win+D)", tw: "顯示桌面快速鍵 (Win+D)", ko: "바탕 화면 보기 단축키 (Win+D)"),
                        &[(false, t!("Все мониторы", "All monitors", ja: "すべてのモニター", pt: "Todos os monitores", zh: "所有显示器", cs: "Všechny monitory", es: "Todos los monitores", de: "Alle Monitore", fr: "Tous les écrans", tr: "Tüm monitörler", tw: "所有顯示器", ko: "모든 모니터").to_string()), (true, t!("Только основной монитор", "Primary monitor only", ja: "メイン モニターのみ", pt: "Apenas o monitor principal", zh: "仅主显示器", cs: "Jen hlavní monitor", es: "Solo el monitor principal", de: "Nur Hauptmonitor", fr: "Écran principal uniquement", tr: "Yalnızca ana monitör", tw: "僅主要顯示器", ko: "주 모니터만").to_string())],
                        winrust_common::desktop::primary_only(), winrust_common::desktop::set_primary_only),
                ]);
                v.extend(bar_widgets());
            }
            v
        }
        8 => {
            let json = theme_json();
            let w = |key: &'static str, label: &str| {
                toggle(label, winrust_common::arasaka::theme_value(&json, Some("widgets"), key).is_none_or(|v| v != "false"), move || {
                    flip_theme("widgets", key);
                    relook(true);
                })
            };
            // the places are in Layout
            let pick_at = |key, label: &str, opts: &[(&'static str, &str)], default| theme_choice(&json, "widgets", key, label, opts, default, || unsafe { relook(true) });
            let pick = |key: &'static str, label: &str, opts: &[(&'static str, &str)]| pick_at(key, label, opts, 0);
            let style = fr(t!("Стиль", "Style"), "Style");
            let compact = fr(t!("Компактный", "Compact"), "Compact");
            let scrolls = winrust_common::arasaka::theme_value(&json, Some("animations"), "marquee").is_none_or(|v| v != "false");
            vec![
                head(fr(t!("Часы", "Clock"), "Horloge")),
                w("clock", fr(t!("Время и дата", "Time and date"), "Heure et date")),
                pick("clockStyle", style, &[("full", fr(t!("Крупное время", "Large time"), "Heure en grand")), ("compact", compact)]),
                head(fr(t!("Датчики", "Gauges"), "Jauges")),
                restarts(w("gauges", fr(t!("Датчики системы", "System gauges"), "Jauges du système"))),
                // unset, the family draws its own: segments, or a line
                pick("gaugeStyle", fr(t!("Стиль полос", "Bar style"), "Style des barres"), &[("family", fr(t!("Как в семействе", "Like the family"), "Comme la famille")), ("segments", fr(t!("Сегменты", "Segments"), "Segments")), ("line", fr(t!("Сплошная линия", "Solid line"), "Ligne continue"))]),
                // the chips from the fastest; 500 ms when none is set
                restarts(pick_at("gaugeRate", fr(t!("Обновление датчиков", "Gauge updates"), "Mise à jour des jauges"), &[("250", "250 ms"), ("500", "500 ms"), ("1000", "1 s")], 1)),
                restarts(w("cpu", fr(t!("Процессор", "Processor"), "Processeur"))),
                restarts(w("cores", fr(t!("Каждое ядро процессора", "Each processor core"), "Chaque cœur du processeur"))),
                restarts(w("gpu", fr(t!("Видеокарта", "Graphics card"), "Carte graphique"))),
                restarts(w("ram", fr(t!("Память", "Memory", fr: "Mémoire"), "Mémoire"))),
                restarts(w("net", fr(t!("Сеть", "Network", fr: "Réseau"), "Réseau"))),
                restarts(w("disks", fr(t!("Диски", "Disks"), "Disques"))),
                head(fr(t!("Быстрые действия", "Quick actions"), "Actions rapides")),
                w("actions", fr(t!("Кнопки внизу рабочего стола", "The buttons at the bottom of the desktop"), "Les boutons en bas du bureau")),
                pick("actionStyle", style, &[("icons", fr(t!("Только значки", "Icons only"), "Icônes seules")), ("labels", fr(t!("Значки и названия", "Icons and names"), "Icônes et noms"))]),
                head(fr(t!("Рельс групп", "Group rail"), "Rail des groupes")),
                restarts(w("rail", fr(t!("Рельс групп", "Group rail"), "Rail des groupes"))),
                restarts(pick("railStyle", style, &[("full", fr(t!("Обычный", "Regular"), "Normal")), ("compact", compact)])),
                {
                    let r = restarts(pick("railNames", fr(t!("Слишком длинные названия", "Names too long for their button"), "Noms trop longs pour leur bouton"), &[("widen", fr(t!("Расширить кнопки", "Widen the buttons"), "Élargir les boutons")), ("truncate", fr(t!("Обрезать", "Cut them"), "Les couper")), ("loop", fr(t!("Бегущая строка по кругу", "Scroll in a loop"), "Défilement en boucle")), ("bounce", fr(t!("Прокрутка до конца с паузой", "Scroll to the end, then pause"), "Défiler jusqu'au bout, puis pause"))]));
                    // the scrolling choices cut the names while Animations turns scrolling off
                    if scrolls { r } else { r.hint(fr(t!("Прокрутка выключена в Анимациях: длинные названия обрезаются", "Scrolling is off in Animations: long names are cut"), "Défilement coupé dans Animations : les noms longs sont coupés")) }
                },
                pick("railEnds", fr(t!("Концы рельса", "Rail ends"), "Extrémités du rail"), &[("shrink", fr(t!("Меньше и бледнее", "Smaller and fainter"), "Plus petites et estompées")), ("fade", fr(t!("Только бледнее", "Fainter only"), "Estompées seulement")), ("none", fr(t!("Все одинаковые", "All alike"), "Toutes pareilles")), ("arc", fr(t!("По дуге", "On an arc"), "En arc"))]),
                head(fr(t!("Плеер", "Player"), "Lecteur")),
                restarts(w("player", fr(t!("Плеер, когда играет музыка", "Player while music plays"), "Lecteur quand de la musique joue"))),
                pick("playerStyle", style, &[("full", fr(t!("С обложкой", "With the cover"), "Avec la pochette")), ("compact", fr(t!("Компактный, без обложки", "Compact, no cover"), "Compact, sans pochette"))]),
            ]
        }
        4 => {
            let mut v = vec![
            head(fr(t!("Окна", "Windows", ja: "ウィンドウ", pt: "Janelas", zh: "窗口", es: "Ventanas", de: "Fenster", tr: "Pencereler", tw: "視窗", ko: "창"), "Fenêtres")),
            toggle(t!("Разворачивать и делить экран перетаскиванием к краю", "Drag a window to a screen edge to snap it", ja: "画面の端へドラッグしてスナップ", pt: "Arrastar até a borda da tela para encaixar", zh: "拖到屏幕边缘时贴靠窗口", es: "Arrastrar al borde de la pantalla para acoplar", de: "Fenster durch Ziehen an den Rand andocken", fr: "Ancrer en glissant au bord de l’écran", tr: "Ekran kenarına sürükleyince yasla", tw: "拖曳到螢幕邊緣時貼齊視窗", ko: "화면 가장자리로 끌어 창 맞춤"), crate::opt(Opt::NoDragSnap) == 0, || flip(Opt::NoDragSnap)),
            toggle(fr(t!("Прилипают к краям экрана и друг к другу", "Snap to screen edges and to each other", ja: "画面の端やほかのウィンドウに吸着", pt: "Grudam nas bordas da tela e umas nas outras", zh: "吸附到屏幕边缘和其他窗口", es: "Ajustar a los bordes de la pantalla y entre sí", de: "An Bildschirmränder und aneinander andocken", tr: "Ekran kenarlarına ve birbirine yasla", tw: "貼齊螢幕邊緣與其他視窗", ko: "창을 화면 가장자리 및 서로 맞춰 붙이기"), "Aimanter aux bords de l'écran et entre elles"), crate::stick(), || crate::set_stick(!crate::stick())),
            Row::new(fr(t!("Разложить открытые окна плиткой", "Tile the open windows", ja: "開いているウィンドウを並べて表示", pt: "Organizar as janelas abertas lado a lado", zh: "平铺打开的窗口", es: "Organizar en mosaico las ventanas abiertas", de: "Offene Fenster kacheln", tr: "Açık pencereleri döşe", tw: "並排顯示開啟的視窗", ko: "열린 창을 나란히 배치"), "Disposer les fenêtres en mosaïque"), Kind::Action, |_| {
                DestroyWindow(WIN.get()); // an action on the windows: this one gets out of the way, as the menu did
                tile_windows();
            })
            .hint(i18n::shortcuts::get(i18n::shortcuts::Action::BarTile).display()),
            ];
            // the shortcut table is topbar's: under ArasakaOS the Win+ keys are reshell's
            if !arasaka() {
                v.push(Row::new(t!("Горячие клавиши…", "Keyboard shortcuts…", ja: "キーボード ショートカット…", pt: "Atalhos de teclado…", zh: "快捷键设置…", tw: "鍵盤快速鍵…"), Kind::Action, |_| {
                    let _ = i18n::shortcuts::open_tool(None);
                })
                .hint("›"));
            }
            v.extend([
            head(fr(t!("Рамка окон", "Window frame"), "Cadre des fenêtres")),
            studio::tok_row(None, winrust_common::theme::Tok::FrameBar),
            studio::tok_row(None, winrust_common::theme::Tok::FrameButton),
            {
                use winrust_common::caption::*;
                let looks = [(BLADES, fr(t!("Лезвия", "Blades"), "Lames")), (BLOCKS, fr(t!("Блоки", "Blocks"), "Blocs")), (LINES, fr(t!("Линии", "Lines"), "Traits"))];
                choice(fr(t!("Кнопки заголовка", "Title bar buttons"), "Boutons de la barre de titre"), &looks.map(|(v, l)| (v, l.to_string())), buttons(), |v| report(set_buttons(v)))
                    .hint(fr(t!("Видны при наведении: наведите на кнопки этого окна", "Seen on hover: hover this window's own"), "Visibles au survol : survolez ceux de cette fenêtre"))
            },
            {
                use winrust_common::caption::*;
                let sets = [(CLASSIC, fr(t!("Классические", "Classic"), "Classiques")), (SIGHT, fr(t!("Прицел", "Sight"), "Viseur")), (SIGHT_BARE, fr(t!("Прицел без точки", "Sight without dot"), "Viseur sans point"))];
                choice(fr(t!("Символы", "Symbols"), "Symboles"), &sets.map(|(v, l)| (v, l.to_string())), glyph_set(), |v| report(set_glyph_set(v)))
            },
            {
                use winrust_common::caption::*;
                let looks = [(BRACKETS, fr(t!("Уголки", "Brackets"), "Équerres")), (BEVEL, fr(t!("Скос", "Bevel"), "Biseau")), (HAIRLINE, fr(t!("Тонкая линия", "Hairline"), "Liseré"))];
                choice(fr(t!("Контур окон ArasakaOS", "ArasakaOS windows' border"), "Contour des fenêtres ArasakaOS"), &looks.map(|(v, l)| (v, l.to_string())), border(), |v| report(set_border(v)))
                    .hint(fr(t!("Меню, Параметры и другие окна ArasakaOS", "Menus, Settings and the other ArasakaOS windows"), "Les menus, les Paramètres et les autres fenêtres d'ArasakaOS"))
            },
            studio::contour_row(),
            head(fr(t!("Несколько мониторов", "Several monitors", ja: "複数のモニター", pt: "Vários monitores", zh: "多显示器", es: "Varios monitores", de: "Mehrere Monitore", tr: "Birden çok ekran", tw: "多顯示器", ko: "다중 모니터"), "Plusieurs écrans")),
            ]);
            // ArasakaOS sets its bars on the other screens in Layout
            if !arasaka() {
                let (mut devs, mut mons, mut primary) = (Vec::new(), Vec::new(), 0u32);
                for (i, (dev, r, is_primary)) in unsafe { crate::barmon::all() }.into_iter().enumerate() {
                    if is_primary {
                        primary = i as u32;
                    }
                    devs.push(dev);
                    mons.push((i as u32, tf!("Экран {} — {} × {}", "Display {} — {} × {}", ja: "ディスプレイ {} — {} × {}", pt: "Tela {} — {} × {}", zh: "显示器 {} — {} × {}", tw: "顯示器 {} — {} × {}", i + 1, r[2] - r[0], r[3] - r[1])));
                }
                let cur = crate::barmon::chosen().and_then(|c| devs.iter().position(|d| *d == c)).unwrap_or(primary as usize) as u32;
                let dev_row = devs.clone();
                let bar_mon = choice(t!("Монитор панели", "Bar's monitor", ja: "バーのモニター", pt: "Monitor da barra", zh: "任务栏所在的显示器", es: "Monitor de la barra", de: "Monitor der Leiste", fr: "Écran de la barre", tr: "Çubuğun ekranı", tw: "工作列所在顯示器", ko: "작업 표시줄 모니터"), &mons, cur, move |v| {
                    let dev = dev_row.get(v as usize).cloned().unwrap_or_default();
                    crate::barmon::set_chosen(&dev);
                    crate::refresh_windows();
                    crate::island::update();
                    relook(true);
                });
                v.push(bar_mon);
                v.push(toggle(t!("Панель на каждом мониторе", "A bar on every monitor", ja: "すべてのモニターにバー", pt: "Uma barra em cada monitor", zh: "每个显示器都有任务栏", es: "Una barra en cada monitor", de: "Eine Leiste auf jedem Monitor", fr: "Une barre sur chaque écran", tr: "Her ekranda bir çubuk", tw: "每個顯示器都顯示工作列", ko: "모든 모니터에 작업 표시줄 표시"), second::enabled(), || {
                    second::set_enabled(!second::enabled());
                    relook(true);
                }));
            }
            v.extend([
            restarts(toggle(fr(t!("Панель каждого монитора: только его окна", "Each bar shows only its monitor's windows", ja: "各モニターのバーはそのモニターのウィンドウだけ", pt: "Cada barra mostra só as janelas do seu monitor", zh: "每个任务栏只显示本显示器的窗口", es: "Cada barra muestra solo las ventanas de su monitor", de: "Jede Leiste zeigt nur die Fenster ihres Monitors", tr: "Her çubuk yalnızca kendi ekranının pencerelerini gösterir", tw: "每個工作列僅顯示該顯示器的視窗", ko: "각 모니터의 작업 표시줄에 해당 모니터의 창만 표시"), "Chaque barre ne montre que les fenêtres de son écran"), crate::opt(Opt::OwnMonitor) != 0, || {
                flip(Opt::OwnMonitor);
                relook(false);
            })),
            toggle(fr(t!("Alt+Tab показывает окна только своего монитора", "Alt+Tab shows only the windows of its monitor", ja: "Alt+Tab はそのモニターのウィンドウだけを表示", pt: "Alt+Tab mostra só as janelas do próprio monitor", zh: "Alt+Tab 只显示本显示器上的窗口", es: "Alt+Tab muestra solo las ventanas de su monitor", de: "Alt+Tab zeigt nur die Fenster des eigenen Monitors", tr: "Alt+Tab yalnızca bulunduğu ekranın pencerelerini gösterir", tw: "Alt+Tab 僅顯示目前顯示器的視窗", ko: "Alt+Tab에 현재 모니터의 창만 표시"), "Alt+Tab ne montre que les fenêtres de son écran"), st::alttab_per_monitor(), || report(st::set_alttab_per_monitor(!st::alttab_per_monitor()))),
            toggle(fr(t!("Клик по кнопке с несколькими окнами показывает превью", "Clicking a button with several windows shows previews", ja: "複数ウィンドウのボタンをクリックするとプレビュー", pt: "Clicar num botão com várias janelas mostra miniaturas", zh: "点击多窗口按钮时显示预览", es: "Hacer clic en un botón con varias ventanas muestra vistas previas", de: "Ein Klick auf eine Schaltfläche mit mehreren Fenstern zeigt Vorschauen", tr: "Birden çok penceresi olan düğmeye tıklayınca önizlemeleri göster", tw: "按一下包含多個視窗的按鈕時顯示預覽", ko: "여러 창이 있는 단추를 클릭하면 미리 보기 표시"), "Clic sur une app à plusieurs fenêtres : montrer les aperçus"), crate::opt(Opt::MenuClick) == 0, || flip(Opt::MenuClick))
                .unless((crate::opt(Opt::GroupClick) != 0).then(|| t!("только в обычном режиме", "Default mode only", ja: "既定モードのみ", pt: "apenas no modo Padrão", zh: "仅默认模式生效", es: "solo en modo Por defecto", de: "nur im Standardmodus", fr: "mode Par défaut uniquement", tr: "yalnızca Varsayılan modda", tw: "僅預設模式生效", ko: "기본값 모드에서만"))),
            ]);
            if !arasaka() && second::enabled() {
                v.extend([
                    toggle(t!("Кнопка «Пуск» на других мониторах", "Start button on other monitors", ja: "他のモニターのスタート ボタン", pt: "Botão Iniciar nos outros monitores", zh: "其他显示器上的“开始”按钮", cs: "Tlačítko Start na ostatních monitorech", es: "Botón Inicio en los demás monitores", de: "Start-Schaltfläche auf den anderen Monitoren", fr: "Bouton Démarrer sur les autres écrans", tr: "Diğer ekranlarda Başlat düğmesi", tw: "其他顯示器上的「開始」按鈕", ko: "다른 모니터의 시작 단추"), crate::opt(Opt::SecondNoStart) == 0, || {
                        flip(Opt::SecondNoStart);
                        second::invalidate();
                    }),
                    toggle(t!("Незапущенные закреплённые приложения на других мониторах", "Unopened pinned apps on other monitors", ja: "他のモニターの開いていないピン留めアプリ", pt: "Apps fixados não abertos nos outros monitores", zh: "其他显示器上未打开的固定应用", cs: "Neotevřené připnuté aplikace na ostatních monitorech", es: "Aplicaciones ancladas sin abrir en los demás monitores", de: "Nicht geöffnete angeheftete Apps auf den anderen Monitoren", fr: "Applications épinglées non ouvertes sur les autres écrans", tr: "Diğer ekranlarda açık olmayan sabitlenmiş uygulamalar", tw: "其他顯示器上未開啟的釘選應用程式", ko: "다른 모니터의 실행되지 않은 고정 앱"), crate::opt(Opt::SecondNoPins) == 0, || {
                        flip(Opt::SecondNoPins);
                        second::invalidate();
                    }),
                    toggle(t!("Значки в трее и скрытые значки на других мониторах", "Tray icons and overflow on other monitors", ja: "他のモニターのトレイ アイコンとオーバーフロー", pt: "Ícones da bandeja e excedentes nos outros monitores", zh: "其他显示器上的托盘图标和溢出区", cs: "Ikony v oznamovací oblasti a přetečení na ostatních monitorech", es: "Iconos de la bandeja y desbordamiento en los demás monitores", de: "Infobereich-Symbole und Überlauf auf den anderen Monitoren", fr: "Icônes de la zone de notification et dépassement sur les autres écrans", tr: "Diğer ekranlarda tepsi simgeleri ve taşma alanı", tw: "其他顯示器上的系統匣圖示與溢位區", ko: "다른 모니터의 트레이 아이콘 및 오버플로"), crate::opt(Opt::SecondNoTray) == 0, || {
                        flip(Opt::SecondNoTray);
                        second::invalidate();
                    }),
                    toggle(t!("Часы на других мониторах", "Clock on other monitors", ja: "他のモニターの時計", pt: "Relógio nos outros monitores", zh: "其他显示器上的时钟", cs: "Hodiny na ostatních monitorech", es: "Reloj en los demás monitores", de: "Uhr auf den anderen Monitoren", fr: "Horloge sur les autres écrans", tr: "Diğer ekranlarda saat", tw: "其他顯示器上的時鐘", ko: "다른 모니터의 시계"), crate::opt(Opt::SecondNoClock) == 0, || {
                        flip(Opt::SecondNoClock);
                        second::invalidate();
                    }),
                ]);
            }
            // the dock has no app menu nor grouped buttons of topbar's
            if !arasaka() {
                let group_clicks = [
                    (0u32, t!("Обычно", "Default", ja: "既定", pt: "Padrão", zh: "默认", es: "Por defecto", de: "Standard", fr: "Par défaut", tr: "Varsayılan", tw: "預設", ko: "기본값").to_string()),
                    (1, t!("Свернуть", "Minimize", ja: "最小化", pt: "Minimizar", zh: "最小化", es: "Minimizar", de: "Minimieren", fr: "Réduire", tr: "Küçült", tw: "最小化", ko: "최소화").to_string()),
                    (2, t!("Цикл", "Cycle", ja: "切替", pt: "Alternar", zh: "切换", es: "Alternar", de: "Wechseln", fr: "Alterner", tr: "Döngü", tw: "切換", ko: "전환").to_string()),
                ];
                v.extend([
                    choice(t!("Клик по группе окон", "Grouped icon click", ja: "グループアイコンのクリック", pt: "Clique em ícone agrupado", zh: "点击分组图标", es: "Clic en icono agrupado", de: "Klick auf Gruppensymbol", fr: "Clic sur icône groupée", tr: "Gruplanmış simge tıklaması", tw: "點擊群組圖示", ko: "그룹 아이콘 클릭"), &group_clicks, crate::opt(Opt::GroupClick), |v| crate::set_opt(Opt::GroupClick, v)),
                    choice(t!("Средний клик по кнопке", "Middle click on a button", ja: "ボタンの中クリック", pt: "Clique do meio num botão", zh: "鼠标中键点击按钮", es: "Clic central en un botón", de: "Mittelklick auf eine Schaltfläche", fr: "Clic du milieu sur un bouton", tr: "Düğmeye orta tıklama", tw: "在按鈕上按中鍵", ko: "단추에서 마우스 가운데 클릭"), &[(0u32, t!("Закрыть окно", "Close window", ja: "ウィンドウを閉じる", pt: "Fechar janela", zh: "关闭窗口", es: "Cerrar ventana", de: "Fenster schließen", fr: "Fermer la fenêtre", tr: "Pencereyi kapat", tw: "關閉視窗", ko: "창 닫기").to_string()), (1, t!("Новое окно приложения", "Open new instance", ja: "アプリの新しいウィンドウを開く", pt: "Abrir nova instância", zh: "打开新实例", es: "Abrir nueva instancia", de: "Neue Instanz öffnen", fr: "Ouvrir une nouvelle instance", tr: "Yeni örnek aç", tw: "開啟新應用程式視窗", ko: "새 인스턴스 열기").to_string())], crate::opt(Opt::MidNew), |v| crate::set_opt(Opt::MidNew, v)),
                    choice(t!("Отмена перетаскивания", "Cancel a drag", ja: "ドラッグの取り消し", pt: "Cancelar um arrasto", zh: "取消拖拽", es: "Cancelar un arrastre", fr: "Annuler un glissement", tr: "Sürüklemeyi iptal et", tw: "取消拖曳", ko: "드래그 취소", de: "Ziehen abbrechen"), &[
                        (0, t!("Правой кнопкой", "Right button", ja: "右ボタン", pt: "Botão direito", zh: "右键", es: "Botón derecho", fr: "Bouton droit", tr: "Sağ tuş", tw: "滑鼠右鍵", ko: "오른쪽 버튼", de: "Rechte Maustaste").to_string()),
                        (1, t!("Средней кнопкой", "Middle button", ja: "中ボタン", pt: "Botão do meio", zh: "中键", es: "Botón central", fr: "Bouton du milieu", tr: "Orta tuş", tw: "滑鼠中鍵", ko: "가운데 버튼", de: "Mittlere Maustaste").to_string()),
                        (2, t!("Выключено", "Off", ja: "オフ", pt: "Desligado", zh: "关", es: "Apagado", fr: "Désactivé", tr: "Kapalı", tw: "關閉", ko: "끄기", de: "Aus").to_string()),
                    ], crate::opt(Opt::DragCancel), |v| crate::set_opt(Opt::DragCancel, v)).hint(t!("когда перетаскивание висит над панелью", "while something is dragged over the bar", ja: "バーの上に何かをドラッグしている間", pt: "enquanto algo é arrastado sobre a barra", zh: "当有东西拖到任务栏上时", de: "wenn etwas über die Leiste gezogen wird", tr: "bir şey çubuğun üzerine sürüklenirken", tw: "有東西拖放到工具列上方時", ko: "항목이 작업 표시줄 위로 드래그되는 동안")),
                    toggle(fr(t!("«Завершить процесс» в меню значка", "End process in the app menu", ja: "アプリのメニューに「プロセスを終了」", pt: "Finalizar processo no menu do app", zh: "应用菜单中显示“结束进程”", es: "Finalizar proceso en el menú de la app", ko: "앱 메뉴에 '프로세스 종료' 표시", tw: "在應用程式功能表中顯示「結束處理程序」"), "« Terminer le processus » dans le menu de l'app"), crate::opt(Opt::NoKill) == 0, || flip(Opt::NoKill)),
                ]);
            }
            v.extend([
            toggle(fr(t!("Крупные карточки Alt+Tab", "Large Alt+Tab cards", ja: "Alt+Tab のカードを大きく", pt: "Cartões grandes no Alt+Tab", zh: "Alt+Tab 大卡片", es: "Tarjetas de Alt+Tab grandes", de: "Große Alt+Tab-Karten", tr: "Büyük Alt+Tab kartları", tw: "大型 Alt+Tab 卡片", ko: "Alt+Tab 미리 보기 크게 표시"), "Grandes cartes Alt+Tab"), crate::opt(Opt::BigAltTab) != 0, || flip(Opt::BigAltTab)),
            toggle(fr(t!("Alt+Tab: выбор окна мышью при наведении", "Alt+Tab: hovering picks a window", ja: "Alt+Tab: ポインターを重ねて選択", pt: "Alt+Tab: passar o mouse seleciona", zh: "Alt+Tab：鼠标悬停即选中", es: "Alt+Tab: pasar el ratón elige una ventana", de: "Alt+Tab: Zeigen wählt ein Fenster aus", tr: "Alt+Tab: üzerine gelince pencereyi seç", tw: "Alt+Tab：滑鼠懸停即選取視窗", ko: "Alt+Tab에서 마우스를 올려 창 선택"), "Alt+Tab : le survol choisit la fenêtre"), crate::opt(Opt::NoAltHover) == 0, || flip(Opt::NoAltHover)),
            head(fr(t!("Игры", "Games", ja: "ゲーム", pt: "Jogos", zh: "游戏"), "Jeux")),
            toggle(fr(t!("Клавиша Windows открывает «Пуск» во время полноэкранной игры", "The Windows key opens Start during a fullscreen game", ja: "全画面ゲーム中も Windows キーでスタートを開く", pt: "A tecla Windows abre o Iniciar durante um jogo em tela cheia", zh: "全屏游戏时 Windows 键打开开始菜单"), "La touche Windows ouvre Start pendant un jeu en plein écran"), crate::opt(Opt::GameWinOff) == 0, || flip(Opt::GameWinOff)),
            ]);
            if arasaka() {
                v.extend(key_helper_rows());
            }
            if arasaka() && winrust_common::rustyfiles::installed().is_some() {
                let files = [(0, "RustyFiles".to_string()), (1, "ArasakaOS".to_string())];
                v.push(head(fr(t!("Файлы", "Files", ja: "ファイル", pt: "Arquivos", zh: "文件"), "Fichiers")));
                v.push(choice(fr(t!("Файловый менеджер", "File explorer"), "Explorateur de fichiers"), &files, crate::opt(Opt::FilesOurs), |n| {
                    crate::set_opt(Opt::FilesOurs, n);
                    winrust_common::rustyfiles::bind_folders();
                }));
            }
            v.extend([
            head(fr(t!("Уведомления", "Notifications", ja: "通知", pt: "Notificações", zh: "通知", es: "Notificaciones", de: "Benachrichtigungen", tr: "Bildirimler", tw: "通知", ko: "알림"), "Notifications")),
            toggle(fr(t!("Показывать уведомления у часов", "Show notifications by the clock", ja: "時計のそばに通知を表示", pt: "Mostrar notificações perto do relógio", zh: "在时钟旁显示通知"), "Afficher les notifications près de l'horloge"), crate::opt(Opt::NoToasts) == 0, || flip(Opt::NoToasts))
                .hint(fr(t!("Когда Проводник Windows не запущен", "When Windows Explorer is not running", ja: "Windows エクスプローラーが動いていないとき", pt: "Quando o Explorer do Windows não está rodando", zh: "Windows 资源管理器未运行时"), "Quand l'Explorateur Windows ne tourne pas")),
            ]);
            v
        }
        5 => {
            let mut v = vec![restarts(head(fr(t!("Язык", "Language", ja: "言語", pt: "Idioma", zh: "语言", es: "Idioma", de: "Sprache", tr: "Dil", tw: "語言", ko: "언어"), "Langue")))];
            v.extend(i18n::Lang::ALL.into_iter().map(|l| {
                radio(l.name(), l == lang!(), move || {
                    i18n::set_lang(l);
                    InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0);
                })
            }));
            v
        }
        7 => {
            use winrust_common::arasaka::{set_theme_value, theme_value};
            let json = theme_json();
            let on = |key: &str| theme_value(&json, Some("animations"), key).is_none_or(|v| v != "false");
            let anim = |key: &'static str, label: &str| toggle(label, on(key), move || flip_theme("animations", key));
            let glitching = (!on("glitch")).then(|| fr(t!("Только с включённым глитчем", "Only with the glitch on"), "Seulement avec le glitch activé"));
            let block = |key: &'static str, label: &str| toggle(label, theme_value(&json, Some("idle"), key).is_none_or(|v| v != "false"), move || flip_theme("idle", key));
            let num = |section: Option<&str>, key: &str, default: f32| theme_value(&json, section, key).and_then(|v| v.parse::<f32>().ok()).unwrap_or(default);
            // the shell's glitch comes as often as it does at 1 when theme.json sets none
            let glitch: Vec<_> = [(20u32, fr(t!("Очень редко", "Very rarely"), "Très rarement")), (40, fr(t!("Редко", "Rarely"), "Rarement")), (70, fr(t!("Реже", "Less often"), "Moins souvent")), (100, fr(t!("Обычно", "Normal", ja: "標準", pt: "Normal", zh: "正常", es: "Normal", de: "Normal", tr: "Normal", tw: "正常", ko: "보통"), "Normal"))].into_iter().map(|(v, l)| (v, l.to_string())).collect();
            let modes = [(true, fr(t!("Рабочий стол поверх приложений", "The desktop comes over the apps"), "Le bureau passe devant les apps").to_string()), (false, fr(t!("Виджеты темнеют", "The widgets dim"), "Les widgets s'assombrissent").to_string())];
            let delays: Vec<_> = [60u32, 120, 300, 600, 900].into_iter().map(|s| (s, tf!("{} мин", "{} min", fr: "{} min", s / 60))).collect();
            let mut v = studio::anim_rows();
            v.extend([
                head(fr(t!("Эффекты рабочего стола", "Desktop effects"), "Effets du bureau")),
                anim("fx", fr(t!("Эффекты на обоях", "Wallpaper effects"), "Effets sur le fond d'écran")).hint(fr(t!("Декоративные анимации на обоях", "Decorative animations on the wallpaper"), "Animations décoratives sur le fond d'écran")),
                anim("neon", fr(t!("Мерцание неона", "Neon flicker"), "Scintillement néon")),
                anim("move", fr(t!("Анимировать виджеты при смене экрана", "Animate the widgets when they change screens"), "Animer les widgets quand ils changent d'écran")),
                anim("marquee", fr(t!("Прокрутка длинных названий", "Scrolling long titles"), "Défilement des titres longs")).hint(fr(t!("И названия на рельсе", "The rail's names too"), "Aussi pour les noms du rail")),
                anim("glitch", fr(t!("Глитч", "Glitch"), "Glitch")).hint(fr(t!("Время от времени помехи на часах и виджетах", "Now and then, glitches on the clock and widgets"), "Parasites de temps en temps sur l'horloge et les widgets")),
                theme_choice(&json, "animations", "glitchStyle", fr(t!("Форма глитча", "Glitch shape"), "Forme du glitch"), &[("split", fr(t!("Раздвоение и разрывы", "Color split and tears"), "Dédoublement et déchirures")), ("tear", fr(t!("Только разрывы", "Tears only"), "Déchirures seules")), ("letters", fr(t!("Только буквы", "Letters only"), "Lettres seules"))], 0, || {}).unless(glitching),
                choice(fr(t!("Частота глитча", "Glitch frequency"), "Fréquence du glitch"), &glitch, (num(None, "glitchIntensity", 1.0) * 100.0).round() as u32, |v| {
                    report(set_theme_value(None, "glitchIntensity", &format!("{}", v as f32 / 100.0)));
                })
                .unless(glitching),
                anim("logo", fr(t!("Логотип иногда сменяет время", "The logo now and then in place of the time"), "Le logo remplace l'heure par moments")).unless(glitching),
                head(fr(t!("Умное ожидание", "Smart idle"), "Veille intelligente")),
                choice(fr(t!("Во время ожидания", "While idle"), "Pendant la veille"), &modes, theme_value(&json, Some("idle"), "mode").is_none_or(|m| m.contains("desk")), |desk| {
                    report(set_theme_value(Some("idle"), "mode", if desk { "\"desk\"" } else { "\"dim\"" }));
                }),
                choice(fr(t!("Ожидание через", "Idle after"), "Délai avant la veille"), &delays, num(Some("idle"), "seconds", 300.0) as u32, |s| {
                    report(set_theme_value(Some("idle"), "seconds", &s.to_string()));
                }),
                sub(fr(t!("Не включать ожидание во время", "No idle during"), "Ne pas lancer la veille pendant")),
                block("blockGameOpen", fr(t!("Открытой игры", "An open game"), "Un jeu ouvert")),
                block("blockVideoVisible", fr(t!("Видео на экране", "A video on screen"), "Une vidéo à l'écran")),
                block("blockVoiceOrCall", fr(t!("Звонка или голосового чата", "A call or a voice chat"), "Un appel ou un chat vocal")),
            ]);
            v
        }
        9 => icon_rows(),
        BARMENU => {
            let op = i18n::style::bar_opacity();
            let entries = crate::barmenu::order();
            // the menu's own picture, edited where it stands: the chips sit on the rows of the menu itself
            let mut v = vec![head(t!("Меню при правом клике", "The menu as a right click shows it", ja: "右クリックで表示されるメニュー", pt: "O menu como um clique direito o mostra", zh: "右键看到的菜单", es: "El menú tal como lo muestra un clic derecho", de: "Das Menü, wie ein Rechtsklick es zeigt", fr: "Le menu tel qu'un clic droit l'affiche", tr: "Sağ tıklamanın gösterdiği menü", tw: "右鍵顯示的選單", ko: "오른쪽 클릭으로 보이는 메뉴")).hint(t!("✕ — убрать · ↑↓ — передвинуть · ─ — разделитель над строкой", "✕ — remove · ↑↓ — move · ─ — a divider over the row", ja: "✕ — 削除 · ↑↓ — 移動 · ─ — 行の上に区切り線", pt: "✕ — tira · ↑↓ — move · ─ — um separador sobre a linha", zh: "✕ — 移除 · ↑↓ — 移动 · ─ — 在该行上方加分隔线", es: "✕ — quita · ↑↓ — mueve · ─ — un separador sobre la fila", de: "✕ — entfernen · ↑↓ — verschieben · ─ — Trennlinie über der Zeile", fr: "✕ — retire · ↑↓ — déplace · ─ — un séparateur au-dessus de la ligne", tr: "✕ — kaldır · ↑↓ — taşı · ─ — satırın üstüne ayraç", tw: "✕ — 移除 · ↑↓ — 移動 · ─ — 在該列上方加分隔線", ko: "✕ — 제거 · ↑↓ — 이동 · ─ — 행 위에 구분선"))];
            v.push(Row { h: menu_preview_h() + lpx(dims().end), ..Row::new(String::new(), Kind::MenuList, move |code| {
                // a chip of the picture: its row and its action packed together (the row × 4 + the action)
                let (e, a) = (code / 4, code % 4);
                let preview = crate::barmenu::shown(&crate::barmenu::order(), |_| true);
                let Some(&(item, _)) = preview.get(e) else { return };
                let mut entries = crate::barmenu::order();
                match a {
                    0 => entries.retain(|en| !matches!(en, crate::barmenu::Entry::Item(x) if *x == item)),
                    1 => _ = crate::barmenu::shifted(&mut entries, item, true),
                    2 => _ = crate::barmenu::shifted(&mut entries, item, false),
                    _ => _ = crate::barmenu::divided(&mut entries, item),
                }
                crate::barmenu::save(&entries);
            }) });
            let hidden: Vec<crate::barmenu::Item> = crate::barmenu::CATALOG.iter().copied().filter(|i| !entries.iter().any(|e| matches!(e, crate::barmenu::Entry::Item(x) if x == i))).collect();
            if !hidden.is_empty() {
                v.push(head(t!("Вне меню", "Not in the menu", ja: "メニューにない項目", pt: "Fora do menu", zh: "不在菜单中", es: "Fuera del menú", de: "Nicht im Menü", fr: "Hors du menu", tr: "Menüde yok", tw: "不在選單中", ko: "메뉴에 없음")));
                for i in hidden {
                    v.push(Row::new(crate::fly::menus::bar_menu_label(i, op), Kind::Action, move |_| {
                        let mut entries = crate::barmenu::order();
                        entries.push(crate::barmenu::Entry::Item(i));
                        crate::barmenu::save(&entries);
                    }).hint(t!("Нажмите, чтобы вернуть", "Click to put it back", ja: "クリックで戻す", pt: "Clique para devolver", zh: "点击以放回", es: "Haz clic para devolverlo", de: "Klicken, um es zurückzuholen", fr: "Cliquez pour le remettre", tr: "Geri almak için tıkla", tw: "點擊以放回", ko: "클릭하여 되돌리기")));
                }
            }
            v.push(Row::new(t!("Порядок как в Windows 10", "The order as in Windows 10", ja: "Windows 10 と同じ順序", pt: "A ordem como no Windows 10", zh: "与 Windows 10 相同的顺序", es: "El orden como en Windows 10", de: "Die Reihenfolge wie in Windows 10", fr: "L'ordre comme dans Windows 10", tr: "Windows 10'daki gibi sıra", tw: "與 Windows 10 相同的順序", ko: "Windows 10과 같은 순서"), Kind::Action, |_| {
                crate::barmenu::save(&crate::barmenu::default_order());
            }));
            v.push(toggle(t!("Сочетания клавиш в меню", "Keyboard shortcuts in the menu", ja: "メニューのショートカット キー", pt: "Atalhos de teclado no menu", zh: "菜单中的快捷键", es: "Atajos de teclado en el menú", de: "Tastenkürzel im Menü", fr: "Raccourcis clavier dans le menu", tr: "Menüde kısayol tuşları", tw: "選單中的鍵盤快速鍵", ko: "메뉴의 키보드 단축키"), crate::opt(Opt::NoMenuHints) == 0, || flip(Opt::NoMenuHints)).hint(t!("Win+D у «Показать рабочий стол» и другие", "Win+D by 'Show the desktop' and the others", ja: "「デスクトップの表示」の Win+D など", pt: "Win+D em 'Mostrar a área de trabalho' e outros", zh: "“显示桌面”旁的 Win+D 等", es: "Win+D en 'Mostrar el escritorio' y otros", de: "Win+D bei „Desktop anzeigen“ und andere", fr: "Win+D à côté de « Afficher le Bureau », entre autres", tr: "'Masaüstünü göster' yanındaki Win+D ve diğerleri", tw: "「顯示桌面」旁的 Win+D 等", ko: "'바탕 화면 보이기'의 Win+D 등")));
            v
        }
        ISLAND => island_rows(),
        SHOTS => shot_rows(),
        manage::GROUPS | manage::ACTIONS => manage::rows(s),
        _ => vec![
            head(fr(t!("По умолчанию", "Defaults", ja: "既定値", pt: "Padrões", zh: "默认值", es: "Valores predeterminados", de: "Standardwerte", tr: "Varsayılanlar", tw: "預設值", ko: "기본값"), "Valeurs par défaut")),
            Row {
                confirm: true,
                ..Row::new(fr(t!("Сбросить всё по умолчанию", "Reset everything to defaults", ja: "すべて初期設定に戻す", pt: "Restaurar tudo ao padrão", zh: "将所有设置恢复默认", es: "Restablecer todo a los valores predeterminados", de: "Alles auf Standard zurücksetzen", tr: "Her şeyi varsayılana sıfırla", tw: "將所有設定重設為預設值", ko: "모든 설정을 기본값으로 초기화"), "Tout remettre par défaut"), Kind::Danger, |_| {
                    report(i18n::style::reset_all());
                    crate::OPTS.iter().for_each(|o| crate::set_opt(o.0, 0));
                    crate::barmon::set_chosen("");
                    crate::set_power_shown(true);
                    crate::set_stick(false);
                    _ = std::fs::remove_file(crate::barmenu::file()); // the menu's order and the lock go back to their own defaults too
                    _ = std::fs::remove_file(crate::arrange::lock_file());
                    crate::arrange::LOCK.store(0xFF, Relaxed);
                    second::set_enabled(true);
                    second::invalidate();
                    reset_shown();
                    crate::refresh_windows();
                    relook(true);
                })
            },
        ],
    };
    if bar_settings_locked() && s != 5 {
        v.insert(0, Row::new(t!("Настройки панели заблокированы политикой (NoSetTaskbar)", "Bar settings are locked by policy (NoSetTaskbar)", ja: "ポリシー (NoSetTaskbar) によりバー設定はロックされています", pt: "Configurações da barra bloqueadas pela política (NoSetTaskbar)", zh: "任务栏设置已被策略 (NoSetTaskbar) 锁定", tw: "工作列設定已由原則 (NoSetTaskbar) 鎖定"), Kind::Note, |_| {}));
    }
    v
}

/// arasaka-shell's icons: the set in use among the installed ones, then every set of the catalogue to download or remove.
fn icon_rows() -> Vec<Row> {
    use crate::icon_install::{self as inst, State};
    use winrust_common::icon_sets::{Set, catalog};
    let chosen = winrust_common::arasaka::theme_value(&theme_json(), Some("icons"), "set");
    let installed = |s: &Set| inst::state(s) == State::Installed;
    let cur = catalog().iter().find(|s| installed(s) && chosen.as_deref().is_some_and(|c| c.trim_matches('"') == s.id));
    // the shell starts again on this: it reads the set once
    let pick = |id: &'static str| move || {
        report(winrust_common::arasaka::set_theme_value(Some("icons"), "set", &format!("\"{id}\"")));
        unsafe { relook(true) };
    };
    let mut v = vec![restarts(head(fr(t!("Набор значков", "Icon set"), "Jeu d'icônes"))), radio(fr(t!("Значки ArasakaOS", "ArasakaOS icons"), "Icônes d'ArasakaOS"), cur.is_none(), pick(""))];
    v.extend(catalog().iter().filter(|s| installed(s)).map(|s| radio(s.name.clone(), cur.is_some_and(|c| c.id == s.id), pick(&s.id))));

    let repaint = {
        let h = WIN.get() as usize;
        move || unsafe {
            ROWS_STALE.store(true, Relaxed);
            InvalidateRect(h as HWND, null(), 0);
        }
    };
    let french = !fr("", "fr").is_empty();
    v.push(head(fr(t!("Каталог", "Catalog"), "Catalogue")));
    for s in catalog() {
        let look = if french && !s.look_fr.is_empty() { &s.look_fr } else { &s.look };
        let about = format!("{} {} · {look} · {}", s.count, fr(t!("значков", "icons"), "icônes"), s.license);
        let size = if french { format!("{:.1} Mo", s.unpacked_mb).replace('.', ",") } else { format!("{:.1} MB", s.unpacked_mb) };
        let install = { let r = repaint.clone(); move |_: usize| inst::install(s, r.clone()) };
        let was_chosen = cur.is_some_and(|c| c.id == s.id);
        let remove = move |_: usize| {
            inst::remove(s);
            if was_chosen {
                unsafe { relook(true) };
            }
        };
        let name = &s.name;
        v.push(match inst::state(s) {
            State::Missing => Row::new(format!("{name} · {} · {size}", fr(t!("Скачать и установить", "Download and install", fr: "Télécharger et installer"), "Télécharger et installer")), Kind::Action, install).hint(about),
            State::Busy(p) => Row::new(format!("{name} · {} {p} %", fr(t!("Загрузка…", "Downloading…"), "Téléchargement…")), Kind::Action, |_| {}).hint(about),
            State::Installed => Row { confirm: true, ..Row::new(format!("{name} · {}", fr(t!("Удалить", "Remove"), "Supprimer")), Kind::Danger, remove).hint(format!("{} · {about}", fr(t!("Установлено", "Installed"), "Installé"))) },
            State::Failed(e) => Row::new(format!("{name} · {} : {e}", fr(t!("Ошибка", "Failed"), "Échec")), Kind::Action, move |i| if s.installed() { remove(i) } else { install(i) }).hint(fr(t!("Повторить", "Try again"), "Réessayer")),
        });
    }
    v
}

/// The Windows colour dialog, starting at `now`; None when cancelled.
pub(crate) unsafe fn ask_color(owner: HWND, now: u32) -> Option<u32> {
    use windows_sys::Win32::UI::Controls::Dialogs::{CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW};
    static CUST: std::sync::Mutex<[u32; 16]> = std::sync::Mutex::new([0xFFFFFF; 16]);
    // a copy: the dialog runs a message loop, and a second one opened from the bar meanwhile would wait on the lock forever
    let mut cust = *CUST.lock().unwrap();
    let mut cc: CHOOSECOLORW = zeroed();
    cc.lStructSize = size_of::<CHOOSECOLORW>() as u32;
    cc.hwndOwner = owner;
    cc.rgbResult = now;
    cc.lpCustColors = cust.as_mut_ptr();
    cc.Flags = CC_RGBINIT | CC_FULLOPEN;
    let ok = ChooseColorW(&mut cc) != 0;
    *CUST.lock().unwrap() = cust;
    ok.then_some(cc.rgbResult)
}

/// The next row the keyboard can stand on after `from`, downwards or upwards; stays put at the ends.
fn step(live: &[bool], from: Option<usize>, down: bool) -> Option<usize> {
    let mut i = from;
    loop {
        i = match (i, down) {
            (None, true) => Some(0),
            (None, false) => live.len().checked_sub(1),
            (Some(k), true) => (k + 1 < live.len()).then_some(k + 1),
            (Some(k), false) => k.checked_sub(1),
        };
        match i {
            None => return from.or_else(|| live.iter().position(|&l| l)),
            Some(k) if live[k] => return Some(k),
            _ => {}
        }
    }
}

/// What row `i` took under its label at the last paint, logical px: its chips on lines of their own, its hint below.
fn extra(i: usize, r: &Row) -> i32 {
    LAID.with_borrow(|l| l.1.get(i).filter(|e| e.0 == r.label).map_or(0, |e| e.1))
}

/// Where each row starts below the page's top, logical px, then where the last one ends.
fn tops(rs: &[Row]) -> Vec<i32> {
    std::iter::once(0).chain(rs.iter().enumerate().scan(0, |y, (i, r)| {
        *y += r.h + extra(i, r);
        Some(*y)
    })).collect()
}

/// How far rows `total` logical px high can scroll in a content area `h` px high.
fn max_scroll(total: i32, h: i32) -> i32 {
    (lpx(dims().top + dims().end) + total - h).max(0)
}

/// The scroll that shows the row from `t` to `b` whole, moving as little as possible from `now`.
fn keep_visible(now: i32, t: i32, b: i32, h: i32) -> i32 {
    now.min(t).max(lpx(dims().top + dims().keep) + b - h)
}

/// Brings the open settings window to the front, this process's or another's: one at a time, or a change made in
/// one would be undone by the other.
pub(crate) unsafe fn front() -> bool {
    let w = FindWindowW(wide(CLASS).as_ptr(), null());
    if w.is_null() {
        return false;
    }
    if IsIconic(w) != 0 {
        ShowWindow(w, SW_RESTORE);
    }
    SetForegroundWindow(w);
    true
}

/// Opens the window, or brings the open one to the front.
pub(crate) unsafe fn bar_settings() {
    if front() {
        return;
    }
    fly::close(); // a flyout still open (the clock's, a menu) fades out
    let (hi, class) = (GetModuleHandleW(null()), wide(CLASS));
    let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi, hIcon: LoadIconW(hi, 1 as _), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() };
    RegisterClassW(&wc); // 0 the second time: the class is there already
    // in the middle of the monitor the bar is on
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromWindow(BAR.load(Relaxed) as HWND, MONITOR_DEFAULTTOPRIMARY), &mut mi);
    let a = mi.rcWork;
    let (ww, wh) = (dpx(dims().width).min(a.right - a.left), dpx(dims().height).min(a.bottom - a.top));
    (SEC.set(shown()[0]), FOCUS.set(None), IN_SIDE.set(true), SCROLL.set(0), ARMED.set(None), HOVER.set(None));
    (refresh(), ERR.take());
    let h = CreateWindowExW(0, class.as_ptr(), wide(title()).as_ptr(), WS_OVERLAPPEDWINDOW & !WS_MAXIMIZEBOX, a.left + (a.right - a.left - ww) / 2, a.top + (a.bottom - a.top - wh) / 2, ww, wh, null_mut(), null_mut(), hi, null());
    if h.is_null() {
        return;
    }
    WIN.set(h);
    winrust_common::caption::attach(h);
    winrust_common::icons::apply(h, 1);
    ShowWindow(h, SW_SHOW);
    SetForegroundWindow(h);
}

/// The caption's colour, one surface with the section list.
fn side() -> u32 {
    mix(pal().bg, pal().text, dims().side_tint)
}

/// The content height in logical px.
unsafe fn content_h(h: HWND) -> i32 {
    let c = winrust_common::caption::content(h);
    ((c.bottom - c.top) as f32 / SCALE.get()) as i32
}

unsafe fn goto(h: HWND, s: usize) {
    RESET_ARMED.set(false); // a reset that was asked for the last section stays behind
    if s != SEC.get() {
        (SEC.set(s), FOCUS.set(None), SCROLL.set(0), ARMED.set(None), ERR.take(), EDIT.take());
        manage::reset();
        studio::reset();
    }
    refresh();
    InvalidateRect(h, null(), 0);
}

/// Runs `f` and shows the result.
unsafe fn run(h: HWND, f: impl FnOnce()) {
    ERR.take();
    f();
    if IsWindow(h) == 0 {
        return; // the action closed the window
    }
    refresh();
    SetWindowTextW(h, wide(title()).as_ptr()); // the language may have changed
    InvalidateRect(h, null(), 0);
}

/// Runs row `i` (chip `opt` of a row of choices; a click beside the chips only puts the focus there) and shows the result.
unsafe fn activate(h: HWND, i: usize, opt: Option<usize>) {
    if bar_settings_locked() && SEC.get() != 5 {
        return; // the policy forbids changing bar settings
    }
    let Some(r) = rows(SEC.get()).into_iter().nth(i).filter(Row::live) else { return };
    let armed = ARMED.replace(None) == Some(i);
    run(h, || {
        if r.confirm && !armed {
            ARMED.set(Some(i));
        } else if opt.is_some() || !matches!(r.kind, Kind::Choice(..) | Kind::Tiles(..) | Kind::Slider { .. } | Kind::Wheel(_) | Kind::Preview | Kind::MenuList) {
            (r.act)(opt.unwrap_or(0));
        }
    });
}

/// Ends the typing in a field; `keep` gives the text to its row.
unsafe fn edit_end(h: HWND, keep: bool) {
    let Some((i, s)) = EDIT.take() else { return };
    if i == SEARCHING {
        if !keep {
            SEARCH.take();
        }
        InvalidateRect(h, null(), 0);
        return;
    }
    match rows(SEC.get()).into_iter().nth(i).and_then(|r| r.field) {
        Some((_, f)) if keep => run(h, || f(s.trim())),
        _ => {
            InvalidateRect(h, null(), 0);
        }
    }
}

/// A character typed while a field is open: Backspace, Ctrl+V and printable ones; Enter and Esc come as keys.
unsafe fn typed(h: HWND, ch: u16) {
    let changed = EDIT.with_borrow_mut(|e| {
        let Some((_, s)) = e else { return false };
        match ch {
            8 => {
                s.pop();
            }
            0x16 => s.extend(clipboard().lines().next().unwrap_or("").chars().filter(|c| !c.is_control())),
            c if c >= 32 => s.extend(char::from_u32(c as u32)),
            _ => return false,
        }
        s.truncate(s.char_indices().nth(40).map_or(s.len(), |(k, _)| k));
        true
    });
    if changed {
        // the search filters as it is typed
        if let Some((SEARCHING, q)) = EDIT.with_borrow(|e| e.clone()) {
            (SEARCH.set(q), SCROLL.set(0), FOCUS.set(None));
        }
        InvalidateRect(h, null(), 0);
    }
}

unsafe fn clipboard() -> String {
    use windows_sys::Win32::System::{DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard}, Memory::{GlobalLock, GlobalSize, GlobalUnlock}};
    if OpenClipboard(WIN.get()) == 0 {
        return String::new();
    }
    let mut s = String::new();
    let d = GetClipboardData(13); // CF_UNICODETEXT
    let p = if d.is_null() { null() } else { GlobalLock(d as _) as *const u16 };
    if !p.is_null() {
        let n = (0..GlobalSize(d as _) / 2).take_while(|&k| *p.add(k) != 0).count();
        s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
        GlobalUnlock(d as _);
    }
    CloseClipboard();
    s
}

/// The slider's value under `x`, on its track `r`.
fn slider_at(x: i32, r: RECT, min: i32, max: i32, step: i32) -> i32 {
    let t = (x - r.left) as f32 / (r.right - r.left).max(1) as f32;
    let v = min as f32 + t.clamp(0.0, 1.0) * (max - min) as f32;
    (min + ((v - min as f32) / step as f32).round() as i32 * step).clamp(min, max)
}

unsafe fn key(h: HWND, vk: u16) {
    if EDIT.with_borrow(Option::is_some) {
        if vk == VK_RETURN || vk == VK_ESCAPE {
            edit_end(h, vk == VK_RETURN);
        }
        return;
    }
    let rs = rows(SEC.get());
    let live: Vec<bool> = rs.iter().map(Row::live).collect();
    let list = shown();
    FOCUS.set(FOCUS.get().filter(|&i| i < live.len())); // a deleted template took its row away
    KEYS.set(true);
    match vk {
        VK_ESCAPE => {
            DestroyWindow(h);
            return;
        }
        VK_TAB => IN_SIDE.set(!IN_SIDE.get()),
        VK_UP | VK_DOWN if IN_SIDE.get() => {
            let at = list.iter().position(|&s| s == SEC.get()).unwrap_or(0);
            goto(h, list[if vk == VK_UP { at.saturating_sub(1) } else { (at + 1).min(list.len() - 1) }]);
        }
        VK_RIGHT | VK_RETURN if IN_SIDE.get() => IN_SIDE.set(false),
        VK_UP | VK_DOWN | VK_HOME | VK_END if !IN_SIDE.get() => {
            let to = match vk {
                VK_HOME => step(&live, None, true),
                VK_END => step(&live, None, false),
                _ => step(&live, FOCUS.get(), vk == VK_DOWN),
            };
            FOCUS.set(to);
        }
        VK_LEFT | VK_RIGHT if !IN_SIDE.get() => {
            let left = vk == VK_LEFT;
            let pick = |n: usize, cur: Option<usize>| {
                let c = cur.unwrap_or(0);
                Some(if left { c.saturating_sub(1) } else { (c + 1).min(n - 1) }).filter(|&to| Some(to) != cur)
            };
            match FOCUS.get().and_then(|i| rs.get(i).map(|r| (i, &r.kind))) {
                Some((i, Kind::Choice(o, cur))) => {
                    if let Some(to) = pick(o.len(), *cur) {
                        activate(h, i, Some(to));
                    }
                }
                Some((i, Kind::Tiles(t, ..))) => {
                    if let Some(to) = pick(t.len(), t.iter().position(|t| t.on)) {
                        activate(h, i, Some(to));
                    }
                }
                Some((i, Kind::Slider { min, max, step, v, .. })) => {
                    let step = if GetKeyState(VK_SHIFT as i32) < 0 { step * 10 } else { *step };
                    let to = (v + if left { -step } else { step }).clamp(*min, *max);

                    if to != *v {
                        activate(h, i, Some(to as usize));
                    }
                }
                _ if left => IN_SIDE.set(true),
                _ => {}
            }
        }
        VK_RETURN | VK_SPACE if !IN_SIDE.get() => {
            if let Some(i) = FOCUS.get() {
                activate(h, i, None);
            }
        }
        _ => return,
    }
    if !IN_SIDE.get() {
        FOCUS.set(FOCUS.get().or_else(|| step(&live, None, true)));
        if let Some(i) = FOCUS.get() {
            let t = tops(&rs);
            SCROLL.set(keep_visible(SCROLL.get(), t[i], t[i + 1], content_h(h)));
        }
    }
    InvalidateRect(h, null(), 0);
}

unsafe fn hit(x: i32, y: i32) -> Option<Hit> {
    // the chips, swatches and buttons lie inside their row: they come first
    HITS.with_borrow(|v| {
        let at = |part: bool| v.iter().rev().find(|(r, h)| !matches!(h, Hit::Row(_) | Hit::Side(_) | Hit::Search | Hit::MenuRow(_)) == part && x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|&(_, h)| h);
        at(true).or_else(|| at(false))
    })
}

/// Where hit `h` was drawn by the last paint.
fn hit_rect(h: Hit) -> Option<RECT> {
    HITS.with_borrow(|v| v.iter().find(|(_, k)| *k == h).map(|&(r, _)| r))
}

/// The row a hit belongs to.
fn row_of(h: Hit) -> Option<usize> {
    match h {
        Hit::Search | Hit::Side(_) | Hit::Reset | Hit::MenuRow(_) => None,
        Hit::Row(i) | Hit::Chip(i, _) | Hit::Swatch(i, _) | Hit::Btn(i, _) | Hit::Field(i) | Hit::Slider(i) | Hit::Wheel(i) => Some(i),
    }
}

/// A Segoe glyph rather than text: every character in the private use area.
fn glyph(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| ('\u{E000}'..='\u{F8FF}').contains(&c))
}

unsafe fn paint(h: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(h, &mut ps);
    draw(h, wdc);
    EndPaint(h, &ps);
}

/// The whole window on `wdc`: for WM_PAINT, and for WM_PRINTCLIENT, so that PrintWindow takes it even hidden.
unsafe fn draw(h: HWND, wdc: HDC) {
    let d = dims();
    let [s1, s2, s3, s4, s5, ..] = apps().spaces().map(dpx);
    let (pad, nav_pad, half) = (dpx(d.pad), dpx(d.nav_pad), s3 / 2);
    let c = winrust_common::caption::content(h);
    let (cw, ch) = (c.right - c.left, c.bottom - c.top);
    let cr = RECT { left: 0, top: 0, right: cw, bottom: ch };
    let (dc, bmp) = (CreateCompatibleDC(wdc), CreateCompatibleBitmap(wdc, cw, ch));
    let old = SelectObject(dc, bmp);
    SetBkMode(dc, TRANSPARENT as i32);
    let p = pal();
    let danger = apps().roles.danger;
    let (card, side, line) = (card(), side(), mix(p.bg, p.text, d.line_tint));
    let [f_body, f_title, f_small, f_head, f_glyph] = fonts();
    let of = SelectObject(dc, f_body);
    let hov = HOVER.get();
    let keys = KEYS.get();
    let swept = HOVER_AT.get().map_or(1.0, |t| winrust_common::look::swept(t.elapsed().as_secs_f32() * 1000.0));
    if swept < 1.0 {
        SetTimer(h, T_SWEEP, winrust_common::theme::FRAME_MS, None);
    }
    let ring = |r: RECT| {
        fill(dc, r, p.accent, CUT);
        fill(dc, RECT { left: r.left + sc(2), top: r.top + sc(2), right: r.right - sc(2), bottom: r.bottom - sc(2) }, card, CUT);
    };
    let mut hits = Vec::new();
    fill(dc, cr, p.bg, 0);
    // the section list as wide as its longest name in the body face: one size for all of them
    let secs = sections();
    let nav = shown().iter().map(|&i| text_size(dc, f_body, secs[i].1).0 + dpx(d.text_x) + s3 + 2 * nav_pad).fold(dpx(d.side_w), i32::max);
    winrust_common::style::backdrop(dc, RECT { left: nav, ..cr }, SCALE.get());
    fill(dc, RECT { right: nav, ..cr }, side, 0);
    fill(dc, RECT { left: nav, right: nav + 1, ..cr }, line, 0);

    // the search, at the top of the section list
    let editing = EDIT.with_borrow(|e| e.clone());
    let typing = editing.as_ref().filter(|e| e.0 == SEARCHING).map(|e| e.1.clone());
    let sr = RECT { left: nav_pad, top: dpx(d.nav_top), right: nav - nav_pad, bottom: dpx(d.nav_top + d.nav_h) - s3 };
    fill(dc, sr, if typing.is_some() { p.accent } else { line }, 0);
    fill(dc, RECT { left: sr.left + 1, top: sr.top + 1, right: sr.right - 1, bottom: sr.bottom - 1 }, if hov == Some(Hit::Search) { mix(side, p.text, d.hot_tint) } else { mix(side, p.bg, d.field_tint) }, 0);
    SelectObject(dc, f_glyph);
    text(dc, "\u{E721}", RECT { left: sr.left + nav_pad, right: sr.left + nav_pad + dpx(d.search_glyph), ..sr }, if typing.is_some() { p.accent } else { p.dim }, DT_CENTER);
    SelectObject(dc, f_body);
    let q = typing.clone().unwrap_or_else(|| SEARCH.with_borrow(|q| q.clone()));
    let tr = RECT { left: sr.left + dpx(d.search_text), right: sr.right - nav_pad, ..sr };
    if q.is_empty() {
        text(dc, fr("Search settings", "Rechercher un réglage"), tr, p.dim, DT_LEFT);
    } else {
        text(dc, &q, tr, p.text, DT_LEFT);
    }
    if typing.is_some() {
        let x = (tr.left + if q.is_empty() { 0 } else { text_size(dc, f_body, &q).0 } + 1).min(tr.right);
        fill(dc, RECT { left: x, top: (sr.top + sr.bottom) / 2 - s4, right: x + sc(1).max(1), bottom: (sr.top + sr.bottom) / 2 + s4 }, p.accent, 0);
    }
    hits.push((sr, Hit::Search));

    // the section list: none is chosen while the search shows its results
    let searched = SEC.get() == ESSENTIALS && SEARCH.with_borrow(|q| !q.is_empty());
    for (pos, &i) in shown().iter().enumerate() {
        let (glyph, name, _) = secs[i];
        let row = pos as f32 + 1.0;
        let r = RECT { left: nav_pad, top: dpx(d.nav_top + d.nav_h * row), right: nav - nav_pad, bottom: dpx(d.nav_top + d.nav_h * (row + 1.0)) - sc(2) };
        let sel = i == SEC.get() && !searched;
        if sel {
            winrust_common::look::chosen(dc, r, side, corner(r), true);
        } else if hov == Some(Hit::Side(i)) {
            winrust_common::look::sweep(dc, r, side, swept);
        }
        if sel && keys && IN_SIDE.get() {
            fill(dc, RECT { top: r.bottom - sc(2), ..r }, p.accent, 0);
        }
        SelectObject(dc, f_glyph);
        text(dc, glyph, RECT { left: r.left + dpx(d.glyph_x), right: r.left + dpx(d.glyph_x + d.glyph_w), ..r }, if sel { p.accent } else { p.dim }, DT_CENTER);
        SelectObject(dc, f_body);
        text(dc, name, RECT { left: r.left + dpx(d.text_x), right: r.right - s3, ..r }, if sel { p.text } else { mix(p.dim, p.text, 0.5) }, DT_LEFT);
        hits.push((r, Hit::Side(i)));
    }

    // the chosen section
    let (cl, crt) = (nav + dpx(d.margin), cw - dpx(d.margin));
    let (_, name, sub) = secs[SEC.get().min(secs.len() - 1)];
    let name = if searched { fr("Search", "Recherche") } else { name }.to_uppercase();
    let sub = if searched { fr("Every setting whose name, group or key holds the words", "Tous les réglages dont le nom, le groupe ou la clé contient ces mots") } else { sub };
    let reset_label = t!("Сброс", "Reset", ja: "リセット", pt: "Restaurar", zh: "重置", es: "Restablecer", de: "Zurücksetzen", fr: "Réinitialiser", tr: "Sıfırla", tw: "重設", ko: "초기화");
    let reset_w = if resettable(SEC.get()) && !searched { text_size(dc, f_small, reset_label).0 + dpx(d.glyph_w) + s5 + s3 } else { 0 };
    SelectObject(dc, f_title);
    text(dc, &name, RECT { left: cl, top: dpx(d.title_y), right: crt - reset_w, bottom: dpx(d.title_y + d.title_h) }, p.text, DT_LEFT);
    let rs = painted_rows(); // before the subtitle: building them may report an error there
    SelectObject(dc, f_small);
    ERR.with_borrow(|e| {
        let (s, c) = if e.is_empty() { (sub, p.dim) } else { (e.as_str(), danger) };
        text(dc, s, RECT { left: cl, top: dpx(d.sub_y), right: crt, bottom: dpx(d.sub_y + d.sub_h) }, c, DT_LEFT);
    });
    // the section's reset, at the top right corner: the first click asks, the second puts every setting of the section
    // back to how a fresh install shows them
    if reset_w > 0 {
        let armed = RESET_ARMED.get();
        let rc = RECT { left: crt - reset_w, top: dpx(d.title_y), right: crt, bottom: dpx(d.title_y + d.title_h) };
        ctl(dc, rc, if armed { mix(card, danger, d.btn_hot) } else if hov == Some(Hit::Reset) { mix(card, p.text, d.hot_tint) } else { card });
        let ink = if armed { danger } else { p.dim };
        SelectObject(dc, f_glyph);
        text(dc, "\u{E777}", RECT { left: rc.left + s3, right: rc.left + s3 + dpx(d.glyph_w), ..rc }, ink, DT_CENTER);
        SelectObject(dc, f_small);
        text(dc, reset_label, RECT { left: rc.left + s3 + dpx(d.glyph_w), right: rc.right - s3, ..rc }, ink, DT_LEFT);
        hits.push((rc, Hit::Reset));
    }
    fill(dc, RECT { left: cl, top: dpx(d.rule_y), right: cl + dpx(d.rule_w), bottom: dpx(d.rule_y) + dpx(d.rule_h).max(1) }, p.accent, 0);
    let t = tops(&rs);
    let scroll = SCROLL.get().min(max_scroll(t[rs.len()], (ch as f32 / SCALE.get()) as i32));
    SCROLL.set(scroll);
    let saved = SaveDC(dc);
    let top = dpx(d.top) - s4; // rows scrolled under the title take no clicks
    IntersectClipRect(dc, nav + 1, top, cw, ch);
    let y_of = |i: usize| sc(lpx(d.top) + t[i] - scroll);
    // the element the pointer or the keyboard is on, outlined in the preview
    let spot = hov.and_then(row_of).or(FOCUS.get().filter(|_| keys && !IN_SIDE.get())).and_then(|k| rs.get(k)?.el);
    // one card behind each run of rows between captions
    let mut i = 0;
    while i < rs.len() {
        if !rs[i].carded() {
            i += 1;
            continue;
        }
        let s = i;
        while i < rs.len() && rs[i].carded() {
            i += 1;
        }
        fill(dc, RECT { left: cl, top: y_of(s), right: crt, bottom: y_of(i) }, card, CUT);
    }
    let mut laid: Vec<(String, i32)> = rs.iter().map(|r| (r.label.clone(), 0)).collect();
    let was = LAID.with_borrow(|l| l.0 == cw).then(|| rs.iter().enumerate().map(|(i, r)| extra(i, r)).collect::<Vec<_>>());
    for (i, r) in rs.iter().enumerate() {
        let rc = RECT { left: cl, top: y_of(i), right: crt, bottom: y_of(i + 1) };
        // a row out of sight is still laid once, so that the page knows its height
        if (rc.bottom < 0 || rc.top > ch) && let Some(was) = &was {
            laid[i].1 = was[i];
            continue;
        }
        if i > 0 && rs[i - 1].setting() && r.carded() {
            fill(dc, RECT { left: cl + pad, top: rc.top, right: crt - pad, bottom: rc.top + 1 }, line, 0);
        }
        if let Kind::Head | Kind::Sub = r.kind {
            // a section's reset and its count of changed settings, always shown
            let cap = if let Kind::Head = r.kind { RECT { left: cl + s2, top: rc.bottom - dpx(d.head), right: crt, bottom: rc.bottom - s3 } } else { RECT { left: cl + pad, right: crt - pad, ..rc } };
            let (mut rx, cy) = (cap.right - s5, (cap.top + cap.bottom) / 2);
            for (k, b) in r.btns.iter().enumerate().rev() {
                SelectObject(dc, f_glyph);
                let bh = dpx(d.head_btn) / 2;
                let br = RECT { left: rx - dpx(d.tap), top: cy - bh, right: rx, bottom: cy + bh };
                let over = hov == Some(Hit::Btn(i, k));
                if over {
                    ctl(dc, br, mix(p.bg, p.accent, d.btn_hot));
                }
                text(dc, &b.label, br, if over { p.text } else { p.accent }, DT_CENTER);
                hits.push((br, Hit::Btn(i, k)));
                rx -= dpx(d.tap) + s3;
            }
            if !r.hint.is_empty() {
                SelectObject(dc, f_small);
                let w = text_size(dc, f_small, &r.hint).0;
                text(dc, &r.hint, RECT { left: rx - w, right: rx, ..cap }, if r.btns.is_empty() { p.dim } else { p.accent }, DT_RIGHT);
                rx -= w + s5;
            }
            SelectObject(dc, f_head);
            SetTextCharacterExtra(dc, sc(1));
            text(dc, &r.label.to_uppercase(), RECT { right: rx, ..cap }, p.dim, DT_LEFT);
            SetTextCharacterExtra(dc, 0);
            continue;
        }
        if let Kind::MenuList = r.kind {
            paint_menu_list(dc, rc, cl, crt, i, [f_body, f_small, f_glyph], &mut hits, hov);
            continue;
        }
        // a greyed row draws its controls half way to the card
        let p = if r.off { winrust_common::style::Pal { accent: mix(card, p.accent, 0.5), text: mix(card, p.text, 0.5), ..p } } else { p };
        let focused = keys && !IN_SIDE.get() && FOCUS.get() == Some(i);
        let inner = RECT { left: rc.left + s2, top: rc.top + half, right: rc.right - s2, bottom: rc.bottom - half };
        if focused {
            ring(inner);
        }
        let big = matches!(r.kind, Kind::Tiles(..) | Kind::Preview | Kind::Wheel(_) | Kind::Choice(..) | Kind::Slider { .. } | Kind::Note);
        if hov == Some(Hit::Row(i)) && !big && !r.off {
            winrust_common::look::sweep(dc, if focused { RECT { left: inner.left + sc(2), top: inner.top + sc(2), right: inner.right - sc(2), bottom: inner.bottom - sc(2) } } else { inner }, p.bg, swept);
        }
        let line_r = RECT { bottom: rc.top + dpx(d.row), ..rc }; // the label's line: the first of a tall row
        let (mut lx, mut rx) = (rc.left + pad, rc.right - pad);
        let cy = (line_r.top + line_r.bottom) / 2;
        // what does not fit beside the label goes under it, from here
        let base = line_r.bottom - s3;
        let mut below = base;
        let label_w = text_size(dc, f_body, &r.label).0;
        let tap = dpx(d.tap); // a glyph button's width
        let slot = tap + s3; // a reset button's room
        let btn_w = |b: &Btn| if glyph(&b.label) { tap } else { text_size(dc, f_small, &b.label).0 + dpx(d.btn_pad) };
        let btns_w = if r.btns.is_empty() { slot } else { r.btns.iter().map(|b| btn_w(b) + s3).sum() };
        let dot = dpx(d.dot) / 2;
        if let Some(c) = r.swatch {
            ctl(dc, RECT { left: lx, top: cy - dot, right: lx + 2 * dot, bottom: cy + dot }, line); // ring: the dot shows on any background
            ctl(dc, RECT { left: lx + 1, top: cy - dot + 1, right: lx + 2 * dot - 1, bottom: cy + dot - 1 }, c);
            lx += dpx(d.dot_room);
        }
        let pic = dpx(d.pic) / 2;
        if let (false, Some(Some(px))) = (matches!(r.kind, Kind::Choice(..)), r.pics.first()) {
            pictures::draw(dc, px, lx, cy - pic);
            lx += dpx(d.dot_room);
        }
        let mut label_c = p.text;
        match &r.kind {
            Kind::Radio(on) => {
                ctl(dc, RECT { left: rx - 2 * dot, top: cy - dot, right: rx, bottom: cy + dot }, if *on { p.accent } else { mix(card, p.text, d.ring_tint) });
                ctl(dc, RECT { left: rx - 2 * dot + sc(2), top: cy - dot + sc(2), right: rx - sc(2), bottom: cy + dot - sc(2) }, card);
                if *on {
                    ctl(dc, RECT { left: rx - dot - s2, top: cy - s2, right: rx - dot + s2, bottom: cy + s2 }, p.accent);
                    label_c = p.accent;
                }
                rx -= dpx(d.dot_room);
            }
            Kind::Toggle(on) => {
                let (w, th) = (dpx(d.toggle_w), dpx(d.toggle_h));
                let tr = RECT { left: rx - w, top: cy - th / 2, right: rx, bottom: cy - th / 2 + th };
                ctl(dc, tr, if *on { p.accent } else { mix(card, p.text, d.track_tint) });
                let k = th - s3;
                let kx = if *on { tr.right - k - half } else { tr.left + half };
                ctl(dc, RECT { left: kx, top: tr.top + half, right: kx + k, bottom: tr.top + half + k }, if *on { on_accent() } else { p.text });
                rx -= w + s5 + s1;
            }
            Kind::Choice(opts, cur) => {
                let label_w = text_size(dc, f_body, &r.label).0;
                SelectObject(dc, f_small);
                let room = if r.pics.is_empty() { 0 } else { dpx(d.chip_pic) };
                let ws: Vec<i32> = opts.iter().map(|o| (text_size(dc, f_small, o).0 + dpx(d.chip_pad)).max(dpx(d.chip_min)) + room).collect();
                let row_w = ws.iter().sum::<i32>() + s2 * (ws.len() as i32 - 1).max(0);
                let pill = dpx(d.chip_h);
                // chips that would cut the label go on lines of their own under it, from the label's left
                let wrap = r.below || rx - row_w - s2 - s5 - btns_w < lx + label_w;
                let mut lines = vec![(0, 0)];
                for (k, &w) in ws.iter().enumerate() {
                    let l = lines.last_mut().unwrap();
                    if wrap && k > l.0 && l.1 + w > rx - lx {
                        lines.push((k, w + s2));
                    } else {
                        l.1 += w + s2;
                    }
                }
                let (mut x, mut y) = if wrap { (lx, below + pill / 2) } else { (rx - row_w, cy) };
                for (k, o) in opts.iter().enumerate() {
                    if lines.iter().skip(1).any(|l| l.0 == k) && wrap {
                        (x, y) = (lx, y + pill + s3);
                    }
                    let pr = RECT { left: x, top: y - pill / 2, right: x + ws[k], bottom: y - pill / 2 + pill };
                    let on = *cur == Some(k);
                    let bg = if on { p.accent } else if hov == Some(Hit::Chip(i, k)) { mix(card, p.text, d.chip_hot) } else { mix(card, p.text, d.chip_tint) };
                    ctl(dc, pr, bg);
                    if let Some(Some(px)) = r.pics.get(k) {
                        pictures::draw(dc, px, pr.left + s4 + s1, y - pic);
                    }
                    text(dc, o, RECT { left: pr.left + room, ..pr }, if on { on_accent() } else { p.text }, DT_CENTER);
                    hits.push((pr, Hit::Chip(i, k)));
                    x += ws[k] + s2;
                }
                if wrap {
                    below = y + pill / 2 + s3;
                } else {
                    rx -= row_w + s2 + s5;
                }
            }
            // an action with its own button runs from there: no chevron promising a page
            Kind::Action | Kind::Fold(_) if r.field.is_none() && !(matches!(r.kind, Kind::Action) && !r.btns.is_empty()) => {
                SelectObject(dc, f_glyph);
                let g = if matches!(r.kind, Kind::Fold(true)) { "\u{E70D}" } else { "\u{E76C}" };
                text(dc, g, RECT { left: rx - dpx(d.chevron), right: rx, ..line_r }, if matches!(r.kind, Kind::Fold(true)) { p.accent } else { p.dim }, DT_RIGHT);
                rx -= dpx(d.fold_room);
            }
            Kind::Action | Kind::Fold(_) => {}
            Kind::Danger => label_c = danger,
            Kind::Slider { min, max, v, show, .. } => {
                let v = DRAG.get().filter(|d| d.0 == i).map_or(*v, |d| d.1);
                let th = dpx(d.track_half);
                let knob = (s5 + s1) / 2;
                let tr = RECT { left: rx - dpx(d.track), top: cy - th, right: rx, bottom: cy + th };
                let t = (v - min) as f32 / (max - min).max(1) as f32;
                let kx = tr.left + knob + ((tr.right - tr.left - 2 * knob) as f32 * t) as i32;
                fill(dc, RECT { left: tr.left + knob, top: cy - sc(1), right: tr.right - knob, bottom: cy + sc(1) }, mix(card, p.text, d.track_tint), 0);
                fill(dc, RECT { left: tr.left + knob, top: cy - sc(1), right: kx, bottom: cy + sc(1) }, p.accent, 0);
                let held = DRAG.get().is_some_and(|d| d.0 == i) || hov == Some(Hit::Slider(i));
                ctl(dc, RECT { left: kx - knob, top: cy - knob, right: kx + knob, bottom: cy + knob }, if held { p.accent } else { p.text });
                hits.push((tr, Hit::Slider(i)));
                rx = tr.left - s5;
                // a token row types its value in its field instead
                if r.field.is_none() {
                    SelectObject(dc, f_small);
                    let s = show(v);
                    let w = text_size(dc, f_small, &s).0.max(dpx(d.value_w));
                    text(dc, &s, RECT { left: rx - w, right: rx, ..line_r }, p.dim, DT_RIGHT);
                    rx -= w + s5;
                }
            }
            Kind::Tiles(tiles, cols, th) => {
                let gr = RECT { left: rc.left + pad, top: rc.top + s5, right: rc.right - pad, bottom: rc.bottom - s5 };
                // the tiles grow with the lines their texts take at this width: laid again once it changed
                if studio::grid_w(gr.right - gr.left) {
                    ROWS_STALE.store(true, Relaxed);
                    InvalidateRect(h, null(), 0);
                }
                studio::paint_tiles(dc, gr, tiles, *cols, *th, |k| hov == Some(Hit::Chip(i, k)), |r, k| hits.push((r, Hit::Chip(i, k))));
            }
            Kind::Preview => studio::paint_preview(dc, RECT { left: rc.left + s5, top: rc.top + s5, right: rc.right - s5, bottom: rc.bottom - s5 }, spot, f_small),
            Kind::Wheel(c) => {
                let wr = RECT { left: rc.left + pad, top: rc.top + s5, right: rc.right - pad, bottom: rc.bottom - s5 };
                studio::paint_wheel(dc, wr, *c, card, f_small);
                hits.push((wr, Hit::Wheel(i)));
            }
            Kind::Head | Kind::Sub | Kind::MenuList => {}
            Kind::Note => label_c = p.dim,
        }
        // a value that can be reset keeps the reset's room while it is not set: the fields stay in one column
        if r.btns.is_empty() && (r.field.is_some() || matches!(r.kind, Kind::Slider { .. } | Kind::Choice(..))) {
            rx -= slot;
        }
        let fh = tap / 2;
        // the buttons, then the field, then the swatches, from the right
        for (k, b) in r.btns.iter().enumerate().rev() {
            let gl = glyph(&b.label);
            let w = btn_w(b);
            SelectObject(dc, if gl { f_glyph } else { f_small });
            let br = RECT { left: rx - w, top: cy - fh, right: rx, bottom: cy + fh };
            let over = hov == Some(Hit::Btn(i, k));
            if b.on || over {
                ctl(dc, br, if b.on { p.accent } else { mix(card, p.accent, d.btn_hot) });
            }
            text(dc, &b.label, br, if b.on { on_accent() } else if over { p.text } else { p.dim }, DT_CENTER);
            hits.push((br, Hit::Btn(i, k)));
            rx -= w + s3;
        }
        if let Some((s, _)) = &r.field {
            let typing = editing.as_ref().filter(|e| e.0 == i).map(|e| e.1.as_str());
            let dragged = match (&r.kind, DRAG.get()) {
                (Kind::Slider { show, .. }, Some((d, v))) if d == i => Some(show(v)),
                _ => None,
            };
            let shown = typing.or(dragged.as_deref()).unwrap_or(s);
            SelectObject(dc, f_small);
            let w = (text_size(dc, f_small, shown).0 + dpx(d.field_pad)).clamp(dpx(d.field_min), dpx(d.field_max));
            let fr_ = RECT { left: rx - w, top: cy - fh, right: rx, bottom: cy + fh };
            fill(dc, fr_, if typing.is_some() { p.accent } else { line }, 0);
            fill(dc, RECT { left: fr_.left + 1, top: fr_.top + 1, right: fr_.right - 1, bottom: fr_.bottom - 1 }, mix(card, p.bg, d.field_tint), 0);
            let tr = RECT { left: fr_.left + s4, right: fr_.right - s4, ..fr_ };
            text(dc, shown, tr, p.text, DT_LEFT);
            if typing.is_some() {
                let x = tr.left + text_size(dc, f_small, shown).0 + 1;
                fill(dc, RECT { left: x, top: cy - s4, right: x + sc(1).max(1), bottom: cy + s4 }, p.accent, 0);
            }
            hits.push((fr_, Hit::Field(i)));
            rx -= w + s4 + s1;
        }
        if let Some((cs, cur, _)) = &r.colors {
            let sw = dpx(d.swatch);
            for (k, &c) in cs.iter().enumerate().rev() {
                let sr = RECT { left: rx - sw, top: cy - sw / 2, right: rx, bottom: cy + sw / 2 };
                if *cur == Some(k) {
                    let o = half;
                    ctl(dc, RECT { left: sr.left - o, top: sr.top - o, right: sr.right + o, bottom: sr.bottom + o }, p.text);
                    ctl(dc, RECT { left: sr.left - o + sc(2), top: sr.top - o + sc(2), right: sr.right + o - sc(2), bottom: sr.bottom + o - sc(2) }, card);
                }
                let lift = if hov == Some(Hit::Swatch(i, k)) { sc(2) } else { 0 };
                ctl(dc, RECT { top: sr.top - lift, bottom: sr.bottom - lift, ..sr }, c);
                hits.push((sr, Hit::Swatch(i, k)));
                rx -= sw + s3;
            }
            rx -= s3;
        }
        let hint = if r.confirm && ARMED.get() == Some(i) { fr(t!("Нажмите ещё раз, чтобы подтвердить", "Click again to confirm", ja: "もう一度クリックして確定", pt: "Clique de novo para confirmar", zh: "再次点击以确认", es: "Haz clic otra vez para confirmar", de: "Zum Bestätigen erneut klicken", tr: "Onaylamak için tekrar tıkla", tw: "再按一下以確認", ko: "한 번 더 눌러 확인"), "Cliquez encore pour confirmer") } else { r.hint.as_str() };
        let mut hint_w = 0;
        if !hint.is_empty() {
            SelectObject(dc, f_small);
            let (w, th) = text_size(dc, f_small, hint);
            let c = if r.confirm { danger } else { p.dim };
            if lx + label_w + s5 + w <= rx {
                text(dc, hint, RECT { left: rx - w, right: rx, ..line_r }, c, DT_RIGHT);
                hint_w = w + s5;
            } else {
                text(dc, hint, RECT { left: lx, top: below, right: rc.right - pad, bottom: below + th }, c, DT_LEFT);
                below += th + s4;
            }
        }
        // a found row too long for its line goes on below at its last " · ": the element first, the setting under it
        let room = rx - hint_w - lx;
        let split = r.label.rsplit_once(" · ").filter(|_| text_size(dc, f_body, &r.label).0 > room);
        if split.is_some() {
            below += text_size(dc, f_body, &r.label).1;
        }
        laid[i].1 = ((below - base) as f32 / SCALE.get()).ceil() as i32;
        if r.set {
            fill(dc, RECT { left: rc.left + s3, top: cy - half, right: rc.left + s3 + 2 * half, bottom: cy + half }, p.accent, 0);
        }
        SelectObject(dc, f_body);
        if let Some((head, rest)) = split {
            text(dc, &format!("{head} ·"), RECT { left: lx, right: rx - hint_w, ..line_r }, label_c, DT_LEFT);
            text(dc, rest, RECT { left: lx, top: below - text_size(dc, f_body, rest).1, right: rx - hint_w, bottom: below }, label_c, DT_LEFT);
        } else {
            text(dc, &r.label, RECT { left: lx, right: rx - hint_w, ..line_r }, label_c, DT_LEFT);
        }
        hits.push((rc, Hit::Row(i)));
    }
    RestoreDC(dc, saved);
    let now: Vec<i32> = laid.iter().map(|l| l.1).collect();
    if was.is_none_or(|w| w != now) {
        InvalidateRect(h, null(), 0);
    }
    LAID.set((cw, laid));
    // the autoscroll's mark where the middle click anchored: its chevrons light in the direction it moves
    if MID_ON.get() {
        let (ax, ay) = MIDS.get();
        let m = s5 + s3;
        let ar = RECT { left: ax - m, top: ay - m, right: ax + m, bottom: ay + m };
        ctl(dc, ar, line);
        ctl(dc, RECT { left: ar.left + 1, top: ar.top + 1, right: ar.right - 1, bottom: ar.bottom - 1 }, card);
        SelectObject(dc, f_glyph);
        text(dc, "\u{E70E}", RECT { bottom: ay, ..ar }, if MID_V.get() < 0 { p.accent } else { p.dim }, DT_CENTER);
        text(dc, "\u{E70D}", RECT { top: ay, ..ar }, if MID_V.get() > 0 { p.accent } else { p.dim }, DT_CENTER);
    }
    hits.retain(|(r, h)| matches!(h, Hit::Side(_) | Hit::Search | Hit::Reset) || r.bottom > top);
    HITS.set(hits);
    BitBlt(wdc, c.left, c.top, cw, ch, dc, 0, 0, SRCCOPY);
    SelectObject(dc, of);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    winrust_common::caption::paint(h, wdc);
}

/// The Bar menu editor's picture of the menu (the section's MenuList row): the menu drawn as a right click
/// shows it — the flyout's own panel, row heights, dividers, colours and words — with the edit chips on every
/// row, so the user edits what they are looking at. ✕ takes the row out, ↑↓ walk it past its neighbours, ─ puts
/// a divider over the row or takes it back (the chip is lit while one stands). A row the bar cannot show right
/// now (Oxid without the glass style, the junk row without the cleaner installed) stands dimmed and says so,
/// but keeps its place: it is the user's to arrange all the same.
unsafe fn paint_menu_list(dc: HDC, rc: RECT, cl: i32, crt: i32, ml_i: usize, [f_body, f_small, f_glyph]: [HFONT; 3], hits: &mut Vec<(RECT, Hit)>, hov: Option<Hit>) {
    let (p, d) = (pal(), dims());
    let (card, line, bad) = (card(), mix(p.bg, p.text, d.line_tint), apps().roles.danger);
    let entries = crate::barmenu::order();
    let preview = crate::barmenu::shown(&entries, |_| true);
    let op = i18n::style::bar_opacity();
    let [s1, s2, s3, s4, s5, s6, s7, _] = apps().spaces().map(dpx);
    let rh = sc(crate::fly::menu_row_h());
    let (cw, gap) = (s7, s1);
    // the menu's width, and room for the four edit chips
    let (x0, w) = (cl + s4, (sc(crate::fly::menu_width()) + 4 * cw + 3 * gap).min(crt - cl - s6));
    // the menu's own surface, on the edge of the bar's line
    let panel = RECT { left: x0, top: rc.top, right: x0 + w, bottom: rc.top + sc(menu_preview_h()) };
    ctl(dc, panel, line);
    ctl(dc, RECT { left: panel.left + 1, top: panel.top + 1, right: panel.right - 1, bottom: panel.bottom - 1 }, p.bg);
    let mut y = panel.top + s3;
    for (e, (item, sep)) in preview.iter().enumerate() {
        if *sep {
            y += sc(9); // the room the divider takes above the row it breaks (the menu draws it 5 up)
            fill(dc, RECT { left: panel.left + s3, top: y - sc(5), right: panel.right - s3, bottom: y - sc(5) + 1 }, line, 0);
        }
        let row = RECT { left: panel.left + s3, top: y, right: panel.right - s3, bottom: y + rh };
        y += rh;
        let danger = matches!(item, crate::barmenu::Item::CloseBar);
        let shown_now = crate::fly::menus::available(*item);
        let hot_row = hov == Some(Hit::MenuRow(e)) || matches!(hov, Some(Hit::Chip(ci, k)) if ci == ml_i && k / 4 == e);
        if hot_row {
            fill(dc, row, if danger { mix(p.bg, bad, d.btn_hot) } else { mix(p.bg, p.text, d.hot_tint) }, 0);
        }
        hits.push((row, Hit::MenuRow(e)));
        let cy = (row.top + row.bottom) / 2;
        let mut cx = row.right - s4 - cw * 4 - gap * 3;
        let chip_x0 = cx; // where the edit chips start: the words keep left of this
        for (a, glyph) in [(0usize, "\u{E711}"), (1, "\u{E70E}"), (2, "\u{E70D}"), (3, "\u{E921}")] {
            let chip = RECT { left: cx, top: cy - cw / 2, right: cx + cw, bottom: cy + cw / 2 };
            let hot_chip = hov == Some(Hit::Chip(ml_i, e * 4 + a));
            let on = a == 3 && crate::barmenu::has_divider_above(&entries, *item);
            if hot_chip {
                ctl(dc, chip, if danger { mix(card, bad, d.btn_hot) } else { mix(card, p.accent, d.btn_hot) });
            } else if on {
                ctl(dc, chip, mix(card, p.accent, d.btn_hot));
            }
            SelectObject(dc, f_glyph);
            text(dc, glyph, chip, if hot_chip { p.text } else if on { p.accent } else { p.dim }, DT_CENTER);
            hits.push((chip, Hit::Chip(ml_i, e * 4 + a)));
            cx += cw + gap;
        }
        // the check of Lock the taskbar, where the menu draws its own
        if matches!(item, crate::barmenu::Item::Lock) && crate::arrange::locked() {
            let dot = s2;
            fill(dc, RECT { left: chip_x0 - s4 - 2 * dot, top: cy - dot, right: chip_x0 - s4, bottom: cy + dot }, p.accent, 0);
        }
        // the row's words: why the row is dimmed, at the right end, left of the chips. The menu's shortcut hints
        // (Win+D and friends) stay on the menu itself — beside these arrows they only stood in their way.
        let hint = if shown_now { String::new() } else { t!("на этой панели его нет", "not on this bar", ja: "このバーには表示されない", pt: "não nesta barra", zh: "此任务栏不显示", es: "no en esta barra", de: "nicht auf dieser Leiste", fr: "pas sur cette barre", tr: "bu çubukta yok", tw: "此工作列不顯示", ko: "이 작업 표시줄에는 없음").to_string() };
        let mut right = chip_x0 - s4;
        if !hint.is_empty() {
            SelectObject(dc, f_small);
            right -= text_size(dc, f_small, &hint).0 + s4;
            text(dc, &hint, RECT { left: row.left + s5, right: chip_x0 - s4, ..row }, p.dim, DT_RIGHT);
        }
        SelectObject(dc, f_body);
        text(dc, &crate::fly::menus::bar_menu_label(*item, op), RECT { left: row.left + s5, right, ..row }, if danger { bad } else if !shown_now { p.dim } else { p.text }, DT_LEFT);
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if !matches!(msg, WM_PAINT | WM_ERASEBKGND | WM_MOUSEMOVE | WM_MOUSELEAVE | WM_SETCURSOR | WM_NCHITTEST) && !(msg == WM_TIMER && (wp == T_SWEEP || wp == MID_TIMER)) {
        ROWS_STALE.store(true, Relaxed);
    }
    if let Some(r) = winrust_common::caption::message(h, msg, wp, lp) {
        return r;
    }
    let lp = winrust_common::caption::content_lp(h, msg, lp);
    let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16 & 0xFFFF) as i16 as i32);
    match msg {
        WM_PAINT => paint(h),
        WM_PRINTCLIENT => draw(h, wp as HDC),
        WM_ERASEBKGND => return 1,
        WM_TIMER if wp == T_SWEEP => {
            if HOVER_AT.get().is_none_or(|t| t.elapsed().as_secs_f32() * 1000.0 >= winrust_common::look::SWEEP_MS) {
                KillTimer(h, T_SWEEP);
            }
            InvalidateRect(h, null(), 0);
        }
        WM_SIZE => {
            InvalidateRect(h, null(), 0);
        }
        WM_DPICHANGED => {
            if lp != 0 {
                let r = &*(lp as *const RECT);
                SetWindowPos(h, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            InvalidateRect(h, null(), 0);
        }
        WM_GETMINMAXINFO => {
            let mm = &mut *(lp as *mut MINMAXINFO);
            mm.ptMinTrackSize = POINT { x: dpx(dims().min_w), y: dpx(dims().min_h) };
            bench::grow(mm);
        }
        WM_MOUSEMOVE => {
            if let Some((i, _)) = DRAG.get() {
                let range = PAINTED.with_borrow(|p| match p.as_ref()?.get(i)?.kind {
                    Kind::Slider { min, max, step, .. } => Some((min, max, step)),
                    _ => None,
                });
                if let (Some(r), Some((min, max, step))) = (hit_rect(Hit::Slider(i)), range) {
                    DRAG.set(Some((i, slider_at(x, r, min, max, step))));
                    InvalidateRect(h, null(), 0);
                }
                return 0;
            }
            if let Some(i) = studio::wheel_held() {
                if let Some(r) = hit_rect(Hit::Wheel(i)) {
                    studio::wheel_move(x, y, r);
                    ROWS_STALE.store(true, Relaxed);
                    InvalidateRect(h, null(), 0);
                }
                return 0;
            }
            let mut te = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut te);
            let now = hit(x, y);
            if HOVER.replace(now) != now {
                let sweep = winrust_common::theme::Slot::HoverSweep;
                let anim = winrust_common::theme::motion(sweep.element(), sweep).is_some();
                HOVER_AT.set(anim.then(std::time::Instant::now));
                InvalidateRect(h, null(), 0);
            }
        }
        WM_MOUSELEAVE => {
            if HOVER.replace(None).is_some() {
                InvalidateRect(h, null(), 0);
            }
        }
        WM_LBUTTONDOWN => {
            KEYS.set(false);
            autoscroll(h, false, x, y);
            let at = hit(x, y);
            if EDIT.with_borrow(|e| e.as_ref().is_some_and(|e| at != Some(Hit::Field(e.0)))) {
                edit_end(h, true); // a click elsewhere keeps what was typed
            }
            if let Some(i) = at.and_then(row_of) {
                (IN_SIDE.set(false), FOCUS.set(Some(i)));
            }
            let row = |i: usize| rows(SEC.get()).into_iter().nth(i);
            match at {
                Some(Hit::Search) => {
                    if EDIT.with_borrow(Option::is_none) {
                        goto(h, ESSENTIALS);
                        EDIT.set(Some((SEARCHING, SEARCH.with_borrow(|q| q.clone()))));
                    }
                    InvalidateRect(h, null(), 0);
                }
                Some(Hit::Reset) => {
                    // the first click asks, the second resets this section's settings
                    if RESET_ARMED.replace(false) {
                        reset_section(h, SEC.get());
                    } else {
                        RESET_ARMED.set(true);
                        InvalidateRect(h, null(), 0);
                    }
                }
                Some(Hit::Side(s)) => {
                    RESET_ARMED.set(false);
                    IN_SIDE.set(true);
                    goto(h, s);
                }
                Some(Hit::Row(i)) => activate(h, i, None),
                Some(Hit::Chip(i, k)) => activate(h, i, Some(k)),
                Some(Hit::Swatch(i, k)) => {
                    if let Some((cs, _, f)) = row(i).and_then(|r| r.colors) {
                        run(h, || f(cs[k]));
                    }
                }
                Some(Hit::MenuRow(_)) => {} // a row of the menu's picture: only its chips edit it
                Some(Hit::Btn(i, k)) => {
                    if let Some(f) = row(i).and_then(|r| r.btns.into_iter().nth(k)).map(|b| b.act) {
                        run(h, || f());
                    }
                }
                Some(Hit::Field(i)) => {
                    if EDIT.with_borrow(Option::is_none) {
                        EDIT.set(row(i).filter(Row::live).and_then(|r| r.field).map(|f| (i, f.0)));
                    }
                    InvalidateRect(h, null(), 0);
                }
                Some(Hit::Slider(i)) => {
                    if let (Some(r), Some(Kind::Slider { min, max, step, .. })) = (hit_rect(Hit::Slider(i)), row(i).filter(Row::live).map(|r| r.kind)) {
                        SetCapture(h);
                        DRAG.set(Some((i, slider_at(x, r, min, max, step))));
                        InvalidateRect(h, null(), 0);
                    }
                }
                Some(Hit::Wheel(i)) => {
                    if hit_rect(Hit::Wheel(i)).is_some_and(|r| studio::wheel_press(i, x, y, r)) {
                        SetCapture(h);
                        InvalidateRect(h, null(), 0);
                    }
                }
                None => {}
            }
        }
        WM_MBUTTONDOWN => {
            KEYS.set(false);
            autoscroll(h, true, x, y);
        }
        WM_MBUTTONUP | WM_RBUTTONDOWN => {
            autoscroll(h, false, x, y);
        }
        WM_TIMER => {
            if wp == MID_TIMER as WPARAM && MID_ON.get() {
                // the pointer's distance from the anchor is the speed: near it nothing moves, at the dead
                // zone's edge it crawls, further out it runs (about a screen of rows in a second and a half)
                let mut pt: POINT = zeroed();
                GetCursorPos(&mut pt);
                _ = ScreenToClient(h, &mut pt);
                let top = winrust_common::caption::content(h).top;
                let dy = ((pt.y - top - MIDS.get().1) as f32 / SCALE.get()) as i32;
                let dead = 8;
                MID_V.set(if dy.abs() <= dead { 0 } else { (dy - dead * dy.signum()) / 5 });
                if MID_V.get() != 0 {
                    let total = tops(&painted_rows()).last().copied().unwrap_or(0);
                    let max = max_scroll(total, content_h(h));
                    SCROLL.set((SCROLL.get() + MID_V.get()).clamp(0, max));
                    HOVER.set(None);
                    InvalidateRect(h, null(), 0);
                }
            }
        }
        WM_LBUTTONUP => {
            if let Some((i, v)) = DRAG.take() {
                ReleaseCapture();
                activate(h, i, Some(v as usize));
            } else if let Some((i, c)) = studio::wheel_release() {
                ReleaseCapture();
                activate(h, i, Some(c as usize));
            }
        }
        WM_CAPTURECHANGED => {
            // taken away mid-drag or mid-autoscroll (another window, Alt+Tab): nothing is written
            if MID_ON.replace(false) {
                KillTimer(h, MID_TIMER);
                InvalidateRect(h, null(), 0);
            }
            if DRAG.take().is_some() || studio::wheel_release().is_some() {
                InvalidateRect(h, null(), 0);
            }
        }
        WM_CHAR => typed(h, wp as u16),
        WM_MOUSEWHEEL => {
            let d = (wp >> 16) as i16 as i32;
            SCROLL.set((SCROLL.get() - d * lpx(dims().row) / WHEEL_DELTA as i32 * 2).max(0)); // paint clamps the bottom end
            HOVER.set(None);
            InvalidateRect(h, null(), 0);
        }
        winrust_common::touch::WM_GESTURENOTIFY => {
            winrust_common::touch::allow_vertical_pan(h);
            return DefWindowProcW(h, msg, wp, lp);
        }
        winrust_common::touch::WM_GESTURE => {
            if let Some(dy) = winrust_common::touch::vertical_pan_logical(h, lp, crate::sc(96).max(96) as u32) {
                if dy != 0 {
                    SCROLL.set(SCROLL.get().saturating_add(dy).max(0)); // paint clamps the bottom end
                    HOVER.set(None);
                    InvalidateRect(h, null(), 0);
                }
                return 0;
            }
            return DefWindowProcW(h, msg, wp, lp);
        }
        WM_KEYDOWN => {
            autoscroll(h, false, 0, 0); // any key lets go of the autoscroll, Esc included
            key(h, wp as u16);
        }
        WM_ACTIVATE => {
            if wp & 0xFFFF != 0 {
                refresh(); // the shell or another window may have changed the files meanwhile
                InvalidateRect(h, null(), 0);
            }
            return DefWindowProcW(h, msg, wp, lp);
        }
        WM_DESTROY => {
            autoscroll(h, false, 0, 0);
            WIN.set(null_mut());
            HITS.set(Vec::new());
            (DRAG.take(), EDIT.take(), studio::reset());
            drop_fonts();
            if BAR.load(Relaxed) == 0 {
                PostQuitMessage(0);
            }
        }
        m if m == i18n::style::msg() => {
            refresh(); // caption::message has read the style again
            SetWindowTextW(h, wide(title()).as_ptr());
            winrust_common::icons::apply(h, 1);
            InvalidateRect(h, null(), 0);
        }
        WM_SETTINGCHANGE if wp == SPI_SETCLIENTAREAANIMATION as usize => {
            winrust_common::theme::windows_animations_changed();
            InvalidateRect(h, null(), 0);
        }
        m if m == i18n::shortcuts::msg() => {
            i18n::shortcuts::reload();
            InvalidateRect(h, null(), 0);
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_names_are_clean_and_unique() {
        let list = vec![i18n::style::Theme { name: "Night".into(), ..i18n::style::Theme::current("") }];
        assert_eq!(studio::clean_name("  a\tb\n "), "a b");
        assert_eq!(studio::clean_name(""), "");
        assert_eq!(studio::unique_name(&list, "Day"), "Day");
        assert_eq!(studio::unique_name(&list, "night"), "night (2)");
    }

    #[test]
    fn keys_skip_captions_and_stop_at_the_ends() {
        let live = [false, true, true, false, true];
        assert_eq!(step(&live, None, true), Some(1)); // the caption on top is skipped
        assert_eq!(step(&live, Some(2), true), Some(4));
        assert_eq!(step(&live, Some(4), true), Some(4)); // the last row stays
        assert_eq!(step(&live, Some(1), false), Some(1)); // so does the first
        assert_eq!(step(&live, None, false), Some(4));
        assert_eq!(step(&[false], None, true), None);
    }

    #[test]
    fn scrolling_keeps_the_focused_row_in_view() {
        let d = dims();
        let (row, top, preview) = (lpx(d.row), lpx(d.top), lpx(d.preview));
        assert_eq!(max_scroll(3 * row, 600), 0);
        assert_eq!(max_scroll(20 * row, 600), top + row * 20 + lpx(d.end) - 600);
        assert_eq!(keep_visible(0, 2 * row, 3 * row, 600), 0); // already in view
        let s = keep_visible(0, 19 * row, 20 * row, 600);
        assert!(top + row * 20 - s <= 600 && s > 0); // scrolled down just enough
        assert_eq!(keep_visible(s, 0, row, 600), 0); // and back up for the first row
        let rs = [head("a"), Row::new("b", Kind::Preview, |_| {}), Row::new("c", Kind::Action, |_| {})];
        assert_eq!(tops(&rs), vec![0, row, row + preview, 2 * row + preview]);
    }

    #[test]
    fn a_slider_snaps_to_its_steps() {
        let r = RECT { left: 100, top: 0, right: 300, bottom: 10 };
        assert_eq!(slider_at(100, r, 0, 400, 25), 0);
        assert_eq!(slider_at(300, r, 0, 400, 25), 400);
        assert_eq!(slider_at(206, r, 0, 400, 25), 200, "212 rounds to the nearest step");
        assert_eq!((slider_at(-50, r, 100, 3000, 100), slider_at(900, r, 100, 3000, 100)), (100, 3000));
    }

    #[test]
    fn a_click_on_a_chip_picks_the_chip_not_its_row() {
        let rc = |l, t, r, b| RECT { left: l, top: t, right: r, bottom: b };
        // the order paint() records them in: the side list, then each chip of a row, then the whole row on top
        let v = [(rc(0, 0, 100, 400), Hit::Side(0)), (rc(300, 10, 350, 30), Hit::Chip(2, 0)), (rc(360, 10, 410, 30), Hit::Chip(2, 1)), (rc(120, 0, 420, 40), Hit::Row(2)), (rc(120, 40, 420, 80), Hit::Row(3))];
        HITS.set(v.to_vec());
        let at = |x, y| unsafe { hit(x, y) };
        assert!(at(380, 20) == Some(Hit::Chip(2, 1)));
        assert!(at(310, 20) == Some(Hit::Chip(2, 0)));
        assert!(at(200, 20) == Some(Hit::Row(2)), "beside the chips: the row");
        assert!(at(355, 20) == Some(Hit::Row(2)), "the gap between two chips: the row");
        assert!(at(200, 60) == Some(Hit::Row(3)));
        assert!(at(50, 60) == Some(Hit::Side(0)));
        assert!(at(500, 500).is_none());
    }

    #[test]
    fn every_section_has_a_title_and_rows() {
        assert_eq!(title(), "Настройки ArasakaOS");
        for s in 0..sections().len() {
            assert!(unsafe { rows(s) }.iter().any(Row::live), "section {s} has nothing to change");
        }
    }

    #[test]
    fn every_token_has_a_control() {
        use winrust_common::theme::{Level, TOKS};
        studio::unfold_all();
        let keys = |s: usize| -> Vec<String> { unsafe { rows(s) }.into_iter().map(|r| r.key).collect() };
        let all = [keys(ESSENTIALS), keys(BARS), keys(DESK), keys(4), keys(7)].concat();
        for t in TOKS {
            assert!(all.iter().any(|k| k == t.key), "{} has no row", t.key);
        }
        let essentials = unsafe { rows(ESSENTIALS) };
        for t in TOKS.iter().filter(|t| t.level == Level::Essential) {
            assert!(essentials.iter().any(|r| r.key == t.key), "{} is essential but not on Essentials", t.key);
        }
        assert!(essentials.iter().filter(|r| r.live()).count() <= 40, "Essentials holds too many controls");
    }

    #[test]
    fn the_search_finds_a_setting_by_caption_key_and_either_language() {
        for q in ["glass", "verre", "VERRE"] {
            SEARCH.set(q.into());
            let found: Vec<String> = unsafe { rows(ESSENTIALS) }.into_iter().map(|r| r.label).collect();
            for want in ["Glass", "Glass strength", "Opacity of glass plates"] {
                assert!(found.iter().any(|l| l.ends_with(want)), "{q}: {want} in {found:?}");
            }
        }
        SEARCH.take();
    }

    #[test]
    fn a_found_row_names_its_element() {
        SEARCH.set("glass".into());
        let found: Vec<String> = unsafe { rows(ESSENTIALS) }.into_iter().map(|r| r.label).filter(|l| l.ends_with("Opacity of glass plates")).collect();
        SEARCH.take();
        let distinct: std::collections::BTreeSet<&String> = found.iter().collect();
        assert!(found.len() > 1 && distinct.len() == found.len(), "each element's glass apart: {found:?}");
        assert!(found.iter().any(|l| l.starts_with("Dock · ")), "{found:?}");
        let words = ["glass".to_string()];
        assert_eq!(found_label("Dock", "Opacities", "Glass opacity", &words), "Dock · Glass opacity");
        assert_eq!(found_label("Dock", "Glass", "Strength", &words), "Dock · Glass · Strength");
        assert_eq!(found_label("", "", "Glass blur", &words), "Glass blur");
    }

    #[test]
    fn a_typed_value_reaches_its_token() {
        use winrust_common::theme::{Tok, spec};
        assert_eq!(studio::typed_value(spec(Tok::DockTile), "48 px"), Some(48.0));
        assert_eq!(studio::typed_value(spec(Tok::DockTile), "500"), Some(96.0), "brought into the range");
        assert_eq!(studio::typed_value(spec(Tok::Glass), "40 %"), Some(0.4));
        assert_eq!(studio::typed_value(spec(Tok::DockMagnify), "× 1,3"), Some(1.3));
        assert_eq!(studio::typed_value(spec(Tok::DockTile), "big"), None);
        assert_eq!(studio::num(0.070_000_01), "0.07");
    }

    #[test]
    fn navigation_icons_have_a_separate_size_picker() {
        let auto = std::iter::once((0, "Авто".to_string()));
        let row = unsafe { nav_icons_row(&auto.chain(crate::APP_ICON_SIZES.iter().map(|&v| (v, format!("{v} px")))).collect::<Vec<_>>()) };
        assert_eq!(row.label, "Значки кнопок панели");
        let Kind::Choice(values, _) = &row.kind else { panic!("expected size choices") };
        assert_eq!(values, &["Как у значков", "16 px", "20 px", "24 px", "28 px", "32 px"]);
    }

    #[test]
    fn oxid_uses_its_official_name_in_the_theme_picker() {
        assert_eq!(style_name(i18n::style::Style::Mac), "Oxid");
    }

    #[test]
    fn snip_toggle_label_follows_snip_shortcut() {
        use i18n::shortcuts::{Action, MOD_CONTROL, MOD_SHIFT, NONE, Shortcut};
        let shot = Action::BarScreenshot.default();
        let snip = Action::BarSnip.default();
        assert!(snip_toggle_label(snip, shot).contains("Win+Shift+S / PrtSc"));
        assert!(snip_toggle_label(Shortcut::new(MOD_CONTROL | MOD_SHIFT, b'4' as u32), shot).contains("Ctrl+Shift+4 / PrtSc"));
        assert!(snip_toggle_label(snip, Shortcut::new(MOD_CONTROL | MOD_SHIFT, b'P' as u32)).contains("Win+Shift+S / Ctrl+Shift+P"));
        let snip_off = snip_toggle_label(NONE, shot);
        assert!(!snip_off.contains("Win+Shift+S") && !snip_off.contains("none") && snip_off.contains("PrtSc"), "{snip_off}");
        let shot_off = snip_toggle_label(snip, NONE);
        assert!(shot_off.contains("Win+Shift+S") && !shot_off.contains("PrtSc") && !shot_off.contains("none"), "{shot_off}");
        let both_off = snip_toggle_label(NONE, NONE);
        assert!(!both_off.contains("Win+Shift+S") && !both_off.contains("PrtSc") && !both_off.contains("none"), "{both_off}");
    }

    #[test]
    fn screenshot_shortcut_rejects_conflicts() {
        use i18n::shortcuts::{Action, MOD_CONTROL, MOD_SHIFT, Shortcut};
        let t = i18n::shortcuts::defaults();
        assert_eq!(check_screenshot_shortcut(Action::BarSnip.default(), &t, false), Err(Action::BarSnip));
        assert_eq!(check_screenshot_shortcut(Action::BarTile.default(), &t, false), Err(Action::BarTile));
        assert_eq!(check_screenshot_shortcut(Action::BarScreenshot.default(), &t, false), Ok(()));
        assert_eq!(check_screenshot_shortcut(Shortcut::new(MOD_CONTROL | MOD_SHIFT, b'P' as u32), &t, false), Ok(()));
        assert!(shot_conflict_msg(Action::BarSnip).contains(Action::BarSnip.label()));
    }
}
