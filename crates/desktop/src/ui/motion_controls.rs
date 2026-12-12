// SPDX-License-Identifier: GPL-3.0-or-later
//! Presentation around Kit's single interactive button. Surface colors
//! transition smoothly on hover and press without scaling button geometry;
//! Kit continues to own focus, input, naming and activation.
use super::motion;
use gpui_kit::base::motion::{Interpolate, transition};
use gpui_kit::base::{Disableable, Selectable};
use gpui_kit::component::{
    ActiveTheme, FocusableExt as _, Icon, Sizable, Size,
    button::{
        Button as KitButton, ButtonCustomVariant, ButtonRounded, ButtonVariant, ButtonVariants,
    },
};
use gpui_kit::{prelude::*, *};

#[derive(Default)]
struct Interaction {
    hovered: bool,
    pressed: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct SurfaceColor(Background);
impl Interpolate for SurfaceColor {
    fn interpolate(&self, target: &Self, progress: f32) -> Self {
        match (self.0.as_solid(), target.0.as_solid()) {
            (Some(from), Some(to)) => Self(from.interpolate(&to, progress).into()),
            // Pattern/gradient fills remain caller owned. They have no public
            // interpolation interface, so preserve their exact paint value.
            _ => {
                if progress < 0.5 {
                    *self
                } else {
                    *target
                }
            }
        }
    }
}

#[derive(gpui_kit::IntoElement)]
pub(crate) struct Button {
    inner: KitButton,
    id: ElementId,
    variant: ButtonVariant,
    disabled: bool,
    loading: bool,
    selected: bool,
    open: bool,
    radius: Pixels,
    surface: Option<[Hsla; 3]>,
    hover_border: Option<Hsla>,
    motion_id: Option<ElementId>,
}
impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            inner: KitButton::new(id.clone()),
            id,
            variant: ButtonVariant::Default,
            disabled: false,
            loading: false,
            selected: false,
            open: false,
            radius: px(6.),
            surface: None,
            hover_border: None,
            motion_id: None,
        }
    }
    pub fn label(mut self, value: impl Into<SharedString>) -> Self {
        self.inner = self.inner.label(value);
        self
    }
    pub fn accessibility_id(mut self, value: impl Into<SharedString>) -> Self {
        self.inner = self.inner.accessibility_id(value);
        self
    }
    pub fn accessibility_label(mut self, value: impl Into<SharedString>) -> Self {
        self.inner = self.inner.accessibility_label(value);
        self
    }
    pub fn aria_expanded(mut self, expanded: bool) -> Self {
        self.inner = self.inner.aria_expanded(expanded);
        self
    }
    pub fn icon(mut self, value: impl Into<Icon>) -> Self {
        self.inner = self.inner.icon(value.into());
        self
    }
    pub fn tooltip(mut self, value: impl Into<SharedString>) -> Self {
        self.inner = self.inner.tooltip(value);
        self
    }

    pub fn track_focus(mut self, value: &FocusHandle) -> Self {
        self.inner = self.inner.track_focus(value);
        self
    }
    pub fn focus_ring(mut self, visible: bool) -> Self {
        self.inner = self.inner.focus_ring(visible);
        self
    }
    pub fn toggled(mut self, value: bool) -> Self {
        self.inner = self.inner.toggled(value);
        self
    }
    #[cfg(test)]
    pub fn role(mut self, value: impl Into<gpui_kit::base::RoleOverride>) -> Self {
        self.inner = self.inner.role(value);
        self
    }

    pub fn loading(mut self, value: bool) -> Self {
        self.loading = value;
        self.inner = self.inner.loading(value);
        self
    }

    pub fn rounded(mut self, value: impl Into<ButtonRounded>) -> Self {
        let value = value.into();
        self.radius = match value {
            ButtonRounded::None => px(0.),
            ButtonRounded::Small => px(3.),
            ButtonRounded::Large => px(12.),
            ButtonRounded::Size(value) => value,
            ButtonRounded::Medium => px(6.),
        };
        self.inner = self.inner.rounded(value);
        self
    }
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.inner = self.inner.on_click(handler);
        self
    }
    /// Explicit colors for app-owned compound rows, whose custom Kit palette is opaque.
    pub fn surface_colors(mut self, normal: Hsla, hover: Hsla, active: Hsla) -> Self {
        self.surface = Some([normal, hover, active]);
        self
    }
    pub fn hover_border_color(mut self, color: Hsla) -> Self {
        self.hover_border = Some(color);
        self
    }
    pub fn motion_identity(mut self, id: impl Into<ElementId>) -> Self {
        self.motion_id = Some(id.into());
        self
    }
}
impl Styled for Button {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.style()
    }
}
impl InteractiveElement for Button {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.inner.interactivity()
    }
}
impl ParentElement for Button {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(elements);
    }
}
impl Disableable for Button {
    fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self.inner = self.inner.disabled(value);
        self
    }
}
impl Selectable for Button {
    fn selected(mut self, value: bool) -> Self {
        self.selected = value;
        self.inner = self.inner.selected(value);
        self
    }
    fn is_selected(&self) -> bool {
        self.selected
    }
    fn open(mut self, value: bool) -> Self {
        self.open = value;
        self.inner = self.inner.open(value);
        self
    }
    fn is_open(&self) -> bool {
        self.open
    }
}
impl Sizable for Button {
    fn with_size(mut self, value: impl Into<Size>) -> Self {
        self.inner = self.inner.with_size(value);
        self
    }
}
impl ButtonVariants for Button {
    fn with_variant(mut self, value: ButtonVariant) -> Self {
        self.variant = value;
        self.inner = self.inner.with_variant(value);
        self
    }
}
impl gpui_kit::component::menu::DropdownMenu for Button {}

