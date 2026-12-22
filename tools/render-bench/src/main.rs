//! ArasakaOS render bench. Runs `arasaka-shell --snapshot` over the option matrix (matrix.rs), each run in its own
//! sandbox with the bench's data only, then checks the renders (checks.rs) and writes out/index.html (gallery.rs). The
//! settings runs take topbar.exe beside the shell, the app runs the three apps' exes. Commands: `USAGE`.
mod checks;
mod films;
mod gallery;
mod matrix;
mod png;

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub struct Ran {
    pub job: matrix::Job,
    pub secs: f32,
    /// What went wrong with the run itself: a crash, a timeout, a missing surface.
    pub error: Option<String>,
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

const USAGE: &str = "usage: render-bench [approve | soak | films] [--only a,b] [--jobs N] [--shell path] [--out dir] [--cycles N] [--family f]
  (no command)  runs the matrix, the checks and the gallery
  approve       takes the renders in the out folder as the baseline
  soak          runs one sandboxed shell through N cycles of uses and prints its memory after each;
                with --starts, plays each start-up, idle and change of picture once and prints what it costs instead
  films         films every choice of every animation slot and checks they look different; --only takes slot names
  --only a,b    keeps the runs whose name or group contains one of the words
  --jobs N      runs N shells at once
  --shell path  the arasaka-shell.exe to test; topbar.exe is taken beside it
  --out dir     writes runs, diffs and gallery there instead of out\\
  --family f    the family the animations are filmed in, corpo unless given
  --frames      films keep each frame too, as large as on the screen, beside the sheets
  --stirred     films with what comes when a hand plays them: the click's release, the pointer moving, the clock
";

/// Every argument known and every option given its value; an empty Err asks for the usage alone.
fn check_args(args: &[String]) -> Result<(), String> {
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" | "/?" => return Err(String::new()),
            "approve" | "soak" | "films" if i == 0 => {}
            "--stirred" | "--frames" | "--starts" => {}
            "--only" | "--jobs" | "--shell" | "--out" | "--cycles" | "--family" => {
                if args.get(i + 1).is_none_or(|v| v.starts_with("--")) {
                    return Err(format!("{} needs a value", args[i]));
                }
                i += 1;
            }
            a => return Err(format!("unknown argument {a}")),
        }
        i += 1;
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = check_args(&args) {
        if !e.is_empty() {
            eprintln!("render-bench: {e}");
        }
        print!("{}", USAGE);
        std::process::exit(if e.is_empty() { 0 } else { 2 });
    }
    let bench = Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf();
    let repo = bench.join(r"..\..");
    let out = arg(&args, "--out").map(PathBuf::from).unwrap_or_else(|| bench.join("out"));
    let only: Vec<String> = arg(&args, "--only").map(|s| s.split(',').map(str::to_string).collect()).unwrap_or_default();
    let wanted = |j: &matrix::Job| only.is_empty() || only.iter().any(|w| j.id.contains(w.as_str()) || j.group == w);
    if args.first().is_some_and(|a| a == "approve") {
        if matrix::jobs().iter().any(|j| j.group == "reads" && wanted(j)) {
            match checks::approve_reads(&bench, &out) {
                Ok(true) => println!("reads.txt written"),
                Ok(false) => println!("reads.txt kept: the reads runs are not all there"),
                Err(e) => fail(&format!("reads.txt: {e}")),
            }
        }
        match checks::approve(&bench, &out, &matrix::jobs().into_iter().filter(|j| wanted(j) && j.baselined()).collect::<Vec<_>>()) {
            Ok(n) => println!("baseline: {n} renders approved"),
            Err(e) => fail(&format!("approve: {e}")),
        }
        return;
    }
    let shell = arg(&args, "--shell").map(PathBuf::from).unwrap_or_else(|| repo.join(r"target\release\arasaka-shell.exe"));
    let workers: usize = arg(&args, "--jobs").and_then(|v| v.parse().ok()).unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(2, 8)));
    let jobs: Vec<matrix::Job> = matrix::jobs().into_iter().filter(|j| wanted(j)).collect();
    let unknown = matrix::unknown_keys(&jobs);
    for d in ["runs", "diff", "work"] {
        let _ = std::fs::remove_dir_all(out.join(d));
    }
    // the shell under test is copied with its fonts: a build during the run does not change it halfway
    let bin = out.join("bin");
    let frozen = bin.join("arasaka-shell.exe");
    let beside = ["topbar.exe"].into_iter().chain(matrix::APPS);
    if let Err(e) = std::fs::create_dir_all(bin.join("fonts"))
        .and_then(|_| std::fs::copy(&shell, &frozen))
        .and_then(|_| beside.clone().try_for_each(|x| std::fs::copy(shell.with_file_name(x), bin.join(x)).map(drop)))
        .and_then(|_| copy_dir(&repo.join(r"arasaka\fonts"), &bin.join("fonts")))
    {
        fail(&format!("cannot copy {} and {} beside it: {e}", shell.display(), beside.collect::<Vec<_>>().join(", ")));
    }
    let walls = out.join("walls");
    if let Err(e) = matrix::write_walls(&walls) {
        fail(&format!("wallpapers: {e}"));
    }
    if args.first().is_some_and(|a| a == "soak") {
        let cycles: u64 = arg(&args, "--cycles").and_then(|v| v.parse().ok()).unwrap_or(30);
        match soak(&frozen, &walls, &out, cycles, args.iter().any(|a| a == "--starts")) {
            Ok(table) => print!("{table}"),
            Err(e) => fail(&format!("soak: {e}")),
        }
        return;
    }
    if args.first().is_some_and(|a| a == "films") {
        match films::run(&frozen, &walls, &out, &only, &arg(&args, "--family").unwrap_or_else(|| "corpo".into()), args.iter().any(|a| a == "--stirred"), args.iter().any(|a| a == "--frames"), workers) {
            Ok((said, alike)) => {
                print!("{said}");
                println!("sheets: {}", out.join("films").display());
                std::process::exit(i32::from(alike > 0));
            }
            Err(e) => fail(&format!("films: {e}")),
        }
    }
    let started = Instant::now();
    let total = jobs.len();
    println!("{total} runs on {workers} workers, shell {}", shell.display());
    let queue = Arc::new(Mutex::new(jobs.into_iter().rev().collect::<Vec<_>>()));
    let done = Arc::new(Mutex::new(Vec::new()));
    let threads: Vec<_> = (0..workers)
        .map(|_| {
            let (queue, done, frozen, walls, out) = (queue.clone(), done.clone(), frozen.clone(), walls.clone(), out.clone());
            std::thread::spawn(move || {
                loop {
                    let Some(job) = queue.lock().unwrap().pop() else { break };
                    let t = Instant::now();
                    let error = run(&job, &frozen, &walls, &out).err();
                    let ran = Ran { job, secs: t.elapsed().as_secs_f32(), error };
                    let mut d = done.lock().unwrap();
                    d.push(ran);
                    if d.len() % 25 == 0 || d.len() == total {
                        println!("{} / {total} runs, {:.0} s", d.len(), started.elapsed().as_secs_f32());
                    }
                }
            })
        })
        .collect();
    for t in threads {
        let _ = t.join();
    }
    let _ = std::fs::remove_dir_all(out.join("work"));
    let mut ran = Arc::try_unwrap(done).ok().unwrap().into_inner().unwrap();
    ran.sort_by(|a, b| a.job.id.cmp(&b.job.id));
    let render_secs = started.elapsed().as_secs_f32();
    let report = checks::check(&bench, &out, &walls, &ran, &unknown);
    gallery::write(&bench, &out, &ran, &report);
    let errors = ran.iter().filter(|r| r.error.is_some()).count();
    println!(
        "{total} runs in {render_secs:.0} s ({errors} failed), {} renders: {} unchanged, {} changed, {} new. Findings: {}. Total {:.0} s",
        report.renders.len(),
        report.renders.iter().filter(|r| r.status == checks::Status::Same).count(),
        report.renders.iter().filter(|r| matches!(r.status, checks::Status::Changed(_))).count(),
        report.renders.iter().filter(|r| r.status == checks::Status::New).count(),
        report.summary(),
        started.elapsed().as_secs_f32()
    );
    println!("gallery: {}", out.join("index.html").display());
}

