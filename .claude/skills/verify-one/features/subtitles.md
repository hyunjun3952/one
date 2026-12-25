# Subtitles

The user puts a subtitle in at the playhead, and it shows in the picture and on the subtitle row.

## Sub-features

- `subtitle-add` puts a subtitle in at the playhead and opens its text.
- `subtitle-show` draws it over the picture, also over the whole screen.

## How to get to it (user POV)

- The button `재생 위치에 자막 넣기` above the timeline, key T, or the menu `클립`.

## Driving it with drive.ps1

Preconditions:

- A clip on the timeline ([Edit the timeline](./edit-timeline.md), `edit-add`), and no text field in use.

- **Add.** `key -Keys "Escape Home"`, `click -Name "재생 위치에 자막 넣기"`, `wait -Name "자막 삭제"`. The inspector shows
  the subtitle, the row `자막` holds it from 0:00, and the picture shows its text.
- **Whole screen.** `click -Name "보기"`, `click -Name "전체화면*"`, then `shot`. The text is at the same place in the
  larger picture. `key -Keys Escape` returns.
- **Proof.** `subtitles` in the project file holds one entry that starts at 0.

## Gotchas

- The text field has the focus after `subtitle-add`: a key then types a letter. Send `Escape` before a shortcut.
- `전체화면` covers the user's screen for as long as it lasts.
