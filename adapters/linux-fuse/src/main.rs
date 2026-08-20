//! extfs-fuse: read-only Linux FUSE adapter.
//!
//! This is a diagnostic/semantics adapter, not the architectural center — the
//! portable Rust core is the source of truth, and macOS uses FSKit (not FUSE).
//! It proves the core's read/namespace semantics map to POSIX and gives Linux
//! users a mounted view for testing.
//!
//! Strictly read-only: every mutation operation (create, write, mkdir, chmod,
//! unlink, rename, ...) replies EROFS.
//!
//! Usage: extfs-fuse <image> <mountpoint>

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use extfs_block::FileBlockDevice;
use extfs_core::Filesystem;
use fuser::{
    FileAttr, FileType, Filesystem as FuseFilesystem, ReplyAttr, ReplyData, ReplyDirectory,
    ReplyEntry, ReplyOpen, Request,
};

/// Base inode type bits we recognize (S_IFMT values as mode & 0o170000).
fn extfs_file_type(mode: u32) -> u8 {
    match mode & 0o170000 {
        0o100000 => 1, // reg
        0o040000 => 2, // dir
        0o020000 => 3, // chr
        0o060000 => 4, // blk
        0o010000 => 5, // fifo
        0o140000 => 6, // sock
        0o120000 => 7, // lnk
        _ => 0,
    }
}

fn file_type(ft: u8) -> FileType {
    match ft {
        2 => FileType::Directory,
        3 => FileType::CharDevice,
        4 => FileType::BlockDevice,
        5 => FileType::NamedPipe,
        6 => FileType::Socket,
        7 => FileType::Symlink,
        _ => FileType::RegularFile,
    }
}

fn epoch_time(secs: i64) -> std::time::SystemTime {
    std::time::SystemTime::UNIX_EPOCH
        .checked_add(std::time::Duration::from_secs(secs.max(0) as u64))
        .unwrap_or(std::time::UNIX_EPOCH)
}

fn to_attr(st: &extfs_core::types::Stat, blksize: u32) -> FileAttr {
    let kind = file_type(extfs_file_type(st.mode));
    FileAttr {
        ino: st.ino,
        size: st.size,
        blocks: st.blocks,
        atime: epoch_time(st.atime),
        mtime: epoch_time(st.mtime),
        ctime: epoch_time(st.ctime),
        crtime: std::time::UNIX_EPOCH,
        kind,
        perm: (st.mode & 0o7777) as u16,
        nlink: st.nlink,
        uid: st.uid,
        gid: st.gid,
        rdev: 0,
        flags: 0,
        blksize,
    }
}

struct ExtFs {
    fs: Filesystem<FileBlockDevice>,
    blksize: u32,
}

impl ExtFs {
    fn new(fs: Filesystem<FileBlockDevice>) -> Self {
        let blksize = fs.block_size() as u32;
        Self { fs, blksize }
    }
}

fn err(code: Option<&extfs_core::ExtfsError>) -> i32 {
    match code {
        Some(extfs_core::ExtfsError::NotFound) => libc::ENOENT,
        Some(extfs_core::ExtfsError::InvalidName) => libc::EINVAL,
        Some(extfs_core::ExtfsError::NotDirectory) => libc::ENOTDIR,
        Some(extfs_core::ExtfsError::IsDirectory) => libc::EISDIR,
        Some(extfs_core::ExtfsError::PermissionDenied) => libc::EACCES,
        Some(extfs_core::ExtfsError::ReadOnly) => libc::EROFS,
        _ => libc::EIO,
    }
}

impl FuseFilesystem for ExtFs {
    fn lookup(&mut self, _req: &Request<'_>, parent: u64, name: &OsStr, reply: ReplyEntry) {
        let name = name.as_bytes();
        match self.fs.lookup(parent, name) {
            Ok(ino) => match self.fs.stat(ino) {
                Ok(st) => {
                    let ttl = std::time::Duration::from_secs(1);
                    reply.entry(&ttl, &to_attr(&st, self.blksize), 0);
                }
                Err(e) => reply.error(err(Some(&e))),
            },
            Err(e) => reply.error(err(Some(&e))),
        }
    }

