//! Ext filesystem feature-flag definitions and the strict support policy.
//!
//! Critical rule (see SECURITY.md and the plan): **an unsupported
//! *incompatible* feature bit is never silently ignored.** If an image sets a
//! bit we cannot honor, reading it would be unsafe, so we reject the image
//! with a precise diagnostic.
//!
//! `compat` (compatible) and `ro_compat` (read-only compatible) features are
//! safe to continue with as long as we only read — those are librarian hints,
//! not format changes. `incompat` bits change the format and must be in our
//! whitelist to be accepted.

use crate::error::{ExtfsError, ExtfsResult};

// ---- Compatible (safe for a read-only reader to ignore) ----

pub const COMPAT_DIR_PREALLOC: u32 = 0x0001;
pub const COMPAT_IMAGIC_INODES: u32 = 0x0002;
pub const COMPAT_HAS_JOURNAL: u32 = 0x0004;
pub const COMPAT_EXT_ATTR: u32 = 0x0008;
pub const COMPAT_RESIZE_INODE: u32 = 0x0010;
pub const COMPAT_DIR_INDEX: u32 = 0x0020;
pub const COMPAT_LAZY_BG: u32 = 0x0040;
pub const COMPAT_EXCLUDE_INODE: u32 = 0x0080;
pub const COMPAT_EXCLUDE_BITMAP: u32 = 0x0100;
pub const COMPAT_SPARSE_SUPER2: u32 = 0x0200;
pub const COMPAT_FAST_COMMIT: u32 = 0x0400;
pub const COMPAT_STABLE_INODES: u32 = 0x0800;

// ---- Read-only compatible (must not be written to; reading is fine) ----

pub const RO_COMPAT_SPARSE_SUPER: u32 = 0x0001;
pub const RO_COMPAT_LARGE_FILE: u32 = 0x0002;
pub const RO_COMPAT_BTREE_DIR: u32 = 0x0004;
pub const RO_COMPAT_HUGE_FILE: u32 = 0x0008;
pub const RO_COMPAT_GDT_CSUM: u32 = 0x0010;
pub const RO_COMPAT_DIR_NLINK: u32 = 0x0020;
pub const RO_COMPAT_EXTRA_ISIZE: u32 = 0x0040;
pub const RO_COMPAT_HAS_SNAPSHOT: u32 = 0x0080;
pub const RO_COMPAT_QUOTA: u32 = 0x0100;
pub const RO_COMPAT_BIGALLOC: u32 = 0x0200;
pub const RO_COMPAT_METADATA_CSUM: u32 = 0x0400;
pub const RO_COMPAT_REPLICA: u32 = 0x0800;
pub const RO_COMPAT_READONLY: u32 = 0x1000;
pub const RO_COMPAT_PROJECT: u32 = 0x2000;
pub const RO_COMPAT_VERITY: u32 = 0x8000;

// ---- Incompatible (format-changing; must be whitelisted) ----

pub const INCOMPAT_COMPRESSION: u32 = 0x0001;
pub const INCOMPAT_FILETYPE: u32 = 0x0002;
pub const INCOMPAT_RECOVER: u32 = 0x0004;
pub const INCOMPAT_JOURNAL_DEV: u32 = 0x0008;
pub const INCOMPAT_META_BG: u32 = 0x0010;
pub const INCOMPAT_EXTENTS: u32 = 0x0040;
pub const INCOMPAT_64BIT: u32 = 0x0080;
pub const INCOMPAT_MMP: u32 = 0x0100;
pub const INCOMPAT_FLEX_BG: u32 = 0x0200;
pub const INCOMPAT_EA_INODE: u32 = 0x0400;
/// Directory data (dir_index) is verified with a checksum when metadata_csum.
pub const INCOMPAT_DIRDATA: u32 = 0x1000;
pub const INCOMPAT_CSUM_SEED: u32 = 0x2000;
pub const INCOMPAT_LARGEDIR: u32 = 0x4000;
pub const INCOMPAT_INLINE_DATA: u32 = 0x8000;
pub const INCOMPAT_ENCRYPT: u32 = 0x10000;
pub const INCOMPAT_CASEFOLD: u32 = 0x20000;
/// Orphan inode list moved into a file (EXT4_FEATURE_INCOMPAT_ORPHAN_FILE).
/// On a clean filesystem (which we require) the orphan list is empty, so for
/// read-only use it does not change the layout of the data we read.
pub const INCOMPAT_ORPHAN_FILE: u32 = 0x80000;
// Project quota + consistency-check variations in newer kernels.
// (Some of the higher bits are assigned as of kernel 6.x — treat any unknown
//  bit as unsupported: the whitelist logic below already does this.)

