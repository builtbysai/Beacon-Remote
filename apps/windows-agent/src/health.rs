//! How this computer is doing (ADR 0101): processor, memory, free space on its own drives and the graphics card's
//! temperature. Numbers and drive letters only, all of them things Windows tells any program.
use serde::Serialize;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Memory {
    pub used: u64,
    pub total: u64,
}
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Drive {
    pub name: String,
    pub free: u64,
    pub total: u64,
}
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub cpu: Option<u32>,
    pub memory: Memory,
    pub drives: Vec<Drive>,
    pub graphics: Option<u32>,
    pub can_sleep: bool,
}

const EVERY: Duration = Duration::from_secs(10);

/// The latest look. A drive can take seconds to answer, so looking happens beside the presence reports and never holds
/// one up.
#[derive(Clone, Default)]
pub struct Latest(Arc<Mutex<Option<Health>>>);
impl Latest {
    /// Looks until the last user of the result is gone.
    pub fn watch() -> Self {
        let latest = Self::default();
        let weak = Arc::downgrade(&latest.0);
        std::thread::spawn(move || {
            let mut before = None;
            while let Some(slot) = weak.upgrade() {
                let times = processor_times();
                let health = look(before.zip(times).and_then(|(from, to)| busy(from, to)));
                before = times;
                if let Ok(mut slot) = slot.lock() {
                    *slot = health;
                }
                drop(slot);
                std::thread::sleep(EVERY);
            }
        });
        latest
    }
    pub fn get(&self) -> Option<Health> {
        self.0.lock().ok()?.clone()
    }
}

/// Idle and total processor time so far. Windows counts idle time as part of the kernel's.
type Times = (u64, u64);
/// How busy the processor was between two looks, in percent.
fn busy(from: Times, to: Times) -> Option<u32> {
    let idle = to.0.checked_sub(from.0)?;
    let all = to.1.checked_sub(from.1).filter(|all| *all > 0)?;
    Some((100 - (idle * 100 / all).min(100)) as u32)
}

#[cfg(windows)]
fn processor_times() -> Option<Times> {
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::GetSystemTimes};
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let ticks =
        |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    Some((ticks(idle), ticks(kernel) + ticks(user)))
}

#[cfg(windows)]
fn look(cpu: Option<u32>) -> Option<Health> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut memory) } == 0 {
        return None;
    }
    Some(Health {
        cpu,
        memory: Memory {
            used: memory.ullTotalPhys.saturating_sub(memory.ullAvailPhys),
            total: memory.ullTotalPhys,
        },
        drives: drives(),
        graphics: graphics_heat(),
        can_sleep: crate::power::can_sleep(),
    })
}

/// Built-in and connected drives. Network drives and discs are left out, and so is a drive that is locked.
#[cfg(windows)]
fn drives() -> Vec<Drive> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
    };
    const FIXED: u32 = 3;
    let present = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|at| present & (1 << at) != 0)
        .filter_map(|at| {
            let letter = char::from(b'A' + at);
            let root = [letter as u16, ':' as u16, '\\' as u16, 0];
            let (mut total, mut free) = (0, 0);
            unsafe {
                (GetDriveTypeW(root.as_ptr()) == FIXED
                    && GetDiskFreeSpaceExW(
                        root.as_ptr(),
                        std::ptr::null_mut(),
                        &mut total,
                        &mut free,
                    ) != 0)
                    .then(|| Drive {
                        name: format!("{letter}:"),
                        free,
                        total,
                    })
            }
        })
        .collect()
}

/// The warmest graphics card in degrees Celsius, from the same place as Task Manager. Many built-in ones say nothing.
#[cfg(windows)]
fn graphics_heat() -> Option<u32> {
    use windows_sys::Wdk::Graphics::Direct3D::{
        D3DKMTCloseAdapter, D3DKMTEnumAdapters2, D3DKMTQueryAdapterInfo, D3DKMT_ADAPTERINFO,
        D3DKMT_ADAPTER_PERFDATA, D3DKMT_CLOSEADAPTER, D3DKMT_ENUMADAPTERS2,
        D3DKMT_QUERYADAPTERINFO, KMTQAITYPE_ADAPTERPERFDATA,
    };
    let mut list = D3DKMT_ENUMADAPTERS2::default();
    if unsafe { D3DKMTEnumAdapters2(&mut list) } < 0 || list.NumAdapters == 0 {
        return None;
    }
    let mut adapters = vec![D3DKMT_ADAPTERINFO::default(); list.NumAdapters as usize];
    list.pAdapters = adapters.as_mut_ptr();
    if unsafe { D3DKMTEnumAdapters2(&mut list) } < 0 {
        return None;
    }
    adapters
        .iter()
        .take(list.NumAdapters as usize)
        .filter_map(|adapter| {
            let mut data = D3DKMT_ADAPTER_PERFDATA::default();
            let mut query = D3DKMT_QUERYADAPTERINFO {
                hAdapter: adapter.hAdapter,
                Type: KMTQAITYPE_ADAPTERPERFDATA,
                pPrivateDriverData: (&raw mut data).cast(),
                PrivateDriverDataSize: size_of::<D3DKMT_ADAPTER_PERFDATA>() as u32,
            };
            let told = unsafe { D3DKMTQueryAdapterInfo(&mut query) } >= 0;
            unsafe {
                D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
                    hAdapter: adapter.hAdapter,
                })
            };
            // Tenths of a degree; 0 means it does not know.
            let degrees = data.Temperature / 10;
            (told && (1..=150).contains(&degrees)).then_some(degrees)
        })
        .max()
}

#[cfg(not(windows))]
fn processor_times() -> Option<Times> {
    None
}
#[cfg(not(windows))]
fn look(_: Option<u32>) -> Option<Health> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_is_the_share_of_time_that_was_not_idle() {
        assert_eq!(busy((0, 0), (75, 100)), Some(25));
        assert_eq!(busy((10, 100), (10, 200)), Some(100));
        assert_eq!(busy((0, 0), (100, 100)), Some(0));
        // No time passed, or the counters went back: nothing to say.
        assert_eq!(busy((5, 100), (5, 100)), None);
        assert_eq!(busy((5, 100), (1, 50)), None);
    }

    #[cfg(windows)]
    #[test]
    fn this_computer_answers_with_believable_numbers_the_server_accepts() {
        let from = processor_times().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let health = look(busy(from, processor_times().unwrap())).unwrap();
        println!("{}", serde_json::to_string(&health).unwrap());
        assert!(health.cpu.is_some_and(|cpu| cpu <= 100));
        assert!(health.memory.used > 0 && health.memory.used < health.memory.total);
        let system = health
            .drives
            .iter()
            .find(|drive| drive.name == "C:")
            .unwrap();
        assert!(system.free < system.total);
        let sent = serde_json::to_value(&health).unwrap();
        let mut keys: Vec<_> = sent.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["canSleep", "cpu", "drives", "graphics", "memory"]);
    }
}
