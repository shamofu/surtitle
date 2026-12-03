# Application test guide

Product checks are organized across four test layers, all using authored fixtures and disposable data with zero paid provider requests during ordinary runs:

- **Unit & Store (`surtitle-core`, `surtitle-tools`)**: Subtitle parsing and `clean_cue_text` inline markup cleanup, sentence grouping, FSRS scheduling (`preview_review_intervals`, `rate_card_with_receipt`, and `undo_review` generation/CAS undo), portable archive validation and byte limits, and bounded external-tool process execution.
- **Offline AI & Fault Replay (`surtitle-ai`, `surtitle`)**: Approval, claim, dispatch, accounting, settlement, and transcript publication against real SQLite databases and offline HTTP transport. Covers whole-file audio preparation (`25,000,000`-byte OpenAI upload and `24`-hour bounds; Vertex `15`-minute / `30,240`-second duration and `20,000,000`-byte JSON transport bounds; `2`-second sustained low-speech intervals with `250 ms` inward guards, unequal compression, measured backtracking, forced-cut review, and exact PCM coverage), transactional v2→v3 migration, legacy plan/hash/profile compatibility, separate service caps and unknown-outcome holds, global dispatch serialization, quota exhaustion, token/duration settlement, provider switching, obsolete preparation rejection, delayed roundtrip responses, and source/audio tampering. Live Vertex or OpenAI verification requires separate approval of the exact input and spending limit; see the [Vertex verification guide](vertex-verification.md) for the live CLI.
- **GPUI Fake-Platform UI, Motion & Keyboard (`surtitle`)**: Actual GPUI views and services driven on GPUI's fake platform (`ui/tests/`), verifying `ja`/`en` layout stability, wheel input, page/companion motion, Study and Review keyboard shortcuts, windowed/fullscreen `Esc` focus return and IME `marked_text_range` preservation, transcript drag-selection preservation, `SourceForm` audio preview and quick phrase fill, Review interval previews, undo, scope filtering, autoplay, and control semantics. These checks do not establish native D3D11/DirectComposition rendering, real Windows IME, measured audio output, multi-DPI transitions, or live transcription accuracy.
- **Explicit Real-Media & Native DLL Suites (`#[ignore]`)**: FFmpeg/ffprobe extraction and split checks, real-media `360`-second / `900`-second FLAC encoding fixtures, Windows `libmpv` / Silero ORT / D3D11 composition tests, and hidden-HWND `study_wheel::applied` tests.

## State and UI verification boundaries

| Contract | Implementation evidence |
| --- | --- |
| Subtitle markup cleanup and FSRS preview/undo | [subtitles.rs](../crates/core/src/subtitles.rs) covers ASS, ruby, formatting/karaoke tags, and HTML entity decoding while preserving plain `&`/`<`; [cards.rs](../crates/core/src/store/cards.rs) verifies `preview_review_intervals` parity with `rate_card_with_receipt` and `undo_review` generation/CAS invariants while retaining text edits |
| Claim, dispatch, evidence, holds, retry and recovery | [dispatch.rs](../crates/ai/src/ledger/dispatch.rs), [vertex.rs](../crates/ai/src/vertex.rs), and offline worker/SQLite ledger tests |
| Boundary replay across authorization, retry, unknown holds and provider isolation | [model_boundary_replay.rs](../crates/ai/src/vertex/fault_tests/model_boundary_replay.rs) (actual worker plus SQLite, cancellation, durable evidence with failed settlement, 429/unknown holds through reapproval, stale completion and raw recovery settlement) |
| Manual edits and publication ownership | [transcript_publication_order_tests.rs](../crates/core/src/store/transcript_publication_order_tests.rs): 1,260 real Store histories, two jobs/three initial cues, precise/source-block intervals, disjoint/touching/overlap/containment, edits/deletes/moves, partial/duplicate results, restart and detachment |
| Change epochs and delayed reads | [ui/session.rs](../crates/desktop/src/ui/session.rs) validates before/after change checkpoints and retries snapshots invalidated during a read; [ui/tests.rs](../crates/desktop/src/ui/tests.rs) drives actual GPUI components through delayed autosave, navigation and combined flush/drain boundaries on the fake platform |
| Stable controls, shortcuts, and wheel input | [UI component tests](../crates/desktop/src/ui/tests) (including [keyboard.rs](../crates/desktop/src/ui/tests/keyboard.rs), [language_ux.rs](../crates/desktop/src/ui/tests/language_ux.rs), [study_fullscreen.rs](../crates/desktop/src/ui/tests/study_fullscreen.rs), [card_dialog.rs](../crates/desktop/src/ui/tests/card_dialog.rs), [layout_stability.rs](../crates/desktop/src/ui/tests/layout_stability.rs), [form_stability.rs](../crates/desktop/src/ui/tests/form_stability.rs), and [study_wheel.rs](../crates/desktop/src/ui/tests/study_wheel.rs)) address `ja`/`en` control bounds, `page_shortcut` gating, fullscreen/windowed `Esc` focus return, IME `marked_text_range` preservation, Study/Review shortcuts, transcript drag-selection preservation, `SourceForm` audio preview and quick phrase fill, Review scope filtering and autoplay, and wheel controls (with Windows libmpv cases in ignored `study_wheel::applied`) |
| Raw input, persistence and restore | [controller/editing.rs](../crates/desktop/src/controller/editing.rs) and its tests cover late commit/refresh responses, newer raw input and restore invalidation; [editor lifecycle tests](../crates/desktop/src/ui/editors/tests.rs) and [source editor worker/tests](../crates/desktop/src/ui/source_editors/worker.rs) cover generation changes, in-flight drain, immediate close during load, newer-input flush and exact saved-draft reopening |

