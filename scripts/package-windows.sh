#!/bin/sh
# Builds dist/one-<version>-windows.zip on Windows, run with the sh that comes with Git.
# Needs: Rust with the MSVC toolchain and the Visual Studio C++ build tools, and LLVM (for bindgen).
# Checks nothing: release what has been pushed, which the pre-push hook has tested.
set -e
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | tr -d '\r')
grep -q "^## \[$version\]" CHANGELOG.md || { echo "CHANGELOG.md has no entry for $version" >&2; exit 1; }
# The C runtime goes into the program, so that a PC without the Visual C++ runtime can start it.
RUSTFLAGS="-C target-cpu=x86-64-v3 -C target-feature=+crt-static" \
    cargo build --release --target x86_64-pc-windows-msvc -p one
out=dist/one-$version
rm -rf "$out" "$out-windows.zip"
mkdir -p "$out"
cp target/x86_64-pc-windows-msvc/release/one.exe CHANGELOG.md packaging/READ-ME.txt "$out"
# Only the libraries one.exe links, not the whole FFmpeg build.
for lib in avcodec avfilter avformat avutil swresample swscale; do cp ffmpeg-win/bin/$lib-*.dll "$out"; done
scripts/fetch-fonts.sh
cp -r fonts "$out"/fonts
cp ffmpeg-win/LICENSE.txt "$out"/FFMPEG-LICENSE.txt
"$SYSTEMROOT/System32/tar.exe" -a -cf "$out-windows.zip" -C dist "one-$version"
rm -rf "$out"
echo "$out-windows.zip"
