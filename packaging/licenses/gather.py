#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Gather the license texts of every Rust library in a Linux build into
packaging/licenses/rust-crates.txt, which every package ships.

Run it after changing dependencies (it needs no network once the crates
are downloaded, which any build does):

    python3 packaging/licenses/gather.py

The list of libraries is the same one crates/THIRD_PARTY_NOTICES.md shows:
`cargo tree` for x86_64 Linux, without test-only libraries, plus any
library the notices table names. A test (app/src/packaging_tests.rs)
checks that the file is there and names the vendored libraries.
"""
import hashlib
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(HERE, "rust-crates.txt")
TARGET = "x86_64-unknown-linux-gnu"
NAMES = ("LICENSE", "LICENCE", "COPYING", "UNLICENSE", "NOTICE")
# Crates whose license files sit in a shared folder above them.
SHARED = {"cxx-qt": "crates/cxx-qt/LICENSES"}


def run(*args):
    return subprocess.run(args, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def wanted():
    """(name, version) of every library in a Linux build."""
    tree = run("cargo", "tree", "--offline", "--locked", "--workspace", "-e", "normal,build",
               "--target", TARGET, "--prefix", "none", "-f", "{p}")
    found = set()
    for line in tree.splitlines():
        parts = line.split()
        if len(parts) >= 2:
            found.add((parts[0], parts[1].lstrip("v")))
    with open(os.path.join(ROOT, "crates", "THIRD_PARTY_NOTICES.md"), encoding="utf-8") as f:
        for line in f:
            m = re.match(r"^\| ([A-Za-z0-9_-]+) \| ([0-9][^ |]*) \|", line)
            if m:
                found.add((m.group(1), m.group(2)))
    return found


def license_files(pkg):
    d = os.path.dirname(pkg["manifest_path"])
    files = sorted(f for f in os.listdir(d) if f.upper().startswith(NAMES) and os.path.isfile(os.path.join(d, f)))
    if pkg.get("license_file"):
        lf = os.path.normpath(os.path.join(d, pkg["license_file"]))
        if os.path.isfile(lf) and os.path.basename(lf) not in files:
            files.append(os.path.relpath(lf, d))
    paths = [os.path.join(d, f) for f in files]
    if not paths:
        for prefix, shared in SHARED.items():
            if pkg["name"].startswith(prefix) or pkg["name"] == "qt-build-utils":
                s = os.path.join(ROOT, shared)
                paths = [os.path.join(s, f) for f in sorted(os.listdir(s))]
    return paths


def main():
    meta = json.loads(run("cargo", "metadata", "--format-version", "1", "--offline", "--locked",
                          "--filter-platform", TARGET))
    members = set(meta["workspace_members"])
    by_key = {(p["name"], p["version"]): p for p in meta["packages"]}
    own = {(p["name"], p["version"]) for p in meta["packages"] if p["id"] in members}
    want = sorted(wanted() - own)
    seen = {}
    apache = None
    missing = []
    out = [
        "License texts of the Rust libraries in Lantern Link",
        "=" * 51,
        "",
        "Lantern Link (GPL-3.0-or-later) is built with the libraries below.",
        "Each keeps its own license; their texts follow, as each library ships",
        "them. Where two texts are exactly the same, the second points back to",
        "the first. Made by packaging/licenses/gather.py.",
        "",
    ]
    for name, version in want:
        pkg = by_key.get((name, version))
        if pkg is None:
            missing.append(f"{name} {version}")
            continue
        out.append(f"== {name} {version} ==")
        out.append(f"License: {pkg.get('license') or 'see below'}")
        if pkg.get("repository"):
            out.append(f"Source: {pkg['repository']}")
        paths = license_files(pkg)
        if not paths:
            if "Apache-2.0" not in (pkg.get("license") or "") or apache is None:
                sys.exit(f"{name} {version} ships no license file; add its text by hand")
            out.append("This library ships no license file of its own. It is used here under")
            out.append(f"the Apache License 2.0: the same text as {apache} above.")
        for path in paths:
            with open(path, encoding="utf-8", errors="replace") as f:
                text = f.read().strip("\n")
            key = hashlib.sha256(" ".join(text.split()).encode()).hexdigest()
            label = os.path.basename(path)
            if key in seen:
                out.append(f"-- {label}: the same text as {seen[key]} above.")
            else:
                seen[key] = f"{name} {version} ({label})"
                if apache is None and "APACHE" in label.upper() and "Apache License" in text:
                    apache = seen[key]
                out.append(f"-- {label} --")
                out.append(text)
        out.append("")
    if missing:
        sys.exit("Not found in cargo metadata: " + ", ".join(missing))
    with open(OUT, "w", encoding="utf-8") as f:
        f.write("\n".join(out).rstrip("\n") + "\n")
    print(f"Wrote {len(want)} libraries to {os.path.relpath(OUT, ROOT)}")


if __name__ == "__main__":
    main()
