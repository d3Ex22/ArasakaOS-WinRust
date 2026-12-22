//! Motions on the compositor's beat. A 16 ms timer lands on Windows' 15.6 ms clock ticks, so every other frame comes
//! a tick late and a motion drawn on it judders. While one runs, a thread waits for each composition and posts its
//! timer message instead, one at a time.
//! While the bench films, the timers are kept here and fire on its clock.
#![allow(non_snake_case)]
use arasaka_ui::{Instant, film};
use std::{
    cell::RefCell,
    sync::{
        OnceLock,
        atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed},
    },
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{self as win, PostMessageW, SendMessageW, TIMERPROC, WM_TIMER},
    },
    core::Result,
};

thread_local! {
    /// The bench's timers: window, id, ms between two messages, when the next one is due.
    static FILMED: RefCell<Vec<(HWND, usize, u32, Instant)>> = const { RefCell::new(Vec::new()) };
}

/// Windows' own, or the bench's while it films.
pub unsafe fn SetTimer(hwnd: Option<HWND>, id: usize, ms: u32, f: TIMERPROC) -> usize {
    let Some(h) = hwnd.filter(|_| film::on()) else { return unsafe { win::SetTimer(hwnd, id, ms, f) } };
    FILMED.with_borrow_mut(|v| {
        v.retain(|t| (t.0, t.1) != (h, id));
        v.push((h, id, ms, Instant::now() + Duration::from_millis(ms.into())));
    });
    id
}

pub unsafe fn KillTimer(hwnd: Option<HWND>, id: usize) -> Result<()> {
    let Some(h) = hwnd.filter(|_| film::on()) else { return unsafe { win::KillTimer(hwnd, id) } };
    FILMED.with_borrow_mut(|v| {
        let at = v.iter().position(|t| (t.0, t.1) == (h, id)).ok_or(windows::core::Error::empty())?;
        v.remove(at);
        Ok(())
    })
}

/// Sends the bench's timers that are due, those of `ids`.
pub fn fire(ids: &[usize]) {
    let now = Instant::now();
    let due: Vec<(HWND, usize)> = FILMED.with_borrow_mut(|v| {
        v.iter_mut().filter(|t| ids.contains(&t.1) && t.3 <= now).map(|t| {
            t.3 = now + Duration::from_millis(t.2.into());
            (t.0, t.1)
        }).collect()
    });
    for (h, id) in due {
        unsafe { SendMessageW(h, WM_TIMER, Some(WPARAM(id)), Some(LPARAM(0))) };
    }
}

/// The timers on the beat, and those posted and not yet handled, one bit per timer id.
static ON: AtomicU32 = AtomicU32::new(0);
static POSTED: AtomicU32 = AtomicU32::new(0);
static TO: [AtomicIsize; 32] = [const { AtomicIsize::new(0) }; 32];
static THREAD: OnceLock<std::thread::Thread> = OnceLock::new();

/// A frame of the compositor, near enough.
pub const FRAME_MS: u32 = 16;

/// Timer `id` of `hwnd` every `ms`: on each frame of the compositor when that is about a frame or less.
pub fn every(hwnd: HWND, id: usize, ms: u32) {
    assert!(id < 32, "pace timer ids are bits of a u32");
    if ms > FRAME_MS + 1 || film::on() {
        ON.fetch_and(!(1 << id), Relaxed);
        unsafe { SetTimer(Some(hwnd), id, ms, None) };
        return;
    }
    unsafe {
        let _ = KillTimer(Some(hwnd), id);
    }
    TO[id].store(hwnd.0 as isize, Relaxed);
    ON.fetch_or(1 << id, Relaxed);
    // the thread sleeps while no timer is on the beat: woken here
    THREAD.get_or_init(|| {
        std::thread::spawn(|| {
            loop {
                if ON.load(Relaxed) == 0 {
                    std::thread::park();
                    continue;
                }
                if !arasaka_ui::wait_frame() {
                    std::thread::sleep(std::time::Duration::from_millis(FRAME_MS as u64));
                }
                let due = due(ON.load(Relaxed), &POSTED);
                for id in (0..32).filter(|i| due & (1 << i) != 0) {
                    let hwnd = HWND(TO[id].load(Relaxed) as *mut _);
                    // a failed post frees the bit, or the timer would never be posted again
                    if unsafe { PostMessageW(Some(hwnd), WM_TIMER, WPARAM(id), LPARAM(0)) }.is_err() {
                        took(id);
                    }
                }
            }
        })
        .thread()
        .clone()
    })
    .unpark();
}

/// Timer `id` stops, on the beat or not.
pub fn end(hwnd: HWND, id: usize) {
    assert!(id < 32, "pace timer ids are bits of a u32");
    ON.fetch_and(!(1 << id), Relaxed);
    unsafe {
        let _ = KillTimer(Some(hwnd), id);
    }
}

/// Timer message `id` came: the next frame may post it again.
pub fn took(id: usize) {
    if id < 32 {
        POSTED.fetch_and(!(1 << id), Relaxed);
    }
}

/// The timers of `on` not posted yet, marked posted: each is posted once until `took` frees it.
fn due(on: u32, posted: &AtomicU32) -> u32 {
    on & !posted.fetch_or(on, Relaxed)
}

/// Whether timer `id` runs on the beat, for the bench.
pub fn beats(id: usize) -> bool {
    ON.load(Relaxed) & (1 << id) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timer_is_posted_once_until_taken() {
        let posted = AtomicU32::new(0);
        assert_eq!(due(0b101, &posted), 0b101);
        assert_eq!(due(0b111, &posted), 0b010);
        assert_eq!(due(0b111, &posted), 0);
        posted.fetch_and(!0b100, Relaxed);
        assert_eq!(due(0b011, &posted), 0);
        assert_eq!(due(0b111, &posted), 0b100);
    }
}
