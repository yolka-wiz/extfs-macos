//! The read-only `Filesystem` object and its file read path.
//!
//! This is the single high-level entry point adapters/CLI use: open a block
//! device, then read inodes/directories and arbitrary byte ranges of files.
//! It owns the parsed superblock + group-descriptor table and dispatches block
//! mapping between the legacy map and the extent tree.

use crate::block::Block;
use crate::error::{ExtfsError, ExtfsResult};
use crate::groups::GroupTable;
use crate::inode::{read_inode, Inode};
use crate::superblock::{read_superblock, Superblock};

/// Opened, validated read-only ext filesystem.
pub struct Filesystem<B: Block> {
    dev: B,
    pub sb: Superblock,
    gdt: GroupTable,
}

impl<B: Block> Filesystem<B> {
    /// Open and validate a filesystem from a block device.
    pub fn open(dev: B) -> ExtfsResult<Self> {
        let sb = read_superblock(&dev)?;
        let gdt = GroupTable::read(&dev, &sb)?;
        Ok(Self { dev, sb, gdt })
    }

    pub fn gdt(&self) -> &GroupTable {
        &self.gdt
    }

    /// Read and parse an inode.
    pub fn inode(&self, ino: u64) -> ExtfsResult<Inode> {
        read_inode(&self.dev, &self.sb, &self.gdt, ino)
    }

    /// Map logical file block `lblock` of `inode` to a physical block.
    ///
    /// Returns `None` for a hole/unwritten extent (caller fills zeroes). Inline
    /// data is rejected (unsupported). Resolves via extents or legacy map.
    pub fn map_block(&self, inode: &Inode, lblock: u64) -> ExtfsResult<Option<u64>> {
        if inode.uses_inline_data() {
            return Err(ExtfsError::UnsupportedFeature("inline_data".into()));
        }
        if inode.uses_extents() {
            crate::extents::map_block(&self.dev, &inode.block, u64::from(self.sb.block_size), lblock)
        } else {
            crate::blockmap::map_block(&self.dev, &inode.block, u64::from(self.sb.block_size), lblock)
        }
    }

    /// Read `buf.len()` bytes of `ino`'s data at `offset` into `buf`.
    ///
    /// Stops early at end of file (returns bytes actually available); holes and
    /// unwritten extents read as zeroes. Never reads past the device length or
    /// past `i_size`. Returns the number of bytes written into `buf`.
    pub fn read_file(&self, ino: u64, offset: u64, buf: &mut [u8]) -> ExtfsResult<usize> {
        let inode = self.inode(ino)?;
        self.read_inode_data(&inode, offset, buf)
    }

    /// Core read: parse an already-loaded inode and fill `buf`.
    pub fn read_inode_data(&self, inode: &Inode, offset: u64, buf: &mut [u8]) -> ExtfsResult<usize> {
        if inode.is_dir() {
            return Err(ExtfsError::IsDirectory);
        }
        if offset >= inode.size {
            return Ok(0);
        }
        let file_size = inode.size;
        let block_size = u64::from(self.sb.block_size);
        let mut written = 0usize;
        let want = buf.len();
        let mut cur = offset;

        while written < want && cur < file_size {
            let lblock = cur / block_size;
            let in_block = (cur % block_size) as usize;
            let block_limit = (lblock + 1) * block_size;
            let avail_in_block = (block_limit.min(file_size) - cur) as usize;
            let chunk = (want - written).min(avail_in_block);

            let phys = self.map_block(inode, lblock)?;
            match phys {
                Some(p) => {
                    let dev_off = p
                        .checked_mul(block_size)
                        .ok_or(ExtfsError::Overflow)?
                        .checked_add(in_block as u64)
                        .ok_or(ExtfsError::Overflow)?;
                    let slice = &mut buf[written..written + chunk];
                    self.dev
                        .read_exact_at(dev_off, slice)
                        .map_err(|_| ExtfsError::Io)?;
                }
                None => {
                    // Hole: fill zeroes.
                    buf[written..written + chunk].fill(0);
                }
            }
            written += chunk;
            cur += chunk as u64;
        }
        Ok(written)
    }

    pub fn block_size(&self) -> u64 {
        u64::from(self.sb.block_size)
    }
}
