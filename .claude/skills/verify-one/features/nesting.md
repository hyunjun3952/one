# Nested sequences

The user turns clips into one clip, opens it to edit what is inside, leaves it, and takes it apart again.

## Sub-features

- `nesting-nest` puts one clip in the place of the selected ones.
- `nesting-open` shows the inside as a timeline of its own, and leaves it again.
- `nesting-unnest` puts the clips back on the timeline.

## How to get to it (user POV)

- `nesting-nest`: select clips, then the menu `클립` > `선택한 클립을 하나로 중첩`, or Ctrl+G.
- `nesting-open`: double-click the nested clip, `중첩 열기` in the menu `클립`, or Ctrl+Enter. The button
  `중첩 편집 중 · 나가기` at the bottom right leaves it, or `중첩에서 나가기` in the menu `클립`.
- `nesting-unnest`: select the nested clip, then `중첩 풀기` in the menu `클립`, or Ctrl+Shift+G.

## Driving it with drive.ps1

Preconditions:

- A clip on the timeline ([Edit the timeline](./edit-timeline.md), `edit-add`).

- **Nest.** Go to 1 s with `key -Keys Home` and `1초 앞으로*` of the menu `재생`, `key -Keys "S D"`, `click -Name "클립"`,
  `click -Name "선택한 클립을 하나로 중첩*"`. V1 holds `one.mp4` for 1 s and `중첩` for 5 s.
- **Edit inside.** `click -Name "클립"`, `click -Name "중첩 열기*"`. Go to 2 s, `key -Keys "S Home D"`,
  `click -Name "삭제하고 당기기"`. The inside is 3 s long, and so is the nested clip in the project file.
- **Leave.** `click -Name "클립"`, `click -Name "중첩에서 나가기*"`. The timeline is 4 s long.
- **Unnest.** `key -Keys "End Left D"`, `click -Name "클립"`, `click -Name "중첩 풀기*"`. V1 holds two clips of `one.mp4`,
  0 to 1 s and 1 to 4 s, and the project file has no sequence.
- **Proof.** `shot` after each step and the project file after each `wait -Name "*저장됨"`.

## Gotchas

- `D` selects the clip under the playhead. At `End` there is none: step back with `Left` first.
- The project file always holds the whole project, also while a sequence is open.
