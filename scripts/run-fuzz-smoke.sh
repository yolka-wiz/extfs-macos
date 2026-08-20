#!/usr/bin/env bash
# run-fuzz-smoke.sh — run the deterministic no-panic fuzz smoke in CI.
#
# Single shared entrypoint for both PR-time and nightly long-fuzz. The iteration
# and per-image flip budgets default to the crate's compile-time constants (400 /
# 5) when the env vars are unset, so PR CI is bit-for-bit deterministic; nightly
# sets EXTFS_FUZZ_ITERATIONS (and optionally EXTFS_FUZZ_MAX_MUTATIONS) for a
# longer run.
#
# Budget knobs (honored if set):
#   EXTFS_FUZZ_ITERATIONS     default 400
#   EXTFS_FUZZ_MAX_MUTATIONS  default 5
#
# Longer corpus fuzzing (libFuzzer/AFL++) is a separate nightly consideration.
# This short, seeded smoke fails if ANY mutated image causes a panic.

set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO"

# Forward (or default) the budget knobs to the harness; exporting makes them
# explicit so the run is auditable from the CI log, and leaves deterministic
# defaults in place when the caller doesn't override them.
export EXTFS_FUZZ_ITERATIONS="${EXTFS_FUZZ_ITERATIONS:-400}"
export EXTFS_FUZZ_MAX_MUTATIONS="${EXTFS_FUZZ_MAX_MUTATIONS:-5}"

echo "fuzz-smoke budget: iterations=${EXTFS_FUZZ_ITERATIONS} max_flips/image=${EXTFS_FUZZ_MAX_MUTATIONS}"
cargo test -p extfs-core --test fuzz --release -- --nocapture 2>&1 | tail -20
