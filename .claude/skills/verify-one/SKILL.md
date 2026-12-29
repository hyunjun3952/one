---
name: verify-one
description: "Drives the real one.exe window on Windows (the video editor of this repository) the way a user does, and keeps screenshots, saved projects and exported files as proof. Use to prove that a change to the app works, or that a refactoring changed nothing by comparing two builds."
---

# Verify one

The surface is one desktop window (egui on wgpu). It has no command line for editing and no test server. Windows UI
Automation sees its buttons, menus and fields by their Korean names, and `drive.ps1` presses them by name.

Needs Windows, PowerShell 7 (`pwsh`) and the repository's `ffmpeg/` folder. A new worktree has none: copy it from the
main checkout. Every command below runs from the root of the repository.

## Launch

```sh
cargo build --locked -p one
D=.claude/skills/verify-one/drive.ps1
R=target/verify/run          # scratch: the app's data folder and process number
pwsh -File $D launch -Run $R -Exe target/debug/one.exe -Media target/verify/footage/one.mp4
```

It prints `ready: pid N, data DIR` once the menu bar answers. The app gets `ONE_DATA_DIR` inside `$R`, so it never opens
the user's projects or settings. An empty folder is a complete start: the app makes `project.one.json` itself.
`sweep.ps1` makes the test footage the first time. Without `-Media` the app starts empty, or with the project that the
folder holds.

Keep a build that you want to compare under another name (`target/verify/bin/<commit>/one.exe`), as the next build
replaces `target/debug/one.exe`.

Two instances can run side by side with a different `-Run` each.

## Doctor

```sh
pwsh -File $D doctor -Run $R
```

It answers `healthy: ...`, or says why this instance is not worth driving: it ended, the file was rebuilt after the
launch, the window does not answer, the app does not hold the data folder, or it wrote `panic.log`. Run it first when
something looks off.

## Drive

```sh
pwsh -File $D tree    -Run $R                             # every control: type, enabled, on or off, name
pwsh -File $D click   -Run $R -Name "타임라인에 추가"      # waits up to 20 s for an enabled control of this name
pwsh -File $D click   -Run $R -Name "재생"                 # opens the menu; then its entry, which ends with a shortcut:
pwsh -File $D click   -Run $R -Name "1초 앞으로*"
pwsh -File $D click   -Run $R -Type ComboBox -Nth 2       # a list has no name of its own
pwsh -File $D set     -Run $R -Name "채도" -Value -100    # a slider or number field
pwsh -File $D key     -Run $R -Keys "Home S"              # one after another
pwsh -File $D pointer -Run $R -Path "0.19,0.78"           # a press; several points are a drag
pwsh -File $D wait    -Run $R -Name "*저장됨"              # until a text matches
pwsh -File $D dialog  -Run $R -File out.mp4               # answers the file dialog of Windows
```

Use names wherever there is one. Only the timeline and the preview need `pointer`, as they are one drawn surface; its
numbers are parts of the window's inside, from 0 to 1.

`features/README.md` lists what to drive and how each feature proves itself.

## Evidence

```sh
pwsh -File $D shot -Run $R -Out target/verify/evidence/<name>.png
```

- Drive the path a user takes. `--open`, which the app has for its own screenshots, sets a state from the inside: it
  shows how a window looks and proves nothing about how to get there.
- Keep the action and the state after it, not only the last screen.
- Look at the side effect too: `$R/data/project.one.json` for an edit, `ffprobe` or `-f framemd5` for an export.
- Evidence goes to `target/verify/evidence/`, which git ignores and no cleanup here touches.

## Cleanup

```sh
pwsh -File $D stop -Run $R
```

It closes the instance of this run as a user does, waits 15 s, and only then ends that one process. Never end `one.exe`
by its name: the user may have the app open. `$R` can be deleted afterwards. The evidence stays.

## Helpers

`drive.ps1` is the driver above. `Get-Help` is not needed: its first lines list every command.

`sweep.ps1` runs every journey of `features/` and then takes a picture of every window, in about three minutes. It ends
with `0 steps failed` and exit code 0, or names each step that failed.

```sh
S=.claude/skills/verify-one/sweep.ps1
pwsh -File $S -Exe target/verify/bin/base/one.exe -Out target/verify/evidence/base
pwsh -File $S -Exe target/verify/bin/head/one.exe -Out target/verify/evidence/head
pwsh -File $S -Compare target/verify/evidence/base -With target/verify/evidence/head
```

The comparison is exact: pixels, project files, and every decoded picture and sound of the exports. Before you believe a
difference, sweep the same build twice and compare that.
