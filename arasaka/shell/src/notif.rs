//! The notifications under the calendar, ported from WinRust: Windows keeps them, UserNotificationListener reads and
//! dismisses them. The calls wait, so they run on a thread; the panel paints the last answer.
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock, mpsc,
        atomic::{AtomicBool, AtomicU32, Ordering::{Relaxed, SeqCst}},
    },
};
use windows::UI::Notifications::{
    KnownNotificationBindings, NotificationKinds, UserNotification,
    Management::{UserNotificationListener, UserNotificationListenerAccessStatus},
};

#[derive(Clone, Debug)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub text: String,
    /// The app's icon, `start::ICON_PX` square, premultiplied BGRA.
    pub icon: Option<Arc<[u8]>>,
}

/// The icons read so far, by AppUserModelID: an app's comes once, not on every read.
static ICONS: Mutex<Option<HashMap<String, Option<Arc<[u8]>>>>> = Mutex::new(None);

fn icon_of(aumid: &str) -> Option<Arc<[u8]>> {
    if aumid.is_empty() {
        return None;
    }
    let mut known = ICONS.lock().unwrap();
    known
        .get_or_insert_with(HashMap::new)
        .entry(aumid.to_string())
        .or_insert_with(|| crate::icons::icon_pixels(&format!(r"shell:AppsFolder\{aumid}"), crate::start::ICON_PX).ok().map(Arc::from))
        .clone()
}

#[derive(Clone)]
pub enum Notes {
    Reading,
    /// Windows does not let us read them.
    Denied,
    List(Vec<Note>),
}

pub static LIST: Mutex<Notes> = Mutex::new(Notes::Reading);
/// A read is queued or under way.
static BUSY: AtomicBool = AtomicBool::new(false);
/// The panel asked for a read while another was under way: one more follows it.
static AGAIN: AtomicBool = AtomicBool::new(false);
/// Removals queued or under way: a read made before them would bring their notifications back into the list.
static REMOVING: AtomicU32 = AtomicU32::new(0);

/// One line out of a toast's text elements.
fn one_line(parts: &[String]) -> String {
    parts.iter().flat_map(|p| p.split_whitespace()).collect::<Vec<_>>().join(" ")
}

fn note(n: &UserNotification, id: u32) -> windows::core::Result<Note> {
    let texts = n.Notification()?.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?.GetTextElements()?;
    let parts: Vec<String> = texts.into_iter().filter_map(|t| t.Text().ok().map(|s| s.to_string())).collect();
    let info = n.AppInfo();
    let app = info.as_ref().ok().and_then(|a| a.DisplayInfo().ok()).and_then(|d| d.DisplayName().ok()).map(|s| s.to_string()).unwrap_or_default();
    let aumid = info.and_then(|a| a.AppUserModelId()).map(|s| s.to_string()).unwrap_or_default();
    Ok(Note { id, app, text: one_line(&parts), icon: icon_of(&aumid) })
}

/// The notifications, the newest first. One of `known` is taken as it is by its id, so a poll reads the texts, app and
/// icon of new notifications only.
fn read(known: &[Note]) -> Notes {
    let Ok(l) = UserNotificationListener::Current() else { return Notes::Denied };
    if l.GetAccessStatus().ok() != Some(UserNotificationListenerAccessStatus::Allowed) {
        return Notes::Denied;
    }
    match l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join()) {
        Ok(all) => Notes::List(
            all.into_iter()
                .filter_map(|n| {
                    let id = n.Id().ok()?;
                    known.iter().find(|k| k.id == id).cloned().or_else(|| note(&n, id).ok())
                })
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect(),
        ),
        Err(_) => Notes::Denied,
    }
}

enum Job {
    /// Reads the list; with a window and a message, posted there when new notifications came. Without, for the panel,
    /// every notification is read whole.
    Read(Option<(isize, u32)>),
    Remove(Vec<u32>),
}

/// Hands `job` to the one thread that talks to the listener, in order.
fn send(job: Job) {
    if matches!(job, Job::Remove(_)) {
        REMOVING.fetch_add(1, Relaxed);
    }
    static TX: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || work(rx));
        Mutex::new(tx)
    });
    let _ = tx.lock().unwrap().send(job);
}

