---
name: verify
description: "Drive and verify the real Surtitle Windows 11 desktop app (Rust + GPUI + SQLite + libmpv) using isolated profiles, Windows UI Automation, offline AI fixtures, and durable screenshots and SQLite proof. Use whenever verifying Surtitle UI behavior, media import, playback, notebook/FSRS review, offline AI requests, backups, or settings."
---

# Verify Surtitle

Use this skill to drive the real `surtitle.exe` desktop window, exercise user workflows through Windows UI Automation, and preserve durable proof under `work/test-results/verify/`.

Primary user interface: the Windows 11 x64 GPUI desktop app (`crates/desktop`, binary `work/target/debug/surtitle.exe`). Secondary developer-only CLI: `surtitle-ai-validation` (`crates/ai-validation`, excluded from product builds; see `docs/vertex-verification.md`).

Read [the feature map](./features/README.md) before driving a feature. Each feature file lists its user entry points, exact commands, and traps.

## Isolation and concurrency rules

- Never touch `%LOCALAPPDATA%\app.surtitle.desktop`. Build with `--features e2e-test`, which refuses to start unless `SURTITLE_E2E_DATA_DIR` is an explicit absolute path.
- Never make live paid Vertex AI or OpenAI sends during verification. Set `SURTITLE_E2E_AI_SCENARIO` to one of the offline mock scenarios (`success`, `missing-usage`, `rate-limited-once`, `unknown-outcome`, `hold-response`, `partial-failure`), which substitutes only the provider transport boundary in `crates/ai/src/vertex/mock.rs` while keeping local FFmpeg, Silero VAD, SQLite approvals, and settlement real.
- Do not drive two interactive GUI sessions concurrently on the same Windows desktop. Each run uses its own data directory under `work/verify/<run-id>/`, so files do not collide, but Windows has one foreground window and one mouse pointer.
- Always run from an interactive Windows desktop with PowerShell 7 in STA mode (`pwsh -NoProfile -STA`). Never claim Linux tests or GPUI test-platform tests proved real Windows D3D11 composition, real Windows UIA, real Japanese IME, or audio playback.

## Launch

1. Prepare the pinned native DLLs and Silero VAD model once if `work/resources/native/mpv-2.dll`, `work/resources/native/onnxruntime.dll`, or `work/native-fixtures/silero_vad.onnx` are absent:

```powershell
pwsh -NoProfile -File native/windows/native-prepare.ps1 -WithDevModel
```

2. Build the isolated desktop binary:

```powershell
cargo build --locked -p surtitle --features e2e-test
```

3. Start an isolated verification instance from an empty data directory (add `-GenerateVideo` for a 12-second fixture video, or `-SeedFixture` to also seed `data-v1/learning.sqlite` via `surtitle-core --example seed_fixture` with 1 media item, 20,000 cues, and 1 due card):

```powershell
# Interactive multi-command mode: keep launch alive in a background/daemon shell with -Hold
pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 launch -AiScenario success -GenerateVideo -Hold
```

Or run launch, doctor, drive steps, snapshot, db check, and cleanup inside one `pwsh -NoProfile -STA` block with `try { ... } finally { ... cleanup }` (omit `-Hold`):

```powershell
pwsh -NoProfile -STA -Command '
  $s = "work/verify/my-run/session.json"
  try {
    & .agents/skills/verify/scripts/surtitle-verify.ps1 launch -RunId my-run -AiScenario success -SeedFixture
    & .agents/skills/verify/scripts/surtitle-verify.ps1 doctor -Session $s
    & .agents/skills/verify/scripts/surtitle-verify.ps1 snapshot -Session $s -Name initial
  } finally {
    if (Test-Path $s) { & .agents/skills/verify/scripts/surtitle-verify.ps1 cleanup -Session $s }
  }
'
```

Use `-Hold` (in a daemon/background task) or one owning `pwsh` script so a short-lived ConPTY shell does not close the child `surtitle-verify.exe` window when `launch` returns.

Launch copies `work/target/debug/surtitle.exe` into `work/verify/<run-id>/surtitle-verify.exe`, isolates `LOCALAPPDATA` and `SURTITLE_E2E_DATA_DIR`, waits until the native `Surtitle` window exists and `nav-library` is enabled, writes `work/verify/<run-id>/session.json`, and prints JSON with `sessionFile`, `pid`, `profileDir`, `evidenceDir`, and `fixtureVideo`.

Pass `-SeedFixture` when starting a feature journey that needs a pre-populated media item and due review card without running import and transcription first.

## Doctor

Run this read-only check before launching or whenever an interaction behaves unexpectedly:

```powershell
pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 doctor
```

