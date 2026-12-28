//! Which programs are using a file or folder, from Windows' Restart Manager:
//! the same list Windows shows when it says a file is open in another program.

use super::util::wide;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::System::RestartManager::*;

/// Most files a folder is checked through; a whole drive would take minutes.
const MOST_FILES: usize = 20_000;
/// Files given to the Restart Manager in one call.
const BATCH: usize = 500;

#[derive(Clone, Debug)]
pub struct User {
    pub pid: u32,
    /// When it started (FILETIME), to tell it from a later process with the same id.
    pub created: i64,
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    App,
    Service,
    Explorer,
    Other,
}

/// What the check found.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub users: Vec<User>,
    pub files_checked: usize,
    /// The folder held more files than were checked.
    pub partial: bool,
}

fn files_under(path: &std::path::Path, out: &mut Vec<String>) -> bool {
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                stack.push(entry.path());
            } else {
                if out.len() >= MOST_FILES {
                    return false;
                }
                out.push(entry.path().to_string_lossy().into_owned());
            }
        }
    }
    true
}

/// Finds the programs using `paths` (files, or folders and the files inside them).
/// Can take a few seconds for a big folder: call it off the UI thread.
pub fn find(paths: &[String]) -> Found {
    let mut files = Vec::new();
    let mut complete = true;
    for p in paths {
        let path = std::path::Path::new(p);
        if path.is_dir() {
            complete &= files_under(path, &mut files);
        } else {
            files.push(p.clone());
        }
    }
    let mut found = Found { files_checked: files.len(), partial: !complete, users: Vec::new() };
    for chunk in files.chunks(BATCH) {
        for user in in_use(chunk) {
            if !found.users.iter().any(|u| u.pid == user.pid && u.created == user.created) {
                found.users.push(user);
            }
        }
    }
    found.users.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    found
}

#[allow(non_upper_case_globals)]
fn in_use(files: &[String]) -> Vec<User> {
    let mut session = 0u32;
    let mut key = [0u16; (CCH_RM_SESSION_KEY + 1) as usize];
    unsafe {
        if RmStartSession(&mut session, 0, windows::core::PWSTR(key.as_mut_ptr())) != ERROR_SUCCESS {
            return Vec::new();
        }
        let wide_files: Vec<Vec<u16>> = files.iter().map(|f| wide(f)).collect();
        let pointers: Vec<PCWSTR> = wide_files.iter().map(|f| PCWSTR(f.as_ptr())).collect();
        let mut users = Vec::new();
        if RmRegisterResources(session, Some(&pointers), None, None) == ERROR_SUCCESS {
            let mut needed = 0u32;
            let mut count = 0u32;
            let mut reasons = 0u32;
            let mut list: Vec<RM_PROCESS_INFO> = Vec::new();
            // The list can grow between the two calls; try a few times.
            for _ in 0..4 {
                count = list.len() as u32;
                let status = RmGetList(session, &mut needed, &mut count, Some(list.as_mut_ptr()), &mut reasons);
                if status == ERROR_MORE_DATA {
                    list = vec![RM_PROCESS_INFO::default(); needed as usize + 4];
                    continue;
                }
                if status != ERROR_SUCCESS {
                    count = 0;
                }
                break;
            }
            for info in list.iter().take(count as usize) {
                let name = super::util::from_wide(&info.strAppName);
                users.push(User {
                    pid: info.Process.dwProcessId,
                    created: super::util::filetime_to_i64(info.Process.ProcessStartTime),
                    name,
                    kind: match info.ApplicationType {
                        RmMainWindow | RmOtherWindow => Kind::App,
                        RmService => Kind::Service,
                        RmExplorer => Kind::Explorer,
                        _ => Kind::Other,
                    },
                });
            }
        }
        let _ = RmEndSession(session);
        users
    }
}
