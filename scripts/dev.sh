#!/bin/sh
# The repository's chores in one place, run with the sh that comes with Git: scripts/dev.sh <command>
#   setup         once per clone: git hooks (needs pre-commit), FFmpeg and, on Windows, the PATH. Needs Git, Rust (MSVC
#                 toolchain on Windows), the Visual Studio C++ build tools on Windows, and LLVM (on Linux
#                 clang, pkg-config and the ALSA headers).
#   check         format, lint and all tests. Everything must pass before a version is cut.
#                 Arguments replace `--workspace`: `push-check` passes what `scope` prints.
#   quick         format and lint only, for each commit; the tests run once, before a push
#   ci            format, lint and the tests that run without dedicated hardware (GitHub Actions)
#   gpu           workspace and timing checks on an NVIDIA machine; writes a commit-bound summary
#   audio         microphone checks on a machine with an input device
#   bench         every timing measurement, in release. Needs an NVIDIA GPU, an audio output device, jq
#                 and the ffmpeg command. Writes results and a comparison to target/one-benchmarks.
#   package       on Windows dist/one-<version>-windows.zip, and with Inno Setup (ISCC.exe)
#                 dist/one-<version>-setup.exe from the same files; on Linux dist/one-<version>-linux.tar.gz.
#                 Does not run tests.
#   ffmpeg        downloads FFmpeg into ffmpeg/
#   version       prints the version a release made now would have (HeadVer: head.yearweek.build)
#   stamp <version> [date]
#                 writes that version into Cargo.toml, Cargo.lock and CHANGELOG.md, as the release does
#   notes <x.y.z> prints that version's section of CHANGELOG.md, the text of its GitHub release
#   push-check    the pre-push hook: `check` on the tests the pushed files need
#   scope         reads changed file names on stdin; prints which tests they need
#   test-scope    tests `scope`; `check` runs it
set -eu
cd "$(dirname "$0")/.."
gpu_tests=one/gpu-tests,one-media/gpu-tests

case "$(uname -s)" in
MINGW* | MSYS* | CYGWIN*) os=windows ;;
Linux) os=linux ;;
*) echo "unsupported system: $(uname -s)" >&2; exit 1 ;;
esac

# The DLLs the tests load on Windows (on Linux cargo finds the copies the build makes), and the ffmpeg command
# they make their footage with.
tools_on_path() {
    root=$PWD
    # A bash started by a native program (PowerShell) may have $PWD as C:/..., whose colon would split PATH.
    if [ $os = windows ]; then root=$(cygpath -u "$root"); fi
    PATH="$root/ffmpeg/cli:$root/ffmpeg/bin:$PATH"
}

# FFmpeg from github.com/BtbN/FFmpeg-Builds, pinned to one monthly build (those are kept for two years):
#   the LGPL shared build that one is linked and packaged with (include/, lib/, bin/),
#   and in cli/ the ffmpeg and ffprobe commands of the static GPL build. The tests make their footage with
#   them, which needs x264 and x265. They are never packaged.
get_ffmpeg() {
    case $os in
    windows)
        build=ffmpeg-n9.1-7-gb19b76de55-win64 ext=zip
        shared_sum=6a8af335105d39a89a4314b03d913e5e2d37a54301ba3c88e9d4a02b04fdced7
        cli_sum=9eed0a1d7afe36f2ecb44c03104a545c62ef87cc017f7d862ea18bffe0204a14
        exe=.exe
        # Windows' own tar reads zip files; the one in Git's sh does not.
        tar="$SYSTEMROOT/System32/tar.exe"
        ;;
    linux)
        build=ffmpeg-n9.1-7-gb19b76de55-linux64 ext=tar.xz
        shared_sum=aa4a7da5ba80ffa819dd4eed785a40a5b3e28b513d72e48670208ec8f2afbbfc
        cli_sum=1baa4ab43583a6c9882e7c7e61ed3bf16f8f09254c9a4265d616c30fe1fdf173
        exe=
        tar=tar
        ;;
    esac
    version=$build-9.1
    [ "$(cat ffmpeg/VERSION 2>/dev/null)" = "$version" ] && { import_libraries; return; }
    rm -rf ffmpeg
    mkdir -p ffmpeg/cli
    fetch() {
        curl -fL --progress-bar -o "ffmpeg/download.$ext" \
            "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/$1.$ext"
        echo "$2 *ffmpeg/download.$ext" | sha256sum --quiet -c -
    }
    fetch "$build-lgpl-shared-9.1" "$shared_sum"
    "$tar" -xf "ffmpeg/download.$ext" -C ffmpeg --strip-components 1
    fetch "$build-gpl-9.1" "$cli_sum"
    "$tar" -xf "ffmpeg/download.$ext" -C ffmpeg/cli --strip-components 2 \
        "$build-gpl-9.1/bin/ffmpeg$exe" "$build-gpl-9.1/bin/ffprobe$exe"
    rm "ffmpeg/download.$ext"
    echo "$version" > ffmpeg/VERSION
    import_libraries
}

