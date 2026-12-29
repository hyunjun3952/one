# Design

## Overview

A native desktop editor built with egui, in a dark and a light theme. Depth comes from brightness and 1px lines, never from shadows.
The picture is the content; the interface stays quiet around it.

Theme and colour constants are in `crates/app/src/chrome.rs` (`theme`). Some painting colours are still local to their module, such as the timeline.
A colour has a value for each theme (`Themed`); take the one in use with `.of(ctx)`. One value alone means both themes share it.
When you change a colour, change it here too: a test reads this file.

"보기 > 테마" has 시스템, 다크 and 라이트. 시스템 follows the system while the app runs. 다크 is the default, also on a light system: pictures are judged on a dark ground, and the app was dark before there was a choice.

## Colors

### Grounds

| Name | Dark | Light | Used for |
|---|---|---|---|
| `WELL` | 19,20,22 | 226,228,232 | Behind the preview and the timeline, inside input fields |
| `PANEL` | 30,31,34 | 246,247,249 | Panels, windows, menus |
| `REST` | 46,48,53 | 226,228,233 | Buttons and widgets at rest |
| `HOVERED` | 60,63,70 | 214,217,224 | Under the mouse |
| `PRESSED` | 72,76,85 | 202,206,214 | Pressed |
| Tool row | no fill | no fill | Timeline tool row, mouse tools and playback buttons at rest. Control colour on hover |
| `OPEN` | 38,40,44 | 236,238,241 | Title bar of the front window, open combo boxes and menus. Lifts only slightly from `PANEL` |
| `LINE` | 48,50,55 | 204,207,213 | 1px borders and dividers |
| `CHECK_EDGE` | 110,113,122 | 118,121,130 | 1px edge of a checkbox (`chrome::check`) |

The picture area and the scopes are black in both themes, and what lies on them keeps its dark values: the hint in an empty preview, the cells of the multicam angles.

### Text

| Level | Dark | Light | Used for |
|---|---|---|---|
| `INK` | 255,255,255 | 16,17,20 | Words on a selection, the border of a selected clip |
| `CONTROL` | 230,231,235 | 24,25,29 | Buttons, input values |
| `LABEL` | 200,201,206 | 38,40,46 | Field names, keys beside a disabled menu entry |
| `MEMO` | 150,152,160 | 84,86,94 | Help, units, notes on disabled items |

Never dim text below 4.5:1, in either theme. A disabled control keeps `DISABLED_ALPHA` 65% of itself, which leaves its words readable.

### Accent

| Name | Dark | Light | Used for |
|---|---|---|---|
| `ACCENT` | 76,141,255 | 40,98,200 | Links and selection. The selection fill is 55% opaque |

The primary button is `PRIMARY` 48,108,210 with white text, in both themes.

### Function colours

| Name or meaning | Dark | Light | Where |
|---|---|---|---|
| `PLAYHEAD` | 226,228,232 | 30,31,35 | Play line and time display. No eye-catching colour |
| `RECORD` | 255,92,72 | 214,48,36 | Dot and square of the record button |
| Video clip, title | 52,86,140 | same | Timeline |
| Audio clip | 40,105,80 | same | Timeline |
| Subtitle | 120,80,140 | same | Timeline |
| Clip on an off track | 40% opaque | 60% opaque | Its white name still reads |
| `DANGER` | 235,85,75 | 165,28,22 | Text: a delete that undo cannot take back, "저장 실패" in the status bar, a missing file |
| Off switch | `OFF_SWITCH` 150,60,55 as fill (white icon on it 7.0:1) | same | Track switch turned off |
| Off track name | `MEMO`; an on track is grey 220 | `MEMO`; an on track is 24,25,29 | Track header |
| Markers | yellow, red, green, blue, purple | the same, darker: their notes are text | The user picks |
| Wheel dots | red, green, blue | same | Where each channel points on a colour wheel |
| Curve points | yellow | `ACCENT` | Curves of the colour section |
| Level meter | 60,170,120, then 230,190,60 from -9 dB, 220,70,60 from -1 dB | 30,130,85, then 160,110,0, 200,45,35 | Thin bar in the audio track header, during playback only |
| Screen guides | white 110/255, 1px | same | Thirds lines and safe area on the preview |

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

Each stacked surface is one step brighter: `WELL`, `PANEL`, controls. In the light theme `PANEL` is the brightest, and controls are a step darker than it. Separate with `LINE`. Window and popup shadows are off. The video area is black.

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
- **Clips** — selected: 2px `INK` border (not `ACCENT`, which reads worse on clip colours). Under the mouse: 1px border, 170,172,178 or 70,73,82 on light, not while dragging.
- **Dragging** — a 236,237,240 4px bar marks a draggable clip end. A `PANEL` hint with a 1px `LINE` border and 4px radius shows position and delta beside the mouse. Dragged over another track of its kind, a clip goes onto it. Held within 24px of a side of the tracks, a drag scrolls them.
- **Preview box** — the selected clip has a box on the preview: around its blur or mosaic area if it has one, else around its picture (a title: its text), which keeps its shape and has no box during playback. A 1px 236,237,240 line with 8px square corner handles, dark-edged on light. Drag inside to move, a corner to resize.
- **Scrollbar** — under the timeline only when the video is longer than the view: `PANEL` ground, 10px, handle `HOVERED` (`PRESSED` on hover).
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
