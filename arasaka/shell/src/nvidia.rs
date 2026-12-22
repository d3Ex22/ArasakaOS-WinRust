//! The NVIDIA card's load, temperature and memory, asked of its driver.
use crate::stats::{Gauge, of};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, LUID},
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
    },
    core::{s, w},
};

/// How long before a driver that gave no card is asked again: one being installed or updated.
pub const AGAIN: std::time::Duration = std::time::Duration::from_secs(60);

/// NvAPI's structures, each led by its size and version: the loads by engine, the graphics one first, and the memory in KB.
#[repr(C)]
struct NvLoads {
    version: u32,
    flags: u32,
    /// Present, percent.
    engines: [[u32; 2]; 8],
}

#[repr(C)]
struct NvMemory {
    version: u32,
    dedicated: u32,
    available: u32,
    system: u32,
    shared: u32,
    free: u32,
    evictions: [u32; 2],
}

/// D3DKMT_ADAPTER_PERFDATA: clocks and bandwidths, then the temperature in tenths of a degree.
#[repr(C)]
#[derive(Default)]
struct PerfData {
    adapter: u32,
    rates: [u64; 5],
    fan: u32,
    power: u32,
    temperature: u32,
    throttled: u8,
}

#[repr(C)]
#[derive(Default)]
struct OpenAdapter {
    luid: LUID,
    adapter: u32,
}

#[repr(C)]
struct AdapterQuery {
    adapter: u32,
    kind: u32,
    data: *mut PerfData,
    size: u32,
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn D3DKMTOpenAdapterFromLuid(p: *mut OpenAdapter) -> i32;
    fn D3DKMTQueryAdapterInfo(p: *mut AdapterQuery) -> i32;
}

/// The NVIDIA card through its driver's own NvAPI, loaded only when present and kept for the life of the shell: the
/// figures of NVML for a tenth of its 20 MB. Windows' counters know neither the load under hardware scheduling nor the
/// memory the driver keeps, but give the temperature for less.
pub struct Nvidia {
    card: usize,
    adapter: u32,
    name: String,
    loads: unsafe extern "C" fn(usize, *mut NvLoads) -> i32,
    memory: unsafe extern "C" fn(usize, *mut NvMemory) -> i32,
}

impl Nvidia {
    pub fn load() -> Option<Self> {
        unsafe {
            let lib = LoadLibraryW(w!("nvapi64.dll")).ok()?;
            let ready = (|| {
                let find: unsafe extern "C" fn(u32) -> Option<unsafe extern "C" fn()> = std::mem::transmute(GetProcAddress(lib, s!("nvapi_QueryInterface"))?);
                let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(find(0x0150_E828)?);
                let cards: unsafe extern "C" fn(*mut [usize; 64], *mut u32) -> i32 = std::mem::transmute(find(0xE5AC_921F)?);
                let name: unsafe extern "C" fn(usize, *mut [u8; 64]) -> i32 = std::mem::transmute(find(0xCEEE_8E9F)?);
                let luid: unsafe extern "C" fn(usize, *mut LUID) -> i32 = std::mem::transmute(find(0x0FF0_7FDE)?);
                let (loads, memory) = (find(0x60DE_D2ED)?, find(0x07F9_B368)?);
                let (mut all, mut n) = ([0usize; 64], 0);
                if init() != 0 || cards(&mut all, &mut n) != 0 || n == 0 {
                    return None;
                }
                let (card, mut buf, mut open) = (all[0], [0u8; 64], OpenAdapter::default());
                name(card, &mut buf);
                luid(card, &mut open.luid);
                D3DKMTOpenAdapterFromLuid(&mut open);
                let end = buf.iter().position(|&b| b == 0).unwrap_or(0);
                let name = String::from_utf8_lossy(&buf[..end]).replace("NVIDIA ", "").replace("GeForce ", "");
                Some(Self { card, adapter: open.adapter, name, loads: std::mem::transmute(loads), memory: std::mem::transmute(memory) })
            })();
            if ready.is_none() {
                let _ = FreeLibrary(lib);
            }
            ready
        }
    }

    /// The card's figures now, none when its driver does not answer.
    pub fn read(&self) -> Option<Gauge> {
        let version = |size: usize, v: u32| size as u32 | v << 16;
        let mut l = NvLoads { version: version(size_of::<NvLoads>(), 1), flags: 0, engines: Default::default() };
        let mut m = NvMemory { version: version(size_of::<NvMemory>(), 3), dedicated: 0, available: 0, system: 0, shared: 0, free: 0, evictions: [0; 2] };
        let mut p = PerfData::default();
        let known = unsafe {
            if (self.loads)(self.card, &mut l) != 0 || (self.memory)(self.card, &mut m) != 0 {
                return None;
            }
            // KMTQAITYPE_ADAPTERPERFDATA
            D3DKMTQueryAdapterInfo(&mut AdapterQuery { adapter: self.adapter, kind: 62, data: &mut p, size: size_of::<PerfData>() as u32 }) >= 0
        };
        let heat = if known { format!(" · {} °C", (p.temperature + 5) / 10) } else { String::new() };
        let pct = l.engines[0][1];
        let bytes = |kb: u32| kb as u64 * 1024;
        Some(Gauge { pct: pct as f32, text: format!("{}{heat} · VRAM {}", self.name, of(bytes(m.dedicated.saturating_sub(m.free)), bytes(m.dedicated))), value: format!("{pct}%") })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_driver_that_does_not_answer_gives_no_figures() {
        unsafe extern "C" fn gone<T>(_: usize, _: *mut T) -> i32 {
            -1
        }
        unsafe extern "C" fn fine<T>(_: usize, _: *mut T) -> i32 {
            0
        }
        let card = |loads, memory| Nvidia { card: 0, adapter: 0, name: "RTX".into(), loads, memory };
        assert!(card(gone, fine).read().is_none() && card(fine, gone).read().is_none());
        let g = card(fine, fine).read().expect("both answer");
        assert!(!g.text.contains("°C"), "no adapter to ask the temperature of: {}", g.text);
    }

    #[test]
    fn the_driver_knows_its_structures_by_size() {
        assert_eq!((size_of::<NvLoads>(), size_of::<NvMemory>(), size_of::<PerfData>()), (72, 32, 64));
        if let Some(card) = Nvidia::load() {
            let g = card.read().expect("a card that loads answers");
            assert!(g.pct <= 100.0 && !card.name.is_empty() && !g.text.contains("· 0 °C"), "{}", g.text);
        }
    }
}
