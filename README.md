# extfs-macos

A permissively licensed (MIT), **read-only** ext2/ext3/ext4 filesystem
implementation for modern macOS, built with a portable Rust core.

```
Rust portable core ──(panic-safe C ABI)──► Swift macOS FSKit adapter
        │
        └──► Linux CLI tools + Linux FUSE (reference/differential-test adapters)
```

The **Linux core is the authoritative, fully CI-tested deliverable**. macOS
integration (FSKit) is a thin adapter and is validated on a real Mac (self-hosted
runner / tart VM image), not on hosted CI.

## Status

This is an in-development **read-only MVP**. Write support, repair, and journal
replay are explicitly **out of scope** and will never be advertised without a
separate design + crash-recovery evidence.

## Safety model

- **Read-only.** No API path can write the source device.
- **Dirty filesystems that require journal recovery are rejected**, never
  silently replayed.
- **Unsupported ext4 incompatible feature bits are always rejected**, never
  silently ignored.
- All parsing is bounds-checked; no read ever touches past the device length.
- Rust panics are contained at the FFI boundary and never cross the C ABI.

## Repository layout

```
crates/
  extfs-core/     portable parser (superblocks, blocks, inodes, extents, dirs)
  extfs-block/    block-device trait + file-backed implementation
  extfs-capi/     narrow panic-safe C ABI (for Swift/FUSE adapters)
  extfs-inspect/  print filesystem metadata as JSON  (vs dumpe2fs)
  extfs-cat/      read arbitrary inode bytes from an image (vs kernel reads)
  extfs-testkit/  shared test helpers / fixture manifest types
adapters/
  linux-fuse/     read-only Linux FUSE adapter (diagnostic reference)
  macos-fskit/    Swift FSKit adapter (validated on a real Mac)
tests/            fixtures, manifests, malformed, differential, recovery
fuzz/             fuzz targets (superblock, inodes, extents, dirs, ...)
scripts/          fixture generation, manifest diff, sanitizers, fuzz smoke
```

## Building & testing

```bash
cargo build --workspace
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
./scripts/generate-fixtures.sh --check   # regenerates image fixtures + manifests
./scripts/compare-manifest.sh            # differential vs Linux kernel/e2fsprogs
./scripts/run-fuzz-smoke.sh              # short deterministic fuzz smoke
./scripts/check-licenses.py              # dependency license policy gate
```

## Platforms

| Platform | Role | CI |
|----------|------|----|
| Linux | Core development + differential-test oracle | GitHub Actions |
| macOS (macOS 15.4+/15.6+, Apple Silicon first) | FSKit adapter + activation + Finder/Disk Arbitration | Build-only on hosted; runtime on real Mac / tart VM |

See `docs/` for architecture, feature matrix, macOS setup, testing, and the
security model.

## License / third-party

MIT for original code — see `LICENSE-MIT`. The dependency/license policy and the
continuous inventory live in `THIRD_PARTY_LICENSES.md`. GPL/AGPL code is not
copied into the shipping core.