To also verify a live session (process alive, executable path matches `session.json`, `Surtitle` window responds to Win32 messages, `nav-library` is enabled):

```powershell
pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 doctor -Session work/verify/<run-id>/session.json
```

Doctor exits `0` only when every prerequisite and session check passes. It writes nothing.

## Drive

Drive the launched instance with `.agents/skills/verify/scripts/surtitle-verify.ps1`, which loads `native/windows/ui-e2e/driver.ps1` and restricts every UI Automation query and input event to the owned session PID. Prefer AccessKit `AutomationId` values (`-Id`) and accessible names (`-Name`, `-Type`) over coordinates.

Common actions (pass `-Session work/verify/<run-id>/session.json` to each):

- Wait for a control: `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 wait -Session <session> -Id <id> -Enabled`
- Wait for a control to disappear: `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 wait-gone -Session <session> -Id <id>`
- Click a control via UIA Invoke/Select/Toggle (add `-Physical` for pointer click or `-ViewportId settings-scroll` to scroll inside a clipped panel): `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 click -Session <session> -Id <id>`
- Enter text in an Edit field and verify read-back: `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 set-text -Session <session> -Id <id> -Text "<value>"`
- Send keyboard input to the foreground Surtitle window: `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 keys -Session <session> -Keys " "`
- Drive a native Windows Open or Save dialog: `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 file-dialog -Session <session> -Paths "<abs-path>"` (add `-Save` for Save dialogs or `-Cancel` to cancel)

### Existing regression suites

To run the repo's full native Windows E2E scenarios end to end (each manages its own isolated profile under `work/ui-e2e/<guid>/` and leaves evidence under `work/test-results/ui-e2e/<guid>/`):

```powershell
pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Scenario core
pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Scenario 10-learning
pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Scenario faults
pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1
```

Valid `-Scenario` values are `*`, `core`, `multi`, `faults`, or any prefix script in `native/windows/ui-e2e/scenarios/` (`10-learning`, `15-text-ai`, `20-media`, `30-transfer`, `40-settings`, `50-drop-and-retry`, `50-management`). Add `-JapaneseIme` on a machine with Japanese IME installed.

For fast in-process component checks without a live desktop (never a substitute for native Windows verification):

```powershell
cargo test -p surtitle --locked --features e2e-test ui::tests::
```

## Evidence

Every run writes durable proof to `work/test-results/verify/<run-id>/` (or `work/test-results/ui-e2e/<guid>/` for `ui-e2e.ps1`), outside `work/verify/` so cleanup never deletes proof.

Capture both visible state and stored state:

```powershell
pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 snapshot -Session <session> -Name <step-name>
pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 db -Session <session> -Out <step-name>
```

Proof standards:

- Exercise the real user path from the feature map, never test-only setters or direct database writes after launch.
- Capture the action and the resulting state (`<step>.uia.txt` + `<step>.png`), not only a final screen.
- Pair mutations with an independent read-only store check (`db -Out <step>` reading `data-v1/learning.sqlite`, `data-v1/ai-usage.sqlite`, and `preferences.json` with `?mode=ro`) or a restart check.
- When verifying AI flows under `SURTITLE_E2E_AI_SCENARIO`, confirm `ai-mock-notice` (`Test AI · no external sends`) is visible and check `aiAttemptsDispatched` in `db` output so zero unapproved sends occurred.
- Record the feature file and entry point used when reporting proof.

## Cleanup

Tear down only the process recorded in `session.json` after every run, including failed runs:

```powershell
pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 cleanup -Session work/verify/<run-id>/session.json
```

Cleanup checks that the recorded PID still matches `exePath` (never kills by process name), sends `WM_CLOSE` to the enabled main window (falling back to terminating only that process tree), removes scratch files under `work/verify/<run-id>/`, and leaves `work/test-results/verify/<run-id>/` intact. Confirm the proof files still exist under `work/test-results/verify/<run-id>/` after cleanup.

## Helpers

- [surtitle-verify.ps1](./scripts/surtitle-verify.ps1) wraps `native/windows/ui-e2e/driver.ps1` with `doctor`, `launch`, `click`, `wait`, `wait-gone`, `set-text`, `keys`, `file-dialog`, `snapshot`, `db`, and `cleanup`. Invoke every subcommand with `pwsh -NoProfile -STA -File .agents/skills/verify/scripts/surtitle-verify.ps1 <action> ...`.
- `native/windows/ui-e2e.ps1` runs the maintained multi-scenario Windows E2E suite.
- `native/windows/native-smoke.ps1` verifies `mpv-2.dll` and `onnxruntime.dll` loading and exports without launching the GUI.
