//! The look studio of the settings window: style and colours, layout, animations and saved styles, all written to
//! look.txt through `theme::set` / `theme::save`, so every ArasakaOS window repaints at once.
use super::*;
use winrust_common::{style::{INK, bgr, from_hsv, hsv, parse_hex}, theme::{self, ACCENTS, SKETCH, share, Element, Family, Layout, Look, Override, PALETTES, SLOT_PACES as DURS, Setup, Slot, SlotPick, Spec, Tok, Unit}};

const RESET: &str = "\u{E777}";
const PLAY: &str = "\u{E768}";

/// The registered message that asks the running shell to play an animation now. Broadcast to the top-level windows:
/// wParam is the slot's index in `theme::Slot::ALL`, or `PLAY_SET` for every slot of the set one after the other;
/// lParam is 0. The shell plays it as look.txt sets it up.
#[cfg_attr(test, allow(dead_code))]
pub(crate) const PLAY_MSG: &str = "ArasakaPlayAnim";
pub(crate) const PLAY_SET: usize = usize::MAX;

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Hue,
    Shade,
}

/// The colour wheel open under one colour row: the look.txt key it sets and the colour being picked.
struct Wheel {
    key: String,
    hsv: [f32; 3],
    held: Option<(usize, Part)>, // the wheel's row and what the pointer drags
}

thread_local! {
    static OPEN: Cell<Option<Element>> = const { Cell::new(None) }; // the element whose own settings are unfolded
    static ADVANCED: Cell<bool> = const { Cell::new(false) };
    static WHEEL: RefCell<Option<Wheel>> = const { RefCell::new(None) };
    static NAME: RefCell<String> = const { RefCell::new(String::new()) }; // the name typed for the next saved style
    static DISC: RefCell<Option<((i32, u32, u32), Vec<u32>)>> = const { RefCell::new(None) }; // the wheel's pixels for (size, hue, background)
    static FOLDS: Cell<u32> = const { Cell::new(0) }; // the advanced folds open, a bit each
    static GRID_W: Cell<i32> = const { Cell::new(0) }; // the tile grids' width at the last paint; 0 before it
}

/// The width the tile grids had at the last paint, or none yet: the rows were laid for it.
pub(super) fn grid_w(w: i32) -> bool {
    GRID_W.replace(w) != w
}

/// Back to folded rows when the section changes or the window closes.
pub(super) fn reset() {
    (OPEN.take(), ADVANCED.take(), WHEEL.take(), NAME.take(), DISC.take(), FOLDS.take());
}

/// Every advanced fold open, for the render bench.
pub(super) fn expand() {
    (ADVANCED.set(true), FOLDS.set(u32::MAX));
}

/// `f` with every fold open, as they were after: the search goes through them all.
pub(super) fn unfolded<T>(f: impl FnOnce() -> T) -> T {
    let was = (ADVANCED.get(), FOLDS.get());
    expand();
    let v = f();
    (ADVANCED.set(was.0), FOLDS.set(was.1));
    v
}

fn put(key: &str, v: Option<&str>) {
    report(theme::set(key, v));
    i18n::style::reload();
}

fn save(s: &Setup) {
    report(theme::save(s));
    i18n::style::reload();
}

/// How well text in `c` reads on `on`, by the WCAG grades: AA for normal text, AA large for large text.
fn grade(c: u32, on: u32) -> &'static str {
    let r = theme::contrast(c, on);
    if r >= 4.5 { fr("readable", "lisible") } else if r >= 3.0 { fr("readable when large", "lisible en grand") } else { fr("hard to read", "peu lisible") }
}

/// What an accent colours, the second one when `second`.
fn accent_about(second: bool) -> &'static str {
    if second {
        fr("The second color: Netrunner's brackets, Neon's unlit tubes, Holo's rims", "La seconde couleur : équerres de Netrunner, tubes éteints de Neon, reflets de Holo")
    } else {
        fr("What is chosen, the marks and the lines", "Ce qui est choisi, les repères et les traits")
    }
}

fn family_name(f: Family) -> &'static str {
    match f {
        Family::Corpo => "Corpo",
        Family::Netrunner => "Netrunner",
        Family::NeonStreet => "Neon Street",
        Family::Holo => "Holo",
    }
}

fn family_sub(f: Family) -> &'static str {
    match f {
        Family::Corpo => fr("Cut corners, a red line", "Coins coupés, un trait rouge"),
        Family::Netrunner => fr("Brackets, steps, code", "Équerres, paliers, code"),
        Family::NeonStreet => fr("Tubes and glow", "Tubes et halo"),
        Family::Holo => fr("Glass and depth", "Verre et profondeur"),
    }
}

fn element_name(e: Element) -> &'static str {
    match e {
        Element::Clock => fr("Clock", "Horloge"),
        Element::Gauges => fr("Gauges", "Jauges"),
        Element::Rail => fr("Group rail", "Rail des groupes"),
        Element::Player => fr("Player", "Lecteur"),
        Element::Actions => fr("Quick actions", "Actions rapides"),
        Element::Dock => "Dock",
        Element::StatusBar => fr("Status bar", "Barre d'état"),
        Element::SecondBar => fr("Second screen bar", "Barre du second écran"),
        Element::Start => fr("Start", "Démarrer"),
        Element::Flyouts => fr("Flyouts", "Volets"),
        Element::Menus => "Menus",
        Element::Toasts => "Notifications",
        Element::Osd => fr("Volume and brightness", "Volume et luminosité"),
        Element::Frame => fr("Window frames", "Cadres de fenêtre"),
        Element::AltTab => "Alt+Tab",
        Element::Apps => fr("Apps", "Applications"),
    }
}

/// The slot's name for people.
fn slot_name(s: Slot) -> &'static str {
    match s {
        Slot::Boot => fr("Boot", "Démarrage"),
        Slot::Wake => fr("Wake", "Réveil"),
        Slot::Idle => fr("Going idle", "Mise en veille"),
        Slot::MenuOpen => fr("Menu opening", "Ouverture de menu"),
        Slot::MenuClose => fr("Menu closing", "Fermeture de menu"),
        Slot::Rows => fr("Rows coming in", "Entrée des lignes"),
        Slot::StartOpen => fr("Start opening", "Ouverture de Démarrer"),
        Slot::DockReveal => fr("Dock coming out over an app", "Sortie du dock sur une app"),
        Slot::DockHover => fr("Hovering a tile", "Survol d'une tuile"),
        Slot::DockPress => fr("Pressing a tile", "Appui sur une tuile"),
        Slot::DockLaunch => fr("Launching", "Lancement"),
        Slot::DockAttention => fr("Asking for attention", "Demande d'attention"),
        Slot::AltOpen => fr("Alt+Tab opening", "Ouverture d'Alt+Tab"),
        Slot::AltMove => fr("Moving in Alt+Tab", "Déplacement dans Alt+Tab"),
        Slot::AltClose => fr("Alt+Tab closing", "Fermeture d'Alt+Tab"),
        Slot::ToastIn => fr("Notification arriving", "Arrivée d'une notification"),
        Slot::ToastOut => fr("Notification leaving", "Départ d'une notification"),
        Slot::Osd => fr("Volume display", "Affichage du volume"),
        Slot::Wallpaper => fr("Wallpaper change", "Changement de fond d'écran"),
        Slot::Gauge => fr("Gauges", "Jauges"),
        Slot::HoverSweep => fr("Hover sweep", "Balayage de survol"),
        Slot::Focus => fr("Focus reticle", "Réticule de focus"),
        Slot::WinOpen => fr("Window opening", "Ouverture d'une fenêtre"),
        Slot::WinClose => fr("Window closing", "Fermeture d'une fenêtre"),
        Slot::WinMinimize => fr("Minimize and restore", "Réduction et restauration"),
        Slot::WinMaximize => fr("Maximize and back", "Agrandissement et retour"),
    }
}

/// A variant's name for people, from the animation lab (animations.html).
fn variant_name(slot: Slot, v: &str) -> String {
    let (en, f) = match v {
        "edge" if slot == Slot::Wallpaper => ("Falling slats", "Volets en cascade"),
        "wipe" if slot == Slot::Wallpaper => ("Heavy door", "Porte lourde"),
        "cascade" => ("Cascade", "Cascade"),
        "fadeall" | "fade" => ("Fade", "Fondu"),
        "horizon" => ("Horizon", "Horizon"),
        "post" => ("POST log", "Journal POST"),
        "ignite" => ("Ignition", "Allumage"),
        "materialize" => ("Materialize", "Matérialisation"),
        "materializeAlt" => ("Materialize alt.", "Matérialisation alt."),
        "strikeCur" => ("Neon strike", "Éclair néon"),
        "ramp" => ("Light coming up", "Montée en lumière"),
        "scan" => ("Scan", "Balayage"),
        "steps" => ("In steps", "Par paliers"),
        "strike" => ("Strike", "Éclair"),
        "depth" => ("Depth", "Profondeur"),
        "lift" => ("Lift", "Levée"),
        "flickout" => ("Flicker out", "Extinction"),
        "wave" => ("Wave", "Vague"),
        "lockdown" => ("Lockdown", "Confinement"),
        "rain" if slot == Slot::Idle => ("Code rain", "Pluie de code"),
        "rain" => ("Data rain", "Pluie de données"),
        "blackout" => ("Blackout", "Panne de secteur"),
        "dissolve" => ("Dissolve", "Dissolution"),
        "iris" => ("Iris", "Iris"),
        "brackets" => ("Brackets", "Crochets"),
        "lens" => ("Lens", "Lentille"),
        "fold" => ("Fold into the line", "Repli vers la ligne"),
        "cut" => ("Cut", "Coupure"),
        "sink" => ("Sink", "Descente"),
        "glide" => ("Glide", "Glissé"),
        "edge" => ("Line, then width", "Ligne puis largeur"),
        "wipe" => ("Wipe", "Volet"),
        "split" => ("Split", "Dédoublement"),
        "fade120" => ("Fade 120 ms", "Fondu 120 ms"),
        "slide20" => ("Slide, 20 ms apart", "Glissé, 20 ms d'écart"),
        "slide30" => ("Slide, 30 ms apart", "Glissé, 30 ms d'écart"),
        "typeon" => ("Type-on", "Frappe"),
        "strikeRows" => ("Tubes", "Tubes"),
        "rise" => ("Rise", "Montée"),
        "edgeRows" => ("Line, then rows", "Ligne, puis contenu en cascade"),
        "scanType" => ("Scan and type", "Balayage et frappe"),
        "slide" => ("Slide", "Glissé"),
        "scanin" => ("Scan in", "Balayage"),
        "float" => ("Float", "Flottement"),
        "lift2" => ("Lift and underline", "Levée et trait"),
        "grow" => ("Grow and glow", "Grossissement et halo"),
        "tilt" => ("Tilt and sheen", "Inclinaison et reflet"),
        "dip" => ("Dip and bounce", "Creux et rebond"),
        "dip96" => ("Seal", "Coup de sceau"),
        "tighten" => ("Shrink in two steps", "Rétrécissement en deux crans"),
        "pop" => ("Neon press", "Pression néon"),
        "squash" => ("Squash", "Écrasement"),
        "loadline" => ("Loading line", "Trait balayé"),
        "squares" => ("Three squares", "Trois carrés"),
        "tube" => ("Neon tube", "Tube néon"),
        "amber" => ("Amber line", "Trait ambre"),
        "redbrk" => ("Red brackets", "Crochets rouges"),
        "buzz" => ("Buzz", "Grésillement"),
        "sheen" => ("Sheen", "Reflet"),
        "unfold" => ("Unfold", "Dépliage"),
        "grid" => ("Squares", "Quadrillage"),
        "zoom" => ("Zoom", "Approche"),
        "jump" => ("Stepped jump", "Saut en crans"),
        "bar" => ("Neon bar", "Barre néon"),
        "halo" => ("Halo", "Halo"),
        "gone" => ("Fade", "Fondu"),
        "wire" => ("Wire", "Fil"),
        "transmission" => ("Transmission", "Transmission"),
        "projection" => ("Projection", "Projection"),
        "fade240" => ("Fade 240 ms", "Fondu 240 ms"),
        "retract" => ("Retract into the wire", "Rentrée dans le fil"),
        "riseFill" => ("Fill from the left", "Remplissage depuis la gauche"),
        "segs" => ("Comb", "Peigne"),
        "settle" => ("Settle", "Pose"),
        "band" => ("45° band", "Bande à 45°"),
        "bands" => ("Bands", "Bandes"),
        "glitch" => ("Glitch", "Glitch"),
        "tear" => ("Tear", "Déchirure"),
        "crt" => ("CRT", "Tube cathodique"),
        "pixel" => ("Pixelate", "Pixelisation"),
        "breach" => ("Breach", "Brèche"),
        "random" => ("Random", "Au hasard"),
        "smooth" => ("Smooth", "Fluide"),
        "arrive" => ("Smooth sweep", "Balayage fluide"),
        "steps8" => ("Eight steps", "Huit paliers"),
        "flash" => ("Smooth and flash", "Fluide et éclair"),
        "diagonal" => ("Diagonal", "Biais"),
        "underline" => ("Underline", "Soulignement"),
        "glow" => ("Glow", "Halo"),
        "scanline" => ("Scan line", "Ligne de scan"),
        "interlace" => ("Interlace", "Entrelacement"),
        "stepped" => ("Stepped outline", "Contour en crans"),
        v => return v.into(),
    };
    fr(en, f).into()
}

