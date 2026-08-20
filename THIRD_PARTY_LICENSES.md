# THIRD_PARTY_LICENSES

This is the **machine-reviewed license inventory**. `scripts/check-licenses.py`
fails CI if a new dependency is added without being listed here, or if a
dependency introduces a GPL/AGPL/LGPL policy conflict with this MIT project.

## Policy

- The shipping core (`crates/*`) contains only **MIT / Apache-2.0 / permissive**
  dependencies. GPL/AGPL/LGPL dependencies are rejected at the workspace level.
- A permissive claim must be verified against the actual license file in the
  dependency, never just its README or crates.io page.
- Block/byte primitives are stdlib-only by design; the core has **zero external
  runtime dependencies** unless a case is made and this file is updated.

## Inventory

| Crate / tool | Version | License | Status |
|--------------|---------|---------|--------|
| `sha2` (test tooling only, `extfs-testkit`) | 0.10 | MIT OR Apache-2.0 | Reviewed 2026-08-20; used only for manifest hashing in test/CI, not in the shipping core |
| `fuser` (`extfs-fuse` adapter only) | 0.15 | MIT/Apache-2.0 | Reviewed 2026-08-20; Linux FUSE adapter only, never in the macOS/core path |
| `libc` (`extfs-fuse` adapter only) | 0.2 | MIT OR Apache-2.0 | Reviewed 2026-08-20; errno constants for the FUSE adapter |
| (core crates) | — | stdlib-only | — |

## Reference / oracle tools (not linked into the shipping core)

These are used during development and CI **as tools only**; none are copied into
the implementation.

| Tool | Source | License | Use |
|------|--------|---------|-----|
| `e2fsprogs` (`mke2fs`, `debugfs`, `dumpe2fs`, `e2fsck`) | tytso/e2fsprogs | GPL-2.0+ / LGPL (library) | Fixture generation + differential oracle only |

## Licensing scrutiny notes

- `ext4fuse` and `lwext4` are GPL-relevant and are **references only**, never
  copied into the core.
- `rust-fs-ext4` (MIT) is a candidate reference and must be **independently
  audited** before any code is reused; independent clean-room implementation is
  safer.
- `ExtendFS` is GPL-3.0-or-later (App Store exception) — do not copy without
  legal review.
