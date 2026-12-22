//! `render-bench films`: every choice of every animation slot, played by the shell as the settings window's button
//! plays it and filmed composed, everything on the screen, at the same moments. One contact sheet per slot, a row per
//! choice and time from left to right, and a check that a person tells any two choices of a slot apart.
use crate::{Sandboxed, matrix::{self, Job}, png::{self, Image}};
use std::{collections::BTreeMap, fmt::Write, path::Path, sync::Mutex};
use winrust_common::theme::Slot;

/// Two pixels differ for a person past this much on a channel.
const SEEN: u8 = 24;
/// Two moments differ when this share of what moves in the slot does, over this many pixels at least, and two choices
/// when this many moments do.
const SHARE: f32 = 0.1;
const LEAST: usize = 150;
const MOMENTS: usize = 3;
/// A frame's width on a sheet, at most.
const FRAME_W: usize = 320;
const GAP: usize = 6;
/// The frames on a line: a longer film goes on under itself.
const ACROSS: usize = 8;
const PAPER: [u8; 4] = [38, 38, 44, 255];

/// A choice filmed: its name drawn by the shell, then its frames; none when the slot played nothing.
struct Film {
    label: Image,
    frames: Vec<Image>,
    /// How many times smaller than on the screen its frames are.
    shrunk: usize,
}

/// The pixels of `a` and `b` a person sees differ.
fn seen<'a>(a: &'a Image, b: &'a Image) -> impl Iterator<Item = bool> + 'a {
    a.px.chunks_exact(4).zip(b.px.chunks_exact(4)).map(|(p, q)| (0..3).any(|c| p[c].abs_diff(q[c]) > SEEN))
}

/// How many pixels move in the slot, whatever the choice and the moment.
fn moving(films: &[Film]) -> usize {
    let mut frames = films.iter().flat_map(|f| &f.frames);
    let Some(first) = frames.next() else { return 0 };
    let mut moves = vec![false; first.w * first.h];
    for f in frames {
        moves.iter_mut().zip(seen(first, f)).for_each(|(m, s)| *m |= s);
    }
    moves.iter().filter(|m| **m).count()
}

/// Two choices, as a person tells them apart: how many moments differ, and how much at the one that differs the most,
/// as a share of the `moving` pixels, or of `least` when fewer move.
fn told(a: &Film, b: &Film, moving: usize, least: usize) -> (usize, f32) {
    let shares: Vec<f32> = a.frames.iter().zip(&b.frames).map(|(a, b)| seen(a, b).filter(|s| *s).count() as f32 / moving.max((least as f32 / SHARE) as usize) as f32).collect();
    (shares.iter().filter(|s| **s >= SHARE).count(), shares.iter().copied().fold(0.0, f32::max))
}

fn pictures(dir: &Path) -> BTreeMap<String, Image> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((what, w, h)) = name.strip_suffix(".raw").and_then(|s| s.rsplit_once('-')).and_then(|(n, s)| s.split_once('x').and_then(|(w, h)| Some((n.to_string(), w.parse().ok()?, h.parse().ok()?)))) else { continue };
        if let Ok(raw) = std::fs::read(e.path()) {
            out.insert(what, Image::from_bgra_premul(w, h, &raw));
        }
    }
    out
}

fn shoot(job: &Job, n: usize, stirred: bool, whole: bool, shell: &Path, walls: &Path, out: &Path) -> Result<Film, String> {
    let run = Sandboxed::new(job, walls, out)?;
    let mut cmd = run.command(shell, job);
    cmd.arg("--film").arg(&run.snap).arg(n.to_string()).args(stirred.then_some("stirred"));
    match run.wait(cmd)? {
        Some(0) => {}
        c => return Err(format!("{}: exit code {c:?} {}", job.id, run.said())),
    }
    let mut pics = pictures(&run.snap);
    let label = pics.remove("label").ok_or_else(|| format!("{}: no label", job.id))?;
    if whole {
        let dir = out.join("films").join(&job.id);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for (name, i) in &pics {
            std::fs::write(dir.join(format!("{name}.png")), png::encode(i)).map_err(|e| e.to_string())?;
        }
    }
    // the part of the screen is the same for all the slot's choices, so the factor is too
    let shrunk = pics.values().next().map_or(1, |i| i.w.div_ceil(FRAME_W));
    Ok(Film { label, frames: pics.into_values().map(|i| i.shrink(shrunk)).collect(), shrunk })
}

pub fn lay(sheet: &mut Image, img: &Image, x: usize, y: usize) {
    for j in 0..img.h {
        for i in 0..img.w {
            sheet.set(x + i, y + j, img.at(i, j));
        }
    }
}

/// `i` as many times larger, whole, as fits a frame's place: a dock tile is small.
fn enlarged(i: &Image) -> Image {
    let k = (FRAME_W / 2 / i.w).max(1);
    let mut out = Image::new(i.w * k, i.h * k, PAPER);
    for y in 0..out.h {
        for x in 0..out.w {
            out.set(x, y, i.at(x / k, y / k));
        }
    }
    out
}

