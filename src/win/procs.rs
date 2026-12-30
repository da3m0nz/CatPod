//! Running processes: one call to NtQuerySystemInformation lists every process
//! with its CPU time, memory and I/O, without opening any of them, so a
//! standard user sees all of them. Rates come from the change since the last call.

use super::util::{from_wide, wide};
use std::collections::HashMap;
use std::time::Instant;
use windows::core::PWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum: u16,
    buffer: *const u16,
}

/// SYSTEM_PROCESS_INFORMATION, as Windows lays it out on 64-bit.
#[repr(C)]
struct SystemProcessInformation {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    number_of_threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UnicodeString,
    base_priority: i32,
    unique_process_id: usize,
    inherited_from_unique_process_id: usize,
    handle_count: u32,
    session_id: u32,
    unique_process_key: usize,
    peak_virtual_size: usize,
    virtual_size: usize,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_page_count: usize,
    read_operation_count: i64,
    write_operation_count: i64,
    other_operation_count: i64,
    read_transfer_count: i64,
    write_transfer_count: i64,
    other_transfer_count: i64,
}

const SYSTEM_PROCESS_INFORMATION_CLASS: u32 = 5;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(class: u32, buffer: *mut core::ffi::c_void, length: u32, returned: *mut u32) -> i32;
}

#[derive(Clone, Debug)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    /// When it started (FILETIME), so a reused process id isn't mistaken for the old process.
    pub created: i64,
    pub name: String,
    pub threads: u32,
    pub handles: u32,
    pub session: u32,
    /// Private working set, as Task Manager shows it.
    pub memory: u64,
    /// Share of the whole machine, 0 to 1.
    pub cpu: f32,
    /// Bytes a second, reads and writes to disk and network files.
    pub io: f64,
}

struct Previous {
    created: i64,
    cpu_time: i64,
    io: i64,
}

/// Lists processes; keep one and call `refresh` for rates.
pub struct Sampler {
    buffer: Vec<u64>,
    previous: HashMap<u32, Previous>,
    at: Option<Instant>,
    cores: u32,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    pub fn new() -> Sampler {
        let mut info = windows::Win32::System::SystemInformation::SYSTEM_INFO::default();
        unsafe { windows::Win32::System::SystemInformation::GetSystemInfo(&mut info) };
        Sampler { buffer: vec![0; 1 << 15], previous: HashMap::new(), at: None, cores: info.dwNumberOfProcessors.max(1) }
    }

    pub fn refresh(&mut self) -> Vec<Process> {
        // The list grows while we look: retry with more room.
        loop {
            let mut needed = 0u32;
            let bytes = (self.buffer.len() * 8) as u32;
            let status = unsafe { NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION_CLASS, self.buffer.as_mut_ptr().cast(), bytes, &mut needed) };
            if status == STATUS_INFO_LENGTH_MISMATCH {
                self.buffer = vec![0; (needed as usize).max(bytes as usize * 2) / 8 + 4096];
                continue;
            }
            if status < 0 {
                return Vec::new();
            }
            break;
        }
        let now = Instant::now();
        let elapsed = self.at.map(|at| now.duration_since(at).as_secs_f64()).unwrap_or(0.0);
        self.at = Some(now);
        let mut list = Vec::with_capacity(400);
        let mut next = HashMap::with_capacity(self.previous.len() + 16);
        let base = self.buffer.as_ptr() as *const u8;
        let mut offset = 0usize;
        loop {
            let entry = unsafe { &*(base.add(offset) as *const SystemProcessInformation) };
            let pid = entry.unique_process_id as u32;
            let name = if pid == 0 {
                "System Idle Process".to_owned()
            } else if entry.image_name.buffer.is_null() {
                "System".to_owned()
            } else {
                let units = unsafe { std::slice::from_raw_parts(entry.image_name.buffer, entry.image_name.length as usize / 2) };
                String::from_utf16_lossy(units)
            };
            let cpu_time = entry.user_time + entry.kernel_time;
            let io = entry.read_transfer_count + entry.write_transfer_count;
            let (cpu, io_rate) = match self.previous.get(&pid) {
                Some(p) if p.created == entry.create_time && elapsed > 0.0 => {
                    let used = (cpu_time - p.cpu_time).max(0) as f64 / 1e7;
                    ((used / elapsed / self.cores as f64).clamp(0.0, 1.0) as f32, (io - p.io).max(0) as f64 / elapsed)
                }
                _ => (0.0, 0.0),
            };
            next.insert(pid, Previous { created: entry.create_time, cpu_time, io });
            // The idle "process" is not a program; leave it out.
            if pid != 0 {
                list.push(Process {
                    pid,
                    parent: entry.inherited_from_unique_process_id as u32,
                    created: entry.create_time,
                    name,
                    threads: entry.number_of_threads,
                    handles: entry.handle_count,
                    session: entry.session_id,
                    // Some systems leave the private figure empty; the whole working set is close enough.
                    memory: if entry.working_set_private_size > 0 { entry.working_set_private_size as u64 } else { entry.working_set_size as u64 },
                    cpu,
                    io: io_rate,
                });
            }
            if entry.next_entry_offset == 0 {
                break;
            }
            offset += entry.next_entry_offset as usize;
        }
        self.previous = next;
        list
    }
}

