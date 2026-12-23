#!/bin/sh
# Unpacks the Windows zip and starts the program with only what a clean Windows has on its PATH.
#   sh scripts/smoke-package.sh dist/one-x.y.z-windows.zip
set -eu
zip=${1:?usage: smoke-package.sh <zip>}
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT

"$SYSTEMROOT/System32/tar.exe" -xf "$zip" -C "$(cygpath -w "$dir")"
exe=$(find "$dir" -type f -name one.exe)
[ -n "$exe" ] && [ "$(echo "$exe" | wc -l)" -eq 1 ] || { echo "Expected one packaged one.exe" >&2; exit 1; }

unset FFMPEG_DIR
system=$(cygpath -u "$SYSTEMROOT")
# Not `timeout` by name: it is not on the clean PATH.
timeout=$(command -v timeout)
status=0
(cd "$dir" && PATH="$system/System32:$system" ONE_DATA_DIR="$(cygpath -w "$dir/data")" \
    "$timeout" 30 "$exe" --smoke-test) || status=$?
[ $status != 124 ] || { echo "Packaged executable did not exit in 30 seconds" >&2; exit 1; }
[ $status = 0 ] || { echo "Packaged executable exited with $status" >&2; exit 1; }
echo "Packaged executable loaded FFmpeg and exited successfully"
