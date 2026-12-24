# Windows and menus

How each panel, window and menu looks. The app can start with one of them open and write a picture of itself.

## Sub-features

- Windows: `export`, `export-prores`, `mixer`, `silence`, `versions`, `keys`, `thumbnail`, `scopes`.
- Menus: `menu-file`, `menu-edit`, `menu-clip`, `menu-play`, `menu-subtitle`, `menu-view`, `clipmenu`.
- States: `select` a clip, `source` footage in the preview, `subtitles`, `many` tracks, `small` window (960x600).

## How to get to it (user POV)

- The menu bar `파일`, `편집`, `클립`, `재생`, `자막`, `보기`, and the right mouse button on a clip. The windows open from
  those menus.

## Driving it with drive.ps1

Preconditions:

- A fresh `-Run` folder for each start.

- **One picture.** `open -Exe target/debug/one.exe -Media target/verify/footage/one.mp4 -Name select,small -Out a.ppm`.
  The app starts, shows the state, writes the picture after three seconds and ends.
- **All of them.** `sweep.ps1` takes all, and `sweep.ps1 -Compare` finds the pixels that changed.
- **Proof.** The pictures. They prove looks only. Open a window from its menu to prove that a user gets there:
  `click -Name "보기"`, then `click` on the entry, then `tree`.

## Gotchas

- A change to a layout is wrong if it breaks in the small window. Look at `select,small` and `many,mixer,scopes` too.
- `ffmpeg/cli/ffmpeg -i a.ppm a.png` makes a picture that other tools open.
