/// Real-time Windows RAM measurement (host + all WebView2 child processes) and working-set trimming.

use std::collections::{HashMap, HashSet};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    EmptyWorkingSet, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_QUOTA, PROCESS_VM_READ,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct MemorySnapshot {
    pub host_ws_bytes: u64,
    pub host_private_bytes: u64,
    pub engine_ws_bytes: u64,
    pub engine_private_bytes: u64,
    pub engine_process_count: usize,
}

impl MemorySnapshot {
    pub fn total_ws_mb(&self) -> f64 {
        (self.host_ws_bytes + self.engine_ws_bytes) as f64 / (1024.0 * 1024.0)
    }

    pub fn host_ws_mb(&self) -> f64 {
        self.host_ws_bytes as f64 / (1024.0 * 1024.0)
    }

    pub fn engine_ws_mb(&self) -> f64 {
        self.engine_ws_bytes as f64 / (1024.0 * 1024.0)
    }

    pub fn host_private_mb(&self) -> f64 {
        self.host_private_bytes as f64 / (1024.0 * 1024.0)
    }

    pub fn engine_private_mb(&self) -> f64 {
        self.engine_private_bytes as f64 / (1024.0 * 1024.0)
    }

    pub fn total_private_mb(&self) -> f64 {
        (self.host_private_bytes + self.engine_private_bytes) as f64 / (1024.0 * 1024.0)
    }
}

/// Measure current host RAM + all descendant processes spawned by this browser (e.g. msedgewebview2.exe).
pub fn sample_memory(extra_browser_pid: Option<u32>) -> MemorySnapshot {
    let mut snap = MemorySnapshot::default();
    let self_pid = unsafe { GetCurrentProcessId() };

    if let Some((ws, priv_b)) = query_self_memory() {
        snap.host_ws_bytes = ws;
        snap.host_private_bytes = priv_b;
    }

    let child_pids = collect_descendant_pids(self_pid, extra_browser_pid);
    for pid in child_pids {
        if let Some((ws, priv_b)) = query_pid_memory(pid) {
            snap.engine_ws_bytes = snap.engine_ws_bytes.saturating_add(ws);
            snap.engine_private_bytes = snap.engine_private_bytes.saturating_add(priv_b);
            snap.engine_process_count += 1;
        }
    }

    snap
}

/// Aggressively trim working sets of our host process and all descendant WebView2 processes.
pub fn trim_working_sets(extra_browser_pid: Option<u32>) {
    unsafe {
        let _ = EmptyWorkingSet(GetCurrentProcess());
    }
    let self_pid = unsafe { GetCurrentProcessId() };
    for pid in collect_descendant_pids(self_pid, extra_browser_pid) {
        unsafe {
            if let Ok(handle) = OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let _ = EmptyWorkingSet(handle);
                let _ = CloseHandle(handle);
            }
        }
    }
}

fn query_self_memory() -> Option<(u64, u64)> {
    unsafe {
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX as *mut _,
            pmc.cb,
        );
        if ok.as_bool() {
            Some((pmc.WorkingSetSize as u64, pmc.PrivateUsage as u64))
        } else {
            None
        }
    }
}

fn query_pid_memory(pid: u32) -> Option<(u64, u64)> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, false, pid).ok()?;
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = K32GetProcessMemoryInfo(
            handle,
            &mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX as *mut _,
            pmc.cb,
        );
        let _ = CloseHandle(handle);
        if ok.as_bool() {
            Some((pmc.WorkingSetSize as u64, pmc.PrivateUsage as u64))
        } else {
            None
        }
    }
}

fn collect_descendant_pids(root_pid: u32, extra_root_pid: Option<u32>) -> Vec<u32> {
    let mut children_by_parent: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut all_pids: HashSet<u32> = HashSet::new();

    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return Vec::new();
        };
        let mut entry = PROCESSENTRY32W::default();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let pid = entry.th32ProcessID;
                let ppid = entry.th32ParentProcessID;
                all_pids.insert(pid);
                children_by_parent.entry(ppid).or_default().push(pid);
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }

    let mut visited = HashSet::new();
    let mut queue = Vec::new();
    let mut result = Vec::new();

    visited.insert(root_pid);
    queue.push(root_pid);

    if let Some(extra) = extra_root_pid {
        if extra != 0 && all_pids.contains(&extra) && visited.insert(extra) {
            result.push(extra);
            queue.push(extra);
        }
    }

    while let Some(parent) = queue.pop() {
        if let Some(kids) = children_by_parent.get(&parent) {
            for &kid in kids {
                if visited.insert(kid) {
                    result.push(kid);
                    queue.push(kid);
                }
            }
        }
    }

    result
}
