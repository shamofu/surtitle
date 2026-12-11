// SPDX-License-Identifier: GPL-3.0-or-later
//! Measured-bounds selection indicator for horizontal tab/segmented bars and
//! vertical navigation/section rails.
#![allow(dead_code)]

use gpui_kit::base::motion::Spring;
use gpui_kit::{
    AnyElement, App, Axis, Bounds, Element, ElementId, GlobalElementId, Hsla, InspectorElementId,
    IntoElement, LayoutId, Pixels, Window, fill, point, px, size,
};
use std::cell::RefCell;
use std::rc::Rc;

/// Sub-pixel measurement jitter threshold (`1/64 px`) ignored across frames so
/// fractional DPI rounding does not nudge the indicator or wake animation frames.
pub(crate) const MEASUREMENT_DEADBAND_PX: f32 = 1.0 / 64.0;

pub(crate) type NavBoundsSlot = Rc<RefCell<Vec<Option<Bounds<Pixels>>>>>;

pub(crate) fn item_bounds_slots(len: usize) -> NavBoundsSlot {
    Rc::new(RefCell::new(vec![None; len]))
}

pub(crate) fn within_deadband(a: f32, b: f32) -> bool {
    (a - b).abs() <= MEASUREMENT_DEADBAND_PX
}

fn bounds_within_deadband(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    within_deadband(f32::from(a.origin.x), f32::from(b.origin.x))
        && within_deadband(f32::from(a.origin.y), f32::from(b.origin.y))
        && within_deadband(f32::from(a.size.width), f32::from(b.size.width))
        && within_deadband(f32::from(a.size.height), f32::from(b.size.height))
}

/// Wraps a navigation item to record its laid-out bounds during `prepaint`.
pub(crate) struct NavItemProbe {
    child: AnyElement,
    bounds: NavBoundsSlot,
    index: usize,
}

impl NavItemProbe {
    pub(crate) fn new(index: usize, bounds: NavBoundsSlot, child: impl IntoElement) -> Self {
        Self {
            child: child.into_any_element(),
            bounds,
            index,
        }
    }
}

