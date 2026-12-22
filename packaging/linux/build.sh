#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 Mena Nabil Habib
#
# Builds the Linux packages (.deb, .rpm and .tar.gz) from finished programs:
#
#   packaging/linux/build.sh VERSION PROGRAMS LICENCES OUTPUT
#
# PROGRAMS is the folder with the built programs, LICENCES the file written by licences.py.
set -eu

version=$1
programs=$(cd "$2" && pwd)
licences=$(realpath "$3")
mkdir -p "$4"
output=$(cd "$4" && pwd)
root=$(cd "$(dirname "$0")/../.." && pwd)
machine=$(uname -m)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

tree=$work/tree
install -d "$tree/usr/bin" "$tree/usr/lib/wedjat" "$tree/usr/share/doc/wedjat"
for p in wedjat wedjat-cli wedjat-idx wedjat-reader; do
  install -m 755 "$programs/$p" "$tree/usr/bin/$p"
done
install -m 644 "$programs/libwedjat.so" "$tree/usr/lib/wedjat/libwedjat.so"
install -m 644 "$root/bindings/c/wedjat.h" "$tree/usr/lib/wedjat/wedjat.h"
for d in README.md TRADEMARKS.md docs/ADMINISTRATION.md docs/API.md docs/GUIDE.md; do
  install -m 644 "$root/$d" "$tree/usr/share/doc/wedjat/"
done
install -m 644 "$root/LICENSE" "$tree/usr/share/doc/wedjat/copyright"
install -m 644 "$licences" "$tree/usr/share/doc/wedjat/THIRD-PARTY.txt"
"$programs/wedjat" --write-package-files "$tree/usr/share"

# The oldest C library that the programs run with depends on the system they were built on.
glibc=$(for f in "$tree"/usr/bin/* "$tree/usr/lib/wedjat/libwedjat.so"; do objdump -T "$f"; done |
  grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -V | tail -n 1)
[ -n "$glibc" ] || { echo "can't tell which C library the programs need" >&2; exit 1; }

# The archive: the same files, to unpack anywhere.
name=wedjat-$version-linux-$machine
mkdir "$work/$name"
cp -r "$tree/usr/." "$work/$name/"
tar -C "$work" --owner=0 --group=0 -czf "$output/$name.tar.gz" "$name"

about="Finds files by name, by content and by metadata: documents, archives, mail, pictures
 with text recognition, and indexes for repeated searches."

if command -v dpkg-deb > /dev/null; then
  case $machine in
    x86_64) arch=amd64 ;;
    aarch64) arch=arm64 ;;
    *) arch=$machine ;;
  esac
  deb=$work/deb
  cp -r "$tree" "$deb"
  mkdir "$deb/DEBIAN"
  # A version such as 1.0.0-beta.1 comes before 1.0.0 only with a tilde.
  cat > "$deb/DEBIAN/control" << END
Package: wedjat
Version: $(echo "$version" | tr - '~')
Architecture: $arch
Maintainer: Mena Nabil Habib <wedjat@0x4d4e.net>
Installed-Size: $(du -sk "$tree" | cut -f1)
Depends: libc6 (>= $glibc), libgcc-s1
Recommends: libxkbcommon0, libxkbcommon-x11-0, libgl1, libwayland-client0, tesseract-ocr
Section: utils
Priority: optional
Homepage: https://github.com/MenaHabib/wedjat
Description: Fast file and content search
 $about
END
  dpkg-deb --root-owner-group --build "$deb" "$output/wedjat_${version}_$arch.deb" > /dev/null
fi

if command -v rpmbuild > /dev/null; then
  cat > "$work/wedjat.spec" << END
Name: wedjat
Version: $(echo "$version" | tr - '~')
Release: 1
Summary: Fast file and content search
License: AGPL-3.0-only
URL: https://github.com/MenaHabib/wedjat
AutoReqProv: no
Requires: glibc >= $glibc, libgcc
Recommends: libxkbcommon, libxkbcommon-x11, mesa-libGL, libwayland-client, tesseract
%define _build_id_links none
%define __os_install_post %{nil}
%description
$about
%install
cp -r $tree/. %{buildroot}/
%files
$(cd "$tree" && find . -type f | sed 's/^\.//; s/.*/"&"/')
END
  rpmbuild -bb --define "_topdir $work/rpm" "$work/wedjat.spec" > "$work/rpm.log" 2>&1 ||
    { cat "$work/rpm.log"; exit 1; }
  find "$work/rpm/RPMS" -name '*.rpm' -exec cp {} "$output/wedjat-$version.$machine.rpm" \;
fi

ls "$output"
