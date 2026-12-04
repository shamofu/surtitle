-------------------------- MODULE AiDispatchLedger --------------------------
(*
 * Formal TLA+ model of Surtitle's paid AI dispatch, approval-generation,
 * bounded HTTP 429 retry, crash-recovery, retirement, and once-only
 * settlement protocol.
 *
 * Covered Rust modules (sync record: ../../../../docs/testing.md#%E6%9C%89%E6%96%99%E9%80%81%E4%BF%A1%E3%81%AE%E5%8F%B0%E5%B8%B3):
 *   - crates/ai/src/ledger/approval.rs    (approve_retry_scoped_at, pause, cancel)
 *   - crates/ai/src/ledger/dispatch.rs    (reserve_next_inner, defer_unsent_for_pacing, validate_dispatch)
 *   - crates/ai/src/ledger/retries.rs     (handle_429_at, check_generation)
 *   - crates/ai/src/ledger/settlement.rs  (finish_attempt, recover_interrupted, acknowledge_unknown)
 *   - crates/ai/src/ledger/accounting.rs  (validate_scope, has_blocking_attempt, has_unknown_attempt)
 *   - crates/ai/src/ledger/deletion.rs    (retire_jobs)
 *   - crates/ai/src/ledger/transcript_evidence.rs (record_transcript_evidence_inner)
 *   - crates/ai/src/vertex.rs             (execute_observed_with_io, check_current_reservation)
 *)
EXTENDS Naturals, FiniteSets, TLC

CONSTANTS
    Jobs,               \* Finite set of prepared jobs
    ProviderOf,         \* Function [Jobs -> {"vertex", "openai"}]
    MaxRetries,         \* Production bounded retry limit (2 in retries.rs; 1 in compact configs)
    MaxGen,             \* Maximum approval generations per job
    RetryChoices,       \* Subset of {0, MaxRetries}
    EnableFaults        \* BOOLEAN: enable external mark_unknown + stale worker interleavings

\* Configuration presets referenced by .cfg files
SingleJob == {"job"}
SingleProvider == ("job" :> "vertex")
TwoProviderJobs == {"vertex_job", "openai_job"}
TwoProviders == ("vertex_job" :> "vertex") @@ ("openai_job" :> "openai")
SameProviderJobs == {"job_a", "job_b"}
SameProvider == ("job_a" :> "vertex") @@ ("job_b" :> "vertex")

VARIABLES
    \* Durable SQLite state (data-v1/ai-usage.sqlite)
    jobState,           \* [Jobs -> {"prepared","approved","paused","needs_review","completed","cancelled"}]
    jobDeleted,         \* [Jobs -> BOOLEAN] (ai_jobs.deleted_at_ms IS NOT NULL)
    jobGen,             \* [Jobs -> 0..MaxGen] (approval_json.approval_id generation)
    jobMaxRetries,      \* [Jobs -> {0, MaxRetries}] (ai_approval_requests.max_retries)
    reqState,           \* [Jobs -> {"pending","reserved","completed","failed","unknown","needs_review"}]
    reqHasResponse,     \* [Jobs -> BOOLEAN] (ai_requests.response_json IS NOT NULL)
    approvalStarted,    \* [Jobs -> 0..(MaxRetries + 1)] (ai_approval_requests.attempts_started)
    genAttempts,        \* [Jobs -> 0..(MaxRetries + 2)] (ai_attempts added since current approval)
    retryState,         \* [Jobs -> {"none","waiting","retrying","deferred","exhausted"}]
    reservedAttempt,    \* [Jobs -> {"none","unsent","dispatched"}]
    reservedPrevRetry,  \* [Jobs -> BOOLEAN] (ReservedRequest.previous_retry.is_some())
    unknownCount,       \* [Jobs -> Nat] (COUNT(*) FROM ai_attempts WHERE job_id=j AND state='unknown')
    lastAttemptState,   \* [Jobs -> {"none","reserved","settled","released","rejected_http","rejected_429","unknown","accepted_unknown"}]
    hasEvidence,        \* [Jobs -> BOOLEAN] (ai_transcript_evidence row present)
    sendsInCurrentGen,  \* [Jobs -> Nat] (dispatched_at_ms IS NOT NULL rows in current approval)
    attemptSettled,     \* [Jobs -> BOOLEAN] (whether the current/latest attempt was already settled)

    \* In-memory live worker state (execute_observed_with_io in vertex.rs)
    workerPc,           \* [Jobs -> {"idle","preflight","authorized","awaiting_http","evidence_saved"}]
    workerGen,          \* [Jobs -> 0..MaxGen] (ReservedRequest.approval_id)
    staleWorkerGen,     \* [Jobs -> 0..MaxGen] (worker still in transport.send after external mark_unknown)

    \* Ghost safety violation flags (must stay FALSE in every reachable state)
    unapprovedSendError,
    staleCommitError,
    doubleSettleError

vars == <<
    jobState, jobDeleted, jobGen, jobMaxRetries, reqState, reqHasResponse,
    approvalStarted, genAttempts, retryState, reservedAttempt,
    reservedPrevRetry, unknownCount, lastAttemptState, hasEvidence,
    sendsInCurrentGen, attemptSettled,
    workerPc, workerGen, staleWorkerGen,
    unapprovedSendError, staleCommitError, doubleSettleError
>>

(* Helper predicates matching crates/ai/src/ledger/accounting.rs *)

HasAnyReserved ==
    \E k \in Jobs : reservedAttempt[k] # "none"

HasUnknownOnProvider(p) ==
    \E k \in Jobs : ProviderOf[k] = p /\ unknownCount[k] > 0

TerminalState ==
    \A k \in Jobs :
        /\ jobState[k] \in {"completed", "cancelled"}
        /\ reservedAttempt[k] = "none"
        /\ unknownCount[k] = 0
        /\ workerPc[k] = "idle"
        /\ staleWorkerGen[k] = 0

(* Initial state: prepared jobs with pending requests and zero sends *)
Init ==
    /\ jobState = [j \in Jobs |-> "prepared"]
    /\ jobDeleted = [j \in Jobs |-> FALSE]
    /\ jobGen = [j \in Jobs |-> 0]
    /\ jobMaxRetries = [j \in Jobs |-> 0]
    /\ reqState = [j \in Jobs |-> "pending"]
    /\ reqHasResponse = [j \in Jobs |-> FALSE]
    /\ approvalStarted = [j \in Jobs |-> 0]
    /\ genAttempts = [j \in Jobs |-> 0]
    /\ retryState = [j \in Jobs |-> "none"]
    /\ reservedAttempt = [j \in Jobs |-> "none"]
    /\ reservedPrevRetry = [j \in Jobs |-> FALSE]
    /\ unknownCount = [j \in Jobs |-> 0]
    /\ lastAttemptState = [j \in Jobs |-> "none"]
    /\ hasEvidence = [j \in Jobs |-> FALSE]
    /\ sendsInCurrentGen = [j \in Jobs |-> 0]
    /\ attemptSettled = [j \in Jobs |-> FALSE]
    /\ workerPc = [j \in Jobs |-> "idle"]
    /\ workerGen = [j \in Jobs |-> 0]
    /\ staleWorkerGen = [j \in Jobs |-> 0]
    /\ unapprovedSendError = FALSE
    /\ staleCommitError = FALSE
    /\ doubleSettleError = FALSE

(*
 * Action: Approve (approval.rs:approve_retry_scoped_at)
 * Explicit initial approval (prepared -> approved) or reapproval (paused/needs_review -> approved).
 *)
ApproveJob(j, m) ==
    /\ ~jobDeleted[j]
    /\ jobGen[j] < MaxGen
    /\ jobState[j] \in {"prepared", "paused", "needs_review"}
    /\ ~HasUnknownOnProvider(ProviderOf[j])
    /\ reservedAttempt[j] = "none"
    /\ reqState[j] # "completed"
    /\ jobGen' = [jobGen EXCEPT ![j] = @ + 1]
    /\ jobMaxRetries' = [jobMaxRetries EXCEPT ![j] = m]
    /\ reqState' = [reqState EXCEPT ![j] =
            IF jobState[j] \in {"paused", "needs_review"} /\ @ \in {"failed", "needs_review"}
            THEN "pending" ELSE @]
    /\ approvalStarted' = [approvalStarted EXCEPT ![j] = 0]
    /\ genAttempts' = [genAttempts EXCEPT ![j] = 0]
    /\ retryState' = [retryState EXCEPT ![j] = "none"]
    /\ jobState' = [jobState EXCEPT ![j] = "approved"]
    /\ sendsInCurrentGen' = [sendsInCurrentGen EXCEPT ![j] = 0]
    /\ UNCHANGED <<
        jobDeleted, reqHasResponse, reservedAttempt, reservedPrevRetry,
        unknownCount, lastAttemptState, hasEvidence, attemptSettled,
        workerPc, workerGen, staleWorkerGen,
        unapprovedSendError, staleCommitError, doubleSettleError
       >>

