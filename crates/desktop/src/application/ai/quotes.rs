use super::*;

pub(super) fn utc_time(ms: i64) -> String {
    surtitle_core::datetime::format_utc(
        surtitle_core::datetime::from_unix_millis(ms).unwrap_or(time::OffsetDateTime::UNIX_EPOCH),
    )
}

pub(crate) fn quote_for_ui(state: &AppState, quote: JobQuote, is_retry: bool) -> Result<AiQuote> {
    quote_for_ui_with_policy(state, quote, is_retry, true)
}

impl QuoteSubtitles {
    fn from_blocks(blocks: impl Iterator<Item = Arc<SubtitleBlock>>) -> Self {
        fn span<'a>(mut cues: impl Iterator<Item = &'a SourceCue>) -> Option<SubtitleSpan> {
            let first = cues.next()?;
            let mut span = SubtitleSpan {
                count: 1,
                start_ms: first.start_ms,
                end_ms: first.end_ms,
            };
            for cue in cues {
                span.count += 1;
                span.start_ms = span.start_ms.min(cue.start_ms);
                span.end_ms = span.end_ms.max(cue.end_ms);
            }
            Some(span)
        }

        let blocks: Arc<[_]> = blocks.collect();
        Self {
            targets: span(blocks.iter().flat_map(|block| &block.targets)),
            surrounding: span(blocks.iter().flat_map(|block| &block.surrounding)),
            blocks,
        }
    }
}