# The build's own import libraries are of MinGW's kind, which Microsoft's linker cannot load late (crates/app/build.rs).
import_libraries() {
    [ $os = windows ] && [ ! -f ffmpeg/lib/late ] || return 0
    lld=$(rustc --print target-libdir)/../bin/rust-lld.exe
    for def in ffmpeg/lib/*-*.def; do
        dll=$(basename "$def" .def)
        { echo "LIBRARY $dll.dll"; cat "$def"; } > ffmpeg/lib/late.def
        MSYS2_ARG_CONV_EXCL='*' "$lld" -flavor link /lib /machine:x64 /def:ffmpeg/lib/late.def "/out:ffmpeg/lib/${dll%-*}.lib"
    done
    mv ffmpeg/lib/late.def ffmpeg/lib/late
}

# Which tests the changed files need, as arguments of `cargo test`. No crate depends on app, and only app depends
# on media. Anything else means every crate. The background removal tests take `tract`, a third of a clean build,
# and run only when its files or the dependencies changed.
scope() {
    crates=app matting=
    while IFS= read -r f; do
        case "$f" in
        Cargo.* | */Cargo.toml | rust-toolchain.toml | */matte* | */modnet.rs | */no_modnet.rs | crates/fetch/*) matting=1 ;;
        esac
        case "$f" in
        DESIGN.md | crates/app/*) ;;
        '' | *.md | assets/preview.png) ;;
        crates/media/*) [ $crates = all ] || crates=media ;;
        *) crates=all ;;
        esac
    done
    case $crates in
    app) printf '%s' '-p one' ;;
    media) printf '%s' '-p one-media -p one' ;;
    all) printf '%s' '--workspace' ;;
    esac
    [ -n "$matting" ] || printf ' --no-default-features'
    echo
}

test_scope() {
    fail=0
    # scoped <arguments> <file names, one per line>
    scoped() {
        got=$(printf '%s\n' "$2" | scope)
        [ "$got" = "$1" ] || { echo "scope: expected $1, got $got, for: $2" >&2; fail=1; }
    }
    scoped "-p one --no-default-features" "crates/app/src/main.rs
README.md"
    scoped "-p one --no-default-features" "DESIGN.md"
    scoped "-p one-media -p one --no-default-features" "crates/media/src/lib.rs
crates/app/src/main.rs"
    scoped "-p one-media -p one" "crates/media/src/matte.rs"
    scoped "--workspace --no-default-features" "crates/core/src/lib.rs
crates/media/src/lib.rs"
    scoped "--workspace --no-default-features" "scripts/dev.sh"
    scoped "--workspace" "crates/fetch/src/lib.rs"
    scoped "--workspace" "Cargo.lock"
    scoped "-p one" "crates/app/Cargo.toml"
    return $fail
}

# notes <version> [changelog]: fails when there is no such section or it is empty.
notes() {
    awk -v head="## [$1]" '
        /^## \[/ || /^\[[^]]*\]: / { on = index($0, head) == 1; next }
        { sub(/\r$/, "") }
        on && (found || $0 != "") { print; found = 1 }
        END { exit !found }
    ' "${2:-CHANGELOG.md}"
}

test_notes() {
    log=$(mktemp)
    printf '%s\r\n' '# log' '' '## [Unreleased]' '' '## [1.2.0] - 2026-01-02' '' '### A' '- new' '' \
        '## [1.1.0] - 2026-01-01' '- old' >"$log"
    fail=0
    # expect <version> <notes>
    expect() {
        got=$(notes "$1" "$log") || got="(none)"
        [ "$got" = "$2" ] || { echo "notes $1: expected '$2', got '$got'" >&2; fail=1; }
    }
    expect 1.2.0 "### A
- new"
    expect 1.1.0 "- old"
    expect 1.0.0 "(none)"
    # A dot in the version is not "any character".
    expect 1.2x0 "(none)"
    rm "$log"
    return $fail
}

# HeadVer (github.com/line/headver): the head is the first number of Cargo.toml's version and the only one
# changed by hand, then the ISO year and week, then the number of commits.
version() {
    [ "$(git rev-parse --is-shallow-repository)" = false ] || { echo "version: needs the whole history" >&2; return 1; }
    head=$(sed -n 's/^version = "\([0-9]*\)\..*/\1/p' Cargo.toml)
    echo "$head.$(date -u +%g%V).$(git rev-list --count HEAD)"
}

