#!/bin/sh
# The installer as a user meets it, silently: install, start, install again over it (an upgrade keeps the same
# id), start again, uninstall. The user's data folder and a project saved elsewhere must come through all of
# it untouched, and nothing of the program may be left behind.
#   sh scripts/smoke-setup.sh dist/one-x.y.z-setup.exe [dist/one-w.v.u-setup.exe]
# With a second, older installer, that version is installed first and the first one is the upgrade.
set -eu
setup=${1:?usage: smoke-setup.sh <setup> [older setup]}
older=${2:-}

# reg's and the installer's /OPTIONS are not paths for MSYS to rewrite.
export MSYS2_ARG_CONV_EXCL='*'
registration='HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{4E7F5139-3B51-42F7-9DBA-3099EB562CF7}_is1'
if reg query "$registration" >/dev/null 2>&1; then
    echo "Use a clean account to avoid replacing an existing one installation" >&2
    exit 1
fi

root=$(mktemp -d)
app=$root/app
data=$root/data
trap 'rm -rf "$root" || :' EXIT

install_one() {
    "$1" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER /NOICONS "/DIR=$(cygpath -w "$app")" \
        "/LOG=$(cygpath -w "$root/setup.log")" || { echo "$1 exited with $?" >&2; cat "$root/setup.log" >&2; exit 1; }
    [ -f "$app/one.exe" ] || { echo "$1 left no one.exe" >&2; exit 1; }
}

start_one() {
    # Only what a clean Windows has on its PATH: the program must find its FFmpeg beside itself.
    system=$(cygpath -u "$SYSTEMROOT")
    timeout=$(command -v timeout)
    status=0
    (unset FFMPEG_DIR && cd "$root" && PATH="$system/System32:$system" ONE_DATA_DIR="$(cygpath -w "$data")" \
        "$timeout" 30 "$app/one.exe" --smoke-test) || status=$?
    [ $status != 124 ] || { echo "The installed program did not exit in 30 seconds" >&2; exit 1; }
    [ $status = 0 ] || { echo "The installed program exited with $status" >&2; exit 1; }
}

# What the user has: settings in the data folder, and a project and its recording elsewhere.
mkdir -p "$data" "$root/projects"
echo 'zoom=150' >"$data/prefs.txt"
echo '{"kept": true}' >"$root/projects/영상.one.json"
kept=$(sha256sum "$data/prefs.txt" "$root/projects/영상.one.json")

install_one "${older:-$setup}"
start_one
# A library of an older FFmpeg, which an upgrade takes away.
: >"$app/avcodec-0.dll"
install_one "$setup"
[ ! -e "$app/avcodec-0.dll" ] || { echo "The upgrade left an old library" >&2; exit 1; }
start_one
echo "Installed, upgraded and started from $app"

uninstaller=$(find "$app" -maxdepth 1 -name 'unins*.exe' | head -n 1)
[ -n "$uninstaller" ] || { echo "No uninstaller" >&2; exit 1; }
"$uninstaller" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART || { echo "The uninstaller exited with $?" >&2; exit 1; }
# The uninstaller finishes from a copy of itself in the temporary folder: give it time to remove the files.
i=0
while [ $i -lt 100 ] && [ -n "$(find "$app" -type f 2>/dev/null)" ]; do
    sleep 0.2
    i=$((i + 1))
done
left=$(find "$app" -type f 2>/dev/null || :)
[ -z "$left" ] || { echo "Uninstall left $left" >&2; exit 1; }
[ "$(sha256sum "$data/prefs.txt" "$root/projects/영상.one.json")" = "$kept" ] ||
    { echo "The data folder or the project did not come through as it was" >&2; exit 1; }
echo "Uninstalled; the data folder and the project are as they were"
