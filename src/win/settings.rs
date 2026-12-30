//! Preferences, stored in HKCU\Software\YoRHa Software\CatPod.

use super::util::{pcwstr, wide};
use windows::Win32::System::Registry::*;

const KEY: &str = "Software\\YoRHa Software\\CatPod";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SpeedSource {
    Cpu,
    Gpu,
    Memory,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LanguageChoice {
    System,
    English,
    Persian,
}

/// What the tray icon's tooltip shows, as bits of `Settings::tooltip`.
pub mod tip {
    pub const CPU: u32 = 1;
    pub const GPU: u32 = 2;
    pub const MEMORY: u32 = 4;
    pub const DISK: u32 = 8;
    pub const NETWORK: u32 = 16;
    pub const TEMPERATURE: u32 = 32;
    pub const BATTERY: u32 = 64;
    pub const ALL: [u32; 7] = [CPU, GPU, MEMORY, DISK, NETWORK, TEMPERATURE, BATTERY];
    pub const DEFAULT: u32 = CPU | TEMPERATURE;
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub runner: String,
    pub theme: Theme,
    pub speed_source: SpeedSource,
    pub max_fps: u32,
    pub fahrenheit: bool,
    pub language: LanguageChoice,
    pub open_at_login: bool,
    pub first_run: bool,
    pub high_score: u32,
    /// Check GitHub once a day for a new version.
    pub check_updates: bool,
    /// Record usage for the History page of the Tasks window.
    pub keep_history: bool,
    /// The Tasks window's last page.
    pub tasks_tab: u32,
    /// Readings in the tray tooltip (`tip` bits).
    pub tooltip: u32,
    /// The newest version the user was already told about.
    pub update_notified: String,
    pub match_case: bool,
    pub whole_word: bool,
    pub match_path: bool,
    pub regex: bool,
    pub filter: u32,
    pub sort_column: u32,
    pub sort_ascending: bool,
    pub window: [i32; 4],
    pub columns: [i32; 4],
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            runner: "cat".into(),
            theme: Theme::System,
            speed_source: SpeedSource::Cpu,
            max_fps: 40,
            fahrenheit: false,
            language: LanguageChoice::System,
            open_at_login: true,
            first_run: true,
            high_score: 0,
            check_updates: true,
            keep_history: true,
            tasks_tab: 0,
            tooltip: tip::DEFAULT,
            update_notified: String::new(),
            match_case: false,
            whole_word: false,
            match_path: false,
            regex: false,
            filter: 0,
            sort_column: 0,
            sort_ascending: true,
            window: [0, 0, 0, 0],
            columns: [280, 360, 96, 152],
        }
    }
}

struct Key(HKEY);

impl Key {
    fn open(write: bool) -> Option<Key> {
        let mut key = HKEY::default();
        let name = wide(KEY);
        let status = unsafe {
            if write {
                RegCreateKeyExW(HKEY_CURRENT_USER, pcwstr(&name), 0, None, REG_OPTION_NON_VOLATILE, KEY_READ | KEY_WRITE, None, &mut key, None)
            } else {
                RegOpenKeyExW(HKEY_CURRENT_USER, pcwstr(&name), 0, KEY_READ, &mut key)
            }
        };
        status.is_ok().then_some(Key(key))
    }

    fn dword(&self, name: &str) -> Option<u32> {
        let name = wide(name);
        let mut value = 0u32;
        let mut size = 4u32;
        let mut kind = REG_VALUE_TYPE::default();
        let status = unsafe { RegQueryValueExW(self.0, pcwstr(&name), None, Some(&mut kind), Some(&mut value as *mut u32 as *mut u8), Some(&mut size)) };
        (status.is_ok() && kind == REG_DWORD).then_some(value)
    }

    fn string(&self, name: &str) -> Option<String> {
        let name = wide(name);
        let mut buffer = [0u16; 260];
        let mut size = (buffer.len() * 2) as u32;
        let mut kind = REG_VALUE_TYPE::default();
        let status = unsafe { RegQueryValueExW(self.0, pcwstr(&name), None, Some(&mut kind), Some(buffer.as_mut_ptr() as *mut u8), Some(&mut size)) };
        (status.is_ok() && kind == REG_SZ).then(|| super::util::from_wide(&buffer))
    }

    fn set_dword(&self, name: &str, value: u32) {
        let name = wide(name);
        unsafe {
            let _ = RegSetValueExW(self.0, pcwstr(&name), 0, REG_DWORD, Some(&value.to_le_bytes()));
        }
    }

