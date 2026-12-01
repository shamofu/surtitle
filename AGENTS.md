# Repository instructions

## Repository simplicity

- Prefer standard Dev Containers and tool capabilities for startup, initialization, validation, and publishing. Add custom scripts only for necessary project-specific behavior that those tools do not provide.
- Keep shared container configuration compatible with developers choosing Docker or wslc. Select the backend locally and follow the explicit container-operation instructions for the current PC.
- Use a single authoritative definition for versions and dependency inputs. Reuse already acquired upstream sources instead of adding duplicate copies or unnecessary transfer steps.
- Test product behavior and meaningful build and distribution requirements. Avoid tests that merely restate implementation or configuration, and avoid independently judging the same test results twice.
- Before removing files or processes, check their current purpose and consumers. Preserve required functionality and update affected code, configuration, tests, and documentation together. Reducing file counts is not a goal in itself.

## Documentation

- Prefer updating existing documentation over creating new files.
- Create a new document only when it has a clear ongoing audience and purpose, or the user explicitly requests it.
- Keep maintained documentation concise, consistent with the implementation, and free of duplicated explanations. Focus on usage, maintenance, specifications, and the reasons for important decisions.
- By default, keep routine plans, progress updates, and completion reports in the chat or pull request rather than creating repository documents.
- Keep routine logs, screenshots, and validation reports out of version control; write them to ignored local directories or CI artifacts.
- Retain regression test inputs and expected results, necessary reproduction materials, corresponding sources, and license documents where they have a concrete ongoing purpose. Honor explicitly requested deliverables.

## Git operations

- Before creating any commit, tag, or pull request, present its proposed content as a draft and obtain the user's explicit approval for that specific creation. Repeat this for every creation; approval for an earlier creation does not carry over.
- Close, reopen, or merge a pull request only when the user explicitly requests that specific action.
- Requests to implement changes, fix CI, or check whether a PR was requested do not authorize pull-request actions. Do not infer permission to change a PR's state as a way to correct an earlier unrequested action.
- Follow Conventional Commits for commit messages.

## Architecture and runtime guardrails

- Maintain crate boundaries ([docs/architecture.md](docs/architecture.md)): `surtitle` (`crates/desktop`, GPUI views, controllers, and native host), `surtitle-core` (SQLite learning data, subtitle parsing, FSRS scheduling, and portable archives), `surtitle-tools` (executable discovery, bounded processes, and managed updates), `surtitle-ai` (request/approval lifecycle, Vertex and OpenAI adapters, DPAPI credentials, provider usage accounting, and local audio preparation), and `surtitle-ai-validation` (development-only validation CLI, excluded from distribution).
- Keep the production desktop dependency graph (`surtitle` built with `--no-default-features`) free of Electron, Tauri, WebView, and browser runtimes, and free of development or test features (`development-validation`, `e2e-fixtures`, `e2e-test`, `test-support`), as enforced by CI and `native/windows/package.ps1`.
- Keep GPUI entities and native window lifetimes on the GUI thread, and run blocking or asynchronous work on the explicit Tokio runtime. UI-facing methods receive typed state and credential status only, never saved API keys, service-account JSON, or access tokens.
- Preserve windowless D3D11 `gpu-next` playback and publish GPUI pixels and video placement in one DirectComposition transaction. The shipping mpv uses the private owned-COM bridge. With the API 2.7 candidate, Surtitle owns the D3D11 target, serializes rendering and Present on its worker, and publishes after the first confirmed-media frame. Never use the borrowed `display-swapchain` property or copy frames through CPU buffers. Use the published GPUI Kit core and retain the scoped Windows backend in `patches/gpui-pre-windows` until an upstream implementation passes the same composition, input and destruction checks.
- Keep GPUI layout, keyboard, and IME handling stable: reserve control widths across dynamic label/count changes and `ja`/`en` locales with `state_label` / `state_message` and `tabular_numbers()` (`crates/desktop/src/ui/style.rs`); gate single-key page shortcuts with `page_shortcut` (`crates/desktop/src/ui/keyboard.rs`, surface focus only — never inside focused buttons, sliders, inputs, menus, or during IME preedit); and preserve IME `marked_text_range` on `Tab`, `Escape`, and `Ctrl+Enter`.

## Data, persistence, and subtitle timing guardrails

- Respect store authority boundaries ([docs/architecture.md](docs/architecture.md), [docs/data-transfer.md](docs/data-transfer.md)):
  - `data-v1/learning.sqlite`: cards, subtitles, review history, and portable phrase/subtitle drafts.
  - `data-v1/workspace.sqlite`: device-local, revisioned raw input for settings, existing-card edits, and import.
  - `preferences.json`: committed preferences and the active credential identifier.
  - `data-v1/ai-usage.sqlite`: prepared requests, immutable approvals, attempts, and provider-reported usage.
