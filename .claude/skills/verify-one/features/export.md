# Export

The user turns the timeline into a file.

## Sub-features

- `export-window` shows size, format, bit rate and loudness.
- `export-file` asks where to, and writes the file.
- `export-format` picks another format.

## How to get to it (user POV)

- The blue button `내보내기` at the top right, Ctrl+M, or the menu `파일`.

## Driving it with drive.ps1

Preconditions:

- A clip on the timeline ([Edit the timeline](./edit-timeline.md), `edit-add`).

- **Open.** `click -Name "내보내기"`. A window `내보내기` with the size of the project appears.
- **H.264.** `click -Name "저장 위치 선택"`, `dialog -File $R/out.mp4`,
  `wait -Name "내보내기 완료*out.mp4" -Seconds 90`. The status line names the file.
- **ProRes.** `click -Name "내보내기"`, `click -Type ComboBox -Nth 2`, `click -Name "ProRes*"`, `key -Keys Escape`, then
  the same with `out.mov`.
- **Proof.** `ffprobe` on the file says the codec, the size and the number of frames. To compare two builds:
  `ffmpeg/cli/ffmpeg -i out.mov -f framemd5 -`.

## Gotchas

- `내보내기` is greyed out while the timeline is empty.
- The save dialog belongs to Windows, or to a file manager that takes its place. `dialog` knows the English and the
  Korean names of its field and button.
- H.264 comes from the graphics card where it can. Two cards write different pictures; the same card wrote the same.
- `data/encoders.log` says which encoder ran.
