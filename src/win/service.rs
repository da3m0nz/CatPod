//! "CatPod Index" Windows service. It runs as LocalSystem so it can read the
//! NTFS change journal, and hands the raw journal data to CatPod over a named
//! pipe. That lets CatPod itself run without administrator rights and still
//! index millions of files in seconds.

use super::ntfs::{DirectVolume, JournalInfo, ReadError, Volume, PIPE_NAME};
use super::util::{pcwstr, wide};
use std::io::{Read, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use windows::core::PWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Services::*;

pub const SERVICE_NAME: &str = "CatPodIndex";
static STOPPING: AtomicBool = AtomicBool::new(false);
static mut STATUS_HANDLE: SERVICE_STATUS_HANDLE = SERVICE_STATUS_HANDLE(std::ptr::null_mut());

/// SYSTEM and administrators get full access; signed-in (interactive) users may
/// read and write the pipe. Network users get nothing.
const PIPE_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)";

fn report(state: SERVICE_STATUS_CURRENT_STATE) {
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING { SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN } else { 0 },
        dwWin32ExitCode: 0,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: 3000,
    };
    unsafe {
        let _ = SetServiceStatus(STATUS_HANDLE, &status);
    }
}

unsafe extern "system" fn control_handler(control: u32, _: u32, _: *mut core::ffi::c_void, _: *mut core::ffi::c_void) -> u32 {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            STOPPING.store(true, SeqCst);
            report(SERVICE_STOP_PENDING);
            // Wake the accept loop with a throwaway connection.
            let _ = std::fs::OpenOptions::new().read(true).write(true).open(PIPE_NAME);
            NO_ERROR.0
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR.0,
        _ => ERROR_CALL_NOT_IMPLEMENTED.0,
    }
}

unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    let name = wide(SERVICE_NAME);
    match RegisterServiceCtrlHandlerExW(pcwstr(&name), Some(control_handler), None) {
        Ok(handle) => STATUS_HANDLE = handle,
        Err(_) => return,
    }
    report(SERVICE_RUNNING);
    serve();
    report(SERVICE_STOPPED);
}

