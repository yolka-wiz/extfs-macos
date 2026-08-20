//! POSIX-like stat representation shared by the core, CLI, and adapters.
//!
//! Kept dependency-free (no libc types) so both the Rust CLI and the C ABI
//! (via conversion) can consume it without platform-specific headers.

use crate::inode::Inode;

/// A POSIX-like stat snapshot, carried as plain integers (64-bit times).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub ino: u64,
    pub mode: u32,
    pub nlink: u32,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
    pub blocks: u64, // 512-byte units
    pub atime: i64,
    pub mtime: i64,
    pub ctime: i64,
}

impl Stat {
    pub fn from_inode(inode: &Inode) -> Self {
        Self {
            ino: inode.ino,
            mode: u32::from(inode.mode),
            nlink: u32::from(inode.links_count),
            uid: inode.uid,
            gid: inode.gid,
            size: inode.size,
            blocks: inode.blocks,
            atime: inode.atime,
            mtime: inode.mtime,
            ctime: inode.ctime,
        }
    }
}
