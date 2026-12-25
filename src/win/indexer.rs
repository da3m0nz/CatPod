//! Keeps the file index current: loads the cache at start, replays each NTFS
//! journal from where the cache left off (or reads the volume again), scans
//! other drives, then follows changes until CatPod quits.

use super::ntfs::{open_volume, JournalInfo, ReadError, Volume};
use super::scan::{self, Change, Found};
use super::util::{data_folder, log};
use crate::core::cache::{self, VolumeState};
use crate::core::index::{drive_index, path_key, Index, UNKNOWN};
use crate::core::usn::{self, volume_key, Record};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDriveStringsW};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const WM_INDEX_CHANGED: u32 = 0x8000 + 41;
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const SAVE_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    #[default]
    Starting,
    Ntfs,
    Scan,
    Mixed,
}

pub struct Shared {
    pub index: RwLock<Index>,
    pub indexing: AtomicBool,
    pub progress: AtomicUsize,
    pub mode: Mutex<Mode>,
    pub hwnd: AtomicIsize,
    pub stop: AtomicBool,
    rebuild: AtomicBool,
    last_notify: AtomicU64,
    wake: Mutex<Option<Sender<Event>>>,
}

enum Event {
    Watch(String, Change),
    ScanDone,
    Wake,
}

impl Shared {
    pub fn new() -> Arc<Shared> {
        Arc::new(Shared {
            index: RwLock::new(Index::new()),
            indexing: AtomicBool::new(true),
            progress: AtomicUsize::new(0),
            mode: Mutex::new(Mode::Starting),
            hwnd: AtomicIsize::new(0),
            stop: AtomicBool::new(false),
            rebuild: AtomicBool::new(false),
            last_notify: AtomicU64::new(0),
            wake: Mutex::new(None),
        })
    }

    /// Tells the UI that results may have changed (at most ~6 times a second).
    pub fn notify(&self, force: bool) {
        let now = super::util::now_filetime() as u64 / 10_000;
        let last = self.last_notify.load(Relaxed);
        if !force && now.saturating_sub(last) < 150 {
            return;
        }
        self.last_notify.store(now, Relaxed);
        let hwnd = self.hwnd.load(Relaxed);
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(HWND(hwnd as _), WM_INDEX_CHANGED, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn request_rebuild(&self) {
        self.rebuild.store(true, SeqCst);
        if let Some(sender) = self.wake.lock().unwrap().as_ref() {
            let _ = sender.send(Event::Wake);
        }
    }

    pub fn save(&self, volumes: &[VolumeState]) {
        let path = data_folder().join("index.bin");
        let temporary = path.with_extension("tmp");
        let result = (|| -> std::io::Result<()> {
            let mut file = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&temporary)?);
            cache::save(&self.index.read().unwrap(), volumes, &mut file)?;
            std::io::Write::flush(&mut file)?;
            drop(file);
            std::fs::rename(&temporary, &path)
        })();
        if let Err(error) = result {
            log(&format!("saving the index failed: {error}"));
        }
    }

    pub fn shutdown(&self) {
        self.stop.store(true, SeqCst);
        if let Some(sender) = self.wake.lock().unwrap().as_ref() {
            let _ = sender.send(Event::Wake);
        }
    }
}

pub fn metadata(path: &str, _directory: bool) -> Option<(i64, i64)> {
    scan::stat(path).map(|(_, size, modified)| (size, modified))
}

fn drives() -> Vec<String> {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetLogicalDriveStringsW(Some(&mut buffer)) } as usize;
    buffer[..length.min(buffer.len())]
        .split(|&c| c == 0)
        .filter(|root| !root.is_empty())
        .filter_map(|root| {
            let mut z = root.to_vec();
            z.push(0);
            let kind = unsafe { GetDriveTypeW(super::util::pcwstr(&z)) };
            let name = String::from_utf16_lossy(root).trim_end_matches('\\').to_owned();
            let ready = std::fs::metadata(format!("{name}\\")).is_ok();
            ((kind == DRIVE_FIXED || kind == DRIVE_REMOVABLE) && ready).then_some(name)
        })
        .collect()
}

struct Following {
    ntfs: Vec<NtfsDrive>,
    watchers: Vec<std::thread::JoinHandle<()>>,
    generation: Arc<AtomicBool>,
}

