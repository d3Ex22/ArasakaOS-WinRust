//! The runs: which settings, on which screens and wallpaper. The options come from winrust-common's look catalog
//! (families, palettes, elements, tokens, animation slots), so a new token or variant joins the matrix by itself; the
//! layout keys and the widget settings of theme.json are listed here, as plugins/topbar/src/settings.rs offers them.
use crate::png::{self, Image};
use std::{collections::BTreeMap, path::Path};
use winrust_common::theme::{Element, Family, PALETTES, Scope, Slot, TOKS, Tok, Unit};

pub const SIDES: [&str; 4] = ["bottom", "left", "right", "top"];
const CORNERS: [&str; 4] = ["top-left", "top-right", "bottom-left", "bottom-right"];
/// The period of the fine and the coarse stripes, px along a row.
pub const STRIPES: usize = 12;
pub const BANDS: usize = 96;
/// The reference screen: the wallpapers are made at its size.
pub const REF_W: usize = 2560;
pub const REF_H: usize = 1440;

/// The apps the `apps` runs start, from beside the shell.
pub const APPS: [&str; 3] = ["rust-explorer.exe", "rtaskmgr-win32.exe", "rust-settings.exe"];

/// The theme.json widget settings and their values, the first the default.
const WIDGETS: &[(&str, &[&str])] = &[
    ("clock", &["true", "false"]),
    ("clockStyle", &["full", "compact"]),
    ("gauges", &["true", "false"]),
    ("gaugeStyle", &["family", "segments", "line"]),
    ("cpu", &["true", "false"]),
    ("cores", &["true", "false"]),
    ("gpu", &["true", "false"]),
    ("ram", &["true", "false"]),
    ("net", &["true", "false"]),
    ("disks", &["true", "false"]),
    ("actions", &["true", "false"]),
    ("actionStyle", &["icons", "labels"]),
    ("rail", &["true", "false"]),
    ("railStyle", &["full", "compact"]),
    ("railNames", &["widen", "truncate", "loop", "bounce"]),
    ("railEnds", &["shrink", "fade", "none", "arc"]),
    ("player", &["true", "false"]),
    ("playerStyle", &["full", "compact"]),
    ("logo", &["true", "false"]),
];

/// The desktop widgets, whose own fine-tuning offers the shared tokens their `reads` runs show them following.
pub const WIDGETS_READ: [Element; 5] = [Element::Clock, Element::Gauges, Element::Rail, Element::Player, Element::Actions];
/// What the `reads` runs keep: the surfaces the desktop widgets draw on.
pub const READ_SURFACES: [&str; 4] = ["desk", "rail-context", "boot", "lock"];

/// The dock's animation slots: painted by Direct2D, so the snapshot films them.
pub const FILMED: [Slot; 4] = [Slot::DockHover, Slot::DockPress, Slot::DockLaunch, Slot::DockAttention];

#[derive(Clone, Copy, PartialEq)]
pub enum Wall {
    City,
    Black,
    White,
    Stripes,
    /// Stripes 48 px wide: large shapes, which a light frost leaves readable.
    Bands,
}

impl Wall {
    pub fn file(self) -> &'static str {
        match self {
            Wall::City => "bench-city.png",
            Wall::Black => "bench-black.png",
            Wall::White => "bench-white.png",
            Wall::Stripes => "bench-stripes.png",
            Wall::Bands => "bench-bands.png",
        }
    }

    /// The test wallpapers, made at the reference screen's size: a night city in flat shapes (it compresses well and
    /// has bright and dark spots under every widget), plain black and white, and 6 px diagonal stripes for the blur.
    pub fn make(self) -> Image {
        let mut img = Image::new(REF_W, REF_H, [0, 0, 0, 255]);
        for y in 0..REF_H {
            for x in 0..REF_W {
                let c = match self {
                    Wall::Black => [0, 0, 0],
                    Wall::White => [255, 255, 255],
                    Wall::Stripes => [if (x + y) / (STRIPES / 2) % 2 == 0 { 255 } else { 0 }; 3],
                    Wall::Bands => [if (x + y) / (BANDS / 2) % 2 == 0 { 255 } else { 0 }; 3],
                    Wall::City => city(x, y),
                };
                img.set(x, y, [c[0], c[1], c[2], 255]);
            }
        }
        img
    }
}

