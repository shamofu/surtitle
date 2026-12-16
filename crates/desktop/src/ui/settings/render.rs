// SPDX-License-Identifier: GPL-3.0-or-later
use super::section_rail::RailEntry;
use super::*;
use gpui_kit::component::{
    button::{Button as KitButton, ButtonGroup},
    switch::Switch,
};
use gpui_kit::{App, FontWeight, Hsla, relative};

pub(super) const BODY_INDENT: f32 = 36.;

impl SettingsView {
    pub(super) fn select_section(&mut self, index: usize, cx: &mut Context<Self>) {
        self.blur(cx);
        self.rail.jump(index, cx);
        cx.notify();
    }
    fn located_card(&self, section_id: &str, cx: &App) -> (f32, Option<AnyElement>) {
        let tint = self.rail.located_tint(section_id, cx);
        let ring = self.rail.located_ring(tint, cx);
        (tint, ring)
    }

    fn learning_section(
        &mut self,
        resized: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fields = self.fields(cx);
        let frozen = self.frozen(cx);
        let (tint, ring) = self.located_card("learning", cx);

        let learning = self.raw_input(
            "learningLanguage",
            self.t("学習する言語", "Learning language", cx),
            Some(self.t(
                "一覧にない言語はコードでも指定できます。",
                "You can also enter a language code.",
                cx,
            )),
            window,
            cx,
        );
        let explanation = self.raw_input(
            "explanationLanguage",
            self.t("説明・翻訳の言語", "Explanation language", cx),
            None,
            window,
            cx,
        );
        let languages_card = setting_card(
            "learning-languages",
            IconName::Globe,
            self.t(
                "学習言語と翻訳言語",
                "Learning and explanation languages",
                cx,
            ),
            Some(self.t(
                "新しい教材に使う初期設定です。教材ごとに言語を選べます。",
                "Defaults for new content. Choose languages for each import.",
                cx,
            )),
            Vec::new(),
            Some(
                row()
                    .items_start()
                    .gap_4()
                    .flex_wrap()
                    .child(div().flex_1().min_w(px(220.)).child(learning))
                    .child(div().flex_1().min_w(px(220.)).child(explanation))
                    .into_any_element(),
            ),
            tint,
            ring,
            cx,
        );

        let proficiency_title = self.t("学習レベルの目安", "Learning level", cx);
        let proficiency_picker = self.dropdown_picker(
            "proficiency",
            proficiency_title.clone(),
            [
                (
                    "A1",
                    "挨拶や簡単な自己紹介ができる",
                    "Greetings and simple introductions",
                ),
                (
                    "A2",
                    "買い物など身近な会話ができる",
                    "Everyday exchanges, such as shopping",
                ),
                (
                    "B1",
                    "経験や考えを日常的な言葉で説明できる",
                    "Explain experiences and opinions in everyday language",
                ),
                (
                    "B2",
                    "複雑な話題でも議論や説明ができる",
                    "Discuss and explain complex topics",
                ),
                (
                    "C1",
                    "専門的な内容を理解し柔軟に表現できる",
                    "Understand specialist content and express yourself flexibly",
                ),
                (
                    "C2",
                    "細かなニュアンスまで理解し表現できる",
                    "Understand and express subtle nuances",
                ),
            ]
            .into_iter()
            .map(|(level, ja, en)| (level, format!("{level}: {}", self.t(ja, en, cx))))
            .collect(),
            cx,
        );
        let proficiency_card = setting_card(
            "learning-proficiency",
            IconName::BookOpen,
            proficiency_title,
            Some(self.t(
                "選択した表現のAI解説の難しさに反映します。迷ったらB1から始め、解説に合わせて調整してください。",
                "Controls the difficulty of AI explanations for selected phrases. Start at B1 if unsure, then adjust to suit the explanations.",
                cx,
            )),
            vec![div().max_w(px(360.)).child(proficiency_picker).into_any_element()],
            None,
            0.,
            None,
            cx,
        );

        let retention_title = self.t("復習の頻度", "Review frequency", cx);
        let retention_picker = self.dropdown_picker(
            "retentionInput",
            retention_title.clone(),
            vec![
                (
                    "85",
                    self.t("少なめ（復習の負担を抑える）", "Lighter: fewer reviews", cx),
                ),
                (
                    "90",
                    self.t(
                        "標準・おすすめ（バランスよく復習）",
                        "Standard (recommended): balanced reviews",
                        cx,
                    ),
                ),
                (
                    "95",
                    self.t(
                        "多め（忘れる前にこまめに復習）",
                        "More frequent: review before forgetting",
                        cx,
                    ),
                ),
                (
                    "custom",
                    self.t("カスタム（詳細を調整）", "Custom: adjust details", cx),
                ),
            ],
            cx,
        );
        let retention_raw = fields.get("retentionInput").map(String::as_str);
        let retention_has_error = self.editing(cx).ready
            && retention_raw.is_some_and(|raw| forms::field_error("retentionInput", raw).is_some());
        let retention_is_custom =
            retention_raw.is_none_or(|value| !["85", "90", "95"].contains(&value));
        let custom = retention_has_error || self.retention_details.unwrap_or(retention_is_custom);
        let details_content = custom.then(|| {
            let details = self.raw_input(
                "retentionInput",
                self.t("目標の記憶保持率（%）", "Target retention (%)", cx),
                Some(self.t(
                    "高い値ほど復習が増えます。70〜97%、標準は90%です。",
                    "Higher values mean more reviews. Range: 70–97%; standard: 90%.",
                    cx,
                )),
                window,
                cx,
            );
            let s = surfaces(cx);
            div()
                .pt_2()
                .child(
                    column()
                        .pl_3()
                        .pr_3()
                        .py_2()
                        .rounded(px(RADIUS_SM))
                        .border_l_2()
                        .border_color(s.accent_edge)
                        .bg(cx.theme().background)
                        .child(details),
                )
                .into_any_element()
        });
        let retention_details_panel = super::super::motion_controls::collapsible_reveal(
            "settings-retention-details-reveal",
            details_content,
            resized,
            window,
            cx,
        );
        let retention_disclosure = column()
            .gap_0()
            .child(
                div().child(
                    compact_button("settings-retention-details")
                        .accessibility_id("settings-retention-details")
                        .ghost()
                        .toggled(custom)
                        .icon(if custom {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .label(self.t("復習の詳細設定", "Advanced review settings", cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.retention_details = Some(!custom);
                            cx.notify();
                        })),
                ),
            )
            .when_some(retention_details_panel, |group, panel| group.child(panel));

        let retention_card = setting_card(
            "learning-retention",
            IconName::RotateCcw,
            retention_title,
            Some(self.t(
                "記憶力の自己評価は不要です。復習の負担に合わせて選べます。",
                "No need to judge your memory. Choose the review workload that suits you.",
                cx,
            )),
            vec![
                div()
                    .max_w(px(360.))
                    .child(retention_picker)
                    .into_any_element(),
            ],
            Some(retention_disclosure.into_any_element()),
            0.,
            None,
            cx,
        );

        let autoplay_title = self.t(
            "復習時に音声を自動再生",
            "Play audio automatically during review",
            cx,
        );
        let autoplay_card = setting_card(
            "learning-autoplay",
            IconName::Volume2,
            autoplay_title.clone(),
            None,
            vec![
                Switch::new("settings-review-autoplay-audio")
                    .accessibility_label(autoplay_title)
                    .checked(
                        fields
                            .get("reviewAutoplayAudio")
                            .is_some_and(|raw| raw == "true"),
                    )
                    .disabled(frozen)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        this.change_one(
                            "reviewAutoplayAudio",
                            if *checked { "true" } else { "false" },
                            cx,
                        );
                        this.blur(cx);
                    }))
                    .into_any_element(),
            ],
            None,
            0.,
            None,
            cx,
        );

        let replay_title = self.t(
            "区間再生の前後の余白（ms）",
            "Playback context on each side (ms)",
            cx,
        );
        let replay_input = self.raw_input("replayContextMs", String::new(), None, window, cx);
        let replay_card = setting_card(
            "learning-replay",
            IconName::AudioLines,
            replay_title,
            Some(self.t(
                "出典の再生・リピートと新しく保存する音声に適用します。字幕の時刻や既存のカード音声は変わりません。",
                "Applies to source playback, repeat and newly saved audio. Subtitle times and existing card audio stay unchanged.",
                cx,
            )),
            Vec::new(),
            Some(div().max_w(px(240.)).child(replay_input).into_any_element()),
            0.,
            None,
            cx,
        );

        let sentence_pause_title = self.t("文末で一時停止", "Pause at sentence boundaries", cx);
        let sentence_pause_card = setting_card(
            "learning-sentence-pause",
            IconName::Pause,
            sentence_pause_title.clone(),
            None,
            vec![
                Switch::new("settings-sentence-pause")
                    .accessibility_label(sentence_pause_title)
                    .checked(fields.get("sentencePause").is_some_and(|raw| raw == "true"))
                    .disabled(frozen)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        this.change_one(
                            "sentencePause",
                            if *checked { "true" } else { "false" },
                            cx,
                        )
                    }))
                    .into_any_element(),
            ],
            None,
            0.,
            None,
            cx,
        );

        let gap_title = self.t("字幕のない区間", "Gaps between subtitles", cx);
        let gap_card = setting_card(
            "learning-gap-mode",
            IconName::Captions,
            gap_title.clone(),
            None,
            vec![self.segmented_picker(
                "captionGapMode",
                gap_title,
                vec![
                    (
                        "review",
                        self.t("直前の字幕を表示", "Review previous subtitle", cx),
                    ),
                    (
                        "preview",
                        self.t("次の字幕を表示", "Preview next subtitle", cx),
                    ),
                ],
                cx,
            )],
            None,
            0.,
            None,
            cx,
        );

        section_stack(
            "learning",
            section_heading(IconName::Globe, self.t("学習", "Learning", cx), None, cx),
            vec![
                languages_card,
                proficiency_card,
                retention_card,
                autoplay_card,
                replay_card,
                sentence_pause_card,
                gap_card,
            ],
        )
    }

    fn appearance_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let size_disabled = self.frozen(cx) || self.pending.contains("window-size");
        let (tint, ring) = self.located_card("appearance", cx);

        let locale_title = self.t("表示言語", "Interface language", cx);
        let locale_card = setting_card(
            "appearance-locale",
            IconName::Languages,
            locale_title.clone(),
            None,
            vec![self.segmented_picker(
                "locale",
                locale_title,
                vec![("ja", "日本語".into()), ("en", "English".into())],
                cx,
            )],
            None,
            tint,
            ring,
            cx,
        );

        let theme_title = self.t("テーマ", "Theme", cx);
        let theme_card = setting_card(
            "appearance-theme",
            IconName::Sun,
            theme_title.clone(),
            None,
            vec![self.segmented_picker(
                "theme",
                theme_title,
                vec![
                    ("dark", self.t("ダーク", "Dark", cx)),
                    ("light", self.t("ライト", "Light", cx)),
                    ("system", self.t("システムに合わせる", "System", cx)),
                ],
                cx,
            )],
            None,
            0.,
            None,
            cx,
        );

        let motion_title = self.t("アニメーション", "Animations", cx);
        let motion_card = setting_card(
            "appearance-motion",
            IconName::Sparkles,
            motion_title.clone(),
            Some(self.t(
                "動きを減らすと、画面の切り替えや開閉をすぐに完了します。",
                "Reduced motion makes transitions and dialogs complete immediately.",
                cx,
            )),
            vec![self.segmented_picker(
                "motionPreference",
                motion_title,
                vec![
                    (
                        "system",
                        self.t("OS設定に従う", "Follow system settings", cx),
                    ),
                    (
                        "reduce",
                        self.t("アニメーションを減らす", "Reduce motion", cx),
                    ),
                ],
                cx,
            )],
            None,
            0.,
            None,
            cx,
        );

        let presets = ButtonGroup::new("settings-window-size-presets")
            .self_start()
            .outline()
            .disabled(size_disabled)
            .children(
                [
                    ("hd", "1280 × 720"),
                    ("standard", "1600 × 900"),
                    ("full-hd", "1920 × 1080"),
                ]
                .into_iter()
                .map(|(preset, label)| {
                    KitButton::new(preset)
                        .label(label)
                        .h(px(38.))
                        .px_4()
                        .text_size(px(14.))
                        .font_features(tabular_numbers())
                        .disabled(size_disabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let host = this.session.read(cx).backend.host.clone();
                            let message = this.t(
                                "ウィンドウサイズを変更しました。",
                                "Window size updated.",
                                cx,
                            );
                            this.action(
                                "window-size",
                                message,
                                async move {
                                    commands::window::set_window_size_preset(host, preset.into())
                                        .await
                                },
                                cx,
                            );
                        }))
                }),
            );
        let window_size_card = setting_card(
            "appearance-window-size",
            IconName::Maximize,
            self.t("ウィンドウサイズ", "Window size", cx),
            Some(self.t(
                "画面に収まらない場合は作業領域に合わせて縮小します。",
                "Sizes are reduced to fit the display work area when needed.",
                cx,
            )),
            vec![presets.into_any_element()],
            None,
            0.,
            None,
            cx,
        );

        section_stack(
            "appearance",
            section_heading(
                IconName::SlidersHorizontal,
                self.t("表示", "Appearance", cx),
                None,
                cx,
            ),
            vec![locale_card, theme_card, motion_card, window_size_card],
        )
    }

    fn ai_section(
        &mut self,
        resized: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        section_stack(
            "ai",
            section_heading(IconName::KeyRound, self.t("AI", "AI", cx), None, cx),
            vec![self.ai_panel(resized, window, cx)],
        )
    }

    fn tools_section(
        &mut self,
        resized: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        section_stack(
            "tools",
            section_heading(
                IconName::Wrench,
                self.t("外部ツール", "External tools", cx),
                None,
                cx,
            ),
            vec![self.tools_panel(resized, window, cx)],
        )
    }

    fn data_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let (tint, ring) = self.located_card("data", cx);
        let actions = row()
            .flex_wrap()
            .gap_3()
            .child(
                button("settings-transfer")
                    .primary()
                    .label(self.t("エクスポート・復元を開く", "Export or restore", cx))
                    .disabled(self.frozen(cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.session
                            .update(cx, |session, cx| session.request_transfer(cx))
                    })),
            )
            .child(
                button("settings-recovery")
                    .label(self.t(
                        "保存されている未完了の入力",
                        "Recovered unfinished input",
                        cx,
                    ))
                    .disabled(self.frozen(cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.session
                            .update(cx, |session, cx| session.request_recovery(cx))
                    })),
            );
        let card = setting_card(
            "data-transfer",
            IconName::Archive,
            self.t("書き出し・復元・入力の復旧", "Export, restore, and recovery", cx),
            Some(self.t(
                "CSV・TSVでカードと用例の一覧を書き出せます。JSONは復習履歴を含む学習データを保存し、ZIPには各用例のカード音声も含まれます。元の動画と認証情報は含みません。",
                "CSV and TSV export cards and their examples. JSON preserves learning data and review history. ZIP also includes each example’s saved audio. Original media and credentials are excluded.",
                cx,
            )),
            Vec::new(),
            Some(actions.into_any_element()),
            tint,
            ring,
            cx,
        );
        section_stack(
            "data",
            section_heading(IconName::Archive, self.t("データ", "Data", cx), None, cx),
            vec![card],
        )
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        gpui_kit::container_query(move |bounds, window, cx| {
            view.update(cx, |view, cx| view.settings_page(bounds.width, window, cx))
        })
    }
}

