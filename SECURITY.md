# Security Policy

## Reporting a vulnerability

Please **do not open a public issue**. Report privately by emailing the
maintainers (address listed in the repository history / project owner).

Include, where possible:

- the affected version / commit;
- a minimal reproducer (ideally a small crafted ext4 image) — this makes
  triage dramatically faster;
- whether the issue is a crash/panic, out-of-bounds access, or logic error.

We follow a **90-day coordinated disclosure** window for confirmed, remotely
reachable issues and will credit reporters unless they ask otherwise.

## Scope

- The Rust parser (`crates/extfs-core/`) is the security-sensitive core: it
  parses attacker-controlled on-disk structures. Bounds checking and
  bounded-resource parsing are invariants (see `docs/security-model.md`).
- The C ABI (`crates/extfs-capi/`) must never let a Rust panic cross the
  boundary (caught at the trampoline).
- The macOS FSKit adapter, while Swift, drives the C ABI; mutation operations
  must always fail read-only.

## Out of scope

- Write support does not exist, so write-journal/replay corruption is not a
  current threat surface.
- Physical-device data loss: the tool is read-only and must never mutate a
  source image.

## Handling a dirty / malformed image

Dirty filesystems requiring journal recovery and images with unsupported
incompatible feature bits are **rejected**, never partially parsed or mutated.
Report any case where they are not.
