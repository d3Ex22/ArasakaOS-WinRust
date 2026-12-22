//! The processor's temperature, which Windows gives no app: an elevated copy of the shell, `--temp`, started by the
//! arasaka-temp task, asks the chip through the PawnIO driver when the gauges ask for it. It sleeps in between, so
//! hidden gauges cost nothing, takes no other order, and ends with the shell. AMD's Zen processors only; without PawnIO
//! or the task the gauge shows no temperature.
use crate::keys;
use std::{
    sync::{
        Mutex,
        atomic::{AtomicI32, AtomicU32, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
        Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
        System::{
            IO::DeviceIoControl,
            Threading::{CreateEventW, CreateMutexW, GetCurrentProcessId, INFINITE, OpenEventW, OpenProcess, PROCESS_SYNCHRONIZE, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, SetEvent, Sleep, WaitForMultipleObjects, WaitForSingleObject},
        },
    },
    core::{PCWSTR, Result, w},
};

/// The argument that runs the elevated reader.
pub const HELPER_ARG: &str = "--temp";
const HELPER_TASK: &str = "arasaka-temp";
const SHARED: PCWSTR = w!("Local\\arasaka-temp");
const ASK_EVENT: PCWSTR = w!("Local\\arasaka-temp-ask");
/// How often the shell asks.
const EVERY: Duration = Duration::from_secs(2);
/// The least time between two readings, whoever signals the event.
const REST_MS: u32 = 1000;
/// Questions in a row without an answer after which the reader counts as gone.
const LOST: u32 = 4;

/// What the shell and the reader share, in a named mapping the shell makes.
#[repr(C)]
struct Shared {
    /// The shell's process: the reader ends with it.
    shell: AtomicU32,
    /// Questions since the last answer.
    asked: AtomicU32,
    /// In °C, 0 when unknown.
    degrees: AtomicI32,
}

struct Asker {
    shared: &'static Shared,
    ask: isize,
    at: Option<Instant>,
}

static ASKER: Mutex<Option<Asker>> = Mutex::new(None);

/// Lets the gauges ask: for the session's shell only, a bench's would take the reader from it.
pub fn start() {
    if crate::bench::on() {
        return;
    }
    let Some(shared) = keys::map::<Shared>(SHARED, false) else { return };
    let Ok(ask) = (unsafe { CreateEventW(None, false, false, ASK_EVENT) }) else { return };
    shared.shell.store(unsafe { GetCurrentProcessId() }, Relaxed);
    shared.degrees.store(0, Relaxed);
    // the first question finds the reader gone, and starts it
    shared.asked.store(LOST - 1, Relaxed);
    *ASKER.lock().unwrap() = Some(Asker { shared, ask: ask.0 as isize, at: None });
}

/// The last temperature, and the next one asked for when it is time.
pub fn read() -> Option<i32> {
    let mut asker = ASKER.lock().unwrap();
    let a = asker.as_mut()?;
    if a.at.is_none_or(|t| t.elapsed() >= EVERY) {
        a.at = Some(Instant::now());
        if starts(a.shared.asked.fetch_add(1, Relaxed) + 1) {
            keys::run_task(HELPER_TASK);
        }
        let _ = unsafe { SetEvent(HANDLE(a.ask as _)) };
    }
    shown(a.shared.degrees.load(Relaxed), a.shared.asked.load(Relaxed))
}

/// Whether question number `asked` without an answer starts the reader: less and less often, as it may never come.
fn starts(asked: u32) -> bool {
    asked >= LOST && asked.is_power_of_two()
}

fn shown(degrees: i32, asked: u32) -> Option<i32> {
    (degrees > 0 && asked < LOST).then_some(degrees)
}

/// The elevated reader: a reading per question, until the shell is gone.
pub fn helper() -> Result<()> {
    let Some(s) = keys::map::<Shared>(SHARED, true) else { return Ok(()) };
    unsafe {
        let ask = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, ASK_EVENT)?;
        let shell = OpenProcess(PROCESS_SYNCHRONIZE, false, s.shell.load(Relaxed))?;
        let chip = Chip::open()?;
        while WaitForMultipleObjects(&[shell, ask], false, INFINITE).0 == WAIT_OBJECT_0.0 + 1 {
            s.degrees.store(chip.degrees().unwrap_or(0), Relaxed);
            s.asked.store(0, Relaxed);
            Sleep(REST_MS);
        }
    }
    Ok(())
}