/// What choice `c` of an animation's row picks, `p` being its pick now: 0 its family's, then each of `names`, then None.
/// An effect picked after None plays again, at the normal pace (None keeps no pace).
fn chosen(p: SlotPick, names: &[&'static str], c: usize) -> SlotPick {
    match c.checked_sub(1) {
        Some(k) if k >= names.len() => SlotPick { off: true, ..SlotPick::default() },
        k => SlotPick { off: false, variant: k.map(|k| names[k]), ..p },
    }
}

/// A slot pick as look.txt writes it; `None` when it is all default.
fn pick_text(p: SlotPick) -> Option<String> {
    (p != SlotPick::default()).then(|| p.text())
}

unsafe fn play(wp: usize) {
    // tests never reach the user's shell
    #[cfg(test)]
    tests::PLAYED.with_borrow_mut(|p| p.push(wp));
    #[cfg(not(test))]
    PostMessageW(HWND_BROADCAST, RegisterWindowMessageW(wide(PLAY_MSG).as_ptr()), wp, 0);
}

/// The name a new saved style gets: the first `name(n)` no other style has.
fn next_name(list: &[String], name: impl Fn(usize) -> String) -> String {
    (1..).map(name).find(|n| !list.contains(n)).unwrap()
}

/// Adds `t` to the saved styles, or puts it in place of the one with its name.
fn upsert(list: &mut Vec<i18n::style::Theme>, t: i18n::style::Theme) {
    match list.iter_mut().find(|o| o.name == t.name) {
        Some(o) => *o = t,
        None => list.push(t),
    }
}

/// A style name on one line, at most 60 characters.
pub(super) fn clean_name(s: &str) -> String {
    let one: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    one.trim().chars().take(60).collect::<String>().trim_end().to_string()
}

/// `base`, or "base (2)", "base (3)"… when a saved style already has that name in any case.
pub(super) fn unique_name(list: &[i18n::style::Theme], base: &str) -> String {
    let taken = |n: &str| list.iter().any(|t| t.name.to_lowercase() == n.to_lowercase());
    if !taken(base) {
        return base.to_string();
    }
    (2..).map(|i| format!("{base} ({i})")).find(|n| !taken(n)).unwrap_or_else(|| base.to_string())
}

/// Shows a refusal where the section's subtitle stands.
fn say(r: Result<(), String>) {
    if let Err(e) = r {
        ERR.set(e);
    }
}

/// Renames saved style `old`; Follow Windows keeps pointing at it.
fn rename_style(old: &str, typed: &str) -> Result<(), String> {
    use i18n::style as st;
    let name = clean_name(typed);
    if name.is_empty() {
        return Err(t!("Имя не может быть пустым", "The name cannot be empty", ja: "名前は空にできません", pt: "O nome não pode ficar vazio", zh: "名称不能为空", fr: "Le nom ne peut pas être vide", tw: "名稱不可為空白").to_string());
    }
    let mut list = st::themes().map_err(|e| e.to_string())?;
    let Some(k) = list.iter().position(|t| t.name == old) else {
        return Err(t!("Этот вид больше не существует", "This look no longer exists", ja: "この外観はもうありません", pt: "Esta aparência não existe mais", zh: "此外观已不存在", fr: "Ce style n'existe plus", tw: "此外觀已不存在").to_string());
    };
    if name == old {
        return Ok(());
    }
    if list.iter().enumerate().any(|(i, t)| i != k && t.name.to_lowercase() == name.to_lowercase()) {
        return Err(t!("Такое имя уже есть", "That name is already used", ja: "その名前はすでに使われています", pt: "Esse nome já está em uso", zh: "该名称已被使用", fr: "Ce nom est déjà pris", tw: "此名稱已被使用").to_string());
    }
    list[k].name = name.clone();
    st::save_themes(&list).map_err(|e| e.to_string())?;
    let mut wn = st::windows_looks();
    let before = wn.clone();
    for slot in [&mut wn.light, &mut wn.dark] {
        if *slot == old {
            *slot = name.clone();
        }
    }
    if wn != before {
        st::set_windows_looks(&wn).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Adds the style a share code carries, under a name no other style has.
fn import_code(code: &str) -> Result<(), String> {
    use i18n::style as st;
    let Some(mut th) = st::Theme::from_share_code(code) else {
        return Err(t!("Это не код вида WinRust", "This is not a WinRust look code", ja: "WinRust の外観コードではありません", pt: "Este não é um código de aparência do WinRust", zh: "这不是 WinRust 外观代码", fr: "Ce n'est pas un code de style WinRust", tw: "這不是 WinRust 外觀代碼").to_string());
    };
    let mut list = st::themes().map_err(|e| e.to_string())?;
    let name = clean_name(&th.name);
    let base = if name.is_empty() { t!("Импортированный вид", "Imported look", ja: "インポートした外観", pt: "Aparência importada", zh: "导入的外观", fr: "Style importé", tw: "匯入的外觀").to_string() } else { name };
    th.name = unique_name(&list, &base);
    list.push(th);
    st::save_themes(&list).map_err(|e| e.to_string())
}

/// A file to save the styles to (`save`) or to read them from, the usual dialog; None when cancelled.
unsafe fn ask_file(save: bool) -> Option<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    let mut buf = [0u16; windows_sys::Win32::Foundation::MAX_PATH as usize];
    let name = wide(if save { "WinRust looks.txt" } else { "" });
    buf[..name.len()].copy_from_slice(&name);
    // the filter needs its second 0: `wide` appends one, the text itself carries the first
    let filter = wide("Text (*.txt)\0*.txt\0All files (*.*)\0*.*\0");
    let defext = wide("txt");
    let mut ofn: OPENFILENAMEW = zeroed();
    ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = WIN.get();
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    if save {
        ofn.lpstrDefExt = defext.as_ptr();
        ofn.Flags = OFN_OVERWRITEPROMPT;
    } else {
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
    }
    (if save { GetSaveFileNameW(&mut ofn) } else { GetOpenFileNameW(&mut ofn) } != 0).then(|| {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
        String::from_utf16_lossy(&buf[..end])
    })
}

/// Writes every saved style to one text file, the lines themes.txt carries, so the set travels between machines.
unsafe fn export_styles() -> Result<(), String> {
    let list = i18n::style::themes().map_err(|e| e.to_string())?;
    if list.is_empty() {
        return Err(t!("Пока нечего экспортировать — сохраните вид", "Nothing to export yet — save a look first", ja: "まだ書き出すものがありません — 外観を保存してください", pt: "Nada para exportar ainda — salve uma aparência primeiro", zh: "暂无可导出的内容——请先保存外观", fr: "Rien à exporter pour l'instant : enregistrez d'abord un style", tw: "尚無可匯出的內容——請先儲存外觀").to_string());
    }
    let Some(path) = ask_file(true) else { return Ok(()) };
    std::fs::write(&path, i18n::style::themes_text(&list)).map_err(|e| format!("{}{e}", fr(t!("Не удалось записать файл: ", "Could not write the file: "), "Écriture du fichier impossible : ")))
}

/// Adds the styles a text file carries: a name already taken comes in as "Name (2)", a style the set holds word for
/// word stays out.
unsafe fn import_styles() -> Result<(), String> {
    let Some(path) = ask_file(false) else { return Ok(()) };
    let bytes = std::fs::read(&path).map_err(|e| format!("{}{e}", fr(t!("Не удалось прочитать файл: ", "Could not read the file: "), "Lecture du fichier impossible : ")))?;
    // UTF-8, or the UTF-16 a Notepad "Unicode" save leaves
    let text = if bytes.starts_with(&[0xFF, 0xFE]) {
        String::from_utf16_lossy(&bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<u16>>())
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let mut list = i18n::style::themes().map_err(|e| e.to_string())?;
    let before = list.len();
    for t in i18n::style::themes_from_text(&text) {
        if !list.contains(&t) {
            let name = unique_name(&list, &t.name);
            list.push(i18n::style::Theme { name, ..t });
        }
    }
    if list.len() == before {
        return Err(t!("В файле нет новых видов", "No new looks in the file", ja: "ファイルに新しい外観はありません", pt: "Nenhuma aparência nova no arquivo", zh: "文件中没有新外观", fr: "Aucun nouveau style dans le fichier", tw: "檔案中沒有新外觀").to_string());
    }
    i18n::style::save_themes(&list).map_err(|e| e.to_string())
}

/// The colour rows of one look.txt key: swatches, the hex field, a reset when set, and the wheel when unfolded.
/// `on`: the surface its text is graded on, and what the colour is for.
fn color_rows(key: String, label: &str, cur: u32, set: bool, offer: &[u32], on: Option<(u32, &str)>, el: Option<Element>) -> Vec<Row> {
    let open = WHEEL.with_borrow(|w| w.as_ref().is_some_and(|w| w.key == key));
    let k = key.clone();
    let mut r = Row::new(label, Kind::Fold(open), move |_| {
        WHEEL.set(if open { None } else { Some(Wheel { key: k.clone(), hsv: hsv(cur), held: None }) });
    })
    .swatch(cur);
    if let Some((on, about)) = on {
        r = r.hint(format!("{about} · {}", grade(cur, on)));
    }
    if !offer.is_empty() {
        let k = key.clone();
        r = r.colors(offer.to_vec(), offer.iter().position(|&c| c == cur), move |c| put(&k, Some(&theme::color_text(c))));
    }
    let k = key.clone();
    r = r.field(theme::color_text(cur), move |s| match parse_hex(s) {
        Some(c) => put(&k, Some(&theme::color_text(c))),
        None => ERR.set(format!("{}{s}", fr("Not a color: ", "Pas une couleur : "))),
    });
    if set {
        let k = key.clone();
        r = r.btn(RESET, false, move || put(&k, None));
    }
    (r.el, r.set, r.key) = (el, set, key.clone());
    let mut v = vec![r];
    if open {
        WHEEL.with_borrow_mut(|w| {
            // a swatch or a typed code changed the colour: the wheel follows
            if let Some(w) = w.as_mut().filter(|w| w.held.is_none() && from_hsv(w.hsv) != cur) {
                w.hsv = hsv(cur);
            }
        });
        let mut w = Row::new("", Kind::Wheel(cur), move |c| put(&key, Some(&theme::color_text(c as u32))));
        w.el = el;
        v.push(w);
    }
    v
}

fn tile(name: impl Into<String>, sub: impl Into<String>, on: bool, art: impl Fn(HDC, RECT) + 'static) -> Tile {
    Tile { name: name.into(), sub: sub.into(), on, art: Rc::new(art) }
}

fn palette_tile(k: usize, on: bool, small: bool) -> Tile {
    let p = &PALETTES[k];
    let sub = if !small && p.inspired() { fr("after Cyberpunk", "d'après Cyberpunk") } else { "" };
    tile(p.name, sub, on, move |dc, r| unsafe {
        let c = &PALETTES[k].roles;
        fill(dc, r, c.bg, 0);
        let band = [c.surface, c.accent, c.accent, c.accent2, c.text];
        let w = (r.right - r.left) / band.len() as i32;
        for (i, col) in band.into_iter().enumerate() {
            let x = r.left + w * i as i32;
            fill(dc, RECT { left: x, top: r.bottom - dpx(dims().tile_pad) - sc(2), right: if i == band.len() - 1 { r.right } else { x + w }, bottom: r.bottom }, col, 0);
        }
    })
}

/// The per-element rows: one per element, and its own settings under it when unfolded.
fn element_rows(s: &Setup) -> Vec<Row> {
    let mut v = Vec::new();
    for &e in Element::ALL {
        let o = s.elements[e as usize];
        let l = theme::of(e);
        let open = OPEN.get() == Some(e);
        let set = o != Override::default();
        let hint = if set { format!("{} · {}{}", family_name(l.family), l.palette.name, if l.glass.is_some() { fr(" · glass", " · verre") } else { "" }) } else { like_rest().into() };
        let mut r = Row::new(element_name(e), Kind::Fold(open), move |_| OPEN.set(if open { None } else { Some(e) })).swatch(l.roles.accent).hint(hint).el(e);
        if set {
            r = r.btn(RESET, false, move || {
                report(theme::reset_element(e));
                i18n::style::reload();
            });
        }
        v.push(r);
        if !open {
            continue;
        }
        let n = e.name();
        let fams: Vec<(Option<Family>, String)> = std::iter::once((None, format!("{} ({})", like_rest(), family_name(s.family)))).chain(Family::ALL.iter().copied().map(|f| (Some(f), family_name(f).to_string()))).collect();
        v.push(choice(fr("Family", "Famille"), &fams, o.family, move |f| put(&format!("{n}.family"), f.map(Family::name))).el(e));
        let mut tiles = vec![tile(like_rest(), "", o.palette.is_none(), |dc, r| unsafe {
            let g = theme::global().roles;
            fill(dc, r, g.bg, 0);
            fill(dc, RECT { top: r.bottom - dpx(dims().tile_pad) - sc(2), ..r }, g.accent, 0);
        })];
        tiles.extend((0..PALETTES.len()).map(|k| palette_tile(k, o.palette == Some(k), true)));
        v.push(Row::new("", Kind::Tiles(tiles, dims().accent_cols, lpx(dims().accent_tile)), move |k| put(&format!("{n}.palette"), k.checked_sub(1).map(|k| PALETTES[k].id))).el(e));
        v.extend(color_rows(format!("{n}.accent"), fr("Accent", "Accent"), l.roles.accent, o.accent.is_some(), &ACCENTS, Some((l.roles.surface, accent_about(false))), Some(e)));
        let inherited = s.glass.unwrap_or(l.family.glass());
        let glass = [(None, format!("{} ({})", like_rest(), glass_word(inherited))), (Some(true), fr("On", "Oui").into()), (Some(false), fr("Off", "Non").into())];
        v.extend(color_rows(format!("{n}.accent2"), fr("Accent 2", "Accent 2"), l.roles.accent2, o.accent2.is_some(), &ACCENTS, Some((l.roles.surface, accent_about(true))), Some(e)));
        v.push(choice(fr("Glass", "Verre"), &glass, o.glass, move |g| put(&format!("{n}.glass"), g.map(|g| if g { "on" } else { "off" }))).el(e));
        v.push(strength(fr("Glass strength", "Force du verre"), format!("{n}.glass.strength"), o.glass_strength, l.glass.unwrap_or(theme::GLASS_STRENGTH)).el(e).unless(glass_off(l.glass.is_none())));

    }
    v
}

fn strength(label: &str, key: String, own: Option<u8>, now: u8) -> Row {
    typed_slider(label, key, (0, 100, 2), now as i32, |v| format!("{v} %"), |s| typed_number(s).map(|v| v.round() as i32), own.is_some())
        .hint(fr("More blur, then a milkier glass past the middle", "Plus de flou, puis un verre plus laiteux au-delà du milieu"))
}

/// The chip of a choice whose default the rest of the look gives.
fn like_rest() -> &'static str {
    fr("Like the rest", "Comme le reste")
}

fn glass_word(on: bool) -> &'static str {
    if on { fr("glass", "verre") } else { fr("opaque", "opaque") }
}

/// Why a glass strength does nothing: no glass there.
fn glass_off(off: bool) -> Option<&'static str> {
    off.then(|| fr("Only with the glass on", "Seulement avec le verre activé"))
}

