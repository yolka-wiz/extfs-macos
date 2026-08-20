//! Phase 3 end-to-end differential test.
//!
//! Generates a real ext4 image with `mke2fs`, populates a file with `debugfs`,
//! then reads it back through the Rust core's inode/block/extent read path and
//! compares bytes to what was written. This exercises superblock parsing, group
//! descriptors, inode lookup, and extent reads against a genuine filesystem
//! produced by e2fsprogs — the same fixture source CI uses.
//!
//! These tests shell out to `mke2fs`/`debugfs` on a throwaway file in a temp
//! dir (never a real/valuable device). If the tools are unavailable, the tests
//! silently skip so a Linux CI without e2fsprogs does not break.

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
        "extfs_e2e_{}_{}_{}.img",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_file(&p);
    // Create a sparse file of `mb` megabytes.
    let f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&p)
        .unwrap();
    f.set_len(mb * 1024 * 1024).unwrap();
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

fn run_out(cmd: &str) -> (bool, String) {
    let out = Command::new("sh").arg("-c").arg(cmd).output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
    )
}

fn read_image_bytes(path: &PathBuf) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

/// Find an inode number by name using `debugfs`.
fn inode_of(path: &str, name: &str) -> Option<u64> {
    let (ok, out) = run_out(&format!("debugfs -R 'stat {name}' {path} 2>/dev/null"));
    if !ok {
        return None;
    }
    for line in out.lines() {
        if let Some(v) = line.strip_prefix("Inode: ") {
            if let Some(num) = v.split_whitespace().next() {
                return num.parse().ok();
            }
        }
    }
    None
}

fn main_tools_present() -> bool {
    tool("mke2fs") && tool("debugfs")
}

#[test]
fn reads_populated_ext4_file_bytes() {
    if !main_tools_present() {
        eprintln!("SKIP: mke2fs/debugfs unavailable");
        return;
    }
    let img = temp_img("read", 32);
    // mkfs
    assert!(
        run(&format!(
            "mke2fs -q -t ext4 -F {} >/dev/null 2>&1",
            img.display()
        )),
        "mke2fs failed"
    );

    // Populate a payload file.
    let content = b"payload 1234567890 |
extfs differential read test content spanning\nmultiple lines\n"
        .to_vec();
    let tmpf = std::env::temp_dir().join(format!("extfs_payload_{}.txt", std::process::id()));
    std::fs::write(&tmpf, &content).unwrap();
    assert!(
        run(&format!(
            "debugfs -w -R 'write {} payload.txt' {} >/dev/null 2>&1",
            tmpf.display(),
            img.display()
        )),
        "debugfs write failed"
    );

    let ino =
        inode_of(&img.display().to_string(), "payload.txt").expect("should find payload.txt inode");
    assert!(ino > 0);

    let bytes = read_image_bytes(&img);
    let dev = MemoryBlockDevice::new(bytes);
    let fs = Filesystem::open(dev).unwrap();

    // Full read must match the payload exactly, including size.
    let d = fs.inode(ino).unwrap();
    assert_eq!(d.size, content.len() as u64);
    let mut buf = vec![0u8; content.len() + 16];
    let n = fs.read_file(ino, 0, &mut buf).unwrap();
    assert_eq!(n, content.len());
    assert_eq!(&buf[..n], &content[..]);

    // Offset reads across block boundaries.
    let mut b2 = vec![0u8; 7];
    let n2 = fs.read_file(ino, 5, &mut b2).unwrap();
    assert_eq!(n2, 7);
    assert_eq!(&b2[..7], &content[5..12]);

    // Read past EOF returns short/zero.
    let mut b3 = vec![0u8; 4];
    let n3 = fs.read_file(ino, content.len() as u64, &mut b3).unwrap();
    assert_eq!(n3, 0);

    let _ = std::fs::remove_file(&img);
    let _ = std::fs::remove_file(&tmpf);
}

