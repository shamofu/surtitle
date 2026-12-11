// SPDX-License-Identifier: GPL-3.0-or-later
//! Native settings and tool-management forms.
use super::{
    editors::{EditorKey, EditorRegistry},
    session::{self, Route, Session, UiEvent},
    style::*,
};
use crate::{
    application::{
        changes::ChangeDomain, operations::OperationProgress, tool_runtime::ExternalCandidate,
    },
    commands,
    controller::editing::{EditFields, EditorView},
};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Selectable,
    button::ButtonVariants,
    input::{Input, InputEditsEvent, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState},
    slider::{SliderEvent, SliderState, SliderValue},
};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, Subscription, Window, div, prelude::*, px,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    sync::atomic::Ordering,
};
mod forms;
mod models;
mod render;
mod section_rail;
mod tools;

pub(super) const CATEGORIES: [(&str, &str, &str, IconName); 5] = [
    ("learning", "学習", "Learning", IconName::Globe),
    (
        "appearance",
        "表示",
        "Appearance",
        IconName::SlidersHorizontal,
    ),
    ("ai", "AI", "AI", IconName::KeyRound),
    ("tools", "ツール", "Tools", IconName::Wrench),
    ("data", "データ", "Data", IconName::Archive),
];

struct InputBinding {
    state: Entity<InputState>,
    delivered: String,
}

#[derive(Clone)]
struct LanguageOption {
    code: &'static str,
    label: &'static str,
    alternate: &'static str,
}

impl SelectItem for LanguageOption {
    type Value = &'static str;

    fn value(&self) -> &Self::Value {
        &self.code
    }

    fn title(&self) -> gpui_kit::SharedString {
        self.label.into()
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        [self.code, self.label, self.alternate]
            .iter()
            .any(|part| part.to_lowercase().contains(&query))
    }
}

type LanguagePicker = SelectState<SearchableVec<LanguageOption>>;

struct InputField<'a> {
    name: &'a str,
    label: String,
    hint: Option<String>,
    value: String,
    disabled: bool,
    trailing: Option<AnyElement>,
}