impl SettingsView {
    fn settings_page(
        &mut self,
        container_width: gpui_kit::Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let viewport = window.viewport_size();
        let resized = self
            .viewport_size
            .is_some_and(|previous| previous != viewport);
        self.viewport_size = Some(viewport);
        let editing = self.editing(cx);
        let frozen = self.editors.read(cx).frozen();

        let mut sections = vec![
            self.learning_section(resized, window, cx),
            self.appearance_section(cx),
            self.ai_section(resized, window, cx),
            self.tools_section(resized, window, cx),
            self.data_section(cx),
        ];
        let entries = CATEGORIES
            .iter()
            .map(|&(id, ja, en, icon)| RailEntry {
                id,
                name: self.t(ja, en, cx),
                icon,
            })
            .collect();
        let recovery_card = editing.recovery.clone().map(|recovery| {
            let s = surfaces(cx);
            column()
                .mt_2()
                .px(px(16.))
                .py(px(12.))
                .gap_3()
                .rounded(px(RADIUS_SM))
                .border_1()
                .border_color(s.card_border)
                .bg(s.card)
                .child(div().child(self.t(
                    "以前の設定に対する入力が保存されています。",
                    "Input from an earlier settings revision is available.",
                    cx,
                )))
                .child(muted(recovery_fields_summary(&recovery, |ja, en| {
                    self.t(ja, en, cx)
                })))
                .child(
                    button("settings-recover-input")
                        .self_start()
                        .label(self.t(
                            "この入力から編集を続ける",
                            "Continue editing this input",
                            cx,
                        ))
                        .disabled(frozen)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(key) = &this.key {
                                this.editors
                                    .update(cx, |registry, cx| registry.recover(key, cx));
                            }
                        })),
                )
                .into_any_element()
        });

        let statuses = [
            self.t(
                "処理中は編集を一時停止します",
                "Editing paused during this operation",
                cx,
            ),
            self.t("設定を読み込み中…", "Loading settings…", cx),
            self.t("保存中…", "Saving…", cx),
            self.t(
                "入力途中の内容を保持しています",
                "Unfinished input is kept",
                cx,
            ),
            self.t("自動保存", "Changes save automatically", cx),
        ];
        let status = &statuses[if frozen {
            0
        } else if !editing.ready {
            1
        } else if editing.saving {
            2
        } else if editing.dirty {
            3
        } else {
            4
        }];
        let alternatives = statuses.iter().map(String::as_str).collect::<Vec<_>>();
        let error = editing.error.clone().or_else(|| self.error.clone());
        let has_banner = error.is_some() || self.notice.is_some() || !editing.ready;
        let status_banner = super::super::motion_controls::collapsible_reveal(
            "settings-status-banner",
            has_banner.then(|| {
                let s = surfaces(cx);
                row()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .px_6()
                    .py_2p5()
                    .border_t_1()
                    .border_color(s.flyout_border)
                    .bg(s.flyout)
                    .gap_3()
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .when_some(self.notice.clone(), |body, notice| {
                                body.child(
                                    div()
                                        .id("settings-notice")
                                        .test_support()
                                        .role(gpui_kit::Role::Status)
                                        .aria_label(notice.clone())
                                        .a11y_synthetic_children(|builder| {
                                            builder
                                                .parent_node()
                                                .set_live(gpui_kit::accesskit::Live::Polite)
                                        })
                                        .text_size(px(TEXT_CAPTION))
                                        .text_color(cx.theme().primary)
                                        .child(notice),
                                )
                            })
                            .when_some(error.clone(), |body, error| {
                                body.child(
                                    div()
                                        .text_size(px(TEXT_CAPTION))
                                        .text_color(cx.theme().danger)
                                        .child(error),
                                )
                            }),
                    )
                    .child(
                        row()
                            .id("settings-status-actions")
                            .flex_shrink_0()
                            .gap_2()
                            .when(error.is_some(), |view| {
                                view.child(
                                    compact_button("settings-retry")
                                        .label(self.t("再試行", "Retry", cx))
                                        .disabled(frozen)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.error = None;
                                            this.blur(cx);
                                            this.session
                                                .update(cx, |session, cx| session.refresh(cx));
                                        })),
                                )
                            })
                            .when(!editing.ready, |view| {
                                view.child(
                                    compact_button("settings-reload")
                                        .label(self.t("設定を再読み込み", "Reload settings", cx))
                                        .disabled(frozen)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(key) = &this.key {
                                                this.editors.update(cx, |registry, cx| {
                                                    registry.refresh(key, cx);
                                                });
                                            }
                                            this.session
                                                .update(cx, |session, cx| session.refresh(cx));
                                        })),
                                )
                            }),
                    )
                    .into_any_element()
            }),
            resized,
            window,
            cx,
        );

        sections.extend(recovery_card);
        let label = self.t("設定内容", "Settings content", cx);
        let body = self
            .rail
            .render(container_width, entries, sections, label, window, cx);

        column()
            .size_full()
            .gap_0()
            .text_color(cx.theme().foreground)
            .bg(cx.theme().background)
            .px(px(24.))
            .child(
                column()
                    .id("settings-workspace")
                    .test_support()
                    .mx_auto()
                    .w_full()
                    .max_w(px(WORKSPACE_MAX_WIDTH))
                    .flex_1()
                    .min_h_0()
                    .gap_0()
                    .child(
                        column()
                            .flex_shrink_0()
                            .pr(px(super::super::scrollbar::TRACK_SIZE))
                            .pt_4()
                            .pb_3()
                            .gap_1()
                            .child(
                                row()
                                    .justify_between()
                                    .items_center()
                                    .gap_4()
                                    .child(
                                        title("settings-title", self.t("設定", "Settings", cx))
                                            .test_support(),
                                    )
                                    .child(
                                        div()
                                            .id("settings-status")
                                            .test_support()
                                            .flex_1()
                                            .max_w(px(360.))
                                            .min_w_0()
                                            .text_right()
                                            .child(
                                                state_message(status.clone(), &alternatives)
                                                    .text_size(px(TEXT_CAPTION))
                                                    .text_color(cx.theme().muted_foreground),
                                            ),
                                    ),
                            )
                            .child(muted(self.t(
                                "学習・AI・外部ツールの設定を調整します。",
                                "Configure learning, AI, and external tools.",
                                cx,
                            ))),
                    )
                    .child(div().flex_1().min_h_0().w_full().child(body))
                    .when_some(status_banner, |page, banner| page.child(banner)),
            )
            .into_any_element()
    }
}