impl RenderOnce for Button {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let motion_id = self.motion_id.as_ref().unwrap_or(&self.id).clone();
        let state = window.use_keyed_state((motion_id.clone(), "interaction"), cx, |_, _| {
            Interaction::default()
        });
        let inert = self.disabled || self.loading;
        if inert {
            state.update(cx, |state, _| {
                state.hovered = false;
                state.pressed = false;
            });
        }
        let hovered = state.read(cx).hovered;
        let pressed = state.read(cx).pressed;
        let theme = cx.theme().clone();
        let style = self.inner.style().clone();
        let explicit_background = style.background.as_ref().and_then(Fill::color);
        let (normal, hover, active, foreground, border) = match self.variant {
            ButtonVariant::Primary => (
                theme.button_primary,
                theme.button_primary_hover,
                theme.button_primary_active,
                theme.button_primary_foreground,
                theme.primary,
            ),
            ButtonVariant::Secondary => (
                theme.secondary,
                theme.secondary_hover,
                theme.secondary_active,
                theme.secondary_foreground,
                theme.border,
            ),
            ButtonVariant::Danger => (
                theme.button_danger,
                theme.button_danger_hover,
                theme.button_danger_active,
                theme.button_danger_foreground,
                theme.button_danger,
            ),
            ButtonVariant::Warning => (
                theme.button_warning,
                theme.button_warning_hover,
                theme.button_warning_active,
                theme.button_warning_foreground,
                theme.button_warning,
            ),
            ButtonVariant::Ghost | ButtonVariant::Text | ButtonVariant::Link => (
                theme.transparent,
                theme.secondary,
                theme.accent,
                theme.foreground,
                theme.transparent,
            ),
            _ => (
                theme.button,
                theme.button_hover,
                theme.button_active,
                theme.button_foreground,
                theme.input,
            ),
        };
        let [normal, hover, active] = self.surface.unwrap_or([normal, hover, active]);
        let normal = explicit_background.unwrap_or_else(|| normal.into());
        let target = if self.disabled {
            normal.opacity(0.5)
        } else if self.selected || self.open {
            explicit_background.unwrap_or_else(|| active.into())
        } else if pressed {
            active.into()
        } else if hovered {
            hover.into()
        } else {
            normal
        };
        let duration = if !window.is_visible() {
            std::time::Duration::ZERO
        } else if pressed {
            motion::PRESS
        } else if hovered || self.selected || self.open {
            motion::CONTROL_HOVER
        } else {
            motion::CONTROL_RELEASE
        };
        let background = transition(
            (motion_id.clone(), "surface-color"),
            SurfaceColor(target),
            motion::enter(duration),
            window,
            cx,
        )
        .0;
        let base_border = style.border_color.unwrap_or(border);
        let target_border = if self.disabled {
            base_border.opacity(0.5)
        } else if pressed {
            self.hover_border.unwrap_or_else(|| {
                if base_border == theme.transparent {
                    base_border
                } else {
                    theme.primary.opacity(0.6)
                }
            })
        } else if hovered {
            self.hover_border.unwrap_or_else(|| {
                if base_border == theme.transparent {
                    base_border
                } else {
                    theme.primary.opacity(0.42)
                }
            })
        } else {
            base_border
        };
        let border_color = motion::color(
            ElementId::NamedChild(motion_id.into(), "border-color".into()),
            target_border,
            duration,
            window,
            cx,
        );
        // The surface paints the original border while the layout widths remain
        // on the Kit root, preserving its exact content and focus geometry.
        let border_widths = style.border_widths.clone();
        self.inner.style().background = None;
        self.inner.style().border_color = Some(theme.transparent);
        let flat = ButtonCustomVariant::new(cx)
            .color(theme.transparent)
            .hover(theme.transparent)
            .active(theme.transparent)
            .foreground(foreground);
        let hover_state = state.clone();
        let press_state = state.clone();
        let release_state = state.clone();
        let outside_state = state.clone();
        let key_press_state = state.clone();
        let key_release_state = state.clone();
        let observer = (!inert).then(|| {
            div()
                .id(ElementId::NamedChild(
                    self.id.clone().into(),
                    "hover-observer".into(),
                ))
                .size_full()
                .on_hover(move |hovered, window, cx| {
                    hover_state.update(cx, |state, _| {
                        state.hovered = *hovered;
                    });
                    window.refresh();
                })
                .into_any_element()
        });
        if self.variant == ButtonVariant::Default {
            let widths = &mut self.inner.style().border_widths;
            widths.top.get_or_insert(px(1.).into());
            widths.right.get_or_insert(px(1.).into());
            widths.bottom.get_or_insert(px(1.).into());
            widths.left.get_or_insert(px(1.).into());
        }
        let child = self
            .inner
            .custom(flat)
            .disabled(inert)
            .relative()
            .bg(theme.transparent)
            .border_color(theme.transparent)
            .when(!inert, |this| {
                this.capture_any_mouse_down(move |event, window, cx| {
                    if event.button != MouseButton::Left {
                        return;
                    }
                    press_state.update(cx, |state, _| {
                        state.pressed = true;
                    });
                    window.refresh();
                })
                .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                    release_state.update(cx, |state, _| {
                        state.pressed = false;
                    });
                    window.refresh();
                })
                .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                    outside_state.update(cx, |state, _| {
                        state.pressed = false;
                        state.hovered = false;
                    });
                    window.refresh();
                })
                .on_key_down(move |event, window, cx| {
                    if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        key_press_state.update(cx, |state, _| {
                            state.pressed = true;
                        });
                        window.refresh();
                    }
                })
                .on_key_up(move |event, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        key_release_state.update(cx, |state, _| {
                            state.pressed = false;
                        });
                        window.refresh();
                    }
                })
            })
            .into_any_element();
        let opacity = style.opacity.unwrap_or(1.);
        let is_ghost = matches!(
            self.variant,
            ButtonVariant::Ghost | ButtonVariant::Text | ButtonVariant::Link
        );
        let control_edge = if !self.disabled && !is_ghost && self.surface.is_none() {
            let rim = if matches!(
                self.variant,
                ButtonVariant::Primary | ButtonVariant::Danger | ButtonVariant::Warning
            ) {
                let solid_normal = normal.as_solid().unwrap_or(theme.button);
                let overlay = if theme.mode.is_dark() {
                    gpui_kit::white().opacity(0.14)
                } else {
                    gpui_kit::black().opacity(0.18)
                };
                Hsla {
                    a: 1.,
                    ..solid_normal.blend(overlay)
                }
            } else {
                super::style::surfaces(cx).control_edge
            };
            Some((rim.opacity(opacity), theme.mode.is_dark()))
        } else {
            None
        };
        Surface {
            child,
            observer,
            background: background.opacity(opacity),
            border: border_color.opacity(opacity),
            control_edge,
            radius: self.radius,
            border_widths,
            default_border: self.variant == ButtonVariant::Default,
            hidden: style.visibility == Some(Visibility::Hidden),
        }
    }
}

