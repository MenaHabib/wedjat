#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 Mena Nabil Habib
"""Sets Wedjat's version everywhere it stands.

    python3 packaging/version.py 1.0.0-beta.1
"""

import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent


def main():
    if len(sys.argv) != 2 or not re.fullmatch(r"\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?", sys.argv[1]):
        sys.exit("usage: packaging/version.py 1.2.3 (or 1.2.3-beta.1)")
    new = sys.argv[1]
    cargo = ROOT / "Cargo.toml"
    text = cargo.read_text()
    old = re.search(r'^version = "(.*)"$', text, re.M).group(1)
    text = text.replace(f'\nversion = "{old}"\n', f'\nversion = "{new}"\n', 1)
    # Wedjat's own parts, which are named with their folder.
    text = re.sub(
        r'^(wedjat-\S+ = \{ path = "[^"]+", version = ")[^"]+"', rf'\g<1>{new}"', text, flags=re.M
    )
    cargo.write_text(text)
    project = ROOT / "bindings/dotnet/Wedjat/Wedjat.csproj"
    project.write_text(
        re.sub(r"<Version>.*</Version>", f"<Version>{new}</Version>", project.read_text())
    )
    subprocess.run(["cargo", "update", "--workspace", "--offline"], cwd=ROOT, check=True)
    print(f"{old} -> {new}")


main()
