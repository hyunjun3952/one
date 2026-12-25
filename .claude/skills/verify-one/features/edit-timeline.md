# Edit the timeline

The user puts footage on the timeline, cuts it, deletes a part so that the rest moves up, takes a step back, and drags a
clip somewhere else.

## Sub-features

- `edit-add` puts the footage on V1 and its sound on A1, and gives the project its size and frame rate.
- `edit-split` cuts the clips at the playhead.
- `edit-ripple` deletes the selected clip and closes the gap.
- `edit-undo` takes one step back.
- `edit-drag` moves a clip together with its sound.

## How to get to it (user POV)

- `edit-add`: the button `타임라인에 추가` in the empty preview, or drag from the media panel.
- `edit-split`: key S, the button `자르기`, or the menu `편집`.
- `edit-ripple`: select a clip, then the button `삭제하고 당기기`, Shift+Delete, or the menu `편집`.
- `edit-undo`: the button `실행 취소`, Ctrl+Z, or the menu `편집`.
- `edit-drag`: press a clip on the timeline and pull.

## Driving it with drive.ps1

Preconditions:

- The baseline of [the index](./README.md).

- **Add.** `click -Name "타임라인에 추가"`. V1 and A1 show `one.mp4`, and the inspector says 1280x720 and 30 fps.
- **Split by key.** `key -Keys Home`, `click -Name "재생"`, `click -Name "1초 앞으로*"`, `key -Keys S`. A cut at 0:01.
- **Split by button.** `click -Name "재생"`, `click -Name "1초 앞으로*"`, `click -Name "자르기"`. A cut at 0:02. V1 in the
  project file: clips at 0, 1 and 2 s.
- **Ripple delete.** `pointer -Path "0.19,0.78"` selects the second clip. `click -Name "삭제하고 당기기"`. Two clips are
  left, 0 to 1 s and 1 to 5 s, on V1 and on A1.
- **Undo.** `click -Name "실행 취소"`. The three clips are back.
- **Drag.** `pointer -Path "0.30,0.78 0.35,0.78 0.45,0.78 0.50,0.78"`. The third clip starts at 8.4 s, its sound as well.
- **Proof.** `shot` after each step and a copy of `$R/data/project.one.json` after each `wait -Name "*저장됨"`.

## Gotchas

- The places given to `pointer` hold for the window as it starts (1280x800) and the zoom as it starts.
- `자르기` is greyed out where nothing can be cut, such as on a cut. `click` then waits and fails: the playhead did not
  move.
- For a gesture the window shows for under a second beneath the resting mouse, as the app takes no pointer otherwise. A
  mouse that is moved at that moment spoils the gesture. Repeat it.
