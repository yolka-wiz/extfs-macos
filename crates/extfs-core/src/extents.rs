//! Extent tree parsing (ext4 extents feature).
//!
//! An inode using extents stores an extent tree root in its 60-byte `i_block`
//! array. The root holds an [`ExtentHeader`] followed by up to `eh_max` entries:
//! either leaf extents (depth 0) or index nodes (depth > 0) pointing at deeper
//! blocks. We walk the tree to map a logical file block to a physical block.
//!
//! Invariants: validate the magic, bound the depth (ext4 caps at 5 levels; we
//! allow a generous margin but reject absurd depths), ensure indices/entries
//! stay within the block, and treat `ee_len & UNWRITTEN` as a hole (zeroes).
//! A malformed or looping tree is a deterministic error, never a hang.

use crate::block::Block;
use crate::bytes::{u16le, u32le};
use crate::error::{ExtfsError, ExtfsResult};

pub const EXT_HEADER_MAGIC: u16 = 0xF30A;
pub const EXTENT_FL_UNWRITTEN: u16 = 0x8000;
pub const MAX_DEPTH: u32 = 5;

/// Parsed extent-tree header.
#[derive(Debug, Clone, Copy)]
struct ExtentHeader {
    magic: u16,
    entries: u16,
    #[allow(dead_code)]
    max: u16,
    depth: u16,
}

const HEADER_LEN: usize = 12;
const ENTRY_LEN: usize = 12; // both leaf extent and index entries are 12 bytes

/// Map logical block `lblock` to `Some(physical_block)` via the extent tree, or
/// `None` for a hole / unwritten extent (the caller supplies zeroes).
///
/// `root` is the 60-byte i_block array containing the extent root header.
pub fn map_block<B: Block>(
    dev: &B,
    root: &[u8; 60],
    block_size: u64,
    lblock: u64,
) -> ExtfsResult<Option<u64>> {
    let hdr = parse_header(&root[..HEADER_LEN])?;
    if hdr.magic != EXT_HEADER_MAGIC {
        return Err(ExtfsError::Corrupt("bad extent header magic".into()));
    }
    if hdr.depth as u32 > MAX_DEPTH {
        return Err(ExtfsError::Corrupt(format!(
            "extent depth {} exceeds limit",
            hdr.depth
        )));
    }
    walk(dev, root, block_size, lblock, hdr)
}

fn parse_header(raw: &[u8]) -> ExtfsResult<ExtentHeader> {
    let magic = u16le(raw, 0)?;
    let entries = u16le(raw, 2)?;
    let max = u16le(raw, 4)?;
    let depth = u16le(raw, 6)?;
    Ok(ExtentHeader {
        magic,
        entries,
        max,
        depth,
    })
}

