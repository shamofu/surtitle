export const title = "Surtitle paid AI dispatch ledger";

export const colors = {
  idle: "blue",
  active: "orange",
  hold: "yellow",
  done: "teal",
  retired: "tan",
};

function describeJob(v, j) {
  if (v.jobDeleted[j]) return "Retired";
  const js = v.jobState[j];
  const u = v.unknownCount[j] > 0;
  const pc = v.workerPc[j];
  const stale = v.staleWorkerGen[j] > 0;
  if (v.retryState[j] === "retrying" && v.reservedAttempt[j] === "none") {
    return "Stale retrying (no active claim)";
  }
  if (u) {
    return stale ? "Unknown outcome (late worker)" : "Unknown outcome hold";
  }
  if (pc === "preflight") return "Reserved (preflight)";
  if (pc === "authorized") return "Authorized (pre-HTTP)";
  if (pc === "awaiting_http") return "In flight (HTTP)";
  if (pc === "evidence_saved") return "Evidence saved";
  if (js === "prepared") return "Prepared";
  if (js === "approved") {
    if (v.retryState[j] === "waiting") return "Approved (429 retry waiting)";
    return "Approved (ready)";
  }
  if (js === "paused") return "Paused";
  if (js === "needs_review") return "Needs review";
  if (js === "completed") return "Completed";
  if (js === "cancelled") return "Cancelled";
  return js;
}

export const state = (v) => {
  const jobs = Object.keys(v.jobState).sort();
  if (jobs.length === 1) return describeJob(v, jobs[0]);
  const out = {};
  for (const j of jobs) out[j] = describeJob(v, j);
  return out;
};

export const group = (v) => {
  const jobs = Object.keys(v.jobState);
  if (jobs.some((j) => v.unknownCount[j] > 0)) return "hold";
  if (jobs.some((j) => v.workerPc[j] !== "idle")) return "active";
  if (jobs.every((j) => v.jobDeleted[j])) return "retired";
  if (jobs.every((j) => v.jobState[j] === "completed" || v.jobState[j] === "cancelled")) return "done";
  return "idle";
};

export const step = (action, from, to) => {
  switch (action) {
    case "Approve":
    case "ApproveJob": return "user approves send";
    case "Reserve":
    case "ReserveJob": return "worker reserves slot";
    case "DeferForPacing":
    case "DeferForPacingJob": return "pacing defers unsent claim";
    case "ReleaseUnsent":
    case "ReleaseUnsentJob": return "preflight fails before send";
    case "ValidateDispatch":
    case "ValidateDispatchJob": return "ledger records dispatch";
    case "TransportSend":
    case "TransportSendJob": return "HTTP request sent";
    case "Handle429":
    case "Handle429Job": return "provider returns 429";
    case "RejectHttp":
    case "RejectHttpJob": return "provider rejects request (4xx)";
    case "MarkUnknownFromHttp":
    case "MarkUnknownFromHttpJob": return "transport or usage uncertain";
    case "SaveEvidence":
    case "SaveEvidenceJob": return "transcript evidence saved";
    case "SettleValid":
    case "SettleValidJob": return "response settled valid";
    case "SettleRejected":
    case "SettleRejectedJob": return "invalid output settled";
    case "Pause":
    case "PauseJob": return "user pauses job";
    case "Cancel":
    case "CancelJob": return "user cancels job";
    case "AcknowledgeUnknown":
    case "AcknowledgeUnknownJob": return "user acknowledges unknown";
    case "RetireJob":
    case "RetireOneJob": return "user deletes retired job";
    case "CrashAndRecover": return "process crashes and recovers";
    case "ExternalMarkUnknown":
    case "ExternalMarkUnknownJob": return "external timeout marks unknown";
    case "StaleWorkerReturn":
    case "StaleWorkerReturnJob": return "late worker returns";
    case "Done": return "finished";
    default: return action;
  }
};
