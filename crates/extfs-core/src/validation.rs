//! Whole-image structural validation (bounds cross-checks) for the read-only
//! core.
//!
//! [`Filesystem::open`] parses the superblock and the group-descriptor table
//! but does not eagerly read every on-disk structure. This module adds a cheap,
//! `O(groups)` validation pass that cross-checks *addresses* (the values the
//! parser will later dereference) for sanity against the device length and the
//! superblock's own geometry — without reading any inode, bitmap or block
//! contents.
//!
//! The point is defense-in-depth at the smallest possible cost: a single
//! corrupt on-disk pointer (e.g. a group's `inode_table` pointing at a huge
//! block number, or a superblock `blocks_count` inconsistent with
//! `inodes_count`) is caught at open time with a [`ExtfsError::Corrupt`] error
//! instead of surfacing later as a confusing I/O error or resource blow-up.
//! Valid images are never rejected.

use crate::block::Block;
use crate::error::{ExtfsError, ExtfsResult};
use crate::groups::{GroupDescriptor, GroupTable};
use crate::superblock::Superblock;

/// Validate the addresses encoded in `sb` and `gdt` against the device length
/// and cross-check the superblock's own geometry for internal consistency.
///
/// Runs in `O(groups)`; it does not read a single inode/bitmap/block.
/// Bails on the *first* violation with `ExtfsError::Corrupt` naming the
/// offending field (and group, for per-group fields).
pub fn validate<B: Block>(dev: &B, sb: &Superblock, gdt: &GroupTable) -> ExtfsResult<()> {
    let dev_len = dev.len();
    let block_size = u64::from(sb.block_size);

    // ---- Superblock geometry consistency ----------------------------------
    if block_size == 0 {
        return Err(ExtfsError::Corrupt("block_size is zero".into()));
    }
    if sb.blocks_per_group == 0 {
        return Err(ExtfsError::Corrupt("blocks_per_group is zero".into()));
    }
    // The first data block is a block *number*; it must not exceed the total
    // block count (otherwise the filesystem is larger-in-claim than it is).
    if u64::from(sb.first_data_block) > sb.blocks_count {
        return Err(ExtfsError::Corrupt(format!(
            "superblock first_data_block ({}) exceeds blocks_count ({})",
            sb.first_data_block, sb.blocks_count
        )));
    }

    let groups = sb.block_groups();
    if groups == 0 {
        return Err(ExtfsError::Corrupt(
            "superblock yields zero block groups".into(),
        ));
    }
    // The GDT we actually parsed must match the geometry-derived count.
    if gdt.groups.len() as u64 != groups {
        return Err(ExtfsError::Corrupt(format!(
            "group descriptor count ({}) does not match superblock groups ({groups})",
            gdt.groups.len()
        )));
    }

    // inodes_count must be consistent with groups * inodes_per_group. Every
    // full group carries exactly inodes_per_group inodes; the last group may
    // carry fewer. So inodes_count <= groups*inodes_per_group, and (for >1
    // group) inodes_count must exceed (groups-1)*inodes_per_group.
    let per_group = u64::from(sb.inodes_per_group);
    let capped = groups.checked_mul(per_group).ok_or(ExtfsError::Corrupt(
        "groups*inodes_per_group overflow".into(),
    ))?;
    if u64::from(sb.inodes_count) > capped {
        return Err(ExtfsError::Corrupt(format!(
            "superblock inodes_count ({}) exceeds groups({groups}) * inodes_per_group ({per_group}) = {capped}",
            sb.inodes_count
        )));
    }
    if groups > 1 && u64::from(sb.inodes_count) < (groups - 1) * per_group + 1 {
        return Err(ExtfsError::Corrupt(format!(
            "superblock inodes_count ({}) is too small for groups({groups}) * inodes_per_group ({per_group})",
            sb.inodes_count
        )));
    }

    // ---- Per-group descriptor address bounds ------------------------------
    let inodes_bytes = u64::from(sb.inodes_per_group) * u64::from(sb.inode_size);
    for d in &gdt.groups {
        check_address(dev_len, block_size, d, d.inode_table, "inode_table")?;
        check_address(dev_len, block_size, d, d.inode_bitmap, "inode_bitmap")?;
        check_address(dev_len, block_size, d, d.block_bitmap, "block_bitmap")?;
        // The inode table occupies inodes_per_group * inode_size bytes.
        check_byte_range(
            dev_len,
            block_size,
            d,
            d.inode_table,
            inodes_bytes,
            "inode_table",
        )?;
        // A block bitmap occupies one full block (block_size bytes).
        check_byte_range(
            dev_len,
            block_size,
            d,
            d.block_bitmap,
            block_size,
            "block_bitmap",
        )?;
    }
    Ok(())
}

