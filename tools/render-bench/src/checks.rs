//! What the bench checks on the renders: pixels against the approved baseline, widgets and bars that overlap or leave
//! their screen, the glass's transmission and blur on the test wallpapers, text contrast against its measured
//! background, texts cut or past their picture, runs that failed or lost a surface.
use crate::{
    Ran,
    matrix::{self, BANDS, REF_H, REF_W, STRIPES, Wall},
    png::{self, Image},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Status {
    Same,
    /// Share of the pixels that changed, in percent.
    Changed(f32),
    /// No baseline for it yet.
    New,
    /// A run the baseline does not cover by design (layout, glass).
    Measured,
}

pub struct Render {
    pub run: String,
    pub surface: String,
    pub status: Status,
    pub base: Option<String>,
    pub findings: Vec<String>,
}

pub struct Finding {
    pub kind: &'static str,
    pub run: String,
    pub surface: String,
    pub detail: String,
}

pub struct Report {
    pub renders: Vec<Render>,
    pub findings: Vec<Finding>,
    /// The glass measures, one line per plate setting.
    pub glass: Vec<String>,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut n: BTreeMap<&str, usize> = BTreeMap::new();
        for f in &self.findings {
            *n.entry(f.kind).or_default() += 1;
        }
        if n.is_empty() { "none".into() } else { n.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", ") }
    }
}

fn manifest(bench: &Path) -> BTreeMap<(String, String), String> {
    std::fs::read_to_string(bench.join(r"baseline\manifest.tsv"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            Some(((f.next()?.to_string(), f.next()?.to_string()), f.next()?.to_string()))
        })
        .collect()
}

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().take(12).map(|b| format!("{b:02x}")).collect()
}

fn pngs(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".png").map(str::to_string)).collect();
    v.sort();
    v
}

/// Takes the current renders of `jobs` as their baseline; blobs no line names any more are deleted.
pub fn approve(bench: &Path, out: &Path, jobs: &[matrix::Job]) -> std::io::Result<usize> {
    let blobs = bench.join(r"baseline\blobs");
    std::fs::create_dir_all(&blobs)?;
    let mut m = manifest(bench);
    let mut n = 0;
    for j in jobs {
        let dir = out.join("runs").join(&j.id);
        if !dir.is_dir() {
            continue;
        }
        m.retain(|(r, _), _| *r != j.id);
        for s in pngs(&dir) {
            let bytes = std::fs::read(dir.join(format!("{s}.png")))?;
            let h = sha(&bytes);
            let blob = blobs.join(format!("{h}.png"));
            if !blob.exists() {
                std::fs::write(blob, &bytes)?;
            }
            m.insert((j.id.clone(), s), h);
            n += 1;
        }
    }
    let text: String = m.iter().map(|((r, s), h)| format!("{r}\t{s}\t{h}\n")).collect();
    std::fs::write(bench.join(r"baseline\manifest.tsv"), text)?;
    let kept: BTreeSet<&String> = m.values().collect();
    for e in std::fs::read_dir(&blobs)?.flatten() {
        let name = e.file_name().to_string_lossy().trim_end_matches(".png").to_string();
        if !kept.contains(&name) {
            std::fs::remove_file(e.path())?;
        }
    }
    Ok(n)
}

type Rect = [f32; 4];

fn rects(path: &Path) -> Vec<(String, Vec<f32>)> {
    std::fs::read_to_string(path).unwrap_or_default().lines().filter_map(|l| {
        let mut f = l.split_whitespace();
        Some((f.next()?.to_string(), f.map(|v| v.parse().unwrap_or(0.0)).collect()))
    }).collect()
}

fn overlap(a: Rect, b: Rect) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn screens(spec: &str) -> Vec<Rect> {
    spec.split(';').filter_map(|s| {
        let v: Vec<f32> = s.split(',').filter_map(|n| n.parse().ok()).collect();
        (v.len() == 5).then(|| [v[0], v[1], v[0] + v[2], v[1] + v[3]])
    }).collect()
}

