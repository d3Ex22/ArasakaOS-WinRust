//! Under an app that keeps every screen to itself, the shell holds no graphics device: no video memory, no driver
//! thread, nothing that can wait on a busy card. Its host window, tray, keys and threads stay; what it draws is let go
//! of and built again for the first message that needs it.
use crate::*;
use std::sync::atomic::AtomicU32;

/// How long every screen has to stay covered, with nothing of ours in view, before the device goes: a game starting
/// leaves its screen again and again, and an Alt+Tab is soon over.
const REST: std::time::Duration = std::time::Duration::from_secs(30);
/// The desktop's pictures were read once more, for the windows that stand in for it.
pub const WM_STILL: u32 = WM_APP + 19;
/// The desktop drew its pictures again: those windows go.
pub const T_STILL: usize = 54;
/// The compositor has shown what was drawn before.
const SHOWN_MS: u32 = 50;
/// How far a quick hand moves the pointer in a millisecond, in pixels, and the shortest wait between two looks at it, ms.
const QUICK: u32 = 4;
const LOOK_SOON_MS: u32 = 15;
/// They go even if no picture ever comes.
const LATE_MS: u32 = 3000;
/// The desktop, still behind the app, is drawn again: what brought the shell back has come in by then.
pub const T_DRESS: usize = 55;
const DRESS_MS: u32 = 600;
const LAST_TIMER: usize = 64;
/// How long the start waits for a card whose driver is being updated or reset, before the processor draws.
pub const CARD_WAIT: std::time::Duration = std::time::Duration::from_secs(15);
/// The seconds between two looks for that card, while the processor draws: at first, and at most once it kept failing.
const CARD_LOOK_S: (u32, u32) = (60, 3600);
/// The argument that hands those seconds to the next shell.
const WAIT_ARG: &str = "--card-wait=";
/// Those seconds, 0 while no card failed.
static CARD_LOOK: AtomicU32 = AtomicU32::new(0);

/// What is left of the app while it holds no graphics device.
struct Parked {
    kept: Kept,
    desk: desk::Left,
    start_read: Option<Instant>,
    zoom: (HWND, bool, Vec<u32>),
    rest: (POINT, u32),
    /// How long until the pointer is looked for again, ms.
    look: u32,
}

