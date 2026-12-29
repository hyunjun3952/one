# Colour correction

The user changes exposure, saturation and the like of a clip, sees it in the preview and in the scopes, and takes it back.

## Sub-features

- `colour-adjust` changes the picture of the selected clip.
- `colour-scopes` shows the waveform and the vectorscope of the picture.
- `colour-undo` takes back one change of a slider at a time.

## How to get to it (user POV)

- `colour-adjust`: select a clip, then open the part `화질·색` of the inspector.
- `colour-scopes`: the menu `보기` > `스코프`.
- `colour-undo`: the button `실행 취소`, or `기본값으로` for all of the part.

## Driving it with drive.ps1

Preconditions:

- A clip on the timeline ([Edit the timeline](./edit-timeline.md), `edit-add`).

- **Open the part.** `key -Keys "Home D"`, `click -Name "화면 · V1"` and `click -Name "소리 · A1"` to fold what is above,
  `click -Name "화질·색"`.
- **Adjust.** `set -Name "채도" -Value -100`, `set -Name "노출*" -Value 50`. The preview is grey and brighter.
- **Scopes.** `click -Name "보기"`, `click -Name "스코프"`. The vectorscope is one dot in the middle: no colour is left.
- **Undo.** `click -Name "실행 취소"` twice. The colours are back.
- **Proof.** `look` of the clip in the project file has `saturation` -1 and `exposure` 0.5, and is gone after the undo.

## Gotchas

- The heading of a part is pressed with the pointer. One that is scrolled out of sight cannot be: the press lands on what
  is there instead. Fold the parts above it first.
- `set` reaches a slider that is scrolled out of sight.
