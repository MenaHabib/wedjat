#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 Mena Nabil Habib
#
# Builds the Windows installer with NSIS (on any system):
#
#   packaging/windows/build.sh VERSION PROGRAMS OUTPUT.exe
#
# PROGRAMS holds the Windows programs, wedjat.dll, THIRD-PARTY.txt and the folder "tesseract" made
# by packaging/tesseract/build.sh.
set -eu

version=$1
programs=$(cd "$2" && pwd)
output=$(cd "$(dirname "$3")" && pwd)/$(basename "$3")

makensis -V2 -WX "-DVERSION=$version" "-DNUMBERS=${version%%-*}" "-DPROGRAMS=$programs" \
  "-DOUTPUT=$output" "$(dirname "$0")/wedjat.nsi"