fn city(x: usize, y: usize) -> [u8; 3] {
    let t = y as f32 / REF_H as f32;
    let sky = [(18.0 + 70.0 * t) as u8, (10.0 + 20.0 * t) as u8, (40.0 + 30.0 * t) as u8];
    // towers: width and height from a hash of their column, windows lit in a grid, neon bands on some
    let col = x / 96;
    let hsh = (col as u32).wrapping_mul(2_654_435_761) >> 7;
    let top = REF_H / 5 + (hsh as usize % (REF_H / 2));
    if y < top {
        // a bright moon and a sign high in the sky, for the widgets that sit in the top corners
        if (x as f32 - 2150.0).hypot(y as f32 - 260.0) < 120.0 || (x / 40 == 9 && y > 120 && y < 520) {
            return [236, 232, 220];
        }
        return sky;
    }
    let band = hsh % 5 == 0 && (y - top) % 220 < 16;
    if band {
        return [[255, 40, 120], [40, 230, 255], [255, 200, 40]][hsh as usize % 3];
    }
    let lit = (x % 96) % 24 < 10 && (y - top) % 30 < 14 && ((x / 24 + y / 30) as u32).wrapping_mul(hsh | 1) % 7 < 3;
    if lit { [250, 214, 140] } else { [(14 + hsh % 18) as u8, (14 + hsh % 12) as u8, (24 + hsh % 20) as u8] }
}

pub struct Job {
    pub id: String,
    pub group: &'static str,
    /// look.txt lines.
    pub look: Vec<(String, String)>,
    /// theme.json widget settings, as JSON values.
    pub widgets: Vec<(String, String)>,
    pub wall: Wall,
    /// `x,y,w,h,scale` per screen, `;` between them, the first one primary.
    pub screens: String,
    /// What the gallery filters on.
    pub tags: BTreeMap<&'static str, String>,
    /// lang.txt; none: Windows' display language.
    pub lang: Option<&'static str>,
}

impl Job {
    fn new(group: &'static str, id: String) -> Job {
        Job { id, group, look: Vec::new(), widgets: Vec::new(), wall: Wall::City, screens: format!("0,0,{REF_W},{REF_H},1"), tags: BTreeMap::new(), lang: None }
    }

    fn look(mut self, k: &str, v: &str) -> Job {
        self.look.retain(|(o, _)| o != k);
        self.look.push((k.into(), v.into()));
        self
    }

    fn tag(mut self, k: &'static str, v: impl Into<String>) -> Job {
        self.tags.insert(k, v.into());
        self
    }

    /// The tags every run has, from its settings.
    fn finish(mut self) -> Job {
        let get = |k: &str, d: &str| self.look.iter().find(|(o, _)| o == k).map_or(d.to_string(), |(_, v)| v.clone());
        let (family, palette) = (get("family", "corpo"), get("palette", "arasaka"));
        let glass = get("glass", if family == "holo" { "on" } else { "off" });
        let light = PALETTES.iter().find(|p| p.id == palette).is_some_and(|p| p.light);
        let scale = self.screens.split(';').next().and_then(|s| s.rsplit(',').next()).unwrap_or("1").to_string();
        let n = self.screens.split(';').count();
        for (k, v) in [("family", family), ("palette", palette.clone()), ("glass", glass), ("side", get("layout.bar", "bottom")), ("tone", if light { "light" } else { "dark" }.into()), ("dpi", format!("{}%", (scale.parse::<f32>().unwrap_or(1.0) * 100.0).round())), ("screens", n.to_string())] {
            self.tags.entry(k).or_insert(v);
        }
        self.tags.insert("group", self.group.into());
        self
    }

    /// The settings window's runs, drawn by topbar.
    pub fn settings(&self) -> bool {
        self.group == "settings"
    }

    /// The apps' runs: the file manager, the task manager and the settings app, each on its fixed data.
    pub fn apps(&self) -> bool {
        self.group == "apps"
    }

