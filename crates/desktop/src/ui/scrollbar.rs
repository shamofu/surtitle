// SPDX-License-Identifier: GPL-3.0-or-later
//! Shared overlay scrollbars: a 10 px transparent track with a 4 px rounded
//! thumb (3 px rest inset) that widens to 6 px (2 px inset) on hover or drag.
//! Supports both [`ScrollHandle`] and [`gpui_kit::ListState`].
#![allow(dead_code)]

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Axis, Bounds, CursorStyle, DispatchPhase, Element, ElementId, EntityId, GlobalElementId,
    Hitbox, HitboxBehavior, InspectorElementId, LayoutId, ListState, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Position, ScrollHandle, Style, Task,
    TouchDragEvent, TouchPhase, Window, fill, point, px, size,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// Overlay track thickness (`10px`).
pub(crate) const TRACK_SIZE: f32 = 10.;
/// Minimum thumb length (`17px` matching platform scrollbar thickness).
pub(crate) const MIN_THUMB: f32 = 17.;
/// Page-step fraction of visible extent (`0.875`).
pub(crate) const PAGE_FRACTION: f32 = 0.875;
/// Initial delay before repeating a held track press.
pub(crate) const REPEAT_DELAY: Duration = Duration::from_millis(250);
/// Repeat interval while holding a track press.
pub(crate) const REPEAT_INTERVAL: Duration = Duration::from_millis(50);

const REST_INSET: f32 = 3.;
const ACTIVE_INSET: f32 = 2.;

#[derive(Clone)]
enum ScrollTarget {
    Handle(ScrollHandle),
    List(ListState),
}

impl ScrollTarget {
    fn viewport(&self) -> Bounds<Pixels> {
        match self {
            Self::Handle(handle) => handle.bounds(),
            Self::List(list) => list.viewport_bounds(),
        }
    }

    fn max_offset(&self) -> Point<Pixels> {
        match self {
            Self::Handle(handle) => handle.max_offset(),
            Self::List(list) => list.max_offset_for_scrollbar(),
        }
    }

    fn offset(&self) -> Point<Pixels> {
        match self {
            Self::Handle(handle) => handle.offset(),
            Self::List(list) => list.scroll_px_offset_for_scrollbar(),
        }
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        match self {
            Self::Handle(handle) => handle.set_offset(offset),
            Self::List(list) => list.set_offset_from_scrollbar(offset),
        }
    }

    fn start_drag(&self) {
        if let Self::List(list) = self {
            list.scrollbar_drag_started();
        }
    }

    fn end_drag(&self) {
        if let Self::List(list) = self {
            list.scrollbar_drag_ended();
        }
    }
}

#[derive(Default)]
struct BarState {
    hovered: bool,
    grab: Option<Pixels>,
    touch_start: Option<Point<Pixels>>,
    press: Option<(Point<Pixels>, Task<()>)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Geometry {
    axis: Axis,
    track: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    visible: Pixels,
    max: Pixels,
}

impl Geometry {
    fn along(&self, point: Point<Pixels>) -> Pixels {
        match self.axis {
            Axis::Vertical => point.y,
            Axis::Horizontal => point.x,
        }
    }

    fn start(&self, bounds: Bounds<Pixels>) -> Pixels {
        self.along(bounds.origin)
    }

    fn length(&self, bounds: Bounds<Pixels>) -> Pixels {
        match self.axis {
            Axis::Vertical => bounds.size.height,
            Axis::Horizontal => bounds.size.width,
        }
    }

