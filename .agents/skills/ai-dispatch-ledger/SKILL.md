---
name: ai-dispatch-ledger
description: "Formally verify Surtitle's paid AI dispatch, approval-generation, bounded HTTP 429 retry, crash-recovery, retirement, and once-only settlement protocol in crates/ai/src/ledger/ and crates/ai/src/vertex.rs. Use whenever changing AI approvals, request reservation, dispatch validation, HTTP 429 retries, settlement, unknown-outcome holds, job deletion, crash recovery, or provider isolation."
---

# AI dispatch ledger formal verification

Use this skill to verify that changes to Surtitle's paid AI ledger and worker execution path preserve billing safety across concurrent approvals, retries, pauses, cancellations, process crashes, deletions, and competing providers.

The model lives in [AiDispatchLedger.tla](./spec/AiDispatchLedger.tla) with four TLC configs and a reader view in [AiDispatchLedger.view.mjs](./spec/AiDispatchLedger.view.mjs). Run and read every model check with the pstack `/statechart` skill, writing output to a fresh directory under `work/test-results/formal/`.

## Sync commit and coverage

Last confirmed in sync with commit `bda807a0eabb09b52558831cca5429705d4f85ea`.

Check whether your working tree or branch touched any verified file:

```powershell
git diff --stat bda807a0eabb09b52558831cca5429705d4f85ea -- `
  crates/ai/src/ledger/approval.rs `
  crates/ai/src/ledger/dispatch.rs `
  crates/ai/src/ledger/retries.rs `
  crates/ai/src/ledger/settlement.rs `
  crates/ai/src/ledger/accounting.rs `
  crates/ai/src/ledger/deletion.rs `
  crates/ai/src/ledger/transcript_evidence.rs `
  crates/ai/src/vertex.rs
```

Move the sync commit forward only after you inspect every changed function below, update `AiDispatchLedger.tla` to reflect any intended transition or guard change, rerun `/statechart` across all configs, and confirm the real Rust replay tests pass.

### Code-to-model map

| Rust file and function | TLA+ action | Key guards checked in code |
| --- | --- | --- |
| `crates/ai/src/ledger/approval.rs`: `approve_retry_scoped_at` | `Approve` (`ApproveJob`) | `deleted_at_ms IS NULL`, job not `approved`/`completed`/`cancelled`, no provider `unknown` attempt, no `reserved` attempt on job (`WorkerBusy`), at least one non-completed request, fresh `approval_id` generation |
| `crates/ai/src/ledger/approval.rs`: `pause`, `cancel` | `Pause`, `Cancel` | `deleted_at_ms IS NULL`, job not `completed`/`cancelled` |
| `crates/ai/src/ledger/dispatch.rs`: `reserve_next_inner` | `Reserve` (`ReserveJob`) | Job `approved`, matching `approval_id`, no provider `unknown`, no global `reserved` attempt (`has_blocking_attempt`), request `pending`, `attempts_started <= max_retries`, retries require `rejected_429` + `retry_state = 'waiting'`, total attempts within `max_attempts` |
| `crates/ai/src/ledger/dispatch.rs`: `defer_unsent_for_pacing` | `DeferForPacing` | Attempt `reserved` with `dispatched_at_ms IS NULL`, matching `approval_id`, restores `attempts_started`, `retry_state`, and `pending` |
| `crates/ai/src/ledger/dispatch.rs`: `validate_dispatch` | `ValidateDispatch` | Job `approved`, matching `approval_id`, attempt and request `reserved`, total attempts within `max_attempts`, atomically sets `dispatched_at_ms` |
| `crates/ai/src/vertex.rs`: `execute_observed_with_io` | `TransportSend` | Runs only after `validate_dispatch` committed; `check_current_reservation` fences post-HTTP writes |
| `crates/ai/src/ledger/retries.rs`: `handle_429_at` | `Handle429` | Matching `approval_id`, attempt `reserved` with `dispatched_at_ms IS NOT NULL`, `waiting` only when `max_retries > 0`, `attempts_started <= max_retries`, delay `<= 300_000`, and job still `approved` |
| `crates/ai/src/ledger/settlement.rs`: `release_unsent`, `release_rejected_http`, `mark_unknown`, `settle_valid_output`, `settle_rejected` (`finish_attempt`) | `ReleaseUnsent`, `RejectHttp`, `MarkUnknownFromHttp`, `SettleValid`, `SettleRejected` | Previous attempt state in `('reserved','unknown')`; `released` and `rejected_http` require `'reserved'`; clears `retry_state` on `last_attempt_id`; preserves `paused` and `cancelled` |
| `crates/ai/src/ledger/settlement.rs`: `recover_interrupted` | `CrashAndRecover` | Releases unsent `reserved` attempts to `pending`; marks dispatched `reserved` attempts as `unknown`; moves `approved` jobs to `needs_review`; clears `retry_state` and `retry_at_ms` where attempt state is `unknown` or `released` |
| `crates/ai/src/ledger/settlement.rs`: `acknowledge_unknown` | `AcknowledgeUnknown` | Moves `unknown` attempt to `accepted_unknown` and request to `needs_review`; never sets job to `approved` |
| `crates/ai/src/ledger/deletion.rs`: `retire_jobs` | `RetireJob` (`RetireOneJob`) | Rejects jobs with any `reserved` or `unknown` attempt or state `approved`; sets `deleted_at_ms`, `state = 'cancelled'`, and clears `approval_json`, evidence, and saved responses while retaining dispatch history |
| `crates/ai/src/ledger/transcript_evidence.rs`: `record_transcript_evidence_inner` | `SaveEvidence` | Requires attempt `reserved` with `dispatched_at_ms IS NOT NULL` before settlement |
| `crates/ai/src/vertex.rs`: `check_current_reservation` + `settlement.rs:finish_attempt` | `ExternalMarkUnknown`, `StaleWorkerReturn` | Rejects late worker from a superseded `approval_id` before any write; allows same-generation `unknown` to settle at most once and rejects `accepted_unknown` |

