# macOS FSKit adapter — SCAFFOLD / UNVERIFIED

**STATUS: SCAFFOLD ONLY. NOT VALIDATED ANYWHERE.** This directory was authored on
Linux where there is no Swift toolchain, no Xcode, and no macOS SDK. It has
**not been compiled**. Do not advertise that it works. It is a well-formed,
correct-by-construction *structure* that must be validated on a real Mac (the
project's plan uses `tart`/Tahoe macOS VMs and, ideally, a self-hosted runner).

What **is** verified is documented in `docs/macos-setup.md` and covered by the
Linux + macOS Rust CI jobs: the `extfs-core` crate compiles and passes memory/IO
tests on Linux **and** cross-compiles for `aarch64-apple-darwin`; the
`extfs-capi` C ABI type-checks for that target. Everything Swift/FSKit in this
folder is UNVERIFIED.

## What the plan asks for (section 4.5) and where it lives

| Plan item | Location |
|---|---|
| Host application | `ExtfsHost/ExtfsHostApp.swift` |
| FSKit application-extension target | `ExtfsFilesystemExtension/` (Swift sources) |
| `com.apple.developer.fskit.fsmodule` entitlement | `ExtfsFilesystemExtension/ExtfsFilesystemExtension.entitlements` |
| Extension `Info.plist` + media matching | `ExtfsFilesystemExtension/Info.plist` |
| Probe / load path | `ExtfsFileSystemModule.swift` (principal class) |
| `FSBlockDeviceResource` backend | `MacBlockDevice.swift` + `ExtfsBlockOps.swift` |
| inode → `FSItemIdentifier` mapping | `ExtfsFileSystemExtension.swift` (`inode(for:)` TODO) |
| read-only lookup/getattr/readdir/read/readlink/statfs | `ExtfsCoreBridge.swift` (marshalling) + `ExtfsFileSystemExtension.swift` (FSKit stubs) |
| EROFS on mutations | `ExtfsFileSystemExtension.swift` (create/write/delete/rename → `EXTFS_EROFS`) |

## C ABI import

The adapter calls the Rust C ABI defined in `crates/extfs-capi/include/extfs.h`:

- **Bridging header:** `ExtfsFilesystemExtension/ExtfsBridging.h` does
  `#include <extfs.h>`; the include path is provided at build time as
  `HEADER_SEARCH_PATHS = $(SRCROOT)/../../crates/extfs-capi/include` (set in the
  Xcode project and `build.sh`). This references the shared header "by path
  relative to the crate" as the task requires.
- **Module map (alternative):** `ExtfsFilesystemExtension/module.modulemap`
  exposes `import ExtfsC` and resolves `extfs.h` by a path relative to the
  module map's own directory. Use *either* the bridging header *or* the module
  map, not both.

The Swift marshalling (`ExtfsCoreBridge.swift`) calls only the documented ABI:
`extfs_open`, `extfs_close`, `extfs_stat_inode`, `extfs_lookup`, `extfs_readdir`,
`extfs_read`, `extfs_readlink`, plus the `extfs_block_ops` vtable supplied by
`ExtfsBlockOps.swift`. It contains **no ext4 parsing** — every on-disk question
is delegated to the Rust core.

## What is TODO before this can work on a real Mac

1. **Confirm the Swift-C-ABI importer names** — the exact argument labels /
   optionality the Swift Clang importer generates for `extfs_*` symbols
   (tagged `TODO(swift-cabi)`).
2. **Confirm FSKit API** — class hierarchy, open/lookup/getattr/readdir/read/
   readlink/statfs signatures, `FSItem`/`FSItemIdentifier`/`FSVolume`/
   `FSFileName` types, block-resource read API, media-matching keys
   (tagged `TODO(FSKit)`). These differ across macOS releases; validate against
   the stock FSKit sample on the target OS first (docs/macos-setup.md step 1).
3. **Wire a real byte source** — `MacBlockDevice.swift` intentionally throws
   `EIO` until the `FSBlockDeviceResource` read call is verified (so the Rust
   core sees a clean I/O error rather than garbage).
4. **Sign + activate** — activation needs the FSKit entitlement **and** signing
   (or at least a developer-signed .systemextension install). This is why CI
   builds unsigned and explicitly does **not** validate runtime activation.

## Building (manual, on a Mac)

```bash
cd adapters/macos-fskit
./build.sh        # rustup target add aarch64-apple-darwin
                  # cargo build -p extfs-capi --target aarch64-apple-darwin --release
                  # xcodebuild ... CODE_SIGNING_ALLOWED=NO
```

The `build.sh` uses `RUSTFLAGS="-C panic=unwind"` so the FFI's
`catch_unwind` containment actually works (see `crates/extfs-capi/src/lib.rs`).
It links the Rust core as a **staticlib** into the appex.

## Verification status matrix

| Item | Status |
|---|---|
| `extfs-core` builds on Linux (cargo test) | ✅ verified (Linux CI) |
| `extfs-core` cross-compiles for `aarch64-apple-darwin` | ✅ verified (see docs below / job output) |
| `extfs-capi` type-checks for `aarch64-apple-darwin` | ✅ verified (`cargo check`) |
| `extfs-capi` links on `aarch64-apple-darwin` | ⚠️ link-limited on Linux (no Apple SDK) |
| Swift compiles | ❌ UNVERIFIED (no toolchain here) |
| FSKit activation / mounting / read-only semantics on macOS | ❌ UNVERIFIED (needs a real Mac / VM) |
