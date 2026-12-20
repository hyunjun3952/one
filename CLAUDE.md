# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

`one` is a video editor for YouTube long-form videos, written in Rust. The user who runs it is on Windows 11 with an NVIDIA GPU, and development happens on Windows 11 too (on Linux up to 0.12.0; the Linux code paths stay). UI strings, `CHANGELOG.md` and `docs/DESIGN.md` are in Korean.

## Commands

```sh
sh scripts/dev.sh setup                # once per clone: hooks (plain git, no Node), FFmpeg, PATH
sh scripts/dev.sh check                # fmt check, clippy -D warnings, all tests
cargo fmt --all
cargo test -p one-core           # one crate (packages: one-core, one-media, one)
cargo test -p one-core ripple    # tests whose name matches
cargo test -p one-media --test export
cargo test --release -p one -- --ignored --nocapture   # timing checks: cut playback, audio clock
sh scripts/dev.sh bench                # every timing measurement in release; compare with an earlier run
cargo run --release -- clip.mkv                        # opens the app and imports the files
$env:ONE_DATA_DIR="$env:TEMP\x"; cargo run --release -- clip.mkv --shot shot.ppm   # save the window as an image, then quit
sh scripts/dev.sh package              # dist/one-<version>-windows.zip (checks nothing: push first)
```

- The build needs the MSVC toolchain, LLVM (bindgen) and FFmpeg 9. `scripts/dev.sh ffmpeg` puts a pinned LGPL build in `ffmpeg-win/`, and `.cargo/config.toml` points `FFMPEG_DIR` there. Its `bin` must be on `PATH` to run the app or tests, and `cli` (a GPL `ffmpeg` command with x264 and x265, for test footage only) ahead of it for tests (the setup script and `dev.sh check` see to it). The `one-media` tests also need an NVIDIA GPU (they use NVENC).
- Always set `ONE_DATA_DIR` when running the app for a check. Without it the app opens and autosaves the real project.
- Shell scripts and hooks run with Git's `sh` and must stay LF (`.gitattributes`).

Hooks in `.husky/`: `pre-commit` runs `scripts/dev.sh quick` (format and clippy, no tests); `commit-msg` strips Claude attribution lines (the user does not want them); `pre-push` requires a clean tree and runs `scripts/dev.sh check` plus the timing checks. A commit or push that only changes documentation (`*.md`, `docs/`) skips them: `scripts/dev.sh changed` decides, from the changed file names, and `dev.sh test-changed` tests it (`dev.sh check` runs that). Any other file counts as code.

GitHub Actions (`.github/workflows/`): `ci.yml` runs `scripts/dev.sh ci` on pushes to `main` and pull requests. Its runner has no NVIDIA GPU, so it leaves out what needs one; the pre-push hook stays the full check. Pushing a tag `vX.Y.Z` runs `release.yml`, which creates the GitHub release with the zip and the changelog section: do not create it by hand.

## Architecture

Three crates, with dependencies pointing one way: `app` → `media` → `core`.

**`crates/core`** is the timeline model, edits, undo and project files, with no UI or FFmpeg dependency.
- `Time` is an `i64` in flicks (`SECOND = 705_600_000`), so common frame and sample rates are exact. Do not use floats for timeline positions.
- Track invariant: clips are sorted by start, never overlap and have positive length. Every edit keeps it, and `file.rs::check` rejects a loaded file that breaks it.
- `Project.layers(t)` (`effects.rs`) is the one place that decides what a frame looks like: each `Layer` has its clip, source time (speed, freeze, reverse), transform (keyframes, wipe), opacity (fades, dissolve) and look. Preview, export and the saved frame consume layers and do not recompute any of it.
- `source_in` is the lowest source time a clip uses, whatever its speed. Read and move it through the `Clip` methods (`source_at`, `source_len`, `cut_start`, `cut_end`, `head_room`, `tail_room`), which also keep keyframes in place.
- Cut edits that move boundaries are in `timing.rs`.
- Titles, adjustment layers and nested sequences are `Media` with `generated` set and an empty path. Their clips are on ordinary tracks; titles and adjustments are frozen (`speed` 0). Walk files with `Project::files`, which includes nested ones.
- Clips imported from one file share a `group` id. Linking and unlinking only change that id. Edits act on the group, which keeps picture and the several audio streams of a recording together. A ripple delete shifts every track by the same amount so they stay in sync.
- Undo is a stack of whole `Project` snapshots. They are cheap because each track's clips, the media, the subtitles and the markers are `Shared` (`shared.rs`, copy on write behind an `Arc`): a copy shares them until one side changes them, and comparing skips what is shared. Change clips through `open_clips_where`/`clip_mut`, which take for writing only the tracks that hold what changes; a plain `iter_mut` over every track copies every track. `History` counts for each step only what the next newer one does not share.
- A track's clips are sorted and apart, so find them by time with `Track::index_at`/`between` (binary search), not by walking every clip: a long film has tens of thousands.