/// The base look with glass on, every test wallpaper to draw from, and the shell in `--soak`: its table, also left in
/// out\soak.tsv.
fn soak(shell: &Path, walls: &Path, out: &Path, cycles: u64, starts: bool) -> Result<String, String> {
    let job = matrix::jobs().into_iter().find(|j| j.id == "rd-base").ok_or("no rd-base run")?;
    let run = Sandboxed::new(&job, walls, out)?;
    copy_dir(walls, &run.work.join(r"la\ArasakaOS-Data\Wallpapers")).map_err(|e| e.to_string())?;
    let table = out.join("soak.tsv");
    let _ = std::fs::remove_file(&table);
    let status = run.command(shell, &job).arg("--soak").arg(&table).arg(cycles.to_string()).args(starts.then_some("starts")).status().map_err(|e| format!("start: {e}"))?;
    let text = std::fs::read_to_string(&table).map_err(|e| format!("{} ({status}): {e}", table.display()))?;
    Ok(text)
}

fn fail(msg: &str) -> ! {
    eprintln!("render-bench: {msg}");
    std::process::exit(1)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(from)? {
        let e = e?;
        if e.file_type()?.is_file() {
            std::fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// A run's folder: the settings the shell reads, and where it writes; gone once the run is over.
struct Sandboxed {
    work: PathBuf,
    snap: PathBuf,
}

impl Sandboxed {
    fn new(job: &matrix::Job, walls: &Path, out: &Path) -> Result<Self, String> {
        let work = out.join("work").join(&job.id);
        let snap = work.join("snap");
        std::fs::create_dir_all(&snap).map_err(|e| e.to_string())?;
        job.sandbox(&work, walls).map_err(|e| format!("sandbox: {e}"))?;
        Ok(Self { work, snap })
    }

    /// `exe` on this folder's settings only.
    fn command(&self, exe: &Path, job: &matrix::Job) -> Command {
        let mut c = Command::new(exe);
        c.env("ProgramData", self.work.join("pd")).env("LOCALAPPDATA", self.work.join("la")).env("APPDATA", self.work.join("ad")).env("ARASAKA_BENCH", "1").env("ARASAKA_SCREENS", &job.screens);
        c
    }

    /// Runs `cmd` to its end, two minutes at most: its exit code.
    fn wait(&self, mut cmd: Command) -> Result<Option<i32>, String> {
        let said = std::fs::File::options().create(true).append(true).open(self.work.join("stderr.txt")).map_err(|e| e.to_string())?;
        let mut child = cmd.stdout(std::process::Stdio::null()).stderr(said).spawn().map_err(|e| format!("start: {e}"))?;
        let t = Instant::now();
        loop {
            if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
                return Ok(s.code());
            }
            if t.elapsed() > Duration::from_secs(120) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("timeout after 120 s".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The last thing it wrote on its error output; Windows' own words may hold line ends.
    fn said(&self) -> String {
        std::fs::read_to_string(self.work.join("stderr.txt")).unwrap_or_default().lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" ").trim().to_string()
    }
}

impl Drop for Sandboxed {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.work);
    }
}

/// One run: the sandbox, the shell, then its raw pictures turned into PNG under out/runs/<id>, the dock's animation
/// frames joined into filmstrips.
fn run(job: &matrix::Job, shell: &Path, walls: &Path, out: &Path) -> Result<(), String> {
    let bench = Sandboxed::new(job, walls, out)?;
    let snap = &bench.snap;
    let cmds: Vec<Command> = if job.settings() {
        let mut c = bench.command(&shell.with_file_name("topbar.exe"), job);
        c.args(["--settings", "--page", "all", "--expand", "--search", if job.lang == Some("en") { "glass" } else { "verre" }]);
        vec![c]
    } else if job.apps() {
        matrix::APPS.iter().map(|x| bench.command(&shell.with_file_name(x), job)).collect()
    } else {
        vec![bench.command(shell, job)]
    };
    let mut code = Some(0);
    for mut cmd in cmds {
        cmd.arg("--snapshot").arg(snap);
        let c = bench.wait(cmd)?;
        if c != Some(0) {
            code = c;
        }
    }
    let dest = out.join("runs").join(&job.id);
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    let mut frames: Vec<(String, png::Image)> = Vec::new();
    let mut n = 0;
    for e in std::fs::read_dir(snap).map_err(|e| e.to_string())?.flatten() {
        let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        if let Some(stem) = name.strip_suffix(".raw") {
            let Some((surface, size)) = stem.rsplit_once('-') else { continue };
            let Some((w, h)) = size.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) else { continue };
            // the layout and reads runs are checked on a few pictures: the others would only take room
            if !job.keeps(surface) || (job.group != "glass" && surface == "under-glass") {
                continue;
            }
            let raw = std::fs::read(&p).map_err(|e| e.to_string())?;
            let img = png::Image::from_bgra_premul(w, h, &raw);
            // the shell's blurred wallpaper: what the glass check compares the plates with, not a render
            if surface == "under-glass" {
                std::fs::write(dest.join("under-glass.img"), png::encode(&img)).map_err(|e| e.to_string())?;
                continue;
            }
            if surface.starts_with("anim-") {
                frames.push((surface.to_string(), img));
                continue;
            }
            std::fs::write(dest.join(format!("{surface}.png")), png::encode(&img)).map_err(|e| e.to_string())?;
            n += 1;
        } else if (name.ends_with(".texts") && !name.starts_with("anim-")) || name.ends_with(".txt") {
            std::fs::copy(&p, dest.join(&name)).map_err(|e| e.to_string())?;
        }
    }
    frames.sort_by(|a, b| a.0.cmp(&b.0));
    for (film, imgs) in filmstrips(frames) {
        std::fs::write(dest.join(format!("{film}.png")), png::encode(&imgs)).map_err(|e| e.to_string())?;
        n += 1;
    }
    let said = bench.said();
    match code {
        Some(0) if n > 0 => Ok(()),
        Some(0) => Err("no picture written".into()),
        c => Err(format!("exit code {}{}", c.map_or("none".into(), |c| format!("{c:#x}")), if said.is_empty() { String::new() } else { format!(": {said}") })),
    }
}

/// `anim-<what>-<pct>` frames, sorted, side by side on a neutral grey per animation: `film-<what>`.
fn filmstrips(frames: Vec<(String, png::Image)>) -> Vec<(String, png::Image)> {
    let mut out: Vec<(String, Vec<png::Image>)> = Vec::new();
    for (name, img) in frames {
        let what = name.rsplit_once('-').map_or(name.as_str(), |(w, _)| w).trim_start_matches("anim-").to_string();
        match out.last_mut() {
            Some((w, v)) if *w == what => v.push(img),
            _ => out.push((what, vec![img])),
        }
    }
    const GAP: usize = 12;
    out.into_iter()
        .map(|(what, imgs)| {
            let (w, h) = (imgs.iter().map(|i| i.w + GAP).sum::<usize>() + GAP, imgs.iter().map(|i| i.h).max().unwrap_or(0) + 2 * GAP);
            let mut strip = png::Image::new(w, h, [92, 92, 98, 255]);
            let mut x = GAP;
            for i in &imgs {
                let grey = png::Image::new(i.w, i.h, [92, 92, 98, 255]);
                films::lay(&mut strip, &i.over(&grey, 0, 0), x, GAP);
                x += i.w + GAP;
            }
            (format!("film-{what}"), strip)
        })
        .collect()
}
