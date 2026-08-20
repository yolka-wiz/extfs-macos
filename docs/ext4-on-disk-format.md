# ext4 On-Disk Format Notes

Durable reference facts for this project, learned and verified against real
`mke2fs` images. Use these when touching the parser
(`crates/extfs-core/src/`) or adding fixtures — do not re-derive them from
scrap memory; several of these cost real debugging time (see the GDT pitfall
below, which was a latent bug for 4 KiB-block filesystems).

## Glossary

- **Block** — the filesystem allocation unit: 1024, 2048, or 4096 bytes.
- **Block group** — a fixed set of blocks (usually 32768) with its own block
  bitmap, inode bitmap, and inode table.
- **Group descriptor table (GDT)** — an array of descriptors, one per group,
  describing where each group's bitmaps/inode table live.
- **Inode** — metadata record (default 256 bytes) describing a file/dir/symlink.

## Geometry & addressing (the source of several bugs)

- The **superblock is always a fixed 1024 bytes at byte offset 1024** in the
  image, for every block size.
- **Group-descriptor table byte offset = `(first_data_block + 1) * block_size`.**
  - 1 KiB blocks: `first_data_block == 1` → GDT at `2 * 1024 = 2048` (block 2).
  - 2 KiB blocks: `first_data_block == 0` → GDT at `1 * 2048 = 2048` (block 0).
  - 4 KiB blocks: `first_data_block == 0` → GDT at `1 * 4096 = 4096` (block 1).
  - **PITFALL:** hard-coding `2048` works only for 1 KiB-block images. For
    block size > 1024 (`first_data_block == 0`) the GDT starts at `block_size`,
    sharing block 0 with the superblock. This bit us: 1 KiB fixtures passed,
    4 KiB images silently read a garbage GDT (all-zero descriptors). Derive it,
    never hard-code it.
- `first_data_block` is the superblock field at offset `0x14`; the block size
  is `1024 << s_log_block_size` (field `0x18`).
- Byte offset of a block = `block_number * block_size`.
- Inode table for group `g`: `gdt[g].inode_table * block_size`; inode within
  group: `((ino - 1) % inodes_per_group) * inode_size`.

## Superblock key offsets (relative to the 1024-byte superblock)

| Offset | Field |
|--------|-------|
| `0x00` | s_inodes_count (u32) |
| `0x04` | s_blocks_count_lo (u32) |
| `0x10` | s_free_inodes_count (u32) |
| `0x14` | s_first_data_block (u32) |
| `0x18` | s_log_block_size (u32) — 1024 << this |
| `0x20` | s_blocks_per_group (u32) |
| `0x28` | s_inodes_per_group (u32) |
| `0x38` | s_magic = 0xEF53 (u16) |
| `0x3a` | s_state (u16): 0x0001 VALID_FS, 0x0002 ERROR_FS, 0x0004 ORPHAN_FS |
| `0x4c` | s_rev_level (u32): 0 good-old, 1 dynamic |
| `0x54` | s_first_ino (u32) |
| `0x58` | s_inode_size (u16) |
| `0x5c/0x60/0x64` | s_feature_compat / s_feature_incompat / s_feature_ro_compat (u32) |
| `0xfe` | s_desc_size (u16): 32 or 64 |
| `0x150` | s_blocks_count_hi (u32) — upper 32 bits of block count |
| `0x174` | s_log_groups_per_flex (u8) |

Total block count = `s_blocks_count_lo | (s_blocks_count_hi << 32)`. Number of
groups = `ceil(blocks_count / blocks_per_group)`.

## Group descriptor layout

Narrow (32 bytes): `block_bitmap_lo @0`, `inode_bitmap_lo @4`, `inode_table_lo
@8`, free/used counts, checksums.

Wide (64 bytes, forced by `64bit` or `metadata_csum`): adds `*_hi` words —
`block_bitmap_hi @32`, `inode_bitmap_hi @36`, `inode_table_hi @40`. The base
fields widen to 64-bit: `field = hi<<32 | lo`. Pick the layout from
`s_desc_size >= 64` (never assume 32).

## Inode layout (offsets within the inode record)

- `0x00` i_mode (u16) — file-type bits are `mode & 0o170000`
  (`0o100000` reg, `0o040000` dir, `0o120000` symlink, ...)
