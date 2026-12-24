# Projects

The app saves without being asked, and shows the same project at the next start.

## Sub-features

- `project-autosave` writes each change within about a second.
- `project-reopen` opens the last project at the start.

## How to get to it (user POV)

- Change anything, and read the text at the bottom right. Close the window and start the app again.

## Driving it with drive.ps1

Preconditions:

- An edited timeline ([Edit the timeline](./edit-timeline.md)).

- **Autosave.** After an edit `wait -Name "*저장됨"`. `$R/data/project.one.json` holds the edit.
- **Reopen.** `stop`, then `launch -Exe ...` without `-Media` and with the same `-Run`. `shot` shows the same clips and
  subtitles, and the project file is the same.
- **Proof.** The two project files, compared, and the picture after the restart.

## Gotchas

- `저장됨` still stands there for a moment after an edit. Give the app a third of a second before you wait for it.
- A launch with `-Media` on a folder that holds a project adds the file to it.
