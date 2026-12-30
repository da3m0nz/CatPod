//! The tray side of CatPod: the running animal, the menu, the hotkey and startup.

use super::i18n::{self, t, Language, S};
use super::indexer::{self, Shared, WM_INDEX_CHANGED};
use super::menu::{self, Entry};
use super::metrics::{Metrics, Snapshot};
use super::runner::{self, IconSet};
use super::settings::{self, LanguageChoice, Settings, SpeedSource, Theme};
use super::ui;
use super::update::{self, State as UpdateState, WM_UPDATE};
use super::util::{pcwstr, wide};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{w, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_TRAY: u32 = WM_APP + 1;
pub const WM_SHOW_SEARCH: u32 = WM_APP + 2;
const WM_METRICS: u32 = WM_APP + 3;
const WM_OPEN_LOCKS: u32 = WM_APP + 4;

thread_local! {
    static PENDING_LOCKS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}
const TRAY_CLASS: &str = "CatPod.Tray";
const TIMER_RUN: usize = 1;
const TIMER_WARM: usize = 2;
const HOTKEY_SEARCH: i32 = 1;

const ID_SEARCH: u32 = 1;
const ID_HELP: u32 = 2;
const ID_GAME: u32 = 3;
const ID_UPDATE: u32 = 4;
const ID_SETTINGS: u32 = 5;
const ID_TASKS: u32 = 6;
const ID_REBUILD: u32 = 300;
const ID_ABOUT: u32 = 301;
const ID_QUIT: u32 = 302;
pub const FPS: [u32; 4] = [10, 20, 30, 40];

pub struct Shareds {
    pub index: Arc<Shared>,
    pub snapshot: Mutex<Snapshot>,
    pub load: AtomicU32,
    pub want_slow: AtomicBool,
    pub want_gpu: AtomicBool,
    pub keep_history: AtomicBool,
    pub quit: AtomicBool,
}

struct App {
    hwnd: HWND,
    settings: Settings,
    icons: IconSet,
    frame: usize,
    interval: u32,
    taskbar_created: u32,
    added: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn shared() -> &'static Shareds {
    static SHARED: std::sync::OnceLock<Shareds> = std::sync::OnceLock::new();
    SHARED.get_or_init(|| Shareds {
        index: Shared::new(),
        snapshot: Mutex::new(Snapshot::default()),
        load: AtomicU32::new(0),
        want_slow: AtomicBool::new(false),
        want_gpu: AtomicBool::new(false),
        keep_history: AtomicBool::new(false),
        quit: AtomicBool::new(false),
    })
}

pub fn settings() -> Settings {
    APP.with(|app| app.borrow().as_ref().map(|a| a.settings.clone())).unwrap_or_else(Settings::load)
}

pub fn update_settings(change: impl FnOnce(&mut Settings)) {
    APP.with(|app| {
        if let Some(app) = app.borrow_mut().as_mut() {
            change(&mut app.settings);
            app.settings.save();
        }
    });
}

pub fn apply_language(choice: LanguageChoice) {
    let language = match choice {
        LanguageChoice::English => Language::English,
        LanguageChoice::Persian => Language::Persian,
        LanguageChoice::System => {
            if unsafe { GetUserDefaultUILanguage() } & 0x3FF == 0x29 {
                Language::Persian
            } else {
                Language::English
            }
        }
    };
    i18n::set(language);
    settings::set_explorer_label(language == Language::Persian);
}

/// Dark context menus follow the app theme (undocumented uxtheme ordinals, as Explorer uses).
pub fn apply_menu_theme(theme: Theme) {
    unsafe {
        let Ok(module) = LoadLibraryW(windows::core::w!("uxtheme.dll")) else { return };
        let mode = match theme {
            Theme::System => 1,
            Theme::Dark => 2,
            Theme::Light => 3,
        };
        if let Some(set_mode) = GetProcAddress(module, PCSTR(135 as *const u8)) {
            let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            set_mode(mode);
        }
        if let Some(flush) = GetProcAddress(module, PCSTR(136 as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

pub fn dark_ui(theme: Theme) -> bool {
    match theme {
        Theme::System => settings::system_dark(false),
        Theme::Light => false,
        Theme::Dark => true,
    }
}

/// True when the installer set up the logon task (so the Run key is not needed).
fn installed_with_logon_task() -> bool {
    let name = wide("Software\\YoRHa Software\\CatPod");
    let value = wide("LogonTask");
    let mut data = 0u32;
    let mut size = 4u32;
    unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, pcwstr(&name), pcwstr(&value), RRF_RT_REG_DWORD, None, Some(&mut data as *mut u32 as *mut _), Some(&mut size))
            .is_ok()
            && data != 0
    }
}

/// Asks a CatPod that is already running to show what is using `paths`. False when none is running.
pub fn send_locks(paths: &[String]) -> bool {
    let class = wide(TRAY_CLASS);
    let Ok(hwnd) = (unsafe { FindWindowW(pcwstr(&class), PCWSTR::null()) }) else { return false };
    let text: Vec<u16> = paths.join("\n").encode_utf16().collect();
    let data = windows::Win32::System::DataExchange::COPYDATASTRUCT { dwData: COPY_LOCKS, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as *mut _ };
    unsafe {
        let mut process = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut process));
        let _ = AllowSetForegroundWindow(process);
        SendMessageW(hwnd, WM_COPYDATA, WPARAM(0), LPARAM(&data as *const _ as isize));
    }
    true
}

const COPY_LOCKS: usize = 0x4C4B;

pub fn main(login: bool, locks: Vec<String>) {
    let settings = Settings::load();
    if login && !settings.open_at_login {
        return;
    }
    let mutex_name = wide("Local\\YoRHa.CatPod");
    let _mutex = unsafe { CreateMutexW(None, true, pcwstr(&mutex_name)) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        let class = wide(TRAY_CLASS);
        if let Ok(hwnd) = unsafe { FindWindowW(pcwstr(&class), PCWSTR::null()) } {
            unsafe {
                let mut process = 0u32;
                windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, Some(&mut process));
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(None);
                let _ = AllowSetForegroundWindow(process);
                let _ = PostMessageW(hwnd, WM_SHOW_SEARCH, WPARAM(0), LPARAM(0));
            }
        }
        return;
    }

    unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
    }
    apply_language(settings.language);
    apply_menu_theme(settings.theme);
    let shared = shared();

    // The index loads from its cache and starts following changes at once.
    {
        let index = shared.index.clone();
        std::thread::Builder::new().name("index".into()).spawn(move || indexer::run(index)).ok();
    }

    let hwnd = create_tray_window();
    shared.index.hwnd.store(hwnd.0 as isize, Relaxed);
    shared.want_gpu.store(needs_gpu(&settings), Relaxed);
    shared.keep_history.store(settings.keep_history, Relaxed);
    start_metrics(hwnd);

    let taskbar_created = unsafe { RegisterWindowMessageW(windows::core::w!("TaskbarCreated")) };
    let size = tray_icon_size(hwnd);
    let dark_taskbar = settings::system_dark(true);
    let icons = IconSet::build(&settings.runner, size, dark_taskbar);
    if !locks.is_empty() {
        super::tasks::show_locks(locks);
    }
    let first_run = settings.first_run;
    let check_updates = settings.check_updates;
    APP.with(|app| {
        *app.borrow_mut() = Some(App {
            hwnd,
            settings,
            icons,
            frame: 0,
            interval: 200,
            taskbar_created,
            added: false,
        })
    });
    add_tray_icon();
    update::start(hwnd, check_updates);
    unsafe {
        SetTimer(hwnd, TIMER_RUN, 200, None);
        // The search window is built a moment after start, so the hotkey opens it instantly.
        SetTimer(hwnd, TIMER_WARM, 1500, None);
    }
    let hotkey_ok = unsafe {
        RegisterHotKey(hwnd, HOTKEY_SEARCH, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32).is_ok()
    };
    if !hotkey_ok {
        balloon(t(S::AppName), t(S::HotkeyTaken));
    } else if first_run {
        balloon(t(S::FirstRunTitle), t(S::FirstRunText));
        update_settings(|s| s.first_run = false);
    }

    let mut message = MSG::default();
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if ui::pre_translate(&message) {
                continue;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    shared.quit.store(true, Relaxed);
    shared.index.shutdown();
    // Give the indexer a moment to save its cache.
    std::thread::sleep(Duration::from_millis(50));
}

