use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};

pub const FLAG_DIRECTORY: u8 = 1;
pub const FLAG_DELETED: u8 = 2;
pub const FLAG_ROOT: u8 = 4;
/// Seen before a refresh of its drive started and not seen again yet.
pub const FLAG_STALE: u8 = 8;

pub const UNKNOWN: i64 = i64::MIN;
const UNRANKED: u32 = u32::MAX;
const MAX_DEPTH: usize = 256;

#[derive(Default)]
pub struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
        }
    }
    fn write_u64(&mut self, value: u64) {
        self.0 = (value ^ (value >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        self.0 ^= self.0 >> 32;
    }
}

pub type KeyMap = HashMap<u64, u32, BuildHasherDefault<KeyHasher>>;

/// Folds one character for case-insensitive matching while keeping its UTF-8
/// length, so the folded and exact name buffers stay byte-aligned.
pub fn fold_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) if l.len_utf8() == c.len_utf8() => l,
        _ => c,
    }
}

pub fn fold(text: &str) -> String {
    text.chars().map(fold_char).collect()
}

/// The in-memory file name index.
///
/// Names live in two contiguous, byte-aligned buffers (exact and case-folded),
/// each name followed by a zero byte. Substring search runs `memmem` over the
/// whole folded buffer, which is what makes typing feel instant.
#[derive(Default)]
pub struct Index {
    pub(crate) exact: Vec<u8>,
    pub(crate) folded: Vec<u8>,
    pub(crate) slot_offsets: Vec<u32>,
    pub(crate) slot_entries: Vec<u32>,
    pub(crate) entry_slots: Vec<u32>,
    pub(crate) keys: Vec<u64>,
    pub(crate) parents: Vec<u64>,
    pub(crate) flags: Vec<u8>,
    pub(crate) sizes: Vec<AtomicI64>,
    pub(crate) times: Vec<AtomicI64>,
    pub(crate) ranks: Vec<u32>,
    pub(crate) key_map: KeyMap,
    live: usize,
    dead_bytes: usize,
    unranked: usize,
    version: u64,
}

impl Index {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(entries: usize, name_bytes: usize) -> Self {
        let mut index = Self::default();
        index.reserve(entries, name_bytes);
        index
    }

