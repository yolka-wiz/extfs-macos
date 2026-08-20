//! Block-group descriptor table parsing.
//!
//! Each block group has a descriptor describing where its block bitmap, inode
//! bitmap, and inode table live, plus free counts and checksum fields. With the
//! `64bit` or `metadata_csum` features the descriptors are 64 bytes instead of
//! 32, and the bitmap/inode-table base fields widen to 64-bit. We must pick the
//! correct layout or we will compute wrong disk addresses.

use crate::block::Block;
use crate::bytes::{u16le, u32le};
use crate::error::{ExtfsError, ExtfsResult};
use crate::superblock::Superblock;

/// The group-descriptor table begins in the block immediately following the
/// block holding the primary superblock: byte offset `(first_data_block + 1) *
/// block_size`. For a 1 KiB-block fs `first_data_block == 1` so the GDT starts
/// at byte 2048 (block 2); for larger blocks `first_data_block == 0` and the
/// GDT starts at `block_size` (e.g. byte 4096 at block 1), sharing block 0 with
/// the superblock. Empirically verified against `mke2fs` for 1024/2048/4096.
fn gdt_offset(sb: &Superblock) -> u64 {
    (u64::from(sb.first_data_block) + 1) * u64::from(sb.block_size)
}

/// One parsed group descriptor (normalized to 64-bit bases internally).
#[derive(Debug, Clone)]
pub struct GroupDescriptor {
    pub group: u64,
    pub block_bitmap: u64,
    pub inode_bitmap: u64,
    pub inode_table: u64,
    pub free_blocks_count: u64,
    pub free_inodes_count: u32,
    pub used_dirs_count: u32,
    pub flags: u16,
    pub block_bitmap_csum: u16,
    pub inode_bitmap_csum: u16,
    pub itable_unused: u16,
    pub checksum: u16,
}

/// The full descriptor table.
#[derive(Debug, Clone)]
pub struct GroupTable {
    pub groups: Vec<GroupDescriptor>,
    pub desc_size: u16,
}

impl GroupTable {
    /// Read and parse every group descriptor from the device.
    pub fn read<B: Block>(dev: &B, sb: &Superblock) -> ExtfsResult<Self> {
        let n = sb.block_groups();
        let desc_size = sb.desc_size.max(sb_descriptor_size(sb));
        if !(32..=64).contains(&desc_size) {
            return Err(ExtfsError::Corrupt(format!(
                "invalid descriptor size {desc_size}"
            )));
        }
        let total = n
            .checked_mul(u64::from(desc_size))
            .ok_or(ExtfsError::Overflow)?;
        if total > 16 * 1024 * 1024 {
            return Err(ExtfsError::Corrupt(
                "descriptor table implausibly large".into(),
            ));
        }
        let mut buf = vec![0u8; total as usize];
        dev.read_exact_at(gdt_offset(sb), &mut buf)
            .map_err(|_| ExtfsError::Io)?;

        let mut groups = Vec::with_capacity(n as usize);
        for g in 0..n {
            let base = (g as usize) * (desc_size as usize);
            let raw = &buf[base..base + desc_size as usize];
            let d = parse_one(raw, desc_size, g)?;
            groups.push(d);
        }
        Ok(Self { groups, desc_size })
    }

    pub fn get(&self, group: u64) -> ExtfsResult<&GroupDescriptor> {
        self.groups
            .get(group as usize)
            .ok_or(ExtfsError::Corrupt("group index out of range".into()))
    }
}

fn sb_descriptor_size(sb: &Superblock) -> u16 {
    if sb.descriptors_wide() {
        64
    } else {
        32
    }
}

