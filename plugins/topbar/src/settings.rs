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

const CLASS: &str = "WinRustBarSettings"; // fg_covers() never takes it for a fullscreen app
const T_SWEEP: usize = 1;
const LAYOUT: usize = 12; // the section of the screen layout
const ESSENTIALS: usize = 13;
const BARS: usize = 14; // the dock's and the status bar's advanced settings
const DESK: usize = BARS + 1; // the desktop widgets' advanced settings
const ISLAND: usize = DESK + 1;
const SHOTS: usize = ISLAND + 1;
const SEARCHING: usize = usize::MAX; // the row `EDIT` holds while the search field at the top of the list is typed in

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Search,
    Side(usize),
    Row(usize),
    Chip(usize, usize),
    Swatch(usize, usize),
    Btn(usize, usize),
    Field(usize),
    Slider(usize),
    Wheel(usize),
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
fn toggle(label: &str, on: bool, f: impl Fn() + 'static) -> Row {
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
    if arasaka() { vec![ESSENTIALS, 0, LAYOUT, BARS, DESK, 7, 1, 8, 9, manage::GROUPS, manage::ACTIONS, 3, 4, 5, 6] } else { vec![0, 1, 2, 3, 4, ISLAND, SHOTS, 5, 6, 7, 8, 9] }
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

fn title() -> &'static str {
    fr(t!("Настройки ArasakaOS", "ArasakaOS settings"), "Paramètres d'ArasakaOS")
}

/// (glyph, name, what it holds) of each section, in order.
fn sections() -> [(&'static str, &'static str, &'static str); 18] {
    [
        ("\u{E790}", fr(t!("Стиль и цвета", "Style and colors"), "Style et couleurs"), fr(t!("Семейство, палитра, акценты и настройка каждого элемента", "A family, a palette, your accents, and a setting per element"), "Une famille, une palette, vos accents, et un réglage par élément")),
        ("\u{E8F1}", fr(t!("Мои стили", "My styles"), "Mes styles"), fr(t!("Свои наборы на любое настроение", "Your own looks for any mood", ja: "気分に合わせたオリジナルの外観", pt: "Suas próprias aparências para qualquer humor", zh: "随心保存自己的外观"), "Vos propres styles, selon l'humeur")),
        ("\u{E740}", fr(t!("Положение и размер", "Position and size", ja: "位置とサイズ", pt: "Posição e tamanho", zh: "位置与大小"), "Position et taille"), fr(t!("У какого края экрана и насколько крупно", "Which edge of the screen, and how big", ja: "画面のどの端に置くか、どのくらいの大きさか", pt: "Em qual borda da tela e de que tamanho", zh: "位于屏幕哪一边，以及大小"), "Masquage et taille de la barre")),
        ("\u{E8A9}", fr(t!("Кнопки на панели", "Buttons on the bar", ja: "バーのボタン", pt: "Botões na barra", zh: "任务栏按钮"), "Boutons de la barre"), fr(t!("Где они стоят и какие видны", "Where they sit and which are shown", ja: "ボタンの位置と表示するもの", pt: "Onde ficam e quais aparecem", zh: "按钮的位置以及显示哪些"), "Leur place et lesquels sont affichés")),
        ("\u{E7F4}", fr(t!("Окна и уведомления", "Windows and notifications", ja: "ウィンドウと通知", pt: "Janelas e notificações", zh: "窗口与通知"), "Fenêtres et notifications"), fr(t!("Как ведут себя окна, мониторы и уведомления", "How windows, monitors and notifications behave", ja: "ウィンドウ、モニター、通知の動作", pt: "Como janelas, monitores e notificações se comportam", zh: "窗口、显示器和通知的行为"), "Le comportement des fenêtres, des écrans et des notifications")),
        ("\u{E774}", fr(t!("Язык", "Language", ja: "言語", pt: "Idioma", zh: "语言"), "Langue"), fr(t!("Язык всех программ WinRust", "The language of every WinRust program", ja: "すべての WinRust プログラムの言語", pt: "O idioma de todos os programas da WinRust", zh: "所有 WinRust 程序的语言"), "La langue de tous les programmes WinRust")),
        ("\u{E777}", fr(t!("Сброс", "Reset", ja: "リセット", pt: "Restaurar", zh: "重置"), "Réinitialiser"), fr(t!("Стиль, расположение, анимации, панель. Сохранённые стили останутся", "Style, layout, animations, bar. Saved styles stay", ja: "スタイル、レイアウト、アニメーション、バー。保存したスタイルは残ります", pt: "Estilo, disposição, animações, barra. Os estilos salvos permanecem", zh: "样式、布局、动画、任务栏。已保存的样式保留"), "Style, disposition, animations, barre. Les styles enregistrés restent")),
        ("\u{E768}", fr(t!("Анимации и ожидание", "Animations and idle"), "Animations et veille"), fr(t!("Движения ArasakaOS и умное ожидание", "ArasakaOS motions and smart idle"), "Les mouvements d'ArasakaOS et la veille intelligente")),
        ("\u{ECA5}", fr(t!("Виджеты", "Widgets"), "Widgets"), fr(t!("Что показывает рабочий стол ArasakaOS", "What the ArasakaOS desktop shows"), "Ce que le bureau d'ArasakaOS affiche")),
        ("\u{E8B9}", fr(t!("Значки", "Icons"), "Icônes"), fr(t!("Свободные наборы значков для дока и меню", "Free icon sets for the dock and menus"), "Des jeux d'icônes libres pour le dock et les menus")),
        ("\u{E71D}", fr(t!("Группы приложений", "App groups"), "Groupes d'applications"), fr(t!("Группы рельса, их приложения и значки", "The rail's groups, their apps and icons"), "Les groupes du rail, leurs applications et leurs icônes")),
        ("\u{E945}", fr(t!("Быстрые действия", "Quick actions"), "Actions rapides"), fr(t!("Кнопки внизу рабочего стола", "The buttons at the bottom of the desktop"), "Les boutons en bas du bureau")),
        ("\u{E80A}", fr(t!("Расположение", "Layout"), "Disposition"), fr(t!("Где стоят панели и виджеты", "Where the bars and widgets go"), "Où vont les barres et les widgets")),
        ("\u{E734}", fr("Essentials", "L'essentiel"), fr("The settings that matter most, and a search through all of them", "Les réglages qui comptent le plus, et une recherche dans tous")),
        ("\u{E8A1}", fr("Dock and status bar", "Dock et barre d'état"), fr("Every size, distance and style of the two bars, their hiding, and the fine-tuning", "Chaque taille, distance et style des deux barres, leur masquage, et les réglages fins")),
        ("\u{E80F}", fr("Desktop", "Bureau"), fr("The widgets' sizes, the Japanese script, and each widget's fine-tuning", "La taille des widgets, l'écriture japonaise, et les réglages fins de chaque widget")),
        ("\u{E7F8}", t!("Динамический остров", "Dynamic Island", ja: "ダイナミック アイランド", pt: "Ilha dinâmica", zh: "灵动岛"), t!("Капсула вверху экрана: часы, музыка, батарея", "A pill at the top of the screen: clock, music, battery", ja: "画面上部のピル: 時計、音楽、バッテリー", pt: "Uma cápsula no topo da tela: relógio, música, bateria", zh: "屏幕顶部的胶囊：时钟、音乐、电池")),
        ("\u{E722}", t!("Снимки экрана", "Screenshots"), t!("Клавиша, куда сохранять, формат и загрузка", "Hotkey, where to save, format and upload")),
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
        Win11Light | Win11Dark | Mac => s.title(),
    }
}

pub(crate) fn side_name(s: i18n::style::Side) -> &'static str {
    use i18n::style::Side::*;
    match s {
        Bottom => t!("Снизу", "Bottom", ja: "下", pt: "Embaixo", zh: "底部"),
        Top => t!("Сверху", "Top", ja: "上", pt: "Em cima", zh: "顶部"),
        Left => t!("Слева", "Left", ja: "左", pt: "Esquerda", zh: "左侧"),
        Right => t!("Справа", "Right", ja: "右", pt: "Direita", zh: "右侧"),
    }
}