pub fn check(bench: &Path, out: &Path, walls: &Path, ran: &[Ran], unknown: &[String]) -> Report {
    let base = manifest(bench);
    let city = png::load(&walls.join(Wall::City.file())).expect("city wallpaper");
    let mut findings = Vec::new();
    let mut renders = Vec::new();
    for k in unknown {
        findings.push(Finding { kind: "unknown-key", run: "-".into(), surface: "-".into(), detail: format!("{k}: no look accepts it, the option was renamed or dropped") });
    }
    // what every run of the main groups should draw: the union over the reference runs
    let expected: BTreeSet<String> = ran.iter().filter(|r| r.job.group == "pair").flat_map(|r| pngs(&out.join("runs").join(&r.job.id))).collect();
    for r in ran {
        let (j, dir) = (&r.job, out.join("runs").join(&r.job.id));
        if let Some(e) = &r.error {
            findings.push(Finding { kind: "run-error", run: j.id.clone(), surface: "-".into(), detail: e.clone() });
        }
        let surfaces = pngs(&dir);
        if matches!(j.group, "palette" | "option" | "screens") {
            let absent = std::fs::read_to_string(dir.join("absent.txt")).unwrap_or_default();
            for s in expected.iter().filter(|s| !surfaces.contains(s) && !absent.lines().any(|a| a == s.as_str())) {
                // a setting may take a widget off on purpose; the run is told, not failed
                findings.push(Finding { kind: "missing-surface", run: j.id.clone(), surface: s.clone(), detail: "drawn by the reference runs, not by this one".into() });
            }
        }
        folder_labels(j, &dir, &mut findings);
        let placed = rects(&dir.join("placed.txt"));
        let bars = rects(&dir.join("bars.txt"));
        layout(j, &placed, &bars, &mut findings);
        for s in surfaces {
            let path = dir.join(format!("{s}.png"));
            let mut notes = Vec::new();
            let status = if !j.baselined() {
                Status::Measured
            } else if let Some(h) = base.get(&(j.id.clone(), s.clone())) {
                diff(bench, out, &j.id, &s, &path, h, &placed)
            } else {
                Status::New
            };
            if let Status::Changed(p) = status {
                notes.push(format!("changed: {p:.3} % of pixels"));
                findings.push(Finding { kind: "changed", run: j.id.clone(), surface: s.clone(), detail: format!("{p:.3} % of pixels differ from the baseline") });
            }
            if j.wall == Wall::City && !matches!(j.group, "layout" | "reads") {
                let texts = dir.join(format!("{s}.texts"));
                if texts.exists() {
                    for (kind, detail) in text_checks(j, &s, &path, &texts, &bars, &city) {
                        notes.push(format!("{kind}: {detail}"));
                        findings.push(Finding { kind, run: j.id.clone(), surface: s.clone(), detail });
                    }
                }
            }
            renders.push(Render { run: j.id.clone(), surface: s.clone(), status, base: base.get(&(j.id.clone(), s)).cloned(), findings: notes });
        }
    }
    // the run's own findings show on its desk
    for f in &findings {
        if matches!(f.kind, "overlap" | "offscreen" | "run-error") {
            if let Some(r) = renders.iter_mut().find(|r| r.run == f.run && r.surface == "desk") {
                r.findings.push(format!("{}: {}", f.kind, f.detail));
            }
        }
    }
    let glass = glass(out, walls, ran, &mut findings);
    if ran.iter().any(|r| r.job.group == "reads") {
        let file = std::fs::read_to_string(reads_file(bench)).unwrap_or_default().replace('\r', "");
        match read_table(out) {
            Some(t) if t != file => findings.push(Finding { kind: "reads", run: "rd-*".into(), surface: "-".into(), detail: format!("the widgets read other tokens than reads.txt says, `approve --only reads` writes them:\n{t}") }),
            Some(_) => {}
            None => findings.push(Finding { kind: "reads", run: "rd-*".into(), surface: "-".into(), detail: "a reads run left no picture".into() }),
        }
    }
    Report { renders, findings, glass }
}

fn reads_file(bench: &Path) -> std::path::PathBuf {
    bench.join(r"..\..\common\src\theme\reads.txt")
}

/// Per desktop widget, the shared tokens a `reads` run showed it following: some picture differs from its base's.
fn read_table(out: &Path) -> Option<String> {
    let runs = out.join("runs");
    let mut seen: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for j in matrix::jobs().into_iter().filter(|j| j.group == "reads" && j.tags.contains_key("element")) {
        let base = runs.join(if j.id.ends_with("-off") { "rd-base-off" } else { "rd-base" });
        let mut differs = false;
        for s in matrix::READ_SURFACES {
            let load = |d: &Path| png::load(&d.join(format!("{s}.png")));
            match (load(&base), load(&runs.join(&j.id))) {
                (Some(a), Some(b)) => differs |= (a.w, a.h) != (b.w, b.h) || (0..a.h).flat_map(|y| (0..a.w).map(move |x| (x, y))).filter(|&(x, y)| (0..4).any(|c| a.at(x, y)[c].abs_diff(b.at(x, y)[c]) > 24)).nth(8).is_some(),
                (None, None) => {}
                _ => return None,
            }
        }
        let keys = seen.entry(j.tags["element"].clone()).or_default();
        if differs && !keys.contains(&j.tags["option"]) {
            keys.push(j.tags["option"].clone());
        }
    }
    Some(matrix::WIDGETS_READ.iter().map(|e| format!("{}\t{}\n", e.name(), seen.get(e.name()).map_or(String::new(), |k| k.join(" ")))).collect())
}

/// Writes what the last `reads` runs showed into reads.txt; false when they are not all there.
pub fn approve_reads(bench: &Path, out: &Path) -> std::io::Result<bool> {
    let Some(t) = read_table(out) else { return Ok(false) };
    std::fs::write(reads_file(bench), t)?;
    Ok(true)
}

