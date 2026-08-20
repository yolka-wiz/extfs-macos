//! Validation-pass tests for the extfs core.
//!
//! Builds genuine ext2/ext4 images with `mke2fs`, asserts a clean image opens,
//! then directly corrupts specific on-disk fields (a group descriptor's
//! inode_table / block_bitmap, and the superblock's blocks_count) and asserts
//! `Filesystem::open` returns `Err(ExtfsError::Corrupt)` — never a panic and
//! never an `Ok`. Also verifies the "all valid passes" invariant across the
//! 1024 and 4096 block sizes.
//!
//! If `mke2fs` is unavailable the tests skip, so a Linux CI without e2fsprogs
//! does not break.

use std::path::PathBuf;
use std::process::Command;

use extfs_block::MemoryBlockDevice;
use extfs_core::{ExtfsError, Filesystem};

// mke2fs often lives in /sbin|/usr/sbin, which may not be on the PATH of the
// test process (e.g. non-login shells). Ensure it is reachable so tests run.
fn ensure_tools() {
    let path = std::env::var("PATH").unwrap_or_default();
    if !path.split(':').any(|p| p == "/sbin" || p == "/usr/sbin") {
        std::env::set_var("PATH", format!("{path}:/sbin:/usr/sbin"));
    }
}

fn tool(name: &str) -> bool {
    ensure_tools();
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {name} >/dev/null 2>&1"))
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn temp_img(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "extfs_val_{}_{}_{}.img",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_file(&p);
    let f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&p)
        .unwrap();
    f.set_len(32 * 1024 * 1024).unwrap();
    drop(f);
    p
}