- `0x02` i_uid_lo (u16); `0x18` i_gid_lo (u16); high halves at `0x7c`/`0x7e`
  when `extra_isize >= 4`
- `0x04` i_size_lo (u32); size high at `0x6c` → `size = hi<<32 | lo`
- `0x08/0x0c/0x10` i_atime / i_ctime / i_mtime (u32)
- `0x1a` i_links_count (u16); `0x1c` i_blocks_lo (u32, 512-byte units)
- `0x20` i_flags (u32): `0x80000` EXT4_EXTENTS_FL, `0x10000000`
  INLINE_DATA_FL, `0x100000` VERITY_FL
- `0x28` i_block[15] (60 bytes) — **legacy block map OR extent-tree root**
- `0x80` i_extra_isize (u16)

## Block mapping

- **Legacy map:** 12 direct u32 pointers, then single/double/triple indirect.
  Pointers-per-block = `block_size / 4`.
- **Extents** (`i_flags & EXT4_EXTENTS_FL`): `i_block` is an extent root:
  `ExtentHeader` (12 bytes): magic `0xF30A`, entries `@2`, max `@4`, depth `@6`.
  - `depth == 0` → leaf entries (12 bytes each): `ee_block @0` (u32),
    `ee_len @4` (u16, `bit 0x8000` = UNWRITTEN → zero-filled hole),
    `ee_start_lo @8` (u32), `ee_start_hi @6` (u16). Physical block =
    `(ee_start_hi<<32 | ee_start_lo) + (lblock - ee_block)`.
  - `depth > 0` → index entries (12 bytes): `ei_block @0` (u32),
    `ei_leaf_lo @4` (u32), `ei_leaf_hi @8` (u16) → child block. Recurse.
  - Bound the depth (ext4 max ~5; reject absurd) and validate child magic.

## Directory records

Header = 8 bytes: `inode @0` (u32), `rec_len @4` (u16, must be `>=8` and `%4==0`,
must not run past block end), then:
- `filetype` feature **set**: `name_len @6` (u8), `file_type @7` (u8),
  name `@8`.
- **unset** (legacy): `name_len @6` (u16 LE), name `@8`. Must honor both.

## Feature-flag policy (never silently ignore `incompat`)

`incompat` bits change the format and must be in the whitelist
(`SUPPORTED_INCOMPAT` in `crates/extfs-core/src/features.rs`):
`filetype | extents | 64bit | flex_bg | dirdata | largedir | csum_seed |
orphan_file`. Rejected: `bigalloc`, `mmp`, `encrypt`, `inline_data`,
`journal_dev`, `casefold`, and any unknown bit.

`compat`/`ro_compat` are safe to ignore for a read-only reader (librarian
hints). Two accepted-with-care bits:
- `metadata_csum_seed` (incompat `0x2000`) only affects checksum derivation;
  safe because we never write and don't depend on checksums to read.
- `orphan_file` (incompat `0x80000`) moves the orphan list into a file; empty
  on a clean image, which the clean-state gate enforces.

## Read-only / dirty gate

- Open must fail `JournalRecoveryRequired` when the superblock clean bit
  (`s_state & 0x0001`) is clear, or when the `recover` incompat bit (`0x0004`)
  is set.
- Never mutate the source image.
- Whole-image bounds audit at open (`crates/extfs-core/src/validation.rs`):
  every group's bitmap/inode-table block, × block_size, must lie within the
  device; inode-table byte range and geometry counts must be consistent.

## Panic containment / FFI

- The C ABI (`extfs-capi`) wraps every export in `catch_unwind`; a caught
  panic -> `EXTFS_EPANIC`. This **only works when compiled with
  `panic = "unwind"`** — the workspace `[profile.release] panic = "abort"`
  is correct for CLIs but **must not be applied to the shippable FFI
  cdylib/staticlib**; build the FFI artifact with
  `RUSTFLAGS="-C panic=unwind"`.

## Verification tooling

- Build fixtures with `mke2fs`; inspect with `dumpe2fs`/`debugfs`; check with
  `e2fsck -fn`. In tests, generate images via `Command::new("mke2fs")` on
  throwaway temp files (the shell/terminal here hard-blocks `mkfs`).
- Mandatory block-size regression: at minimum 1024, 2048, 4096 (the 4096 case
  is what the GDT-offset fix protects against) — see
  `crates/extfs-core/tests/block_sizes.rs`.