    /// Positive scroll offset along `self.axis` corresponding to `thumb_start`.
    fn offset_for_thumb(&self, thumb_start: Pixels) -> Pixels {
        let travel = self.length(self.track) - self.length(self.thumb);
        if travel <= px(0.) {
            return px(0.);
        }
        ((thumb_start - self.start(self.track)) / travel * self.max).clamp(px(0.), self.max)
    }
}

fn compute_geometry(
    axis: Axis,
    viewport: Bounds<Pixels>,
    max_offset: Point<Pixels>,
    offset: Point<Pixels>,
    margin: (Pixels, Pixels),
    border: Pixels,
) -> Option<Geometry> {
    let (length, max, positive_offset) = match axis {
        Axis::Vertical => (viewport.size.height, max_offset.y, -offset.y),
        Axis::Horizontal => (viewport.size.width, max_offset.x, -offset.x),
    };
    if max < px(0.5) || length <= px(0.) {
        return None;
    }
    let visible = (length - border * 2.).max(px(0.));
    let track = match axis {
        Axis::Vertical => Bounds::new(
            point(
                viewport.right() - border - px(TRACK_SIZE),
                viewport.top() + border + margin.0,
            ),
            size(px(TRACK_SIZE), (visible - margin.0 - margin.1).max(px(0.))),
        ),
        Axis::Horizontal => Bounds::new(
            point(
                viewport.left() + border + margin.0,
                viewport.bottom() - border - px(TRACK_SIZE),
            ),
            size((visible - margin.0 - margin.1).max(px(0.)), px(TRACK_SIZE)),
        ),
    };
    let track_length = f32::from(match axis {
        Axis::Vertical => track.size.height,
        Axis::Horizontal => track.size.width,
    })
    .floor();
    if track_length <= 0. {
        return None;
    }
    let total = f32::from(visible + max);
    if total <= 0. {
        return None;
    }
    let thumb_length = (f32::from(visible) / total * track_length)
        .round()
        .max(MIN_THUMB)
        .min(track_length);
    let position = (f32::from(positive_offset.clamp(px(0.), max)) * (track_length - thumb_length)
        / f32::from(max))
    .max(0.);
    let position = if position > 0. && position < 1. {
        1.
    } else {
        position.trunc()
    };
    let thumb = match axis {
        Axis::Vertical => Bounds::new(
            point(track.left(), track.top() + px(position)),
            size(px(TRACK_SIZE), px(thumb_length)),
        ),
        Axis::Horizontal => Bounds::new(
            point(track.left() + px(position), track.top()),
            size(px(thumb_length), px(TRACK_SIZE)),
        ),
    };
    Some(Geometry {
        axis,
        track,
        thumb,
        visible,
        max,
    })
}

fn page_step_offset(
    geometry: Geometry,
    current_along: Pixels,
    pointer: Point<Pixels>,
) -> Option<Pixels> {
    let travel = geometry.length(geometry.track) - geometry.length(geometry.thumb);
    let thumb_start = geometry.start(geometry.track)
        + if geometry.max > px(0.) {
            travel * (current_along / geometry.max).clamp(0., 1.)
        } else {
            px(0.)
        };
    let thumb_end = thumb_start + geometry.length(geometry.thumb);
    let at = geometry.along(pointer);
    let step = geometry.visible * PAGE_FRACTION;
    let next = if at < thumb_start {
        (current_along - step).max(px(0.))
    } else if at >= thumb_end {
        (current_along + step).min(geometry.max)
    } else {
        return None;
    };
    ((next - current_along).abs() >= px(0.5)).then_some(next)
}

/// Overlay scrollbar supporting [`ScrollHandle`] and [`gpui_kit::ListState`].
pub(crate) struct Scrollbar {
    id: ElementId,
    target: ScrollTarget,
    axis: Axis,
    margin: (Pixels, Pixels),
    border: Pixels,
    view: Option<EntityId>,
}

impl Scrollbar {
    pub(crate) fn vertical(id: impl Into<ElementId>, handle: &ScrollHandle) -> Self {
        Self {
            id: id.into(),
            target: ScrollTarget::Handle(handle.clone()),
            axis: Axis::Vertical,
            margin: (px(0.), px(0.)),
            border: px(0.),
            view: None,
        }
    }

    pub(crate) fn vertical_list(id: impl Into<ElementId>, list_state: &ListState) -> Self {
        Self {
            id: id.into(),
            target: ScrollTarget::List(list_state.clone()),
            axis: Axis::Vertical,
            margin: (px(0.), px(0.)),
            border: px(0.),
            view: None,
        }
    }