fn mke2fs(path: &PathBuf, block_size: u32) -> bool {
    ensure_tools();
    Command::new("mke2fs")
        .args(["-q", "-t", "ext4", "-F", "-b", &block_size.to_string()])
        .arg(path)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Open an image, discarding the Filesystem on success (we only care whether
/// open succeeds or returns a Corrupt error) so we never need `Debug` on
/// `Filesystem`.
fn open_image(bytes: Vec<u8>) -> Result<(), ExtfsError> {
    Filesystem::open(MemoryBlockDevice::new(bytes)).map(|_| ())
}

/// A freshly built, unmodified mke2fs image must open cleanly.
#[test]
fn valid_unmodified_image_opens() {
    if !tool("mke2fs") {
        eprintln!("SKIP: mke2fs unavailable");
        return;
    }
    let img = temp_img("valid");
    assert!(mke2fs(&img, 4096), "mke2fs failed");
    let bytes = std::fs::read(&img).unwrap();
    let _ = std::fs::remove_file(&img);
    match open_image(bytes) {
        Ok(_) => {}
        Err(e) => panic!("valid image rejected with {e:?}"),
    }
}

/// The "all valid passes" invariant must hold across 1024 and 4096 block
/// sizes.
#[test]
fn all_block_sizes_valid_pass() {
    if !tool("mke2fs") {
        eprintln!("SKIP: mke2fs unavailable");
        return;
    }
    for bs in [1024u32, 4096u32] {
        let img = temp_img(&format!("bs{}", bs));
        assert!(mke2fs(&img, bs), "mke2fs (bs={bs}) failed");
        let bytes = std::fs::read(&img).unwrap();
        let _ = std::fs::remove_file(&img);
        match open_image(bytes) {
            Ok(_) => {}
            Err(e) => panic!("valid image (bs={bs}) rejected with {e:?}"),
        }
    }
}

/// Byte offset of the on-disk group descriptor table.
///
/// The superblock is always at byte 1024; the GDT begins in the block right
/// after the superblock's block, i.e. `(first_data_block + 1) * block_size`
/// (2048 for 1 KiB blocks where first_data_block==1; `block_size` for larger
/// blocks where first_data_block==0). Empirically verified against mke2fs.
fn gdt_offset(bytes: &[u8]) -> u32 {
    let sb = 1024usize;
    let first_data_block = u32::from_le_bytes([
        bytes[sb + 0x14],
        bytes[sb + 0x15],
        bytes[sb + 0x16],
        bytes[sb + 0x17],
    ]);
    let block_size = 1024u32
        << u32::from_le_bytes([
            bytes[sb + 0x18],
            bytes[sb + 0x19],
            bytes[sb + 0x1a],
            bytes[sb + 0x1b],
        ]);
    (first_data_block + 1) * block_size
}

/// Corrupt group 0's inode_table (set the low 32 bits to a huge block number).
/// This must surface as Err(Corrupt) at open, never a panic.
#[test]
fn corrupt_inode_table_block_returns_err() {
    if !tool("mke2fs") {
        eprintln!("SKIP: mke2fs unavailable");
        return;
    }
    let img = temp_img("itable");
    assert!(mke2fs(&img, 4096));
    let mut bytes = std::fs::read(&img).unwrap();
    // Group descriptor 0's inode_table low 32 bits live at GDT offset 8.
    let gdt = gdt_offset(&bytes) as usize;
    bytes[gdt + 8..gdt + 12].copy_from_slice(&u32::MAX.to_le_bytes());
    let _ = std::fs::remove_file(&img);
    match open_image(bytes) {
        Err(ExtfsError::Corrupt(msg)) => {
            assert!(
                msg.contains("inode_table"),
                "message should name field: {msg}"
            );
        }
        other => panic!("expected Err(Corrupt), got {other:?}"),
    }
}

/// Corrupt group 0's block_bitmap to 0 (invalid: must be non-zero).
#[test]
fn corrupt_zero_block_bitmap_returns_err() {
    if !tool("mke2fs") {
        eprintln!("SKIP: mke2fs unavailable");
        return;
    }
    let img = temp_img("bmap");
    assert!(mke2fs(&img, 4096));
    let mut bytes = std::fs::read(&img).unwrap();
    // Descriptor 0's block_bitmap low 32 bits live at GDT offset 0.
    let gdt = gdt_offset(&bytes) as usize;
    bytes[gdt..gdt + 4].copy_from_slice(&0u32.to_le_bytes());
    let _ = std::fs::remove_file(&img);
    match open_image(bytes) {
        Err(ExtfsError::Corrupt(msg)) => {
            assert!(
                msg.contains("block_bitmap"),
                "message should name field: {msg}"
            );
        }
        other => panic!("expected Err(Corrupt), got {other:?}"),
    }
}

/// Corrupt the superblock's blocks_count (low 32 bits) to a huge value. The
/// validator (or the descriptor-table size guard) must reject it with
/// Err(Corrupt) — never a panic.
#[test]
fn corrupt_huge_blocks_count_returns_err() {
    if !tool("mke2fs") {
        eprintln!("SKIP: mke2fs unavailable");
        return;
    }
    let img = temp_img("bcount");
    assert!(mke2fs(&img, 4096));
    let mut bytes = std::fs::read(&img).unwrap();
    // Superblock blocks_count_lo is at superblock offset 0x04 (byte 1028).
    let sb = 1024usize;
    bytes[sb + 0x04..sb + 0x08].copy_from_slice(&u32::MAX.to_le_bytes());
    let _ = std::fs::remove_file(&img);
    match open_image(bytes) {
        Err(ExtfsError::Corrupt(_)) => {}
        other => panic!("expected Err(Corrupt), got {other:?}"),
    }
}

/// Corrupt the superblock's blocks_count to zero (below first_data_block and
/// yielding zero groups). Must be Err(Corrupt).
#[test]
fn corrupt_zero_blocks_count_returns_err() {
    if !tool("mke2fs") {
        eprintln!("SKIP: mke2fs unavailable");
        return;
    }
    let img = temp_img("bcount0");
    assert!(mke2fs(&img, 4096));
    let mut bytes = std::fs::read(&img).unwrap();
    let sb = 1024usize;
    bytes[sb + 0x04..sb + 0x08].copy_from_slice(&0u32.to_le_bytes());
    let _ = std::fs::remove_file(&img);
    match open_image(bytes) {
        Err(ExtfsError::Corrupt(_)) => {}
        other => panic!("expected Err(Corrupt), got {other:?}"),
    }
}