Approve == \E j \in Jobs : \E m \in RetryChoices : ApproveJob(j, m)

(*
 * Action: Reserve (dispatch.rs:reserve_next_inner)
 * Claims the global single outbound slot and creates an unsent reserved attempt.
 *)
ReserveJob(j) ==
    /\ ~jobDeleted[j]
    /\ workerPc[j] = "idle"
    /\ jobState[j] = "approved"
    /\ jobGen[j] > 0
    /\ ~HasUnknownOnProvider(ProviderOf[j])
    /\ ~HasAnyReserved
    /\ reqState[j] = "pending"
    /\ approvalStarted[j] <= jobMaxRetries[j]
    /\ (approvalStarted[j] = 0 \/ (lastAttemptState[j] = "rejected_429" /\ retryState[j] = "waiting"))
    /\ genAttempts[j] < jobMaxRetries[j] + 1
    /\ reservedAttempt' = [reservedAttempt EXCEPT ![j] = "unsent"]
    /\ reservedPrevRetry' = [reservedPrevRetry EXCEPT ![j] = (approvalStarted[j] > 0)]
    /\ genAttempts' = [genAttempts EXCEPT ![j] = @ + 1]
    /\ approvalStarted' = [approvalStarted EXCEPT ![j] = @ + 1]
    /\ retryState' = [retryState EXCEPT ![j] = IF approvalStarted[j] > 0 THEN "retrying" ELSE "none"]
    /\ reqState' = [reqState EXCEPT ![j] = "reserved"]
    /\ lastAttemptState' = [lastAttemptState EXCEPT ![j] = "reserved"]
    /\ hasEvidence' = [hasEvidence EXCEPT ![j] = FALSE]
    /\ attemptSettled' = [attemptSettled EXCEPT ![j] = FALSE]
    /\ workerPc' = [workerPc EXCEPT ![j] = "preflight"]
    /\ workerGen' = [workerGen EXCEPT ![j] = jobGen[j]]
    /\ UNCHANGED <<
        jobState, jobDeleted, jobGen, jobMaxRetries, reqHasResponse,
        unknownCount, sendsInCurrentGen, staleWorkerGen,
        unapprovedSendError, staleCommitError, doubleSettleError
       >>

