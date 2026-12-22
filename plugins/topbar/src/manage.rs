//! The settings pages that manage arasaka-shell's own files, so that nobody has to open its folder: the app groups of
//! the rail with their apps, the quick actions of the desktop, and the icon chosen for each of them.
use super::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use winrust_common::{actions, groups};

pub(super) const GROUPS: usize = 10;
pub(super) const ACTIONS: usize = 11;

#[derive(Clone)]
enum Page {
    Root,
    Group(PathBuf),
    /// An entry of a group: the group's folder, the entry's file.
    App(PathBuf, PathBuf),
    /// The installed apps offered to a group: the group's folder and the search typed.
    Add(PathBuf, String),
    Action(PathBuf),
    /// The icon of an element, by its key in icons.json, and the page to go back to.
    Icon(String, Box<Page>),
}

/// What the pages show, read once until the next refresh: the settings window paints often.
struct Data {
    /// Every group, the hidden ones included, with the entries the rail shows; "#" last.
    groups: Vec<groups::Group>,
    /// Every group folder in order, hidden ones included.
    folders: Vec<(String, PathBuf)>,
    hidden: Vec<String>,
    icons: Vec<(String, String)>,
    actions: Vec<PathBuf>,
    /// The wallpaper button's action: it moves like the others but stays.
    wallpaper: Option<PathBuf>,
}

thread_local! {
    static PAGE: RefCell<Page> = const { RefCell::new(Page::Root) };
    static DATA: RefCell<Option<Rc<Data>>> = const { RefCell::new(None) };
    /// The Start menu's apps, (name, target), and when they were read: kept to show at once when the add page opens again.
    static INSTALLED: RefCell<Option<(Rc<Vec<(String, String)>>, std::time::Instant)>> = const { RefCell::new(None) };
    static READING: Cell<bool> = const { Cell::new(false) };
    /// The pictures of icon choices by size and choice, drawn once while a page is open.
    static THUMBS: RefCell<HashMap<(u32, String), Option<Rc<[u8]>>>> = RefCell::new(HashMap::new());
}

fn data() -> Rc<Data> {
    DATA.with_borrow_mut(|d| {
        d.get_or_insert_with(|| {
            let apps = groups::apps();
            // read only: the shell makes the wallpaper button in its own language, and the tests here run in Russian
            let actions = actions::list(&actions::folder());
            let wallpaper = actions::wallpaper(&actions);
            Rc::new(Data { groups: groups::read_all(), folders: groups::folders(), hidden: groups::hidden_groups(&apps), icons: groups::icons(&apps), actions, wallpaper })
        })
        .clone()
    })
}

/// Drops what was read: the files may have changed.
pub(super) fn forget() {
    DATA.set(None);
}

/// Back to the first page of a section.
pub(super) fn reset() {
    leave();
    PAGE.set(Page::Root);
}

/// Drops what only the page left was holding.
fn leave() {
    THUMBS.with_borrow_mut(HashMap::clear);
}

/// The add page opened from another page reads the apps again when its list is older than 30 s.
fn reread(from: &Page, to: &Page, age: Option<std::time::Duration>) -> bool {
    matches!(to, Page::Add(..)) && !matches!(from, Page::Add(..)) && age.is_some_and(|a| a.as_secs() >= 30)
}

/// Opens another page, at its top.
fn go(p: Page) {
    let age = INSTALLED.with_borrow(|i| i.as_ref().map(|i| i.1.elapsed()));
    if PAGE.with_borrow(|from| reread(from, &p, age)) {
        read_installed();
    }
    leave();
    PAGE.set(p);
    (SCROLL.set(0), FOCUS.set(None), ARMED.set(None));
}

