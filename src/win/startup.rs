//! Apps that start when you sign in: the Run keys and the Startup folders,
//! turned on and off the way Windows' own Task Manager does it, through the
//! StartupApproved keys. Nothing is deleted, so every change can be undone.

use super::util::{pcwstr, wide};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APPROVED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Location {
    /// HKCU Run: this user only.
    UserRegistry,
    /// HKLM Run: everyone.
    MachineRegistry,
    /// HKLM Run for 32-bit apps.
    MachineRegistry32,
    UserFolder,
    CommonFolder,
}

impl Location {
    pub const ALL: [Location; 5] = [Location::UserRegistry, Location::MachineRegistry, Location::MachineRegistry32, Location::UserFolder, Location::CommonFolder];

    pub fn code(self) -> &'static str {
        match self {
            Location::UserRegistry => "user-run",
            Location::MachineRegistry => "machine-run",
            Location::MachineRegistry32 => "machine-run32",
            Location::UserFolder => "user-folder",
            Location::CommonFolder => "common-folder",
        }
    }

    pub fn from_code(code: &str) -> Option<Location> {
        Location::ALL.into_iter().find(|l| l.code() == code)
    }

    /// Changing it needs administrator rights.
    pub fn for_everyone(self) -> bool {
        matches!(self, Location::MachineRegistry | Location::MachineRegistry32 | Location::CommonFolder)
    }

    fn approved(self) -> (HKEY, String) {
        let (root, sub) = match self {
            Location::UserRegistry => (HKEY_CURRENT_USER, "Run"),
            Location::MachineRegistry => (HKEY_LOCAL_MACHINE, "Run"),
            Location::MachineRegistry32 => (HKEY_LOCAL_MACHINE, "Run32"),
            Location::UserFolder => (HKEY_CURRENT_USER, "StartupFolder"),
            Location::CommonFolder => (HKEY_LOCAL_MACHINE, "StartupFolder"),
        };
        (root, format!("{APPROVED}\\{sub}"))
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    /// The value name, or the file name in a Startup folder.
    pub name: String,
    pub command: String,
    /// The program it runs, when it can be told from the command.
    pub program: Option<String>,
    pub location: Location,
    pub enabled: bool,
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open(root: HKEY, path: &str, access: REG_SAM_FLAGS) -> Option<Key> {
    let path = wide(path);
    let mut key = HKEY::default();
    unsafe { RegOpenKeyExW(root, pcwstr(&path), 0, access, &mut key).is_ok().then_some(Key(key)) }
}

/// (name, data) for every string value of a key.
fn values(key: &Key) -> Vec<(String, Vec<u8>, REG_VALUE_TYPE)> {
    let mut out = Vec::new();
    for index in 0.. {
        let mut name = [0u16; 512];
        let mut name_len = name.len() as u32;
        let mut kind = REG_VALUE_TYPE::default();
        let mut data = vec![0u8; 4096];
        let mut data_len = data.len() as u32;
        let status = unsafe {
            RegEnumValueW(key.0, index, windows::core::PWSTR(name.as_mut_ptr()), &mut name_len, None, Some(&mut kind.0), Some(data.as_mut_ptr()), Some(&mut data_len))
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        if status.is_err() {
            continue;
        }
        data.truncate(data_len as usize);
        out.push((String::from_utf16_lossy(&name[..name_len as usize]), data, kind));
    }
    out
}

fn text(data: &[u8]) -> String {
    let units: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    super::util::from_wide(&units)
}

fn expand(text: &str) -> String {
    let source = wide(text);
    let mut buffer = vec![0u16; 2048];
    let n = unsafe { windows::Win32::System::Environment::ExpandEnvironmentStringsW(pcwstr(&source), Some(&mut buffer)) };
    if n == 0 || n as usize > buffer.len() {
        return text.to_owned();
    }
    super::util::from_wide(&buffer)
}

/// The program a command line runs: the quoted part, or up to ".exe".
pub fn program_of(command: &str) -> Option<String> {
    let command = command.trim();
    let path = if let Some(rest) = command.strip_prefix('"') {
        rest.split('"').next()?.to_owned()
    } else {
        let lower = command.to_ascii_lowercase();
        match lower.find(".exe") {
            Some(i) => command[..i + 4].to_owned(),
            None => command.split_whitespace().next()?.to_owned(),
        }
    };
    let path = expand(&path);
    (!path.is_empty()).then_some(path)
}

fn folder(location: Location) -> Option<String> {
    let id = if location == Location::UserFolder { &FOLDERID_Startup } else { &FOLDERID_CommonStartup };
    unsafe {
        let path = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let text = path.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(path.0 as *const _));
        text
    }
}

/// What StartupApproved says, by value name: on unless marked off.
fn approved(location: Location) -> Vec<(String, bool)> {
    let (root, path) = location.approved();
    let Some(key) = open(root, &path, KEY_READ | KEY_WOW64_64KEY) else { return Vec::new() };
    values(&key)
        .into_iter()
        .filter(|(_, data, kind)| *kind == REG_BINARY && !data.is_empty())
        // Windows writes 02 or 06 for on and 03 for off: the low bit means "off".
        .map(|(name, data, _)| (name, data[0] & 1 == 0))
        .collect()
}

/// Every startup item. Fast enough for the UI thread, but `list` is cheap to call off it too.
pub fn list() -> Vec<Item> {
    let mut items = Vec::new();
    for location in Location::ALL {
        let states = approved(location);
        let state = |name: &str| states.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).is_none_or(|(_, on)| *on);
        match location {
            Location::UserFolder | Location::CommonFolder => {
                let Some(dir) = folder(location) else { continue };
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.eq_ignore_ascii_case("desktop.ini") || !entry.file_type().is_ok_and(|t| t.is_file()) {
                        continue;
                    }
                    let path = entry.path().to_string_lossy().into_owned();
                    items.push(Item { enabled: state(&name), name, program: Some(path.clone()), command: path, location });
                }
            }
            _ => {
                let (root, view) = match location {
                    Location::UserRegistry => (HKEY_CURRENT_USER, KEY_WOW64_64KEY),
                    Location::MachineRegistry => (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
                    _ => (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
                };
                let Some(key) = open(root, RUN, KEY_READ | view) else { continue };
                for (name, data, kind) in values(&key) {
                    if kind != REG_SZ && kind != REG_EXPAND_SZ {
                        continue;
                    }
                    let command = text(&data);
                    if command.trim().is_empty() {
                        continue;
                    }
                    items.push(Item { enabled: state(&name), program: program_of(&command), name, command, location });
                }
            }
        }
    }
    items
}

/// Turns an item on or off here. `Err(true)` means it needs administrator rights.
pub fn set(location: Location, name: &str, enabled: bool) -> Result<(), bool> {
    let (root, path) = location.approved();
    let path_w = wide(&path);
    let mut key = HKEY::default();
    let status = unsafe { RegCreateKeyExW(root, pcwstr(&path_w), 0, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE | KEY_WOW64_64KEY, None, &mut key, None) };
    if status == ERROR_ACCESS_DENIED {
        return Err(true);
    }
    if status.is_err() {
        return Err(false);
    }
    let key = Key(key);
    // 12 bytes: the state, three zero bytes, then when it was turned off.
    let mut data = [0u8; 12];
    if enabled {
        data[0] = 2;
    } else {
        data[0] = 3;
        data[4..].copy_from_slice(&super::util::now_filetime().to_le_bytes());
    }
    let name_w = wide(name);
    let status = unsafe { RegSetValueExW(key.0, pcwstr(&name_w), 0, REG_BINARY, Some(&data)) };
    match status {
        s if s.is_ok() => Ok(()),
        s if s == ERROR_ACCESS_DENIED => Err(true),
        _ => Err(false),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn program_from_command() {
        use super::program_of;
        assert_eq!(program_of("\"C:\\Program Files\\App\\app.exe\" --tray").as_deref(), Some("C:\\Program Files\\App\\app.exe"));
        assert_eq!(program_of("C:\\Tools\\tool.exe /min").as_deref(), Some("C:\\Tools\\tool.exe"));
        assert_eq!(program_of("C:\\Program Files\\Odd\\odd.EXE -x").as_deref(), Some("C:\\Program Files\\Odd\\odd.EXE"));
        assert_eq!(program_of("   ").as_deref(), None);
    }
}
