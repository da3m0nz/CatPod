//! System readings for the tray: CPU, GPU, memory, storage, disk activity,
//! network, temperature, battery and uptime.

use super::util::{filetime_to_i64, pcwstr, wide};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDriveStringsW};
use windows::Win32::System::Performance::*;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

const DRIVE_FIXED: u32 = 3;
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;

#[derive(Clone, Copy, Default)]
pub struct Cpu {
    pub total: f32,
    pub user: f32,
    pub kernel: f32,
}

#[derive(Clone, Copy, Default)]
pub struct Memory {
    pub load: f32,
    pub total: u64,
    pub used: u64,
}

#[derive(Clone)]
pub struct Drive {
    pub name: String,
    pub total: u64,
    pub free: u64,
}

#[derive(Clone, Copy, Default)]
pub struct Network {
    pub sent_per_second: u64,
    pub received_per_second: u64,
}

#[derive(Clone, Copy, Default)]
pub struct Disk {
    pub read_per_second: u64,
    pub write_per_second: u64,
}

#[derive(Clone, Copy, Default)]
pub struct Battery {
    pub percent: f32,
    /// On mains power.
    pub plugged: bool,
    pub charging: bool,
    /// Time left on battery, when Windows knows it.
    pub seconds_left: Option<u32>,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub cpu: Cpu,
    pub gpu: Option<f32>,
    pub memory: Memory,
    pub drives: Vec<Drive>,
    pub network: Option<Network>,
    pub temperature: Option<f32>,
    pub disk: Option<Disk>,
    pub battery: Option<Battery>,
    pub uptime_seconds: u64,
}

struct Counter {
    query: isize,
    counter: isize,
}

impl Counter {
    fn open(path: &str) -> Option<Counter> {
        unsafe {
            let mut query = 0isize;
            if PdhOpenQueryW(None, 0, &mut query) != 0 {
                return None;
            }
            let mut counter = 0isize;
            let path = wide(path);
            if PdhAddEnglishCounterW(query, pcwstr(&path), 0, &mut counter) != 0 || PdhCollectQueryData(query) != 0 {
                PdhCloseQuery(query);
                return None;
            }
            Some(Counter { query, counter })
        }
    }

    /// Collects all instances of a wildcard counter as (instance name, value).
    fn instances(&self) -> Option<Vec<(String, f64)>> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let mut size = 0u32;
            let mut count = 0u32;
            let status = PdhGetFormattedCounterArrayW(self.counter, PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000), &mut size, &mut count, None);
            if status != PDH_MORE_DATA || size == 0 {
                return Some(Vec::new());
            }
            let mut buffer = vec![0u8; size as usize];
            let items = buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000), &mut size, &mut count, Some(items)) != 0 {
                return None;
            }
            let slice = std::slice::from_raw_parts(items, count as usize);
            Some(
                slice
                    .iter()
                    .filter(|item| item.FmtValue.CStatus == 0)
                    .map(|item| (item.szName.to_string().unwrap_or_default(), item.FmtValue.Anonymous.doubleValue))
                    .collect(),
            )
        }
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

pub struct Metrics {
    last_cpu: Option<(i64, i64, i64)>,
    last_network: Option<(u64, u64, std::time::Instant)>,
    gpu: Option<Counter>,
    thermal: Option<Counter>,
    disk_read: Option<Counter>,
    disk_write: Option<Counter>,
    gpu_checked: bool,
    disk_checked: bool,
    thermal_checked: bool,
    pub snapshot: Snapshot,
}

impl Metrics {
    pub fn new() -> Metrics {
        Metrics {
            last_cpu: None,
            last_network: None,
            gpu: None,
            thermal: None,
            disk_read: None,
            disk_write: None,
            gpu_checked: false,
            disk_checked: false,
            thermal_checked: false,
            snapshot: Snapshot::default(),
        }
    }

    /// Cheap readings, every second: CPU and GPU (they drive the animation).
    pub fn update_fast(&mut self, want_gpu: bool) {
        self.snapshot.cpu = self.read_cpu();
        if want_gpu || self.gpu.is_some() {
            if !self.gpu_checked {
                self.gpu_checked = true;
                self.gpu = Counter::open("\\GPU Engine(*)\\Utilization Percentage");
            }
            self.snapshot.gpu = self.read_gpu();
        }
        self.snapshot.memory = read_memory();
        self.snapshot.battery = read_battery();
        self.snapshot.uptime_seconds = unsafe { GetTickCount64() } / 1000;
    }

    /// Slower readings, every few seconds and only while someone can see them.
    pub fn update_slow(&mut self) {
        if !self.gpu_checked {
            self.gpu_checked = true;
            self.gpu = Counter::open("\\GPU Engine(*)\\Utilization Percentage");
            self.snapshot.gpu = self.read_gpu();
        }
        if !self.thermal_checked {
            self.thermal_checked = true;
            self.thermal = Counter::open("\\Thermal Zone Information(*)\\Temperature");
        }
        self.snapshot.temperature = self.read_temperature();
        self.snapshot.drives = read_drives();
        self.snapshot.network = self.read_network();
        if !self.disk_checked {
            self.disk_checked = true;
            self.disk_read = Counter::open("\\PhysicalDisk(*)\\Disk Read Bytes/sec");
            self.disk_write = Counter::open("\\PhysicalDisk(*)\\Disk Write Bytes/sec");
        }
        self.snapshot.disk = self.read_disk();
    }

