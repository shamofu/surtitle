use super::*;
use gpui_kit::component::{
    button::{Button as KitButton, ButtonGroup},
    switch::Switch,
};

impl SettingsView {
    fn learning_panel(
        &mut self,
        resized: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fields = self.fields(cx);
        let frozen = self.frozen(cx);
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
        let proficiency = self.choices(
            "proficiency",
            self.t("学習レベルの目安", "Learning level", cx),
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
        let retention = self.choices(
            "retentionInput",
            self.t("復習の頻度", "Review frequency", cx),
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
            div()
                .pt_2()
                .child(
                    column()
                        .pl_3()
                        .pr_3()
                        .py_2()
                        .rounded(px(RADIUS_SM))
                        .border_l_2()
                        .border_color(cx.theme().primary)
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
        let review = column()
            .flex_1()
            .min_w(px(260.))
            .gap_2()
            .child(retention)
            .child(muted(self.t(
                "記憶力の自己評価は不要です。復習の負担に合わせて選べます。",
                "No need to judge your memory. Choose the review workload that suits you.",
                cx,
            )))
            .child(retention_disclosure)
            .child(
                Switch::new("settings-review-autoplay-audio")
                    .self_start()
                    .label(self.t(
                        "復習時に音声を自動再生",
                        "Play audio automatically during review",
                        cx,
                    ))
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
                    })),
            );
        let playback=self.raw_input("replayContextMs",self.t("区間再生の前後の余白（ms）","Playback context on each side (ms)",cx),Some(self.t("出典の再生・リピートと新しく保存する音声に適用します。字幕の時刻や既存のカード音声は変わりません。","Applies to source playback, repeat and newly saved audio. Subtitle times and existing card audio stay unchanged.",cx)),window,cx);
        settings_card(cx).child(section_heading(IconName::Globe,self.t("学習","Learning",cx),Some(self.t("新しい教材に使う初期設定です。教材ごとに言語を選べます。","Defaults for new content. Choose languages for each import.",cx)),cx))
            .child(row().items_start().gap_4().flex_wrap().child(div().flex_1().min_w(px(260.)).child(learning)).child(div().flex_1().min_w(px(260.)).child(explanation)))
            .child(row().items_start().gap_4().flex_wrap()
                .child(column().flex_1().min_w(px(260.)).gap_2().child(proficiency).child(muted(self.t("選択した表現のAI解説の難しさに反映します。迷ったらB1から始め、解説に合わせて調整してください。","Controls the difficulty of AI explanations for selected phrases. Start at B1 if unsure, then adjust to suit the explanations.",cx))))
                .child(review))
            .child(playback)
            .child(column().pt_4().border_t_1().border_color(cx.theme().border).gap_3()
                .child(Switch::new("settings-sentence-pause").self_start().label(self.t("文末で一時停止","Pause at sentence boundaries",cx)).checked(fields.get("sentencePause").is_some_and(|raw|raw=="true")).disabled(frozen).on_change(cx.listener(|this,checked:&bool,_,cx|this.change_one("sentencePause",if *checked{"true"}else{"false"},cx))))
                .child(self.segmented_choices("captionGapMode",self.t("字幕のない区間","Gaps between subtitles",cx),vec![("review",self.t("直前の字幕を表示","Review previous subtitle",cx)),("preview",self.t("次の字幕を表示","Preview next subtitle",cx))],cx)))
            .into_any_element()
    }
    fn appearance_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let size_disabled = self.frozen(cx) || self.pending.contains("window-size");
        settings_card(cx)
            .child(section_heading(
                IconName::SlidersHorizontal,
                self.t("表示", "Appearance", cx),
                None,
                cx,
            ))
            .child(
                row()
                    .items_start()
                    .gap_4()
                    .flex_wrap()
                    .child(div().flex_1().min_w(px(240.)).child(self.segmented_choices(
                        "locale",
                        self.t("表示言語", "Interface language", cx),
                        vec![("ja", "日本語".into()), ("en", "English".into())],
                        cx,
                    )))
                    .child(div().flex_1().min_w(px(240.)).child(self.segmented_choices(
                        "theme",
                        self.t("テーマ", "Theme", cx),
                        vec![
                            ("dark", self.t("ダーク", "Dark", cx)),
                            ("light", self.t("ライト", "Light", cx)),
                            ("system", self.t("システムに合わせる", "System", cx)),
                        ],
                        cx,
                    ))),
            )
            .child(self.segmented_choices(
                "motionPreference",
                self.t("アニメーション", "Animations", cx),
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
            ))
            .child(muted(self.t(
                "動きを減らすと、画面の切り替えや開閉をすぐに完了します。",
                "Reduced motion makes transitions and dialogs complete immediately.",
                cx,
            )))
            .child(
                column()
                    .pt_5()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_size(px(TEXT_SUBHEADING))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(self.t("ウィンドウサイズ", "Window size", cx)),
                    )
                    .child(muted(self.t(
                        "画面に収まらない場合は作業領域に合わせて縮小します。",
                        "Sizes are reduced to fit the display work area when needed.",
                        cx,
                    )))
                    .child(
                        ButtonGroup::new("settings-window-size-presets")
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
                                                    commands::window::set_window_size_preset(
                                                        host,
                                                        preset.into(),
                                                    )
                                                    .await
                                                },
                                                cx,
                                            );
                                        }))
                                }),
                            ),
                    ),
            )
            .into_any_element()
    }
    fn data_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        column()
            .gap_4()
            .child(muted(self.t(
                "CSV・TSVでカードと用例の一覧を書き出せます。JSONは復習履歴を含む学習データを保存し、ZIPには各用例のカード音声も含まれます。元の動画と認証情報は含みません。",
                "CSV and TSV export cards and their examples. JSON preserves learning data and review history. ZIP also includes each example’s saved audio. Original media and credentials are excluded.",
                cx,
            )))
            .child(
                row()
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
                    ),
            )
            .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        gpui_kit::container_query(move |bounds, window, cx| {
            view.update(cx, |view, cx| {
                view.settings_page(bounds.width < px(820.), window, cx)
            })
        })
    }
}