Reserve == \E j \in Jobs : ReserveJob(j)

(*
 * Action: DeferForPacing (vertex.rs:437-439, dispatch.rs:defer_unsent_for_pacing)
 * Yields an unsent reservation back to pending when final pacing requires a wait.
 *)
DeferForPacingJob(j) ==
    /\ workerPc[j] = "preflight"
    /\ workerGen[j] = jobGen[j]
    /\ reservedAttempt[j] = "unsent"
    /\ approvalStarted[j] > 0
    /\ reqState[j] = "reserved"
    /\ reservedAttempt' = [reservedAttempt EXCEPT ![j] = "none"]
    /\ genAttempts' = [genAttempts EXCEPT ![j] = @ - 1]
    /\ approvalStarted' = [approvalStarted EXCEPT ![j] = @ - 1]
    /\ retryState' = [retryState EXCEPT ![j] = IF approvalStarted[j] > 1 THEN "waiting" ELSE "none"]
    /\ lastAttemptState' = [lastAttemptState EXCEPT ![j] =
            IF reservedPrevRetry[j] THEN "rejected_429" ELSE "none"]
    /\ reqState' = [reqState EXCEPT ![j] = "pending"]
    /\ workerPc' = [workerPc EXCEPT ![j] = "idle"]
    /\ workerGen' = [workerGen EXCEPT ![j] = 0]
    /\ UNCHANGED <<
        jobState, jobDeleted, jobGen, jobMaxRetries, reqHasResponse,
        reservedPrevRetry, unknownCount, hasEvidence, sendsInCurrentGen,
        attemptSettled, staleWorkerGen,
        unapprovedSendError, staleCommitError, doubleSettleError
       >>

DeferForPacing == \E j \in Jobs : DeferForPacingJob(j)

(*
 * Action: ReleaseUnsent (vertex.rs:423,432,442, settlement.rs:release_unsent)
 * Releases an unsent reservation after preflight/guard/dispatch-validation failure.
 *)
ReleaseUnsentJob(j) ==
    /\ workerPc[j] = "preflight"
    /\ workerGen[j] = jobGen[j]
    /\ reservedAttempt[j] = "unsent"
    /\ reservedAttempt' = [reservedAttempt EXCEPT ![j] = "none"]
    /\ lastAttemptState' = [lastAttemptState EXCEPT ![j] = "released"]
    /\ retryState' = [retryState EXCEPT ![j] = "none"]
    /\ reqState' = [reqState EXCEPT ![j] = "failed"]
    /\ jobState' = [jobState EXCEPT ![j] =
            IF @ \notin {"cancelled", "paused"} THEN "needs_review" ELSE @]
    /\ workerPc' = [workerPc EXCEPT ![j] = "idle"]
    /\ workerGen' = [workerGen EXCEPT ![j] = 0]
    /\ UNCHANGED <<
        jobDeleted, jobGen, jobMaxRetries, reqHasResponse, approvalStarted,
        genAttempts, reservedPrevRetry, unknownCount, hasEvidence,
        sendsInCurrentGen, attemptSettled, staleWorkerGen,
        unapprovedSendError, staleCommitError, doubleSettleError
       >>

ReleaseUnsent == \E j \in Jobs : ReleaseUnsentJob(j)

(*
 * Action: ValidateDispatch (vertex.rs:435, dispatch.rs:validate_dispatch)
 * Final authorization immediately before HTTP; durably sets dispatched_at_ms.
 *)
ValidateDispatchJob(j) ==
    /\ workerPc[j] = "preflight"
    /\ ~jobDeleted[j]
    /\ workerGen[j] = jobGen[j]
    /\ jobState[j] = "approved"
    /\ reservedAttempt[j] = "unsent"
    /\ reqState[j] = "reserved"
    /\ genAttempts[j] <= jobMaxRetries[j] + 1
    /\ reservedAttempt' = [reservedAttempt EXCEPT ![j] = "dispatched"]
    /\ sendsInCurrentGen' = [sendsInCurrentGen EXCEPT ![j] = @ + 1]
    /\ workerPc' = [workerPc EXCEPT ![j] = "authorized"]
    /\ UNCHANGED <<
        jobState, jobDeleted, jobGen, jobMaxRetries, reqState,
        reqHasResponse, approvalStarted, genAttempts, retryState,
        reservedPrevRetry, unknownCount, lastAttemptState, hasEvidence,
        attemptSettled, workerGen, staleWorkerGen,
        unapprovedSendError, staleCommitError, doubleSettleError
       >>

ValidateDispatch == \E j \in Jobs : ValidateDispatchJob(j)

