# Sound settings

The user sets the volume, sides and tone of a track in the mixer, and the volume and fades of one clip in the inspector.

## Sub-features

- `sound-mixer` changes a whole track.
- `sound-clip` changes the volume and the fades of the selected clip.
- `sound-export` has both in the finished file.

## How to get to it (user POV)

- `sound-mixer`: the menu `보기` > `믹서`.
- `sound-clip`: select a clip, then the part `소리 · A1` of the inspector.
- `sound-export`: see [Export](./export.md).

## Driving it with drive.ps1

Preconditions:

- A clip on the timeline ([Edit the timeline](./edit-timeline.md), `edit-add`), and nothing selected.

- **Mixer.** `click -Name "보기"`, `click -Name "믹서"`, `set -Type Spinner -Nth 0 -Value 50` for the volume, `-Nth 1` and
  `-Value -1` for the left side, `-Nth 2` and `-Value 6` for the bass. The window shows 50, -1.00 and 6.0.
- **Clip.** Close the mixer the same way, `key -Keys "Home D"`, `set -Name "클립 볼륨" -Value -6`,
  `set -Name "페이드 인" -Value 1`. The waveform on A1 gets smaller and starts from nothing.
- **Export.** As in [Export](./export.md), to `sound.mp4`.
- **Proof.** The project file: `mix` of the track with `volume` 0.5, `pan` -1 and `low` 6, the clip with `volume` 0.50 and
  a `fade_in` of one second. In the file the first 0.1 s are over 10 dB quieter than the sound at 1 s
  (`ffmpeg -af volumedetect`).

## Gotchas

- The numbers of the mixer have no names. They are the only ones while no clip is selected, in the order of the columns.
- The export evens out the loudness: compare two moments of one file, not the file with its source.
