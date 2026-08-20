# CONTRIBUTING

## Mission

Read-only ext2/ext3/ext4 for modern macOS via a portable Rust core. Linux is
the authoritative development and differential-testing platform; macOS (FSKit)
is adapted on top and validated on a real Mac.

## Ground rules

1. **Branch per task**, not commits to `main`. Rebase/merge and open a PR.
2. **Commit each step** with a clear message after a verified milestone.
3. **Update docs as you change code.** Markdown docs (except `README.md`) are
   **structured**: an `H1` title plus `##`-sectioned body — no wall-of-text.
4. **No push-to-main.** CI (`ci/run-ci.sh` / the `linux.yml` workflow) must be
   green on your branch first. (Bootstrap note: this repo uses `git push`
   against a dedicated branch until the first merge.)
5. **No junk, secrets, or data** in commits. `.gitignore` covers image
   fixtures and build artifacts; never commit real disk images or credentials.
6. **TDD for new behavior.** `RED → GREEN → REFACTOR`: write the failing test,
   run it and confirm the failure, implement the minimum to pass, then run
   again and refactor. See `skills/test-driven-development`.

## Definition of done per change

- `cargo fmt --all -- --check` passes
- `cargo clippy --workspace --all-targets -- -D warnings` passes
- targeted tests pass; new behavior has tests
- `scripts/check-licenses.py` passes (no unreviewed/GPL dependencies)
- any new dependency is added to `THIRD_PARTY_LICENSES.md`
- docs updated as needed

## Running everything locally

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
./scripts/generate-fixtures.sh --check
./scripts/compare-manifest.sh
./scripts/run-fuzz-smoke.sh
./scripts/check-licenses.py
```

## Testing policy

- Every supported fixture must match the Linux manifest output.
- Every malformed fixture returns a bounded, deterministic error.
- No fuzz target panics; no unresolvable memory/panic escapes past FFI.
- No unsupported incompatible feature is silently accepted.
- Source images remain byte-for-byte unchanged after read-only use
  (`sha256sum` before/after).

## macOS / FSKit

Platform-specific claims are **unverified until exercised on real hardware/VM**.
Before any macOS claim, record the exact macOS, Xcode, SDK, CPU architecture,
and signing context (`docs/macos-setup.md`).
