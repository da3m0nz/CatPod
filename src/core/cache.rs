use super::index::Index;
use std::io::{self, Read, Write};
use std::sync::atomic::AtomicI64;

const MAGIC: &[u8; 4] = b"CPIX";
const FORMAT: u32 = 2;

/// Where each NTFS volume's change journal was when the cache was written, so
/// the next start only replays what changed instead of re-reading the volume.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeState {
    pub drive: String,
    pub slot: u8,
    pub journal_id: u64,
    pub next_usn: i64,
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_bytes<T: Copy>(out: &mut Vec<u8>, values: &[T]) {
    let bytes = unsafe { std::slice::from_raw_parts(values.as_ptr() as *const u8, std::mem::size_of_val(values)) };
    put_u64(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// Writes the live entries of the index. Deleted entries and outdated names
/// are dropped, so a loaded cache starts compact.
pub fn save(index: &Index, volumes: &[VolumeState], writer: &mut impl Write) -> io::Result<()> {
    let live: Vec<u32> = (0..index.len() as u32).filter(|&e| !index.is_deleted(e)).collect();
    let mut exact = Vec::with_capacity(index.exact.len());
    let mut folded = Vec::with_capacity(index.exact.len());
    let mut offsets = Vec::with_capacity(live.len());
    let mut keys = Vec::with_capacity(live.len());
    let mut parents = Vec::with_capacity(live.len());
    let mut flags = Vec::with_capacity(live.len());
    let mut sizes = Vec::with_capacity(live.len());
    let mut times = Vec::with_capacity(live.len());
    let mut ranks = Vec::with_capacity(live.len());
    for &e in &live {
        offsets.push(exact.len() as u32);
        exact.extend_from_slice(index.name(e).as_bytes());
        exact.push(0);
        folded.extend_from_slice(index.folded_name(e));
        folded.push(0);
        keys.push(index.key(e));
        parents.push(index.parent_key(e));
        flags.push(index.flags[e as usize]);
        sizes.push(index.size(e));
        times.push(index.modified(e));
        ranks.push(index.rank(e));
    }
    let mut out = Vec::with_capacity(exact.len() * 2 + live.len() * 45 + 256);
    out.extend_from_slice(MAGIC);
    put_u32(&mut out, FORMAT);
    put_u32(&mut out, volumes.len() as u32);
    for volume in volumes {
        put_u32(&mut out, volume.drive.len() as u32);
        out.extend_from_slice(volume.drive.as_bytes());
        out.push(volume.slot);
        put_u64(&mut out, volume.journal_id);
        put_u64(&mut out, volume.next_usn as u64);
    }
    put_u64(&mut out, live.len() as u64);
    put_bytes(&mut out, &exact);
    put_bytes(&mut out, &folded);
    put_bytes(&mut out, &offsets);
    put_bytes(&mut out, &keys);
    put_bytes(&mut out, &parents);
    put_bytes(&mut out, &flags);
    put_bytes(&mut out, &sizes);
    put_bytes(&mut out, &times);
    put_bytes(&mut out, &ranks);
    writer.write_all(&out)
}

struct Reader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> io::Result<&'a [u8]> {
        let end = self.position.checked_add(count).filter(|&end| end <= self.data.len());
        let end = end.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "truncated index cache"))?;
        let slice = &self.data[self.position..end];
        self.position = end;
        Ok(slice)
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn array<T: Copy + Default>(&mut self, expected: Option<usize>) -> io::Result<Vec<T>> {
        let bytes = self.u64()? as usize;
        let size = std::mem::size_of::<T>();
        if bytes % size != 0 || expected.is_some_and(|n| n * size != bytes) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "bad index cache array"));
        }
        let raw = self.take(bytes)?;
        let mut values = vec![T::default(); bytes / size];
        unsafe { std::ptr::copy_nonoverlapping(raw.as_ptr(), values.as_mut_ptr() as *mut u8, bytes) };
        Ok(values)
    }
}

pub fn load(reader: &mut impl Read) -> io::Result<(Index, Vec<VolumeState>)> {
    let mut data = Vec::new();
    reader.read_to_end(&mut data)?;
    let mut r = Reader { data: &data, position: 0 };
    if r.take(4)? != MAGIC || r.u32()? != FORMAT {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "unknown index cache format"));
    }
    let volume_count = r.u32()?;
    let mut volumes = Vec::new();
    for _ in 0..volume_count {
        let length = r.u32()? as usize;
        let drive = String::from_utf8(r.take(length)?.to_vec()).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad drive"))?;
        let slot = r.take(1)?[0];
        let journal_id = r.u64()?;
        let next_usn = r.u64()? as i64;
        volumes.push(VolumeState { drive, slot, journal_id, next_usn });
    }
    let count = r.u64()? as usize;
    let exact: Vec<u8> = r.array(None)?;
    let folded: Vec<u8> = r.array(Some(exact.len()))?;
    let offsets: Vec<u32> = r.array(Some(count))?;
    let keys: Vec<u64> = r.array(Some(count))?;
    let parents: Vec<u64> = r.array(Some(count))?;
    let flags: Vec<u8> = r.array(Some(count))?;
    let sizes: Vec<i64> = r.array(Some(count))?;
    let times: Vec<i64> = r.array(Some(count))?;
    let ranks: Vec<u32> = r.array(Some(count))?;
    if std::str::from_utf8(&exact).is_err() || offsets.windows(2).any(|w| w[0] >= w[1]) || offsets.last().is_some_and(|&o| o as usize >= exact.len()) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "corrupt index cache"));
    }
    let mut index = Index::new();
    index.key_map.reserve(count);
    for (e, &key) in keys.iter().enumerate() {
        index.key_map.insert(key, e as u32);
    }
    let unranked = ranks.iter().filter(|&&r| r == u32::MAX).count();
    index.exact = exact;
    index.folded = folded;
    index.slot_offsets = offsets;
    index.slot_entries = (0..count as u32).collect();
    index.entry_slots = (0..count as u32).collect();
    index.keys = keys;
    index.parents = parents;
    index.flags = flags;
    index.sizes = sizes.into_iter().map(AtomicI64::new).collect();
    index.times = times.into_iter().map(AtomicI64::new).collect();
    index.ranks = ranks;
    index.set_counts(count, 0, unranked);
    Ok((index, volumes))
}

#[cfg(test)]
mod tests {
    use crate::core::index::UNKNOWN;
    use super::*;

    #[test]
    fn roundtrip() {
        let mut index = Index::new();
        index.upsert(1, 0, "C:", true, true, UNKNOWN, UNKNOWN);
        index.upsert(2, 1, "سند.txt", false, false, 10, 20);
        index.upsert(3, 1, "gone", false, false, 1, 1);
        index.remove(3);
        index.rebuild_ranks();
        let volumes = vec![VolumeState { drive: "C:".into(), slot: 0, journal_id: 7, next_usn: 99 }];
        let mut bytes = Vec::new();
        save(&index, &volumes, &mut bytes).unwrap();
        let (loaded, loaded_volumes) = load(&mut bytes.as_slice()).unwrap();
        assert_eq!(loaded_volumes, volumes);
        assert_eq!(loaded.live_count(), 2);
        assert_eq!(loaded.name(1), "سند.txt");
        assert_eq!(loaded.size(1), 10);
        assert_eq!(loaded.find(2), Some(1));
        assert!(load(&mut &bytes[..bytes.len() - 3]).is_err());
    }
}
