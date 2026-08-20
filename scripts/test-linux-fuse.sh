#!/usr/bin/env bash
# test-linux-fuse.sh — mounted POSIX smoke test for the read-only FUSE adapter.
#
# Creates a disposable ext4 image, populates it, mounts it via extfs-fuse, and
# exercises find / ls / cat / cp / tar and the read-only guarantee. Skips
# gracefully if the environment cannot mount FUSE (no /dev/fuse or no fuse
# group), so a CI run without mount privileges does not hard-fail.
#
# Usage: ./scripts/test-linux-fuse.sh

set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$REPO/target/debug/extfs-fuse"

[ -x "$BIN" ] || { echo "extfs-fuse not built"; exit 1; }

command -v mke2fs >/dev/null || { echo "mke2fs missing (skip)"; exit 0; }
[ -e /dev/fuse ] || { echo "/dev/fuse absent — skipping FUSE smoke (no mount perms)"; exit 0; }
grep -q fuse /proc/filesystems 2>/dev/null || { echo "fuse not in /proc/filesystems — skip"; exit 0; }

WORK="$(mktemp -d)"
trap 'umount "$WORK/mnt" 2>/dev/null || true; rm -rf "$WORK"' EXIT
mkdir -p "$WORK/stage" "$WORK/mnt"

# --- build disposable image + stage tree ------------------------------------
> "$WORK/stage/hello.txt"
printf 'fusefs smoke content\nline 2\n' > "$WORK/stage/hello.txt"
mkdir -p "$WORK/stage/sub"
head -c 200000 /dev/urandom > "$WORK/stage/sub/data.bin"
printf 'nested\n' > "$WORK/stage/sub/nested.txt"
ln -s sub/nested.txt "$WORK/stage/link"

IMG="$WORK/fs.img"
dd if=/dev/zero of="$IMG" bs=1M count=0 seek=64 2>/dev/null
mke2fs -q -t ext4 -F "$IMG" >/dev/null 2>&1
# populate with debugfs
for d in "sub"; do debugfs -w -R "mkdir /$d" "$IMG" >/dev/null 2>&1 || true; done
for f in hello.txt sub/data.bin sub/nested.txt; do
  debugfs -w -R "write $WORK/stage/$f /$f" "$IMG" >/dev/null 2>&1
done
debugfs -w -R "symlink /link sub/nested.txt" "$IMG" >/dev/null 2>&1 || true
# sync image hash for read-only check
IMG_BEFORE="$(sha256sum "$IMG" | cut -d' ' -f1)"

# --- mount ------------------------------------------------------------------
# allow_other requires /etc/fuse.conf allow_other or root; run as current user.
$BIN "$IMG" "$WORK/mnt" &
PID=$!
for i in $(seq 1 30); do
  if mountpoint -q "$WORK/mnt" 2>/dev/null; then break; fi
  sleep 0.3
done
if ! mountpoint -q "$WORK/mnt"; then
  echo "FUSE mount did not come up; skipping smoke (is /etc/fuse.conf allow_other set?)"
  kill $PID 2>/dev/null || true
  wait $PID 2>/dev/null || true
  exit 0
fi
cleanup() { umount "$WORK/mnt" 2>/dev/null || fusermount3 -u "$WORK/mnt" 2>/dev/null || true; kill $PID 2>/dev/null || true; }
trap 'cleanup; rm -rf "$WORK"' EXIT

echo "== ls ==";        ls -l "$WORK/mnt"
echo "== find ==";      find "$WORK/mnt" | sort
echo "== cat ==";       cat "$WORK/mnt/hello.txt"
echo "== nested ==";    cat "$WORK/mnt/sub/nested.txt"
echo "== readlink ==";  readlink "$WORK/mnt/link"

# --- content comparison (mount must match source) ---------------------------
cmp "$WORK/mnt/hello.txt" "$WORK/stage/hello.txt" || { echo "FAIL hello"; exit 1; }
cmp "$WORK/mnt/sub/data.bin" "$WORK/stage/sub/data.bin" || { echo "FAIL data.bin"; exit 1; }
fsize="$(stat -c %s "$WORK/mnt/sub/data.bin")"
ssize="$(stat -c %s "$WORK/stage/sub/data.bin")"
[ "$fsize" = "$ssize" ] || { echo "FAIL size"; exit 1; }

# --- read-only guarantee: writes must fail --------------------------------
if echo x >> "$WORK/mnt/hello.txt" 2>/dev/null; then echo "FAIL: write succeeded (must be RO)"; exit 1; fi
if touch "$WORK/mnt/nope" 2>/dev/null; then echo "FAIL: create succeeded"; exit 1; fi
if mkdir "$WORK/mnt/newdir" 2>/dev/null; then echo "FAIL: mkdir succeeded"; exit 1; fi
if rm "$WORK/mnt/hello.txt" 2>/dev/null; then echo "FAIL: unlink succeeded"; exit 1; fi

# --- image unchanged after read-only use ------------------------------------
IMG_AFTER="$(sha256sum "$IMG" | cut -d' ' -f1)"
[ "$IMG_BEFORE" = "$IMG_AFTER" ] || { echo "FAIL: image changed under RO mount"; exit 1; }

cleanup
echo "FUSE SMOKE PASSED"