    /// The run takes a pixel baseline: the layout, glass and reads runs are checked by measures instead.
    pub fn baselined(&self) -> bool {
        !matches!(self.group, "layout" | "glass" | "reads")
    }

    /// The pictures the run keeps.
    pub fn keeps(&self, surface: &str) -> bool {
        match self.group {
            "layout" => surface == "desk",
            "reads" => READ_SURFACES.contains(&surface),
            _ => true,
        }
    }

    /// The sandbox: the shell's three settings folders, with the bench's apps, groups, pins and wallpaper only.
    pub fn sandbox(&self, root: &Path, walls: &Path) -> std::io::Result<()> {
        let (pd, la) = (root.join("pd"), root.join("la"));
        let data = la.join("ArasakaOS-Data");
        for d in [pd.join("WinRust"), root.join("ad"), data.join("Wallpapers"), data.join("Actions"), la.join(r"Known\Desktop"), la.join(r"Known\Public\Desktop"), la.join(r"Known\Downloads")] {
            std::fs::create_dir_all(d)?;
        }
        let look: String = self.look.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        std::fs::write(pd.join(r"WinRust\look.txt"), look)?;
        if let Some(l) = self.lang {
            std::fs::write(pd.join(r"WinRust\lang.txt"), l)?;
        }
        let widgets: Vec<String> = self.widgets.iter().map(|(k, v)| format!("\"{k}\": {v}")).collect();
        std::fs::write(
            data.join("theme.json"),
            format!("{{ \"animations\": {{ \"boot\": true, \"sweep\": true, \"menu\": true, \"gauge\": true, \"wipe\": true, \"idle\": true, \"glitch\": false, \"fx\": false }}, \"widgets\": {{ {} }} }}", widgets.join(", ")),
        )?;
        let screens = self.screens.split(';').count();
        let names = vec![format!("\"{}\"", self.wall.file()); screens].join(", ");
        std::fs::write(data.join("state.json"), format!("{{ \"walls\": [{names}] }}"))?;
        std::fs::copy(walls.join(self.wall.file()), data.join("Wallpapers").join(self.wall.file()))?;
        let pins = [("Explorateur", r"C:\Windows\explorer.exe", "explorer"), ("Bloc-notes", r"C:\Windows\System32\notepad.exe", "notepad"), ("Terminal", r"C:\Windows\System32\cmd.exe", "cmd"), ("Calculatrice", r"C:\Windows\System32\calc.exe", "calc"), ("Paint", r"C:\Windows\System32\mspaint.exe", "mspaint")];
        std::fs::write(data.join("dock.txt"), pins.iter().map(|(n, t, p)| format!("{n}|{t}|{p}\r\n")).collect::<String>())?;
        let url = |p: &Path| std::fs::write(p, "[InternetShortcut]\r\nURL=https://example.com/\r\n");
        for (group, apps) in GROUPS {
            let dir = data.join("Apps").join(group);
            std::fs::create_dir_all(&dir)?;
            for a in *apps {
                url(&dir.join(format!("{a}.url")))?;
            }
        }
        for a in ["1 Fond d'écran suivant", "2 Veille", "3 Éteindre"] {
            url(&data.join("Actions").join(format!("{a}.url")))?;
        }
        Ok(())
    }
}

/// The rail's groups: short and long names, one that overflows its button, an accent and a full group.
const GROUPS: &[(&str, &[&str])] = &[
    ("01 Jeux AAA", &["Cyberdeck Runner", "Neon Drift", "Orbital Siege", "Sandevistan", "Chrome Hearts", "Badlands Convoy"]),
    ("02 Jeux de simulation et de gestion", &["Ferme Verticale", "Station Orbitale", "Garage Mécanique"]),
    ("03 Outils", &["Analyseur de disque", "Gestionnaire de tâches", "Capture"]),
    ("04 Création", &["Atelier 3D", "Studio Son", "Retouche"]),
    ("05 Lanceurs", &["Lanceur Un", "Lanceur Deux"]),
    ("06 Musique et vidéo", &["Lecteur", "Radio Pacifica"]),
    ("07 Bureautique", &["Libre Traitement de texte", "Tableur", "Agenda"]),
    ("08 Réseau", &["Client SSH", "Navigateur"]),
];