## Properties verified

- **AtMostOneReserved.** At most one attempt across all jobs and both providers holds the outbound `reserved` slot at any time. Breaking this lets concurrent workers exceed the single outbound HTTP lane and race provider billing.
- **NoUnapprovedOrExcessSend.** Every HTTP request follows a committed `validate_dispatch` under an active approval, and sends in one approval never exceed `max_retries + 1`. Breaking this charges the user's API account without approval or past the reviewed cap.
- **UnknownBlocksSameProvider.** While any job on a provider has an unresolved `unknown` attempt, no job on that provider may approve or reserve a new attempt (jobs on the other provider remain isolated). Breaking this sends new paid requests while an earlier charge is unverified.
- **RetryOnlyAfter429.** Automatic retries inside an approval happen only when the user approved a retry policy and only after an observed HTTP 429. Breaking this silently retries timeouts, client errors, or invalid outputs.
- **RetryingRequiresReservedAttempt.** A durable `retry_state` of `retrying` exists only while a retry attempt is actively `reserved`. Breaking this leaves stale in-progress retry state in `ai_approval_requests` after recovery.
- **OnceOnlySettlement.** Every dispatched attempt settles at most once, an `accepted_unknown` attempt never settles, and a completed request is never re-reserved. Breaking this double-counts reported tokens or replays finished work.
- **GenerationFence.** Every active worker matches its job's current `approval_id` and holds an active reservation on a non-deleted job, and no job reapproves while a reservation is live. Breaking this lets a stale worker overwrite evidence or settle under a newer approval.
- **RetirementSafety.** A retired job (`deleted_at_ms IS NOT NULL`) is `cancelled` with no active approval, no `reserved` or `unknown` attempts, and no remaining saved responses or evidence. Breaking this deletes unresolved billing holds or leaves retired jobs executable.
- **NoDeadlock.** Every non-terminal state has a legal path forward to completion or cancellation. Breaking this traps a user's job permanently with no recovery action.

## How to run the check

