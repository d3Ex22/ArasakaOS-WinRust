//! The wallpapers of `%LOCALAPPDATA%\ArasakaOS-Data\Wallpapers`, as the previous theme drew them. A panorama (ratio 2.5 or more) is
//! cut in thirds over the screens: the main screen gets the middle third and its neighbours the side thirds. Otherwise
//! each screen gets a picture of its own. The pictures on screen are kept in `state.json` across restarts.
use crate::config;
use winrust_common::wall_glass;
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};
use windows::{
    Win32::{
        Foundation::{GENERIC_READ, HWND, LPARAM, RECT, WPARAM},
        Graphics::Imaging::*,
        System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize},
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::{HSTRING, Result},
};

/// One screen's cut: its size and premultiplied BGRA pixels.
pub struct Cut {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
    /// The picture's file name.
    pub name: String,
}

/// The cuts of the last draw, one per screen from left to right, waiting for the UI thread, and whether only the glass
/// asked for them.
pub static READY: Mutex<Option<(Vec<Option<Cut>>, bool)>> = Mutex::new(None);

fn folder() -> PathBuf {
    config::dir().join("Wallpapers")
}

fn state() -> PathBuf {
    config::dir().join("state.json")
}

fn files() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(folder())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["jpg", "jpeg", "png", "bmp"].contains(&e.to_lowercase().as_str())))
        .collect();
    out.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    out
}

fn save(walls: &[PathBuf]) {
    let names: Vec<String> = walls.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
    let _ = config::write_whole(&state(), &crate::groups::with_strings("", "walls", &names));
}

/// The pictures on screen last time, if they still fit these screens.
fn current(screens: usize) -> Option<Vec<PathBuf>> {
    let walls: Vec<PathBuf> = crate::groups::strings(&std::fs::read_to_string(state()).ok()?, "walls").into_iter().map(|n| folder().join(n)).collect();
    (walls.len() == screens && walls.iter().all(|p| p.exists())).then_some(walls)
}

/// A small random source, seeded from the clock: enough for picking pictures and drawing effects.
pub struct Dice(u64);

impl Dice {
    pub fn new() -> Self {
        if arasaka_ui::film::on() {
            return Self::seeded(1);
        }
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
        Self(t | 1)
    }

    /// The same rolls for the same `seed`.
    pub fn seeded(seed: u64) -> Self {
        Self(seed | 1)
    }

    /// A roll in 0..1.
    pub fn unit(&mut self) -> f32 {
        self.below(u16::MAX as usize) as f32 / u16::MAX as f32
    }

    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }

    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
    }
}

/// A draw unlike the pictures on screen: one panorama for every screen, or a different picture per screen.
fn pick(screens: usize, now: &[PathBuf], files: &[PathBuf], pano: impl Fn(&Path) -> bool, dice: &mut Dice) -> Vec<PathBuf> {
    if files.is_empty() || screens == 0 {
        return Vec::new();
    }
    let fresh: Vec<&PathBuf> = files.iter().filter(|f| !now.contains(f)).collect();
    let pool: Vec<&PathBuf> = if fresh.is_empty() { files.iter().collect() } else { fresh };
    let first = pool[dice.below(pool.len())].clone();
    if screens == 1 || pano(&first) {
        return vec![first; screens];
    }
    let mut singles: Vec<&PathBuf> = files.iter().filter(|f| **f != first && !pano(f)).collect();
    dice.shuffle(&mut singles);
    singles.sort_by_key(|f| now.contains(f));
    let mut out = vec![first.clone()];
    out.extend((1..screens).map(|i| singles.get(i - 1).map_or(first.clone(), |f| (*f).clone())));
    dice.shuffle(&mut out);
    out
}

/// Which third of a panorama screen `i` (from the left) shows, `main` being the main screen.
fn slice(n: usize, main: usize, i: usize) -> u32 {
    match n {
        1 => 1,
        3 => i as u32,
        _ if i == main => 1,
        _ if i < main => 0,
        _ => 2,
    }
}

