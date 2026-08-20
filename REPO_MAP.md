# Repository Map

Note on status: this map describes the repository **as it currently exists**.
Several paths mentioned in `README.md` / `SECURITY.md` are plans or empty
placeholders, not implemented code (flagged below). Headline status: the Rust
read-only ext2/3/4 core is implemented and CI-tested on Linux; there is **no
macOS/FSKit implementation**.

## Workspace / tooling

- **`Cargo.toml`** — workspace root (`resolver = 2`). Members: `extfs-core`,
  `extfs-block`, `extfs-capi`, `extfs-inspect`, `extfs-cat`, `extfs-testkit`,
  `extfs-fuse`. MIT, Rust 1.80, edition 2021. Release profile: `lto`,
  `codegen-units = 1`, `panic = "abort"`. The `[workspace.dependencies]` section
  is intentionally empty (core is stdlib-only).
- **`Cargo.lock`** — generated lockfile.
- **`.github/workflows/linux.yml`** — Linux CI: `fmt --check`, `clippy -D
  warnings`, `build`, `cargo test`, fuzz smoke, `generate-fixtures.sh`,
  `compare-manifest.sh`, `check-licenses.py`, plus a separate `fuse-smoke` job
  (installs e2fsprogs + fuse3, runs `test-linux-fuse.sh` as root).
- **`README.md`** — overview + status. NOTE: its repository-layout diagram lists
  `adapters/macos-fskit/`, `tests/`, and `fuzz/`; the first does **not** exist,
  and `tests/`/`fuzz/` are empty placeholders (see below).
- **`SECURITY.md`** — vulnerability reporting, scope, and the dirty-image /
  unsupported-feature rejection policy.
- **`CONTRIBUTING.md`** — contribution/testing expectations (mandates macOS
  claims stay unverified until exercised on real hardware/VM).
- **`LICENSE-MIT`** — MIT license text.
- **`THIRD_PARTY_LICENSES.md`** — dependency/license inventory backing
  `scripts/check-licenses.py`.
- **`.gitignore`** — ignores `target/` etc.
- **`docs/`** — architecture, supported-features, security-model, testing, and
  macOS-setup documents (this documentation set).
- **`tests/`** — **empty placeholders only** (subdirs `differential/`,
  `fixtures/`, `malformed/`, `manifests/`, `recovery/`). The fixture pipeline
  (`scripts/generate-fixtures.sh`) generates images into `tests/fixtures/` and
  manifests into `tests/manifests/` on demand; nothing is committed here.
- **`fuzz/`** — **empty placeholder.** The implemented no-panic fuzz smoke is a
  Cargo test (`crates/extfs-core/tests/fuzz.rs`), not a fuzz-targets directory.

## `crates/` — Rust workspace members

- **`extfs-core/`** — the portable, **stdlib-only**, read-only ext2/3/4 parser
  core. This is the security-sensitive and authoritative deliverable. Sources in
  `src/`:
  - `lib.rs` — public API and crate docs; re-exports `Block`, `ExtfsError`,
    `ExtfsResult`, `Filesystem`; `EXT_SUPER_MAGIC = 0xEF53`.
  - `block.rs` — the read-only `Block` trait (`len`, `read_exact_at`), `MemoryBlock`,
    `testdev` helper, and a blanket `Deref` impl.
  - `bytes.rs` — bounds-checked little/big-endian readers (`u16le`, `u32le`, …).
  - `error.rs` — `ExtfsError` enum + `ExtfsResult`; no_std-friendly; Display
    never leaks raw memory.
  - `features.rs` — feature bit constants, `feature_names`, `SUPPORTED_INCOMPAT`
    whitelist, `IGNORABLE_COMPAT`/`IGNORABLE_RO_COMPAT`, and the `audit()`
    rejection policy.
  - `superblock.rs` — superblock parsing, geometry validation, feature audit,
    clean/dirty (`check_clean`) journal-recovery gate, descriptor-width logic.
  - `groups.rs` — group-descriptor table parsing (32/64-byte descriptors,
    wide base fields), inode→group math.
  - `inode.rs` — inode parsing (mode/types, size, uid/gid high halves, flags,
    `i_block` capture), inode-table lookup.
  - `blockmap.rs` — legacy (non-extent) block mapping: direct + single/double/
    triple indirect, overflow/bounds-checked.
  - `extents.rs` — extent tree parsing: header magic, depth bound (≤ 5),
    leaf/index walk, unwritten-extent→hole.
  - `directories.rs` — directory record parsing (filetype vs legacy layout),
    corrupt `rec_len`/`name_len` rejection.
  - `read_only.rs` — the `Filesystem<B: Block>` object: `open`, `inode`,
    `map_block`, `read_file`/`read_inode_data`/`read_blocks`, `readdir`,
    `lookup`, `lookup_path`, `readlink`, `stat`.
  - `types.rs` — POSIX-like `Stat` conversion.
  - `tests/differential.rs` — end-to-end differential tests against real
    `mke2fs`/`debugfs` images.
  - `tests/fuzz.rs` — deterministic 400-mutation no-panic fuzz smoke.
