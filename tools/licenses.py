#!/usr/bin/env python3
"""Every license text that must travel with the Windows program, as one file:
ours, the notices, and that of each library in it.

    python3 tools/licenses.py OUTPUT.txt
"""
import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
NAMES = ("license", "licence", "copying", "copyright", "notice", "ofl")


def texts(folder):
    return sorted(p for p in folder.iterdir() if p.is_file() and p.name.lower().startswith(NAMES))


def main(out):
    tree = subprocess.run(
        ["cargo", "tree", "--locked", "--target", "x86_64-pc-windows-gnu", "-p", "lantern-link-windows",
         "-e", "normal", "--prefix", "none", "--format", "{p}"],
        cwd=ROOT, check=True, capture_output=True, text=True).stdout
    used = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    meta = json.loads(subprocess.run(["cargo", "metadata", "--locked", "--format-version", "1"],
                                     cwd=ROOT, check=True, capture_output=True, text=True).stdout)
    parts = [("Lantern Link", [ROOT / "LICENSE"]),
             ("Notices", [ROOT / "THIRD_PARTY_NOTICES.md", ROOT / "crates" / "THIRD_PARTY_NOTICES.md"])]
    for p in sorted((ROOT / "assets").rglob("*")):
        if p.is_dir() and texts(p):
            parts.append((str(p.relative_to(ROOT)), texts(p)))
    # Copied in as C code, so cargo doesn't know them.
    for name, files in (("libvpx", ("LICENSE", "PATENTS")), ("dav1d", ("COPYING",))):
        parts.append((name, [ROOT / "crates" / name / f for f in files]))
    missing = []
    for p in sorted(meta["packages"], key=lambda p: p["name"]):
        if (p["name"], "v" + p["version"]) not in used or p["name"].startswith("lantern-"):
            continue
        found = texts(pathlib.Path(p["manifest_path"]).parent)
        if not found:
            missing.append(f"{p['name']} {p['version']} ({p['license']})")
        parts.append((f"{p['name']} {p['version']} ({p['license']})", found))
    line = "=" * 72
    text = ""
    for title, files in parts:
        text += f"{line}\n{title}\n{line}\n\n" + "\n\n".join(f.read_text(encoding="utf-8", errors="replace").strip() for f in files) + "\n\n\n"
    pathlib.Path(out).write_text(text, encoding="utf-8")
    print(f"{len(parts)} parts, {len(text)} letters")
    if missing:
        sys.exit("No license text found for: " + ", ".join(missing))


if __name__ == "__main__":
    main(sys.argv[1])
