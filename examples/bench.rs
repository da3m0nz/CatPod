//! Indexes a folder plus synthetic entries and times typical queries.
//! cargo run --release --example bench -- /usr
use catpod::core::index::{path_key, Index, UNKNOWN};
use catpod::core::query::{Clock, Filter, Options, Query};
use catpod::core::search::{search, SortColumn};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn walk(index: &mut Index, dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        index.upsert(path_key(&path.to_string_lossy()), path_key(&dir.to_string_lossy()), &name, kind.is_dir(), false, UNKNOWN, UNKNOWN);
        if kind.is_dir() {
            walk(index, &path);
        }
    }
}

fn main() {
    let root = std::env::args().nth(1).unwrap_or("/usr".into());
    let started = Instant::now();
    let mut index = Index::new();
    index.upsert(path_key(&root), 0, &root, true, true, UNKNOWN, UNKNOWN);
    walk(&mut index, std::path::Path::new(&root));
    for i in 0..(1_000_000usize.saturating_sub(index.len())) {
        index.upsert(path_key(&format!("{root}/synthetic/{i}")), path_key(&root), &format!("synthetic_file_{i}.dat"), false, false, i as i64, 0);
    }
    println!("indexed {} entries in {:?}", index.len(), started.elapsed());
    let t = Instant::now();
    index.rebuild_ranks();
    println!("ranked in {:?}", t.elapsed());
    let mut bytes = Vec::new();
    let t = Instant::now();
    catpod::core::cache::save(&index, &[], &mut bytes).unwrap();
    println!("cache save {:?} ({} MB)", t.elapsed(), bytes.len() / 1_000_000);
    let t = Instant::now();
    let (loaded, _) = catpod::core::cache::load(&mut bytes.as_slice()).unwrap();
    println!("cache load {:?} ({} entries)", t.elapsed(), loaded.len());
    let clock = Clock { now_utc: 0, utc_offset: 0 };
    let cancel = AtomicBool::new(false);
    let loader = |_: &str, _: bool| None;
    for (text, options, filter) in [
        ("", Options::default(), Filter::All),
        ("python3", Options::default(), Filter::All),
        ("python3 config", Options::default(), Filter::All),
        ("python3 !config", Options::default(), Filter::All),
        ("*.so.6", Options::default(), Filter::All),
        ("libc | libm", Options::default(), Filter::All),
        ("ext:py", Options::default(), Filter::All),
        ("", Options::default(), Filter::Picture),
        ("synthetic_file_12", Options::default(), Filter::All),
        ("README", Options { match_case: true, ..Default::default() }, Filter::All),
        ("^gcc", Options { regex: true, ..Default::default() }, Filter::All),
        ("x", Options::default(), Filter::All),
    ] {
        let query = Query::parse(text, options, filter, clock).unwrap();
        let best = (0..5)
            .map(|_| {
                let t = Instant::now();
                let r = search(&loaded, &query, SortColumn::Name, true, &loader, &cancel).ok().unwrap();
                (t.elapsed(), r.len())
            })
            .min()
            .unwrap();
        println!("{:>22} {:>8} results  {:?}", format!("[{text}]{}", if filter != Filter::All { format!(" {filter:?}") } else { String::new() }), best.1, best.0);
    }
}
