#!/usr/bin/env python3
"""check-licenses.py — enforce the dependency license policy for extfs-macos.

Policy (see THIRD_PARTY_LICENSES.md):
  * No dependency in the workspace may carry a GPL/AGPL/LGPL-family license.
  * Every dependency must appear in the machine-reviewed inventory (ALLOWLIST).
  * The core is stdlib-only: any dependency that is not on the allowlist is a
    hard failure.

It parses Cargo.toml files (no crate downloads, offline and fast) rather than
trusting cargo-metadata, so it is stable and dependency-free.

Usage:
  ./scripts/check-licenses.py          # check the workspace (fail on policy break)
  ./scripts/check-licenses.py --list   # print the effective dependency set
Exit 0 on pass, 1 on policy failure.
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

# The machine-reviewed allowlist. Key = crate name, value = human statement.
# Deliberately tiny: the core is stdlib-only.
ALLOWLIST = {
    # Test tooling only (extfs-testkit): sha2 for manifest hashing in CI.
    # MIT OR Apache-2.0, never linked into the shipping core.
    "sha2": "MIT OR Apache-2.0 (dual) - test tooling only, reviewed 2026-08-20",
    # Linux FUSE adapter only (extfs-fuse), never in the macOS/core path.
    "fuser": "MIT/Apache-2.0 (dual) - extfs-fuse adapter only, reviewed 2026-08-20",
    "libc": "MIT OR Apache-2.0 (dual) - extfs-fuse adapter only, reviewed 2026-08-20",
}

BANNED_PREFIXES = ("gpl", "lgpl", "agpl")


def workspace_members() -> set[str]:
    """Names of crates defined inside this workspace (internal deps)."""
    members = set()
    root = REPO / "Cargo.toml"
    if root.exists():
        text = root.read_text()
        # workspace.members = [ "crates/extfs-core", ... ]
        m = re.search(r"members\s*=\s*\[(.*?)\]", text, re.S)
        if m:
            for item in re.findall(r'"([^"]+)"', m.group(1)):
                p = (REPO / item).resolve()
                mf = p / "Cargo.toml"
                if mf.exists():
                    t = mf.read_text()
                    nm = re.search(r'name\s*=\s*"([^"]+)"', t)
                    if nm:
                        members.add(nm.group(1))
    return members


def collect_workspace_deps() -> set[str]:
    """Gather dependency names declared by any crate in the workspace."""
    internal = workspace_members()
    deps: set[str] = set()
    manifests = list((REPO / "crates").glob("*/Cargo.toml"))
    root = REPO / "Cargo.toml"
    if root.exists():
        manifests.append(root)

    dep_table = re.compile(r"^\s*\[(?:dev-)?dependencies\]\s*$")
    dep_line = re.compile(
        r"^\s*(?P<name>[A-Za-z0-9_-]+)\s*=\s*(?:\"(?:\d|\.|[-+0-9])|{)",
    )

    for mf in manifests:
        try:
            text = mf.read_text()
        except OSError:
            continue
        in_table = False
        for line in text.splitlines():
            if dep_table.match(line):
                in_table = True
                continue
            m = dep_line.match(line)
            if m:
                if in_table:
                    name = m.group("name")
                    if name not in internal:
                        deps.add(name)
                continue
            # A new top-level table ([...]) ends the current deps table.
            if in_table and line.strip().startswith("["):
                in_table = False
    return deps


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--list", action="store_true", help="print deps and exit 0")
    args = ap.parse_args()

    deps = collect_workspace_deps()
    if args.list:
        for d in sorted(deps):
            print(d)
        return 0

    failures: list[str] = []
    if not deps:
        print("OK: no external dependencies (stdlib-only core).")
        return 0
    for d in sorted(deps):
        low = d.lower()
        if any(low.startswith(p) for p in BANNED_PREFIXES):
            failures.append(f"{d}: banned license family (GPL/AGPL/LGPL)")
        elif d not in ALLOWLIST:
            failures.append(
                f"{d}: not in the reviewed inventory "
                "(add to ALLOWLIST + THIRD_PARTY_LICENSES.md after review)"
            )

    if failures:
        for f in failures:
            print(f"FAIL: {f}", file=sys.stderr)
        print(
            "Dependency license policy check FAILED — no unreviewed/GPL "
            "dependencies are permitted in the shipping core.",
            file=sys.stderr,
        )
        return 1
    print(f"OK: {len(deps)} dependency(ies) all on the reviewed allowlist.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
