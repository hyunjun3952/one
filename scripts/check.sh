#!/bin/sh
# Format, lint and tests. Everything must pass before a version is cut.
set -e
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
