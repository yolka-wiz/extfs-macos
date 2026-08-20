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
        let fs = Self { dev, sb, gdt };
        // Cheap O(groups) structural validation of all on-disk addresses
        // (group-descriptor pointers + superblock geometry) against the
        // device length. Bails with Corrupt on the first violation. No
        // per-inode / per-block reads.
        crate::validation::validate(&fs.dev, &fs.sb, &fs.gdt)?;
        Ok(fs)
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
            crate::extents::map_block(
                &self.dev,
                &inode.block,
                u64::from(self.sb.block_size),
                lblock,
            )
        } else {
            crate::blockmap::map_block(
                &self.dev,
                &inode.block,
                u64::from(self.sb.block_size),
                lblock,
            )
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
    pub fn read_inode_data(
        &self,
        inode: &Inode,
        offset: u64,
        buf: &mut [u8],
    ) -> ExtfsResult<usize> {
        if inode.is_dir() {
            return Err(ExtfsError::IsDirectory);
        }
        self.read_blocks(inode, offset, buf)
    }

    /// Read raw data of a (file or directory) inode across its blocks.
    fn read_blocks(&self, inode: &Inode, offset: u64, buf: &mut [u8]) -> ExtfsResult<usize> {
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

    // ---- Namespace operations (Phase 4) ----

    /// Whether the filesystem uses the `filetype` directory-record layout.
    pub fn has_filetype(&self) -> bool {
        self.sb.feature_incompat & crate::features::INCOMPAT_FILETYPE != 0
    }

    /// Enumerate the entries (excluding `.`/`..`) of directory `dir_ino`.
    pub fn readdir(&self, dir_ino: u64) -> ExtfsResult<Vec<crate::directories::DirEntry>> {
        let inode = self.inode(dir_ino)?;
        if !inode.is_dir() {
            return Err(ExtfsError::NotDirectory);
        }
        let block_size = self.block_size() as usize;
        let mut buf = vec![0u8; bytes_for(&inode, self)?];
        let n = self.read_blocks(&inode, 0, &mut buf)?;
        buf.truncate(n);

        let mut out = Vec::new();
        let mut off = 0usize;
        while off < buf.len() {
            let chunk = &buf[off..(off + block_size).min(buf.len())];
            for e in crate::directories::parse_block(chunk, self.has_filetype(), block_size)? {
                if e.name == b"." || e.name == b".." {
                    continue;
                }
                out.push(e);
            }
            off += block_size;
        }
        Ok(out)
    }

    /// Look up `name` (raw bytes) in directory `dir_ino`; returns the inode.
    pub fn lookup(&self, dir_ino: u64, name: &[u8]) -> ExtfsResult<u64> {
        if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') {
            return Err(ExtfsError::InvalidName);
        }
        for e in self.readdir(dir_ino)? {
            if e.name == name {
                return Ok(e.ino);
            }
        }
        Err(ExtfsError::NotFound)
    }

    /// Resolve a `/`-separated path to an inode, following symlinks.
    ///
    /// Paths are resolved from the root inode (2). `..` is rejected (the core
    /// does not keep parent pointers); `.` and empty segments are skipped.
    /// Symlinks encountered as components are followed: an **absolute** target
    /// restarts from root, a **relative** target is resolved against the
    /// directory that contained the link (POSIX semantics). A symlink loop is
    /// bounded by a depth limit and reported as an invalid name.
    pub fn lookup_path(&self, path: &str) -> ExtfsResult<u64> {
        let mut cur = 2u64; // root inode
        for comp in path.split('/') {
            if comp.is_empty() || comp == "." {
                continue;
            }
            if comp == ".." {
                return Err(ExtfsError::InvalidName);
            }
            let ino = self.lookup(cur, comp.as_bytes())?;
            cur = self.follow_symlinks(ino, cur)?;
        }
        Ok(cur)
    }

    /// Follow `ino` if it is a symlink (with loop protection). `parent` is the
    /// directory that contained the link, used as the base for relative
    /// targets. Returns the final resolved inode.
    fn follow_symlinks(&self, ino: u64, parent: u64) -> ExtfsResult<u64> {
        self.follow_rec(ino, parent, 0)
    }

    fn follow_rec(&self, ino: u64, parent: u64, depth: u32) -> ExtfsResult<u64> {
        if depth > 40 {
            // Symlink loop: bounded, reported deterministically.
            return Err(ExtfsError::InvalidName);
        }
        if !self.inode(ino)?.is_symlink() {
            return Ok(ino);
        }
        let target = self.readlink(ino)?;
        let s = String::from_utf8_lossy(&target).into_owned();
        let comps: Vec<&str> = s
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .collect();
        if comps.is_empty() {
            return Err(ExtfsError::InvalidName);
        }
        // Absolute targets restart from root; relative targets resolve against
        // the directory that held the link.
        let start = if s.starts_with('/') { 2u64 } else { parent };
        let mut cur = start;
        for comp in comps {
            if comp == ".." {
                return Err(ExtfsError::InvalidName);
            }
            let nxt = self.lookup(cur, comp.as_bytes())?;
            cur = self.follow_rec(nxt, cur, depth + 1)?;
        }
        Ok(cur)
    }

    /// Read a symlink target (fast or block-backed).
    pub fn readlink(&self, ino: u64) -> ExtfsResult<Vec<u8>> {
        let inode = self.inode(ino)?;
        if !inode.is_symlink() {
            return Err(ExtfsError::NotDirectory); // reuse: not a symlink path
        }
        // Fast symlink: target stored inline in i_block. The inline capacity
        // scales with inode size: 60 (i_block) plus any bytes beyond the
        // 128-byte base inode (e.g. 60+128=188 for a 256-byte inode).
        let base = 60u64;
        let cap = if self.sb.inode_size > 128 {
            base + u64::from(self.sb.inode_size) - 128
        } else {
            base
        };
        if inode.size <= cap && !inode.uses_extents() && inode.blocks == 0 {
            let sz = inode.size as usize;
            let mut t = vec![0u8; sz];
            t.copy_from_slice(&inode.block[..sz]);
            return Ok(t);
        }
        // Slow symlink: read as a regular file.
        let mut buf = vec![0u8; inode.size as usize];
        let n = self.read_inode_data(&inode, 0, &mut buf)?;
        buf.truncate(n);
        Ok(buf)
    }

    /// A POSIX-like stat snapshot for an inode.
    pub fn stat(&self, ino: u64) -> ExtfsResult<crate::types::Stat> {
        let inode = self.inode(ino)?;
        Ok(crate::types::Stat::from_inode(&inode))
    }
}

/// Number of data bytes to read for an inode (bounded, checked).
fn bytes_for<B: Block>(inode: &Inode, fs: &Filesystem<B>) -> ExtfsResult<usize> {
    let dev_len = fs.dev.len();
    let max_readable = inode.size.min(dev_len.saturating_sub(0));
    usize::try_from(max_readable.min(64 * 1024 * 1024)).map_err(|_| ExtfsError::Overflow)
}