(*
 * Action: TransportSend (vertex.rs:449)
 * Sends the paid HTTP request after validate_dispatch committed.
 *)
TransportSendJob(j) ==
    /\ workerPc[j] = "authorized"
    /\ unapprovedSendError' = (unapprovedSendError \/ reservedAttempt[j] # "dispatched" \/ workerGen[j] = 0)
    /\ workerPc' = [workerPc EXCEPT ![j] = "awaiting_http"]
    /\ UNCHANGED <<
        jobState, jobDeleted, jobGen, jobMaxRetries, reqState,
        reqHasResponse, approvalStarted, genAttempts, retryState,
        reservedAttempt, reservedPrevRetry, unknownCount, lastAttemptState,
        hasEvidence, sendsInCurrentGen, attemptSettled, workerGen,
        staleWorkerGen, staleCommitError, doubleSettleError
       >>

TransportSend == \E j \in Jobs : TransportSendJob(j)

(*
 * Action: Handle429 (vertex.rs:500, retries.rs:handle_429_at)
 * Records an observed HTTP 429 and transitions to waiting, deferred, or exhausted.
 *)
Handle429Job(j, tooLongDelay) ==
    /\ workerPc[j] = "awaiting_http"
    /\ workerGen[j] = jobGen[j]
    /\ reservedAttempt[j] = "dispatched"
    /\ LET nextRetry ==
            IF jobMaxRetries[j] = 0 THEN "exhausted"
            ELSE IF approvalStarted[j] > jobMaxRetries[j] THEN "exhausted"
            ELSE IF tooLongDelay \/ jobState[j] # "approved" THEN "deferred"
            ELSE "waiting"
       IN
        /\ reservedAttempt' = [reservedAttempt EXCEPT ![j] = "none"]
        /\ lastAttemptState' = [lastAttemptState EXCEPT ![j] = "rejected_429"]
        /\ retryState' = [retryState EXCEPT ![j] = nextRetry]
        /\ reqState' = [reqState EXCEPT ![j] = IF nextRetry = "waiting" THEN "pending" ELSE "failed"]
        /\ jobState' = [jobState EXCEPT ![j] =
                IF nextRetry # "waiting" /\ @ = "approved" THEN "needs_review" ELSE @]
        /\ workerPc' = [workerPc EXCEPT ![j] = "idle"]
        /\ workerGen' = [workerGen EXCEPT ![j] = 0]
        /\ UNCHANGED <<
            jobDeleted, jobGen, jobMaxRetries, reqHasResponse, approvalStarted,
            genAttempts, reservedPrevRetry, unknownCount, hasEvidence,
            sendsInCurrentGen, attemptSettled, staleWorkerGen,
            unapprovedSendError, staleCommitError, doubleSettleError
           >>

Handle429 == \E j \in Jobs : \E tooLong \in {FALSE, TRUE} : Handle429Job(j, tooLong)

(*
 * Action: RejectHttp (vertex.rs:511-512, settlement.rs:release_rejected_http)
 * Definite pre-generation HTTP 400/401/403/404/409/422 rejection.
 *)
RejectHttpJob(j) ==
    /\ workerPc[j] = "awaiting_http"
    /\ workerGen[j] = jobGen[j]
    /\ reservedAttempt[j] = "dispatched"
    /\ reservedAttempt' = [reservedAttempt EXCEPT ![j] = "none"]
    /\ lastAttemptState' = [lastAttemptState EXCEPT ![j] = "rejected_http"]
    /\ retryState' = [retryState EXCEPT ![j] = "none"]
    /\ reqState' = [reqState EXCEPT ![j] = "failed"]
    /\ jobState' = [jobState EXCEPT ![j] =
            IF @ \notin {"cancelled", "paused"} THEN "needs_review" ELSE @]
    /\ workerPc' = [workerPc EXCEPT ![j] = "idle"]
    /\ workerGen' = [workerGen EXCEPT ![j] = 0]
    /\ UNCHANGED <<
        jobDeleted, jobGen, jobMaxRetries, reqHasResponse, approvalStarted,
        genAttempts, reservedPrevRetry, unknownCount, hasEvidence,
        sendsInCurrentGen, attemptSettled, staleWorkerGen,
        unapprovedSendError, staleCommitError, doubleSettleError
       >>

RejectHttp == \E j \in Jobs : RejectHttpJob(j)

(*
 * Action: MarkUnknownFromHttp (vertex.rs:455,524,634,671,712, settlement.rs:mark_unknown)
 * Transport failure, HTTP 3xx/5xx, malformed JSON, or invalid usage report.
 *)
MarkUnknownFromHttpJob(j) ==
    /\ workerPc[j] = "awaiting_http"
    /\ workerGen[j] = jobGen[j]
    /\ reservedAttempt[j] = "dispatched"
    /\ reservedAttempt' = [reservedAttempt EXCEPT ![j] = "none"]
    /\ unknownCount' = [unknownCount EXCEPT ![j] = @ + 1]
    /\ lastAttemptState' = [lastAttemptState EXCEPT ![j] = "unknown"]
    /\ retryState' = [retryState EXCEPT ![j] = "none"]
    /\ reqState' = [reqState EXCEPT ![j] = "unknown"]
    /\ jobState' = [jobState EXCEPT ![j] =
            IF @ \notin {"cancelled", "paused"} THEN "needs_review" ELSE @]
    /\ workerPc' = [workerPc EXCEPT ![j] = "idle"]
    /\ workerGen' = [workerGen EXCEPT ![j] = 0]
    /\ UNCHANGED <<
        jobDeleted, jobGen, jobMaxRetries, reqHasResponse, approvalStarted,
        genAttempts, reservedPrevRetry, hasEvidence, sendsInCurrentGen,
        attemptSettled, staleWorkerGen,
        unapprovedSendError, staleCommitError, doubleSettleError
       >>

