//! Now playing, in the bottom right corner of the main screen as the previous theme drew it: the media session Windows
//! shows in its own volume flyout, with its cover, title, artist, three buttons and the track position.
use crate::{
    bar::{FONT, Look},
    rail,
    skin::Skin,
    wall,
    widgets::Kept,
};
use winrust_common::{style::Side, theme::{self, Corner, Cut, Element, Family, PlayerDims}};
use arasaka_ui::{D2D_RECT_F, DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, Dc, Gpu, ID2D1Bitmap1, ID2D1Brush, Instant, Slide, Slides, Surface, Text, rect, rgba};
use std::{
    sync::{Arc, Mutex, OnceLock, atomic::{AtomicBool, Ordering::Relaxed}, mpsc},
    time::Duration,
};
use windows::{
    Foundation::TypedEventHandler,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Storage::Streams::{DataReader, IRandomAccessStreamReference},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Graphics::{Direct2D::D2D1_ANTIALIAS_MODE_ALIASED, Imaging::*},
        System::{Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize}, SystemInformation::GetSystemTimeAsFileTime},
        UI::{Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK}, WindowsAndMessaging::PostMessageW},
    },
    core::Result,
};
use windows_numerics::Matrix3x2;

/// Windows reports a browser's play or pause a few seconds late: the button keeps what the click asked for until the
/// reported state agrees, this long at most.
const HOLD: Duration = Duration::from_secs(8);

#[derive(Clone)]
pub struct Now {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// Seconds into the track at `at`, and its length; 0 when the player gives none.
    pub pos: f64,
    pub at: Instant,
    pub dur: f64,
    /// Which of previous, play or pause, next the player takes.
    pub can: [bool; 3],
    /// The cover, `px` square premultiplied BGRA, shared between reads of the same track.
    pub art: Option<Arc<Vec<u8>>>,
}

/// The newest read, `None` inside when nothing plays.
pub static READY: Mutex<Option<Option<Now>>> = Mutex::new(None);
/// The apps whose session plays right now, by app id; the shown session may be another, paused one.
pub static PLAYING: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Set while the main screen is covered: the track is not read, only which apps play.
pub static AWAY: AtomicBool = AtomicBool::new(false);
/// Set while no one would see or hear the player: locked, the screens off, or an app fullscreen. The watch then sleeps
/// longest; its events still wake it.
pub static NEEDLESS: AtomicBool = AtomicBool::new(false);
/// Set when the manager names another current session: two tabs of one browser share an app id.
static SWITCHED: AtomicBool = AtomicBool::new(false);
static SOON: OnceLock<Mutex<mpsc::Sender<()>>> = OnceLock::new();

/// Reads the session on a thread of its own, woken by the player's own events and soon after a button; `msg` comes to
/// `notify` when what shows must change. Players do not always tell when they pause, hence the polling while one plays.
pub fn watch(px: i32, notify: HWND, msg: u32) {
    let (tx, rx) = mpsc::channel();
    if SOON.set(Mutex::new(tx)).is_err() {
        return;
    }
    let notify = notify.0 as isize;
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // what was published last: a drift too small for one read adds up against it
        let mut last: Option<Now> = None;
        let (mut art_key, mut art) = (String::new(), None);
        let mut manager = None;
        let mut followed = None;
        let mut wait = FIRST_WAIT;
        loop {
            if rx.recv_timeout(wait).is_ok() {
                std::thread::sleep(Duration::from_millis(400));
                while rx.try_recv().is_ok() {}
            }
            if manager.is_none() {
                manager = Manager::RequestAsync().and_then(|m| m.join()).ok();
                if let Some(m) = &manager {
                    let _ = m.SessionsChanged(&TypedEventHandler::new(|_, _| wake()));
                    let _ = m.CurrentSessionChanged(&TypedEventHandler::new(|_, _| {
                        SWITCHED.store(true, Relaxed);
                        wake()
                    }));
                }
            }
            let Some(m) = &manager else {
                wait = longer(wait);
                continue;
            };
            let Ok(sessions) = m.GetSessions() else {
                // Windows' media service ended: only a new manager reaches the next one
                (manager, followed, wait) = (None, None, longer(wait));
                PLAYING.lock().unwrap().clear();
                continue;
            };
            follow(m, &mut followed, SWITCHED.swap(false, Relaxed));
            // read even while the main screen is covered: smart idle asks whether a maximized video plays
            let playing = playing_apps(m);
            let away = AWAY.load(Relaxed);
            wait = pause_for(sessions.Size().unwrap_or(0), !playing.is_empty(), away, NEEDLESS.load(Relaxed));
            *PLAYING.lock().unwrap() = playing;
            if away {
                continue;
            }
            let now = read(m).ok().flatten().map(|(mut n, thumb)| {
                let key = format!("{}|{}", n.title, n.artist);
                // players often send the cover after the title: decoded once it comes, a failed one not tried again
                if key != art_key {
                    art_key = if thumb.is_some() { key } else { String::new() };
                    art = thumb.and_then(|t| cover(&t, px).ok()).map(Arc::new);
                }
                n.art = art.clone();
                n
            });
            if !moved_on(&last, &now) {
                continue;
            }
            last = now.clone();
            *READY.lock().unwrap() = Some(now);
            unsafe {
                let _ = PostMessageW(Some(HWND(notify as *mut _)), msg, WPARAM(0), LPARAM(0));
            }
        }
    });
}

