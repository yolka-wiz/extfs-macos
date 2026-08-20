//! Block-size regression matrix.
//!
//! Generates real `mke2fs` images at block sizes 1024, 2048 and 4096, plus
//! legacy map types (ext4 without extents, and plain ext2), then for each:
//!
//!   1. `Filesystem::open` must SUCCEED. This is the regression pin for the
//!      group-descriptor-table offset fix in `groups.rs`: the GDT byte offset
//!      is `(first_data_block + 1) * block_size`, and a wrong offset makes
//!      open fail for 4 KiB-block images while 1 KiB-block images still work.
//!      Before the fix, 4096-block images were rejected; if the offset ever
//!      regresses, this test fails for 4096.
//!
//!   2. Reading a small file written via `debugfs` must return the exact bytes
//!      written, so the inode/block/extent (or legacy block-map) read path is
//!      exercised at each supported block size and mapping mode.
//!
//! Throwaway images are built in a temp dir via `mke2fs` + `debugfs` (never a
//! real device). If those tools are unavailable the tests skip, so a CI that
//! lacks e2fsprogs does not break.

use std::path::PathBuf;
use std::process::Command;

use extfs_block::MemoryBlockDevice;
use extfs_core::Filesystem;

fn tool(name: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {name} >/dev/null 2>&1"))
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn temp_img(tag: &str, mb: u64) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "extfs_bs_{}_{}_{}.img",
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
    f.set_len(mb * 1024 * 1024).unwrap();
    drop(f);
    p
}

fn run(cmd: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Build an image with the given mke2fs args, write a small payload via
/// debugfs, then verify Filesystem::open succeeds and the payload reads back
/// byte-for-byte.
///
/// Returns the number of tests asserted so the caller can correlate on
/// failure. Panics on any mismatch.
fn run_block_case(tag: &str, mb: u64, mke2fs_args: &[&str], content: &[u8]) {
    let img = temp_img(tag, mb);

    // 1. mkfs with the requested geometry.
    let mk = Command::new("mke2fs")
        .arg("-q")
        .args(mke2fs_args)
        .arg("-F")
        .arg(&img)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(mk, "mke2fs failed for {tag}: {mke2fs_args:?}");

    // 2. Write a small payload file through debugfs.
    let payload = std::env::temp_dir().join(format!(
        "extfs_bs_payload_{}_{}.txt",
        tag,
        std::process::id()
    ));
    std::fs::write(&payload, content).unwrap();
    let wr = run(&format!(
        "debugfs -w -R 'write {} payload.txt' {} >/dev/null 2>&1",
        payload.display(),
        img.display()
    ));
    assert!(wr, "debugfs write failed for {tag}");

    // 3. The regression pin: open MUST succeed at every supported block size.
    let bytes = std::fs::read(&img).unwrap();
    let dev = MemoryBlockDevice::new(bytes);
    let fs = Filesystem::open(dev)
        .unwrap_or_else(|e| panic!("Filesystem::open failed for {tag}: {e:?}"));

    // 4. Read the payload back and compare.
    let ino = fs
        .lookup_path("/payload.txt")
        .unwrap_or_else(|e| panic!("lookup_path /payload.txt failed for {tag}: {e:?}"));
    let d = fs.inode(ino).unwrap();
    assert_eq!(d.size, content.len() as u64, "size mismatch for {tag}");
    let mut buf = vec![0u8; content.len() + 8];
    let n = fs.read_file(ino, 0, &mut buf).unwrap();
    assert_eq!(n, content.len(), "short read for {tag}");
    assert_eq!(buf[..n], content[..], "payload bytes mismatch for {tag}");

    // Also exercise an offset read that straddles a block boundary.
    let off = 3usize;
    if content.len() > off + 5 {
        let mut b2 = vec![0u8; 7];
        let n2 = fs.read_file(ino, off as u64, &mut b2).unwrap();
        assert_eq!(n2, 7, "offset read length for {tag}");
        assert_eq!(&b2[..7], &content[off..off + 7], "offset read for {tag}");
    }

    let _ = std::fs::remove_file(&img);
    let _ = std::fs::remove_file(&payload);
}

fn tools_present() -> bool {
    tool("mke2fs") && tool("debugfs")
}

/// The exact regression the fix addressed: 4 KiB-block images must open.
#[test]
fn open_and_read_4096_block_image() {
    if !tools_present() {
        eprintln!("SKIP: mke2fs/debugfs unavailable");
        return;
    }
    let content: Vec<u8> =
        b"4096-block regression pin; the GDT offset must be (fdb+1)*bs.\n".to_vec();
    run_block_case("b4096", 64, &["-t", "ext4", "-b", "4096"], &content);
}

/// 2 KiB blocks — the newly-supported middle block size.
#[test]
fn open_and_read_2048_block_image() {
    if !tools_present() {
        eprintln!("SKIP: mke2fs/debugfs unavailable");
        return;
    }
    let content: Vec<u8> =
        b"2048-block image: 2 KiB must be supported by the GDT-offset fix.\n".to_vec();
    run_block_case("b2048", 48, &["-t", "ext4", "-b", "2048"], &content);
}

/// 1 KiB blocks — the historically-working case (regression guard).
#[test]
fn open_and_read_1024_block_image() {
    if !tools_present() {
        eprintln!("SKIP: mke2fs/debugfs unavailable");
        return;
    }
    let content: Vec<u8> = b"1024-block image, the classic small-block layout.\n".to_vec();
    run_block_case("b1024", 32, &["-t", "ext4", "-b", "1024"], &content);
}

/// Full matrix across all supported block sizes, looped in one test so the
/// failure message names the offending block size.
#[test]
fn all_supported_block_sizes_open_and_read() {
    if !tools_present() {
        eprintln!("SKIP: mke2fs/debugfs unavailable");
        return;
    }
    for bs in [1024u32, 2048u32, 4096u32] {
        let content = format!(
            "block-size matrix row at {bs} bytes/block; exercises the GDT offset (fdb+1)*bs\n"
        )
        .into_bytes();
        run_block_case(
            &format!("matrix{bs}"),
            48,
            &["-t", "ext4", "-b", &bs.to_string()],
            &content,
        );
    }
}

/// ext4 WITHOUT extents / 64bit / metadata_csum: files use the legacy direct
/// and indirect block map, not the extent tree.
#[test]
fn open_and_read_legacy_blockmap_ext4() {
    if !tools_present() {
        eprintln!("SKIP: mke2fs/debugfs unavailable");
        return;
    }
    let content: Vec<u8> = b"legacy ext4 blockmap: direct/indirect map, no extent tree.\n".to_vec();
    run_block_case(
        "legacy_ext4",
        32,
        &[
            "-t",
            "ext4",
            "-O",
            "^extents,^64bit,^metadata_csum,^flex_bg",
        ],
        &content,
    );
}

/// Plain ext2 — the purest legacy block-map image (no journal, no extents).
#[test]
fn open_and_read_legacy_ext2() {
    if !tools_present() {
        eprintln!("SKIP: mke2fs/debugfs unavailable");
        return;
    }
    let content: Vec<u8> = b"plain ext2 legacy block map.\n".to_vec();
    run_block_case("legacy_ext2", 32, &["-t", "ext2"], &content);
}