pub(crate) fn size_name(n: u8) -> &'static str {
    match n {
        0 => fr(t!("Маленькая", "Small", ja: "小", pt: "Pequena", zh: "小"), "Petite"),
        3 => fr(t!("Очень маленькая", "Very small", ja: "極小", pt: "Muito pequena", zh: "很小"), "Très petite"),
        2 => fr(t!("Большая", "Large", ja: "大", pt: "Grande", zh: "大"), "Grande"),
        _ => fr(t!("Обычная", "Normal", ja: "通常", pt: "Normal", zh: "正常"), "Normale"),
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
fn bar_widgets() -> [Row; 5] {
    let tb = |o: Opt| move || {
        flip(o);
        crate::widgets::poll();
        unsafe { relook(true) };
    };
    let cpu = [
        (0, t!("Выкл.", "Off", fr: "Désactivé", ja: "オフ", pt: "Desligado", zh: "关").to_string()),
        (1, "%".to_string()),
        (2, t!("График", "Graph", ja: "グラフ", pt: "Gráfico", zh: "波形").to_string()),
    ];
    [
        head(t!("Виджеты", "Widgets", ja: "ウィジェット", pt: "Widgets", zh: "小组件")),
        choice(t!("Загрузка процессора", "Processor load", ja: "CPU 使用率", pt: "Uso do processador", zh: "处理器占用"), &cpu, crate::opt(Opt::CpuWidget), |v| {
            crate::set_opt(Opt::CpuWidget, v);
            crate::widgets::poll();
            unsafe { relook(true) };
        }),
        toggle(t!("Занятая память", "Memory in use", ja: "メモリ使用率", pt: "Memória em uso", zh: "内存占用"), crate::opt(Opt::MemWidget) != 0, tb(Opt::MemWidget)),
        toggle(t!("Загрузка видеокарты", "Graphics card load", ja: "GPU 使用率", pt: "Uso da placa de vídeo", zh: "显卡占用"), crate::opt(Opt::GpuWidget) != 0, tb(Opt::GpuWidget)),
        toggle(t!("Скорость сети", "Network speed", ja: "ネットワーク速度", pt: "Velocidade da rede", zh: "网速"), crate::opt(Opt::NetWidget) != 0, tb(Opt::NetWidget)),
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
    let delays: Vec<_> = [500u32, 1000, 1500, 2000, 5000].into_iter().map(|ms| (ms, studio::shown(tf!("{} с", "{} s", ja: "{} 秒", pt: "{} s", zh: "{} 秒", ms as f32 / 1000.0)))).collect();
    let mut modes = vec![
        (AutoHide::Off, fr(t!("Нет", "Off", ja: "オフ", pt: "Não", zh: "关闭"), "Non").to_string()),
        (AutoHide::Always, fr(t!("Всегда", "Always", ja: "常に", pt: "Sempre", zh: "始终"), "Toujours").to_string()),
    ];
    // hiding under windows is topbar's own: arasaka-shell's dock hides or stays
    if !arasaka() {
        modes.insert(1, (AutoHide::Smart, fr(t!("Под окном", "Under windows", ja: "重なる時", pt: "Sob janelas", zh: "被遮挡时"), "Sous fenêtre").to_string()));
    }
    [
        restarts(choice(fr(t!("Прятать панель, пока она не нужна", "Hide the bar until needed", ja: "必要なときだけバーを表示", pt: "Esconder a barra até ser necessária", zh: "不用时隐藏任务栏"), "Masquer la barre jusqu'au besoin"), &modes, st::autohide_mode(), |m| {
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

/// The settings window while it waits for a new screenshot hotkey (0: it does not).
static RECORD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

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
        crate::set_opt(Opt::ShotKey, if set == shotcfg::PRTSC { 0 } else { set });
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
    let key = if RECORD.load(Relaxed) != 0 { t!("Нажмите клавиши… (Esc: отмена)", "Press the keys… (Esc cancels)", ja: "キーを押してください… (Esc で中止)", pt: "Pressione as teclas… (Esc cancela)", zh: "请按键…（Esc 取消）").to_string() } else { shotcfg::key_label(crate::opt(Opt::ShotKey)) };
    let mut v = vec![
        head(t!("Горячая клавиша", "Hotkey", ja: "ホットキー", pt: "Atalho", zh: "快捷键")),
        toggle(t!("Перехватывать клавиши снимка и Win+Shift+S", "Take the screenshot keys and Win+Shift+S", ja: "撮影キーと Win+Shift+S を横取り", pt: "Capturar o atalho e Win+Shift+S", zh: "接管截图键和 Win+Shift+S"), on(Opt::NoSnip), || flip(Opt::NoSnip)),
        Row::new(t!("Клавиша снимка (с Alt: только окно)", "Screenshot key (with Alt: the window only)", ja: "撮影キー (Alt 併用でウィンドウのみ)", pt: "Tecla de captura (com Alt: só a janela)", zh: "截图键（加 Alt 仅当前窗口）"), Kind::Action, |_| {
            RECORD.store(WIN.get() as usize, Relaxed);
        }).hint(key),
        toggle(t!("PrtSc и при запущенном Проводнике", "PrtSc under Explorer too", ja: "エクスプローラー起動中も PrtSc", pt: "PrtSc também com o Explorer", zh: "资源管理器运行时也接管 PrtSc"), !on(Opt::ShotAlways), || flip(Opt::ShotAlways)),
        toggle(t!("Клавиша снимка выбирает область", "The key captures a region", ja: "PrtSc で範囲を切り取る", pt: "PrtSc captura uma região", zh: "PrtSc 截取所选区域", fr: "PrtSc capture une zone"), crate::prtsc_region(), || crate::set_opt(Opt::PrtScRegion, if crate::prtsc_region() { 2 } else { 1 })).hint(t!("Кнопка острова тоже", "Island button too", ja: "アイランドのボタンも", pt: "Botão da ilha também", zh: "岛按钮也适用", fr: "Aussi le bouton de l’île")),
        head(t!("Куда сохранять", "Where it goes", ja: "保存先", pt: "Destino", zh: "保存位置")),
        toggle(t!("В буфер обмена", "To the clipboard", ja: "クリップボードへ", pt: "Para a área de transferência", zh: "复制到剪贴板"), on(Opt::ShotNoClip), || {
            flip(Opt::ShotNoClip);
            if crate::opt(Opt::ShotNoClip) != 0 {
                crate::set_opt(Opt::ShotNoFile, 0); // a screenshot has to go somewhere
            }
        }),
        toggle(t!("В файл", "To a file", ja: "ファイルへ", pt: "Para um arquivo", zh: "保存为文件"), on(Opt::ShotNoFile), || {
            flip(Opt::ShotNoFile);
            if crate::opt(Opt::ShotNoFile) != 0 {
                crate::set_opt(Opt::ShotNoClip, 0);
            }
        }),
        Row::new(t!("Папка", "Folder", ja: "フォルダー", pt: "Pasta", zh: "文件夹"), Kind::Action, |_| {
            if let Some(path) = pick_folder(WIN.get()) {
                report(shot_text().and_then(|t| winrust_common::arasaka::write_whole(&shot::cfg_file(), &shotcfg::with_line(&t, "folder", &path))));
            }
        }).hint(shot::folder(&c).to_string_lossy()),
        Row::new(t!("Шаблон имени и загрузка (текстовый файл)", "Name template and upload (text file)", ja: "ファイル名とアップロード (テキスト)", pt: "Nome do arquivo e envio (arquivo de texto)", zh: "文件名模板与上传（文本文件）"), Kind::Action, |_| edit_shot_file()).hint(if c.name.is_empty() { shotcfg::DEFAULT_NAME.to_string() } else { c.name.clone() }),
        head(t!("Формат", "Format", ja: "形式", pt: "Formato", zh: "格式")),
        choice(t!("Формат файла", "File format", ja: "ファイル形式", pt: "Formato do arquivo", zh: "文件格式"), &[(0, "PNG".to_string()), (1, "JPG".to_string()), (2, "WEBP".to_string())], crate::opt(Opt::ShotFormat), |f| crate::set_opt(Opt::ShotFormat, f)),
    ];
    if crate::opt(Opt::ShotFormat) == 1 {
        let q: Vec<_> = [60u32, 75, 85, 90, 95, 100].into_iter().map(|q| (q, q.to_string())).collect();
        v.push(choice(t!("Качество JPG", "JPG quality", ja: "JPG の品質", pt: "Qualidade do JPG", zh: "JPG 质量"), &q, match crate::opt(Opt::ShotQuality) { 0 => 90, q => q }, |q| crate::set_opt(Opt::ShotQuality, q)));
    }
    v.push(head(t!("Загрузка на сервер", "Upload", ja: "アップロード", pt: "Envio", zh: "上传")));
    let url = if c.url.is_empty() { t!("Адрес не задан (в текстовом файле)", "No address yet (in the text file)", ja: "URL 未設定 (テキストファイル)", pt: "Sem endereço (no arquivo de texto)", zh: "未设置网址（见文本文件）").to_string() } else { c.url.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or("").to_string() };
    v.push(toggle(t!("Загружать каждый снимок", "Upload every screenshot", ja: "撮影のたびにアップロード", pt: "Enviar cada captura", zh: "每次截图后上传"), !on(Opt::ShotUpload), || flip(Opt::ShotUpload)).hint(url));
    v
}

/// The "Dynamic Island" section.
unsafe fn island_rows() -> Vec<Row> {
    let shapes = [(0u32, t!("Остров (парит)", "Island (floating)", ja: "アイランド (浮遊)", pt: "Ilha (flutuante)", zh: "岛（悬浮）").to_string()), (1, t!("Вырез (у края)", "Notch (on the edge)", ja: "ノッチ (端に接する)", pt: "Entalhe (na borda)", zh: "刘海（贴边）").to_string())];
    let rests = [(0u32, t!("Тонкая черта", "A tiny line").to_string()), (1, t!("Ничего", "Nothing").to_string()), (2, t!("Часы", "The clock").to_string())];
    vec![
        head(t!("Остров", "Island", ja: "アイランド", pt: "Ilha", zh: "岛")),
        toggle(t!("Показывать вверху экрана", "Show at the top of the screen", ja: "画面上部に表示", pt: "Mostrar no topo da tela", zh: "在屏幕顶部显示"), crate::opt(Opt::Island) != 0, || {
            flip(Opt::Island);
            island::update();
        }),
        choice(t!("Форма", "Shape", ja: "形", pt: "Forma", zh: "形状"), &shapes, crate::opt(Opt::IslandNotch), |v| {
            crate::set_opt(Opt::IslandNotch, v);
            island::update();
        }),
        choice(t!("В покое", "At rest"), &rests, crate::opt(Opt::IslandRest), |v| {
            crate::set_opt(Opt::IslandRest, v);
            island::update();
        }),
        toggle(t!("Показывать на миг: громкость, яркость, Caps Lock, устройство звука, зарядку, новую песню", "Show for a moment: volume, brightness, Caps Lock, sound output, charger, new track"), crate::opt(Opt::IslandQuiet) == 0, || {
            flip(Opt::IslandQuiet);
            island::update();
        }),
        Row::new(t!("Задержите указатель у верхнего края экрана, чтобы раскрыть; клик удерживает его на десять секунд, правый клик закрывает; над полноэкранным приложением его нет", "Rest the pointer on the top edge of the screen to open it; a click keeps it open for ten seconds, a right click closes it; it stays away over a full-screen app"), Kind::Note, |_| {}).inside(),
    ]
}

/// The rows of section `s`, with what each one does.
unsafe fn rows(s: usize) -> Vec<Row> {
    use i18n::style::{self as st, ALL, PALS, Side, Style};
    match s {
        0 => {
            let mut v = studio::style_rows();
            // WinRust's own bar keeps its styles and its transparency
            if !arasaka() {
                v.push(head(t!("Тема", "Theme", fr: "Thème", ja: "テーマ", pt: "Tema", zh: "主题")));
                for (k, &s) in ALL.iter().enumerate() {
                    v.push(radio(style_name(s), s == style(), move || {
                        // the bar draws look.txt's colours: the style goes there too
                        use winrust_common::theme;
                        report(theme::save(&theme::migrate(s, [u32::MAX; 7])));
                        report(st::set_style(s));
                        relook(false);
                    }).swatch(PALS[k].accent));
                }
                v.push(head(t!("Прозрачность", "Transparency", ja: "透明度", pt: "Transparência", zh: "透明度")));
                let opts: Vec<_> = [100u8, 85, 70, 55, 40].into_iter().map(|v| (v, pct(v))).collect();
                v.push(choice(t!("Непрозрачность панели", "Bar opacity", ja: "バーの不透明度", pt: "Opacidade da barra", zh: "任务栏不透明度"), &opts, st::bar_opacity(), |v| {
                    report(st::set_bar_opacity(v));
                    relook(false);
                }));
                v.push(toggle(t!("Прозрачный фон превью окон", "Transparent preview background", ja: "プレビューの背景を透過", pt: "Fundo transparente nas prévias", zh: "透明预览背景"), opt(Opt::PreviewGlass) != 0, || flip(Opt::PreviewGlass)));
            }
            v
        }
        1 => studio::theme_rows(),
        LAYOUT => studio::layout_rows(),
        ESSENTIALS => {
            let q = SEARCH.with_borrow(|q| q.to_lowercase());
            if q.is_empty() {
                return studio::essential_rows();
            }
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
        BARS => studio::bar_rows(),
        DESK => studio::desk_rows(),

        2 => {
            let sides: Vec<_> = [Side::Bottom, Side::Top, Side::Left, Side::Right].into_iter().map(|s| (s, side_name(s).to_string())).collect();
            let sizes: Vec<_> = [3u8, 0, 1, 2].into_iter().map(|n| (n, size_name(n).to_string())).collect();
            // 60 % of the picture is the normal size: the chips read against it
            let icons: Vec<_> = [50u8, 60, 70, 80, 90, 100].into_iter().map(|v| (v, pct((v as u32 * 100 + 30) / 60))).collect();
            let texts: Vec<_> = [85u32, 100, 110, 125].into_iter().map(|v| (v, pct(v))).collect();
            let mut app_icons = vec![(0u32, t!("Авто", "Auto", ja: "自動", pt: "Auto", zh: "自动").to_string())];
            app_icons.extend(crate::APP_ICON_SIZES.iter().map(|&v| (v, format!("{v} px"))));
            // room around the app icons (SPACING_AIR), narrowest first
            let spacings: Vec<(u32, String)> = [
                (1, t!("Плотно", "Tight", ja: "狭い", pt: "Apertado", zh: "紧凑", fr: "Serré")),
                (2, t!("Чуть плотнее", "Tighter", ja: "やや狭い", pt: "Um pouco apertado", zh: "稍紧", fr: "Plus serré")),
                (0, t!("Обычно", "Normal", ja: "標準", pt: "Normal", zh: "正常", fr: "Normal")),
                (3, t!("Шире", "Wide", ja: "広い", pt: "Largo", zh: "宽", fr: "Large")),
                (4, t!("Очень широко", "Very wide", ja: "とても広い", pt: "Muito largo", zh: "很宽", fr: "Très large")),
            ]
            .into_iter()
            .map(|(v, n)| (v, n.to_string()))
            .collect();
            let mut v = vec![
                head(fr(t!("Положение", "Position", ja: "位置", pt: "Posição", zh: "位置"), "Position")),
            ];
            if !arasaka() {
                v.push(choice(t!("Где панель", "Where the bar is", ja: "バーの位置", pt: "Onde fica a barra", zh: "任务栏位置"), &sides, st::side(), |s| {
                    report(st::set_side(s));
                    relook(true);
                }));
            }
            v.extend(hide_rows());

            // ArasakaOS sizes its bars with the tokens of Essentials and Dock and status bar
            if !arasaka() {
                v.extend([
                    head(fr(t!("Размер", "Size", fr: "Taille", ja: "サイズ", pt: "Tamanho", zh: "大小"), "Taille")),
                    choice(fr(t!("Панель", "Bar", ja: "バー", pt: "Barra", zh: "任务栏"), "Barre"), &sizes, st::bar_size(), |n| {
                        report(st::set_bar_size(n));
                        relook(true);
                    }),
                    toggle(t!("Длина по содержимому", "Length fits the contents", ja: "内容に合わせた幅", pt: "Comprimento conforme o conteúdo", zh: "宽度适应内容", fr: "Longueur selon le contenu"), crate::opt(Opt::FitContent) != 0, || {
                        flip(Opt::FitContent);
                        relook(true);
                    }),
                    choice(fr(t!("Значки", "Icons", ja: "アイコン", pt: "Ícones", zh: "图标"), "Icônes"), &icons, st::icon_size(), |v| {
                        report(st::set_icon_size(v));
                        reload_icons();
                        relook(false);
                    }),
                    choice(t!("Значки трея", "Tray icons", ja: "トレイ アイコン", pt: "Ícones da bandeja", zh: "托盘图标", fr: "Icônes de notification"), &[(0u32, "16".to_string()), (18, "18".to_string()), (20, "20".to_string()), (22, "22".to_string())], crate::opt(Opt::TrayIconPx), |v| {
                        crate::set_opt(Opt::TrayIconPx, v);
                        relook(true);
                    }),
                    choice(t!("Значки программ", "App icons", ja: "アプリのアイコン", pt: "Ícones dos aplicativos", zh: "应用图标"), &app_icons, crate::opt(Opt::AppIconPx), |v| {
                        crate::set_opt(Opt::AppIconPx, v);
                        reload_icons(); // loaded again at exactly the new size: a stretched icon blurs
                        refresh_buttons();
                        second::invalidate();
                        relook(false);
                    }),
                    toggle(t!("Коррекция контраста значков", "Icon contrast correction", ja: "アイコンのコントラスト補正", pt: "Correção de contraste dos ícones", zh: "图标对比度校正", fr: "Correction du contraste des icônes"), crate::opt(Opt::NoIconContrast) == 0, || {
                        flip(Opt::NoIconContrast);
                        second::invalidate();
                        relook(false);
                    }).hint(t!("Меняются только одноцветные значки", "Only single-colour icons are adjusted", ja: "単色のアイコンのみ調整します", pt: "Somente ícones de uma cor são ajustados", zh: "仅调整单色图标")),
                    choice(t!("Расстояние между значками", "Space between icons", ja: "アイコンの間隔", pt: "Espaço entre os ícones", zh: "图标间距", fr: "Espace entre les icônes"), &spacings, crate::opt(Opt::Spacing), |v| {
                        crate::set_opt(Opt::Spacing, v);
                        second::invalidate();
                        relook(true); // a fitted bar changes length with it
                    }),
                    choice(t!("Метка запущенной программы", "Running app mark", ja: "実行中のアプリの印", pt: "Marca de app em execução", zh: "运行中应用的标记"), &[
                        (0, t!("Полоска", "Pill", ja: "ピル", pt: "Pílula", zh: "短条").to_string()),
                        (1, t!("Точка", "Dot", ja: "ドット", pt: "Ponto", zh: "圆点").to_string()),
                        (2, t!("Широкая", "Wide", ja: "ワイド", pt: "Larga", zh: "长条").to_string()),
                        (3, t!("Нет", "None", ja: "なし", pt: "Nenhuma", zh: "无").to_string()),
                    ], crate::opt(Opt::IndicatorStyle), |v| {
                        crate::set_opt(Opt::IndicatorStyle, v);
                        second::invalidate();
                        relook(false);
                    }),
                    choice(fr(t!("Текст", "Text", ja: "文字", pt: "Texto", zh: "文字"), "Texte"), &texts, match crate::opt(Opt::FontPct) { 0 => 100, p => p }, |v| {
                        crate::set_opt(Opt::FontPct, if v == 100 { 0 } else { v });
                        relook(false);
                    }),
                ]);
                if st::autohide() && !matches!(st::style(), Style::Dock | Style::Mac) {
                    v.push(toggle(t!("Floating bar", "Floating bar", ja: "フローティングバー", pt: "Barra flutuante", zh: "悬浮任务栏", fr: "Barre flottante"), st::floating(), || {
                        report(st::set_floating(!st::floating()));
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
            let align = [(false, fr(t!("По центру, как в Windows 11", "Centered, like Windows 11", ja: "中央 (Windows 11 風)", pt: "No centro, como no Windows 11", zh: "居中，如同 Windows 11"), "Au centre, comme Windows 11").to_string()), (true, fr(t!("Слева, как в Windows 10", "On the left, like Windows 10", ja: "左 (Windows 10 風)", pt: "À esquerda, como no Windows 10", zh: "靠左，如同 Windows 10"), "À gauche, comme Windows 10").to_string())];
            let start = [(false, fr(t!("Вместе с кнопками программ", "With the app buttons", ja: "アプリのボタンと一緒", pt: "Junto com os botões dos aplicativos", zh: "与应用按钮在一起"), "Avec les boutons des applications").to_string()), (true, fr(t!("Отдельно, в самом углу", "On its own, in the corner", ja: "単独で隅に配置", pt: "Sozinho, no canto", zh: "单独放在角落"), "Seul, dans le coin").to_string())];
            let mut v = vec![head(fr(t!("Где стоят", "Where they sit", ja: "配置", pt: "Onde ficam", zh: "位置"), "Emplacement"))];
            // ArasakaOS places its dock with the status bar, in Dock and status bar
            if !arasaka() {
                v.push(choice(t!("Кнопки программ", "App buttons", ja: "アプリのボタン", pt: "Botões dos aplicativos", zh: "应用按钮"), &align, st::align_left(), |on| {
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
                restarts(choice(fr(t!("Кнопка Пуск", "Start button", ja: "スタート ボタン", pt: "Botão Iniciar", zh: "开始按钮"), "Bouton Démarrer"), &start, st::start_left(), |on| {
                    report(st::set_start_left(on));
                    relook(true);
                }))
                .unless((!corner_free).then(|| fr(t!("Только с доком по центру, строкой состояния справа и панелями внизу или вверху", "Only with the dock centred, the status bar right and the bars at the bottom or top"), "Seulement avec le dock au centre, la barre d'état à droite et les barres en haut ou en bas"))),
                toggle(fr(t!("Пуск перед поиском и задачами", "Start before Search and Task View", ja: "スタートを検索とタスク ビューの前に", pt: "Iniciar antes da Pesquisa e da Visão de Tarefas", zh: "开始按钮在搜索和任务视图之前"), "Démarrer avant Rechercher et Affichage des tâches"), crate::opt(Opt::StartFirst) != 0, tb(|| flip(Opt::StartFirst)))
                    .unless(st::start_left().then(|| fr(t!("Уже так, когда Пуск стоит отдельно в углу", "Already so with Start on its own in the corner"), "Déjà le cas avec Démarrer seul dans le coin"))),
            ]);
            // the dock draws its own buttons: this one is topbar's
            if !arasaka() {
                v.push(toggle(fr(t!("Не группировать окна (показывать заголовки)", "Never combine taskbar buttons (show labels)", ja: "タスクバーのボタンを結合しない（ラベルを表示）", pt: "Nunca combinar botões (mostrar títulos)", zh: "从不合并任务栏按钮（显示标题）"), "Ne jamais combiner les boutons (afficher les titres)"), crate::opt(Opt::NeverCombine) != 0, || {
                    flip(Opt::NeverCombine);
                    refresh_buttons();
                    second::invalidate();
                    relook(true);
                }));
            }
            v.extend([
                head(fr(t!("Какие видны", "Which are shown", ja: "表示するボタン", pt: "Quais aparecem", zh: "显示哪些"), "Boutons affichés")),
                toggle(fr(t!("Поиск", "Search", ja: "検索", pt: "Pesquisa", zh: "搜索"), "Rechercher"), searched, tb(|| flip(Opt::NoSearch))),
                toggle(fr(t!("Широкое поле поиска", "Wide search field", ja: "幅の広い検索ボックス", pt: "Campo de pesquisa largo", zh: "宽搜索框"), "Champ de recherche large"), crate::opt(Opt::SearchPill) != 0, tb(|| flip(Opt::SearchPill)))
                    .unless((!searched || !across).then(|| fr(t!("Только с поиском и панелями внизу или вверху", "Only with Search shown and the bars at the bottom or top"), "Seulement avec Rechercher affiché et les barres en haut ou en bas"))),
                toggle(fr(t!("Представление задач", "Task View", ja: "タスク ビュー", pt: "Visão de Tarefas", zh: "任务视图"), "Affichage des tâches"), crate::opt(Opt::NoTaskView) == 0, tb(|| flip(Opt::NoTaskView))),
                toggle(fr(t!("Кнопки перезагрузки и выключения", "Restart and shut down buttons", ja: "再起動とシャットダウンのボタン", pt: "Botões de reiniciar e desligar", zh: "重启和关机按钮"), "Redémarrer et Arrêter dans le menu d'alimentation"), crate::power_shown(), tb(|| crate::set_power_shown(!crate::power_shown()))),
            ]);
            // topbar's Start menu, button badges and tray
            if !arasaka() {
                v.extend([
                    toggle(t!("Закреплённые приложения в меню Пуск", "Pinned apps in Start", ja: "スタートのピン留め済みアプリ", pt: "Aplicativos fixados no Iniciar", zh: "开始菜单中的固定应用", fr: "Applications épinglées dans Démarrer"), crate::opt(Opt::NoStartPins) == 0, tb(|| {
                        flip(Opt::NoStartPins);
                        unsafe { crate::fly::pinned_page_option_changed() };
                    })),
                    toggle(t!("Баннер магазина модов в Пуске", "Mod store banner in Start", ja: "スタートの MOD ストア バナー", pt: "Faixa da loja de mods no Iniciar", zh: "开始菜单里的模组商店横幅"), crate::opt(Opt::NoStore) == 0, tb(|| flip(Opt::NoStore))),
                    toggle(t!("Пуск плиткой, как в Windows 11", "Start as a grid, like Windows 11", ja: "スタートをグリッド表示 (Windows 11 風)", pt: "Iniciar em grade, como no Windows 11", zh: "开始菜单网格布局，如同 Windows 11"), crate::opt(Opt::StartGrid) != 0, tb(|| flip(Opt::StartGrid))),
                    // off: every shortcut of the Start menu folders, manuals and uninstallers too, as before
                    toggle(t!("Список приложений как в Пуске Windows", "App list like Windows' Start", ja: "Windows のスタートと同じアプリ一覧", pt: "Lista de apps como no Iniciar do Windows", zh: "应用列表与 Windows 开始菜单一致", fr: "Liste d’applications comme dans Démarrer de Windows"), crate::opt(Opt::StartAll) == 0, tb(|| {
                        flip(Opt::StartAll);
                        std::thread::spawn(crate::fly::load_apps); // the list follows at once
                    })),
                    toggle(t!("Число непрочитанных у Discord", "Discord's unread count", ja: "Discord の未読数", pt: "Contagem de não lidas do Discord", zh: "Discord 未读数"), crate::opt(Opt::NoDiscordCount) == 0, tb(|| flip(Opt::NoDiscordCount))),
                ]);
            }
            v.push(toggle(fr(t!("Сенсорная клавиатура", "Touch keyboard", ja: "タッチ キーボード", pt: "Teclado virtual", zh: "触摸键盘"), "Clavier tactile"), crate::opt(Opt::Keyboard) != 0, tb(|| flip(Opt::Keyboard))));
            if !arasaka() {
                v.extend([
                    // Windows 10's "Always show all icons" is its default, Windows 11's per-icon choices seed the list instead
                    toggle(t!("Все значки трея на панели", "Every tray icon on the bar", ja: "すべてのトレイ アイコンをバーに表示", pt: "Todos os ícones da bandeja na barra", zh: "所有托盘图标都显示在任务栏上"), st::tray_all(), tb(|| report(st::set_tray_all(!st::tray_all())))),
                    // this window stays one right click on the bar away
                    toggle(t!("Шестерёнка", "Settings gear", ja: "設定の歯車", pt: "Engrenagem", zh: "设置齿轮"), crate::opt(Opt::NoGear) == 0, tb(|| flip(Opt::NoGear))).hint(t!("эти настройки есть и по ПКМ на панели", "also on right-click on the bar", ja: "バーの右クリックでも開けます", pt: "também no botão direito da barra", zh: "右键任务栏也可打开")),
                    toggle(t!("Корзина на панели", "Recycle Bin button", ja: "ごみ箱ボタン", pt: "Botão da Lixeira", zh: "回收站按钮", fr: "Bouton Corbeille"), crate::opt(Opt::RecycleBin) != 0, tb(|| flip(Opt::RecycleBin))),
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
            head(fr(t!("Окна", "Windows", ja: "ウィンドウ", pt: "Janelas", zh: "窗口"), "Fenêtres")),
            toggle(t!("Разворачивать и делить экран перетаскиванием к краю", "Drag a window to a screen edge to snap it", ja: "画面の端へドラッグしてスナップ", pt: "Arrastar até a borda da tela para encaixar", zh: "拖到屏幕边缘时贴靠窗口", fr: "Ancrer en glissant au bord de l’écran"), crate::opt(Opt::NoDragSnap) == 0, || flip(Opt::NoDragSnap)),
            toggle(fr(t!("Прилипают к краям экрана и друг к другу", "Snap to screen edges and to each other", ja: "画面の端やほかのウィンドウに吸着", pt: "Grudam nas bordas da tela e umas nas outras", zh: "吸附到屏幕边缘和其他窗口"), "Aimanter aux bords de l'écran et entre elles"), crate::stick(), || crate::set_stick(!crate::stick())),
            Row::new(fr(t!("Разложить открытые окна плиткой", "Tile the open windows", ja: "開いているウィンドウを並べて表示", pt: "Organizar as janelas abertas lado a lado", zh: "平铺打开的窗口"), "Disposer les fenêtres en mosaïque"), Kind::Action, |_| {
                DestroyWindow(WIN.get()); // an action on the windows: this one gets out of the way, as the menu did
                tile_windows();
            })
            .hint("Ctrl+Alt+T"),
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
            head(fr(t!("Несколько мониторов", "Several monitors", ja: "複数のモニター", pt: "Vários monitores", zh: "多显示器"), "Plusieurs écrans")),
            ];
            // ArasakaOS sets its bars on the other screens in Layout
            if !arasaka() {
                v.push(toggle(t!("Панель на каждом мониторе", "A bar on every monitor", ja: "すべてのモニターにバー", pt: "Uma barra em cada monitor", zh: "每个显示器都有任务栏"), second::enabled(), || {
                    second::set_enabled(!second::enabled());
                    relook(true);
                }));
            }
            v.extend([
            restarts(toggle(fr(t!("Панель каждого монитора: только его окна", "Each bar shows only its monitor's windows", ja: "各モニターのバーはそのモニターのウィンドウだけ", pt: "Cada barra mostra só as janelas do seu monitor", zh: "每个任务栏只显示本显示器的窗口"), "Chaque barre ne montre que les fenêtres de son écran"), crate::opt(Opt::OwnMonitor) != 0, || {
                flip(Opt::OwnMonitor);
                relook(false);
            })),
            toggle(fr(t!("Alt+Tab показывает окна только своего монитора", "Alt+Tab shows only the windows of its monitor", ja: "Alt+Tab はそのモニターのウィンドウだけを表示", pt: "Alt+Tab mostra só as janelas do próprio monitor", zh: "Alt+Tab 只显示本显示器上的窗口"), "Alt+Tab ne montre que les fenêtres de son écran"), st::alttab_per_monitor(), || report(st::set_alttab_per_monitor(!st::alttab_per_monitor()))),
            toggle(fr(t!("Клик по кнопке с несколькими окнами показывает превью", "Clicking a button with several windows shows previews", ja: "複数ウィンドウのボタンをクリックするとプレビュー", pt: "Clicar num botão com várias janelas mostra miniaturas", zh: "点击多窗口按钮时显示预览"), "Clic sur une app à plusieurs fenêtres : montrer les aperçus"), crate::opt(Opt::ClickPreview) != 0, || flip(Opt::ClickPreview))
                .unless((crate::opt(Opt::GroupClick) != 0).then(|| t!("только в обычном режиме", "Default mode only", ja: "既定モードのみ", pt: "apenas no modo Padrão", zh: "仅默认模式生效", fr: "mode Par défaut uniquement"))),
            ]);
            // the dock has no app menu nor grouped buttons of topbar's
            if !arasaka() {
                let group_clicks = [
                    (0u32, t!("Обычно", "Default", ja: "既定", pt: "Padrão", zh: "默认", fr: "Par défaut").to_string()),
                    (1, t!("Свернуть", "Minimize", ja: "最小化", pt: "Minimizar", zh: "最小化", fr: "Réduire").to_string()),
                    (2, t!("Цикл", "Cycle", ja: "切替", pt: "Alternar", zh: "切换", fr: "Alterner").to_string()),
                ];
                v.extend([
                    choice(t!("Клик по группе окон", "Grouped icon click", ja: "グループアイコンのクリック", pt: "Clique em ícone agrupado", zh: "点击分组图标", fr: "Clic sur icône groupée"), &group_clicks, crate::opt(Opt::GroupClick), |v| crate::set_opt(Opt::GroupClick, v)),
                    toggle(fr(t!("«Завершить процесс» в меню значка", "End process in the app menu", ja: "アプリのメニューに「プロセスを終了」", pt: "Finalizar processo no menu do app", zh: "应用菜单中显示“结束进程”"), "« Terminer le processus » dans le menu de l'app"), crate::opt(Opt::NoKill) == 0, || flip(Opt::NoKill)),
                ]);
            }
            v.extend([
            toggle(fr(t!("Крупные карточки Alt+Tab", "Large Alt+Tab cards", ja: "Alt+Tab のカードを大きく", pt: "Cartões grandes no Alt+Tab", zh: "Alt+Tab 大卡片"), "Grandes cartes Alt+Tab"), crate::opt(Opt::BigAltTab) != 0, || flip(Opt::BigAltTab)),
            toggle(fr(t!("Alt+Tab: выбор окна мышью при наведении", "Alt+Tab: hovering picks a window", ja: "Alt+Tab: ポインターを重ねて選択", pt: "Alt+Tab: passar o mouse seleciona", zh: "Alt+Tab：鼠标悬停即选中"), "Alt+Tab : le survol choisit la fenêtre"), crate::opt(Opt::NoAltHover) == 0, || flip(Opt::NoAltHover)),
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
            head(fr(t!("Уведомления", "Notifications", ja: "通知", pt: "Notificações", zh: "通知"), "Notifications")),
            toggle(fr(t!("Показывать уведомления у часов", "Show notifications by the clock", ja: "時計のそばに通知を表示", pt: "Mostrar notificações perto do relógio", zh: "在时钟旁显示通知"), "Afficher les notifications près de l'horloge"), crate::opt(Opt::NoToasts) == 0, || flip(Opt::NoToasts))
                .hint(fr(t!("Когда Проводник Windows не запущен", "When Windows Explorer is not running", ja: "Windows エクスプローラーが動いていないとき", pt: "Quando o Explorer do Windows não está rodando", zh: "Windows 资源管理器未运行时"), "Quand l'Explorateur Windows ne tourne pas")),
            ]);
            v
        }
        5 => {
            let mut v = vec![restarts(head(fr(t!("Язык", "Language", ja: "言語", pt: "Idioma", zh: "语言"), "Langue")))];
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
            let glitch: Vec<_> = [(20u32, fr(t!("Очень редко", "Very rarely"), "Très rarement")), (40, fr(t!("Редко", "Rarely"), "Rarement")), (70, fr(t!("Реже", "Less often"), "Moins souvent")), (100, fr(t!("Обычно", "Normal"), "Normal"))].into_iter().map(|(v, l)| (v, l.to_string())).collect();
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
        ISLAND => island_rows(),
        SHOTS => shot_rows(),
        manage::GROUPS | manage::ACTIONS => manage::rows(s),
        _ => vec![
            head(fr(t!("По умолчанию", "Defaults", ja: "既定値", pt: "Padrões", zh: "默认值"), "Valeurs par défaut")),
            Row {
                confirm: true,
                ..Row::new(fr(t!("Сбросить всё по умолчанию", "Reset everything to defaults", ja: "すべて初期設定に戻す", pt: "Restaurar tudo ao padrão", zh: "将所有设置恢复默认"), "Tout remettre par défaut"), Kind::Danger, |_| {
                    report(i18n::style::reset_all());
                    crate::OPTS.iter().for_each(|o| crate::set_opt(o.0, 0));
                    crate::set_power_shown(true);
                    crate::set_stick(false);
                    second::set_enabled(true);
                    reset_shown();
                    relook(true);
                })
            },
        ],
    }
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
    let mut cust = CUST.lock().unwrap();
    let mut cc: CHOOSECOLORW = zeroed();
    cc.lStructSize = size_of::<CHOOSECOLORW>() as u32;
    cc.hwndOwner = owner;
    cc.rgbResult = now;
    cc.lpCustColors = cust.as_mut_ptr();
    cc.Flags = CC_RGBINIT | CC_FULLOPEN;
    (ChooseColorW(&mut cc) != 0).then_some(cc.rgbResult)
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
    let Some(r) = rows(SEC.get()).into_iter().nth(i).filter(Row::live) else { return };
    let armed = ARMED.replace(None) == Some(i);
    run(h, || {
        if r.confirm && !armed {
            ARMED.set(Some(i));
        } else if opt.is_some() || !matches!(r.kind, Kind::Choice(..) | Kind::Tiles(..) | Kind::Slider { .. } | Kind::Wheel(_) | Kind::Preview) {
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
        let at = |part: bool| v.iter().rev().find(|(r, h)| !matches!(h, Hit::Row(_) | Hit::Side(_) | Hit::Search) == part && x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|&(_, h)| h);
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
        Hit::Search | Hit::Side(_) => None,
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
    SelectObject(dc, f_title);
    text(dc, &name, RECT { left: cl, top: dpx(d.title_y), right: crt, bottom: dpx(d.title_y + d.title_h) }, p.text, DT_LEFT);
    let rs = painted_rows(); // before the subtitle: building them may report an error there
    SelectObject(dc, f_small);
    ERR.with_borrow(|e| {
        let (s, c) = if e.is_empty() { (sub, p.dim) } else { (e.as_str(), danger) };
        text(dc, s, RECT { left: cl, top: dpx(d.sub_y), right: crt, bottom: dpx(d.sub_y + d.sub_h) }, c, DT_LEFT);
    });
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
            Kind::Head | Kind::Sub => {}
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
        let hint = if r.confirm && ARMED.get() == Some(i) { fr(t!("Нажмите ещё раз, чтобы подтвердить", "Click again to confirm", ja: "もう一度クリックして確定", pt: "Clique de novo para confirmar", zh: "再次点击以确认"), "Cliquez encore pour confirmer") } else { r.hint.as_str() };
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
    hits.retain(|(r, h)| matches!(h, Hit::Side(_) | Hit::Search) || r.bottom > top);
    HITS.set(hits);
    BitBlt(wdc, c.left, c.top, cw, ch, dc, 0, 0, SRCCOPY);
    SelectObject(dc, of);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    winrust_common::caption::paint(h, wdc);
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if !matches!(msg, WM_PAINT | WM_ERASEBKGND | WM_MOUSEMOVE | WM_MOUSELEAVE | WM_SETCURSOR | WM_NCHITTEST) && !(msg == WM_TIMER && wp == T_SWEEP) {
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
                Some(Hit::Side(s)) => {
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
            // taken away mid-drag (another window, Alt+Tab): nothing is written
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
        WM_KEYDOWN => key(h, wp as u16),
        WM_ACTIVATE => {
            if wp & 0xFFFF != 0 {
                refresh(); // the shell or another window may have changed the files meanwhile
                InvalidateRect(h, null(), 0);
            }
            return DefWindowProcW(h, msg, wp, lp);
        }
        WM_DESTROY => {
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
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn oxid_uses_its_official_name_in_the_theme_picker() {
        assert_eq!(style_name(i18n::style::Style::Mac), "Oxid");
    }

}