/// Layout-transparent decoration: it delegates the child's layout and prepaint,
/// and therefore never moves its hitbox or accessible bounds.
struct Surface {
    child: AnyElement,
    observer: Option<AnyElement>,
    background: Background,
    border: Hsla,
    control_edge: Option<(Hsla, bool)>,
    radius: Pixels,
    border_widths: gpui_kit::EdgesRefinement<gpui_kit::AbsoluteLength>,
    default_border: bool,
    hidden: bool,
}
impl Element for Surface {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(observer) = self.observer.take() {
            let mut observer = div()
                .w(bounds.size.width)
                .h(bounds.size.height)
                .child(observer)
                .into_any_element();
            observer.layout_as_root(
                size(
                    AvailableSpace::Definite(bounds.size.width),
                    AvailableSpace::Definite(bounds.size.height),
                ),
                window,
                cx,
            );
            observer.prepaint_at(bounds.origin, window, cx);
            self.observer = Some(observer);
        }
        self.child.prepaint(window, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.hidden {
            return;
        }
        if let Some(observer) = &mut self.observer {
            observer.paint(window, cx);
        }
        let rem_size = window.rem_size();
        let edge = |value: Option<AbsoluteLength>| match value {
            Some(value) => value.to_pixels(rem_size),
            _ => {
                if self.default_border {
                    px(1.)
                } else {
                    px(0.)
                }
            }
        };
        window.paint_quad(
            fill(bounds, self.background)
                .corner_radii(self.radius)
                .border_widths(Edges {
                    top: edge(self.border_widths.top),
                    right: edge(self.border_widths.right),
                    bottom: edge(self.border_widths.bottom),
                    left: edge(self.border_widths.left),
                })
                .border_color(self.border),
        );
        if let Some((edge_color, dark_rim)) = self.control_edge
            && bounds.size.width > self.radius * 2.
            && bounds.size.height > px(4.)
        {
            let inset = (self.radius * 0.5).max(px(1.));
            let y = if dark_rim {
                bounds.top()
            } else {
                bounds.bottom() - px(1.)
            };
            let rim = Bounds::new(
                point(bounds.left() + inset, y),
                size(bounds.size.width - inset * 2., px(1.)),
            );
            window.paint_quad(fill(rim, edge_color));
        }
        self.child.paint(window, cx);
    }
}

