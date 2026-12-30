# Agent instructions

`one` is a desktop video editor in Rust (`crates/core`, `crates/media`, `crates/fetch`, `crates/app`; egui UI, FFmpeg).
If this file or `DESIGN.md` contradicts the code, the code wins: say so and fix the document.

**Before changing UI layout, colours or wording, read [DESIGN.md](DESIGN.md) and follow it.**

## Commands

Run `sh scripts/dev.sh <command>` in Git Bash. Run `setup` once per clone; the git hooks are in `.pre-commit-config.yaml`.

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

- `core`, `fetch` and `app` forbid `unsafe`. Use it only in `media`, for FFmpeg calls with no safe wrapper, with a `SAFETY` comment.
- Clippy rejects `std::fs::write` and `File::create`. Use `one_core::write_whole` or `write_aside`, which sync before they replace the target.
- Project files are versioned JSON. A format change needs a migration from every older version.
- Decoding prefers NVDEC and must keep working with software decoding.
- Only `fetch` talks to the network, and `media` must not depend on it.
- `Editor::project` is to read. Change a project with `Editor::edit` or a gesture, so that undo and autosave see it.

## Code quality

The lints in `Cargo.toml` and `clippy.toml` catch what they can. They cannot see these.

- Look for an existing helper before you write one. Share code only when that makes it shorter.
- Nothing exists for tests alone: a function, a trait impl or a parameter needs a caller in the product.
- Write one `use` for each module.
- After checking the length of a slice, take it apart with a pattern or `first()`. Indexing is for the pixel and sample loops.
- For our own types, write `_` or `..Default::default()` only where that is the right answer for a variant or field added later. Otherwise name them all, so that a new one is a compile error.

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

- Versions are [HeadVer](https://github.com/line/headver): `head.yearweek.build`. Only the head, the first number of the version in `Cargo.toml`, is changed by hand.
- Release with Actions > Release > Run workflow on `main`. It checks, builds, writes the version into `Cargo.toml` and `CHANGELOG.md`, commits, tags and publishes. It needs something under `[Unreleased]`.
- The `sign` job waits for the owner's approval (environment `release`) and signs the installer with `RELEASE_SIGNING_KEY`, an Ed25519 minisign key. The updater installs only what fits `KEY` in `crates/app/src/update.rs` and is signed as `one <version>`. For a new key, first release a version that has the new `KEY`, signed with the old one.
- CI needs no dedicated hardware, so run `check` and `gpu` yourself before a release.
- pre-push runs `check` on the tests the pushed files need (`sh scripts/dev.sh scope`).
- Release builds use a dependency cache saved only on main. If it looks wrong, change `shared-key` in `release.yml`.
- Update Rust in `rust-toolchain.toml`, FFmpeg and its checksums in `scripts/dev.sh`, `cargo-deny` in `.github/workflows/ci.yml`, Inno Setup in `.github/workflows/release.yml`. Then run `ci`, `check`, `package` and the ZIP smoke test.
