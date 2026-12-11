use super::*;

impl SettingsView {
    fn catalogue_key(&self, cx: &Context<Self>) -> String {
        let fields = self.fields(cx);
        let provider = fields
            .get("activeProvider")
            .map(String::as_str)
            .unwrap_or("vertex");
        let snapshot = self.session.read(cx).snapshot.clone();
        if provider == "openai" {
            let configured = snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.settings.openai.credential_configured);
            format!("openai:{configured}:{}", self.credential_revision)
        } else {
            let location = fields
                .get("vertexLocation")
                .map(String::as_str)
                .unwrap_or("global");
            let configured = snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.settings.credential_configured);
            let project = snapshot
                .as_ref()
                .map_or("", |snapshot| snapshot.settings.vertex_project.as_str());
            format!(
                "vertex:{location}:{configured}:{project}:{}",
                self.credential_revision
            )
        }
    }
    #[cfg(test)]
    pub(crate) fn seed_catalogue_for_test(
        &mut self,
        models: Vec<surtitle_ai::DiscoveredModel>,
        cx: &mut Context<Self>,
    ) {
        self.catalogue = models;
        self.catalogue_identity = self.catalogue_key(cx);
        cx.notify();
    }
    fn discover_models(&mut self, cx: &mut Context<Self>) {
        if self.frozen(cx) || self.pending.contains("models") {
            return;
        }
        let fields = self.fields(cx);
        let provider = fields
            .get("activeProvider")
            .cloned()
            .unwrap_or_else(|| "vertex".into());
        let location = fields.get("vertexLocation").cloned();
        let requested = self.catalogue_key(cx);
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.pending.insert("models".into());
        self.error = None;
        session::run(
            &backend,
            cx,
            async move {
                if provider == "openai" {
                    commands::models::list_openai_models(&state).await
                } else {
                    commands::models::list_vertex_models(&state, location).await
                }
            },
            move |this, result, cx| {
                this.pending.remove("models");
                if this.catalogue_key(cx) != requested {
                    return;
                }
                match result {
                    Ok(models) => {
                        this.notice=Some(this.t(&format!("{}件の候補を取得しました。掲載されても実行権限を保証するものではありません。",models.len()),&format!("Retrieved {} candidates. Listing does not confirm access to run them.",models.len()),cx));
                        this.catalogue = models;
                        this.catalogue_identity = requested;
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
    fn credential(
        &mut self,
        provider: &str,
        remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.frozen(cx) || self.pending.contains("credential") {
            return;
        }
        let key = self
            .inputs
            .get("apiKey")
            .map(|binding| binding.state.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if provider == "openai" && !remove && key.is_empty() {
            return;
        }
        if let Some(binding) = self.inputs.get_mut("apiKey") {
            binding
                .state
                .update(cx, |input, cx| input.set_value("", window, cx));
            binding.delivered.clear();
        }
        let provider = provider.to_owned();
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.pending.insert("credential".into());
        self.error = None;
        self.notice = None;
        session::run(
            &backend,
            cx,
            async move {
                if provider == "vertex" {
                    commands::ai::import_credential(&state).await
                } else if remove {
                    commands::models::remove_openai_api_key(&state).map(|_| true)
                } else {
                    commands::models::save_openai_api_key(&state, key).map(|_| true)
                }
            },
            move |this, result, cx| {
                this.pending.remove("credential");
                match result {
                    Ok(true) => {
                        this.credential_revision = this.credential_revision.wrapping_add(1);
                        this.catalogue.clear();
                        this.catalogue_identity.clear();
                        this.notice = Some(if remove {
                            this.t("APIキーを削除しました。", "API key removed.", cx)
                        } else {
                            this.t("認証情報を保存しました。", "Credential saved.", cx)
                        })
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
    fn model_change(
        &mut self,
        provider: &str,
        purpose: &str,
        key: &str,
        raw: &str,
        cx: &mut Context<Self>,
    ) {
        match forms::model_patch(&self.fields(cx), provider, purpose, key, raw) {
            Ok(patch) => self.change(patch, cx),
            Err(error) => self.error = Some(error),
        }
    }
    fn model_choices(
        &self,
        provider: &str,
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
                SegmentedOption::new(
                    format!("model-choice-{provider}-{purpose}-{key}-{value}"),
                    label,
                )
            })
            .collect();
        let provider_owned = provider.to_owned();
        let purpose_owned = purpose.to_owned();
        let key_owned = key.to_owned();
        let owner = cx.entity().downgrade();
        SegmentedControl::new(gpui_kit::SharedString::from(format!(
            "model-choice-{provider}-{purpose}-{key}"
        )))
        .self_start()
        .options(options)
        .selected_index(selected_index)
        .disabled(disabled)
        .on_select(move |ix, _, cx| {
            if let Some(&value) = values.get(ix) {
                let _ = owner.update(cx, |this, cx| {
                    this.model_change(&provider_owned, &purpose_owned, &key_owned, value, cx);
                });
            }
        })
        .into_any_element()
    }
    fn model_input(
        &mut self,
        model: (&str, &str),
        key: &str,
        label: String,
        hint: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (provider, purpose) = model;
        let values = forms::model_values(&self.fields(cx), provider, purpose);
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
                &format!("model:{provider}:{purpose}:{key}"),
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
        let provider = fields
            .get("activeProvider")
            .map(String::as_str)
            .unwrap_or("vertex");
        let frozen = self.frozen(cx);
        let credential_busy = self.pending.contains("credential");
        let snapshot = self.session.read(cx).snapshot.clone();
        let tint = self.rail.located_tint("ai", cx);
        let ring = self.rail.located_ring(tint, cx);

        let provider_title = self.t(
            "新しい依頼に使うAIサービス",
            "AI provider for new requests",
            cx,
        );
        let provider_card = super::render::setting_card(
            "ai-provider",
            IconName::KeyRound,
            provider_title.clone(),
            Some(self.t(
                "設定はサービスごとに保存します。実行中の依頼は元のサービスで続けます。",
                "Each service keeps its own settings. Existing jobs continue with their original provider.",
                cx,
            )),
            vec![self.segmented_picker(
                "activeProvider",
                provider_title,
                vec![("vertex", "Vertex AI".into()), ("openai", "OpenAI".into())],
                cx,
            )],
            None,
            tint,
            ring,
            cx,
        );

        let credentials_card = if provider == "openai" {
            let configured = snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.settings.openai.credential_configured);
            let raw = self
                .inputs
                .get("apiKey")
                .map(|binding| binding.state.read(cx).value().to_string())
                .unwrap_or_default();
            let status = status_tag(
                if configured {
                    self.t("APIキーを設定済み", "API key configured", cx)
                } else {
                    self.t("APIキー未設定", "No API key configured", cx)
                },
                if configured {
                    StatusTone::Success
                } else {
                    StatusTone::Neutral
                },
                cx,
            );
            super::render::fluent_card(0., None, cx)
                .gap_3()
                .child(card_header_row(
                    IconName::KeyRound,
                    self.t("OpenAI認証", "OpenAI credentials", cx),
                    Some(status.into_any_element()),
                    cx,
                ))
                .child(super::render::card_divider(cx))
                .child(
                    column()
                        .pl(px(super::render::BODY_INDENT))
                        .gap_3()
                        .child(self.input(
                            "apiKey",
                            (
                                self.t("OpenAI APIキー", "OpenAI API key", cx),
                                Some(self.t(
                                    "入力中は自動保存されません。「APIキーを保存」を押すとこのデバイスで保護して保存します。保存後にキーは表示されません。",
                                    "Not autosaved while typing. Click \"Save API key\" to store it securely on this device; the saved key is never displayed.",
                                    cx,
                                )),
                            ),
                            raw.clone(),
                            frozen || credential_busy,
                            window,
                            cx,
                        ))
                        .child(
                            row()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    button("openai-key-save")
                                        .primary()
                                        .label(self.t("APIキーを保存", "Save API key", cx))
                                        .disabled(frozen || credential_busy || raw.trim().is_empty())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.credential("openai", false, window, cx)
                                        })),
                                )
                                .child(
                                    button("openai-key-remove")
                                        .label(self.t("APIキーを削除", "Remove API key", cx))
                                        .disabled(frozen || credential_busy || !configured)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.credential("openai", true, window, cx)
                                        })),
                                ),
                        ),
                )
                .into_any_element()
        } else {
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
            super::render::fluent_card(0., None, cx)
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
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.credential("vertex", false, window, cx)
                                })),
                        ),
                )
                .into_any_element()
        };

        let purpose = self.model_purpose;
        let model = forms::model(&fields, provider, purpose);
        let audio = provider == "openai" && purpose == "transcription";
        let recommended_action = (provider == "vertex").then(|| {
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
                .into_any_element()
        });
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

        let mut model_body =
            column()
                .pl(px(super::render::BODY_INDENT))
                .gap_3()
                .child(purpose_control)
                .when(provider == "vertex", |view| {
                    let presets = [
                        "gemini-4-hydrogen",
                        "gemini-4-neon",
                        "gemini-4-carbon",
                        "gemini-4-argon",
                        "gemini-3.5-transcribe",
                    ];
                    view.child(row().flex_wrap().gap_2().children(presets.into_iter().map(
                        |preset| {
                            let p = provider.to_owned();
                            button(gpui_kit::SharedString::from(format!(
                                "vertex-preset-{purpose}-{preset}"
                            )))
                            .label(preset)
                            .selected(model.model_id.trim() == preset)
                            .disabled(frozen)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.model_change(&p, purpose, "modelId", preset, cx)
                                },
                            ))
                        },
                    )))
                })
                .child(
                    button("model-discovery")
                        .accessibility_id("model-discovery")
                        .self_start()
                        .label(self.t("サービスからモデル候補を取得", "Fetch model candidates", cx))
                        .disabled(frozen || self.pending.contains("models"))
                        .loading(self.pending.contains("models"))
                        .on_click(cx.listener(|this, _, _, cx| this.discover_models(cx))),
                )
                .child(self.model_input(
                    (provider, purpose),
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

        let catalogue_content = (self.catalogue_identity == self.catalogue_key(cx)).then(|| {
            let query = model.model_id.to_lowercase();
            let found: Vec<_> = self
                .catalogue
                .iter()
                .filter(|candidate| {
                    query.is_empty()
                        || candidate.id.to_lowercase().contains(&query)
                        || candidate.display_name.to_lowercase().contains(&query)
                })
                .collect();
            let mut choices = column().gap_1().child(
                row()
                    .justify_between()
                    .child(muted(self.t("モデル候補", "Model candidates", cx)))
                    .child(
                        compact_button("model-discovery-dismiss")
                            .accessibility_id("model-discovery-dismiss")
                            .ghost()
                            .label(self.t("候補を閉じる", "Dismiss candidates", cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.catalogue.clear();
                                this.catalogue_identity.clear();
                                cx.notify();
                            })),
                    ),
            );
            if !found.is_empty() {
                choices = choices.child(row().flex_wrap().gap_2().children(
                    found.iter().take(12).enumerate().map(|(index, candidate)| {
                        let candidate_id = candidate.id.clone();
                        let p = provider.to_owned();
                        compact_button(("model-candidate", index))
                            .label(candidate.id.clone())
                            .tooltip(format!(
                                "{} {}",
                                candidate.display_name,
                                candidate.launch_stage.as_deref().unwrap_or("")
                            ))
                            .disabled(frozen)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.model_change(&p, purpose, "modelId", &candidate_id, cx)
                            }))
                    }),
                ));
            }
            if found.is_empty() {
                choices = choices.child(muted(self.t(
                    "一致する候補がありません。",
                    "No matching candidates.",
                    cx,
                )));
            }
            if found.len() > 12 {
                choices = choices.child(muted(self.t(
                    "モデルIDを入力すると候補を絞り込めます。",
                    "Type a model ID to narrow the candidates.",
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

        if (provider == "vertex" && purpose == "transcription") || !audio || provider == "vertex" {
            model_body = model_body.child(super::render::card_divider(cx));
        }
        if provider == "vertex" && purpose == "transcription" {
            model_body = model_body
                .child(
                    div()
                        .text_size(px(TEXT_LABEL))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(self.t("字幕の作り方", "Subtitle generation", cx)),
                )
                .child(self.model_choices(
                    provider,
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
        if !audio {
            let p = provider.to_owned();
            let standard_limit = forms::recommended_tokens(
                provider,
                purpose,
                &model.model_id,
                &model.transcription_mode,
            );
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
                                this.model_change(&p, purpose, "standardTokens", "", cx)
                            })),
                    )
                    .when(model.recommended_output_tokens, |row_el| {
                        let p = provider.to_owned();
                        row_el.child(
                            button("model-custom-tokens")
                                .self_start()
                                .label(self.t("数値を指定", "Set custom limit", cx))
                                .disabled(frozen)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.model_change(&p, purpose, "customTokens", "", cx)
                                })),
                        )
                    }),
            );
            let custom_tokens = (!model.recommended_output_tokens).then(|| {
                self.model_input(
                    (provider, purpose),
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
                format!("settings-custom-tokens-{provider}-{purpose}"),
                custom_tokens,
                resized,
                window,
                cx,
            ) {
                model_body = model_body.child(panel);
            }
        }
        if provider == "vertex" {
            let is_gemini_4 = model
                .model_id
                .trim()
                .to_ascii_lowercase()
                .starts_with("gemini-4-");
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
                .child(self.model_choices(
                    provider,
                    purpose,
                    "thinkingMode",
                    mode,
                    mode_choices,
                    cx,
                ));
            let thinking_level_content = (mode == "level").then(|| {
                let levels: &[&'static str] = if is_gemini_4 {
                    &["LOW", "MEDIUM", "HIGH", "XHIGH"]
                } else {
                    &["MINIMAL", "LOW", "MEDIUM", "HIGH", "XHIGH"]
                };
                self.model_choices(
                    provider,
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
                    (provider, purpose),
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
        }

        let model_card = super::render::fluent_card(0., None, cx)
            .gap_3()
            .child(card_header_row(
                IconName::SlidersHorizontal,
                self.t("用途ごとのモデル", "Models by task", cx),
                recommended_action,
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
            .child(provider_card)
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
