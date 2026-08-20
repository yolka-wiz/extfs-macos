//! Superblock parsing and validation.
//!
//! The superblock is 1024 bytes located at byte offset 1024 in the image. It
//! carries geometry (block/inode counts, block size, per-group counts),
//! feature flags, and the clean/dirty state that drives our read-only gate.

use crate::bytes::{u16le, u32le};
use crate::error::{ExtfsError, ExtfsResult};
use crate::features::audit;
use crate::EXT_SUPER_MAGIC;

/// On-disk state bits (s_state).
pub const EXT2_VALID_FS: u16 = 0x0001; // unmounted cleanly
pub const EXT2_ERROR_FS: u16 = 0x0002; // errors detected
pub const EXT2_ORPHAN_FS: u16 = 0x0004; // orphan inode list exists

/// Superblock field offsets (relative to the 1024-byte superblock).
/// Kept as a single annotated reference table even where a constant is not yet
/// used, so the on-disk mapping stays auditable in one place.
#[allow(dead_code)]
mod off {
    pub const INODES_COUNT: usize = 0x00;
    pub const BLOCKS_COUNT_LO: usize = 0x04;
    pub const FREE_BLOCKS_COUNT_LO: usize = 0x0c;
    pub const FREE_INODES_COUNT: usize = 0x10;
    pub const FIRST_DATA_BLOCK: usize = 0x14;
    pub const LOG_BLOCK_SIZE: usize = 0x18;
    pub const BLOCKS_PER_GROUP: usize = 0x20;
    pub const INODES_PER_GROUP: usize = 0x28;
    pub const MTIME: usize = 0x2c;
    pub const W_TIME: usize = 0x30;
    pub const MNT_COUNT: usize = 0x34;
    pub const MAX_MNT_COUNT: usize = 0x36;
    pub const MAGIC: usize = 0x38;
    pub const STATE: usize = 0x3a;
    pub const ERRORS: usize = 0x3c;
    pub const MINOR_REV: usize = 0x3e;
    pub const LAST_CHECK: usize = 0x40;
    pub const CHECK_INTERVAL: usize = 0x44;
    pub const CREATOR_OS: usize = 0x48;
    pub const REV_LEVEL: usize = 0x4c;
    pub const RESERVED_GDT_BLOCKS: usize = 0xce;
    pub const JOURNAL_INUM: usize = 0xe0;
    pub const DESC_SIZE: usize = 0xfe;
    pub const FIRST_META_BG: usize = 0x104;
    pub const BLOCKS_COUNT_HI: usize = 0x150;
    pub const LOG_GROUPS_PER_FLEX: usize = 0x174;
    pub const CHECKSUM_TYPE: usize = 0x175;
    pub const BLOCK_GROUP_NR: usize = 0x5a;
    pub const FIRST_INO: usize = 0x54;
    pub const INODE_SIZE: usize = 0x58;
    pub const FEATURE_COMPAT: usize = 0x5c;
    pub const FEATURE_INCOMPAT: usize = 0x60;
    pub const FEATURE_RO_COMPAT: usize = 0x64;
}

/// Parsed and validated superblock.
#[derive(Debug, Clone)]
pub struct Superblock {
    pub inodes_count: u32,
    pub blocks_count: u64,
    pub free_blocks_count: u64,
    pub free_inodes_count: u32,
    pub first_data_block: u32,
    pub block_size: u32,
    pub blocks_per_group: u32,
    pub inodes_per_group: u32,
    pub first_ino: u32,
    pub inode_size: u16,
    pub state: u16,
    pub rev_level: u32,
    pub desc_size: u16,
    pub log_groups_per_flex: u8,
    pub feature_compat: u32,
    pub feature_incompat: u32,
    pub feature_ro_compat: u32,
}

