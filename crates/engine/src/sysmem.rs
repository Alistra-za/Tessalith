//! System memory for the default budget, and process counters for the profiler.

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
};

/// Fallback when the size cannot be read: 8 GiB.
const FALLBACK: u64 = 8 << 30;

/// Total physical memory in bytes (`GlobalMemoryStatusEx`), or 8 GiB when it cannot be read.
#[cfg(windows)]
pub fn total_ram() -> u64 {
    let mut m = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `m` is a correctly sized, writable MEMORYSTATUSEX with `dwLength` set, as the API requires.
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 && m.ullTotalPhys > 0 {
        m.ullTotalPhys
    } else {
        FALLBACK
    }
}

/// Total physical memory in bytes; the tool targets Windows only, so other hosts get the fallback.
#[cfg(not(windows))]
pub fn total_ram() -> u64 {
    FALLBACK
}

#[derive(Default)]
pub(crate) struct ProcessCounters {
    pub user_cpu_ns: u64,
    pub kernel_cpu_ns: u64,
    pub peak_working_set: u64,
    pub peak_commit: u64,
    pub working_set: u64,
}

#[cfg(windows)]
pub(crate) fn process_counters() -> ProcessCounters {
    let mut result = ProcessCounters::default();
    let ns = |t: FILETIME| ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) * 100;
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    let mut memory = PROCESS_MEMORY_COUNTERS::default();
    let size = std::mem::size_of_val(&memory) as u32;
    memory.cb = size;
    // SAFETY: the pseudo-handle needs no close. Each output has the API's layout and is writable.
    unsafe {
        let process = GetCurrentProcess();
        if GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) != 0 {
            result.user_cpu_ns = ns(user);
            result.kernel_cpu_ns = ns(kernel);
        }
        if K32GetProcessMemoryInfo(process, &mut memory, size) != 0 {
            result.working_set = memory.WorkingSetSize as u64;
            result.peak_working_set = memory.PeakWorkingSetSize as u64;
            result.peak_commit = memory.PeakPagefileUsage as u64;
        }
    }
    result
}

#[cfg(not(windows))]
pub(crate) fn process_counters() -> ProcessCounters {
    ProcessCounters::default()
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn process_counters_are_plausible() {
        let pages = vec![1u8; 64 << 20];
        std::hint::black_box(&pages);
        let c = super::process_counters();
        assert!(c.peak_working_set >= 64 << 20);
        assert!(c.peak_commit >= 64 << 20);
        assert!(c.user_cpu_ns + c.kernel_cpu_ns > 0);
    }

    #[test]
    fn total_ram_is_plausible() {
        let r = super::total_ram();
        assert!(r >= 256 << 20, "{r}");
    }
}