/// The wait before Windows' media service is asked for again, the first time: it may still be starting.
const FIRST_WAIT: Duration = Duration::from_secs(2);

/// The wait after `wait` found no media service.
fn longer(wait: Duration) -> Duration {
    (wait * 2).min(pause_for(0, false, false, false))
}

/// How long the watch sleeps when no event wakes it: a player may pause without telling, so a playing one is read
/// often while it shows; smart idle asks for the playing apps every 10 s at most. While `needless`, rarely.
fn pause_for(sessions: u32, playing: bool, away: bool, needless: bool) -> Duration {
    Duration::from_secs(match () {
        _ if sessions == 0 || needless => 30,
        _ if playing && !away => 2,
        _ => 10,
    })
}

/// The current session, with the handlers that wake the watch when it plays, pauses or changes track.
struct Followed {
    id: String,
    session: Session,
    tokens: (i64, i64),
}

impl Drop for Followed {
    fn drop(&mut self) {
        let _ = self.session.RemovePlaybackInfoChanged(self.tokens.0);
        let _ = self.session.RemoveMediaPropertiesChanged(self.tokens.1);
    }
}

/// Follows the manager's current session, leaving the one followed before; `switched`: it changed, even within one app.
fn follow(m: &Manager, followed: &mut Option<Followed>, switched: bool) {
    let session = m.GetCurrentSession().ok();
    let id = session.as_ref().and_then(|s| s.SourceAppUserModelId().ok()).map(|h| h.to_string());
    if !switched && followed.as_ref().map(|f| &f.id) == id.as_ref() {
        return;
    }
    *followed = None;
    let (Some(session), Some(id)) = (session, id) else { return };
    let Ok(a) = session.PlaybackInfoChanged(&TypedEventHandler::new(|_, _| wake())) else { return };
    match session.MediaPropertiesChanged(&TypedEventHandler::new(|_, _| wake())) {
        Ok(b) => *followed = Some(Followed { id, session, tokens: (a, b) }),
        Err(_) => {
            let _ = session.RemovePlaybackInfoChanged(a);
        }
    }
}

fn wake() -> Result<()> {
    soon();
    Ok(())
}

/// A new read worth showing: another track or state, or a position off by more than the time since `last` explains.
fn moved_on(last: &Option<Now>, now: &Option<Now>) -> bool {
    match (last, now) {
        (Some(a), Some(b)) => {
            let same = a.title == b.title && a.artist == b.artist && a.playing == b.playing && a.can == b.can && a.dur == b.dur && a.art.is_some() == b.art.is_some();
            !same || (b.pos - a.pos - if a.playing { (b.at - a.at).as_secs_f64() } else { 0.0 }).abs() > 1.5
        }
        (a, b) => a.is_some() != b.is_some(),
    }
}

fn session() -> Result<Session> {
    Manager::RequestAsync()?.join()?.GetCurrentSession()
}

