//! Windows services: list them, start, stop and change how they start.
//! Changing a service needs administrator rights; `admin` runs the change
//! through an elevated copy of CatPod when this one has none.

use super::util::{pcwstr, wide};
use windows::Win32::Foundation::*;
use windows::Win32::System::Services::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Running,
    Stopped,
    /// Starting, stopping, pausing or paused.
    Changing,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartType {
    Automatic,
    AutomaticDelayed,
    Manual,
    Disabled,
    /// Boot and system drivers; never shown for services, kept for completeness.
    Other,
}

impl StartType {
    pub fn code(self) -> &'static str {
        match self {
            StartType::Automatic => "auto",
            StartType::AutomaticDelayed => "delayed",
            StartType::Manual => "manual",
            StartType::Disabled => "disabled",
            StartType::Other => "other",
        }
    }

    pub fn from_code(code: &str) -> Option<StartType> {
        Some(match code {
            "auto" => StartType::Automatic,
            "delayed" => StartType::AutomaticDelayed,
            "manual" => StartType::Manual,
            "disabled" => StartType::Disabled,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Service {
    pub name: String,
    pub display: String,
    pub state: State,
    pub pid: u32,
    pub start: StartType,
    pub description: String,
}

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn manager(access: u32) -> Option<Handle> {
    unsafe { OpenSCManagerW(None, None, access).ok().map(Handle) }
}

/// Every Win32 service with its state, process and start type. Takes a moment: call it off the UI thread.
pub fn list() -> Vec<Service> {
    let Some(scm) = manager(SC_MANAGER_ENUMERATE_SERVICE | SC_MANAGER_CONNECT) else { return Vec::new() };
    let mut needed = 0u32;
    let mut count = 0u32;
    let mut resume = 0u32;
    let mut buffer: Vec<u64> = Vec::new();
    unsafe {
        let _ = EnumServicesStatusExW(scm.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, None, &mut needed, &mut count, Some(&mut resume), None);
        buffer.resize(needed as usize / 8 + 512, 0);
        resume = 0;
        let bytes = std::slice::from_raw_parts_mut(buffer.as_mut_ptr() as *mut u8, buffer.len() * 8);
        if EnumServicesStatusExW(scm.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, Some(bytes), &mut needed, &mut count, Some(&mut resume), None).is_err() {
            return Vec::new();
        }
        let entries = std::slice::from_raw_parts(buffer.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize);
        entries
            .iter()
            .map(|e| {
                let name = e.lpServiceName.to_string().unwrap_or_default();
                let state = match e.ServiceStatusProcess.dwCurrentState {
                    SERVICE_RUNNING => State::Running,
                    SERVICE_STOPPED => State::Stopped,
                    _ => State::Changing,
                };
                let (start, description) = details(&scm, &name);
                Service {
                    display: e.lpDisplayName.to_string().unwrap_or_else(|_| name.clone()),
                    name,
                    state,
                    pid: e.ServiceStatusProcess.dwProcessId,
                    start,
                    description,
                }
            })
            .collect()
    }
}

fn details(scm: &Handle, name: &str) -> (StartType, String) {
    let name_w = wide(name);
    unsafe {
        let Ok(service) = OpenServiceW(scm.0, pcwstr(&name_w), SERVICE_QUERY_CONFIG) else { return (StartType::Other, String::new()) };
        let service = Handle(service);
        let mut needed = 0u32;
        let _ = QueryServiceConfigW(service.0, None, 0, &mut needed);
        let mut buffer = vec![0u64; needed as usize / 8 + 1];
        let config = buffer.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW;
        let mut start = StartType::Other;
        if QueryServiceConfigW(service.0, Some(config), (buffer.len() * 8) as u32, &mut needed).is_ok() {
            start = match (*config).dwStartType {
                SERVICE_AUTO_START => StartType::Automatic,
                SERVICE_DEMAND_START => StartType::Manual,
                SERVICE_DISABLED => StartType::Disabled,
                _ => StartType::Other,
            };
        }
        if start == StartType::Automatic && delayed(&service) {
            start = StartType::AutomaticDelayed;
        }
        let mut description = String::new();
        let _ = QueryServiceConfig2W(service.0, SERVICE_CONFIG_DESCRIPTION, None, &mut needed);
        if needed > 0 {
            let mut buffer = vec![0u64; needed as usize / 8 + 1];
            let bytes = std::slice::from_raw_parts_mut(buffer.as_mut_ptr() as *mut u8, buffer.len() * 8);
            if QueryServiceConfig2W(service.0, SERVICE_CONFIG_DESCRIPTION, Some(bytes), &mut needed).is_ok() {
                let info = &*(buffer.as_ptr() as *const SERVICE_DESCRIPTIONW);
                if !info.lpDescription.is_null() {
                    description = info.lpDescription.to_string().unwrap_or_default();
                }
            }
        }
        (start, description)
    }
}

fn delayed(service: &Handle) -> bool {
    let mut info = SERVICE_DELAYED_AUTO_START_INFO::default();
    let mut needed = 0u32;
    unsafe {
        let bytes = std::slice::from_raw_parts_mut(&mut info as *mut _ as *mut u8, std::mem::size_of::<SERVICE_DELAYED_AUTO_START_INFO>());
        QueryServiceConfig2W(service.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(bytes), &mut needed).is_ok() && info.fDelayedAutostart.as_bool()
    }
}

/// What to do with a service.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Start,
    Stop,
    Restart,
    SetStart(StartType),
}

impl Action {
    pub fn code(self) -> String {
        match self {
            Action::Start => "start".into(),
            Action::Stop => "stop".into(),
            Action::Restart => "restart".into(),
            Action::SetStart(t) => format!("start-type={}", t.code()),
        }
    }

    pub fn from_code(code: &str) -> Option<Action> {
        Some(match code {
            "start" => Action::Start,
            "stop" => Action::Stop,
            "restart" => Action::Restart,
            _ => Action::SetStart(StartType::from_code(code.strip_prefix("start-type=")?)?),
        })
    }
}

/// Runs an action here. `Err(true)` means it needs administrator rights.
pub fn apply(name: &str, action: Action) -> Result<(), bool> {
    let scm = manager(SC_MANAGER_CONNECT).ok_or(false)?;
    let name_w = wide(name);
    let access = match action {
        Action::Start => SERVICE_START | SERVICE_QUERY_STATUS,
        Action::Stop => SERVICE_STOP | SERVICE_QUERY_STATUS,
        Action::Restart => SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS,
        Action::SetStart(_) => SERVICE_CHANGE_CONFIG,
    };
    let denied = |e: windows::core::Error| e.code() == ERROR_ACCESS_DENIED.to_hresult();
    unsafe {
        let service = Handle(OpenServiceW(scm.0, pcwstr(&name_w), access).map_err(denied)?);
        match action {
            Action::Start => start(&service),
            Action::Stop => stop(&service),
            Action::Restart => {
                stop(&service)?;
                start(&service)
            }
            Action::SetStart(kind) => {
                let code = match kind {
                    StartType::Automatic | StartType::AutomaticDelayed => SERVICE_AUTO_START,
                    StartType::Manual => SERVICE_DEMAND_START,
                    StartType::Disabled => SERVICE_DISABLED,
                    StartType::Other => return Err(false),
                };
                ChangeServiceConfigW(service.0, ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE), code, SERVICE_ERROR(SERVICE_NO_CHANGE), None, None, None, None, None, None, None)
                    .map_err(denied)?;
                if matches!(kind, StartType::Automatic | StartType::AutomaticDelayed) {
                    let mut info = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: (kind == StartType::AutomaticDelayed).into() };
                    let _ = ChangeServiceConfig2W(service.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(&mut info as *mut _ as *const _));
                }
                Ok(())
            }
        }
    }
}

