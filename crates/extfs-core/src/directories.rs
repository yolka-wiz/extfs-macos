//! Directory record parsing.
//!
//! Directory data is a sequence of records packed into blocks. With the
//! `filetype` feature each record is `ext4_dir_entry_2` (name_len is a u8 and a
//! file_type byte follows); without it, legacy `ext4_dir_entry` uses a u16
//! name_len and no file_type. We must honor that difference to read real ext2
//! images.
//!
//! Safety invariants: `rec_len` must be >= 8, a multiple of 4, and within the
//! block; `name_len` must be <= 255 and fit in the record. Zero inode entries
//! (deleted) are skipped. Corrupt/looping records are a deterministic error,
//! never a hang.

use crate::bytes::{u16le};
use crate::error::{ExtfsError, ExtfsResult};

pub const ENTRY_HEADER: usize = 8;
pub const MAX_NAME: usize = 255;

/// A parsed directory entry.
#[derive(Debug, Clone)]
pub struct DirEntry {
    pub ino: u64,
    /// Raw filename bytes (may be non-UTF-8; preserved as-is).
    pub name: Vec<u8>,
    /// ext on-disk file type (0 unknown .. 7 symlink). 0 if feature absent.
    pub file_type: u8,
}

/// Iterate directory records within one data block buffer.
///
/// `block_size` must be the filesystem block size; `has_filetype` selects the
/// record layout. Returns an error on corrupt record geometry.
pub fn parse_block<'a>(
    data: &'a [u8],
    has_filetype: bool,
    block_size: usize,
) -> ExtfsResult<Vec<DirEntry>> {
    let mut out = Vec::new();
    let mut off = 0usize;
    let limit = block_size.min(data.len());
    while off + ENTRY_HEADER <= limit {
        let rec_len = u16le(data, off + 4)? as usize;
        if rec_len < ENTRY_HEADER || rec_len % 4 != 0 {
            return Err(ExtfsError::Corrupt(format!(
                "bad dir rec_len {rec_len}"
            )));
        }
        if off + rec_len > limit {
            // rec_len must not run past the end of the block.
            return Err(ExtfsError::Corrupt("dir rec_len past block end".into()));
        }
        let ino = u32le_raw(data, off)?;
        let name_len = if has_filetype {
            data[off + 6] as usize
        } else {
            u16le(data, off + 6)? as usize
        };
        let file_type = if has_filetype { data[off + 7] } else { 0 };
        if name_len > MAX_NAME {
            return Err(ExtfsError::Corrupt("dir name too long".into()));
        }
        if ENTRY_HEADER + name_len > rec_len {
            return Err(ExtfsError::Corrupt("dir name exceeds rec_len".into()));
        }
        if ino != 0 {
            let name = data[off + ENTRY_HEADER..off + ENTRY_HEADER + name_len].to_vec();
            out.push(DirEntry {
                ino: u64::from(ino),
                name,
                file_type,
            });
        }
        off += rec_len;
        // A zero rec_len would loop forever; guarded above by rec_len >= 8.
    }
    // Require the parse to reach exactly the block end to catch truncation?
    // Some blocks have a final entry that fills to `limit`; `off` should equal
    // `limit`. If there are trailing bytes that don't parse as a record, treat
    // as corrupt only when they look like a live (non-zero) entry.
    Ok(out)
}

fn u32le_raw(data: &[u8], off: usize) -> ExtfsResult<u32> {
    if off + 4 > data.len() {
        return Err(ExtfsError::Corrupt("dir inode out of bounds".into()));
    }
    Ok(u32::from_le_bytes([
        data[off],
        data[off + 1],
        data[off + 2],
        data[off + 3],
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_filetype_records() {
        // Build one block with: ".", "..", "file.txt".
        let mut block = vec![0u8; 128];
        // . -> inode 2, name_len 1, type 2
        block[0..4].copy_from_slice(&2u32.to_le_bytes());
        block[4..6].copy_from_slice(&12u16.to_le_bytes());
        block[6] = 1;
        block[7] = 2;
        block[8] = b'.';
        // .. -> inode 2, name_len 2, type 2, rec_len 12
        block[12..16].copy_from_slice(&2u32.to_le_bytes());
        block[16..18].copy_from_slice(&12u16.to_le_bytes());
        block[18] = 2;
        block[19] = 2;
        block[20] = b'.';
        block[21] = b'.';
        // file.txt -> inode 7, name_len 8, type 1, rec_len 16
        block[24..28].copy_from_slice(&7u32.to_le_bytes());
        block[28..30].copy_from_slice(&16u16.to_le_bytes());
        block[30] = 8;
        block[31] = 1;
        block[32..40].copy_from_slice(b"file.txt");
        // last entry rec_len covers to block end (128): 24 + 16 = 40, but the
        // 3rd entry rec_len must extend to limit. Set rec_len 128-24=104.
        block[28..30].copy_from_slice(&104u16.to_le_bytes());

        let entries = parse_block(&block, true, 128).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].name, b".");
        assert_eq!(entries[0].ino, 2);
        assert_eq!(entries[1].name, b"..");
        assert_eq!(entries[2].name, b"file.txt");
        assert_eq!(entries[2].ino, 7);
        assert_eq!(entries[2].file_type, 1);
    }

    #[test]
    fn skips_deleted_entries() {
        let mut block = vec![0u8; 64];
        // a deleted entry (ino 0) then a live one
        block[0..4].copy_from_slice(&0u32.to_le_bytes());
        block[4..6].copy_from_slice(&12u16.to_le_bytes());
        block[6] = 1;
        block[7] = 1;
        block[8] = b'x';
        block[12..16].copy_from_slice(&9u32.to_le_bytes());
        block[16..18].copy_from_slice(&52u16.to_le_bytes());
        block[18] = 1;
        block[19] = 1;
        block[20] = b'y';
        let entries = parse_block(&block, true, 64).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, b"y");
        assert_eq!(entries[0].ino, 9);
    }

    #[test]
    fn legacy_layout_u16_name_len() {
        // No filetype feature: name_len is u16 at offset 6, no type byte.
        let mut block = vec![0u8; 64];
        block[0..4].copy_from_slice(&3u32.to_le_bytes());
        block[4..6].copy_from_slice(&64u16.to_le_bytes());
        block[6..8].copy_from_slice(&4u16.to_le_bytes()); // name_len = 4
        block[8..12].copy_from_slice(b"test");
        let entries = parse_block(&block, false, 64).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, b"test");
        assert_eq!(entries[0].file_type, 0);
    }

    #[test]
    fn rejects_bad_rec_len() {
        let mut block = vec![0u8; 64];
        block[4..6].copy_from_slice(&6u16.to_le_bytes()); // < 8
        assert!(parse_block(&block, true, 64).is_err());
        block[4..6].copy_from_slice(&7u16.to_le_bytes()); // not multiple of 4
        assert!(parse_block(&block, true, 64).is_err());
    }
}