**`crates/media`** holds all FFmpeg code.
- Preview and export must show and sound the same, so both go through `Cursor` (which frame is due at time t, which also covers variable frame rate), `Mixer` (the audio sum at a sample position) and `place`/`fit` (where a picture goes: transform, crop, phone rotation). The export draws a `Placement` on the CPU (`compose.rs`), the preview on the GPU (`gpu.rs`). A change in how something looks or sounds belongs in these, not in only one caller.
- Colour and filters are one CPU function (`look.rs`, `Grader`) on the decoded NV12 frame, used by preview and export before placement. Do not add effects to the shader; only opacity is drawn in both `compose.rs` and `gpu.rs`.
- `Renderer` (`render.rs`) turns `layers` into draw items for export, preview and the saved frame, including titles, adjustment layers and nested sequences; callers only supply the decoder. When an item needs the pixels below it (blend mode, alpha, adjustment) `plain` returns None and the preview composes on the CPU with the export's code.
- Export reads each file through `Ahead` (`ahead.rs`): a `Cursor` on a thread of its own that decodes the picture the pace of the asking points to while the caller composes the last one. Its answers are those of a plain `Cursor` for any times in any order (an answer carries the time from which the next picture shows and is used only inside that span); the guess only decides what is done early. Dropping it joins the thread, as for every decoder.
- Decoding uses NVDEC and falls back to software. Frames are NV12 and carry their color matrix and range.
- `Mixer` keeps playing past an unreadable file and reports it through `take_failure`; export treats that as an error.
- Proxies are preview only. Open them with `Cursor::open_proxy`, which keeps the source's frame times.
- Subtitles are one bitmap (`text.rs`) used by both the preview and the export. Speech recognition runs the external `whisper-cli` (`speech.rs`), found in a `whisper` folder next to the executable or in the data folder.
- The mixer keeps equalizer, compressor and ducking memory and resets it when the position jumps. Loudness normalisation is an extra pass in export only.
- A format is a `Codec` variant in `export.rs`; the muxer, encoders and pixel format all follow from it. The Windows FFmpeg is LGPL, so no x264 or x265.
- `encoders.rs` picks the encoder for export and proxies: each card's (NVENC, AMF, QSV, then Windows' MF), each proven by encoding one picture (some start and then refuse pictures), then OpenH264 for H.264. HEVC has no processor encoder: the build's Kvazaar crashes.
- The build targets x86-64-v2 (every Windows 11 CPU), not v3: an AVX2 build stops at once on a CPU without it.
- The limiter looks 5 ms ahead, so `Mixer` reads its sources that far past what it returns.
- Export writes a part file beside the target (`one_core::write_aside`, a name of its own for each call) and renames it on success, and refuses a target that is one of the source files.

**`crates/app`** is the egui UI on wgpu.
- Every project change goes through `Editor::edit` (one undo step) or `Editor::gesture` + `finish_gesture` (a drag: re-applied each frame to the state from before the drag, recorded as one step). This is what drives autosave, `revision` and the `snapshot` handed to other threads.
- Every keyboard action is an `Action` in `keys.rs` and runs through `App::run` (`actions.rs`); the menu bar (`chrome/menu.rs`), tool strip and transport (`chrome/transport.rs`) use the same path, and a test requires every action in exactly one menu.
- `App`'s fields that belong together are grouped in `state.rs`. Put a new one in its group.
- Threads that hold a video decoder must be joined before the process exits (`Preview` on drop, the rest through `Workers::keep` and `on_exit`, which tells them all to stop before waiting for any), or CUDA teardown crashes it. The UI thread does not wait for one: the angle window's thread is handed over on closing (`App::close_angles`).
- Threads: `Preview` decodes only the newest requested time and prepares a second decoder ahead of each cut, because seeking at a cut stalls playback. While the playhead is dragged (`App::scrubbing`) it shows `Cursor::glimpse` (the exact picture if close, else the keyframe a seek lands on) and then the exact picture unless a newer request came; a paused request gives up its decoding (`frame_until`) once a newer one is asked. `Cursor::is_near` reads on rather than seeks when the keyframe a seek lands on (container index, else the last seek) is already behind it. `Player` mixes audio, and its device sample count is the playback clock. Thumbnails, waveforms and export run on their own threads.
- `gpu.rs` converts NV12 to RGB in a shader inside an egui paint callback. Layers are mixed in a float buffer first, so values past black and white are clipped once, as in the export.
- A project file that fails to load is left untouched and a new file is used instead.

## Rules from the user

- Read `TODO.md` at the start of a session and keep it current: what was done, what remains, what comes next. Update it before every commit.

- Write the failing test before the change (TDD).
- `scripts/dev.sh check` must pass.
- Record user-visible changes in `CHANGELOG.md` (Keep a Changelog). The version is x.y.z and is set only in `[workspace.package]` of the root `Cargo.toml`. `scripts/dev.sh package` fails when the changelog has no section for it.
- UI colours, type, radii and spacing follow `docs/DESIGN.md`. A new colour or a change to one of its values goes into `docs/DESIGN.md` first.
- Do not leave known limits behind `shortcut:` comments: fix them, or state a hard limit plainly in a doc comment.
- Keep `unsafe` out wherever a safe API exists. `core` and `app` forbid it; in `media` it is only for FFmpeg calls without a safe wrapper, each with a `// SAFETY:` comment (clippy denies one without).
- No test takes a minute. Split it or make its work smaller, and do not slow `dev.sh check` for it. `one-media` is built with `opt-level = 2` in the dev profile for this.

## Testing the UI

Unit tests go in the crate's `src/tests/`, not at the end of the source file. A module declares its own with `#[cfg(test)] #[path = "tests/<name>.rs"] mod tests;`, so they see its private items; `crates/*/tests/` is for tests of the public API.


Timeline mouse gestures are tested headlessly by feeding pointer events to egui (`Bench` in `tests/timeline.rs`). Logic behind file dialogs is split into a method a test can call (`App::new_project_at`).
