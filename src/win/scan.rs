//! Indexing for drives without a readable NTFS journal: a parallel folder scan,
//! then `ReadDirectoryChangesW` to follow changes.

use super::ntfs::Handle;
use super::util::{filetime_to_i64, from_wide, pcwstr, wide};
use crate::core::index::path_key;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};
use std::sync::mpsc::Sender;
use std::sync::{Condvar, Mutex};
use windows::Win32::Storage::FileSystem::*;


pub struct Found {
    pub key: u64,
    pub parent: u64,
    pub name: String,
    pub directory: bool,
    pub size: i64,
    pub modified: i64,
}

struct Queue {
    folders: Mutex<(Vec<String>, usize)>,
    ready: Condvar,
}

/// Lists everything under `root` (for example `D:`) with several threads and
/// sends batches of entries to `out`.
pub fn scan(root: &str, out: &Sender<Vec<Found>>, cancel: &AtomicBool) {
    let queue = Queue { folders: Mutex::new((vec![root.trim_end_matches('\\').to_owned()], 0)), ready: Condvar::new() };
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8);
    let scanned = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| worker(&queue, out, cancel, &scanned));
        }
    });
}

fn worker(queue: &Queue, out: &Sender<Vec<Found>>, cancel: &AtomicBool, scanned: &AtomicUsize) {
    let mut batch = Vec::with_capacity(4096);
    loop {
        let folder = {
            let mut state = queue.folders.lock().unwrap();
            loop {
                if cancel.load(Relaxed) {
                    return;
                }
                if let Some(folder) = state.0.pop() {
                    state.1 += 1;
                    break folder;
                }
                if state.1 == 0 {
                    queue.ready.notify_all();
                    if !batch.is_empty() {
                        let _ = out.send(std::mem::take(&mut batch));
                    }
                    return;
                }
                state = queue.ready.wait(state).unwrap();
            }
        };
        let mut children = Vec::new();
        list_folder(&folder, &mut batch, &mut children);
        scanned.fetch_add(1, Relaxed);
        if batch.len() >= 4096 {
            let _ = out.send(std::mem::replace(&mut batch, Vec::with_capacity(4096)));
        }
        let mut state = queue.folders.lock().unwrap();
        state.0.extend(children);
        state.1 -= 1;
        queue.ready.notify_all();
    }
}

pub fn list_folder(folder: &str, batch: &mut Vec<Found>, children: &mut Vec<String>) {
    let pattern = wide(&format!("\\\\?\\{folder}\\*"));
    let parent = path_key(folder);
    let mut data = WIN32_FIND_DATAW::default();
    let Ok(find) = (unsafe {
        FindFirstFileExW(pcwstr(&pattern), FindExInfoBasic, &mut data as *mut _ as *mut _, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH)
    }) else {
        return;
    };
    loop {
        let name = from_wide(&data.cFileName);
        if name != "." && name != ".." {
            let directory = data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
            let path = format!("{folder}\\{name}");
            if directory && data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
                children.push(path.clone());
            }
            batch.push(Found {
                key: path_key(&path),
                parent,
                directory,
                size: if directory { crate::core::index::UNKNOWN } else { ((data.nFileSizeHigh as i64) << 32) | data.nFileSizeLow as i64 },
                modified: filetime_to_i64(data.ftLastWriteTime),
                name,
            });
        }
        if unsafe { FindNextFileW(find, &mut data) }.is_err() {
            break;
        }
    }
    unsafe {
        let _ = FindClose(find);
    }
}

pub enum Change {
    Added(String),
    Removed(String),
    Modified(String),
    /// The change buffer overflowed: the drive must be scanned again.
    Lost,
}

/// Follows changes under `root` until `cancel` is set. Blocks.
pub fn watch(root: &str, out: &Sender<(String, Change)>, cancel: &AtomicBool) {
    let path = wide(&format!("{}\\", root.trim_end_matches('\\')));
    let Ok(handle) = (unsafe {
        CreateFileW(
            pcwstr(&path),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }) else {
        return;
    };
    let handle = Handle(handle);
    let mut buffer = vec![0u32; 16 * 1024];
    let root = root.trim_end_matches('\\').to_owned();
    while !cancel.load(Relaxed) {
        let mut returned = 0u32;
        let result = unsafe {
            ReadDirectoryChangesW(
                handle.0,
                buffer.as_mut_ptr() as *mut _,
                (buffer.len() * 4) as u32,
                true,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE,
                Some(&mut returned),
                None,
                None,
            )
        };
        if cancel.load(Relaxed) {
            return;
        }
        if result.is_err() {
            std::thread::sleep(std::time::Duration::from_secs(2));
            continue;
        }
        if returned == 0 {
            let _ = out.send((root.clone(), Change::Lost));
            continue;
        }
        let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr() as *const u8, returned as usize) };
        let mut offset = 0usize;
        loop {
            let at = |i: usize| u32::from_le_bytes(bytes[offset + i..offset + i + 4].try_into().unwrap());
            let next = at(0) as usize;
            let action = at(4);
            let length = at(8) as usize;
            let units: Vec<u16> = bytes[offset + 12..offset + 12 + length].chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
            let full = format!("{root}\\{}", String::from_utf16_lossy(&units));
            let change = match FILE_ACTION(action) {
                FILE_ACTION_ADDED | FILE_ACTION_RENAMED_NEW_NAME => Change::Added(full),
                FILE_ACTION_REMOVED | FILE_ACTION_RENAMED_OLD_NAME => Change::Removed(full),
                _ => Change::Modified(full),
            };
            let _ = out.send((root.clone(), change));
            if next == 0 {
                break;
            }
            offset += next;
        }
    }
}

/// Stops a blocked `watch` call on another thread.
pub fn cancel_io(thread: &std::thread::JoinHandle<()>) {
    use std::os::windows::io::AsRawHandle;
    unsafe {
        let _ = windows::Win32::System::IO::CancelSynchronousIo(windows::Win32::Foundation::HANDLE(thread.as_raw_handle()));
    }
}

pub fn stat(path: &str) -> Option<(bool, i64, i64)> {
    let wide_path = wide(&format!("\\\\?\\{path}"));
    let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
    unsafe { GetFileAttributesExW(pcwstr(&wide_path), GetFileExInfoStandard, &mut data as *mut _ as *mut _) }.ok()?;
    let directory = data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    let size = if directory { crate::core::index::UNKNOWN } else { ((data.nFileSizeHigh as i64) << 32) | data.nFileSizeLow as i64 };
    Some((directory, size, filetime_to_i64(data.ftLastWriteTime)))
}
