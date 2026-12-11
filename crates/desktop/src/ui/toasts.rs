// SPDX-License-Identifier: GPL-3.0-or-later
//! Bottom-right stacked toast notifications.
use gpui_kit::accesskit::Role;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, Icon};
use gpui_kit::{
    Context, IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Task, Window, anchored, deferred, div, point, prelude::*, px,
};
use std::time::{Duration, Instant};

const MAX_LIVE_TOASTS: usize = 4;
const DEFAULT_TTL: Duration = Duration::from_millis(5000);
const HOVER_GRACE: Duration = Duration::from_millis(2500);
const ENTER_DURATION: Duration = Duration::from_millis(240);
const LEAVE_DURATION: Duration = Duration::from_millis(167);

/// Visual and semantic tone for a toast notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub(crate) struct ToastItem {
    pub id: u64,
    pub kind: ToastKind,
    pub title: Option<SharedString>,
    pub text: SharedString,
    born: Instant,
    expires: Option<Instant>,
    hovered: bool,
    leaving: Option<Instant>,
}

impl ToastItem {
    pub(crate) fn role(&self) -> Role {
        match self.kind {
            ToastKind::Error => Role::Alert,
            ToastKind::Info | ToastKind::Success | ToastKind::Warning => Role::Status,
        }
    }
}

pub(crate) struct ToastHost {
    next_id: u64,
    items: Vec<ToastItem>,
    ja: bool,
    timer_generation: u64,
    timer_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ToastHost {
    pub(crate) fn new(
        session: gpui_kit::Entity<super::session::Session>,
        cx: &mut Context<Self>,
    ) -> Self {
        let ja = session.read(cx).text("ja", "en") == "ja";
        let sub = cx.subscribe(
            &session,
            |this, session, event: &super::session::UiEvent, cx| match event {
                super::session::UiEvent::Snapshot => {
                    this.ja = session.read(cx).text("ja", "en") == "ja";
                }
                super::session::UiEvent::Toast { kind, title, text } => {
                    this.push(*kind, title.clone(), text.clone(), cx);
                }
                _ => {}
            },
        );
        Self {
            next_id: 0,
            items: Vec::new(),
            ja,
            timer_generation: 0,
            timer_task: None,
            _subscriptions: vec![sub],
        }
    }

    #[cfg(test)]
    fn standalone() -> Self {
        Self {
            next_id: 0,
            items: Vec::new(),
            ja: false,
            timer_generation: 0,
            timer_task: None,
            _subscriptions: Vec::new(),
        }
    }

    pub(crate) fn push(
        &mut self,
        kind: ToastKind,
        title: Option<String>,
        text: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let now = cx.background_executor().now();
        let immediate = cx.reduce_motion();
        let id = self.push_at(kind, title, text, DEFAULT_TTL, now, immediate);
        self.schedule_wakeup(cx);
        cx.notify();
        id
    }

    pub(crate) fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let immediate = cx.reduce_motion();
        if self.dismiss_at(id, now, immediate) {
            self.schedule_wakeup(cx);
            cx.notify();
        }
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn live_count(&self) -> usize {
        self.items.iter().filter(|t| t.leaving.is_none()).count()
    }

    fn set_hovered(&mut self, id: u64, hovered: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if self.set_hovered_at(id, hovered, now) {
            self.schedule_wakeup(cx);
            cx.notify();
        }
    }

    fn push_at(
        &mut self,
        kind: ToastKind,
        title: Option<String>,
        text: impl Into<SharedString>,
        ttl: Duration,
        now: Instant,
        immediate: bool,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        let live = self.items.iter().filter(|t| t.leaving.is_none()).count();
        if live >= MAX_LIVE_TOASTS {
            let mut excess = live - (MAX_LIVE_TOASTS - 1);
            for toast in self.items.iter_mut().filter(|t| t.leaving.is_none()) {
                if excess == 0 {
                    break;
                }
                toast.leaving = Some(now);
                excess -= 1;
            }
            if immediate {
                self.items.retain(|t| t.leaving.is_none());
            }
        }
        self.items.push(ToastItem {
            id,
            kind,
            title: title.map(SharedString::from),
            text: text.into(),
            born: now,
            expires: Some(now + ttl),
            hovered: false,
            leaving: None,
        });
        id
    }

    fn dismiss_at(&mut self, id: u64, now: Instant, immediate: bool) -> bool {
        if immediate {
            let before = self.items.len();
            self.items.retain(|t| t.id != id);
            return self.items.len() != before;
        }
        if let Some(toast) = self
            .items
            .iter_mut()
            .find(|t| t.id == id && t.leaving.is_none())
        {
            toast.leaving = Some(now);
            true
        } else {
            false
        }
    }

    fn set_hovered_at(&mut self, id: u64, hovered: bool, now: Instant) -> bool {
        let Some(toast) = self
            .items
            .iter_mut()
            .find(|t| t.id == id && t.leaving.is_none())
        else {
            return false;
        };
        if toast.hovered == hovered {
            return false;
        }
        toast.hovered = hovered;
        toast.expires = if hovered {
            None
        } else {
            Some(now + HOVER_GRACE)
        };
        true
    }

    fn tick_at(&mut self, now: Instant, immediate: bool) -> bool {
        let mut changed = false;
        for toast in &mut self.items {
            if toast.leaving.is_none() && toast.expires.is_some_and(|at| at <= now) {
                toast.leaving = Some(now);
                changed = true;
            }
        }
        let before = self.items.len();
        self.items.retain(|t| {
            t.leaving
                .is_none_or(|at| !immediate && now.saturating_duration_since(at) < LEAVE_DURATION)
        });
        changed || self.items.len() != before
    }

    fn next_wakeup(&self) -> Option<Instant> {
        self.items
            .iter()
            .filter_map(|toast| match toast.leaving {
                Some(at) => Some(at + LEAVE_DURATION),
                None => toast.expires,
            })
            .min()
    }

    fn schedule_wakeup(&mut self, cx: &mut Context<Self>) {
        self.timer_generation = self.timer_generation.wrapping_add(1);
        let Some(deadline) = self.next_wakeup() else {
            self.timer_task = None;
            return;
        };
        let now = cx.background_executor().now();
        let wait = deadline.saturating_duration_since(now);
        let generation = self.timer_generation;
        self.timer_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                if this.timer_generation != generation {
                    return;
                }
                let now = cx.background_executor().now();
                let immediate = cx.reduce_motion();
                if this.tick_at(now, immediate) {
                    cx.notify();
                }
                this.schedule_wakeup(cx);
            });
        }));
    }
}