MarkUnknownFromHttp == \E j \in Jobs : MarkUnknownFromHttpJob(j)

(*
 * Action: SaveEvidence (vertex.rs:685, transcript_evidence.rs:record_transcript_evidence_inner)
 * Persists bounded transcript evidence before settlement.
 *)
SaveEvidenceJob(j) ==
    /\ workerPc[j] = "awaiting_http"
    /\ workerGen[j] = jobGen[j]
    /\ reservedAttempt[j] = "dispatched"
    /\ hasEvidence' = [hasEvidence EXCEPT ![j] = TRUE]
    /\ workerPc' = [workerPc EXCEPT ![j] = "evidence_saved"]
    /\ UNCHANGED <<
        jobState, jobDeleted, jobGen, jobMaxRetries, reqState,
        reqHasResponse, approvalStarted, genAttempts, retryState,
        reservedAttempt, reservedPrevRetry, unknownCount, lastAttemptState,
        sendsInCurrentGen, attemptSettled, workerGen, staleWorkerGen,
        unapprovedSendError, staleCommitError, doubleSettleError
       >>

SaveEvidence == \E j \in Jobs : SaveEvidenceJob(j)

(*
 * Action: SettleValid (vertex.rs:745, settlement.rs:settle_valid_output -> finish_attempt)
 * Settles a valid provider response once; preserves paused/cancelled job states.
 *)
SettleValidJob(j) ==
    /\ workerPc[j] \in {"awaiting_http", "evidence_saved"}
    /\ workerGen[j] = jobGen[j]
    /\ reservedAttempt[j] = "dispatched"
    /\ doubleSettleError' = (doubleSettleError \/ attemptSettled[j])
    /\ reservedAttempt' = [reservedAttempt EXCEPT ![j] = "none"]
    /\ lastAttemptState' = [lastAttemptState EXCEPT ![j] = "settled"]
    /\ retryState' = [retryState EXCEPT ![j] = "none"]
    /\ reqState' = [reqState EXCEPT ![j] = "completed"]
    /\ reqHasResponse' = [reqHasResponse EXCEPT ![j] = TRUE]
    /\ attemptSettled' = [attemptSettled EXCEPT ![j] = TRUE]
    /\ jobState' = [jobState EXCEPT ![j] = IF @ = "approved" THEN "completed" ELSE @]
    /\ workerPc' = [workerPc EXCEPT ![j] = "idle"]
    /\ workerGen' = [workerGen EXCEPT ![j] = 0]
    /\ UNCHANGED <<
        jobDeleted, jobGen, jobMaxRetries, approvalStarted, genAttempts,
        reservedPrevRetry, unknownCount, hasEvidence, sendsInCurrentGen,
        staleWorkerGen, unapprovedSendError, staleCommitError
       >>

SettleValid == \E j \in Jobs : SettleValidJob(j)

(*
 * Action: SettleRejected (vertex.rs:782,792, settlement.rs:settle_rejected -> finish_attempt)
 * Settles usage for a complete response that failed output validation.
 *)
SettleRejectedJob(j) ==
    /\ workerPc[j] \in {"awaiting_http", "evidence_saved"}
    /\ workerGen[j] = jobGen[j]
    /\ reservedAttempt[j] = "dispatched"
    /\ doubleSettleError' = (doubleSettleError \/ attemptSettled[j])
    /\ reservedAttempt' = [reservedAttempt EXCEPT ![j] = "none"]
    /\ lastAttemptState' = [lastAttemptState EXCEPT ![j] = "settled"]
    /\ retryState' = [retryState EXCEPT ![j] = "none"]
    /\ reqState' = [reqState EXCEPT ![j] = "failed"]
    /\ attemptSettled' = [attemptSettled EXCEPT ![j] = TRUE]
    /\ jobState' = [jobState EXCEPT ![j] =
            IF @ \notin {"cancelled", "paused"} THEN "needs_review" ELSE @]
    /\ workerPc' = [workerPc EXCEPT ![j] = "idle"]
    /\ workerGen' = [workerGen EXCEPT ![j] = 0]
    /\ UNCHANGED <<
        jobDeleted, jobGen, jobMaxRetries, reqHasResponse, approvalStarted,
        genAttempts, reservedPrevRetry, unknownCount, hasEvidence,
        sendsInCurrentGen, staleWorkerGen, unapprovedSendError, staleCommitError
       >>

SettleRejected == \E j \in Jobs : SettleRejectedJob(j)

(*
 * Action: Pause / Cancel (approval.rs:pause, approval.rs:cancel)
 * User stops further sends; an already-authorized HTTP request may still settle.
 *)
