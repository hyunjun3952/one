#!/bin/sh
# Format, lint and tests. Everything must pass before a version is cut.
set -e
cd "$(dirname "$0")/.."
scripts/fetch-ffmpeg.sh
# The DLLs the tests load, and the ffmpeg command they make their footage with.
PATH="$PWD/ffmpeg-win/cli:$PWD/ffmpeg-win/bin:$PATH"
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