pub fn write_walls(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for w in [Wall::City, Wall::Black, Wall::White, Wall::Stripes, Wall::Bands] {
        let p = dir.join(w.file());
        if !p.exists() {
            std::fs::write(p, png::encode(&w.make()))?;
        }
    }
    Ok(())
}

/// Every run. `pair`: family x bar side x glass x light or dark palette, every surface and state in each, so every pair
/// of the risky axes meets. `palette`: the 23 palettes on the reference screen. `screens`: scale and screen count.
/// `layout`: every corner order of the widgets with each bar side and rail edge. `glass`: the plates over the test
/// wallpapers. `option`: one run per other value of every setting. `settings`: every page of the settings window, per
/// family, in French and English, on a light palette. `apps`: the three apps' main views per family, in French and
/// English, on a light palette and at 150 %.
pub fn jobs() -> Vec<Job> {
    let mut out = Vec::new();
    let base = |group, id: String| Job::new(group, id);
    for f in Family::ALL {
        for side in SIDES {
            for glass in ["on", "off"] {
                for pal in ["arasaka", "trauma"] {
                    out.push(base("pair", format!("pair-{}-{side}-{glass}-{pal}", f.name())).look("family", f.name()).look("palette", pal).look("glass", glass).look("layout.bar", side));
                }
            }
        }
    }
    for p in &PALETTES {
        out.push(base("palette", format!("pal-{}", p.id)).look("palette", p.id).look("glass", "on"));
    }
    let screens: [(&str, String); 8] = [
        ("1x100", format!("0,0,{REF_W},{REF_H},1")),
        ("1x125", format!("0,0,{REF_W},{REF_H},1.25")),
        ("1x150", format!("0,0,{REF_W},{REF_H},1.5")),
        ("2x100-125", format!("0,0,{REF_W},{REF_H},1;{REF_W},0,1920,1080,1.25")),
        ("2x150-100-left", format!("0,0,{REF_W},{REF_H},1.5;-1920,180,1920,1080,1")),
        ("3x100-125-150", format!("0,0,{REF_W},{REF_H},1;{REF_W},0,1920,1080,1.25;-2560,0,2560,1600,1.5")),
        ("2x-compact", format!("0,0,{REF_W},{REF_H},1;{REF_W},0,1920,1080,1.25")),
        ("2x-off", format!("0,0,{REF_W},{REF_H},1;{REF_W},0,1920,1080,1.25")),
    ];
    for (name, spec) in screens {
        let mut j = base("screens", format!("scr-{name}")).look("glass", "on").look("layout.dock-every-screen", "on");
        j.screens = spec;
        if let Some(v) = name.strip_prefix("2x-") {
            j = j.look("layout.second-bar", v).tag("second-bar", v);
        }
        out.push(j);
    }
    for side in SIDES {
        for (a, b, c, d) in permutations() {
            for rail in ["left", "right"] {
                let short = |s: &str| s.split('-').map(|w| &w[..1]).collect::<String>();
                out.push(
                    base("layout", format!("lay-{side}-{}-{}-{}-{}-{rail}", short(a), short(b), short(c), short(d)))
                        .look("glass", "on")
                        .look("layout.bar", side)
                        .look("layout.clock", a)
                        .look("layout.gauges", b)
                        .look("layout.player", c)
                        .look("layout.actions", d)
                        .look("layout.rail", rail),
                );
            }
        }
    }
    for f in Family::ALL {
        for pal in ["arasaka", "trauma"] {
            for glass in ["on", "off"] {
                for w in [Wall::Black, Wall::White, Wall::Stripes] {
                    let mut j = base("glass", format!("gl-{}-{pal}-{glass}-{}", f.name(), wall_name(w))).look("family", f.name()).look("palette", pal).look("glass", glass).tag("wall", wall_name(w));
                    j.wall = w;
                    out.push(j);
                }
            }
        }
    }
    for s in ["0", "24", "50", "75", "100"] {
        for w in [Wall::Black, Wall::White, Wall::Stripes, Wall::Bands] {
            let mut j = base("glass", format!("gs-{s}-{}", wall_name(w))).look("glass", "on").look("glass.strength", s).tag("wall", wall_name(w)).tag("strength", s);
            j.wall = w;
            out.push(j);
        }
    }
    // the strong glass on the other families: their plates take the blurred copy through their own shapes
    for f in &Family::ALL[1..] {
        for s in ["50", "100"] {
            for w in [Wall::Black, Wall::White, Wall::Stripes, Wall::Bands] {
                let mut j = base("glass", format!("gs-{s}-{}-{}", f.name(), wall_name(w))).look("family", f.name()).look("glass", "on").look("glass.strength", s).tag("wall", wall_name(w)).tag("strength", s);
                j.wall = w;
                out.push(j);
            }
        }
    }
    out.extend(options());
    out.extend(reads());
    for f in Family::ALL {
        for lang in ["fr", "en"] {
            // a set value, as on the real machine, shows the marks, counters and resets
            let mut j = base("settings", format!("set-{}-{lang}", f.name())).look("family", f.name()).look("palette", "arasaka-white").look("glass.strength", "24").tag("lang", lang);
            j.lang = Some(lang);
            out.push(j);
        }
    }
    for f in Family::ALL {
        for (lang, pal, scale) in [("fr", "arasaka", "1"), ("en", "arasaka", "1"), ("fr", "arasaka-white", "1"), ("fr", "arasaka", "1.5")] {
            let mut j = base("apps", format!("app-{}-{lang}-{pal}-{scale}", f.name())).look("family", f.name()).look("palette", pal).tag("lang", lang);
            j.lang = Some(lang);
            j.screens = format!("0,0,{REF_W},{REF_H},{scale}");
            out.push(j);
        }
    }
    out.into_iter().map(Job::finish).collect()
}