thread_local! {
    static PARKED: RefCell<Option<Parked>> = const { RefCell::new(None) };
    /// What the desktop shows, until `dress`.
    static LEFT: RefCell<Option<desk::Left>> = const { RefCell::new(None) };
    static STILLS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
    /// Since when nothing of ours is in view.
    static SINCE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// Whether the calm that began at `since` has lasted long enough at `now`; what is not `calm` begins it again.
fn rested(since: &mut Option<Instant>, calm: bool, now: Instant) -> bool {
    if !calm {
        *since = None;
        return false;
    }
    now - *since.get_or_insert(now) >= REST
}

/// Whether message `msg` brings the app back. `exclusive`: the app in front would drop out of fullscreen under a popup;
/// `keep_game`: the Windows key does nothing in a game.
fn rouses(msg: u32, exclusive: impl Fn() -> bool, keep_game: bool) -> bool {
    match msg {
        WM_TOAST | status::WM_LEVEL => shows_over(true, exclusive()),
        keys::WM_START => start_in_game(true, keep_game),
        // read again, or kept where it was put, for when the app is back
        WM_TIMECHANGE | WM_SIZES | WM_STARTREAD | WM_CLOSEMENU | WM_STILL | desk::WM_WALL | desk::WM_GROUPS | desk::WM_MEDIA | flyout::WM_FLYREAD | keys::WM_VOLKEY | status::WM_STATUS => false,
        _ => true,
    }
}

impl App {
    /// Nothing of ours is in view or on its way: an app has every screen.
    fn unseen(&self) -> bool {
        let covered = !self.covers.is_empty() && self.covers.iter().all(|c| c.state == apps::Cover::Full && !c.over && !c.held && c.edge.is_none() && c.free_since.is_none());
        let open = self.menu.is_some() || self.peek.is_some() || self.switch.is_some() || self.start.shown || self.fly.kind.is_some() || self.press.is_some() || self.reopening || arrange::asking();
        let shown = [self.osd_win, self.hint_win, self.menu_win, self.peek_win, self.switch_win, self.start.win, self.fly.win].iter().any(|&w| unsafe { IsWindowVisible(w) }.as_bool());
        let busy = self.idle || self.locked || self.dark || !self.curtains.is_empty() || self.undo.is_some() || self.next_play.is_some() || MOTION.load(Relaxed) || STILLS.with_borrow(|s| !s.is_empty());
        covered && !open && !shown && !busy
    }

    /// Each second: once nothing of ours was in view for a while, the pictures are read, then `park` lets go.
    pub fn rest_gpu(&mut self) {
        let mut since = SINCE.get();
        let rested = rested(&mut since, self.unseen(), Instant::now());
        SINCE.set(since.filter(|_| !rested));
        if rested {
            self.desk.load_stills(host(), WM_STILL);
        }
    }

    fn windows(&self) -> Vec<HWND> {
        let own = [self.menu_win, self.peek_win, self.switch_win, self.osd_win, self.hint_win, self.winfx.win, self.start.win, self.fly.win];
        self.wins.iter().map(|w| w.hwnd).chain(own).chain(self.desk.all_windows()).collect()
    }
}

/// Lets go of the graphics device and of everything on it, unless something came up since the pictures were asked for.
pub fn park() {
    let mut ready = false;
    with_app(|a| {
        if !a.unseen() {
            wall::READY.lock().unwrap().take();
            return Ok(());
        }
        STILLS.with_borrow_mut(|s| a.desk.stills(&a.gpu, s))?;
        ready = STILLS.with_borrow(|s| !s.is_empty());
        Ok(())
    });
    if !ready {
        return drop_stills();
    }
    let Some(app) = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.take())) else { return drop_stills() };
    let windows = app.windows();
    let App { gpu, wins, art, menu_surface, peek_surface, switch_surface, osd_surface, hint, hint_fill, winfx, fly, start, desk, bin, covers, scanner, order, frames, stats, locked, dark, zoom, rest, hearing, .. } = app;
    if hearing {
        raw_input(&[MOUSE], false);
    }
    let (desk, start_read) = (desk.leave(), start.leave());
    drop((wins, art, menu_surface, peek_surface, switch_surface, osd_surface, hint, hint_fill, winfx, fly));
    // the brushes kept between draws would hold the device
    for forget in [anim::forget, bar::forget, skin::forget, marks::forget, glass::drop_all, arasaka_ui::forget] {
        forget();
    }
    keep_driver();
    drop(gpu);
    for id in (1..LAST_TIMER).filter(|id| ![T_CLOCK, T_BIN, T_SCREENS, T_RESTYLE, desk::T_WALL].contains(id)) {
        if id < u32::BITS as usize {
            pace::end(host(), id);
        } else {
            unsafe {
                let _ = KillTimer(Some(host()), id);
            }
        }
    }
    MOTION.store(false, Relaxed);
    SCAN.store(false, Relaxed);
    for w in windows {
        unsafe {
            let _ = DestroyWindow(w);
        }
    }
    PARKED.set(Some(Parked { kept: Kept { st: status::last(), bin, covers, scanner, order, frames, stats, locked, dark }, desk, start_read, zoom, rest: (rest.0, 0), look: LOOK_MS }));
    seek(!locked && !dark);
    // what happened meanwhile
    scan_soon(host());
}

/// Reads the wait the last shell handed over.
pub fn take_wait(args: impl Iterator<Item = String>) {
    CARD_LOOK.store(wait_in(args), Relaxed);
}

fn wait_in(mut args: impl Iterator<Item = String>) -> u32 {
    args.find_map(|a| a.strip_prefix(WAIT_ARG)?.parse().ok()).unwrap_or(0)
}

/// Hands the wait to the next shell, twice as long when the card just `failed`: one that gives a device but does not
/// hold would have the desktop built again every minute.
pub fn wait_arg(failed: bool) -> Option<String> {
    let wait = CARD_LOOK.load(Relaxed);
    let wait = if failed { longer(wait) } else { wait };
    (wait > 0).then(|| format!("{WAIT_ARG}{wait}"))
}

fn longer(wait: u32) -> u32 {
    wait.saturating_mul(2).clamp(CARD_LOOK_S.0, CARD_LOOK_S.1)
}

