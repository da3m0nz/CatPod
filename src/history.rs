//! Usage history: what the computer was doing, and which programs were busiest.
//!
//! The tray app appends one sample every few seconds to a small file; the Tasks
//! window reads the file when its History page opens. Nothing is kept in memory
//! between the two, so recording costs almost nothing.
//!
//! File layout, after the 4-byte magic: a stream of records, each starting with
//! a tag byte.
//! - `NAME`: `u16` id, `u8` length, UTF-8 bytes. Program names are stored once.
//! - `SAMPLE`: `i64` Unix seconds, `u16` CPU and `u16` memory (parts of 10 000),
//!   `f32` disk and `f32` network (bytes a second), `u8` count, then for each
//!   busy program `u16` name id, `u16` CPU (parts of 10 000) and `u32` memory in KiB.
//!
//! A record cut short (the app stopped while writing) ends the file quietly.

use std::collections::HashMap;

pub const MAGIC: &[u8; 4] = b"CPH1";
const NAME: u8 = 1;
const SAMPLE: u8 = 2;
/// How many programs each sample keeps.
pub const TOP: usize = 6;

/// One busy program at the time of a sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Busy {
    pub name: u16,
    /// Share of the whole machine's CPU, 0 to 1.
    pub cpu: f32,
    pub memory: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    /// Unix time in seconds.
    pub time: i64,
    /// 0 to 1.
    pub cpu: f32,
    /// Share of physical memory in use, 0 to 1.
    pub memory: f32,
    /// Bytes a second.
    pub disk: f32,
    /// Bytes a second.
    pub network: f32,
    pub busy: Vec<Busy>,
}

/// What the History chart plots.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metric {
    Cpu,
    Memory,
    Disk,
    Network,
}

impl Sample {
    pub fn value(&self, metric: Metric) -> f32 {
        match metric {
            Metric::Cpu => self.cpu,
            Metric::Memory => self.memory,
            Metric::Disk => self.disk,
            Metric::Network => self.network,
        }
    }
}

/// A program as the recorder sees it, before it gets a name id.
#[derive(Clone, Debug)]
pub struct Program {
    pub name: String,
    pub cpu: f32,
    pub memory: u64,
}

/// Picks the programs worth keeping: the busiest by CPU, then by memory, without repeats.
pub fn busiest(programs: &[Program]) -> Vec<Program> {
    let mut by_cpu: Vec<&Program> = programs.iter().filter(|p| p.cpu > 0.0).collect();
    by_cpu.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    let mut by_memory: Vec<&Program> = programs.iter().collect();
    by_memory.sort_by(|a, b| b.memory.cmp(&a.memory));
    let mut chosen: Vec<Program> = Vec::new();
    for p in by_cpu.iter().take(TOP / 2 + 1).chain(by_memory.iter()) {
        if chosen.len() == TOP {
            break;
        }
        if !chosen.iter().any(|c| c.name.eq_ignore_ascii_case(&p.name)) {
            chosen.push((*p).clone());
        }
    }
    chosen
}

fn fraction(value: f32) -> u16 {
    (value.clamp(0.0, 1.0) * 10_000.0).round() as u16
}

/// Writes samples, giving each program name an id the first time it appears.
#[derive(Default)]
pub struct Recorder {
    ids: HashMap<String, u16>,
}

impl Recorder {
    /// A recorder that continues an existing file (`existing` is its bytes).
    pub fn resume(existing: &[u8]) -> Recorder {
        let history = History::read(existing);
        let ids = history.names.iter().enumerate().map(|(i, n)| (n.clone(), i as u16)).collect();
        Recorder { ids }
    }

    /// The bytes to append for one sample, with any new names first.
    /// Returns nothing for an empty file's magic: call `header` for that.
    pub fn encode(&mut self, time: i64, cpu: f32, memory: f32, disk: f32, network: f32, programs: &[Program]) -> Vec<u8> {
        let mut out = Vec::with_capacity(32 + programs.len() * 8);
        let mut busy = Vec::new();
        for p in programs.iter().take(TOP) {
            let id = match self.ids.get(&p.name) {
                Some(id) => *id,
                None => {
                    if self.ids.len() >= u16::MAX as usize {
                        continue;
                    }
                    let id = self.ids.len() as u16;
                    self.ids.insert(p.name.clone(), id);
                    let bytes = truncate_utf8(&p.name, 255);
                    out.push(NAME);
                    out.extend_from_slice(&id.to_le_bytes());
                    out.push(bytes.len() as u8);
                    out.extend_from_slice(bytes);
                    id
                }
            };
            busy.push((id, fraction(p.cpu), (p.memory / 1024).min(u32::MAX as u64) as u32));
        }
        out.push(SAMPLE);
        out.extend_from_slice(&time.to_le_bytes());
        out.extend_from_slice(&fraction(cpu).to_le_bytes());
        out.extend_from_slice(&fraction(memory).to_le_bytes());
        out.extend_from_slice(&disk.max(0.0).to_le_bytes());
        out.extend_from_slice(&network.max(0.0).to_le_bytes());
        out.push(busy.len() as u8);
        for (id, cpu, kib) in busy {
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&cpu.to_le_bytes());
            out.extend_from_slice(&kib.to_le_bytes());
        }
        out
    }
}