fn back(p: Page) -> Row {
    Row::new(fr(t!("← Назад", "← Back"), "← Retour"), Kind::Action, move |_| go(p.clone()))
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The shell reads its groups, quick actions and icons again.
fn tell_shell(r: std::io::Result<()>) {
    if r.is_ok() {
        groups::tell_changed();
    }
    report(r);
}

pub(super) fn rows(s: usize) -> Vec<Row> {
    let page = PAGE.with_borrow(Page::clone);
    match (s, page) {
        (_, Page::Icon(key, from)) => icon_rows(&key, *from),
        (GROUPS, Page::Group(dir)) => group_rows(&dir),
        (GROUPS, Page::App(dir, path)) => app_rows(&dir, &path),
        (GROUPS, Page::Add(dir, query)) => add_rows(&dir, &query),
        (ACTIONS, Page::Action(path)) => action_rows(&path),
        (GROUPS, _) => groups_rows(),
        _ => actions_rows(),
    }
}

fn groups_rows() -> Vec<Row> {
    let d = data();
    let mut v = vec![head(fr(t!("Группы на рельсе", "Groups on the rail"), "Groupes du rail"))];
    for (label, dir) in &d.folders {
        let hidden = d.hidden.iter().any(|h| Path::new(h) == dir.as_path());
        let count = d.groups.iter().find(|g| g.dir == *dir).map_or(0, |g| g.items.len());
        let apps = format!("{count} {}", fr(t!("прил.", "apps"), "applis"));
        let hint = if hidden { format!("{}, {apps}", fr(t!("скрыта", "hidden"), "masqué")) } else { apps };
        let dir = dir.clone();
        v.push(Row::new(label.clone(), Kind::Action, move |_| go(Page::Group(dir.clone()))).hint(hint));
    }
    let other = groups::apps();
    let count = d.groups.last().map_or(0, |g| g.items.len());
    v.push(Row::new(fr(t!("# Остальные: рабочий стол и без группы", "# Others: the Desktop and ungrouped"), "# Autres : le Bureau et hors groupe"), Kind::Action, move |_| go(Page::Group(other.clone()))).hint(format!("{count} {}", fr(t!("прил.", "apps"), "applis"))));
    v.push(head(""));
    v.push(Row::new(fr(t!("Новая группа…", "New group…"), "Nouveau groupe…"), Kind::Action, |_| {
        if let Some(name) = unsafe { ask(fr(t!("Новая группа", "New group"), "Nouveau groupe"), "") } {
            tell_shell(groups::create_group(&groups::apps(), &name).map(drop));
        }
    }));
    v
}

/// Where the Start menu keeps the apps of every user: where the file picker opens to add one.
fn start_menu() -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramData").unwrap_or_default()).join(r"Microsoft\Windows\Start Menu\Programs")
}

fn group_rows(dir: &Path) -> Vec<Row> {
    let d = data();
    let apps = groups::apps();
    let other = dir == apps;
    let Some((label, _)) = d.folders.iter().find(|f| f.1 == dir).cloned().or_else(|| other.then(|| (groups::OTHER.to_string(), apps.clone()))) else {
        reset(); // the group is gone, renamed or deleted elsewhere
        return groups_rows();
    };
    let hidden = d.hidden.iter().any(|h| Path::new(h) == dir);
    let mut v = vec![back(Page::Root), head(&label)];
    let at = |f: fn(&Path, &Path) -> std::io::Result<()>| {
        let dir = dir.to_path_buf();
        move |_: usize| tell_shell(f(&groups::apps(), &dir))
    };
    if !other {
        let from = dir.to_path_buf();
        v.push(Row::new(fr(t!("Переименовать…", "Rename…"), "Renommer…"), Kind::Action, move |_| {
            if let Some(name) = unsafe { ask(fr(t!("Переименовать группу", "Rename the group"), "Renommer le groupe"), groups::label(&file_name(&from))) } {
                match groups::rename_group(&groups::apps(), &from, &name) {
                    Ok(to) => {
                        go(Page::Group(to));
                        tell_shell(Ok(()));
                    }
                    Err(e) => report(Err(e)),
                }
            }
        }));
        let path = dir.to_path_buf();
        v.push(toggle(fr(t!("Показывать на рабочем столе", "Shown on the desktop"), "Affiché sur le bureau"), !hidden, move || {
            let p = path.to_string_lossy().into_owned();
            tell_shell(if hidden { groups::set_hidden(None, &[p]) } else { groups::set_hidden(Some(&path), &[]) });
        }));
        v.push(Row::new(fr(t!("Выше", "Move up"), "Monter"), Kind::Action, at(|a, d| groups::shift_group(a, d, true))));
        v.push(Row::new(fr(t!("Ниже", "Move down"), "Descendre"), Kind::Action, at(|a, d| groups::shift_group(a, d, false))));
    }
    v.push(icon_row(&d, groups::group_key(&file_name(dir)), Page::Group(dir.to_path_buf())));
    if !other {
        let path = dir.to_path_buf();
        let delete = move |_: usize| {
            let r = groups::delete(&groups::apps(), &path);
            if r.is_ok() {
                go(Page::Root);
            }
            tell_shell(r);
        };
        v.push(Row { confirm: true, ..Row::new(fr(t!("Удалить группу", "Delete the group"), "Supprimer le groupe"), Kind::Danger, delete).hint(fr(t!("в корзину, с ярлыками", "to the Recycle Bin, with its shortcuts"), "vers la Corbeille, avec ses raccourcis")) });
    }
    v.push(head(fr(t!("Приложения", "Apps", fr: "Applications"), "Applications")));
    let Some(g) = d.groups.iter().find(|g| g.dir == dir) else {
        return v;
    };
    for it in &g.items {
        let (dir, path) = (dir.to_path_buf(), it.path.clone());
        v.push(Row::new(it.name.clone(), Kind::Action, move |_| go(Page::App(dir.clone(), path.clone()))));
    }
    let dir = dir.to_path_buf();
    v.push(Row::new(fr(t!("Добавить приложение…", "Add an app…"), "Ajouter une application…"), Kind::Action, move |_| go(Page::Add(dir.clone(), String::new()))));
    v
}

