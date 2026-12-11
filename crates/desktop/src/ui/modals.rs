// SPDX-License-Identifier: GPL-3.0-or-later
//! In-window modal host (`Scrim` + `DialogFrame` + two-level `ConfirmModal` stack).
use gpui_kit::accesskit::Role;
use gpui_kit::base::{FocusTrapElement, GlobalState, TestSupportExt, active_focus_trap};
use gpui_kit::component::{ActiveTheme, WindowExt, button::ButtonVariants, input::AnyInputState};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, Context, Entity, EntityId, EntityInputHandler, FocusHandle,
    Global, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, ParentElement, Pixels, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, WeakEntity,
    Window, WindowId, anchored, deferred, div, point, prelude::*, px,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;
use std::time::{Duration, Instant};

const SCRIM_FADE: Duration = Duration::from_millis(167);

type CloseGuard = Rc<RefCell<Box<dyn FnMut(&mut Window, &mut App) -> bool>>>;
type AfterClose = Box<dyn FnOnce(&mut App)>;
type ConfirmAction = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Default)]
struct ModalHostRegistry(HashMap<WindowId, WeakEntity<ModalHost>>);

impl Global for ModalHostRegistry {}

fn host_for_window(window: &Window, cx: &App) -> Option<Entity<ModalHost>> {
    let id = window.window_handle().window_id();
    cx.try_global::<ModalHostRegistry>()?
        .0
        .get(&id)
        .and_then(WeakEntity::upgrade)
}

/// Request closing the active primary modal hosted on `window`, running its
/// close guard and autosave flush out of any caller entity borrow.
pub(in crate::ui) fn request_close(window: &mut Window, cx: &mut App) -> bool {
    let Some(host) = host_for_window(window, cx) else {
        return false;
    };
    host.update(cx, |host, cx| host.request_close(window, cx))
}

/// Request closing the active primary modal hosted on `window` and run `after`
/// once the close guard accepts. Refused requests discard `after`.
pub(in crate::ui) fn close_then(
    window: &mut Window,
    cx: &mut App,
    after: impl FnOnce(&mut App) + 'static,
) -> bool {
    let Some(host) = host_for_window(window, cx) else {
        return false;
    };
    host.update(cx, |host, cx| host.close_then(window, cx, after))
}

/// Request closing the active primary modal on `window` only if it matches `entity_id`.
pub(in crate::ui) fn request_close_for_entity(
    window: AnyWindowHandle,
    entity_id: EntityId,
    cx: &mut App,
) -> bool {
    window
        .update(cx, |_, window, cx| {
            let Some(host) = host_for_window(window, cx) else {
                return false;
            };
            if host.read(cx).primary_entity_id() != Some(entity_id) {
                return false;
            }
            host.update(cx, |host, cx| host.queue_close(None, window, cx))
        })
        .unwrap_or(false)
}