1. Compare your code changes against the sync commit with the `git diff` command above. If any covered function changed its guards, SQL conditions, or step order, mirror that exact change in [AiDispatchLedger.tla](./spec/AiDispatchLedger.tla) before checking so TLC evaluates the code you actually wrote.
2. Invoke the pstack `/statechart` skill on [AiDispatchLedger.tla](./spec/AiDispatchLedger.tla) with [AiDispatchLedger.view.mjs](./spec/AiDispatchLedger.view.mjs) and each config below, giving each run a fresh output directory under `work/test-results/formal/`:
   - [AiDispatchLedger.cfg](./spec/AiDispatchLedger.cfg) checks one job at full production retry bounds (`MaxRetries = 2`, `RetryChoices = {0, 2}`, `MaxGen = 2`, `EnableFaults = TRUE`; 847 distinct states).
   - [AiDispatchLedger_multi.cfg](./spec/AiDispatchLedger_multi.cfg) checks two jobs on separate providers (`vertex` and `openai`, `MaxRetries = 1`, `MaxGen = 2`, total generations `<= 2`; 50,332 distinct states).
   - [AiDispatchLedger_same_provider.cfg](./spec/AiDispatchLedger_same_provider.cfg) checks two jobs on the same provider (`vertex`, `MaxRetries = 1`, `MaxGen = 2`, total generations `<= 2`; 49,012 distinct states).
   - [AiDispatchLedger_chart.cfg](./spec/AiDispatchLedger_chart.cfg) checks one job within `/statechart`'s 500-state diagram budget (`MaxRetries = 1`, `MaxGen = 2`, `RetryChoices = {1}`; 439 distinct states) and writes a full Mermaid statechart.
3. Run the real SQLite and worker boundary tests in Rust:

```powershell
cargo test -p surtitle-ai --lib --locked model_boundary_replay
cargo test -p surtitle-ai --lib --locked ledger::
```

## Baseline verification status

All nine rules hold across all four configs with zero unchecked rules after `recover_interrupted` (`crates/ai/src/ledger/settlement.rs:228-231`) clears `retry_state` and `retry_at_ms` for attempts in `('unknown', 'released')`, matching `finish_attempt`. Regression tests in `crates/ai/src/ledger/retries/tests.rs` (`crash_during_unsent_retry_preflight_clears_retrying_state_and_keeps_retry_floor`) and `crates/ai/src/vertex/fault_tests/model_boundary_replay.rs` (`crash_during_unsent_429_retry_preflight_clears_retrying_without_unknown_hold`) pin this recovery boundary on real SQLite.

## Reading failures and updating the model

- **Tell a real bug from a modeling error.** Replay every new counterexample step by step against real `AiStore` and `execute_observed_with_io` (following the pattern in `crates/ai/src/vertex/fault_tests/model_boundary_replay.rs`). If the real Rust code accepts the trace and breaks the property, it is a real bug. Report it with the shortest trace in code terms and add a regression test. If the real Rust code rejects one of the steps with a guard that the TLA+ action omitted, fix the TLA+ action to match the real guard and note the exact file and line.
- **When a code change is intentional.** Update the mapped TLA+ action to match the new code, update `AiDispatchLedger.view.mjs` if a new user-visible state or action was added, rerun `/statechart` on all four configs, update `model_boundary_replay.rs` and ledger tests per `AGENTS.md`, and advance the sync commit at the top of this file. Never weaken an invariant to hide a counterexample without an explicit product specification change.

## Scope, bounds, and exclusions

- **Checked bounds.** One request ordinal per job; at most two jobs; up to two approval generations per job (capped at two total approvals in 2-job configs); production retry choices `0` and `2` in the single-job config and `1` in the 2-job configs; external `mark_unknown` and stale-worker returns enabled.
- **Not verified by this model.** Multi-ordinal `SkipRejected` text batches, wall-clock pacing and `Retry-After` arithmetic (`crates/ai/src/ledger/pacing.rs`), SQLite file corruption or disk full errors, Windows DPAPI credential storage (`crates/ai/src/credentials.rs`), offline FFmpeg and Silero VAD audio preparation (`crates/ai/src/prepare.rs`), response JSON schema parsing, and desktop `DispatchQueue` scheduling fairness (`crates/desktop/src/application/ai/scheduler.rs`).
