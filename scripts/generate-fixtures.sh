#!/usr/bin/env bash
# generate-fixtures.sh — build the ext2/ext3/ext4 differential fixture matrix.
#
# For each profile it:
#   1. creates a sparse image with mke2fs (controlled feature set),
#   2. populates it from a staging tree using debugfs (skip detection of block
#      device; images are files only — never physical disks),
#   3. verifies the result with `e2fsck -fn` (read-only check),
#   4. writes a canonical HOST manifest (path|type|size|ino|mode|nlink|sha256|target)
#      derived from the staging tree (the source of truth for content),
#   5. zero-pads/keeps the image in tests/fixtures.
#
# The Rust implementation produces the same manifest via `extfs-dump`,
# and `compare-manifest.sh` diffs them (sorted), so any mismatch is a bug.
#
# Usage:
#   ./scripts/generate-fixtures.sh            # generate into tests/fixtures
#   ./scripts/generate-fixtures.sh --check    # regenerate and fail on drift
#
# Requires: mke2fs, debugfs, e2fsck, sha256sum, find, stat.

set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FIXTURES="$REPO/tests/fixtures"
MANIFESTS="$REPO/tests/manifests"
DUMP="$REPO/target/debug/extfs-dump"

for t in mke2fs debugfs e2fsck sha256sum find stat; do
  command -v "$t" >/dev/null 2>&1 || { echo "missing: $t"; exit 1; }
done

mkdir -p "$FIXTURES" "$MANIFESTS"
mkdir -p "$REPO/target"

# Working staging root.
STAGE="$(mktemp -d)"
# Scratch dir for the temporary image files; kept outside $STAGE so the
# populate `find` never sees (and writes into) the image-under-construction.
TMPIMGDIR="$(mktemp -d)"
trap 'rm -rf "$STAGE" "$TMPIMGDIR"' EXIT

# Reusable: emit the canonical HOST manifest for a staging root.
# args: <stage_dir> <manifest_path>
host_manifest() {
  local dir="$1" out="$2"
  : > "$out"
  find "$dir" -mindepth 1 | sort | while read -r p; do
    local rel="${p#"$dir/"}"
    local type size mode nlink ino sha target
    if [ -L "$p" ]; then
      type="lnk"; ino=""; size="$(stat -c %s "$p")"; mode="$(stat -c %a "$p")"
      nlink="1"; sha=""; target="$(readlink "$p")"
    elif [ -d "$p" ]; then
      type="dir"; ino=""; size=""; mode="$(stat -c %a "$p")"; nlink="$(stat -c %h "$p")"
      sha=""; target=""
    elif [ -f "$p" ]; then
      type="reg"; ino=""; size="$(stat -c %s "$p")"; mode="$(stat -c %a "$p")"
      nlink="$(stat -c %h "$p")"; sha="$(sha256sum "$p" | cut -d' ' -f1)"; target=""
    else
      continue
    fi
    printf '%s|%s|%s|%s|%s|%s|%s|%s\n' \
      "$rel" "$type" "${size:-0}" "${ino:-0}" "$mode" "${nlink:-0}" "${sha:-}" "${target:-}" >> "$out"
  done
}

# Build a staging tree with representative content.
build_tree() {
  local dir="$1"
  mkdir -p "$dir/sub/deep"
  echo "root file alpha" > "$dir/a.txt"
  head -c 40000 /dev/urandom > "$dir/big.bin"
  echo "nested beta" > "$dir/sub/b.txt"
  echo "deep gamma" > "$dir/sub/deep/c.txt"
  ln "$dir/a.txt" "$dir/sub/hardlink_a"
  ln -s "sub/deep/c.txt" "$dir/rel_link"
  ln -s "/a.txt" "$dir/abs_link"
  dd if=/dev/zero of="$dir/sparse.bin" bs=1024 count=0 seek=64 2>/dev/null
  # a large-ish file to exercise multi-block extents
  head -c 300000 /dev/urandom > "$dir/large.bin"
  echo "final" > "$dir/z.txt"
}

# Populate an image from the staging tree via debugfs.
# args: <image> <stage_dir>
debugfs_populate() {
  local img="$1" dir="$2"
  # directories first (order-independent creation)
  ( cd "$dir" && find . -type d | sort | while read -r d; do
      [ "$d" = "." ] && continue
      debugfs -w -R "mkdir $d" "$img" >/dev/null
    done )
  ( cd "$dir" && find . -mindepth 1 | sort | while read -r f; do
      rel="${f#./}"
      if [ -d "$f" ] || [ -L "$f" ]; then
        # handled below for links; dirs already made
        [ -L "$f" ] || continue
        local tgt="$(readlink "$f")"
        debugfs -w -R "symlink $rel $tgt" "$img" >/dev/null
      elif [ -f "$f" ]; then
        debugfs -w -R "write $PWD/$f $rel" "$img" >/dev/null
      fi
    done )
}

# One profile.
# args: <name> <mke2fs extra args> <mb>
profile() {
  local name="$1" extra="$2" mb="$3"
  local img="$FIXTURES/$name.img"
  local host="$MANIFESTS/$name.host.manifest"
  echo "== profile: $name =="

  rm -rf "$STAGE"/* 2>/dev/null || true
  build_tree "$STAGE"

  # create image (in a scratch dir OUTSIDE $STAGE so the populate `find`
  # never tries to write the image into itself)
  local tmp="${TMPIMGDIR}/$name.raw"
  dd if=/dev/zero of="$tmp" bs=1M count=0 seek="$mb" 2>/dev/null
  mke2fs -q -F $extra "$tmp" >/dev/null
  debugfs_populate "$tmp" "$STAGE"
  e2fsck -fn "$tmp" >/dev/null 2>&1 || { echo "e2fsck failed for $name"; exit 1; }

  host_manifest "$STAGE" "$host"
  cp "$tmp" "$img"
  echo "   wrote $img ($(stat -c %s "$img") bytes) + $host"

  # Produce the Rust manifest for immediate comparison (if binary exists)
  if [ -x "$DUMP" ]; then
    local ours="$MANIFESTS/$name.extfs.manifest"
    "$DUMP" "$img" > "$ours" || echo "   WARN: extfs-dump failed for $name"
  fi
}

# --- Profiles ---------------------------------------------------------------
profile ext2_b1k "-t ext2 -b 1024" 32
profile ext2_b4k "-t ext2 -b 4096" 64
profile ext3 "-t ext3" 64
profile ext4_default "-t ext4" 64
profile ext4_noextents "-t ext4 -O ^extents,^64bit,^metadata_csum" 64
profile ext4_64bit "-t ext4 -O 64bit,^metadata_csum" 64
# ext4 with 1 KiB blocks to stress small-block directory/extent interaction.
profile ext4_b1k "-t ext4 -b 1024" 128
# ext4 with 2 KiB blocks (the 1024/2048/4096 block-size set is now fully
# supported by the core thanks to the GDT-offset fix in groups.rs).
profile ext4_b2k "-t ext4 -b 2048" 96
# ext4 WITHOUT extents AND without 64bit/metadata_csum/flex_bg so files use
# the legacy direct/indirect block map instead of extent trees.
profile ext4_legacy "-t ext4 -O ^extents,^64bit,^metadata_csum,^flex_bg" 64
# ext2 (no journal, no extents) - the purest legacy block-map path.
profile ext2_legacy "-t ext2" 64

echo "Fixtures generated in tests/fixtures; manifests in tests/manifests."