    pub(crate) fn horizontal(mut self) -> Self {
        self.axis = Axis::Horizontal;
        self
    }

    pub(crate) fn track_margin(mut self, margin: f32) -> Self {
        self.margin = (px(margin), px(margin));
        self
    }

    pub(crate) fn border(mut self, width: f32) -> Self {
        self.border = px(width);
        self
    }

    pub(crate) fn view(mut self, view: EntityId) -> Self {
        self.view = Some(view);
        self
    }

    fn geometry(&self) -> Option<Geometry> {
        compute_geometry(
            self.axis,
            self.target.viewport(),
            self.target.max_offset(),
            self.target.offset(),
            self.margin,
            self.border,
        )
    }
}

pub(crate) struct ScrollbarPrepaint {
    geometry: Geometry,
    hitbox: Hitbox,
    state: Rc<RefCell<BarState>>,
}

impl Element for Scrollbar {
    type RequestLayoutState = ();
    type PrepaintState = Option<ScrollbarPrepaint>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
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
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style {
            position: Position::Absolute,
            ..Default::default()
        };
        style.inset.top = px(0.).into();
        style.inset.left = px(0.).into();
        style.size.width = px(0.).into();
        style.size.height = px(0.).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        let state = window.with_element_state(id?, |state: Option<Rc<RefCell<BarState>>>, _| {
            let state = state.unwrap_or_default();
            (state.clone(), state)
        });
        let Some(geometry) = self.geometry() else {
            let had_grab = state.borrow().grab.is_some();
            *state.borrow_mut() = BarState::default();
            if had_grab {
                self.target.end_drag();
            }
            return None;
        };
        let hitbox = window.insert_hitbox(geometry.track, HitboxBehavior::BlockMouseExceptScroll);
        Some(ScrollbarPrepaint {
            geometry,
            hitbox,
            state,
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(ScrollbarPrepaint {
            geometry,
            hitbox,
            state,
        }) = prepaint.take()
        else {
            return;
        };
        let active = {
            let bar = state.borrow();
            bar.hovered || bar.grab.is_some()
        };
        let inset = px(if active { ACTIVE_INSET } else { REST_INSET });
        let thumb = geometry.thumb;
        let outer = (thumb.size.width.min(thumb.size.height) / 2.).min(px(TRACK_SIZE));
        let fill_bounds = Bounds::new(
            thumb.origin + point(inset, inset),
            size(
                thumb.size.width - inset * 2.,
                thumb.size.height - inset * 2.,
            ),
        );
        let theme = cx.theme();
        let color = if active {
            theme.scrollbar_thumb_hover
        } else {
            theme.scrollbar_thumb
        };
        if fill_bounds.size.width > px(0.) && fill_bounds.size.height > px(0.) {
            window.paint_quad(fill(fill_bounds, color).corner_radii((outer - inset).max(px(0.))));
        }
        window.set_cursor_style(CursorStyle::Arrow, &hitbox);

        let painter = window.current_view();
        let scroller = self.view.unwrap_or(painter);
        let notify = move |cx: &mut App| {
            cx.notify(painter);
            if scroller != painter {
                cx.notify(scroller);
            }
        };
        let target = self.target.clone();
        let axis = geometry.axis;
        let set_along = move |target: &ScrollTarget, value: Pixels| {
            let mut offset = target.offset();
            match axis {
                Axis::Vertical => offset.y = -value,
                Axis::Horizontal => offset.x = -value,
            }
            target.set_offset(offset);
        };

        window.on_mouse_event({
            let state = state.clone();
            let hitbox = hitbox.clone();
            let target = target.clone();
            move |event: &TouchDragEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let mut bar = state.borrow_mut();
                match event.phase {
                    TouchPhase::Started => {
                        if !hitbox.is_hovered(window)
                            || !geometry.thumb.contains(&event.start_position)
                        {
                            return;
                        }
                        target.start_drag();
                        bar.touch_start = Some(target.offset());
                        bar.grab = Some(
                            geometry.along(event.start_position) - geometry.start(geometry.thumb),
                        );
                        bar.press = None;
                        window.prevent_default();
                    }
                    TouchPhase::Moved | TouchPhase::Ended if bar.touch_start.is_some() => {
                        let start = geometry.along(event.position) - bar.grab.unwrap_or_default();
                        set_along(&target, geometry.offset_for_thumb(start));
                        if event.phase == TouchPhase::Ended {
                            bar.touch_start = None;
                            bar.grab = None;
                            target.end_drag();
                        }
                    }
                    TouchPhase::Cancelled if bar.touch_start.is_some() => {
                        if let Some(original) = bar.touch_start.take() {
                            target.set_offset(original);
                        }
                        bar.grab = None;
                        target.end_drag();
                    }
                    _ => return,
                }
                bar.hovered = false;
                notify(cx);
                cx.stop_propagation();
            }
        });

        window.on_mouse_event({
            let state = state.clone();
            let hitbox = hitbox.clone();
            let target = target.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let mut bar = state.borrow_mut();
                if bar.touch_start.is_some() {
                    return;
                }
                if let Some(grab) = bar.grab {
                    if event.pressed_button == Some(MouseButton::Left) {
                        let start = geometry.along(event.position) - grab;
                        set_along(&target, geometry.offset_for_thumb(start));
                        notify(cx);
                        return;
                    }
                    bar.grab = None;
                    target.end_drag();
                    notify(cx);
                }
                if let Some((pointer, _)) = bar.press.as_mut() {
                    *pointer = event.position;
                }
                let hovered = hitbox.is_hovered(window) && geometry.thumb.contains(&event.position);
                if hovered != bar.hovered {
                    bar.hovered = hovered;
                    notify(cx);
                }
            }
        });

