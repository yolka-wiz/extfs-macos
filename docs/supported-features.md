# Supported Features

This document states exactly what the read-only ext2/ext3/ext4 MVP can and
cannot do, based on the implemented code. It distinguishes three kinds of
features:

- **Reads that work** — on-disk structures the parser consumes.
- **Incompatible features accepted** — format-changing feature bits the core
  honors (whitelisted in `crates/extfs-core/src/features.rs`).
- **Explicitly unsupported** — write path, repair, and features the core
  deliberately rejects rather than silently mis-reads.

The cardinal rule (enforced in `features::audit`, and stated in the code): **an
unsupported *incompatible* feature bit is never silently ignored.** If an image
sets a bit the core cannot honor, opening it fails with a precise
`UnsupportedFeature` diagnostic instead of reading unsafe/ambiguous data.

## What reads work

- **Regular files** — full byte reads of file data at arbitrary offsets,
  stopping at `i_size`.
- **Directories** — enumeration (`readdir`), name lookup (`lookup`), and
  `/`-separated path resolution (`lookup_path`, root inode 2). Both directory
  record layouts are supported: the modern layout with a `file_type` byte (when
  the `filetype` feature is set) and the legacy u16 `name_len` layout.
- **Hard links** — multiple directory entries referencing the same inode
  (`nlink` is reported from the inode; reads follow the inode regardless of how
  many names point at it).
- **Symlinks** — both **fast** symlinks (target stored inline in `i_block`,
  capacity scaling with inode size up to ~188 bytes for 256-byte inodes) and
  **slow** symlinks (target read as a file). `readlink` and in-path symlink
  resolution are supported.
- **Sparse files** — holes and **unwritten extents** (the `UNWRITTEN` bit) are
  mapped to zero-filled reads.
- **Extents** — the ext4 extent tree (`EXT4_EXTENTS_FL`), including multi-block
  extents and index (depth > 0) nodes, validated for magic, depth bounds (max 5),
  and block containment.
- **Legacy block maps** — when an inode does not use extents, the classic
  direct (12) + single / double / triple indirect pointer scheme is resolved.
- **Block sizes 1024, 2048, 4096 bytes.**
- **32-byte and 64-byte group descriptors** — the layout that applies is chosen
  based on the `64bit` / `metadata_csum` features and `desc_size`.
- **256-byte inodes** (and 128-byte base inodes), including the high
  uid/gid halves read from the extra inode region when present.

## Incompatible features accepted

`SUPPORTED_INCOMPAT` in `crates/extfs-core/src/features.rs` is:

```rust
const SUPPORTED_INCOMPAT: u32 =
      INCOMPAT_FILETYPE   // directory records carry a file_type byte
    | INCOMPAT_EXTENTS    // extent tree block mapping
    | INCOMPAT_64BIT      // 64-bit block/descriptor fields
    | INCOMPAT_FLEX_BG    // flex group table layout
    | INCOMPAT_DIRDATA    // directory data (used with metadata_csum)
    | INCOMPAT_LARGEDIR   // larger directory limits
    | INCOMPAT_CSUM_SEED  // checksum seed (does not change read layout)
    | INCOMPAT_ORPHAN_FILE; // orphan list in a file (empty on a clean image)
```

`metadata_csum_seed` and `orphan_file` are accepted because on a **clean**
filesystem they do not change the layout of the data the core reads: the seed
only affects checksum derivation (the core never writes and does not depend on
checksums to read), and the orphan inode list is empty on a clean, non-recovery
image (which the clean-state gate enforces).

`compat` (compatible) and `ro_compat` (read-only-compatible) bits are treated as
librarian hints that are safe to ignore for a read-only reader; they are not
errors. Recognized-but-ignorable `compat`/`ro_compat` bits are listed in
`IGNORABLE_COMPAT` / `IGNORABLE_RO_COMPAT`.

## Incompatible features rejected

Any `incompat` bit not in `SUPPORTED_INCOMPAT` causes `open` to fail with
`UnsupportedFeature`. In particular, these are **rejected**:

| Feature | Reason |
|---------|--------|
| `recover` (`INCOMPAT_RECOVER`) | A journal replay is pending → rejected as `UnsupportedFeature` here, and independently by the clean-state gate as `JournalRecoveryRequired`. |
| `journal_dev` | External journal device unsupported. |
| `mmp` | Multiple-mount protection requires read-write + lock management. |
| `bigalloc` (ro_compat) | Cluster allocation unsupported in the MVP. |
| `encryption` (`INCOMPAT_ENCRYPT`) | Encrypted data unsupported. |
| `inline_data` (`INCOMPAT_INLINE_DATA`) | Rejected both at feature-audit time and per-inode (`uses_inline_data` → `UnsupportedFeature` on the read/map path). |
| `compression`, `meta_bg`, `ea_inode`, `casefold` | Not whitelisted → rejected as unknown/unsupported. |
| Any **unknown** `incompat` bit | The whitelist logic rejects anything not explicitly accepted. |

The feature audit also rejects `metadata_csum_seed` set without `metadata_csum`
(as malformed/`Corrupt`).

## Explicitly unsupported (by design)

- **Write support** — there is no write path in the core. The FUSE adapter
  replies `EROFS` to every mutation (`create`, `write`, `mkdir`, `unlink`,
  `rmdir`, `symlink`, `rename`, `link`, `mknod`, `setattr`, `setxattr`,
  `removexattr`).
- **Repair / fsck** — out of scope; the core never mutates a source image.
- **Journal replay** — dirty filesystems that require recovery are rejected,
  never replayed.
- **fs-verity** (`EXT4_VERITY_FL`, `ro_compat verity`) — the verity flag is
  recognized on the inode but verified-content reads are not implemented.
- **bigalloc** — rejected (cluster allocation redefines the block layout).
- **inline data** — rejected (data stored in the inode itself is not read).
- **Encryption** — rejected (on-disk payload is ciphertext).

These are honest MVP limits: the core would rather refuse to open an image than
return wrong bytes.