    fn getattr(&mut self, _req: &Request<'_>, ino: u64, _fh: Option<u64>, reply: ReplyAttr) {
        match self.fs.stat(ino) {
            Ok(st) => {
                let ttl = std::time::Duration::from_secs(1);
                reply.attr(&ttl, &to_attr(&st, self.blksize));
            }
            Err(e) => reply.error(err(Some(&e))),
        }
    }

    fn readlink(&mut self, _req: &Request<'_>, ino: u64, reply: ReplyData) {
        match self.fs.readlink(ino) {
            Ok(t) => reply.data(&t),
            Err(e) => reply.error(err(Some(&e))),
        }
    }

    fn open(&mut self, _req: &Request<'_>, ino: u64, _flags: i32, reply: ReplyOpen) {
        match self.fs.stat(ino) {
            Ok(st) if extfs_file_type(st.mode) == 2 => reply.error(libc::EISDIR),
            Ok(_) => reply.opened(0, 0),
            Err(e) => reply.error(err(Some(&e))),
        }
    }

    fn read(
        &mut self,
        _req: &Request<'_>,
        ino: u64,
        _fh: u64,
        offset: i64,
        size: u32,
        _flags: i32,
        _lock_owner: Option<u64>,
        reply: ReplyData,
    ) {
        if offset < 0 {
            reply.error(libc::EINVAL);
            return;
        }
        let mut buf = vec![0u8; size as usize];
        match self.fs.read_file(ino, offset as u64, &mut buf) {
            Ok(n) => {
                buf.truncate(n);
                reply.data(&buf);
            }
            Err(e) => reply.error(err(Some(&e))),
        }
    }

    fn readdir(
        &mut self,
        _req: &Request<'_>,
        ino: u64,
        _fh: u64,
        offset: i64,
        mut reply: ReplyDirectory,
    ) {
        let entries = match self.fs.readdir(ino) {
            Ok(e) => e,
            Err(e) => {
                reply.error(err(Some(&e)));
                return;
            }
        };
        // Provide "." (self) and ".." (parent-standalone) that POSIX tools
        // (find / ls -a / tar) expect. ".." uses the dir's own inode as a
        // pragmatic stand-in (acceptable for this diagnostic adapter).
        let add = |reply: &mut ReplyDirectory, pos: i64, ivo: u64, name: &[u8]| {
            if pos > offset {
                let _ = reply.add(ivo, pos, FileType::Directory, OsStr::from_bytes(name));
            }
        };
        add(&mut reply, 1, ino, b".");
        add(&mut reply, 2, ino, b"..");
        for (n, e) in entries.iter().enumerate() {
            let pos = (n as i64) + 3;
            if pos <= offset {
                continue;
            }
            if let Ok(st) = self.fs.stat(e.ino) {
                let ft = file_type(extfs_file_type(st.mode));
                if reply.add(e.ino, pos, ft, OsStr::from_bytes(&e.name)) {
                    break;
                }
            }
        }
        reply.ok();
    }

    fn statfs(&mut self, _req: &Request<'_>, _ino: u64, reply: fuser::ReplyStatfs) {
        let sb = &self.fs.sb;
        reply.statfs(
            sb.blocks_count,
            sb.free_blocks_count,
            sb.free_blocks_count,
            u64::from(sb.inodes_count),
            u64::from(sb.free_inodes_count),
            sb.block_size,
            255,
            sb.block_size,
        );
    }

