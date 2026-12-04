# Surtitle verification map

This directory is the maintained map for verifying user-facing behavior in Surtitle. Read this index first, then follow the matching feature file.

## Baseline preconditions

- Run on an interactive Windows 11 x64 desktop using PowerShell 7 in STA mode (`pwsh -NoProfile -STA`).
- Ensure `work/resources/native/mpv-2.dll`, `work/resources/native/onnxruntime.dll`, and `work/native-fixtures/silero_vad.onnx` exist (`pwsh -NoProfile -File native/windows/native-prepare.ps1 -WithDevModel`).
- Ensure `ffmpeg.exe` and sibling `ffprobe.exe` are installed and on `PATH` or set in `SURTITLE_TEST_FFMPEG`.
- Build `work/target/debug/surtitle.exe` with `cargo build --locked -p surtitle --features e2e-test`.
- Run `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 doctor` and require `"healthy": true`.
- Launch each run into its own disposable profile under `work/verify/<run-id>/` via `surtitle-verify.ps1 launch`. Never drive an instance not started by the current verification run, and never point at `%LOCALAPPDATA%\app.surtitle.desktop`.

## Driving conventions

- Start every recipe from the stated preconditions (empty profile or `-SeedFixture`).
- Prefer AccessKit `AutomationId` values (`-Id`) and accessible names (`-Name`, `-Type`) over window coordinates or tab order.
- Run every command literally with `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 ...` (referred to below as `surtitle-verify`).
- Do not run two interactive GUI sessions at the same time on one desktop.
- Run `surtitle-verify cleanup -Session <session>` after every run, including failed runs. Cleanup removes `work/verify/<run-id>/` and keeps all proof under `work/test-results/verify/<run-id>/`.

## Proof and skip reporting

- Capture both the user action and the resulting state, not only a final screen.
- UI proof includes both the accessibility tree dump (`*.uia.txt`) and window screenshot (`*.png`) produced by `surtitle-verify snapshot`.
- Data mutation proof includes a read-only database check (`surtitle-verify db -Out <step>`) or a verified reload after restart.
- Record the feature ID and user entry point with every reported artifact.
- Report any unreachable path with the attempted command and missing precondition. Do not claim a skipped entry point is verified through another path.

## Feature entry contract

Each feature file begins with an H1 title and one paragraph describing the user-visible behavior, followed by four H2 sections in this order.

1. `Sub-features` lists short IDs with one line per behavior.
2. `How to get to it (user POV)` lists every user entry point.
3. `Driving it with surtitle-verify` begins with `Preconditions:` and pairs each user action with an exact command and observable result.
4. `Gotchas` lists traps that can invalidate or derail a run.

## Features

- [Media import and management](./media-import-and-management.md) covers single and multi-file registration, chooser cancellation, drag-and-drop retry, relinking, audio/subtitle tracks, SRT/VTT editions, and library removal.
- [AI transcription and text requests](./ai-transcription-and-text-requests.md) covers local audio preparation, quote review, explicit paid approval under offline mocks, text AI requests, and crash recovery for unknown outcomes.
- [Study player and candidates](./study-player-and-candidates.md) covers playback, seeking, fullscreen toggle, subtitle selection, tab isolation, and saving candidates to the notebook.
- [Notebook and FSRS review](./notebook-and-fsrs-review.md) covers candidate audio preview, promoting a candidate to a card, concealed-answer review, FSRS rating and undo, and card management.
- [Transfer and settings](./transfer-and-settings.md) covers exporting all six portable formats, restoring from ZIP backups, and persisting appearance, locale, and AI provider settings across restart.