/// What the worker read last, waiting for the settings thread.
static READ: std::sync::Mutex<Option<Vec<(String, String)>>> = std::sync::Mutex::new(None);

/// Reads the Start menu's apps, packaged ones included, on a worker; the window is painted again when they are in.
fn read_installed() {
    if READING.replace(true) {
        return;
    }
    let win = WIN.get() as usize;
    std::thread::spawn(move || {
        // the Apps folder is a shell folder: COM, as the file picker needs it
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let all = winrust_common::start_menu::apps().into_iter().filter(|a| a.2 == winrust_common::start_menu::Kind::App).map(|a| (a.0, a.1)).collect();
        *READ.lock().unwrap() = Some(all);
        super::ROWS_STALE.store(true, Relaxed);
        unsafe { InvalidateRect(win as HWND, null(), 0) };
    });
}

/// The Start menu's apps as last read; None until the first reading is in.
fn installed() -> Option<Rc<Vec<(String, String)>>> {
    if let Some(all) = READ.lock().unwrap().take() {
        READING.set(false);
        INSTALLED.set(Some((Rc::new(all), std::time::Instant::now())));
    }
    let list = INSTALLED.with_borrow(|i| i.as_ref().map(|i| i.0.clone()));
    if list.is_none() {
        read_installed();
    }
    list
}

/// Runs an addition to the group in `dir`, then shows the group.
fn add(dir: &Path, r: impl FnOnce(&groups::Group) -> std::io::Result<()>) {
    let d = data();
    let Some(g) = d.groups.iter().find(|g| g.dir == dir) else { return };
    let r = r(g);
    if r.is_ok() {
        go(Page::Group(dir.to_path_buf()));
    }
    tell_shell(r);
}

fn add_rows(dir: &Path, query: &str) -> Vec<Row> {
    let title = fr(t!("Добавить приложение", "Add an app"), "Ajouter une application");
    let mut v = vec![back(Page::Group(dir.to_path_buf())), head(title)];
    let search = if query.is_empty() { fr(t!("Поиск…", "Search…"), "Rechercher…").to_string() } else { format!("{} {query}", fr(t!("Поиск:", "Search:"), "Recherche :")) };
    let (at, typed) = (dir.to_path_buf(), query.to_string());
    v.push(Row::new(search, Kind::Action, move |_| {
        if let Some(q) = unsafe { ask(fr(t!("Найти приложение", "Find an app"), "Rechercher une application"), &typed) } {
            go(Page::Add(at.clone(), q.trim().to_string()));
        }
    }));
    let at = dir.to_path_buf();
    v.push(Row::new(fr(t!("Выбрать файл…", "Pick a file…"), "Choisir un fichier…"), Kind::Action, move |_| {
        let Some(file) = (unsafe { pick(title, &[(fr(t!("Программы и ярлыки", "Programs and shortcuts"), "Programmes et raccourcis"), "*.exe;*.lnk;*.url")], &start_menu()) }) else { return };
        add(&at, |g| groups::move_into(&groups::apps(), &file, &g.dir, &g.items, usize::MAX));
    }));
    v.push(head(fr(t!("Установленные приложения", "Installed apps"), "Applications installées")));
    let q = winrust_common::start_menu::fold(query);
    let Some(installed) = installed() else {
        v.push(Row::new(fr(t!("Загрузка…", "Loading…"), "Chargement…"), Kind::Action, |_| {}));
        return v;
    };
    for (name, target) in installed.iter().filter(|a| winrust_common::start_menu::fold(&a.0).contains(&q)) {
        let (at, name, target) = (dir.to_path_buf(), name.clone(), target.clone());
        let store = target.starts_with("shell:");
        let row = Row::new(name.clone(), Kind::Action, move |_| add(&at, |g| groups::add_app(&groups::apps(), &target, &name, g)));
        v.push(if store { row.hint("Microsoft Store") } else { row });
    }
    v
}

