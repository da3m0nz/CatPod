//! Reads NTFS volumes through the change journal, either directly (when the
//! process is elevated) or through the CatPod index service over a named pipe.

use super::util::{pcwstr, wide};
use std::io::{self, Read, Write};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_HANDLE_EOF, ERROR_JOURNAL_NOT_ACTIVE, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::IO::DeviceIoControl;

pub const PIPE_NAME: &str = r"\\.\pipe\CatPod.Volumes";
const BUFFER: usize = 1 << 20;

#[derive(Clone, Copy, Debug, Default)]
pub struct JournalInfo {
    pub root: u64,
    pub journal_id: u64,
    pub first_usn: i64,
    pub next_usn: i64,
}

pub enum ReadError {
    /// The journal was reset or wrapped: the volume must be read again.
    Reset,
    Other(io::Error),
}

pub trait Volume: Send {
    fn info(&mut self) -> io::Result<JournalInfo>;
    fn enumerate(&mut self, high_usn: i64, on_chunk: &mut dyn FnMut(&[u8])) -> io::Result<()>;
    /// Returns the next USN to read from.
    fn read_changes(&mut self, journal_id: u64, start_usn: i64, on_chunk: &mut dyn FnMut(&[u8])) -> Result<i64, ReadError>;
}

pub struct Handle(pub HANDLE);

unsafe impl Send for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub fn is_ntfs(drive: &str) -> bool {
    let root = wide(&format!("{}\\", drive.trim_end_matches('\\')));
    let mut name = [0u16; 32];
    let ok = unsafe { GetVolumeInformationW(pcwstr(&root), None, None, None, None, Some(&mut name)) }.is_ok();
    ok && super::util::from_wide(&name).eq_ignore_ascii_case("NTFS")
}

pub struct DirectVolume {
    volume: Handle,
    root: u64,
    buffer: Vec<u8>,
}

impl DirectVolume {
    /// Opens `C:` (any drive letter). Needs administrator rights.
    pub fn open(drive: &str) -> io::Result<DirectVolume> {
        let letter = drive.trim_end_matches(['\\', ':']);
        let path = wide(&format!("\\\\.\\{letter}:"));
        let volume = unsafe {
            CreateFileW(pcwstr(&path), GENERIC_READ.0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None)
        }
        .map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xFFFF))?;
        let volume = Handle(volume);
        let root_path = wide(&format!("{letter}:\\"));
        let root = unsafe {
            CreateFileW(
                pcwstr(&root_path),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        }
        .map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xFFFF))?;
        let root = Handle(root);
        let mut information = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(root.0, &mut information) }.map_err(|_| io::Error::last_os_error())?;
        let root = ((information.nFileIndexHigh as u64) << 32) | information.nFileIndexLow as u64;
        Ok(DirectVolume { volume, root, buffer: vec![0; BUFFER] })
    }

    fn query(&self) -> windows::core::Result<USN_JOURNAL_DATA_V0> {
        let mut data = USN_JOURNAL_DATA_V0::default();
        let mut returned = 0u32;
        unsafe {
            DeviceIoControl(
                self.volume.0,
                FSCTL_QUERY_USN_JOURNAL,
                None,
                0,
                Some(&mut data as *mut _ as *mut _),
                std::mem::size_of_val(&data) as u32,
                Some(&mut returned),
                None,
            )
        }?;
        Ok(data)
    }
}

impl Volume for DirectVolume {
    fn info(&mut self) -> io::Result<JournalInfo> {
        let data = match self.query() {
            Ok(data) => data,
            Err(_) if unsafe { GetLastError() } == ERROR_JOURNAL_NOT_ACTIVE => {
                let create = CREATE_USN_JOURNAL_DATA { MaximumSize: 32 << 20, AllocationDelta: 8 << 20 };
                let mut returned = 0u32;
                unsafe {
                    DeviceIoControl(
                        self.volume.0,
                        FSCTL_CREATE_USN_JOURNAL,
                        Some(&create as *const _ as *const _),
                        std::mem::size_of_val(&create) as u32,
                        None,
                        0,
                        Some(&mut returned),
                        None,
                    )
                }
                .map_err(|_| io::Error::last_os_error())?;
                self.query().map_err(|_| io::Error::last_os_error())?
            }
            Err(_) => return Err(io::Error::last_os_error()),
        };
        Ok(JournalInfo { root: self.root, journal_id: data.UsnJournalID, first_usn: data.FirstUsn, next_usn: data.NextUsn })
    }

    fn enumerate(&mut self, high_usn: i64, on_chunk: &mut dyn FnMut(&[u8])) -> io::Result<()> {
        let mut input = MFT_ENUM_DATA_V0 { StartFileReferenceNumber: 0, LowUsn: 0, HighUsn: high_usn };
        loop {
            let mut returned = 0u32;
            let result = unsafe {
                DeviceIoControl(
                    self.volume.0,
                    FSCTL_ENUM_USN_DATA,
                    Some(&input as *const _ as *const _),
                    std::mem::size_of_val(&input) as u32,
                    Some(self.buffer.as_mut_ptr() as *mut _),
                    self.buffer.len() as u32,
                    Some(&mut returned),
                    None,
                )
            };
            if result.is_err() {
                return if unsafe { GetLastError() } == ERROR_HANDLE_EOF { Ok(()) } else { Err(io::Error::last_os_error()) };
            }
            if returned <= 8 {
                return Ok(());
            }
            input.StartFileReferenceNumber = u64::from_le_bytes(self.buffer[..8].try_into().unwrap());
            on_chunk(&self.buffer[8..returned as usize]);
        }
    }