# cut_changelog <version> <date>: what was unreleased becomes that version's section.
cut_changelog() {
    awk -v version="$1" -v day="$2" '
        { print }
        $0 == "## [Unreleased]" { printf "\n## [%s] - %s\n", version, day }
    '
}

stamp() {
    day=${2:-$(date -u +%F)}
    cut=$(mktemp)
    cut_changelog "$1" "$day" <CHANGELOG.md >"$cut"
    notes "$1" "$cut" >/dev/null || { echo "stamp: nothing under [Unreleased] in CHANGELOG.md" >&2; rm "$cut"; return 1; }
    cat "$cut" >CHANGELOG.md
    rm "$cut"
    sed -i "s/^version = \".*\"/version = \"$1\"/" Cargo.toml
    # Only the versions of this repository's own crates move in Cargo.lock.
    cargo update --workspace
}

test_release() {
    got=$(printf '%s\n' '## [Unreleased]' '' '- new' '## [1.0.0] - 2026-01-01' | cut_changelog 1.2601.5 2026-01-02)
    want='## [Unreleased]

## [1.2601.5] - 2026-01-02

- new
## [1.0.0] - 2026-01-01'
    [ "$got" = "$want" ] || { echo "cut_changelog: got '$got'" >&2; return 1; }
}

setup() {
    command -v pre-commit >/dev/null || { echo "setup: install pre-commit first (pip install pre-commit)" >&2; return 1; }
    # A clone set up before these hooks still points at the folder that held them.
    git config --unset core.hooksPath || :
    pre-commit install
    get_ffmpeg
    # So that `cargo run` and `cargo test` find the FFmpeg DLLs, and the tests the ffmpeg command.
    if [ $os = windows ]; then
        ONE_ROOT=$(pwd -W) powershell.exe -NoProfile -Command '
            $path = [Environment]::GetEnvironmentVariable("Path", "User")
            $missing = "ffmpeg\cli", "ffmpeg\bin" | ForEach-Object { Join-Path $env:ONE_ROOT $_ } |
                Where-Object { ($path -split ";") -notcontains $_ }
            if ($missing) {
                [Environment]::SetEnvironmentVariable("Path", (@($missing) + $path) -join ";", "User")
                Write-Host "Added $($missing -join ", ") to your PATH. Open a new terminal."
            }'
    fi
}

# What the Rust checks need first. The script's own tests are here so that every check runs them.
prepare() {
    test_notes
    test_release
    test_scope
    get_ffmpeg
    tools_on_path
    cargo fmt --all --check
}

quick() {
    prepare
    cargo clippy --locked --workspace --all-features --all-targets -- -D warnings
}