/// Determinate decoration only: callers keep semantic values and live labels direct.
pub(crate) fn progress(
    id: impl Into<ElementId>,
    value: f32,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    transition(
        (id.into(), "progress-fill"),
        value.clamp(0., 1.),
        motion::enter(motion::PROGRESS),
        window,
        cx,
    )
}

/// Reveal opaque content inside its current scroll viewport without changing
/// intrinsic layout or scroll extent. Current semantics remain independently
/// controlled by the caller, even while the visual mask is still empty.
pub(crate) fn reveal_vertical(child: impl IntoElement, progress: f32) -> impl IntoElement {
    VerticalReveal {
        child: child.into_any_element(),
        progress: progress.clamp(0., 1.),
    }
}

/// Height-only unroll/rollup mask for popovers, menus, and dropdown lists:
/// 167 ms entering easing on open, 83 ms linear on close, zero alpha fade.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn unroll_vertical(
    id: impl Into<ElementId>,
    open: bool,
    child: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (duration, easing) = if open {
        (motion::UNROLL_OPEN, motion::entering_easing())
    } else {
        (motion::UNROLL_CLOSE, motion::linear_easing())
    };
    let progress = motion::reveal(
        ElementId::NamedChild(id.into().into(), "unroll-vertical".into()),
        open,
        duration,
        easing,
        window,
        cx,
    );
    if progress <= 0. {
        return div().into_any_element();
    }
    if progress >= 1. {
        return child.into_any_element();
    }
    reveal_vertical(child, progress).into_any_element()
}

struct VerticalReveal {
    child: AnyElement,
    progress: f32,
}
impl Element for VerticalReveal {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.progress >= 1. {
            self.child.paint(window, cx);
            return;
        }
        // A long answer can be thousands of pixels tall. Expand over the
        // visible viewport, including after scrolling, rather than that full
        // intrinsic height; otherwise it would appear almost immediately.
        let visible = bounds.intersect(&window.content_mask().bounds);
        let mask_bounds = Bounds::from_corners(
            visible.origin,
            point(
                visible.right(),
                visible.top() + visible.size.height * self.progress,
            ),
        );
        let mask = ContentMask {
            bounds: mask_bounds,
        };
        window.with_content_mask(Some(mask), |window| self.child.paint(window, cx));
    }
}

/// Subtle opaque upward settle inside an overflow-clipped mask, matching
/// Surtitle's non-composited-opacity avoidance policy.
pub(crate) fn entrance_lift(child: impl IntoElement, progress: f32, offset_px: f32) -> AnyElement {
    let progress = progress.clamp(0., 1.);
    if progress >= 1. {
        return child.into_any_element();
    }
    reveal_vertical(
        div()
            .relative()
            .top(px(offset_px * (1. - progress)))
            .child(child),
        progress,
    )
    .into_any_element()
}