    fn read_changes(&mut self, journal_id: u64, start_usn: i64, on_chunk: &mut dyn FnMut(&[u8])) -> Result<i64, ReadError> {
        let mut next = start_usn;
        loop {
            let input = READ_USN_JOURNAL_DATA_V0 {
                StartUsn: next,
                ReasonMask: 0xFFFF_FFFF,
                ReturnOnlyOnClose: 0,
                Timeout: 0,
                BytesToWaitFor: 0,
                UsnJournalID: journal_id,
            };
            let mut returned = 0u32;
            let result = unsafe {
                DeviceIoControl(
                    self.volume.0,
                    FSCTL_READ_USN_JOURNAL,
                    Some(&input as *const _ as *const _),
                    std::mem::size_of_val(&input) as u32,
                    Some(self.buffer.as_mut_ptr() as *mut _),
                    self.buffer.len() as u32,
                    Some(&mut returned),
                    None,
                )
            };
            if result.is_err() {
                let error = unsafe { GetLastError() };
                // ERROR_JOURNAL_DELETE_IN_PROGRESS, ERROR_JOURNAL_ENTRY_DELETED, ERROR_INVALID_PARAMETER (wrong ID)
                return Err(if [1178, 1181, 87].contains(&error.0) { ReadError::Reset } else { ReadError::Other(io::Error::from_raw_os_error(error.0 as i32)) });
            }
            if returned < 8 {
                return Ok(next);
            }
            let following = i64::from_le_bytes(self.buffer[..8].try_into().unwrap());
            if returned > 8 {
                on_chunk(&self.buffer[8..returned as usize]);
            }
            if returned == 8 || following == next {
                return Ok(following);
            }
            next = following;
        }
    }
}

/// Talks to the index service: one pipe connection per volume.
pub struct PipeVolume {
    pipe: std::fs::File,
    letter: u8,
}

impl PipeVolume {
    pub fn connect(drive: &str) -> io::Result<PipeVolume> {
        let letter = drive.as_bytes().first().copied().unwrap_or(b'C').to_ascii_uppercase();
        let path = wide(PIPE_NAME);
        let handle = unsafe {
            CreateFileW(pcwstr(&path), (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None)
        }
        .map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xFFFF))?;
        use std::os::windows::io::FromRawHandle;
        let pipe = unsafe { std::fs::File::from_raw_handle(handle.0 as _) };
        let mut volume = PipeVolume { pipe, letter };
        volume.info()?;
        Ok(volume)
    }

    fn read_exact<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut buffer = [0u8; N];
        self.pipe.read_exact(&mut buffer)?;
        Ok(buffer)
    }

    fn status(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.read_exact::<4>()?))
    }

    fn chunks(&mut self, on_chunk: &mut dyn FnMut(&[u8])) -> io::Result<()> {
        let mut buffer = Vec::new();
        loop {
            let length = u32::from_le_bytes(self.read_exact::<4>()?) as usize;
            if length == 0 {
                return Ok(());
            }
            if length > BUFFER {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "chunk too large"));
            }
            buffer.resize(length, 0);
            self.pipe.read_exact(&mut buffer)?;
            on_chunk(&buffer);
        }
    }
}

impl Volume for PipeVolume {
    fn info(&mut self) -> io::Result<JournalInfo> {
        self.pipe.write_all(&[b'Q', self.letter])?;
        let status = self.status()?;
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let data = self.read_exact::<32>()?;
        let at = |i: usize| u64::from_le_bytes(data[i..i + 8].try_into().unwrap());
        Ok(JournalInfo { root: at(0), journal_id: at(8), first_usn: at(16) as i64, next_usn: at(24) as i64 })
    }

    fn enumerate(&mut self, high_usn: i64, on_chunk: &mut dyn FnMut(&[u8])) -> io::Result<()> {
        let mut request = vec![b'E', self.letter];
        request.extend_from_slice(&high_usn.to_le_bytes());
        self.pipe.write_all(&request)?;
        self.chunks(on_chunk)?;
        let status = self.status()?;
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        Ok(())
    }

    fn read_changes(&mut self, journal_id: u64, start_usn: i64, on_chunk: &mut dyn FnMut(&[u8])) -> Result<i64, ReadError> {
        let mut request = vec![b'R', self.letter];
        request.extend_from_slice(&journal_id.to_le_bytes());
        request.extend_from_slice(&start_usn.to_le_bytes());
        self.pipe.write_all(&request).map_err(ReadError::Other)?;
        self.chunks(on_chunk).map_err(ReadError::Other)?;
        let status = self.status().map_err(ReadError::Other)?;
        let next = i64::from_le_bytes(self.read_exact::<8>().map_err(ReadError::Other)?);
        match status {
            0 => Ok(next),
            1 => Err(ReadError::Reset),
            code => Err(ReadError::Other(io::Error::from_raw_os_error(code as i32))),
        }
    }
}

pub fn is_elevated() -> bool {
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let token = Handle(token);
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0u32;
        GetTokenInformation(token.0, TokenElevation, Some(&mut elevation as *mut _ as *mut _), std::mem::size_of_val(&elevation) as u32, &mut size).is_ok()
            && elevation.TokenIsElevated != 0
    }
}

/// Opens a volume the fastest way this process can.
pub fn open_volume(drive: &str) -> Option<Box<dyn Volume>> {
    if !is_ntfs(drive) {
        return None;
    }
    if let Ok(volume) = PipeVolume::connect(drive) {
        return Some(Box::new(volume));
    }
    if is_elevated() {
        if let Ok(mut volume) = DirectVolume::open(drive) {
            if volume.info().is_ok() {
                return Some(Box::new(volume));
            }
        }
    }
    None
}
