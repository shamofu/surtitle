# Study player and candidates

Study player and candidates lets a learner watch local video with synchronized captions, toggle playback, seek by keyboard or mouse wheel, enter and exit fullscreen, switch study side panels without leaking inactive controls, and save subtitles or phrases to the study notebook.

## Sub-features

- `study-playback` toggles play and pause from the transport control, viewport click, or `Space`.
- `study-seek` seeks by 5 seconds with arrow keys or wheel over the video viewport.
- `study-fullscreen` expands the native window into fullscreen and restores windowed bounds with `Esc`.
- `study-tabs` mounts only the active side panel so inactive tabs expose no UI Automation controls.
- `study-save-candidate` saves the active subtitle or selected phrase to the notebook without overwriting prior edits on repeat save.

## How to get to it (user POV)

- Choose any registered media button (`study-<media-id>`) in **Library**.
- In **Study**, use the video viewport (`player-viewport`), play button (`play-toggle`), fullscreen button (`player-fullscreen`), rail buttons (`study-rail-transcript`, `study-rail-transcription`, `study-rail-suggestions`, `study-rail-tools`), and **Save as candidate**.
- With focus on the study page body (outside buttons, sliders, and text inputs), press `Space`, `Left`/`Right`, `R`, `P`/`N`, `L`, `T`, `M`, `S`, `B`, `[`/`]`, `F`, or `Esc`.

## Driving it with surtitle-verify

Preconditions:

- `surtitle-verify doctor` reports `"healthy": true`.
- An isolated instance was started with `-SeedFixture` (providing `日本語 & sample` with 20,000 cues), producing `<session>`.

- **Open the seeded work.** From **Library**, open `日本語 & sample`. Run `surtitle-verify click -Session <session> -Id study-fixture-media`. `surtitle-verify wait -Session <session> -Id player-viewport` and `surtitle-verify wait -Session <session> -Id play-toggle -Name Play` succeed.
- **Select a cue and verify caption text.** Click the first cue play button. Run `surtitle-verify click -Session <session> -Id cue-play-fixture-0`. `surtitle-verify wait -Session <session> -Id caption-accessible-text -Name "Make yourself at home."` succeeds.
- **Toggle playback via keyboard and viewport.** Return focus to the study body with `Esc`, then toggle playback. Run `surtitle-verify keys -Session <session> -Keys "{ESC}"`, `surtitle-verify keys -Session <session> -Keys " "`, `surtitle-verify wait -Session <session> -Id play-toggle -Name Pause`, `surtitle-verify keys -Session <session> -Keys " "`, and `surtitle-verify wait -Session <session> -Id play-toggle -Name Play`.
- **Toggle fullscreen and restore.** Enter fullscreen via `player-fullscreen` and exit with `Esc`. Run `surtitle-verify click -Session <session> -Id player-fullscreen`, `surtitle-verify wait-gone -Session <session> -Id nav-library`, `surtitle-verify keys -Session <session> -Keys "{ESC}"`, and `surtitle-verify wait -Session <session> -Id nav-library -Enabled`.
- **Verify side-panel tab isolation.** Switch to the **Tools** rail and confirm transcript cue buttons unmount. Run `surtitle-verify click -Session <session> -Id study-rail-tools`, `surtitle-verify wait -Session <session> -Id study-export -Enabled`, and `surtitle-verify wait-gone -Session <session> -Id "cue-play-*"`. Switch back with `surtitle-verify click -Session <session> -Id study-rail-transcript` and confirm `study-export` disappears (`wait-gone`).
- **Save subtitle as candidate.** Save the current subtitle and verify the notebook shortcut and database row. Run `surtitle-verify click -Session <session> -Name "Save as candidate" -Type Button` and `surtitle-verify wait -Session <session> -Name "Open notebook (B)" -Type Button -Enabled`. `surtitle-verify db -Session <session>` reports `"candidateCount": 1`.
- **Proof.** Capture the study view before and after saving the candidate with `surtitle-verify snapshot -Session <session> -Name study-candidate-saved` and `surtitle-verify db -Session <session> -Out study-candidate-saved`.

## Gotchas

- Single-key study shortcuts (`Space`, `S`, `F`, `B`) only trigger when focus is on the study page body, never when a button, slider, menu, or text field has focus. Send `{ESC}` first to return focus to the page body.
- In narrow window widths (around 840 logical pixels), the **Watch** button swaps between video and transcript; click `Watch` before reading `caption-accessible-text`.
- Mouse-wheel seeking over the paused viewport is additionally verified in `native/windows/ui-e2e.ps1 -Scenario 10-learning`, and pixel-accurate D3D11 marker alignment is checked via `gpui-pre-windows` `native_host_player_keeps_video_and_ui_markers_together`.