fn sheet(films: &[Film]) -> Image {
    let films: Vec<(&Image, Vec<Image>)> = films.iter().map(|f| (&f.label, f.frames.iter().map(enlarged).collect())).collect();
    let label = films.iter().map(|f| f.0.w).max().unwrap_or(0);
    let shot = films.iter().flat_map(|f| &f.1).fold((0, 0), |m, i| (m.0.max(i.w), m.1.max(i.h)));
    let n = films.iter().map(|f| f.1.len()).max().unwrap_or(0);
    let row = (n.div_ceil(ACROSS) * (shot.1 + GAP)).max(films.iter().map(|f| f.0.h + GAP).max().unwrap_or(0));
    let mut out = Image::new(label + n.min(ACROSS) * (shot.0 + GAP) + 2 * GAP, films.len() * row + GAP, PAPER);
    for (k, f) in films.iter().enumerate() {
        let y = GAP + k * row;
        lay(&mut out, f.0, GAP, y);
        for (i, img) in f.1.iter().enumerate() {
            lay(&mut out, img, GAP + label + GAP + i % ACROSS * (shot.0 + GAP), y + i / ACROSS * (shot.1 + GAP));
        }
    }
    out
}

/// Films the slots whose name `only` holds, all when it is empty, in `family`; the sheets go to `out`\films. The
/// report, and how many pairs of choices look alike. `stirred`: the click that plays them and what follows it reach the
/// shell too. `whole`: each frame is kept too, as large as on the screen.
#[allow(clippy::too_many_arguments)]
pub fn run(shell: &Path, walls: &Path, out: &Path, only: &[String], family: &str, stirred: bool, whole: bool, workers: usize) -> Result<(String, usize), String> {
    let dir = out.join("films");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let slots: Vec<(usize, Slot)> = Slot::ALL.iter().copied().enumerate().filter(|(_, s)| only.is_empty() || only.iter().any(|o| o == s.name())).collect();
    let queue: Mutex<Vec<(usize, usize, Job)>> = Mutex::new(slots.iter().flat_map(|&(n, s)| s.variants().iter().enumerate().map(move |(k, v)| (n, k, matrix::film(s, v, family)))).rev().collect());
    let shot: Mutex<BTreeMap<(usize, usize), Result<Film, String>>> = Mutex::default();
    std::thread::scope(|t| {
        for _ in 0..workers {
            t.spawn(|| {
                loop {
                    let Some((n, k, job)) = queue.lock().unwrap().pop() else { break };
                    let film = shoot(&job, n, stirred, whole, shell, walls, out);
                    shot.lock().unwrap().insert((n, k), film);
                }
            });
        }
    });
    let mut shot = shot.into_inner().unwrap();
    let (mut said, mut alike) = (String::new(), 0);
    for (n, slot) in slots {
        let films = (0..slot.variants().len()).map(|k| shot.remove(&(n, k)).unwrap_or_else(|| Err("not filmed".into()))).collect::<Result<Vec<_>, _>>()?;
        std::fs::write(dir.join(format!("{}.png", slot.name())), png::encode(&sheet(&films))).map_err(|e| e.to_string())?;
        let sizes: Vec<_> = films.iter().flat_map(|f| &f.frames).map(|i| (i.w, i.h)).collect();
        if sizes.windows(2).any(|s| s[0] != s[1]) {
            return Err(format!("{}: not all filmed on the same part of the screen", slot.name()));
        }
        let (moves, floor) = (moving(&films), LEAST / films[0].shrunk.pow(2));
        let mut bad = Vec::new();
        let mut least = (usize::MAX, 1.0, String::new());
        for (i, a) in films.iter().enumerate() {
            for (j, b) in films.iter().enumerate().skip(i + 1) {
                // it plays one of the others each time
                if [i, j].iter().any(|&k| slot.variants()[k] == "random") {
                    continue;
                }
                let (moments, most) = told(a, b, moves, floor);
                let pair = format!("{} / {}", slot.variants()[i], slot.variants()[j]);
                if moments < MOMENTS {
                    bad.push(format!("    ALIKE {pair}: {moments} moments of {}, {:.1} % at most", a.frames.len(), most * 100.0));
                }
                if (moments, most) < (least.0, least.1) {
                    least = (moments, most, pair);
                }
            }
        }
        alike += bad.len();
        let _ = writeln!(said, "{} {}: closest {} ({} moments, {:.1} % at most)", if bad.is_empty() { "ok  " } else { "FAIL" }, slot.name(), least.2, least.0, least.1 * 100.0);
        for b in bad {
            let _ = writeln!(said, "{b}");
        }
    }
    Ok((said, alike))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(shades: [u8; 8]) -> Film {
        Film { label: Image::new(1, 1, PAPER), shrunk: 1, frames: shades.map(|s| Image::new(10, 10, [s, s, s, 255])).into() }
    }

    #[test]
    fn choices_that_differ_for_one_moment_look_alike() {
        let black = film([0; 8]);
        assert_eq!(told(&black, &film([0; 8]), 100, 4).0, 0);
        assert!(told(&black, &film([0, 0, 0, 0, 0, 0, 0, 200]), 100, 4).0 < MOMENTS);
        assert!(told(&black, &film([SEEN; 8]), 100, 4).0 < MOMENTS, "too faint to see");
        assert!(told(&black, &film([0, 0, 90, 120, 200, 0, 0, 0]), 100, 4).0 >= MOMENTS);
    }

    #[test]
    fn a_few_pixels_are_not_a_difference() {
        let (a, mut b) = (film([0; 8]), film([0; 8]));
        b.frames.iter_mut().for_each(|f| f.set(0, 0, [255; 4]));
        assert!(told(&a, &b, 100, 4).0 < MOMENTS);
    }
}