    fn read_disk(&self) -> Option<Disk> {
        let total = |counter: &Option<Counter>| -> Option<u64> {
            let values = counter.as_ref()?.instances()?;
            values.iter().find(|(name, _)| name == "_Total").map(|(_, v)| v.max(0.0) as u64)
        };
        Some(Disk { read_per_second: total(&self.disk_read)?, write_per_second: total(&self.disk_write)? })
    }

    fn read_cpu(&mut self) -> Cpu {
        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
            return Cpu::default();
        }
        let now = (filetime_to_i64(idle), filetime_to_i64(kernel), filetime_to_i64(user));
        let Some(last) = self.last_cpu.replace(now) else { return Cpu::default() };
        let idle = (now.0 - last.0) as f64;
        let kernel = (now.1 - last.1) as f64;
        let user = (now.2 - last.2) as f64;
        let total = kernel + user;
        if total <= 0.0 {
            return Cpu::default();
        }
        let busy_kernel = (kernel - idle).max(0.0);
        Cpu {
            total: ((total - idle) / total * 100.0).clamp(0.0, 100.0) as f32,
            user: (user / total * 100.0).clamp(0.0, 100.0) as f32,
            kernel: (busy_kernel / total * 100.0).clamp(0.0, 100.0) as f32,
        }
    }

    fn read_gpu(&self) -> Option<f32> {
        let values = self.gpu.as_ref()?.instances()?;
        let mut per_engine: std::collections::HashMap<String, f64> = Default::default();
        for (name, value) in values {
            let adapter = name.split("_phys").next().unwrap_or("").split("luid_").nth(1).unwrap_or("").to_owned();
            let engine = name.split("engtype_").nth(1).unwrap_or("").to_owned();
            *per_engine.entry(format!("{adapter}|{engine}")).or_default() += value;
        }
        Some(per_engine.values().cloned().fold(0.0, f64::max).clamp(0.0, 100.0) as f32)
    }

    fn read_temperature(&self) -> Option<f32> {
        let values = self.thermal.as_ref()?.instances()?;
        values
            .into_iter()
            .map(|(_, kelvin)| (kelvin - 273.15) as f32)
            .filter(|c| *c > -50.0 && *c < 150.0)
            .reduce(f32::max)
    }

    fn read_network(&mut self) -> Option<Network> {
        let (mut sent, mut received) = (0u64, 0u64);
        unsafe {
            let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut table).is_err() || table.is_null() {
                return None;
            }
            let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
            for row in rows {
                let hardware = row.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
                if row.Type == IF_TYPE_SOFTWARE_LOOPBACK || row.OperStatus != IfOperStatusUp || !hardware {
                    continue;
                }
                sent += row.OutOctets;
                received += row.InOctets;
            }
            FreeMibTable(table as *const _);
        }
        let now = std::time::Instant::now();
        let last = self.last_network.replace((sent, received, now));
        let (last_sent, last_received, last_time) = last?;
        let seconds = now.duration_since(last_time).as_secs_f64().max(0.001);
        Some(Network {
            sent_per_second: (sent.saturating_sub(last_sent) as f64 / seconds) as u64,
            received_per_second: (received.saturating_sub(last_received) as f64 / seconds) as u64,
        })
    }
}

fn read_memory() -> Memory {
    let mut status = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() {
        return Memory::default();
    }
    Memory {
        load: status.dwMemoryLoad as f32,
        total: status.ullTotalPhys,
        used: status.ullTotalPhys - status.ullAvailPhys,
    }
}

fn read_battery() -> Option<Battery> {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    // 128: no system battery; 255: unknown; percent 255: unknown.
    if status.BatteryFlag & 128 != 0 || status.BatteryFlag == 255 || status.BatteryLifePercent > 100 {
        return None;
    }
    Some(Battery {
        percent: status.BatteryLifePercent as f32,
        plugged: status.ACLineStatus == 1,
        charging: status.BatteryFlag & 8 != 0,
        seconds_left: (status.BatteryLifeTime != u32::MAX && status.ACLineStatus != 1).then_some(status.BatteryLifeTime),
    })
}

fn read_drives() -> Vec<Drive> {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetLogicalDriveStringsW(Some(&mut buffer)) } as usize;
    buffer[..length.min(buffer.len())]
        .split(|&c| c == 0)
        .filter(|root| !root.is_empty())
        .filter_map(|root| {
            let mut root = root.to_vec();
            root.push(0);
            if unsafe { GetDriveTypeW(pcwstr(&root)) } != DRIVE_FIXED {
                return None;
            }
            let (mut free, mut total) = (0u64, 0u64);
            unsafe { GetDiskFreeSpaceExW(pcwstr(&root), None, Some(&mut total), Some(&mut free)) }.ok()?;
            let name = String::from_utf16_lossy(&root[..root.len() - 1]).trim_end_matches('\\').to_owned();
            Some(Drive { name, total, free })
        })
        .collect()
}