fn app_rows(dir: &Path, path: &Path) -> Vec<Row> {
    let d = data();
    let apps = groups::apps();
    let Some(g) = d.groups.iter().find(|g| g.dir == dir) else {
        reset();
        return groups_rows();
    };
    let Some(item) = g.items.iter().find(|i| i.path == path) else {
        go(Page::Group(dir.to_path_buf())); // moved or removed elsewhere
        return group_rows(dir);
    };
    let ours = path.starts_with(&apps);
    let mut v = vec![back(Page::Group(dir.to_path_buf())), head(&item.name)];
    if ours && groups::shortcut(path) {
        let from = path.to_path_buf();
        let name = item.name.clone();
        v.push(Row::new(fr(t!("Переименовать…", "Rename…"), "Renommer…"), Kind::Action, move |_| {
            if let Some(new) = unsafe { ask(fr(t!("Переименовать приложение", "Rename the app"), "Renommer l'application"), &name) } {
                match groups::rename_item(&groups::apps(), &from, &new) {
                    Ok(to) => {
                        go(Page::App(from.parent().unwrap_or(&from).to_path_buf(), to));
                        tell_shell(Ok(()));
                    }
                    Err(e) => report(Err(e)),
                }
            }
        }));
    }
    for (label, up) in [(fr(t!("Выше", "Move up"), "Monter"), true), (fr(t!("Ниже", "Move down"), "Descendre"), false)] {
        let (dir, path) = (dir.to_path_buf(), path.to_path_buf());
        v.push(Row::new(label, Kind::Action, move |_| {
            let d = data();
            if let Some(g) = d.groups.iter().find(|g| g.dir == dir) {
                tell_shell(groups::shift_item(&groups::apps(), g, &path, up));
            }
        }));
    }
    v.push(icon_row(&d, groups::item_key(&apps, path), Page::App(dir.to_path_buf(), path.to_path_buf())));
    v.push(head(fr(t!("Переместить в группу", "Move to a group"), "Déplacer vers le groupe")));
    for (k, to) in d.groups.iter().enumerate().filter(|(_, t)| t.dir != dir) {
        let label = if to.name == groups::OTHER { fr(t!("# Остальные", "# Others"), "# Autres").to_string() } else { to.name.clone() };
        let path = path.to_path_buf();
        v.push(Row::new(label, Kind::Action, move |_| {
            let d = data();
            let Some(to) = d.groups.get(k) else { return };
            let r = groups::move_into(&groups::apps(), &path, &to.dir, &to.items, usize::MAX);
            if r.is_ok() {
                go(Page::Group(to.dir.clone()));
            }
            tell_shell(r);
        }));
    }
    v.push(head(""));
    let (path, dir) = (path.to_path_buf(), dir.to_path_buf());
    // a shortcut of the Desktop is only taken off the rail: it stays on the Desktop
    let (label, hint) = if ours { (fr(t!("Удалить", "Delete", fr: "Supprimer"), "Supprimer"), fr(t!("в корзину", "to the Recycle Bin"), "vers la Corbeille")) } else { (fr(t!("Убрать с рельса", "Take off the rail"), "Retirer du rail"), fr(t!("останется на рабочем столе", "stays on the Desktop"), "reste sur le Bureau")) };
    let remove = move |_: usize| {
        let r = if ours { groups::delete(&groups::apps(), &path) } else { groups::set_hidden(Some(&path), &[]) };
        if r.is_ok() {
            go(Page::Group(dir.clone()));
        }
        tell_shell(r);
    };
    v.push(Row { confirm: true, ..Row::new(label, Kind::Danger, remove).hint(hint) });
    v
}