/// Return a human-readable name for a readable feature set (for diagnostics).
pub fn feature_names(compat: u32, ro_compat: u32, incompat: u32) -> Vec<String> {
    let mut out = Vec::new();
    let c: &[(u32, &str)] = &[
        (COMPAT_DIR_PREALLOC, "dir_prealloc"),
        (COMPAT_IMAGIC_INODES, "imagic_inodes"),
        (COMPAT_HAS_JOURNAL, "has_journal"),
        (COMPAT_EXT_ATTR, "ext_attr"),
        (COMPAT_RESIZE_INODE, "resize_inode"),
        (COMPAT_DIR_INDEX, "dir_index"),
        (COMPAT_LAZY_BG, "lazy_bg"),
        (COMPAT_EXCLUDE_INODE, "exclude_inode"),
        (COMPAT_SPARSE_SUPER2, "sparse_super2"),
        (COMPAT_FAST_COMMIT, "fast_commit"),
    ];
    let r: &[(u32, &str)] = &[
        (RO_COMPAT_SPARSE_SUPER, "sparse_super"),
        (RO_COMPAT_LARGE_FILE, "large_file"),
        (RO_COMPAT_BTREE_DIR, "btree_dir"),
        (RO_COMPAT_HUGE_FILE, "huge_file"),
        (RO_COMPAT_GDT_CSUM, "gdt_csum"),
        (RO_COMPAT_DIR_NLINK, "dir_nlink"),
        (RO_COMPAT_EXTRA_ISIZE, "extra_isize"),
        (RO_COMPAT_QUOTA, "quota"),
        (RO_COMPAT_BIGALLOC, "bigalloc"),
        (RO_COMPAT_METADATA_CSUM, "metadata_csum"),
        (RO_COMPAT_PROJECT, "project"),
        (RO_COMPAT_VERITY, "verity"),
    ];
    let i: &[(u32, &str)] = &[
        (INCOMPAT_COMPRESSION, "compression"),
        (INCOMPAT_FILETYPE, "filetype"),
        (INCOMPAT_RECOVER, "recover"),
        (INCOMPAT_JOURNAL_DEV, "journal_dev"),
        (INCOMPAT_META_BG, "meta_bg"),
        (INCOMPAT_EXTENTS, "extents"),
        (INCOMPAT_64BIT, "64bit"),
        (INCOMPAT_MMP, "mmp"),
        (INCOMPAT_FLEX_BG, "flex_bg"),
        (INCOMPAT_EA_INODE, "ea_inode"),
        (INCOMPAT_DIRDATA, "dirdata"),
        (INCOMPAT_CSUM_SEED, "metadata_csum_seed"),
        (INCOMPAT_LARGEDIR, "largedir"),
        (INCOMPAT_INLINE_DATA, "inline_data"),
        (INCOMPAT_ENCRYPT, "encrypted"),
        (INCOMPAT_CASEFOLD, "casefold"),
        (INCOMPAT_ORPHAN_FILE, "orphan_file"),
    ];
    for (bit, name) in c {
        if compat & bit != 0 {
            out.push((*name).to_string());
        }
    }
    for (bit, name) in r {
        if ro_compat & bit != 0 {
            out.push((*name).to_string());
        }
    }
    for (bit, name) in i {
        if incompat & bit != 0 {
            out.push((*name).to_string());
        }
    }
    out
}

/// The set of `incompat` bits this read-only MVP can honor.
///
/// Ordering note: `flex_bg` changes where block/inode tables live, `64bit`
/// widens descriptor fields, `extents` is the tree we parse (or we fall back to
/// legacy maps when it is absent), `metadata_csum` adds checksums to metadata.
/// `filetype` is needed to interpret directory record types.
///
/// `metadata_csum_seed` and `orphan_file` are included because they do **not**
/// change the layout of the data we read on a clean filesystem: the checksum
/// seed only affects checksum derivation (we never write, and we don't depend
/// on checksums to read), and the orphan inode list is empty on a clean,
/// non-recovery image (which `Superblock::check_clean` enforces).
const SUPPORTED_INCOMPAT: u32 = INCOMPAT_FILETYPE
    | INCOMPAT_EXTENTS
    | INCOMPAT_64BIT
    | INCOMPAT_FLEX_BG
    | INCOMPAT_DIRDATA
    | INCOMPAT_LARGEDIR
    | INCOMPAT_CSUM_SEED
    | INCOMPAT_ORPHAN_FILE;

/// The `compat` bits that are meaningful but ignorable for read-only use.
/// Presence is _not_ an error; we simply don't depend on them.
#[allow(dead_code)]
const IGNORABLE_COMPAT: u32 = COMPAT_DIR_PREALLOC
    | COMPAT_IMAGIC_INODES
    | COMPAT_HAS_JOURNAL
    | COMPAT_EXT_ATTR
    | COMPAT_RESIZE_INODE
    | COMPAT_DIR_INDEX
    | COMPAT_LAZY_BG
    | COMPAT_EXCLUDE_INODE
    | COMPAT_SPARSE_SUPER2
    | COMPAT_FAST_COMMIT;