pub(super) fn fluent_card(
    located_tint: f32,
    located_ring: Option<AnyElement>,
    cx: &gpui_kit::App,
) -> gpui_kit::Div {
    let s = surfaces(cx);
    let border = if located_tint > 0. {
        Hsla {
            a: 1.,
            ..s.card_border.blend(s.located_ring.opacity(located_tint))
        }
    } else {
        s.card_border
    };
    let bg = if located_tint > 0. {
        Hsla {
            a: 1.,
            ..s.card.blend(s.located_ring.opacity(located_tint * 0.12))
        }
    } else {
        s.card
    };
    div()
        .relative()
        .flex()
        .flex_col()
        .px(px(16.))
        .py(px(12.))
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(border)
        .bg(bg)
        .children(located_ring)
}

pub(super) fn card_divider(cx: &gpui_kit::App) -> gpui_kit::Div {
    div()
        .w_full()
        .border_t_1()
        .border_color(surfaces(cx).card_border)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn setting_card(
    id: &str,
    icon: IconName,
    title_text: impl Into<gpui_kit::SharedString>,
    description: Option<String>,
    controls: Vec<AnyElement>,
    body: Option<AnyElement>,
    located_tint: f32,
    located_ring: Option<AnyElement>,
    cx: &gpui_kit::App,
) -> AnyElement {
    let description_block = div()
        .id("setting-card-description")
        .test_support()
        .min_w_0()
        .flex_grow(1.)
        .flex_basis(px(if description.is_some() { 288. } else { 176. }))
        .flex()
        .items_center()
        .gap(px(16.))
        .min_h(px(42.))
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
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(TEXT_LABEL))
                        .font_weight(FontWeight::MEDIUM)
                        .line_height(chrome_line_height())
                        .child(title_text.into()),
                )
                .when_some(description, |col, desc| {
                    col.child(
                        div()
                            .mt(px(2.))
                            .text_size(px(TEXT_CAPTION))
                            .line_height(relative(1.5))
                            .text_color(cx.theme().muted_foreground)
                            .child(desc),
                    )
                }),
        );

    let header = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(16.))
        .gap_y(px(8.))
        .child(description_block)
        .when(!controls.is_empty(), |row_el| {
            row_el.child(
                div()
                    .max_w_full()
                    .flex_shrink_0()
                    .ml_auto()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .children(controls),
            )
        });

    fluent_card(located_tint, located_ring, cx)
        .id(gpui_kit::SharedString::from(format!("setting-card-{id}")))
        .test_support()
        .child(header)
        .when_some(body, |card, body| {
            card.child(div().pt(px(10.)).pl(px(BODY_INDENT)).child(body))
        })
        .into_any_element()
}