pub fn wall_name(w: Wall) -> &'static str {
    match w {
        Wall::City => "city",
        Wall::Black => "black",
        Wall::White => "white",
        Wall::Stripes => "stripes",
        Wall::Bands => "bands",
    }
}

fn permutations() -> Vec<(&'static str, &'static str, &'static str, &'static str)> {
    let mut out = Vec::new();
    for a in 0..4 {
        for b in (0..4).filter(|&b| b != a) {
            for c in (0..4).filter(|&c| c != a && c != b) {
                let d = 6 - a - b - c;
                out.push((CORNERS[a], CORNERS[b], CORNERS[c], CORNERS[d]));
            }
        }
    }
    out
}

/// One run per value of each setting the other groups leave at its default.
fn options() -> Vec<Job> {
    let mut out = Vec::new();
    let opt = |id: String, k: &str, v: &str| Job::new("option", format!("opt-{id}")).look("glass", "on").look(k, v).tag("option", k.to_string()).tag("value", v.to_string());
    for (k, vals) in WIDGETS {
        for v in &vals[1..] {
            let mut j = Job::new("option", format!("opt-w-{k}-{v}")).look("glass", "on").tag("option", format!("widgets.{k}")).tag("value", *v);
            j.widgets.push((k.to_string(), if *v == "true" || *v == "false" { v.to_string() } else { format!("\"{v}\"") }));
            out.push(j);
        }
    }
    for (k, vals) in [("layout.edge", ["0", "2.5"]), ("layout.gap", ["0", "2.5"]), ("layout.actions-gap", ["0", "2.5"]), ("layout.reveal-hint", ["0.1", "0.5"])] {
        for v in vals {
            out.push(opt(format!("{}-{v}", &k[7..]), k, v));
        }
    }
    out.push(opt("dock-every-screen-off".into(), "layout.dock-every-screen", "off"));
    for s in ["0", "50", "100"] {
        out.push(opt(format!("glass-strength-{s}"), "glass.strength", s));
    }
    let mut roles = Job::new("option", "opt-roles".into()).look("glass", "on").tag("option", "role.*").tag("value", "custom");
    for (i, r) in winrust_common::theme::ROLES.iter().enumerate() {
        roles = roles.look(&format!("role.{r}"), &format!("{:06X}", 0x3A1F5C_u32.wrapping_add(0x1B2A11 * i as u32) & 0xFFFFFF));
    }
    out.push(roles);
    // each element set apart once: another family, palette and glass than the global look, its own accents
    for (i, e) in Element::ALL.iter().enumerate() {
        let n = e.name();
        let (f, p) = (Family::ALL[(i + 1) % 4].name(), PALETTES[(i * 5 + 3) % PALETTES.len()].id);
        out.push(
            Job::new("option", format!("opt-el-{n}"))
                .look("glass", "on")
                .look(&format!("{n}.family"), f)
                .look(&format!("{n}.palette"), p)
                .look(&format!("{n}.glass"), if i % 2 == 0 { "off" } else { "on" })
                .look(&format!("{n}.glass.strength"), "60")
                .look(&format!("{n}.accent"), "00FF88")
                .look(&format!("{n}.accent2"), "FF00AA")
                .tag("option", format!("{n}.*"))
                .tag("value", format!("{f} {p}"))
                .tag("element", n),
        );
    }
    for s in TOKS {
        let vals: Vec<String> = match s.unit {
            Unit::Id(names) => names[1..].iter().map(|n| n.to_string()).collect(),
            _ => [s.min, s.max].iter().map(|v| v.to_string()).collect(),
        };
        for v in vals {
            out.push(opt(format!("t-{}-{v}", s.key), s.key, &v));
        }
    }
    for slot in FILMED {
        for v in slot.variants() {
            out.push(opt(format!("a-{}-{v}", slot.name()), &format!("anim.{}", slot.name()), &format!(":{v}:")).tag("slot", slot.name()));
        }
    }
    out
}