check() {
    quick
    [ $# -gt 0 ] || set -- --workspace
    suite tests cargo test --locked "$@" --features $gpu_tests
}

# pre-commit names what is pushed in PRE_COMMIT_FROM_REF and _TO_REF; without them everything is checked.
push_check() {
    [ -z "$(git status --porcelain)" ] || { echo "pre-push: uncommitted changes, so the checks would not test what is being pushed" >&2; return 1; }
    [ "$(git rev-parse "${PRE_COMMIT_TO_REF:-HEAD}^{commit}")" = "$(git rev-parse HEAD)" ] || { echo "pre-push: check out the commit being pushed" >&2; return 1; }
    # All cores: the push waits for this. .cargo/config.toml leaves half of them free for everyday builds.
    # The tests too: on 6 cores, 60 s with 6 threads against 75 s with 3. The build gains little (0-15%).
    CARGO_BUILD_JOBS=$(nproc)
    RUST_TEST_THREADS=$(nproc)
    export CARGO_BUILD_JOBS RUST_TEST_THREADS
    args=
    if [ -n "${PRE_COMMIT_FROM_REF:-}" ]; then
        args=$(git diff --name-only --no-renames "$PRE_COMMIT_FROM_REF" "${PRE_COMMIT_TO_REF:-HEAD}" | scope)
    fi
    # An ffmpeg started by a test would read the rest of stdin as key commands.
    check $args </dev/null
}

# Integration targets are discovered by Cargo. Hardware cases opt in via gpu-tests.
# A runner also builds from little or nothing to run seconds of tests: dependencies are not optimised and no
# debug information is made. One `cargo test`, so that each library is built for one set of features.
ci() {
    prepare
    export CARGO_PROFILE_DEV_DEBUG=0
    set -- --config 'profile.dev.package."*".opt-level=0'
    # Every error at once: a system that only CI has gets one run per fix otherwise.
    cargo clippy --locked "$@" --workspace --all-features --all-targets --keep-going -- -D warnings
    suite cpu cargo test --locked "$@" --workspace --no-default-features --no-fail-fast
}

suite() {
    label=$1
    shift
    start=$(date +%s)
    result=0
    "$@" || result=$?
    echo "$label: exit $result in $(($(date +%s) - start)) s"
    return "$result"
}

gpu() (
    sha=$(git rev-parse HEAD)
    [ -z "$(git status --porcelain)" ] || { echo "GPU checks require a clean checkout" >&2; exit 1; }
    log=$(mktemp)
    trap 'rm -f "$log"' EXIT
    summary=${GITHUB_STEP_SUMMARY:-/dev/null}
    report() { printf '%s\n' "$*" | tee -a "$summary"; }
    report "GPU validation commit $sha"
    status=0
    start=$(date +%s)
    cargo test --locked --workspace --features $gpu_tests -- --show-output >"$log" 2>&1 || status=$?
    cat "$log"
    grep '^ENCODER_UNAVAILABLE: ' "$log" >> "$summary" || :
    if grep '^GPU_SKIP: ' "$log" >> "$summary"; then
        [ "${ONE_REQUIRE_GPU_COMPLETE:-1}" = 0 ] || status=1
    fi
    report "Workspace result: exit $status in $(($(date +%s) - start)) s"
    [ "$status" = 0 ] || exit "$status"
    timing() { suite timing cargo test --locked --profile timing -p one timing_ -- --ignored --test-threads=1; }
    if timing; then
        report "Timing: passed"
    else
        report "Timing: failed"
        exit 1
    fi
)

bench_run() {
    tools_on_path
    echo "$(git rev-parse --short HEAD) $(date +%F)"
    grep -m1 'model name' /proc/cpuinfo | cut -d: -f2
    nvidia-smi --query-gpu=name --format=csv,noheader
    run() { cargo test --locked --release -q "$@" -- --ignored --nocapture --test-threads=1; }
    run -p one-core --test scale
    run -p one-media --test bench
    run -p one-media --test m4
    run -p one-media --features gpu-tests --test m5
    cargo test --locked --release -q -p one -- --ignored --nocapture --test-threads=1 --skip audio_
}

package() {
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | tr -d '\r')
    grep -q "^## \[$version\]" CHANGELOG.md || { echo "CHANGELOG.md has no entry for $version" >&2; exit 1; }
    out=dist/one-$version
    package_$os
    rm -rf "$out"
}

# The program, the changelog and the licences, in $out. $1 is the built program.
package_files() {
    rm -rf "$out"
    mkdir -p "$out"
    cp "$1" CHANGELOG.md "$out"
    {
        cat LICENSE
        printf '\n\n----- Bundled libraries: FFmpeg -----\n\n'
        cat ffmpeg/LICENSE.txt
    } > "$out/LICENSE.txt"
}

