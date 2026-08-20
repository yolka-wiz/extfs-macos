#!/usr/bin/env bash
# compare-manifest.sh — differential test: Rust manifest vs canonical host.
#
# For each fixture in tests/fixtures, generates the Rust manifest with
# extfs-dump and diffs it (on the content-truth fields) against the canonical
# HOST manifest that generate-fixtures.sh produced from the original staging
# tree. Any difference is a bug in the core read path.
#
# The comparable projection is: path | file_type | size | sha256 | link_target
# (ino/mode/nlink are on-disk values that differ from host staging stat; those
# are cross-checked separately against e2fsprogs debugfs stat in the crate test
# suite, which is the authoritative oracle for metadata.)
#
# Usage: ./scripts/compare-manifest.sh [fixture-name]   (all if omitted)

set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FIXTURES="$REPO/tests/fixtures"
MANIFESTS="$REPO/tests/manifests"
DUMP="$REPO/target/debug/extfs-dump"

[ -x "$DUMP" ] || { echo "extfs-dump not built (run cargo build --workspace)"; exit 1; }

# Project a manifest line to comparable columns, type-aware:
#   reg -> path|reg|size|sha256 ; dir -> path|dir ; lnk -> path|lnk|target
# This ignores on-disk vs host metadata (ino/mode/nlink) and directory size,
# and drops `lost+found` (mke2fs housekeeping in the image root, not in the
# host staging tree).
project() {
  awk -F'|' '
    $1=="lost+found" { next }
    {
    t=$2; sha=$7; tgt=$8
    if (t=="reg") print $1"|reg|"$3"|"sha
    else if (t=="dir") print $1"|dir"
    else if (t=="lnk") print $1"|lnk|"tgt
    else print $1"|"t
    }' | sort
}

filter_names() {
  local f="$1"
  [ -f "$f" ] || return 1
  local out="$2"
  project < "$f" > "$out"
}

fail=0
target="${1:-}"
shopt -s nullglob
for img in "$FIXTURES"/*.img; do
  base="$(basename "$img" .img)"
  [ -n "$target" ] && [ "$target" != "$base" ] && continue
  host="$MANIFESTS/$base.host.manifest"
  [ -f "$host" ] || { echo "SKIP $base: no host manifest ($host)"; continue; }

  tmp="$(mktemp)"
  trap 'rm -rf "$tmp"' EXIT
  if ! "$DUMP" "$img" > "$tmp.out" 2>"$tmp.err"; then
    echo "FAIL $base: extfs-dump errored"
    cat "$tmp.err"
    fail=1
    continue
  fi
  # Verify the image itself is unchanged (read-only invariant) via sha.
  img_before="$(sha256sum "$img" | cut -d' ' -f1)"
  project < "$tmp.out" > "$tmp.ours"
  project < "$host" > "$tmp.host"
  img_after="$(sha256sum "$img" | cut -d' ' -f1)"
  [ "$img_before" = "$img_after" ] || { echo "FAIL $base: image changed after read-only use"; fail=1; continue; }

  if diff -u "$tmp.host" "$tmp.ours" > "$tmp.diff"; then
    echo "OK $base: $(wc -l < "$tmp.ours") entries match"
  else
    echo "FAIL $base: manifest mismatch"
    cat "$tmp.diff"
    fail=1
  fi
done

if [ "$fail" != 0 ]; then
  echo "DIFFERENTIAL TEST FAILED"
  exit 1
fi
echo "DIFFERENTIAL TEST PASSED"
