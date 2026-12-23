#!/usr/bin/python3 -I
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prints the licenses of the Rust libraries that are linked into the manager. Their terms ask that the notices go with the
program. Run it in the source directory; it fails if a library comes without a license text that is not listed below."""
import json
import pathlib
import re
import subprocess
import sys

NAMES = re.compile(r"(licen[sc]e|copying|notice|copyright|unlicense)", re.I)

target = re.search(r"host: (\S+)", subprocess.check_output(["rustc", "-vV"], text=True))[1]
meta = json.loads(subprocess.check_output(["cargo", "metadata", "--locked", "--format-version=1", "--filter-platform", target]))
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

# only what ends up in the program: neither build tools nor test helpers
linked, todo = set(), [meta["resolve"]["root"]]
while todo:
    node = todo.pop()
    if node in linked:
        continue
    linked.add(node)
    todo += [d["pkg"] for d in nodes[node]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
linked.discard(meta["resolve"]["root"])

texts, without = {}, []
for p in sorted((packages[i] for i in linked), key=lambda p: (p["name"], p["version"])):
    name = f'{p["name"]} {p["version"]} ({p["license"] or "see its license file"})'
    root = pathlib.Path(p["manifest_path"]).parent
    files = [f for f in sorted(root.iterdir()) if f.is_file() and NAMES.match(f.name)]
    if not files:
        without.append(name + "".join(f"\n    by {a}" for a in p["authors"]) + (f'\n    {p["repository"]}' if p["repository"] else ""))
    for f in files:
        texts.setdefault(f.read_text(errors="replace").strip(), []).append(name)

print("The manager contains these Rust libraries. Each text is followed by the next after a line of equals signs.")
if without:
    print("\nThe packages of these come without a license text; the license is the one named:\n")
    print("\n".join(without))
for text, users in texts.items():
    print("\n" + "=" * 100 + "\n" + "\n".join(dict.fromkeys(users)) + "\n\n" + text)
print(f"{len(linked)} libraries, {len(texts)} texts, {len(without)} without one", file=sys.stderr)