fn family_row(s: &Setup) -> Row {
    let fams: Vec<Family> = Family::ALL.iter().copied().collect();
    let tiles = fams.iter().map(|&f| {
        let mut alt = s.clone();
        alt.family = f;
        let l = alt.look(None);
        tile(family_name(f), family_sub(f), f == s.family, move |dc, r| unsafe { family_art(dc, r, &l) })
    });
    Row::new("", Kind::Tiles(tiles.collect(), fams.len(), lpx(dims().family_tile)), move |k| put("family", Some(fams[k].name())))
}

fn palette_row(s: &Setup) -> Row {
    Row::new("", Kind::Tiles((0..PALETTES.len()).map(|k| palette_tile(k, k == s.palette, false)).collect(), dims().palette_cols, lpx(dims().palette_tile)), |k| put("palette", Some(PALETTES[k].id)))
}

/// The glass and its strength, the strength greyed while the glass is off.
fn glass_rows(s: &Setup) -> [Row; 2] {
    let glass = [(None, format!("{} ({})", like_family(), glass_word(s.family.glass()))), (Some(true), fr("On", "Oui").into()), (Some(false), fr("Off", "Non").into())];
    let mut r = choice(fr("Glass", "Verre"), &glass, s.glass, |g| put("glass", g.map(|g| if g { "on" } else { "off" })))
        .hint(fr("The wallpaper shows through, blurred, behind the bars and panels", "Le fond d'écran transparaît, flouté, derrière les barres et les volets"));
    (r.set, r.key) = (s.glass.is_some(), "glass".into());
    let g = theme::global();
    let strength = strength(fr("Glass strength", "Force du verre"), "glass.strength".into(), s.glass_strength, s.glass_strength.or(g.glass).unwrap_or(theme::GLASS_STRENGTH)).unless(glass_off(!s.glass.unwrap_or(s.family.glass())));
    [r, strength]
}

/// The chip of a choice whose default the family gives.
fn like_family() -> &'static str {
    fr("Like the family", "Comme la famille")
}

/// "Style and colors": the preview, family, palette, accents, glass, each element, the twelve roles.
pub(super) fn style_rows() -> Vec<Row> {
    let s = theme::setup();
    let g = theme::global();
    let mut v = vec![Row::new("", Kind::Preview, |_| {})];
    v.push(head(fr("Family", "Famille")));
    v.push(family_row(&s));
    v.push(head(fr("Palette", "Palette")));
    v.push(palette_row(&s));
    let mut accents = color_rows("role.accent".into(), fr("Accent", "Accent"), g.roles.accent, s.roles[6].is_some(), &ACCENTS, Some((g.roles.surface, accent_about(false))), None);
    accents.extend(color_rows("role.accent2".into(), fr("Accent 2", "Accent 2"), g.roles.accent2, s.roles[7].is_some(), &ACCENTS, Some((g.roles.surface, accent_about(true))), None));
    section(&mut v, fr("Accents", "Accents"), accents);
    section(&mut v, fr("Glass", "Verre"), glass_rows(&s).into());
    v.push(head(fr("Per element", "Par élément")));
    v.extend(element_rows(&s));
    v.push(Row {
        confirm: true,
        ..Row::new(fr("Clear the colors and the settings per element", "Effacer les couleurs et réglages par élément"), Kind::Danger, |_| {
            let mut s = (*theme::setup()).clone();
            (s.roles, s.elements) = Default::default();
            save(&s);
        })
    });
    v.push(head(fr("Advanced", "Avancé")));
    let adv = ADVANCED.get();
    v.push(Row::new(fr("Every color (12)", "Toutes les couleurs (12)"), Kind::Fold(adv), move |_| ADVANCED.set(!adv)).hint(fr("background, surfaces, lines, text, alerts, glow", "fond, surfaces, traits, texte, alertes, halo")));
    if adv {
        let names = [
            fr("Background", "Fond"), fr("Surface", "Surface"), fr("Raised surface", "Surface surélevée"), fr("Lines and borders", "Lignes et bordures"), fr("Text", "Texte"), fr("Secondary text", "Texte secondaire"),
            fr("Accent", "Accent"), fr("Accent 2", "Accent 2"), fr("Warning", "Alerte"), fr("Danger", "Danger"), fr("Success", "Succès"), fr("Glow", "Halo"),
        ];
        let r = g.roles;
        let now = [r.bg, r.surface, r.raised, r.line, r.text, r.dim, r.accent, r.accent2, r.warn, r.danger, r.ok, r.glow];
        for (i, name) in names.into_iter().enumerate() {
            v.extend(color_rows(format!("role.{}", theme::ROLES[i]), name, now[i], s.roles[i].is_some(), &[], None, None));
        }
    }
    v
}

/// The layouts offered whole, as look.txt keys.
const PRESETS: [(&str, &str, [(&str, &str); 6]); 6] = [
    ("Classic", "Classique", [("bar", "bottom"), ("rail", "left"), ("gauges", "top-right"), ("clock", "top-left"), ("player", "bottom-right"), ("actions", "bottom-left")]),
    ("Mirror", "Miroir", [("bar", "bottom"), ("rail", "right"), ("gauges", "top-left"), ("clock", "top-right"), ("player", "bottom-left"), ("actions", "bottom-right")]),
    ("Bridge", "Passerelle", [("bar", "top"), ("rail", "right"), ("gauges", "top-left"), ("clock", "top-right"), ("player", "bottom-left"), ("actions", "bottom-right")]),
    ("Side", "Latéral", [("bar", "left"), ("rail", "left"), ("gauges", "top-right"), ("clock", "top-right"), ("player", "bottom-right"), ("actions", "bottom-left")]),
    ("Operations", "Opérations", [("bar", "right"), ("rail", "left"), ("gauges", "top-left"), ("clock", "top-left"), ("player", "bottom-left"), ("actions", "bottom-right")]),
    ("Clean", "Épuré", [("bar", "bottom"), ("rail", "left"), ("gauges", "top-right"), ("clock", "bottom-right"), ("player", "top-left"), ("actions", "bottom-left")]),
];

/// `s` with preset `k`'s places.
fn preset(s: &Setup, k: usize) -> Setup {
    let mut s = s.clone();
    for (key, v) in PRESETS[k].2 {
        s.apply(&format!("layout.{key}"), Some(v));
    }
    s
}

