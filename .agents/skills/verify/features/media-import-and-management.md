# Media import and management

Media import and management lets a learner register video or audio files into the library, retry failed drops, relink moved files, switch audio tracks, import and restore SRT or WebVTT subtitle editions, and remove library entries without deleting original media files.

## Sub-features

- `import-cancel` cancels the native Windows file picker without adding a library item.
- `import-single` registers one video or audio file and opens it paused at time zero.
- `import-multi` registers multiple files after title review and keeps all rows across restart.
- `import-drop-retry` handles Windows OLE file drops, reports empty files, and succeeds after retry.
- `media-manage` relinks a moved file, switches audio tracks, extracts embedded subtitles, imports SRT and WebVTT editions, and restores an earlier subtitle edition.
- `media-remove` removes a library entry after confirmation while leaving source files on disk.

## How to get to it (user POV)

- Choose the empty-library call to action in **Library** (`library-empty-action`).
- Choose **Add media** in **Library** (`library-add-media`), then **Choose and add files** (`import-pick`) or **Review titles first** (`import-review-files`).
- Drag and drop one or more local media files from Windows Explorer onto the **Library** window.
- Open **Manage media** (`manage-media-<media-id>`) on any library item, or choose **Manage media** (`study-manage-media`) in the study **Tools** tab.

## Driving it with surtitle-verify

Preconditions:

- `surtitle-verify doctor` reports `"healthy": true`.
- An isolated instance was started from an empty profile with `-GenerateVideo`, producing `<session>` and `<video>`.
- `surtitle-verify db -Session <session>` reports `"mediaCount": 0`.

- **Cancel file chooser.** Open the picker from the empty library and cancel it. Run `surtitle-verify click -Session <session> -Id library-empty-action -Physical`, `surtitle-verify file-dialog -Session <session> -Cancel`, and `surtitle-verify click -Session <session> -Id import-close`. `surtitle-verify wait -Session <session> -Id library-empty-action -Enabled` succeeds and `surtitle-verify db -Session <session>` still reports `"mediaCount": 0`.
- **Register a single file.** Choose the empty-library button and pass `<video>`. Run `surtitle-verify click -Session <session> -Id library-empty-action` and `surtitle-verify file-dialog -Session <session> -Paths "<video>"`. Surtitle opens the study view paused with `surtitle-verify wait -Session <session> -Id play-toggle -Name Play` succeeding.
- **Open media management.** Return to **Library** and open management for the registered item. Run `surtitle-verify click -Session <session> -Id nav-library`, locate the item button with `surtitle-verify wait -Session <session> -Id "study-*" -Type Button`, strip `study-` to get `<media-id>`, and run `surtitle-verify click -Session <session> -Id "manage-media-<media-id>"`.
- **Switch streams and import subtitles.** Open the streams panel, select the second audio track, extract embedded subtitles, and import an `.srt` file. Run `surtitle-verify click -Session <session> -Id media-streams`, `surtitle-verify click -Session <session> -Id use-track-2 -Name "Use audio" -Seconds 120`, `surtitle-verify click -Session <session> -Id use-track-3 -Name "Extract subtitles" -Seconds 120`, and `surtitle-verify click -Session <session> -Id confirm-media-change`. `surtitle-verify wait -Session <session> -Id restore-subtitles-0 -Enabled -Seconds 120` succeeds.
- **Import SRT and VTT editions.** Choose **Import subtitles**, confirm replacement, and supply an absolute `.srt` path, then repeat with a `.vtt` path. Run `surtitle-verify click -Session <session> -Id media-subtitles`, `surtitle-verify click -Session <session> -Id confirm-media-change`, and `surtitle-verify file-dialog -Session <session> -Paths "<abs-srt>"`. `surtitle-verify wait -Session <session> -Id restore-subtitles-1 -Enabled` confirms the previous edition is restorable.
- **Remove from library safely.** Choose `remove-media` and confirm. Run `surtitle-verify click -Session <session> -Id remove-media`, `surtitle-verify click -Session <session> -Id confirm-media-change`, and `surtitle-verify click -Session <session> -Id close-media`. The library button `study-<media-id>` disappears (`wait-gone`), `db` reports `"mediaCount": 0`, and `<video>` still exists on disk.
- **Multi-import and OLE drag-and-drop suites.** To run the automated multi-import and Explorer OLE drag-drop retry journeys end to end, run `pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Scenario multi` and `pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Scenario 50-drop-and-retry`.
- **Proof.** Capture the library before and after registration with `surtitle-verify snapshot -Session <session> -Name import-registered` and `surtitle-verify db -Session <session> -Out import-registered`.

## Gotchas

- Windows file dialogs require absolute file paths. Relative paths fail validation in `file-dialog`.
- Removing an item from **Library** keeps the original media file and previously saved cards on disk. Do not expect removal to delete `<video>`.
- Single-file registration opens the study view immediately in a paused state at time zero. Verify `play-toggle` reads `Play`, not `Pause`.
- For OLE file drop verification, use `native/windows/ui-e2e.ps1 -Scenario 50-drop-and-retry` rather than simulating drop events internally.