/// The part of a picture whose content is `content` that covers a `w` x `h` screen: a panorama is scaled as a whole to
/// cover three such screens side by side, so the cuts still meet, and this screen shows its third.
fn source(content: RECT, w: u32, h: u32, third: Option<u32>) -> RECT {
    let (cw, ch) = ((content.right - content.left) as f32, (content.bottom - content.top) as f32);
    let across = if third.is_some() { w as f32 * 3.0 } else { w as f32 };
    let s = (across / cw).max(h as f32 / ch);
    let x = third.unwrap_or(0) as f32 * w as f32 + (cw * s - across) / 2.0;
    let y = (ch * s - h as f32) / 2.0;
    let left = content.left + (x / s).round() as i32;
    let top = content.top + (y / s).round() as i32;
    RECT { left, top, right: (left + (w as f32 / s).round() as i32).min(content.right), bottom: (top + (h as f32 / s).round() as i32).min(content.bottom) }
}

/// The picture without the flat black bands some carry (letterbox or side bars): edges are trimmed while nearly every
/// pixel of the row or column is black, a quarter of each side at most. `stride`: the bytes from one row to the next.
fn content(px: &[u8], stride: usize, w: usize, h: usize) -> RECT {
    let black = |x: usize, y: usize| {
        let i = y * stride + x * 4;
        (px[i] as u32 + px[i + 1] as u32 + px[i + 2] as u32) < 30
    };
    let row = |y: usize| {
        let (n, d) = (0..w).step_by(4).fold((0, 0), |(n, d), x| (n + 1, d + black(x, y) as u32));
        d * 100 >= n * 97
    };
    let col = |x: usize, y0: usize, y1: usize| {
        let (n, d) = (y0..y1).step_by(4).fold((0, 0), |(n, d), y| (n + 1, d + black(x, y) as u32));
        n > 0 && d * 100 >= n * 97
    };
    let (mut top, mut bottom, mut left, mut right) = (0, h, 0, w);
    while top < h / 4 && row(top) {
        top += 1;
    }
    while bottom > h - h / 4 && row(bottom - 1) {
        bottom -= 1;
    }
    while left < w / 4 && col(left, top, bottom) {
        left += 1;
    }
    while right > w - w / 4 && col(right - 1, top, bottom) {
        right -= 1;
    }
    RECT { left: left as i32, top: top as i32, right: right as i32, bottom: bottom as i32 }
}