impl Element for NavItemProbe {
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
        if let Some(slot) = self.bounds.borrow_mut().get_mut(self.index)
            && slot.is_none_or(|prev| !bounds_within_deadband(prev, bounds))
        {
            *slot = Some(bounds);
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NavIndicatorVariant {
    /// Horizontal underline indicator along the bottom edge.
    Underline {
        thickness: f32,
        outset: f32,
        edge_margin: f32,
        bottom_offset: f32,
        radius: f32,
    },
    /// Active background pill behind the selected item along either axis.
    Pill {
        inset_x: f32,
        inset_y: f32,
        radius: f32,
    },
    /// Vertical 3 px left-edge rail bar with optional active background pill.
    VerticalRail {
        bar_width: f32,
        bar_inset_y: f32,
        bar_radius: f32,
        active_bg: Option<Hsla>,
        bg_inset_x: f32,
        bg_radius: f32,
    },
}

/// Hosts a navigation container and glides an active indicator across the
/// measured bounds of the selected [`NavItemProbe`].
pub(crate) struct NavIndicatorHost {
    id: ElementId,
    content: AnyElement,
    axis: Axis,
    selected_index: Option<usize>,
    item_bounds: NavBoundsSlot,
    indicator_color: Hsla,
    spring: Spring,
    variant: NavIndicatorVariant,
}

impl NavIndicatorHost {
    pub(crate) fn horizontal(
        id: impl Into<ElementId>,
        content: impl IntoElement,
        item_bounds: NavBoundsSlot,
        selected_index: Option<usize>,
        indicator_color: Hsla,
        spring: Spring,
    ) -> Self {
        Self {
            id: id.into(),
            content: content.into_any_element(),
            axis: Axis::Horizontal,
            selected_index,
            item_bounds,
            indicator_color,
            spring,
            variant: NavIndicatorVariant::Underline {
                thickness: 3.0,
                outset: 0.0,
                edge_margin: 0.0,
                bottom_offset: 0.0,
                radius: 1.5,
            },
        }
    }

    pub(crate) fn vertical(
        id: impl Into<ElementId>,
        content: impl IntoElement,
        item_bounds: NavBoundsSlot,
        selected_index: Option<usize>,
        indicator_color: Hsla,
        spring: Spring,
    ) -> Self {
        Self {
            id: id.into(),
            content: content.into_any_element(),
            axis: Axis::Vertical,
            selected_index,
            item_bounds,
            indicator_color,
            spring,
            variant: NavIndicatorVariant::VerticalRail {
                bar_width: 3.0,
                bar_inset_y: 6.0,
                bar_radius: 1.5,
                active_bg: None,
                bg_inset_x: 0.0,
                bg_radius: 6.0,
            },
        }
    }

    pub(crate) fn variant(mut self, variant: NavIndicatorVariant) -> Self {
        self.variant = variant;
        self
    }

    pub(crate) fn active_bg(mut self, bg: Option<Hsla>) -> Self {
        if let NavIndicatorVariant::VerticalRail { active_bg, .. } = &mut self.variant {
            *active_bg = bg;
        }
        self
    }
}

fn compute_indicator_target(
    axis: Axis,
    variant: NavIndicatorVariant,
    container: Bounds<Pixels>,
    item: Bounds<Pixels>,
) -> (f32, f32) {
    match axis {
        Axis::Horizontal => {
            let container_w = f32::from(container.size.width);
            let raw_left = f32::from(item.origin.x - container.origin.x);
            let raw_width = f32::from(item.size.width);
            match variant {
                NavIndicatorVariant::Underline {
                    outset,
                    edge_margin,
                    ..
                } => {
                    let left = (raw_left - outset).max(edge_margin);
                    let right =
                        (raw_left + raw_width + outset).min((container_w - edge_margin).max(left));
                    (left, (right - left).max(0.))
                }
                NavIndicatorVariant::Pill { inset_x, .. } => {
                    let left = (raw_left + inset_x).max(0.);
                    let width = (raw_width - inset_x * 2.).max(0.);
                    (left, width)
                }
                NavIndicatorVariant::VerticalRail { .. } => (raw_left, raw_width.max(0.)),
            }
        }
        Axis::Vertical => {
            let raw_top = f32::from(item.origin.y - container.origin.y);
            let raw_height = f32::from(item.size.height);
            match variant {
                NavIndicatorVariant::VerticalRail { bar_inset_y, .. } => {
                    let top = raw_top + bar_inset_y;
                    let height = (raw_height - bar_inset_y * 2.).max(0.);
                    (top, height)
                }
                NavIndicatorVariant::Pill { inset_y, .. } => {
                    let top = raw_top + inset_y;
                    let height = (raw_height - inset_y * 2.).max(0.);
                    (top, height)
                }
                NavIndicatorVariant::Underline { .. } => (raw_top, raw_height.max(0.)),
            }
        }
    }
}

impl Element for NavIndicatorHost {
    type RequestLayoutState = ();
    type PrepaintState = Option<(f32, f32)>;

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
        (self.content.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.content.prepaint(window, cx);
        let target = self
            .selected_index
            .and_then(|ix| self.item_bounds.borrow().get(ix).copied().flatten())?;
        let container_extent = f32::from(match self.axis {
            Axis::Horizontal => bounds.size.width,
            Axis::Vertical => bounds.size.height,
        });
        let container_state = window.use_keyed_state(
            ElementId::NamedChild(self.id.clone().into(), "nav-container-extent".into()),
            cx,
            |_, _| (self.axis, container_extent),
        );
        let (prev_axis, prev_extent) = *container_state.read(cx);
        let resized = prev_axis != self.axis || (prev_extent - container_extent).abs() > 0.5;
        if resized {
            container_state.update(cx, |stored, _| *stored = (self.axis, container_extent));
        }

        let (raw_start, raw_extent) =
            compute_indicator_target(self.axis, self.variant, bounds, target);
        let target_state = window.use_keyed_state(
            ElementId::NamedChild(self.id.clone().into(), "nav-target-deadband".into()),
            cx,
            |_, _| (raw_start, raw_extent),
        );
        let stored_target = *target_state.read(cx);
        let (target_start, target_extent) = if within_deadband(stored_target.0, raw_start)
            && within_deadband(stored_target.1, raw_extent)
        {
            stored_target
        } else {
            target_state.update(cx, |stored, _| *stored = (raw_start, raw_extent));
            (raw_start, raw_extent)
        };

        let settle = resized || cx.reduce_motion();
        let start = super::motion::spring_value(
            ElementId::NamedChild(self.id.clone().into(), "nav-indicator-start".into()),
            target_start,
            self.spring,
            settle,
            window,
            cx,
        );
        let extent = super::motion::spring_value(
            ElementId::NamedChild(self.id.clone().into(), "nav-indicator-extent".into()),
            target_extent,
            self.spring,
            settle,
            window,
            cx,
        );
        Some((start, extent))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some((start, extent)) = *prepaint
            && extent > 0.
        {
            match self.variant {
                NavIndicatorVariant::VerticalRail {
                    active_bg: Some(bg),
                    bar_inset_y,
                    bg_inset_x,
                    bg_radius,
                    ..
                } if self.axis == Axis::Vertical => {
                    let pill_height = (extent + bar_inset_y * 2.).max(0.);
                    let pill_width = (f32::from(bounds.size.width) - bg_inset_x * 2.).max(0.);
                    if pill_width > 0. && pill_height > 0. {
                        let rect = Bounds::new(
                            point(
                                bounds.origin.x + px(bg_inset_x),
                                bounds.origin.y + px(start - bar_inset_y),
                            ),
                            size(px(pill_width), px(pill_height)),
                        );
                        window.paint_quad(fill(rect, bg).corner_radii(px(bg_radius)));
                    }
                }
                NavIndicatorVariant::Pill {
                    inset_x,
                    inset_y,
                    radius,
                } => {
                    let rect = match self.axis {
                        Axis::Horizontal => Bounds::new(
                            point(bounds.origin.x + px(start), bounds.origin.y + px(inset_y)),
                            size(
                                px(extent),
                                (bounds.size.height - px(inset_y * 2.)).max(px(0.)),
                            ),
                        ),
                        Axis::Vertical => Bounds::new(
                            point(bounds.origin.x + px(inset_x), bounds.origin.y + px(start)),
                            size(
                                (bounds.size.width - px(inset_x * 2.)).max(px(0.)),
                                px(extent),
                            ),
                        ),
                    };
                    if rect.size.width > px(0.) && rect.size.height > px(0.) {
                        window
                            .paint_quad(fill(rect, self.indicator_color).corner_radii(px(radius)));
                    }
                }
                _ => {}
            }
        }

        self.content.paint(window, cx);

        if let Some((start, extent)) = *prepaint
            && extent > 0.
        {
            match (self.axis, self.variant) {
                (
                    Axis::Horizontal,
                    NavIndicatorVariant::Underline {
                        thickness,
                        bottom_offset,
                        radius,
                        ..
                    },
                ) => {
                    let rect = Bounds::new(
                        point(
                            bounds.origin.x + px(start),
                            bounds.bottom() - px(bottom_offset),
                        ),
                        size(px(extent), px(thickness)),
                    );
                    window.paint_quad(fill(rect, self.indicator_color).corner_radii(px(radius)));
                }
                (
                    Axis::Vertical,
                    NavIndicatorVariant::VerticalRail {
                        bar_width,
                        bar_radius,
                        ..
                    },
                ) => {
                    let rect = Bounds::new(
                        point(bounds.origin.x, bounds.origin.y + px(start)),
                        size(px(bar_width), px(extent)),
                    );
                    window
                        .paint_quad(fill(rect, self.indicator_color).corner_radii(px(bar_radius)));
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MEASUREMENT_DEADBAND_PX, NavIndicatorHost, NavIndicatorVariant, NavItemProbe,
        compute_indicator_target, item_bounds_slots, within_deadband,
    };
    use gpui_kit::base::Root;
    use gpui_kit::base::motion::Spring;
    use gpui_kit::component::ActiveTheme;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Axis, Bounds, Context, Render, TestAppContext, Window, div, hsla, point,
        prelude::*, px, size,
    };
    use std::time::Duration;

    #[test]
    fn deadband_filters_subpixel_jitter_and_accepts_real_moves() {
        assert!(within_deadband(10.0, 10.0 + MEASUREMENT_DEADBAND_PX * 0.5));
        assert!(within_deadband(10.0, 10.0 - MEASUREMENT_DEADBAND_PX));
        assert!(!within_deadband(10.0, 10.0 + MEASUREMENT_DEADBAND_PX * 2.0));
    }

    #[test]
    fn compute_target_handles_horizontal_underline_and_vertical_rail() {
        let container = Bounds::new(point(px(100.), px(50.)), size(px(200.), px(300.)));
        let item = Bounds::new(point(px(102.), px(110.)), size(px(80.), px(36.)));
        let (left, width) = compute_indicator_target(
            Axis::Horizontal,
            NavIndicatorVariant::Underline {
                thickness: 2.5,
                outset: 6.0,
                edge_margin: 4.0,
                bottom_offset: 3.0,
                radius: 2.0,
            },
            container,
            item,
        );
        assert_eq!(left, 4.0);
        assert_eq!(width, 84.0);

        let (top, height) = compute_indicator_target(
            Axis::Vertical,
            NavIndicatorVariant::VerticalRail {
                bar_width: 3.0,
                bar_inset_y: 6.0,
                bar_radius: 1.5,
                active_bg: None,
                bg_inset_x: 0.0,
                bg_radius: 6.0,
            },
            container,
            item,
        );
        assert_eq!(top, 66.0);
        assert_eq!(height, 24.0);
    }

    struct VerticalNavFixture {
        selected: usize,
        rail_height: f32,
    }

    impl Render for VerticalNavFixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let slots = item_bounds_slots(3);
            let primary = hsla(0.37, 0.85, 0.48, 1.0);
            let active_bg = hsla(0.83, 0.91, 0.52, 1.0);
            let list = div()
                .flex()
                .flex_col()
                .w(px(180.))
                .h(px(self.rail_height))
                .gap_1()
                .children((0..3).map(|ix| {
                    NavItemProbe::new(
                        ix,
                        slots.clone(),
                        div().h(px(36.)).w_full().child(format!("Section {ix}")),
                    )
                }));
            div().size_full().p_2().child(
                NavIndicatorHost::vertical(
                    "vertical-nav-test",
                    list,
                    slots,
                    Some(self.selected),
                    primary,
                    cx.theme().motion.spring_move,
                )
                .active_bg(Some(active_bg)),
            )
        }
    }

    #[gpui_kit::test]
    fn vertical_nav_indicator_glides_settles_on_resize_and_reduce_motion(cx: &mut TestAppContext) {
        cx.update(|app| {
            gpui_kit::init(app);
            crate::ui::style::init(app);
            app.set_reduce_motion(false);
        });
        let view = cx.new(|_| VerticalNavFixture {
            selected: 0,
            rail_height: 200.,
        });
        let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
        let primary = hsla(0.37, 0.85, 0.48, 1.0);
        let active_bg = hsla(0.83, 0.91, 0.52, 1.0);

        let rail_top = |window: &Window| -> f32 {
            let scale = window.scale_factor();
            window
                .painted_quads()
                .into_iter()
                .find(|q| {
                    q.background.as_solid() == Some(primary)
                        && (q.bounds.size.width.0 / scale - 3.0).abs() < 0.2
                })
                .map(|q| q.bounds.origin.y.0 / scale)
                .expect("3px vertical rail bar painted")
        };

        let bg_count = |window: &Window| -> usize {
            window
                .painted_quads()
                .into_iter()
                .filter(|q| q.background.as_solid() == Some(active_bg))
                .count()
        };

        let start_top = visual.update(|window, app| {
            window.render_frame(app);
            assert!(bg_count(window) > 0, "active background pill painted");
            assert_eq!(window.simulate_next_frame(app), 0);
            let top = rail_top(window);
            view.update(app, |this, cx| {
                this.selected = 2;
                cx.notify();
            });
            window.render_frame(app);
            top
        });
        visual.executor().advance_clock(Duration::from_millis(60));
        let mid_top = visual.update(|window, app| {
            window.render_frame(app);
            let top = rail_top(window);
            assert!(
                top > start_top && top < start_top + 80.0,
                "mid-glide top {top} > {start_top}"
            );
            // Resizing the container snaps the indicator immediately.
            view.update(app, |this, cx| {
                this.rail_height = 260.;
                cx.notify();
            });
            window.render_frame(app);
            top
        });
        visual.update(|window, app| {
            window.simulate_next_frame(app);
            window.render_frame(app);
            let settled = rail_top(window);
            assert!(
                settled > mid_top,
                "container resize snapped indicator to target"
            );
            assert_eq!(window.simulate_next_frame(app), 0);
            // Reduce motion also settles immediately.
            app.set_reduce_motion(true);
            view.update(app, |this, cx| {
                this.selected = 1;
                cx.notify();
            });
            window.render_frame(app);
            let instant = rail_top(window);
            assert!(instant < settled && instant > start_top);
            assert_eq!(window.simulate_next_frame(app), 0);
        });
        let _ = Spring::new(Duration::ZERO);
    }
}
