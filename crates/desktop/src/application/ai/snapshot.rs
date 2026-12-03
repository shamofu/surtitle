use super::*;

pub fn get_app_snapshot(state: AppState) -> std::result::Result<AppSnapshot, String> {
    (|| {
        let activity = ai_snapshot(&state)?;
        let (media, cards, candidates, generation) = {
            let db = lock(&state.db)?;
            (
                db.list_media()?,
                db.list_cards()?,
                db.study_candidates()?,
                db.learning_generation()?,
            )
        };
        Ok(AppSnapshot {
            candidates,
            recently_watched: lock(&state.workspace)?.recent_watches(&generation)?,
            learning_generation: generation,
            available_card_audio: cards
                .iter()
                .flat_map(|card| &card.examples)
                .filter(|example| {
                    example
                        .audio_path
                        .as_deref()
                        .is_some_and(crate::application::media_tools::saved_audio_available)
                })
                .map(|example| example.id.clone())
                .collect(),
            media,
            cards,
            tools: crate::application::tool_runtime::statuses(&state)?,
            settings: state.settings()?,
            jobs: activity.jobs,
            prepared_requests: activity.prepared_requests,
            usage: activity.usage,
        })
    })()
    .map_err(err)
}

struct AiActivity {
    jobs: Vec<JobSummary>,
    prepared_requests: Vec<PreparedRequest>,
    usage: std::collections::BTreeMap<surtitle_core::AiProvider, ProviderUsageSummary>,
}