impl SettingsView {
    fn settings_page(
        &mut self,
        compact: bool,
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
        let content = match self.category {
            "appearance" => self.appearance_panel(cx),
            "ai" => self.ai_panel(resized, window, cx),
            "tools" => settings_card(cx)
                .child(section_heading(
                    IconName::Wrench,
                    self.t("外部ツール", "External tools", cx),
                    None,
                    cx,
                ))
                .child(self.tools_panel(resized, window, cx))
                .into_any_element(),
            "data" => settings_card(cx)
                .child(section_heading(
                    IconName::Archive,
                    self.t("データ", "Data", cx),
                    None,
                    cx,
                ))
                .child(self.data_panel(cx))
                .into_any_element(),
            _ => self.learning_panel(resized, window, cx),
        };
        let category_enter = if self.category_generation > 0 {
            super::super::motion::enter_once(
                ("settings-category-enter", self.category_generation as usize),
                if resized {
                    std::time::Duration::ZERO
                } else {
                    super::super::motion::ENTRANCE
                },
                super::super::motion::entering_easing(),
                window,
                cx,
            )
        } else {
            1.
        };
        let content = super::super::motion_controls::entrance_lift(content, category_enter, 6.)
            .into_any_element();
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
        let categories = [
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
        let selected_category_ix = categories
            .iter()
            .position(|(id, _, _, _)| *id == self.category)
            .unwrap_or(0);
        let nav_indicator_top = super::super::motion::spring_value(
            "settings-nav-indicator-top",
            11. + selected_category_ix as f32 * 50.,
            cx.theme().motion.spring_move,
            resized,
            window,
            cx,
        );
        let tab_text_colors = {
            let primary = cx.theme().primary;
            let foreground = cx.theme().foreground;
            let duration = if resized {
                std::time::Duration::ZERO
            } else {
                super::super::motion::COLOR
            };
            std::array::from_fn::<_, 5, _>(|ix| {
                super::super::motion::color(
                    ("settings-tab-text", ix),
                    if ix == selected_category_ix {
                        primary
                    } else {
                        foreground
                    },
                    duration,
                    window,
                    cx,
                )
            })
        };
        let nav = column()
            .relative()
            .gap_1()
            .w(px(168.))
            .flex_shrink_0()
            .when(compact, |nav| nav.w_full().flex_row().flex_wrap())
            .when(!compact, |nav| {
                nav.child(
                    div()
                        .id("settings-nav-indicator")
                        .test_support()
                        .absolute()
                        .left(px(1.))
                        .top(px(nav_indicator_top))
                        .w(px(3.))
                        .h(px(24.))
                        .rounded_full()
                        .bg(cx.theme().primary),
                )
            })
            .children(
                categories
                    .into_iter()
                    .enumerate()
                    .map(|(ix, (id, ja, en, icon))| {
                        let selected = self.category == id;
                        button(gpui_kit::SharedString::from(format!("settings-tab-{id}")))
                            .accessibility_id(format!("settings-tab-{id}"))
                            .ghost()
                            .icon(icon)
                            .label(self.t(ja, en, cx))
                            .selected(selected)
                            .text_color(tab_text_colors[ix])
                            .justify_start()
                            .h(px(46.))
                            .px_3()
                            .when(!compact, |button| button.w_full())
                            .when(selected, |button| button.bg(cx.theme().accent))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.blur(cx);
                                if this.category != id {
                                    this.category = id;
                                    this.category_generation =
                                        this.category_generation.wrapping_add(1);
                                }
                                this.scroll.set_offset(gpui_kit::point(px(0.), px(0.)));
                                cx.notify();
                            }))
                    }),
            );
        let has_banner = error.is_some() || self.notice.is_some() || !editing.ready;
        let status_banner = super::super::motion_controls::collapsible_reveal(
            "settings-status-banner",
            has_banner.then(|| {
                row()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .px_6()
                    .py_2p5()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .gap_3()
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .when_some(self.notice.clone(), |body, notice| {
                                body.child(
                                    div()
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
        column().size_full().gap_0().text_color(cx.theme().foreground).bg(cx.theme().background)
            .child(
                column().flex_shrink_0().px_6().pt_5().pb_4().gap_1()
                    .child(
                        row().justify_between().items_center().gap_4()
                            .child(title("settings-title", self.t("設定","Settings",cx)))
                            .child(
                                div()
                                    .id("settings-status")
                                    .test_support()
                                    .flex_1().max_w(px(360.)).min_w_0()
                                    .child(state_message(status.clone(), &alternatives).text_size(px(TEXT_CAPTION)).text_color(cx.theme().muted_foreground)),
                            ),
                    )
                    .child(muted(self.t("学習・AI・外部ツールの設定を調整します。","Configure learning, AI, and external tools.",cx))),
            )
            .child(row().items_start().gap_6().px_6().flex_1().min_h(px(0.)).when(compact,|body|body.flex_col().gap_4())
                .child(nav)
                .child(div().id("settings-scroll").test_support()
                    .role(gpui_kit::accesskit::Role::ScrollView).accessibility_id("settings-scroll")
                    .aria_label(self.t("設定内容", "Settings content", cx))
                    .track_scroll(&self.scroll).flex_1().min_w(px(0.)).h_full().overflow_y_scroll().pb_6()
                    .child(column().w_full().max_w(px(880.)).gap_4().child(content)
                        .when_some(editing.recovery.clone(),|body,recovery|body.child(settings_card(cx)
                            .child(div().child(self.t("以前の設定に対する入力が保存されています。","Input from an earlier settings revision is available.",cx)))
                            .child(muted(recovery_fields_summary(&recovery, |ja, en| self.t(ja, en, cx))))
                            .child(button("settings-recover-input").self_start().label(self.t("この入力から編集を続ける","Continue editing this input",cx)).disabled(frozen).on_click(cx.listener(|this,_,_,cx|{
                                if let Some(key)=&this.key {this.editors.update(cx,|registry,cx|registry.recover(key,cx));}
                            }))))))))
            .when_some(status_banner, |page, banner| page.child(banner))
            .into_any_element()
    }
}

pub(super) fn settings_card(cx: &gpui_kit::App) -> gpui_kit::Div {
    column()
        .p_6()
        .gap_5()
        .rounded(px(RADIUS_LG))
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().popover)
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
            "activeProvider" => t("AIサービス", "AI provider"),
            "openaiModels" => t("OpenAI モデル設定", "OpenAI models"),
            "modelInputs" => t("モデル設定の入力値", "Model form inputs"),
            other => other.to_owned(),
        };
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    labels.join(", ")
}
pub(super) fn section_heading(
    icon: IconName,
    heading: String,
    description: Option<String>,
    cx: &gpui_kit::App,
) -> gpui_kit::Div {
    row()
        .items_start()
        .gap_3()
        .mb_1()
        .child(Icon::new(icon).size(px(20.)).text_color(cx.theme().primary))
        .child(
            column()
                .flex_1()
                .gap_1()
                .child(
                    div()
                        .text_size(px(20.))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(heading),
                )
                .when_some(description, |body, text| {
                    body.child(
                        div()
                            .text_size(px(13.))
                            .line_height(gpui_kit::relative(1.9))
                            .text_color(cx.theme().muted_foreground)
                            .child(text),
                    )
                }),
        )
}