fn status(service: &Handle) -> Option<SERVICE_STATUS> {
    let mut status = SERVICE_STATUS::default();
    unsafe { QueryServiceStatus(service.0, &mut status).ok().map(|_| status) }
}

/// Waits up to 15 seconds for a service to reach `state`.
fn wait(service: &Handle, state: SERVICE_STATUS_CURRENT_STATE) -> bool {
    for _ in 0..150 {
        match status(service) {
            Some(s) if s.dwCurrentState == state => return true,
            None => return false,
            _ => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
    false
}

fn start(service: &Handle) -> Result<(), bool> {
    unsafe {
        match StartServiceW(service.0, None) {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_SERVICE_ALREADY_RUNNING.to_hresult() => return Ok(()),
            Err(e) => return Err(e.code() == ERROR_ACCESS_DENIED.to_hresult()),
        }
    }
    wait(service, SERVICE_RUNNING).then_some(()).ok_or(false)
}

fn stop(service: &Handle) -> Result<(), bool> {
    let mut status = SERVICE_STATUS::default();
    unsafe {
        match ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_SERVICE_NOT_ACTIVE.to_hresult() => return Ok(()),
            Err(e) => return Err(e.code() == ERROR_ACCESS_DENIED.to_hresult()),
        }
    }
    wait(service, SERVICE_STOPPED).then_some(()).ok_or(false)
}

/// The service names a process hosts (svchost.exe holds several).
pub fn in_process(list: &[Service], pid: u32) -> Vec<&Service> {
    list.iter().filter(|s| s.pid == pid && pid != 0).collect()
}

/// The display name, falling back to the key name.
pub fn label(service: &Service) -> &str {
    if service.display.is_empty() {
        &service.name
    } else {
        &service.display
    }
}