        window.on_mouse_event({
            let state = state.clone();
            let hitbox = hitbox.clone();
            let target = target.clone();
            move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                    return;
                }
                cx.stop_propagation();
                if event.button != MouseButton::Left {
                    return;
                }
                let mut bar = state.borrow_mut();
                if geometry.thumb.contains(&event.position) {
                    target.start_drag();
                    bar.grab =
                        Some(geometry.along(event.position) - geometry.start(geometry.thumb));
                    bar.hovered = true;
                    notify(cx);
                    return;
                }
                if page_toward(&target, geometry, event.position) {
                    notify(cx);
                }
                let repeat = {
                    let state = state.clone();
                    let target = target.clone();
                    window.spawn(cx, async move |cx| {
                        cx.background_executor().timer(REPEAT_DELAY).await;
                        loop {
                            let pointer = state.borrow().press.as_ref().map(|(p, _)| *p);
                            let Some(pointer) = pointer else {
                                break;
                            };
                            let moved = cx
                                .update(|_, cx| {
                                    let moved = page_toward(&target, geometry, pointer);
                                    if moved {
                                        notify(cx);
                                    }
                                    moved
                                })
                                .unwrap_or(false);
                            if !moved {
                                break;
                            }
                            cx.background_executor().timer(REPEAT_INTERVAL).await;
                        }
                    })
                };
                bar.press = Some((event.position, repeat));
            }
        });

        window.on_mouse_event({
            let state = state.clone();
            let target = target.clone();
            move |event: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                    return;
                }
                let mut bar = state.borrow_mut();
                if bar.grab.is_none() && bar.press.is_none() {
                    return;
                }
                if bar.grab.take().is_some() {
                    target.end_drag();
                }
                bar.press = None;
                bar.hovered = hitbox.is_hovered(window) && geometry.thumb.contains(&event.position);
                notify(cx);
            }
        });
    }
}

fn page_toward(target: &ScrollTarget, geometry: Geometry, pointer: Point<Pixels>) -> bool {
    let offset = target.offset();
    let current = match geometry.axis {
        Axis::Vertical => -offset.y,
        Axis::Horizontal => -offset.x,
    };
    let Some(next) = page_step_offset(geometry, current, pointer) else {
        return false;
    };
    let mut updated = offset;
    match geometry.axis {
        Axis::Vertical => updated.y = -next,
        Axis::Horizontal => updated.x = -next,
    }
    target.set_offset(updated);
    true
}