PauseJob(j) ==
    /\ ~jobDeleted[j]
    /\ jobState[j] \in {"prepared", "approved", "needs_review"}
    /\ jobState' = [jobState EXCEPT ![j] = "paused"]
    /\ UNCHANGED <<
        jobDeleted, jobGen, jobMaxRetries, reqState, reqHasResponse,
        approvalStarted, genAttempts, retryState, reservedAttempt,
        reservedPrevRetry, unknownCount, lastAttemptState, hasEvidence,
        sendsInCurrentGen, attemptSettled, workerPc, workerGen,
        staleWorkerGen, unapprovedSendError, staleCommitError, doubleSettleError
       >>

Pause == \E j \in Jobs : PauseJob(j)

CancelJob(j) ==
    /\ ~jobDeleted[j]
    /\ jobState[j] \notin {"completed", "cancelled"}
    /\ jobState' = [jobState EXCEPT ![j] = "cancelled"]
    /\ UNCHANGED <<
        jobDeleted, jobGen, jobMaxRetries, reqState, reqHasResponse,
        approvalStarted, genAttempts, retryState, reservedAttempt,
        reservedPrevRetry, unknownCount, lastAttemptState, hasEvidence,
        sendsInCurrentGen, attemptSettled, workerPc, workerGen,
        staleWorkerGen, unapprovedSendError, staleCommitError, doubleSettleError
       >>

Cancel == \E j \in Jobs : CancelJob(j)

(*
 * Action: AcknowledgeUnknown (settlement.rs:acknowledge_unknown)
 * Explicit user review of an unknown outcome; record-only, never re-approves or resends.
 *)
AcknowledgeUnknownJob(j) ==
    /\ unknownCount[j] > 0
    /\ unknownCount' = [unknownCount EXCEPT ![j] = @ - 1]
    /\ lastAttemptState' = [lastAttemptState EXCEPT ![j] =
            IF @ = "unknown" THEN "accepted_unknown" ELSE @]
    /\ reqState' = [reqState EXCEPT ![j] =
            IF @ = "unknown" THEN "needs_review" ELSE @]
    /\ UNCHANGED <<
        jobState, jobDeleted, jobGen, jobMaxRetries, reqHasResponse,
        approvalStarted, genAttempts, retryState, reservedAttempt,
        reservedPrevRetry, hasEvidence, sendsInCurrentGen, attemptSettled,
        workerPc, workerGen, staleWorkerGen,
        unapprovedSendError, staleCommitError, doubleSettleError
       >>

AcknowledgeUnknown == \E j \in Jobs : AcknowledgeUnknownJob(j)

(*
 * Action: RetireJob (deletion.rs:retire_jobs)
 * Deletes saved responses and retires authority only when not approved, reserved, or unknown.
 *)
RetireOneJob(j) ==
    /\ ~jobDeleted[j]
    /\ reservedAttempt[j] = "none"
    /\ unknownCount[j] = 0
    /\ jobState[j] # "approved"
    /\ jobDeleted' = [jobDeleted EXCEPT ![j] = TRUE]
    /\ jobState' = [jobState EXCEPT ![j] = "cancelled"]
    /\ jobGen' = [jobGen EXCEPT ![j] = 0]
    /\ approvalStarted' = [approvalStarted EXCEPT ![j] = 0]
    /\ genAttempts' = [genAttempts EXCEPT ![j] = 0]
    /\ sendsInCurrentGen' = [sendsInCurrentGen EXCEPT ![j] = 0]
    /\ retryState' = [retryState EXCEPT ![j] = "none"]
    /\ hasEvidence' = [hasEvidence EXCEPT ![j] = FALSE]
    /\ reqHasResponse' = [reqHasResponse EXCEPT ![j] = FALSE]
    /\ UNCHANGED <<
        jobMaxRetries, reqState, reservedAttempt, reservedPrevRetry,
        unknownCount, lastAttemptState, attemptSettled, workerPc,
        workerGen, staleWorkerGen, unapprovedSendError,
        staleCommitError, doubleSettleError
       >>

RetireJob == \E j \in Jobs : RetireOneJob(j)

(*
 * Action: CrashAndRecover (settlement.rs:recover_interrupted)
 * Process crash kills all in-memory workers; startup releases unsent reservations,
 * converts dispatched reservations to unknown, clears retry_state for unknown and
 * released attempts, and moves approved jobs to needs_review.
 *)
CrashAndRecover ==
    /\ \E k \in Jobs :
        workerPc[k] # "idle" \/ staleWorkerGen[k] > 0 \/ jobState[k] = "approved" \/ reservedAttempt[k] # "none"
    /\ workerPc' = [k \in Jobs |-> "idle"]
    /\ workerGen' = [k \in Jobs |-> 0]
    /\ staleWorkerGen' = [k \in Jobs |-> 0]
    /\ reservedAttempt' = [k \in Jobs |-> "none"]
    /\ unknownCount' = [k \in Jobs |->
            IF reservedAttempt[k] = "dispatched" THEN unknownCount[k] + 1 ELSE unknownCount[k]]
    /\ lastAttemptState' = [k \in Jobs |->
            IF reservedAttempt[k] = "unsent" THEN "released"
            ELSE IF reservedAttempt[k] = "dispatched" THEN "unknown"
            ELSE lastAttemptState[k]]
    /\ retryState' = [k \in Jobs |->
            IF reservedAttempt[k] # "none" \/ lastAttemptState[k] \in {"unknown", "released"}
            THEN "none" ELSE retryState[k]]
    /\ reqState' = [k \in Jobs |->
            IF reservedAttempt[k] = "unsent" THEN "pending"
            ELSE IF reservedAttempt[k] = "dispatched" THEN "unknown"
            ELSE reqState[k]]
    /\ jobState' = [k \in Jobs |->
            IF jobState[k] = "approved" THEN "needs_review" ELSE jobState[k]]
    /\ UNCHANGED <<
        jobDeleted, jobGen, jobMaxRetries, reqHasResponse, approvalStarted,
        genAttempts, reservedPrevRetry, hasEvidence, sendsInCurrentGen,
        attemptSettled, unapprovedSendError, staleCommitError, doubleSettleError
       >>