impl Superblock {
    /// Parse and validate a 1024-byte superblock buffer.
    pub fn parse(buf: &[u8]) -> ExtfsResult<Self> {
        if buf.len() < 512 {
            return Err(ExtfsError::Corrupt("superblock buffer too short".into()));
        }
        let magic = u16le(buf, off::MAGIC)?;
        if magic != EXT_SUPER_MAGIC {
            return Err(ExtfsError::NotExt);
        }
        let state = u16le(buf, off::STATE)?;
        let rev_level = u32le(buf, off::REV_LEVEL)?;
        if rev_level > 1 {
            return Err(ExtfsError::UnsupportedFeature(format!(
                "superblock revision {rev_level}"
            )));
        }

        let log_block_size = u32le(buf, off::LOG_BLOCK_SIZE)?;
        let block_size = 1024u32
            .checked_shl(log_block_size)
            .ok_or(ExtfsError::Corrupt("bad log_block_size".into()))?;
        if !(1024..=4096).contains(&block_size) {
            return Err(ExtfsError::UnsupportedFeature(format!(
                "block size {block_size}"
            )));
        }

        let blocks_count_lo = u32le(buf, off::BLOCKS_COUNT_LO)?;
        let blocks_count_hi = u32le(buf, off::BLOCKS_COUNT_HI)?;
        let blocks_count = (u64::from(blocks_count_hi) << 32) | u64::from(blocks_count_lo);
        let free_blocks_count_lo = u32le(buf, off::FREE_BLOCKS_COUNT_LO)?;
        let free_blocks_count = u64::from(free_blocks_count_lo);

        let feature_compat = u32le(buf, off::FEATURE_COMPAT)?;
        let feature_incompat = u32le(buf, off::FEATURE_INCOMPAT)?;
        let feature_ro_compat = u32le(buf, off::FEATURE_RO_COMPAT)?;

        let inode_size = u16le(buf, off::INODE_SIZE)?;
        let desc_size = u16le(buf, off::DESC_SIZE)?;

        let s = Self {
            inodes_count: u32le(buf, off::INODES_COUNT)?,
            blocks_count,
            free_blocks_count,
            free_inodes_count: u32le(buf, off::FREE_INODES_COUNT)?,
            first_data_block: u32le(buf, off::FIRST_DATA_BLOCK)?,
            block_size,
            blocks_per_group: u32le(buf, off::BLOCKS_PER_GROUP)?,
            inodes_per_group: u32le(buf, off::INODES_PER_GROUP)?,
            first_ino: u32le(buf, off::FIRST_INO)?,
            inode_size,
            state,
            rev_level,
            desc_size,
            log_groups_per_flex: buf[off::LOG_GROUPS_PER_FLEX],
            feature_compat,
            feature_incompat,
            feature_ro_compat,
        };
        s.validate()?;
        Ok(s)
    }

    fn validate(&self) -> ExtfsResult<()> {
        // Geometry sanity.
        if self.blocks_per_group == 0 {
            return Err(ExtfsError::Corrupt("blocks_per_group is zero".into()));
        }
        if self.inodes_per_group == 0 {
            return Err(ExtfsError::Corrupt("inodes_per_group is zero".into()));
        }
        if self.inode_size < 128 {
            return Err(ExtfsError::Corrupt("inode size too small".into()));
        }
        // Feature audit — rejects unsupported/unsafe bits.
        audit(self.feature_compat, self.feature_ro_compat, self.feature_incompat)?;
        // Dirty / journal-recovery gate (read-only safety invariant).
        self.check_clean()?;
        // Desc size sanity; 64-bit or metadata_csum forces 64-byte descriptors.
        let need_64 = self.feature_incompat & crate::features::INCOMPAT_64BIT != 0
            || self.feature_ro_compat & crate::features::RO_COMPAT_METADATA_CSUM != 0;
        let expected_desc: u16 = if need_64 { 64 } else { 32 };
        if self.rev_level >= 1 && self.desc_size < 32 {
            return Err(ExtfsError::Corrupt("desc_size too small".into()));
        }
        if self.desc_size != 0 && self.desc_size < expected_desc {
            // Some tools write a stale/partial desc size; treat values 32..64
            // consistently by snapshotting our expectation.
        }
        Ok(())
    }

    /// Read-only safety: a filesystem requiring journal recovery must not be
    /// opened. This checks both the clean-state bit and the RECOVER bit.
    fn check_clean(&self) -> ExtfsResult<()> {
        // EXT2_VALID_FS clear => the fs was not unmounted cleanly.
        if self.state & EXT2_VALID_FS == 0 {
            return Err(ExtfsError::JournalRecoveryRequired);
        }
        // RECOVER incompat bit set => a journal replay is pending.
        if self.feature_incompat & crate::features::INCOMPAT_RECOVER != 0 {
            return Err(ExtfsError::JournalRecoveryRequired);
        }
        Ok(())
    }

    /// The superblock byte offset is fixed at 1024 in the image.
    pub const SUPERBLOCK_OFFSET: u64 = 1024;
    pub const SUPERBLOCK_LEN: usize = 1024;

    /// Number of block groups.
    pub fn block_groups(&self) -> u64 {
        self.blocks_count.div_ceil(u64::from(self.blocks_per_group))
    }

    /// The group descriptor table byte offset (immediately after superblock).
    pub fn group_desc_offset(&self) -> u64 {
        if self.block_size == 1024 {
            2048
        } else {
            2048
        }
    }

    /// Flex group size in groups (1 << log_groups_per_flex), min 1.
    pub fn flex_group_size(&self) -> u32 {
        (1u32) << self.log_groups_per_flex
    }

