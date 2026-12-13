#!/bin/sh
# Downloads FFmpeg into ffmpeg-win/ from github.com/BtbN/FFmpeg-Builds, pinned to one monthly build (those
# are kept for two years):
#   the LGPL shared build that one is linked and packaged with (include/, lib/, bin/),
#   and in cli/ the ffmpeg and ffprobe commands of the static GPL build. The tests make their footage with
#   them, which needs x264 and x265. They are never packaged.
set -eu
cd "$(dirname "$0")/.."
build=ffmpeg-n9.1-7-gb19b76de55-win64
version=$build-9.1
[ "$(cat ffmpeg-win/VERSION 2>/dev/null)" = "$version" ] && exit 0
rm -rf ffmpeg-win
mkdir -p ffmpeg-win/cli
# Windows' own tar reads zip files; the one in Git's sh does not.
tar="$SYSTEMROOT/System32/tar.exe"
fetch() {
    curl -fL --progress-bar -o ffmpeg-win/ffmpeg.zip \
        "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/$1.zip"
    echo "$2 *ffmpeg-win/ffmpeg.zip" | sha256sum --quiet -c -
}
fetch "$build-lgpl-shared-9.1" 6a8af335105d39a89a4314b03d913e5e2d37a54301ba3c88e9d4a02b04fdced7
"$tar" -xf ffmpeg-win/ffmpeg.zip -C ffmpeg-win --strip-components 1
fetch "$build-gpl-9.1" 9eed0a1d7afe36f2ecb44c03104a545c62ef87cc017f7d862ea18bffe0204a14
"$tar" -xf ffmpeg-win/ffmpeg.zip -C ffmpeg-win/cli --strip-components 2 \
    "$build-gpl-9.1/bin/ffmpeg.exe" "$build-gpl-9.1/bin/ffprobe.exe"
rm ffmpeg-win/ffmpeg.zip
echo "$version" > ffmpeg-win/VERSION