    // ---- Mutation operations: all read-only -> EROFS ----
    fn create(
        &mut self,
        _: &Request<'_>,
        _: u64,
        _: &OsStr,
        _: u32,
        _: u32,
        _: i32,
        reply: fuser::ReplyCreate,
    ) {
        reply.error(libc::EROFS);
    }
    fn setattr(
        &mut self,
        _: &Request<'_>,
        _: u64,
        _: Option<u32>,
        _: Option<u32>,
        _: Option<u32>,
        _: Option<u64>,
        _: Option<fuser::TimeOrNow>,
        _: Option<fuser::TimeOrNow>,
        _: Option<std::time::SystemTime>,
        _: Option<u64>,
        _: Option<std::time::SystemTime>,
        _: Option<std::time::SystemTime>,
        _: Option<std::time::SystemTime>,
        _: Option<u32>,
        reply: ReplyAttr,
    ) {
        reply.error(libc::EROFS);
    }
    fn write(
        &mut self,
        _: &Request<'_>,
        _: u64,
        _: u64,
        _: i64,
        _: &[u8],
        _: u32,
        _: i32,
        _: Option<u64>,
        reply: fuser::ReplyWrite,
    ) {
        reply.error(libc::EROFS);
    }
    fn mkdir(&mut self, _: &Request<'_>, _: u64, _: &OsStr, _: u32, _: u32, reply: ReplyEntry) {
        reply.error(libc::EROFS);
    }
    fn unlink(&mut self, _: &Request<'_>, _: u64, _: &OsStr, reply: fuser::ReplyEmpty) {
        reply.error(libc::EROFS);
    }
    fn rmdir(&mut self, _: &Request<'_>, _: u64, _: &OsStr, reply: fuser::ReplyEmpty) {
        reply.error(libc::EROFS);
    }
    fn symlink(&mut self, _: &Request<'_>, _: u64, _: &OsStr, _: &Path, reply: ReplyEntry) {
        reply.error(libc::EROFS);
    }
    fn rename(
        &mut self,
        _: &Request<'_>,
        _: u64,
        _: &OsStr,
        _: u64,
        _: &OsStr,
        _: u32,
        reply: fuser::ReplyEmpty,
    ) {
        reply.error(libc::EROFS);
    }
    fn link(&mut self, _: &Request<'_>, _: u64, _: u64, _: &OsStr, reply: ReplyEntry) {
        reply.error(libc::EROFS);
    }
    fn mknod(
        &mut self,
        _: &Request<'_>,
        _: u64,
        _: &OsStr,
        _: u32,
        _: u32,
        _: u32,
        reply: ReplyEntry,
    ) {
        reply.error(libc::EROFS);
    }
    fn setxattr(
        &mut self,
        _: &Request<'_>,
        _: u64,
        _: &OsStr,
        _: &[u8],
        _: i32,
        _: u32,
        reply: fuser::ReplyEmpty,
    ) {
        reply.error(libc::EROFS);
    }
    fn removexattr(&mut self, _: &Request<'_>, _: u64, _: &OsStr, reply: fuser::ReplyEmpty) {
        reply.error(libc::EROFS);
    }
    fn getxattr(&mut self, _: &Request<'_>, _: u64, _: &OsStr, _: u32, reply: fuser::ReplyXattr) {
        reply.error(libc::ENODATA);
    }
    fn listxattr(&mut self, _: &Request<'_>, _: u64, _: u32, reply: fuser::ReplyXattr) {
        reply.error(libc::ENODATA);
    }
    fn flush(&mut self, _: &Request<'_>, _: u64, _: u64, _: u64, reply: fuser::ReplyEmpty) {
        reply.ok();
    }
    fn release(
        &mut self,
        _: &Request<'_>,
        _: u64,
        _: u64,
        _: i32,
        _: Option<u64>,
        _: bool,
        reply: fuser::ReplyEmpty,
    ) {
        reply.ok();
    }
    fn fsync(&mut self, _: &Request<'_>, _: u64, _: u64, _: bool, reply: fuser::ReplyEmpty) {
        reply.ok();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: extfs-fuse <image> <mountpoint>");
        std::process::exit(2);
    }
    let image = &args[1];
    let mountpoint = &args[2];

    let dev = match FileBlockDevice::open(image) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("error: cannot open {image}: {e}");
            std::process::exit(1);
        }
    };
    let fs = match Filesystem::open(dev) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: cannot open filesystem: {e}");
            std::process::exit(1);
        }
    };
    let ext = ExtFs::new(fs);
    let options = vec![
        fuser::MountOption::RO,
        fuser::MountOption::FSName("extfs".into()),
        fuser::MountOption::AutoUnmount,
    ];
    match fuser::mount2(ext, Path::new(mountpoint), &options) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("error: mount failed: {e}");
            std::process::exit(1);
        }
    }
}