/// Install a custom close guard on the active `ModalHost` for `window`.
#[allow(dead_code)]
pub(in crate::ui) fn set_close_guard(
    window: &Window,
    cx: &mut App,
    guard: impl FnMut(&mut Window, &mut App) -> bool + 'static,
) {
    if let Some(host) = host_for_window(window, cx) {
        host.update(cx, |host, _| host.set_close_guard(guard));
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct FadeRamp {
    started: Instant,
    duration: Duration,
    from: f32,
    showing: bool,
}

impl FadeRamp {
    fn from_level(now: Instant, full_duration: Duration, showing: bool, level: f32) -> Self {
        let from = level.clamp(0., 1.);
        let target = if showing { 1. } else { 0. };
        let duration = full_duration.mul_f32((target - from).abs().clamp(0., 1.));
        Self {
            started: now,
            duration,
            from,
            showing,
        }
    }

    fn sample(&self, now: Instant) -> (f32, bool) {
        let target = if self.showing { 1. } else { 0. };
        if self.duration.is_zero() {
            return (target, false);
        }
        let elapsed = now.saturating_duration_since(self.started);
        if elapsed >= self.duration {
            return (target, false);
        }
        let progress = (elapsed.as_secs_f32() / self.duration.as_secs_f32()).clamp(0., 1.);
        (self.from + (target - self.from) * progress, true)
    }
}

/// Linear 167 ms scrim dim clock; reversals resume from the currently painted
/// opacity at the same speed, and `reduce_motion` switches immediately.
#[derive(Default)]
pub(crate) struct ScrimState {
    panel: Cell<bool>,
    ramp: Cell<Option<FadeRamp>>,
}

impl ScrimState {
    pub(crate) fn show(&self, now: Instant) -> bool {
        self.panel.set(true);
        self.target(now, true)
    }

    pub(crate) fn start_exit(&self, now: Instant) {
        self.target(now, false);
    }

    pub(crate) fn remove_panel(&self, now: Instant, immediate: bool) {
        self.panel.set(false);
        if immediate {
            self.ramp.set(None);
        } else {
            self.start_exit(now);
        }
    }

    fn target(&self, now: Instant, showing: bool) -> bool {
        if self.ramp.get().is_some_and(|ramp| ramp.showing == showing) {
            return false;
        }
        let (level, _) = self.sample(now, true);
        self.ramp
            .set(Some(FadeRamp::from_level(now, SCRIM_FADE, showing, level)));
        true
    }

    /// Returns the dim fraction `[0.0, 1.0]` and whether another animation frame is needed.
    pub(crate) fn sample(&self, now: Instant, fade: bool) -> (f32, bool) {
        if !fade {
            return (f32::from(self.panel.get()), false);
        }
        self.ramp.get().map_or((0., false), |ramp| ramp.sample(now))
    }
}

/// Primary dialog mounted inside the main window's `ModalHost`.
#[derive(Clone)]
pub(in crate::ui) enum ActiveModal {
    Import(Entity<super::import::ImportDialog>),
    Transfer(Entity<super::transfer::TransferDialog>),
    Recovery(Entity<super::recovery::RecoveryView>),
    Media(Entity<super::media::MediaView>),
    CardEditor(Entity<super::cards::CardForm>),
    SourceEditor(Entity<super::source_form::SourceForm>),
}

impl ActiveModal {
    fn entity_id(&self) -> EntityId {
        match self {
            Self::Import(entity) => entity.entity_id(),
            Self::Transfer(entity) => entity.entity_id(),
            Self::Recovery(entity) => entity.entity_id(),
            Self::Media(entity) => entity.entity_id(),
            Self::CardEditor(entity) => entity.entity_id(),
            Self::SourceEditor(entity) => entity.entity_id(),
        }
    }

    fn preferred_size(&self) -> (f32, f32) {
        match self {
            Self::Import(_) => (850., 720.),
            Self::Transfer(_) => (720., 640.),
            Self::Recovery(_) => (900., 720.),
            Self::Media(_) => (780., 700.),
            Self::CardEditor(_) => (660., 720.),
            Self::SourceEditor(_) => (640., 680.),
        }
    }

    fn a11y_label(&self, ja: bool) -> &'static str {
        let t = |j: &'static str, e: &'static str| if ja { j } else { e };
        match self {
            Self::Import(_) => t("作品を追加", "Add media"),
            Self::Transfer(_) => t("学習データ", "Learning data"),
            Self::Recovery(_) => t("未完了の入力", "Unfinished input"),
            Self::Media(_) => t("教材の管理", "Manage media"),
            Self::CardEditor(_) => t("フレーズを編集", "Edit phrase"),
            Self::SourceEditor(_) => t("出典・字幕を編集", "Edit source"),
        }
    }

    fn can_close(&self, cx: &mut App) -> bool {
        match self {
            Self::Import(entity) => entity.update(cx, |dialog, cx| dialog.can_close(cx)),
            Self::Transfer(entity) => entity.read(cx).can_close(),
            Self::Recovery(entity) => entity.read(cx).can_close(),
            Self::Media(entity) => entity.read(cx).can_close(cx),
            Self::CardEditor(entity) => entity.update(cx, |form, cx| form.can_close(cx)),
            Self::SourceEditor(entity) => entity.update(cx, |form, cx| form.can_close(cx)),
        }
    }

    fn content(&self) -> AnyElement {
        match self {
            Self::Import(entity) => entity.clone().into_any_element(),
            Self::Transfer(entity) => entity.clone().into_any_element(),
            Self::Recovery(entity) => entity.clone().into_any_element(),
            Self::Media(entity) => entity.clone().into_any_element(),
            Self::CardEditor(entity) => entity.clone().into_any_element(),
            Self::SourceEditor(entity) => entity.clone().into_any_element(),
        }
    }
}

/// Confirmation prompt stacked above any active primary modal.
#[derive(Clone)]
pub(crate) struct ConfirmModal {
    pub id: &'static str,
    pub title: SharedString,
    pub body: SharedString,
    pub confirm_id: &'static str,
    pub confirm_label: SharedString,
    pub cancel_id: &'static str,
    pub cancel_label: SharedString,
    pub destructive: bool,
    pub on_confirm: ConfirmAction,
}

impl fmt::Debug for ConfirmModal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConfirmModal")
            .field("id", &self.id)
            .field("title", &self.title)
            .field("body", &self.body)
            .field("confirm_id", &self.confirm_id)
            .field("confirm_label", &self.confirm_label)
            .field("cancel_id", &self.cancel_id)
            .field("cancel_label", &self.cancel_label)
            .field("destructive", &self.destructive)
            .field("on_confirm", &"<fn>")
            .finish()
    }
}