## Routine checks

Install Rust from [rust-toolchain.toml](../rust-toolchain.toml), `cargo-nextest`, and `cargo-deny`, then run from the repository root (`.cargo/config.toml` directs Cargo output to `work/target`). Because [Cargo.toml](../Cargo.toml) limits `default-members` to `crates/core`, `crates/tools`, and `crates/ai`, pass `--workspace` or `-p` to include `surtitle` (`crates/desktop`) and `surtitle-ai-validation`, and test excluded patch crates explicitly:

```sh
cargo build --locked --package surtitle
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo nextest run --workspace --all-features --locked --profile ci --no-tests fail
cargo nextest run -p surtitle-ai --no-default-features --locked --profile ci-no-default --no-tests fail
cargo test --workspace --all-features --locked --doc
cargo test -p surtitle-ai --no-default-features --locked --doc
cargo deny check licenses bans sources
```

Verify the production dependency graph (`surtitle --no-default-features`) excludes browser runtimes and development-only features (`development-validation`, `e2e-fixtures`, `e2e-test`, `test-support`) using `cargo tree --locked --package surtitle --no-default-features --edges normal,build --prefix none --format "{p}|{f}"` (automated in CI and [package.ps1](../native/windows/package.ps1)).

Before publishing platform-dependent Rust changes, run the build, workspace tests and strict Clippy on both Windows and Linux; the [Dev Container](../.devcontainer/README.md) provides the Linux environment. On Windows, also run `cargo test -p gpui-pre-windows --lib --locked` (the Windows backend is excluded from workspace membership).

### Subtitle parser fuzzing

On Linux x86-64, use the `cargo-fuzz` version from the [fuzz workflow](../.github/workflows/fuzz.yml). In the Dev Container, set `RUSTUP_HOME="$PWD/work/rustup-fuzz"` from the repository root and add `$CARGO_HOME/bin` to `PATH` before installing it. Run from the repository root:

```sh
cd fuzz
mkdir -p ../work/test-results/fuzz/corpus
cargo fuzz-subtitles
```

The fuzz directory selects its pinned Rust nightly. The target uses the workspace lockfile and starts with Japanese SRT and WebVTT seeds. Each run spends 60 seconds checking parsing, positive cue durations, and start-time order. Local runs keep generated inputs and failure artifacts under `work/test-results/fuzz/`.

## Isolated native development checks

Fixture-enabled development builds (`cargo build -p surtitle --features e2e-test --locked`) require an explicit absolute `SURTITLE_E2E_DATA_DIR` and refuse startup without it. Never point a fixture build or `cargo run -p surtitle-core --example seed_fixture` at normal `%LOCALAPPDATA%\app.surtitle.desktop` learning data.

### Windows desktop operation tests

On an interactive Windows desktop, stage the runtime and model with `pwsh native/windows/native-prepare.ps1 -WithDevModel`. Set `SURTITLE_TEST_FFMPEG` to the absolute path of an FFmpeg executable with ffprobe alongside it, then run:

```powershell
pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1
```

This is the Windows CI desktop test. It opens the Windows file dialog, registers a generated video, checks the playhead stays at zero through audio preparation, approves a simulated provider request and uses the returned subtitles. It also exercises learning, settings, media management, data transfer and recovery after an interrupted send. Use `-Scenario core` for the first registration and transcription flow, `-Scenario multi` for multi-file selection or `-Scenario faults` for interruption and restart. For a local machine with a Japanese input method, `-JapaneseIme` exercises live preedit and Escape in the card editor. Use `-ResourceDir` to exercise an independently prepared candidate runtime. Each run writes disposable profiles under `work/ui-e2e` and diagnostic evidence under `work/test-results/ui-e2e`.

Use `-Scenario 10-learning` to run registration, transcription, card creation and review. Inspect `candidate-before-save.png` for the fixture's client area immediately before saving. The driver first tries Windows Graphics Capture on the fixture window, then tries PrintWindow if needed. Each attempt has a 10-second limit. A passing scenario requires a nonuniform image.

`candidate-before-save.json` records the capture method, window responsiveness, save-button lookup and invocation stage. When UI Automation finds the button, subtract `clientOrigin` from its screen coordinates to locate it in the PNG. The JSON also records the hit target before invocation. If saving fails, `candidate-save-state.json` records counts of remaining candidates, saved cards and cards with audio clips. See `failure.json` for the original exception and `scenarios.json` for the scenarios that ran.