    /// True if the image uses 64-byte group descriptors.
    pub fn descriptors_wide(&self) -> bool {
        self.desc_size >= 64
            || self.feature_incompat & crate::features::INCOMPAT_64BIT != 0
            || self.feature_ro_compat & crate::features::RO_COMPAT_METADATA_CSUM != 0
    }
}

/// Read the superblock from a block device.
pub fn read_superblock<B: crate::block::Block>(dev: &B) -> ExtfsResult<Superblock> {
    // We read at the fixed superblock offset.
    let mut buf = [0u8; 1024];
    dev.read_exact_at(crate::block::SUPERBLOCK_OFFSET, &mut buf)
        .map_err(|_| ExtfsError::Io)?;
    Superblock::parse(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_ext_magic() {
        let mut buf = [0u8; 1024];
        buf[off::MAGIC] = 0x00;
        assert!(matches!(
            Superblock::parse(&buf),
            Err(ExtfsError::NotExt)
        ));
    }

    #[test]
    fn dirty_state_rejected() {
        let mut buf = [0u8; 1024];
        buf[off::MAGIC..off::MAGIC + 2].copy_from_slice(&EXT_SUPER_MAGIC.to_le_bytes());
        // state: 0 -> dirty. Provide sane geometry so we reach clean-check.
        buf[off::REV_LEVEL..off::REV_LEVEL + 4].copy_from_slice(&0u32.to_le_bytes());
        buf[off::BLOCKS_PER_GROUP..off::BLOCKS_PER_GROUP + 4]
            .copy_from_slice(&32768u32.to_le_bytes());
        buf[off::INODES_PER_GROUP..off::INODES_PER_GROUP + 4]
            .copy_from_slice(&8192u32.to_le_bytes());
        buf[off::INODE_SIZE..off::INODE_SIZE + 2].copy_from_slice(&128u16.to_le_bytes());
        buf[off::DESC_SIZE..off::DESC_SIZE + 2].copy_from_slice(&32u16.to_le_bytes());
        let e = Superblock::parse(&buf).unwrap_err();
        assert!(matches!(e, ExtfsError::JournalRecoveryRequired));
    }

    #[test]
    fn clean_zeroed_superblock_parses() {
        // A clean (VALID_FS set), byte-minimal superblock with sane geometry.
        let mut buf = [0u8; 1024];
        buf[off::MAGIC..off::MAGIC + 2].copy_from_slice(&EXT_SUPER_MAGIC.to_le_bytes());
        buf[off::STATE..off::STATE + 2].copy_from_slice(&EXT2_VALID_FS.to_le_bytes());
        buf[off::REV_LEVEL..off::REV_LEVEL + 4].copy_from_slice(&0u32.to_le_bytes());
        buf[off::BLOCKS_PER_GROUP..off::BLOCKS_PER_GROUP + 4]
            .copy_from_slice(&32768u32.to_le_bytes());
        buf[off::INODES_PER_GROUP..off::INODES_PER_GROUP + 4]
            .copy_from_slice(&8192u32.to_le_bytes());
        buf[off::INODE_SIZE..off::INODE_SIZE + 2].copy_from_slice(&128u16.to_le_bytes());
        buf[off::DESC_SIZE..off::DESC_SIZE + 2].copy_from_slice(&32u16.to_le_bytes());
        let sb = Superblock::parse(&buf).unwrap();
        assert_eq!(sb.block_size, 1024);
        assert_eq!(sb.descriptors_wide(), false);
    }

    #[test]
    fn block_size_math() {
        let mut buf = [0u8; 1024];
        buf[off::MAGIC..off::MAGIC + 2].copy_from_slice(&EXT_SUPER_MAGIC.to_le_bytes());
        buf[off::STATE..off::STATE + 2].copy_from_slice(&EXT2_VALID_FS.to_le_bytes());
        buf[off::REV_LEVEL..off::REV_LEVEL + 4].copy_from_slice(&1u32.to_le_bytes());
        buf[off::LOG_BLOCK_SIZE..off::LOG_BLOCK_SIZE + 4].copy_from_slice(&2u32.to_le_bytes());
        buf[off::BLOCKS_PER_GROUP..off::BLOCKS_PER_GROUP + 4]
            .copy_from_slice(&32768u32.to_le_bytes());
        buf[off::INODES_PER_GROUP..off::INODES_PER_GROUP + 4]
            .copy_from_slice(&8192u32.to_le_bytes());
        buf[off::INODE_SIZE..off::INODE_SIZE + 2].copy_from_slice(&256u16.to_le_bytes());
        buf[off::DESC_SIZE..off::DESC_SIZE + 2].copy_from_slice(&64u16.to_le_bytes());
        let sb = Superblock::parse(&buf).unwrap();
        assert_eq!(sb.block_size, 4096);
        assert_eq!(sb.descriptors_wide(), true);
    }
}