/// Opaque solid surface dialog shell (`a == 1.0`, `8px` radius, `1px` border +
/// `control_edge` top highlight, `entrance_lift` 4px slide + clip mask).
pub(in crate::ui) struct DialogFrame {
    id: SharedString,
    width: Pixels,
    fixed_height: Option<Pixels>,
    max_height: Pixels,
    enter_progress: f32,
    content: AnyElement,
}

impl DialogFrame {
    pub(in crate::ui) fn new(
        id: impl Into<SharedString>,
        preferred: (f32, Option<f32>),
        enter_progress: f32,
        content: AnyElement,
        window: &Window,
    ) -> Self {
        let viewport = window.viewport_size();
        let margin_x = if viewport.width < px(520.) {
            px(16.)
        } else {
            px(48.)
        };
        let margin_y = if viewport.height < px(560.) {
            px(24.)
        } else {
            px(64.)
        };
        let max_w = (viewport.width - margin_x).max(px(280.));
        let max_h = (viewport.height - margin_y).max(px(240.));
        let width = px(preferred.0).min(max_w);
        let fixed_height = preferred.1.map(|h| px(h).min(max_h));
        Self {
            id: id.into(),
            width,
            fixed_height,
            max_height: max_h,
            enter_progress,
            content,
        }
    }

    pub(in crate::ui) fn render(self, cx: &App) -> AnyElement {
        let tokens = super::style::surfaces(cx);
        let card = div()
            .id(self.id)
            .test_support()
            .relative()
            .flex()
            .flex_col()
            .min_w_0()
            .w(self.width)
            .when_some(self.fixed_height, |el, h| el.h(h))
            .max_h(self.max_height)
            .rounded(px(super::style::RADIUS_MD))
            .border_1()
            .border_color(tokens.flyout_border)
            .bg(tokens.flyout)
            .text_color(cx.theme().foreground)
            .overflow_hidden()
            .occlude()
            .child(self.content)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(4.))
                    .right(px(4.))
                    .h(px(1.))
                    .bg(tokens.control_edge),
            );
        super::motion_controls::entrance_lift(card, self.enter_progress, 4.)
    }
}

fn escape_belongs_to_child(trap_handle: &FocusHandle, window: &mut Window, cx: &mut App) -> bool {
    if active_focus_trap(window, cx).is_some_and(|trap| trap != *trap_handle)
        || GlobalState::is_in_deferred_context(cx)
        || window.has_active_dialog(cx)
        || window.has_active_sheet(cx)
    {
        return true;
    }
    match window.focused_input(cx) {
        Some(AnyInputState::Input(input)) => input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        }),
        Some(AnyInputState::Textarea(input)) => input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        }),
        Some(AnyInputState::Editor(input)) => input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        }),
        Some(AnyInputState::Otp(_)) | None => false,
    }
}

pub(in crate::ui) struct ModalHost {
    session: Entity<super::session::Session>,
    pub(in crate::ui) primary: Option<ActiveModal>,
    pub(in crate::ui) confirm: Option<ConfirmModal>,
    scrim: ScrimState,
    primary_focus: FocusHandle,
    confirm_focus: FocusHandle,
    confirm_cancel_focus: FocusHandle,
    confirm_scroll: ScrollHandle,
    prior_focus: Option<FocusHandle>,
    confirm_prior_focus: Option<FocusHandle>,
    primary_generation: usize,
    confirm_generation: usize,
    escape_blocked: bool,
    pending_close: bool,
    close_serial: u64,
    close_guard: Option<CloseGuard>,
    _subscriptions: Vec<Subscription>,
}