/// The program file behind a process, if this user may ask.
pub fn image_path(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut size).is_ok();
        let _ = CloseHandle(process);
        ok.then(|| String::from_utf16_lossy(&buffer[..size as usize]))
    }
}

/// The "File description" from a program's version information, such as "Google Chrome".
pub fn description(path: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::*;
    let path_w = wide(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(windows::core::PCWSTR(path_w.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(windows::core::PCWSTR(path_w.as_ptr()), 0, size, data.as_mut_ptr().cast()).ok()?;
        // The first language and code page listed.
        let mut translation: *mut u16 = std::ptr::null_mut();
        let mut length = 0u32;
        let query = wide("\\VarFileInfo\\Translation");
        if !VerQueryValueW(data.as_ptr().cast(), windows::core::PCWSTR(query.as_ptr()), &mut translation as *mut _ as *mut _, &mut length).as_bool() || length < 4 {
            return None;
        }
        let (language, codepage) = (*translation, *translation.add(1));
        let query = wide(&format!("\\StringFileInfo\\{language:04x}{codepage:04x}\\FileDescription"));
        let mut text: *mut u16 = std::ptr::null_mut();
        if !VerQueryValueW(data.as_ptr().cast(), windows::core::PCWSTR(query.as_ptr()), &mut text as *mut _ as *mut _, &mut length).as_bool() || length == 0 {
            return None;
        }
        let units = std::slice::from_raw_parts(text, length as usize);
        let description = from_wide(units).trim().to_owned();
        (!description.is_empty()).then_some(description)
    }
}

/// Why ending a process did not work.
#[derive(Debug, PartialEq, Eq)]
pub enum EndError {
    /// It belongs to another user or runs as administrator.
    Denied,
    Failed,
}

/// Ends one process, if it is still the one that started at `created`.
pub fn end(pid: u32, created: i64) -> Result<(), EndError> {
    unsafe {
        let process = match OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(process) => process,
            Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => return Err(EndError::Denied),
            // Already gone.
            Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(()),
            Err(_) => return Err(EndError::Failed),
        };
        let (mut c, mut x, mut k, mut u) = Default::default();
        let same = GetProcessTimes(process, &mut c, &mut x, &mut k, &mut u).is_ok() && super::util::filetime_to_i64(c) == created;
        let result = if same {
            TerminateProcess(process, 1).map_err(|e| if e.code() == ERROR_ACCESS_DENIED.to_hresult() { EndError::Denied } else { EndError::Failed })
        } else {
            Ok(())
        };
        let _ = CloseHandle(process);
        result
    }
}

/// A process and everything it started, children before parents.
pub fn tree(list: &[Process], root: u32) -> Vec<&Process> {
    let mut out = Vec::new();
    fn visit<'a>(list: &'a [Process], pid: u32, created: i64, out: &mut Vec<&'a Process>, depth: usize) {
        if depth > 64 {
            return;
        }
        // A child started after its parent; an older process with the same parent id is not its child.
        for child in list.iter().filter(|p| p.parent == pid && p.pid != pid && p.created >= created) {
            visit(list, child.pid, child.created, out, depth + 1);
        }
        if let Some(p) = list.iter().find(|p| p.pid == pid) {
            out.push(p);
        }
    }
    if let Some(r) = list.iter().find(|p| p.pid == root) {
        visit(list, root, r.created, &mut out, 0);
    }
    out
}

/// Processes that matter to the computer itself: ending them can crash Windows.
pub fn is_critical(name: &str) -> bool {
    const CRITICAL: [&str; 9] = ["system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "services.exe", "lsass.exe", "winlogon.exe", "memory compression"];
    CRITICAL.iter().any(|c| c.eq_ignore_ascii_case(name))
}