fn playing_apps(m: &Manager) -> Vec<String> {
    let Ok(sessions) = m.GetSessions() else { return Vec::new() };
    sessions
        .into_iter()
        .filter(|s| s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|st| st == Status::Playing))
        .filter_map(|s| s.SourceAppUserModelId().ok().map(|id| id.to_string().to_lowercase()))
        .collect()
}

/// The current track, with its cover when the player gave one.
fn read(m: &Manager) -> Result<Option<(Now, Option<IRandomAccessStreamReference>)>> {
    let Ok(s) = m.GetCurrentSession() else { return Ok(None) };
    let p = s.TryGetMediaPropertiesAsync()?.join()?;
    let title = p.Title()?.to_string();
    if title.is_empty() {
        return Ok(None);
    }
    let info = s.GetPlaybackInfo()?;
    let playing = info.PlaybackStatus()? == Status::Playing;
    let c = info.Controls()?;
    let can = [c.IsPreviousEnabled()?, c.IsPlayPauseToggleEnabled()? || c.IsPlayEnabled()? || c.IsPauseEnabled()?, c.IsNextEnabled()?];
    let tl = s.GetTimelineProperties()?;
    let secs = |ticks: i64| ticks as f64 / 1e7;
    let mut pos = secs(tl.Position()?.Duration);
    let dur = secs(tl.EndTime()?.Duration - tl.StartTime()?.Duration);
    let updated = tl.LastUpdatedTime()?.UniversalTime;
    if playing && updated > 0 {
        let ft = unsafe { GetSystemTimeAsFileTime() };
        pos += secs(((ft.dwHighDateTime as i64) << 32 | ft.dwLowDateTime as i64) - updated).max(0.0);
    }
    Ok(Some((Now { title, artist: p.Artist()?.to_string(), playing, pos, at: Instant::now(), dur, can, art: None }, p.Thumbnail().ok())))
}

/// A cover, cut square from its middle and scaled to `px`.
fn cover(thumb: &IRandomAccessStreamReference, px: i32) -> Result<Vec<u8>> {
    let st = thumb.OpenReadAsync()?.join()?;
    let size = st.Size()? as u32;
    let reader = DataReader::CreateDataReader(&st.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.join()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes)?;
    unsafe {
        let f = wall::wic()?;
        let conv = wall::decode(&f, &bytes)?;
        let (mut w, mut h) = (0, 0);
        conv.GetSize(&mut w, &mut h)?;
        let side = w.min(h);
        let clip = f.CreateBitmapClipper()?;
        clip.Initialize(&conv, &WICRect { X: ((w - side) / 2) as i32, Y: ((h - side) / 2) as i32, Width: side as i32, Height: side as i32 })?;
        wall::scaled(&f, &clip, px as u32, px as u32)
    }
}

/// A button, as the session's own command; the media key, which only Explorer passes on to the session, when the
/// player refuses it.
pub fn press(button: usize) {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let done = session().and_then(|s| match button {
            0 => s.TrySkipPreviousAsync(),
            1 => s.TryTogglePlayPauseAsync(),
            _ => s.TrySkipNextAsync(),
        }).and_then(|op| op.join());
        if !done.unwrap_or(false) {
            let key: VIRTUAL_KEY = [VK_MEDIA_PREV_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_NEXT_TRACK][button];
            crate::apps::keys(&[key]);
        }
        soon();
        unsafe { CoUninitialize() };
    });
}

/// Wakes the watch thread for a read soon.
pub fn soon() {
    if let Some(tx) = SOON.get() {
        let _ = tx.lock().unwrap().send(());
    }
}