    fn set_string(&self, name: &str, value: &str) {
        let name = wide(name);
        let data = wide(value);
        let bytes = unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2) };
        unsafe {
            let _ = RegSetValueExW(self.0, pcwstr(&name), 0, REG_SZ, Some(bytes));
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings::default();
        let Some(key) = Key::open(false) else { return s };
        if let Some(runner) = key.string("Runner") {
            s.runner = runner;
        }
        let flag = |name: &str, default: bool| key.dword(name).map_or(default, |v| v != 0);
        s.theme = match key.dword("Theme") {
            Some(1) => Theme::Light,
            Some(2) => Theme::Dark,
            _ => Theme::System,
        };
        s.speed_source = match key.dword("SpeedSource") {
            Some(1) => SpeedSource::Gpu,
            Some(2) => SpeedSource::Memory,
            _ => SpeedSource::Cpu,
        };
        s.language = match key.dword("Language") {
            Some(1) => LanguageChoice::English,
            Some(2) => LanguageChoice::Persian,
            _ => LanguageChoice::System,
        };
        s.max_fps = key.dword("MaxFps").filter(|f| [10, 20, 30, 40].contains(f)).unwrap_or(40);
        s.fahrenheit = flag("Fahrenheit", false);
        s.open_at_login = flag("OpenAtLogin", true);
        s.first_run = flag("FirstRun", true);
        s.high_score = key.dword("HighScore").unwrap_or(0).min(999);
        s.check_updates = flag("CheckUpdates", true);
        s.keep_history = flag("KeepHistory", true);
        s.tasks_tab = key.dword("TasksTab").unwrap_or(0).min(5);
        s.tooltip = key.dword("Tooltip").map_or(tip::DEFAULT, |v| v & 127);
        s.update_notified = key.string("UpdateNotified").unwrap_or_default();
        s.match_case = flag("MatchCase", false);
        s.whole_word = flag("WholeWord", false);
        s.match_path = flag("MatchPath", false);
        s.regex = flag("Regex", false);
        s.filter = key.dword("Filter").unwrap_or(0).min(7);
        s.sort_column = key.dword("SortColumn").unwrap_or(0).min(3);
        s.sort_ascending = flag("SortAscending", true);
        for (i, name) in ["WindowX", "WindowY", "WindowWidth", "WindowHeight"].iter().enumerate() {
            if let Some(v) = key.dword(name) {
                s.window[i] = v as i32;
            }
        }
        for (i, name) in ["ColumnName", "ColumnFolder", "ColumnSize", "ColumnModified"].iter().enumerate() {
            if let Some(v) = key.dword(name).filter(|&v| (40..2000).contains(&v)) {
                s.columns[i] = v as i32;
            }
        }
        s
    }

    pub fn save(&self) {
        let Some(key) = Key::open(true) else { return };
        key.set_string("Runner", &self.runner);
        key.set_dword("Theme", self.theme as u32);
        key.set_dword("SpeedSource", self.speed_source as u32);
        key.set_dword("Language", self.language as u32);
        key.set_dword("MaxFps", self.max_fps);
        key.set_dword("Fahrenheit", self.fahrenheit as u32);
        key.set_dword("OpenAtLogin", self.open_at_login as u32);
        key.set_dword("FirstRun", self.first_run as u32);
        key.set_dword("HighScore", self.high_score);
        key.set_dword("CheckUpdates", self.check_updates as u32);
        key.set_dword("KeepHistory", self.keep_history as u32);
        key.set_dword("TasksTab", self.tasks_tab);
        key.set_dword("Tooltip", self.tooltip);
        key.set_string("UpdateNotified", &self.update_notified);
        key.set_dword("MatchCase", self.match_case as u32);
        key.set_dword("WholeWord", self.whole_word as u32);
        key.set_dword("MatchPath", self.match_path as u32);
        key.set_dword("Regex", self.regex as u32);
        key.set_dword("Filter", self.filter);
        key.set_dword("SortColumn", self.sort_column);
        key.set_dword("SortAscending", self.sort_ascending as u32);
        for (i, name) in ["WindowX", "WindowY", "WindowWidth", "WindowHeight"].iter().enumerate() {
            key.set_dword(name, self.window[i] as u32);
        }
        for (i, name) in ["ColumnName", "ColumnFolder", "ColumnSize", "ColumnModified"].iter().enumerate() {
            key.set_dword(name, self.columns[i] as u32);
        }
    }
}

/// True when Windows apps use the dark theme (or the taskbar does, for the tray icon).
pub fn system_dark(taskbar: bool) -> bool {
    let Some(key) = open_personalize() else { return false };
    let name = wide(if taskbar { "SystemUsesLightTheme" } else { "AppsUseLightTheme" });
    let mut value = 1u32;
    let mut size = 4u32;
    let status = unsafe { RegQueryValueExW(key.0, pcwstr(&name), None, None, Some(&mut value as *mut u32 as *mut u8), Some(&mut size)) };
    status.is_ok() && value == 0
}

fn open_personalize() -> Option<Key> {
    let mut key = HKEY::default();
    let name = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, pcwstr(&name), 0, KEY_READ, &mut key) };
    status.is_ok().then_some(Key(key))
}

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

/// For copies that were not installed (no logon task), "Open at login" uses the Run key.
pub fn set_run_key(enabled: bool) {
    let mut key = HKEY::default();
    let name = wide(RUN_KEY);
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, pcwstr(&name), 0, KEY_WRITE, &mut key) }.is_err() {
        return;
    }
    let key = Key(key);
    if enabled {
        if let Ok(exe) = std::env::current_exe() {
            key.set_string("CatPod", &format!("\"{}\" --login", exe.display()));
        }
    } else {
        let value = wide("CatPod");
        unsafe {
            let _ = RegDeleteValueW(key.0, pcwstr(&value));
        }
    }
}

/// Explorer's "What's Using This" item is written by the installer in English;
/// for a Persian interface this user gets a Persian label over it.
pub fn set_explorer_label(persian: bool) {
    const VERBS: [&str; 2] = ["Software\\Classes\\*\\shell\\CatPod.Locks", "Software\\Classes\\Directory\\shell\\CatPod.Locks"];
    for path in VERBS {
        let name = wide(path);
        unsafe {
            if persian {
                // Only over an installed item, never on its own.
                let mut installed = HKEY::default();
                if RegOpenKeyExW(HKEY_LOCAL_MACHINE, pcwstr(&name), 0, KEY_READ, &mut installed).is_err() {
                    continue;
                }
                let _ = RegCloseKey(installed);
                let mut key = HKEY::default();
                if RegCreateKeyExW(HKEY_CURRENT_USER, pcwstr(&name), 0, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut key, None).is_ok() {
                    Key(key).set_string("MUIVerb", super::i18n::t(super::i18n::S::WhatsUsing));
                }
            } else {
                let _ = RegDeleteKeyW(HKEY_CURRENT_USER, pcwstr(&name));
            }
        }
    }
}
