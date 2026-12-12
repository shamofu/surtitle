// SPDX-License-Identifier: GPL-3.0-or-later
//! Session notifications live in the title bar. Only the user can open the overlay.
use super::{motion, scrollbar::Scrollbar, style};
use gpui_kit::accesskit::{Live, Role};
use gpui_kit::assets::IconName;
use gpui_kit::base::{DeferredPopover, GlobalState, Popup, TestSupportExt};
use gpui_kit::component::{ActiveTheme, Icon, button::ButtonVariants};
use gpui_kit::{
    Anchor, App, Bounds, Context, FocusHandle, Hsla, IntoElement, MouseButton, Pixels, Render,
    ScrollHandle, SharedString, Task, Window, WindowControlArea, container_query, div, point,
    prelude::*, px,
};
use std::{
    cell::Cell,
    collections::VecDeque,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const HISTORY_LIMIT: usize = 30;
const PREVIEW_DURATION: Duration = Duration::from_secs(5);
const FADE_OUT_AT: Duration = PREVIEW_DURATION.saturating_sub(motion::COLOR);
const MAX_WIDTH: f32 = 320.;
const ICON_WIDTH: f32 = 36.;
const DRAG_WIDTH: f32 = 16.;

fn fade_opacity(elapsed: Duration, reduce_motion: bool) -> f32 {
    if elapsed >= PREVIEW_DURATION {
        0.
    } else if reduce_motion {
        1.
    } else if elapsed < motion::COLOR {
        motion::entering_easing().sample(elapsed.as_secs_f32() / motion::COLOR.as_secs_f32())
    } else if elapsed >= FADE_OUT_AT {
        1. - motion::exiting_easing()
            .sample((elapsed - FADE_OUT_AT).as_secs_f32() / motion::COLOR.as_secs_f32())
    } else {
        1.
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

impl ToastKind {
    fn appearance(self, cx: &App) -> (IconName, Hsla) {
        let theme = cx.theme();
        match self {
            Self::Error => (IconName::CircleX, theme.danger),
            Self::Warning => (IconName::TriangleAlert, theme.warning),
            Self::Success => (IconName::CircleCheck, theme.primary),
            Self::Info => (IconName::Info, theme.primary),
        }
    }

    fn role(self) -> Role {
        if self == Self::Error {
            Role::Alert
        } else {
            Role::Status
        }
    }

    fn live(self) -> Live {
        if self == Self::Error {
            Live::Assertive
        } else {
            Live::Polite
        }
    }

    pub(super) fn status(self, id: &'static str, text: &'static str, cx: &App) -> impl IntoElement {
        let (icon, color) = self.appearance(cx);
        style::row()
            .id(id)
            .test_support()
            .accessibility_id(id)
            .role(self.role())
            .aria_label(text)
            .a11y_synthetic_children(move |builder| builder.parent_node().set_live(self.live()))
            .gap_2()
            .min_w_0()
            .text_size(px(style::TEXT_CAPTION))
            .child(
                Icon::new(icon)
                    .size(px(16.))
                    .text_color(color)
                    .flex_shrink_0(),
            )
            .child(div().min_w_0().truncate().child(text))
    }

    fn label(self, ja: bool) -> &'static str {
        match (self, ja) {
            (Self::Error, true) => "エラー",
            (Self::Error, false) => "Error",
            (Self::Warning, true) => "警告",
            (Self::Warning, false) => "Warning",
            (Self::Success, true) => "完了",
            (Self::Success, false) => "Success",
            (Self::Info, true) => "お知らせ",
            (Self::Info, false) => "Information",
        }
    }
}

struct Notice {
    id: usize,
    kind: ToastKind,
    text: SharedString,
    timestamp: SharedString,
}

enum Preview {
    Hidden,
    Pending,
    Showing { since: Instant, _timer: Task<()> },
}

pub(super) struct Notifications {
    items: VecDeque<Notice>,
    preview: Preview,
    ja: bool,
    modal_open: bool,
    trigger: FocusHandle,
    list: FocusHandle,
    open: Option<DeferredPopover>,
    scroll: ScrollHandle,
    pub(super) footprint: Arc<Mutex<Option<crate::player::SurfaceRect>>>,
}

impl Notifications {
    pub(super) fn new(ja: bool, cx: &mut Context<Self>) -> Self {
        Self {
            items: VecDeque::new(),
            preview: Preview::Hidden,
            ja,
            modal_open: false,
            trigger: cx.focus_handle(),
            list: cx.focus_handle().tab_stop(false),
            open: None,
            scroll: ScrollHandle::new(),
            footprint: Default::default(),
        }
    }

    pub(super) fn set_locale(&mut self, ja: bool, cx: &mut Context<Self>) {
        if self.ja != ja {
            self.ja = ja;
            cx.notify();
        }
    }

    pub(super) fn set_modal_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.modal_open != open {
            self.modal_open = open;
            if open {
                self.dismiss(cx);
            }
            cx.notify();
        }
    }

    pub(super) fn push(
        &mut self,
        kind: ToastKind,
        title: Option<&str>,
        text: &str,
        now: time::OffsetDateTime,
        cx: &mut Context<Self>,
    ) {
        let id = self.items.front().map_or(0, |item| item.id.wrapping_add(1));
        self.items.push_front(Notice {
            id,
            kind,
            text: match title {
                Some(title) => format!("{title} · {text}").into(),
                None => text.to_owned().into(),
            },
            timestamp: super::format_local_date_time(now).into(),
        });
        self.items.truncate(HISTORY_LIMIT);
        // Replacing the preview drops its timer, so it cannot hide the next notice.
        self.preview = Preview::Pending;
        cx.notify();
    }

    fn start_preview(&mut self, cx: &mut Context<Self>) {
        let since = cx.background_executor().now();
        let fade_out = cx.background_executor().timer(FADE_OUT_AT);
        let expire = cx.background_executor().timer(PREVIEW_DURATION);
        let timer = cx.spawn(async move |this, cx| {
            fade_out.await;
            let _ = this.update(cx, |_, cx| cx.notify());
            expire.await;
            let _ = this.update(cx, |this, cx| {
                this.preview = Preview::Hidden;
                cx.notify();
            });
        });
        self.preview = Preview::Showing {
            since,
            _timer: timer,
        };
    }

    pub(super) fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            *self.footprint.lock().unwrap() = None;
            cx.notify();
        }
    }

    pub(super) fn dismiss_on_layout_change(
        &mut self,
        window: &mut Window,
        page: &FocusHandle,
        cx: &mut Context<Self>,
    ) {
        let in_list = self.list.contains_focused(window, cx);
        self.dismiss(cx);
        if window.is_fullscreen() && (in_list || self.trigger.is_focused(window)) {
            page.focus(window, cx);
        } else if in_list {
            self.trigger.focus(window, cx);
        }
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_some() {
            self.dismiss(cx);
            self.trigger.focus(window, cx);
        } else {
            self.open = Some(GlobalState::register_deferred_popover(cx));
            self.scroll.set_offset(Default::default());
            self.list.focus(window, cx);
            cx.notify();
        }
    }

    fn history(
        &self,
        title: &'static str,
        trigger: Rc<Cell<Bounds<Pixels>>>,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let colors = style::surfaces(cx);
        let max_height = (window.viewport_size().height - px(super::caption::CAPTION_HEIGHT + 20.))
            .min(px(360.));
        let rows = self.items.iter().map(|item| {
            let (icon, color) = item.kind.appearance(cx);
            let kind = item.kind.label(self.ja);
            div()
                .id(("notification-item", item.id))
                .test_support()
                .role(Role::Label)
                .aria_value(format!("{kind} · {} · {}", item.timestamp, item.text))
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_1()
                .border_t_1()
                .border_color(colors.flyout_border)
                .px_4()
                .py_2()
                .child(
                    style::row()
                        .gap_2()
                        .text_color(cx.theme().muted_foreground)
                        .child(Icon::new(icon).size(px(15.)).text_color(color))
                        .child(kind)
                        .child(item.timestamp.clone()),
                )
                .child(div().whitespace_normal().child(item.text.clone()))
        });
        div()
            .id("notification-history")
            .test_support()
            .accessibility_id("notification-history")
            .role(Role::Dialog)
            .aria_label(title)
            .track_focus(&self.list)
            .occlude()
            .relative()
            .w(px(MAX_WIDTH).min(window.viewport_size().width - px(16.)))
            .max_h(max_height)
            .flex()
            .flex_col()
            .rounded(px(style::RADIUS_LG))
            .border_1()
            .border_color(colors.flyout_border)
            .bg(colors.flyout)
            .shadow_md()
            .text_size(px(style::TEXT_CAPTION))
            .text_color(cx.theme().foreground)
            .on_mouse_down_out(
                cx.listener(move |this, event: &gpui_kit::MouseDownEvent, _, cx| {
                    if !trigger.get().contains(&event.position) {
                        this.dismiss(cx);
                    }
                }),
            )
            .on_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    let scroll = &this.scroll;
                    let y = scroll.offset().y;
                    let page = scroll.bounds().size.height;
                    let end = -scroll.max_offset().y;
                    let target = match event.keystroke.key.as_str() {
                        "escape" => {
                            this.toggle(window, cx);
                            cx.stop_propagation();
                            return;
                        }
                        "tab" => {
                            this.dismiss(cx);
                            this.trigger.focus(window, cx);
                            return;
                        }
                        "up" => y + px(42.),
                        "down" => y - px(42.),
                        "pageup" => y + page,
                        "pagedown" => y - page,
                        "home" => px(0.),
                        "end" => end,
                        _ => return,
                    };
                    scroll.set_offset(point(px(0.), target.clamp(end, px(0.))));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                div()
                    .px_4()
                    .py_3()
                    .flex_shrink_0()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .relative()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("notification-scroll")
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .when(self.items.is_empty(), |body| {
                                let empty = if self.ja {
                                    "通知はありません"
                                } else {
                                    "No notifications"
                                };
                                body.child(
                                    div()
                                        .id("notification-empty")
                                        .test_support()
                                        .accessibility_id("notification-empty")
                                        .role(Role::Label)
                                        .aria_value(empty)
                                        .px_4()
                                        .pb_3()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(empty),
                                )
                            })
                            .children(rows),
                    )
                    .child(Scrollbar::vertical("notification-scrollbar", &self.scroll)),
            )
            .child(super::study::popover_occlusion_probe(
                self.footprint.clone(),
                cx.weak_entity(),
            ))
    }

    fn slot(&self, width: Pixels, window: &mut Window, cx: &Context<Self>) -> gpui_kit::Div {
        let title = if self.ja {
            "通知履歴"
        } else {
            "Notification history"
        };
        let (latest, fade) = if let Preview::Showing { since, .. } = self.preview {
            let elapsed = cx
                .background_executor()
                .now()
                .saturating_duration_since(since);
            let reduce_motion = cx.reduce_motion() || !window.is_visible();
            if !reduce_motion
                && (elapsed < motion::COLOR || (FADE_OUT_AT..PREVIEW_DURATION).contains(&elapsed))
            {
                window.request_animation_frame();
            }
            (self.items.front(), fade_opacity(elapsed, reduce_motion))
        } else {
            (None, 1.)
        };
        let available = (width - px(DRAG_WIDTH)).min(px(MAX_WIDTH));
        let summary = latest.filter(|_| available >= px(120.));
        let (icon, color) = latest.map_or((IconName::Bell, cx.theme().muted_foreground), |item| {
            item.kind.appearance(cx)
        });
        let label: SharedString = latest.map_or_else(
            || title.into(),
            |item| format!("{title} · {} · {}", item.kind.label(self.ja), item.text).into(),
        );
        let open = self.open.is_some();
        let trigger = style::button("notifications")
            .ghost()
            .track_focus(&self.trigger)
            .accessibility_id("notifications")
            .accessibility_label(label)
            .aria_expanded(open)
            .toggled(open)
            .h(px(ICON_WIDTH))
            .min_w(px(ICON_WIDTH))
            .max_w(available)
            .p_0()
            .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .opacity(fade)
                    .max_w(available - px(4.))
                    .text_size(px(style::TEXT_CAPTION))
                    .child(
                        div()
                            .w(px(32.))
                            .flex_shrink_0()
                            .flex()
                            .justify_center()
                            .child(Icon::new(icon).size(px(17.)).text_color(color)),
                    )
                    .when_some(summary, |row, item| {
                        row.child(
                            div()
                                .id("notification-summary")
                                .test_support()
                                .min_w_0()
                                .max_w(available - px(44.))
                                .mr(px(8.))
                                .truncate()
                                .child(item.text.replace(['\n', '\r'], " ")),
                        )
                    }),
            );
        let trigger_bounds = Rc::new(Cell::new(Bounds::default()));
        let popup = Popup::new("notification-popup", trigger)
            .anchor(Anchor::TopRight)
            .offset(px(8.))
            .when(open, |popup| {
                let measured = trigger_bounds.clone();
                popup
                    .on_position(move |_, bounds| measured.set(bounds))
                    .content(self.history(title, trigger_bounds, window, cx))
            });
        div()
            .size_full()
            .flex()
            .items_center()
            .child(
                div()
                    .id("title-bar-drag")
                    .test_support()
                    .accessibility_id("title-bar-drag")
                    .role(Role::TitleBar)
                    .h_full()
                    .flex_1()
                    .min_w(px(DRAG_WIDTH))
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        GlobalState::suppress_text_selection(cx)
                    }),
            )
            .child(
                div()
                    .relative()
                    // Only the foreground dialog announces its result while the title bar is covered.
                    .when_some(latest.filter(|_| !self.modal_open), |body, item| {
                        body.child(
                            div()
                                .id(("notification-live", item.id))
                                .test_support()
                                .absolute()
                                .size(px(1.))
                                .role(item.kind.role())
                                .aria_label(item.text.clone())
                                .a11y_synthetic_children({
                                    let live = item.kind.live();
                                    move |builder| builder.parent_node().set_live(live)
                                }),
                        )
                    })
                    .child(popup),
            )
    }
}