/// The processor draws, and the card gives a device again. Asked each second.
pub fn card_back() -> bool {
    static BACK: AtomicBool = AtomicBool::new(false);
    static ASKED: AtomicU32 = AtomicU32::new(1);
    let asked = ASKED.fetch_add(1, Relaxed);
    if !arasaka_ui::draws_soft() {
        // it held: its next failure is a first one
        if asked == CARD_LOOK_S.1 {
            CARD_LOOK.store(0, Relaxed);
        }
    } else if asked.is_multiple_of(CARD_LOOK.load(Relaxed).max(CARD_LOOK_S.0)) {
        std::thread::spawn(|| BACK.store(arasaka_ui::card_answers(), Relaxed));
    }
    BACK.load(Relaxed)
}

/// The driver's DLL stays loaded: loading it again is half of the wait for the app, and costs a working set of 2 MB.
fn keep_driver() {
    use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW};
    let mut dll = Default::default();
    for name in [w!("nvwgf2umx.dll"), w!("NvMemMapStoragex.dll")] {
        // none by that name: another maker's card, whose driver goes with the device
        let _ = unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, name, &mut dll) };
    }
}

/// Builds the app again, as it would stand had it never gone; nothing to do when it is there.
pub fn wake() {
    let Some(p) = PARKED.take() else { return };
    raw_input(&[MOUSE], false);
    unsafe {
        let _ = KillTimer(Some(host()), T_EDGE);
    }
    if *SCREENS.lock().unwrap() != screens() {
        return restart();
    }
    match back(p) {
        Ok(app) => APP.with_borrow_mut(|a| *a = Some(app)),
        Err(_) => restart(),
    }
}

fn back(p: Parked) -> Result<App> {
    let mut app = build(p.kept, false)?;
    app.rest = p.rest;
    app.start.resume(&app.gpu, p.start_read)?;
    let full: Vec<RECT> = app.covers.iter().filter(|c| c.state == apps::Cover::Full).map(|c| c.rect).collect();
    app.desk.place(&app.gpu, &full)?;
    app.desk.set_busy(&app.gpu, full)?;
    LEFT.set(Some(p.desk));
    app.refresh()?;
    for w in &app.wins {
        app.paint(w)?;
    }
    app.module_look();
    unsafe { SetTimer(Some(host()), T_DRESS, DRESS_MS, None) };
    Ok(app)
}

/// The desktop came back empty: its widgets wait for `dress`.
pub fn bare() -> bool {
    LEFT.with_borrow(Option::is_some)
}

/// Draws the desktop of an app that came back: at once when its screen is free, else a moment later.
pub fn dress(app: &mut App) -> Result<()> {
    unsafe {
        let _ = KillTimer(Some(host()), T_DRESS);
    }
    let Some(left) = LEFT.take() else { return Ok(()) };
    app.desk.resume(&app.gpu, left)?;
    app.desk.paint(&app.gpu)?;
    // under the windows that stand in for it, which show its last picture until the new one is drawn
    app.desk.show();
    app.desk.load(false, true, host());
    unsafe {
        SetTimer(Some(host()), T_STILL, LATE_MS, None);
        SetTimer(Some(host()), desk::T_NEON, NEON_FIRST_MS, None);
        SetTimer(Some(host()), desk::T_SURGE, SURGE_FIRST_MS, None);
    }
    Ok(())
}

/// The desktop has its pictures.
pub fn pictured() {
    if STILLS.with_borrow(|s| !s.is_empty()) {
        unsafe { SetTimer(Some(host()), T_STILL, SHOWN_MS, None) };
    }
}

pub fn drop_stills() {
    unsafe {
        let _ = KillTimer(Some(host()), T_STILL);
    }
    for w in STILLS.take() {
        unsafe {
            let _ = DestroyWindow(w);
        }
    }
}

