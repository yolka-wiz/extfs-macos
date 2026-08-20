//! Inode table lookup and on-disk inode parsing.
//!
//! Inodes are fixed-size records (default 256 bytes) stored in per-group inode
//! tables. We parse the fields needed for read-only operation: file type, mode,
//! size, links, owner, timestamps, flags, and the `i_block` array which is
//! either a legacy block map or the root of an extent tree.

use crate::block::Block;
use crate::bytes::{u16le, u32le};
use crate::error::{ExtfsError, ExtfsResult};
use crate::groups::{group_of_inode, inode_index_in_group, GroupTable};
use crate::superblock::Superblock;

// i_mode type bits (high nibble).
pub const S_IFMT: u16 = 0o170000;
pub const S_IFSOCK: u16 = 0o140000;
pub const S_IFLNK: u16 = 0o120000;
pub const S_IFREG: u16 = 0o100000;
pub const S_IFBLK: u16 = 0o060000;
pub const S_IFDIR: u16 = 0o040000;
pub const S_IFCHR: u16 = 0o020000;
pub const S_IFIFO: u16 = 0o010000;

// i_flags bits we care about.
pub const EXT4_EXTENTS_FL: u32 = 0x0008_0000; // inode uses extent tree
pub const EXT4_INLINE_DATA_FL: u32 = 0x1000_0000; // inline data (unsupported)
pub const EXT4_VERITY_FL: u32 = 0x0010_0000; // fs-verity (unsupported)

/// On-disk inode field offsets (relative to inode start).
#[allow(dead_code)]
mod off {
    pub const MODE: usize = 0x00;
    pub const UID_LO: usize = 0x02;
    pub const SIZE_LO: usize = 0x04;
    pub const ATIME: usize = 0x08;
    pub const CTIME: usize = 0x0c;
    pub const MTIME: usize = 0x10;
    pub const DTIME: usize = 0x14;
    pub const GID_LO: usize = 0x18;
    pub const LINKS_COUNT: usize = 0x1a;
    pub const BLOCKS_LO: usize = 0x1c;
    pub const FLAGS: usize = 0x20;
    pub const BLOCK: usize = 0x28; // i_block[15]
    pub const GENERATION: usize = 0x64;
    pub const FILE_ACL_LO: usize = 0x68;
    pub const SIZE_HIGH: usize = 0x6c;
    pub const EXTRA_ISIZE: usize = 0x80;
    pub const CTIME_EXTRA: usize = 0x84;
    pub const MTIME_EXTRA: usize = 0x88;
    pub const ATIME_EXTRA: usize = 0x8c;
    pub const CR_TIME: usize = 0x90;
}

/// A parsed inode relevant to read-only operation.
#[derive(Debug, Clone)]
pub struct Inode {
    pub ino: u64,
    pub mode: u16,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
    pub blocks: u64, // in 512-byte sectors
    pub links_count: u16,
    pub flags: u32,
    pub atime: i64,
    pub mtime: i64,
    pub ctime: i64,
    pub dtime: u32,
    /// The raw i_block[15] (60 bytes): legacy block map or extent tree root.
    pub block: [u8; 60],
    pub extra_isize: u16,
}

impl Inode {
    pub fn file_type(&self) -> u8 {
        match self.mode & S_IFMT {
            S_IFREG => 1,
            S_IFDIR => 2,
            S_IFCHR => 3,
            S_IFBLK => 4,
            S_IFIFO => 5,
            S_IFSOCK => 6,
            S_IFLNK => 7,
            _ => 0,
        }
    }

    pub fn is_dir(&self) -> bool {
        self.mode & S_IFMT == S_IFDIR
    }
    pub fn is_symlink(&self) -> bool {
        self.mode & S_IFMT == S_IFLNK
    }
    pub fn is_regular(&self) -> bool {
        self.mode & S_IFMT == S_IFREG
    }

    /// True if this inode maps its blocks with an extent tree.
    pub fn uses_extents(&self) -> bool {
        self.flags & EXT4_EXTENTS_FL != 0
    }