fn truncate_utf8(text: &str, max: usize) -> &[u8] {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text.as_bytes()[..end]
}

/// A history file, read back.
#[derive(Default, Debug)]
pub struct History {
    pub names: Vec<String>,
    /// Oldest first.
    pub samples: Vec<Sample>,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let slice = self.bytes.get(self.at..self.at + N)?;
        self.at += N;
        slice.try_into().ok()
    }
    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take().map(u16::from_le_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }
    fn i64(&mut self) -> Option<i64> {
        self.take().map(i64::from_le_bytes)
    }
    fn f32(&mut self) -> Option<f32> {
        self.take().map(f32::from_le_bytes)
    }
}

impl History {
    /// Reads a file. Unknown or broken data ends the read; what came before is kept.
    pub fn read(bytes: &[u8]) -> History {
        let mut history = History::default();
        if !bytes.starts_with(MAGIC) {
            return history;
        }
        let mut r = Reader { bytes, at: MAGIC.len() };
        let mut names: HashMap<u16, String> = HashMap::new();
        while let Some(tag) = r.u8() {
            let ok = match tag {
                NAME => (|| {
                    let id = r.u16()?;
                    let length = r.u8()? as usize;
                    let text = r.bytes.get(r.at..r.at + length)?;
                    r.at += length;
                    names.insert(id, String::from_utf8_lossy(text).into_owned());
                    Some(())
                })(),
                SAMPLE => (|| {
                    let time = r.i64()?;
                    let cpu = r.u16()? as f32 / 10_000.0;
                    let memory = r.u16()? as f32 / 10_000.0;
                    let disk = r.f32()?;
                    let network = r.f32()?;
                    let count = r.u8()? as usize;
                    let mut busy = Vec::with_capacity(count);
                    for _ in 0..count {
                        let name = r.u16()?;
                        let cpu = r.u16()? as f32 / 10_000.0;
                        let memory = r.u32()? as u64 * 1024;
                        busy.push(Busy { name, cpu, memory });
                    }
                    let finite = disk.is_finite() && network.is_finite();
                    // Keep time in order even if the clock went back.
                    if finite && history.samples.last().is_none_or(|s| s.time <= time) {
                        history.samples.push(Sample { time, cpu, memory, disk, network, busy });
                    }
                    Some(())
                })(),
                _ => None,
            };
            if ok.is_none() {
                break;
            }
        }
        // Dense names: ids are given in order, so a gap only follows a broken file.
        let count = names.keys().map(|k| *k as usize + 1).max().unwrap_or(0);
        history.names = (0..count).map(|i| names.remove(&(i as u16)).unwrap_or_default()).collect();
        history
    }

    pub fn name(&self, id: u16) -> &str {
        self.names.get(id as usize).map_or("", String::as_str)
    }

    /// The samples from `from` to `to` (Unix seconds, both included).
    pub fn range(&self, from: i64, to: i64) -> &[Sample] {
        let start = self.samples.partition_point(|s| s.time < from);
        let end = self.samples.partition_point(|s| s.time <= to);
        &self.samples[start..end.max(start)]
    }

    /// The average of `metric` in each of `count` equal spans from `from` to `to`;
    /// `None` where nothing was recorded (the computer was off).
    pub fn buckets(&self, from: i64, to: i64, count: usize, metric: Metric) -> Vec<Option<f32>> {
        let mut sums = vec![(0f64, 0u32); count];
        if count == 0 || to <= from {
            return Vec::new();
        }
        let span = (to - from) as f64;
        for s in self.range(from, to) {
            let i = (((s.time - from) as f64 / span) * count as f64) as usize;
            let slot = &mut sums[i.min(count - 1)];
            slot.0 += s.value(metric) as f64;
            slot.1 += 1;
        }
        sums.into_iter().map(|(sum, n)| (n > 0).then(|| (sum / n as f64) as f32)).collect()
    }

    /// The sample closest to `time`, if one was taken within `within` seconds.
    pub fn nearest(&self, time: i64, within: i64) -> Option<&Sample> {
        let i = self.samples.partition_point(|s| s.time < time);
        let candidates = [i.checked_sub(1), Some(i)];
        candidates
            .iter()
            .flatten()
            .filter_map(|&i| self.samples.get(i))
            .min_by_key(|s| (s.time - time).abs())
            .filter(|s| (s.time - time).abs() <= within)
    }

