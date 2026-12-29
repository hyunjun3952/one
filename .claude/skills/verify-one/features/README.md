# What to verify in one

The maintained list of what a user does in the app and how each of it proves itself. Read this page, then the file of
the feature.

## Baseline preconditions

- `target/verify/footage/one.mp4` exists: six seconds, 1280x720, 30 fps, with sound that comes and goes. `sweep.ps1`
  makes it.
- A fresh `-Run` folder, and `launch` with that file as `-Media`. The media panel then shows `one.mp4`, and the timeline
  is empty.
- `doctor` says `healthy`.
- Never drive an instance that this run did not start.

## Not covered

- Automatic subtitles: they need the Whisper model, which the app downloads. Nothing here does that.

## Driving conventions

- `D`, `R` and the shell are those of `../SKILL.md`. Take every command literally, the Korean names included.
- Start every feature from the baseline unless its preconditions say otherwise.
- Prefer a name to a place. Use `pointer` for the timeline and the preview only.
- Ctrl, Shift and Alt cannot be sent. Press the menu entry of the same action.

## Proof and skip reporting

- Keep a picture of the state after each action, and a copy of the project file after each edit.
- Wait for `*저장됨` before you read the project file. The app writes it a second after the last change.
- Times in the project file count 705600000 to a second.
- Report a step that could not run with its command and what it printed. Do not count it as proven by another path.

## Feature entry contract

Each file has a title, one paragraph on what the user sees, and four sections in this order: `Sub-features`,
`How to get to it (user POV)`, `Driving it with drive.ps1`, which starts with `Preconditions:`, and `Gotchas`. No
implementation details.

## Features

- [Edit the timeline](./edit-timeline.md): put a clip in, split, delete and close the gap, undo, drag.
- [Subtitles](./subtitles.md): put a subtitle in and see it in the picture.
- [Export](./export.md): the window, the save dialog, the finished file.
- [Projects](./project.md): saved without asking, and there again after a restart.
- [Multicam](./multicam.md): line two cameras up and switch between them.
- [Nested sequences](./nesting.md): make one clip of several, edit inside it, take it apart.
- [Colour correction](./colour.md): sliders, scopes, undo.
- [Sound settings](./sound.md): the mixer, clip volume and fades, heard in the finished file.
- [Timeline for other editors](./otio.md): the OpenTimelineIO file.
- [Windows and menus](./windows.md): how every panel, window and menu looks.