/// Pixels against the baseline blob `h`: a channel more than 24 apart counts. X/// time, so its place is left out.
fn diff(bench: &Path, out: &Path, run: &str, s: &str, path: &Path, h: &str, placed: &[(String, Vec<f32>)]) -> Status {
    let Ok(bytes) = std::fs::read(path) else { return Status::New };
    if sha(&bytes) == h {
        return Status::Same;
    }
    let (Some(cur), Some(old)) = (png::decode(&bytes), png::load(&bench.join(format!(r"baseline\blobs\{h}.png")))) else { return Status::New };
    if (cur.w, cur.h) != (old.w, old.h) {
        return Status::Changed(100.0);
    }
    let mask: Vec<Rect> = if s == "desk" { placed.iter().filter(|(n, _)| n == "clock").map(|(_, v)| [v[0] - 2.0, v[1] - 2.0, v[2] + (v[2] - v[0]) * 0.5, v[3] + 2.0]).collect() } else { Vec::new() };
    let mut img = Image::new(cur.w, cur.h, [0, 0, 0, 255]);
    let mut changed = 0usize;
    for y in 0..cur.h {
        for x in 0..cur.w {
            let (a, b) = (cur.at(x, y), old.at(x, y));
            let masked = mask.iter().any(|m| (x as f32) >= m[0] && (x as f32) < m[2] && (y as f32) >= m[1] && (y as f32) < m[3]);
            let far = (0..4).any(|c| a[c].abs_diff(b[c]) > 24);
            if far && !masked {
                changed += 1;
                img.set(x, y, [255, 0, 255, 255]);
            } else {
                let g = ((a[0] as u32 + a[1] as u32 + a[2] as u32) / 9) as u8;
                img.set(x, y, [g, g, g, 255]);
            }
        }
    }
    if changed <= 8 {
        return Status::Same;
    }
    let d = out.join("diff").join(run);
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join(format!("{s}.png")), png::encode(&img));
    Status::Changed(changed as f32 * 100.0 / (cur.w * cur.h) as f32)
}

/// Across the screen, the dock's two folders, the recycle bin and the downloads, each show their size under their icon,
/// clear of the tile's frame.
fn folder_labels(j: &matrix::Job, dir: &Path, findings: &mut Vec<Finding>) {
    let across = matches!(j.tags.get("side").map(String::as_str), Some("bottom" | "top"));
    if !matches!(j.group, "pair" | "palette") || !across {
        return;
    }
    let texts = std::fs::read_to_string(dir.join("dock.texts")).unwrap_or_default();
    let sizes: Vec<Vec<&str>> = texts.lines().map(|l| l.splitn(6, '\t').collect::<Vec<_>>()).filter(|f| f.len() == 6 && f[5].chars().any(|c| c.is_ascii_digit()) && (f[5].ends_with('O') || f[5].ends_with('B'))).collect();
    if sizes.len() < 2 {
        findings.push(Finding { kind: "dock-label", run: j.id.clone(), surface: "dock".into(), detail: format!("{} of the 2 folder sizes shown", sizes.len()) });
    }
    let Some(raw) = png::load(&dir.join("dock.png")) else { return };
    let img = raw.over(&Image::new(raw.w, raw.h, [0, 0, 0, 255]), 0, 0);
    let least = least_label(j);
    for f in sizes {
        let b: Vec<f32> = f[..4].iter().map(|v| v.parse().unwrap_or(0.0)).collect();
        if b[3] - b[1] < least {
            findings.push(Finding { kind: "dock-label", run: j.id.clone(), surface: "dock".into(), detail: format!("\"{}\" is {:.1} px tall, under the {least:.1} px a size is ever set at", f[5], b[3] - b[1]) });
        }
        let ink = u32::from_str_radix(f[4], 16).map_or([0.0; 3], |c| [(c >> 24) as f32, (c >> 16 & 255) as f32, (c >> 8 & 255) as f32]);
        // a frame touching the text counts: the box grows by the air a label keeps
        let m = CLEAR;
        if let Some(n) = foreign(&img, b[0] - m, b[1] - m, b[2] + m, b[3] + m, ink) {
            findings.push(Finding { kind: "dock-label", run: j.id.clone(), surface: "dock".into(), detail: format!("\"{}\" meets its tile's frame: {n} px of another ink in its box", f[5]) });
        }
    }
}

/// The least font size, px, the run's dock sets a folder's size at, in its family and at its scale. A text box is at
/// least as tall.
fn least_label(j: &matrix::Job) -> f32 {
    let family = j.tags.get("family").map_or("corpo", String::as_str);
    let scale = j.tags.get("dpi").and_then(|d| d.trim_end_matches('%').parse::<f32>().ok()).map_or(1.0, |p| p / 100.0);
    winrust_common::theme::Setup::parse(&format!("family={family}")).look(None).dock().label_min * scale
}

