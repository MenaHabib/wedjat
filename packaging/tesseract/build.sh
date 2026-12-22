#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 Mena Nabil Habib
#
# Builds Tesseract, the program that recognises text in pictures, for the Windows installer:
# one program without further libraries, and language data. Runs on Linux and needs git, cmake,
# ninja, nasm and g++-mingw-w64-x86-64-posix.
#
#   packaging/tesseract/build.sh OUTPUT
#
# OUTPUT becomes the folder that belongs next to wedjat.exe under the name "tesseract". The same
# program serves Windows on ARM, which runs programs for Intel and AMD processors as well.
set -eu

# English, Arabic, French, German and Spanish. More can be put into the folder "tessdata".
languages="eng ara fra deu spa"

here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"
output=$(cd "$1" && pwd)
work=${WORK:-$(mktemp -d)}
[ -n "${WORK:-}" ] || trap 'rm -rf "$work"' EXIT
mkdir -p "$work"
tools=x86_64-w64-mingw32
prefix=$work/prefix

# source NAME REPOSITORY COMMIT: git checks that the files are those of the commit.
source_of() {
  [ -d "$work/$1/.git" ] && return
  git init -q "$work/$1"
  git -C "$work/$1" fetch -q --depth 1 "https://github.com/$2" "$3"
  git -C "$work/$1" -c advice.detachedHead=false checkout -q FETCH_HEAD
}

source_of zlib madler/zlib 99623ef7097352da7993ba614161fd6a311e046e                     # 1.4
source_of libpng pnggroup/libpng cd952f49f95bb27154ae77dbb103032d95f6e580               # 1.6.59
source_of jpeg libjpeg-turbo/libjpeg-turbo 1c00544ba99ec151c3f4aa3c93c099f9079950cc     # 3.2.2
source_of openjpeg uclouvain/openjpeg 6c4a29b00211eb0430fa0e5e890f1ce5c80f409f          # 2.5.4
source_of tiff libsdl-org/libtiff d01a94be176f5f6a87f7ee1c0b32e65416aa2b4d              # 4.7.2
source_of leptonica DanBloomberg/leptonica 13275a278eb55b5746e33f95fbf5a2c8f604b3ab     # 1.87.0
source_of tesseract tesseract-ocr/tesseract fd17c671c51d6f752f5497345b8cd789297042a6    # 5.5.6
data=87416418657359cb625c412a48b6e1d6d41c29bd                                           # fast data

cat > "$work/windows.cmake" << END
set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_PROCESSOR AMD64)
set(CMAKE_C_COMPILER $tools-gcc-posix)
set(CMAKE_CXX_COMPILER $tools-g++-posix)
set(CMAKE_RC_COMPILER $tools-windres)
set(CMAKE_FIND_ROOT_PATH $prefix)
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)
END

# build NAME OPTIONS...
build() {
  name=$1
  shift
  # pkg-config must not find the libraries of this computer.
  PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig" PKG_CONFIG_PATH="" \
    cmake -S "$work/$name" -B "$work/$name-build" -G Ninja -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_TOOLCHAIN_FILE="$work/windows.cmake" -DCMAKE_INSTALL_PREFIX="$prefix" \
    -DCMAKE_PREFIX_PATH="$prefix" -DBUILD_SHARED_LIBS=OFF \
    -DCMAKE_POLICY_VERSION_MINIMUM=3.5 "$@" > "$work/$name.log" 2>&1 &&
    cmake --build "$work/$name-build" >> "$work/$name.log" 2>&1 &&
    cmake --install "$work/$name-build" >> "$work/$name.log" 2>&1 ||
    { tail -n 40 "$work/$name.log" >&2; exit 1; }
  echo "built $name"
}