(*
 * Action: ExternalMarkUnknown + StaleWorkerReturn (vertex.rs:451, model_boundary_replay.rs:317)
 * Models an in-flight attempt externally marked unknown while the old worker is still
 * inside transport.send, followed by the old worker returning after possible acknowledge/reapprove.
 *)
ExternalMarkUnknownJob(j) ==
    /\ EnableFaults
    /\ workerPc[j] = "awaiting_http"
    /\ reservedAttempt[j] = "dispatched"
    /\ staleWorkerGen[j] = 0
    /\ staleWorkerGen' = [staleWorkerGen EXCEPT ![j] = workerGen[j]]
    /\ workerPc' = [workerPc EXCEPT ![j] = "idle"]
    /\ workerGen' = [workerGen EXCEPT ![j] = 0]
    /\ reservedAttempt' = [reservedAttempt EXCEPT ![j] = "none"]
    /\ unknownCount' = [unknownCount EXCEPT ![j] = @ + 1]
    /\ lastAttemptState' = [lastAttemptState EXCEPT ![j] = "unknown"]
    /\ retryState' = [retryState EXCEPT ![j] = "none"]
    /\ reqState' = [reqState EXCEPT ![j] = "unknown"]
    /\ jobState' = [jobState EXCEPT ![j] =
            IF @ \notin {"cancelled", "paused"} THEN "needs_review" ELSE @]
    /\ UNCHANGED <<
        jobDeleted, jobGen, jobMaxRetries, reqHasResponse, approvalStarted,
        genAttempts, reservedPrevRetry, hasEvidence, sendsInCurrentGen,
        attemptSettled, unapprovedSendError, staleCommitError, doubleSettleError
       >>

ExternalMarkUnknown == \E j \in Jobs : ExternalMarkUnknownJob(j)

StaleWorkerReturnJob(j) ==
    /\ EnableFaults
    /\ staleWorkerGen[j] > 0
    /\ IF staleWorkerGen[j] # jobGen[j] THEN
          \* check_current_reservation (vertex.rs:451) rejects the stale generation before any DB write.
          /\ staleWorkerGen' = [staleWorkerGen EXCEPT ![j] = 0]
          /\ UNCHANGED <<
                jobState, jobDeleted, jobGen, jobMaxRetries, reqState,
                reqHasResponse, approvalStarted, genAttempts, retryState,
                reservedAttempt, reservedPrevRetry, unknownCount, lastAttemptState,
                hasEvidence, sendsInCurrentGen, attemptSettled, workerPc,
                workerGen, unapprovedSendError, staleCommitError, doubleSettleError
             >>
       ELSE IF lastAttemptState[j] = "unknown" /\ unknownCount[j] > 0 THEN
          \* Same generation, not yet acknowledged: finish_attempt accepts unknown once (settlement.rs:132).
          /\ doubleSettleError' = (doubleSettleError \/ attemptSettled[j])
          /\ staleWorkerGen' = [staleWorkerGen EXCEPT ![j] = 0]
          /\ unknownCount' = [unknownCount EXCEPT ![j] = @ - 1]
          /\ lastAttemptState' = [lastAttemptState EXCEPT ![j] = "settled"]
          /\ reqState' = [reqState EXCEPT ![j] = "completed"]
          /\ reqHasResponse' = [reqHasResponse EXCEPT ![j] = TRUE]
          /\ attemptSettled' = [attemptSettled EXCEPT ![j] = TRUE]
          /\ UNCHANGED <<
                jobState, jobDeleted, jobGen, jobMaxRetries, approvalStarted,
                genAttempts, retryState, reservedAttempt, reservedPrevRetry,
                hasEvidence, sendsInCurrentGen, workerPc, workerGen,
                unapprovedSendError, staleCommitError
             >>
       ELSE
          \* Same generation after acknowledge_unknown: accepted_unknown is final (settlement.rs:132).
          /\ staleWorkerGen' = [staleWorkerGen EXCEPT ![j] = 0]
          /\ UNCHANGED <<
                jobState, jobDeleted, jobGen, jobMaxRetries, reqState,
                reqHasResponse, approvalStarted, genAttempts, retryState,
                reservedAttempt, reservedPrevRetry, unknownCount, lastAttemptState,
                hasEvidence, sendsInCurrentGen, attemptSettled, workerPc,
                workerGen, unapprovedSendError, staleCommitError, doubleSettleError
             >>

StaleWorkerReturn == \E j \in Jobs : StaleWorkerReturnJob(j)

