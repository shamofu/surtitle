use super::*;
use crate::application::models::recommended_tokens;

const CANDIDATE_LIMIT: usize = 12;

pub(super) struct ModelCatalogue {
    pub(super) connection: String,
    models: Vec<surtitle_ai::DiscoveredModel>,
    search: Entity<InputState>,
    _edits: Subscription,
}

impl SettingsView {
    pub(super) fn catalogue_key(&self, cx: &Context<Self>) -> String {
        let fields = self.fields(cx);
        let snapshot = self.session.read(cx).snapshot.as_ref();
        let location = fields
            .get("vertexLocation")
            .map(String::as_str)
            .unwrap_or("global");
        let configured = snapshot.is_some_and(|snapshot| snapshot.settings.credential_configured);
        let project = snapshot.map_or("", |snapshot| snapshot.settings.vertex_project.as_str());
        format!(
            "{location}:{configured}:{project}:{}",
            self.credential_revision
        )
    }
    fn show_catalogue(
        &mut self,
        models: Vec<surtitle_ai::DiscoveredModel>,
        search: Entity<InputState>,
        cx: &mut Context<Self>,
    ) {
        let edits = cx.subscribe(&search, |_, _, _: &InputEditsEvent, cx| cx.notify());
        self.catalogue = Some(ModelCatalogue {
            connection: self.catalogue_key(cx),
            models,
            search,
            _edits: edits,
        });
        cx.notify();
    }
    #[cfg(test)]
    pub(crate) fn seed_catalogue_for_test(
        &mut self,
        models: Vec<surtitle_ai::DiscoveredModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = cx.new(|cx| InputState::new(window, cx));
        self.show_catalogue(models, search, cx);
    }
    fn discover_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.frozen(cx) || self.pending.contains("models") {
            return;
        }
        let fields = self.fields(cx);
        let location = fields.get("vertexLocation").cloned();
        let requested = self.catalogue_key(cx);
        self.catalogue = None;
        let search = cx.new(|cx| InputState::new(window, cx));
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.pending.insert("models".into());
        self.error = None;
        self.notice = None;
        session::run(
            &backend,
            cx,
            async move { commands::models::list_vertex_models(&state, location).await },
            move |this, result, cx| {
                this.pending.remove("models");
                if this.catalogue_key(cx) != requested {
                    return;
                }
                match result {
                    Ok(models) => {
                        let count = models.len();
                        this.notice = Some(this.t(
                            &format!("{count}件の候補を取得しました。掲載されても実行権限を保証するものではありません。"),
                            &format!("Retrieved {count} candidates. Listing does not confirm access to run them."),
                            cx,
                        ));
                        this.show_catalogue(models, search, cx);
                    }
                    Err(error) => {
                        this.error = Some(format!(
                            "{} {error}",
                            this.t(
                                "候補を取得できませんでした。モデルIDを直接入力できます。",
                                "Could not retrieve candidates. You can enter a model ID directly.",
                                cx
                            )
                        ))
                    }
                }
            },
        );
    }
    fn import_credential(&mut self, cx: &mut Context<Self>) {
        if self.frozen(cx) || self.pending.contains("credential") {
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.pending.insert("credential".into());
        self.error = None;
        self.notice = None;
        session::run(
            &backend,
            cx,
            async move { commands::ai::import_credential(&state).await },
            move |this, result, cx| {
                this.pending.remove("credential");
                match result {
                    Ok(true) => {
                        this.credential_revision = this.credential_revision.wrapping_add(1);
                        this.catalogue = None;
                        this.notice =
                            Some(this.t("認証情報を保存しました。", "Credential saved.", cx));
                    }
                    Ok(false) => {}
                    Err(error) => this.error = Some(error),
                }
                this.session.update(cx, |session, cx| session.refresh(cx));
                if let Some(key) = &this.key {
                    this.editors.update(cx, |registry, cx| {
                        registry.refresh(key, cx);
                    });
                }
            },
        );
    }
    pub(super) fn model_change(
        &mut self,
        purpose: &str,
        key: &str,
        raw: &str,
        cx: &mut Context<Self>,
    ) {
        match forms::model_patch(&self.fields(cx), purpose, key, raw) {
            Ok((patch, adjustment)) => {
                self.change(patch, cx);
                if let Some((ja, en)) = adjustment.notice() {
                    self.notice = Some(self.t(ja, en, cx));
                }
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }
    fn model_choices(
        &self,
        purpose: &str,
        key: &str,
        current: &str,
        choices: Vec<(&'static str, String)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let disabled = self.frozen(cx);
        let selected_index = choices.iter().position(|(value, _)| *value == current);
        let values: Vec<&'static str> = choices.iter().map(|(value, _)| *value).collect();
        let options: Vec<SegmentedOption> = choices
            .into_iter()
            .map(|(value, label)| {
                SegmentedOption::new(format!("model-choice-{purpose}-{key}-{value}"), label)
            })
            .collect();
        let purpose_owned = purpose.to_owned();
        let key_owned = key.to_owned();
        let owner = cx.entity().downgrade();
        SegmentedControl::new(gpui_kit::SharedString::from(format!(
            "model-choice-{purpose}-{key}"
        )))
        .self_start()
        .options(options)
        .selected_index(selected_index)
        .disabled(disabled)
        .on_select(move |ix, _, cx| {
            if let Some(&value) = values.get(ix) {
                let _ = owner.update(cx, |this, cx| {
                    this.model_change(&purpose_owned, &key_owned, value, cx);
                });
            }
        })
        .into_any_element()
    }
    fn model_input(
        &mut self,
        purpose: &str,
        key: &str,
        label: String,
        hint: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let values = forms::model_values(&self.fields(cx), purpose);
        let raw = values.get(key).cloned().unwrap_or_default();
        let disabled = self.frozen(cx);
        let error = match key {
            "maxOutputTokens" if forms::valid_tokens(&raw, 1, 1_048_576).is_none() => Some(self.t(
                "1〜1,048,576の整数を入力してください。",
                "Enter a whole number from 1 to 1,048,576.",
                cx,
            )),
            "thinkingBudget" if forms::valid_tokens(&raw, 0, 65_536).is_none() => Some(self.t(
                "0〜65,536の整数を入力してください。",
                "Enter a whole number from 0 to 65,536.",
                cx,
            )),
            _ => None,
        };
        column()
            .gap_1()
            .child(self.input(
                &format!("model:{purpose}:{key}"),
                (label, hint),
                raw,
                disabled,
                window,
                cx,
            ))
            .when_some(error, |view, error| {
                view.child(
                    div()
                        .text_size(px(13.))
                        .text_color(cx.theme().danger)
                        .child(error),
                )
            })
            .into_any_element()
    }
    pub(super) fn ai_panel(
        &mut self,
        resized: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fields = self.fields(cx);
        let frozen = self.frozen(cx);
        let credential_busy = self.pending.contains("credential");
        let snapshot = self.session.read(cx).snapshot.clone();
        let tint = self.rail.located_tint("ai", cx);
        let ring = self.rail.located_ring(tint, cx);

        let configured = snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.settings.credential_configured);
        let status = status_tag(
            if configured {
                self.t(
                    "サービスアカウントを設定済み",
                    "Service account configured",
                    cx,
                )
            } else {
                self.t(
                    "サービスアカウント未設定",
                    "No service account configured",
                    cx,
                )
            },
            if configured {
                StatusTone::Success
            } else {
                StatusTone::Neutral
            },
            cx,
        );
        let credentials_card = super::render::fluent_card(tint, ring, cx)
            .gap_3()
            .child(card_header_row(
                IconName::KeyRound,
                "Vertex AI",
                Some(status.into_any_element()),
                cx,
            ))
            .child(super::render::card_divider(cx))
            .child(
                column()
                    .pl(px(super::render::BODY_INDENT))
                    .gap_3()
                    .child(
                        column()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(TEXT_LABEL))
                                    .font_features(tabular_numbers())
                                    .child(format!(
                                        "{}: {}",
                                        self.t("プロジェクトID", "Project ID", cx),
                                        snapshot.as_ref().map_or("—", |snapshot| {
                                            snapshot.settings.vertex_project.as_str()
                                        })
                                    )),
                            )
                            .child(muted(self.t(
                                "プロジェクトIDは読み込んだサービスアカウントから取得します。",
                                "The project ID comes from the imported service account.",
                                cx,
                            ))),
                    )
                    .child(self.raw_input(
                        "vertexLocation",
                        self.t("ロケーション", "Location", cx),
                        Some("global / us-central1 / …".into()),
                        window,
                        cx,
                    ))
                    .child(
                        button("vertex-credential-import")
                            .accessibility_id("vertex-credential-import")
                            .self_start()
                            .label(self.t(
                                "サービスアカウントJSONを読み込む",
                                "Import service-account JSON",
                                cx,
                            ))
                            .disabled(frozen || credential_busy)
                            .loading(credential_busy)
                            .on_click(cx.listener(|this, _, _, cx| this.import_credential(cx))),
                    ),
            )
            .into_any_element();

        let purpose = self.model_purpose;
        let model = forms::model(&fields, purpose);
        let recommended_action =
            button("vertex-recommended-models")
                .self_start()
                .label(self.t(
                    "おすすめのGemini 4構成を設定",
                    "Set up recommended Gemini 4 combination",
                    cx,
                ))
                .disabled(frozen)
                .on_click(cx.listener(|this, _, _, cx| {
                    match forms::recommended_vertex_models_patch(&this.fields(cx)) {
                        Ok(patch) => {
                            this.change(patch, cx);
                            this.notice = Some(this.t(
                                "用途別のおすすめモデル（Gemini 3.5 Transcribe / Gemini 4 Hydrogen・Neon・Argon）を設定しました。",
                                "Configured the recommended models by task (Gemini 3.5 Transcribe / Gemini 4 Hydrogen, Neon, Argon).",
                                cx,
                            ));
                        }
                        Err(error) => this.error = Some(error),
                    }
                }))
                .into_any_element();
        let purposes = [
            ("transcription", "文字起こし", "Transcription"),
            ("translation", "翻訳", "Translation"),
            ("explanation", "解説", "Explanation"),
            ("vocabulary", "表現の抽出", "Vocabulary"),
        ];
        let selected_purpose = purposes.iter().position(|(id, _, _)| *id == purpose);
        let owner = cx.entity().downgrade();
        let purpose_control = SegmentedControl::new("settings-model-purpose")
            .self_start()
            .options(
                purposes
                    .iter()
                    .map(|(id, ja, en)| SegmentedOption::new(*id, self.t(ja, en, cx))),
            )
            .selected_index(selected_purpose)
            .accessibility_label(self.t("用途ごとのモデル", "Models by task", cx))
            .on_select(move |ix, _, cx| {
                if let Some((id, _, _)) = purposes.get(ix) {
                    let _ = owner.update(cx, |this, cx| {
                        this.model_purpose = id;
                        cx.notify();
                    });
                }
            });

        let presets = [
            "gemini-4-hydrogen",
            "gemini-4-neon",
            "gemini-4-carbon",
            "gemini-4-argon",
            "gemini-3.5-transcribe",
        ];
        let mut model_body = column()
            .pl(px(super::render::BODY_INDENT))
            .gap_3()
            .child(purpose_control)
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .children(presets.into_iter().map(|preset| {
                        button(gpui_kit::SharedString::from(format!(
                            "vertex-preset-{purpose}-{preset}"
                        )))
                        .label(preset)
                        .selected(model.model_id.trim() == preset)
                        .disabled(frozen)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.model_change(purpose, "modelId", preset, cx)
                        }))
                    })),
            )
            .child(
                button("model-discovery")
                    .accessibility_id("model-discovery")
                    .self_start()
                    .label(self.t("サービスからモデル候補を取得", "Fetch model candidates", cx))
                    .disabled(frozen || self.pending.contains("models"))
                    .loading(self.pending.contains("models"))
                    .on_click(cx.listener(|this, _, window, cx| this.discover_models(window, cx))),
            )
            .child(self.model_input(
                purpose,
                "modelId",
                self.t("モデルID", "Model ID", cx),
                Some(self.t(
                    "候補から選ぶか、任意のIDを直接入力できます。",
                    "Choose a candidate or enter any model ID directly.",
                    cx,
                )),
                window,
                cx,
            ));

        let catalogue_content = self.catalogue.as_ref().map(|catalogue| {
            let query = catalogue.search.read(cx).value().trim().to_lowercase();
            let search_label = self.t(
                "モデルIDまたは表示名で検索",
                "Search by model ID or display name",
                cx,
            );
            let found: Vec<_> = catalogue
                .models
                .iter()
                .filter(|candidate| {
                    query.is_empty()
                        || candidate.id.to_lowercase().contains(&query)
                        || candidate.display_name.to_lowercase().contains(&query)
                })
                .collect();
            let search = Input::new(&catalogue.search)
                .id("model-candidate-search")
                .accessibility_id("model-candidate-search")
                .aria_label(search_label.clone())
                .cleanable(true)
                .disabled(frozen)
                .w_full();
            let dismiss = compact_button("model-discovery-dismiss")
                .accessibility_id("model-discovery-dismiss")
                .ghost()
                .label(self.t("候補を閉じる", "Dismiss candidates", cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.catalogue = None;
                    cx.notify();
                }));
            let mut choices = column()
                .gap_1()
                .child(row().justify_between().child(muted(search_label)).child(dismiss))
                .child(search);
            if found.is_empty() {
                choices = choices.child(muted(self.t(
                    "一致する候補がありません。",
                    "No matching candidates.",
                    cx,
                )));
            } else {
                choices = choices.child(row().flex_wrap().gap_2().children(
                    found.iter().take(CANDIDATE_LIMIT).enumerate().map(|(index, candidate)| {
                        let candidate_id = candidate.id.clone();
                        compact_button(("model-candidate", index))
                            .label(candidate.id.clone())
                            .selected(model.model_id.trim() == candidate.id)
                            .tooltip(format!(
                                "{} {}",
                                candidate.display_name,
                                candidate.launch_stage.as_deref().unwrap_or("")
                            ))
                            .disabled(frozen)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.model_change(purpose, "modelId", &candidate_id, cx)
                            }))
                    }),
                ));
            }
            if found.len() > CANDIDATE_LIMIT {
                choices = choices.child(muted(self.t(
                    &format!("{}件中、先頭の{CANDIDATE_LIMIT}件を表示しています。検索で候補を絞り込めます。", found.len()),
                    &format!("Showing the first {CANDIDATE_LIMIT} of {} matches. Search to narrow the list.", found.len()),
                    cx,
                )));
            }
            choices.into_any_element()
        });
        if let Some(panel) = super::super::motion_controls::collapsible_reveal(
            "settings-model-candidates",
            catalogue_content,
            resized,
            window,
            cx,
        ) {
            model_body = model_body.child(panel);
        }

        model_body = model_body.child(super::render::card_divider(cx));
        if purpose == "transcription" {
            model_body = model_body
                .child(
                    div()
                        .text_size(px(TEXT_LABEL))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(self.t("字幕の作り方", "Subtitle generation", cx)),
                )
                .child(self.model_choices(
                    purpose,
                    "transcriptionMode",
                    &model.transcription_mode,
                    vec![
                        (
                            "transcribe",
                            self.t("逐語・単語時刻", "Verbatim and word timing", cx),
                        ),
                        (
                            "subtitles",
                            self.t("字幕区間を生成", "Generate timed cues", cx),
                        ),
                    ],
                    cx,
                ));
        }
        let standard_limit =
            recommended_tokens(purpose, &model.model_id, &model.transcription_mode);
        model_body = model_body.child(
            row()
                .flex_wrap()
                .gap_2()
                .child(
                    button("model-standard-tokens")
                        .self_start()
                        .label(format!(
                            "{} ({standard_limit})",
                            self.t("モデル推奨値を使用", "Use model recommendation", cx)
                        ))
                        .selected(model.recommended_output_tokens)
                        .disabled(frozen)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.model_change(purpose, "standardTokens", "", cx)
                        })),
                )
                .when(model.recommended_output_tokens, |row_el| {
                    row_el.child(
                        button("model-custom-tokens")
                            .self_start()
                            .label(self.t("数値を指定", "Set custom limit", cx))
                            .disabled(frozen)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.model_change(purpose, "customTokens", "", cx)
                            })),
                    )
                }),
        );
        let custom_tokens = (!model.recommended_output_tokens).then(|| {
            self.model_input(
                purpose,
                "maxOutputTokens",
                self.t(
                    "1要求の出力トークン上限",
                    "Maximum output tokens per request",
                    cx,
                ),
                None,
                window,
                cx,
            )
        });
        if let Some(panel) = super::super::motion_controls::collapsible_reveal(
            format!("settings-custom-tokens-{purpose}"),
            custom_tokens,
            resized,
            window,
            cx,
        ) {
            model_body = model_body.child(panel);
        }
        let is_gemini_4 = thinking::is_gemini_4(&model.model_id);
        if is_gemini_4 {
            let budget = format!("model:{purpose}:thinkingBudget");
            if self.inputs.contains_key(&budget) {
                self.ensure_input(&budget, "", window, cx);
            }
        }
        let mode = if model.thinking_level.is_some() {
            "level"
        } else if model.thinking_budget.is_some() && !is_gemini_4 {
            "budget"
        } else {
            "omit"
        };
        let mut mode_choices = vec![
            ("omit", self.t("モデル既定値", "Model default", cx)),
            ("level", self.t("レベル指定", "Set level", cx)),
        ];
        if !is_gemini_4 {
            mode_choices.push(("budget", self.t("トークン予算", "Token budget", cx)));
        }
        model_body = model_body
            .child(
                div()
                    .text_size(px(TEXT_LABEL))
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .child(self.t("思考設定", "Thinking configuration", cx)),
            )
            .child(self.model_choices(purpose, "thinkingMode", mode, mode_choices, cx));
        let thinking_level_content = (mode == "level").then(|| {
            let levels: &[&'static str] = if is_gemini_4 {
                &["LOW", "MEDIUM", "HIGH", "XHIGH"]
            } else {
                &["MINIMAL", "LOW", "MEDIUM", "HIGH", "XHIGH"]
            };
            self.model_choices(
                purpose,
                "thinkingLevel",
                model.thinking_level.as_deref().unwrap_or("LOW"),
                levels
                    .iter()
                    .copied()
                    .map(|level| (level, level.into()))
                    .collect(),
                cx,
            )
        });
        if let Some(panel) = super::super::motion_controls::collapsible_reveal(
            format!("settings-thinking-level-{purpose}"),
            thinking_level_content,
            resized,
            window,
            cx,
        ) {
            model_body = model_body.child(panel);
        }
        let thinking_budget_content = (mode == "budget").then(|| {
            self.model_input(
                purpose,
                "thinkingBudget",
                self.t("思考トークン予算", "Thinking token budget", cx),
                None,
                window,
                cx,
            )
        });
        if let Some(panel) = super::super::motion_controls::collapsible_reveal(
            format!("settings-thinking-budget-{purpose}"),
            thinking_budget_content,
            resized,
            window,
            cx,
        ) {
            model_body = model_body.child(panel);
        }
        model_body = model_body.child(muted(self.t(
            "未対応の設定はAPIエラーになります。設定を変えて自動再送することはありません。",
            "Unsupported settings produce an API error; settings are not changed and retried automatically.",
            cx,
        )));

        let model_card = super::render::fluent_card(0., None, cx)
            .gap_3()
            .child(card_header_row(
                IconName::SlidersHorizontal,
                self.t("用途ごとのモデル", "Models by task", cx),
                Some(recommended_action),
                cx,
            ))
            .child(super::render::card_divider(cx))
            .child(model_body)
            .into_any_element();

        let seconds = fields
            .get("aiPacingIntervalMs")
            .and_then(|raw| raw.parse::<u32>().ok())
            .unwrap_or(surtitle_core::DEFAULT_AI_PACING_INTERVAL_MS)
            / 1000;
        if self.pacing_slider.read(cx).value().end() != seconds as f32 {
            self.pacing_slider.update(cx, |slider, cx| {
                slider.set_value(seconds as f32, window, cx)
            });
        }
        let pacing_label = self.t(
            "同じモデルへの送信の最小間隔",
            "Minimum interval between sends to the same model",
            cx,
        );
        let value_label = format!("{seconds} {}", self.t("秒", "s", cx));
        let pacing_card = super::render::setting_card(
            "ai-pacing",
            IconName::Gauge,
            pacing_label.clone(),
            Some(self.t(
                "前回の送信からこの間隔が空いていれば、すぐに送信します。混雑時は待機が延びます。",
                "Requests send immediately when the interval has elapsed. Congestion can extend the wait.",
                cx,
            )),
            Vec::new(),
            Some(
                row()
                    .gap_3()
                    .items_center()
                    .child(
                        crate::ui::keyboard::Slider::new(&self.pacing_slider)
                            .disabled(frozen)
                            .accessibility_label(pacing_label)
                            .accessibility_value(value_label.clone())
                            .w(px(230.)),
                    )
                    .child(state_label(value_label, &["60 秒", "60 s"]).font_features(tabular_numbers()))
                    .into_any_element(),
            ),
            0.,
            None,
            cx,
        );

        let pending_card = super::render::setting_card(
            "ai-pending",
            IconName::Activity,
            self.t("保留中の依頼", "Pending requests", cx),
            Some(self.t(
                "待機中または一時停止中のAI処理を確認します。",
                "Inspect queued or paused AI work.",
                cx,
            )),
            vec![
                button("settings-paused-jobs")
                    .self_start()
                    .label(self.t("保留中の依頼を確認", "Review pending requests", cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.session
                            .update(cx, |session, cx| session.navigate(Route::Activity, cx))
                    }))
                    .into_any_element(),
            ],
            None,
            0.,
            None,
            cx,
        );

        column()
            .gap(px(6.))
            .child(credentials_card)
            .child(model_card)
            .child(pacing_card)
            .child(pending_card)
            .into_any_element()
    }
}

fn card_header_row(
    icon: IconName,
    heading: impl Into<gpui_kit::SharedString>,
    trailing: Option<AnyElement>,
    cx: &gpui_kit::App,
) -> gpui_kit::Div {
    row()
        .flex_wrap()
        .justify_between()
        .items_center()
        .gap_3()
        .min_h(px(42.))
        .child(
            row()
                .items_center()
                .gap(px(16.))
                .child(
                    div()
                        .w(px(20.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(icon)
                                .size(px(20.))
                                .text_color(cx.theme().foreground),
                        ),
                )
                .child(
                    div()
                        .text_size(px(TEXT_LABEL))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .line_height(chrome_line_height())
                        .child(heading.into()),
                ),
        )
        .when_some(trailing, |header, extra| header.child(extra))
}