impl ModalHost {
    pub(in crate::ui) fn new(
        session: Entity<super::session::Session>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let window_id = window.window_handle().window_id();
        let weak = cx.entity().downgrade();
        let host_id = weak.entity_id();
        if cx.try_global::<ModalHostRegistry>().is_none() {
            cx.set_global(ModalHostRegistry::default());
        }
        cx.global_mut::<ModalHostRegistry>()
            .0
            .insert(window_id, weak);
        cx.on_release(move |_, cx| {
            if cx.try_global::<ModalHostRegistry>().is_some() {
                let hosts = &mut cx.global_mut::<ModalHostRegistry>().0;
                if hosts
                    .get(&window_id)
                    .is_some_and(|host| host.entity_id() == host_id)
                {
                    hosts.remove(&window_id);
                }
            }
        })
        .detach();
        let session_events = cx.subscribe_in(
            &session,
            window,
            |this, _, event: &super::session::UiEvent, window, cx| match event {
                super::session::UiEvent::OpenConfirm(confirm) => {
                    this.open_confirm(confirm.clone(), window, cx);
                }
                super::session::UiEvent::CloseConfirm => {
                    this.close_confirm(window, cx);
                }
                _ => {}
            },
        );
        Self {
            session,
            primary: None,
            confirm: None,
            scrim: ScrimState::default(),
            primary_focus: cx.focus_handle().tab_stop(false),
            confirm_focus: cx.focus_handle().tab_stop(false),
            confirm_cancel_focus: cx.focus_handle(),
            confirm_scroll: ScrollHandle::new(),
            prior_focus: None,
            confirm_prior_focus: None,
            primary_generation: 0,
            confirm_generation: 0,
            escape_blocked: false,
            pending_close: false,
            close_serial: 0,
            close_guard: None,
            _subscriptions: vec![session_events],
        }
    }

    pub(in crate::ui) fn is_open(&self) -> bool {
        self.primary.is_some() || self.confirm.is_some()
    }

    pub(in crate::ui) fn primary_entity_id(&self) -> Option<EntityId> {
        self.primary.as_ref().map(ActiveModal::entity_id)
    }

    pub(in crate::ui) fn set_close_guard(
        &mut self,
        guard: impl FnMut(&mut Window, &mut App) -> bool + 'static,
    ) {
        self.close_guard = Some(Rc::new(RefCell::new(Box::new(guard))));
    }

    pub(in crate::ui) fn open_primary(
        &mut self,
        modal: ActiveModal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.primary.is_none() && self.confirm.is_none() {
            self.prior_focus = window.focused(cx);
        }
        self.pending_close = false;
        self.close_serial = self.close_serial.wrapping_add(1);
        self.close_guard = None;
        self.escape_blocked = false;
        self.primary = Some(modal);
        self.primary_generation = self.primary_generation.wrapping_add(1);
        self.scrim.show(cx.background_executor().now());
        if self.confirm.is_none() && !self.primary_focus.contains_focused(window, cx) {
            self.primary_focus.focus(window, cx);
        }
        self.sync_session_modal_open(cx);
        cx.notify();
    }

    pub(in crate::ui) fn reset_after_restore(
        &mut self,
        return_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_confirm(window, cx);
        if matches!(self.primary, Some(ActiveModal::Transfer(_))) {
            // The transfer dialog displays the outcome after the library reloads.
            if return_focus.is_some() {
                self.prior_focus = return_focus;
            }
        } else {
            self.close_primary(window, cx);
        }
    }

