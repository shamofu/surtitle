// SPDX-License-Identifier: GPL-3.0-or-later
//! Scroll-following section rail and responsive layout host for Settings.
use super::super::{
    icon_motion::IconMotions,
    motion::entering_easing,
    nav_indicator::{
        NavBoundsSlot, NavIndicatorHost, NavIndicatorVariant, NavItemProbe, item_bounds_slots,
    },
    scrollbar::{Scrollbar, TRACK_SIZE},
    style::{TEXT_CAPTION, surfaces},
};
use gpui_kit::accesskit::Role;
use gpui_kit::assets::IconName;
use gpui_kit::base::Button as BaseButton;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextRun, Window, div, font, point,
    prelude::FluentBuilder as _, px, relative,
};
use std::time::Instant;

const NAV_LEFT: f32 = 14.;
const NAV_RIGHT: f32 = 12.;
const NAV_GAP: f32 = 10.;
const NAV_ICON_SIZE: f32 = 16.;
const GAP: f32 = 32.;
const NARROW_WIDTH: f32 = 860.;
const GLIDE_DURATION_SECS: f32 = 0.3;
const LOCATED_DURATION_SECS: f32 = 1.8;

/// Entry describing one Settings section in the navigation rail.
pub(super) struct RailEntry {
    pub id: &'static str,
    pub name: String,
    pub icon: IconName,
}

/// Manages scroll-spy, smooth section jumps, and the active rail indicator for Settings.
pub(super) struct SectionRail {
    pub scroll: ScrollHandle,
    pub current: usize,
    target: Option<usize>,
    jump_wait: bool,
    picked: bool,
    glide: Option<(Pixels, Pixels, Instant)>,
    last_scroll_y: Option<Pixels>,
    icon_motions: IconMotions,
    item_bounds: NavBoundsSlot,
    focus: Vec<FocusHandle>,
    located: Option<(&'static str, Instant)>,
}

impl SectionRail {
    pub(super) fn new(count: usize, cx: &mut Context<super::SettingsView>) -> Self {
        Self {
            scroll: ScrollHandle::new(),
            current: 0,
            target: None,
            jump_wait: false,
            picked: false,
            glide: None,
            last_scroll_y: None,
            icon_motions: IconMotions::new(),
            item_bounds: item_bounds_slots(count),
            focus: (0..count).map(|_| cx.focus_handle()).collect(),
            located: None,
        }
    }

    /// Requests jumping to section `index` on the next laid-out frame and starts
    /// a `located_ring` highlight on `located_target`.
    pub(super) fn open_at(&mut self, index: usize, located_target: &'static str, cx: &App) {
        self.current = index;
        self.target = Some(index);
        self.jump_wait = false;
        self.picked = true;
        self.glide = None;
        self.located = if cx.reduce_motion() {
            None
        } else {
            Some((located_target, cx.background_executor().now()))
        };
    }

    /// Returns the `[0.0, 1.0]` highlight intensity for `target_id`, or `0.0` when inactive.
    pub(super) fn located_tint(&self, target_id: &str, cx: &App) -> f32 {
        if cx.reduce_motion() {
            return 0.;
        }
        self.located
            .as_ref()
            .filter(|(target, _)| *target == target_id)
            .map(|(_, started)| {
                let elapsed = cx
                    .background_executor()
                    .now()
                    .saturating_duration_since(*started)
                    .as_secs_f32();
                let t = (elapsed / LOCATED_DURATION_SECS).clamp(0., 1.);
                (1. - entering_easing().sample(t)).clamp(0., 1.)
            })
            .unwrap_or(0.)
    }

    /// Returns an inset `-2px` `1px`-border ring element (no box-shadow) while `tint > 0.0`.
    pub(super) fn located_ring(&self, tint: f32, cx: &App) -> Option<AnyElement> {
        (tint > 0.).then(|| {
            let s = surfaces(cx);
            let ring_color = cx.theme().background.blend(s.located_ring.opacity(tint));
            div()
                .absolute()
                .top(px(-2.))
                .left(px(-2.))
                .right(px(-2.))
                .bottom(px(-2.))
                .rounded(px(7.))
                .border_1()
                .border_color(gpui_kit::Hsla {
                    a: 1.,
                    ..ring_color
                })
                .into_any_element()
        })
    }

