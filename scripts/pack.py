#!/usr/bin/env python3
"""Puts an extension folder into one .shizuku file, which every Shizuku app can add.

usage: scripts/pack.py FOLDER [OUTPUT]
"""
import json, sys
from pathlib import Path

if len(sys.argv) not in (2, 3):
    sys.exit(__doc__)
folder = Path(sys.argv[1])
extension = json.loads((folder / "extension.json").read_text("utf-8-sig"))
names = {n for s in extension.get("scripts", []) for n in s.get("js", []) + s.get("css", [])}
for name in names:
    if not (folder / name).resolve().is_relative_to(folder.resolve()):
        sys.exit(f"{name} is outside the folder")
extension["files"] = {n: (folder / n).read_text("utf-8") for n in sorted(names)}
out = Path(sys.argv[2]) if len(sys.argv) == 3 else Path(f"{extension['id']}.shizuku")
out.write_text(json.dumps(extension, ensure_ascii=False), "utf-8")
print(out)