struct NtfsDrive {
    letter: u8,
    name: String,
    volume: Box<dyn Volume>,
    root_key: u64,
    journal_id: u64,
    next_usn: i64,
}

fn apply_records(index: &mut Index, letter: u8, root_key: u64, records: &[Record], live: bool) {
    for record in records {
        let key = volume_key(record.file, letter);
        if key == root_key {
            continue;
        }
        if !live {
            index.upsert(key, volume_key(record.parent, letter), &record.name, record.directory, false, UNKNOWN, UNKNOWN);
        } else if record.reason & usn::REASON_FILE_DELETE != 0 {
            index.remove(key);
        } else if record.reason & (usn::REASON_FILE_CREATE | usn::REASON_RENAME_NEW_NAME) != 0 {
            index.upsert(key, volume_key(record.parent, letter), &record.name, record.directory, false, UNKNOWN, UNKNOWN);
        } else if record.reason & usn::REASON_RENAME_OLD_NAME == 0 {
            if let Some(entry) = index.find(key) {
                index.invalidate_metadata(entry);
            }
        }
    }
}

/// Reads changes since `drive.next_usn`. Returns false when the journal was reset.
fn replay(shared: &Shared, drive: &mut NtfsDrive, root_key: u64) -> Result<bool, ReadError> {
    let mut records = Vec::new();
    let next = drive.volume.read_changes(drive.journal_id, drive.next_usn, &mut |chunk| usn::parse(chunk, |r| records.push(r)))?;
    drive.next_usn = next;
    if !records.is_empty() {
        let mut index = shared.index.write().unwrap();
        apply_records(&mut index, drive.letter, root_key, &records, true);
        drop(index);
        shared.notify(false);
    }
    Ok(!records.is_empty())
}

fn read_whole_volume(shared: &Shared, drive: &mut NtfsDrive, info: JournalInfo) -> std::io::Result<()> {
    let root_key = volume_key(info.root, drive.letter);
    {
        let mut index = shared.index.write().unwrap();
        index.begin_drive_refresh(drive.letter);
        index.upsert(root_key, 0, &drive.name, true, true, UNKNOWN, UNKNOWN);
    }
    let mut pending: Vec<Record> = Vec::with_capacity(16384);
    let result = drive.volume.enumerate(info.next_usn, &mut |chunk| {
        usn::parse(chunk, |r| pending.push(r));
        if pending.len() >= 16384 {
            let mut index = shared.index.write().unwrap();
            apply_records(&mut index, drive.letter, root_key, &pending, false);
            shared.progress.store(index.live_count(), Relaxed);
            drop(index);
            pending.clear();
            shared.notify(false);
        }
    });
    let mut index = shared.index.write().unwrap();
    apply_records(&mut index, drive.letter, root_key, &pending, false);
    if result.is_ok() {
        index.finish_drive_refresh(drive.letter);
    }
    drive.journal_id = info.journal_id;
    drive.next_usn = info.next_usn;
    result
}

fn insert_batch(shared: &Shared, batch: Vec<Found>) {
    let mut index = shared.index.write().unwrap();
    for found in batch {
        index.upsert(found.key, found.parent, &found.name, found.directory, false, found.size, found.modified);
    }
    shared.progress.store(index.live_count(), Relaxed);
}

fn scan_drive(shared: &Shared, name: &str) {
    let letter = drive_index(name).unwrap_or(26);
    {
        let mut index = shared.index.write().unwrap();
        index.begin_drive_refresh(letter);
        index.upsert(path_key(name), 0, name, true, true, UNKNOWN, UNKNOWN);
    }
    let (sender, receiver) = channel::<Vec<Found>>();
    std::thread::scope(|scope| {
        scope.spawn(move || scan::scan(name, &sender, &shared.stop));
        while let Ok(batch) = receiver.recv() {
            insert_batch(shared, batch);
            shared.notify(false);
        }
    });
    if !shared.stop.load(Relaxed) {
        shared.index.write().unwrap().finish_drive_refresh(letter);
    }
}

