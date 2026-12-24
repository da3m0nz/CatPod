//! In-app updates, as in the other YoRHa Software apps. Once a day CatPod asks
//! GitHub for the latest release. When a newer one is out, the tray menu offers
//! it; choosing it downloads the installer, checks it against the release's
//! SHA256SUMS.txt and runs it (Windows asks for administrator rights, and the
//! installer closes this copy). Nothing is sent but the request itself.

use crate::update::{self as releases, Release, Version};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Posted to the tray window. wparam: one of the `EVENT_` values.
pub const WM_UPDATE: u32 = WM_APP + 30;
pub const EVENT_FOUND: usize = 0;
pub const EVENT_READY: usize = 1;
pub const EVENT_FAILED: usize = 2;

const FIRST_CHECK: Duration = Duration::from_secs(60);
const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_SETUP: usize = 64 << 20;
const MAX_TEXT: usize = 1 << 20;

#[derive(Clone, Debug)]
pub enum State {
    Idle,
    Available(Release),
    Downloading(Release),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);
static READY: Mutex<Option<PathBuf>> = Mutex::new(None);
static TRAY: AtomicIsize = AtomicIsize::new(0);
static ENABLED: AtomicBool = AtomicBool::new(true);
static CHECK_NOW: AtomicBool = AtomicBool::new(false);

pub fn state() -> State {
    STATE.lock().unwrap().clone()
}

/// Starts the daily check. The first one waits a minute, so it never slows down sign-in.
pub fn start(tray: HWND, enabled: bool) {
    TRAY.store(tray.0 as isize, Relaxed);
    ENABLED.store(enabled, Relaxed);
    let _ = std::thread::Builder::new().name("update".into()).spawn(|| {
        let mut next = Instant::now() + FIRST_CHECK;
        loop {
            std::thread::sleep(Duration::from_secs(5));
            if super::app::shared().quit.load(Relaxed) {
                return;
            }
            let now = CHECK_NOW.swap(false, Relaxed);
            if !(now || (ENABLED.load(Relaxed) && Instant::now() >= next)) {
                continue;
            }
            next = Instant::now() + INTERVAL;
            if !matches!(state(), State::Idle) {
                continue;
            }
            if let Some(release) = check() {
                *STATE.lock().unwrap() = State::Available(release);
                post(EVENT_FOUND);
            }
        }
    });
}

/// Turns the daily check on or off; turning it on checks within seconds.
pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Relaxed);
    if enabled {
        CHECK_NOW.store(true, Relaxed);
    }
}

/// Downloads and checks the installer of the available release, in the background.
pub fn download() {
    let release = {
        let mut state = STATE.lock().unwrap();
        let State::Available(release) = state.clone() else { return };
        *state = State::Downloading(release.clone());
        release
    };
    let _ = std::thread::Builder::new().name("update-download".into()).spawn(move || {
        match fetch_installer(&release) {
            Some(path) => {
                *READY.lock().unwrap() = Some(path);
                post(EVENT_READY);
            }
            None => {
                *STATE.lock().unwrap() = State::Available(release);
                post(EVENT_FAILED);
            }
        }
    });
}

/// The checked installer, once `EVENT_READY` has arrived.
pub fn take_ready() -> Option<PathBuf> {
    READY.lock().unwrap().take()
}

/// Puts the release back on offer, for example when the user cancels the UAC prompt.
pub fn reoffer() {
    let mut state = STATE.lock().unwrap();
    if let State::Downloading(release) = state.clone() {
        *state = State::Available(release);
    }
}

fn post(event: usize) {
    let hwnd = HWND(TRAY.load(Relaxed) as _);
    unsafe {
        let _ = PostMessageW(hwnd, WM_UPDATE, WPARAM(event), LPARAM(0));
    }
}

fn check() -> Option<Release> {
    let body = get(releases::LATEST_RELEASE, MAX_TEXT)?;
    releases::newer_release(std::str::from_utf8(&body).ok()?, Version::current())
}

fn fetch_installer(release: &Release) -> Option<PathBuf> {
    let sums = get(&release.sums_url, MAX_TEXT)?;
    let expected = releases::checksum_for(std::str::from_utf8(&sums).ok()?, releases::SETUP_FILE)?;
    let setup = get(&release.setup_url, MAX_SETUP)?;
    if sha256(&setup)? != expected {
        return None;
    }
    let path = std::env::temp_dir().join(format!("CatPod-Setup-{}.exe", release.version));
    std::fs::write(&path, &setup).ok()?;
    Some(path)
}

fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    unsafe {
        let mut algorithm = BCRYPT_ALG_HANDLE::default();
        if BCryptOpenAlgorithmProvider(&mut algorithm, BCRYPT_SHA256_ALGORITHM, PCWSTR::null(), BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0)).is_err() {
            return None;
        }
        let status = BCryptHash(algorithm, None, data, &mut out);
        let _ = BCryptCloseAlgorithmProvider(algorithm, 0);
        status.is_ok().then_some(out)
    }
}

/// An owned WinHTTP handle.
struct Handle(*mut core::ffi::c_void);

impl Handle {
    fn new(raw: *mut core::ffi::c_void) -> Option<Handle> {
        (!raw.is_null()).then_some(Handle(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// HTTPS GET through the system proxy. WinHTTP follows GitHub's redirect to its
/// download host; anything but a 200 answer, or more than `limit` bytes, fails.
fn get(url: &str, limit: usize) -> Option<Vec<u8>> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/').map_or((rest, String::from("/")), |(h, p)| (h, format!("/{p}")));
    let host = super::util::wide(host);
    let path = super::util::wide(&path);
    let agent = super::util::wide(&format!("CatPod/{}", env!("CARGO_PKG_VERSION")));
    unsafe {
        let session = Handle::new(WinHttpOpen(PCWSTR(agent.as_ptr()), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000);
        let connection = Handle::new(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = Handle::new(WinHttpOpenRequest(connection.0, w!("GET"), PCWSTR(path.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        let headers: Vec<u16> = "Accept: application/vnd.github+json, application/octet-stream\r\n".encode_utf16().collect();
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let mut status = 0u32;
        let mut size = 4u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut _),
            &mut size,
            std::ptr::null_mut(),
        )
        .ok()?;
        if status != 200 {
            return None;
        }
        let mut body = Vec::new();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            WinHttpReadData(request.0, buffer.as_mut_ptr() as *mut _, buffer.len() as u32, &mut read).ok()?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buffer[..read as usize]);
            if body.len() > limit {
                return None;
            }
        }
        Some(body)
    }
}