impl Render for Notifications {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Fullscreen omits the title bar. A modal can cover it even when it is rendered.
        if matches!(self.preview, Preview::Pending) && !self.modal_open && window.is_visible() {
            self.start_preview(cx);
        }
        // Measure the actual gap after the localized tabs and utilities have been laid out.
        let owner = cx.entity();
        container_query(move |size, window, cx| {
            owner.update(cx, |this, cx| this.slot(size.width, window, cx))
        })
        .flex_1()
        .min_w(px(DRAG_WIDTH + ICON_WIDTH))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_fade_finishes_in_160_ms_and_respects_reduced_motion() {
        assert_eq!(fade_opacity(Duration::ZERO, false), 0.);
        let halfway = fade_opacity(Duration::from_millis(80), false);
        assert!(halfway > 0. && halfway < 1.);
        assert_eq!(fade_opacity(Duration::from_millis(160), false), 1.);
        assert_eq!(fade_opacity(Duration::ZERO, true), 1.);
        assert_eq!(fade_opacity(Duration::from_millis(4840), false), 1.);
        let fading = fade_opacity(Duration::from_millis(4920), false);
        assert!(fading > 0. && fading < 1.);
        assert_eq!(fade_opacity(Duration::from_millis(4920), true), 1.);
        for reduced in [false, true] {
            assert_eq!(fade_opacity(Duration::from_secs(5), reduced), 0.);
        }
    }
}