#[cfg(test)]
mod tests {
    use super::{MIN_THUMB, PAGE_FRACTION, TRACK_SIZE, compute_geometry, page_step_offset};
    use gpui_kit::{Axis, Bounds, point, px, size};

    #[test]
    fn no_scrollbar_without_overflow_or_viewport() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(300.), px(200.)));
        assert!(
            compute_geometry(
                Axis::Vertical,
                viewport,
                point(px(0.), px(0.4)),
                point(px(0.), px(0.)),
                (px(0.), px(0.)),
                px(0.),
            )
            .is_none()
        );
        let zero = Bounds::new(point(px(0.), px(0.)), size(px(300.), px(0.)));
        assert!(
            compute_geometry(
                Axis::Vertical,
                zero,
                point(px(0.), px(100.)),
                point(px(0.), px(0.)),
                (px(0.), px(0.)),
                px(0.),
            )
            .is_none()
        );
    }

    #[test]
    fn vertical_thumb_enforces_minimum_length_and_round_trips_offset() {
        let viewport = Bounds::new(point(px(10.), px(20.)), size(px(400.), px(200.)));
        let geom = compute_geometry(
            Axis::Vertical,
            viewport,
            point(px(0.), px(50_000.)),
            point(px(0.), px(-25_000.)),
            (px(0.), px(0.)),
            px(0.),
        )
        .expect("overflowing viewport yields geometry");

        assert_eq!(geom.track.origin, point(px(400.), px(20.)));
        assert_eq!(geom.track.size, size(px(TRACK_SIZE), px(200.)));
        assert_eq!(geom.thumb.size.width, px(TRACK_SIZE));
        assert_eq!(geom.thumb.size.height, px(MIN_THUMB));

        let mid = geom.offset_for_thumb(geom.thumb.top());
        assert!((f32::from(mid) - 25_000.).abs() < 300., "mid={mid:?}");
        assert_eq!(geom.offset_for_thumb(geom.track.top()), px(0.));
        assert_eq!(
            geom.offset_for_thumb(geom.track.bottom() - geom.thumb.size.height),
            px(50_000.)
        );
    }

    #[test]
    fn small_scroll_offset_advances_thumb_by_at_least_one_pixel() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(300.), px(200.)));
        let geom = compute_geometry(
            Axis::Vertical,
            viewport,
            point(px(0.), px(10_000.)),
            point(px(0.), px(-1.)),
            (px(0.), px(0.)),
            px(0.),
        )
        .unwrap();
        assert_eq!(geom.thumb.top(), px(1.));
    }

    #[test]
    fn horizontal_geometry_respects_border_and_margin() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(220.), px(100.)));
        let geom = compute_geometry(
            Axis::Horizontal,
            viewport,
            point(px(400.), px(0.)),
            point(px(-400.), px(0.)),
            (px(4.), px(4.)),
            px(2.),
        )
        .unwrap();
        assert_eq!(geom.track.left(), px(6.));
        assert_eq!(geom.track.top(), px(100. - 2. - TRACK_SIZE));
        assert_eq!(geom.track.size.width, px(220. - 4. - 8.));
        assert_eq!(geom.thumb.right(), geom.track.right());
    }

    #[test]
    fn page_step_moves_by_fraction_and_stops_under_pointer() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(300.), px(200.)));
        let geom = compute_geometry(
            Axis::Vertical,
            viewport,
            point(px(0.), px(800.)),
            point(px(0.), px(0.)),
            (px(0.), px(0.)),
            px(0.),
        )
        .unwrap();
        let next = page_step_offset(geom, px(0.), point(px(295.), px(190.))).unwrap();
        assert_eq!(next, px(200. * PAGE_FRACTION));
        // Pointer inside the thumb yields no step.
        assert_eq!(page_step_offset(geom, px(0.), geom.thumb.center()), None);
    }
}