#[test]
fn rejects_directory_read_and_missing_inode() {
    if !main_tools_present() {
        eprintln!("SKIP: mke2fs/debugfs unavailable");
        return;
    }
    let img = temp_img("dir", 32);
    assert!(run(&format!(
        "mke2fs -q -t ext4 -F {} >/dev/null 2>&1",
        img.display()
    )));
    let bytes = read_image_bytes(&img);
    let dev = MemoryBlockDevice::new(bytes);
    let fs = Filesystem::open(dev).unwrap();

    // Root (inode 2) is a directory -> reading it must error.
    let root = fs.inode(2).unwrap();
    assert!(root.is_dir());
    let mut buf = [0u8; 8];
    assert!(fs.read_file(2, 0, &mut buf).is_err());

    // A huge inode number -> not found.
    assert!(fs.inode(u32::MAX as u64 + 1).is_err());

    let _ = std::fs::remove_file(&img);
}

#[test]
fn walks_directory_tree_symlinks_and_paths() {
    if !main_tools_present() {
        eprintln!("SKIP: mke2fs/debugfs unavailable");
        return;
    }
    let img = temp_img("walk", 32);
    assert!(run(&format!(
        "mke2fs -q -t ext4 -F {} >/dev/null 2>&1",
        img.display()
    )));

    // Build a tree: /dir/sub/file.txt , /dir/link -> sub/file.txt , /top.txt
    let p1 = std::env::temp_dir().join(format!("extfs_walk_a_{}.txt", std::process::id()));
    let p2 = std::env::temp_dir().join(format!("extfs_walk_b_{}.txt", std::process::id()));
    std::fs::write(&p1, b"alpha content\n").unwrap();
    std::fs::write(&p2, b"beta content 42\n").unwrap();
    assert!(run(&format!(
        "debugfs -w -R 'mkdir /dir' {} >/dev/null 2>&1",
        img.display()
    )));
    assert!(run(&format!(
        "debugfs -w -R 'mkdir /dir/sub' {} >/dev/null 2>&1",
        img.display()
    )));
    assert!(run(&format!(
        "debugfs -w -R 'write {} /dir/sub/file.txt' {} >/dev/null 2>&1",
        p1.display(),
        img.display()
    )));
    assert!(run(&format!(
        "debugfs -w -R 'write {} /top.txt' {} >/dev/null 2>&1",
        p2.display(),
        img.display()
    )));
    assert!(run(&format!(
        "debugfs -w -R 'symlink /dir/link sub/file.txt' {} >/dev/null 2>&1",
        img.display()
    )));

    let bytes = read_image_bytes(&img);
    let dev = MemoryBlockDevice::new(bytes);
    let fs = Filesystem::open(dev).unwrap();

    // Root readdir must include dir/, top.txt.
    let names: Vec<String> = fs
        .readdir(2)
        .unwrap()
        .iter()
        .map(|e| String::from_utf8_lossy(&e.name).into_owned())
        .collect();
    assert!(names.contains(&"dir".to_string()), "root listing {names:?}");
    assert!(
        names.contains(&"top.txt".to_string()),
        "root listing {names:?}"
    );

    // Lookup paths.
    let top = fs.lookup_path("/top.txt").unwrap();
    let d = fs.inode(top).unwrap();
    assert!(d.is_regular());
    let mut buf = vec![0u8; 64];
    let n = fs.read_file(top, 0, &mut buf).unwrap();
    assert_eq!(&buf[..n], b"beta content 42\n");

    let deep = fs.lookup_path("/dir/sub/file.txt").unwrap();
    let mut buf2 = vec![0u8; 64];
    let n2 = fs.read_file(deep, 0, &mut buf2).unwrap();
    assert_eq!(&buf2[..n2], b"alpha content\n");

    // Symlink resolution: lookup_path follows /dir/link to its target file.
    let link = fs.lookup_path("/dir/link").expect("symlink resolves");
    assert_eq!(
        link, deep,
        "symlink /dir/link should resolve to file.txt inode"
    );
    // The raw symlink inode (unfollowed) exposes the target string.
    let dir_ino = fs.lookup_path("/dir").unwrap();
    let link_ino = fs.lookup(dir_ino, b"link").expect("raw link entry exists");
    let target = fs.readlink(link_ino).unwrap();
    assert_eq!(target, b"sub/file.txt");

    // Directory node must not be readable as a file.
    let dir_ino = fs.lookup_path("/dir").unwrap();
    assert!(fs.read_file(dir_ino, 0, &mut [0u8; 8]).is_err());

    let _ = std::fs::remove_file(&img);
    let _ = std::fs::remove_file(&p1);
    let _ = std::fs::remove_file(&p2);
}