/// A raw block number must be non-zero and, multiplied by block_size, lie
/// strictly within the device (i.e. there is at least one addressable byte).
fn check_address(
    dev_len: u64,
    block_size: u64,
    d: &GroupDescriptor,
    block: u64,
    field: &str,
) -> ExtfsResult<()> {
    if block == 0 {
        return Err(ExtfsError::Corrupt(format!(
            "group {} {field} block number is zero",
            d.group
        )));
    }
    let start = block
        .checked_mul(block_size)
        .ok_or(ExtfsError::Corrupt(format!(
            "group {} {field} block {block} overflows byte offset",
            d.group
        )))?;
    if start >= dev_len {
        return Err(ExtfsError::Corrupt(format!(
            "group {} {field} at byte {start} is beyond device length {dev_len}",
            d.group
        )));
    }
    Ok(())
}

/// A byte range starting at `block * block_size` and extending `len` bytes
/// must fit entirely within the device.
fn check_byte_range(
    dev_len: u64,
    block_size: u64,
    d: &GroupDescriptor,
    block: u64,
    len: u64,
    field: &str,
) -> ExtfsResult<()> {
    let start = block
        .checked_mul(block_size)
        .ok_or(ExtfsError::Corrupt(format!(
            "group {} {field} block {block} overflows byte offset",
            d.group
        )))?;
    let end = start.checked_add(len).ok_or(ExtfsError::Corrupt(format!(
        "group {} {field} byte range overflows",
        d.group
    )))?;
    if end > dev_len {
        return Err(ExtfsError::Corrupt(format!(
            "group {} {field} byte range [{start}, {end}) exceeds device length {dev_len}",
            d.group
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::testdev;
    use crate::groups::GroupDescriptor;

    fn sb() -> Superblock {
        // Minimal valid-ish geometry (block_size 1024, 4 groups).
        Superblock {
            inodes_count: 4 * 8192,
            blocks_count: 100_000,
            free_blocks_count: 0,
            free_inodes_count: 0,
            first_data_block: 1,
            block_size: 1024,
            blocks_per_group: 32768,
            inodes_per_group: 8192,
            first_ino: 11,
            inode_size: 128,
            state: 1,
            rev_level: 1,
            desc_size: 32,
            log_groups_per_flex: 0,
            feature_compat: 0,
            feature_incompat: 0,
            feature_ro_compat: 0,
        }
    }

    fn gdt() -> GroupTable {
        let mk = |g: u64| GroupDescriptor {
            group: g,
            block_bitmap: 100,
            inode_bitmap: 200,
            inode_table: 300,
            free_blocks_count: 0,
            free_inodes_count: 0,
            used_dirs_count: 0,
            flags: 0,
            block_bitmap_csum: 0,
            inode_bitmap_csum: 0,
            itable_unused: 0,
            checksum: 0,
        };
        GroupTable {
            groups: vec![mk(0), mk(1), mk(2), mk(3)],
            desc_size: 32,
        }
    }

    #[test]
    fn valid_geometry_passes() {
        // inode table at block 300, 8192 inodes * 128 B = 1 MiB; device is 200 MiB.
        let dev = testdev(&vec![0u8; 200 * 1024 * 1024]);
        let (s, g) = (sb(), gdt());
        assert!(validate(&dev, &s, &g).is_ok());
    }

    #[test]
    fn first_violation_reported_with_field() {
        let dev = testdev(&vec![0u8; 200 * 1024 * 1024]);
        let mut g = gdt();
        g.groups[2].inode_table = 0;
        let err = validate(&dev, &sb(), &g).unwrap_err();
        match err {
            ExtfsError::Corrupt(msg) => {
                assert!(msg.contains("group 2") && msg.contains("inode_table"))
            }
            other => panic!("expected Corrupt, got {other:?}"),
        }
    }

    #[test]
    fn huge_inode_table_block_rejected() {
        let dev = testdev(&vec![0u8; 200 * 1024 * 1024]);
        let mut g = gdt();
        g.groups[1].inode_table = u32::MAX as u64;
        assert!(matches!(
            validate(&dev, &sb(), &g),
            Err(ExtfsError::Corrupt(_))
        ));
    }

    #[test]
    fn blocks_count_less_than_first_data_block_rejected() {
        let dev = testdev(&vec![0u8; 200 * 1024 * 1024]);
        let mut s = sb();
        s.blocks_count = 0; // < first_data_block(1), and -> zero groups
        assert!(matches!(
            validate(&dev, &s, &gdt()),
            Err(ExtfsError::Corrupt(_))
        ));
    }

    #[test]
    fn inodes_count_exceeding_capacity_rejected() {
        let dev = testdev(&vec![0u8; 200 * 1024 * 1024]);
        let mut s = sb();
        s.inodes_count = 4 * 8192 + 1; // > groups*inodes_per_group
        assert!(matches!(
            validate(&dev, &s, &gdt()),
            Err(ExtfsError::Corrupt(_))
        ));
    }
}