pub(super) fn quote_for_ui_with_policy(
    state: &AppState,
    quote: JobQuote,
    is_retry: bool,
    include_retry: bool,
) -> Result<AiQuote> {
    let p = state.preferences.read()?;
    let context = p
        .quotes
        .get(&quote.id)
        .context("quote context is missing")?
        .clone();
    let japanese = p.settings.locale == "ja";
    let ai_configuration_generation = p.quote_generations.get(&quote.id).copied().unwrap_or(0);
    let credential_configured = p.credential_id.is_some() && p.settings.credential_configured;
    let selection_changed = quote.state == "prepared"
        && ai_configuration_generation != p.settings.ai_configuration_generation;
    drop(p);
    let tr = |ja: &str, en: &str| {
        if japanese {
            ja.to_owned()
        } else {
            en.to_owned()
        }
    };
    let summary = state.ai.summary()?;
    let now = surtitle_core::datetime::now_ms();
    let retry_not_before = state.ai.retry_not_before(&quote.id)?;
    let retry_policy = if include_retry {
        state.ai.transcription_retry_policy(&quote.id)?
    } else {
        None
    };
    let multiplier = retry_policy
        .as_ref()
        .map_or(1, |policy| u64::from(policy.max_retries) + 1);
    let remaining: Vec<_> = quote
        .requests
        .iter()
        .filter(|r| quote.remaining_ordinals.binary_search(&r.ordinal).is_ok())
        .collect();
    let adopted = lock(&state.db)?
        .transcript_adopted(&quote.id, &quote.digest)?
        .is_some();
    let reason = if adopted {
        Some(tr(
            "このジョブの字幕は採用済みです。追加送信は行いません。",
            "Subtitles from this job have been adopted. Further sending is disabled.",
        ))
    } else if selection_changed {
        Some(tr(
            "AI設定が変更されました。送信内容をもう一度確認してください。",
            "AI settings changed. Prepare and review the request again.",
        ))
    } else if !credential_configured {
        Some(tr(
            "設定でこのサービスの認証情報を登録してください。",
            "Configure credentials for this service in Settings.",
        ))
    } else if now > quote.quote_expires_at_ms {
        Some(tr(
            "承認の有効期限を過ぎました。送信内容をもう一度確認してください。",
            "The approval window expired. Prepare and review the request again.",
        ))
    } else if remaining.is_empty() {
        Some(tr(
            "全応答を受信済みです。保存済み結果を確認してください。",
            "All responses were received. Review the saved results.",
        ))
    } else if !["prepared", "paused", "needs_review"].contains(&quote.state.as_str()) {
        Some(tr(
            "このジョブは実行中または終了しています。",
            "This job is already running or finished.",
        ))
    } else if summary
        .unknown_attempts
        .iter()
        .any(|attempt| attempt.state == "unknown")
    {
        Some(tr(
            "結果不明の要求を先に確認してください。",
            "Acknowledge requests with unknown outcomes first.",
        ))
    } else {
        retry_not_before.filter(|at| *at > now).map(|at| {
            tr(
                &format!(
                    "混雑・利用制限（HTTP 429）のため、{} 以降に残りの処理を承認してください。",
                    utc_time(at)
                ),
                &format!(
                    "HTTP 429 requires waiting. Approve the remaining work after {}.",
                    utc_time(at)
                ),
            )
        })
    };
    let mut warnings = if context.kind == "transcribe" {
        Vec::new()
    } else {
        vec![tr(
            "モデルの品質は保証されません。生成された内容を確認して利用してください。",
            "Model quality is not guaranteed. Review generated content before using it.",
        )]
    };
    let prepared = state.ai.prepared_job(&quote.id)?;
    if let Some(RequestTask::Decision { card, .. }) = prepared.requests.first() {
        warnings.push(tr(
            "Decision 2 に原文を送って判定します。判定後の生成は別途確認します。",
            "Decision 2 will classify the source text. Generating notes requires separate approval.",
        ));
        if let Some(query) = card {
            warnings.push(format!(
                "{}
{}
{}
{}",
                tr("送信するカード内容", "Card content to send"),
                query.term,
                query.meaning,
                query.example
            ));
        }
    } else if context.kind == "study" {
        warnings.push(tr(
            "場面の訳と使い方をまとめて生成します。元字幕は変更しません。",
            "Generate translations and usage notes together. Source subtitles will stay unchanged.",
        ));
    }
    let focus_term = prepared.requests.iter().find_map(|task| match task {
        RequestTask::Explanation { term, .. } => Some(term.clone()),
        RequestTask::SceneStudy { focus, .. } => focus.clone(),
        _ => None,
    });
    let translation_target = prepared.requests.iter().find_map(|request| match request {
        RequestTask::Translation {
            target_language, ..
        } => Some(target_language.clone()),
        RequestTask::SceneStudy {
            explanation_language,
            ..
        } => Some(explanation_language.clone()),
        _ => None,
    });
    let example_card_id = prepared.requests.first().and_then(|task| match task {
        RequestTask::Decision {
            card: Some(card), ..
        } => Some(card.card_id.clone()),
        _ => None,
    });
    let blocks: Vec<_> = prepared
        .requests
        .into_iter()
        .enumerate()
        .map(|(ordinal, task)| match task {
            RequestTask::Decision { scenes, .. } => Some(Arc::new(SubtitleBlock {
                ordinal: ordinal as u32,
                targets: scenes.into_iter().flat_map(|s| s.cues).collect(),
                surrounding: Vec::new(),
            })),
            RequestTask::SceneStudy { scenes, .. } => Some(Arc::new(SubtitleBlock {
                ordinal: ordinal as u32,
                surrounding: scenes
                    .iter()
                    .flat_map(|s| s.before.iter().chain(&s.after))
                    .cloned()
                    .collect(),
                targets: scenes.into_iter().flat_map(|s| s.cues).collect(),
            })),
            RequestTask::Vocabulary {
                cues, context_cues, ..
            }
            | RequestTask::Explanation {
                cues, context_cues, ..
            }
            | RequestTask::Translation {
                cues, context_cues, ..
            } => Some(Arc::new(SubtitleBlock {
                ordinal: ordinal as u32,
                targets: cues,
                surrounding: context_cues,
            })),
            _ => None,
        })
        .collect();
    let subtitles_for = |requests: &[&RequestScope]| {
        QuoteSubtitles::from_blocks(
            requests
                .iter()
                .filter_map(|r| blocks[r.ordinal as usize].clone()),
        )
    };
    let subtitles = subtitles_for(&remaining);
    let approved = state.ai.approved_request_scope(&quote.id)?;
    let approval_recorded = approved.is_some();
    let original_only = || {
        // Jobs preceding per-approval scopes retain their frozen plan and responses.
        // Original totals are available even when the reviewed retry scope is unknown.
        (quote.completed_requests > 0 || quote.usage.started_sends > 0)
            .then(|| (quote.requests.iter().map(|r| r.ordinal).collect(), 0))
    };
    let approved_scope = approved
        .or_else(original_only)
        .map(|(ordinals, max_retries)| {
            let accepted = quote
                .requests
                .iter()
                .filter(|r| ordinals.binary_search(&r.ordinal).is_ok())
                .collect::<Vec<_>>();
            ApprovedQuoteScope {
                approval_recorded,
                plan_subtitles: QuoteSubtitles::from_blocks(blocks.iter().flatten().cloned()),
                plan_request_count: blocks.len(),
                subtitles: subtitles_for(&accepted),
                request_count: accepted.len(),
                send_duration_ms: accepted.iter().map(|r| r.audio_duration_ms).sum(),
                total_output_tokens: accepted
                    .iter()
                    .map(|r| u64::from(r.max_output_tokens))
                    .sum(),
                max_retries,
            }
        });
    let apply_policy = prepared.apply_policy;
    Ok(AiQuote {
        example_card_id,
        approved_scope,
        translation_target,
        ai_configuration_generation,
        id: quote.id,
        digest: quote.digest,
        media_id: context.media_id,
        kind: context.kind,
        start_ms: context.start_ms,
        end_ms: context.end_ms,
        model: quote.execution.model_id,
        location: quote.execution.location,
        max_output_tokens: quote.execution.max_output_tokens,
        total_output_tokens: remaining
            .iter()
            .map(|r| u64::from(r.max_output_tokens))
            .sum(),
        request_count: remaining.len(),
        send_duration_ms: remaining.iter().map(|r| r.audio_duration_ms).sum(),
        maximum_request_count: remaining.len() * multiplier as usize,
        maximum_send_duration_ms: remaining.iter().map(|r| r.audio_duration_ms).sum::<u64>()
            * multiplier,
        maximum_total_output_tokens: remaining
            .iter()
            .map(|r| u64::from(r.max_output_tokens))
            .sum::<u64>()
            * multiplier,
        retry_policy,
        expires_at: utc_time(quote.quote_expires_at_ms),
        warnings,
        can_approve: reason.is_none(),
        blocked_reason: reason,
        is_retry,
        focus_term,
        apply_policy,
        subtitles,
        skipped_unusable_cues: 0,
    })
}

