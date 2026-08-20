# Architecture

## Overview

extfs-macos is a permissively licensed (MIT), **read-only** ext2/ext3/ext4
filesystem implementation with a portable Rust core at its center. The core
parses on-disk structures and reads file bytes; platform adapters (a Linux FUSE
adapter today, a macOS FSKit adapter planned for the future) map the core's
semantics onto a host OS. The core is deliberately free of any platform
dependency so it can be exercised headlessly and verified against real
tools (`mke2fs`, `debugfs`, `e2fsck`).

The architectural layering is:

```
                    ┌─────────────────────────────────────────────┐
                    │              Portable Rust core              │
                    │            (crates/extfs-core)              │
                    │   superblock · group descriptors · inodes   │
                    │   extents / legacy blockmap · directories   │
                    │   symlinks · read path · namespace lookup   │
                    │   consumes extfs-core::Block (read-only)    │
                    └───────────────┬─────────────────────────────┘
                                    │ in-process  ·  or via
                                    │
              ┌─────────────────────┴─────────────────────┐
              │      Optional C ABI (crates/extfs-capi)   │
              │   shared #[repr(C)] types (handle, stat,  │
              │   dirent, error code). Boundary where     │
              │   Rust panics must be contained.          │
              │   (types-only today; no trampolines yet)  │
              └───────────┬─────────────────┬─────────────┘
                          │                 │
              ┌───────────▼───────┐   ┌─────▼────────────────────┐
              │ Linux FUSE adapter│   │ macOS FSKit adapter       │
              │ (diagnostic /     │   │ (PLANNED — NOT IMPLEMENTED│
              │  semantics test)  │   │  / NOT VALIDATED)         │
              │ adapters/linux-   │   └───────────────────────────┘
              │ fuse/src/main.rs  │
              └───────────────────┘
```

The FUSE adapter calls the core directly in-process (it does not go through the
C ABI). The C ABI exists to let a future Swift FSKit adapter cross from Apple
code into Rust without exposing Rust panics.

## The block-device trait

The core's only dependency on the outside world is a random-access, read-only
byte source. It is defined **inside the core** as `extfs-core::block::Block`
(`crates/extfs-core/src/block.rs`):

```rust
pub trait Block {
    fn len(&self) -> u64;                          // total device length in bytes
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> ExtfsResult<()>;
}
```

`read_exact_at` has a documented contract: it must error if `[offset,
offset+dst.len())` is not fully inside the device, and it must **not partially
mutate `dst`** on failure. This bounds check is the last line of defense for
the core's read path. The core provides an in-memory `MemoryBlock` for tests
and fuzzing; the separate `crates/extfs-block` crate (`extfs-block::BlockDevice`,
the sibling trait) adds a file-backed `FileBlockDevice` used by all CLI tools,
plus `MemoryBlockDevice` for tests. The blanket `impl<T: Deref<Target=B>, B:
Block>` lets adapters pass references without boilerplate.

Keeping the trait read-only (no write method) is the first structural guarantee
that the source image is never mutated.

## The `Filesystem` object

`extfs_core::Filesystem<B: Block>` (`crates/extfs-core/src/read_only.rs`) is the
single high-level entry point adapters and CLI tools use. It owns the parsed
superblock (`sb`), the group-descriptor table (`gdt`), and the device.

- `Filesystem::open(dev)` — validates the superblock (magic, geometry, feature
  audit, clean/dirty gate) and reads the full descriptor table, then returns an
  opened filesystem.
- `inode(ino)` — reads and parses one inode via the inode tables.
- `map_block(&inode, lblock)` — maps a logical file block to a physical block,
  dispatching to the **extent tree** or the **legacy block map**, or returning
  `None` for a hole (the caller fills zeroes).
- `read_file(ino, offset, buf)` / `read_inode_data(&inode, …)` — the read path.
- Namespace operations: `readdir`, `lookup`, `lookup_path`, `readlink`, `stat`.

## The read path

`read_file(ino, offset, buf)`:

1. Parse the inode.
2. Refuse directories (`read_inode_data` returns `IsDirectory`).
3. Walk the file **logical block by logical block** from `offset`, stopping at
   `i_size`, so a read never crosses into bytes past end-of-file.
4. For each logical block, call `map_block`:
   - `Some(phys)` → `dev.read_exact_at(phys * block_size + in_block, …)`;
   - `None` → fill the corresponding slice with **zeroes** (sparse hole /
     unwritten extent).
5. All offset arithmetic (`checked_mul`, `checked_add`) is overflow-checked and
   maps to `ExtfsError::Overflow`.

Extent trees (`crates/extfs-core/src/extents.rs`) validate the header magic,
bound the tree depth (max 5), read child index blocks from the device, and treat
the `UNWRITTEN` bit as a zero-filled hole. Legacy maps
(`crates/extfs-core/src/blockmap.rs`) walk direct / single / double / triple
indirect pointers with every read bounds- and overflow-checked; a corrupt or
looping chain is a deterministic `Corrupt`/`Overflow` error, never a hang.

Directory parsing (`crates/extfs-core/src/directories.rs`) honors the two record
layouts (u8 `name_len` + `file_type` byte when the `filetype` feature is set,
u16 `name_len` otherwise), skips zero-inode (deleted) entries, and treats a
record whose `rec_len` is too small, non-multiple-of-4, or running past the
block end as `Corrupt`.

## Error model

Errors are typed in a `no_std`-friendly enum `ExtfsError`
(`crates/extfs-core/src/error.rs`): `Io`, `Corrupt(String)`, `UnsupportedFeature(String)`,
`NotFound`, `NotDirectory`, `IsDirectory`, `PermissionDenied`, `ReadOnly`,
`InvalidName`, `Overflow`, `JournalRecoveryRequired`, `NotExt`.

Adapters translate at their own boundary — the FUSE adapter maps them to POSIX
`errno` values (`ENOENT`, `EINVAL`, `ENOTDIR`, `EISDIR`, `EACCES`, `EROFS`,
`EIO`); the CLI tools map them to exit codes; a future FSKit adapter would map
them to `POSIXErrorCode`. Errors carry operation context but never leak raw
memory contents or unnecessary sensitive paths.

## Panic containment at the FFI boundary

A core invariant (see `docs/security-model.md`) is that **Rust panics must never
cross the FFI boundary**. The documented rule for every exported C-ABI function
is to wrap its body in `std::panic::catch_unwind` and translate any panic into a
bounded error code rather than unwinding into foreign code.

Current implementation status: `crates/extfs-capi` defines the shared `#[repr(C)]`
value types (`ExtfsHandle` opaque handle, `ExtfsStat`, `ExtfsDirent`,
`ExtfsErrorCode`) but does **not yet export any trampoline functions** — it is a
types-only placeholder. The FUSE adapter calls the core directly, so today no
panic crosses a C boundary in practice. The `catch_unwind` containment is
enforced and demonstrated in the fuzz harness (`crates/extfs-core/tests/fuzz.rs`),
which drives the open+namespace+read surface inside `catch_unwind` and fails on
any panic. Note: the workspace release profile sets `panic = "abort"`, so real
containment relies on the core never panicking on malformed input; adapters that
cross a C ABI must also gate on the core's total absence of panics.

## Dependency footprint

- `extfs-core` is **stdlib-only**.
- `extfs-capi` depends only on `extfs-core`.
- The only external crates in the workspace are `sha2` (test kit only, for
  manifest hashing), and `fuser` + `libc` (Linux FUSE adapter only). None are
  linked into a shipping core or macOS path. `scripts/check-licenses.py`
  enforces the allowlist (see `docs/testing.md`).
