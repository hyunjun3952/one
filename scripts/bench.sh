#!/bin/sh
# Every performance measurement, in release. Compare the output with an earlier run on the same machine.
# Needs an NVIDIA GPU, an audio output device and the ffmpeg command.
#   scripts/bench.sh | tee bench-$(date +%F).txt
set -e
cd "$(dirname "$0")/.."
PATH="$PWD/ffmpeg-win/cli:$PWD/ffmpeg-win/bin:$PATH"
echo "$(git rev-parse --short HEAD) $(date +%F)"
grep -m1 'model name' /proc/cpuinfo | cut -d: -f2
nvidia-smi --query-gpu=name --format=csv,noheader
run() {
    cargo test --release -q "$@" -- --ignored --nocapture --test-threads=1 --skip microphone
}
run -p one-media --test bench
run -p one-media --test m4
run -p one-media --test m5
run -p one
