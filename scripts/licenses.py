#!/usr/bin/env python3
"""The license texts of every crate inside a build, for the release packages.

scripts/licenses.py TARGET > THIRD-PARTY-LICENSES.txt      (TARGET like x86_64-pc-windows-msvc)
"""
import json, pathlib, subprocess, sys

meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", sys.argv[1]]))
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
# What the two programs are built from (not what only the tests or build scripts use).
todo = [i for i, p in packages.items() if p["name"] in ("sheetforge", "sheetforge-mcp") and p["source"] is None]
seen = set()
while todo:
    i = todo.pop()
    if i not in seen:
        seen.add(i)
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
texts, bare = {}, []
for p in sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: (p["name"], p["version"])):
    folder = pathlib.Path(p["manifest_path"]).parent
    # Crates from one git repository keep the license at its top.
    places = [folder, *(list(folder.parents)[:3] if p["source"].startswith("git+") else [])]
    found = next((f for d in places if (f := sorted(f for f in d.iterdir() if f.is_file() and f.name.upper().startswith(("LICEN", "COPYING", "NOTICE", "UNLICENSE"))))), [])
    name = f"{p['name']} {p['version']} ({p['license'] or 'see its file'})"
    if not found:
        bare.append(f"{name}: {p['repository'] or 'no address given'}")
    for f in found:
        texts.setdefault(f.read_text(errors="replace").strip(), []).append(name)
print("SheetForge is built with the open-source packages below. Above each\nlicense text are the packages that come with it. SheetForge's own license is in LICENSE-MIT and LICENSE-APACHE.\n")
for text, names in sorted(texts.items(), key=lambda t: t[1][0].lower()):
    print("=" * 100, *dict.fromkeys(names), "-" * 100, text, "", sep="\n")
if bare:
    print("=" * 100, "These come without a license file of their own; the license is the one named here:", "", *bare, sep="\n")
