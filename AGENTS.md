# Agent instructions

`one` is a desktop video editor in Rust (`crates/core`, `crates/media`, `crates/app`; egui UI, FFmpeg).
If this file or `DESIGN.md` contradicts the code, the code wins: say so and fix the document.

**Before changing UI layout, colours or wording, read [DESIGN.md](DESIGN.md) and follow it.**

## Commands

Run `sh scripts/dev.sh <command>` in Git Bash. Run `setup` once per clone.

| Command | Use |
| --- | --- |
| `quick` | Format and lint; the pre-commit hook |
| `check` | `quick` and all tests, including the NVIDIA ones |
| `ci` | What GitHub Actions runs: no dedicated hardware |
| `gpu` / `audio` | GPU and timing checks / real microphone checks |
| `bench` | Saves JSON and a comparison report to `target/one-benchmarks/` |
| `package` | Windows ZIP and installer (needs Inno Setup) in `dist/`; tar.gz on Linux |

While working, run the narrowest test that covers the change, for example `cargo test -p one-core <name>`.
For work that does not touch background removal (`matting`), add `--no-default-features`.

## Verifying

- Use a temporary `ONE_DATA_DIR` when you run the app.
- Say which checks you did not run.

## Code traps

- `core` and `app` forbid `unsafe`. Use it only in `media`, for FFmpeg calls with no safe wrapper, with a `SAFETY` comment.
- Clippy rejects `std::fs::write` and `File::create`. Use `one_core::write_whole` or `write_aside`, which sync before they replace the target.
- Project files are versioned JSON. A format change needs a migration from every older version.
- Decoding prefers NVDEC and must keep working with software decoding.

## Tests

- Integration tests go in `crates/*/tests/`. Gate GPU-only ones with `gpu-tests`.
- Timing tests start with `timing_`, microphone tests with `audio_`.
- Reproduce a random-edit failure with `ONE_FUZZ_SEED`. A failed render comparison keeps the reference, actual and difference PPMs.
- Compare benchmarks against a clean working tree on the same machine and tool versions. For the long test alone, run `sh scripts/bench-report.sh long-session`.

## Commits and changelog

- Conventional Commits: `<type>(<scope>): <description>`; omit the scope when there is no clear one. Write a short imperative subject in English.
- All English in the whole message is lowercase. Mark breaking changes with `!`.
- Add user-facing changes to `CHANGELOG.md`, in Korean.

## Releases

- Record the version in `Cargo.toml` and `CHANGELOG.md`. Pushing a `vX.Y.Z` tag builds, tests and publishes it.
- pre-push skips the timing checks, so run `gpu` yourself before a release.
- pre-push runs `check` on the tests the pushed files need (`sh scripts/dev.sh scope`), so run `check` yourself before a release.
- pre-push records a commit in `.git/one-verified` only when every test passed, and does not check it again.
- Release builds use a dependency cache saved only on main. If it looks wrong, change `shared-key` in `release.yml`.
- Update Rust in `rust-toolchain.toml`, FFmpeg and its checksums in `scripts/dev.sh`, check tools in `.github/workflows/maintenance.yml`. Then run `ci`, `check`, `package` and the ZIP smoke test.
- `ONE_GPU_RUNNER` (label of a Windows runner with an NVIDIA driver and an audio output) enables nightly checks and release validation. Restrict that runner to `gpu.yml` from the protected `main` ([runner groups](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/manage-access)).