/// "Layout": the preview, the presets, then each place on its own.
pub(super) fn layout_rows() -> Vec<Row> {
    use winrust_common::style::Side;
    use theme::{Corner, Edge, SecondBar};
    let l = theme::layout();
    let mut v = vec![Row::new("", Kind::Preview, |_| {})];
    v.push(head(fr("Presets", "Préréglages")));
    let tiles = (0..PRESETS.len()).map(|k| {
        let p = preset(&theme::setup(), k).layout;
        tile(fr(PRESETS[k].0, PRESETS[k].1), "", p == l, move |dc, r| unsafe { mini(dc, r, &p) })
    });
    v.push(Row::new("", Kind::Tiles(tiles.collect(), dims().preset_cols, lpx(dims().preset_tile)), |k| save(&preset(&theme::setup(), k))));
    let set = |key: &'static str| move |v: &'static str| put(&format!("layout.{key}"), Some(v));
    let opts = |o: &[(&'static str, &'static str, &'static str)]| -> Vec<(&'static str, String)> { o.iter().map(|&(v, en, f)| (v, fr(en, f).to_string())).collect() };
    let corners = opts(&[("top-left", "Top left", "Haut gauche"), ("top-right", "Top right", "Haut droite"), ("bottom-left", "Bottom left", "Bas gauche"), ("bottom-right", "Bottom right", "Bas droite")]);
    let sides = opts(&[("left", "Left", "Gauche"), ("right", "Right", "Droite")]);
    v.push(head(fr("Bars", "Barres")));
    v.push(choice(fr("Side of the bars", "Côté des barres"), &opts(&[("bottom", "Bottom", "Bas"), ("top", "Top", "Haut"), ("left", "Left", "Gauche"), ("right", "Right", "Droite")]), Side::name(l.bar), set("bar")));
    v.push(sub(fr("Other screens", "Autres écrans")));
    v.push(choice(fr("Status bar", "Barre d'état"), &opts(&[("full", "Full bar", "Barre complète"), ("compact", "Compact bar", "Barre compacte"), ("off", "None", "Rien")]), SecondBar::name(l.second_bar), set("second-bar")));
    v.push(toggle(fr("A dock on every screen", "Un dock sur chaque écran"), l.dock_every_screen, move || put("layout.dock-every-screen", Some(if l.dock_every_screen { "off" } else { "on" }))));
    v.push(head(fr("Widgets", "Widgets")));
    let right_column = !matches!(l.gauges, Corner::TopLeft | Corner::BottomLeft);
    // the shell keeps the rail off the widget column's side: it would cover the gauges' upper buttons
    let rail = choice(fr("Group rail", "Rail des groupes"), &sides, Edge::name(l.rail), set("rail"));
    v.push(if right_column { rail.hint(fr("Right only with the widget column on the left", "À droite seulement avec la colonne de widgets à gauche")) } else { rail });
    v.push(column_row(&l));
    v.push(choice(fr("Clock", "Horloge"), &corners, Corner::name(l.clock), set("clock")));
    v.push(choice(fr("Player", "Lecteur"), &corners, Corner::name(l.player), set("player")));
    v.push(choice(fr("Quick actions", "Actions rapides"), &corners, Corner::name(l.actions), set("actions")));
    v.push(head(fr("Spacing", "Espacement")));
    // stored as factors of the widgets' own distances, shown in px at the default scale
    let step = theme::of(Element::Actions).actions().step;
    for (key, en, f, about_en, about_fr, now, base) in [
        ("edge", "Distance from the screen's edge", "Distance au bord de l'écran", "Margin between the widgets and the screen's edge", "Marge entre les widgets et le bord de l'écran", l.edge, theme::WIDGET_SPACING),
        ("gap", "Gap between widgets and bars", "Écart entre widgets et barres", "Also between the dock and the status bar when they meet", "Aussi entre le dock et la barre d'état quand ils se touchent", l.gap, theme::WIDGET_SPACING),
        ("actions-gap", "Gap between quick actions", "Écart entre actions rapides", "", "", l.actions_gap, step),
    ] {
        let read = move |s: &str| typed_number(s).map(|v| (v / base * 100.0).round() as i32);
        let show = move |v: i32| shown(format!("{} px", num((v as f32 / 100.0 * base).round())));
        v.push(typed_slider(fr(en, f), format!("layout.{key}"), (0, 400, 25), (now * 100.0).round() as i32, show, read, now != 1.0).hint(fr(about_en, about_fr)));
    }
    v
}

/// The animations' speed, with ▷ to see it.
fn speed_row(speed: f32) -> Row {
    let read = |s: &str| typed_number(s).map(|v| (v * 100.0).round() as i32);
    typed_slider(fr("Animation speed", "Vitesse des animations"), "anim.speed".into(), (25, 400, 25), (speed * 100.0).round() as i32, |v| shown(format!("× {}", num(v as f32 / 100.0))), read, speed != 1.0)
        .btn(PLAY, false, || unsafe { play(PLAY_SET) })
}

fn column_row(l: &Layout) -> Row {
    use theme::Corner;
    let column = if matches!(l.gauges, Corner::TopLeft | Corner::BottomLeft) { "top-left" } else { "top-right" };
    let opts = [("top-left", fr("Left", "Gauche").to_string()), ("top-right", fr("Right", "Droite").to_string())];
    choice(fr("Widget column", "Colonne de widgets"), &opts, column, |v| put("layout.gauges", Some(v))).hint(fr("The gauges, and the clock above them", "Les jauges, et l'horloge au-dessus"))
}

/// A number as the window shows it: a decimal comma in French.
pub(super) fn shown(s: String) -> String {
    if lang!() == i18n::Lang::Fr { s.replace('.', ",") } else { s }
}

/// A number as look.txt and the fields show it: no float noise, no trailing zeros.
pub(super) fn num(v: f32) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A token's value with its unit.
fn tok_text(sp: &Spec, v: f32) -> String {
    match sp.unit {
        Unit::Px => shown(format!("{} px", num(v))),
        Unit::Ms => shown(format!("{} ms", num(v))),
        Unit::Alpha => shown(format!("{} %", num(v * 100.0))),
        Unit::Factor => shown(format!("× {}", num(v))),
        Unit::Id(_) => sp.text(v),
    }
}

/// A slider with its value typed in a field, `key` written as `write` gives it; marked, with ↺, when `own`.
fn typed_slider(label: &str, key: String, (min, max, step): (i32, i32, i32), now: i32, show: impl Fn(i32) -> String + 'static, read: impl Fn(&str) -> Option<i32> + 'static, own: bool) -> Row {
    let (k, typed, gone) = (key.clone(), key.clone(), key.clone());
    let text = show(now);
    let mut r = Row::new(label, Kind::Slider { min, max, step, v: now, show: Rc::new(show) }, move |v| put(&k, Some(&write(&k, v as i32))))
        .field(text, move |txt| match read(txt).map(|v| v.clamp(min, max)) {
            Some(v) => put(&typed, Some(&write(&typed, v))),
            None => ERR.set(format!("{}{txt}", fr("Not a value: ", "Pas une valeur : "))),
        });
    r.set = own;
    if own {
        r = r.btn(RESET, false, move || put(&gone, None));
    }
    r.key = key;
    r
}

/// A duration as the window shows it: ms, then seconds from one up.
fn ms_text(v: i32) -> String {
    if v >= 1000 { shown(format!("{} s", v as f32 / 1000.0)) } else { format!("{v} ms") }
}

/// What look.txt keeps for a slider's value `v`: the speed and the layout's spacing as factors, the rest as it is.
fn write(key: &str, v: i32) -> String {
    if key == "anim.speed" || key.starts_with("layout.") { num(v as f32 / 100.0) } else { v.to_string() }
}

/// A number typed in a field, a decimal comma or point.
fn typed_number(s: &str) -> Option<f32> {
    let n = s.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-')).collect::<String>().replace(',', ".");
    n.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// A value typed in a token's field: the number in it, an opacity in percent.
pub(super) fn typed_value(sp: &Spec, s: &str) -> Option<f32> {
    let v = typed_number(s)?;
    Some(sp.clamp(if matches!(sp.unit, Unit::Alpha) && (s.contains('%') || v > 1.0) { v / 100.0 } else { v }))
}

/// An opacity step of the shared scale, with its value.
fn alpha_step_label(id: &str) -> String {
    let (name, tok) = match id {
        "veil" => (fr("Faintest", "Très légère"), Tok::Veil),
        "glass" => (fr("Light", "Légère"), Tok::Glass),
        "plate" => (fr("Strong", "Marquée"), Tok::Plate),
        "solid" => (fr("Full", "Pleine"), Tok::Solid),
        _ => return variant_label(id),
    };
    format!("{name} {}", tok_text(theme::spec(tok), theme::global().get(tok)))
}

fn contour_name(id: &str) -> &'static str {
    match id {
        "line" => fr("Line", "Trait"),
        "brackets" => fr("Brackets", "Équerres"),
        "stepped" => fr("Stepped", "Paliers"),
        "bar" => fr("Neon tube", "Tube néon"),
        "halo" => fr("Halo", "Halo"),
        "outer-bevels" => fr("Outer bevels", "Biseaux extérieurs"),
        "outer-brackets" => fr("Outer brackets", "Équerres extérieures"),
        _ => fr("Windows' edge", "Bord de Windows"),
    }
}

fn variant_label(id: &str) -> String {
    match id {
        "plate" => fr("Floating plate", "Plaque flottante"),
        "strip" => fr("Band on the edge", "Bande au bord"),
        "line" => fr("Thin line", "Ligne fine"),
        "tiles" => fr("Separate tiles", "Tuiles séparées"),
        "center" => fr("Centered", "Au centre"),
        "left" => fr("Left", "À gauche"),
        "right" => fr("Right", "À droite"),
        "status-bar-outside" => fr("Status bar", "Barre d'état"),
        "dock-outside" => fr("Dock", "Dock"),
        "on" => fr("On", "Oui"),
        "off" => fr("Off", "Non"),
        "kanji" => fr("Kanji", "Kanji"),
        "katakana" => fr("Katakana", "Katakana"),
        "both" => fr("Both", "Les deux"),
        "light" => fr("Light", "Fine"),
        "regular" => fr("Regular", "Normale"),
        "stroke" => fr("Stroke", "Tracé"),
        "decode" => fr("Decode", "Décodage"),
        "strike" => fr("Strike", "Allumage"),
        "focus" => fr("Focus", "Mise au point"),
        "column" => fr("Column", "Colonne"),
        "row" => fr("Row", "Ligne"),
        "corner" => fr("Corner", "Coin"),
        "seal" => fr("Seal", "Sceau"),
        "watermark" => fr("Watermark", "Filigrane"),
        "inline" => fr("Inline", "En ligne"),
        "stacked" => fr("Above", "Au-dessus"),
        "tab" => fr("Tab", "Languette"),
        "beside" => fr("Beside", "À côté"),
        "rule" => fr("With a line", "Avec un trait"),
        "behind" => fr("Behind", "Derrière"),
        "glyph" => fr("Glyph", "Glyphe"),
        "auto" => fr("Default", "Par défaut"),
        "label" => fr("Smallest", "Très petite"),
        "body" => fr("Small", "Petite"),
        "title" => fr("Medium", "Moyenne"),
        "large" => fr("Large", "Grande"),
        "display" => fr("Larger", "Très grande"),
        "hero" => fr("Huge", "Immense"),
        "slice" => fr("Slice", "Tranche"),
        "edge" => fr("Line on the edge", "Trait au bord"),
        "bare" => fr("Script only", "Écriture seule"),
        _ => id,
    }
    .to_string()
}

/// A token's row, set apart for `e` when given: chips for a variant, else a slider with its value typed in a field;
/// marked, with ↺, when set.
pub(super) fn tok_row(e: Option<Element>, t: Tok) -> Row {
    let s = theme::setup();
    let sp = theme::spec(t);
    let key = theme::tok_name(e, t);
    let el = e.or(sp.element());
    let fam = el.map_or(s.family, |e| theme::of(e).family);
    let now = s.user(e, t).unwrap_or(sp.def[fam as usize]);
    let label = fr(sp.en, sp.fr);
    let k = key.clone();
    let mut r = if let Unit::Id(names) = sp.unit {
        // an accent's opacity names the shared steps, whose ids other settings use for their own variants
        let steps = std::ptr::eq(names, theme::SCRIPT_ALPHAS);
        let opts: Vec<(usize, String)> = names.iter().enumerate().map(|(i, n)| (i, if steps { alpha_step_label(n) } else { variant_label(n) })).collect();
        choice(label, &opts, now as usize, move |i| put(&k, Some(names[i])))
    } else {
        let at = |v: f32| sp.min + v * sp.step;
        let steps = ((sp.max - sp.min) / sp.step).round() as i32;
        let typed = key.clone();
        Row::new(label, Kind::Slider { min: 0, max: steps, step: 1, v: ((now - sp.min) / sp.step).round() as i32, show: Rc::new(move |i| tok_text(sp, at(i as f32))) }, move |i| put(&k, Some(&num(at(i as f32)))))
            .field(tok_text(sp, now), move |txt| match typed_value(sp, txt) {
                Some(v) => put(&typed, Some(&num(v))),
                None => ERR.set(format!("{}{txt}", fr("Not a value: ", "Pas une valeur : "))),
            })
    };
    r.set = s.own(e, t).is_some();
    if r.set {
        let k = key.clone();
        r = r.btn(RESET, false, move || put(&k, None));
    }
    r.el = el;
    r.key = key;
    let about = fr(sp.about_en, sp.about_fr);
    if !about.is_empty() {
        r = r.hint(about);
    }
    r.unless(why_off(&s, e, t))
}

/// Why token `t` does nothing for now, `e`'s own when given: the setting it waits for.
fn why_off(s: &Setup, e: Option<Element>, t: Tok) -> Option<&'static str> {
    use Tok::*;
    // each token as the element that reads it has it
    let pick = |t: Tok| theme::spec(t).element().map_or_else(theme::global, theme::of).pick(t);
    let script = |on: Tok| match (pick(Script), pick(on)) {
        ("off", _) => Some(fr("Only with the Japanese script on", "Seulement avec l'écriture japonaise activée")),
        (_, "off") => Some(fr("Only where the script is shown", "Seulement là où l'écriture s'affiche")),
        _ => None,
    };
    match t {
        DockSide => (pick(DockPlace) == "center").then(|| fr("When the dock sits left or right", "Quand le dock est à gauche ou à droite")),
        DockTileCut => (pick(DockSkin) != "tiles").then(|| fr("Only with separate tiles", "Seulement avec les tuiles séparées")),
        BarsOrder | BarsGap => (pick(DockPlace) != pick(BarPlace)).then(|| fr("When the dock and the status bar sit on the same side", "Quand le dock et la barre d'état sont du même côté")),
        DockMagnify => (s.motion(Element::Dock, Slot::DockHover).map(|m| m.variant) != Some("grow")).then(|| fr("Only with the \"Grow and glow\" tile hover, in Animations", "Seulement avec le survol « Grossissement et halo », dans Animations")),
        Arm => (theme::of(e.unwrap_or(Element::Dock)).family != Family::Netrunner).then(|| fr("Only in the Netrunner family", "Seulement en famille Netrunner")),
        ScriptWeight | ScriptMotion => script(Script),
        ScriptBootLayout | ScriptBootSize | ScriptBootAlpha | ScriptBootMotion => script(ScriptBoot),
        ScriptLockLayout | ScriptLockSize | ScriptLockAlpha | ScriptLockMotion => script(ScriptLock),
        StartScriptLayout | StartScriptSize | StartScriptAlpha | StartScriptMotion => script(StartScript),
        ClockScriptLayout | ClockScriptSize | ClockScriptAlpha | ClockScriptMotion => script(ClockScript),
        LogoScriptLayout => script(LogoScript),
        DockScriptLayout | DockScriptSize | DockScriptAlpha | DockScriptMotion => script(DockScript),
        _ => None,
    }
}

/// A caption, the rows of `toks`, and a reset of the ones set when there are some: in the caption, with their
/// count, or as a row under them without one.
fn group(v: &mut Vec<Row>, title: &str, toks: &[(Option<Element>, Tok)]) {
    section(v, title, toks.iter().map(|&(e, t)| tok_row(e, t)).collect());
}

/// `group` over rows already made: the reset takes back the look.txt keys of those set.
fn section(v: &mut Vec<Row>, title: &str, rows: Vec<Row>) {
    let set: Vec<String> = rows.iter().filter(|r| r.set).map(|r| r.key.clone()).collect();
    let n = set.len();
    let reset = move || {
        let mut s = (*theme::setup()).clone();
        for k in &set {
            s.apply(k, None);
        }
        save(&s);
    };
    let count = format!("{n} {}", if n > 1 { fr("changed", "modifiés") } else { fr("changed", "modifié") });
    match (title.is_empty(), n) {
        (false, 0) => v.extend(std::iter::once(head(title)).chain(rows)),
        (false, _) => v.extend(std::iter::once(head(title).hint(count).btn(RESET, false, reset)).chain(rows)),
        (true, 0) => v.extend(rows),
        (true, _) => v.extend(rows.into_iter().chain([Row::new(format!("{} ({n})", fr("Reset these settings", "Réinitialiser ces réglages")), Kind::Action, move |_| reset())])),
    }
}

/// "Essentials": the look, the sizes and the places most people change, each one control.
pub(super) fn essential_rows() -> Vec<Row> {
    use Tok::*;
    let s = theme::setup();
    let g = theme::global();
    let mut v = vec![head(fr("Family", "Famille")), family_row(&s), head(fr("Palette", "Palette")), palette_row(&s)];
    let mut look = color_rows("role.accent".into(), fr("Accent", "Accent"), g.roles.accent, s.roles[6].is_some(), &ACCENTS, Some((g.roles.surface, accent_about(false))), None);
    look.extend(glass_rows(&s));
    look.extend([Density, TypeScale, Roundness].map(|t| tok_row(None, t)));
    look.push(speed_row(s.anim.speed));
    section(&mut v, fr("Look", "Apparence"), look);
    group(&mut v, fr("Dock", "Dock"), &[(None, DockTile), (None, DockPlace)]);
    group(&mut v, fr("Status bar", "Barre d'état"), &[(None, BarHeight), (None, BarPlace)]);
    section(&mut v, fr("Widgets", "Widgets"), vec![tok_row(None, WidgetScale), column_row(&s.layout)]);
    group(&mut v, fr("Decoration", "Décor"), &[(None, Script)]);
    v
}

/// "Desktop": the widgets' size, each widget's own, and its own values of the shared scales.
pub(super) fn desk_rows() -> Vec<Row> {
    let mut v = Vec::new();
    group(&mut v, fr("All widgets", "Tous les widgets"), &[(None, Tok::WidgetScale)]);
    {
        use Tok::*;
        let accents = [
            Script, ScriptWeight, ScriptMotion,
            ScriptBoot, ScriptBootLayout, ScriptBootSize, ScriptBootAlpha, ScriptBootMotion,
            ScriptLock, ScriptLockLayout, ScriptLockSize, ScriptLockAlpha, ScriptLockMotion,
            StartScript, StartScriptLayout, StartScriptSize, StartScriptAlpha, StartScriptMotion,
            ClockScript, ClockScriptLayout, ClockScriptSize, ClockScriptAlpha, ClockScriptMotion,
            LogoScript, LogoScriptLayout,
            DockScript, DockScriptLayout, DockScriptSize, DockScriptAlpha, DockScriptMotion,
        ];
        group(&mut v, fr("Japanese script", "Écriture japonaise"), &accents.map(|t| (None, t)));
    }
    let widgets = [(Element::Clock, fr("Clock", "Horloge")), (Element::Gauges, fr("Gauges", "Jauges")), (Element::Rail, fr("Rail", "Rail")), (Element::Player, fr("Player", "Lecteur")), (Element::Actions, fr("Quick actions", "Actions rapides"))];
    // the bars' page folds with the first two bits
    for (i, (e, name)) in widgets.into_iter().enumerate() {
        section(&mut v, name, vec![Row { label: fr("Its size", "Sa taille").into(), hint: String::new(), ..tok_row(Some(e), Tok::WidgetScale) }]);
        if fold(&mut v, 1 << (i + 2), &format!("{}{}", fr("Fine-tuning: ", "Réglages fins : "), name.to_lowercase()), fr("Its own spacing, lines, opacity, text and timings, instead of the shared ones", "Ses propres espacements, traits, opacités, textes et durées, au lieu des communs")) {
            scale_groups(&mut v, Some(e), &theme::reads(e));
        }
    }
    v
}

/// The rows of shared tokens `toks`, set apart for `e` when given, under the standard's sub-sections in its order:
/// sizes, spacing, text, shapes and lines, opacity, motion; one reset for them all.
fn scale_groups(v: &mut Vec<Row>, e: Option<Element>, toks: &[Tok]) {
    let subs = [
        ("", fr("Sizes", "Dimensions")),
        ("space.", fr("Spacing in detail", "Détail des espacements")),
        ("type.", fr("Text", "Texte")),
        ("shape.", fr("Shapes and lines", "Formes et traits")),
        ("opacity.", fr("Opacity", "Opacités")),
        ("motion.", fr("Timings", "Durées")),
    ];
    let of = |t: Tok| {
        let k = theme::spec(t).key.replace("stroke.", "shape.");
        subs.iter().rposition(|(p, _)| k.starts_with(p)).unwrap_or(0)
    };
    let mut rows = Vec::new();
    for (i, (_, name)) in subs.iter().enumerate() {
        let mine: Vec<Row> = toks.iter().filter(|&&t| of(t) == i).map(|&t| tok_row(e, t)).collect();
        if !mine.is_empty() {
            rows.push(sub(name));
            rows.extend(mine);
        }
    }
    section(v, "", rows);
}