/// Walk the tree starting from a block buffer `buf` containing a header + entries.
fn walk<B: Block>(
    dev: &B,
    buf: &[u8],
    block_size: u64,
    lblock: u64,
    hdr: ExtentHeader,
) -> ExtfsResult<Option<u64>> {
    let entries = usize::from(hdr.entries);
    if entries == 0 {
        return Ok(None);
    }
    let depth = hdr.depth;

    if depth == 0 {
        // Leaf: scan extents for the one covering lblock.
        for i in 0..entries {
            let off = HEADER_LEN + i * ENTRY_LEN;
            if off + ENTRY_LEN > buf.len() {
                return Err(ExtfsError::Corrupt("extent entry out of bounds".into()));
            }
            let ee = &buf[off..off + ENTRY_LEN];
            let ee_block = u32le(ee, 0)?;
            let ee_len_raw = u16le(ee, 4)?;
            let ee_len = ee_len_raw & !EXTENT_FL_UNWRITTEN;
            let unwritten = ee_len_raw & EXTENT_FL_UNWRITTEN != 0;
            let ee_start_lo = u32le(ee, 8)?;
            let ee_start_hi = u16le(ee, 6)?;
            let ee_start = (u64::from(ee_start_hi) << 32) | u64::from(ee_start_lo);

            let first = u64::from(ee_block);
            let last = first
                .checked_add(u64::from(ee_len))
                .ok_or(ExtfsError::Overflow)?;
            if lblock >= first && lblock < last {
                if unwritten {
                    return Ok(None); // unwritten => zero-filled hole
                }
                let delta = lblock - first;
                return ee_start
                    .checked_add(delta)
                    .map(Some)
                    .ok_or(ExtfsError::Overflow);
            }
        }
        return Ok(None);
    }

    // Index node: find the index whose range contains lblock, then recurse.
    for i in 0..entries {
        let off = HEADER_LEN + i * ENTRY_LEN;
        if off + ENTRY_LEN > buf.len() {
            return Err(ExtfsError::Corrupt("extent index out of bounds".into()));
        }
        let ei = &buf[off..off + ENTRY_LEN];
        let ei_block = u32le(ei, 0)?;
        let ei_leaf_lo = u32le(ei, 4)?;
        let ei_leaf_hi = u16le(ei, 8)?;
        let child = (u64::from(ei_leaf_hi) << 32) | u64::from(ei_leaf_lo);

        // The index entry covers [ei_block, next_ei_block). Determine next.
        let first = u64::from(ei_block);
        let mut last = u64::MAX;
        // Peek the next index's ei_block as the upper bound if available.
        if i + 1 < entries {
            let noff = off + ENTRY_LEN;
            if noff + ENTRY_LEN <= buf.len() {
                last = u64::from(u32le(&buf[noff..noff + ENTRY_LEN], 0)?);
            }
        }
        if lblock >= first && lblock < last {
            // Read the child block and continue.
            if child == 0 {
                return Ok(None);
            }
            let child_off = child.checked_mul(block_size).ok_or(ExtfsError::Overflow)?;
            let mut cbuf = vec![0u8; block_size as usize];
            dev.read_exact_at(child_off, &mut cbuf)
                .map_err(|_| ExtfsError::Io)?;
            let chdr = parse_header(&cbuf[..HEADER_LEN])?;
            if chdr.magic != EXT_HEADER_MAGIC {
                return Err(ExtfsError::Corrupt(
                    "bad child extent header magic".into(),
                ));
            }
            if chdr.depth as u32 + 1 != depth as u32 {
                return Err(ExtfsError::Corrupt(
                    "extent depth mismatch between levels".into(),
                ));
            }
            return walk(dev, &cbuf, block_size, lblock, chdr);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::testdev;

    fn leaf_root(extents: &[(u32, u16, u32)]) -> [u8; 60] {
        let mut root = [0u8; 60];
        root[0..2].copy_from_slice(&EXT_HEADER_MAGIC.to_le_bytes());
        root[2..4].copy_from_slice(&(extents.len() as u16).to_le_bytes());
        root[4..6].copy_from_slice(&4u16.to_le_bytes()); // eh_max
        root[6..8].copy_from_slice(&0u16.to_le_bytes()); // depth 0
        for (i, (blk, len, start)) in extents.iter().enumerate() {
            let off = HEADER_LEN + i * ENTRY_LEN;
            root[off..off + 4].copy_from_slice(&blk.to_le_bytes());
            root[off + 4..off + 6].copy_from_slice(&len.to_le_bytes());
            root[off + 6..off + 8].copy_from_slice(&0u16.to_le_bytes());
            root[off + 8..off + 12].copy_from_slice(&start.to_le_bytes());
        }
        root
    }

    #[test]
    fn direct_leaf_extent() {
        let root = leaf_root(&[(0, 8, 100)]);
        let dev = testdev(&[0u8; 1024]);
        assert_eq!(map_block(&dev, &root, 1024, 0).unwrap(), Some(100));
        assert_eq!(map_block(&dev, &root, 1024, 3).unwrap(), Some(103));
        // outside the extent => hole
        assert_eq!(map_block(&dev, &root, 1024, 8).unwrap(), None);
    }

    #[test]
    fn unwritten_extent_is_hole() {
        let mut root = leaf_root(&[(0, 8, 200)]);
        // set unwritten bit on len
        root[HEADER_LEN + 4..HEADER_LEN + 6].copy_from_slice(&(8u16 | EXTENT_FL_UNWRITTEN).to_le_bytes());
        let dev = testdev(&[0u8; 1024]);
        assert_eq!(map_block(&dev, &root, 1024, 2).unwrap(), None);
    }

    #[test]
    fn bad_magic_rejected() {
        let mut root = [0u8; 60];
        root[0..2].copy_from_slice(&0x1234u16.to_le_bytes()); // not EXT_HEADER_MAGIC
        root[2..4].copy_from_slice(&1u16.to_le_bytes());
        let dev = testdev(&[0u8; 1024]);
        assert!(matches!(
            map_block(&dev, &root, 1024, 0),
            Err(ExtfsError::Corrupt(_))
        ));
    }

    #[test]
    fn depth_too_big_rejected() {
        let mut root = leaf_root(&[]);
        root[6..8].copy_from_slice(&99u16.to_le_bytes());
        let dev = testdev(&[0u8; 1024]);
        assert!(matches!(
            map_block(&dev, &root, 1024, 0),
            Err(ExtfsError::Corrupt(_))
        ));
    }

    #[test]
    fn index_node_traversal() {
        // Root is an index (depth 1) with one child block at physical block 50.
        let mut root = [0u8; 60];
        root[0..2].copy_from_slice(&EXT_HEADER_MAGIC.to_le_bytes());
        root[2..4].copy_from_slice(&1u16.to_le_bytes()); // entries
        root[4..6].copy_from_slice(&4u16.to_le_bytes());
        root[6..8].copy_from_slice(&1u16.to_le_bytes()); // depth 1
        root[HEADER_LEN..HEADER_LEN + 4].copy_from_slice(&0u32.to_le_bytes()); // ei_block 0
        root[HEADER_LEN + 4..HEADER_LEN + 8].copy_from_slice(&50u32.to_le_bytes()); // leaf_lo
        root[HEADER_LEN + 8..HEADER_LEN + 10].copy_from_slice(&0u16.to_le_bytes()); // leaf_hi

        // Child block 50 contains a leaf header with one extent [0..4)->(300).
        let mut img = vec![0u8; (50 + 1) * 1024];
        let base = 50 * 1024;
        img[base..base + 2].copy_from_slice(&EXT_HEADER_MAGIC.to_le_bytes());
        img[base + 2..base + 4].copy_from_slice(&1u16.to_le_bytes()); // entries
        img[base + 4..base + 6].copy_from_slice(&4u16.to_le_bytes());
        img[base + 6..base + 8].copy_from_slice(&0u16.to_le_bytes()); // depth 0
        img[base + HEADER_LEN..base + HEADER_LEN + 4].copy_from_slice(&0u32.to_le_bytes()); // block 0
        img[base + HEADER_LEN + 4..base + HEADER_LEN + 6].copy_from_slice(&4u16.to_le_bytes()); // len 4
        img[base + HEADER_LEN + 8..base + HEADER_LEN + 12].copy_from_slice(&300u32.to_le_bytes()); // start

        let dev = testdev(&img);
        assert_eq!(map_block(&dev, &root, 1024, 0).unwrap(), Some(300));
        assert_eq!(map_block(&dev, &root, 1024, 3).unwrap(), Some(303));
        assert_eq!(map_block(&dev, &root, 1024, 5).unwrap(), None);
    }
}
