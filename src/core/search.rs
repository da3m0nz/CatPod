use super::index::{Index, PathCache, UNKNOWN};
use super::query::{Candidate, Query};
use std::cmp::Ordering;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortColumn {
    #[default]
    Name,
    Path,
    Size,
    Modified,
}

pub type MetadataLoader = dyn Fn(&str, bool) -> Option<(i64, i64)> + Sync;

pub struct Cancelled;

fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16)
}

/// Splits `0..len` of the name buffer into chunks that start on a name.
fn chunk_bounds(index: &Index, parts: usize) -> Vec<(usize, usize)> {
    let slots = index.slot_offsets.len();
    let mut bounds = Vec::with_capacity(parts);
    for part in 0..parts {
        let first = slots * part / parts;
        let last = slots * (part + 1) / parts;
        if first == last {
            continue;
        }
        let start = index.slot_start(first);
        let end = if last == slots { index.folded.len() } else { index.slot_start(last) };
        bounds.push((start, end));
    }
    bounds
}

/// Runs a query over the whole index. Returns entry numbers, sorted.
pub fn search(
    index: &Index,
    query: &Query,
    sort: SortColumn,
    ascending: bool,
    metadata: &MetadataLoader,
    cancel: &AtomicBool,
) -> Result<Vec<u32>, Cancelled> {
    let parts = threads();
    let mut results: Vec<u32> = if query.is_empty() {
        (0..index.len() as u32).filter(|&e| !index.is_deleted(e)).collect()
    } else if let Some((needle, case)) = query.anchor() {
        let buffer = if case { &index.exact } else { &index.folded };
        let finder = memchr::memmem::Finder::new(needle.as_bytes());
        let bounds = chunk_bounds(index, parts);
        let chunks: Vec<Vec<u32>> = std::thread::scope(|scope| {
            let handles: Vec<_> = bounds
                .iter()
                .map(|&(start, end)| {
                    let finder = &finder;
                    scope.spawn(move || {
                        let mut cache = PathCache::default();
                        let mut candidate = Candidate::new(index, &mut cache, metadata);
                        let mut found = Vec::new();
                        let mut last = u32::MAX;
                        for (count, hit) in finder.find_iter(&buffer[start..end]).enumerate() {
                            if count % 4096 == 0 && cancel.load(Relaxed) {
                                break;
                            }
                            let Some(entry) = index.entry_at_offset(start + hit) else { continue };
                            if entry == last || index.is_deleted(entry) {
                                continue;
                            }
                            last = entry;
                            candidate.reset(entry);
                            if query.evaluate(&mut candidate) {
                                found.push(entry);
                            }
                        }
                        found
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
        });
        let mut merged: Vec<u32> = chunks.into_iter().flatten().collect();
        merged.sort_unstable();
        merged.dedup();
        merged
    } else {
        let len = index.len();
        let chunks: Vec<Vec<u32>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..parts)
                .map(|part| {
                    scope.spawn(move || {
                        let mut cache = PathCache::default();
                        let mut candidate = Candidate::new(index, &mut cache, metadata);
                        let mut found = Vec::new();
                        for e in (len * part / parts)..(len * (part + 1) / parts) {
                            if e % 8192 == 0 && cancel.load(Relaxed) {
                                break;
                            }
                            let entry = e as u32;
                            if index.is_deleted(entry) {
                                continue;
                            }
                            candidate.reset(entry);
                            if query.evaluate(&mut candidate) {
                                found.push(entry);
                            }
                        }
                        found
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
        });
        chunks.into_iter().flatten().collect()
    };
    if cancel.load(Relaxed) {
        return Err(Cancelled);
    }
    sort_results(index, &mut results, sort, ascending, metadata, cancel)?;
    Ok(results)
}

pub fn sort_results(
    index: &Index,
    results: &mut [u32],
    sort: SortColumn,
    ascending: bool,
    metadata: &MetadataLoader,
    cancel: &AtomicBool,
) -> Result<(), Cancelled> {
    match sort {
        SortColumn::Name => results.sort_unstable_by(|&a, &b| index.compare_by_rank(a, b)),
        SortColumn::Path => {
            let mut cache = PathCache::default();
            let mut keyed: Vec<(String, u32)> = results
                .iter()
                .map(|&e| (super::index::fold(&index.directory_path(e, &mut cache).unwrap_or_default()), e))
                .collect();
            keyed.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| index.compare_by_rank(a.1, b.1)));
            for (slot, (_, e)) in results.iter_mut().zip(keyed) {
                *slot = e;
            }
        }
        SortColumn::Size | SortColumn::Modified => {
            load_metadata(index, results, metadata, cancel)?;
            let value = |e: u32| if sort == SortColumn::Size { index.size(e) } else { index.modified(e) };
            results.sort_unstable_by(|&a, &b| {
                let (va, vb) = (value(a), value(b));
                match (va == UNKNOWN, vb == UNKNOWN) {
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    _ => va.cmp(&vb),
                }
                .then_with(|| index.compare_by_rank(a, b))
            });
        }
    }
    if !ascending {
        results.reverse();
    }
    Ok(())
}

fn load_metadata(index: &Index, results: &[u32], metadata: &MetadataLoader, cancel: &AtomicBool) -> Result<(), Cancelled> {
    let missing: Vec<u32> = results.iter().copied().filter(|&e| !index.has_metadata(e)).collect();
    if missing.is_empty() {
        return Ok(());
    }
    let parts = threads().min(missing.len());
    std::thread::scope(|scope| {
        for part in 0..parts {
            let slice = &missing[missing.len() * part / parts..missing.len() * (part + 1) / parts];
            scope.spawn(move || {
                let mut cache = PathCache::default();
                for (i, &e) in slice.iter().enumerate() {
                    if i % 256 == 0 && cancel.load(Relaxed) {
                        return;
                    }
                    if let Some(path) = index.full_path(e, &mut cache) {
                        if let Some((size, modified)) = metadata(&path, index.is_directory(e)) {
                            index.set_metadata(e, size, modified);
                        }
                    }
                }
            });
        }
    });
    if cancel.load(Relaxed) {
        Err(Cancelled)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::query::{filetime_from_civil, Clock, Filter, Options};

    fn index() -> Index {
        let mut index = Index::new();
        index.upsert(1, 0, "C:", true, true, UNKNOWN, UNKNOWN);
        index.upsert(2, 1, "Documents", true, false, UNKNOWN, UNKNOWN);
        index.upsert(3, 2, "Annual Report 2026.docx", false, false, 5000, filetime_from_civil(2026, 12, 14));
        index.upsert(4, 2, "report-final.pdf", false, false, 3_000_000, filetime_from_civil(2026, 5, 1));
        index.upsert(5, 2, "Photos", true, false, UNKNOWN, UNKNOWN);
        index.upsert(6, 5, "Holiday.JPG", false, false, 100, filetime_from_civil(2025, 1, 1));
        index.upsert(7, 5, "reportage.png", false, false, 200, filetime_from_civil(2026, 12, 13));
        index.rebuild_ranks();
        index
    }

    fn run(index: &Index, text: &str, options: Options, filter: Filter, sort: SortColumn) -> Vec<String> {
        let clock = Clock { now_utc: filetime_from_civil(2026, 12, 14) + 36_000_000_000, utc_offset: 0 };
        let query = Query::parse(text, options, filter, clock).unwrap();
        let cancel = AtomicBool::new(false);
        let loader = |_: &str, _: bool| None;
        search(index, &query, sort, true, &loader, &cancel)
            .ok()
            .unwrap()
            .into_iter()
            .map(|e| index.name(e).to_owned())
            .collect()
    }

    #[test]
    fn queries() {
        let index = index();
        let o = Options::default();
        let all = Filter::All;
        let name = SortColumn::Name;
        assert_eq!(run(&index, "report", o, all, name), ["Annual Report 2026.docx", "report-final.pdf", "reportage.png"]);
        assert_eq!(run(&index, "report !pdf", o, all, name), ["Annual Report 2026.docx", "reportage.png"]);
        assert_eq!(run(&index, "holiday | final", o, all, name), ["Holiday.JPG", "report-final.pdf"]);
        assert_eq!(run(&index, "*.jpg", o, all, name), ["Holiday.JPG"]);
        assert_eq!(run(&index, "ext:jpg;png", o, all, name), ["Holiday.JPG", "reportage.png"]);
        assert_eq!(run(&index, "", o, Filter::Folder, name), ["C:", "Documents", "Photos"]);
        assert_eq!(run(&index, "photos\\", o, all, name), ["Holiday.JPG", "reportage.png"]);
        assert_eq!(run(&index, "size:>1mb", o, all, name), ["report-final.pdf"]);
        assert_eq!(run(&index, "dm:today", o, all, name), ["Annual Report 2026.docx"]);
        assert_eq!(run(&index, "dm:2026", o, all, name).len(), 3);
        assert_eq!(run(&index, "Report", Options { match_case: true, ..o }, all, name), ["Annual Report 2026.docx"]);
        assert_eq!(run(&index, "report", Options { whole_word: true, ..o }, all, name), ["Annual Report 2026.docx", "report-final.pdf"]);
        assert_eq!(run(&index, "^re.*g$", Options { regex: true, ..o }, all, name), ["reportage.png"]);
        assert_eq!(run(&index, "report", o, all, SortColumn::Size), ["reportage.png", "Annual Report 2026.docx", "report-final.pdf"]);
    }

    #[test]
    fn live_changes() {
        let mut index = index();
        index.upsert(8, 2, "new report.txt", false, false, 1, 1);
        index.upsert(4, 2, "renamed.pdf", false, false, 1, 1);
        index.remove(7);
        let o = Options::default();
        assert_eq!(run(&index, "report", o, Filter::All, SortColumn::Name), ["Annual Report 2026.docx", "new report.txt"]);
        index.compact();
        assert_eq!(run(&index, "renamed", o, Filter::All, SortColumn::Name), ["renamed.pdf"]);
    }
}
