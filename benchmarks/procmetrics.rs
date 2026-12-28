//! Process-level measurements for the GUI benchmark suite.
//!
//! This module lives only in `benchmarks/` and is never linked into the
//! shipped binaries. It uses a few small Win32 declarations so the harness
//! can sample real processes (startup to visible window, private bytes,
//! working set, peak working set and CPU time) without spawning PowerShell on
//! every poll. Non-Windows builds get stubs so the harness still compiles.

#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessCounters {
    /// Total CPU time (user + kernel) in milliseconds.
    pub cpu_ms: f64,
    pub working_set_bytes: u64,
    pub private_bytes: u64,
    pub peak_working_set_bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct TreeCounters {
    /// Sum over the live root + descendant processes present at sampling time.
    /// For an idle single-process IDE this equals `root`.
    pub root: ProcessCounters,
    pub tree: ProcessCounters,
    pub pids: Vec<u32>,
}

/// Number of logical processors on this machine, for normalising CPU percent
/// to "% of total system capacity" as BENCHMARKS.md targets specify.
pub fn logical_cpus() -> usize {
    std::env::var("NUMBER_OF_PROCESSORS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|count| *count > 0)
        .or_else(|| std::thread::available_parallelism().ok().map(|n| n.get()))
        .unwrap_or(1)
}

#[cfg(not(windows))]
pub fn wait_for_visible_window(_pid: u32, _timeout_ms: u32) -> bool {
    false
}

#[cfg(not(windows))]
pub fn wait_for_input_idle(_pid: u32, _timeout_ms: u32) -> bool {
    false
}

#[cfg(not(windows))]
pub fn snapshot(pid: u32) -> TreeCounters {
    TreeCounters {
        pids: vec![pid],
        ..TreeCounters::default()
    }
}

#[cfg(windows)]
mod win {
    use super::{ProcessCounters, TreeCounters};
    use std::ffi::c_void;

    type Handle = *mut c_void;
    type Hwnd = *mut c_void;
    type Lparam = isize;

    const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const PROCESS_VM_READ: u32 = 0x0010;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn CloseHandle(handle: Handle) -> i32;
        fn GetProcessTimes(
            process: Handle,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
        fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
    }

    #[link(name = "psapi")]
    extern "system" {
        fn GetProcessMemoryInfo(
            process: Handle,
            counters: *mut ProcessMemoryCountersEx,
            cb: u32,
        ) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn WaitForInputIdle(process: Handle, milliseconds: u32) -> u32;
        fn EnumWindows(callback: extern "system" fn(Hwnd, Lparam) -> i32, lparam: Lparam) -> i32;
        fn GetWindowThreadProcessId(window: Hwnd, pid: *mut u32) -> u32;
        fn IsWindowVisible(window: Hwnd) -> i32;
    }

    struct OwnedHandle(Handle);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    fn open_query(pid: u32) -> Option<OwnedHandle> {
        let access = PROCESS_QUERY_INFORMATION
            | PROCESS_QUERY_LIMITED_INFORMATION
            | PROCESS_VM_READ
            | SYNCHRONIZE;
        let handle = unsafe { OpenProcess(access, 0, pid) };
        (!handle.is_null()).then_some(OwnedHandle(handle))
    }

    fn file_time_ms(time: &FileTime) -> f64 {
        ((time.high as u64) << 32 | time.low as u64) as f64 / 10_000.0
    }

    fn sample_pid(pid: u32) -> Option<ProcessCounters> {
        let handle = open_query(pid)?;
        let mut creation = FileTime { low: 0, high: 0 };
        let mut exit = FileTime { low: 0, high: 0 };
        let mut kernel = FileTime { low: 0, high: 0 };
        let mut user = FileTime { low: 0, high: 0 };
        let cpu_ok =
            unsafe { GetProcessTimes(handle.0, &mut creation, &mut exit, &mut kernel, &mut user) }
                != 0;
        let mut counters = ProcessMemoryCountersEx {
            cb: std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
            private_usage: 0,
        };
        let memory_ok = unsafe {
            GetProcessMemoryInfo(
                handle.0,
                &mut counters,
                std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
            )
        } != 0;
        if !cpu_ok && !memory_ok {
            return None;
        }
        Some(ProcessCounters {
            cpu_ms: if cpu_ok {
                file_time_ms(&kernel) + file_time_ms(&user)
            } else {
                0.0
            },
            working_set_bytes: if memory_ok {
                counters.working_set_size as u64
            } else {
                0
            },
            private_bytes: if memory_ok {
                counters.private_usage as u64
            } else {
                0
            },
            peak_working_set_bytes: if memory_ok {
                counters.peak_working_set_size as u64
            } else {
                0
            },
        })
    }

    /// `(pid, parent_pid)` for every process in the snapshot.
    fn process_parents() -> Vec<(u32, u32)> {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot.is_null() || snapshot == usize::MAX as Handle {
            return Vec::new();
        }
        let snapshot = OwnedHandle(snapshot);
        let mut entry = ProcessEntry32W {
            dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0; 260],
        };
        let mut out = Vec::new();
        let mut ok = unsafe { Process32FirstW(snapshot.0, &mut entry) } != 0;
        while ok {
            out.push((entry.th32_process_id, entry.th32_parent_process_id));
            ok = unsafe { Process32NextW(snapshot.0, &mut entry) } != 0;
        }
        out
    }

    fn descendants(root: u32) -> Vec<u32> {
        let parents = process_parents();
        let mut pids = vec![root];
        let mut cursor = 0usize;
        while cursor < pids.len() {
            let parent = pids[cursor];
            cursor += 1;
            for (pid, ppid) in &parents {
                if *ppid == parent && *pid != parent && !pids.contains(pid) {
                    pids.push(*pid);
                }
            }
        }
        pids
    }

    pub fn snapshot(pid: u32) -> TreeCounters {
        let pids = descendants(pid);
        let root = pids
            .first()
            .copied()
            .and_then(sample_pid)
            .unwrap_or_default();
        let mut tree = ProcessCounters::default();
        for member in &pids {
            if let Some(sample) = sample_pid(*member) {
                tree.cpu_ms += sample.cpu_ms;
                tree.working_set_bytes += sample.working_set_bytes;
                tree.private_bytes += sample.private_bytes;
                tree.peak_working_set_bytes += sample.peak_working_set_bytes;
            }
        }
        TreeCounters { root, tree, pids }
    }

    pub fn wait_for_input_idle(pid: u32, timeout_ms: u32) -> bool {
        let Some(handle) = open_query(pid) else {
            return false;
        };
        unsafe { WaitForInputIdle(handle.0, timeout_ms) == 0 }
    }

    struct WindowSearch {
        pid: u32,
        found: bool,
    }

    extern "system" fn enum_window(window: Hwnd, lparam: Lparam) -> i32 {
        let search = unsafe { &mut *(lparam as *mut WindowSearch) };
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(window, &mut pid);
        }
        if pid == search.pid && unsafe { IsWindowVisible(window) } != 0 {
            search.found = true;
            return 0;
        }
        1
    }

    fn has_visible_window(pid: u32) -> bool {
        let mut search = WindowSearch { pid, found: false };
        unsafe {
            EnumWindows(enum_window, &mut search as *mut WindowSearch as Lparam);
        }
        search.found
    }

    pub fn wait_for_visible_window(pid: u32, timeout_ms: u32) -> bool {
        let started = std::time::Instant::now();
        let limit = std::time::Duration::from_millis(u64::from(timeout_ms));
        loop {
            if has_visible_window(pid) {
                return true;
            }
            if started.elapsed() >= limit {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

#[cfg(windows)]
pub use win::{snapshot, wait_for_input_idle, wait_for_visible_window};
