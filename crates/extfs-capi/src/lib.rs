//! Narrow panic-safe C ABI for the extfs core.
//!
//! Swift (FSKit) and FUSE adapters call this boundary. A Rust panic in the core
//! must NEVER cross the C boundary, so every exported function wraps its body
//! in [`catch_unwind`]; a caught panic is reported as `EXTFS_EPANIC`
//! ([`ExtfsErrorCode::Panic`]) instead of unwinding into C.
//!
//! **Build constraint (critical).** `catch_unwind` only actually contains
//! panics when the crate is compiled with `panic = "unwind"` (the default).
//! The workspace root sets `[profile.release] panic = "abort"` — that is
//! correct for the CLI binaries but **must NOT be applied to the shippable FFI
//! artifact** (`extfs-capi` as `cdylib`/`staticlib`, i.e. the binary linked
//! into the Swift FSKit host). Under `panic=abort`, `catch_unwind` is a no-op
//! and a panic aborts the whole hosting process. Cargo profiles are
//! workspace-global (no per-package `panic`), so the release FFI build must be
//! produced with `RUSTFLAGS="-C panic=unwind"` (or a build script / separate
//! profile). Verify the shipped artifact's panic strategy before release.
//!
//! The only types that cross the boundary are the `#[repr(C)]` types in
//! [`types`], mirrored by `include/extfs.h`.

use core::ffi::c_void;
use core::ptr;
use std::panic::{catch_unwind, AssertUnwindSafe};

use extfs_core::block::Block;
use extfs_core::error::ExtfsError;
use extfs_core::read_only::Filesystem;

pub mod types;

use types::{ExtfsBlockOps, ExtfsDirent, ExtfsErrorCode, ExtfsHandle, ExtfsStat};

/// Real internal handle behind the opaque `extfs_handle`. Owns the opened
/// filesystem, which in turn owns a copied [`ExtfsBlockOps`] (see ownership
/// notes in `include/extfs.h`).
struct Handle {
    fs: Filesystem<OpsBlock>,
}

/// A [`Block`] backed by caller-supplied C `read_at`/`len` function pointers.
///
/// The ops struct is owned (a copy taken at `extfs_open`); the `ctx` pointer
/// is caller-owned and must remain valid until `extfs_close`.
struct OpsBlock {
    ops: Box<ExtfsBlockOps>,
}

impl Block for OpsBlock {
    fn len(&self) -> u64 {
        match self.ops.len {
            Some(f) => unsafe { f(self.ops.ctx) },
            None => 0,
        }
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> extfs_core::ExtfsResult<()> {
        // Bounds check first (last line of defence; mirrors MemoryBlock).
        let end = offset
            .checked_add(dst.len() as u64)
            .ok_or(ExtfsError::Overflow)?;
        if end > self.len() {
            return Err(ExtfsError::Io);
        }
        let read_at = self.ops.read_at.ok_or(ExtfsError::Io)?;
        // Defend against a panicking C callback (from a Rust-implemented ops
        // struct in tests) so unwinding never escapes through the vtable.
        let r = catch_unwind(AssertUnwindSafe(|| unsafe {
            read_at(self.ops.ctx, offset, dst.as_mut_ptr(), dst.len())
        }));
        match r {
            Ok(0) => Ok(()),
            Ok(_) => Err(ExtfsError::Io),
            Err(_) => Err(ExtfsError::Io),
        }
    }
}

/// Run `f`, converting any panic into `Err(())`. Never lets a panic escape.
fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, ()> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => Ok(v),
        Err(_) => Err(()),
    }
}

/// Map a core error onto the C `extfs_error_t` codes (Lossy table).
fn map_err(e: ExtfsError) -> i32 {
    match e {
        ExtfsError::Io => ExtfsErrorCode::Io as i32,
        ExtfsError::Corrupt(_) => ExtfsErrorCode::Corrupt as i32,
        ExtfsError::UnsupportedFeature(_) => ExtfsErrorCode::UnsupportedFeature as i32,
        ExtfsError::NotFound => ExtfsErrorCode::NotFound as i32,
        ExtfsError::NotDirectory => ExtfsErrorCode::NotDirectory as i32,
        ExtfsError::IsDirectory => ExtfsErrorCode::IsDirectory as i32,
        ExtfsError::PermissionDenied => ExtfsErrorCode::PermissionDenied as i32,
        ExtfsError::ReadOnly => ExtfsErrorCode::ReadOnly as i32,
        ExtfsError::InvalidName => ExtfsErrorCode::InvalidName as i32,
        ExtfsError::Overflow => ExtfsErrorCode::Overflow as i32,
        ExtfsError::JournalRecoveryRequired => ExtfsErrorCode::JournalRecoveryRequired as i32,
        ExtfsError::NotExt => ExtfsErrorCode::NotExt as i32,
    }
}