    /// True if this inode uses inline data (unsupported in MVP — must reject).
    pub fn uses_inline_data(&self) -> bool {
        self.flags & EXT4_INLINE_DATA_FL != 0
    }

    pub fn is_verity(&self) -> bool {
        self.flags & EXT4_VERITY_FL != 0
    }
}

/// Look up and parse an inode by 1-based inode number.
pub fn read_inode<B: Block>(
    dev: &B,
    sb: &Superblock,
    gdt: &GroupTable,
    ino: u64,
) -> ExtfsResult<Inode> {
    if ino == 0 || ino > u64::from(sb.inodes_count) {
        return Err(ExtfsError::NotFound);
    }
    let group = group_of_inode(ino, sb.inodes_per_group);
    let idx = inode_index_in_group(ino, sb.inodes_per_group);
    let gd = gdt.get(group)?;
    let inode_size = u64::from(sb.inode_size);
    let block_size = u64::from(sb.block_size);

    if gd.inode_table == 0 {
        return Err(ExtfsError::Corrupt(format!(
            "group {group} has no inode table"
        )));
    }
    // byte_offset = inode_table_block * block_size + idx * inode_size
    let idx_off = idx
        .checked_mul(inode_size)
        .ok_or(ExtfsError::Overflow)?;
    let table_off = gd
        .inode_table
        .checked_mul(block_size)
        .ok_or(ExtfsError::Overflow)?;
    let byte_offset = table_off
        .checked_add(idx_off)
        .ok_or(ExtfsError::Overflow)?;

    let mut raw = vec![0u8; sb.inode_size as usize];
    dev.read_exact_at(byte_offset, &mut raw)
        .map_err(|_| ExtfsError::Io)?;
    parse_inode(&raw, sb.inode_size, ino)
}

/// Parse an inode from raw on-disk bytes.
pub fn parse_inode(raw: &[u8], inode_size: u16, ino: u64) -> ExtfsResult<Inode> {
    if raw.len() < 128 {
        return Err(ExtfsError::Corrupt("inode record too short".into()));
    }
    let mode = u16le(raw, off::MODE)?;
    if mode == 0 {
        // An inode number with zero mode is free — treat as not-found.
        return Err(ExtfsError::NotFound);
    }
    let size_lo = u32le(raw, off::SIZE_LO)?;
    let size_high = u32le(raw, off::SIZE_HIGH)?;
    let size = (u64::from(size_high) << 32) | u64::from(size_lo);

    let uid_lo = u16le(raw, off::UID_LO)?;
    let gid_lo = u16le(raw, off::GID_LO)?;

    let extra_isize = if inode_size >= 256 {
        u16le(raw, off::EXTRA_ISIZE)?
    } else {
        0
    };
    // With ext4, UID/GID high halves live in the osd2/extra region. For the
    // common 256-byte inode they are at fixed offsets; read only if present.
    let mut uid = u32::from(uid_lo);
    let mut gid = u32::from(gid_lo);
    if extra_isize >= 4 && raw.len() >= 132 {
        // uid_high at 0x7c (within osd2), gid_high at 0x7e.
        uid |= u32::from(u16le(raw, 0x7c)?) << 16;
        gid |= u32::from(u16le(raw, 0x7e)?) << 16;
    }

    let mut block = [0u8; 60];
    block.copy_from_slice(&raw[off::BLOCK..off::BLOCK + 60]);

    let atime = i64::from(i32::from_le_bytes(
        raw[off::ATIME..off::ATIME + 4].try_into().unwrap(),
    ));
    let mtime = i64::from(i32::from_le_bytes(
        raw[off::MTIME..off::MTIME + 4].try_into().unwrap(),
    ));
    let ctime = i64::from(i32::from_le_bytes(
        raw[off::CTIME..off::CTIME + 4].try_into().unwrap(),
    ));
    let dtime = u32le(raw, off::DTIME)?;

    Ok(Inode {
        ino,
        mode,
        uid,
        gid,
        size,
        blocks: u64::from(u32le(raw, off::BLOCKS_LO)?),
        links_count: u16le(raw, off::LINKS_COUNT)?,
        flags: u32le(raw, off::FLAGS)?,
        atime,
        mtime,
        ctime,
        dtime,
        block,
        extra_isize,
    })
}