/// The quick actions this page adds in one click: label, program, arguments, icon of the set.
fn builtins() -> Vec<(&'static str, String, &'static str, &'static str)> {
    let system = |exe: &str| format!(r"{}\System32\{exe}", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
    // WinRust's own program when it is installed beside this one, else Windows'
    let ours = |exe: &str, windows: String| std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join(exe))).filter(|p| p.is_file()).map_or(windows, |p| p.to_string_lossy().into_owned());
    let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    vec![
        (fr(t!("Сон", "Sleep"), "Veille"), system("rundll32.exe"), "powrprof.dll,SetSuspendState 0,1,0", "sleep"),
        (fr(t!("Заблокировать", "Lock"), "Verrouiller"), system("rundll32.exe"), "user32.dll,LockWorkStation", "lock"),
        (fr(t!("Перезагрузить", "Restart"), "Redémarrer"), system("shutdown.exe"), "/r /t 0", "restart"),
        (fr(t!("Выключить", "Shut down"), "Éteindre"), system("shutdown.exe"), "/s /t 0", "shutdown"),
        (fr(t!("Параметры", "Settings", fr: "Paramètres"), "Paramètres"), ours("rust-settings.exe", format!(r"{windir}\explorer.exe")), "", "settings"),
        (fr(t!("Проводник", "File explorer"), "Explorateur"), ours("rust-explorer.exe", format!(r"{windir}\explorer.exe")), "", "explorer"),
        (fr(t!("Диспетчер задач", "Task manager"), "Gestionnaire des tâches"), ours("rtaskmgr-win32.exe", system("taskmgr.exe")), "", "task-manager"),
    ]
}

/// Adds a quick action, with the icon of the set it comes with.
fn add_action(label: &str, target: &str, args: &str, icon: Option<&str>) {
    let r = actions::add(&actions::folder(), label, target, args).and_then(|p| match icon {
        Some(i) => groups::set_icon(&groups::apps(), &groups::action_key(&actions::label(&p)), Some(&format!("set:{i}"))),
        None => Ok(()),
    });
    tell_shell(r);
}

fn actions_rows() -> Vec<Row> {
    let d = data();
    let mut v = vec![head(fr(t!("Кнопки рабочего стола, по порядку", "Desktop buttons, in order"), "Boutons du bureau, dans l'ordre"))];
    for p in &d.actions {
        let p2 = p.clone();
        v.push(Row::new(actions::label(p), Kind::Action, move |_| go(Page::Action(p2.clone()))));
    }
    v.push(head(fr(t!("Добавить", "Add"), "Ajouter")));
    for (label, target, args, icon) in builtins() {
        v.push(Row::new(label, Kind::Action, move |_| add_action(label, &target, args, Some(icon))).hint(fr(t!("готовое", "built in"), "prête à l'emploi")));
    }
    v.push(Row::new(fr(t!("Своя команда…", "Custom command…"), "Commande personnalisée…"), Kind::Action, |_| unsafe {
        let Some(target) = ask(fr(t!("Программа, файл или адрес", "Program, file or address"), "Programme, fichier ou adresse"), "").filter(|t| !t.trim().is_empty()) else { return };
        let Some(args) = ask(fr(t!("Аргументы (можно пусто)", "Arguments (may be empty)"), "Arguments (peut rester vide)"), "") else { return };
        let stem = Path::new(target.trim().trim_matches('"')).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(label) = ask(fr(t!("Название", "Name"), "Nom"), &stem) else { return };
        add_action(&label, target.trim().trim_matches('"'), args.trim(), None);
    }));
    v
}

