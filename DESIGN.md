# Design

## Overview

A dark-only native desktop editor built with egui. Depth comes from brightness and 1px lines, never from shadows.
The picture is the content; the interface stays quiet around it.

Theme and colour constants are in `crates/app/src/chrome.rs` (`theme`). Some painting colours are still local to their module, such as the timeline.
When you change a colour, change it here too: a test reads this file.

## Colors

### Grounds

| Name | Value | Used for |
|---|---|---|
| `WELL` | 19,20,22 | Behind the preview and the timeline, inside input fields |
| `PANEL` | 30,31,34 | Panels, windows, menus |
| Control | 46,48,53 / 60,63,70 / 72,76,85 | Buttons and widgets: rest / hover / pressed |
| Tool row | no fill | Timeline tool row, mouse tools and playback buttons at rest. Control colour on hover |
| Open | 38,40,44 | Title bar of the front window, open combo boxes and menus. Lifts only slightly from `PANEL` |
| `LINE` | 48,50,55 | 1px borders and dividers |
| `CHECK_EDGE` | 110,113,122 | 1px edge of a checkbox (`chrome::check`) |

### Text

| Level | Value | Used for |
|---|---|---|
| Control | `CONTROL` 230,231,235 | Buttons, input values |
| Label | `LABEL` 200,201,206 | Field names, keys beside a disabled menu entry |
| Memo | `MEMO` 150,152,160 | Help, units, notes on disabled items |

Never dim text below 4.5:1. A disabled control keeps `DISABLED_ALPHA` 65% of itself, which leaves its words readable.

### Accent

`ACCENT` 76,141,255 is for links and selection. The selection fill is 55% opaque. The primary button is `PRIMARY` 48,108,210 with white text.

### Function colours

| Meaning | Value | Where |
|---|---|---|
| Playhead | `PLAYHEAD` 226,228,232 | Play line and time display. No eye-catching colour |
| Recording | `RECORD` 255,92,72 | Dot and square of the record button |
| Video clip, title | 52,86,140 | Timeline |
| Audio clip | 40,105,80 | Timeline |
| Subtitle | 120,80,140 | Timeline |
| Danger | `DANGER` 235,85,75 as text (5.2:1 on `WELL`) | A delete that undo cannot take back, "저장 실패" in the status bar, a missing file |
| Off switch | `OFF_SWITCH` 150,60,55 as fill (white icon on it 7.0:1) | Track switch turned off |
| Off track name | `MEMO` (5.7:1 on `PANEL`); an on track is grey 220 | Track header |
| Markers | yellow, red, green, blue, purple | The user picks |
| Scopes | red, green, blue, yellow | Channel colours of the colour scopes |
| Level meter | 60,170,120, then 230,190,60 from -9 dB, 220,70,60 from -1 dB | Thin bar in the audio track header, during playback only |
| Screen guides | white 110/255, 1px | Thirds lines and safe area on the preview |

## Typography

- Pretendard. Body 12.5px, title 15px, label 13px, timeline 10–12px.
- Running times use fixed-width digits (`chrome::digits`) so they do not shake.
- Preview time is `00:00:20.00`, ordinary lengths `0:20`, input values `0.50초`.

## Layout

- Widget gap 8px, height 28px, number fields at least 48×28px.
- Button padding 12×4px, panels and dialogs 16px, 12px above and below the tool row.
- Track height at least 56px.
- The inspector has a 104px name column and collapsible sections, 12px apart.
- Selecting something does not change a panel's width.

## Elevation & Depth

Each stacked surface is one step brighter: `WELL`, `PANEL`, controls. Separate with `LINE`. Window and popup shadows are off. The video area is black.

## Shapes

Corner radius: 4px clips and thumbnails, 8px widgets and menus, 10px windows, 2px level meter and recording mark, 3px volume bar.

## Voice & Content

The interface is in Korean.

- Menus and buttons are short noun phrases. No explanations in parentheses, except values needed to choose, such as a shortcut or a format.
- A result notice says only what was done: "저장: 경로", "자막 3개 생성". No reassurance such as "실행 취소로 되돌릴 수 있습니다".
- A failure notice reads "저장 실패: {원인}".
- A reason something cannot be done, and any guidance, is one sentence: "클립을 선택하세요".
- Add help only where the name alone does not tell. Do not repeat words shown elsewhere on screen.
- Warnings about losing data or irreversible actions are full sentences.
- Terms: 버튼 (not 단추), 선택 (not 고르기), 삭제 (not 지우기).

## Components

- **Buttons** — one primary button per screen or dialog. A disabled button says what would enable it. A delete that undo takes back is a plain button and asks nothing; one that undo cannot take back has `DANGER` text and asks first, in a dialog whose delete button is not primary. Playback and undo/redo use icons.
- **Dialogs** — open centred, close with Esc (`chrome::dialog`, `dialog_body`, `footer`). Running work has a cancel button. Mixer and scopes open where they last were.
- **Notices** — in one place only. Status notices vanish after 8 seconds; the export result path stays until the next one.
- **Timeline** — automatic edit commands sit at the top of the clip menu. Tracks align the picture and sound switches, solo and lock.
- **Clips** — selected: 2px white border (not `ACCENT`, which reads worse on clip colours). Under the mouse: 1px 170,172,178 border, not while dragging.
- **Dragging** — a 236,237,240 4px bar marks a draggable clip end. A `PANEL` hint with a 1px `LINE` border and 4px radius shows position and delta beside the mouse. Dragged over another track of its kind, a clip goes onto it. Held within 24px of a side of the tracks, a drag scrolls them.
- **Preview box** — the selected clip has a box on the preview: around its blur or mosaic area if it has one, else around its picture (a title: its text), which keeps its shape and has no box during playback. A 1px 236,237,240 line with 8px square corner handles. Drag inside to move, a corner to resize.
- **Scrollbar** — under the timeline only when the video is longer than the view: `PANEL` ground, 10px, handle 60,63,70 (72,76,85 on hover).
- **Subtitle list** — has search and highlights the playback position.

## Do's and Don'ts

- Do use the constants in `chrome.rs` before writing a new colour.
- Do keep tool-row buttons flat (`chrome::flat`): a fill behind each one is a row of boxes.
- Don't add shadows or gradients to panels.
- Don't use a second accent colour.

## App icon

The SVGs in `assets/icon/` are the source. The clip gradient runs from cyan 86,220,255 to blue 58,116,255. Use `one-small.svg` for 16 and 24px. After changing the source, rebuild the ICO and the 256px PNG.

## Reference

[Linear design rules](https://github.com/VoltAgent/awesome-design-md/tree/main/design-md/linear.app): the surface ladder, the single accent and the hairline borders. Its web material does not apply.
