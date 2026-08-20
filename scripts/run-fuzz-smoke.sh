#!/usr/bin/env bash
# run-fuzz-smoke.sh — run the deterministic no-panic fuzz smoke in CI.
#
# Longer corpus fuzzing (libFuzzer/AFL++) is a separate nightly job. This short,
# seeded smoke runs in every PR and fails if ANY mutated image causes a panic.

set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO"
cargo test -p extfs-core --test fuzz --release 2>&1 | tail -12