fn action_rows(path: &Path) -> Vec<Row> {
    let d = data();
    if !d.actions.iter().any(|p| p == path) {
        reset();
        return actions_rows();
    }
    let label = actions::label(path);
    let mut v = vec![back(Page::Root), head(&label)];
    let from = path.to_path_buf();
    let name = label.clone();
    v.push(Row::new(fr(t!("Переименовать…", "Rename…"), "Renommer…"), Kind::Action, move |_| {
        if let Some(new) = unsafe { ask(fr(t!("Переименовать действие", "Rename the action"), "Renommer l'action"), &name) } {
            match actions::rename(&actions::folder(), &from, &new) {
                Ok(to) => {
                    go(Page::Action(to));
                    tell_shell(Ok(()));
                }
                Err(e) => report(Err(e)),
            }
        }
    }));
    for (text, up) in [(fr(t!("Выше", "Move up"), "Monter"), true), (fr(t!("Ниже", "Move down"), "Descendre"), false)] {
        let (from, label) = (path.to_path_buf(), label.clone());
        v.push(Row::new(text, Kind::Action, move |_| {
            let dir = actions::folder();
            let r = actions::shift(&dir, &from, up);
            // the numbers changed: the page follows the action under its new name
            if let Some(to) = actions::list(&dir).into_iter().find(|p| actions::label(p) == label) {
                go(Page::Action(to));
            }
            tell_shell(r);
        }));
    }
    v.push(icon_row(&d, groups::action_key(&label), Page::Action(path.to_path_buf())));
    if d.wallpaper.as_deref() == Some(path) {
        return v;
    }
    v.push(head(""));
    let from = path.to_path_buf();
    let delete = move |_: usize| {
        let r = groups::delete(&groups::apps(), &from);
        if r.is_ok() {
            go(Page::Root);
        }
        tell_shell(r);
    };
    v.push(Row { confirm: true, ..Row::new(fr(t!("Удалить", "Delete", fr: "Supprimer"), "Supprimer"), Kind::Danger, delete).hint(fr(t!("в корзину", "to the Recycle Bin"), "vers la Corbeille")) });
    v
}

/// The icon names of the catalogue, as the pages show them: (name, English, French).
const NAMES: [(&str, &str, &str); 29] = [
    ("browser", "Browser", "Navigateur"),
    ("calculator", "Calculator", "Calculatrice"),
    ("calendar", "Calendar", "Calendrier"),
    ("clock", "Clock", "Horloge"),
    ("control-panel", "Control panel", "Panneau de configuration"),
    ("desktop", "Desktop", "Bureau"),
    ("documents", "Documents", "Documents"),
    ("downloads", "Downloads", "Téléchargements"),
    ("explorer", "Explorer", "Explorateur"),
    ("lock", "Lock", "Cadenas"),
    ("mail", "Mail", "Courrier"),
    ("music", "Music", "Musique"),
    ("network", "Network", "Réseau"),
    ("notepad", "Notepad", "Bloc-notes"),
    ("paint", "Paint", "Peinture"),
    ("photos", "Photos", "Photos"),
    ("pictures", "Pictures", "Images"),
    ("recycle-empty", "Empty bin", "Corbeille vide"),
    ("recycle-full", "Full bin", "Corbeille pleine"),
    ("restart", "Restart", "Redémarrer"),
    ("settings", "Settings", "Paramètres"),
    ("shutdown", "Shut down", "Éteindre"),
    ("sleep", "Sleep", "Veille"),
    ("snipping", "Snipping", "Capture"),
    ("task-manager", "Task manager", "Gestionnaire des tâches"),
    ("terminal", "Terminal", "Terminal"),
    ("this-pc", "This PC", "Ce PC"),
    ("videos", "Videos", "Vidéos"),
    ("wallpaper-next", "Next wallpaper", "Fond suivant"),
];

/// An icon choice of icons.json in words.
fn describe(choice: Option<&str>) -> String {
    match choice {
        None => fr(t!("по умолчанию", "default"), "par défaut").to_string(),
        Some(c) => match c.strip_prefix("set:") {
            Some(n) => NAMES.iter().find(|x| x.0 == n).map_or(n, |x| fr(x.1, x.2)).to_string(),
            None => fr(t!("своя картинка", "own picture"), "image personnalisée").to_string(),
        },
    }
}

/// The picture of an icon choice, drawn on first use since the page opened.
fn thumb(choice: &str) -> Option<Rc<[u8]>> {
    let n = sc(20) as u32;
    THUMBS.with_borrow_mut(|t| t.entry((n, choice.to_string())).or_insert_with(|| draw_thumb(choice, n)).clone())
}

fn draw_thumb(choice: &str, n: u32) -> Option<Rc<[u8]>> {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    match choice.strip_prefix("set:") {
        Some(name) => {
            let c = pal().text;
            let colour = format!("#{:02x}{:02x}{:02x}", c & 0xFF, c >> 8 & 0xFF, c >> 16 & 0xFF);
            pictures::svg(&winrust_common::icon_sets::active(&theme_json())?.svg(name, &colour, 1.8)?, n)
        }
        None => pictures::picture(&groups::icon_file(&groups::apps(), choice)?, n),
    }
}