/// A fold, open when its bit is set in `FOLDS`.
fn fold(v: &mut Vec<Row>, bit: u32, label: &str, hint: &str) -> bool {
    let open = FOLDS.get() & bit != 0;
    v.push(Row::new(label, Kind::Fold(open), move |_| FOLDS.set(FOLDS.get() ^ bit)).hint(hint));
    open
}

/// The shared tokens the dock reads through its own look: what it may set apart from the other elements.
const DOCK_SHARED: [Tok; 16] = [Tok::Space1, Tok::Space2, Tok::Space3, Tok::Space4, Tok::Space5, Tok::Space6, Tok::Space7, Tok::Rule, Tok::Veil, Tok::Glass, Tok::Plate, Tok::Solid, Tok::Lift, Tok::Sweep, Tok::Press, Tok::Deploy];

/// "Dock and status bar": every token of the two bars, the dock's own values of the shared scales, and the scales.
pub(super) fn bar_rows() -> Vec<Row> {
    use Tok::*;
    let mut v = Vec::new();
    group(&mut v, fr("Dock", "Dock"), &[(None, DockTile), (None, DockIcon), (None, DockPad), (None, DockSkin), (None, DockTileCut), (None, DockLift), (None, DockPlace), (None, DockSide)]);
    if fold(&mut v, 1, fr("The dock's fine-tuning", "Réglages fins du dock"), fr("Its own spacing, lines, opacity and timings, instead of the shared ones", "Ses propres espacements, traits, opacités et durées, au lieu des communs")) {
        scale_groups(&mut v, Some(Element::Dock), &DOCK_SHARED);
    }
    group(&mut v, fr("Status bar", "Barre d'état"), &[(None, BarHeight), (None, BarLift), (None, BarSkin), (None, BarPlace), (None, BarSide)]);
    group(&mut v, fr("Both bars", "Les deux barres"), &[(None, BarsGap), (None, BarsOrder)]);
    section(&mut v, fr("Hiding", "Masquage"), super::hide_rows().into());
    v.push(head(fr("Fine-tuning", "Réglages fins")));
    if fold(&mut v, 2, fr("Spacing, corners, lines, opacity and text in detail", "Détail des espacements, coins, traits, opacités et textes"), fr("For every element; Overall spacing in Essentials moves them all", "Pour tous les éléments ; Espacement général, dans L'essentiel, les fait tous varier")) {
        // the timings are with the animations
        let toks: Vec<Tok> = Tok::ALL.iter().copied().filter(|&t| theme::spec(t).scope == theme::Scope::Shared && !theme::spec(t).key.starts_with("motion.")).collect();
        scale_groups(&mut v, None, &toks);
    }
    v
}

#[cfg(test)]
pub(super) fn unfold_all() {
    FOLDS.set(u32::MAX);
}

/// What keeps ▷ on `slot` from showing, as the shell decides it (`play_slot`): a game or a fullscreen app does for all.
fn where_seen(slot: Slot) -> Option<&'static str> {
    Some(match slot {
        Slot::Boot | Slot::Wake => fr("Plays on the desktop: windows over it hide it", "Se joue sur le bureau : les fenêtres posées dessus le cachent"),
        Slot::Wallpaper => fr("Plays on the desktop: not while windows hide 70% of the main screen", "Se joue sur le bureau : pas si des fenêtres cachent 70 % de l'écran principal"),
        Slot::Gauge => fr("Needs the gauges on the desktop, with less than 70% of the main screen hidden", "Demande les jauges sur le bureau et moins de 70 % de l'écran principal caché"),
        Slot::HoverSweep => fr("Needs the rail or the actions on the desktop, with less than 70% of the main screen hidden", "Demande le rail ou les actions sur le bureau et moins de 70 % de l'écran principal caché"),
        Slot::DockReveal => fr("Plays on the dock: needs a screen that no window fills", "Se joue sur le dock : demande un écran qu'aucune fenêtre ne remplit"),
        Slot::DockHover | Slot::DockPress | Slot::DockLaunch | Slot::DockAttention => fr("Plays on the dock: a window that fills the screen hides it", "Se joue sur le dock : une fenêtre qui remplit l'écran le cache"),
        Slot::WinOpen | Slot::WinClose | Slot::WinMinimize | Slot::WinMaximize => fr("Plays over the other programs' windows, never over a fullscreen game; ▷ plays it on the window in front", "Se joue sur les fenêtres des autres programmes, jamais sur un jeu en plein écran ; ▷ la joue sur la fenêtre au premier plan"),
        _ => return None,
    })
}

/// The border the other programs' windows draw on their own edge.
pub(super) fn contour_row() -> Row {
    let contours: Vec<(usize, String)> = theme::CONTOURS.iter().enumerate().map(|(i, &c)| (i, contour_name(c).to_string())).collect();
    let contour = theme::CONTOURS.iter().position(|&c| c == theme::setup().window_contour()).unwrap_or(0);
    choice(fr("Other programs' window contour", "Contour des fenêtres des autres programmes"), &contours, contour, |i| put("windows.contour", theme::CONTOURS.get(i).copied()))
        .hint(fr("Drawn by each window itself, around its edge; the window in front plays the focus on it", "Dessiné par chaque fenêtre elle-même, sur son bord ; celle au premier plan y joue la mise au point"))
}

/// "Animations": the default style, the speed, each animation picked by name, slowed down or turned off with ▷ to see
/// it, then the finer timings.
pub(super) fn anim_rows() -> Vec<Row> {
    use Tok::*;
    let s = theme::setup();
    let a = &s.anim;
    let mut v = vec![head(fr("Default animation style", "Style par défaut des animations"))];
    let sets: Vec<(Option<Family>, String)> = std::iter::once((None, fr("Each element's family", "Celle de chaque élément").to_string())).chain(Family::ALL.iter().copied().map(|f| (Some(f), family_name(f).to_string()))).collect();
    v.push(
        choice(fr("Style", "Style"), &sets, a.set, |f| put("anim.set", f.map(Family::name)))
            .hint(fr("For every animation left on its family's; ▷ plays them all", "Pour les animations restées sur celle de leur famille ; ▷ les joue toutes"))
            .btn(PLAY, false, || unsafe { play(PLAY_SET) }),
    );
    v.push(speed_row(a.speed));
    let follow = a.follow_windows;
    v.push(
        toggle(fr("Respect Windows' \"Show animations\"", "Suivre « Afficher les animations » de Windows"), follow, move || put("anim.windows", Some(if follow { "off" } else { "on" })))
            .hint(fr("Off in Windows' settings, ArasakaOS plays none either", "Désactivé dans les paramètres de Windows, ArasakaOS n'en joue aucune non plus")),
    );
    let module = s.window_module();
    v.push(
        toggle(fr("Animate and frame the other programs' windows", "Animer et habiller les fenêtres des autres programmes"), module, move || put("windows.module", Some(if module { "off" } else { "on" })))
            .hint(fr("Their real windows open, close, minimize and maximize in your style; never games. Off, running programs are let go at once", "Leurs vraies fenêtres s'ouvrent, se ferment, se réduisent et s'agrandissent dans votre style ; jamais les jeux. Désactivé, les programmes ouverts sont relâchés aussitôt")),
    );
    let glass = theme::window_glass();
    v.push(
        toggle(fr("Glass title bars", "Barres de titre en verre"), glass, move || put("windows.glass", Some(if glass { "off" } else { "on" })))
            .hint(fr("Windows' own blurred glass behind their title, in place of the frame's colour", "Le verre flouté de Windows derrière leur titre, à la place de la couleur du cadre")),
    );
    let own = s.window_buttons();
    v.push(
        toggle(fr("ArasakaOS title bar and buttons on the other programs", "Barre de titre et boutons ArasakaOS sur les autres programmes"), own, move || put("windows.buttons", Some(if own { "off" } else { "on" })))
            .hint(fr("Bar and buttons where Windows draws them, buttons where the Windows App SDK does; classic windows keep Windows' own with glass title bars. Programs that draw their own keep them", "La barre et les boutons là où Windows les dessine, les boutons là où le Windows App SDK les dessine ; avec les barres en verre, les fenêtres classiques gardent ceux de Windows. Les programmes qui dessinent les leurs les gardent")),
    );
    v.push(head(fr("Each animation", "Chaque animation")));
    let paces = [fr("Slow", "Lente"), fr("Normal", "Normale"), fr("Fast", "Rapide")];
    for (i, &slot) in Slot::ALL.iter().enumerate() {
        let p = a.slots[i];
        let key = format!("anim.{}", slot.name());
        let set = a.set.unwrap_or(theme::of(slot.element()).family);
        let own = if a.set.is_some() { fr("Default style", "Style par défaut") } else { fr("From my family", "De ma famille") };
        let names = slot.variants();
        let mut opts = vec![(0, format!("{own} ({})", variant_name(slot, slot.default_for(set))))];
        opts.extend(names.iter().enumerate().map(|(k, &n)| (k + 1, variant_name(slot, n))));
        let off = opts.len();
        opts.push((off, fr("None", "Aucune").into()));
        let cur = if p.off { off } else { p.variant.and_then(|w| names.iter().position(|&n| n == w)).map_or(0, |k| k + 1) };
        let k = key.clone();
        let mut r = choice(&slot_name(slot), &opts, cur, move |c| {
            put(&k, pick_text(chosen(p, names, c)).as_deref());
            if c != off {
                unsafe { play(i) };
            }
        });
        // the pace nearest the duration set, as the multipliers are spread: by ratio
        let dur = p.dur.unwrap_or(1.0);
        let lit = (0..DURS.len()).min_by(|&x, &y| (DURS[x] / dur).ln().abs().total_cmp(&(DURS[y] / dur).ln().abs())).unwrap_or(1);
        for (k, name) in paces.into_iter().enumerate() {
            let key = key.clone();
            r = r.btn(name, !p.off && k == lit, move || {
                let pick = SlotPick { dur: (DURS[k] != 1.0).then_some(DURS[k]), off: false, ..p };
                put(&key, pick_text(pick).as_deref());
            });
        }
        v.push(
            r.btn(PLAY, false, move || unsafe { play(i) })
                // every animation laid out alike, whether or not its name leaves room for the chips
                .below(),
        );
        if let Some(hint) = where_seen(slot) {
            let last = v.pop().expect("pushed above");
            v.push(last.hint(hint));
        }
        if slot == Slot::DockHover {
            v.push(tok_row(None, DockMagnify));
        }
    }
    v.push(head(fr("Timings", "Durées")));
    let d = theme::Animations::default();
    let read = |s: &str| typed_number(s).map(|v| v.round() as i32);
    let ms_row = |label: &str, key: &str, range: (i32, i32, i32), now: u32, def: u32| typed_slider(label, key.into(), range, now as i32, ms_text, read, now != def);
    v.push(ms_row(fr("Wake duration", "Durée du réveil"), "anim.wake-ms", theme::WAKE_MS, a.wake_ms, d.wake_ms));
    v.push(ms_row(fr("Wait before the dock comes out over an app", "Attente avant que le dock sorte sur une app"), "anim.reveal-delay", theme::REVEAL_DELAY_MS, a.reveal_delay_ms, d.reveal_delay_ms));
    v.push(ms_row(fr("Dock coming out", "Durée de la sortie du dock"), "anim.reveal", theme::REVEAL_MS, a.reveal_ms, d.reveal_ms));
    let pct = |s: &str| typed_number(s).map(|v| v.round() as i32);
    let hint = s.layout.reveal_hint;
    v.push(
        typed_slider(fr("Hidden dock's tab length", "Longueur de la languette du dock masqué"), "layout.reveal-hint".into(), theme::REVEAL_HINT, (hint * 100.0).round() as i32, |v| format!("{v} %"), pct, hint != Layout::default().reveal_hint)
            .hint(fr("The line left at the edge while an app covers the dock", "Le trait laissé au bord quand une app couvre le dock")),
    );
    if fold(&mut v, 1, fr("Each kind of movement", "Chaque type de mouvement"), fr("The base durations the animations above are made from", "Les durées de base dont sont faites les animations ci-dessus")) {
        let toks: Vec<Tok> = Tok::ALL.iter().copied().filter(|&t| theme::spec(t).scope == theme::Scope::Shared && theme::spec(t).key.starts_with("motion.")).collect();
        group(&mut v, "", &toks.iter().map(|&t| (None, t)).collect::<Vec<_>>());
    }
    v
}