    fn clear_picked(&mut self) {
        self.picked = false;
        self.glide = None;
    }

    /// Advances smooth scroll glides, pending `OpenSettings` jumps, and scroll-spy tracking.
    pub(super) fn follow(&mut self, count: usize, window: &mut Window, cx: &App) {
        if self.current >= count {
            self.current = 0;
        }
        if let Some((_, started)) = self.located {
            if cx.reduce_motion() {
                self.located = None;
            } else {
                let elapsed = cx
                    .background_executor()
                    .now()
                    .saturating_duration_since(started)
                    .as_secs_f32();
                if elapsed >= LOCATED_DURATION_SECS {
                    self.located = None;
                } else {
                    window.request_animation_frame();
                }
            }
        }

        let current_offset_y = self.scroll.offset().y;
        if let Some(prev_y) = self.last_scroll_y
            && (current_offset_y - prev_y).abs() > px(0.5)
            && self.target.is_none()
        {
            // Scrollbar drag or external scroll cancels any programmatic jump/glide.
            self.picked = false;
            self.glide = None;
        }

        let handle = self.scroll.clone();
        let container = handle.bounds();
        if let Some(index) = self.target.take() {
            let fresh = std::mem::replace(&mut self.jump_wait, false);
            self.current = index.min(count.saturating_sub(1));
            self.picked = true;
            match handle.bounds_for_item(self.current) {
                Some(child) if fresh && container.size.height > px(0.) => {
                    let target = (container.top() - child.top())
                        .max(-handle.max_offset().y)
                        .min(px(0.));
                    handle.set_offset(point(px(0.), target));
                    self.last_scroll_y = Some(target);
                    self.glide = None;
                }
                _ => {
                    self.target = Some(index);
                    self.jump_wait = true;
                    window.request_animation_frame();
                }
            }
        }

        if let Some((from, to, started)) = self.glide {
            let elapsed = cx
                .background_executor()
                .now()
                .saturating_duration_since(started)
                .as_secs_f32();
            let t = (elapsed / GLIDE_DURATION_SECS).clamp(0., 1.);
            let factor = if cx.reduce_motion() {
                1.
            } else {
                entering_easing().sample(t)
            };
            let y = from + (to - from) * factor;
            handle.set_offset(point(px(0.), y));
            self.last_scroll_y = Some(y);
            if t >= 1. || cx.reduce_motion() {
                self.glide = None;
            } else {
                window.request_animation_frame();
            }
        }

        if self.picked || container.size.height <= px(0.) {
            self.last_scroll_y = Some(handle.offset().y);
            return;
        }

        let h = f32::from(container.size.height);
        let y = -f32::from(handle.offset().y);
        let max = f32::from(handle.max_offset().y);
        self.current = scroll_spy_section(count, h, y, max, |ix| {
            handle
                .bounds_for_item(ix)
                .map(|child| f32::from(child.top() - container.top()))
        });
        self.last_scroll_y = Some(handle.offset().y);
    }

    /// Scrolls smoothly (or immediately under reduced motion) to section `index`.
    pub(super) fn jump(&mut self, index: usize, cx: &App) {
        self.current = index;
        self.picked = true;
        self.target = None;
        self.jump_wait = false;
        let container = self.scroll.bounds();
        let Some(child) = self
            .scroll
            .bounds_for_item(index)
            .filter(|_| container.size.height > px(0.))
        else {
            self.target = Some(index);
            return;
        };
        let target = (container.top() - child.top())
            .max(-self.scroll.max_offset().y)
            .min(px(0.));
        if cx.reduce_motion() {
            self.scroll.set_offset(point(px(0.), target));
            self.last_scroll_y = Some(target);
            self.glide = None;
        } else {
            self.glide = Some((
                self.scroll.offset().y,
                target,
                cx.background_executor().now(),
            ));
        }
    }