const LOAD_MODULE: u32 = 0xA1B2_2084;
const CALL: u32 = 0xA1B2_2104;
const MODULE: &[u8] = include_bytes!("../pawnio/AMDFamily17.bin");
/// THM_TCON_CUR_TMP, the register every Zen processor keeps its temperature in.
const CUR_TEMP: u64 = 0x0005_9800;
/// The register's two marks of a scale that starts at -49 °C.
const LOW_SCALE: u32 = 0x0008_0000;
const LOW_SCALE_TJ: u32 = 0x0003_0000;

/// PawnIO with its AMD module loaded.
struct Chip {
    driver: HANDLE,
    /// Held by every monitoring tool while it reads the chip: two at once would read each other's register.
    turn: HANDLE,
}

impl Chip {
    fn open() -> Result<Self> {
        unsafe {
            let turn = CreateMutexW(None, false, w!("Global\\Access_PCI"))?;
            let driver = CreateFileW(w!(r"\\?\GLOBALROOT\Device\PawnIO"), (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None)?;
            let chip = Self { driver, turn };
            DeviceIoControl(driver, LOAD_MODULE, Some(MODULE.as_ptr().cast()), MODULE.len() as u32, None, 0, None, None)?;
            Ok(chip)
        }
    }

    fn degrees(&self) -> Option<i32> {
        #[repr(C)]
        struct Call {
            name: [u8; 32],
            register: u64,
        }
        let mut call = Call { name: [0; 32], register: CUR_TEMP };
        let name = b"ioctl_read_smn";
        call.name[..name.len()].copy_from_slice(name);
        let (mut raw, mut len) = (0u64, 0u32);
        unsafe {
            if ![WAIT_OBJECT_0, WAIT_ABANDONED].contains(&WaitForSingleObject(self.turn, REST_MS)) {
                return None;
            }
            let read = DeviceIoControl(self.driver, CALL, Some((&raw const call).cast()), size_of::<Call>() as u32, Some((&raw mut raw).cast()), size_of::<u64>() as u32, Some(&mut len), None);
            let _ = ReleaseMutex(self.turn);
            read.ok()?;
        }
        (len as usize == size_of::<u64>()).then(|| degrees(raw as u32))
    }
}

impl Drop for Chip {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.driver);
            let _ = CloseHandle(self.turn);
        }
    }
}

/// The register's value in °C: eighths of a degree in its top 11 bits.
/// shortcut: the 1600X, 1700X, 1800X, 2700X and first Threadrippers read 10 to 27 °C high, take it off by name when one is used.
fn degrees(raw: u32) -> i32 {
    let low = raw & LOW_SCALE != 0 || raw & LOW_SCALE_TJ == LOW_SCALE_TJ;
    ((raw >> 21) as f32 / 8.0 - if low { 49.0 } else { 0.0 }).round() as i32
}

#[cfg(test)]
mod tests {
    use super::{LOST, LOW_SCALE, LOW_SCALE_TJ, degrees, shown, starts};

    #[test]
    fn the_register_reads_in_degrees_on_both_scales() {
        assert_eq!(degrees(54 * 8 << 21), 54);
        assert_eq!(degrees((54 + 49) * 8 << 21 | LOW_SCALE), 54);
        assert_eq!(degrees((54 + 49) * 8 << 21 | LOW_SCALE_TJ), 54);
    }

    #[test]
    fn a_reader_that_is_gone_shows_nothing_and_is_started_ever_less_often() {
        assert_eq!((shown(54, 0), shown(54, LOST), shown(0, 0)), (Some(54), None, None));
        assert!(!starts(1), "a question on its way");
        assert_eq!((1..1000).filter(|&n| starts(n)).collect::<Vec<_>>(), [4, 8, 16, 32, 64, 128, 256, 512]);
    }
}
