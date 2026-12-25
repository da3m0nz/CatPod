//! Parsing of NTFS change journal records (`USN_RECORD_V2` and `V3`).
//! Kept free of Windows APIs so it can be tested anywhere.

pub const REASON_FILE_CREATE: u32 = 0x0000_0100;
pub const REASON_FILE_DELETE: u32 = 0x0000_0200;
pub const REASON_RENAME_OLD_NAME: u32 = 0x0000_1000;
pub const REASON_RENAME_NEW_NAME: u32 = 0x0000_2000;
const ATTRIBUTE_DIRECTORY: u32 = 0x10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub file: u64,
    pub parent: u64,
    pub reason: u32,
    pub directory: bool,
    pub name: String,
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn u64_at(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}

/// Calls `on_record` for every record in a buffer returned by
/// `FSCTL_ENUM_USN_DATA` or `FSCTL_READ_USN_JOURNAL` (after the leading 8 bytes).
pub fn parse(data: &[u8], mut on_record: impl FnMut(Record)) {
    let mut offset = 0;
    while offset + 8 <= data.len() {
        let length = u32_at(data, offset) as usize;
        if length < 8 || offset + length > data.len() {
            return;
        }
        let record = &data[offset..offset + length];
        let major = u16_at(record, 4);
        let parsed = match major {
            2 if length >= 60 => Some((u64_at(record, 8), u64_at(record, 16), 40, 52, 56)),
            // V3 uses 128-bit IDs; NTFS keeps the record number in the low half.
            3 if length >= 76 => Some((u64_at(record, 8), u64_at(record, 24), 56, 68, 72)),
            _ => None,
        };
        if let Some((file, parent, reason_at, attributes_at, name_at)) = parsed {
            let reason = u32_at(record, reason_at);
            let attributes = u32_at(record, attributes_at);
            let name_length = u16_at(record, name_at) as usize;
            let name_offset = u16_at(record, name_at + 2) as usize;
            if name_offset + name_length <= length && name_length % 2 == 0 {
                let units: Vec<u16> = record[name_offset..name_offset + name_length]
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                on_record(Record {
                    file,
                    parent,
                    reason,
                    directory: attributes & ATTRIBUTE_DIRECTORY != 0,
                    name: String::from_utf16_lossy(&units),
                });
            }
        }
        offset += length;
    }
}

/// Folds the drive letter (`0` = A:) into a file reference so keys from
/// different volumes never collide. Bit 63 stays clear (scan keys set it).
pub fn volume_key(file: u64, drive: u8) -> u64 {
    (file & 0x03FF_FFFF_FFFF_FFFF) | (((drive as u64) + 1) << 58)
}

#[cfg(test)]
pub fn build_v2(file: u64, parent: u64, reason: u32, directory: bool, name: &str) -> Vec<u8> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let length = (60 + units.len() * 2 + 7) & !7;
    let mut record = vec![0u8; length];
    record[0..4].copy_from_slice(&(length as u32).to_le_bytes());
    record[4..6].copy_from_slice(&2u16.to_le_bytes());
    record[8..16].copy_from_slice(&file.to_le_bytes());
    record[16..24].copy_from_slice(&parent.to_le_bytes());
    record[40..44].copy_from_slice(&reason.to_le_bytes());
    record[52..56].copy_from_slice(&(if directory { 0x10u32 } else { 0x20 }).to_le_bytes());
    record[56..58].copy_from_slice(&((units.len() * 2) as u16).to_le_bytes());
    record[58..60].copy_from_slice(&60u16.to_le_bytes());
    for (i, unit) in units.iter().enumerate() {
        record[60 + i * 2..62 + i * 2].copy_from_slice(&unit.to_le_bytes());
    }
    record
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v2_records() {
        let mut data = build_v2(10, 5, REASON_FILE_CREATE, false, "گزارش.pdf");
        data.extend(build_v2(11, 5, REASON_FILE_DELETE, true, "old"));
        let mut records = Vec::new();
        parse(&data, |r| records.push(r));
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].name, "گزارش.pdf");
        assert_eq!(records[0].parent, 5);
        assert!(records[1].directory);
        assert_eq!(records[1].reason, REASON_FILE_DELETE);
    }

    #[test]
    fn ignores_truncated_buffers() {
        let data = build_v2(10, 5, 0, false, "name");
        let mut count = 0;
        parse(&data[..data.len() - 4], |_| count += 1);
        assert_eq!(count, 0);
    }

    #[test]
    fn volume_keys_differ() {
        assert_ne!(volume_key(5, 0), volume_key(5, 1));
    }
}
