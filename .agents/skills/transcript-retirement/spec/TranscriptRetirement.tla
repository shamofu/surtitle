---------------------- MODULE TranscriptRetirement ----------------------
EXTENDS Naturals, Sequences

(* One job, one saved transcript_review row, one stable media/generation.
   Each write is a separate SQLite commit. An abort or process exit loses
   the position in cleanup, never a committed row. *)
VARIABLES ledger, source, drafts, edited, pc
vars == <<ledger, source, drafts, edited, pc>>

Init ==
    /\ ledger = "live"
    /\ source = TRUE
    /\ drafts = <<>>
    /\ edited = FALSE
    /\ pc = "idle"

\* crates/ai/src/ledger/deletion.rs:retire_jobs commits the tombstone and ticket together.
RetireJobs ==
    /\ ledger = "live"
    /\ ledger' = "pending"
    /\ pc' = "detach"
    /\ UNCHANGED <<source, drafts, edited>>

\* crates/core/src/store/transcript.rs:detach_ai_result inserts by stable ID.
\* A retry reads the current source again. ON CONFLICT(id) DO NOTHING keeps edits.
DetachAiResult ==
    /\ pc = "detach"
    /\ drafts' = IF source /\ drafts = <<>> THEN <<"original">> ELSE drafts
    /\ pc' = "remove"
    /\ UNCHANGED <<ledger, source, edited>>

\* crates/core/src/workspace.rs:remove_retired_review_inputs
RemoveReviewInput ==
    /\ pc = "remove"
    /\ source' = FALSE
    /\ pc' = "finish"
    /\ UNCHANGED <<ledger, drafts, edited>>

\* crates/ai/src/ledger/deletion.rs:finish_job_cleanup removes the pending ticket.
FinishJobCleanup ==
    /\ pc = "finish"
    /\ ledger' = "complete"
    /\ pc' = "idle"
    /\ UNCHANGED <<source, drafts, edited>>

\* crates/desktop/src/application/transcript/deletion.rs:cleanup can fail between
\* commits, including while cleaning files after the workspace transaction.
Interrupt ==
    /\ pc # "idle"
    /\ pc' = "idle"
    /\ UNCHANGED <<ledger, source, drafts, edited>>

\* crates/desktop/src/application/transcript/deletion.rs:recover scans pending tickets.
Recover ==
    /\ ledger = "pending"
    /\ pc = "idle"
    /\ pc' = "detach"
    /\ UNCHANGED <<ledger, source, drafts, edited>>

\* crates/core/src/store/editor_drafts.rs:save_editor_draft. The learning DB
\* lock spans both detach and removal. A failed cleanup releases the lock.
EditDraft ==
    /\ pc \in {"idle", "finish"}
    /\ drafts = <<"original">>
    /\ drafts' = <<"edited">>
    /\ edited' = TRUE
    /\ UNCHANGED <<ledger, source, pc>>

Done == ledger = "complete" /\ UNCHANGED vars

Next == RetireJobs \/ DetachAiResult \/ RemoveReviewInput \/ FinishJobCleanup
        \/ Interrupt \/ Recover \/ EditDraft \/ Done
Spec == Init /\ [][Next]_vars

InputSurvives == source \/ \E i \in DOMAIN drafts : drafts[i] = IF edited THEN "edited" ELSE "original"
AtMostOneDraft == Len(drafts) <= 1
EditSurvives == edited => drafts = <<"edited">>
CleanupComplete == ledger = "complete" => (~source /\ Len(drafts) = 1)
=========================================================================
