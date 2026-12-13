#!/bin/sh
# Builds dist/one-<version>-windows.zip from Linux.
# Needs: mingw-w64-gcc, rustup target x86_64-pc-windows-gnu, and a shared win64 FFmpeg 9.x
# build (https://github.com/BtbN/FFmpeg-Builds, lgpl-shared) unpacked in ffmpeg-win/.
set -e
cd "$(dirname "$0")/.."
scripts/check.sh
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
grep -q "^## \[$version\]" CHANGELOG.md || { echo "CHANGELOG.md has no entry for $version" >&2; exit 1; }
ffmpeg=$(echo "$PWD"/ffmpeg-win/ffmpeg-*)
# The intrinsic headers produce bindings rustc rejects, and nothing here needs them.
FFMPEG_DIR=$ffmpeg \
BINDGEN_EXTRA_CLANG_ARGS="--target=x86_64-w64-mingw32 -I/usr/x86_64-w64-mingw32/include -D__IMMINTRIN_H -D__X86INTRIN_H" \
    cargo build --release --target x86_64-pc-windows-gnu -p one
out=dist/one-$version
rm -rf "$out" "$out-windows.zip"
mkdir -p "$out"
cp target/x86_64-pc-windows-gnu/release/one.exe CHANGELOG.md packaging/READ-ME.txt "$out"
x86_64-w64-mingw32-strip "$out"/one.exe
# Only the libraries one.exe links, not the whole FFmpeg build.
for lib in avcodec avfilter avformat avutil swresample swscale; do cp "$ffmpeg"/bin/$lib-*.dll "$out"; done
scripts/fetch-fonts.sh
cp -r fonts "$out"/fonts
cp "$ffmpeg"/LICENSE.txt "$out"/FFMPEG-LICENSE.txt
(cd dist && zip -qr "one-$version-windows.zip" "one-$version")
rm -rf "$out"
echo "dist/one-$version-windows.zip"