build zlib -DZLIB_BUILD_TESTING=OFF -DZLIB_BUILD_SHARED=OFF
# The other projects look for the usual name.
cp "$prefix/lib/libzs.a" "$prefix/lib/libz.a"
build libpng -DPNG_SHARED=OFF -DPNG_TESTS=OFF -DPNG_TOOLS=OFF
build jpeg -DENABLE_SHARED=OFF -DWITH_TURBOJPEG=OFF -DWITH_TOOLS=OFF -DWITH_TESTS=OFF
build openjpeg -DBUILD_CODEC=OFF
build tiff -Dtiff-tools=OFF -Dtiff-tests=OFF -Dtiff-contrib=OFF -Dtiff-docs=OFF -Dzstd=OFF \
  -Dlzma=OFF -Dwebp=OFF -Djbig=OFF -Dlerc=OFF -Dlibdeflate=OFF
# So that it is found as a file, without the names of the libraries it uses.
rm -rf "$prefix/lib/cmake/tiff"
build leptonica -DBUILD_PROG=OFF -DSW_BUILD=OFF -DENABLE_GIF=OFF -DENABLE_WEBP=OFF
# Files instead of the names of other projects' targets, which Tesseract does not know.
libraries=
for l in tiff png jpeg openjp2 z; do
  libraries="$libraries;$prefix/lib/lib$l.a"
done
sed -i "s|INTERFACE_LINK_LIBRARIES \".*\"|INTERFACE_LINK_LIBRARIES \"${libraries#;}\"|" \
  "$prefix/lib/cmake/leptonica/LeptonicaTargets.cmake"
# Named with a capital letter by Tesseract, which matters on Linux.
ln -sf "$($tools-gcc-posix -print-file-name=libws2_32.a)" "$prefix/lib/libWs2_32.a"
echo "1 24 \"$here/tesseract.manifest\"" > "$work/manifest.rc"
$tools-windres "$work/manifest.rc" "$work/manifest.o"
build tesseract -DSW_BUILD=OFF -DBUILD_TRAINING_TOOLS=OFF -DBUILD_TESTS=OFF -DOPENMP_BUILD=OFF \
  -DGRAPHICS_DISABLED=ON -DDISABLE_CURL=ON -DDISABLE_ARCHIVE=ON -DDISABLE_TIFF=OFF \
  -DLEPT_TIFF_RESULT=0 -DLEPT_TIFF_RESULT__TRYRUN_OUTPUT= \
  -DENABLE_NATIVE=OFF -DINSTALL_CONFIGS=OFF -DCMAKE_EXE_LINKER_FLAGS="-static -s -L$prefix/lib $work/manifest.o"

cp "$prefix/bin/tesseract.exe" "$output/"
others=$($tools-objdump -p "$output/tesseract.exe" | sed -n 's/.*DLL Name: //p' |
  grep -iE 'gcc|stdc|pthread|tiff|png|jpeg|lept|zlib|openjp' || true)
[ -z "$others" ] || { echo "tesseract.exe needs $others" >&2; exit 1; }

mkdir -p "$output/tessdata"
for l in $languages; do
  curl -sSfL --retry 3 -o "$output/tessdata/$l.traineddata" \
    "https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/$data/$l.traineddata"
done
(cd "$output/tessdata" && sha256sum --quiet -c "$here/tessdata.sha256")

{
  echo "tesseract.exe and the language data are made from these projects."
  echo
  for part in "Tesseract:tesseract:LICENSE" "Leptonica:leptonica:leptonica-license.txt" \
    "libtiff:tiff:LICENSE.md" "libpng:libpng:LICENSE" "libjpeg-turbo:jpeg:LICENSE.md" \
    "IJG JPEG library:jpeg:README.ijg" "OpenJPEG:openjpeg:LICENSE" "zlib:zlib:LICENSE"; do
    title=${part%%:*}
    file=${part#*:}
    echo "==================== $title ===================="
    echo
    cat "$work/${file%%:*}/${file#*:}"
    echo
  done
  echo "The language data (tessdata_fast) has the same licence as Tesseract."
} > "$output/LICENCES.txt"
du -sh "$output" | cut -f1
