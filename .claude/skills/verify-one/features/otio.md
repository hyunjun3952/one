# Timeline for other editors

The user writes the timeline to an OpenTimelineIO file, which other editors such as DaVinci Resolve open.

## Sub-features

- `otio-file` asks where to, and writes the file.
- `otio-nested` writes the whole timeline, also while a nested sequence is open.

## How to get to it (user POV)

- The menu `파일` > `타임라인 내보내기 (OTIO)`.

## Driving it with drive.ps1

Preconditions:

- A timeline with a marker at 1 s and a nested sequence of 3 s from there, which is open
  ([Nested sequences](./nesting.md), `nesting-open`). `key -Keys M` at 1 s puts the marker.

- **Write.** `click -Name "파일"`, `click -Name "타임라인 내보내기*"`, `dialog -File $R/out.otio`,
  `wait -Name "저장:*out.otio"`.
- **Proof.** The file is JSON: a `Timeline.1` with one marker, and on each of its tracks a `Clip.2` of 30 frames and a
  `Stack.1` of 90. The Python package reads it too:
  `uv run --python 3.12 --with opentimelineio python -c "import opentimelineio as o; print(o.adapters.read_from_file('out.otio'))"`.

## Gotchas

- The entry is greyed out while the timeline is empty.
- Colour, framing, volume, fades and subtitles are not in the file: the format has no place for them.
- That the package reads a file does not prove that an editor shows it the same way.
