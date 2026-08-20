# macOS Setup (FSKit) — PLAN / UNVERIFIED

> **STATUS: NOT YET VALIDATED.** Nothing on this page is verified. There is **no
> macOS FSKit adapter implementation in the repository** (`adapters/macos-fskit/`
> does not exist), no macOS CI, and no evidence any of this works. This document
> is a **setup checklist for the future Mac phase** and every claim is a plan,
> not a result. Do not advertise or rely on any macOS behavior until each step
> is exercised on a real Mac or a macOS VM and recorded here.

## Why this is a plan, not a fact

The implemented and CI-tested deliverable is the **Linux core** plus Linux CLI
tools and a Linux FUSE diagnostic adapter. macOS integration was explicitly
deferred. The portable Rust core (`crates/extfs-core`) and the C ABI value types
(`crates/extfs-capi`) are the intended foundation for a Swift FSKit adapter, but
the adapter itself is unimplemented and the C ABI currently exports no function
trampolines (it defines shared `#[repr(C)]` types only). Nothing in this repo
has been compiled or run for macOS.

## Requirements to validate macOS (future)

- A **real Apple Silicon Mac**, or a macOS VM host (e.g. `tart`/Tahoe), ideally
  as a **self-hosted GitHub Actions runner** — hosted `macos-*` runners can
  build but are not where runtime FSKit activation gets validated.
- **macOS 15.4 or newer** — FSKit is available from macOS 15.4 (and the FSKit
  framework is intended for full adoption around 15.6). Verify the exact
  OS/Xcode/SDK/architecture before recording any result.
- Xcode command-line tools and a toolchain capable of building a Swift runtime
  module that links the Rust C ABI (`crates/extfs-capi`, built as a
  `cdylib`/`staticlib`).
- The package must declare and be signed with the **FSKit entitlement**:
  `com.apple.developer.fskit.fsmodule`. Without it the module will not be
  accepted by the FSKit runtime.

## Planned setup checklist (unverified)

1. **Build the stock Apple FSKit sample first.** Before wiring any Rust code,
   build and run Apple's own FSKit sample filesystem (from Apple's FSKit
   documentation/sample code) on the target Mac. Record the exact macOS, Xcode,
   SDK, architecture, and signing context that work. This de-risks the toolchain
   and proves the FSKit activation path with known-good code.
2. **Attach a raw ext image.** Create a raw ext2/ext3/ext4 image on the host with
   e2fsprogs (`mke2fs`/`debugfs`/`e2fsck`) — the same fixtures the Linux pipeline
   uses — and expose it to the FSKit module as the block source (this maps to the
   read-only `extfs-core::Block` / `extfs-block` interface).
3. **Test FSKit activation.** Load the module, check `log show` for FSKit
   registration, attempt to mount the attached image, and confirm the volume
   appears (Finder / Disk Arbitration). Read directory entries and file contents
   through the mounted volume.
4. **Exercise read-only semantics.** Confirm every mutation (create/write/
   delete/rename) fails read-only through the FSKit mount and that the source
   image is byte-for-byte unchanged.
5. **Record evidence.** For every checked item, note version numbers and the
   exact commands used, and update the status banner at the top of this file from
   "UNVERIFIED" to a dated, evidence-backed note.

## Open questions (do not guess)

- Which FSKit session type and provider lifetime the adapter should use.
- How to bridge the C ABI types (`ExtfsStat`, `ExtfsDirent`, `ExtfsErrorCode`)
  into Swift `FS*` structures, and where to enforce the panic-containment rule
  (the C ABI trampolines do not exist yet).
- Signing / notarization / distribution constraints for a userspace FSKit module.

Until these are answered by real hardware/VM runs, **assume none of the macOS
path works**.

---

## Adapter scaffold status (added by scaffold task)

An **unverified Swift FSKit skeleton** now exists at `adapters/macos-fskit/`
(host app + plugin-style filesystem-extension target) per plan section 4.5. It
is **scaffold only** — authored on Linux with no Swift toolchain, so it is
**not compiled and not validated**. See `adapters/macos-fskit/README.md` for
the full inventory and TODO list. Highlights:

- Marshals every FSKit operation to the Rust C ABI in
  `crates/extfs-capi/include/extfs.h` via a bridging header
  (`HEADER_SEARCH_PATHS = $(SRCROOT)/../../crates/extfs-capi/include`) and an
  alternate `module.modulemap`; the Swift layer contains **no ext4 parsing**.
- `FSBlockDeviceResource`-backed `extfs_block_ops` adapter
  (`ExtfsBlockOps.swift` / `MacBlockDevice.swift`); the FSKit read call is
  stubbed to `EIO` until verified so the Rust core never sees garbage.
- `com.apple.developer.fskit.fsmodule` entitlement + media matching in the
  extension `Info.plist`; mutations return `EXTFS_EROFS`.
- `.github/workflows/macos-build.yml` builds/tests the Rust core and
  cross-compiles `extfs-core` for `aarch64-apple-darwin` (verified); the signed
  FSKit activation path is explicitly **not** covered by CI (needs a real Mac).

### What has been verified vs not

- **Verified (on Linux):** `extfs-core` builds and tests on the host, and
  `cargo build -p extfs-core --target aarch64-apple-darwin` succeeds;
  `cargo check -p extfs-capi --target aarch64-apple-darwin` type-checks. The
  `extfs-capi` staticlib/cdylib **link** step needs the Apple SDK/linker and is
  not reproducible on Linux.
- **NOT verified (anywhere):** all Swift/FSKit behavior — compilation,
  entitlement acceptance, media matching, probing, mounting, and read-only
  semantics. These require the hardware/VM runs described above.

