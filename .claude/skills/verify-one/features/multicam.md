# Multicam

The user filmed one moment with two cameras. The app lines the films up by their sound, and the user switches between
the cameras while the sound of the first goes on.

## Sub-features

- `multicam-make` turns the selected films into one multicam clip.
- `multicam-switch` cuts at the playhead and shows another camera from there.
- `multicam-angles` shows all cameras at the playhead in a window.

## How to get to it (user POV)

- `multicam-make`: select the films, then the menu `클립` > `멀티캠` > `멀티캠 만들기`, or Ctrl+Shift+M.
- `multicam-switch`: the number keys, the same menu, or a click in the window of angles.
- `multicam-angles`: the menu `보기` > `멀티캠 각도`, or `각도 보기` in the inspector.

## Driving it with drive.ps1

Preconditions:

- The baseline of [the index](./README.md), but `launch` with `target/verify/footage/camera-1.mp4`. `sweep.ps1` makes
  it and `camera-2.mp4`: other pictures, the same sound, the second started one second later.

- **Two films.** `click -Name "타임라인에 추가"`, `click -Name "가져오기"`, `dialog -File` with `camera-2.mp4`,
  `click -Name "더블클릭*" -Nth 1`, `click -Name "타임라인에 추가"`. V1 holds 0 to 6 s and 6 to 12 s.
- **Make.** `click -Name "편집"`, `click -Name "모두 선택*"`, `click -Name "클립"`, `click -Name "멀티캠"`,
  `click -Name "멀티캠 만들기*"`, `wait -Name "멀티캠 생성: 각도 2개"`. One clip of 6 s is left.
- **Angles.** `click -Name "보기"`, `click -Name "멀티캠 각도"`. The window shows both cameras.
- **Switch.** Go to 2 s with `key -Keys Home` and twice `1초 앞으로*` of the menu `재생`, then `key -Keys 2`. The preview
  shows the colour bars of the second camera, and its cell has the white border.
- **Proof.** V1 in the project file: `camera-1.mp4` from 0 s of its file, then `camera-2.mp4` from 1 s. A1: `camera-1.mp4`
  from 0 s and from 2 s.

## Gotchas

- A row of the media panel is found by its help text `더블클릭*`; `-Nth` counts the files from 0.
- The app needs the waveforms first and says `파형 분석 중입니다` when they are not ready. Press the entry again.