For hands-on testing, use that build with a fresh absolute `SURTITLE_E2E_DATA_DIR` and `SURTITLE_E2E_AI_SCENARIO=success`. The app sets up test models for Vertex AI and OpenAI. Other scenarios are `missing-usage`, `rate-limited-once`, `unknown-outcome`, `hold-response` and `partial-failure` (requires multiple requests). Local audio preparation and approval use the normal application flow. Provider responses and the model catalogue come from the fixture transport.

To run the complete candidate and review flow with a real local FFmpeg/ffprobe pair, set `SURTITLE_TEST_FFMPEG` to the FFmpeg executable and run `cargo test -p surtitle --locked --features e2e-test notebook_flow -- --ignored`. It exercises mouse and keyboard input in actual GPUI components on the test platform and creates the three card clips in a disposable profile.

Fake-platform tests exercise current-only tab and card mounting, preserved drafts, IME marked ranges, stable control geometry, animated panel widths and reduced-motion settling. The native-view tests check ordered paint, clipping and cached replay at fractional fake DPI. The Windows renderer checks transparency and overlaid pixels with both ClearView and its overwrite fallback. A native HWND regression checks the opaque backing after a child moves or resizes. The Windows UI Automation scenarios query the live accessibility tree for active companion controls and concealed or revealed review answers. Dialog regressions cover guarded close, deferred handoff and the first submitted frame.

The Windows backend's `composition_video_tests` uses an isolated inactive window and Desktop Duplication, copying only its owned client crop to CPU memory. A deliberately split submission must first produce a detectable video/UI marker mismatch; shared production submissions then exercise reversals and check marker alignment, aspect, clipping and black backing in acquired compositor frames. A separate GPU test covers published ownership through detach, lease invalidation and target retirement. The ignored desktop `composition_tests` require `SURTITLE_RESOURCE_DIR` with a prepared DLL and local D3D11 support.

To repeat the end-to-end pixel measurement on an interactive Windows desktop, build `cargo build -p surtitle --example native_host --features e2e-test --locked`. Set `SURTITLE_NATIVE_HOST` to the absolute example path and set `SURTITLE_RESOURCE_DIR` and `SURTITLE_TEST_FFMPEG` to the prepared resources and local FFmpeg executable. For hardware acceptance set `SURTITLE_E2E_REAL_RENDERER=1`. Set `SURTITLE_TEST_MOVE_MONITOR=1` with two attached outputs to move the live host and record each output’s DPI and decoded green sample. Run `cargo nextest run -p gpui-pre-windows --lib --locked --profile required --run-ignored only --ignore-default-filter --no-tests fail -E 'test(native_host_player_keeps_video_and_ui_markers_together)'`. The host opens only a generated centerline clip. The observer requires a detectable 30-physical-pixel positive control followed by at least 24 real captures at six or more positions, each aligned within one physical pixel. A missing capture or an empty test selection leaves the check unverified.

## Explicit Rust integration suites

Real-media and native DLL tests are marked `#[ignore]` and run explicitly when external prerequisites are present:

- **FFmpeg integration tests**: Set `SURTITLE_TEST_FFMPEG` to an absolute `ffmpeg` executable paired with `ffprobe` in the same directory:
  - `surtitle` (`--features e2e-test`): `application::media_tools::card_audio::tests::installed_ffmpeg_preserves_native_rate_wav_tail_without_padding` and `installed_ffmpeg_preserves_source_clock_and_cleans_failed_outputs`
  - `surtitle-tools`: `command::tests::multitrack_extraction_preserves_selected_stream`
  - `surtitle-ai` (`--no-default-features`): `prepare::encoding::file_tests::openai_file_real_encoding_splits_only_oversized_files_and_preserves_pcm`
- **Windows native DLL & D3D11 tests** (require `pwsh -File native/windows/native-prepare.ps1 -WithDevModel` and `SURTITLE_RESOURCE_DIR` pointing to `work/resources`):
  - `surtitle` (`--features e2e-test`): `player::subtitle_tests::real_mpv_load_restores_position_and_maps_audio_stream`, `player::native::composition_tests::*`, `application::transfer::restore_tests::real_mpv_restore_reconciles_resume_audio_subtitles_and_stale_ticks`, and `ui::tests::study_wheel::applied::*`
  - `surtitle-ai` (`--no-default-features`, plus `SURTITLE_TEST_FFMPEG`): `prepare::tests::real_silero_and_ffmpeg_preserve_selection_time` and `prepare::tests::real_preparation_failures_remove_receipts_and_temporary_files`
  - Optional speech test (`prepare::spoken_pause_test::real_spoken_audio_and_interior_pause_require_only_local_warning_review`): also requires `SURTITLE_SPOKEN_FIXTURES` containing LibriSpeech test-clean `1089-134686-0001.wav` and `1089-134686-0003.wav`.

Run individual suites with `cargo nextest run ... --profile required --run-ignored only --ignore-default-filter --no-tests fail -E '...'` (matching [.github/workflows/ci.yml](../.github/workflows/ci.yml)). Nextest JUnit outputs live under `work/test-results/nextest/`, and generated test/packaging outputs stay under ignored `work/`. See [fixed AI responses](../crates/ai/tests/fixtures/README.md) for offline fixture maintenance.