/// Entry point for `CatPod.exe --service`, started by the service manager.
pub fn run() {
    let mut name = wide(SERVICE_NAME);
    let table = [
        SERVICE_TABLE_ENTRYW { lpServiceName: PWSTR(name.as_mut_ptr()), lpServiceProc: Some(service_main) },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    unsafe {
        let _ = StartServiceCtrlDispatcherW(table.as_ptr());
    }
}

fn serve() {
    let sddl = wide(PIPE_SDDL);
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        let _ = ConvertStringSecurityDescriptorToSecurityDescriptorW(pcwstr(&sddl), SDDL_REVISION_1, &mut descriptor, None);
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    let name = wide(PIPE_NAME);
    let mut first = true;
    while !STOPPING.load(SeqCst) {
        let mode = if first { PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE } else { PIPE_ACCESS_DUPLEX };
        first = false;
        let pipe = unsafe {
            CreateNamedPipeW(
                pcwstr(&name),
                mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                1 << 20,
                4096,
                0,
                Some(&attributes),
            )
        };
        if pipe.is_invalid() {
            std::thread::sleep(std::time::Duration::from_millis(500));
            continue;
        }
        let connected = unsafe { ConnectNamedPipe(pipe, None) }.is_ok() || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if !connected || STOPPING.load(SeqCst) {
            unsafe {
                let _ = CloseHandle(pipe);
            }
            continue;
        }
        let file = unsafe { std::fs::File::from_raw_handle(pipe.0 as _) };
        std::thread::spawn(move || {
            let _ = handle_client(file);
        });
    }
}

fn status(out: &mut impl Write, code: u32) -> std::io::Result<()> {
    out.write_all(&code.to_le_bytes())
}

fn chunk(out: &mut impl Write, data: &[u8]) -> std::io::Result<()> {
    out.write_all(&(data.len() as u32).to_le_bytes())?;
    out.write_all(data)
}

fn handle_client(mut pipe: std::fs::File) -> std::io::Result<()> {
    let mut volumes: std::collections::HashMap<u8, DirectVolume> = Default::default();
    loop {
        let mut head = [0u8; 2];
        pipe.read_exact(&mut head)?;
        let (op, letter) = (head[0], head[1].to_ascii_uppercase());
        if !letter.is_ascii_uppercase() {
            return Ok(());
        }
        let drive = format!("{}:", letter as char);
        if let std::collections::hash_map::Entry::Vacant(slot) = volumes.entry(letter) {
            if !super::ntfs::is_ntfs(&drive) {
                drain_request(&mut pipe, op)?;
                return reply_error(&mut pipe, op, 50);
            }
            match DirectVolume::open(&drive) {
                Ok(volume) => {
                    slot.insert(volume);
                }
                Err(error) => {
                    drain_request(&mut pipe, op)?;
                    return reply_error(&mut pipe, op, error.raw_os_error().unwrap_or(5) as u32);
                }
            }
        }
        let volume = volumes.get_mut(&letter).unwrap();
        match op {
            b'Q' => match volume.info() {
                Ok(JournalInfo { root, journal_id, first_usn, next_usn }) => {
                    status(&mut pipe, 0)?;
                    for value in [root, journal_id, first_usn as u64, next_usn as u64] {
                        pipe.write_all(&value.to_le_bytes())?;
                    }
                }
                Err(error) => status(&mut pipe, error.raw_os_error().unwrap_or(1) as u32)?,
            },
            b'E' => {
                let mut high = [0u8; 8];
                pipe.read_exact(&mut high)?;
                let mut failed = None;
                let result = volume.enumerate(i64::from_le_bytes(high), &mut |data| {
                    if failed.is_none() {
                        if let Err(error) = chunk(&mut pipe, data) {
                            failed = Some(error);
                        }
                    }
                });
                if let Some(error) = failed {
                    return Err(error);
                }
                chunk(&mut pipe, &[])?;
                status(&mut pipe, result.err().and_then(|e| e.raw_os_error()).unwrap_or(0) as u32)?;
            }
            b'R' => {
                let mut request = [0u8; 16];
                pipe.read_exact(&mut request)?;
                let journal = u64::from_le_bytes(request[..8].try_into().unwrap());
                let start = i64::from_le_bytes(request[8..].try_into().unwrap());
                let mut failed = None;
                let result = volume.read_changes(journal, start, &mut |data| {
                    if failed.is_none() {
                        if let Err(error) = chunk(&mut pipe, data) {
                            failed = Some(error);
                        }
                    }
                });
                if let Some(error) = failed {
                    return Err(error);
                }
                chunk(&mut pipe, &[])?;
                let (code, next) = match result {
                    Ok(next) => (0, next),
                    Err(ReadError::Reset) => (1, start),
                    Err(ReadError::Other(error)) => (error.raw_os_error().unwrap_or(2) as u32, start),
                };
                status(&mut pipe, code)?;
                pipe.write_all(&next.to_le_bytes())?;
            }
            _ => return Ok(()),
        }
    }
}

fn drain_request(pipe: &mut std::fs::File, op: u8) -> std::io::Result<()> {
    let extra = match op {
        b'E' => 8,
        b'R' => 16,
        _ => 0,
    };
    let mut buffer = [0u8; 16];
    pipe.read_exact(&mut buffer[..extra])
}

fn reply_error(pipe: &mut std::fs::File, op: u8, code: u32) -> std::io::Result<()> {
    match op {
        b'Q' => status(pipe, code),
        b'E' => {
            chunk(pipe, &[])?;
            status(pipe, code)
        }
        b'R' => {
            chunk(pipe, &[])?;
            status(pipe, code)?;
            pipe.write_all(&0i64.to_le_bytes())
        }
        _ => Ok(()),
    }
}

/// `CatPod.exe --install-service` / `--uninstall-service`, run by the installer.
pub fn install(install: bool) -> windows::core::Result<()> {
    unsafe {
        let manager = OpenSCManagerW(None, None, SC_MANAGER_ALL_ACCESS)?;
        let name = wide(SERVICE_NAME);
        if let Ok(existing) = OpenServiceW(manager, pcwstr(&name), SERVICE_ALL_ACCESS) {
            let mut status = SERVICE_STATUS::default();
            let _ = ControlService(existing, SERVICE_CONTROL_STOP, &mut status);
            for _ in 0..50 {
                if QueryServiceStatus(existing, &mut status).is_err() || status.dwCurrentState == SERVICE_STOPPED {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let _ = DeleteService(existing);
            let _ = CloseServiceHandle(existing);
        }
        if install {
            let exe = std::env::current_exe().unwrap_or_default();
            let command = wide(&format!("\"{}\" --service", exe.display()));
            let display = wide("CatPod Index");
            // A deleted service lingers until its handles close; wait for it.
            let mut attempt = 0;
            let service = loop {
                let created = CreateServiceW(
                manager,
                pcwstr(&name),
                pcwstr(&display),
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                pcwstr(&command),
                None,
                None,
                None,
                None,
                None,
                );
                match created {
                    Err(_) if attempt < 40 => {
                        attempt += 1;
                        std::thread::sleep(std::time::Duration::from_millis(250));
                    }
                    other => break other?,
                }
            };
            let mut description_text = wide("Lets CatPod read the NTFS change journal so file search stays instant without administrator rights.");
            let description = SERVICE_DESCRIPTIONW { lpDescription: PWSTR(description_text.as_mut_ptr()) };
            let _ = ChangeServiceConfig2W(service, SERVICE_CONFIG_DESCRIPTION, Some(&description as *const _ as *const _));
            let _ = StartServiceW(service, None);
            let _ = CloseServiceHandle(service);
        }
        let _ = CloseServiceHandle(manager);
    }
    Ok(())
}
