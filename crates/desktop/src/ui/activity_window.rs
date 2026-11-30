// SPDX-License-Identifier: GPL-3.0-or-later
//! Presentation and focus lifetime for the retained Activity view.
use super::{
    ai::{ActivityGroup, AiView},
    session::Session,
    style,
};
use gpui_kit::assets::IconName;
use gpui_kit::base::Disableable;
use gpui_kit::component::ActiveTheme;
use gpui_kit::{Context, Entity, FocusHandle, Subscription, Window, div, prelude::*, px};

pub(super) struct ActivityStatus {
    pub running: usize,
    pub attention: usize,
    pub problem: Option<String>,
}

impl ActivityStatus {
    pub fn read(session: &Session) -> Self {
        let jobs = session.snapshot.as_ref().map(|snapshot| &snapshot.jobs);
        // Preparation/tool operations can belong to another local operation or
        // to a persisted AI job. Count the root once, as the original Activity
        // adapter did, rather than counting every child as separate work.
        let parents: std::collections::BTreeSet<_> = session
            .operations
            .iter()
            .map(|operation| operation.id.as_str())
            .chain(jobs.into_iter().flatten().map(|job| job.id.as_str()))
            .collect();
        let root_operation = |operation: &&crate::application::operations::OperationProgress| {
            operation
                .parent_id
                .as_deref()
                .is_none_or(|id| !parents.contains(id))
        };
        let count = |group| {
            jobs.into_iter()
                .flatten()
                .filter(|job| ActivityGroup::job(job) == group)
                .count()
                + session
                    .operations
                    .iter()
                    .filter(root_operation)
                    .filter(|op| ActivityGroup::operation(op) == group)
                    .count()
        };
        let attention = count(ActivityGroup::Attention)
            + session
                .snapshot
                .as_ref()
                .map_or(0, |snapshot| snapshot.prepared_requests.len());
        Self {
            running: count(ActivityGroup::Running),
            attention,
            problem: session.error.clone(),
        }
    }

    pub fn label(&self, session: &Session) -> String {
        let mut label = session.text("処理状況を開く", "Open activity").to_owned();
        if self.running > 0 {
            label.push_str(&if session.text("ja", "en") == "ja" {
                format!("。{} 件の処理を実行中。", self.running)
            } else {
                format!(". {} operations running.", self.running)
            });
        }
        if self.attention > 0 {
            label.push_str(&if session.text("ja", "en") == "ja" {
                let prefix = if self.running > 0 { "" } else { "。" };
                format!("{prefix}{} 件の確認が必要です。", self.attention)
            } else {
                let prefix = if self.running > 0 { " " } else { ". " };
                format!("{prefix}{} items need attention.", self.attention)
            });
        }
        if self.problem.is_some() {
            label.push_str(session.text(
                " 更新できませんでした。詳細と再試行を開きます。",
                " Could not refresh. Open details and retry.",
            ));
        }
        label
    }
}

type CloseCallback = std::rc::Rc<dyn Fn(&mut Window, &mut gpui_kit::App)>;

pub(super) struct ActivityDrawer {
    session: Entity<Session>,
    content: Entity<AiView>,
    focus: FocusHandle,
    close_focus: FocusHandle,
    on_close: CloseCallback,
    _subscription: Subscription,
}

impl ActivityDrawer {
    pub fn new(
        session: Entity<Session>,
        content: Entity<AiView>,
        on_close: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut presentation = (
            session.read(cx).text("ja", "en").to_owned(),
            session.read(cx).error.clone(),
        );
        let subscription = cx.observe(&session, move |_, session, cx| {
            let next = (
                session.read(cx).text("ja", "en").to_owned(),
                session.read(cx).error.clone(),
            );
            if presentation != next {
                presentation = next;
                cx.notify();
            }
        });
        Self {
            session,
            content,
            focus: cx.focus_handle(),
            close_focus: cx.focus_handle(),
            on_close: std::rc::Rc::new(on_close),
            _subscription: subscription,
        }
    }

    pub fn close_focus(&self) -> FocusHandle {
        self.close_focus.clone()
    }

    pub fn contains_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.focus.contains_focused(window, cx)
    }
}

impl Render for ActivityDrawer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.session.read(cx);
        let on_close = self.on_close.clone();
        style::column()
            .id("activity-window")
            .size_full()
            .min_h(px(0.))
            .gap_0()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus)
            .tab_group()
            .child(
                style::row()
                    .flex_shrink_0()
                    .justify_between()
                    .px_5()
                    .py_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .child(style::dialog_title(session.text("処理状況", "Activity")))
                    .child(
                        style::icon_button(
                            "close-activity",
                            IconName::X,
                            session.text("閉じる", "Close"),
                        )
                        .accessibility_id("activity-close")
                        .track_focus(&self.close_focus)
                        .on_click(move |_, window, cx| {
                            on_close(window, cx);
                        }),
                    ),
            )
            .when_some(session.error.clone(), |body, error| {
                body.child(
                    style::column()
                        .flex_shrink_0()
                        .px_5()
                        .py_3()
                        .gap_2()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(div().text_color(cx.theme().danger).child(session.text(
                            "データを更新できませんでした",
                            "Could not refresh your data",
                        )))
                        .child(style::muted(session.text(
                            "読み込み済みの内容で学習を続けられます。",
                            "You can keep learning with the content already loaded.",
                        )))
                        .child(div().text_color(cx.theme().danger).child(error))
                        .child(
                            style::compact_button("retry-activity-refresh")
                                .label(session.text("再試行", "Retry"))
                                .accessibility_id("activity-refresh-retry")
                                .disabled(
                                    session
                                        .backend
                                        .exclusive
                                        .load(std::sync::atomic::Ordering::Acquire),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.session.update(cx, |session, cx| {
                                        if !session
                                            .backend
                                            .exclusive
                                            .load(std::sync::atomic::Ordering::Acquire)
                                        {
                                            session.refresh(cx);
                                        }
                                    });
                                })),
                        ),
                )
            })
            .child(div().flex_1().min_h(px(0.)).child(self.content.clone()))
    }
}