    /// Renders the left section rail (or top strip at `< 860px`) beside the centered
    /// `settings-scroll` card column with overlay scrollbar.
    pub(super) fn render(
        &mut self,
        container_width: Pixels,
        entries: Vec<RailEntry>,
        sections: Vec<AnyElement>,
        scroll_aria_label: String,
        window: &mut Window,
        cx: &mut Context<super::SettingsView>,
    ) -> AnyElement {
        let count = entries.len();
        self.follow(count, window, cx);

        let narrow = container_width < px(NARROW_WIDTH);
        let selected = self.current.min(count.saturating_sub(1));
        let scroll = self.scroll.clone();
        let body = div()
            .id("settings-scroll")
            .test_support()
            .role(Role::ScrollView)
            .accessibility_id("settings-scroll")
            .aria_label(scroll_aria_label)
            .track_scroll(&scroll)
            .h_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .pr(px(TRACK_SIZE))
            .pt(px(4.))
            .pb(px(32.))
            .children(
                sections
                    .into_iter()
                    .map(|section| div().w_full().flex_shrink_0().child(section)),
            )
            .on_scroll(cx.listener(move |this, _, _, _| {
                this.rail.clear_picked();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| {
                    this.rail.clear_picked();
                }),
            )
            .child(
                Scrollbar::vertical("settings-scrollbar", &scroll).view(cx.entity().entity_id()),
            );

        let primary = cx.theme().primary;
        let foreground = cx.theme().foreground;
        let secondary = cx.theme().secondary;
        let accent = cx.theme().accent;
        let ring = cx.theme().ring;
        let spring_move = cx.theme().motion.spring_move;

        if narrow {
            let strip = div()
                .id("settings-nav-strip")
                .w_full()
                .flex()
                .items_center()
                .gap(px(4.))
                .overflow_x_scroll()
                .pr(px(TRACK_SIZE))
                .pb(px(6.))
                .children(entries.into_iter().enumerate().map(|(index, entry)| {
                    let current = index == selected;
                    let control = SharedString::from(format!("settings-tab-{}", entry.id));
                    let icon_color = if current { primary } else { foreground };
                    let button = BaseButton::new(control.clone())
                        .accessibility_id(control.clone())
                        .accessibility_label(entry.name.clone())
                        .role(Role::Tab)
                        .aria_selected(current)
                        .selected(current)
                        .track_focus(&self.focus[index])
                        .border_1()
                        .border_color(gpui_kit::transparent_black())
                        .focus_visible(move |style| style.border_color(ring))
                        .relative()
                        .flex_shrink_0()
                        .h(px(36.))
                        .px(px(10.))
                        .gap(px(6.))
                        .rounded(px(6.))
                        .text_size(px(TEXT_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if current { primary } else { foreground })
                        .when(current, |btn| btn.bg(accent))
                        .when(!current, |btn| btn.hover(move |s| s.bg(secondary)))
                        .child(self.icon_motions.moving_icon(
                            &control,
                            entry.icon,
                            Some(icon_color),
                            Some(px(NAV_ICON_SIZE)),
                            cx,
                        ))
                        .when(!current, |btn| {
                            btn.child(self.icon_motions.icon_probe(&control))
                        })
                        .child(
                            div()
                                .id(("settings-nav-label", index))
                                .test_support()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .child(entry.name),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_section(index, cx);
                        }))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
                    NavItemProbe::new(index, self.item_bounds.clone(), button)
                }));
            let nav_strip = NavIndicatorHost::horizontal(
                "settings-nav-strip-host",
                strip,
                self.item_bounds.clone(),
                Some(selected),
                primary,
                spring_move,
            )
            .variant(NavIndicatorVariant::Underline {
                thickness: 2.5,
                outset: 0.0,
                edge_margin: 0.0,
                bottom_offset: 2.5,
                radius: 1.5,
            });
            return div()
                .size_full()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().flex_shrink_0().child(nav_strip))
                .child(div().relative().flex_1().min_h_0().w_full().child(body))
                .into_any_element();
        }

