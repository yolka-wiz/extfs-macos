//! C ABI value types shared across the boundary.

/// Opaque handle to an opened filesystem. Defined as `()` (zero-sized marker);
/// adapters never dereference it directly.
#[repr(C)]
pub struct ExtfsHandle {
    _private: [u8; 0],
}

/// Minimal stat result mirroring POSIX fields the adapters need.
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

/// Directory entry passed to the readdir callback.
#[repr(C)]
pub struct ExtfsDirent {
    pub ino: u64,
    /// File type (uses ext on-disk `d_type` values 1..=7).
    pub file_type: u8,
    /// Name bytes (not NUL-terminated; length in `name_len`).
    pub name: *const u8,
    pub name_len: usize,
}

/// Return-code convention shared with the C header: 0 = OK, negative = error
/// (see `extfs_error_t` enum values in `include/extfs.h`).
pub type ExtfsErrorCode = i32;