/// "My styles": WinRust's saved looks (themes.txt), now holding the whole look.txt too.
pub(super) fn theme_rows() -> Vec<Row> {
    use i18n::style::{self as st, Theme};
    let list = looks().unwrap_or_else(|e| {
        ERR.set(format!("{}{e}", fr(t!("Не удалось прочитать сохранённые виды: ", "Could not read the saved styles: "), "Lecture des styles enregistrés impossible : ")));
        Vec::new()
    });
    let now = Theme::current("");
    let mut v = vec![head(fr(t!("Мои стили", "My styles"), "Mes styles"))];
    if list.is_empty() {
        v.push(Row::new(fr(t!("Пока пусто: настройте вид и сохраните", "None yet: set up a look and save it"), "Aucun pour l'instant : réglez un style puis enregistrez-le"), Kind::Note, |_| {}));
    }
    // by name: the file may have changed since this list was read
    for th in &list {
        let l = th.look.look(None);
        let same = (th.style, th.colors, th.opacity, &th.look) == (now.style, now.colors, now.opacity, &now.look);
        let name = th.name.clone();
        v.push(radio(th.name.clone(), same, move || match st::themes() {
            Ok(list) => {
                if let Some(t) = list.iter().find(|t| t.name == name) {
                    report(t.apply());
                    i18n::style::reload();
                }
            }
            Err(e) => report(Err(e)),
        }).swatch(l.roles.accent).hint(format!("{} · {}", family_name(l.family), l.palette.name)));
    }
    // Follow Windows: one saved style for the light app mode, one for the dark; a click takes the next one
    if !list.is_empty() {
        let names = st::windows_looks();
        v.push(head(t!("Как в Windows", "Follow Windows", ja: "Windows に合わせる", pt: "Seguir o Windows", zh: "跟随 Windows", fr: "Comme Windows")));
        for light in [true, false] {
            let label = if light { t!("Светлый", "Light", ja: "ライト", pt: "Claro", zh: "浅色", fr: "Clair") } else { t!("Тёмный", "Dark", ja: "ダーク", pt: "Escuro", zh: "深色", fr: "Sombre") };
            let cur = if light { &names.light } else { &names.dark };
            let hint = if cur.is_empty() { t!("Выбрать…", "Choose…", ja: "選択…", pt: "Escolher…", zh: "选择…", fr: "Choisir…").to_string() } else { cur.clone() };
            v.push(Row::new(label, Kind::Action, move |_| {
                let list = match st::themes() {
                    Ok(l) => l,
                    Err(e) => return report(Err(e)),
                };
                let mut names = st::windows_looks();
                let slot = if light { &mut names.light } else { &mut names.dark };
                let next = list.iter().position(|t| t.name == *slot).map_or(0, |i| (i + 1) % list.len().max(1));
                if let Some(t) = list.get(next) {
                    *slot = t.name.clone();
                    report(st::set_windows_looks(&names));
                    unsafe { relook(true) };
                }
            }).hint(hint));
        }
        if names != st::WindowsLooks::default() {
            v.push(Row::new(t!("Использовать постоянный вид", "Use the fixed look", ja: "固定の外観を使う", pt: "Usar aparência fixa", zh: "恢复固定外观", fr: "Garder un style fixe"), Kind::Action, |_| {
                report(st::set_windows_looks(&Default::default()));
                unsafe { relook(true) };
            }));
        }
    }
    v.push(head(fr(t!("Сохранить", "Save"), "Enregistrer")));
    let names: Vec<String> = list.iter().map(|t| t.name.clone()).collect();
    let default = next_name(&names, |n| if fr("", "fr").is_empty() { tf!("Шаблон {}", "Style {}", n) } else { format!("Style {n}") });
    let typed = NAME.with_borrow(|n| n.clone());
    let name = if typed.is_empty() { default } else { typed };
    let replaces = names.contains(&name);
    let shown = name.clone();
    let label = if replaces { fr(t!("Заменить сохранённый стиль", "Replace the saved style"), "Remplacer le style enregistré") } else { fr(t!("Сохранить то, что на экране, как", "Save what is on screen as"), "Enregistrer ce qui est à l'écran sous") };
    let keep = Rc::new(move || {
        // a list that could not be read is not written over: that would lose the other styles
        let mut list = match st::themes() {
            Ok(l) => l,
            Err(e) => return report(Err(e)),
        };
        upsert(&mut list, Theme::current(&name));
        report(st::save_themes(&list));
        NAME.take();
    });
    let button = keep.clone();
    v.push(Row::new(label, Kind::Action, move |_| keep()).btn(fr(t!("Сохранить", "Save"), "Enregistrer"), true, move || button()).field(shown, |s| NAME.set(s.to_string())));
    // a style travels as a share code or as a file of styles
    v.push(head(fr(t!("Переименовать и поделиться", "Rename and share"), "Renommer et partager")));
    for th in &list {
        let (old, code) = (th.name.clone(), th.share_code());
        let copy = move || {
            if !unsafe { crate::hist::set_text(WIN.get(), &code) } {
                ERR.set(fr(t!("Буфер обмена занят", "The clipboard is busy"), "Le presse-papiers est occupé").to_string());
            }
        };
        v.push(Row::new(th.name.clone(), Kind::Action, |_| {}).field(th.name.clone(), move |s| say(rename_style(&old, s))).btn(t!("Копировать код", "Copy code", ja: "コードをコピー", pt: "Copiar código", zh: "复制代码", fr: "Copier le code", tw: "複製代碼"), false, copy));
    }
    v.push(Row::new(t!("Вставить код вида", "Paste a look code", ja: "外観コードを貼り付け", pt: "Colar um código de aparência", zh: "粘贴外观代码", fr: "Coller un code de style", tw: "貼上外觀代碼"), Kind::Action, |_| {}).field(String::new(), |s| say(import_code(s))));
    v.push(Row::new(fr(t!("Экспортировать стили в файл", "Export the styles to a file"), "Exporter les styles dans un fichier"), Kind::Action, |_| say(unsafe { export_styles() })).hint("›"));
    v.push(Row::new(fr(t!("Импортировать стили из файла", "Import styles from a file"), "Importer des styles depuis un fichier"), Kind::Action, |_| say(unsafe { import_styles() })).hint("›"));
    if !list.is_empty() {
        v.push(head(fr(t!("Удалить стиль", "Delete a style"), "Supprimer un style")));
        for th in &list {
            let name = th.name.clone();
            let delete = move |_| match st::themes() {
                Ok(mut list) => {
                    if let Some(k) = list.iter().position(|t| t.name == name) {
                        list.remove(k);
                        report(st::save_themes(&list));
                        unsafe { relook(false) };
                    }
                }
                Err(e) => report(Err(e)),
            };
            v.push(Row { confirm: true, ..Row::new(th.name.clone(), Kind::Danger, delete).hint(family_name(th.look.family)) });
        }
    }
    v
}

/// A tile grid's gap, a tile's inner padding, where its sub starts under the picture and its name's line, px.
fn tile_steps() -> [i32; 4] {
    let d = dims();
    [d.tile_gap, d.tile_pad, d.tile_under, d.tile_line].map(dpx)
}

pub(super) fn tiles_h(tiles: &[Tile], cols: usize, th: i32) -> i32 {
    let rows = tiles.len().div_ceil(cols.max(1)) as i32;
    let gap = lpx(dims().tile_gap);
    rows * (tile_h(tiles, cols, th).0 + gap) - gap + lpx(dims().end)
}

/// A tile's height (logical px) grown for the lines of its longest name and sub, as wide as the grid was last painted,
/// and the height of its text under the picture, px.
fn tile_h(tiles: &[Tile], cols: usize, th: i32) -> (i32, i32) {
    unsafe {
        let [_, _, f_small, ..] = fonts();
        let dc = CreateCompatibleDC(null_mut());
        let old = SelectObject(dc, f_small);
        let [gap, ..] = tile_steps();
        let w = (GRID_W.get() - gap * (cols as i32 - 1)) / cols.max(1) as i32;
        let lh = text_size(dc, f_small, "Ag").1.max(1);
        let lines = |t: &str| {
            let mut r = RECT { left: 0, top: 0, right: (w - 2 * gap).max(1), bottom: 0 };
            DrawTextW(dc, wide(t).as_ptr(), -1, &mut r, DT_LEFT | DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX);
            r.bottom / lh
        };
        // every tile takes the lines of the longest, so the pictures keep one height
        let n = tiles.iter().map(|t| lines(&t.name).max(1) + lines(&t.sub)).max().unwrap_or(1);
        SelectObject(dc, old);
        DeleteDC(dc);
        let subs = tiles.iter().any(|t| !t.sub.is_empty());
        let [_, pad, under, line] = tile_steps();
        let text = if n > 1 { under + (n - 1) * lh + pad } else { line };
        let laid = if subs { dpx(dims().tile_text) } else { line };
        let grown = if GRID_W.get() > 0 { (text - laid).max(0) as f32 / SCALE.get() } else { 0.0 };
        (th + grown.ceil() as i32, text.max(laid))
    }
}

/// A grid of tiles: the picture, then the name and a smaller line under it.
pub(super) unsafe fn paint_tiles(dc: HDC, r: RECT, tiles: &[Tile], cols: usize, th: i32, hovered: impl Fn(usize) -> bool, mut hit: impl FnMut(RECT, usize)) {
    let p = pal();
    let d = dims();
    let [gap, pad, under, line] = tile_steps();
    let w = (r.right - r.left - gap * (cols as i32 - 1)) / cols as i32;
    let [_, _, f_small, f_head, f_glyph] = fonts();
    let room = w - 2 * gap;
    let long = |t: &str| text_size(dc, f_small, t).0 > room;
    let (th, text_h) = tile_h(tiles, cols, th);
    // one face for the whole grid: the caption's when every name fits in it and the tiles have room for it
    let face = if th < lpx(d.chip_min) || tiles.iter().any(|t| text_size(dc, f_head, &t.name).0 > room) { f_small } else { f_head };
    for (k, t) in tiles.iter().enumerate() {
        let (x, y) = (r.left + (w + gap) * (k % cols) as i32, r.top + (sc(th) + gap) * (k / cols) as i32);
        let lift = if hovered(k) && !t.on { sc(2) } else { 0 };
        let cell = RECT { left: x, top: y - lift, right: x + w, bottom: y + sc(th) - lift };
        fill(dc, cell, if t.on { p.accent } else if hovered(k) { mix(card(), p.accent, d.tile_hot) } else { mix(card(), p.text, d.tile_tint) }, CUT);
        let inner = RECT { left: cell.left + sc(2), top: cell.top + sc(2), right: cell.right - sc(2), bottom: cell.bottom - sc(2) };
        fill(dc, inner, mix(card(), p.bg, d.tile_ground), 0);
        let art = RECT { bottom: inner.bottom - text_h, ..inner };
        let saved = SaveDC(dc);
        IntersectClipRect(dc, art.left, art.top, art.right, art.bottom);
        (t.art)(dc, art);
        RestoreDC(dc, saved);
        // measured before the face goes in: measuring selects the small face
        let wraps = t.sub.is_empty() && long(&t.name);
        SelectObject(dc, face);
        let name = RECT { left: inner.left + pad, top: art.bottom, right: inner.right - pad, bottom: art.bottom + line };
        if wraps {
            // a name too long even in the small face takes the line a sub would
            SetTextColor(dc, if t.on { p.accent } else { p.text });
            let (mut r, w) = (RECT { bottom: inner.bottom, ..name }, wide(&t.name));
            DrawTextW(dc, w.as_ptr(), -1, &mut r, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX);
        } else {
            text(dc, &t.name, name, if t.on { p.accent } else { p.text }, DT_LEFT);
        }
        if !t.sub.is_empty() {
            SelectObject(dc, f_small);
            SetTextColor(dc, p.dim);
            let mut sub = RECT { left: inner.left + pad, top: art.bottom + under, right: inner.right - pad, bottom: inner.bottom };
            let w = wide(&t.sub);
            DrawTextW(dc, w.as_ptr(), -1, &mut sub, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX);
        }
        if t.on {
            SelectObject(dc, f_glyph);
            let (check, edge) = (dpx(d.tile_check), dpx(d.tile_gap) / 2);
            text(dc, "\u{E73E}", RECT { left: art.right - check, top: art.top + sc(2), right: art.right - edge, bottom: art.top + check - sc(2) }, p.accent, DT_RIGHT);
        }
        hit(cell, k);
    }
}

unsafe fn round(dc: HDC, r: RECT, c: u32, rad: i32) {
    let (b, pen) = (CreateSolidBrush(c), CreatePen(PS_NULL, 0, 0));
    let (ob, op) = (SelectObject(dc, b), SelectObject(dc, pen));
    RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, rad, rad);
    (SelectObject(dc, ob), SelectObject(dc, op));
    (DeleteObject(b), DeleteObject(pen));
}

fn inset(r: RECT, d: i32) -> RECT {
    RECT { left: r.left + d, top: r.top + d, right: r.right - d, bottom: r.bottom - d }
}

/// A panel in its family's shape, over `wall` (what glass lets through).
unsafe fn panel(dc: HDC, r: RECT, l: &Look, wall: u32) {
    let c = &l.roles;
    let [s1, _, s3, s4, s5, s6, ..] = l.spaces().map(dpx);
    let face = match l.glass {
        Some(g) => mix(c.surface, wall, theme::frost_sketch(g)),
        None => c.surface,
    };
    match l.family {
        Family::Netrunner => {
            fill(dc, r, c.line, 0);
            fill(dc, inset(r, 1), face, 0);
            let (a, t) = (s4, sc(1).max(1));
            for (x, y, dx, dy) in [(r.left, r.top, 1, 1), (r.right, r.bottom, -1, -1)] {
                let h = RECT { left: x.min(x + dx * a), top: y.min(y + dy * t), right: x.max(x + dx * a), bottom: y.max(y + dy * t) };
                let v = RECT { left: x.min(x + dx * t), top: y.min(y + dy * a), right: x.max(x + dx * t), bottom: y.max(y + dy * a) };
                (fill(dc, h, c.accent, 0), fill(dc, v, c.accent, 0));
            }
        }
        Family::NeonStreet => {
            let [halo, rim] = SKETCH.neon_halo;
            round(dc, inset(r, -(s1 + sc(1))), mix(wall, c.glow, halo), s6);
            round(dc, inset(r, -sc(1)), mix(wall, c.glow, rim), s5);
            round(dc, r, c.accent, s4 + s1);
            round(dc, inset(r, s1.max(2)), face, s4);
        }
        Family::Holo => {
            let face = mix(face, wall, SKETCH.holo_face);
            round(dc, r, mix(c.accent2, face, SKETCH.holo_rim), s4 + s1);
            round(dc, inset(r, 1), face, s4 + 1);
        }
        Family::Corpo => {
            winrust_common::look::chamfer(dc, r, c.line, s3);
            winrust_common::look::chamfer(dc, inset(r, 1), face, s3 - 1);
            fill(dc, RECT { left: r.left + s3, top: r.bottom - sc(2), right: r.left + s3 + s5 + s1, bottom: r.bottom - sc(1) }, c.accent, 0);
        }
    }
}