fn clock(s: f64) -> String {
    let s = s.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The widget, laid out for the track it shows.
pub struct Player {
    look: Look,
    d: PlayerDims,
    at: D2D_RECT_F,
    pub now: Now,
    art: Option<ID2D1Bitmap1>,
    /// The cover shows; the compact style leaves it out.
    cover: bool,
    title: Text,
    artist: Text,
    pub hover: Option<usize>,
    hold: Option<(bool, Instant)>,
    /// The pointer rests on a title or an artist too long for its room: it scrolls, as the rail's names do.
    pub scroll: bool,
    /// The buttons' icons by shape and colour, and the times, kept between paints.
    icons: std::cell::RefCell<std::collections::HashMap<(&'static str, u32), arasaka_ui::ID2D1SvgDocument>>,
    texts: arasaka_ui::Texts,
    /// Red, the track's empty part, dim, ink, white, a hovered button's fill and the plain cover's gradient.
    pens: Kept<[ID2D1Brush; 7]>,
}

/// Previous, play or pause, next.
const PREV: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="FILL"><path d="M6 5h2v14H6zM20 5v14L9 12z"/></svg>"#;
const PLAY: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="FILL"><path d="M7 4l13 8-13 8z"/></svg>"#;
const PAUSE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="FILL"><path d="M6 4h4v16H6zM14 4h4v16h-4z"/></svg>"#;
const NEXT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="FILL"><path d="M16 5h2v14h-2zM4 5v14l11-7z"/></svg>"#;

impl Player {
    /// `w`, `h`: the screen. Keeps the cover and the click's play state of `old` while the track is the same.
    pub fn new(gpu: &Gpu, look: Look, w: f32, h: f32, now: Now, old: Option<Player>) -> Result<Self> {
        let l = crate::widgets::sized(look, Element::Player);
        let d = theme::of(Element::Player).player();
        let same = old.filter(|o| o.now.title == now.title && o.now.artist == now.artist);
        let art = match (&now.art, &same) {
            (Some(a), Some(o)) if o.now.art.as_ref().is_some_and(|b| Arc::ptr_eq(a, b)) => o.art.clone(),
            // decoded square at the scale of its time, which a change of screen scale may have left behind
            (Some(a), _) => {
                let side = ((a.len() / 4) as f64).sqrt() as u32;
                Some(gpu.bitmap(side, side, &a[..(side * side * 4) as usize])?)
            }
            _ => None,
        };
        let hold = same.as_ref().and_then(|o| o.hold).filter(|&(want, at)| want != now.playing && at.elapsed() < HOLD);
        let t = theme::of(Element::Player).tokens;
        let (head, body) = (crate::widgets::font(t.head, l.px(d.title), d.title_track), crate::widgets::font(t.body, l.px(d.artist), 0.0));
        let title = gpu.text(&now.title.to_uppercase(), head.0, head.1, head.2, head.3)?;
        let artist = gpu.text(&now.artist, body.0, body.1, body.2, body.3)?;
        let ph = l.px(d.pad + d.cover + d.track_gap + d.track + d.time_gap + d.bottom) + artist.h;
        let cover = !crate::config::widget_style("playerStyle", "compact");
        let pw = l.px(if cover { d.width } else { d.width * d.compact });
        let corner = winrust_common::theme::layout().player;
        let left = matches!(corner, Corner::TopLeft | Corner::BottomLeft);
        // beyond the action buttons when they share its corner; the desktop moves it past the clock too
        let past = crate::widgets::acts_in(l, corner);
        let y = if matches!(corner, Corner::TopLeft | Corner::TopRight) { l.inset(Side::Top) + past } else { h - l.above_bars() - past - ph };
        let at = rect(if left { l.inset(Side::Left) } else { w - l.inset(Side::Right) - pw }, y, pw, ph);
        Ok(Self { look: l, d, at, now, art, cover, title, artist, hover: same.as_ref().and_then(|o| o.hover), hold, scroll: same.is_some_and(|o| o.scroll), icons: Default::default(), texts: Default::default(), pens: Kept::default() })
    }

    /// The same track on another screen.
    pub fn moved(self, gpu: &Gpu, look: Look, w: f32, h: f32) -> Result<Self> {
        let now = self.now.clone();
        Self::new(gpu, look, w, h, now, Some(self))
    }

    pub fn top(&self) -> f32 {
        self.at.top
    }

    /// Moved `dy` down, past a widget sharing its corner.
    pub fn shift(&mut self, dy: f32) {
        (self.at.top, self.at.bottom) = (self.at.top + dy, self.at.bottom + dy);
    }

    pub fn area(&self) -> D2D_RECT_F {
        rail::grown(self.at)
    }

    pub fn playing(&self) -> bool {
        self.hold.map_or(self.now.playing, |h| h.0)
    }

    fn button(&self, i: usize) -> D2D_RECT_F {
        let (l, d) = (self.look, self.d);
        let right = self.at.right - l.px(d.side);
        let x = right - (3 - i) as f32 * l.px(d.button) - (2 - i) as f32 * l.px(d.button_gap);
        rect(x, self.at.top + l.px(d.pad + (d.cover - d.button) / 2.0), l.px(d.button), l.px(d.button))
    }

    pub fn button_at(&self, x: f32, y: f32) -> Option<usize> {
        (0..3).filter(|&i| self.now.can[i]).find(|&i| arasaka_ui::inside(&self.button(i), x, y))
    }

    /// A click on a button: the button follows a play or pause at once.
    pub fn click(&mut self, x: f32, y: f32) -> Option<usize> {
        let b = self.button_at(x, y)?;
        if b == 1 {
            (self.now.pos, self.now.at) = (self.position(), Instant::now());
            self.hold = Some((!self.playing(), Instant::now()));
        }
        Some(b)
    }

    fn position(&self) -> f64 {
        let p = self.now.pos + if self.playing() { self.now.at.elapsed().as_secs_f64() } else { 0.0 };
        if self.now.dur > 0.0 { p.min(self.now.dur) } else { p }
    }

    /// Where the title and the artist start, and where their room ends.
    fn text_room(&self) -> (f32, f32) {
        let (l, d) = (self.look, self.d);
        let cover = if self.cover { l.px(d.pad + d.cover) } else { 0.0 };
        (self.at.left + l.px(d.side) + cover, self.button(0).left - l.px(d.text_gap))
    }

    /// How much longer the title or the artist is than its room, in pixels.
    pub fn overflow(&self) -> f32 {
        let (tx, room) = self.text_room();
        (self.title.w.max(self.artist.w) - (room - tx)).max(0.0)
    }

    /// The title and the artist, each with its ink and where it is written.
    fn lines(&self) -> [(&Text, bool, f32); 2] {
        let (l, d) = (self.look, self.d);
        let gap = l.px(d.line_gap);
        let ty = self.at.top + l.px(d.pad) + (l.px(d.cover) - self.title.h - gap - self.artist.h) / 2.0;
        [(&self.title, true, ty), (&self.artist, false, ty + self.title.h + gap)]
    }

    /// Where the texts show: from the cover to the buttons, the cover's height.
    fn text_box(&self) -> D2D_RECT_F {
        let (tx, room) = self.text_room();
        let y = self.at.top + self.look.px(self.d.pad);
        D2D_RECT_F { left: tx, top: y, right: room, bottom: y + self.look.px(self.d.cover) }
    }

    /// The title and the artist too long for their room, scrolling over `deck` by the rail's law, run by the
    /// compositor: the process does not wake for them.
    pub fn slides(&self, gpu: &Gpu, deck: &Surface) -> Result<Slides> {
        let clip = self.text_box();
        let mut pictures = Vec::new();
        for (t, ink, y) in self.lines() {
            let over = t.w - (clip.right - clip.left);
            if over > 0.0 {
                pictures.push((rail::strip(gpu, t, { let s = Skin::of(Element::Player); if ink { s.text() } else { s.dim() } })?, y, over));
            }
        }
        let r = theme::of(Element::Rail).rail();
        let speed = self.look.px(r.scroll);
        let slides: Vec<Slide> = pictures
            .iter()
            .map(|(picture, y, over)| Slide { picture, alpha: 1.0, clip, at: Matrix3x2::identity(), copies: vec![(clip.left - 1.0, y - 1.0)], lap: rail::bounce(*over, speed, r.rest), phase: 0.0 })
            .collect();
        gpu.slides(deck, &slides)
    }

    /// The cover, or a note on a gradient when the track has none, in a chamfered square.
    fn paint_cover(&self, gpu: &Gpu, dc: &Dc, x: f32, y: f32, side: f32, pens: &[ID2D1Brush; 7]) -> Result<()> {
        let l = self.look;
        let cut = gpu.chamfer(rect(x, y, side, side), l.px(self.d.cover_cut))?;
        unsafe {
            match &self.art {
                Some(b) => {
                    let brush = dc.CreateBitmapBrush(b, None, None)?;
                    let k = side / b.GetSize().width.max(1.0);
                    brush.SetTransform(&(Matrix3x2::scale(k, k) * Matrix3x2::translation(x, y)));
                    dc.FillGeometry(&cut, &brush, None);
                }
                None => dc.FillGeometry(&cut, &pens[6], None),
            }
        }
        if self.art.is_none() {
            let note = self.texts.get(gpu, "\u{266A}", FONT, l.px(self.d.note), DWRITE_FONT_WEIGHT_NORMAL, 0.0)?;
            note.draw(dc, x + (side - note.w) / 2.0, y + (side - note.h) / 2.0, &pens[4]);
        }
        Ok(())
    }

    /// `aside`: the texts too long for their room are on the compositor (`slides`).
    pub fn paint(&self, gpu: &Gpu, dc: &Dc, aside: bool) -> Result<()> {
        let (l, d) = (self.look, self.d);
        let r = self.at;
        self.texts.turn();
        let (x, y) = (r.left + l.px(d.side), r.top + l.px(d.pad));
        let side = l.px(d.cover);
        let skin = Skin::of(Element::Player);
        let bar = crate::widgets::bar_of(&skin.look);
        let pens = self.pens.get(|| {
            let b = |hex: u32, a: f32| gpu.brush(rgba(hex, a));
            let cover = gpu.gradient(x, y, x + side, y + side, &[(0.0, rgba(skin.tint(d.placeholder[0]), 1.0)), (1.0, rgba(skin.tint(d.placeholder[1]), 1.0))])?;
            let lit = if matches!(skin.family(), Family::Netrunner | Family::Holo) { skin.accent2() } else { skin.accent() };
            Ok([b(lit, 1.0)?, b(skin.text(), d.empty_alpha)?, b(skin.dim(), 1.0)?, b(skin.text(), 1.0)?, b(skin.accent(), d.edge_alpha)?, b(skin.tint(d.hot_tint), d.hot_alpha)?, cover])
        })?;
        let [red, empty, dim, ink, edge, hot_fill, _] = &*pens;
        skin.desk_frame(gpu, dc, r, l.scale)?;
        if self.cover {
            self.paint_cover(gpu, dc, x, y, side, &pens)?;
        }
        let shown = self.text_box();
        unsafe { dc.PushAxisAlignedClip(&shown, D2D1_ANTIALIAS_MODE_ALIASED) };
        for (t, hex, ty) in self.lines() {
            if !(aside && t.w > shown.right - shown.left) {
                t.draw(dc, shown.left, ty, if hex { ink } else { dim });
            }
        }
        unsafe { dc.PopAxisAlignedClip() };
        let shapes = [PREV, if self.playing() { PAUSE } else { PLAY }, NEXT];
        for (i, svg) in shapes.iter().enumerate() {
            let b = self.button(i);
            let hot = self.hover == Some(i) && self.now.can[i];
            if hot {
                skin.shape(gpu, dc, b, Cut::Control, l.scale, edge, hot_fill)?;
            }
            let px = l.px(d.glyph);
            let colour = if hot { skin.accent() } else if self.now.can[i] { skin.text() } else { skin.dim() };
            let doc = match self.icons.borrow_mut().entry((*svg, colour)) {
                std::collections::hash_map::Entry::Occupied(e) => e.get().clone(),
                std::collections::hash_map::Entry::Vacant(e) => e.insert(gpu.svg(&svg.replace("FILL", &Skin::svg(colour)), px)?).clone(),
            };
            crate::bar::draw_svg(dc, &doc, (b.left + b.right - px) / 2.0, (b.top + b.bottom - px) / 2.0);
        }
        // a player that gives no length (some web pages) gets no bar rather than an empty one
        if self.now.dur > 0.0 {
            let ty = y + side + l.px(d.track_gap);
            let p = self.position();
            let pct = (p / self.now.dur * 100.0) as f32;
            crate::widgets::track(dc, x, ty, r.right - r.left - l.px(d.side) * 2.0, l.px(d.track) * bar.h, pct, l, empty, red, bar);
            let f = skin.look.tokens.body;
            let at = self.texts.get(gpu, &clock(p), f.family, l.px(d.time), DWRITE_FONT_WEIGHT(f.weight as i32), 0.0)?;
            let end = self.texts.get(gpu, &clock(self.now.dur), f.family, l.px(d.time), DWRITE_FONT_WEIGHT(f.weight as i32), 0.0)?;
            at.draw(dc, x, ty + l.px(d.time_gap), dim);
            end.draw(dc, r.right - l.px(d.side) - end.w, ty + l.px(d.time_gap), dim);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A read `secs` s after the first one.
    fn now(pos: f64, playing: bool, secs: f64) -> Option<Now> {
        static FIRST: OnceLock<Instant> = OnceLock::new();
        let at = *FIRST.get_or_init(Instant::now) + Duration::from_secs_f64(secs);
        Some(Now { title: "Song".into(), artist: "Band".into(), playing, pos, at, dur: 200.0, can: [true; 3], art: None })
    }

    #[test]
    fn a_read_shows_only_when_it_tells_something_new() {
        let first = now(10.0, true, 0.0);
        assert!(!moved_on(&first, &now(12.0, true, 2.0)));
        assert!(moved_on(&first, &now(40.0, true, 2.0)));
        assert!(moved_on(&first, &now(10.0, false, 2.0)));
        assert!(!moved_on(&now(10.0, false, 0.0), &now(10.0, false, 2.0)));
        assert!(moved_on(&None, &first));
        assert!(!moved_on(&None, &None));
        let with_art = now(10.0, false, 30.0).map(|n| Now { art: Some(Arc::new(vec![0; 4])), ..n });
        assert!(moved_on(&now(10.0, false, 0.0), &with_art));
        assert!(!moved_on(&first, &now(40.0, true, 30.0)));
        let next_later = now(12.0, true, 2.0).map(|n| Now { can: [true, true, false], ..n });
        assert!(moved_on(&first, &next_later));
        assert_eq!(clock(65.4), "1:05");
    }

    #[test]
    fn a_track_played_fast_is_put_right_before_it_drifts_far() {
        let (mut last, mut shown) = (now(0.0, true, 0.0), 0);
        for secs in (2..60).step_by(2).map(f64::from) {
            let read = now(secs * 1.25, true, secs);
            if moved_on(&last, &read) {
                (last, shown) = (read, shown + 1);
            }
        }
        assert_eq!(shown, 7);
    }

    #[test]
    fn a_player_laid_out_again_keeps_the_time() {
        let gpu = Gpu::new(None, crate::bar::pal::red(), crate::bar::shape().cut).unwrap();
        let look = Look { scale: 1.0, icon: 40.0, pad: 8.0, lift: 10.0, edge: 20.0, gap: 20.0, bars: 66.0, side: 10.0, art: 1.0, font: 1.0, size: 1.0, skin: crate::bar::Skin::Plate, bar_side: Side::Bottom, second: false, compact: false, dims: theme::Setup::default().look(None).dock() };
        let read = Now { at: Instant::now() - Duration::from_secs(60), ..now(10.0, true, 0.0).unwrap() };
        let p = Player::new(&gpu, look, 2560.0, 1440.0, read, None).unwrap().moved(&gpu, look, 2560.0, 1440.0).unwrap();
        assert!((p.position() - 70.0).abs() < 1.0, "{}", p.position());
    }

    #[test]
    fn a_missing_media_service_is_asked_for_less_and_less() {
        let waits: Vec<u64> = std::iter::successors(Some(FIRST_WAIT), |&w| Some(longer(w))).take(6).map(|w| w.as_secs()).collect();
        assert_eq!(waits, [2, 4, 8, 16, 30, 30]);
    }

    #[test]
    fn a_paused_player_is_read_rarely_unless_the_screen_is_covered() {
        assert_eq!(pause_for(0, false, true, false), Duration::from_secs(30));
        assert_eq!(pause_for(2, true, false, false), Duration::from_secs(2));
        assert_eq!(pause_for(1, false, true, false), Duration::from_secs(10));
        assert_eq!(pause_for(1, true, true, false), Duration::from_secs(10));
        assert_eq!(pause_for(1, false, false, false), Duration::from_secs(10));
        assert_eq!(pause_for(2, true, true, true), Duration::from_secs(30));
    }
}