/// The film of `variant` of `slot`, on one screen.
pub fn film(slot: Slot, variant: &str, family: &str) -> Job {
    let mut j = Job::new("films", format!("film-{}-{variant}", slot.name())).look("family", family).look(&format!("anim.{}", slot.name()), &format!(":{variant}:"));
    j.screens = "0,0,1920,1080,1".into();
    j
}

/// `reads`: each desktop widget with one shared token at the end of its range farthest from its default, against
/// `rd-base`; an opacity also without glass, against `rd-base-off`. Durations show in no picture: they are left out.
fn reads() -> Vec<Job> {
    let job = |id: String, glass: &str| Job::new("reads", id).look("glass", glass);
    let mut out = vec![job("rd-base".into(), "on"), job("rd-base-off".into(), "off")];
    for e in WIDGETS_READ {
        for (i, s) in TOKS.iter().enumerate() {
            if s.scope != Scope::Shared || Tok::ALL[i] == Tok::WidgetScale || s.key.starts_with("motion.") {
                continue;
            }
            let v = if s.max - s.def[0] >= s.def[0] - s.min { s.max } else { s.min };
            let key = format!("{}.{}", e.name(), s.key);
            out.push(job(format!("rd-{}-{}", e.name(), s.key), "on").look(&key, &v.to_string()).tag("element", e.name()).tag("option", s.key));
            if s.key.starts_with("opacity.") {
                out.push(job(format!("rd-{}-{}-off", e.name(), s.key), "off").look(&key, &v.to_string()).tag("element", e.name()).tag("option", s.key));
            }
        }
    }
    out
}

/// Keys no look accepts: a renamed or dropped setting the matrix still lists.
pub fn unknown_keys(jobs: &[Job]) -> Vec<String> {
    let mut out: Vec<String> = jobs
        .iter()
        .flat_map(|j| j.look.iter())
        .filter(|(k, v)| !winrust_common::theme::Setup::default().apply(k, Some(v)))
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_run_has_its_own_name_and_a_known_look() {
        let jobs = super::jobs();
        let mut ids: Vec<&str> = jobs.iter().map(|j| j.id.as_str()).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n);
        assert_eq!(super::unknown_keys(&jobs), Vec::<String>::new());
        assert_eq!(super::permutations().len(), 24);
    }
}