impl Render for ToastHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.items.is_empty() {
            return div().into_any_element();
        }
        let now = cx.background_executor().now();
        let reduce = cx.reduce_motion();
        let viewport = window.viewport_size();
        let width = px(380.).min((viewport.width - px(40.)).max(px(200.)));
        let tokens = super::style::surfaces(cx);
        let theme = cx.theme();
        let close_label = if self.ja { "閉じる" } else { "Close" };
        let mut animating = false;

        let cards: Vec<_> = self
            .items
            .iter()
            .map(|toast| {
                let id = toast.id;
                let enter = if reduce {
                    1.
                } else {
                    (now.saturating_duration_since(toast.born).as_secs_f32()
                        / ENTER_DURATION.as_secs_f32())
                    .min(1.)
                };
                let leave = toast.leaving.map(|at| {
                    if reduce {
                        1.
                    } else {
                        (now.saturating_duration_since(at).as_secs_f32()
                            / LEAVE_DURATION.as_secs_f32())
                        .min(1.)
                    }
                });
                if enter < 1. || leave.is_some_and(|l| l < 1.) {
                    animating = true;
                }
                let entered = super::motion::entering_easing().sample(enter);
                let left = leave
                    .map(|l| super::motion::exiting_easing().sample(l))
                    .unwrap_or(0.);
                let (glyph, tone_color) = match toast.kind {
                    ToastKind::Error => (IconName::CircleX, theme.danger),
                    ToastKind::Warning => (IconName::TriangleAlert, theme.warning),
                    ToastKind::Success => (IconName::CircleCheck, theme.primary),
                    ToastKind::Info => (IconName::Info, theme.primary),
                };
                let a11y_label: SharedString = match &toast.title {
                    Some(title) => format!("{title}: {}", toast.text).into(),
                    None => toast.text.clone(),
                };
                let card = div()
                    .id(("toast", id))
                    .test_support()
                    .role(toast.role())
                    .aria_label(a11y_label)
                    .occlude()
                    .relative()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .pl(px(14.))
                    .pr(px(8.))
                    .py(px(10.))
                    .border_1()
                    .border_color(tokens.flyout_border)
                    .rounded(px(super::style::RADIUS_MD))
                    .bg(tokens.flyout)
                    .text_color(theme.foreground)
                    .text_size(px(super::style::TEXT_CAPTION))
                    .overflow_hidden()
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.set_hovered(id, *hovered, cx);
                    }))
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(3.))
                            .bg(tone_color),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .flex_shrink_0()
                            .child(Icon::new(glyph).size(px(16.)).text_color(tone_color)),
                    )
                    .child(div().flex_1().min_w_0().flex().flex_col().map(|d| {
                        match &toast.title {
                            Some(title) => d
                                .child(
                                    div()
                                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                                        .whitespace_normal()
                                        .child(title.clone()),
                                )
                                .child(
                                    div()
                                        .mt(px(3.))
                                        .line_height(super::style::chrome_line_height())
                                        .text_color(theme.muted_foreground)
                                        .whitespace_normal()
                                        .child(toast.text.clone()),
                                ),
                            None => d.child(
                                div()
                                    .line_height(super::style::chrome_line_height())
                                    .whitespace_normal()
                                    .child(toast.text.clone()),
                            ),
                        }
                    }))
                    .child(
                        super::style::icon_button(
                            SharedString::from(format!("toast-{id}-close")),
                            IconName::X,
                            close_label,
                        )
                        .w(px(28.))
                        .h(px(28.))
                        .flex_shrink_0()
                        .accessibility_id(format!("toast-{id}-close"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dismiss(id, cx);
                        })),
                    );
                // Keep all card quads 100% opaque (a == 1.0) using clip mask + offset
                // rather than opacity fading.
                let reveal_progress = (entered * (1. - left)).clamp(0., 1.);
                let offset_px = if leave.is_some() {
                    left * 12.
                } else {
                    (1. - entered) * 12.
                };
                super::motion_controls::entrance_lift(card, reveal_progress, offset_px)
            })
            .collect();

        if animating && !reduce {
            window.request_animation_frame();
        }

        let stack = div()
            .id("toast-host")
            .test_support()
            .absolute()
            .right(px(20.))
            .bottom(px(24.))
            .w(width)
            .max_w(px(380.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(cards);

        deferred(
            anchored()
                .position(point(px(0.), px(0.)))
                .child(div().w(viewport.width).h(viewport.height).child(stack)),
        )
        .with_priority(50)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        application::Services,
        commands,
        runtime::DesktopHost,
        ui::session::{Backend, Session},
    };
    use gpui_kit::{
        AppContext, Bounds, TestAppContext, WindowBounds, WindowOptions, size,
        test::{TestQueryExt, TestWindowExt},
    };

    #[test]
    fn max_four_live_notices_rotates_oldest() {
        let mut host = ToastHost::standalone();
        let start = Instant::now();
        let ttl = Duration::from_secs(5);
        for i in 1..=6 {
            host.push_at(ToastKind::Info, None, format!("msg {i}"), ttl, start, false);
        }
        assert_eq!(host.live_count(), 4);
        let live_texts: Vec<_> = host
            .items
            .iter()
            .filter(|t| t.leaving.is_none())
            .map(|t| t.text.as_ref())
            .collect();
        assert_eq!(live_texts, ["msg 3", "msg 4", "msg 5", "msg 6"]);

        // Once leave duration completes, evicted items are dropped.
        assert!(host.tick_at(start + LEAVE_DURATION, false));
        assert_eq!(host.items.len(), 4);
    }

    #[test]
    fn hover_pauses_expiry_and_grants_two_point_five_seconds_on_leave() {
        let mut host = ToastHost::standalone();
        let t0 = Instant::now();
        let id = host.push_at(
            ToastKind::Success,
            Some("Saved".into()),
            "Done",
            Duration::from_secs(5),
            t0,
            false,
        );
        // Hover at 4s before expiry.
        let t_hover = t0 + Duration::from_secs(4);
        assert!(host.set_hovered_at(id, true, t_hover));
        assert!(host.next_wakeup().is_none());

        // Even well past the original 5s deadline, hovered toast stays live.
        let t_later = t0 + Duration::from_secs(30);
        assert!(!host.tick_at(t_later, false));
        assert_eq!(host.live_count(), 1);

        // Leave grants +2.5s.
        assert!(host.set_hovered_at(id, false, t_later));
        assert_eq!(host.next_wakeup(), Some(t_later + HOVER_GRACE));
        assert!(!host.tick_at(t_later + Duration::from_millis(2400), false));
        assert_eq!(host.live_count(), 1);

        // At +2.5s it transitions to leaving, and after 167ms it is removed.
        assert!(host.tick_at(t_later + HOVER_GRACE, false));
        assert_eq!(host.live_count(), 0);
        assert!(host.tick_at(t_later + HOVER_GRACE + LEAVE_DURATION, false));
        assert!(host.is_empty());
    }

    struct ToastTestShell {
        session: gpui_kit::Entity<Session>,
        toasts: gpui_kit::Entity<ToastHost>,
    }

    impl Render for ToastTestShell {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.toasts.clone())
        }
    }

    #[gpui_kit::test]
    fn toast_host_renders_opaque_roles_and_dismisses_on_click(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let root = tempfile::tempdir().unwrap();
        let runtime = crate::runtime::test_runtime();
        let state = Services::open_with_runtime(root.path().to_owned(), runtime.clone()).unwrap();
        let mut settings = state.settings().unwrap();
        settings.locale = "en".into();
        commands::models::update_settings(&state, settings).unwrap();
        let host = DesktopHost::new(
            runtime,
            |task| {
                task();
                Ok(())
            },
            |_| Ok(()),
            |_| {},
        );
        let backend = Backend::new(state, host);

        let (window, shell) = cx.update(|app| {
            gpui_kit::init(app);
            crate::ui::style::init(app);
            app.set_reduce_motion(true);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1000.), px(700.)),
                    })),
                    ..Default::default()
                },
                app,
                |_, app| {
                    app.new(|cx| {
                        let session = cx.new(|cx| Session::new(backend.clone(), cx));
                        let toasts = cx.new(|cx| ToastHost::new(session.clone(), cx));
                        ToastTestShell { session, toasts }
                    })
                },
            )
            .unwrap()
        });

        cx.update_window(window, |_, _, app| {
            let session = shell.read(app).session.clone();
            session.update(app, |s, cx| {
                s.toast(ToastKind::Info, None, "Background notice", cx);
                s.toast(ToastKind::Error, Some("Failed".into()), "Disk full", cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let (id_info, id_err) = cx
            .update_window(window, |_, window, app| {
                window.render_frame(app);
                let alerts = window.find_all_by_role(Role::Alert);
                let statuses = window.find_all_by_role(Role::Status);
                assert_eq!(alerts.len(), 1);
                assert_eq!(statuses.len(), 1);
                assert!(alerts[0].bounds().size.width <= px(380.));
                assert!(statuses[0].bounds().size.width <= px(380.));

                let tokens = crate::ui::style::surfaces(app);
                assert_eq!(tokens.flyout.a, 1.);
                let scale = window.scale_factor();
                for toast in [&alerts[0], &statuses[0]] {
                    let bounds = toast.bounds();
                    assert!(
                        window.painted_quads().iter().any(|quad| {
                            quad.background.as_solid() == Some(tokens.flyout)
                                && (quad.bounds.origin.y.0 / scale - f32::from(bounds.top())).abs()
                                    <= 1.
                                && (quad.bounds.size.width.0 / scale - f32::from(bounds.size.width))
                                    .abs()
                                    <= 1.
                        }),
                        "each toast must paint its own opaque card"
                    );
                }

                let ids: Vec<_> = shell
                    .read(app)
                    .toasts
                    .read(app)
                    .items
                    .iter()
                    .map(|t| t.id)
                    .collect();
                (ids[0], ids[1])
            })
            .unwrap();

        cx.update_window(window, |_, window, app| {
            window.click(SharedString::from(format!("toast-{id_err}-close")), app);
            window.render_frame(app);
            assert!(window.find_all_by_role(Role::Alert).is_empty());
            assert_eq!(window.find_all_by_role(Role::Status).len(), 1);
            window.click(SharedString::from(format!("toast-{id_info}-close")), app);
            window.render_frame(app);
            assert!(shell.read(app).toasts.read(app).is_empty());
        })
        .unwrap();
    }
}