fn icon_row(d: &Data, key: String, from: Page) -> Row {
    let cur = groups::icon_of(&d.icons, &key);
    let (hint, pic) = (describe(cur), cur.and_then(thumb));
    Row::new(fr(t!("Значок", "Icon"), "Icône"), Kind::Action, move |_| go(Page::Icon(key.clone(), Box::new(from.clone())))).hint(hint).pics(vec![pic])
}

fn icon_rows(key: &str, from: Page) -> Vec<Row> {
    let d = data();
    let cur = groups::icon_of(&d.icons, key).map(str::to_string);
    let set = |key: String, choice: Option<String>| tell_shell(groups::set_icon(&groups::apps(), &key, choice.as_deref()));
    let mut v = vec![back(from)];
    let k = key.to_string();
    v.push(radio(fr(t!("По умолчанию", "Default"), "Par défaut"), cur.is_none(), move || set(k.clone(), None)));
    v.push(head(fr(t!("Из набора значков (в разделе «Значки»)", "From the icon set (in Icons)"), "Du jeu d'icônes (section Icônes)")));
    let now = cur.as_deref().and_then(|c| c.strip_prefix("set:")).and_then(|n| NAMES.iter().position(|x| x.0 == n));
    for (row, chunk) in NAMES.chunks(3).enumerate() {
        let opts: Vec<(usize, String)> = chunk.iter().enumerate().map(|(i, x)| (row * 3 + i, fr(x.1, x.2).to_string())).collect();
        let k = key.to_string();
        let pics = chunk.iter().map(|x| thumb(&format!("set:{}", x.0))).collect();
        v.push(choice("", &opts, now.unwrap_or(usize::MAX), move |i| set(k.clone(), Some(format!("set:{}", NAMES[i].0)))).pics(pics));
    }
    v.push(head(fr(t!("Картинка", "Picture"), "Image")));
    let k = key.to_string();
    let own = cur.as_deref().filter(|c| c.starts_with("file:"));
    let pic = own.and_then(thumb);
    v.push(radio(fr(t!("Выбрать картинку…", "Choose a picture…", fr: "Choisir une image…"), "Choisir une image…"), own.is_some(), move || {
        let title = fr(t!("Картинка для значка", "Picture for the icon"), "Image pour l'icône");
        let Some(file) = (unsafe { pick(title, &[(fr(t!("Картинки", "Pictures"), "Images"), "*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.ico")], &PathBuf::new()) }) else { return };
        match groups::import_icon(&groups::apps(), &file) {
            Ok(choice) => set(k.clone(), Some(choice)),
            Err(e) => report(Err(e)),
        }
    }).pics(vec![pic]));
    v
}

/// A file chosen in Windows' open dialog, `start` the folder it opens in when there is one; links are kept as links.
unsafe fn pick(title: &str, types: &[(&str, &str)], start: &Path) -> Option<PathBuf> {
    use windows::{
        Win32::{
            Foundation::HWND,
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
            UI::Shell::{Common::COMDLG_FILTERSPEC, FOS_FILEMUSTEXIST, FOS_NODEREFERENCELINKS, FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH},
        },
        core::{HSTRING, PCWSTR},
    };
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
    let texts: Vec<(HSTRING, HSTRING)> = types.iter().map(|&(n, s)| (HSTRING::from(n), HSTRING::from(s))).collect();
    let specs: Vec<COMDLG_FILTERSPEC> = texts.iter().map(|(n, s)| COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(s.as_ptr()) }).collect();
    dialog.SetFileTypes(&specs).ok()?;
    dialog.SetTitle(&HSTRING::from(title)).ok()?;
    dialog.SetOptions(dialog.GetOptions().ok()? | FOS_NODEREFERENCELINKS | FOS_FILEMUSTEXIST).ok()?;
    if start.is_dir() {
        if let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(start.as_os_str()), None) {
            let _ = dialog.SetFolder(&folder);
        }
    }
    dialog.Show(Some(HWND(WIN.get()))).ok()?;
    let name = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let path = name.to_string().ok().map(PathBuf::from);
    CoTaskMemFree(Some(name.0 as _));
    path
}