pub async fn create_quote(
    state: AppState,
    request: QuoteRequest,
) -> std::result::Result<AiQuote, String> {
    async {
        let _transition = state.preferences.settings_transition()?;
        ensure!(
            request.end_ms > request.start_ms,
            "select a nonempty time range"
        );
        ensure!(
            request.kind != "transcribe",
            "Prepare local audio before creating a transcription quote"
        );
        let (media, all) = {
            let db = lock(&state.db)?;
            (
                db.media(&request.media_id)?,
                db.list_segments(&request.media_id)?,
            )
        };
        let to_source = |s: &surtitle_core::SubtitleSegment| SourceCue {
            id: s.id.clone(),
            start_ms: s.start_ms,
            end_ms: s.end_ms,
            text: s.text.clone(),
        };
        let is_usable = |s: &surtitle_core::SubtitleSegment| {
            surtitle_core::is_usable_subtitle_status(&s.status) && !s.text.trim().is_empty()
        };
        let all_usable: Vec<SourceCue> =
            all.iter().filter(|s| is_usable(s)).map(to_source).collect();
        let selected_ids = request
            .source_cue_ids
            .iter()
            .collect::<std::collections::HashSet<_>>();
        let in_range: Vec<_> = all
            .iter()
            .filter(|s| {
                s.start_ms < request.end_ms
                    && s.end_ms > request.start_ms
                    && (selected_ids.is_empty() || selected_ids.contains(&s.id))
            })
            .collect();
        ensure!(
            selected_ids.is_empty() || in_range.len() == selected_ids.len(),
            "選択した字幕が変更されました。 / The selected subtitles have changed."
        );
        let cues: Vec<SourceCue> = in_range
            .iter()
            .copied()
            .filter(|s| is_usable(s))
            .map(to_source)
            .collect();
        let skipped_unusable = in_range.len().saturating_sub(cues.len());
        ensure!(
            !cues.is_empty(),
            "選択範囲に利用可能な字幕がありません。 / No usable subtitles in the selected range."
        );
        let p = state.preferences.read()?.clone();
        crate::application::models::verify_ai_selection(
            &p.settings,
            request.ai_configuration_generation,
        )?;
        let generation = p.settings.ai_configuration_generation;
        let credential = p.credential_id.clone().context(
            "設定でこのサービスの認証情報を登録してください / Configure this service in Settings",
        )?;
        let scene_flow = matches!(request.kind.as_str(), "recommend" | "examples" | "study");
        let focus_term = if matches!(request.kind.as_str(), "vocabulary" | "study") {
            request
                .focus_term
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        } else {
            None
        };
        let mut requests = Vec::new();
        if scene_flow {
            requests = scenes::requests(
                &state,
                &media,
                &all,
                &cues,
                &request,
                &p.settings.proficiency,
                focus_term,
            )?;
        } else if let Some(term) = focus_term {
            let block = surtitle_ai::plan_explanation_block(&all_usable, &cues, term);
            requests.push(RequestTask::Explanation {
                term: term.into(),
                learning_language: media.learning_language.clone(),
                explanation_language: media.explanation_language.clone(),
                proficiency: p.settings.proficiency.clone(),
                cues: block.cues,
                context_cues: block.context_cues,
            });
        } else {
            let policy = match request.kind.as_str() {
                "translate" => surtitle_ai::TextBlockPolicy::TRANSLATION,
                "vocabulary" => surtitle_ai::TextBlockPolicy::VOCABULARY,
                _ => bail!("invalid AI task"),
            };
            let blocks = surtitle_ai::plan_text_blocks(&all_usable, &cues, policy);
            ensure!(
                !blocks.is_empty() && blocks.len() <= 5000,
                "select a bounded subtitle interval"
            );
            for block in blocks {
                requests.push(match request.kind.as_str() {
                    "translate" => RequestTask::Translation {
                        target_language: media.explanation_language.clone(),
                        cues: block.cues,
                        context_cues: block.context_cues,
                    },
                    "vocabulary" => RequestTask::Vocabulary {
                        learning_language: media.learning_language.clone(),
                        explanation_language: media.explanation_language.clone(),
                        proficiency: Some(p.settings.proficiency.clone()),
                        cues: block.cues,
                        context_cues: block.context_cues,
                        max_items: block.recommended_max_items,
                    },
                    _ => bail!("invalid AI task"),
                });
            }
        }
        let purpose = if focus_term.is_some() {
            "explanation"
        } else if request.kind == "translate" {
            "translation"
        } else {
            "vocabulary"
        };
        let execution = if matches!(request.kind.as_str(), "recommend" | "examples") {
            let execution = ExecutionConfig::decisions(p.settings.vertex_location.clone());
            ensure!(execution.validate().is_ok(), if p.settings.locale == "ja" {
                "Decision 2 は global、us、eu で利用できます。現在の地域でも字幕を直接選んで学べます。"
            } else {
                "Decision 2 requires global, us or eu. You can still select subtitles directly in this region."
            });
            execution
        } else {
            crate::application::models::execution_for(&p.settings, purpose, request.model)?
        };
        let settings_hash = settings_fingerprint(&p.settings)?;
        // Text jobs bind to the exact selected textual input, not an expensive video hash.
        let source_hash = if scene_flow {
            scenes::media_signature(&media)?
        } else {
            sha256_bytes(&serde_json::to_vec(&cues)?)
        };
        let plan = PreparedJob::new(
            format!("{} · {}", media.title, request.kind),
            p.settings.vertex_project.to_owned(),
            credential,
            PreparationBinding {
                media_id: media.id.clone(),
                transcript_revision: transcript_fingerprint(&all)?,
                source_sha256: source_hash,
                settings_sha256: settings_hash,
            },
            requests,
            execution,
        )?;
        let plan = if matches!(request.kind.as_str(), "vocabulary" | "translate") {
            plan.with_text_failure_policy(TextFailurePolicy::SkipRejected)?
        } else {
            plan
        };
        let quote = state.ai.prepare(plan)?;
        let context = QuoteContext {
            media_id: media.id.clone(),
            kind: request.kind.clone(),
            start_ms: request.start_ms,
            end_ms: request.end_ms,
        };
        {
            state.preferences.update(|p| {
                p.quotes.insert(quote.id.clone(), context);
                p.quote_generations.insert(quote.id.clone(), generation);
                Ok(())
            })?;
        }
        let quote = if quote.state == "prepared"
            && quote.quote_expires_at_ms <= surtitle_core::datetime::now_ms()
        {
            state.ai.refresh_quote(&quote.id)?
        } else {
            quote
        };
        let is_retry = quote.state != "prepared" || quote.usage.started_sends > 0;
        let mut view = quote_for_ui(&state, quote, is_retry)?;
        view.skipped_unusable_cues = skipped_unusable;
        if skipped_unusable > 0 {
            let japanese = p.settings.locale == "ja";
            view.warnings.push(if japanese {
                format!(
                    "選択範囲内の未確定・空の字幕 {skipped_unusable} 件は処理対象から除外されます。"
                )
            } else {
                format!(
                    "{skipped_unusable} unusable or blank subtitles in the range will be skipped."
                )
            });
        }
        Ok(view)
    }
    .await
    .map_err(err)
}

