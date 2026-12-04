# Transfer and settings

Transfer and settings lets a learner export subtitles and learning backups in six formats (SRT, WebVTT, CSV, TSV, JSON, ZIP), restore a ZIP backup with live in-process library refresh, and change display language, theme, motion, AI provider, and external tool preferences that survive restart.

## Sub-features

- `transfer-export` writes non-empty SRT, WebVTT, CSV, TSV, JSON, and ZIP files through the native Windows Save dialog and shows each output path.
- `transfer-restore` previews a ZIP archive, restores the library in-process after explicit confirmation, and preserves media and cards across restart.
- `settings-appearance-locale` switches Light/Dark theme, Reduce motion, and Japanese/English UI labels live and persists them to `preferences.json`.
- `settings-ai-tools` switches between Vertex AI and OpenAI, opens and dismisses model discovery inside the settings scroll viewport, and triggers PATH rescan and tool update checks.

## How to get to it (user POV)

- Open **Backups & export** (`library-your-data`) from **Library**, **Export or restore** from **Study** -> **Tools** (`study-rail-tools` -> `study-export`), or **Settings** -> **Data** (`nav-settings` -> `settings-tab-data` -> **Export or restore**).
- Open **Settings** (`nav-settings`) in the top navigation bar and choose **Appearance** (`settings-tab-appearance`), **AI** (`settings-tab-ai`), **Tools** (`settings-tab-tools`), **Data** (`settings-tab-data`), or **Learning** (`settings-tab-learning`).

## Driving it with surtitle-verify

Preconditions:

- `surtitle-verify doctor` reports `"healthy": true`.
- An isolated instance was started with `-SeedFixture` (providing media, cues, and a card), producing `<session>`.

- **Open Settings and switch locale and appearance.** Switch to Light theme, Reduce motion, Japanese, and back to English. Run `surtitle-verify click -Session <session> -Id nav-settings`, `surtitle-verify click -Session <session> -Id settings-tab-appearance`, `surtitle-verify click -Session <session> -Name Light`, `surtitle-verify click -Session <session> -Name "Reduce motion"`, `surtitle-verify click -Session <session> -Name "日本語"`, `surtitle-verify wait -Session <session> -Id settings-tab-appearance -Name "表示"`, `surtitle-verify click -Session <session> -Name English`, and `surtitle-verify wait -Session <session> -Id settings-tab-appearance -Name Appearance`.
- **Switch AI providers and scroll model discovery.** Open the AI tab, run model discovery, dismiss it inside the scroll viewport, and toggle OpenAI and Vertex AI. Run `surtitle-verify click -Session <session> -Id settings-tab-ai`, `surtitle-verify click -Session <session> -Id model-discovery`, `surtitle-verify click -Session <session> -Id model-discovery-dismiss -ViewportId settings-scroll`, `surtitle-verify wait-gone -Session <session> -Id model-discovery-dismiss`, `surtitle-verify click -Session <session> -Name OpenAI`, `surtitle-verify wait -Session <session> -Id settings-apiKey`, and `surtitle-verify click -Session <session> -Name "Vertex AI"`.
- **Verify settings persistence.** Check `preferences.json` via the read-only probe. Run `surtitle-verify db -Session <session> -Out settings-persisted`. Output shows `"theme": "light"`, `"motionPreference": "reduce"`, `"locale": "en"`, and `"activeProvider": "vertex"`.
- **Export a ZIP backup.** Open **Data** -> **Export or restore**, select ZIP, and save to an absolute path inside the run directory. Run `surtitle-verify click -Session <session> -Id settings-tab-data`, `surtitle-verify click -Session <session> -Name "Export or restore"`, `surtitle-verify click -Session <session> -Id export-format-zip`, `surtitle-verify click -Session <session> -Id export-data`, and `surtitle-verify file-dialog -Session <session> -Save -Paths "<abs-zip>"`. `surtitle-verify wait -Session <session> -Id export-path-0 -Name "<abs-zip>"` succeeds and the file exists as a valid ZIP containing `learning.json`.
- **Restore from ZIP backup.** Switch to **Restore**, pick `<abs-zip>`, confirm, and close the transfer dialog. Run `surtitle-verify click -Session <session> -Name Restore`, `surtitle-verify click -Session <session> -Id choose-backup`, `surtitle-verify file-dialog -Session <session> -Paths "<abs-zip>"`, `surtitle-verify click -Session <session> -Id confirm-restore`, `surtitle-verify wait-gone -Session <session> -Id confirm-restore`, and `surtitle-verify click -Session <session> -Id close-transfer`. `surtitle-verify wait -Session <session> -Id "study-*" -Type Button -Enabled` proves the library refreshed in the same running process.
- **Full six-format transfer and restart suites.** To run all six export formats, ZIP audio inclusion checks, and restart persistence end to end, run `pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Scenario 40-settings`.
- **Proof.** Capture the settings and transfer states (`snapshot -Name settings-appearance`, `snapshot -Name transfer-exported`, and `db -Out settings-persisted`).

## Gotchas

- On the AI settings tab, the fixed footer can cover `model-discovery-dismiss`. Always pass `-ViewportId settings-scroll` so the driver scrolls the panel until the button's hit center is uncovered.
- Settings edits autosave after a 500 ms debounce or on focus loss. Wait for the UI confirmation or inspect `preferences.json` after a restart rather than asserting immediately after a keystroke.
- Backups never include credentials, AI approvals, AI usage history, or external tool selections. Do not expect a restored ZIP to populate `data-v1/ai-usage.sqlite`.
