# Verify Vertex AI with your credentials

Use Windows 11 x64. The application and development CLI share [approval and usage rules](ai.md). Local preparation sends no generation request; execution requires explicit approval. The CLI uses a separate validation data directory and is not bundled with the application.

## Google Cloud setup

Use a billing-enabled test project with the Vertex AI API enabled and an appropriately authorized service account, such as Vertex AI User for the model project. Check organization restrictions and the current model/location availability. See Google's [getting-started guide](https://docs.cloud.google.com/gemini-enterprise-agent-platform/models/start) and [access control](https://docs.cloud.google.com/gemini-enterprise-agent-platform/models/access-control).

Keep the JSON key outside the repository, container, chat, and public CI. Import it through the native file dialog or CLI. Rust stores a Windows DPAPI-protected copy; the UI never receives key contents. See [Google's key instructions](https://docs.cloud.google.com/iam/docs/keys-create-delete).

## Application workflow

Launch an installed build or follow the [native runtime guide](native-runtime.md). In Settings, import the key, check the project/location, select exact models and check their generation settings. Use a short source for the first approved request.

[AI behavior](ai.md) describes preparation, approval, progressive subtitles, reported usage and transcription retries. For local correction or reuse without another provider request, see [saved responses and local recovery](ai.md#saved-responses-and-local-recovery) and [earlier draft bookmarks](ai.md#earlier-draft-bookmarks).

The validation CLI below uses one request per job and does not opt into the application's automatic transcription HTTP 429 retries. Schema validation and settled usage do not establish generated-text quality; review the result against its source.

## Build and initialize the CLI

Run from the repository root. Select a new validation directory rather than normal application data.

```powershell
cargo build -p surtitle-ai-validation --locked
$validator = Join-Path (Get-Location) 'work\target\debug\surtitle-ai-validation.exe'
$validationRoot = Join-Path (Get-Location) 'work\vertex-validation-v1'
New-Item -ItemType Directory -Path (Split-Path $validationRoot) -Force | Out-Null
& $validator init --data-root $validationRoot
& $validator import-key --data-root $validationRoot --key-file 'C:\Keys\surtitle-validation.json'
$credentialId = 'COPY_THE_RETURNED_CREDENTIAL_ID'
& $validator check-key --data-root $validationRoot --credential-id $credentialId
```

The initialized root stores its validation marker and AI history. Choose a fresh directory for the version-one validation store. The model inventory command performs OAuth and metadata requests.

```powershell
& $validator list-models --data-root $validationRoot --credential-id $credentialId --location global
```

## Prepare one text request

Every prepare command requires the exact model ID, location, and output cap. Replace the model placeholder and use thinking settings supported by that model. For explanation or translation, substitute the corresponding example task JSON and a different case ID.

```powershell
& $validator prepare --data-root $validationRoot --credential-id $credentialId `
  --case-id quick-vocabulary --task-file (Join-Path (Get-Location) 'docs\examples\vertex-vocabulary.json') `
  --model-id EXPLICIT_MODEL_ID --location global --max-output-tokens 4096 --thinking-level LOW
```

Inspect `requestScope` in the JSON output. It identifies the prepared job by `id` and `digest` and supplies the approval deadline in `expiresAtMs`. Review the source, model settings, request count and audio duration before running.

## Approve and run

Copy the job ID and digest after reviewing the prepared request.

```powershell
$jobId = 'REVIEWED_JOB_ID'
$digest = 'REVIEWED_DIGEST'
& $validator show --data-root $validationRoot --job-id $jobId
& $validator run --data-root $validationRoot --job-id $jobId --digest $digest `
  --acknowledge-unqualified --approve-send
```

The run command requires explicit consent to send and acknowledgement that generated content requires review. A validation job sends once and retains bounded evidence. Valid usage is recorded even if the output fails content checks. A complete, valid result without usage metadata is saved with `usageState` set to `unreported`. A timeout or disconnected response remains unknown.

To retry, inspect and acknowledge the specific unknown attempt if applicable, refresh the scope, then review and explicitly run with the retry flag. Acknowledgement alone sends nothing.

```powershell
& $validator acknowledge-unknown --data-root $validationRoot --attempt-id 'REVIEWED_ATTEMPT_ID'
& $validator refresh-scope --data-root $validationRoot --job-id $jobId
```

The default validation scope permits at most 120 attempts and 90 minutes of audio per root. For a separate campaign, run `campaign-prepare --data-root ABS_DIR --jobs-file ABS_JSON` with a JSON object containing `label`, `jobIds` and `expiresAtMs`. Review the returned `campaign` and `approvalTemplate`, then pass the reviewed template to `campaign-approve` with `--approval-file` and `--campaign-id`. Each send still requires `run` with its job digest, campaign ID and campaign digest. Request and audio limits persist across restarts.

## Prepare a short audio request

Use audio you have permission to send to the provider. Begin with a clearly spoken 10–15-second sample. The CLI measures a complete mono 16 kHz PCM16 WAV and requires an explicit maximum from 1 to 240 seconds.

```powershell
ffmpeg -nostdin -hide_banner -n -ss 0 -i 'C:\Media\owned-speech.mp4' `
  -t 15 -vn -ar 16000 -ac 1 -c:a pcm_s16le (Join-Path $validationRoot 'speech-15s.wav')
& $validator prepare --data-root $validationRoot --credential-id $credentialId `
  --case-id speech-en-01 --audio-file (Join-Path $validationRoot 'speech-15s.wav') `
  --adapter transcribe --language en --max-audio-seconds 15 `
  --model-id EXPLICIT_TRANSCRIBE_MODEL_ID --location global --max-output-tokens 4096
```

Replace the model placeholder and review the audio, hash, location, measured duration and output limit before approval. Each job contains one request. Failures never trigger automatic model switching.

## Preserve and inspect evidence

```powershell
& $validator report --data-root $validationRoot --output (Join-Path $validationRoot 'report-001.json')
```

Reports refuse to overwrite existing files; use a fresh filename. Reports include reported usage, attempt outcomes, timestamps, parsed output, and bounded non-thought generated text/word timing. They exclude credentials, tokens, thought text, and arbitrary provider diagnostics. Generated text may contain the supplied material, so review it before sharing.

Use the application for subtitle playback and export.

The offline review-audio command verifies prepared WAVs and a saved report, then runs the same rebasing/stitching engine as the application. It requires no data root, key, or network:

```powershell
& $validator review-audio --review-manifest 'C:\Evaluation\review-manifest.json' `
  --results 'C:\Evaluation\report.json' --output 'C:\Evaluation\stitched-review.json'
```

See the [test guide](testing.md) for offline regressions and native integration checks. These tests verify application behavior; generated text and timing still require review against the source audio.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| Key import/decryption failure | JSON format, file presence, original Windows user; never fall back to plaintext |
| Authentication failure / 401 | Key/service-account status and system clock |
| 403 | Relevant API, billing/project permissions, organization restrictions; metadata permissions can differ from generation |
| 404 / unsupported model | Exact model ID, location, project availability, and Preview terms |
| Unsupported thinking or adapter | Explicit settings against the selected model's contract; prepare a new reviewed configuration |
| 429 during transcription | Inspect the displayed wait/retry count; after exhaustion or a server wait over five minutes, review the remaining work. Older unknown outcomes require acknowledgement before new approval. |
| Other server error / disconnect | Stop and inspect the recorded attempt before separately approving any retry |
| Invalid word timestamps | Use retained Audio range text; synchronized captions require valid anchors, and a separate retry remains explicit |
| Corrupt or incomplete content | Inspect retained evidence and source audio; settled usage does not make a malformed response usable |
