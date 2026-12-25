use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn pcwstr(buffer: &[u16]) -> PCWSTR {
    PCWSTR(buffer.as_ptr())
}

pub fn from_wide(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

pub fn hstring(text: &str) -> HSTRING {
    HSTRING::from(text)
}

pub fn filetime_to_i64(time: FILETIME) -> i64 {
    ((time.dwHighDateTime as i64) << 32) | time.dwLowDateTime as i64
}

pub fn now_filetime() -> i64 {
    unsafe { filetime_to_i64(GetSystemTimeAsFileTime()) }
}

/// Folder for the cache and runner files: %LOCALAPPDATA%\YoRHa Software\CatPod.
pub fn data_folder() -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let folder = base.join("YoRHa Software").join("CatPod");
    let _ = std::fs::create_dir_all(&folder);
    folder
}

pub fn log(message: &str) {
    use std::io::Write;
    let path = data_folder().join("catpod.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 512 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{} {message}", now_filetime() / 10_000_000);
    }
}