- **`extfs-block/`** — the sibling block-device trait `BlockDevice` with
  `FileBlockDevice` (file-backed, `Mutex`-serialized) and `MemoryBlockDevice`,
  plus a `Block`-trait adapter impl and test helpers.
- **`extfs-capi/`** — the **optional C ABI** for FFI. **Types-only today**:
  `types.rs` defines `#[repr(C)]` `ExtfsHandle` (opaque), `ExtfsStat`,
  `ExtfsDirent`, `ExtfsErrorCode`. The crate doc states the panic-containment
  rule (`catch_unwind`) but **no `#[no_mangle]` export trampolines exist yet**.
  Intended as the Swift-FSKit/FUSE bridge.
- **`extfs-inspect/`** — CLI (`extfs-inspect <image>`): prints superblock
  metadata as JSON (stdlib JSON emitter). Differential-checked against
  `dumpe2fs`.
- **`extfs-cat/`** — CLI (`extfs-cat <image> <inode> <offset> [length]`): reads
  raw inode bytes to stdout; compared against kernel ext4 reads.
- **`extfs-testkit/`** — shared test helpers; the `ManifestEntry` type + manifest
  line (de)serialization (`MANIFEST_VERSION = "1"`); `src/bin/extfs_dump.rs`
  (`extfs-dump <image>`) recursively walks an image and emits a sorted
  `path|type|size|ino|mode|nlink|sha256|link_target` manifest; the diffing tool
  for the differential pipeline. Depends on `sha2` for hashing.

## `adapters/`

- **`linux-fuse/`** — `extfs-fuse` binary: the read-only **Linux FUSE adapter**
  (diagnostic / semantics reference, not the architectural center). Calls the
  core directly. Maps `ExtfsError` → errno; every mutation returns `EROFS`;
  mounts with `fuser::MountOption::RO`. Depends on `fuser` + `libc`.
- **`macos-fskit/`** — **DOES NOT EXIST.** Planned Swift FSKit adapter; not
  implemented, not validated (see `docs/macos-setup.md`).

## `scripts/` — fixtures, differential, fuzz, FUSE, license

- **`generate-fixtures.sh`** — builds the ext2/ext3/ext4 fixture matrix with
  `mke2fs` + `debugfs` + `e2fsck -fn`, writes canonical host manifests into
  `tests/manifests/` and images into `tests/fixtures/`. `--check` regenerates and
  fails on drift.
- **`compare-manifest.sh`** — differential test: runs `extfs-dump` on each
  fixture and diffs the Rust manifest against the host manifest on the
  content-truth projection; also verifies the image is unchanged (read-only
  invariant).
- **`run-fuzz-smoke.sh`** — runs the deterministic no-panic fuzz smoke in release
  mode.
- **`test-linux-fuse.sh`** — mounts a disposable ext4 image via `extfs-fuse` and
  exercises `ls`/`find`/`cat`/`readlink`/`cmp`, the EROFS read-only guarantee, and
  image immutability. Skips gracefully without FUSE/mount privileges.
- **`check-licenses.py`** — offline Cargo.toml parser that enforces the
  dependency allowlist and rejects GPL/LGPL/AGPL-family names.