    /// The whole file again, keeping only samples from `since` on: used to drop old data.
    pub fn rewrite(&self, since: i64) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        let mut recorder = Recorder::default();
        for s in self.samples.iter().filter(|s| s.time >= since) {
            let programs: Vec<Program> = s.busy.iter().map(|b| Program { name: self.name(b.name).to_owned(), cpu: b.cpu, memory: b.memory }).collect();
            out.extend(recorder.encode(s.time, s.cpu, s.memory, s.disk, s.network, &programs));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(name: &str, cpu: f32, memory: u64) -> Program {
        Program { name: name.into(), cpu, memory }
    }

    fn file(samples: &[(i64, f32, Vec<Program>)]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        let mut recorder = Recorder::default();
        for (time, cpu, programs) in samples {
            out.extend(recorder.encode(*time, *cpu, 0.5, 1000.0, 2000.0, programs));
        }
        out
    }

    #[test]
    fn round_trip_with_shared_names() {
        let bytes = file(&[
            (100, 0.25, vec![program("code.exe", 0.2, 500 << 20), program("chrome.exe", 0.05, 900 << 20)]),
            (110, 0.5, vec![program("chrome.exe", 0.4, 950 << 20)]),
        ]);
        let h = History::read(&bytes);
        assert_eq!(h.names, vec!["code.exe", "chrome.exe"]);
        assert_eq!(h.samples.len(), 2);
        let s = &h.samples[1];
        assert_eq!(s.time, 110);
        assert!((s.cpu - 0.5).abs() < 1e-4);
        assert!((s.memory - 0.5).abs() < 1e-4);
        assert_eq!(s.disk, 1000.0);
        assert_eq!(h.name(s.busy[0].name), "chrome.exe");
        assert_eq!(s.busy[0].memory, 950 << 20);
    }

    #[test]
    fn resumed_recorder_reuses_ids() {
        let mut bytes = file(&[(100, 0.1, vec![program("a.exe", 0.1, 1 << 20)])]);
        let mut recorder = Recorder::resume(&bytes);
        bytes.extend(recorder.encode(110, 0.2, 0.3, 0.0, 0.0, &[program("a.exe", 0.2, 1 << 20), program("b.exe", 0.1, 1 << 20)]));
        let h = History::read(&bytes);
        assert_eq!(h.names, vec!["a.exe", "b.exe"]);
        assert_eq!(h.samples[1].busy.iter().map(|b| h.name(b.name)).collect::<Vec<_>>(), vec!["a.exe", "b.exe"]);
    }

    #[test]
    fn a_cut_record_is_dropped() {
        let bytes = file(&[(100, 0.1, vec![program("a.exe", 0.1, 1)]), (110, 0.2, vec![program("a.exe", 0.1, 1)])]);
        let h = History::read(&bytes[..bytes.len() - 3]);
        assert_eq!(h.samples.len(), 1);
        assert!(History::read(b"nope").samples.is_empty());
    }

    #[test]
    fn range_buckets_and_nearest() {
        let samples: Vec<_> = (0..10).map(|i| (1000 + i * 10, i as f32 / 10.0, vec![])).collect();
        let h = History::read(&file(&samples));
        assert_eq!(h.range(1020, 1040).len(), 3);
        assert_eq!(h.range(5000, 6000).len(), 0);
        let b = h.buckets(1000, 1100, 2, Metric::Cpu);
        assert!((b[0].unwrap() - 0.2).abs() < 1e-3);
        assert!((b[1].unwrap() - 0.7).abs() < 1e-3);
        let gaps = h.buckets(900, 1100, 4, Metric::Cpu);
        assert_eq!(gaps[0], None);
        assert_eq!(h.nearest(1033, 30).unwrap().time, 1030);
        assert!(h.nearest(2000, 30).is_none());
    }

    #[test]
    fn rewrite_drops_old_samples() {
        let samples: Vec<_> = (0..5).map(|i| (100 + i * 10, 0.1, vec![program(&format!("p{i}.exe"), 0.1, 1 << 20)])).collect();
        let h = History::read(&file(&samples));
        let again = History::read(&h.rewrite(120));
        assert_eq!(again.samples.iter().map(|s| s.time).collect::<Vec<_>>(), vec![120, 130, 140]);
        assert_eq!(again.names, vec!["p2.exe", "p3.exe", "p4.exe"]);
    }

    #[test]
    fn busiest_mixes_cpu_and_memory() {
        let programs = vec![
            program("idle-big.exe", 0.0, 4 << 30),
            program("busy.exe", 0.5, 1 << 20),
            program("BUSY.EXE", 0.1, 1 << 20),
            program("mid.exe", 0.2, 2 << 30),
        ];
        let chosen = busiest(&programs);
        let names: Vec<_> = chosen.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["busy.exe", "mid.exe", "idle-big.exe"]);
    }
}