/// The pixels in the box from (`x0`, `y0`) to (`x1`, `y1`) that are neither its background, the box's commonest colour,
/// nor `ink` blended over it: a frame, a rim or another drawing crossing the text. None when there are only a few.
fn foreign(img: &Image, x0: f32, y0: f32, x1: f32, y1: f32, ink: [f32; 3]) -> Option<usize> {
    let (x0, y0, x1, y1) = (x0.max(0.0) as usize, y0.max(0.0) as usize, (x1.ceil() as usize).min(img.w), (y1.ceil() as usize).min(img.h));
    let px: Vec<[f32; 3]> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| img.at(x, y)).map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]).collect();
    let mut counts = BTreeMap::new();
    for p in &px {
        *counts.entry(p.map(|v| v as u8 >> 3)).or_insert(0) += 1;
    }
    let bg = counts.into_iter().max_by_key(|e| e.1)?.0.map(|v| (v << 3) as f32 + 4.0);
    // the distance from a pixel to the line from the background to the ink, in RGB
    let d = [ink[0] - bg[0], ink[1] - bg[1], ink[2] - bg[2]];
    let len = d.iter().map(|v| v * v).sum::<f32>().max(1.0);
    let off = |p: &[f32; 3]| {
        let t = ((0..3).map(|k| (p[k] - bg[k]) * d[k]).sum::<f32>() / len).clamp(0.0, 1.0);
        (0..3).map(|k| (p[k] - bg[k] - d[k] * t).powi(2)).sum::<f32>().sqrt()
    };
    let n = px.iter().filter(|p| off(p) > FOREIGN).count();
    (n > FOREIGN_PX).then_some(n)
}

/// How far from the background-to-ink line a pixel stands before it is another ink, and how many such make a collision.
const FOREIGN: f32 = 48.0;
const FOREIGN_PX: usize = 4;
/// The air a label keeps around its box, px.
const CLEAR: f32 = 2.0;

/// Widgets over one another or under a bar of their screen, and anything past its screen's edge.
fn layout(j: &matrix::Job, placed: &[(String, Vec<f32>)], bars: &[(String, Vec<f32>)], findings: &mut Vec<Finding>) {
    let scr = screens(&j.screens);
    let Some(&main) = scr.first() else { return };
    let r4 = |v: &[f32]| [v[0], v[1], v[2], v[3]];
    let mut all: Vec<(String, Rect)> = placed.iter().filter(|(_, v)| v.len() >= 4).map(|(n, v)| (n.clone(), r4(v))).collect();
    all.extend(bars.iter().filter(|(_, v)| v.len() >= 5 && v[4] == main[0]).map(|(n, v)| (n.clone(), r4(v))));
    for a in 0..all.len() {
        for b in a + 1..all.len() {
            let ((na, ra), (nb, rb)) = (&all[a], &all[b]);
            if na == "action" && nb == "action" {
                continue;
            }
            if overlap(*ra, *rb) {
                findings.push(Finding { kind: "overlap", run: j.id.clone(), surface: format!("{na} {nb}"), detail: format!("{na} {ra:?} covers {nb} {rb:?}") });
            }
        }
    }
    let past = |r: Rect, s: Rect| r[0] < s[0] - 1.0 || r[1] < s[1] - 1.0 || r[2] > s[2] + 1.0 || r[3] > s[3] + 1.0;
    for (n, v) in placed.iter().filter(|(_, v)| v.len() >= 4) {
        if past(r4(v), [0.0, 0.0, main[2] - main[0], main[3] - main[1]]) {
            findings.push(Finding { kind: "offscreen", run: j.id.clone(), surface: format!("{n} desk"), detail: format!("{n} {:?} leaves the screen", r4(v)) });
        }
    }
    for (n, v) in bars.iter().filter(|(_, v)| v.len() >= 5) {
        if let Some(&s) = scr.iter().find(|s| s[0] == v[4])
            && past(r4(v), s)
        {
            findings.push(Finding { kind: "offscreen", run: j.id.clone(), surface: format!("{n} bars"), detail: format!("{n} {:?} leaves its screen {s:?}", r4(v)) });
        }
    }
}

/// `c` is the palette's dim `d`, or that dim moved part of the way to the text `t` where the wallpaper asked for more.
fn dimmed(c: &[f32], d: [f32; 3], t: [f32; 3]) -> bool {
    let along = |k: usize| t[k] - d[k];
    let len = (0..3).map(|k| along(k) * along(k)).sum::<f32>();
    let share = if len > 0.0 { ((0..3).map(|k| (c[k] - d[k]) * along(k)).sum::<f32>() / len).clamp(0.0, 1.0) } else { 0.0 };
    share < 0.9 && (0..3).all(|k| (c[k] - d[k] - share * along(k)).abs() < 0.12)
}