    pub fn reserve(&mut self, entries: usize, name_bytes: usize) {
        self.exact.reserve(name_bytes);
        self.folded.reserve(name_bytes);
        self.slot_offsets.reserve(entries);
        self.slot_entries.reserve(entries);
        self.entry_slots.reserve(entries);
        self.keys.reserve(entries);
        self.parents.reserve(entries);
        self.flags.reserve(entries);
        self.sizes.reserve(entries);
        self.times.reserve(entries);
        self.ranks.reserve(entries);
        self.key_map.reserve(entries);
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn live_count(&self) -> usize {
        self.live
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    fn push_name(&mut self, entry: u32, name: &str) -> u32 {
        let slot = self.slot_offsets.len() as u32;
        self.slot_offsets.push(self.exact.len() as u32);
        self.slot_entries.push(entry);
        self.exact.extend_from_slice(name.as_bytes());
        self.exact.push(0);
        let mut buffer = [0u8; 4];
        for c in name.chars() {
            self.folded.extend_from_slice(fold_char(c).encode_utf8(&mut buffer).as_bytes());
        }
        self.folded.push(0);
        slot
    }

    fn slot_range(&self, slot: u32) -> (usize, usize) {
        let start = self.slot_offsets[slot as usize] as usize;
        let end = match self.slot_offsets.get(slot as usize + 1) {
            Some(&next) => next as usize - 1,
            None => self.exact.len() - 1,
        };
        (start, end)
    }

    pub fn name(&self, entry: u32) -> &str {
        let (start, end) = self.slot_range(self.entry_slots[entry as usize]);
        unsafe { std::str::from_utf8_unchecked(&self.exact[start..end]) }
    }

    pub fn folded_name(&self, entry: u32) -> &[u8] {
        let (start, end) = self.slot_range(self.entry_slots[entry as usize]);
        &self.folded[start..end]
    }

    pub fn key(&self, entry: u32) -> u64 {
        self.keys[entry as usize]
    }

    pub fn parent_key(&self, entry: u32) -> u64 {
        self.parents[entry as usize]
    }

    pub fn find(&self, key: u64) -> Option<u32> {
        self.key_map.get(&key).copied()
    }

    pub fn is_directory(&self, entry: u32) -> bool {
        self.flags[entry as usize] & FLAG_DIRECTORY != 0
    }

    pub fn is_deleted(&self, entry: u32) -> bool {
        self.flags[entry as usize] & FLAG_DELETED != 0
    }

    pub fn is_root(&self, entry: u32) -> bool {
        self.flags[entry as usize] & FLAG_ROOT != 0
    }

    pub fn size(&self, entry: u32) -> i64 {
        self.sizes[entry as usize].load(Relaxed)
    }

    pub fn modified(&self, entry: u32) -> i64 {
        self.times[entry as usize].load(Relaxed)
    }

    pub fn has_metadata(&self, entry: u32) -> bool {
        self.times[entry as usize].load(Relaxed) != UNKNOWN
    }

    /// Metadata is filled in lazily (also while searching under a read lock),
    /// so it is stored in atomics.
    pub fn set_metadata(&self, entry: u32, size: i64, modified: i64) {
        self.sizes[entry as usize].store(size, Relaxed);
        self.times[entry as usize].store(modified, Relaxed);
    }

    pub fn invalidate_metadata(&self, entry: u32) {
        self.set_metadata(entry, UNKNOWN, UNKNOWN);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert(&mut self, key: u64, parent: u64, name: &str, directory: bool, root: bool, size: i64, modified: i64) -> u32 {
        let mut flags = if directory { FLAG_DIRECTORY } else { 0 };
        if root {
            flags |= FLAG_ROOT;
        }
        self.version += 1;
        if let Some(&entry) = self.key_map.get(&key) {
            let e = entry as usize;
            if self.flags[e] & FLAG_DELETED != 0 {
                self.live += 1;
            }
            if self.name(entry) != name {
                let (start, end) = self.slot_range(self.entry_slots[e]);
                self.dead_bytes += end - start + 1;
                let slot = self.push_name(entry, name);
                self.entry_slots[e] = slot;
                if self.ranks[e] != UNRANKED {
                    self.ranks[e] = UNRANKED;
                    self.unranked += 1;
                }
            }
            self.parents[e] = parent;
            self.flags[e] = flags;
            self.set_metadata(entry, size, modified);
            return entry;
        }
        let entry = self.keys.len() as u32;
        let slot = self.push_name(entry, name);
        self.entry_slots.push(slot);
        self.keys.push(key);
        self.parents.push(parent);
        self.flags.push(flags);
        self.sizes.push(AtomicI64::new(size));
        self.times.push(AtomicI64::new(modified));
        self.ranks.push(UNRANKED);
        self.unranked += 1;
        self.key_map.insert(key, entry);
        self.live += 1;
        entry
    }

    pub fn remove(&mut self, key: u64) -> bool {
        let Some(&entry) = self.key_map.get(&key) else { return false };
        let e = entry as usize;
        if self.flags[e] & FLAG_DELETED != 0 {
            return false;
        }
        self.flags[e] |= FLAG_DELETED;
        self.live -= 1;
        self.version += 1;
        true
    }

    /// Marks everything below `ancestor` as deleted. Used when a watched
    /// folder disappears and the platform reports only the folder itself.
    pub fn remove_descendants(&mut self, ancestor: u64) {
        let mut doomed: std::collections::HashSet<u64, BuildHasherDefault<KeyHasher>> = Default::default();
        doomed.insert(ancestor);
        loop {
            let mut changed = false;
            for e in 0..self.keys.len() {
                if self.flags[e] & FLAG_DELETED != 0 || !doomed.contains(&self.parents[e]) {
                    continue;
                }
                self.flags[e] |= FLAG_DELETED;
                self.live -= 1;
                if self.flags[e] & FLAG_DIRECTORY != 0 && doomed.insert(self.keys[e]) {
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        self.version += 1;
    }

    /// Starts a refresh of one drive: its entries stay searchable but are
    /// marked stale until the refresh sees them again.
    pub fn begin_drive_refresh(&mut self, drive: u8) {
        for e in 0..self.keys.len() {
            if self.flags[e] & FLAG_DELETED == 0 && key_drive(self.keys[e]) == Some(drive) {
                self.flags[e] |= FLAG_STALE;
            }
        }
    }

    /// Removes the entries of `drive` that the refresh did not see again.
    pub fn finish_drive_refresh(&mut self, drive: u8) {
        for e in 0..self.keys.len() {
            if self.flags[e] & (FLAG_STALE | FLAG_DELETED) == FLAG_STALE && key_drive(self.keys[e]) == Some(drive) {
                self.flags[e] |= FLAG_DELETED;
                self.live -= 1;
            }
            self.flags[e] &= !FLAG_STALE;
        }
        self.version += 1;
    }

    /// Resolves the folder that holds `entry`. Returns `None` for entries whose
    /// parent chain is broken (for example, a parent that was deleted).
    pub fn directory_path(&self, entry: u32, cache: &mut PathCache) -> Option<String> {
        if self.is_root(entry) {
            return Some(String::new());
        }
        self.path_of_key(self.parents[entry as usize], cache)
    }

    pub fn full_path(&self, entry: u32, cache: &mut PathCache) -> Option<String> {
        if self.is_root(entry) {
            return Some(format!("{}\\", self.name(entry)));
        }
        let mut path = self.directory_path(entry, cache)?;
        if !path.ends_with('\\') {
            path.push('\\');
        }
        path.push_str(self.name(entry));
        Some(path)
    }

    fn path_of_key(&self, key: u64, cache: &mut PathCache) -> Option<String> {
        if let Some(path) = cache.get(&key) {
            return path.clone();
        }
        let mut chain = [0u32; MAX_DEPTH];
        let mut depth = 0;
        let mut current = key;
        let resolved = loop {
            let Some(&entry) = self.key_map.get(&current) else { break false };
            if self.is_deleted(entry) || depth == MAX_DEPTH {
                break false;
            }
            chain[depth] = entry;
            depth += 1;
            if self.is_root(entry) {
                break true;
            }
            current = self.parents[entry as usize];
        };
        let path = if resolved {
            let mut path = String::with_capacity(depth * 16);
            for i in (0..depth).rev() {
                path.push_str(self.name(chain[i]));
                if i > 0 || depth == 1 {
                    path.push('\\');
                }
            }
            Some(path)
        } else {
            None
        };
        if cache.len() > 65536 {
            cache.clear();
        }
        cache.insert(key, path.clone());
        path
    }

    pub fn needs_ranking(&self) -> bool {
        self.unranked > 0
    }

    pub fn rank(&self, entry: u32) -> u32 {
        self.ranks[entry as usize]
    }

    /// Sorts every entry by name once, so results can be ordered by a single
    /// integer compare instead of string compares.
    pub fn rebuild_ranks(&mut self) {
        let mut order: Vec<u32> = (0..self.keys.len() as u32).collect();
        order.sort_unstable_by(|&a, &b| self.compare_names(a, b));
        for (rank, &entry) in order.iter().enumerate() {
            self.ranks[entry as usize] = rank as u32;
        }
        self.unranked = 0;
    }

    /// Computes a name order without changing the index, so it can run under
    /// a read lock. Pass the result to `apply_ranks`.
    pub fn compute_ranks(&self) -> Vec<u32> {
        let mut order: Vec<u32> = (0..self.keys.len() as u32).collect();
        order.sort_unstable_by(|&a, &b| self.compare_names(a, b));
        let mut ranks = vec![0u32; order.len()];
        for (rank, &entry) in order.iter().enumerate() {
            ranks[entry as usize] = rank as u32;
        }
        ranks
    }

    /// Entries added or renamed after `compute_ranks` ran stay unranked and are
    /// ordered by name compare until the next ranking.
    pub fn apply_ranks(&mut self, ranks: Vec<u32>, renamed_since: &[u32]) {
        let mut unranked = self.keys.len() - ranks.len();
        for (e, rank) in ranks.into_iter().enumerate() {
            self.ranks[e] = rank;
        }
        for &e in renamed_since {
            if (e as usize) < self.ranks.len() && self.ranks[e as usize] != UNRANKED {
                self.ranks[e as usize] = UNRANKED;
                unranked += 1;
            }
        }
        self.unranked = unranked;
    }

    pub fn compare_names(&self, a: u32, b: u32) -> std::cmp::Ordering {
        self.folded_name(a)
            .cmp(self.folded_name(b))
            .then_with(|| self.name(a).cmp(self.name(b)))
            .then_with(|| a.cmp(&b))
    }

    pub fn compare_by_rank(&self, a: u32, b: u32) -> std::cmp::Ordering {
        let (ra, rb) = (self.ranks[a as usize], self.ranks[b as usize]);
        if ra != UNRANKED && rb != UNRANKED {
            ra.cmp(&rb)
        } else {
            self.compare_names(a, b)
        }
    }

    pub fn wasted_ratio(&self) -> f64 {
        if self.exact.is_empty() {
            0.0
        } else {
            self.dead_bytes as f64 / self.exact.len() as f64
        }
    }

    /// Rewrites the name buffers without the names of deleted or renamed
    /// entries. Entry numbers stay the same, so open result lists stay valid.
    pub fn compact(&mut self) {
        let mut exact = Vec::with_capacity(self.exact.len() - self.dead_bytes);
        let mut folded = Vec::with_capacity(exact.capacity());
        let mut slot_offsets = Vec::with_capacity(self.keys.len());
        let mut slot_entries = Vec::with_capacity(self.keys.len());
        for e in 0..self.keys.len() {
            let (start, end) = self.slot_range(self.entry_slots[e]);
            let slot = slot_offsets.len() as u32;
            slot_offsets.push(exact.len() as u32);
            slot_entries.push(e as u32);
            exact.extend_from_slice(&self.exact[start..=end]);
            folded.extend_from_slice(&self.folded[start..=end]);
            self.entry_slots[e] = slot;
        }
        self.exact = exact;
        self.folded = folded;
        self.slot_offsets = slot_offsets;
        self.slot_entries = slot_entries;
        self.dead_bytes = 0;
        self.version += 1;
    }

    /// Maps a byte offset in the name buffers to the entry whose current name
    /// contains it, or `None` when it belongs to an outdated name.
    pub(crate) fn entry_at_offset(&self, offset: usize) -> Option<u32> {
        let slot = match self.slot_offsets.binary_search(&(offset as u32)) {
            Ok(slot) => slot,
            Err(insert) => insert - 1,
        };
        let entry = self.slot_entries[slot];
        if self.entry_slots[entry as usize] as usize != slot {
            return None;
        }
        Some(entry)
    }

    pub(crate) fn slot_start(&self, slot: usize) -> usize {
        self.slot_offsets[slot] as usize
    }

    pub(crate) fn set_counts(&mut self, live: usize, dead_bytes: usize, unranked: usize) {
        self.live = live;
        self.dead_bytes = dead_bytes;
        self.unranked = unranked;
    }
}

pub type PathCache = HashMap<u64, Option<String>, BuildHasherDefault<KeyHasher>>;

/// Builds the key for a path when the file system has no stable file ID
/// (folder scans). Case-insensitive and separator-agnostic. Bit 63 marks a
/// scan key and bits 56..60 hold the drive letter, so a whole drive can be
/// refreshed on its own.
pub fn path_key(path: &str) -> u64 {
    let trimmed = path.trim_end_matches(['\\', '/']);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for c in trimmed.chars() {
        let c = if c == '/' { '\\' } else { c };
        for u in c.to_uppercase() {
            let mut buffer = [0u16; 2];
            for unit in u.encode_utf16(&mut buffer) {
                hash ^= *unit as u64;
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    let letter = drive_index(trimmed).unwrap_or(26) as u64;
    (1 << 63) | (letter << 56) | (hash & 0x00FF_FFFF_FFFF_FFFF)
}

/// 0 for `A:`, 25 for `Z:`.
pub fn drive_index(path: &str) -> Option<u8> {
    let bytes = path.as_bytes();
    (bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic()).then(|| bytes[0].to_ascii_uppercase() - b'A')
}

/// The drive an entry key belongs to (`0` = A:), for both NTFS and scan keys.
pub fn key_drive(key: u64) -> Option<u8> {
    if key == 0 {
        None
    } else if key >> 63 == 1 {
        Some(((key >> 56) & 31) as u8)
    } else {
        Some(((key >> 58) as u8).wrapping_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Index {
        let mut index = Index::new();
        index.upsert(1, 0, "C:", true, true, UNKNOWN, UNKNOWN);
        index.upsert(2, 1, "Users", true, false, UNKNOWN, UNKNOWN);
        index.upsert(3, 2, "Report.docx", false, false, 100, 5);
        index.upsert(4, 2, "photo.JPG", false, false, 200, 6);
        index
    }

    #[test]
    fn paths_resolve() {
        let index = sample();
        let mut cache = PathCache::default();
        assert_eq!(index.full_path(0, &mut cache).unwrap(), "C:\\");
        assert_eq!(index.full_path(1, &mut cache).unwrap(), "C:\\Users");
        assert_eq!(index.full_path(2, &mut cache).unwrap(), "C:\\Users\\Report.docx");
        assert_eq!(index.directory_path(2, &mut cache).unwrap(), "C:\\Users");
    }

    #[test]
    fn rename_and_delete() {
        let mut index = sample();
        index.upsert(3, 2, "Final.docx", false, false, 1, 1);
        assert_eq!(index.name(2), "Final.docx");
        assert_eq!(index.live_count(), 4);
        index.remove_descendants(2);
        assert_eq!(index.live_count(), 2);
        index.compact();
        assert_eq!(index.name(2), "Final.docx");
        assert_eq!(index.name(3), "photo.JPG");
        assert_eq!(index.folded_name(3), b"photo.jpg");
    }

    #[test]
    fn folding_keeps_length() {
        assert_eq!(fold("ÄBC"), "äbc");
        assert_eq!(fold("İx").len(), "İx".len());
        assert_eq!(fold("سلام"), "سلام");
    }

    #[test]
    fn path_keys_ignore_case_and_trailing_separator() {
        assert_eq!(path_key("C:\\Users\\"), path_key("c:\\users"));
        assert_eq!(path_key("C:\\"), path_key("C:"));
        assert_eq!(key_drive(path_key("D:\\x")), Some(3));
        assert_eq!(key_drive(crate::core::usn::volume_key(77, 2)), Some(2));
    }

    #[test]
    fn drive_refresh() {
        let mut index = sample();
        index.begin_drive_refresh(2);
        assert_eq!(index.live_count(), 4);
        index.finish_drive_refresh(2);
        assert_eq!(index.live_count(), 4);
        let mut index = Index::new();
        let root = path_key("C:");
        index.upsert(root, 0, "C:", true, true, UNKNOWN, UNKNOWN);
        index.upsert(path_key("C:\\a"), root, "a", false, false, UNKNOWN, UNKNOWN);
        index.upsert(path_key("C:\\b"), root, "b", false, false, UNKNOWN, UNKNOWN);
        index.begin_drive_refresh(2);
        index.upsert(root, 0, "C:", true, true, UNKNOWN, UNKNOWN);
        index.upsert(path_key("C:\\a"), root, "a", false, false, UNKNOWN, UNKNOWN);
        index.finish_drive_refresh(2);
        assert_eq!(index.live_count(), 2);
    }
}
