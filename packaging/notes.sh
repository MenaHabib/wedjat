#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 Mena Nabil Habib
#
# Prints the notes for a release: its part of CHANGELOG.md, and which file is for whom.
#
#   packaging/notes.sh VERSION [FOLDER]
#
# With the folder of finished files, only those that are there are named.
set -eu

version=$1
files=${2:-}
changes=$(cd "$(dirname "$0")/.." && pwd)/CHANGELOG.md

part=$(awk -v version="$version" '
  /^## / { on = ($2 == version); next }
  on { print }
' "$changes" | sed -e '/./,$!d')
if [ -z "$part" ]; then
  echo "::error::CHANGELOG.md has no part \"## $version\"" >&2
  exit 1
fi
# GitHub shows each line break of a release text, so paragraphs and list items become one line.
unwrap() {
  awk '
    function flush() { if (held != "") print held; held = "" }
    /^$/ || /^[#|]/ { flush(); print; next }
    /^- / { flush(); held = $0; next }
    { sub(/^ +/, ""); held = (held == "" ? $0 : held " " $0) }
    END { flush() }
  '
}

printf '%s\n\n' "$part" | unwrap

echo "## Which file?"
echo
echo "| For | File |"
echo "|---|---|"
row() {
  if [ -z "$files" ] || [ -f "$files/$2" ]; then
    echo "| $1 | \`$2\` |"
  fi
}
row "Windows 10 and 11" "wedjat-$version-windows-x64-setup.exe"
row "Windows, without installing" "wedjat-$version-windows-x64.zip"
row "Windows 11 on ARM" "wedjat-$version-windows-arm64-setup.exe"
row "Windows 11 on ARM, without installing" "wedjat-$version-windows-arm64.zip"
row "Ubuntu 22.04 or newer, Debian 12 or newer" "wedjat_${version}_amd64.deb"
row "Ubuntu or Debian on ARM" "wedjat_${version}_arm64.deb"
row "Fedora and similar" "wedjat-$version.x86_64.rpm"
row "Fedora and similar on ARM" "wedjat-$version.aarch64.rpm"
row "Other Linux systems" "wedjat-$version-linux-x86_64.tar.gz"
row "Other Linux systems on ARM" "wedjat-$version-linux-aarch64.tar.gz"
row "Mac with Apple silicon" "wedjat-$version-macos-arm64.dmg"
row "Mac with an Intel processor" "wedjat-$version-macos-x64.dmg"
unwrap << 'END'

**Windows shows a warning** when you start the installer, because it has no paid signature: choose "More info", then
"Run anyway". To check that a file is really from this project, see "Verifying downloads" in the
[README](https://github.com/MenaHabib/wedjat#verifying-downloads).
END