fn ai_snapshot(state: &AppState) -> Result<AiActivity> {
    let p = state.preferences.read()?.clone();
    let summaries = [
        surtitle_core::AiProvider::Vertex,
        surtitle_core::AiProvider::Openai,
    ]
    .into_iter()
    .map(|provider| Ok((provider, state.ai.summary_for(provider)?)))
    .collect::<Result<Vec<_>>>()?;
    let unknown_jobs: std::collections::HashSet<_> = summaries
        .iter()
        .flat_map(|(_, summary)| summary.unknown_attempts.iter())
        .map(|a| a.job_id.as_str())
        .collect();
    let (prepared, jobs): (Vec<_>, _) = state
        .ai
        .list_jobs()?
        .into_iter()
        .partition(|q| q.state == "prepared");
    let prepared_requests = prepared
        .into_iter()
        .map(|q| PreparedRequest {
            media_id: q.binding.media_id,
            id: q.id,
            title: q.title,
            model: q.execution.model_id,
        })
        .collect();
    let jobs = jobs.into_iter()
            .map(|q| {
                let has_audio = q.requests.iter().any(|request| request.audio_duration_ms > 0);
                let has_transcript_result = has_audio && state.ai.has_transcript_result(&q.id)?;
                let applied = has_audio && (lock(&state.db)?.transcript_adopted(&q.id, &q.digest)?.is_some()
                    || state.ai.transcript_application_recorded(&q.id, &q.digest)?);
                let plan = state.ai.prepared_job(&q.id)?;
                let automatic = has_audio && plan.apply_policy == TranscriptApplyPolicy::Auto;
                let skip_rejected = plan.text_failure_policy == TextFailurePolicy::SkipRejected;
                let transcript_review = has_transcript_result && !applied && !automatic;
                let transcription_ranges = if has_audio {
                    // Damaged or unavailable local preparation metadata must
                    // not hide the library or the independently stored ledger.
                    crate::application::transcript::automatic::progress_ranges(state, &q.id).unwrap_or_default()
                } else { Vec::new() };
                let saved = saved_results(state, &q.id)?;
                let pending_results = saved.iter().filter(|result| !result.applied).count();
                let result_state = if applied {
                    if crate::application::transcript::automatic::applied_has_warnings(state, &q.id)? {
                        JobResultState::AppliedWithWarnings
                    } else {
                        JobResultState::Applied
                    }
                } else if has_transcript_result || pending_results > 0 {
                    JobResultState::Ready
                } else if !saved.is_empty() {
                    // Each saved translation has a matching committed learning-store receipt.
                    JobResultState::Applied
                } else if q.request_counts.succeeded > 0 && plan.requests.iter().any(|task|
                    matches!(task, RequestTask::Vocabulary { .. } | RequestTask::Explanation { .. })) {
                    JobResultState::Received
                } else {
                    JobResultState::None
                };
                let issue = state.ai.job_issue(&q.id)?;
                let retry = state.ai.retry_status(&q.id)?;
                let pacing = state.ai.pacing_status(&q.id)?;
                let context = p.quotes.get(&q.id);
                let status = if unknown_jobs.contains(q.id.as_str()) {
                    "unknown"
                } else if applied {
                    "completed"
                } else {
                    match q.state.as_str() {
                        "completed" => "completed",
                        "cancelled" => "cancelled",
                        "approved" => "running",
                        "paused" => "paused",
                        "prepared" => "queued",
                        _ => "failed",
                    }
                };
                let execution_outcome = execution_outcome(&q, status, skip_rejected, issue.as_ref());
                let (ja, en) = match issue.as_ref().map(|issue| issue.code.as_str()) {
                    Some("credentials") => ("認証設定を確認してください。", "Check your credentials."),
                    Some("credit_exhausted") => ("このサービスの利用枠に達しました。設定と送信履歴を確認してください。", "The service quota was reached. Check the service settings and send history."),
                    Some("provider") if status == "paused" && issue.as_ref().is_some_and(|issue| issue.http_status == Some(429)) => ("一時停止しました（利用制限 HTTP 429）。残りの処理を確認できます。", "Paused after a rate limit (HTTP 429). Review the remaining work."),
                    Some("provider") if status == "cancelled" && issue.as_ref().is_some_and(|issue| issue.http_status == Some(429)) => ("キャンセルしました（利用制限 HTTP 429）。", "Cancelled after a rate limit (HTTP 429)."),
                    Some("provider") if status == "unknown" && issue.as_ref().is_some_and(|issue| issue.http_status == Some(429)) => ("利用制限（HTTP 429）で停止しました。結果不明の送信を確認してください。", "Stopped after a rate limit (HTTP 429). Review the unknown attempt."),
                    Some("provider") if issue.as_ref().is_some_and(|issue| issue.http_status == Some(429)) => ("混雑・利用制限（HTTP 429）で停止しました。残りの処理を確認して再開できます。", "Stopped by congestion or a usage limit (HTTP 429). Review the remaining work to resume."),
                    Some("provider") => ("サービスがリクエストを受け付けませんでした。モデルとプロジェクトの設定を確認してください。", "The service rejected the request. Check the model and project settings."),
                    Some("source_changed") => ("元の動画または字幕が変更されています。", "The source media or subtitles changed."),
                    Some("local_apply") => ("結果は受信済みですが、字幕への反映に失敗しました。追加送信せずに反映を再試行できます。", "Results were received but could not be applied. Retry applying without another request."),
                    Some("invalid_output") => ("応答を確定できませんでした。処理の詳細を確認してください。", "The response could not be finalized. Review the job details."),
                    Some("output_limit") => ("出力上限に達しました。対象範囲や出力設定を見直して準備し直せます。", "The output limit was reached. Adjust the source range or output settings and prepare again."),
                    Some("output_blocked") => ("サービスがこの応答を返せなかったため、結果を確定できませんでした。対象の内容を確認してください。", "The provider blocked this response. Review the selected source."),
                    Some("output_incomplete") => ("応答が完了していないため、結果を確定できませんでした。受信した途中の内容は処理の詳細で確認できます。", "The response was incomplete. Its unfinished content is available in the processing details."),
                    Some("output_json" | "output_fields") => ("応答が必要な形式を満たさず、結果を確定できませんでした。受信内容と利用記録は処理の詳細で確認できます。", "The response did not match the required format. Check its received content and usage in the processing details."),
                    Some("output_source") => ("応答の表現または出典が選択した字幕と一致せず、結果を確定できませんでした。対象の表現と字幕を確認してください。", "The expression or citations did not match the selected subtitles. Review the selected phrase and source."),
                    _ => match status {
                    "unknown" => ("この送信の結果は不明です。再実行には別の承認が必要です。", "The outcome of this send is unknown. Retrying requires separate approval."),
                    "paused" => ("一時停止しています。続行には残りの処理の承認が必要です。", "Paused. Approve the remaining work to continue."),
                    "failed" => ("処理または元字幕を確認してください。", "Review the job or source subtitles."),
                    _ if pending_results > 0 => ("受信済み翻訳を保存しています。確認して適用できます。追加送信はありません。", "Received translations are saved. Review and apply them without another request."),
                    "queued" => ("実行の承認を待っています。", "Waiting for your approval."),
                    "completed" if applied => ("文字起こしが完了しました。字幕はそのまま使えます。", "Transcription is complete. Your subtitles are ready to use."),
                    "completed" if transcript_review => ("結果を受信しました。字幕への反映を確認してください。", "Results received. Review them to apply the subtitles."),
                    "completed" => ("承認された処理が完了しました。", "The approved work is complete."),
                    "cancelled" => ("キャンセルしました。", "Cancelled."),
                    _ if automatic => ("文字起こし中です。届いた字幕から学習できます。", "Transcribing. You can study the subtitles as they arrive."),
                    _ => ("承認された範囲を処理しています。", "Processing the approved scope."),
                    },
                };
                let needs_attention = issue.is_some() || pending_results > 0 || transcript_review
                    || ["unknown", "paused", "failed", "queued"].contains(&status);
                let (ja, en) = match retry.as_ref().map(|retry| retry.state.as_str()) {
                    Some("waiting") if status == "running" => ("混雑・利用制限（HTTP 429）のため待機しています。同じ区間を再試行します。", "Waiting after congestion or a usage limit (HTTP 429). The same section will be retried."),
                    Some("retrying") if status == "running" => ("混雑・利用制限（HTTP 429）が発生した区間を再試行しています。", "Retrying the section that received HTTP 429."),
                    Some("exhausted") if status == "failed" => ("処理または元字幕を確認してください。", "Review the job or source subtitles."),
                    Some("deferred") if status == "failed" => ("処理または元字幕を確認してください。", "Review the job or source subtitles."),
                    _ if status == "running" && pacing.as_ref().is_some_and(|pacing| pacing.slowed) => ("混雑を避けるため、次の送信を待っています。", "Waiting before the next send to reduce congestion."),
                    _ if status == "running" && pacing.is_some() => ("次の送信まで待機しています。", "Waiting before sending the next request."),
                    _ => (ja, en),
                };
                let (ja, en) = if skip_rejected && status == "running" && q.request_counts.rejected > 0 {
                    ("取得できなかった区間を記録し、残りの区間を処理しています。", "Skipped a rejected response and continued with the remaining sections.")
                } else if execution_outcome.as_deref() == Some("partial") {
                    ("全区間の処理が終了しました。一部の結果を取得できませんでしたが、成功した結果は使えます。", "All sections were processed. Some responses could not be finalized; successful results are available.")
                } else { (ja, en) };
                let (ja, en) = if status == "running" && pacing.is_none() && retry.is_none() && state.ai_session.dispatch.is_waiting(&q.id) {
                    ("順番を待っています。実行中の区間が終わると処理します。", "Queued. Processing continues after the current request finishes.")
                } else { (ja, en) };
                let message = if p.settings.locale == "ja" { ja } else { en }.to_owned();
                let processed = if skip_rejected { q.request_counts.succeeded + q.request_counts.rejected } else { q.completed_requests };
                Ok(JobSummary {
                    provider: q.execution.provider,
                    usage: q.usage,
                id: q.id,
                    media_id: Some(q.binding.media_id),
                    kind: context.map(|c| c.kind.clone()).unwrap_or(q.title),
                    status: status.into(),
                    progress: processed as f64 / q.requests.len().max(1) as f64,
                    request_counts: q.request_counts,
                    execution_outcome,
                    message: Some(message),
                    created_at: utc_time(q.created_at_ms),
                    pending_results,
                    transcript_review,
                    has_transcript_result,
                    needs_attention,
                    result_state,
                    issue,
                    automatic_transcript: automatic,
                    transcription_ranges,
                    retry,
                    pacing,
                })
            })
            .collect::<Result<Vec<_>>>()?;
    let job_meta: std::collections::HashMap<String, (String, Option<String>, String)> = state
        .ai
        .list_jobs()?
        .into_iter()
        .map(|q| {
            let context = p.quotes.get(&q.id);
            let kind = context
                .map(|c| c.kind.clone())
                .unwrap_or_else(|| q.title.clone());
            (q.id, (q.title, Some(q.binding.media_id), kind))
        })
        .collect();
    let usage = summaries
        .into_iter()
        .map(|(provider, summary)| {
            let unknown_attempts = summary
                .unknown_attempts
                .into_iter()
                .map(|a| {
                    let (job_title, media_id, kind) = job_meta
                        .get(&a.job_id)
                        .cloned()
                        .unwrap_or_else(|| (String::new(), None, String::new()));
                    UnknownAttemptSummary {
                        id: a.id,
                        job_id: a.job_id,
                        ordinal: a.ordinal,
                        created_at: utc_time(a.created_at_ms),
                        job_title,
                        media_id,
                        kind,
                    }
                })
                .collect();
            let usage = ProviderUsageSummary {
                totals: summary.totals,
                unknown_attempts,
            };
            (provider, usage)
        })
        .collect();
    Ok(AiActivity {
        jobs,
        prepared_requests,
        usage,
    })
}

fn execution_outcome(
    quote: &JobQuote,
    status: &str,
    skip_rejected: bool,
    issue: Option<&JobIssue>,
) -> Option<String> {
    let counts = &quote.request_counts;
    Some(
        match status {
            "queued" => return None,
            "running" => "running",
            "completed" => "complete",
            "paused" | "cancelled" | "unknown" => "stopped",
            _ if skip_rejected
                && counts.rejected > 0
                && counts.pending == 0
                && counts.in_flight == 0
                && issue
                    .is_none_or(|issue| OutputFailureReason::from_code(&issue.code).is_some()) =>
            {
                if counts.succeeded > 0 {
                    "partial"
                } else {
                    "failed"
                }
            }
            _ if counts.pending > 0
                || counts.in_flight > 0
                || issue
                    .is_some_and(|issue| OutputFailureReason::from_code(&issue.code).is_none()) =>
            {
                "stopped"
            }
            _ => "failed",
        }
        .into(),
    )
}
