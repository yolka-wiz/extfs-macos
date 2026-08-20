//! Differential manifest test: canonical host manifest vs `extfs-dump`.
//!
//! Reproduces the logic of `scripts/compare-manifest.sh`:
//!   1. create a real ext4 image with mke2fs,
//!   2. populate from a staging tree via debugfs,
//!   3. build the canonical HOST manifest from the staging tree,
//!   4. run the compiled `extfs-dump` binary on the image,
//!   5. compare the content-truth projection (path|type|size|hash|target).
//!
//! This exercises the exact shell pipeline in CI (which has mke2fs/debugfs)
//! and guarantees the core's recursive walk + read path match the source tree.

use std::path::{Path, PathBuf};
use std::process::Command;

fn tool(name: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {name} >/dev/null 2>&1"))
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

struct Scratch {
    img: PathBuf,
    stage: PathBuf,
}

impl Scratch {
    fn new(tag: &str) -> Option<Self> {
        if !tool("mke2fs") || !tool("debugfs") {
            return None;
        }
        let base = std::env::temp_dir().join(format!("extfs_man_{}_{}", tag, std::process::id()));
        let img = base.join("fs.img");
        let stage = base.join("stage");
        std::fs::create_dir_all(&stage).unwrap();
        let f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&img)
            .unwrap();
        f.set_len(64 * 1024 * 1024).unwrap();
        drop(f);
        let ok = Command::new("sh")
            .arg("-c")
            .arg(format!(
                "mke2fs -q -t ext4 -F {} >/dev/null 2>&1",
                img.display()
            ))
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            return None;
        }
        Some(Self { img, stage })
    }

    fn run(&self, cmd: &str) -> bool {
        Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn populate(&self) {
        std::fs::create_dir_all(self.stage.join("sub/deep")).unwrap();
        std::fs::write(self.stage.join("a.txt"), b"root alpha\n").unwrap();
        std::fs::write(self.stage.join("big.bin"), vec![0xABu8; 100_000]).unwrap();
        std::fs::write(self.stage.join("sub/b.txt"), b"nested beta\n").unwrap();
        std::fs::write(self.stage.join("sub/deep/c.txt"), b"deep gamma\n").unwrap();
        std::fs::write(self.stage.join("z.txt"), b"final\n").unwrap();
        std::os::unix::fs::symlink("sub/deep/c.txt", self.stage.join("rel_link")).unwrap();
        std::os::unix::fs::symlink("/a.txt", self.stage.join("abs_link")).unwrap();
        let sparse = self.stage.join("sparse.bin");
        let f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&sparse)
            .unwrap();
        f.set_len(64 * 1024).unwrap(); // sparse: all zeroes beyond no data
        drop(f);

        // debugfs: mkdir directories, then write files and create symlinks.
        for d in ["sub", "sub/deep"] {
            assert!(
                self.run(&format!(
                    "debugfs -w -R 'mkdir /{d}' {} >/dev/null 2>&1",
                    self.img.display()
                )),
                "mkdir {d}"
            );
        }
        for rel in [
            "a.txt",
            "big.bin",
            "sub/b.txt",
            "sub/deep/c.txt",
            "z.txt",
            "sparse.bin",
        ] {
            assert!(
                self.run(&format!(
                    "debugfs -w -R 'write {} /{rel}' {} >/dev/null 2>&1",
                    self.stage.join(rel).display(),
                    self.img.display()
                )),
                "write {rel}"
            );
        }
        assert!(self.run(&format!(
            "debugfs -w -R 'symlink /rel_link sub/deep/c.txt' {} >/dev/null 2>&1",
            self.img.display()
        )));
        assert!(self.run(&format!(
            "debugfs -w -R 'symlink /abs_link /a.txt' {} >/dev/null 2>&1",
            self.img.display()
        )));
    }

    // Build canonical HOST manifest (path|type|size|ino|mode|nlink|sha|target).
    fn host_manifest(&self) -> String {
        let mut lines = Vec::new();
        fn walk(dir: &Path, prefix: &str, lines: &mut Vec<String>) {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            entries.sort();
            for p in entries {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                let rel = if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{prefix}/{name}")
                };
                let md = std::fs::symlink_metadata(&p).unwrap();
                let (ftype, size, sha, target) = if md.file_type().is_symlink() {
                    (
                        "lnk".to_string(),
                        0u64,
                        String::new(),
                        std::fs::read_link(&p)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                    )
                } else if md.is_dir() {
                    ("dir".to_string(), 0u64, String::new(), String::new())
                } else {
                    let bytes = std::fs::read(&p).unwrap();
                    (
                        "reg".to_string(),
                        bytes.len() as u64,
                        sha256(&bytes),
                        String::new(),
                    )
                };
                // host ino/mode/nlink are meaningless vs on-disk -> 0
                lines.push(format!("{rel}|{ftype}|{size}|0|0|0|{sha}|{target}"));
                if md.is_dir() {
                    walk(&p, &rel, lines);
                }
            }
        }
        walk(&self.stage, "", &mut lines);
        lines.sort();
        lines.join("\n")
    }

    fn image_manifest(&self) -> Option<String> {
        let bin = env!("CARGO_BIN_EXE_extfs-dump");
        let out = Command::new(bin).arg(&self.img).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let mut lines: Vec<String> = String::from_utf8(out.stdout)
            .ok()?
            .lines()
            // mke2fs auto-creates a `lost+found` dir at the root that the host
            // staging tree (test content) does not contain; it is filesystem
            // housekeeping, not content under test, so exclude it.
            .filter(|l| !l.starts_with("lost+found|"))
            .map(project)
            .collect();
        lines.sort();
        Some(lines.join("\n"))
    }
}

/// Project a manifest line to comparable columns, type-aware:
///   reg -> path|reg|size|sha256
///   dir -> path|dir
///   lnk -> path|lnk|target
///   other -> path|type
/// This ignores on-disk vs host metadata differences (ino/mode/nlink) and the
/// differing size representation for directories.
fn project(line: &str) -> String {
    let p: Vec<&str> = line.split('|').collect();
    let ftype = p.get(1).copied().unwrap_or("");
    let target = p.get(7).copied().unwrap_or("");
    let sha = p.get(6).copied().unwrap_or("");
    match ftype {
        "reg" => format!("{}|reg|{}|{}", p[0], p[2], sha),
        "dir" => format!("{}|dir", p[0]),
        "lnk" => format!("{}|lnk|{}", p[0], target),
        _ => format!("{}|{}", p[0], ftype),
    }
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    hex(&h.finalize())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn host_and_image_manifests_agree() {
    let sc = match Scratch::new("diff") {
        Some(s) => s,
        None => {
            eprintln!("SKIP: mke2fs/debugfs unavailable");
            return;
        }
    };
    sc.populate();

    let host = project_all(&sc.host_manifest());
    let img = match sc.image_manifest() {
        Some(m) => m,
        None => {
            panic!("extfs-dump failed to read image or not built");
        }
    };

    if host != img {
        let h: Vec<&str> = host.lines().collect();
        let m: Vec<&str> = img.lines().collect();
        let mut diff = Vec::new();
        for line in &h {
            if !m.contains(line) {
                diff.push(format!("host-only: {line}"));
            }
        }
        for line in &m {
            if !h.contains(line) {
                diff.push(format!("image-only: {line}"));
            }
        }
        panic!("manifest mismatch:\n{}", diff.join("\n"));
    }
    eprintln!("Manifests agree: {} entries", host.lines().count());
}

fn project_all(manifest: &str) -> String {
    let mut v: Vec<String> = manifest.lines().map(project).collect();
    v.sort();
    v.join("\n")
}