fn lum(c: [f32; 3]) -> f32 {
    let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// Luma of the encoded values, where a glyph's coverage shows.
fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn ratio(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn rgb(p: [u8; 4]) -> [f32; 3] {
    [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]
}

fn hex(c: [f32; 3]) -> String {
    c.iter().map(|v| format!("{:02X}", (v * 255.0).round() as u8)).collect()
}

/// Where a surface stands over the wallpaper: the bars where the shell put them, the popups above the dock's middle.
fn backdrop_at(s: &str, img: &Image, bars: &[(String, Vec<f32>)]) -> (i64, i64) {
    // a bar of another screen is named after that screen's left edge: `dock-2560`, `dock--1920`
    let head = s.split('-').next().unwrap_or(s);
    let rest = s[head.len()..].trim_start_matches('-');
    let other = !rest.is_empty() && rest.parse::<i64>().is_ok();
    let bar = bars.iter().find(|(n, v)| v.len() >= 5 && v[4] == 0.0 && *n == head && !other);
    match bar {
        Some((_, v)) => (v[0] as i64, v[1] as i64),
        None => (((REF_W - img.w.min(REF_W)) / 2) as i64, (REF_H as i64 - img.h as i64 - 90).max(0)),
    }
}

/// Contrast of each text against what is around it, texts past their picture and texts cut short.
fn text_checks(j: &matrix::Job, s: &str, path: &Path, texts: &Path, bars: &[(String, Vec<f32>)], city: &Image) -> Vec<(&'static str, String)> {
    let Some(raw) = png::load(path) else { return Vec::new() };
    let (x, y) = backdrop_at(s, &raw, bars);
    let img = if s == "desk" { raw } else { raw.over(city, x, y) };
    use winrust_common::theme::{Element, Setup};
    let setup = Setup::parse(&j.look.iter().map(|(k, v)| format!("{k}={v}\n")).collect::<String>());
    let roles = setup.look(None).roles;
    let unit = |c: u32| [(c & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, ((c >> 16) & 255) as f32 / 255.0];
    let (dim, text_role) = (unit(roles.dim), unit(roles.text));
    // the rail's far ends fade to its faintest place: a depth cue, not a word to read
    let rail = setup.look(Some(Element::Rail)).rail();
    let ghost = rail.list.2.max(rail.aside.2);
    let mut out = Vec::new();
    for line in std::fs::read_to_string(texts).unwrap_or_default().lines() {
        let f: Vec<&str> = line.splitn(6, '\t').collect();
        if f.len() < 6 || f[5].trim().is_empty() {
            continue;
        }
        let b: Vec<f32> = f[..4].iter().map(|v| v.parse().unwrap_or(0.0)).collect();
        let text = f[5];
        if b[0] < -2.0 || b[1] < -2.0 || b[2] > img.w as f32 + 2.0 || b[3] > img.h as f32 + 2.0 {
            out.push(("text-overflow", format!("\"{text}\" at {:.0},{:.0}-{:.0},{:.0} passes the {}x{} picture", b[0], b[1], b[2], b[3], img.w, img.h)));
        }
        let (x0, y0, x1, y1) = (b[0].max(0.0) as usize, b[1].max(0.0) as usize, (b[2] as usize).min(img.w), (b[3] as usize).min(img.h));
        if x1 <= x0 + 1 || y1 <= y0 + 1 {
            continue;
        }
        // the background: the median of a ring 1 to 3 px around the box
        let mut ring: [Vec<u8>; 3] = Default::default();
        for yy in y0.saturating_sub(3)..(y1 + 3).min(img.h) {
            for xx in x0.saturating_sub(3)..(x1 + 3).min(img.w) {
                if xx < x0 || xx >= x1 || yy < y0 || yy >= y1 {
                    let p = img.at(xx, yy);
                    (0..3).for_each(|c| ring[c].push(p[c]));
                }
            }
        }
        if ring[0].is_empty() {
            continue;
        }
        let bg = ring.map(|mut v| {
            v.sort_unstable();
            v[v.len() / 2] as f32 / 255.0
        });
        let colour = (f[4].len() == 8).then(|| (0..4).map(|i| u8::from_str_radix(&f[4][i * 2..i * 2 + 2], 16).unwrap_or(0) as f32 / 255.0).collect::<Vec<_>>());
        let (fg, alpha) = match &colour {
            Some(c) => ([0, 1, 2].map(|k| c[k] * c[3] + bg[k] * (1.0 - c[3])), c[3]),
            // a text laid as a picture: its ink is the pixel farthest from the background
            None => {
                let mut best = (0.0, bg);
                for yy in y0..y1 {
                    for xx in x0..x1 {
                        let p = rgb(img.at(xx, yy));
                        let d = (lum(p) - lum(bg)).abs();
                        if d > best.0 {
                            best = (d, p);
                        }
                    }
                }
                (best.1, 1.0)
            }
        };
        // ghosts (the rail's far ends, the dim echoes of the glitch) are decoration
        if (alpha * 255.0).round() <= (ghost * 255.0).round() {
            continue;
        }
        let large = y1 - y0 >= 30;
        // a text laid as a picture is dim when its measured ink is
        let is_dim = alpha < 0.95 || dimmed(colour.as_deref().unwrap_or(&fg), dim, text_role);
        let need = if is_dim || large { 3.0 } else { 4.5 };
        let r = ratio(fg, bg);
        if r < need {
            out.push(("contrast", format!("\"{text}\" {r:.2}:1 < {need}:1, #{} on #{}", hex(fg), hex(bg))));
        }
        // cut short: the ink stops well before the end of the box (a clip narrower than the text); not for text set
        // on end, nor a contrast too low to find the ink
        let chars = text.trim_end().chars().count();
        let (lf, lb) = (lum(fg), lum(bg));
        if chars >= 3 && (x1 - x0) >= 20 && (y1 - y0) < (x1 - x0) && (lf - lb).abs() > 0.08 {
            // coverage shows in the encoded values, not in linear light; a picture's ink may run through several
            // colours, a gradient's dark end included: any of them off the background counts
            let (ef, eb) = (luma(fg), luma(bg));
            let ink = |xx: usize| {
                (y0..y1).any(|yy| {
                    let p = rgb(img.at(xx, yy));
                    if colour.is_some() { (luma(p) - eb) / (ef - eb) > 0.45 } else { (0..3).map(|k| (p[k] - bg[k]).powi(2)).sum::<f32>().sqrt() * 255.0 > FOREIGN }
                })
            };
            if let Some(last) = (x0..x1).rev().find(|&xx| ink(xx)) {
                let gap = (x1 - 1 - last) as f32;
                let char_w = (x1 - x0) as f32 / chars as f32;
                if gap > (1.6 * char_w).max(6.0) {
                    out.push(("text-cut", format!("\"{text}\": the ink stops {gap:.0} px before its {:.0} px box ends", (x1 - x0) as f32)));
                }
            }
        }
    }
    out
}

/// T: how much of the wallpaper the plate lets through (the white wallpaper's run minus the black one's, median).
/// S: how much of the 12 px stripes survives (1 sharp, 0 all blurred), phase free, per unit of T.
fn glass(out: &Path, walls: &Path, ran: &[Ran], findings: &mut Vec<Finding>) -> Vec<String> {
    let (Some(stripes), Some(bands)) = (png::load(&walls.join(Wall::Stripes.file())), png::load(&walls.join(Wall::Bands.file()))) else { return Vec::new() };
    let flat = |c: u8| Image::new(REF_W, REF_H, [c, c, c, 255]);
    let (black, white) = (flat(0), flat(255));
    let mut keys: Vec<String> = ran.iter().filter(|r| r.job.group == "glass").map(|r| r.job.id.rsplit_once('-').unwrap().0.to_string()).collect();
    keys.dedup();
    let mut rows = Vec::new();
    let mut by_key: HashMap<String, BTreeMap<&str, (f32, f32, f32)>> = HashMap::new();
    for key in &keys {
        // the coarse bands where the run has them, else the stripes again
        let coarse = out.join("runs").join(format!("{key}-bands"));
        let dirs = ["black", "white", "stripes"].map(|w| out.join("runs").join(format!("{key}-{w}")));
        let dirs = [dirs[0].clone(), dirs[1].clone(), dirs[2].clone(), if coarse.is_dir() { coarse } else { dirs[2].clone() }];
        let has_bands = dirs[3] != dirs[2];
        let under = png::load(&dirs[3].join("under-glass.img"));
        let placed = rects(&dirs[0].join("placed.txt"));
        let bars = rects(&dirs[0].join("bars.txt"));
        let mut cells = Vec::new();
        let mut got = BTreeMap::new();
        for name in ["gauges", "rail-menu", "dock", "tray", "start", "fly-sound", "menu", "rail-context", "osd"] {
            let measured = if let Some((_, v)) = placed.iter().find(|(n, _)| n == name) {
                let r = [v[0] as usize + 14, v[1] as usize + 14, (v[2] as usize).saturating_sub(14), (v[3] as usize).saturating_sub(14)];
                let imgs: Option<Vec<Image>> = dirs.iter().map(|d| png::load(&d.join("desk.png"))).collect();
                imgs.map(|i| (measure(&i[0], &i[1], &i[2], &stripes, r, (0, 0), STRIPES).zip(measure(&i[0], &i[1], &i[3], &bands, r, (0, 0), BANDS)), under.as_ref().and_then(|u| placed_at(&i[0], &i[3], u, r, (0, 0)))))
            } else {
                let imgs: Option<Vec<Image>> = dirs.iter().map(|d| png::load(&d.join(format!("{name}.png")))).collect();
                imgs.map(|i| {
                    let (x, y) = backdrop_at(name, &i[0], &bars);
                    let (b, w, s, c) = (i[0].over(&black, x, y), i[1].over(&white, x, y), i[2].over(&stripes, x, y), i[3].over(&bands, x, y));
                    // inside the plate: the opaque part of the picture, 8 px in
                    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
                    for yy in 0..i[0].h {
                        for xx in 0..i[0].w {
                            if i[0].at(xx, yy)[3] > 200 {
                                (x0, y0, x1, y1) = (x0.min(xx), y0.min(yy), x1.max(xx), y1.max(yy));
                            }
                        }
                    }
                    let r = [x0 + 8, y0 + 8, x1.saturating_sub(8), y1.saturating_sub(8)];
                    (measure(&b, &w, &s, &stripes, r, (x, y), STRIPES).zip(measure(&b, &w, &c, &bands, r, (x, y), BANDS)), under.as_ref().and_then(|u| placed_at(&b, &c, u, r, (x, y))))
                })
            };
            let (measured, fits) = measured.unwrap_or((None, None));
            if let Some((dx, k)) = fits.filter(|&(dx, k)| has_bands && k > GLASS_SEEN && dx.abs() > GLASS_SLIP) {
                findings.push(Finding { kind: "glass", run: key.clone(), surface: name.to_string(), detail: format!("the glass is not the wallpaper beneath: it matches the blurred copy best {dx} px away ({k:.2})") });
            }
            match measured {
                Some(((t, s), (_, c))) => {
                    cells.push(if has_bands { format!("{name} T {:.0} % S {s:.2} S{BANDS} {c:.2}", t * 100.0) } else { format!("{name} T {:.0} % S {s:.2}", t * 100.0) });
                    got.insert(name, (t, s, c));
                }
                None => cells.push(format!("{name} -")),
            }
        }
        let on = key.starts_with("gs-") || key.ends_with("-on");
        for (name, (t, s, _)) in &got {
            if *t > 0.05 && *t < 0.95 {
                if on && *s > 0.6 {
                    findings.push(Finding { kind: "glass", run: key.clone(), surface: name.to_string(), detail: format!("glass on but the wallpaper shows sharp through it: T {:.0} %, S {s:.2}", t * 100.0) });
                }
                if !on && *s < 0.5 {
                    findings.push(Finding { kind: "glass", run: key.clone(), surface: name.to_string(), detail: format!("glass off but the wallpaper shows blurred: T {:.0} %, S {s:.2}", t * 100.0) });
                }
            }
        }
        rows.push(format!("{key} | {}", cells.join(" | ")));
        by_key.insert(key.clone(), got);
    }
    if let (Some(a), Some(b)) = (by_key.get("gs-0"), by_key.get("gs-100")) {
        for name in ["dock", "tray", "gauges", "start"] {
            if let (Some(x), Some(y)) = (a.get(name), b.get(name))
                && (x.0 - y.0).abs() < 0.03
                && (x.1 - y.1).abs() < 0.1
                && (x.2 - y.2).abs() < 0.1
            {
                findings.push(Finding { kind: "glass", run: "gs-0 / gs-100".into(), surface: name.into(), detail: format!("glass strength 0 and 100 look alike: T {:.0} / {:.0} %, S {:.2} / {:.2}, S{BANDS} {:.2} / {:.2}", x.0 * 100.0, y.0 * 100.0, x.1, y.1, x.2, y.2) });
            }
        }
    }
    rows
}

/// Below this match, too little of the copy shows through a plate to tell where it was taken.
const GLASS_SEEN: f32 = 0.2;
/// How far (px along x) the best match may stand from the plate's own place: the blurred copy's own rounding.
const GLASS_SLIP: i64 = 8;

/// Where along x, within half a band of the plate's own place, what shows through it best matches the blurred
/// copy, and how well: the bands run on the diagonal, so a slip either way shows along x.
fn placed_at(b: &Image, c: &Image, under: &Image, r: [usize; 4], at: (i64, i64)) -> Option<(i64, f32)> {
    let half = (BANDS / 2) as i64;
    (-half..half).step_by(4).filter_map(|dx| Some((dx, fit(b, c, under, r, (at.0 + dx, at.1))?))).max_by(|a, b| a.1.total_cmp(&b.1))
}

/// How closely what shows through a plate in `r` (the bands render `c` less the black one `b`) follows the shell's
/// blurred copy `under` at the same place on the screen, the pictures standing at `at`: Pearson's r, `None` where
/// the copy is too flat to tell.
fn fit(b: &Image, c: &Image, under: &Image, r: [usize; 4], at: (i64, i64)) -> Option<f32> {
    let [x0, y0, x1, y1] = r;
    if x1 <= x0 + 8 || y1 <= y0 + 8 || x1 > b.w || y1 > b.h || under.w < 2 || under.h < 2 {
        return None;
    }
    let l = |p: [u8; 4]| (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0;
    let down = REF_W as f32 / under.w as f32;
    // the copy is drawn stretched with linear filtering: sampled the same way
    let copy = |x: f32, y: f32| {
        let (fx, fy) = ((x / down - 0.5).clamp(0.0, (under.w - 1) as f32), (y / down - 0.5).clamp(0.0, (under.h - 1) as f32));
        let (ix, iy) = ((fx as usize).min(under.w - 2), (fy as usize).min(under.h - 2));
        let (tx, ty) = (fx - ix as f32, fy - iy as f32);
        let row = |y: usize| l(under.at(ix, y)) * (1.0 - tx) + l(under.at(ix + 1, y)) * tx;
        row(iy) * (1.0 - ty) + row(iy + 1) * ty
    };
    let (mut n, mut sx, mut sy, mut sxx, mut syy, mut sxy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for y in y0..y1 {
        for x in x0..x1 {
            let seen = (l(c.at(x, y)) - l(b.at(x, y))) as f64;
            let want = copy((at.0 + x as i64) as f32 + 0.5, (at.1 + y as i64) as f32 + 0.5) as f64;
            (n, sx, sy, sxx, syy, sxy) = (n + 1.0, sx + seen, sy + want, sxx + seen * seen, syy + want * want, sxy + seen * want);
        }
    }
    let (vx, vy) = (sxx / n - (sx / n).powi(2), syy / n - (sy / n).powi(2));
    // a copy within ten levels over the whole plate says nothing of where it was taken
    if vy < 100.0 || vx <= 0.0 {
        return None;
    }
    Some(((sxy / n - sx / n * sy / n) / (vx * vy).sqrt()) as f32)
}

/// T and S inside `r` (x0, y0, x1, y1 of the pictures) of the black, white and stripes renders; `at`: where the
/// pictures stand over the wallpaper, for the stripes they hide.
fn measure(b: &Image, w: &Image, s: &Image, stripes: &Image, r: [usize; 4], at: (i64, i64), period: usize) -> Option<(f32, f32)> {
    let [x0, y0, x1, y1] = r;
    if x1 <= x0 + 8 || y1 <= y0 + 8 || x1 > b.w || y1 > b.h {
        return None;
    }
    let l = |i: &Image, x: usize, y: usize| {
        let p = i.at(x, y);
        (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0
    };
    let mut ts = Vec::new();
    let (mut amp, mut amp_ref) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
    for y in y0..y1 {
        for x in x0..x1 {
            ts.push((l(w, x, y) - l(b, x, y)) / 255.0);
            let phase = -2.0 * std::f32::consts::PI * (x + y) as f32 / period as f32;
            let (c, sn) = (phase.cos(), phase.sin());
            let v = l(s, x, y);
            amp = (amp.0 + v * c, amp.1 + v * sn);
            let (sx, sy) = ((at.0 + x as i64).clamp(0, REF_W as i64 - 1) as usize, (at.1 + y as i64).clamp(0, REF_H as i64 - 1) as usize);
            let rv = l(stripes, sx, sy);
            amp_ref = (amp_ref.0 + rv * c, amp_ref.1 + rv * sn);
        }
    }
    ts.sort_by(|a, b| a.total_cmp(b));
    let t = ts[ts.len() / 2];
    let s = if t > 0.01 { amp.0.hypot(amp.1) / amp_ref.0.hypot(amp_ref.1).max(1e-3) / t } else { f32::NAN };
    Some((t, s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_taken_elsewhere_is_found_where_it_matches() {
        let band = |x: usize, y: usize| if (x + y) % BANDS < BANDS / 2 { 255 } else { 0 };
        let down = 4;
        let mut under = Image::new(REF_W / down, REF_H / down, [0, 0, 0, 255]);
        for y in 0..under.h {
            for x in 0..under.w {
                let v = band(x * down, y * down);
                under.set(x, y, [v, v, v, 255]);
            }
        }
        let (at, slip) = ((800i64, 600i64), 20usize);
        let (b, mut c) = (Image::new(200, 120, [0, 0, 0, 255]), Image::new(200, 120, [0, 0, 0, 255]));
        for y in 0..c.h {
            for x in 0..c.w {
                let v = band(at.0 as usize + x + slip, at.1 as usize + y) / 2;
                c.set(x, y, [v, v, v, 255]);
            }
        }
        let r = [8, 8, 192, 112];
        let (dx, k) = placed_at(&b, &c, &under, r, at).unwrap();
        assert!((dx - slip as i64).abs() <= 4 && k > 0.8, "{dx} {k}");
    }

    #[test]
    fn a_frame_through_a_label_is_another_ink() {
        let mut img = Image::new(40, 12, [10, 10, 12, 255]);
        for x in 5..30 {
            img.set(x, 6, [154, 150, 143, 255]);
            img.set(x, 7, [82, 80, 77, 255]); // antialiased: on the way from the background to the ink
        }
        let ink = [154.0, 150.0, 143.0];
        assert_eq!(foreign(&img, 0.0, 0.0, 40.0, 12.0, ink), None);
        for y in 0..12 {
            img.set(34, y, [224, 20, 47, 255]);
        }
        assert_eq!(foreign(&img, 0.0, 0.0, 40.0, 12.0, ink), Some(12));
    }

    #[test]
    fn dim_moved_toward_the_text_is_still_dim() {
        let (d, t) = ([0.6; 3], [0.9; 3]);
        assert!(dimmed(&[0.6; 3], d, t) && dimmed(&[0.8; 3], d, t));
        assert!(!dimmed(&[0.9; 3], d, t), "the text itself");
        assert!(!dimmed(&[0.8, 0.2, 0.2], d, t), "an accent");
    }

    #[test]
    fn contrast_follows_wcag() {
        assert!((ratio([0.0; 3], [1.0; 3]) - 21.0).abs() < 0.01);
        assert!((ratio([0.5; 3], [0.5; 3]) - 1.0).abs() < 0.001);
    }

    #[test]
    fn a_plate_that_hides_half_the_stripes_is_measured() {
        let stripes = Wall::Stripes.make();
        let flat = |c: u8| Image::new(REF_W, REF_H, [c, c, c, 255]);
        // a plate of grey 100 letting half of the wallpaper through, unblurred
        let mix = |w: &Image| {
            let mut o = Image::new(64, 64, [0; 4]);
            for y in 0..64 {
                for x in 0..64 {
                    let p = w.at(x, y);
                    let v = (p[0] as u32 / 2 + 50) as u8;
                    o.set(x, y, [v, v, v, 255]);
                }
            }
            o
        };
        let (t, s) = measure(&mix(&flat(0)), &mix(&flat(255)), &mix(&stripes), &stripes, [4, 4, 60, 60], (0, 0), STRIPES).unwrap();
        assert!((t - 0.5).abs() < 0.01, "{t}");
        assert!((s - 1.0).abs() < 0.05, "{s}");
    }
}