/// Bidirectional height-animated disclosure. Pass `Some(child)` when open and
/// `None` when closed: interactive content stays mounted and prepainted at its
/// real coordinates while opening, clips opaquely during paint, and unmounts
/// immediately while smoothly shrinking its last measured height on collapse.
pub(crate) fn collapsible_reveal(
    id: impl Into<ElementId>,
    content: Option<AnyElement>,
    settle: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let open = content.is_some();
    let id = id.into();
    let height_state = window.use_keyed_state(
        ElementId::NamedChild(id.clone().into(), "collapsible-height".into()),
        cx,
        |_, _| std::rc::Rc::new(std::cell::Cell::new(0f32)),
    );
    let recorded = height_state.read(cx).clone();
    let duration = if settle {
        std::time::Duration::ZERO
    } else if open {
        motion::DISCLOSE_ENTER
    } else {
        motion::DISCLOSE_EXIT
    };
    let progress = motion::reveal(
        ElementId::NamedChild(id.into(), "collapsible-reveal".into()),
        open,
        duration,
        motion::resizing_easing(),
        window,
        cx,
    );
    let Some(child) = content else {
        let last_height = recorded.get();
        if progress <= 0. || last_height <= 0. {
            return None;
        }
        return Some(
            div()
                .w_full()
                .flex_shrink_0()
                .h(px(last_height * progress))
                .into_any_element(),
        );
    };
    if progress >= 1. {
        return Some(HeightProbe { child, recorded }.into_any_element());
    }
    let known = recorded.get();
    let probed = HeightProbe { child, recorded };
    let positioned = div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .child(probed)
        .into_any_element();
    Some(
        CollapsibleClip {
            outer: div()
                .relative()
                .w_full()
                .flex_shrink_0()
                .h(px(known * progress))
                .child(positioned)
                .into_any_element(),
        }
        .into_any_element(),
    )
}

struct HeightProbe {
    child: AnyElement,
    recorded: std::rc::Rc<std::cell::Cell<f32>>,
}
impl Element for HeightProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let height = f32::from(bounds.size.height);
        if height.is_finite() && height > 0. {
            self.recorded.set(height);
        }
        self.child.prepaint(window, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

struct CollapsibleClip {
    outer: AnyElement,
}
impl Element for CollapsibleClip {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.outer.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.outer.prepaint(window, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let visible = bounds.intersect(&window.content_mask().bounds);
        let mask = ContentMask { bounds: visible };
        window.with_content_mask(Some(mask), |window| self.outer.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::unroll_vertical;
    use gpui_kit::base::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Context, Render, TestAppContext, Window, div, hsla, prelude::*, px,
    };
    use std::time::Duration;

    struct UnrollFixture {
        open: bool,
    }

    impl Render for UnrollFixture {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let marker = hsla(0.45, 0.7, 0.45, 1.0);
            div().size_full().child(unroll_vertical(
                "test-unroll",
                self.open,
                div().w(px(200.)).h(px(100.)).bg(marker),
                window,
                cx,
            ))
        }
    }

    #[gpui_kit::test]
    fn unroll_vertical_clips_height_opaquely_and_settles_with_zero_frames(cx: &mut TestAppContext) {
        cx.update(|app| {
            gpui_kit::init(app);
            crate::ui::style::init(app);
            app.set_reduce_motion(false);
        });
        let view = cx.new(|_| UnrollFixture { open: false });
        let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
        let marker = hsla(0.45, 0.7, 0.45, 1.0);
        visual.update(|window, app| {
            window.render_frame(app);
            assert!(
                !window
                    .painted_quads()
                    .iter()
                    .any(|quad| quad.background.as_solid() == Some(marker))
            );
            assert_eq!(window.simulate_next_frame(app), 0);
            view.update(app, |this, cx| {
                this.open = true;
                cx.notify();
            });
            window.render_frame(app);
        });
        visual.executor().advance_clock(Duration::from_millis(80));
        visual.update(|window, app| {
            window.render_frame(app);
            let scale = window.scale_factor();
            let quad = window
                .painted_quads()
                .into_iter()
                .find(|q| q.background.as_solid() == Some(marker))
                .expect("unroll child painted mid-open");
            assert_eq!(quad.background.as_solid().unwrap().a, 1.0);
            let mask_h = quad.content_mask.bounds.size.height.0 / scale;
            assert!(mask_h > 0. && mask_h < 100., "clipped mid-unroll: {mask_h}");
        });
        visual.executor().advance_clock(Duration::from_millis(120));
        visual.update(|window, app| {
            window.simulate_next_frame(app);
            window.render_frame(app);
            assert_eq!(window.simulate_next_frame(app), 0);
        });
        // Reduce-motion bypasses animation immediately.
        visual.update(|window, app| {
            app.set_reduce_motion(true);
            view.update(app, |this, cx| {
                this.open = false;
                cx.notify();
            });
            window.render_frame(app);
            assert!(
                !window
                    .painted_quads()
                    .iter()
                    .any(|quad| quad.background.as_solid() == Some(marker))
            );
            assert_eq!(window.simulate_next_frame(app), 0);
        });
    }
}
