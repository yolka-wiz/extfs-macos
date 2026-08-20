# Testing

This project is verified against **real** filesystem images produced by
e2fsprogs, not synthetic fixtures the implementation itself constructs. The
tools used as oracles are `mke2fs` (create images), `debugfs` (populate +
inspect), and `e2fsck` (validate). Tests are designed to **skip** gracefully when
that toolset is unavailable, so a bare Rust CI does not break.

## Prerequisite tools

- `mke2fs` — create real ext2/ext3/ext4 images with controlled feature sets.
- `debugfs` — populate images (mkdir / write / symlink) and read back inode
  metadata (`debugfs -R 'stat …'`) as an authoritative oracle.
- `e2fsck` — read-only validation (`e2fsck -fn`) of generated fixtures.
- `sha256sum`, `find`, `stat` — used by the fixture/manifest pipeline.

All image manipulation happens on throwaway files in a temp directory — never a
real or valuable device.

## `cargo test --workspace`

Runs all unit, integration, differential, and fuzz tests:

- **Unit tests** (in each source module) — bounds-checked parsing, extent
  magic/depth handling, block-map direct/indirect resolution, directory record
  parsing, superblock geometry + feature audit + clean/dirty gate, group
  descriptor wide-vs-narrow layout. These catch logic errors in parsing before
  any real image is involved; several build a real image via `mke2fs` when
  available and skip otherwise.
- **Differential end-to-end** (`crates/extfs-core/tests/differential.rs`) —
  generates a real ext4 image with `mke2fs`, populates a payload file and a
  directory tree (mkdir/write/symlink) with `debugfs`, then reads the bytes back
  through the Rust core and asserts they match exactly, including reads across
  block boundaries and past EOF. This is the Phase 3/4 acceptance evidence that
  superblock → group descriptors → inode → extent(legacy-map) → data reads agree
  with genuine e2fsprogs output. It also verifies error behavior (reading a
  directory fails, huge inode numbers are `NotFound`).
- **Fuzz smoke** (`crates/extfs-core/tests/fuzz.rs`) — the deterministic
  no-panic invariant (see `docs/security-model.md`).

## Differential manifest pipeline

The differential manifest pipeline proves the core's recursive walk + read path
reproduces a canonical host truth exactly.

1. **`scripts/generate-fixtures.sh`** builds a matrix of real images, one
   profile each:
   - `ext2_b1k` (−t ext2 −b 1024) and `ext2_b4k` (−t ext2 −b 4096)
   - `ext3` (−t ext3)
   - `ext4_default` (−t ext4)
   - `ext4_noextents` (−t ext4 −O ^extents) — exercises the legacy block map
   - `ext4_64bit` (−t ext4 −O 64bit,^metadata_csum)
   - `ext4_b1k` (−t ext4 −b 1024) — small blocks stress directory/extents
   Each profile: creates a sparse image with `mke2fs`, populates a staging tree
   (regular files, a mechanical hard link, relative + absolute symlinks, a
   sparse file, a multi-block `large.bin`) via `debugfs`, validates with
   `e2fsck -fn`, and writes a **canonical HOST manifest**
   (`path|type|size|ino|mode|nlink|sha256|link_target`) derived from the staging
   tree — the source of truth for content.
2. **`scripts/compare-manifest.sh`** runs `extfs-dump` on each fixture and
   diffs the Rust manifest against the host manifest on the **content-truth
   projection** (`path|type|size|sha256|link_target`), sorted. Any difference is
   a bug in the read/namespace path. It also re-hashes the image before/after to
   verify the read-only invariant. Run with a fixture name to target one profile,
   or with no argument for all.
3. **`crates/extfs-testkit/tests/manifest_diff.rs`** reproduces the same shell
   pipeline in Rust: populate via `debugfs`, build a host manifest, run the
   compiled `extfs-dump` binary, and compare the projected manifests. It becomes
   the in-tree CI check that doesn't rely on the shell scripts being invoked.

`extfs-dump` is implemented in `crates/extfs-testkit/src/bin/extfs_dump.rs`.
_Metadata_ (ino/mode/nlink) is cross-checked separately against `debugfs stat`
in the crate test suite — the authoritative oracle — because on-disk inode
numbers and host stat numbers legitimately differ.

Fixtures land in `tests/fixtures/` and manifests in `tests/manifests/`; these are
generated on demand by the pipeline (the `tests/` tree ships empty).

## Fuzz smoke

`scripts/run-fuzz-smoke.sh` runs the deterministic no-panic fuzz smoke in
release mode (`cargo test -p extfs-core --test fuzz --release`). It fails if any
of 400 byte-mutated images causes a panic, an out-of-bounds access, a mutation
of the input, or a non-bounded error. Catches parser panics and read-path
overflows that unit tests on hand-built buffers might not reach. Longer corpus
fuzzing (libFuzzer/AFL++) is planned as a separate nightly job.

## FUSE smoke

`scripts/test-linux-fuse.sh` mounts a disposable ext4 image via the read-only
**Linux FUSE adapter** (`extfs-fuse`) and exercises the mounted view with real
POSIX tools: `ls`, `find`, `cat`, `readlink`, `cmp` (mount contents must equal
the staging source), and `tar`-style traversal. It asserts the **read-only
guarantee** (append/create/mkdir/rm must all fail) and that the image is
byte-for-byte unchanged after the RO mount. It **skips gracefully** if `/dev/fuse`
is absent, fuse is not in `/proc/filesystems`, or there are no mount privileges
— so a CI without FUSE doesn't hard-fail. This is the FUSE adapter's semantics
test, not an oracle for the parsing core (which the differential pipeline owns).

## License check

`scripts/check-licenses.py` enforces the dependency license policy. It parses
all `Cargo.toml` files directly (offline, no crate downloads) and fails on:
- any dependency whose name starts with a GPL/LGPL/AGPL prefix, or
- any external dependency not on the reviewed `ALLOWLIST` (`sha2`, `fuser`,
  `libc` — the `fuser`/`libc` pair is FUSE-adapter-only, `sha2` is test-tooling-
  only; the core is stdlib-only).

`--list` prints the effective dependency set. Backed by `THIRD_PARTY_LICENSES.md`.

## What each test catches — summary

| Check | Command | Catches |
|-------|---------|---------|
| Unit + integration | `cargo test --workspace` | Parsing logic, bounds/overflow, feature audit, clean/dirty gate, differential reads vs e2fsprogs |
| Fixture build | `./scripts/generate-fixtures.sh` | Drift in the fixture matrix or its e2fsck validation |
| Differential manifest | `./scripts/compare-manifest.sh` (and `manifest_diff.rs`) | Core read/namespace path disagreeing with host truth |
| Fuzz smoke | `./scripts/run-fuzz-smoke.sh` | Any panic / OOB / mutation / non-bounded error on corrupted input |
| FUSE smoke | `./scripts/test-linux-fuse.sh` | POSIX mapping of the FUSE adapter + EROFS read-only guarantee |
| License policy | `python3 scripts/check-licenses.py` | Unreviewed or GPL-family dependencies entering the workspace |

CI runs the format/clippy/build/test/fuzz/fixtures/manifest/license jobs, plus a
separate `fuse-smoke` job, in `.github/workflows/linux.yml` on `ubuntu-latest`
(installing `e2fsprogs fuse3 libfuse3-dev pkg-config`).
