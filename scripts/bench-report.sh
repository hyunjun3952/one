#!/bin/sh
# Runs the benchmarks, saves them as JSON and compares them with the last clean run on the same machine and
# tool versions. Needs jq and nvidia-smi.
#   sh scripts/bench-report.sh [long-session] [output directory]
set -eu
cd "$(dirname "$0")/.."

mode=full command=bench-run
if [ "${1:-}" = long-session ]; then
    mode=long-session command=long-session
    shift
fi
out=${1:-target/one-benchmarks}

sha=$(git rev-parse HEAD)
dirty=false
[ -z "$(git status --porcelain)" ] || dirty=true
machine=$(jq -n \
    --arg host "$(hostname)" \
    --arg cpu "$(sed -n 's/^model name[^:]*: //p' /proc/cpuinfo | head -n 1)" \
    --arg gpu "$(nvidia-smi --query-gpu=name,driver_version --format=csv,noheader | tr -d '\r')" \
    --arg os "$(uname -s)" \
    --arg rust "$(rustc -V)" \
    --arg ffmpeg "$(tr -d '\r\n' <ffmpeg/VERSION)" \
    '{host: $host, cpu: $cpu, gpu: ($gpu | split("\n")), os: $os, rust: $rust, ffmpeg: $ffmpeg}')

mkdir -p "$out"
baseline=null
if ls "$out/$mode"-*.json >/dev/null 2>&1; then
    baseline=$(jq -s --argjson m "$machine" \
        'map(select(.schema == 1 and (.dirty | not) and .machine == $m)) | max_by(.utc)' "$out/$mode"-*.json)
fi
base=$out/$mode-$(date -u +%Y%m%d-%H%M%S-%3N)-$(echo "$sha" | cut -c1-12)

# The pipe into tee loses the exit status, so a failure leaves a file behind.
rm -f "$base.failed"
{ sh scripts/dev.sh "$command" || : >"$base.failed"; } | tee "$base.log"
if [ -f "$base.failed" ]; then
    rm "$base.failed"
    echo "Benchmark failed. See $base.log" >&2
    exit 1
fi

jq -n --rawfile log "$base.log" --arg sha "$sha" --argjson dirty "$dirty" --arg utc "$(date -u +%FT%T.%3NZ)" \
    --argjson machine "$machine" '
    ($log | split("\n") | map(rtrimstr("\r"))) as $lines
    | {schema: 1, commit: $sha, dirty: $dirty, utc: $utc, machine: $machine,
       metrics: (reduce ($lines[] | capture("\\bONE_METRIC\\|(?<n>[^|]+)\\|(?<v>[0-9.eE+-]+)$")) as $m
           ({}; .[$m.n] = ($m.v | tonumber))),
       session: [$lines[]
           | capture("\\bONE_SAMPLE\\|(?<round>[^|]+)\\|(?<ram_mb>\\d+)\\|(?<handles>\\d+)\\|(?<vram_mb>\\d+)$")
           | .ram_mb |= tonumber | .handles |= tonumber | .vram_mb |= tonumber]}' >"$base.json.tmp"
jq -e --arg mode "$mode" '(.session | length > 0) and ($mode == "long-session" or (.metrics | length > 0))' \
    "$base.json.tmp" >/dev/null || { echo "Benchmark metrics missing. See $base.log" >&2; exit 1; }
mv "$base.json.tmp" "$base.json"

jq -r --argjson old "$baseline" '
    def round2: . * 100 | round / 100;
    def row($name; $value; $previous; $noise):
        if $previous == null then "| \($name) | \($value) | | | |"
        else (($value - $previous) | round2) as $delta
        | (if ($name | endswith(" fps")) then -$delta else $delta end > $noise * ($previous | fabs)) as $worse
        | "| \($name) | \($value) | \($previous) | \($delta) | \(if $worse then "이전 측정보다 저하" else "" end) |"
        end;
    "# 성능 측정", "", "커밋 \(.commit) (작업 트리 변경 \(.dirty))", "",
    (if $old then "이전 커밋 \($old.commit)" else "같은 장비와 도구 버전의 이전 결과가 없습니다." end),
    "", "| 지표 | 현재 | 이전 | 변화 | 경고 |", "| --- | ---: | ---: | ---: | --- |",
    (.metrics | to_entries[] | row(.key; .value | round2; $old.metrics[.key]; 0.05)),
    (.session[] as $s | (first($old.session[]? | select(.round == $s.round)) // null) as $p
        | ("ram_mb", "handles", "vram_mb") as $k | row("세션 \($s.round) \($k)"; $s[$k]; $p[$k]?; if $k == "handles" then 0 else 0.05 end)),
    "", "5%를 넘게 나빠진 지표와 늘어난 핸들 수에 경고를 표시합니다."' "$base.json" >"$base.md"
echo "$base.json"
echo "$base.md"
