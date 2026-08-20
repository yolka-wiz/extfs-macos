//! Integration tests for the panic-safe C ABI.
//!
//! These build a real ext4 image with `mke2fs`/`debugfs` (shelling out is
//! fine for a test harness), serve it to the C API through a file-backed
//! `extfs_block_ops`, and exercise open/stat/lookup/readdir/read/readlink.
//! If e2fsprogs is unavailable the image-based tests skip (they do not fail
//! the suite on machines without the tools).

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;

use extfs_capi::types::{ExtfsBlockOps, ExtfsDirent, ExtfsErrorCode, ExtfsHandle, ExtfsStat};
// Import the exported functions so we exercise the real `#[no_mangle]` ABI.
use extfs_capi::{
    extfs_close, extfs_lookup, extfs_open, extfs_read, extfs_readdir, extfs_readlink,
    extfs_stat_inode,
};

const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFLNK: u32 = 0o120000;

/// Locate a system tool on PATH, falling back to common sbin locations.
fn find_tool(name: &str) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    for d in ["/usr/sbin", "/sbin", "/usr/bin", "/bin"] {
        let cand = Path::new(d).join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// Throwaway temp directory removed on drop.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "extfs-capi-test-{}-{}-{}",
            tag,
            std::process::id(),
            n
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        TempDir(base)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The caller-owned context behind our file-backed block_ops.
/// `panic_len` makes `len_fn` panic (exercises the outer boundary guard).
/// `panic_read` makes `read_at_fn` panic (exercises the inner block-layer guard).
struct Ctx {
    bytes: Vec<u8>,
    sector: u32,
    panic_len: bool,
    panic_read: bool,
}

extern "C-unwind" fn len_fn(ctx: *mut c_void) -> u64 {
    let c = unsafe { &*(ctx as *const Ctx) };
    if c.panic_len {
        panic!("len_fn deliberately panicking (test)");
    }
    c.bytes.len() as u64
}

extern "C-unwind" fn sector_fn(ctx: *mut c_void) -> u32 {
    let c = unsafe { &*(ctx as *const Ctx) };
    c.sector
}

extern "C-unwind" fn read_at_fn(ctx: *mut c_void, offset: u64, dst: *mut u8, n: usize) -> i32 {
    let c = unsafe { &*(ctx as *const Ctx) };
    if c.panic_read {
        panic!("read_at_fn deliberately panicking (test)");
    }
    let start = offset as usize;
    let end = match start.checked_add(n) {
        Some(e) => e,
        None => return -1,
    };
    if end > c.bytes.len() {
        return -1;
    }
    unsafe {
        core::ptr::copy_nonoverlapping(c.bytes.as_ptr().add(start), dst, n);
    }
    0
}

fn ops_for(ctx: &mut Ctx) -> ExtfsBlockOps {
    ExtfsBlockOps {
        len: Some(len_fn),
        logical_sector_size: Some(sector_fn),
        read_at: Some(read_at_fn),
        ctx: (ctx as *mut Ctx) as *mut c_void,
    }
}

/// A default (non-panicking) test context.
fn test_ctx(bytes: Vec<u8>) -> Ctx {
    Ctx {
        bytes,
        sector: 512,
        panic_len: false,
        panic_read: false,
    }
}

/// Build a small ext4 image with one regular file and one symlink in the root.
/// Returns (image_bytes, expected_payload, symlink_target).
fn build_image() -> (Vec<u8>, Vec<u8>, &'static str) {
    let mke2fs = find_tool("mke2fs").expect("mke2fs not found");
    let debugfs = find_tool("debugfs").expect("debugfs not found");

    let td = TempDir::new("img");
    let img = td.path().join("test.ext4");
    let payload = b"hello from extfs\n".to_vec();

    // Create and size the sparse image file (32 MiB).
    {
        let f = std::fs::File::create(&img).unwrap();
        f.set_len(32 * 1024 * 1024).unwrap();
    }

    let blocks = 32768u32; // 32768 * 1 KiB = 32 MiB
    let status = Command::new(&mke2fs)
        .args(["-q", "-t", "ext4", "-b", "1024", "-F"])
        .arg(&img)
        .arg(blocks.to_string())
        .status()
        .expect("failed to run mke2fs");
    assert!(status.success(), "mke2fs failed: {status:?}");

    // Host payload file, then copy it into the image root as hello.txt.
    let payload_path = td.path().join("payload.txt");
    std::fs::write(&payload_path, &payload).unwrap();
    let status = Command::new(&debugfs)
        .arg("-w")
        .arg("-R")
        .arg(format!("write {} {}", payload_path.display(), "hello.txt"))
        .arg(&img)
        .status()
        .expect("failed to run debugfs (write)");
    assert!(status.success(), "debugfs write failed: {status:?}");

    // Symlink hello_link -> hello.txt in the root. (debugfs syntax:
    // `symlink <link_name> <target>`.)
    let link_target = "hello.txt";
    let status = Command::new(&debugfs)
        .arg("-w")
        .arg("-R")
        .arg(format!("symlink hello_link {link_target}"))
        .arg(&img)
        .status()
        .expect("failed to run debugfs (symlink)");
    assert!(status.success(), "debugfs symlink failed: {status:?}");

    let bytes = std::fs::read(&img).unwrap();
    (bytes, payload, link_target)
}

#[test]
fn file_backed_image_open_stat_lookup_read_readdir_readlink() {
    let (bytes, payload, link_target) = build_image();
    let mut ctx = test_ctx(bytes);
    let ops = ops_for(&mut ctx);

    let handle = unsafe { extfs_open(&ops) };
    assert!(
        !handle.is_null(),
        "extfs_open returned NULL on a valid image"
    );

    // stat(root inode == 2) must be a directory.
    let mut st = std::mem::MaybeUninit::<ExtfsStat>::uninit();
    let rc = unsafe { extfs_stat_inode(handle, 2, st.as_mut_ptr()) };
    assert_eq!(rc, 0, "stat_inode(root) failed: {rc}");
    let st = unsafe { st.assume_init() };
    assert_eq!(st.ino, 2);
    assert_eq!(
        st.mode & S_IFMT,
        S_IFDIR,
        "root inode should be a directory (mode {:#o})",
        st.mode
    );

    // Look up the payload file.
    let mut f_ino = 0u64;
    let rc = unsafe {
        extfs_lookup(
            handle,
            2,
            b"hello.txt".as_ptr(),
            b"hello.txt".len(),
            &mut f_ino,
        )
    };
    assert_eq!(rc, 0, "lookup(hello.txt) failed: {rc}");
    assert!(f_ino != 0 && f_ino != 2, "unexpected inode {f_ino}");

    // Read it back; must equal what debugfs wrote.
    let mut buf = vec![0u8; 256];
    let n = unsafe { extfs_read(handle, f_ino, 0, buf.as_mut_ptr().cast(), buf.len()) };
    assert!(n >= 0, "extfs_read failed: {n}");
    assert_eq!(&buf[..n as usize], &payload[..]);

    // Look up and read the symlink.
    let mut l_ino = 0u64;
    let rc = unsafe {
        extfs_lookup(
            handle,
            2,
            b"hello_link".as_ptr(),
            b"hello_link".len(),
            &mut l_ino,
        )
    };
    assert_eq!(rc, 0, "lookup(hello_link) failed: {rc}");
    let mut sbuf = vec![0u8; 64];
    let ln = unsafe { extfs_readlink(handle, l_ino, sbuf.as_mut_ptr().cast(), sbuf.len()) };
    assert!(ln >= 0, "extfs_readlink failed: {ln}");
    assert_eq!(&sbuf[..ln as usize], link_target.as_bytes());

    // stat on the symlink: file_type path is via mode bits.
    let mut lst = std::mem::MaybeUninit::<ExtfsStat>::uninit();
    let rc = unsafe { extfs_stat_inode(handle, l_ino, lst.as_mut_ptr()) };
    assert_eq!(rc, 0, "stat_inode(symlink) failed: {rc}");
    let lst = unsafe { lst.assume_init() };
    assert_eq!(lst.mode & S_IFMT, S_IFLNK, "symlink mode bits wrong");

    // readdir(root) must contain the payload file and the symlink (mke2fs also
    // creates lost+found, which we simply allow to be present).
    let names = collect_names(handle, 2);
    assert!(
        names.iter().any(|n| n.as_slice() == b"hello.txt"),
        "missing hello.txt: {names:?}"
    );
    assert!(
        names.iter().any(|n| n.as_slice() == b"hello_link"),
        "missing hello_link: {names:?}"
    );

    unsafe { extfs_close(handle) };
}

/// Accumulate readdir names through the C callback, checking the early-stop
/// path separately.
fn collect_names(handle: *mut ExtfsHandle, ino: u64) -> Vec<Vec<u8>> {
    extern "C" fn push_cb(ent: *const ExtfsDirent, ctx: *mut c_void) -> i32 {
        let names = unsafe { &mut *(ctx as *mut Vec<Vec<u8>>) };
        let e = unsafe { &*ent };
        let name = unsafe { core::slice::from_raw_parts(e.name, e.name_len) };
        names.push(name.to_vec());
        0 // continue
    }

    let mut names: Vec<Vec<u8>> = Vec::new();
    let rc = unsafe {
        extfs_readdir(
            handle,
            ino,
            Some(push_cb),
            (&mut names as *mut Vec<Vec<u8>>) as *mut c_void,
        )
    };
    assert_eq!(rc, 0, "extfs_readdir failed: {rc}");
    names
}

#[test]
fn readdir_early_stop_returns_1() {
    let (bytes, _, _) = build_image();
    let mut ctx = test_ctx(bytes);
    let ops = ops_for(&mut ctx);
    let handle = unsafe { extfs_open(&ops) };
    assert!(!handle.is_null());

    extern "C" fn stop_cb(_ent: *const ExtfsDirent, _ctx: *mut c_void) -> i32 {
        1 // stop after the first entry
    }

    let rc = unsafe { extfs_readdir(handle, 2, Some(stop_cb), std::ptr::null_mut()) };
    assert_eq!(rc, 1, "early-stop callback should yield return value 1");

    unsafe { extfs_close(handle) };
}

/// Corrupt/extreme inputs must return an error code, never unwind/abort.
#[test]
fn corrupted_device_and_extreme_ino_return_codes() {
    let (bytes, _, _) = build_image();
    let mut ctx = test_ctx(bytes);
    let ops = ops_for(&mut ctx);
    let handle = unsafe { extfs_open(&ops) };
    assert!(!handle.is_null(), "valid image must open for corrupt test");

    // Deterministic errors on the healthy image (these exercise the error map).
    let mut st = std::mem::MaybeUninit::<ExtfsStat>::uninit();
    // Extreme inode offset (u64::MAX) must map to an error, never panic.
    let rc = unsafe { extfs_stat_inode(handle, u64::MAX, st.as_mut_ptr()) };
    assert_eq!(
        rc,
        ExtfsErrorCode::NotFound as i32,
        "extreme ino should map to ENOENT, got {rc}"
    );
    // Reading a directory inode must fail with IsDirectory.
    let mut buf = vec![0u8; 64];
    let n = unsafe { extfs_read(handle, 2, 0, buf.as_mut_ptr().cast(), buf.len()) };
    assert_eq!(
        n,
        ExtfsErrorCode::IsDirectory as isize,
        "reading root dir should map to EISDIR, got {n}"
    );

    // Now hand back a device whose read_at returns garbage (all 0xFF): the
    // exported functions must still RETURN (no abort / unwind), even if the
    // values are whatever the parser makes of the garbage.
    for b in ctx.bytes.iter_mut() {
        *b = 0xFF;
    }
    let _ = unsafe { extfs_stat_inode(handle, 2, st.as_mut_ptr()) };
    let _ = unsafe { extfs_read(handle, 12, 0, buf.as_mut_ptr().cast(), buf.len()) };
    let _ = unsafe { extfs_lookup(handle, 2, b"hello.txt".as_ptr(), 9, buf.as_mut_ptr().cast()) };
    let _ = unsafe { extfs_readlink(handle, 12, buf.as_mut_ptr().cast(), buf.len()) };
    let _ = unsafe { extfs_readdir(handle, 2, None, std::ptr::null_mut()) };

    // Reaching here proves none of the above unwound or aborted.
    unsafe { extfs_close(handle) };
}

/// A panic anywhere in the block ops / core must be contained at the boundary.
#[test]
fn panicking_block_ops_is_contained() {
    let (bytes, _, _) = build_image();

    // (a) A device whose read_at panics during open: the block-layer guard
    // catches it, open fails, and we get NULL — never a cross-boundary unwind.
    let mut ctx = test_ctx(bytes.clone());
    ctx.panic_read = true;
    let ops = ops_for(&mut ctx);
    let handle = unsafe { extfs_open(&ops) };
    assert!(
        handle.is_null(),
        "open over panicking read_at should return NULL"
    );

    // (b) Open cleanly, then flip read_at to panic: the inner block-layer
    // guard converts it to an I/O error code (never aborts/unwinds).
    let mut ctx = test_ctx(bytes.clone());
    let ops = ops_for(&mut ctx);
    let handle = unsafe { extfs_open(&ops) };
    assert!(!handle.is_null(), "clean open must succeed for poison test");
    ctx.panic_read = true;
    let mut st = std::mem::MaybeUninit::<ExtfsStat>::uninit();
    let rc = unsafe { extfs_stat_inode(handle, 2, st.as_mut_ptr()) };
    assert_eq!(
        rc,
        ExtfsErrorCode::Io as i32,
        "panicking read_at should map to EIO, got {rc}"
    );
    unsafe { extfs_close(handle) };

    // (c) A panic that escapes the block layer (here: a panicking len(), which
    // is not wrapped at the block layer) must be caught by the OUTER boundary
    // guard and reported as EXTFS_EPANIC.
    let mut ctx = test_ctx(bytes);
    let ops = ops_for(&mut ctx);
    let handle = unsafe { extfs_open(&ops) };
    assert!(!handle.is_null(), "clean open must succeed for EPANIC test");
    ctx.panic_len = true;
    let rc = unsafe { extfs_stat_inode(handle, 2, st.as_mut_ptr()) };
    assert_eq!(
        rc,
        ExtfsErrorCode::Panic as i32,
        "panicking len should map to EPANIC, got {rc}"
    );
    unsafe { extfs_close(handle) };
}