/// A family's tile: a panel with the time in it, over a dark wall.
unsafe fn family_art(dc: HDC, r: RECT, l: &Look) {
    let [s1, _, _, s4, s5, ..] = l.spaces().map(dpx);
    let wall = mix(l.roles.bg, l.roles.accent, SKETCH.wall);
    fill(dc, r, wall, 0);
    let pr = RECT { left: r.left + s5 + s1, top: r.top + s5, right: r.right - s5 - s1, bottom: r.bottom - s4 - s1 };
    panel(dc, pr, l, wall);
    SelectObject(dc, fonts()[1]);
    text(dc, "21:47", RECT { left: pr.left + s5, ..pr }, if l.family == Family::NeonStreet { mix(l.roles.accent, l.roles.text, SKETCH.neon_time) } else { l.roles.text }, DT_LEFT);
}

/// Where each element sits on a screen `r` with layout `l`; the first ones are always drawn, the rest only when picked.
fn places(l: &Layout, r: RECT) -> Vec<(Element, RECT)> {
    use theme::Corner::*;
    use winrust_common::style::Side;
    let k = &SKETCH;
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let (sw, sh) = (|f: f32| share(w, f), |f: f32| share(h, f));
    let m = (h / k.margin).max(2);
    let at = |x: i32, y: i32, cw: i32, ch: i32| RECT { left: x, top: y, right: x + cw, bottom: y + ch };
    let hz = matches!(l.bar, Side::Bottom | Side::Top);
    let bt = if hz { sh(k.bar_h) } else { sw(k.bar_v) };
    let mut v = Vec::new();
    let mut free = r;
    if hz {
        let y = if l.bar == Side::Bottom { r.bottom - m - bt } else { r.top + m };
        v.push((Element::Dock, at(r.left + (w - sw(k.dock_h)) / 2, y, sw(k.dock_h), bt)));
        v.push((Element::StatusBar, at(r.right - m - sw(k.status_h), y, sw(k.status_h), bt)));
        if l.bar == Side::Bottom { free.bottom = y } else { free.top = y + bt }
    } else {
        let x = if l.bar == Side::Left { r.left + m } else { r.right - m - bt };
        v.push((Element::Dock, at(x, r.top + (h - sh(k.dock_v)) / 2, bt, sh(k.dock_v))));
        v.push((Element::StatusBar, at(x, r.bottom - m - sh(k.status_v), bt, sh(k.status_v))));
        if l.bar == Side::Left { free.left = x + bt } else { free.right = x }
    }
    let (fw, fh) = (free.right - free.left, free.bottom - free.top);
    let (fx, fy) = (|f: f32| share(fw, f), |f: f32| share(fh, f));
    let corner = |c: theme::Corner, [cw, ch]: [f32; 2], down: i32| {
        let (cw, ch) = (sw(cw), sh(ch));
        let x = if matches!(c, TopLeft | BottomLeft) { free.left + m } else { free.right - m - cw };
        let y = if matches!(c, TopLeft | TopRight) { free.top + m + down } else { free.bottom - m - ch - down };
        at(x, y, cw, ch)
    };
    let clock = corner(l.clock, k.clock, 0);
    v.push((Element::Clock, clock));
    let below = if l.gauges == l.clock { clock.bottom - clock.top + m } else { 0 };
    v.push((Element::Gauges, corner(l.gauges, k.gauges, below)));
    let rw = sw(k.rail[0]);
    v.push((Element::Rail, at(if l.rail == theme::Edge::Left { free.left + m } else { free.right - m - rw }, free.top + fy(k.rail[1]), rw, fy(k.rail[2]))));
    v.push((Element::Player, corner(l.player, k.player, 0)));
    v.push((Element::Actions, corner(l.actions, k.actions, if l.actions == l.player { sh(k.player[1]) + m } else { 0 })));
    let frame = at(free.left + fx(k.frame[0]), free.top + fy(k.frame[1]), fx(k.frame[2]), fy(k.frame[3]));
    v.push((Element::Frame, frame));
    v.push((Element::Apps, RECT { top: frame.top + sh(k.caption), ..inset(frame, 2) }));
    v.push((Element::Menus, at(frame.right - fx(k.menu[0]), frame.top + fy(k.menu[1]), fx(k.menu[2]), fy(k.menu[3]))));
    v.push((Element::Toasts, at(free.right - m - sw(k.toast[0]) - rw - m, free.top + fy(k.toast[1]), sw(k.toast[0]), sh(k.toast[2]))));
    v.push((Element::Start, at(free.left + m, free.bottom - m - fy(k.start[1]), sw(k.start[0]), fy(k.start[1]))));
    v.push((Element::Flyouts, at(free.right - m - sw(k.flyout[0]), free.bottom - m - fy(k.flyout[1]), sw(k.flyout[0]), fy(k.flyout[1]))));
    v.push((Element::Osd, at(r.left + (w - sw(k.osd[0])) / 2, free.top + m * 2, sw(k.osd[0]), sh(k.osd[1]))));
    v.push((Element::AltTab, at(r.left + sw(k.alt_tab[0]), r.top + sh(k.alt_tab[1]), sw(k.alt_tab[2]), sh(k.alt_tab[3]))));
    v.push((Element::SecondBar, if hz { at(r.left + sw(k.second[0]), r.top + m, sw(k.second[1]), bt / 2) } else { at(r.left + m, r.top + m, sw(k.second[1]), sh(k.second[2])) }));
    v
}

/// The elements drawn even when no row points at them.
const ALWAYS: [Element; 11] = [Element::Dock, Element::StatusBar, Element::Clock, Element::Gauges, Element::Rail, Element::Player, Element::Actions, Element::Frame, Element::Apps, Element::Menus, Element::Toasts];

/// What the preview shows: look.txt, with the colour being dragged on the wheel already in.
fn preview_setup() -> Setup {
    let mut s = (*theme::setup()).clone();
    WHEEL.with_borrow(|w| {
        if let Some(w) = w.as_ref().filter(|w| w.held.is_some()) {
            s.apply(&w.key, Some(&theme::color_text(from_hsv(w.hsv))));
        }
    });
    s
}

/// A small desktop in the current look: each element with its own family, palette and glass; `spot` outlined.
pub(super) unsafe fn paint_preview(dc: HDC, r: RECT, spot: Option<Element>, font: HFONT) {
    let s = preview_setup();
    let g = s.look(None).roles;
    let k = &SKETCH;
    let [s1, s2, s3, s4, s5, s6, ..] = theme::global().spaces().map(dpx);
    let (half, row) = (s3 / 2, s5);
    let wall = mix(g.bg, g.accent, k.preview_wall);
    for i in 0..k.band_n {
        let y0 = r.top + (r.bottom - r.top) * i / k.band_n;
        let y1 = r.top + (r.bottom - r.top) * (i + 1) / k.band_n;
        fill(dc, RECT { top: y0, bottom: y1, ..r }, mix(mix(g.bg, g.accent, k.bands[0]), mix(g.bg, g.accent2, k.bands[1]), i as f32 / k.band_n as f32), 0);
    }
    SelectObject(dc, font);
    for (e, er) in places(&theme::layout(), r) {
        if !ALWAYS.contains(&e) && spot != Some(e) {
            continue;
        }
        let l = s.look(Some(e));
        let c = l.roles;
        if e == Element::Apps {
            fill(dc, er, c.bg, 0);
            let n = k.list_n - 2;
            for j in 0..n {
                let y = er.top + s3 + j * (s4 + s1 / 2);
                fill(dc, RECT { left: er.left + s4, top: y, right: er.left + (er.right - er.left) * (k.list_n - j) / (n * 2), bottom: y + half }, if j == 1 { c.accent } else { mix(c.bg, c.text, k.lines) }, 0);
            }
        } else {
            panel(dc, er, &l, wall);
        }
        let (x, y, w, h) = (er.left, er.top, er.right - er.left, er.bottom - er.top);
        let dim = mix(c.surface, c.text, k.dim);
        match e {
            Element::Clock => {
                text(dc, "21:47", RECT { left: x + s4, ..er }, c.text, DT_LEFT);
            }
            Element::Gauges => {
                let n = k.gauge_fills.len() as i32;
                for (j, &f) in k.gauge_fills.iter().enumerate() {
                    let gy = y + h * (j as i32 + 1) / (n + 1);
                    fill(dc, RECT { left: x + s4, top: gy, right: x + w - s4, bottom: gy + half }, mix(c.surface, c.text, k.tile_tint), 0);
                    fill(dc, RECT { left: x + s4, top: gy, right: x + s4 + share(w - s6, f), bottom: gy + half }, c.accent, 0);
                }
            }
            Element::Dock | Element::Rail | Element::Actions => {
                let n = if e == Element::Actions { k.action_n } else { k.tile_n };
                let horizontal = w > h;
                let d = share(if horizontal { h } else { w }, k.tile);
                for j in 0..n {
                    let (tx, ty) = if horizontal { (x + s4 + j * (d + s3), y + (h - d) / 2) } else { (x + (w - d) / 2, y + s4 + j * (d + s3)) };
                    if (horizontal && tx + d > x + w - s3) || (!horizontal && ty + d > y + h - s3) {
                        break;
                    }
                    fill(dc, RECT { left: tx, top: ty, right: tx + d, bottom: ty + d }, if j == 1 { mix(c.surface, c.accent, 0.5) } else { dim }, 0);
                }
            }
            Element::StatusBar | Element::SecondBar => {
                fill(dc, RECT { left: x + s4, top: y + h / 2 - sc(1), right: x + share(w, k.bar_line), bottom: y + h / 2 + sc(1) }, dim, 0);
                fill(dc, RECT { left: x + w - s5 - s1, top: y + h / 2 - half, right: x + w - s4, bottom: y + h / 2 + half }, c.accent, 0);
            }
            Element::Player => {
                fill(dc, RECT { left: x + s3, top: y + s2 + 1, right: x + s3 + h - s4 - s1, bottom: y + h - s2 - 1 }, c.accent2, 0);
                fill(dc, RECT { left: x + h + s2, top: y + h / 2 - s2, right: x + w - s4 - s1, bottom: y + h / 2 - s1 }, c.text, 0);
                fill(dc, RECT { left: x + h + s2, top: y + h / 2 + s1, right: x + share(w, k.player_line), bottom: y + h / 2 + s2 }, dim, 0);
            }
            Element::Frame => {
                fill(dc, RECT { left: x + s4, top: y + s3, right: x + s4 + s1, bottom: y + s5 + s1 }, c.accent, 0);
                fill(dc, RECT { left: x + s5 + s1, top: y + s4 + 1, right: x + share(w, k.frame_line), bottom: y + s4 + 1 + s1 }, dim, 0);
            }
            Element::Menus | Element::Start | Element::Flyouts | Element::AltTab | Element::Toasts | Element::Osd => {
                let rows = (h / row).clamp(1, k.list_n);
                for j in 0..rows {
                    let ry = y + s3 + j * row;
                    if j == 1 {
                        fill(dc, RECT { left: x + half, top: ry - half, right: x + w - half, bottom: ry + s3 + 1 }, mix(c.surface, c.accent, k.chosen), 0);
                        fill(dc, RECT { left: x + half, top: ry - half, right: x + half + s1, bottom: ry + s3 + 1 }, c.accent, 0);
                    }
                    fill(dc, RECT { left: x + s4 + 1, top: ry + sc(1), right: x + share(w, k.list_long - k.list_step * j as f32), bottom: ry + half }, if j == 0 { c.text } else { dim }, 0);
                }
            }
            _ => {}
        }
        if spot == Some(e) {
            let pen = CreatePen(PS_DOT, 1, g.text);
            let (op, ob) = (SelectObject(dc, pen), SelectObject(dc, GetStockObject(NULL_BRUSH)));
            let o = inset(er, -s2);
            Rectangle(dc, o.left, o.top, o.right, o.bottom);
            (SelectObject(dc, op), SelectObject(dc, ob));
            DeleteObject(pen);
            text(dc, element_name(e), RECT { left: o.left, top: o.top - s6, right: o.left + dpx(dims().field_max), bottom: o.top }, g.text, DT_LEFT);
        }
    }
    // between the clock's and the gauges' corners, clear of both
    text(dc, fr("LIVE PREVIEW", "APERÇU EN DIRECT"), RECT { top: r.top + s2, bottom: r.top + s6 + s2, ..r }, mix(g.bg, g.text, 0.5), DT_CENTER);
}

/// A layout preset's picture: the bars in accent, the widgets as blocks.
unsafe fn mini(dc: HDC, r: RECT, l: &Layout) {
    let g = theme::global().roles;
    let k = &SKETCH;
    fill(dc, r, mix(g.bg, g.accent, k.mini_wall), 0);
    for (e, er) in places(l, inset(r, dpx(theme::global().get(Tok::Space2)))) {
        if matches!(e, Element::Dock | Element::StatusBar) {
            fill(dc, er, if e == Element::Dock { g.accent } else { mix(g.bg, g.text, 0.5) }, 0);
        } else if matches!(e, Element::Clock | Element::Gauges | Element::Rail | Element::Player | Element::Actions) {
            fill(dc, er, mix(g.bg, g.text, if e == Element::Clock { k.mini_clock } else { k.mini_widget }), 0);
        }
    }
}

/// The wheel's square and ring: hue around, saturation across, value down.
fn geometry(r: RECT) -> (i32, i32, i32, i32, RECT) {
    let d = (r.bottom - r.top).min(dpx(dims().wheel));
    let (cx, cy) = (r.left + d / 2, r.top + d / 2);
    let ring = dpx(dims().ring);
    let q = ((d / 2 - ring - dpx(apps().get(Tok::Space3))) as f32 * std::f32::consts::SQRT_2) as i32;
    (d, cx, cy, ring, RECT { left: cx - q / 2, top: cy - q / 2, right: cx + q / 2, bottom: cy + q / 2 })
}