/// Message `msg` to the host while parked: true when it needs no app, and is done with.
pub fn quiet(msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    if PARKED.with_borrow(Option::is_none) {
        return false;
    }
    match msg {
        WM_TIMER => match wp.0 {
            T_CLOCK => {
                if desk::orphaned() {
                    restart();
                }
                watch_session();
                // a program that moves the pointer itself makes no input
                look();
            }
            T_EDGE => look(),
            T_SCAN => {
                unsafe {
                    let _ = KillTimer(Some(host()), T_SCAN);
                }
                SCAN.store(false, Relaxed);
                uncovered();
            }
            desk::T_WALL => next_wall(host()),
            T_SCREENS | T_RESTYLE => return false,
            // the bin's size waits for the app
            _ => {}
        },
        WM_INPUT => {
            if awake() {
                seek(true);
                look();
            }
        }
        WM_BINCHANGE => unsafe {
            SetTimer(Some(host()), T_BIN, BIN_LATER_MS, None);
        },
        WM_BIN => {
            if wp.0 != 1 {
                return false;
            }
            let bin = sizes::BIN.lock().unwrap().clone();
            PARKED.with_borrow_mut(|p| p.iter_mut().for_each(|p| p.kept.bin.clone_from(&bin)));
        }
        marks::WM_MARKS => marks::taken(),
        WM_WINEVENT => {
            let moved = PARKED.with_borrow_mut(|p| {
                p.as_mut().is_some_and(|p| {
                    let z = front(&p.kept.covers);
                    let moved = z != p.zoom;
                    p.zoom = z;
                    moved
                })
            });
            if wp.0 == EVENT_SYSTEM_FOREGROUND as usize {
                follow_moves(apps::pid_of(unsafe { GetForegroundWindow() }));
            }
            if moved || wp.0 != EVENT_OBJECT_LOCATIONCHANGE as usize {
                scan_soon(host());
            }
        }
        WM_WTSSESSION_CHANGE if matches!(wp.0 as u32, WTS_SESSION_LOCK | WTS_SESSION_UNLOCK) => asleep(Some(wp.0 as u32 == WTS_SESSION_LOCK), None),
        WM_POWERBROADCAST if wp.0 as u32 == PBT_POWERSETTINGCHANGE => {
            let p = unsafe { &*(lp.0 as *const POWERBROADCAST_SETTING) };
            if p.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
                asleep(None, Some(p.Data[0] == 0));
            }
        }
        _ => {
            if rouses(msg, apps::exclusive, config::bar_opt("game-win-off") != 0) {
                return false;
            }
            if msg == keys::WM_VOLKEY {
                turn_volume(wp);
            }
        }
    }
    true
}

fn asleep(locked: Option<bool>, dark: Option<bool>) {
    PARKED.with_borrow_mut(|p| {
        if let Some(p) = p {
            p.kept.locked = locked.unwrap_or(p.kept.locked);
            p.kept.dark = dark.unwrap_or(p.kept.dark);
        }
    });
    seek(awake());
    scan_soon(host());
}

/// Neither locked nor on dark screens.
fn awake() -> bool {
    PARKED.with_borrow(|p| p.as_ref().is_some_and(|p| !p.kept.locked && !p.kept.dark))
}

/// Starts looking for the pointer, or stops looking and hearing it: no one moves it on a locked session or a dark screen.
fn seek(on: bool) {
    raw_input(&[MOUSE], false);
    PARKED.with_borrow_mut(|p| p.iter_mut().for_each(|p| (p.look, p.rest.1) = (LOOK_MS, 0)));
    unsafe {
        if on {
            SetTimer(Some(host()), T_EDGE, LOOK_MS, None);
        } else {
            let _ = KillTimer(Some(host()), T_EDGE);
        }
    }
}

/// The pointer moved to the edge of a screen by the user brings the app back, which then takes it from there; one that rests is heard
/// instead of looked for.
fn look() {
    let Some(at) = cursor().filter(|_| awake()) else { return };
    let (edge, still, look) = PARKED.with_borrow_mut(|p| {
        p.as_mut().map_or((false, false, None), |p| {
            let moved = at != p.rest.0;
            p.rest = (at, if moved { 0 } else { p.rest.1 + 1 });
            let gap = p.kept.covers.iter().filter_map(|c| bar::edge_gap(c.side, c.rect, at.x, at.y)).min();
            let look = next_look(gap);
            (gap == Some(0) && moved && !pointer_hidden(), p.rest.1 == REST_LOOKS, (std::mem::replace(&mut p.look, look) != look).then_some(look))
        })
    });
    if edge {
        with_app(|a| Ok(a.edge_tick()));
    } else if still {
        unsafe {
            let _ = KillTimer(Some(host()), T_EDGE);
        }
        raw_input(&[MOUSE], true);
    } else if let Some(ms) = look {
        unsafe { SetTimer(Some(host()), T_EDGE, ms, None) };
    }
}

/// When to look again at a pointer `gap` pixels from the nearest edge: before it can be there for long.
fn next_look(gap: Option<i32>) -> u32 {
    gap.map_or(LOOK_MS, |g| (g as u32 / QUICK).clamp(LOOK_SOON_MS, LOOK_MS))
}