pub(crate) struct SettingsView {
    session: Entity<Session>,
    editors: Entity<EditorRegistry>,
    key: Option<EditorKey>,
    rail: section_rail::SectionRail,
    inputs: BTreeMap<String, InputBinding>,
    language_pickers: BTreeMap<(String, bool), Entity<LanguagePicker>>,
    retention_details: Option<bool>,
    viewport_size: Option<gpui_kit::Size<gpui_kit::Pixels>>,
    pacing_slider: Entity<SliderState>,
    model_purpose: &'static str,
    pending: BTreeSet<String>,
    error: Option<String>,
    notice: Option<String>,
    catalogue: Vec<surtitle_ai::DiscoveredModel>,
    catalogue_identity: String,
    credential_revision: u64,
    candidates: Vec<ExternalCandidate>,
    choose_external: BTreeSet<String>,
    operations: Vec<OperationProgress>,
    operations_dirty: bool,
    generation: u64,
    subscriptions: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(
        session: Entity<Session>,
        editors: Entity<EditorRegistry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let key = editors
            .update(cx, |registry, cx| {
                registry.ensure("settings", "default", cx)
            })
            .ok();
        let generation = session.read(cx).backend.generation.load(Ordering::Acquire);
        let observed = cx.observe(&editors, |this, _, cx| {
            this.ensure_editor(cx);
            cx.notify();
        });
        let snapshots = cx.subscribe(&session, |this, _, event: &UiEvent, cx| {
            if matches!(event, UiEvent::Snapshot) {
                this.ensure_editor(cx);
                cx.notify();
            }
            if let UiEvent::OpenSettings(category) = event {
                this.blur(cx);
                let index = CATEGORIES
                    .iter()
                    .position(|(id, _, _, _)| *id == *category)
                    .unwrap_or(0);
                this.rail.open_at(index, category, cx);
                cx.notify();
            }
            if matches!(event,UiEvent::Changed(change) if change.domain==ChangeDomain::Operations) {
                this.load_operations(cx);
            }
        });
        let pacing_slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(60.)
                .step(1.)
                .default_value((surtitle_core::DEFAULT_AI_PACING_INTERVAL_MS / 1000) as f32)
        });
        let pacing_events = cx.subscribe(&pacing_slider, |this, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(SliderValue::Single(value)) = event {
                this.input_changed(
                    "aiPacingIntervalMs",
                    &((*value as u32 * 1000).to_string()),
                    cx,
                );
            }
        });
        let mut this = Self {
            session,
            editors,
            key,
            rail: section_rail::SectionRail::new(CATEGORIES.len(), cx),
            inputs: BTreeMap::new(),
            language_pickers: BTreeMap::new(),
            retention_details: None,
            viewport_size: None,
            pacing_slider,
            model_purpose: "transcription",
            pending: BTreeSet::new(),
            error: None,
            notice: None,
            catalogue: vec![],
            catalogue_identity: String::new(),
            credential_revision: 0,
            candidates: vec![],
            choose_external: BTreeSet::new(),
            operations: vec![],
            operations_dirty: false,
            generation,
            subscriptions: vec![observed, snapshots, pacing_events],
        };
        this.ensure_input("apiKey", "", true, window, cx);
        this.scan_tools(false, cx);
        this.load_operations(cx);
        this
    }
    fn ensure_editor(&mut self, cx: &mut Context<Self>) {
        let generation = self
            .session
            .read(cx)
            .backend
            .generation
            .load(Ordering::Acquire);
        if generation != self.generation {
            self.generation = generation;
            self.pending.clear();
            self.catalogue.clear();
            self.catalogue_identity.clear();
            self.credential_revision = self.credential_revision.wrapping_add(1);
        }
        if self
            .key
            .as_ref()
            .is_none_or(|key| self.editors.read(cx).view(key).is_none())
            && !self.editors.read(cx).frozen()
        {
            self.key = self
                .editors
                .update(cx, |registry, cx| {
                    registry.ensure("settings", "default", cx)
                })
                .ok();
        }
    }
    fn editing(&self, cx: &Context<Self>) -> EditorView {
        self.key
            .as_ref()
            .and_then(|key| self.editors.read(cx).view(key))
            .cloned()
            .unwrap_or_default()
    }
    fn frozen(&self, cx: &Context<Self>) -> bool {
        self.editors.read(cx).frozen() || !self.editing(cx).ready
    }
    fn t(&self, ja: &str, en: &str, cx: &Context<Self>) -> String {
        self.session.read(cx).text(ja, en).into()
    }
    fn fields(&self, cx: &Context<Self>) -> EditFields {
        self.editing(cx).fields
    }
    fn change(&mut self, fields: EditFields, cx: &mut Context<Self>) {
        if self.frozen(cx) {
            return;
        }
        if let Some(key) = &self.key {
            self.editors.update(cx, |registry, cx| {
                registry.change(key, fields, cx);
            });
        }
    }
    fn change_one(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        self.change(EditFields::from([(key.into(), value.into())]), cx);
    }
    pub fn toggle_theme(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let dark = match self.fields(cx).get("theme").map(String::as_str) {
            Some("dark") => true,
            Some("light") => false,
            _ => cx.theme().mode.is_dark(),
        };
        self.change_one("theme", if dark { "light" } else { "dark" }, cx);
        self.blur(cx);
    }
    fn blur(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = &self.key {
            self.editors.update(cx, |registry, cx| {
                registry.blur(key, cx);
            });
        }
    }
    fn ensure_input(
        &mut self,
        name: &str,
        value: &str,
        secret: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(binding) = self.inputs.get_mut(name) {
            let current = binding.state.read(cx).value().to_string();
            // Immutable edit events can still be queued. Never replace text ahead
            // of the last delivered edit with an older service completion.
            if current == binding.delivered && current != value {
                binding.state.update(cx, |state, cx| {
                    state.set_value(value.to_owned(), window, cx)
                });
                binding.delivered = value.into();
            }
            return binding.state.clone();
        }
        let state = cx.new(|cx| {
            let mut input = InputState::new(window, cx).masked(secret);
            input.set_value(value.to_owned(), window, cx);
            input
        });
        let field = name.to_owned();
        self.subscriptions.push(cx.subscribe(
            &state,
            move |this, _, event: &InputEditsEvent, cx| {
                if let Some((_, text)) = event.edits().last() {
                    let raw = text.to_string();
                    if let Some(binding) = this.inputs.get_mut(&field) {
                        binding.delivered = raw.clone();
                    }
                    this.input_changed(&field, &raw, cx);
                }
            },
        ));
        self.subscriptions
            .push(cx.subscribe(&state, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    this.blur(cx);
                }
            }));
        self.inputs.insert(
            name.into(),
            InputBinding {
                state: state.clone(),
                delivered: value.into(),
            },
        );
        state
    }
    fn input_changed(&mut self, name: &str, raw: &str, cx: &mut Context<Self>) {
        if name == "apiKey" || name.starts_with("toolPath:") {
            cx.notify();
            return;
        }
        if self.frozen(cx) {
            return;
        }
        let fields = self.fields(cx);
        let patch = if name == "retentionInput" {
            forms::retention_patch(raw)
        } else if name == "vertexLocation" {
            match forms::location_patch(&fields, raw) {
                Ok(patch) => patch,
                Err(error) => {
                    self.error = Some(error);
                    cx.notify();
                    return;
                }
            }
        } else if let Some(rest) = name.strip_prefix("model:") {
            let parts: Vec<_> = rest.split(':').collect();
            if parts.len() != 3 {
                return;
            }
            match forms::model_patch(&fields, parts[0], parts[1], parts[2], raw) {
                Ok(patch) => patch,
                Err(error) => {
                    self.error = Some(error);
                    cx.notify();
                    return;
                }
            }
        } else {
            EditFields::from([(name.into(), raw.into())])
        };
        self.change(patch, cx);
    }
    fn input(
        &mut self,
        name: &str,
        label: (String, Option<String>),
        value: String,
        disabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (label, hint) = label;
        self.input_field(
            InputField {
                name,
                label,
                hint,
                value,
                disabled,
                trailing: None,
            },
            window,
            cx,
        )
    }
    fn input_field(
        &mut self,
        field: InputField<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let InputField {
            name,
            label,
            hint,
            value,
            disabled,
            trailing,
        } = field;
        let state = self.ensure_input(name, &value, name == "apiKey", window, cx);
        let is_language = matches!(name, "learningLanguage" | "explanationLanguage");
        let field_input = Input::new(&state)
            .id(gpui_kit::SharedString::from(format!("settings-{name}")))
            .accessibility_id(format!("settings-{name}"))
            .aria_label(label.clone())
            .disabled(disabled)
            .h(px(42.));
        let language_picker = is_language.then(|| {
            let picker = self.language_picker(name, &value, window, cx);
            let picker_label = self.t(
                &format!("{label}を一覧から選ぶ"),
                &format!("Select {label} from the list"),
                cx,
            );
            Select::new(&picker)
                .id(gpui_kit::SharedString::from(format!(
                    "language-options-{name}"
                )))
                .accessibility_label(picker_label)
                .placeholder(self.t("言語を選ぶ", "Choose a language", cx))
                .search_placeholder(self.t("言語名・コードで検索", "Search by name or code", cx))
                .menu_width(px(240.))
                .w(px(136.))
                .disabled(disabled)
                .into_any_element()
        });
        let field_row = match trailing.or(language_picker) {
            Some(action) => row()
                .gap_2()
                .items_center()
                .child(field_input.flex_1().min_w(px(120.)))
                .child(action)
                .into_any_element(),
            None => field_input.w_full().into_any_element(),
        };
        column()
            .gap_1()
            .min_w(px(0.))
            .when(!label.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(TEXT_LABEL))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(label),
                )
            })
            .child(field_row)
            .when_some(hint, |view, hint| view.child(muted(hint)))
            .into_any_element()
    }
    fn language_picker(
        &mut self,
        name: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<LanguagePicker> {
        let japanese = self.session.read(cx).text("ja", "en") == "ja";
        let key = (name.to_owned(), japanese);
        let picker = self.language_pickers.entry(key).or_insert_with(|| {
            let options = super::languages::LANGUAGES
                .iter()
                .map(|&(code, ja, en)| {
                    let (label, alternate) = if japanese { (ja, en) } else { (en, ja) };
                    LanguageOption {
                        code,
                        label,
                        alternate,
                    }
                })
                .collect::<Vec<_>>();
            let picker = cx.new(|cx| {
                SelectState::new(SearchableVec::new(options), None, window, cx).searchable(true)
            });
            let field = name.to_owned();
            self.subscriptions
                .push(cx.subscribe(&picker, move |this, _, event, cx| {
                    if let SelectEvent::Confirm(Some(code)) = event {
                        this.input_changed(&field, code, cx);
                    }
                }));
            picker
        });
        let code = super::languages::LANGUAGES
            .iter()
            .find(|(code, _, _)| code.eq_ignore_ascii_case(value.trim()))
            .map(|&(code, _, _)| code);
        if picker.read(cx).selected_value().copied() != code {
            picker.update(cx, |state, cx| match code {
                Some(code) => state.set_selected_value(&code, window, cx),
                None => state.set_selected_index(None, window, cx),
            });
        }
        picker.clone()
    }
    fn raw_input(
        &mut self,
        name: &str,
        label: String,
        hint: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let value = self.fields(cx).get(name).cloned().unwrap_or_default();
        let disabled = self.frozen(cx);
        let error = self
            .editing(cx)
            .ready
            .then(|| forms::field_error(name, &value))
            .flatten()
            .map(|(ja, en)| self.t(ja, en, cx));
        let error_space = forms::field_error(name, "").map(|(ja, en)| self.t(ja, en, cx));
        column()
            .gap_1()
            .child(self.input(name, (label, hint), value, disabled, window, cx))
            .when_some(error_space, |view, error_space| {
                view.child(
                    state_message(error.unwrap_or_default(), &[error_space.as_str()])
                        .text_size(px(13.))
                        .text_color(cx.theme().danger),
                )
            })
            .into_any_element()
    }
    fn select_choice(
        &mut self,
        key: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .fields(cx)
            .get(key)
            .is_some_and(|current| current == value)
        {
            return;
        }
        if key == "activeProvider"
            && let Some(binding) = self.inputs.get_mut("apiKey")
        {
            binding
                .state
                .update(cx, |input, cx| input.set_value("", window, cx));
            binding.delivered.clear();
        }
        if key == "retentionInput" && value == "custom" {
            self.retention_details = Some(true);
            cx.notify();
        } else {
            if key == "retentionInput" && ["85", "90", "95"].contains(&value) {
                self.retention_details = Some(false);
            }
            self.input_changed(key, value, cx);
        }
    }
    fn segmented_picker(
        &self,
        name: &str,
        aria_label: String,
        choices: Vec<(&'static str, String)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self.fields(cx).get(name).cloned().unwrap_or_default();
        let disabled = self.frozen(cx)
            || (name == "activeProvider"
                && (self.pending.contains("credential") || self.editing(cx).saving));
        let selected_index = choices.iter().position(|(value, _)| *value == current);
        let values: Vec<&'static str> = choices.iter().map(|(value, _)| *value).collect();
        let options: Vec<SegmentedOption> = choices
            .into_iter()
            .map(|(value, text)| SegmentedOption::new(format!("setting-{name}-{value}"), text))
            .collect();
        let key = name.to_owned();
        let owner = cx.entity().downgrade();
        SegmentedControl::new(gpui_kit::SharedString::from(format!("setting-{name}")))
            .options(options)
            .selected_index(selected_index)
            .disabled(disabled)
            .self_start()
            .accessibility_label(aria_label)
            .on_select(move |ix, window, cx| {
                if let Some(&value) = values.get(ix) {
                    let _ = owner.update(cx, |this, cx| {
                        this.select_choice(&key, value, window, cx);
                    });
                }
            })
            .into_any_element()
    }
    fn dropdown_picker(
        &self,
        name: &str,
        aria_label: String,
        choices: Vec<(&'static str, String)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self.fields(cx).get(name).cloned().unwrap_or_default();
        let disabled = self.frozen(cx)
            || (name == "activeProvider"
                && (self.pending.contains("credential") || self.editing(cx).saving));
        let selected = choices
            .iter()
            .find(|(value, _)| *value == current)
            .map_or_else(|| current.clone(), |(_, label)| label.clone());
        let key = name.to_owned();
        let owner = cx.entity().downgrade();
        button(gpui_kit::SharedString::from(format!("setting-{name}")))
            .label(selected)
            .icon(IconName::ChevronDown)
            .accessibility_id(format!("setting-{name}"))
            .accessibility_label(aria_label)
            .justify_between()
            .disabled(disabled)
            .dropdown_menu(move |mut menu, _, _| {
                for (value, label) in &choices {
                    let owner = owner.clone();
                    let key = key.clone();
                    let value = *value;
                    menu = menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(value == current)
                            .on_click(move |_, window, cx| {
                                let _ = owner.update(cx, |this, cx| {
                                    this.select_choice(&key, value, window, cx);
                                });
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }
    fn action(
        &mut self,
        name: &str,
        success: String,
        future: impl Future<Output = Result<(), String>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.frozen(cx) || self.pending.contains(name) {
            return;
        }
        self.pending.insert(name.into());
        self.error = None;
        self.notice = None;
        let name = name.to_owned();
        let backend = self.session.read(cx).backend.clone();
        session::run(&backend, cx, future, move |this, result, cx| {
            this.pending.remove(&name);
            match result {
                Ok(()) => this.notice = Some(success),
                Err(error) => this.error = Some(error),
            }
            this.session.update(cx, |session, cx| session.refresh(cx));
            if let Some(key) = &this.key {
                this.editors.update(cx, |registry, cx| {
                    registry.refresh(key, cx);
                });
            }
        });
    }
    fn load_operations(&mut self, cx: &mut Context<Self>) {
        if self.pending.contains("operation-read") {
            self.operations_dirty = true;
            return;
        }
        self.operations_dirty = false;
        self.pending.insert("operation-read".into());
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        session::run(
            &backend,
            cx,
            async move { commands::media_tools::list_operation_progress(&state) },
            |this, result, cx| {
                this.pending.remove("operation-read");
                if let Ok(operations) = result {
                    this.operations = operations;
                }
                if this.operations_dirty {
                    this.load_operations(cx);
                }
            },
        );
    }
}