fn isize_err(e: ExtfsError) -> isize {
    map_err(e) as isize
}

/// Open a filesystem over the caller's block-device vtable. Size is read from
/// `ops->len`. Copies `ops` (never `ctx`). Returns NULL on failure.
///
/// # Safety
///
/// `ops` must point to a valid, initialized [`ExtfsBlockOps`]. The `ctx` it
/// contains must remain valid until the returned handle is closed.
#[no_mangle]
pub unsafe extern "C" fn extfs_open(ops: *const ExtfsBlockOps) -> *mut ExtfsHandle {
    guarded(|| -> *mut ExtfsHandle {
        if ops.is_null() {
            return ptr::null_mut();
        }
        // Take ownership of a copy of the ops struct.
        let dev = OpsBlock {
            ops: Box::new(*ops),
        };
        // `open` validates the superblock + group tables; a non-ext or
        // corrupt image fails here (returns NULL).
        let fs = match Filesystem::open(dev) {
            Ok(fs) => fs,
            Err(_) => return ptr::null_mut(),
        };
        Box::into_raw(Box::new(Handle { fs })) as *mut ExtfsHandle
    })
    .unwrap_or(ptr::null_mut())
}

/// Close a handle. No-op on NULL. Never frees the caller's `ctx`.
///
/// # Safety
///
/// `handle` must be NULL or a value returned by [`extfs_open`] (and must not
/// be used again after this call).
#[no_mangle]
pub unsafe extern "C" fn extfs_close(handle: *mut ExtfsHandle) {
    guarded(|| {
        if handle.is_null() {
            return;
        }
        drop(Box::from_raw(handle as *mut Handle));
    })
    .ok();
}

fn handle_ref<'a>(handle: *mut ExtfsHandle) -> Option<&'a Handle> {
    if handle.is_null() {
        None
    } else {
        Some(unsafe { &*(handle as *const Handle) })
    }
}

/// Stat an inode. Returns 0 on success, negative `extfs_error_t` on failure.
///
/// # Safety
///
/// `handle` must be from [`extfs_open`] and `out` a valid, writable
/// [`ExtfsStat`].
#[no_mangle]
pub unsafe extern "C" fn extfs_stat_inode(
    handle: *mut ExtfsHandle,
    ino: u64,
    out: *mut ExtfsStat,
) -> i32 {
    guarded(|| -> i32 {
        let h = match handle_ref(handle) {
            Some(h) => h,
            None => return map_err(ExtfsError::InvalidName),
        };
        if out.is_null() {
            return map_err(ExtfsError::InvalidName);
        }
        match h.fs.stat(ino) {
            Ok(st) => {
                // Write the value out atomically at the end so a failure never
                // leaves `out` half-populated.
                let v = ExtfsStat {
                    ino: st.ino,
                    mode: st.mode,
                    nlink: st.nlink,
                    uid: st.uid,
                    gid: st.gid,
                    size: st.size,
                    blocks: st.blocks,
                    atime: st.atime,
                    mtime: st.mtime,
                    ctime: st.ctime,
                };
                ptr::write(out, v);
                0
            }
            Err(e) => map_err(e),
        }
    })
    .unwrap_or(ExtfsErrorCode::Panic as i32)
}