/// The app comes back as soon as a screen is free again.
fn uncovered() {
    let rects: Option<Vec<RECT>> = PARKED.with_borrow(|p| p.as_ref().filter(|p| !p.kept.locked && !p.kept.dark).map(|p| p.kept.covers.iter().map(|c| c.rect).collect()));
    let Some(rects) = rects else { return };
    let (now, at) = (apps::covered(&rects, unsafe { GetCurrentProcessId() }, None).0, Instant::now());
    if now.iter().all(|&c| c == apps::Cover::Full) {
        return;
    }
    with_app(|a| {
        // the bars' wait began as the screen came free, not once they were built
        for (c, _) in a.covers.iter_mut().zip(&now).filter(|(_, n)| **n == apps::Cover::Free) {
            c.free_since.get_or_insert(at);
        }
        dress(a)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_that_keeps_failing_is_tried_less_and_less() {
        // each failed return hands its wait to the next shell
        let mut wait = wait_in(["shell.exe", "--again"].map(String::from).into_iter());
        let waits: Vec<u32> = (0..8)
            .map(|_| {
                CARD_LOOK.store(wait, Relaxed);
                wait = wait_in(["--again".to_string(), "--soft".to_string()].into_iter().chain(wait_arg(true)));
                // the card answers: tried again with the same wait
                CARD_LOOK.store(wait, Relaxed);
                assert_eq!(wait_in(wait_arg(false).into_iter()), wait);
                wait
            })
            .collect();
        assert_eq!(waits, [60, 120, 240, 480, 960, 1920, 3600, 3600]);
        CARD_LOOK.store(0, Relaxed);
        assert_eq!(wait_arg(false), None, "no failure, nothing to hand over");
    }

    #[test]
    fn the_pointer_is_looked_for_sooner_near_an_edge() {
        assert_eq!(next_look(None), LOOK_MS);
        assert_eq!(next_look(Some(1000)), LOOK_MS);
        assert_eq!(next_look(Some(200)), 200 / QUICK);
        assert_eq!(next_look(Some(0)), LOOK_SOON_MS);
    }

    #[test]
    fn rests_after_a_whole_calm() {
        let (t, mut since) = (Instant::now(), None);
        assert!(!rested(&mut since, true, t));
        assert!(!rested(&mut since, true, t + REST / 2));
        // an Alt+Tab in between: the wait begins again
        assert!(!rested(&mut since, false, t + REST / 2));
        assert!(!rested(&mut since, true, t + REST));
        assert!(!rested(&mut since, true, t + REST * 5 / 4));
        assert!(rested(&mut since, true, t + REST * 2));
    }

    #[test]
    fn only_what_shows_brings_it_back() {
        for msg in [WM_TOAST, status::WM_LEVEL] {
            assert!(rouses(msg, || false, false) && !rouses(msg, || true, false));
        }
        assert!(rouses(keys::WM_START, || true, false) && !rouses(keys::WM_START, || false, true));
        for msg in [keys::WM_ALTTAB, keys::WM_ALTUP, keys::WM_WINX, idle_msg(), play_msg()] {
            assert!(rouses(msg, || true, true));
        }
        for msg in [WM_TIMECHANGE, WM_STARTREAD, desk::WM_WALL, desk::WM_GROUPS, desk::WM_MEDIA, keys::WM_VOLKEY, status::WM_STATUS] {
            assert!(!rouses(msg, || false, false));
        }
    }

    #[test]
    fn keys_wait_for_the_app() {
        // with neither an app nor one to bring back, as while it is built
        for (msg, wp) in [(keys::WM_ALTTAB, 0), (keys::WM_ALTTAB, 1), (keys::WM_START, 0), (keys::WM_ALTUP, 1)] {
            queue(msg, wp, 0);
        }
        let kept: Vec<_> = std::iter::from_fn(next_waiting).collect();
        assert_eq!(kept, [(keys::WM_ALTTAB, 0, 0), (keys::WM_ALTTAB, 1, 0), (keys::WM_START, 0, 0), (keys::WM_ALTUP, 1, 0)]);
    }

    #[test]
    fn what_every_window_does_waits_for_the_app() {
        use arasaka_winfx::{event, hub::event_msg};
        let all = [(event_msg(), event::CLOSE, 0x10), (event_msg(), event::MINIMIZE, 0x20), (event_msg(), event::OPEN, 0x10)];
        for (msg, wp, window) in all {
            queue(msg, wp, window);
        }
        assert_eq!(std::iter::from_fn(next_waiting).collect::<Vec<_>>(), all, "each with its window, in order");
    }
}