package_linux() {
    # The program looks for FFmpeg's libraries in lib/ beside it.
    RUSTFLAGS='-C target-cpu=x86-64-v2 -C link-arg=-Wl,-rpath,$ORIGIN/lib' \
        cargo build --locked --release --target x86_64-unknown-linux-gnu -p one
    package_files target/x86_64-unknown-linux-gnu/release/one
    mkdir "$out/lib"
    # Only the libraries the program links, each under the name it is asked for (libavcodec.so.63).
    for lib in avcodec avfilter avformat avutil swresample swscale; do
        find ffmpeg/lib -name "lib$lib.so.*" ! -name "lib$lib.so.*.*" -exec cp -L {} "$out/lib" \;
    done
    tar -czf "$out-linux.tar.gz" -C dist "one-$version"
    echo "$out-linux.tar.gz"
}

package_windows() {
    # The C runtime goes into the program, so that a PC without the Visual C++ runtime can start it.
    RUSTFLAGS="-C target-cpu=x86-64-v2 -C target-feature=+crt-static" \
        cargo build --locked --release --target x86_64-pc-windows-msvc -p one
    package_files target/x86_64-pc-windows-msvc/release/one.exe
    # Only the libraries one.exe links, not the whole FFmpeg build.
    for lib in avcodec avfilter avformat avutil swresample swscale; do cp ffmpeg/bin/$lib-*.dll "$out"; done
    rm -f "$out-windows.zip"
    "$SYSTEMROOT/System32/tar.exe" -a -cf "$out-windows.zip" -C dist "one-$version"
    echo "$out-windows.zip"
    # The installer, from the very files in the zip: one build for both.
    iscc=$(find_iscc) || iscc=
    rm -f "$out-setup.exe"
    if [ -n "$iscc" ]; then
        "$iscc" -Q "-DVersion=$version" "-DSource=$(cd "$out" && pwd -W)" "-DOutput=$(cd dist && pwd -W)" installer/one.iss
        echo "$out-setup.exe"
    elif [ "${ONE_REQUIRE_INSTALLER:-0}" != 0 ]; then
        echo "Inno Setup (ISCC.exe) not found: set ISCC or install Inno Setup" >&2
        rm -rf "$out"
        exit 1
    else
        echo "Inno Setup (ISCC.exe) not found: made the zip only" >&2
    fi
}

# Inno Setup's compiler: $ISCC, the PATH, or where its installer puts it.
find_iscc() {
    for c in "${ISCC:-}" "$(command -v iscc 2>/dev/null)" \
        "${LOCALAPPDATA:-}/Programs/Inno Setup 7/ISCC.exe" "${PROGRAMFILES:-}/Inno Setup 7/ISCC.exe" \
        "${LOCALAPPDATA:-}/Programs/Inno Setup 6/ISCC.exe" "${PROGRAMFILES:-}/Inno Setup 6/ISCC.exe" \
        "/c/Program Files (x86)/Inno Setup 6/ISCC.exe"; do
        [ -n "$c" ] && [ -f "$c" ] && { echo "$c"; return 0; }
    done
    return 1
}

case "${1:-}" in
setup) setup ;;
check) shift; check "$@" ;;
quick) quick ;;
ci) ci ;;
gpu) get_ffmpeg; tools_on_path; gpu ;;
audio) get_ffmpeg; tools_on_path; cargo test --locked -p one audio_ -- --ignored --test-threads=1;;
version) version ;;
stamp) shift; stamp "${1:?stamp <version> [date]}" "${2:-}" ;;
notes) notes "${2:?notes <version>}" ;;
bench) sh scripts/bench-report.sh ;;
bench-run) bench_run ;;
long-session) tools_on_path; cargo test --locked --release -p one a_long_session_levels_off -- --ignored --nocapture ;;
package) package ;;
ffmpeg) get_ffmpeg ;;
push-check) push_check ;;
scope) scope ;;
test-scope) test_scope ;;
*) sed -n '2,/^set -eu/p' "$0" | sed '$d; s/^# \{0,1\}//' >&2; exit 2 ;;
esac
