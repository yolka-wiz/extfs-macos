//! extfs-cat: read raw inode bytes from an extfs image.
//!
//! Usage: extfs-cat <image> <inode> <offset> [length]
//!
//! Reads the data of the given inode starting at `offset` and writes up to
//! `length` (or to EOF) bytes to stdout. Directories return an error. This is
//! the Phase 3 acceptance tool: its output is compared against Linux kernel
//! ext4 reads in the differential test.

use extfs_block::FileBlockDevice;
use extfs_core::Filesystem;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: extfs-cat <image> <inode> <offset> [length]");
        std::process::exit(2);
    }
    let image = &args[1];
    let ino: u64 = match args[2].parse() {
        Ok(v) => v,
        Err(_) => {
            eprintln!("error: invalid inode number '{}'", args[2]);
            std::process::exit(2);
        }
    };
    let offset: u64 = match args[3].parse() {
        Ok(v) => v,
        Err(_) => {
            eprintln!("error: invalid offset '{}'", args[3]);
            std::process::exit(2);
        }
    };
    let length: Option<u64> = args.get(4).map(|s| s.parse().unwrap_or(u64::MAX));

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
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };

    let inode = match fs.inode(ino) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("error: inode {ino}: {e}");
            std::process::exit(1);
        }
    };
    if inode.is_dir() {
        eprintln!("error: inode {ino} is a directory");
        std::process::exit(1);
    }

    let max = match length {
        Some(l) => l.min(inode.size.saturating_sub(offset)),
        None => inode.size.saturating_sub(offset),
    };
    let mut remaining = max;
    let mut cur = offset;
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        if remaining == 0 {
            break;
        }
        let want = (chunk.len() as u64).min(remaining) as usize;
        let n = match fs.read_file(ino, cur, &mut chunk[..want]) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("error: read: {e}");
                std::process::exit(1);
            }
        };
        if n == 0 {
            break;
        }
        use std::io::Write;
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        let _ = out.write_all(&chunk[..n]);
        cur += n as u64;
        remaining -= n as u64;
    }
}
