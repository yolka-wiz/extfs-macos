# Security Model

This document describes the security invariants of the read-only ext2/ext3/ext4
core and how malformed input is handled. The parser consumes attacker-controlled
on-disk structures, so these are the properties the whole project stands on.

## Read-only safety invariants

1. **Never mutate the source.** The core's device interface is read-only by
   construction: the `Block` trait has only `len()` and `read_exact_at`, with no
   write method. The FUSE adapter mounts with `MountOption::RO` and replies
   `EROFS` to every mutation operation. Where a tool runs against a file-backed
   image it also verifies immutability: `compare-manifest.sh` and
   `test-linux-fuse.sh` compute `sha256sum` of the image before and after use and
   fail if the image changed. The fuzz harness snapshots the input buffer and
   panics if the parser mutates it.

2. **Bounds-checked parsing.** Every read and every offset computation is
   checked:
   - `Block::read_exact_at` must error if the requested range exceeds the device
     length and must not partially fill `dst` on failure (`extfs-block` returns
     `OutOfRange`; `MemoryBlock` uses `.get(start..end)`).
   - On-disk integer readers (`bytes.rs`) bounds-check the buffer before reading
     and return `Overflow`/`Corrupt` on a short buffer or overflowing offset.
   - All `block_size * phys` / `offset + delta` arithmetic uses `checked_*` and
     maps overflow to `ExtfsError::Overflow`, never wrapping to a wrong address.
   - Group-table reads reject an implausibly large descriptor table
     (> 16 MiB) as `Corrupt`.
   - Directory `rec_len` must be ≥ 8, a multiple of 4, and within the block;
     `name_len` must be ≤ 255 and fit within `rec_len`; the parser advances by
     `rec_len` so a zero/invalid `rec_len` cannot loop forever.
   - Extent trees are bounded by depth (max 5) and entry/index bounds are checked
     against the block. A malformed or looping tree is a deterministic error,
     never a hang or an infinite loop.

3. **Dirty / journal-recovery rejection.** A filesystem that requires journal
   replay is never opened. `Superblock::check_clean` rejects an image whose
   `EXT2_VALID_FS` clean-state bit is clear, and rejects one carrying the
   `RECOVER` incompat bit — both surface as `ExtfsError::JournalRecoveryRequired`.
   This is a deliberate policy: the core reads **only** clean filesystems and
   never attempts to replay or repair a journal.

4. **Unsupported-incompat rejection.** An image setting any `incompat` feature
   bit outside the `SUPPORTED_INCOMPAT` whitelist is rejected at open with
   `UnsupportedFeature` (see `docs/supported-features.md`). Read-only-compatible
   flags like `bigalloc`, and write/repair-only features like `mmp`, are also
   rejected. The core never silently reads an image whose layout it cannot
   honor.

5. **Panic containment.** Rust panics must never cross the FFI boundary. Every
   exported C ABI function is required to run in `std::panic::catch_unwind` and
   translate a panic into a bounded error code. The fuzz harness enforces the
   associated no-panic invariant (below). The workspace release profile uses
   `panic = "abort"`, so the core additionally must simply never panic on
   malformed input.

## Malformed-input guarantees

When a valid ext4 image is corrupted in any way, the parser:

- returns a **bounded, deterministic error** (`Corrupt`, `Overflow`, `Io`,
  `UnsupportedFeature`, `NotFound`, …) — it never panics, never reads
  out-of-bounds, and never hangs;
- for the namespace/read surface, fails the individual operation rather than
  the whole process;
- never returns bytes from past the device length or past `i_size`
  (`read_file` stops at `i_size`; reads at/after end-of-file return `Ok(0)` or a
  short read).

An image that is empty, too short to hold a superblock, or not an ext
filesystem (wrong magic) is rejected cleanly with `NotExt` / `Io` / `Corrupt`.

## Fuzz / no-panic invariant

`crates/extfs-core/tests/fuzz.rs` implements a deterministic no-panic smoke:

- Takes a real `mke2fs`-generated ext4 image.
- Applies 1–6 byte-level mutations per iteration for **400 deterministic
  mutations** (seeded PRNG, identical every run).
- Drives the full `Filesystem::open` + root enumeration + stat + bounded read
  surface inside `catch_unwind`.
- **Fails if any mutation causes a panic.**
- Also asserts the input buffer is unchanged (read-only invariant) and that
  reads never exceed the device length, and that open either succeeds or
  returns a bounded error.
- An empty image must return a bounded error (`NotExt`/`Io`/`Corrupt`), not panic.

This is the short CI smoke (`scripts/run-fuzz-smoke.sh`). Longer corpus fuzzing
(libFuzzer / AFL++) is planned as a separate nightly job.

## Scope notes

- Because write support does not exist, write-journal/replay corruption is not a
  current threat surface.
- The tool is read-only and must never mutate a source image or a physical
  device; any violation of the invariants above is a security bug and should be
  reported per `SECURITY.md`.
