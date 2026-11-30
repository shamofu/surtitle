# AI, audio preparation, and provider usage

Rust services own credentials, immutable requests, usage accounting and transcript review. UI-facing methods never return saved API keys, service-account JSON or access tokens. Generated content is labeled for comparison with the source. [Vertex setup](vertex-verification.md) covers Vertex application and development CLI configuration.

## Selecting a service and OpenAI setup

Settings selects **Vertex AI** or **OpenAI API** for new transcription, translation, explanation and vocabulary jobs. Vertex AI is the initial selection. Switching retains both profiles and refreshes prepared requests; approved jobs, retries and saved results keep their original service. Each prepared request and history entry names that service.

For OpenAI, register an API key in Settings. Rust encrypts it with Windows DPAPI; the password input clears after saving. Keys can be replaced or removed, cannot be read back, and are excluded from settings files, logs and learning backups. Changing the same service's credential stops its later sends; changing the other service does not.

OpenAI text models start unset. Fetch model IDs or enter an ID for each purpose; availability in the inventory does not prove Structured Outputs support. The transcription setup candidate is `gpt-transcribe`. Text requests use Responses with strict Structured Outputs and `store: false`. Streaming previews cannot be applied until the complete response passes existing content and source-reference checks.

OpenAI uploads prepared FLAC files to `/v1/audio/transcriptions`. The whole selected range is sent as one file when it fits the upload limit; progress advances after each request. Untimed text is divided into individually selectable reading passages. Each keeps the submitted audio range as its source. Only passages with confirmed or authored timing appear in synchronized captions and SRT/VTT. Local evidence reanalysis and result application require no additional API request. See the [transcription specification](https://developers.openai.com/api/docs/guides/transcription).

`gpt-transcribe` requests send a selected language through `languages[]` and omit the hint for automatic language detection, freezing that format in the plan.

An audio plan can explicitly freeze OpenAI's server chunking option or recording-context prompt; ordinary jobs omit both. Requests retain their saved presence, absence and exact prompt after restart; changing these options requires preparing a new request. A prompt or server option does not prove complete recognition or replace local sample coverage checks.

When OpenAI reports an exhausted account quota, the job stops. Inspect the attempt and review a fresh approval before retrying.

## Model selection

Each service has separate model preferences for transcription, vocabulary, explanations and translation. Vertex's **Set up recommended Gemini 4 combination** assigns `gemini-3.5-transcribe` to transcription, `gemini-4-hydrogen` (`LOW` thinking) to translation, `gemini-4-neon` (`MEDIUM` thinking) to vocabulary extraction, and `gemini-4-argon` (`HIGH` thinking) to explanations; replacing existing settings requires explicit selection. Vertex quick-select presets also include `gemini-4-carbon`. Gemini 4 models support `thinkingLevel` (`LOW`, `MEDIUM`, `HIGH`, `XHIGH`) and reject `MINIMAL` and `thinkingBudget` during request preparation. Publisher suggestions and manually entered Gemini IDs do not prove project access. Provider, model, location and credential changes invalidate pending suggestions and prepared requests, including switching away and back.

A prepared request freezes the model, location, output limit, thinking/response settings, credential identity, source and request bodies. Changes to these inputs require fresh preparation and review. New model settings use the recommended output limit for the model and transport. Vertex Transcribe uses 32,768 tokens. Supported Gemini 4 streaming calls use 65,536, and non-streaming Argon and Carbon use 32,768. Other model IDs use a 16,384-token fallback. Switching to a numeric override freezes that value, including numbers saved by earlier versions. “Model recommended” restores automatic selection. Truncated responses remain ineligible for automatic publication. Existing approved jobs retain their original response and failure policies. Running jobs never switch models automatically.

**How to create subtitles** selects the transcription mode. The standard Transcribe path (`gemini-3.5-transcribe`) makes one VERBATIM request with word timestamps per prepared chunk through `generateContent`. General Gemini audio jobs (`gemini-4-*`) automatically default to subtitle mode and generate timed cues through `streamGenerateContent`. Unsupported combinations fail visibly. Timing failure or VAD disagreement never starts a second paid request or model fallback.

## Application workflow

Open the transcription action for the whole recording or a selected range. Preparation verifies the source, prepares or reuses compatible FLAC blocks locally, and shows processed audio time and completed blocks. Ranges expand to include the complete subtitles they intersect. Text preparation freezes the selected material and model settings. Neither preparation path starts generation.

Before sending, review the service, model, selected material, prepared blocks, supported output limits and maximum sends including approved retries. Review the actual submitted audio duration where applicable. Changes to the source or settings require fresh review. Acknowledgement of an earlier unknown attempt and consent to send the newly reviewed request are separate actions.

Study and Activity follow a job through the queue, execution and local application. Received subtitles appear in the ordinary list while later blocks run. Resume prepares a new approval for remaining work. Retrying local application reuses received results. Both the media history and Activity can reopen the job.

## Runtime progress and independent text batches

Study and Activity show live progress, structured runtime logs and history. Vocabulary, explanation, translation and general Gemini audio jobs stream SSE updates: reasoning/thought chunks emit only a privacy-preserving thinking status without storing or displaying thought text, while non-thought JSON answer fields are incrementally projected into readable provisional previews; provisional text cannot be saved or applied. Transcribe's synchronous API progresses by completed chunk, without token streaming or automatic Transcribe Live substitution. Opening or closing a view never restarts a request.

Progress stays in existing panels without opening them or covering/resizing playback. History persists separately from learning backups; provisional text stays in memory. Missed UI updates can recover without accepting an old attempt's output.

Choosing a reading passage targets its own subtitle ID, including when several passages share the same audio range. Text jobs split selected usable subtitles into context-aware blocks along sentence and pause boundaries bounded by cue count, character length, and estimated token budget (focusing broad explanation ranges around the matching sentence unit and attaching bounded surrounding context without context IDs). Request bodies map target subtitles to short per-block IDs (`S1`, `S2`, …) and map them back to original cue IDs during validation; vocabulary extraction deduplicates citations, trims to the block item cap, and preserves valid items when individual items in a batch fail validation. Vocabulary, explanation and translation jobs can continue untouched batches after a fully received, usage-settled output rejection (`SkipRejected`). They report succeeded/rejected counts and complete, partial or all-failed outcomes. Source changes, authentication or storage failures, ambiguous responses and cancellation still stop dispatch. Retrying failed batches requires a new approval. Successful results and reported usage remain available.

## Credentials and dispatch

1. A native file dialog supplies the service-account JSON path. Rust validates the credential and fixed OAuth endpoint and protects it with per-user Windows DPAPI; there is no plaintext fallback. Import takes effect immediately, while cancellation leaves the credential unchanged. The project ID is read-only; changing projects requires another key.
2. An exclusive data-directory lock prevents concurrent application processes. Startup records interrupted dispatches as unknown outcomes and revokes stale execution approval. Remaining work needs renewed approval after restart.
3. The prepared scope binds immutable inputs and request templates. Preparing identical inputs reuses a matching `prepared` job. After that job finishes or is cancelled, the same range can be prepared again. The scope stays open for approval for 30 minutes. Work approved within this window can finish later.
4. SQLite claims each request in the single shared dispatch lane. Authentication and the final dispatch checks revalidate the approval, source, request digest, cancellation and retry scope. The worker then records the start of dispatch before handing the request to transport.
5. A valid response is saved and settled once. Pause and cancel stop later requests. Completed requests cannot be resent.
6. Timeouts, interrupted connections, 3xx/5xx, malformed usage reports and incomplete response bodies stop the job with an unknown outcome. Definitive pre-generation HTTP client rejections (`400`, `401`, `403`, `404`, `409`, `422`) move the job to review without blocking the provider. Acknowledgement records that an unknown outcome was reviewed. A subsequent send requires separate approval.

The native scheduler shares a single HTTP lane between both services and between interactive and bulk work. A known in-flight request queues other work; an unknown outcome blocks only its own service. Waiting for pacing releases the lane, but never bypasses approval or accounting checks.

Production transport uses fixed Google or OpenAI HTTPS endpoints, bounded responses, no redirects and no hidden transport retries. Approved jobs perform the bounded transient HTTP 429 retries below; the development validation CLI keeps single-attempt approval behavior.

### Rate limits and HTTP 429 retries

Approved jobs permit at most two automatic retries per request for HTTP 429: three sends total. They reuse the same prepared input and context, never resend completed requests, and recheck approval, source and limits before each send. Timeouts, disconnections, invalid usage and other HTTP errors are never automatically retried.

All ordinary AI tasks share a configurable minimum interval per service/project/model/location, initially 15 seconds (0–60 seconds in Settings). The first eligible request starts immediately. Consecutive 429 responses add independent congestion intervals of 20, 40 and 60 seconds. Pacing persists across reapproval and restart. The latest retry-backoff, cooldown or valid `Retry-After` deadline controls sending; server waits are never shortened. A wait longer than five minutes or a third 429 stops for review. Progress shows request ordinal, retry count and wait, with pause/cancel available. Restart needs fresh approval; UI countdowns do not dispatch requests.

Each rate-limited dispatch counts as a started send. Unacknowledged unknown attempts block fresh approval for their service. No retry changes the model or restores revoked approval.

## Provider usage

The local AI database records each started send, including rejected requests and HTTP 429 retries. Preparing input, waiting for the lane, or stopping before dispatch does not increment this count. A recorded start does not establish delivery. An interrupted dispatch remains unknown until reviewed.

Per-job and per-service histories sum the usage the provider reported. Valid token reports contribute input and output tokens, including reported reasoning tokens. Providers may report only audio duration. A complete, validated response with no usage metadata is saved once and completes that request. History counts it as a settled send with unreported usage. Reported zeros count toward the corresponding token or duration reports. In-flight and unknown outcomes do not count as settled sends with unreported usage. The submitted audio duration in the consent panel describes the input, independently of reported usage. Valid usage remains available when generated content is rejected or the result is deleted.

## Local audio preparation

Preparation downloads the pinned streaming Silero model on first use, verifies size and SHA-256, and uses bundled CPU ONNX Runtime. This sends no media to either provider. The selected FFmpeg/ffprobe pair is retained for the operation and verified before use.

FFmpeg decodes the selected stream/range once to mono 16 kHz PCM. Streaming VAD and bounded encoders produce exact FLAC ranges without memory growth proportional to recording length. Complete coverage is verified before a receipt; an early file is not a complete preparation or approval. Cancellation, source changes and errors stop owned processes and remove incomplete output; success removes temporary PCM.

OpenAI audio preparation encodes the entire selection first and measures the FLAC file. A file of at most 25,000,000 bytes remains one request, including recordings longer than four minutes. Oversized files use sustained low-speech-probability intervals of at least two seconds, with cuts at least 250 ms inside their edges. Candidates are sought across the available range near a size-based estimate, then encoded and measured; oversized candidates move back to earlier pauses. Only an actual file within the byte limit is accepted. If no sufficiently long pause fits, a forced cut within the limit remains marked for review. VAD indicates non-speech probability, not literal silence or a sentence boundary. No silence is removed and no overlapping context is added: submitted intervals cover the selected samples exactly once.

Vertex audio preparation follows the same whole-selection and sustained-pause policy. The selected transcription mode determines the duration bound: 15 minutes for [Vertex Transcribe with word timestamps](https://docs.cloud.google.com/gemini-enterprise-agent-platform/models/gemini/3-5-transcribe), or 30,240 seconds (about 8.4 hours) for supported [Gemini audio-understanding models](https://docs.cloud.google.com/gemini-enterprise-agent-platform/models/capabilities/audio-understanding) in subtitle mode. These are request bounds, not quality-based chunk targets. Model IDs remain user-selected; a custom model may impose stricter limits. If duration or measured size exceeds the bound, use a guarded sustained pause within both bounds, or a marked forced cut when none fits. There is no overlap or silence removal.

Vertex inline audio uses a conservative application transport ceiling of 20,000,000 bytes for the serialized JSON request, including Base64. Preparation reserves 64 KiB for JSON and derives the FLAC allowance from the remainder. Request preparation and dispatch both check the complete expanded body. This is an application limit, not a claimed universal Standard PayGo or Transcribe API file limit: the explicit [20 MB documentation](https://docs.cloud.google.com/gemini-enterprise-agent-platform/models/flex-paygo) concerns Flex PayGo. This application uses inline Standard PayGo transport.

OpenAI file transcription accepts no output-token setting. OpenAI selections are bounded to 24 hours by the application's usage-validation limit. Both services enforce a 300-second HTTP timeout; Vertex also enforces the configured output-token bound and rejects truncated results. Whole-file input does not guarantee complete recognition or sufficient output capacity. Boundary repair remains a separately approved request of at most 30 seconds.

Whole-file recognition can still omit or misrecognize speech, including repetitions. The application preserves the received text and evidence without filling gaps from guesses. Prepared requests show the actual submitted duration and approved sends, and no quality check starts an unapproved request.

Receipts bind source/stream identity, tools, VAD model, generated audio and the selected profile. The sustained-pause profiles are `openai_file_silence`, `vertex_transcribe_file_silence` and `vertex_audio_file_silence`. New requests require a current preparation profile. Receipts also record the service and AI configuration generation captured before preparation. A new request can reuse audio when the saved context matches the current settings and the selected mode accepts the profile. Changing these settings during preparation invalidates the result for approval. Approved jobs and explicit resumes retain their frozen audio and execution plan. Source, stream or byte changes still invalidate reuse.

## Transcript review and learning content

Text validity and word timing are independent. Usable word anchors produce timed cues. Text with missing or unreliable anchors is kept in reading order as individually selectable passages. Sentence and length boundaries also split long unpunctuated passages. Each untimed passage keeps the exact submitted interval including context. Neighboring verified timings can guide replay. These bounds identify source audio, not sentence/word timing. Source blocks support reading, translation, explanations and cards; synchronized captions, caption-group pause and SRT/VTT omit them. A card may use an explicit audio subrange of at most 180 seconds within the block.

Very long source blocks remain subject to the existing text limits: transcription text is bounded near 1 MiB, AI source requests to 100 KB, and editor/draft fields to 64 KiB. Accepting a long audio file does not remove these learning-action limits. Word alignment, if added separately, would locate supplied text in audio; it would not recover words omitted by recognition.

Only shared word anchors inside overlapping submissions are deduplicated; repetitions elsewhere remain. Conflicts choose a deterministic candidate while retaining alternatives in history. Missing responses remain pending; a valid empty response counts as received coverage without a no-speech confirmation. VAD observations remain inspectable, but neither suppress provider text nor block learning. Normal corrections use the subtitle editor; **Retranscribe** prepares a new request for review.

Quality-profile receipts retain exact boundary samples, kind and supporting pause through review. A forced boundary offers playback around the cut and an explicit review acknowledgement, even when requests have no overlap. It marks a possible split utterance, not a claim of silence, and never deletes the original response. Sample coordinates determine whether acoustic overlap exists; millisecond rounding alone cannot create a conflict or justify removing repeated text.

Preparing a request captures the current subtitle rows, and approval activates a device-local publication session. Subtitle changes and the session record commit together. Only unchanged rows in fully received coverage can be replaced; cues crossing an unreceived boundary stay whole. Text/translation edits, added or deleted rows and moved-cue intervals are protected from later results, which remain available in the session. A newer approved request claims its interval from an older job. The previous complete edition is saved once; job completion does not replace the whole list again.

Subtitle edits do not invalidate frozen audio or stop later audio requests. Source, track and language checks remain separate, and selections beyond the current media duration cannot publish. Restoring an edition or importing another subtitle source detaches automatic publication and stops remaining requests before dispatch. Learning restore clears publication authority. Reopening settled results or retrying local application never resends completed requests or changes saved cards.

Vocabulary/explanations validate cited IDs and selected text; dictionary forms preserve the lexeme and semantic roles, and A2/B1/C1 affects the frozen request. Translation rechecks text, timing, language and status before application; quoted instructions remain data and structured content is preserved. Cards retain source/translation snapshots and independent audio; alternative examples are labeled and later transcript/cache edits do not change saved sources.

## Saved responses and local recovery

Audio responses retain bounded, allowlisted evidence in the device-local AI database before settlement, bound to the immutable request and parser revision. Evidence includes usable non-thought text, timing/completion information and usage; it excludes credentials, authorization, thought text, tool calls and arbitrary diagnostics. Provider text is rendered as plain text. Oversized values are omitted whole, and malformed JSON retains only a fixed rejection state; incomplete evidence cannot be reparsed. Persistence failure prevents settlement and provider-derived publication. Settlement failure leaves evidence inspectable and the attempt unresolved.

**Transcription history** can locally reparse complete evidence and recover usable settled text, including source blocks. **Use saved results** explicitly applies an eligible complete result; opening history does not replace subtitles. In the result panel, choose **Reparse and compare** on an audio block to see the original and candidate row counts, read either full text and inspect word-timing diagnostics. Choose **Select this parser candidate**, then apply it to the material. Raw response JSON is available separately in the block details. Previously published results can be reviewed against the saved evidence. Replacement checks the source and current rows to protect subsequent edits. Reparse is idempotent for a parser revision and neither reads audio, uses credentials, sends HTTP nor changes original responses, approvals or usage. Invalid/incomplete candidates and unresolved attempts cannot supply a selected provider reparse result.

The advanced range editor permits manual recovery after pausing the old job and waiting for its in-flight request. Listen to the prepared audio, enter text with positive-width times within its submitted interval, and explicitly confirm no speech if deleting every row. Copied provider text still needs authored times; invalid anchors are never clamped, interpolated or relabeled as valid. Manual revisions remain separate from original evidence, survive later provider responses and reject stale or competing edits.

An unknown attempt permits local authored correction. Saving or applying a correction leaves the attempt open for separate review. Applying a complete older result requires a validated effective result or manual revision for every range and rechecks the source and current revision. VAD/boundary reviews are optional; a valid empty provider response needs no extra no-speech decision. Application uses the publication mechanism, records adoption and blocks further sending from that old job. Saved cards and original accounting remain unchanged.

Advanced boundary repair remains a separate request for at most 30 seconds of audio. The user reviews its scope before sending and can compare the result with the original. It never runs as an automatic fallback.

Activity lists prepared requests and unfinished inputs. Discarding a prepared request also removes its unused audio, including when its original editor has been closed. Deleting a saved result removes its response and makes it ineligible for recovery, reapproval and publication. A running request or an unacknowledged unknown outcome must be handled first. Shared audio stays available to its other jobs. Learning records, edited subtitle drafts and saved excerpts remain accessible from the media. Attempt-level accounting continues to record service, started sends, reported usage and unresolved outcomes after removal. Interrupted cleanup resumes at startup.

## Earlier draft bookmarks

Earlier excerpt bookmarks remain available through **Transcription history → Saved excerpts for this media**:

1. Select contiguous received cues, or open the original source block when timing or a response is unavailable.
2. Save a bookmark, edit its text and positive audio range within the source bounds, listen and explicitly confirm the excerpt. Editing text or time requires confirmation again.
3. Enter a term and meaning to save a card with independent text, audio and provenance. Optional explanation requests require separate preparation and approval; suggestions open a reviewable card form and never save automatically.

Confirmation records a local authored excerpt, not approval of the original timestamps or full track. Warnings remain visible, and untimed text retains only its submitted audio bounds. Replay is marked accepted only after native playback accepts it; the user still must listen and confirm. Caption-group pause is disabled during draft study so unrelated adopted cues do not stop replay.

Source identity/revisions are rechecked, including full hashes at confirmation, card extraction and cloud preparation/approval. Stale editors cannot authorize cards or requests. Editing an excerpt invalidates the prepared scope for that excerpt. Received output remains available if the source disappears. Bookmark editing, confirmation, card creation and export are local and leave API outcomes and usage unchanged.

Excerpt JSON identifies selected-range-only coverage. SRT/VTT requires current confirmed cues or authored timing and adds a uniquely named coverage receipt. Enclosing source-block bounds are not exported as synchronized cues, and missing ranges never acquire invented speech.

## Device-local AI storage

New profiles use the version-one schema in `data-v1/ai-usage.sqlite`. Startup leaves prior database files in place and opens only the new store. The new store records the immutable request scope, execution approval, dispatch history, reported usage and bounded evidence. Jobs, credentials and execution permissions cannot be restored from learning backups.

## Learning backups and operational state

Portable learning archives exclude operational AI state (paid jobs, approvals, provider evidence, usage history, publication sessions, and transcript-review operational state) and strip prior source bindings and confirmation authority from drafts and bookmarks. Restoring learning content clears device-local publication and operational review state without reviving job approval or publication authority; see [export and restore](data-transfer.md) for backup scope and restore behavior.

## Development verification

The application supports Vertex and OpenAI; local recognition models and alternate runtimes are not automatically substituted. The development-only [Vertex validation CLI](vertex-verification.md#build-and-initialize-the-cli) uses a separate data root, supports explicitly approved requests and offline saved-response review, and is excluded from application distribution. The [test guide](testing.md) covers offline regressions, isolated live evaluation, and real FFmpeg, libmpv and Silero checks. Ordinary CI sends no paid provider requests.