fn parse_one(raw: &[u8], desc_size: u16, group: u64) -> ExtfsResult<GroupDescriptor> {
    let wide = desc_size >= 64;
    let block_bitmap_lo = u32le(raw, 0)?;
    let inode_bitmap_lo = u32le(raw, 4)?;
    let inode_table_lo = u32le(raw, 8)?;
    let free_blocks_lo = u16le(raw, 12)?;
    let free_inodes_lo = u16le(raw, 14)?;
    let used_dirs_lo = u16le(raw, 16)?;
    let flags = u16le(raw, 18)?;
    let block_bitmap_csum = u16le(raw, 24)?;
    let inode_bitmap_csum = u16le(raw, 26)?;
    let itable_unused = u16le(raw, 28)?;
    let checksum = u16le(raw, 30)?;

    let block_bitmap_hi = if wide { u32le(raw, 32)? } else { 0 };
    let inode_bitmap_hi = if wide { u32le(raw, 36)? } else { 0 };
    let inode_table_hi = if wide { u32le(raw, 40)? } else { 0 };
    let free_blocks_hi = if wide { u16le(raw, 44)? } else { 0 };
    let free_inodes_hi = if wide { u16le(raw, 46)? } else { 0 };
    let used_dirs_hi = if wide { u16le(raw, 48)? } else { 0 };

    Ok(GroupDescriptor {
        group,
        block_bitmap: (u64::from(block_bitmap_hi) << 32) | u64::from(block_bitmap_lo),
        inode_bitmap: (u64::from(inode_bitmap_hi) << 32) | u64::from(inode_bitmap_lo),
        inode_table: (u64::from(inode_table_hi) << 32) | u64::from(inode_table_lo),
        free_blocks_count: (u64::from(free_blocks_hi) << 16) | u64::from(free_blocks_lo),
        free_inodes_count: (u32::from(free_inodes_hi) << 16) | u32::from(free_inodes_lo),
        used_dirs_count: (u32::from(used_dirs_hi) << 16) | u32::from(used_dirs_lo),
        flags,
        block_bitmap_csum,
        inode_bitmap_csum,
        itable_unused,
        checksum,
    })
}

/// Compute the block group for a 1-based inode number.
pub fn group_of_inode(ino: u64, inodes_per_group: u32) -> u64 {
    (ino - 1) / u64::from(inodes_per_group)
}

/// Compute the 0-based index of an inode within its group (inode-size units).
pub fn inode_index_in_group(ino: u64, inodes_per_group: u32) -> u64 {
    (ino - 1) % u64::from(inodes_per_group)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::read_slice;
    use crate::superblock::read_superblock;

    #[test]
    fn group_of_inode_math() {
        assert_eq!(group_of_inode(2, 8192), 0);
        assert_eq!(group_of_inode(8193, 8192), 1);
        assert_eq!(inode_index_in_group(2, 8192), 1);
        assert_eq!(inode_index_in_group(8193, 8192), 0);
    }

    #[test]
    fn wide_vs_narrow_offset() {
        // In a wide descriptor, the inode_table base is split into lo (offset
        // 8) and hi (offset 40); in a narrow one only lo (offset 8) exists.
        let mut raw_wide = [0u8; 64];
        raw_wide[8..12].copy_from_slice(&0x55667788u32.to_le_bytes());
        raw_wide[40..44].copy_from_slice(&0x11223344u32.to_le_bytes());
        let d = parse_one(&raw_wide, 64, 0).unwrap();
        assert_eq!(d.inode_table, 0x11223344_55667788);

        let mut raw_narrow = [0u8; 32];
        raw_narrow[8..12].copy_from_slice(&0x55667788u32.to_le_bytes());
        let d2 = parse_one(&raw_narrow, 32, 0).unwrap();
        assert_eq!(d2.inode_table, 0x55667788);
    }

    #[test]
    fn end_to_end_superblock_and_gdt_from_image() {
        // Build a real tiny ext4 image in memory and parse superblock + GDT.
        // We rely on mke2fs being available; skip silently if not.
        let img = make_image(8 * 1024 * 1024);
        let img = match img {
            Some(v) => v,
            None => return, // mke2fs unavailable in pure test env
        };
        let dev = crate::block::testdev(&img);
        let sb = read_superblock(&dev).unwrap();
        let gdt = GroupTable::read(&dev, &sb).unwrap();
        assert!(!gdt.groups.is_empty());
        // Inode table of group 0 must be a sane block number.
        let g0 = &gdt.groups[0];
        assert!(g0.inode_table >= 1);
        // Ensure slice helper works for reading.
        let _ = read_slice(&dev, 0, 1).unwrap();
    }

    // Test helper: create a minimal ext4 image via mke2fs, or None if the tool
    // is missing (so CI without e2fsprogs doesn't fail the unit test).
    fn make_image(nbytes: u64) -> Option<Vec<u8>> {
        use std::process::Command;
        let out = Command::new("sh")
            .arg("-c")
            .arg(format!(
                "command -v mke2fs >/dev/null && dd if=/dev/zero bs=1 count=0 seek={nbytes} of=/tmp/extfs_gdt_test.img 2>/dev/null && mke2fs -q -t ext4 -F /tmp/extfs_gdt_test.img >/dev/null 2>&1 && cat /tmp/extfs_gdt_test.img"
            ))
            .output()
            .ok()?;
        if out.status.success() {
            Some(out.stdout)
        } else {
            None
        }
    }
}
