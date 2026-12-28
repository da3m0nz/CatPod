//! Changes that need administrator rights. CatPod itself runs as the signed-in
//! user; for these it starts a second copy of itself with `--admin` through
//! the Windows elevation prompt, which makes the one change and exits.
//!
//! The request is passed as hex so names with spaces or quotes survive the
//! command line, and the elevated copy accepts only the actions below.

use super::util::wide;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Service { name: String, action: super::services::Action },
    Startup { location: super::startup::Location, name: String, enabled: bool },
    /// Processes to end, in order (children before parents).
    End(Vec<(u32, i64)>),
    CloseTcp { local: (std::net::Ipv4Addr, u16), remote: (std::net::Ipv4Addr, u16) },
}

const SEPARATOR: char = '\u{1f}';

impl Request {
    fn encode(&self) -> String {
        let parts: Vec<String> = match self {
            Request::Service { name, action } => vec!["service".into(), name.clone(), action.code()],
            Request::Startup { location, name, enabled } => vec!["startup".into(), location.code().into(), name.clone(), if *enabled { "on" } else { "off" }.into()],
            Request::End(list) => std::iter::once("end".to_owned()).chain(list.iter().flat_map(|(pid, created)| [pid.to_string(), created.to_string()])).collect(),
            Request::CloseTcp { local, remote } => vec!["tcp".into(), local.0.to_string(), local.1.to_string(), remote.0.to_string(), remote.1.to_string()],
        };
        let joined = parts.join(&SEPARATOR.to_string());
        joined.bytes().map(|b| format!("{b:02x}")).collect()
    }

    fn decode(hex: &str) -> Option<Request> {
        if hex.len() % 2 != 0 || hex.len() > 8192 {
            return None;
        }
        let bytes: Option<Vec<u8>> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect();
        let text = String::from_utf8(bytes?).ok()?;
        let parts: Vec<&str> = text.split(SEPARATOR).collect();
        Some(match parts.as_slice() {
            ["service", name, action] => Request::Service { name: (*name).into(), action: super::services::Action::from_code(action)? },
            ["startup", location, name, state] => Request::Startup {
                location: super::startup::Location::from_code(location)?,
                name: (*name).into(),
                enabled: match *state {
                    "on" => true,
                    "off" => false,
                    _ => return None,
                },
            },
            ["end", rest @ ..] if !rest.is_empty() && rest.len() % 2 == 0 => {
                let pairs: Option<Vec<(u32, i64)>> = rest.chunks(2).map(|c| Some((c[0].parse().ok()?, c[1].parse().ok()?))).collect();
                Request::End(pairs?)
            }
            ["tcp", la, lp, ra, rp] => Request::CloseTcp { local: (la.parse().ok()?, lp.parse().ok()?), remote: (ra.parse().ok()?, rp.parse().ok()?) },
            _ => return None,
        })
    }

    /// Does the change in this process.
    fn run_here(&self) -> Result<(), bool> {
        match self {
            Request::Service { name, action } => super::services::apply(name, *action),
            Request::Startup { location, name, enabled } => super::startup::set(*location, name, *enabled),
            Request::End(list) => {
                let mut result = Ok(());
                for (pid, created) in list {
                    match super::procs::end(*pid, *created) {
                        Ok(()) => {}
                        Err(super::procs::EndError::Denied) => result = Err(true),
                        Err(_) if result.is_ok() => result = Err(false),
                        Err(_) => {}
                    }
                }
                result
            }
            Request::CloseTcp { local, remote } => super::net::close(*local, *remote),
        }
    }
}

/// How a change went.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Done,
    /// The user said no to the elevation prompt.
    Cancelled,
    Failed,
}

/// Makes the change, asking for administrator rights only if it needs them.
/// Blocks until done: call it off the UI thread.
pub fn perform(request: &Request) -> Outcome {
    match request.run_here() {
        Ok(()) => Outcome::Done,
        Err(false) => Outcome::Failed,
        Err(true) => elevated(request),
    }
}

fn elevated(request: &Request) -> Outcome {
    let Ok(exe) = std::env::current_exe() else { return Outcome::Failed };
    let exe = wide(&exe.to_string_lossy());
    let parameters = wide(&format!("--admin {}", request.encode()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: windows::core::PCWSTR(exe.as_ptr()),
        lpParameters: windows::core::PCWSTR(parameters.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut info).is_err() {
            let cancelled = GetLastError() == ERROR_CANCELLED;
            return if cancelled { Outcome::Cancelled } else { Outcome::Failed };
        }
        if info.hProcess.is_invalid() {
            return Outcome::Failed;
        }
        let _ = WaitForSingleObject(info.hProcess, 60_000);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        if code == 0 {
            Outcome::Done
        } else {
            Outcome::Failed
        }
    }
}

/// The `--admin` entry point: run one request and exit with 0 on success.
pub fn main(hex: &str) -> ! {
    let code = match Request::decode(hex) {
        Some(request) => i32::from(request.run_here().is_err()),
        None => 2,
    };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip() {
        let requests = [
            Request::Service { name: "Spooler".into(), action: super::super::services::Action::Restart },
            Request::Startup { location: super::super::startup::Location::MachineRegistry32, name: "Odd \"name\" with spaces".into(), enabled: false },
            Request::End(vec![(4242, 133_000_000_000_000_000), (7, 1)]),
            Request::CloseTcp { local: ("10.0.0.2".parse().unwrap(), 51000), remote: ("1.1.1.1".parse().unwrap(), 443) },
        ];
        for r in requests {
            assert_eq!(Request::decode(&r.encode()), Some(r));
        }
        assert_eq!(Request::decode("zz"), None);
        assert_eq!(Request::decode(&"rm -rf".bytes().map(|b| format!("{b:02x}")).collect::<String>()), None);
    }
}
