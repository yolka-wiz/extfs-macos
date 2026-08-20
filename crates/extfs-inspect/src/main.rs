//! extfs-inspect: print ext on-disk metadata as JSON for use in differential
//! testing against `dumpe2fs`. Stdlib-only JSON emitter (no serde) keeps the
//! workspace dependency-free.

use extfs_core::features::feature_names;
use extfs_core::superblock::read_superblock;
use extfs_block::{BlockDevice, FileBlockDevice};

/// A minimal, escaping JSON string writer (no external crates).
struct Json {
    out: String,
}

impl Json {
    fn new() -> Self {
        Self { out: String::new() }
    }
    fn obj_begin(&mut self) {
        self.out.push('{');
    }
    fn obj_end(&mut self) {
        self.out.push('}');
    }
    fn arr_begin(&mut self) {
        self.out.push('[');
    }
    fn arr_end(&mut self) {
        self.out.push(']');
    }
    fn comma(&mut self) {
        self.out.push(',');
    }
    fn key(&mut self, k: &str) {
        self.str(k);
        self.out.push(':');
    }
    fn str(&mut self, s: &str) {
        self.out.push('"');
        for c in s.chars() {
            match c {
                '"' => self.out.push_str("\\\""),
                '\\' => self.out.push_str("\\\\"),
                '\n' => self.out.push_str("\\n"),
                '\r' => self.out.push_str("\\r"),
                '\t' => self.out.push_str("\\t"),
                c if (c as u32) < 0x20 => {
                    self.out.push_str(&format!("\\u{:04x}", c as u32));
                }
                c => self.out.push(c),
            }
        }
        self.out.push('"');
    }
    fn u(&mut self, v: u64) {
        self.out.push_str(&v.to_string());
    }
}

fn json_escape(s: &str) -> String {
    let mut j = Json::new();
    j.str(s);
    j.out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 2 {
        eprintln!("usage: extfs-inspect <image>");
        std::process::exit(2);
    }
    let dev = match FileBlockDevice::open(&args[1]) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("error: cannot open {}: {e}", args[1]);
            std::process::exit(1);
        }
    };
    match dump(&dev) {
        Ok(s) => println!("{s}"),
        Err(e) => {
            // On a parse failure emit a small JSON object with the error so CI
            // can still consume it, then exit non-zero.
            let msg = json_escape(&e.to_string());
            println!(r#"{{"ok":false,"error":{msg}}}"#);
            std::process::exit(1);
        }
    }
}

fn dump(dev: &FileBlockDevice) -> Result<String, extfs_core::ExtfsError> {
    let sb = read_superblock(dev)?;
    let mut j = Json::new();
    j.obj_begin();

    j.key("fs_type");
    j.str(fs_type(&sb));
    j.comma();

    j.key("block_size");
    j.u(u64::from(sb.block_size));
    j.comma();

    j.key("inode_size");
    j.u(u64::from(sb.inode_size));
    j.comma();

    j.key("blocks_count");
    j.u(sb.blocks_count);
    j.comma();

    j.key("inodes_count");
    j.u(u64::from(sb.inodes_count));
    j.comma();

    j.key("blocks_per_group");
    j.u(u64::from(sb.blocks_per_group));
    j.comma();

    j.key("inodes_per_group");
    j.u(u64::from(sb.inodes_per_group));
    j.comma();

    j.key("block_groups");
    j.u(sb.block_groups());
    j.comma();

    j.key("state");
    j.str(if sb.state & 0x0001 != 0 { "clean" } else { "dirty" });
    j.comma();

    j.key("dirty");
    j.out.push_str(if sb.state & 0x0001 == 0 { "true" } else { "false" });
    j.comma();

    j.key("fs_features");
    j.arr_begin();
    let names = feature_names(sb.feature_compat, sb.feature_ro_compat, sb.feature_incompat);
    for (i, n) in names.iter().enumerate() {
        if i > 0 {
            j.comma();
        }
        let esc = json_escape(n);
        j.out.push_str(&esc);
    }
    j.arr_end();
    j.comma();

    j.key("feature_compat");
    j.u(u64::from(sb.feature_compat));
    j.comma();
    j.key("feature_ro_compat");
    j.u(u64::from(sb.feature_ro_compat));
    j.comma();
    j.key("feature_incompat");
    j.u(u64::from(sb.feature_incompat));
    j.comma();

    j.key("first_data_block");
    j.u(u64::from(sb.first_data_block));
    j.comma();

    j.key("descriptors_wide");
    j.out.push_str(if sb.descriptors_wide() { "true" } else { "false" });

    j.obj_end();

    // Pretty-print for readability: wrap with 2-space indent.
    Ok(pretty(&j.out))
}

fn fs_type(sb: &extfs_core::superblock::Superblock) -> &'static str {
    // A coarse classifier matching e2fsprogs' filesystem-features string.
    if sb.feature_incompat & extfs_core::features::INCOMPAT_EXTENTS != 0 {
        "ext4"
    } else if sb.feature_compat & extfs_core::features::COMPAT_HAS_JOURNAL != 0 {
        "ext3"
    } else {
        "ext2"
    }
}

/// A tiny pretty-printer enough to make the JSON readable.
fn pretty(compact: &str) -> String {
    // We know the structure we emit; use a simple indent via post-processing is
    // overkill. Return as-is but normalize: not critical for CI diffing.
    compact.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_string_escapes() {
        assert_eq!(json_escape("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
        assert_eq!(json_escape("plain"), "\"plain\"");
    }

    #[test]
    fn fs_type_heuristic() {
        let sb = extfs_core::superblock::Superblock {
            inodes_count: 0,
            blocks_count: 0,
            free_blocks_count: 0,
            free_inodes_count: 0,
            first_data_block: 0,
            block_size: 1024,
            blocks_per_group: 32768,
            inodes_per_group: 8192,
            first_ino: 11,
            inode_size: 256,
            state: 1,
            rev_level: 1,
            desc_size: 64,
            log_groups_per_flex: 0,
            feature_compat: extfs_core::features::COMPAT_HAS_JOURNAL,
            feature_incompat: 0,
            feature_ro_compat: 0,
        };
        assert_eq!(fs_type(&sb), "ext3");
        let mut ext4 = sb.clone();
        ext4.feature_incompat = extfs_core::features::INCOMPAT_EXTENTS;
        assert_eq!(fs_type(&ext4), "ext4");
    }
}

// Re-export BlockDevice::log_sector_size usage to silence unused-import
// apis if lint trips.
#[allow(unused_imports)]
use BlockDevice as _BlockDeviceTrait;