fn create_tray_window() -> HWND {
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = wide(TRAY_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tray_proc),
            hInstance: instance.into(),
            lpszClassName: pcwstr(&class),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            pcwstr(&class),
            windows::core::w!("CatPod"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            instance,
            None,
        )
        .unwrap_or_default()
    }
}

fn tray_icon_size(hwnd: HWND) -> u32 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96);
        windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXSMICON, dpi).max(16) as u32
    }
}

fn start_metrics(hwnd: HWND) {
    let hwnd_value = hwnd.0 as isize;
    std::thread::Builder::new()
        .name("metrics".into())
        .spawn(move || {
            let shared = shared();
            let mut metrics = Metrics::new();
            let mut recorder = super::recorder::Recorder::new();
            let mut tick = 0u32;
            while !shared.quit.load(Relaxed) {
                metrics.update_fast(shared.want_gpu.load(Relaxed));
                if shared.want_slow.swap(false, Relaxed) || tick % 5 == 0 && tick > 0 {
                    metrics.update_slow();
                }
                tick += 1;
                // History, just after a slow pass (every 15 s), which reads disk and network.
                if tick % super::recorder::EVERY as u32 == 1 {
                    if shared.keep_history.load(Relaxed) {
                        recorder.record(&metrics.snapshot);
                    } else {
                        recorder.pause();
                    }
                }
                let snapshot = metrics.snapshot.clone();
                *shared.snapshot.lock().unwrap() = snapshot;
                unsafe {
                    let _ = PostMessageW(HWND(hwnd_value as _), WM_METRICS, WPARAM(0), LPARAM(0));
                }
                std::thread::sleep(Duration::from_millis(1000));
            }
        })
        .ok();
}

