#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 Mena Nabil Habib
"""Writes the licences of all libraries that are part of Wedjat's programs.

    python3 packaging/licences.py TARGET OUTPUT

TARGET is a Rust target such as x86_64-pc-windows-msvc. Libraries used only for building or
testing are left out.
"""

import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
PROGRAMS = {"wedjat", "wedjat-cli", "wedjat-idx", "wedjat-reader", "wedjat-ffi"}
NAMES = ("license", "licence", "copying", "notice", "copyright", "unlicense")


def libraries(target):
    data = json.loads(
        subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target],
            cwd=ROOT,
            check=True,
            capture_output=True,
        ).stdout
    )
    packages = {p["id"]: p for p in data["packages"]}
    needs = {
        n["id"]: [
            d["pkg"] for d in n["deps"] if any(k["kind"] is None for k in d["dep_kinds"])
        ]
        for n in data["resolve"]["nodes"]
    }
    todo = [i for i, p in packages.items() if p["name"] in PROGRAMS]
    seen = set(todo)
    while todo:
        for need in needs[todo.pop()]:
            if need not in seen:
                seen.add(need)
                todo.append(need)
    found = [packages[i] for i in seen if not packages[i]["name"].startswith("wedjat")]
    return sorted(found, key=lambda p: (p["name"].lower(), p["version"]))


def texts(package):
    folder = pathlib.Path(package["manifest_path"]).parent
    for file in sorted(folder.iterdir()):
        if file.name.lower().startswith(NAMES):
            for f in sorted(file.iterdir()) if file.is_dir() else [file]:
                if f.is_file():
                    yield f.read_text("utf-8", "replace").strip().replace("\r\n", "\n")


def main():
    target, output = sys.argv[1:]
    found = libraries(target)
    lines = [
        "Wedjat contains the following libraries. Each is used under the licence named with it;",
        "the licence texts follow the list.",
        "",
    ]
    used_by = {}
    for p in found:
        licence = p["license"] or "see its text"
        lines.append(f"- {p['name']} {p['version']}: {licence}")
        if p["authors"]:
            lines.append(f"  by {', '.join(a.split(' <')[0] for a in p['authors'])}")
        if p["repository"]:
            lines.append(f"  {p['repository']}")
        for text in texts(p):
            used_by.setdefault(text, []).append(f"{p['name']} {p['version']}")
    for text, names in used_by.items():
        lines += ["", "=" * 100, "Licence of " + ", ".join(names), "=" * 100, "", text]
    pathlib.Path(output).write_text("\n".join(lines) + "\n", "utf-8")
    print(f"{len(found)} libraries, {len(used_by)} licence texts")


if __name__ == "__main__":
    main()
