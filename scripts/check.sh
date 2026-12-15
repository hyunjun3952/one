#!/bin/sh
# Format, lint and tests. Everything must pass before a version is cut.
#   scripts/check.sh quick    format and lint only, for each commit; the tests run once, before a push
set -e
cd "$(dirname "$0")/.."
scripts/fetch-ffmpeg.sh
# The DLLs the tests load, and the ffmpeg command they make their footage with.
PATH="$PWD/ffmpeg-win/cli:$PWD/ffmpeg-win/bin:$PATH"
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
[ "$1" = quick ] && exit 0
cargo test --workspace
