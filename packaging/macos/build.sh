#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 Mena Nabil Habib
#
# Builds the macOS app and disk image from finished programs (needs a Mac):
#
#   packaging/macos/build.sh VERSION PROGRAMS LICENCES OUTPUT_FILE.dmg
set -eu

version=$1
programs=$2
licences=$3
output=$4
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

app=$work/Wedjat/Wedjat.app/Contents
mkdir -p "$app/MacOS" "$app/Resources" "$app/Frameworks"
for p in wedjat wedjat-cli wedjat-idx wedjat-reader; do
  cp "$programs/$p" "$app/MacOS/"
done
cp "$programs/libwedjat.dylib" "$app/Frameworks/"
cp "$root/assets/icon/wedjat.icns" "$app/Resources/"
cp "$root/LICENSE" "$root/README.md" "$root/docs/GUIDE.md" "$app/Resources/"
cp "$licences" "$app/Resources/THIRD-PARTY.txt"
sed "s/@VERSION@/$version/g" "$root/packaging/macos/Info.plist" > "$app/Info.plist"
ln -s /Applications "$work/Wedjat/Applications"

# Without a paid developer account the app is only signed for itself, which Apple silicon needs.
codesign --force --deep --sign - "$work/Wedjat/Wedjat.app"
rm -f "$output"
hdiutil create -volname Wedjat -srcfolder "$work/Wedjat" -format UDZO "$output"