fn work(rx: mpsc::Receiver<Job>) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    for job in rx {
        let (read_job, toast) = match job {
            Job::Read(None) => {
                AGAIN.store(false, SeqCst);
                (true, None)
            }
            Job::Read(toast) => (true, toast),
            Job::Remove(ids) => {
                if let Ok(l) = UserNotificationListener::Current() {
                    for id in ids {
                        let _ = l.RemoveNotification(id);
                    }
                }
                (false, None)
            }
        };
        let known = match (toast, &*LIST.lock().unwrap()) {
            (Some(_), Notes::List(v)) => v.clone(),
            _ => Vec::new(),
        };
        let notes = read(&known);
        if let (Some((to, msg)), Notes::List(v)) = (toast, &notes) {
            let new = fresh(&mut SEEN.lock().unwrap(), v);
            if !new.is_empty() {
                queue(&mut FRESH.lock().unwrap(), new);
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(windows::Win32::Foundation::HWND(to as _)), msg, Default::default(), Default::default());
                }
            }
        }
        if read_job {
            if REMOVING.load(Relaxed) == 0 {
                *LIST.lock().unwrap() = notes;
            }
            BUSY.store(false, SeqCst);
            if AGAIN.load(SeqCst) && !BUSY.swap(true, SeqCst) {
                send(Job::Read(None));
            }
        } else {
            *LIST.lock().unwrap() = notes;
            REMOVING.fetch_sub(1, Relaxed);
        }
        if toast.is_none() {
            crate::flyout::ready();
        }
    }
}

/// Reads the list again, once more after a read already on its way.
pub fn refresh() {
    AGAIN.store(true, SeqCst);
    if !BUSY.swap(true, SeqCst) {
        send(Job::Read(None));
    }
}

/// Notifications that came since the last look, waiting for the shell to pop them up by the clock.
pub static FRESH: Mutex<Vec<Note>> = Mutex::new(Vec::new());
static SEEN: Mutex<Option<Vec<u32>>> = Mutex::new(None);

/// What is new in `now`; the first look only remembers.
fn fresh(seen: &mut Option<Vec<u32>>, now: &[Note]) -> Vec<Note> {
    let old = seen.replace(now.iter().map(|n| n.id).collect());
    old.map(|o| now.iter().filter(|n| !o.contains(&n.id)).cloned().collect()).unwrap_or_default()
}

/// The most toasts left waiting: a burst pops up its last ones only.
const WAITING: usize = 3;

/// Queues `new` (the newest first, as read) oldest first behind `waiting`, dropping the oldest beyond `WAITING`.
fn queue(waiting: &mut Vec<Note>, new: Vec<Note>) {
    waiting.extend(new.into_iter().rev());
    let over = waiting.len().saturating_sub(WAITING);
    waiting.drain(..over);
}

/// Looks for new notifications and posts `msg` to `to` when some came. Nothing pops up over a game, a presentation or
/// in quiet hours, and nothing is read then: the first look after only remembers what came meanwhile.
// shortcut: asked every 4 s; Windows gives its own event only to packaged apps
pub fn poll(to: windows::Win32::Foundation::HWND, msg: u32) {
    let free = unsafe { windows::Win32::UI::Shell::SHQueryUserNotificationState() }.is_ok_and(|s| s == windows::Win32::UI::Shell::QUNS_ACCEPTS_NOTIFICATIONS);
    if !free {
        *SEEN.lock().unwrap() = None;
        return;
    }
    if !BUSY.swap(true, SeqCst) {
        send(Job::Read(Some((to.0 as isize, msg))));
    }
}

/// The reading itself, on the calling thread: it waits.
pub fn load() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    *LIST.lock().unwrap() = read(&[]);
}

pub fn dismiss(id: u32) {
    if let Notes::List(v) = &mut *LIST.lock().unwrap() {
        v.retain(|n| n.id != id);
    }
    send(Job::Remove(vec![id]));
}

pub fn clear() {
    let ids: Vec<u32> = match &mut *LIST.lock().unwrap() {
        Notes::List(v) => v.drain(..).map(|n| n.id).collect(),
        _ => Vec::new(),
    };
    // ClearNotifications fails for an unpackaged app: each one is removed instead
    send(Job::Remove(ids));
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_what_came_since_the_last_look_is_fresh() {
        let n = |id| super::Note { id, app: String::new(), text: String::new(), icon: None };
        let ids = |v: Vec<super::Note>| v.iter().map(|n| n.id).collect::<Vec<_>>();
        let mut seen = None;
        assert!(super::fresh(&mut seen, &[n(1), n(2)]).is_empty());
        assert_eq!(ids(super::fresh(&mut seen, &[n(3), n(2)])), [3]);
        assert!(super::fresh(&mut seen, &[n(2)]).is_empty());
    }

    #[test]
    fn only_the_last_toasts_wait() {
        let n = |id| super::Note { id, app: String::new(), text: String::new(), icon: None };
        let mut q = vec![n(1)];
        super::queue(&mut q, vec![n(5), n(4), n(3), n(2)]);
        assert_eq!(q.iter().map(|n| n.id).collect::<Vec<_>>(), [3, 4, 5]);
        super::queue(&mut q, vec![n(6)]);
        assert_eq!(q.iter().map(|n| n.id).collect::<Vec<_>>(), [4, 5, 6]);
    }

    #[test]
    fn toast_lines_become_one() {
        assert_eq!(super::one_line(&["Title".into(), "two\r\n lines".into(), String::new()]), "Title two lines");
    }
}
