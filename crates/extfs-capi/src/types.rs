//! C ABI value types shared across the boundary.
//!
//! Every type here is `#[repr(C)]` and mirrors `include/extfs.h` exactly.
//! Keep the two in sync: field order, widths, and the error-code values must
//! not diverge.

/// Opaque handle to an opened filesystem. Defined as a zero-sized opaque;
/// adapters never dereference it directly.
///
/// The real handle is fully defined in `lib.rs` (it owns the opened
/// [`extfs_core::Filesystem`]); this exports only the name so the C symbol
/// `extfs_handle` has a stable type.
#[repr(C)]
pub struct ExtfsHandle {
    _private: [u8; 0],
}

/// Result code for every exported function. 0 = OK, negative = error.
/// Mirrors `extfs_error_t` in `include/extfs.h`.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtfsErrorCode {
    Ok = 0,
    /// Underlying block-device I/O failed.
    Io = -1,
    /// On-disk structure was corrupt / violated an invariant.
    Corrupt = -2,
    /// A feature referenced on disk is unsupported by this build.
    UnsupportedFeature = -3,
    /// The named object does not exist.
    NotFound = -4,
    /// The object is not a directory.
    NotDirectory = -5,
    /// The object IS a directory where a file was expected.
    IsDirectory = -6,
    /// Access denied by mode / policy.
    PermissionDenied = -7,
    /// The operation needs write access (read-only filesystem).
    ReadOnly = -8,
    /// Invalid name / argument.
    InvalidName = -9,
    /// A checked offset / arithmetic overflow.
    Overflow = -10,
    /// Journal recovery required (dirty filesystem).
    JournalRecoveryRequired = -11,
    /// Not an ext2/ext3/ext4 filesystem.
    NotExt = -12,
    /// A Rust panic was caught at the C boundary and converted.
    Panic = -13,
}

/// Random-access block-device vtable, mirrors `extfs_block_ops`.
///
/// `read_at` must return 0 on success and nonzero (without partially mutating
/// `dst`) on failure. `ctx` is caller-owned and passed to every vtable call.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ExtfsBlockOps {
    pub len: Option<unsafe extern "C-unwind" fn(ctx: *mut core::ffi::c_void) -> u64>,
    pub logical_sector_size:
        Option<unsafe extern "C-unwind" fn(ctx: *mut core::ffi::c_void) -> u32>,
    pub read_at: Option<
        unsafe extern "C-unwind" fn(
            ctx: *mut core::ffi::c_void,
            offset: u64,
            dst: *mut u8,
            n: usize,
        ) -> i32,
    >,
    pub ctx: *mut core::ffi::c_void,
}

/// Minimal stat result mirroring POSIX fields the adapters need.
/// Mirrors `extfs_stat` in `include/extfs.h`.
#[repr(C)]
pub struct ExtfsStat {
    pub ino: u64,
    pub mode: u32,
    pub nlink: u32,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
    pub blocks: u64,
    pub atime: i64,
    pub mtime: i64,
    pub ctime: i64,
}

/// Directory entry passed to a readdir callback.
/// Mirrors `extfs_dirent` in `include/extfs.h` (`name` not NUL-terminated).
#[repr(C)]
pub struct ExtfsDirent {
    pub ino: u64,
    /// File type (uses ext on-disk `d_type` values 1..=7).
    pub file_type: u8,
    /// Name bytes (not NUL-terminated; length in `name_len`).
    pub name: *const u8,
    pub name_len: usize,
}

/// Convenience alias for the return type of exported functions.
pub type ExtfsReturn = i32;