fn load_value(snapshot: &Snapshot, source: SpeedSource) -> f32 {
    match source {
        SpeedSource::Cpu => snapshot.cpu.total,
        SpeedSource::Gpu => snapshot.gpu.unwrap_or(0.0),
        SpeedSource::Memory => snapshot.memory.load,
    }
}

fn notify_data(app: &App) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: app.hwnd,
        uID: 1,
        ..Default::default()
    }
}

fn copy_into(target: &mut [u16], text: &str) {
    let units: Vec<u16> = text.encode_utf16().take(target.len() - 1).collect();
    target[..units.len()].copy_from_slice(&units);
    target[units.len()] = 0;
}

/// The tooltip: the readings chosen in Settings, one per line ("CPU: 26.8%").
fn tooltip(app: &App) -> String {
    use settings::tip;
    let snapshot = shared().snapshot.lock().unwrap().clone();
    let chosen = app.settings.tooltip;
    let mut lines: Vec<String> = Vec::new();
    let mut line = |label: S, value: String| lines.push(format!("{}: {value}", t(label)));
    if chosen & tip::CPU != 0 {
        line(S::Cpu, i18n::percent(snapshot.cpu.total));
    }
    if chosen & tip::GPU != 0 {
        if let Some(gpu) = snapshot.gpu {
            line(S::Gpu, i18n::percent(gpu));
        }
    }
    if chosen & tip::MEMORY != 0 {
        line(S::Memory, i18n::percent(snapshot.memory.load));
    }
    if chosen & tip::DISK != 0 {
        if let Some(disk) = snapshot.disk {
            line(S::Disk, format!("{}/s", i18n::bytes(disk.read_per_second + disk.write_per_second)));
        }
    }
    if chosen & tip::NETWORK != 0 {
        if let Some(network) = snapshot.network {
            line(S::Network, format!("↑ {}/s  ↓ {}/s", i18n::bytes(network.sent_per_second), i18n::bytes(network.received_per_second)));
        }
    }
    if chosen & tip::TEMPERATURE != 0 {
        if let Some(temperature) = snapshot.temperature {
            line(S::Temperature, temperature_text(temperature, app.settings.fahrenheit));
        }
    }
    if chosen & tip::BATTERY != 0 {
        if let Some(battery) = snapshot.battery {
            let state = if battery.charging { format!(" · {}", t(S::Charging)) } else if battery.plugged { format!(" · {}", t(S::PluggedIn)) } else { String::new() };
            line(S::Battery, format!("{}{state}", i18n::percent(battery.percent)));
        }
    }
    if lines.is_empty() {
        return t(S::AppName).to_owned();
    }
    if i18n::is_rtl() {
        // A right-to-left mark keeps each Persian line in order, with its number at the end.
        for line in &mut lines {
            line.insert(0, '\u{200F}');
        }
    }
    lines.join("\n")
}