(* Terminal stutter so TLC NoDeadlock detects any real non-terminal deadlock *)
Done == TerminalState /\ UNCHANGED vars

Next ==
    \/ Approve
    \/ Reserve
    \/ DeferForPacing
    \/ ReleaseUnsent
    \/ ValidateDispatch
    \/ TransportSend
    \/ Handle429
    \/ RejectHttp
    \/ MarkUnknownFromHttp
    \/ SaveEvidence
    \/ SettleValid
    \/ SettleRejected
    \/ Pause
    \/ Cancel
    \/ AcknowledgeUnknown
    \/ RetireJob
    \/ CrashAndRecover
    \/ ExternalMarkUnknown
    \/ StaleWorkerReturn
    \/ Done

Spec == Init /\ [][Next]_vars

(* Bound total approval generations across 2-job configs so TLC stays fast and exhaustive *)
TotalGenConstraint ==
    IF Cardinality(Jobs) = 1 THEN TRUE
    ELSE LET j1 == CHOOSE x \in Jobs : TRUE
             j2 == CHOOSE x \in Jobs : x # j1
         IN jobGen[j1] + jobGen[j2] <= 2

(* ==================== Safety Invariants ==================== *)

TypeOK ==
    /\ jobState \in [Jobs -> {"prepared","approved","paused","needs_review","completed","cancelled"}]
    /\ jobDeleted \in [Jobs -> BOOLEAN]
    /\ jobGen \in [Jobs -> 0..MaxGen]
    /\ jobMaxRetries \in [Jobs -> {0, MaxRetries}]
    /\ reqState \in [Jobs -> {"pending","reserved","completed","failed","unknown","needs_review"}]
    /\ reqHasResponse \in [Jobs -> BOOLEAN]
    /\ approvalStarted \in [Jobs -> 0..(MaxRetries + 1)]
    /\ genAttempts \in [Jobs -> 0..(MaxRetries + 1)]
    /\ retryState \in [Jobs -> {"none","waiting","retrying","deferred","exhausted"}]
    /\ reservedAttempt \in [Jobs -> {"none","unsent","dispatched"}]
    /\ lastAttemptState \in [Jobs -> {"none","reserved","settled","released","rejected_http","rejected_429","unknown","accepted_unknown"}]
    /\ workerPc \in [Jobs -> {"idle","preflight","authorized","awaiting_http","evidence_saved"}]
    /\ workerGen \in [Jobs -> 0..MaxGen]
    /\ staleWorkerGen \in [Jobs -> 0..MaxGen]

\* At most one attempt across all jobs and both providers holds the outbound reserved slot.
AtMostOneReserved ==
    Cardinality({j \in Jobs : reservedAttempt[j] # "none"}) <= 1

\* Every HTTP send follows committed dispatch authorization and obeys the approved retry/attempt caps.
NoUnapprovedOrExcessSend ==
    /\ ~unapprovedSendError
    /\ \A j \in Jobs :
        /\ (jobGen[j] > 0 => sendsInCurrentGen[j] <= jobMaxRetries[j] + 1)
        /\ (jobGen[j] > 0 => genAttempts[j] <= jobMaxRetries[j] + 1)
        /\ (sendsInCurrentGen[j] > 0 => jobGen[j] > 0)

\* An unresolved unknown outcome blocks any reserved attempt on the same provider.
UnknownBlocksSameProvider ==
    \A j \in Jobs :
        (reservedAttempt[j] # "none") => ~HasUnknownOnProvider(ProviderOf[j])

\* Automatic retries within one approval require opted-in retry policy and follow an observed 429.
RetryOnlyAfter429 ==
    \A j \in Jobs :
        /\ (approvalStarted[j] > 1 => jobMaxRetries[j] > 0)
        /\ (retryState[j] = "waiting" => lastAttemptState[j] = "rejected_429" /\ jobMaxRetries[j] > 0)

\* A durable retry_state of 'retrying' must correspond to a currently reserved retry attempt.
RetryingRequiresReservedAttempt ==
    \A j \in Jobs :
        retryState[j] = "retrying" => (approvalStarted[j] >= 2 /\ reservedAttempt[j] # "none")

\* Every dispatched attempt settles at most once and completed requests are never re-reserved.
OnceOnlySettlement ==
    /\ ~doubleSettleError
    /\ \A j \in Jobs :
        /\ (reqState[j] = "completed" => reservedAttempt[j] = "none")
        /\ (reqHasResponse[j] => reqState[j] = "completed" /\ ~jobDeleted[j])

\* No live worker may belong to a superseded approval generation or survive retirement.
GenerationFence ==
    /\ ~staleCommitError
    /\ \A j \in Jobs :
        /\ (workerPc[j] # "idle" => workerGen[j] = jobGen[j] /\ reservedAttempt[j] # "none")
        /\ (reservedAttempt[j] # "none" => ~jobDeleted[j])

\* Deleted/retired jobs hold no active approval, reservation, evidence, or unresolved unknown hold.
RetirementSafety ==
    \A j \in Jobs :
        jobDeleted[j] =>
            /\ jobState[j] = "cancelled"
            /\ jobGen[j] = 0
            /\ reservedAttempt[j] = "none"
            /\ unknownCount[j] = 0
            /\ ~reqHasResponse[j]
            /\ ~hasEvidence[j]

=============================================================================