fn apply_watch(shared: &Shared, change: Change) -> bool {
    match change {
        Change::Added(path) | Change::Modified(path) => {
            let Some((directory, size, modified)) = scan::stat(&path) else { return false };
            let Some(cut) = path.rfind('\\') else { return false };
            let name = &path[cut + 1..];
            let mut index = shared.index.write().unwrap();
            let existed = index.find(path_key(&path)).is_some();
            index.upsert(path_key(&path), path_key(&path[..cut]), name, directory, false, size, modified);
            drop(index);
            if directory && !existed {
                let mut batch = Vec::new();
                let mut folders = vec![path];
                while let Some(folder) = folders.pop() {
                    scan::list_folder(&folder, &mut batch, &mut folders);
                }
                insert_batch(shared, batch);
            }
            true
        }
        Change::Removed(path) => {
            let key = path_key(&path);
            let mut index = shared.index.write().unwrap();
            let Some(entry) = index.find(key) else { return false };
            if index.is_directory(entry) {
                index.remove_descendants(key);
            }
            index.remove(key)
        }
        Change::Lost => false,
    }
}

fn mode_for(ntfs: usize, scanned: usize) -> Mode {
    match (ntfs, scanned) {
        (0, 0) => Mode::Starting,
        (_, 0) => Mode::Ntfs,
        (0, _) => Mode::Scan,
        _ => Mode::Mixed,
    }
}

/// Runs on its own thread for the life of the app.
pub fn run(shared: Arc<Shared>) {
    let started = Instant::now();
    let cache_path = data_folder().join("index.bin");
    let mut cached_volumes = Vec::new();
    if let Ok(file) = std::fs::File::open(&cache_path) {
        match cache::load(&mut std::io::BufReader::with_capacity(1 << 20, file)) {
            Ok((index, volumes)) => {
                shared.progress.store(index.live_count(), Relaxed);
                *shared.index.write().unwrap() = index;
                cached_volumes = volumes;
                shared.notify(true);
                log(&format!("cache loaded in {:?}", started.elapsed()));
            }
            Err(error) => log(&format!("cache ignored: {error}")),
        }
    }

    let (sender, receiver) = channel::<Event>();
    *shared.wake.lock().unwrap() = Some(sender.clone());
    loop {
        shared.indexing.store(true, Relaxed);
        shared.notify(true);
        let outcome = index_all(&shared, &cached_volumes, &sender);
        cached_volumes.clear();
        match outcome {
            Some(volumes) => {
                if !follow(&shared, volumes, &receiver) {
                    break;
                }
            }
            None => break,
        }
    }
}

/// Indexes every drive. Returns the NTFS drives to follow, or None on quit.
fn index_all(shared: &Arc<Shared>, cached: &[VolumeState], sender: &Sender<Event>) -> Option<Following> {
    let started = Instant::now();
    let mut ntfs = Vec::new();
    let mut scanned = Vec::new();
    for name in drives() {
        if shared.stop.load(Relaxed) {
            return None;
        }
        let letter = drive_index(&name).unwrap_or(26);
        if let Some(mut volume) = open_volume(&name) {
            let Ok(info) = volume.info() else { continue };
            let root_key = volume_key(info.root, letter);
            let mut drive = NtfsDrive { letter, name: name.clone(), volume, root_key, journal_id: info.journal_id, next_usn: info.next_usn };
            let resumable = cached.iter().find(|v| v.drive == name && v.journal_id == info.journal_id && v.next_usn >= info.first_usn && v.next_usn <= info.next_usn);
            let mut done = false;
            if let Some(state) = resumable {
                drive.next_usn = state.next_usn;
                done = replay(shared, &mut drive, root_key).is_ok();
                if done {
                    log(&format!("{name}: journal replayed"));
                }
            }
            if !done {
                if let Err(error) = read_whole_volume(shared, &mut drive, info) {
                    log(&format!("{name}: reading the volume failed: {error}"));
                    scanned.push(name);
                    continue;
                }
                log(&format!("{name}: volume read in {:?}", started.elapsed()));
            }
            ntfs.push(drive);
        } else {
            scanned.push(name);
        }
    }
    *shared.mode.lock().unwrap() = mode_for(ntfs.len(), scanned.len());

    // Scan the other drives in the background while NTFS changes are followed.
    let scan_shared = shared.clone();
    let scan_sender = sender.clone();
    let scan_list = scanned.clone();
    std::thread::spawn(move || {
        for name in &scan_list {
            scan_drive(&scan_shared, name);
        }
        let _ = scan_sender.send(Event::ScanDone);
    });
    let mut watchers = Vec::new();
    let generation = Arc::new(AtomicBool::new(false));
    for name in scanned {
        let (watch_sender, watch_receiver) = channel::<(String, Change)>();
        let forward = sender.clone();
        std::thread::spawn(move || {
            while let Ok((root, change)) = watch_receiver.recv() {
                if forward.send(Event::Watch(root, change)).is_err() {
                    return;
                }
            }
        });
        let stop = generation.clone();
        watchers.push(std::thread::spawn(move || scan::watch(&name, &watch_sender, &stop)));
    }
    Some(Following { ntfs, watchers, generation })
}