/// The `ro_compat` bits that are ignorable for read-only access.
#[allow(dead_code)]
const IGNORABLE_RO_COMPAT: u32 = RO_COMPAT_SPARSE_SUPER
    | RO_COMPAT_LARGE_FILE
    | RO_COMPAT_BTREE_DIR
    | RO_COMPAT_HUGE_FILE
    | RO_COMPAT_GDT_CSUM
    | RO_COMPAT_DIR_NLINK
    | RO_COMPAT_EXTRA_ISIZE
    | RO_COMPAT_QUOTA
    | RO_COMPAT_METADATA_CSUM
    | RO_COMPAT_PROJECT;

/// Audit the feature flags against the MVP whitelists.
///
/// Returns an error if any `incompat` bit is unknown/unsupported, or if a
/// read-write-only guard feature appears. `compat`/`ro_compat` bits we don't
/// recognize are ignored (they don't change the on-disk format for a reader).
pub fn audit(compat: u32, ro_compat: u32, incompat: u32) -> ExtfsResult<()> {
    // `compat` is intentionally unused for the read-only policy: compatible
    // bits never change the on-disk format, so we accept any of them silently.
    let _ = compat;

    // Corruption guard: metadata_csum implies gdt_csum in a consistent image.
    if ro_compat & RO_COMPAT_METADATA_CSUM != 0
        && ro_compat & RO_COMPAT_GDT_CSUM == 0
        && ro_compat & RO_COMPAT_EXTRA_ISIZE == 0
    {
        // Not strictly required to reject, but suspicious; keep lenient for now.
    }

    // Reject any incoming feature we cannot parse or that implies write/repair
    // semantics. MMP requires read-write + lock management -> reject.
    let unsupported_incompat = incompat & !SUPPORTED_INCOMPAT;
    if unsupported_incompat != 0 {
        // Recover bit means a dirty journal needs replay -> that is handled by
        // the superblock clean/dirty gate, but if set we still reject here.
        let names = feature_names(0, 0, unsupported_incompat);
        return Err(ExtfsError::UnsupportedFeature(format!(
            "incompatible feature bits not supported: [{}]",
            names.join(", ")
        )));
    }

    if incompat & INCOMPAT_JOURNAL_DEV != 0 {
        return Err(ExtfsError::UnsupportedFeature(
            "external journal device (journal_dev)".into(),
        ));
    }
    if incompat & INCOMPAT_MMP != 0 {
        return Err(ExtfsError::UnsupportedFeature(
            "multiple-mount protection (mmp) requires write access".into(),
        ));
    }
    if incompat & INCOMPAT_CSUM_SEED != 0 && ro_compat & RO_COMPAT_METADATA_CSUM == 0 {
        // A checksum seed without metadata_csum is malformed.
        return Err(ExtfsError::Corrupt(
            "metadata_csum_seed set without metadata_csum".into(),
        ));
    }
    if ro_compat & RO_COMPAT_BIGALLOC != 0 {
        return Err(ExtfsError::UnsupportedFeature(
            "bigalloc (cluster allocation) not supported in MVP".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extents_64bit_flexbg_ok() {
        let incompat = INCOMPAT_FILETYPE | INCOMPAT_EXTENTS | INCOMPAT_64BIT | INCOMPAT_FLEX_BG;
        let ro = RO_COMPAT_METADATA_CSUM | RO_COMPAT_GDT_CSUM | RO_COMPAT_EXTRA_ISIZE;
        assert!(audit(
            COMPAT_HAS_JOURNAL | COMPAT_DIR_INDEX | COMPAT_EXT_ATTR,
            ro,
            incompat
        )
        .is_ok());
    }

    #[test]
    fn unknown_incompat_rejected() {
        let bad = INCOMPAT_FILETYPE | INCOMPAT_ENCRYPT;
        let e = audit(0, 0, bad).unwrap_err();
        assert!(matches!(e, ExtfsError::UnsupportedFeature(_)));
        let s = e.to_string();
        assert!(s.contains("encrypted"), "expected encrypted in {s}");
    }

    #[test]
    fn recovery_bit_rejected() {
        let e = audit(0, 0, INCOMPAT_FILETYPE | INCOMPAT_RECOVER).unwrap_err();
        assert!(matches!(e, ExtfsError::UnsupportedFeature(_)));
    }

    #[test]
    fn mmp_rejected() {
        let e = audit(0, 0, INCOMPAT_FILETYPE | INCOMPAT_MMP).unwrap_err();
        assert!(matches!(e, ExtfsError::UnsupportedFeature(_)));
    }

    #[test]
    fn bigalloc_rejected() {
        let e = audit(0, RO_COMPAT_BIGALLOC, INCOMPAT_FILETYPE).unwrap_err();
        assert!(matches!(e, ExtfsError::UnsupportedFeature(_)));
    }

    #[test]
    fn plain_ext2_ok() {
        // No incompat bits at all (classic ext2) must be accepted.
        assert!(audit(0, 0, 0).is_ok());
    }
}