pub(super) unsafe fn paint_wheel(dc: HDC, r: RECT, now: u32, bg: u32, font: HFONT) {
    let [h, s, v] = WHEEL.with_borrow(|w| w.as_ref().map_or(hsv(now), |w| w.hsv));
    let (d, cx, cy, ring, sq) = geometry(r);
    let key = (d, h.to_bits(), bg);
    DISC.with_borrow_mut(|cache| {
        if cache.as_ref().is_none_or(|c| c.0 != key) {
            let bgx = bgr(bg);
            let px = (0..d * d)
                .map(|i| {
                    let (x, y) = (i % d, i / d);
                    let (dx, dy) = ((x - d / 2) as f32, (y - d / 2) as f32);
                    let rad = (dx * dx + dy * dy).sqrt();
                    let (qx, qy) = (x + r.left - sq.left, y + r.top - sq.top);
                    let c = if rad <= (d / 2) as f32 && rad >= (d / 2 - ring) as f32 {
                        from_hsv([(-dy).atan2(dx).to_degrees().rem_euclid(360.0), 1.0, 1.0])
                    } else if qx >= 0 && qy >= 0 && qx < sq.right - sq.left && qy < sq.bottom - sq.top {
                        from_hsv([h, qx as f32 / (sq.right - sq.left) as f32, 1.0 - qy as f32 / (sq.bottom - sq.top) as f32])
                    } else {
                        return bgx;
                    };
                    bgr(c)
                })
                .collect();
            *cache = Some((key, px));
        }
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: d, biHeight: -d, biPlanes: 1, biBitCount: 32, ..zeroed() };
        SetDIBitsToDevice(dc, r.left, r.top, d as u32, d as u32, 0, 0, 0, d as u32, cache.as_ref().unwrap().1.as_ptr() as _, &bi, DIB_RGB_COLORS);
    });
    let knob = |x: i32, y: i32| {
        let o = SelectObject(dc, GetStockObject(NULL_BRUSH));
        let k3 = dpx(apps().get(Tok::Space3));
        for (c, k) in [(INK[0], k3 + sc(1)), (INK[1], k3)] {
            let pen = CreatePen(PS_SOLID, sc(2).max(2), c);
            let op = SelectObject(dc, pen);
            Ellipse(dc, x - k, y - k, x + k, y + k);
            SelectObject(dc, op);
            DeleteObject(pen);
        }
        SelectObject(dc, o);
    };
    let a = h.to_radians();
    let rr_ = (d / 2 - ring / 2) as f32;
    knob(cx + (a.cos() * rr_) as i32, cy - (a.sin() * rr_) as i32);
    knob(sq.left + ((sq.right - sq.left) as f32 * s) as i32, sq.top + ((sq.bottom - sq.top) as f32 * (1.0 - v)) as i32);
    // before and after, the code and how text reads on it
    let p = pal();
    let after = from_hsv([h, s, v]);
    let dm = dims();
    let [_, _, _, s4, s5, _, s7, _] = apps().spaces().map(dpx);
    let x = r.left + d + s7;
    SelectObject(dc, font);
    let cmp = RECT { left: x, top: r.top + s4, right: (x + dpx(dm.compare_w)).min(r.right), bottom: r.top + s4 + dpx(dm.compare_h) };
    let mid = (cmp.left + cmp.right) / 2;
    fill(dc, RECT { right: mid, ..cmp }, now, 0);
    fill(dc, RECT { left: mid, ..cmp }, after, 0);
    let on = |c: u32| if theme::contrast(c, INK[0]) >= theme::contrast(c, INK[1]) { INK[0] } else { INK[1] };
    text(dc, fr("before", "avant"), RECT { left: cmp.left + s4, right: mid, ..cmp }, on(now), DT_LEFT);
    text(dc, fr("after", "après"), RECT { left: mid + s4, ..cmp }, on(after), DT_LEFT);
    let surface = theme::global().roles.surface;
    let lines = [format!("#{}", theme::color_text(after)), format!("{} {}", fr("Text in it on the surface:", "Texte dans cette couleur sur la surface :"), grade(after, surface)), fr("Drag the ring and the square; the look changes on release.", "Glissez sur l'anneau et le carré ; le style change au relâchement.").into()];
    for (k, l) in lines.iter().enumerate() {
        let y = cmp.bottom + s5 + k as i32 * dpx(dm.line_h);
        text(dc, l, RECT { left: x, top: y, right: r.right, bottom: y + dpx(dm.line_h) - sc(2) }, if k == 0 { p.text } else { p.dim }, DT_LEFT);
    }
}

/// The pointer went down on the wheel of row `row`: true when it is on the ring or the square, which then follow it.
pub(super) fn wheel_press(row: usize, x: i32, y: i32, r: RECT) -> bool {
    let (d, cx, cy, ring, sq) = geometry(r);
    let rad = (((x - cx) * (x - cx) + (y - cy) * (y - cy)) as f32).sqrt();
    let slack = dpx(apps().get(Tok::Space2));
    let part = if rad >= (d / 2 - ring - slack) as f32 && rad <= (d / 2 + slack) as f32 {
        Part::Hue
    } else if x >= sq.left && x < sq.right && y >= sq.top && y < sq.bottom {
        Part::Shade
    } else {
        return false;
    };
    let ok = WHEEL.with_borrow_mut(|w| w.as_mut().map(|w| w.held = Some((row, part))).is_some());
    ok && {
        wheel_move(x, y, r);
        true
    }
}

pub(super) fn wheel_move(x: i32, y: i32, r: RECT) {
    let (_, cx, cy, _, sq) = geometry(r);
    WHEEL.with_borrow_mut(|w| {
        let Some(w) = w.as_mut() else { return };
        match w.held.map(|h| h.1) {
            Some(Part::Hue) => w.hsv[0] = ((cy - y) as f32).atan2((x - cx) as f32).to_degrees().rem_euclid(360.0),
            Some(Part::Shade) => {
                w.hsv[1] = ((x - sq.left) as f32 / (sq.right - sq.left) as f32).clamp(0.0, 1.0);
                w.hsv[2] = 1.0 - ((y - sq.top) as f32 / (sq.bottom - sq.top) as f32).clamp(0.0, 1.0);
            }
            None => {}
        }
    });
}

/// The row of the wheel being dragged.
pub(super) fn wheel_held() -> Option<usize> {
    WHEEL.with_borrow(|w| w.as_ref()?.held.map(|h| h.0))
}

/// The drag ends: its row and the colour picked.
pub(super) fn wheel_release() -> Option<(usize, u32)> {
    WHEEL.with_borrow_mut(|w| {
        let w = w.as_mut()?;
        let (row, _) = w.held.take()?;
        Some((row, from_hsv(w.hsv)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// What the ▷ and the chips asked the shell to play.
        pub(super) static PLAYED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    }

    #[test]
    fn a_chip_writes_its_pick_and_plays_it_once() {
        let file = winrust_common::env_dir("ProgramData").unwrap().join("WinRust").join("look.txt");
        for (i, &slot) in Slot::ALL.iter().enumerate() {
            let key = format!("anim.{}=", slot.name());
            let names = slot.variants();
            for c in 0..=names.len() + 1 {
                let row = anim_rows().into_iter().find(|r| r.label == slot_name(slot)).unwrap();
                PLAYED.take();
                (row.act)(c);
                let line = std::fs::read_to_string(&file).unwrap().lines().find_map(|l| l.strip_prefix(&key)).map(str::to_string);
                let (want, played) = match c {
                    0 => (None, vec![i]),
                    c if c <= names.len() => (Some(format!(":{}:", names[c - 1])), vec![i]),
                    _ => (Some("off".into()), vec![]),
                };
                assert_eq!((line, PLAYED.take()), (want, played), "{slot:?} chip {c}");
            }
            let row = anim_rows().into_iter().find(|r| r.label == slot_name(slot)).unwrap();
            (row.btns.last().unwrap().act)();
            assert_eq!(PLAYED.take(), [i], "{slot:?} ▷");
            (row.act)(0);
        }
    }

    #[test]
    fn every_choice_of_every_animation_is_what_plays() {
        let from = [SlotPick::default(), SlotPick { off: true, ..SlotPick::default() }, SlotPick { dur: Some(2.0), ..SlotPick::default() }];
        for &slot in Slot::ALL {
            let names = slot.variants();
            for was in from {
                for c in 0..=names.len() + 1 {
                    let p = chosen(was, names, c);
                    let mut s = theme::Setup::default();
                    assert!(s.apply(&format!("anim.{}", slot.name()), pick_text(p).as_deref()), "{slot:?} {c}");
                    let s = theme::Setup::parse(&s.text('\n'));
                    let plays = s.motion(slot.element(), slot);
                    match c {
                        0 => assert_eq!(plays.map(|m| m.variant), Some(slot.default_for(s.family)), "{slot:?}: its family's"),
                        c if c <= names.len() => assert_eq!(plays.map(|m| m.variant), Some(names[c - 1]), "{slot:?} {was:?} -> {c}"),
                        _ => assert_eq!(plays, None, "{slot:?}: None"),
                    }
                }
            }
        }
    }

    #[test]
    fn an_effect_picked_after_none_plays_at_the_normal_pace() {
        let names = Slot::MenuOpen.variants();
        let off = chosen(SlotPick { dur: Some(0.5), ..SlotPick::default() }, names, names.len() + 1);
        assert!(off.off);
        assert_eq!(chosen(off, names, 2), SlotPick { off: false, variant: Some(names[1]), dur: None });
        assert_eq!(chosen(off, names, 0), SlotPick::default(), "back to its family's");
    }

    #[test]
    fn hex_codes_parse_in_every_usual_form() {
        assert_eq!(parse_hex("#E0142F"), Some(rgb(0xE0, 0x14, 0x2F)));
        assert_eq!(parse_hex(" e0142f "), Some(rgb(0xE0, 0x14, 0x2F)));
        assert_eq!(parse_hex("#F0A"), Some(rgb(0xFF, 0x00, 0xAA)));
        for bad in ["", "#12345", "GG0000", "#1234567", "12 345"] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
        assert_eq!(theme::color_text(rgb(0xE0, 0x14, 0x2F)), "E0142F");
    }

    #[test]
    fn colours_survive_the_wheel() {
        for c in [rgb(0xE0, 0x14, 0x2F), rgb(0, 0, 0), rgb(255, 255, 255), rgb(0x20, 0xD6, 0xF0), rgb(0x80, 0x80, 0x80), rgb(0xFC, 0xEE, 0x0A)] {
            assert_eq!(from_hsv(hsv(c)), c, "{:06X}", c);
        }
        assert_eq!(from_hsv([120.0, 1.0, 1.0]), rgb(0, 255, 0));
    }

    #[test]
    fn contrast_is_graded_like_wcag() {
        assert_eq!(grade(rgb(255, 255, 255), rgb(0, 0, 0)), "readable");
        assert_eq!(grade(rgb(0x76, 0x76, 0x76), rgb(255, 255, 255)), "readable");
        assert_eq!(grade(rgb(0x90, 0x90, 0x90), rgb(255, 255, 255)), "readable when large");
        assert_eq!(grade(rgb(0xC0, 0xC0, 0xC0), rgb(255, 255, 255)), "hard to read");
    }

    #[test]
    fn saving_a_style_replaces_the_one_of_the_same_name() {
        let t = |n: &str, opacity: u8| i18n::style::Theme { name: n.into(), style: i18n::style::Style::Normal, colors: [u32::MAX; 7], opacity, look: Setup::default() };
        let mut list = vec![t("A", 100), t("B", 100)];
        upsert(&mut list, t("B", 70));
        upsert(&mut list, t("C", 55));
        assert_eq!(list.iter().map(|t| (t.name.as_str(), t.opacity)).collect::<Vec<_>>(), [("A", 100), ("B", 70), ("C", 55)]);
        let names = ["Style 1".to_string(), "Style 3".to_string()];
        assert_eq!(next_name(&names, |n| format!("Style {n}")), "Style 2");
        assert_eq!(next_name(&[], |n| format!("Style {n}")), "Style 1");
    }

    #[test]
    fn a_slot_pick_is_written_as_look_txt_reads_it() {
        let slot = Slot::MenuOpen;
        let lens = slot.variants().last().copied();
        assert_eq!(pick_text(SlotPick { off: true, ..SlotPick::default() }).as_deref(), Some("off"));
        assert_eq!(pick_text(SlotPick::default()), None);
        assert_eq!(pick_text(SlotPick { variant: lens, dur: Some(1.5), off: false }), Some(format!(":{}:1.5", lens.unwrap())));
        assert_eq!(pick_text(SlotPick { dur: Some(DURS[2]), ..SlotPick::default() }).as_deref(), Some("::0.667"));
        let mut s = Setup::default();
        let p = SlotPick { variant: lens, dur: Some(DURS[0]), off: false };
        assert!(s.apply(&format!("anim.{}", slot.name()), Some(&pick_text(p).unwrap())));
        assert_eq!(s.anim.slots[slot as usize], p);
    }

    #[test]
    fn presets_put_everything_in_its_place() {
        let mut base = Setup::default();
        base.layout.edge = 2.0;
        assert_eq!(preset(&base, 0).layout, base.layout, "Classic is the default layout");
        let ops = preset(&base, 4).layout;
        assert_eq!((ops.bar, ops.rail, ops.clock, ops.actions, ops.edge), (winrust_common::style::Side::Right, theme::Edge::Left, theme::Corner::TopLeft, theme::Corner::BottomRight, 2.0));
        for k in 0..PRESETS.len() {
            assert!(PRESETS[k].2.iter().all(|(key, v)| Setup::default().apply(&format!("layout.{key}"), Some(v))), "preset {k} is all look.txt keys");
            let l = preset(&base, k).layout;
            assert!(l.rail == theme::Edge::Left || matches!(l.gauges, theme::Corner::TopLeft | theme::Corner::BottomLeft), "preset {k}: the rail right of the widget column");
        }
    }

    #[test]
    fn every_element_has_a_place_on_the_preview() {
        let r = RECT { left: 0, top: 0, right: 640, bottom: 200 };
        let p = places(&Layout::default(), r);
        for &e in Element::ALL {
            let (_, er) = p.iter().find(|p| p.0 == e).unwrap_or_else(|| panic!("{e:?}"));
            assert!(er.left >= r.left && er.right <= r.right && er.top >= r.top && er.bottom <= r.bottom && er.right > er.left, "{e:?}");
        }
    }
}