fn section_stack(id: &'static str, heading: gpui_kit::Div, cards: Vec<AnyElement>) -> AnyElement {
    div()
        .id(gpui_kit::SharedString::from(format!(
            "settings-section-{id}"
        )))
        .test_support()
        .w_full()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(6.))
        .pb(px(24.))
        .child(heading)
        .children(cards)
        .into_any_element()
}

pub(super) fn section_heading(
    icon: IconName,
    heading: String,
    description: Option<String>,
    cx: &gpui_kit::App,
) -> gpui_kit::Div {
    row()
        .items_center()
        .gap(px(10.))
        .mt(px(4.))
        .mb(px(6.))
        .child(Icon::new(icon).size(px(20.)).text_color(cx.theme().primary))
        .child(
            column()
                .flex_1()
                .gap_0()
                .child(
                    div()
                        .text_size(px(TEXT_SUBHEADING))
                        .font_weight(FontWeight::MEDIUM)
                        .line_height(chrome_line_height())
                        .child(heading),
                )
                .when_some(description, |body, text| {
                    body.child(
                        div()
                            .text_size(px(TEXT_CAPTION))
                            .line_height(relative(1.5))
                            .text_color(cx.theme().muted_foreground)
                            .child(text),
                    )
                }),
        )
}

fn recovery_fields_summary(recovery: &EditFields, t: impl Fn(&str, &str) -> String) -> String {
    let mut labels = Vec::new();
    for key in recovery.keys() {
        if matches!(key.as_str(), "baseRevision" | "recovery") {
            continue;
        }
        let label = match key.as_str() {
            "locale" => t("表示言語", "Interface language"),
            "theme" => t("テーマ", "Theme"),
            "motionPreference" => t("アニメーション", "Animations"),
            "captionGapMode" => t("字幕のない区間", "Gaps between subtitles"),
            "learningLanguage" => t("学習する言語", "Learning language"),
            "explanationLanguage" => t("説明・翻訳の言語", "Explanation language"),
            "retention" | "retentionInput" => t("目標の記憶保持率", "Target retention"),
            "sentencePause" => t("文末で一時停止", "Pause at sentence boundaries"),
            "reviewAutoplayAudio" => t("復習時の音声自動再生", "Review audio autoplay"),
            "replayContextMs" => t("区間再生の前後の余白", "Playback context"),
            "proficiency" => t("学習レベルの目安", "Learning level"),
            "vertexLocation" => t("Vertex AI ロケーション", "Vertex AI location"),
            "aiModels" => t("Vertex AI モデル設定", "Vertex AI models"),
            "modelInputs" => t("モデル設定の入力値", "Model form inputs"),
            other => other.to_owned(),
        };
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    labels.join(", ")
}