/// Look up `name` (raw bytes, not NUL-terminated) in `parent`; writes the
/// inode to `*ino`. Returns 0 on success, negative on failure.
///
/// # Safety
///
/// `handle` must be from [`extfs_open`]; `name` must point to `name_len` valid
/// bytes; `ino` must be a valid, writable pointer.
#[no_mangle]
pub unsafe extern "C" fn extfs_lookup(
    handle: *mut ExtfsHandle,
    parent: u64,
    name: *const u8,
    name_len: usize,
    ino: *mut u64,
) -> i32 {
    guarded(|| -> i32 {
        let h = match handle_ref(handle) {
            Some(h) => h,
            None => return map_err(ExtfsError::InvalidName),
        };
        if name.is_null() || ino.is_null() {
            return map_err(ExtfsError::InvalidName);
        }
        let name_slice = core::slice::from_raw_parts(name, name_len);
        match h.fs.lookup(parent, name_slice) {
            Ok(found) => {
                ptr::write(ino, found);
                0
            }
            Err(e) => map_err(e),
        }
    })
    .unwrap_or(ExtfsErrorCode::Panic as i32)
}

/// Enumerate a directory, calling `cb` (with `cb_ctx`) for each entry.
/// Returns 0 on full enumeration, 1 if `cb` requested an early stop, or a
/// negative error.
///
/// # Safety
///
/// `handle` must be from [`extfs_open`]; `cb` must be a valid function pointer
/// (or NULL) and `cb_ctx` whatever the callback expects.
#[no_mangle]
pub unsafe extern "C" fn extfs_readdir(
    handle: *mut ExtfsHandle,
    ino: u64,
    cb: Option<unsafe extern "C" fn(*const ExtfsDirent, *mut c_void) -> i32>,
    cb_ctx: *mut c_void,
) -> i32 {
    guarded(|| -> i32 {
        let h = match handle_ref(handle) {
            Some(h) => h,
            None => return map_err(ExtfsError::InvalidName),
        };
        let cb = match cb {
            Some(cb) => cb,
            None => return map_err(ExtfsError::InvalidName),
        };
        let entries = match h.fs.readdir(ino) {
            Ok(e) => e,
            Err(e) => return map_err(e),
        };
        for e in &entries {
            let dirent = ExtfsDirent {
                ino: e.ino,
                file_type: e.file_type,
                name: e.name.as_ptr(),
                name_len: e.name.len(),
            };
            let rc = cb(&dirent, cb_ctx);
            if rc != 0 {
                // Callback asked to stop early.
                return 1;
            }
        }
        0
    })
    .unwrap_or(ExtfsErrorCode::Panic as i32)
}

/// Read up to `len` bytes of file `ino` at `offset` into `buf`. Returns the
/// number of bytes read (>= 0) or a negative error.
///
/// # Safety
///
/// `handle` must be from [`extfs_open`]; `buf` must point to at least `len`
/// writable bytes.
#[no_mangle]
pub unsafe extern "C" fn extfs_read(
    handle: *mut ExtfsHandle,
    ino: u64,
    offset: u64,
    buf: *mut c_void,
    len: usize,
) -> isize {
    guarded(|| -> isize {
        let h = match handle_ref(handle) {
            Some(h) => h,
            None => return isize_err(ExtfsError::InvalidName),
        };
        if buf.is_null() && len != 0 {
            return isize_err(ExtfsError::InvalidName);
        }
        let slice = core::slice::from_raw_parts_mut(buf as *mut u8, len);
        match h.fs.read_file(ino, offset, slice) {
            Ok(n) => n as isize,
            Err(e) => isize_err(e),
        }
    })
    .unwrap_or(ExtfsErrorCode::Panic as isize)
}

/// Read the target of symlink `ino` into `buf`. Returns the number of bytes
/// written (>= 0) or a negative error. If the target is longer than `buf_len`
/// it is truncated to fit.
///
/// # Safety
///
/// `handle` must be from [`extfs_open`]; `buf` must point to at least
/// `buf_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn extfs_readlink(
    handle: *mut ExtfsHandle,
    ino: u64,
    buf: *mut c_void,
    buf_len: usize,
) -> isize {
    guarded(|| -> isize {
        let h = match handle_ref(handle) {
            Some(h) => h,
            None => return isize_err(ExtfsError::InvalidName),
        };
        if buf.is_null() && buf_len != 0 {
            return isize_err(ExtfsError::InvalidName);
        }
        let target = match h.fs.readlink(ino) {
            Ok(t) => t,
            Err(e) => return isize_err(e),
        };
        let n = target.len().min(buf_len);
        if n != 0 {
            let dst = core::slice::from_raw_parts_mut(buf as *mut u8, n);
            dst.copy_from_slice(&target[..n]);
        }
        n as isize
    })
    .unwrap_or(ExtfsErrorCode::Panic as isize)
}