    pub(in crate::ui) fn close_primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_close = false;
        self.close_serial = self.close_serial.wrapping_add(1);
        self.close_guard = None;
        self.escape_blocked = false;
        self.primary = None;
        self.finish_close_if_empty(window, cx);
        cx.notify();
    }

    pub(in crate::ui) fn open_confirm(
        &mut self,
        confirm: ConfirmModal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirm.is_none() {
            let current = window.focused(cx);
            if self.primary.is_none() {
                self.prior_focus = current.clone();
            }
            self.confirm_prior_focus = current;
        }
        self.escape_blocked = false;
        self.confirm = Some(confirm);
        self.confirm_generation = self.confirm_generation.wrapping_add(1);
        self.scrim.show(cx.background_executor().now());
        self.confirm_cancel_focus.focus(window, cx);
        self.sync_session_modal_open(cx);
        cx.notify();
    }

    pub(in crate::ui) fn close_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm.is_none() {
            return;
        }
        self.escape_blocked = false;
        self.confirm = None;
        if self.primary.is_some() {
            if let Some(prior) = self.confirm_prior_focus.take() {
                prior.focus(window, cx);
            } else {
                self.primary_focus.focus(window, cx);
            }
            self.sync_session_modal_open(cx);
        } else {
            self.confirm_prior_focus = None;
            self.finish_close_if_empty(window, cx);
        }
        cx.notify();
    }

    /// Queue a guarded close of the primary modal (if open). Returns whether a request was queued.
    pub(in crate::ui) fn request_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.queue_close(None, window, cx)
    }

    /// Queue a guarded close of the primary modal and invoke `after` when accepted.
    pub(in crate::ui) fn close_then(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        after: impl FnOnce(&mut App) + 'static,
    ) -> bool {
        self.queue_close(Some(Box::new(after)), window, cx)
    }

    fn queue_close(
        &mut self,
        after: Option<AfterClose>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.primary.is_none() || self.pending_close {
            return false;
        }
        self.pending_close = true;
        self.close_serial = self.close_serial.wrapping_add(1);
        let serial = self.close_serial;
        let weak = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            if let Some(host) = weak.upgrade() {
                host.update(cx, |host, cx| {
                    host.execute_close_request(serial, after, window, cx);
                });
            }
        });
        true
    }

    fn execute_close_request(
        &mut self,
        serial: u64,
        after: Option<AfterClose>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.close_serial != serial || !self.pending_close {
            return;
        }
        self.pending_close = false;
        let Some(modal) = self.primary.clone() else {
            return;
        };
        let accepted = if let Some(guard) = self.close_guard.clone() {
            (guard.borrow_mut())(window, cx)
        } else {
            modal.can_close(cx)
        };
        if !accepted {
            return;
        }
        self.primary = None;
        self.close_guard = None;
        self.escape_blocked = false;
        self.finish_close_if_empty(window, cx);
        cx.notify();
        if let Some(after) = after {
            after(cx);
        }
    }

    fn finish_close_if_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_open() {
            self.sync_session_modal_open(cx);
            return;
        }
        let now = cx.background_executor().now();
        self.scrim.remove_panel(now, cx.reduce_motion());
        if let Some(prior) = self.prior_focus.take() {
            prior.focus(window, cx);
        }
        self.sync_session_modal_open(cx);
    }

    fn sync_session_modal_open(&self, cx: &mut App) {
        let open = self.is_open();
        self.session.update(cx, |session, cx| {
            if session.modal_open != open {
                session.modal_open = open;
                cx.notify();
            }
        });
    }

    fn attach_escape_handlers<E: InteractiveElement + Styled>(
        &self,
        el: E,
        trap_handle: FocusHandle,
        cx: &mut Context<Self>,
    ) -> E {
        let capture_trap = trap_handle.clone();
        let action_trap = trap_handle;
        el.capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                this.escape_blocked |= event.prefer_character_input
                    || escape_belongs_to_child(&capture_trap, window, cx);
            } else {
                this.escape_blocked = false;
            }
        }))
        .capture_action(
            cx.listener(move |this, _: &gpui_kit::base::input::Escape, window, cx| {
                this.escape_blocked |= escape_belongs_to_child(&action_trap, window, cx);
            }),
        )
        .capture_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
            if event.keystroke.key == "escape" {
                this.escape_blocked = false;
            }
        }))
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape"
                && !event.is_held
                && !event.prefer_character_input
                && event.keystroke.modifiers == Default::default()
                && !this.escape_blocked
            {
                cx.stop_propagation();
                if this.confirm.is_some() {
                    this.close_confirm(window, cx);
                } else if this.primary.is_some() {
                    this.queue_close(None, window, cx);
                }
            }
        }))
    }
}