fn add_tray_icon() {
    APP.with(|app| {
        let mut borrow = app.borrow_mut();
        let Some(app) = borrow.as_mut() else { return };
        let mut data = notify_data(app);
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = WM_TRAY;
        data.hIcon = app.icons.icons.first().copied().unwrap_or_default();
        copy_into(&mut data.szTip, &tooltip(app));
        unsafe {
            app.added = Shell_NotifyIconW(NIM_ADD, &data).as_bool();
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
    });
}

fn balloon(title: &str, text: &str) {
    APP.with(|app| {
        let borrow = app.borrow();
        let Some(app) = borrow.as_ref() else { return };
        let mut data = notify_data(app);
        data.uFlags = NIF_INFO | NIF_SHOWTIP;
        data.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
        data.hBalloonIcon = app.icons.icons.first().copied().unwrap_or_default();
        copy_into(&mut data.szInfoTitle, title);
        copy_into(&mut data.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    });
}

fn advance_frame() {
    APP.with(|app| {
        let Ok(mut borrow) = app.try_borrow_mut() else { return };
        let Some(app) = borrow.as_mut() else { return };
        if app.icons.icons.is_empty() {
            return;
        }
        app.frame = (app.frame + 1) % app.icons.icons.len();
        let mut data = notify_data(app);
        // With NOTIFYICON_VERSION_4 every change must ask for the standard
        // tooltip again, or Windows turns it off.
        data.uFlags = NIF_ICON | NIF_SHOWTIP;
        data.hIcon = app.icons.icons[app.frame];
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
        // The animal runs faster as the load rises: 2 frames a second when idle,
        // up to the chosen top speed at full load.
        let load = f32::from_bits(shared().load.load(Relaxed)).clamp(0.0, 100.0);
        let speed = (load / 5.0).max(1.0);
        let fastest = 1000 / app.settings.max_fps.max(1);
        let interval = ((500.0 / speed) as u32).max(fastest);
        if interval != app.interval {
            app.interval = interval;
            unsafe {
                SetTimer(app.hwnd, TIMER_RUN, interval, None);
            }
        }
    });
}

fn on_metrics() {
    APP.with(|app| {
        let Ok(borrow) = app.try_borrow() else { return };
        let Some(app) = borrow.as_ref() else { return };
        let snapshot = shared().snapshot.lock().unwrap().clone();
        shared().load.store(load_value(&snapshot, app.settings.speed_source).to_bits(), Relaxed);
        let mut data = notify_data(app);
        data.uFlags = NIF_TIP | NIF_SHOWTIP;
        copy_into(&mut data.szTip, &tooltip(app));
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    });
}

fn rebuild_icons() {
    APP.with(|app| {
        let mut borrow = app.borrow_mut();
        let Some(app) = borrow.as_mut() else { return };
        let size = tray_icon_size(app.hwnd);
        app.icons = IconSet::build(&app.settings.runner, size, settings::system_dark(true));
        app.frame = 0;
        let mut data = notify_data(app);
        // With NOTIFYICON_VERSION_4 every change must ask for the standard
        // tooltip again, or Windows turns it off.
        data.uFlags = NIF_ICON | NIF_SHOWTIP;
        data.hIcon = app.icons.icons.first().copied().unwrap_or_default();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    });
}

fn temperature_text(celsius: f32, fahrenheit: bool) -> String {
    if fahrenheit {
        i18n::localize_digits(&format!("{:.1}°F", celsius * 9.0 / 5.0 + 32.0))
    } else {
        i18n::localize_digits(&format!("{celsius:.1}°C"))
    }
}

fn runner_label(info: &runner::RunnerInfo) -> String {
    match runner::built_in(&info.key).filter(|_| !info.custom) {
        Some(r) if i18n::is_rtl() => r.name_fa.to_owned(),
        Some(r) => r.name.to_owned(),
        None => info.key.clone(),
    }
}

/// The runners to choose from, with their names in the interface language.
pub fn runners() -> Vec<(String, String)> {
    runner::list().iter().map(|info| (info.key.clone(), runner_label(info))).collect()
}

fn show_menu(hwnd: HWND) {
    shared().want_slow.store(true, Relaxed);
    let s = settings();
    let snapshot = shared().snapshot.lock().unwrap().clone();
    let item = |id: u32, label: &str| Entry::Item { id, label: label.to_owned(), shortcut: None, danger: false };
    let mut entries = vec![
        Entry::Panel,
        Entry::Separator,
        Entry::Item { id: ID_SEARCH, label: t(S::SearchFiles).to_owned(), shortcut: Some("Ctrl+Alt+Space".into()), danger: false },
    ];
    match update::state() {
        UpdateState::Available(release) => {
            entries.push(item(ID_UPDATE, &t(S::UpdateInstall).replace("{version}", &i18n::localize_digits(&release.version.to_string()))));
        }
        UpdateState::Downloading(_) => entries.push(item(0, t(S::UpdateDownloading))),
        UpdateState::Idle => {}
    }
    entries.extend([
        Entry::Separator,
        item(ID_TASKS, t(S::TasksMenu)),
        item(ID_SETTINGS, t(S::SettingsMenu)),
        item(ID_HELP, t(S::Help)),
        item(ID_GAME, t(S::Game)),
        item(ID_REBUILD, t(S::RebuildIndex)),
        item(ID_ABOUT, t(S::About)),
        Entry::Separator,
        Entry::Item { id: ID_QUIT, label: t(S::Quit).to_owned(), shortcut: None, danger: true },
    ]);
    let command = menu::track(hwnd, entries, &snapshot, s.fahrenheit, dark_ui(s.theme));
    if command != 0 {
        run_command(hwnd, command);
    }
}

fn run_command(hwnd: HWND, command: u32) {
    match command {
        ID_SEARCH => ui::toggle(true),
        ID_HELP => ui::show_help(),
        ID_GAME => super::game::show(),
        ID_UPDATE => update::download(),
        ID_SETTINGS => super::settings_window::show(),
        ID_TASKS => super::tasks::show(),
        ID_REBUILD => shared().index.request_rebuild(),
        ID_ABOUT => about(hwnd),
        ID_QUIT => quit(),
        _ => {}
    }
}

/// Tells every open window that a setting changed.
fn refresh_windows() {
    ui::settings_changed();
    super::game::settings_changed();
    super::settings_window::settings_changed();
    super::tasks::settings_changed();
}

pub fn set_runner(key: String) {
    update_settings(|s| s.runner = key);
    rebuild_icons();
    refresh_windows();
}

pub fn open_runners_folder() {
    let folder = wide(&runner::custom_folder().to_string_lossy());
    unsafe {
        ShellExecuteW(None, w!("open"), pcwstr(&folder), None, None, SW_SHOWNORMAL);
    }
}

pub fn set_theme(theme: Theme) {
    update_settings(|s| s.theme = theme);
    apply_menu_theme(theme);
    refresh_windows();
}

/// Whether the GPU reading is needed: for the runner's speed or the tooltip.
fn needs_gpu(s: &Settings) -> bool {
    s.speed_source == SpeedSource::Gpu || s.tooltip & settings::tip::GPU != 0
}

pub fn set_speed_source(source: SpeedSource) {
    update_settings(|s| s.speed_source = source);
    shared().want_gpu.store(needs_gpu(&settings()), Relaxed);
    on_metrics();
    refresh_windows();
}

pub fn set_max_fps(fps: u32) {
    update_settings(|s| s.max_fps = fps);
    refresh_windows();
}

pub fn set_fahrenheit(fahrenheit: bool) {
    update_settings(|s| s.fahrenheit = fahrenheit);
    on_metrics();
    refresh_windows();
}

pub fn set_language(language: LanguageChoice) {
    update_settings(|s| s.language = language);
    apply_language(language);
    on_metrics();
    refresh_windows();
}

pub fn set_open_at_login(enabled: bool) {
    update_settings(|s| s.open_at_login = enabled);
    if !installed_with_logon_task() {
        settings::set_run_key(enabled);
    }
    refresh_windows();
}

pub fn set_keep_history(enabled: bool) {
    update_settings(|s| s.keep_history = enabled);
    shared().keep_history.store(enabled, Relaxed);
    refresh_windows();
}

pub fn set_check_updates(enabled: bool) {
    update_settings(|s| s.check_updates = enabled);
    update::set_enabled(enabled);
    refresh_windows();
}

/// Shows or hides one reading in the tray icon's tooltip.
pub fn set_tooltip_item(item: u32, on: bool) {
    update_settings(|s| s.tooltip = if on { s.tooltip | item } else { s.tooltip & !item });
    shared().want_gpu.store(needs_gpu(&settings()), Relaxed);
    on_metrics();
    refresh_windows();
}

pub fn rebuild_index() {
    shared().index.request_rebuild();
}

fn about(hwnd: HWND) {
    let text = t(S::AboutText).replace("{version}", &i18n::localize_digits(env!("CARGO_PKG_VERSION")));
    let text = wide(&text);
    let title = wide(t(S::About));
    let mut style = MB_OK | MB_ICONINFORMATION;
    if i18n::is_rtl() {
        style |= MB_RTLREADING | MB_RIGHT;
    }
    unsafe {
        MessageBoxW(hwnd, pcwstr(&text), pcwstr(&title), style);
    }
}

fn on_update(hwnd: HWND, event: usize) {
    match event {
        update::EVENT_FOUND => {
            let UpdateState::Available(release) = update::state() else { return };
            let version = release.version.to_string();
            // Tell the user once per version; after that the menu item is enough.
            if settings().update_notified != version {
                let title = t(S::UpdateAvailableTitle).replace("{version}", &i18n::localize_digits(&version));
                balloon(&title, t(S::UpdateAvailableText));
                update_settings(|s| s.update_notified = version);
            }
        }
        update::EVENT_READY => {
            let Some(path) = update::take_ready() else { return };
            let file = wide(&path.to_string_lossy());
            // The installer asks for administrator rights and closes this copy itself.
            let result = unsafe { ShellExecuteW(hwnd, w!("open"), PCWSTR(file.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
            if result.0 as isize > 32 {
                quit();
            } else {
                update::reoffer();
            }
        }
        update::EVENT_FAILED => balloon(t(S::UpdateFailedTitle), t(S::UpdateFailedText)),
        _ => {}
    }
}

pub fn quit() {
    ui::destroy();
    APP.with(|app| {
        if let Some(app) = app.borrow_mut().take() {
            let data = notify_data(&app);
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                let _ = DestroyWindow(app.hwnd);
            }
        }
    });
    unsafe { PostQuitMessage(0) };
}

extern "system" fn tray_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_MEASUREITEM if menu::measure(lparam) => return LRESULT(1),
        WM_DRAWITEM if menu::draw(lparam) => return LRESULT(1),
        WM_TIMER => {
            match wparam.0 {
                TIMER_RUN => advance_frame(),
                TIMER_WARM => unsafe {
                    let _ = KillTimer(hwnd, TIMER_WARM);
                    ui::prepare();
                },
                _ => {}
            }
            LRESULT(0)
        }
        WM_METRICS => {
            on_metrics();
            LRESULT(0)
        }
        WM_COPYDATA => unsafe {
            let data = &*(lparam.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT);
            if data.dwData == COPY_LOCKS && !data.lpData.is_null() && data.cbData < 1 << 20 {
                let units = std::slice::from_raw_parts(data.lpData as *const u16, data.cbData as usize / 2);
                let paths: Vec<String> = String::from_utf16_lossy(units).split('\n').filter(|p| !p.is_empty()).map(str::to_owned).collect();
                // Opened after this message returns, so the sender isn't kept waiting.
                PENDING_LOCKS.with(|p| *p.borrow_mut() = paths);
                let _ = PostMessageW(hwnd, WM_OPEN_LOCKS, WPARAM(0), LPARAM(0));
            }
            LRESULT(1)
        },
        WM_OPEN_LOCKS => {
            let paths = PENDING_LOCKS.with(|p| std::mem::take(&mut *p.borrow_mut()));
            if !paths.is_empty() {
                super::tasks::show_locks(paths);
            }
            LRESULT(0)
        }
        WM_TRAY => {
            // NOTIFYICON_VERSION_4: the event is in the low word of lparam.
            match (lparam.0 & 0xFFFF) as u32 {
                // One click sends both WM_LBUTTONUP and NIN_SELECT; answering both
                // opened the search window and closed it again. Only NIN_SELECT
                // (click) and NIN_KEYSELECT (keyboard) are handled.
                0x400 | 0x401 => ui::toggle(false),
                WM_CONTEXTMENU => show_menu(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_SHOW_SEARCH => {
            ui::toggle(true);
            LRESULT(0)
        }
        WM_HOTKEY => {
            if wparam.0 as i32 == HOTKEY_SEARCH {
                ui::toggle(false);
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            let area = if lparam.0 != 0 { super::util::from_wide(unsafe { std::slice::from_raw_parts(lparam.0 as *const u16, 64) }) } else { String::new() };
            if area.starts_with("ImmersiveColorSet") {
                rebuild_icons();
                let theme = settings().theme;
                apply_menu_theme(theme);
                ui::settings_changed();
                super::game::settings_changed();
            }
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            rebuild_icons();
            LRESULT(0)
        }
        WM_INDEX_CHANGED => {
            ui::index_changed();
            LRESULT(0)
        }
        WM_UPDATE => {
            on_update(hwnd, wparam.0);
            LRESULT(0)
        }
        WM_ENDSESSION if wparam.0 != 0 => {
            shared().index.shutdown();
            LRESULT(0)
        }
        _ => {
            let created = APP.with(|app| app.try_borrow().ok().and_then(|a| a.as_ref().map(|a| a.taskbar_created)));
            if created == Some(message) && message != 0 {
                APP.with(|app| {
                    if let Ok(mut a) = app.try_borrow_mut() {
                        if let Some(a) = a.as_mut() {
                            a.added = false;
                        }
                    }
                });
                add_tray_icon();
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
    }
}
