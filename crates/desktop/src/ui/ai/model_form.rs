// SPDX-License-Identifier: GPL-3.0-or-later
//! Per-request non-secret model controls. Raw strings and executable preferences
//! are separate; an estimate uses only a fully validated preference snapshot.
use super::persistence::Persistence;
use super::{locale_format, localized};
use crate::ui::style::{Button, SegmentedControl, SegmentedOption};
use crate::{
    commands,
    ui::{
        session::{Session, UiEvent, run},
        style::{column, row},
    },
};
use gpui_kit::base::Disableable;
use gpui_kit::component::{
    ActiveTheme, Sizable,
    alert::Alert,
    input::{Input, InputEditsEvent, InputState},
    switch::Switch,
};
use gpui_kit::{AppContext, Context, Entity, EventEmitter, Subscription, Window, prelude::*};
use std::collections::{BTreeMap, HashMap};
use surtitle_core::{AiModelPreference, AiProvider};
pub(super) type RawModels = HashMap<String, BTreeMap<String, String>>;
#[derive(Clone)]
pub(super) struct ModelValues {
    pub models: HashMap<String, AiModelPreference>,
    pub raw: RawModels,
}
pub(super) struct ModelForm {
    session: Entity<Session>,
    store: Persistence,
    generation: u64,
    purpose: String,
    provider: AiProvider,
    configuration: u64,
    models: HashMap<String, AiModelPreference>,
    raw: RawModels,
    inputs: BTreeMap<&'static str, Entity<InputState>>,
    input_subscriptions: Vec<Subscription>,
    _settings: Subscription,
    busy: bool,
    disabled: bool,
    revision: u64,
    error: Option<String>,
    discovered: Vec<surtitle_ai::DiscoveredModel>,
}
impl EventEmitter<ModelValues> for ModelForm {}
impl ModelForm {
    pub fn new(
        session: Entity<Session>,
        store: Persistence,
        purpose: String,
        models: HashMap<String, AiModelPreference>,
        raw: RawModels,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let generation = store.generation();
        let (provider, configuration) = session
            .read(cx)
            .snapshot
            .as_ref()
            .map(|s| {
                (
                    s.settings.active_provider,
                    s.settings.ai_configuration_generation,
                )
            })
            .unwrap_or_default();
        let settings = cx.subscribe(&session, |this, _, event: &UiEvent, cx| {
            if matches!(event, UiEvent::Snapshot) {
                let current = this
                    .session
                    .read(cx)
                    .snapshot
                    .as_ref()
                    .map(|s| {
                        (
                            s.settings.active_provider,
                            s.settings.ai_configuration_generation,
                        )
                    })
                    .unwrap_or_default();
                if current != (this.provider, this.configuration) {
                    this.provider = current.0;
                    this.configuration = current.1;
                    this.models.clear();
                    for raw in this.raw.values_mut() {
                        raw.insert("enabled".into(), "false".into());
                    }
                    this.inputs.clear();
                    this.input_subscriptions.clear();
                    this.revision += 1;
                    this.emit(cx);
                }
                cx.notify();
            }
        });
        Self {
            session,
            store,
            generation,
            purpose,
            provider,
            configuration,
            models,
            raw,
            inputs: BTreeMap::new(),
            input_subscriptions: vec![],
            _settings: settings,
            busy: false,
            disabled: false,
            revision: 0,
            error: None,
            discovered: vec![],
        }
    }
    pub fn set_purpose(&mut self, purpose: &str, cx: &mut Context<Self>) {
        if self.purpose != purpose {
            self.purpose = purpose.into();
            self.inputs.clear();
            self.input_subscriptions.clear();
            self.discovered.clear();
            self.revision += 1;
            cx.notify();
        }
    }
    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled != disabled {
            self.disabled = disabled;
            cx.notify();
        }
    }
    pub fn restore(
        &mut self,
        models: HashMap<String, AiModelPreference>,
        raw: RawModels,
        cx: &mut Context<Self>,
    ) {
        self.models = models;
        self.raw = raw;
        self.inputs.clear();
        self.input_subscriptions.clear();
        self.revision += 1;
        cx.notify();
    }
    pub fn values(&self) -> ModelValues {
        ModelValues {
            models: self.models.clone(),
            raw: self.raw.clone(),
        }
    }
    fn key(&self) -> String {
        format!("{}:{}", self.provider.as_str(), self.purpose)
    }
    fn base(&self, cx: &gpui_kit::App) -> Option<AiModelPreference> {
        self.models.get(&self.purpose).cloned().or_else(|| {
            self.session.read(cx).snapshot.as_ref().and_then(|s| {
                s.settings
                    .models_for(self.provider)
                    .get(&self.purpose)
                    .cloned()
            })
        })
    }
    pub fn selected(&self, cx: &gpui_kit::App) -> Result<AiModelPreference, String> {
        if self.busy {
            return Err("モデルの一覧を取得しています。 / Loading available models.".into());
        }
        let configured = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|snapshot| {
                snapshot
                    .settings
                    .models_for(self.provider)
                    .get(&self.purpose)
                    .cloned()
            });
        let enabled = self
            .raw
            .get(&self.key())
            .map(|raw| raw.get("enabled").is_some_and(|value| value == "true"));
        let base = selection_base(enabled, self.models.get(&self.purpose).cloned(), configured);
        let Some(raw) = self
            .raw
            .get(&self.key())
            .filter(|raw| raw.get("enabled").is_some_and(|v| v == "true"))
        else {
            return base.ok_or_else(|| {
                "AI設定でモデルを選ぶか、この要求で上書きを有効にしてください。 / Choose a configured model or enable a request override."
                    .into()
            });
        };
        let base = base.unwrap_or(AiModelPreference {
            model_id: String::new(),
            transcription_mode: "transcribe".into(),
            recommended_output_tokens: true,
            max_output_tokens: crate::application::models::recommended_tokens(
                self.provider,
                &self.purpose,
                "",
                "transcribe",
            ),
            thinking_level: None,
            thinking_budget: None,
        });
        parse_model(raw, &base, self.provider, &self.purpose)
    }
    fn emit(&mut self, cx: &mut Context<Self>) {
        cx.emit(self.values());
        cx.notify();
    }
    fn changed(&mut self, name: &str, value: String, cx: &mut Context<Self>) {
        if self.frozen() {
            return;
        }
        let key = self.key();
        let raw = self.raw.entry(key).or_default();
        if name == "modelId"
            && self.provider == AiProvider::Vertex
            && self.purpose == "transcription"
        {
            let id = value.trim();
            if id.starts_with("gemini-") {
                let mode = if id.contains("transcribe") {
                    "transcribe"
                } else {
                    "subtitles"
                };
                raw.insert("transcriptionMode".into(), mode.into());
            }
        }
        raw.insert(name.into(), value);
        self.revision += 1;
        self.error = None;
        self.emit(cx);
    }
    fn frozen(&self) -> bool {
        self.disabled || self.busy || self.store.frozen() || self.store.retired(self.generation)
    }
    fn initialize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.inputs.is_empty() {
            return;
        }
        let base = self.base(cx).unwrap_or(AiModelPreference {
            model_id: String::new(),
            transcription_mode: "transcribe".into(),
            recommended_output_tokens: true,
            max_output_tokens: crate::application::models::recommended_tokens(
                self.provider,
                &self.purpose,
                "",
                "transcribe",
            ),
            thinking_level: None,
            thinking_budget: None,
        });
        let key = self.key();
        let defaults = default_raw(&base, self.models.contains_key(&self.purpose));
        let raw = self.raw.entry(key.clone()).or_insert(defaults).clone();
        for name in ["modelId", "maxOutputTokens", "thinkingBudget"] {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(raw.get(name).cloned().unwrap_or_default())
            });
            self.input_subscriptions.push(cx.subscribe(
                &input,
                move |this, _, event: &InputEditsEvent, cx| {
                    if let Some((_, text)) = event.edits().last() {
                        this.changed(name, text.to_string(), cx);
                    }
                },
            ));
            self.inputs.insert(name, input);
        }
    }
    fn discover(&mut self, cx: &mut Context<Self>) {
        if self.frozen() {
            return;
        }
        let guard = match self.store.operation() {
            Ok(guard) => guard,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let provider = self.provider;
        let location = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .map(|s| s.settings.vertex_location.clone());
        let revision = self.revision;
        self.busy = true;
        run(
            &backend,
            cx,
            async move {
                let _guard = guard;
                if provider == AiProvider::Openai {
                    commands::models::list_openai_models(&state).await
                } else {
                    commands::models::list_vertex_models(&state, location).await
                }
            },
            move |this, result, _| {
                this.busy = false;
                if this.revision != revision {
                    return;
                }
                match result {
                    Ok(models) => {
                        this.discovered = models;
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }
}

struct SegmentedField<'a> {
    id: &'static str,
    field: &'static str,
    label: String,
    scope: &'a str,
    current: &'a str,
    choices: Vec<(&'static str, String)>,
}

impl ModelForm {
    fn render_segmented_field(
        &self,
        spec: SegmentedField<'_>,
        cx: &Context<Self>,
    ) -> gpui_kit::Div {
        let selected = spec.choices.iter().position(|(v, _)| *v == spec.current);
        let values: Vec<&'static str> = spec.choices.iter().map(|(v, _)| *v).collect();
        let owner = cx.entity().downgrade();
        let id = spec.id;
        let field = spec.field;
        column().gap_1().child(spec.label.clone()).child(
            SegmentedControl::new(id)
                .self_start()
                .options(spec.choices.into_iter().map(|(v, text)| {
                    let suffix = if v.is_empty() { "default" } else { v };
                    SegmentedOption::new(format!("{id}-{suffix}"), text)
                }))
                .selected_index(selected)
                .disabled(self.frozen())
                .accessibility_label(format!("{} · {}", spec.scope, spec.label))
                .on_select(move |ix, _, cx| {
                    if let Some(value) = values.get(ix) {
                        let _ = owner.update(cx, |this, cx| {
                            this.changed(field, (*value).into(), cx);
                        });
                    }
                }),
        )
    }
}
fn selection_base(
    enabled: Option<bool>,
    overridden: Option<AiModelPreference>,
    configured: Option<AiModelPreference>,
) -> Option<AiModelPreference> {
    if enabled == Some(false) {
        configured
    } else {
        overridden.or(configured)
    }
}
fn default_raw(model: &AiModelPreference, enabled: bool) -> BTreeMap<String, String> {
    [
        ("enabled".into(), enabled.to_string()),
        (
            "recommendedOutputTokens".into(),
            model.recommended_output_tokens.to_string(),
        ),
        ("modelId".into(), model.model_id.clone()),
        ("transcriptionMode".into(), model.transcription_mode.clone()),
        (
            "maxOutputTokens".into(),
            model.max_output_tokens.to_string(),
        ),
        (
            "thinkingLevel".into(),
            model.thinking_level.clone().unwrap_or_default(),
        ),
        (
            "thinkingBudget".into(),
            model
                .thinking_budget
                .map(|n| n.to_string())
                .unwrap_or_default(),
        ),
    ]
    .into()
}
fn integer(raw: &str, min: u32, max: u32) -> Option<u32> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u32>().ok().filter(|n| *n >= min && *n <= max)
}
fn parse_model(
    raw: &BTreeMap<String, String>,
    base: &AiModelPreference,
    provider: AiProvider,
    purpose: &str,
) -> Result<AiModelPreference, String> {
    let value = |key: &str| raw.get(key).map(String::as_str).unwrap_or("");
    let id = value("modelId").trim();
    if id.is_empty() {
        return Err("モデルIDを入力してください。 / Enter a model ID.".into());
    }
    // Older raw overrides only stored an explicit number.
    let recommended = value("recommendedOutputTokens") == "true";
    let tokens = if provider == AiProvider::Openai && purpose == "transcription" {
        // This endpoint accepts no output-token parameter.
        base.max_output_tokens
    } else if recommended {
        crate::application::models::recommended_tokens(
            provider,
            purpose,
            id,
            value("transcriptionMode"),
        )
    } else {
        integer(value("maxOutputTokens"), 1, 1_048_576).ok_or(
            "出力上限トークンは1〜1,048,576の整数で入力してください。 / Output tokens must be a complete integer between 1 and 1,048,576.",
        )?
    };
    let level = value("thinkingLevel").trim().to_ascii_uppercase();
    if !["", "MINIMAL", "LOW", "MEDIUM", "HIGH", "XHIGH"].contains(&level.as_str()) {
        return Err(
            "思考レベルは空欄・minimal・low・medium・high・xhighのいずれかを指定してください。 / Thinking level must be empty, minimal, low, medium, high or xhigh."
                .into(),
        );
    }
    let budget = if value("thinkingBudget").is_empty() {
        None
    } else {
        Some(
            integer(value("thinkingBudget"), 0, 65536).ok_or(
                "思考トークン予算は0〜65,536の整数で入力してください。 / Thinking budget must be an integer between 0 and 65,536.",
            )? as i32,
        )
    };
    if !level.is_empty() && budget.is_some() {
        return Err(
            "思考レベルと思考トークン予算はどちらか一方のみ指定してください。 / Choose a thinking level or a token budget, not both."
                .into(),
        );
    }
    let mode = value("transcriptionMode");
    if !["transcribe", "subtitles"].contains(&mode) {
        return Err(
            "対応している文字起こしモードを選択してください。 / Use a supported transcription mode."
                .into(),
        );
    }
    if provider == AiProvider::Openai && budget.is_some() {
        return Err(
            "OpenAIでは思考トークン予算ではなく思考レベルを指定してください。 / OpenAI uses thinking levels, not a thinking token budget."
                .into(),
        );
    }
    if provider == AiProvider::Vertex && id.to_ascii_lowercase().starts_with("gemini-4-") {
        if budget.is_some() {
            return Err(
                "Gemini 4では思考トークン予算ではなく思考レベル（LOW・MEDIUM・HIGH・XHIGH）を使用してください。 / Gemini 4 uses thinking levels (LOW, MEDIUM, HIGH, XHIGH), not a thinking token budget."
                    .into(),
            );
        }
        if level == "MINIMAL" {
            return Err(
                "Gemini 4はMINIMAL思考レベルに対応していません。LOW・MEDIUM・HIGH・XHIGHを指定してください。 / Gemini 4 does not support MINIMAL thinking level; use LOW, MEDIUM, HIGH, or XHIGH."
                    .into(),
            );
        }
    }
    Ok(AiModelPreference {
        model_id: id.into(),
        transcription_mode: mode.into(),
        recommended_output_tokens: recommended,
        max_output_tokens: tokens,
        thinking_level: (!level.is_empty()).then_some(level),
        thinking_budget: budget,
    })
}
impl Render for ModelForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.initialize(window, cx);
        let theme = cx.theme().clone();
        let frozen = self.frozen();
        let raw = self.raw.get(&self.key()).cloned().unwrap_or_default();
        let purpose = localized(
            cx,
            match self.purpose.as_str() {
                "transcription" => "文字起こし / Transcription",
                "translation" => "翻訳 / Translation",
                "explanation" => "解説 / Explanation",
                _ => "語彙提案 / Vocabulary suggestions",
            },
        );
        let provider_label = super::provider_name(self.provider);
        let model_scope = format!("{provider_label} · {purpose}");
        let enabled = raw.get("enabled").is_some_and(|v| v == "true");
        let is_gemini_4 = self.provider == AiProvider::Vertex
            && raw
                .get("modelId")
                .is_some_and(|id| id.trim().to_ascii_lowercase().starts_with("gemini-4-"));
        let mut content = column()
            .p_3()
            .border_1()
            .border_color(theme.border)
            .child(locale_format!(
                cx,
                "この要求のモデル設定 · {provider_label} · {purpose}",
                "Model for this request · {provider_label} · {purpose}"
            ))
            .child(
                Switch::new("override-request-model")
                    .self_start()
                    .label(localized(
                        cx,
                        "この要求だけモデル設定を上書き / Override model settings for this request",
                    ))
                    .checked(enabled)
                    .disabled(frozen)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        this.changed("enabled", checked.to_string(), cx);
                    })),
            );
        if enabled {
            let model_id_label = localized(cx, "モデルID / Model ID");
            content = content.child(
                column().child(model_id_label.clone()).child(
                    Input::new(&self.inputs["modelId"])
                        .aria_label(format!("{model_scope} · {model_id_label}"))
                        .disabled(frozen),
                ),
            );
            if self.provider == AiProvider::Vertex && self.purpose == "transcription" {
                content = content.child(
                    self.render_segmented_field(
                        SegmentedField {
                            id: "request-transcription-mode",
                            field: "transcriptionMode",
                            label: localized(cx, "文字起こしモード / Transcription mode"),
                            scope: &model_scope,
                            current: raw
                                .get("transcriptionMode")
                                .map(String::as_str)
                                .unwrap_or("transcribe"),
                            choices: vec![
                                (
                                    "transcribe",
                                    localized(cx, "逐語・単語時刻 / Verbatim and word timing"),
                                ),
                                (
                                    "subtitles",
                                    localized(cx, "字幕区間を生成 / Generate timed cues"),
                                ),
                            ],
                        },
                        cx,
                    ),
                );
            }
            if self.provider != AiProvider::Openai || self.purpose != "transcription" {
                let recommended = raw
                    .get("recommendedOutputTokens")
                    .is_some_and(|v| v == "true");
                let limit = crate::application::models::recommended_tokens(
                    self.provider,
                    &self.purpose,
                    raw.get("modelId").map_or("", String::as_str),
                    raw.get("transcriptionMode")
                        .map_or("transcribe", String::as_str),
                );
                let label = localized(
                    cx,
                    "要求ごとの出力上限トークン / Maximum output tokens per request",
                );
                content = content.child(self.render_segmented_field(
                    SegmentedField {
                        id: "request-output-policy",
                        field: "recommendedOutputTokens",
                        scope: &model_scope,
                        label: label.clone(),
                        current: if recommended { "true" } else { "false" },
                        choices: vec![
                            (
                                "true",
                                locale_format!(
                                    cx,
                                    "モデル推奨 ({})",
                                    "Model recommendation ({})",
                                    limit
                                ),
                            ),
                            ("false", localized(cx, "数値指定 / Custom limit")),
                        ],
                    },
                    cx,
                ));
                if !recommended {
                    content = content.child(
                        Input::new(&self.inputs["maxOutputTokens"])
                            .aria_label(format!("{model_scope} · {label}"))
                            .disabled(frozen),
                    );
                }
            }
            if self.provider != AiProvider::Openai {
                let mut level_choices: Vec<(&'static str, String)> =
                    vec![("", localized(cx, "既定 / Default"))];
                if !is_gemini_4 {
                    level_choices.push(("MINIMAL", "MINIMAL".into()));
                }
                level_choices.extend([
                    ("LOW", "LOW".into()),
                    ("MEDIUM", "MEDIUM".into()),
                    ("HIGH", "HIGH".into()),
                    ("XHIGH", "XHIGH".into()),
                ]);
                let current_level = raw
                    .get("thinkingLevel")
                    .map(|v| v.trim().to_ascii_uppercase())
                    .unwrap_or_default();
                content = content.child(self.render_segmented_field(
                    SegmentedField {
                        id: "request-thinking-level",
                        field: "thinkingLevel",
                        label: localized(cx, "思考レベル / Thinking level"),
                        scope: &model_scope,
                        current: &current_level,
                        choices: level_choices,
                    },
                    cx,
                ));
                if !is_gemini_4 {
                    let budget_label = localized(
                        cx,
                        "思考トークン予算（レベル指定と併用不可） / Thinking token budget",
                    );
                    content = content.child(
                        column().child(budget_label.clone()).child(
                            Input::new(&self.inputs["thinkingBudget"])
                                .aria_label(format!("{model_scope} · {budget_label}"))
                                .disabled(frozen),
                        ),
                    );
                }
            }
            content = content.child(
                row().child(
                    Button::new("discover-request-models")
                        .label(localized(cx, "利用可能なモデルを取得 / Discover models"))
                        .disabled(frozen)
                        .on_click(cx.listener(|this, _, _, cx| this.discover(cx))),
                ),
            );
            if !self.discovered.is_empty() {
                content = content.child(
                    row().flex_wrap().gap_2().children(
                        self.discovered
                            .iter()
                            .take(100)
                            .enumerate()
                            .map(|(index, model)| {
                                let id = model.id.clone();
                                Button::new(("choose-request-model", index))
                                    .label(format!("{} · {}", model.id, model.display_name))
                                    .disabled(frozen)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.inputs["modelId"].update(cx, |input, cx| {
                                            input.set_value(id.clone(), window, cx)
                                        });
                                        this.changed("modelId", id.clone(), cx);
                                    }))
                            }),
                    ),
                );
            }
            if let Err(error) = self.selected(cx) {
                content = content.child(
                    Alert::error("model-form-validation-error", localized(cx, error)).small(),
                );
            }
        }
        if let Some(error) = &self.error {
            content = content.child(Alert::error("model-form-error", localized(cx, error)).small());
        }
        content
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn base() -> AiModelPreference {
        AiModelPreference {
            model_id: "configured".into(),
            transcription_mode: "transcribe".into(),
            recommended_output_tokens: false,
            max_output_tokens: 4096,
            thinking_level: None,
            thinking_budget: None,
        }
    }
    #[test]
    fn legacy_numbers_are_explicit_and_recommendations_follow_the_current_model_and_endpoint() {
        let b = base();
        let mut raw = default_raw(&b, true);
        raw.remove("recommendedOutputTokens");
        raw.insert("modelId".into(), "gemini-3.5-transcribe".into());
        assert_eq!(
            parse_model(&raw, &b, AiProvider::Vertex, "transcription")
                .unwrap()
                .max_output_tokens,
            4096
        );
        raw.insert("recommendedOutputTokens".into(), "true".into());
        assert_eq!(
            parse_model(&raw, &b, AiProvider::Vertex, "transcription")
                .unwrap()
                .max_output_tokens,
            32_768
        );
        raw.insert("modelId".into(), "gemini-4-argon".into());
        assert_eq!(
            parse_model(&raw, &b, AiProvider::Vertex, "transcription")
                .unwrap()
                .max_output_tokens,
            32_768
        );
        raw.insert("transcriptionMode".into(), "subtitles".into());
        assert_eq!(
            parse_model(&raw, &b, AiProvider::Vertex, "transcription")
                .unwrap()
                .max_output_tokens,
            65_536
        );
        raw.insert("modelId".into(), "unlisted-model".into());
        assert_eq!(
            parse_model(&raw, &b, AiProvider::Vertex, "translation")
                .unwrap()
                .max_output_tokens,
            16_384
        );
    }

    #[test]
    fn unfinished_integer_never_reuses_an_older_executable_value() {
        let b = base();
        let mut raw = default_raw(&b, true);
        raw.insert("maxOutputTokens".into(), "4096.".into());
        assert!(parse_model(&raw, &b, AiProvider::Vertex, "translation").is_err());
    }
    #[test]
    fn thinking_controls_remain_typed() {
        let b = base();
        let mut raw = default_raw(&b, true);
        raw.insert("thinkingLevel".into(), "high".into());
        raw.insert("thinkingBudget".into(), "1024".into());
        assert!(parse_model(&raw, &b, AiProvider::Openai, "transcription").is_err());
        raw.remove("thinkingBudget");
        raw.insert("thinkingLevel".into(), "xhigh".into());
        raw.insert("modelId".into(), "gemini-4-argon".into());
        let gemini4 = parse_model(&raw, &b, AiProvider::Vertex, "explanation").unwrap();
        assert_eq!(gemini4.thinking_level.as_deref(), Some("XHIGH"));
        raw.insert("thinkingLevel".into(), "minimal".into());
        assert!(parse_model(&raw, &b, AiProvider::Vertex, "explanation").is_err());
    }
    #[test]
    fn turning_off_a_restored_override_uses_the_current_global_model() {
        let configured = base();
        let mut custom = base();
        custom.model_id = "restored-custom".into();
        let chosen =
            selection_base(Some(false), Some(custom.clone()), Some(configured.clone())).unwrap();
        assert_eq!(chosen.model_id, "configured");
        assert_eq!(
            selection_base(Some(true), Some(custom.clone()), Some(configured.clone()))
                .unwrap()
                .model_id,
            "restored-custom"
        );
        assert_eq!(
            selection_base(None, Some(custom), Some(configured))
                .unwrap()
                .model_id,
            "restored-custom"
        );
    }
}