pub fn wic() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn frame(f: &IWICImagingFactory, p: &Path) -> Result<IWICBitmapFrameDecode> {
    unsafe { f.CreateDecoderFromFilename(&HSTRING::from(p.as_os_str()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?.GetFrame(0) }
}

/// A picture held in memory (a PNG, a cover), in the pixel format Direct2D draws.
pub fn decode(f: &IWICImagingFactory, bytes: &[u8]) -> Result<IWICFormatConverter> {
    unsafe {
        let stream = windows::Win32::UI::Shell::SHCreateMemStream(Some(bytes)).ok_or_else(windows::core::Error::from_thread)?;
        pbgra(f, &f.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?)
    }
}

fn pbgra(f: &IWICImagingFactory, frame: &IWICBitmapFrameDecode) -> Result<IWICFormatConverter> {
    unsafe {
        let conv = f.CreateFormatConverter()?;
        conv.Initialize(frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        Ok(conv)
    }
}

/// `src` scaled to `w` x `h`, as pixels.
pub fn scaled(f: &IWICImagingFactory, src: &IWICBitmapSource, w: u32, h: u32) -> Result<Vec<u8>> {
    unsafe {
        let scale = f.CreateBitmapScaler()?;
        scale.Initialize(src, w, h, WICBitmapInterpolationModeHighQualityCubic)?;
        let mut px = vec![0u8; (w * h * 4) as usize];
        scale.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
        Ok(px)
    }
}

/// Panorama or not, from the file's header; unreadable files count as plain pictures.
fn is_pano(f: &IWICImagingFactory, p: &Path) -> bool {
    let (mut w, mut h) = (0, 0);
    frame(f, p).and_then(|fr| unsafe { fr.GetSize(&mut w, &mut h) }).is_ok() && h > 0 && w as f32 / h as f32 >= 2.5
}

/// Decodes a picture once and cuts it for every screen that shows it.
fn cut(f: &IWICImagingFactory, p: &Path, screens: &[(u32, u32, Option<u32>)]) -> Result<Vec<Cut>> {
    unsafe {
        let whole = f.CreateBitmapFromSource(&pbgra(f, &frame(f, p)?)?, WICBitmapCacheOnLoad)?;
        let (mut w, mut h) = (0, 0);
        whole.GetSize(&mut w, &mut h)?;
        let c = {
            let lock = whole.Lock(&WICRect { X: 0, Y: 0, Width: w as i32, Height: h as i32 }, WICBitmapLockRead.0 as u32)?;
            let (mut size, mut data) = (0, std::ptr::null_mut());
            lock.GetDataPointer(&mut size, &mut data)?;
            content(std::slice::from_raw_parts(data, size as usize), lock.GetStride()? as usize, w as usize, h as usize)
        };
        let mut out = Vec::new();
        for &(sw, sh, third) in screens {
            let r = source(c, sw, sh, third);
            let clip = f.CreateBitmapClipper()?;
            clip.Initialize(&whole, &WICRect { X: r.left, Y: r.top, Width: r.right - r.left, Height: r.bottom - r.top })?;
            let pixels = scaled(f, &clip, sw, sh)?;
            out.push(Cut { w: sw, h: sh, pixels, name: p.file_name().unwrap_or_default().to_string_lossy().into_owned() });
        }
        Ok(out)
    }
}

/// Draws the pictures of `screens` (rect, main) from left to right, in the background, then posts `msg` to `to`.
/// `fresh`: a new draw; otherwise the pictures saved last time, if any. `remember`: saves the draw for the next start.
/// `glass_only`: the pictures are for the glass alone, the screens keep theirs. Loads asked while one runs fold into
/// one: only one picture set is decoded at a time, and the last ask wins, a load for the screens over one for glass.
pub fn load(screens: Vec<(RECT, bool)>, fresh: bool, remember: bool, glass_only: bool, to: HWND, msg: u32) {
    let mut q = QUEUE.lock().unwrap();
    let was = q.1.take();
    let glass_only = glass_only && was.as_ref().is_none_or(|j| j.glass_only);
    let (fresh, remember) = (fresh || was.as_ref().is_some_and(|j| j.fresh), remember || was.is_some_and(|j| j.remember));
    q.1 = Some(Job { screens, fresh, remember, glass_only, to: to.0 as isize, msg });
    if std::mem::replace(&mut q.0, true) {
        return;
    }
    drop(q);
    std::thread::spawn(|| {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let f = wic();
        while let Some(job) = next_job() {
            if let Ok(f) = &f {
                draw(f, job);
            }
        }
        drop(f);
        unsafe { CoUninitialize() };
    });
}

struct Job {
    screens: Vec<(RECT, bool)>,
    fresh: bool,
    remember: bool,
    glass_only: bool,
    to: isize,
    msg: u32,
}

/// Whether a load thread runs, and the load waiting for it.
static QUEUE: Mutex<(bool, Option<Job>)> = Mutex::new((false, None));

fn next_job() -> Option<Job> {
    let mut q = QUEUE.lock().unwrap();
    let job = q.1.take();
    q.0 = job.is_some();
    job
}

fn draw(f: &IWICImagingFactory, Job { screens, fresh, remember, glass_only, to, msg }: Job) {
    let n = screens.len();
    let saved = current(n);
    let walls = match (fresh, saved) {
        (false, Some(w)) => w,
        (_, saved) => pick(n, &saved.unwrap_or_default(), &files(), |p| is_pano(f, p), &mut Dice::new()),
    };
    if remember {
        save(&walls);
    }
    let main = screens.iter().position(|s| s.1).unwrap_or(0);
    let mut cuts: Vec<Option<Cut>> = (0..n).map(|_| None).collect();
    for (k, p) in walls.iter().enumerate() {
        if walls[..k].contains(p) {
            continue;
        }
        let pano = is_pano(f, p);
        let mine: Vec<usize> = (0..n).filter(|&i| walls[i] == *p).collect();
        let sizes: Vec<(u32, u32, Option<u32>)> = mine
            .iter()
            .map(|&i| {
                let r = screens[i].0;
                ((r.right - r.left) as u32, (r.bottom - r.top) as u32, pano.then(|| slice(n.min(3), main, i)))
            })
            .collect();
        if let Ok(done) = cut(f, p, &sizes) {
            for (i, c) in mine.into_iter().zip(done) {
                cuts[i] = Some(c);
            }
        }
    }
    publish(&screens, &cuts);
    keep(&mut READY.lock().unwrap(), cuts, glass_only);
    unsafe {
        let _ = PostMessageW(Some(HWND(to as *mut _)), msg, WPARAM(0), LPARAM(0));
    }
}

/// Leaves the blurred copies for the other programs whose windows show glass: the settings.
fn publish(screens: &[(RECT, bool)], cuts: &[Option<Cut>]) {
    let panes: Vec<_> = screens
        .iter()
        .zip(cuts)
        .filter_map(|((s, _), c)| {
            let c = c.as_ref()?;
            Some(wall_glass::Pane::new((s.left, s.top, s.right, s.bottom), &c.pixels, c.w as usize, c.h as usize))
        })
        .collect();
    let _ = wall_glass::write(&wall_glass::file(), &panes);
}

/// Puts a draw in `ready`; one for glass alone never replaces one for the screens still waiting, which brings the
/// glass too.
fn keep<T>(ready: &mut Option<(T, bool)>, cuts: T, glass_only: bool) {
    if !(glass_only && ready.as_ref().is_some_and(|r| !r.1)) {
        *ready = Some((cuts, glass_only));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draw_for_the_screens_is_never_lost_to_one_for_glass() {
        let mut ready = None;
        keep(&mut ready, 1, false);
        keep(&mut ready, 2, true);
        assert_eq!(ready, Some((1, false)));
        keep(&mut ready, 3, false);
        assert_eq!(ready, Some((3, false)));
        ready = None;
        keep(&mut ready, 4, true);
        keep(&mut ready, 5, false);
        assert_eq!(ready, Some((5, false)));
    }

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn saved_names_come_back_as_written() {
        let names = vec!["Night [4K].jpg".to_string(), "Cyber, nuit \"2\".jpg".to_string()];
        let json = crate::groups::with_strings("", "walls", &names);
        assert_eq!(crate::groups::strings(&json, "walls"), names);
        assert!(crate::groups::strings("{}", "walls").is_empty());
    }

    #[test]
    fn a_panorama_covers_every_screen_and_others_differ() {
        let files = [p("a.jpg"), p("b.jpg"), p("pano.jpg")];
        let pano = |f: &Path| f == Path::new("pano.jpg");
        for seed in 1..40 {
            let w = pick(2, &[], &files, pano, &mut Dice(seed));
            assert_eq!(w.len(), 2);
            if w.contains(&p("pano.jpg")) {
                assert_eq!(w[0], w[1]);
            } else {
                assert_ne!(w[0], w[1]);
            }
        }
    }

    #[test]
    fn the_main_screen_shows_the_middle_third() {
        assert_eq!((slice(2, 1, 0), slice(2, 1, 1)), (0, 1));
        assert_eq!((slice(2, 0, 0), slice(2, 0, 1)), (1, 2));
        assert_eq!((slice(3, 1, 0), slice(3, 1, 2)), (0, 2));
    }

    #[test]
    fn cuts_cover_the_screen_with_the_right_part() {
        let content = RECT { left: 0, top: 0, right: 3840, bottom: 1080 };
        assert_eq!(source(content, 1280, 1080, None), RECT { left: 1280, top: 0, right: 2560, bottom: 1080 });
        assert_eq!(source(content, 1280, 1080, Some(2)), RECT { left: 2560, top: 0, right: 3840, bottom: 1080 });
        let flat = RECT { left: 0, top: 100, right: 1920, bottom: 980 };
        let r = source(flat, 1920, 1080, None);
        assert_eq!((r.top, r.bottom), (100, 980));
    }

    #[test]
    fn black_bands_are_trimmed() {
        let (w, h) = (40, 40);
        let mut px = vec![0u8; w * h * 4];
        for y in 5..35 {
            for x in 0..w {
                px[(y * w + x) * 4] = 200;
            }
        }
        let c = content(&px, w * 4, w, h);
        assert_eq!((c.top, c.bottom, c.left, c.right), (5, 35, 0, 40));
    }
}