        let text_font = gpui_kit::Font {
            weight: FontWeight::MEDIUM,
            ..font(cx.theme().font_family.clone())
        };
        let controls = NAV_LEFT + NAV_ICON_SIZE + NAV_GAP + NAV_RIGHT + 2.;
        let rail_width = entries.iter().fold(controls, |width, entry| {
            let run = TextRun {
                len: entry.name.len(),
                font: text_font.clone(),
                color: foreground,
                ..Default::default()
            };
            let shaped = window.text_system().shape_line(
                entry.name.clone().into(),
                px(TEXT_CAPTION),
                &[run],
                None,
            );
            width.max(f32::from(shaped.width.ceil()) + controls)
        });
        let nav_list = div()
            .w(px(rail_width))
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(entries.into_iter().enumerate().map(|(index, entry)| {
                let current = index == selected;
                let control = SharedString::from(format!("settings-tab-{}", entry.id));
                let icon_color = if current { primary } else { foreground };
                let button = BaseButton::new(control.clone())
                    .accessibility_id(control.clone())
                    .accessibility_label(entry.name.clone())
                    .role(Role::Tab)
                    .aria_selected(current)
                    .selected(current)
                    .track_focus(&self.focus[index])
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .focus_visible(move |style| style.border_color(ring))
                    .relative()
                    .w_full()
                    .h(px(36.))
                    .pl(px(NAV_LEFT))
                    .pr(px(NAV_RIGHT))
                    .gap(px(NAV_GAP))
                    .justify_start()
                    .rounded(px(6.))
                    .text_size(px(TEXT_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(relative(1.4))
                    .text_color(if current { primary } else { foreground })
                    .when(!current, |btn| btn.hover(move |s| s.bg(secondary)))
                    .child(self.icon_motions.moving_icon(
                        &control,
                        entry.icon,
                        Some(icon_color),
                        Some(px(NAV_ICON_SIZE)),
                        cx,
                    ))
                    .when(!current, |btn| {
                        btn.child(self.icon_motions.icon_probe(&control))
                    })
                    .child(
                        div()
                            .id(("settings-nav-label", index))
                            .test_support()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .child(entry.name),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_section(index, cx);
                    }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
                NavItemProbe::new(index, self.item_bounds.clone(), button)
            }));

        let nav_host = NavIndicatorHost::vertical(
            "settings-nav-rail",
            nav_list,
            self.item_bounds.clone(),
            Some(selected),
            primary,
            spring_move,
        )
        .active_bg(Some(accent));

        let rail_column = div()
            .pt(px(4.))
            .w(px(rail_width))
            .flex_shrink_0()
            .child(nav_host);

        div()
            .size_full()
            .min_h_0()
            .flex()
            .gap(px(GAP))
            .child(rail_column)
            .child(body)
            .into_any_element()
    }
}

/// Computes the active section index for scroll-spy from the viewport height,
/// positive scroll offset `y`, maximum scroll offset `max`, and each section's
/// un-scrolled top offset relative to the scroll container.
pub(super) fn scroll_spy_section(
    count: usize,
    viewport_height: f32,
    scroll_y: f32,
    max_scroll_y: f32,
    section_top: impl Fn(usize) -> Option<f32>,
) -> usize {
    if count == 0 || viewport_height <= 0. {
        return 0;
    }
    let start = (scroll_y / (viewport_height / 2.)).min(1.);
    let end = (1. - (max_scroll_y - scroll_y) / (viewport_height / 2.)).max(0.);
    let line = viewport_height * (0.1 + 0.25 * start + 0.6 * end);
    let mut current = 0;
    for index in 0..count {
        if let Some(top) = section_top(index)
            && top - scroll_y <= line
        {
            current = index;
        }
    }
    if scroll_y >= max_scroll_y - 4. && max_scroll_y > 0. {
        current = count - 1;
    }
    current
}

#[cfg(test)]
mod tests {
    use super::scroll_spy_section;

    #[test]
    fn scroll_spy_tracks_top_middle_and_bottom_sections() {
        let tops = [0., 400., 800., 1200., 1600.];
        let lookup = |ix: usize| tops.get(ix).copied();
        assert_eq!(scroll_spy_section(5, 600., 0., 1400., lookup), 0);
        assert_eq!(scroll_spy_section(5, 600., 700., 1400., lookup), 2);
        assert_eq!(scroll_spy_section(5, 600., 1397., 1400., lookup), 4);
    }
}