thread_local! {
    static FIELD: Cell<HBRUSH> = const { Cell::new(null_mut()) }; // the typing field's background, while one is open
}

/// A line typed in a small window over the settings: Enter keeps it, Esc or the close button cancels.
unsafe fn ask(title: &str, start: &str) -> Option<String> {
    let owner = WIN.get();
    let (hi, class) = (GetModuleHandleW(null()), wide("WinRustBarSettingsAsk"));
    let wc = WNDCLASSW { lpfnWndProc: Some(ask_proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() };
    RegisterClassW(&wc); // 0 the second time: the class is there already
    let mut r: RECT = zeroed();
    GetWindowRect(owner, &mut r);
    let (w, h) = (sc(440), sc(170));
    let win = CreateWindowExW(0, class.as_ptr(), wide(title).as_ptr(), WS_POPUP | WS_CAPTION | WS_SYSMENU, (r.left + r.right - w) / 2, (r.top + r.bottom - h) / 2, w, h, owner, null_mut(), hi, null());
    if win.is_null() {
        return None;
    }
    winrust_common::caption::attach(win);
    let c = winrust_common::caption::content(win);
    FIELD.set(CreateSolidBrush(mix(pal().bg, pal().text, 0.08)));
    let edit = CreateWindowExW(0, wide("EDIT").as_ptr(), wide(start).as_ptr(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32, c.left + sc(24), c.top + sc(24), c.right - c.left - sc(48), sc(28), win, null_mut(), hi, null());
    SendMessageW(edit, WM_SETFONT, fonts()[0] as usize, 1);
    SendMessageW(edit, 0xB1, 0, -1); // EM_SETSEL: the text starts selected
    EnableWindow(owner, 0);
    ShowWindow(win, SW_SHOW);
    SetFocus(edit);
    let mut typed = None;
    let mut msg: MSG = zeroed();
    while IsWindow(win) != 0 {
        if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
            PostQuitMessage(msg.wParam as i32); // the quit belongs to the settings' own loop
            break;
        }
        if msg.message == WM_KEYDOWN && msg.hwnd == edit && (msg.wParam == VK_RETURN as usize || msg.wParam == VK_ESCAPE as usize) {
            if msg.wParam == VK_RETURN as usize {
                let mut buf = [0u16; 512];
                let n = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32);
                typed = Some(String::from_utf16_lossy(&buf[..n.max(0) as usize]));
            }
            break;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    EnableWindow(owner, 1); // before the popup goes, or Windows activates another program
    if IsWindow(win) != 0 {
        DestroyWindow(win);
    }
    DeleteObject(FIELD.replace(null_mut()));
    SetForegroundWindow(owner);
    typed
}

unsafe extern "system" fn ask_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(r) = winrust_common::caption::message(h, msg, wp, lp) {
        return r;
    }
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            let c = winrust_common::caption::content(h);
            fill(dc, c, pal().bg, 0);
            SetBkMode(dc, TRANSPARENT as i32);
            let old = SelectObject(dc, fonts()[2]);
            let hint = fr(t!("Enter: сохранить · Esc: отмена", "Enter: save · Esc: cancel"), "Entrée : valider · Échap : annuler");
            text(dc, hint, RECT { left: c.left + sc(24), top: c.top + sc(64), right: c.right - sc(24), bottom: c.top + sc(90) }, pal().dim, DT_LEFT);
            SelectObject(dc, old);
            winrust_common::caption::paint(h, dc);
            EndPaint(h, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_CTLCOLOREDIT => {
            SetTextColor(wp as HDC, pal().text);
            SetBkColor(wp as HDC, mix(pal().bg, pal().text, 0.08));
            FIELD.get() as LRESULT
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_list_is_read_again_on_a_new_visit_once_old() {
        let (add, group) = (Page::Add(PathBuf::new(), String::new()), Page::Group(PathBuf::new()));
        let (old, new) = (Some(std::time::Duration::from_secs(31)), Some(std::time::Duration::from_secs(5)));
        assert!(reread(&group, &add, old));
        assert!(!reread(&group, &add, new) && !reread(&group, &add, None));
        assert!(!reread(&add, &add, old), "a new search on the page keeps the list");
        assert!(!reread(&add, &group, old));
    }
}