/// Compute the raw block index (0-based) within the inode table for an inode.
pub fn inode_table_index(ino: u64, inodes_per_group: u32) -> u64 {
    inode_index_in_group(ino, inodes_per_group)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_regular_inode() {
        let mut raw = [0u8; 256];
        // mode 0o100644 (regular file, rw-r--r--)
        raw[off::MODE..off::MODE + 2].copy_from_slice(&0o100644u16.to_le_bytes());
        raw[off::SIZE_LO..off::SIZE_LO + 4].copy_from_slice(&12345u32.to_le_bytes());
        raw[off::UID_LO..off::UID_LO + 2].copy_from_slice(&1000u16.to_le_bytes());
        raw[off::GID_LO..off::GID_LO + 2].copy_from_slice(&1000u16.to_le_bytes());
        raw[off::LINKS_COUNT..off::LINKS_COUNT + 2].copy_from_slice(&2u16.to_le_bytes());
        raw[off::FLAGS..off::FLAGS + 4].copy_from_slice(&EXT4_EXTENTS_FL.to_le_bytes());
        let ino = parse_inode(&raw, 256, 5).unwrap();
        assert_eq!(ino.size, 12345);
        assert_eq!(ino.uid, 1000);
        assert_eq!(ino.gid, 1000);
        assert_eq!(ino.links_count, 2);
        assert!(ino.is_regular());
        assert!(ino.uses_extents());
        assert!(!ino.is_dir());
        assert_eq!(ino.file_type(), 1);
    }

    #[test]
    fn parses_directory_and_symlink_types() {
        let mut raw = [0u8; 128];
        raw[off::MODE..off::MODE + 2].copy_from_slice(&0o40755u16.to_le_bytes());
        let dir = parse_inode(&raw, 128, 2).unwrap();
        assert!(dir.is_dir());
        assert_eq!(dir.file_type(), 2);

        raw[off::MODE..off::MODE + 2].copy_from_slice(&0o120777u16.to_le_bytes());
        let ln = parse_inode(&raw, 128, 3).unwrap();
        assert!(ln.is_symlink());
        assert_eq!(ln.file_type(), 7);
    }

    #[test]
    fn zero_mode_inode_is_not_found() {
        let raw = [0u8; 128];
        assert!(matches!(
            parse_inode(&raw, 128, 10),
            Err(ExtfsError::NotFound)
        ));
    }

    #[test]
    fn large_uid_high_half_parsed_when_extra_present() {
        let mut raw = [0u8; 256];
        raw[off::MODE..off::MODE + 2].copy_from_slice(&0o100644u16.to_le_bytes());
        raw[off::UID_LO..off::UID_LO + 2].copy_from_slice(&0x1234u16.to_le_bytes());
        // extra_isize = 4 at 0x80, uid_high at 0x7c
        raw[off::EXTRA_ISIZE..off::EXTRA_ISIZE + 2].copy_from_slice(&4u16.to_le_bytes());
        raw[0x7c..0x7e].copy_from_slice(&0x5678u16.to_le_bytes());
        let ino = parse_inode(&raw, 256, 1).unwrap();
        assert_eq!(ino.uid, 0x5678_1234);
    }

    #[test]
    fn inline_data_flag_detected() {
        let mut raw = [0u8; 128];
        raw[off::MODE..off::MODE + 2].copy_from_slice(&0o100644u16.to_le_bytes());
        raw[off::FLAGS..off::FLAGS + 4].copy_from_slice(&EXT4_INLINE_DATA_FL.to_le_bytes());
        let ino = parse_inode(&raw, 128, 1).unwrap();
        assert!(ino.uses_inline_data());
    }
}
