use super::*;
use gpui_kit::component::{Sizable as _, alert::Alert, progress::Progress};

impl SettingsView {
    pub(super) fn scan_tools(&mut self, rescan: bool, cx: &mut Context<Self>) {
        if self.pending.contains("scan") || (rescan && self.frozen(cx)) {
            return;
        }
        self.pending.insert("scan".into());
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        session::run(
            &backend,
            cx,
            async move { commands::media_tools::scan_external_tools(&state, Some(rescan)) },
            |this, result, _| {
                this.pending.remove("scan");
                match result {
                    Ok(candidates) => this.candidates = candidates,
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }
    fn tool_action(
        &mut self,
        id: &str,
        action: &str,
        path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let state = self.session.read(cx).backend.state.clone();
        let id = id.to_owned();
        let action = action.to_owned();
        let name = format!("tool:{id}");
        let success = self.t(
            "ツールの設定を更新しました。",
            "Tool configuration updated.",
            cx,
        );
        self.action(
            &name,
            success,
            async move {
                match action.as_str() {
                    "install" => commands::media_tools::install_tool(&state, id).await,
                    "update" => commands::media_tools::update_tool(&state, id).await,
                    "rollback" => commands::media_tools::rollback_tool(&state, id),
                    "managed" | "external" => {
                        commands::media_tools::set_tool_provider(
                            &state,
                            crate::application::tool_runtime::ProviderRequest {
                                tool_id: id,
                                provider: action,
                                path,
                            },
                        )
                        .await
                    }
                    _ => Err("Unknown tool action".into()),
                }
            },
            cx,
        );
    }
    pub(super) fn tools_panel(
        &mut self,
        resized: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let frozen = self.frozen(cx);
        let tint = self.rail.located_tint("tools", cx);
        let ring = self.rail.located_ring(tint, cx);
        let toolbar_card = super::render::setting_card(
            "tools-actions",
            IconName::Wrench,
            self.t("ランタイムと更新", "Runtimes and updates", cx),
            Some(self.t(
                "動画プレイヤーとCPU推論ランタイムは同梱されています。FFmpegとffprobeはペアで使用します。",
                "The native player and CPU inference runtime are bundled. FFmpeg and ffprobe are used as a pair.",
                cx,
            )),
            vec![
                compact_button("tool-update-check")
                    .label(self.t("更新を確認", "Check updates", cx))
                    .disabled(frozen || self.pending.contains("updates"))
                    .loading(self.pending.contains("updates"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let state = this.session.read(cx).backend.state.clone();
                        let notice =
                            this.t("更新情報を確認しました。", "Update information checked.", cx);
                        this.action(
                            "updates",
                            notice,
                            async move { commands::tool_updates::check_tool_updates(&state).await },
                            cx,
                        );
                    }))
                    .into_any_element(),
                compact_button("tool-rescan")
                    .label(self.t("PATHを再検索", "Rescan PATH", cx))
                    .disabled(frozen || self.pending.contains("scan"))
                    .loading(self.pending.contains("scan"))
                    .on_click(cx.listener(|this, _, _, cx| this.scan_tools(true, cx)))
                    .into_any_element(),
            ],
            None,
            tint,
            ring,
            cx,
        );

        let mut content = column().gap(px(6.)).child(toolbar_card);
        let snapshot = self.session.read(cx).snapshot.clone();
        if let Some(snapshot) = snapshot {
            for tool in &snapshot.tools {
                let id = tool.id.clone();
                let busy = frozen
                    || self.pending.contains(&format!("tool:{id}"))
                    || self.operations.iter().any(|operation| {
                        operation.tool_id.as_deref() == Some(id.as_str())
                            && operation.status == "running"
                    });
                let icon = if id == "vad" {
                    IconName::AudioLines
                } else {
                    IconName::Wrench
                };
                let subtitle = format!(
                    "{}  /  {}",
                    tool.version.as_deref().unwrap_or("—"),
                    if tool.provider == "managed" {
                        self.t("Surtitleが管理", "Managed by Surtitle", cx)
                    } else {
                        self.t("外部ツール", "External tool", cx)
                    }
                );
                let header = row()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(
                        row()
                            .items_center()
                            .gap(px(16.))
                            .min_w_0()
                            .flex_1()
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
                                column()
                                    .gap_0()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .text_size(px(TEXT_LABEL))
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                            .line_height(chrome_line_height())
                                            .child(tool.name.clone()),
                                    )
                                    .child(muted(subtitle).font_features(tabular_numbers())),
                            ),
                    )
                    .child(status_tag(
                        if tool.status == "ready" {
                            self.t("利用可能", "Ready", cx)
                        } else {
                            self.t("要セットアップ", "Setup needed", cx)
                        },
                        if tool.status == "ready" {
                            StatusTone::Success
                        } else {
                            StatusTone::Warning
                        },
                        cx,
                    ));

                let mut body = column().pl(px(super::render::BODY_INDENT)).gap_3();
                if let Some(path) = &tool.path {
                    body = body.child(
                        div()
                            .px_3()
                            .py_2()
                            .rounded(px(RADIUS_SM))
                            .border_1()
                            .border_color(surfaces(cx).card_border)
                            .bg(cx.theme().background)
                            .child(muted(path.clone())),
                    );
                }
                if let Some(error) = &tool.error {
                    body =
                        body.child(Alert::error(format!("tool-error-{id}"), error.clone()).small());
                }
                if tool.update_available {
                    body = body.child(
                        muted(format!(
                            "{} {}",
                            self.t("利用できる更新:", "Update available:", cx),
                            tool.latest_version.as_deref().unwrap_or("")
                        ))
                        .font_features(tabular_numbers()),
                    );
                }
                for operation in self.operations.iter().filter(|operation| {
                    operation.tool_id.as_deref() == Some(id.as_str())
                        && operation.status == "running"
                }) {
                    let fraction = format!(
                        "{} / {} {}",
                        operation
                            .completed
                            .map_or("—".into(), |value| value.to_string()),
                        operation
                            .total
                            .map_or("—".into(), |value| value.to_string()),
                        operation.unit.as_deref().unwrap_or("")
                    )
                    .trim_end()
                    .to_owned();
                    let progress = match (operation.completed, operation.total) {
                        (Some(completed), Some(total)) if total > 0 => {
                            let pct =
                                ((completed as f64 / total as f64) * 100.).clamp(0., 100.) as f32;
                            Progress::new(format!("tool-operation-progress-{id}-{}", operation.id))
                                .value(pct)
                                .xsmall()
                                .accessibility_label(operation.label.clone())
                        }
                        _ => {
                            Progress::new(format!("tool-operation-progress-{id}-{}", operation.id))
                                .loading(true)
                                .xsmall()
                                .accessibility_label(operation.label.clone())
                        }
                    };
                    body = body.child(
                        column()
                            .gap_1()
                            .child(
                                row()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(muted(operation.phase.clone()))
                                    .child(muted(fraction).font_features(tabular_numbers())),
                            )
                            .child(progress),
                    );
                }
                let mut actions = row().flex_wrap().gap_2();
                if id != "vad" {
                    let tool_id = id.clone();
                    let owner = cx.entity().downgrade();
                    let external_selected =
                        tool.provider == "external" || self.choose_external.contains(&id);
                    actions = actions.child(
                        SegmentedControl::new(gpui_kit::SharedString::from(format!(
                            "tool-provider-{id}"
                        )))
                        .options([
                            SegmentedOption::new(
                                format!("managed-{id}"),
                                self.t("アプリ管理", "Managed", cx),
                            ),
                            SegmentedOption::new(
                                format!("external-{id}"),
                                self.t("外部を使う", "External", cx),
                            ),
                        ])
                        .selected_index(Some(usize::from(external_selected)))
                        .disabled(busy)
                        .accessibility_label(tool.name.clone())
                        .on_select(move |ix, _, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if ix == 0 {
                                    this.choose_external.remove(&tool_id);
                                    this.tool_action(&tool_id, "managed", None, cx);
                                } else {
                                    this.choose_external.insert(tool_id.clone());
                                    cx.notify();
                                }
                            });
                        }),
                    );
                }
                if tool.provider == "managed" {
                    let action_id = id.clone();
                    let action = if tool.status == "ready" {
                        "update"
                    } else {
                        "install"
                    };
                    actions = actions.child(
                        compact_button(gpui_kit::SharedString::from(format!("install-{id}")))
                            .label(if action == "update" {
                                self.t("更新する", "Update tool", cx)
                            } else {
                                self.t("ダウンロード", "Download", cx)
                            })
                            .disabled(busy || (action == "update" && !tool.update_available))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.tool_action(&action_id, action, None, cx)
                            })),
                    );
                    if tool.can_rollback {
                        let rollback = id.clone();
                        actions = actions.child(
                            compact_button(gpui_kit::SharedString::from(format!("rollback-{id}")))
                                .label(self.t("前の版へ", "Roll back", cx))
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.tool_action(&rollback, "rollback", None, cx)
                                })),
                        );
                    }
                }
                body = body.child(actions);
                let external_content = self.choose_external.contains(&id).then(|| {
                    let name = format!("toolPath:{id}");
                    let path = self
                        .inputs
                        .get(&name)
                        .map(|binding| binding.state.read(cx).value().to_string())
                        .unwrap_or_else(|| tool.path.clone().unwrap_or_default());
                    let mut external = column().gap_3().child(muted(self.t(
                        "候補は未検証です。パスを選び、検証してから適用します。",
                        "Candidates are unverified. Choose a path, then verify and apply it.",
                        cx,
                    )));
                    for (index, candidate) in self
                        .candidates
                        .iter()
                        .filter(|candidate| candidate.tool_id == id)
                        .enumerate()
                    {
                        let path = candidate.path.clone();
                        let field = name.clone();
                        external = external.child(
                            column()
                                .gap_1()
                                .child(muted(candidate.path.clone()))
                                .when_some(candidate.reason.clone(), |row, reason| {
                                    row.child(muted(reason))
                                })
                                .child(
                                    compact_button(gpui_kit::SharedString::from(format!(
                                        "candidate-{id}-{index}"
                                    )))
                                    .self_start()
                                    .label(self.t("この候補を選択", "Choose candidate", cx))
                                    .disabled(busy || !candidate.selectable)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.ensure_input(&field, &path, false, window, cx);
                                        cx.notify();
                                    })),
                                ),
                        );
                    }
                    let label = self.t("実行ファイルの絶対パス", "Absolute executable path", cx);
                    let hint = self.t(
                        "入力中は自動保存されません。「検証してこのパスを使用」を押すと適用されます。選んだ外部ツールをSurtitleが更新・削除することはありません。",
                        "Not autosaved while typing. Click \"Verify and use this path\" to apply it. Surtitle does not update or delete the selected external tool.",
                        cx,
                    );
                    let browse_id = id.clone();
                    let browse_field = name.clone();
                    let browse_pending = format!("browse:{id}");
                    let browse =
                        compact_button(gpui_kit::SharedString::from(format!("browse-{id}")))
                            .label(self.t("参照…", "Browse…", cx))
                            .disabled(busy || self.pending.contains(&browse_pending))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let pending_key = format!("browse:{browse_id}");
                                if this.frozen(cx) || this.pending.contains(&pending_key) {
                                    return;
                                }
                                this.pending.insert(pending_key.clone());
                                let backend = this.session.read(cx).backend.clone();
                                let handle = window.window_handle();
                                let field = browse_field.clone();
                                session::run(
                                    &backend,
                                    cx,
                                    async move {
                                        Ok::<_, String>(
                                            rfd::AsyncFileDialog::new()
                                                .pick_file()
                                                .await
                                                .map(|file| file.path().display().to_string()),
                                        )
                                    },
                                    move |this, result, cx| {
                                        this.pending.remove(&pending_key);
                                        if let Ok(Some(chosen)) = result {
                                            cx.spawn(async move |this, cx| {
                                                let _ = handle.update(cx, |_, window, cx| {
                                                    let _ = this.update(cx, |this, cx| {
                                                        let state = this.ensure_input(
                                                            &field, &chosen, false, window, cx,
                                                        );
                                                        state.update(cx, |input, cx| {
                                                            input.set_value(
                                                                chosen.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                        if let Some(binding) =
                                                            this.inputs.get_mut(&field)
                                                        {
                                                            binding.delivered = chosen;
                                                        }
                                                        cx.notify();
                                                    });
                                                });
                                            })
                                            .detach();
                                        }
                                    },
                                );
                            }))
                            .into_any_element();
                    external = external.child(self.input_field(
                        InputField {
                            name: &name,
                            label,
                            hint: Some(hint),
                            value: path.clone(),
                            disabled: busy,
                            trailing: Some(browse),
                        },
                        window,
                        cx,
                    ));
                    let verify = id.clone();
                    let cancel_id = id.clone();
                    let field = name.clone();
                    external
                        .child(
                            row()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    compact_button(gpui_kit::SharedString::from(format!(
                                        "verify-{id}"
                                    )))
                                    .primary()
                                    .label(self.t(
                                        "検証してこのパスを使用",
                                        "Verify and use this path",
                                        cx,
                                    ))
                                    .disabled(busy || path.trim().is_empty())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let path = this.inputs.get(&field).map(|binding| {
                                            binding.state.read(cx).value().trim().to_owned()
                                        });
                                        this.tool_action(&verify, "external", path, cx);
                                    })),
                                )
                                .child(
                                    compact_button(gpui_kit::SharedString::from(format!(
                                        "cancel-external-{id}"
                                    )))
                                    .label(self.t("キャンセル", "Cancel", cx))
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.choose_external.remove(&cancel_id);
                                        cx.notify();
                                    })),
                                ),
                        )
                        .into_any_element()
                });
                if let Some(panel) = super::super::motion_controls::collapsible_reveal(
                    format!("settings-tool-external-{id}"),
                    external_content,
                    resized,
                    window,
                    cx,
                ) {
                    body = body.child(panel);
                }

                let card = super::render::fluent_card(0., None, cx)
                    .gap_3()
                    .child(header)
                    .child(super::render::card_divider(cx))
                    .child(body);
                content = content.child(card);
            }
        }
        content.into_any_element()
    }
}