impl Render for ModalHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = cx.background_executor().now();
        let fade = !cx.reduce_motion();
        let (scrim_level, scrim_moving) = self.scrim.sample(now, fade);
        if scrim_moving {
            window.request_animation_frame();
        }
        if !self.is_open() && scrim_level <= 0. && !scrim_moving {
            return div().into_any_element();
        }

        let viewport = window.viewport_size();
        let dark = cx.theme().mode.is_dark();
        let base_alpha = if dark { 0.55 } else { 0.32 };
        let scrim_color = gpui_kit::black().opacity(base_alpha * scrim_level);
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let open = self.is_open();
        let has_confirm = self.confirm.is_some();

        let scrim = div()
            .id("modal-scrim")
            .absolute()
            .inset_0()
            .when(open, |el| el.occlude())
            .when(scrim_level > 0., |el| el.bg(scrim_color))
            .when(open && !has_confirm, |el| {
                el.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &gpui_kit::MouseDownEvent, window, cx| {
                        if !window.is_fullscreen()
                            && event.position.y < px(super::caption::CAPTION_HEIGHT)
                        {
                            return;
                        }
                        cx.stop_propagation();
                        this.queue_close(None, window, cx);
                    }),
                )
            });

        let primary_layer = self.primary.as_ref().map(|modal| {
            let (pref_w, pref_h) = modal.preferred_size();
            let enter = super::motion::enter_once(
                ("modal-primary-enter", self.primary_generation),
                super::motion::ENTRANCE,
                super::motion::entering_easing(),
                window,
                cx,
            );
            let frame = DialogFrame::new(
                "modal-primary-frame",
                (pref_w, Some(pref_h)),
                enter,
                modal.content(),
                window,
            )
            .render(cx);
            let container = div()
                .id("modal-primary-host")
                .test_support()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .role(Role::Dialog)
                .aria_label(modal.a11y_label(ja))
                .when(!has_confirm, |el| {
                    el.a11y_synthetic_children(|builder| builder.parent_node().set_modal())
                })
                .child(frame)
                .focus_trap("modal-primary-trap", &self.primary_focus);
            self.attach_escape_handlers(container, self.primary_focus.clone(), cx)
        });

        let confirm_layer = self.confirm.clone().map(|confirm| {
            let enter = super::motion::enter_once(
                ("modal-confirm-enter", self.confirm_generation),
                super::motion::ENTRANCE,
                super::motion::entering_easing(),
                window,
                cx,
            );
            let tokens = super::style::surfaces(cx);
            let on_confirm = confirm.on_confirm.clone();
            let inner = super::style::column()
                .w_full()
                .min_h(px(0.))
                .gap_0()
                .child(
                    div()
                        .flex_shrink_0()
                        .px_6()
                        .pt_5()
                        .pb_3()
                        .border_b_1()
                        .border_color(tokens.flyout_border)
                        .child(
                            super::style::dialog_title(confirm.title.clone())
                                .id(SharedString::from(format!("{}-title", confirm.id)))
                                .role(Role::Heading)
                                .aria_label(confirm.title.clone()),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id(SharedString::from(format!("{}-scroll", confirm.id)))
                                .w_full()
                                .flex_1()
                                .min_h(px(0.))
                                .overflow_y_scroll()
                                .track_scroll(&self.confirm_scroll)
                                .px_6()
                                .py_4()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("{}-body", confirm.id)))
                                        .test_support()
                                        .role(Role::Label)
                                        .aria_label(confirm.body.clone())
                                        .aria_value(confirm.body.clone())
                                        .whitespace_normal()
                                        .text_size(px(super::style::TEXT_BODY))
                                        .line_height(super::style::reading_line_height())
                                        .text_color(cx.theme().foreground)
                                        .child(confirm.body.clone()),
                                ),
                        )
                        .child(super::scrollbar::Scrollbar::vertical(
                            SharedString::from(format!("{}-scrollbar", confirm.id)),
                            &self.confirm_scroll,
                        )),
                )
                .child(
                    super::style::row()
                        .flex_shrink_0()
                        .justify_end()
                        .px_6()
                        .py_4()
                        .gap_2()
                        .border_t_1()
                        .border_color(tokens.flyout_border)
                        .child(
                            super::style::button(confirm.cancel_id)
                                .track_focus(&self.confirm_cancel_focus)
                                .accessibility_id(confirm.cancel_id)
                                .label(confirm.cancel_label.clone())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_confirm(window, cx);
                                })),
                        )
                        .child(
                            super::style::button(confirm.confirm_id)
                                .accessibility_id(confirm.confirm_id)
                                .when(confirm.destructive, |button| button.danger())
                                .when(!confirm.destructive, |button| button.primary())
                                .label(confirm.confirm_label.clone())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let run = on_confirm.clone();
                                    this.close_confirm(window, cx);
                                    run(window, cx);
                                })),
                        ),
                )
                .into_any_element();
            let frame = DialogFrame::new(confirm.id, (460., None), enter, inner, window).render(cx);
            let container = div()
                .id("modal-confirm-host")
                .test_support()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .role(Role::AlertDialog)
                .aria_label(confirm.title)
                .aria_description(confirm.body)
                .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
                .child(frame)
                .focus_trap("modal-confirm-trap", &self.confirm_focus);
            self.attach_escape_handlers(container, self.confirm_focus.clone(), cx)
        });

        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("modal-host-layer")
                    .w(viewport.width)
                    .h(viewport.height)
                    .relative()
                    .child(scrim)
                    .children(primary_layer)
                    .children(confirm_layer),
            ),
        )
        .with_priority(10)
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
        AppContext, Bounds, TestAppContext, WindowBounds, WindowOptions, size, test::TestWindowExt,
    };
    use std::cell::Cell;

    #[test]
    fn fixed_dim_lasts_until_the_last_panel_is_removed() {
        let state = ScrimState::default();
        let shown = Instant::now();
        let end = shown + Duration::from_secs(1);
        assert_eq!(state.sample(shown, false), (0., false));
        assert!(state.show(shown));
        assert_eq!(state.sample(shown, false), (1., false));
        state.start_exit(end);
        for ms in [0, 50, 99] {
            assert_eq!(
                state.sample(end + Duration::from_millis(ms), false),
                (1., false)
            );
        }
        state.remove_panel(end + Duration::from_millis(100), false);
        assert_eq!(
            state.sample(end + Duration::from_millis(100), false),
            (0., false)
        );
    }

    #[test]
    fn animated_scrim_finishes_its_fade_after_the_panel_is_gone() {
        let state = ScrimState::default();
        let shown = Instant::now();
        assert!(state.show(shown));
        let halfway = Duration::from_micros(83_500);
        assert_eq!(state.sample(shown + halfway, true), (0.5, true));
        let closing = shown + Duration::from_secs(1);
        assert_eq!(state.sample(closing, true), (1., false));
        state.start_exit(closing);
        assert_eq!(state.sample(closing + halfway, true), (0.5, true));
        state.remove_panel(closing + Duration::from_millis(100), false);
        let (tail, moving) = state.sample(closing + Duration::from_millis(100), true);
        assert!(moving && tail > 0. && tail < 0.5);
        assert_eq!(
            state.sample(closing + Duration::from_millis(167), true),
            (0., false)
        );
    }

    #[test]
    fn replacing_a_closing_panel_preserves_the_dim_in_both_directions() {
        let state = ScrimState::default();
        let opened = Instant::now();
        state.show(opened);
        let close = opened + Duration::from_secs(1);
        state.start_exit(close);
        let replace = close + Duration::from_micros(41_750);
        assert!(state.show(replace));
        assert_eq!(state.sample(replace, true), (0.75, true));
        assert!(!state.show(replace));
        state.remove_panel(replace, true);
        assert_eq!(state.sample(replace, true), (0., false));
    }

    #[test]
    fn a_reversed_scrim_fade_resumes_from_the_visible_level() {
        let state = ScrimState::default();
        let start = Instant::now();
        let quarter = Duration::from_micros(41_750);
        state.show(start);
        let closing = start + quarter * 2;
        assert_eq!(state.sample(closing, true), (0.5, true));
        state.start_exit(closing);
        assert_eq!(state.sample(closing, true), (0.5, true));
        let reopening = closing + quarter;
        state.remove_panel(reopening, false);
        assert!(state.show(reopening));
        assert_eq!(state.sample(reopening, true), (0.25, true));
        assert!(!state.show(reopening + quarter));
        assert_eq!(state.sample(reopening + quarter, true), (0.5, true));
        assert_eq!(state.sample(reopening + quarter * 3, true), (1., false));
    }

    struct ModalHarness {
        session: Entity<Session>,
        editors: Entity<crate::ui::editors::EditorRegistry>,
        host: Entity<ModalHost>,
        trigger_focus: FocusHandle,
    }

    impl Render for ModalHarness {
        fn render(&mut self, _: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(
                    crate::ui::style::button("open-trigger")
                        .track_focus(&self.trigger_focus)
                        .accessibility_id("open-trigger")
                        .label("Open")
                        .on_click(|_, _, _| {}),
                )
                .child(self.host.clone())
        }
    }

    fn setup_modal_harness(
        cx: &mut TestAppContext,
    ) -> (
        gpui_kit::AnyWindowHandle,
        Entity<ModalHarness>,
        tempfile::TempDir,
    ) {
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

        let (window, view) = cx.update(|app| {
            gpui_kit::init(app);
            crate::ui::style::init(app);
            app.set_reduce_motion(false);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1200.), px(800.)),
                    })),
                    ..Default::default()
                },
                app,
                |window, app| {
                    app.new(|cx| {
                        let session = cx.new(|cx| Session::new(backend.clone(), cx));
                        let editors = cx
                            .new(|cx| crate::ui::editors::EditorRegistry::new(backend.clone(), cx));
                        let host = cx.new(|cx| ModalHost::new(session.clone(), window, cx));
                        let trigger_focus = cx.focus_handle();
                        trigger_focus.focus(window, cx);
                        ModalHarness {
                            session,
                            editors,
                            host,
                            trigger_focus,
                        }
                    })
                },
            )
            .unwrap()
        });
        (window, view, root)
    }

    #[gpui_kit::test]
    fn modal_host_stacks_confirm_restores_focus_and_enforces_close_guard(cx: &mut TestAppContext) {
        let (window, view, _root) = setup_modal_harness(cx);
        let confirmed = Rc::new(Cell::new(0usize));
        let guard_allow = Rc::new(Cell::new(false));
        let after_calls = Rc::new(Cell::new(0usize));

        cx.update_window(window, |_, window, app| {
            window.render_frame(app);
            let (session, editors, host, trigger_focus) = {
                let h = view.read(app);
                (
                    h.session.clone(),
                    h.editors.clone(),
                    h.host.clone(),
                    h.trigger_focus.clone(),
                )
            };
            assert!(trigger_focus.is_focused(window));
            assert!(!session.read(app).modal_open);

            let card_form = app.new(|cx| {
                crate::ui::cards::CardForm::new(
                    "missing".into(),
                    session.clone(),
                    editors,
                    window,
                    cx,
                )
            });
            host.update(app, |host, cx| {
                host.open_primary(ActiveModal::CardEditor(card_form), window, cx);
                let allow = guard_allow.clone();
                host.set_close_guard(move |_, _| allow.get());
            });
            assert!(session.read(app).modal_open);
            window.render_frame(app);
            assert!(window.try_find("card-form").is_some());

            // Verify every quad of the primary modal card is 100% opaque.
            let tokens = crate::ui::style::surfaces(app);
            let card_quad = window
                .painted_quads()
                .into_iter()
                .find(|q| q.background.as_solid() == Some(tokens.flyout))
                .expect("opaque modal card quad painted");
            assert_eq!(card_quad.background.as_solid().unwrap().a, 1.0);

            // Stack a ConfirmModal on top of the primary modal.
            let confirmed_flag = confirmed.clone();
            session.update(app, |s, cx| {
                s.open_confirm(
                    ConfirmModal {
                        id: "test-confirm",
                        title: "Confirm action".into(),
                        body: "Proceed with test?".into(),
                        confirm_id: "test-confirm-ok",
                        confirm_label: "OK".into(),
                        cancel_id: "test-confirm-cancel",
                        cancel_label: "Cancel".into(),
                        destructive: true,
                        on_confirm: Rc::new(move |_, _| {
                            confirmed_flag.set(confirmed_flag.get() + 1);
                        }),
                    },
                    cx,
                );
            });
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(window, |_, window, app| {
            window.render_frame(app);
            assert!(window.try_find("test-confirm-ok").is_some());
            assert!(window.try_find("card-form").is_some());

            // First Escape dismisses only ConfirmModal, keeping primary modal open.
            window.press("escape", app);
            window.render_frame(app);
            assert!(window.try_find("test-confirm-ok").is_none());
            assert!(window.try_find("card-form").is_some());
            assert!(view.read(app).session.read(app).modal_open);
            assert_eq!(confirmed.get(), 0);

            // Refusing close_guard blocks primary modal Escape and discards close_then.
            let after = after_calls.clone();
            assert!(close_then(window, app, move |_| {
                after.set(after.get() + 1);
            }));
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(window, |_, window, app| {
            window.render_frame(app);
            assert!(view.read(app).host.read(app).is_open());
            assert_eq!(after_calls.get(), 0);

            // Allow close_guard and close via close_then.
            guard_allow.set(true);
            let after = after_calls.clone();
            assert!(close_then(window, app, move |_| {
                after.set(after.get() + 1);
            }));
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(window, |_, window, app| {
            window.render_frame(app);
            assert!(!view.read(app).host.read(app).is_open());
            assert!(!view.read(app).session.read(app).modal_open);
            assert_eq!(after_calls.get(), 1);
            assert!(view.read(app).trigger_focus.is_focused(window));
        })
        .unwrap();
    }
}