pub fn create_retry_quote(state: AppState, job_id: String) -> std::result::Result<AiQuote, String> {
    review_ai_job(state, job_id)
}

pub fn review_ai_job(state: AppState, job_id: String) -> std::result::Result<AiQuote, String> {
    (|| {
        let mut quote = state.ai.quote(&job_id)?;
        let review_for_send = !quote.remaining_ordinals.is_empty()
            && ["prepared", "paused", "needs_review"].contains(&quote.state.as_str());
        let binding = if review_for_send {
            verify_current_binding(&state, &state.ai.prepared_job(&job_id)?)
        } else {
            Ok(())
        };
        if review_for_send
            && binding.is_ok()
            && quote.quote_expires_at_ms <= surtitle_core::datetime::now_ms()
        {
            quote = state.ai.refresh_quote(&job_id)?;
        }
        let retry = quote.state != "prepared";
        let mut view = quote_for_ui(&state, quote, retry)?;
        if !review_for_send {
            view.can_approve = false;
            view.blocked_reason = None;
        }
        if let Err(error) = binding {
            jobs::record_failure(&state, &job_id, "source", &error)?;
            view.can_approve = false;
            view.blocked_reason = Some(
                if state.preferences.read()?.settings.locale == "ja" {
                    "元の字幕または動画が変更されています。現在の内容から準備し直してください。"
                } else {
                    "The source changed. Prepare a new job from its current content."
                }
                .into(),
            );
        }
        Ok(view)
    })()
    .map_err(err)
}