/// Follows changes until quit (returns false) or a rebuild is needed (true).
fn follow(shared: &Arc<Shared>, Following { mut ntfs, watchers, generation }: Following, receiver: &Receiver<Event>) -> bool {
    let finish_ranking = |shared: &Shared| {
        let ranks = shared.index.read().unwrap().compute_ranks();
        shared.index.write().unwrap().apply_ranks(ranks, &[]);
    };
    let states = |ntfs: &[NtfsDrive]| -> Vec<VolumeState> {
        ntfs.iter().map(|d| VolumeState { drive: d.name.clone(), slot: d.letter, journal_id: d.journal_id, next_usn: d.next_usn }).collect()
    };
    let mut scanning = true;
    let mut last_save = Instant::now();
    let mut dirty = true;
    let mut lost_roots: Vec<String> = Vec::new();
    if ntfs.is_empty() {
        shared.indexing.store(true, Relaxed);
    } else {
        finish_ranking(shared);
        shared.indexing.store(false, Relaxed);
        shared.save(&states(&ntfs));
        shared.notify(true);
    }
    let stop_watchers = |watchers: Vec<std::thread::JoinHandle<()>>| {
        generation.store(true, SeqCst);
        for watcher in &watchers {
            scan::cancel_io(watcher);
        }
    };
    loop {
        if shared.stop.load(Relaxed) {
            shared.save(&states(&ntfs));
            stop_watchers(watchers);
            return false;
        }
        if shared.rebuild.swap(false, SeqCst) {
            stop_watchers(watchers);
            *shared.index.write().unwrap() = Index::new();
            shared.progress.store(0, Relaxed);
            return true;
        }
        let mut changed = false;
        match receiver.recv_timeout(Duration::from_millis(1000)) {
            Ok(Event::Watch(root, Change::Lost)) => lost_roots.push(root),
            Ok(Event::Watch(_, change)) => changed |= apply_watch(shared, change),
            Ok(Event::ScanDone) => {
                scanning = false;
                finish_ranking(shared);
                shared.indexing.store(false, Relaxed);
                shared.save(&states(&ntfs));
                last_save = Instant::now();
                shared.notify(true);
            }
            Ok(Event::Wake) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return false,
        }
        for drive in ntfs.iter_mut() {
            let root_key = drive.root_key;
            match replay(shared, drive, root_key) {
                Ok(had_changes) => changed |= had_changes,
                Err(ReadError::Reset) => {
                    log(&format!("{}: journal reset, reading the volume again", drive.name));
                    shared.request_rebuild();
                }
                Err(ReadError::Other(error)) => log(&format!("{}: journal read failed: {error}", drive.name)),
            }
        }
        if !lost_roots.is_empty() && !scanning {
            for root in lost_roots.drain(..) {
                scan_drive(shared, &root);
            }
            changed = true;
        }
        if changed {
            dirty = true;
            shared.notify(false);
        }
        if dirty && !scanning && last_save.elapsed() > SAVE_INTERVAL {
            let needs_compact = shared.index.read().unwrap().wasted_ratio() > 0.3;
            if needs_compact {
                shared.index.write().unwrap().compact();
            }
            if shared.index.read().unwrap().needs_ranking() {
                finish_ranking(shared);
            }
            shared.save(&states(&ntfs));
            last_save = Instant::now();
            dirty = false;
        }
    }
}
