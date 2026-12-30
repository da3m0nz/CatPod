//! Writes the usage history (see `crate::history`) from the metrics thread:
//! one sample every `EVERY` seconds, appended to history.bin, and anything
//! older than `KEEP_DAYS` dropped once at start.

use super::metrics::Snapshot;
use super::procs::Sampler;
use crate::history::{self, History, Program, Recorder as Encoder};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Bumped when the history is cleared, so the recorder starts its names again.
static CLEARED: AtomicU32 = AtomicU32::new(0);

pub const EVERY: u64 = 15;
pub const KEEP_DAYS: i64 = 30;

pub fn path() -> PathBuf {
    super::util::data_folder().join("history.bin")
}

pub fn unix_now() -> i64 {
    (super::util::now_filetime() - 116_444_736_000_000_000) / 10_000_000
}

pub struct Recorder {
    sampler: Sampler,
    encoder: Option<Encoder>,
    primed: bool,
    cleared: u32,
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}

impl Recorder {
    pub fn new() -> Recorder {
        Recorder { sampler: Sampler::new(), encoder: None, primed: false, cleared: CLEARED.load(Relaxed) }
    }

    /// Takes the first process reading, so the next sample has CPU rates.
    pub fn prime(&mut self) {
        self.sampler.refresh();
        self.primed = true;
    }

    fn open(&mut self) -> Option<&mut Encoder> {
        let cleared = CLEARED.load(Relaxed);
        if cleared != self.cleared {
            self.cleared = cleared;
            self.encoder = None;
        }
        if self.encoder.is_none() {
            let path = path();
            let bytes = std::fs::read(&path).unwrap_or_default();
            let history = History::read(&bytes);
            let since = unix_now() - KEEP_DAYS * 86_400;
            let stale = history.samples.first().is_some_and(|s| s.time < since);
            let bytes = if bytes.is_empty() || stale || !bytes.starts_with(history::MAGIC) {
                let fresh = history.rewrite(since);
                if std::fs::write(&path, &fresh).is_err() {
                    return None;
                }
                fresh
            } else {
                bytes
            };
            self.encoder = Some(Encoder::resume(&bytes));
        }
        self.encoder.as_mut()
    }

    pub fn record(&mut self, snapshot: &Snapshot) {
        if !self.primed {
            self.prime();
            return;
        }
        let processes = self.sampler.refresh();
        let programs: Vec<Program> = processes
            .iter()
            .filter(|p| p.pid > 4)
            .map(|p| Program { name: p.name.clone(), cpu: p.cpu, memory: p.memory })
            .collect();
        // One line for each program, adding up its processes (a browser has many).
        let mut merged: Vec<Program> = Vec::new();
        for p in programs {
            match merged.iter_mut().find(|m| m.name.eq_ignore_ascii_case(&p.name)) {
                Some(m) => {
                    m.cpu += p.cpu;
                    m.memory += p.memory;
                }
                None => merged.push(p),
            }
        }
        let busy = history::busiest(&merged);
        let disk = snapshot.disk.as_ref().map_or(0.0, |d| (d.read_per_second + d.write_per_second) as f32);
        let network = snapshot.network.as_ref().map_or(0.0, |n| (n.sent_per_second + n.received_per_second) as f32);
        let cpu = snapshot.cpu.total / 100.0;
        let memory = snapshot.memory.load / 100.0;
        let Some(encoder) = self.open() else { return };
        let bytes = encoder.encode(unix_now(), cpu, memory, disk, network, &busy);
        let written = std::fs::OpenOptions::new().append(true).create(true).open(path()).and_then(|mut f| f.write_all(&bytes));
        if written.is_err() {
            // Start over next time, from whatever is on disk.
            self.encoder = None;
        }
    }

    /// Stops recording until `record` is called again (the setting was turned off).
    pub fn pause(&mut self) {
        self.primed = false;
    }
}

/// Deletes the recorded history.
pub fn clear() {
    let _ = std::fs::write(path(), history::MAGIC);
    CLEARED.fetch_add(1, Relaxed);
}
