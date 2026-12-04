# AI transcription and text requests

AI transcription and text requests let a learner prepare local audio offline, inspect the target model and maximum send count before approving any paid send, view received subtitles or text suggestions, and acknowledge unknown outcomes after an interrupted send without triggering automatic retries.

## Sub-features

- `ai-prepare-local` prepares 16 kHz audio and Silero VAD chunks offline while leaving the paused playhead at zero and sending zero network requests.
- `ai-approve-transcribe` requires explicit confirmation of the quote before dispatching one offline mock transcription and applying received subtitles.
- `ai-text-requests` approves and receives translation, phrase explanation, and vocabulary suggestions, then saves a suggestion to notebook candidates.
- `ai-unknown-recovery` records an interrupted in-flight send as an unknown outcome across restart and persists explicit acknowledgement without resending.

## How to get to it (user POV)

- In **Study** on a media item without subtitles, choose **Transcribe with AI** (`empty-ai-transcription`) or open the **Transcription** rail tab (`study-rail-transcription`).
- In **Study** with subtitles present, open **Subtitle actions** (`Subtitle actions` button) then **Meaning and phrases**, and choose **Translate** or **Explain this phrase**.
- In **Study**, open the **Suggestions** rail tab (`study-rail-suggestions`) and choose **Request suggestions**.
- Open the **Activity** drawer (`nav-activity`) from the top navigation bar to inspect in-flight jobs or acknowledge unknown outcomes.

## Driving it with surtitle-verify

Preconditions:

- `surtitle-verify doctor` reports `"healthy": true`.
- An isolated instance was started with `-AiScenario success -GenerateVideo` and `<video>` was registered with no subtitles imported yet.
- `surtitle-verify db -Session <session>` reports `"aiJobsApproved": 0` and `"aiAttemptsDispatched": 0`.

- **Prepare local audio without sending.** Open transcription from the empty transcript panel. Run `surtitle-verify click -Session <session> -Id empty-ai-transcription`, then `surtitle-verify wait -Session <session> -Id ai-request-heading`, `surtitle-verify wait -Session <session> -Id ai-mock-notice -Name "Test AI · no external sends"`, and `surtitle-verify wait -Session <session> -Id ai-request-material -Name "*00:00:12*" -LikeName -Seconds 180`. `surtitle-verify db -Session <session>` still reports `"aiJobsApproved": 0` and `"aiAttemptsDispatched": 0`.
- **Inspect quote boundaries.** Verify the target media, mock model, and send cap before approval. Run `surtitle-verify wait -Session <session> -Id ai-request-destination -Name "*gemini-offline-fixture*" -LikeName` and `surtitle-verify wait -Session <session> -Id ai-request-limit -Name "*3*" -LikeName`.
- **Approve transcription and verify subtitles.** Approve the quote and open results. Run `surtitle-verify click -Session <session> -Id approve-ai-quote`, `surtitle-verify wait -Session <session> -Id ai-stage-results -Enabled -Seconds 90`, and `surtitle-verify click -Session <session> -Id ai-stage-results`. `surtitle-verify wait -Session <session> -Id "ai-transcript-*-text" -Name "Mock subtitle 1."` and `surtitle-verify wait -Session <session> -Id adopt-transcript-review -Name "Applied to subtitles"` succeed, and `db` reports `"aiJobsApproved": 1` and `"aiAttemptsDispatched": 1`.
- **Approve text AI requests.** Switch to `study-rail-transcript`, open `Subtitle actions` and `Meaning and phrases`, and run **Translate** (`Translate` button -> `approve-ai-quote` -> `ai-stage-results`), **Explain this phrase**, and **Request suggestions** (`study-rail-suggestions` -> `Request suggestions`). Each approved step increments `aiJobsApproved` and `aiAttemptsDispatched` by one, and choosing `Save to candidates` turns the button into `Saved to candidates`.
- **Interrupted send and unknown-outcome recovery.** Run the dedicated crash-and-restart fault suite with `pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Scenario faults`. It starts with `SURTITLE_E2E_AI_SCENARIO=hold-response`, kills the owned process only after `dispatched_at_ms IS NOT NULL`, restarts, verifies `Unknown outcome` in `nav-activity`, clicks `Acknowledge outcome`, restarts again, and asserts send count stays `1`.
- **Proof.** Capture the pre-approval quote (`snapshot -Name ai-quote-before-approval`, `db -Out ai-quote-before-approval`) and post-approval result (`snapshot -Name ai-transcribed`, `db -Out ai-transcribed`).

## Gotchas

- Never run AI verification without `SURTITLE_E2E_AI_SCENARIO`. An unconfigured build without the offline fixture cannot mock provider calls.
- If `Refresh request` appears during audio preparation, local FFmpeg or Silero VAD failed; inspect `doctor` output before retrying.
- Acknowledging an unknown outcome (`Acknowledge outcome`) is record-only. It must never increment `aiAttemptsDispatched` or auto-approve another send.
- When the window is narrow, the **Watch** tab hides the transcript rail; click `study-rail-transcript` or `study-rail-transcription` to bring the target panel into view.