- Exclude credentials, usage histories, paid jobs, execution approvals, external-tool selections, and device-local operational state from portable learning backups (JSON/ZIP).
- Keep text validity and word timing independent ([docs/ai.md](docs/ai.md)): untimed transcript text remains a `source_block` (**Audio range**) carrying its submitted audio interval and explicit reading order. Keep any neighboring-anchor replay hint separate from subtitle timing. Never invent, interpolate, or clamp word or cue timestamps, and omit `source_block` rows from synchronized captions and SRT/VTT exports unless confirmed or authored timing exists.
- Protect user edits and newer raw input revisions from being overwritten by delayed AI responses, stale reads, or callbacks across restore and source-generation boundaries.

## AI, credentials, and financial guardrails

- Protect Vertex service-account keys and OpenAI API keys with per-user Windows DPAPI ([docs/ai.md](docs/ai.md), [docs/vertex-verification.md](docs/vertex-verification.md)). Never allow a plaintext fallback, and never pass credentials in command arguments, logs, or evidence files.
- Keep local audio preparation (FFmpeg mono 16 kHz PCM extraction, pinned Silero VAD via bundled CPU ONNX Runtime, and bounded FLAC encoding) strictly offline with zero provider requests. Spawn external tools with literal arguments, no shell interpretation, verified executable hashes, and bounded output ([docs/tools.md](docs/tools.md)).
- Require explicit review of the media, source range, provider, model and maximum send count, followed by an immutable approval before paid dispatch. Serialize sends through the shared HTTP lane and record each service’s started sends and reported usage.
- Preserve the selected model and provider. Never automatically resend an unknown outcome. Only use the explicitly approved bounded transient 429 retry policy in [docs/ai.md](docs/ai.md).
- Keep user-authored drafts and excerpts accessible from their media when deleting an AI result. Preserve service attribution, reported usage and unknown outcomes independently of response payloads. Retired jobs must never publish or resume.
- When modifying AI claim, dispatch, retry, pacing, accounting, or provider-isolation logic, keep the boundary replay tests (`crates/ai/src/vertex/fault_tests/model_boundary_replay.rs`) and ledger/provider isolation tests consistent.

## Authoritative inputs and workspace layout

- Use the single authoritative source for each version and dependency pin ([docs/native-runtime.md](docs/native-runtime.md), [.devcontainer/README.md](.devcontainer/README.md)):
  - Application version: `[workspace.package].version` in `Cargo.toml`.
  - Rust toolchain: `rust-toolchain.toml` and `[workspace.package].rust-version` in `Cargo.toml`.
  - Native runtime DLLs, Silero VAD model, and VC Runtime prerequisite: `native/runtime-windows-x64.json` and `native/build/sources.json`.
  - License allowlists: `deny.toml` and `about.toml`.
- Keep all build outputs, staged resources, test results, and packaging artifacts under ignored `work/` (`work/target`, `work/resources`, `work/artifacts`, `work/test-results`), as configured by `.cargo/config.toml`.
- Respect `Cargo.toml` workspace membership: `default-members` includes only `crates/core`, `crates/tools`, and `crates/ai` (`surtitle` in `crates/desktop` and `surtitle-ai-validation` require `--workspace` or `-p`), and `patches/gpui-pre-windows` is in `workspace.exclude` (on Windows, run `cargo test -p gpui-pre-windows --lib --locked` explicitly).

## Verification and evidence honesty

- Keep ordinary unit and integration checks offline with zero paid provider requests ([docs/testing.md](docs/testing.md)).
- When changing platform-dependent Rust code (`cfg(windows)` / `cfg(unix)`), verify compilation, tests, and Clippy on both Windows and Linux (Dev Container), and explicitly report any CI or platform checks that were not run locally.
- Never claim physical D3D11/DirectComposition rendering, real Japanese IME, measured audio output, multi-DPI/monitor transitions, or GPU performance from Linux builds, fake-platform GPUI tests, or guard-only checks. Leave unmeasured hardware or manual checks unclaimed.
- Never point development, validation CLI, or fixture runs at a normal `%LOCALAPPDATA%\app.surtitle.desktop` profile.

## Specification map

| Area | Authoritative document |
| --- | --- |
| Overview, development commands, and release flow | [README.md](README.md) |
| Crate architecture, stores, GPUI rendering, and behavioral contracts | [docs/architecture.md](docs/architecture.md) |
| AI services, request scopes and approvals, audio preparation, retries, and recovery | [docs/ai.md](docs/ai.md) |
| Live Vertex CLI setup and bounded evaluation | [docs/vertex-verification.md](docs/vertex-verification.md) |
| Learning backups (JSON/ZIP), exports, and restore semantics | [docs/data-transfer.md](docs/data-transfer.md) |
| External and managed CLI tool discovery, execution, and updates | [docs/tools.md](docs/tools.md) |
| Routine checks and native Rust integration suites | [docs/testing.md](docs/testing.md) |
| Native libmpv/ORT build, staging, prerequisites, and NSIS packaging | [docs/native-runtime.md](docs/native-runtime.md) |
| Linux Dev Container environment and volume isolation | [.devcontainer/README.md](.devcontainer/README.md) |
