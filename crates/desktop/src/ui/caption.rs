// SPDX-License-Identifier: GPL-3.0-or-later
//! Integrated single-row Windows 11 custom title bar.
//!
//! Combines the Surtitle brand button, primary navigation tabs with a measured
//! [`NavIndicatorHost`] underline, a [`Role::TitleBar`] drag spacer, right-side
//! utility controls, and flush top-right `46x32px` native caption buttons
//! rendered in a `deferred` layer so window controls stay interactive above
//! modal scrims.
use super::{
    icon_motion::IconMotions,
    motion, motion_controls,
    nav_indicator::{
        NavBoundsSlot, NavIndicatorHost, NavIndicatorVariant, NavItemProbe, item_bounds_slots,
    },
    session::Route,
    style::{self, Button},
};
use gpui_kit::accesskit::Role;
use gpui_kit::assets::IconName;
use gpui_kit::base::{Popup, TestSupportExt, TestTextExt};
use gpui_kit::component::{
    ActiveTheme, GlobalState, Icon, Sizable, badge::Badge, button::ButtonVariants, menu::PopupMenu,
    spinner::Spinner, tooltip::Tooltip,
};
use gpui_kit::{
    Anchor, AnyElement, App, Entity, FocusHandle, FontWeight, Hsla, IntoElement, MouseButton,
    Pixels, SharedString, Window, WindowControlArea, deferred, div, prelude::*, px, rgb, white,
};
use std::{rc::Rc, time::Duration};

/// Height of the integrated single-row custom title bar in logical pixels.
pub(crate) const CAPTION_HEIGHT: f32 = 48.;

const CAPTION_BUTTON_WIDTH: f32 = 46.;
const CAPTION_BUTTON_HEIGHT: f32 = 32.;
const NAV_LABEL_WIDTH: f32 = 840.;
const MORE_MENU_WIDTH: f32 = 840.;
const ICON_RESUME_WIDTH: f32 = 900.;
const WORDMARK_WIDTH: f32 = 1000.;
const WIDE_UTILITY_WIDTH: f32 = 1160.;
const NAV_HEIGHT: f32 = 36.;
const COMPACT_TAB_WIDTH: f32 = 40.;

pub(super) fn uses_more_menu(width: Pixels) -> bool {
    width < px(MORE_MENU_WIDTH)
}

struct TabSurfaces {
    selected: Hsla,
    hovered: Hsla,
    review_count: Hsla,
}

impl TabSurfaces {
    fn new(cx: &App) -> Self {
        let flyout = style::surfaces(cx).flyout;
        let primary = cx.theme().primary;
        Self {
            selected: flyout.blend(primary.opacity(0.11)),
            hovered: flyout.blend(primary.opacity(0.07)),
            review_count: flyout.blend(primary.opacity(0.15)),
        }
    }
}

/// Activity indicator summary displayed on the title bar's `activity` button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TitleBarActivity {
    pub open: bool,
    pub running: usize,
    pub attention: usize,
    pub has_problem: bool,
    pub label: SharedString,
}

type Navigate = Rc<dyn Fn(Route, &mut Window, &mut App)>;
type ButtonAction = Rc<dyn Fn(&mut Window, &mut App)>;
type MoreAction = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Click handlers invoked by the title bar controls.
#[derive(Clone)]
pub(crate) struct TitleBarActions {
    pub on_navigate: Navigate,
    pub on_toggle_activity: ButtonAction,
    pub on_toggle_theme: ButtonAction,
    pub on_toggle_more: MoreAction,
}

/// Frame inputs supplied by [`super::DesktopView`] to render [`TitleBarRow`].
pub(crate) struct TitleBarProps<'a> {
    pub route: &'a Route,
    pub due: usize,
    pub ja: bool,
    pub resized: bool,
    pub navigation_focus: &'a [FocusHandle; 4],
    pub activity_focus: &'a FocusHandle,
    pub theme_focus: &'a FocusHandle,
    pub(super) notifications: &'a Entity<super::toasts::Notifications>,
    pub activity: TitleBarActivity,
    pub back_to_study: Option<(String, String)>,
    pub more_menu: Option<Entity<PopupMenu>>,
    pub actions: TitleBarActions,
}

/// Persistent state for the 48 px integrated title bar.
pub(crate) struct TitleBarRow {
    nav_bounds: NavBoundsSlot,
    icon_motions: IconMotions,
}

impl Default for TitleBarRow {
    fn default() -> Self {
        Self::new()
    }
}

impl TitleBarRow {
    /// Creates a new title bar row with empty tab-bounds slots and icon motion state.
    pub(crate) fn new() -> Self {
        Self {
            nav_bounds: item_bounds_slots(4),
            icon_motions: IconMotions::new(),
        }
    }

    /// Renders the 48 px single-row integrated title bar.
    ///
    /// Callers should omit this element while `window.is_fullscreen()` is true.
    pub(crate) fn render(
        &self,
        props: TitleBarProps<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let route_index = match props.route {
            Route::Library => Some(0),
            Route::Cards => Some(1),
            Route::Review => Some(2),
            Route::Settings => Some(3),
            _ => None,
        };
        let viewport = window.viewport_size();
        let narrow = viewport.width < px(WIDE_UTILITY_WIDTH);
        let more_menu = uses_more_menu(viewport.width);
        let icon_resume = viewport.width < px(ICON_RESUME_WIDTH);
        let surfaces = style::surfaces(cx);
        let theme = cx.theme();
        let text = |ja: &'static str, en: &'static str| if props.ja { ja } else { en };

        let nav_text_colors = {
            let primary = theme.primary;
            let muted = theme.muted_foreground;
            let color_duration = if props.resized || route_index.is_none() {
                Duration::ZERO
            } else {
                motion::COLOR
            };
            std::array::from_fn::<_, 4, _>(|index| {
                motion::color(
                    ("main-nav-text", index),
                    if route_index == Some(index) {
                        primary
                    } else {
                        muted
                    },
                    color_duration,
                    window,
                    cx,
                )
            })
        };

        let back_to_study = props
            .back_to_study
            .as_ref()
            .filter(|_| !matches!(props.route, Route::Study(_)));
        let back_to_study_reveal = motion::reveal(
            "back-to-study-reveal",
            back_to_study.is_some(),
            if props.resized {
                Duration::ZERO
            } else if back_to_study.is_some() {
                motion::ENTER
            } else {
                motion::EXIT
            },
            motion::resizing_easing(),
            window,
            cx,
        );

        let home_brand = self.render_brand(
            viewport.width < px(WORDMARK_WIDTH),
            text,
            &props.actions.on_navigate,
        );
        let nav_tabs = self.render_nav_tabs(
            route_index,
            props.due,
            viewport.width < px(NAV_LABEL_WIDTH),
            &nav_text_colors,
            props.navigation_focus,
            text,
            &props.actions.on_navigate,
            window,
            cx,
        );
        let utility_cluster = style::row()
            .flex_shrink_0()
            .gap(px(if narrow { 4. } else { 8. }))
            .when_some(back_to_study, |row, (media_id, media_title)| {
                let label = text("学習に戻る", "Back to Study");
                let on_back = Rc::clone(&props.actions.on_navigate);
                let media_id = media_id.clone();
                row.child(motion_controls::entrance_lift(
                    style::compact_button("back-to-study")
                        .ghost()
                        .when_else(
                            icon_resume,
                            |button| {
                                button
                                    .w(px(36.))
                                    .h(px(36.))
                                    .p_0()
                                    .icon(Icon::new(IconName::Play).size(px(17.)))
                                    .tooltip(format!("{label} · {media_title}"))
                            },
                            |button| {
                                button
                                    .px(px(8.))
                                    .label(if narrow {
                                        text("再開", "Resume")
                                    } else {
                                        label
                                    })
                                    .tooltip(media_title.clone())
                            },
                        )
                        .accessibility_label(label)
                        .accessibility_id("back-to-study")
                        .on_click(move |_, window, cx| {
                            on_back(Route::Study(media_id.clone()), window, cx);
                        }),
                    back_to_study_reveal,
                    4.,
                ))
            })
            .when_else(
                more_menu,
                |row| row.child(self.render_more(&props, text, cx)),
                |row| row.child(self.render_utilities(narrow, &props, text, cx)),
            );
        let caption_column = div()
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            // Keep caption controls above ModalHost scrims (priority 10) while
            // leaving the lower 16 px strip draggable inside the 48 px bar.
            .child(deferred(render_caption_buttons(window, cx)).with_priority(20))
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        GlobalState::suppress_text_selection(cx);
                    }),
            );

        div()
            .id("title-bar")
            .test_support()
            .h(px(CAPTION_HEIGHT))
            .flex_shrink_0()
            .w_full()
            .pl(px(if icon_resume {
                8.
            } else if narrow {
                12.
            } else {
                16.
            }))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(if narrow { 2. } else { 8. }))
            .border_b_1()
            .border_color(surfaces.flyout_border)
            .bg(surfaces.flyout)
            .capture_any_mouse_down(|event, window, cx| {
                if event.button == MouseButton::Left
                    && event.position.x
                        < window.viewport_size().width - px(3. * CAPTION_BUTTON_WIDTH)
                {
                    GlobalState::suppress_text_selection(cx);
                    #[cfg(windows)]
                    crate::desktop::arm_caption_drag(window, event.position);
                }
            })
            .child(home_brand)
            .child(nav_tabs)
            .child(props.notifications.clone())
            .child(utility_cluster)
            .child(caption_column)
    }

    fn render_brand(
        &self,
        icon_navigation: bool,
        text: impl Fn(&'static str, &'static str) -> &'static str,
        on_navigate: &Navigate,
    ) -> Button {
        let on_home = Rc::clone(on_navigate);
        Button::new("home-brand")
            .ghost()
            .accessibility_id("home-brand")
            .h(px(36.))
            .px(px(if icon_navigation { 4. } else { 6. }))
            .rounded(px(style::RADIUS_SM))
            .accessibility_label(text("Surtitle ホーム", "Surtitle home"))
            .child(
                style::row()
                    .gap(px(8.))
                    .child(style::brand())
                    .when(!icon_navigation, |row| {
                        row.child(
                            div()
                                .text_size(px(20.))
                                .font_weight(FontWeight::MEDIUM)
                                .child("surtitle"),
                        )
                    }),
            )
            .on_click(move |_, window, cx| on_home(Route::Library, window, cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_nav_tabs(
        &self,
        route_index: Option<usize>,
        due: usize,
        compact: bool,
        nav_text_colors: &[Hsla; 4],
        navigation_focus: &[FocusHandle; 4],
        text: impl Fn(&'static str, &'static str) -> &'static str,
        on_navigate: &Navigate,
        window: &mut Window,
        cx: &mut App,
    ) -> NavIndicatorHost {
        let surfaces = TabSurfaces::new(cx);
        let primary = cx.theme().primary;
        let transparent = cx.theme().transparent;
        let accent = cx.theme().accent;
        let spring = cx.theme().motion.spring_move;
        let keyboard_focus = window.last_input_was_keyboard();
        let current_page = text("現在のページ", "Current page");
        let routes = [
            (
                "library",
                text("作品", "Library"),
                Route::Library,
                IconName::LibraryBig,
            ),
            (
                "cards",
                text("学習ノート", "Study notebook"),
                Route::Cards,
                IconName::Layers,
            ),
            (
                "review",
                text("復習", "Review"),
                Route::Review,
                IconName::BookOpen,
            ),
            (
                "settings",
                text("設定", "Settings"),
                Route::Settings,
                IconName::Settings2,
            ),
        ];

        let tabs_row = style::row()
            .h_full()
            .flex_shrink_0()
            .gap(px(
                if window.viewport_size().width < px(WIDE_UTILITY_WIDTH) {
                    2.
                } else {
                    4.
                },
            ))
            .children(routes.into_iter().enumerate().map(
                |(focus_index, (id, label, route, icon))| {
                    let selected = route_index == Some(focus_index);
                    let text_color = nav_text_colors[focus_index];
                    let focus = &navigation_focus[focus_index];
                    let review = id == "review";
                    let name = if review && due > 0 {
                        format!("{label}{}{due}{}", text("、", ", "), text("件", " due"))
                    } else {
                        label.to_owned()
                    };
                    let tooltip_name = SharedString::from(name.clone());
                    let icon = self.icon_motions.moving_icon(
                        id,
                        icon,
                        Some(text_color),
                        Some(px(17.)),
                        cx,
                    );
                    let focused_tooltip = (compact && keyboard_focus && focus.is_focused(window))
                        .then(|| navigation_tooltip(tooltip_name.clone(), window, cx));
                    let on_tab = Rc::clone(on_navigate);
                    let button = Button::new(id)
                        .ghost()
                        .track_focus(focus)
                        .focus_ring(keyboard_focus)
                        .surface_colors(transparent, surfaces.hovered, accent)
                        .text_color(text_color)
                        .h(px(NAV_HEIGHT))
                        .rounded(px(10.))
                        .px(px(8.))
                        .when(compact, |button| button.w(px(COMPACT_TAB_WIDTH)).p_0())
                        .toggled(selected)
                        .accessibility_label(if selected {
                            format!("{name} ({current_page})")
                        } else {
                            name
                        })
                        .child(
                            style::row()
                                .gap(px(
                                    if window.viewport_size().width < px(WIDE_UTILITY_WIDTH) {
                                        4.
                                    } else {
                                        6.
                                    },
                                ))
                                .text_size(px(style::TEXT_LABEL))
                                .font_weight(FontWeight::MEDIUM)
                                .whitespace_nowrap()
                                .child(
                                    div()
                                        .when(review && compact && due > 0, |icon| {
                                            icon.mt(px(10.)).mr(px(12.))
                                        })
                                        .child(icon),
                                )
                                .when(!compact, |row| {
                                    row.child(
                                        div()
                                            .id(("title-navigation-label", focus_index))
                                            .test_support()
                                            .test_text(label)
                                            .child(label),
                                    )
                                })
                                .when(review && !compact && due > 0, |row| {
                                    row.child(count_badge(
                                        "title-review-count",
                                        due,
                                        false,
                                        primary,
                                        surfaces.review_count,
                                    ))
                                }),
                        )
                        .when(review && compact && due > 0, |button| {
                            button
                                .relative()
                                .child(div().absolute().top_0().right_0().child(count_badge(
                                    "title-review-count",
                                    due,
                                    true,
                                    primary,
                                    surfaces.review_count,
                                )))
                        })
                        .accessibility_id(format!("nav-{id}"))
                        .on_click(move |_, window, cx| on_tab(route.clone(), window, cx));
                    let probed = div()
                        .relative()
                        .h_full()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .id(("title-navigation-item", focus_index))
                                .flex()
                                .rounded(px(10.))
                                .when(selected, |tab| tab.bg(surfaces.selected))
                                .when(compact, |tab| {
                                    tab.tooltip(move |window, cx| {
                                        navigation_tooltip(tooltip_name.clone(), window, cx)
                                    })
                                })
                                .child(button),
                        )
                        .child(self.icon_motions.icon_probe(id))
                        .when_some(focused_tooltip, |item, tooltip| {
                            item.child(deferred(
                                div().absolute().left_0().top(px(NAV_HEIGHT)).child(tooltip),
                            ))
                        });
                    NavItemProbe::new(focus_index, self.nav_bounds.clone(), probed)
                },
            ));

        NavIndicatorHost::horizontal(
            "main-nav-indicator",
            tabs_row,
            self.nav_bounds.clone(),
            route_index,
            primary,
            spring,
        )
        .variant(NavIndicatorVariant::Underline {
            thickness: 3.0,
            outset: if compact { -10.0 } else { -8.0 },
            edge_margin: 0.0,
            bottom_offset: 7.0,
            radius: 1.5,
        })
    }

    fn render_utilities(
        &self,
        narrow: bool,
        props: &TitleBarProps<'_>,
        text: impl Fn(&'static str, &'static str) -> &'static str,
        cx: &App,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let activity = &props.activity;
        let activity_glyph = if activity.running > 0 && !activity.has_problem {
            Spinner::new()
                .icon(Icon::new(IconName::RefreshCw))
                .with_size(px(17.))
                .into_any_element()
        } else {
            let icon_color = if activity.has_problem {
                Some(theme.danger)
            } else if activity.attention > 0 {
                Some(theme.warning)
            } else {
                None
            };
            self.icon_motions.moving_icon(
                "activity",
                IconName::Activity,
                icon_color,
                Some(px(17.)),
                cx,
            )
        };
        let on_activity = Rc::clone(&props.actions.on_toggle_activity);
        let activity_button = style::button("activity")
            .ghost()
            .px(px(10.))
            .when(narrow, |button| button.w(px(36.)).h(px(36.)).p_0())
            .toggled(activity.open)
            .when(activity.open, |button| button.text_color(theme.primary))
            .track_focus(props.activity_focus)
            .accessibility_label(activity.label.clone())
            .tooltip(activity.label.clone())
            .child(if narrow {
                compact_activity_icon(activity, activity_glyph, cx).into_any_element()
            } else {
                style::row()
                    .gap(px(8.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(activity_badge(activity, activity_glyph, cx))
                    .child(text("処理状況", "Activity"))
                    .into_any_element()
            })
            .accessibility_id("nav-activity")
            .on_click(move |_, window, cx| on_activity(window, cx));

        let theme_label = text("テーマを切り替える", "Toggle theme");
        let on_theme = Rc::clone(&props.actions.on_toggle_theme);
        let theme_button = style::button("theme-toggle")
            .ghost()
            .track_focus(props.theme_focus)
            .accessibility_id("theme-toggle")
            .w(px(36.))
            .h(px(36.))
            .p_0()
            .rounded(px(style::RADIUS_SM))
            .accessibility_label(theme_label)
            .tooltip(theme_label)
            .child(self.icon_motions.moving_icon(
                "theme-toggle",
                theme_icon(cx),
                None,
                Some(px(18.)),
                cx,
            ))
            .on_click(move |_, window, cx| on_theme(window, cx));

        style::row()
            .flex_shrink_0()
            .gap(px(if narrow { 4. } else { 8. }))
            .child(
                div()
                    .relative()
                    .child(activity_button)
                    .child(self.icon_motions.icon_probe("activity")),
            )
            .child(
                div()
                    .relative()
                    .child(theme_button)
                    .child(self.icon_motions.icon_probe("theme-toggle")),
            )
    }

    fn render_more(
        &self,
        props: &TitleBarProps<'_>,
        text: impl Fn(&'static str, &'static str) -> &'static str,
        cx: &App,
    ) -> impl IntoElement {
        let activity = &props.activity;
        let more_label = text("その他", "More");
        let label: SharedString =
            if activity.running > 0 || activity.attention > 0 || activity.has_problem {
                format!("{more_label} · {}", activity.label).into()
            } else {
                more_label.into()
            };
        let glyph = Icon::new(IconName::Ellipsis)
            .size(px(18.))
            .into_any_element();
        let open = props.more_menu.is_some();
        let on_more = Rc::clone(&props.actions.on_toggle_more);
        let trigger = style::button("title-bar-more")
            .ghost()
            .w(px(36.))
            .h(px(36.))
            .p_0()
            .rounded(px(style::RADIUS_SM))
            .track_focus(props.activity_focus)
            .accessibility_id("title-bar-more")
            .accessibility_label(label)
            .aria_expanded(open)
            .tooltip(more_label)
            .toggled(open)
            .child(activity_badge(activity, glyph, cx))
            .on_click(move |_, window, cx| {
                on_more(open, window, cx);
            });
        Popup::new("title-bar-more-popup", trigger)
            .anchor(Anchor::TopRight)
            .offset(px(8.))
            .when_some(props.more_menu.clone(), |popup, menu| popup.content(menu))
    }
}

pub(super) fn theme_icon(cx: &App) -> IconName {
    if cx.theme().mode.is_dark() {
        IconName::Sun
    } else {
        IconName::Moon
    }
}

fn navigation_tooltip(label: SharedString, window: &mut Window, cx: &mut App) -> gpui_kit::AnyView {
    Tooltip::element(move |_, _| {
        div()
            .id("title-navigation-tooltip")
            .test_support()
            .role(Role::Label)
            .aria_label(label.clone())
            .child(label.clone())
    })
    .build(window, cx)
}

fn count_badge(
    id: &'static str,
    count: usize,
    compact: bool,
    foreground: Hsla,
    background: Hsla,
) -> impl IntoElement {
    let height = px(if compact { 14. } else { 18. });
    let label = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    div()
        .id(id)
        .test_support()
        .min_w(height)
        .px(px(if compact { 2. } else { 4. }))
        .flex_none()
        .h(height)
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(background)
        .text_color(foreground)
        .text_size(px(if compact { 10. } else { 11. }))
        .line_height(height)
        .font_features(style::tabular_numbers())
        .child(div().test_text(label.clone()).child(label))
}

fn compact_activity_icon(
    activity: &TitleBarActivity,
    glyph: AnyElement,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let (ink, surface) = if activity.has_problem {
        (theme.danger, *theme.tokens.button_danger)
    } else if activity.attention > 0 {
        (theme.warning, *theme.tokens.button_warning)
    } else {
        (theme.primary, theme.accent)
    };
    let marked = activity.running > 0 || activity.attention > 0 || activity.has_problem;
    div()
        .relative()
        .size(px(36.))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .when(marked, |glyph| glyph.mt(px(10.)).mr(px(10.)))
                .child(glyph),
        )
        .when(marked, |control| {
            control.child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .child(if activity.running > 0 {
                        count_badge("title-activity-count", activity.running, true, ink, surface)
                            .into_any_element()
                    } else {
                        div()
                            .id("title-activity-attention")
                            .test_support()
                            .size(px(8.))
                            .rounded_full()
                            .bg(ink)
                            .into_any_element()
                    }),
            )
        })
}

fn activity_badge(activity: &TitleBarActivity, glyph: AnyElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let color = if activity.has_problem {
        theme.danger
    } else if activity.attention > 0 {
        theme.warning
    } else {
        theme.primary
    };
    if activity.running > 0 {
        Badge::new()
            .count(activity.running)
            .max(99)
            .color(color)
            .child(glyph)
            .into_any_element()
    } else if activity.has_problem || activity.attention > 0 {
        Badge::new()
            .dot()
            .color(color)
            .child(glyph)
            .into_any_element()
    } else {
        glyph
    }
}

fn render_caption_buttons(window: &Window, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let ink = theme.foreground;
    let plain_hover = theme.secondary_hover;
    let plain_active = theme.secondary_active;
    let plain_fg = theme.secondary_foreground;
    let close_bg: Hsla = rgb(0xc42b1c).into();
    let close_fg = white();

    let caption_button = |id: &'static str,
                          area: WindowControlArea,
                          glyph: IconName,
                          hover_bg: Hsla,
                          active_bg: Hsla,
                          hover_fg: Hsla| {
        div()
            .id(id)
            .test_support()
            .relative()
            .flex_shrink_0()
            .w(px(CAPTION_BUTTON_WIDTH))
            .h(px(CAPTION_BUTTON_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .text_color(ink)
            .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
            .active(move |s| s.bg(active_bg).text_color(hover_fg))
            .window_control_area(area)
            .child(Icon::new(glyph).small())
    };

    let (max_id, max_glyph) = if window.is_maximized() {
        ("restore", IconName::WindowRestore)
    } else {
        ("maximize", IconName::WindowMaximize)
    };

    div()
        .flex()
        .flex_row()
        .h(px(CAPTION_BUTTON_HEIGHT))
        .child(caption_button(
            "minimize",
            WindowControlArea::Min,
            IconName::WindowMinimize,
            plain_hover,
            plain_active,
            plain_fg,
        ))
        .child(caption_button(
            max_id,
            WindowControlArea::Max,
            max_glyph,
            plain_hover,
            plain_active,
            plain_fg,
        ))
        .child(caption_button(
            "close",
            WindowControlArea::Close,
            IconName::WindowClose,
            close_bg,
            close_bg,
            close_fg,
        ))
}

#[cfg(test)]
mod tests {
    use super::{
        CAPTION_BUTTON_HEIGHT, CAPTION_BUTTON_WIDTH, CAPTION_HEIGHT, COMPACT_TAB_WIDTH, NAV_HEIGHT,
        TabSurfaces, TitleBarActions, TitleBarActivity, TitleBarProps, TitleBarRow, style,
    };
    use crate::ui::session::Route;
    use gpui_kit::accesskit::Role;
    use gpui_kit::base::Root;
    use gpui_kit::component::{ActiveTheme, GlobalState, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Context, FocusHandle, Render, TestAppContext, Window, div, prelude::*, px,
        size,
    };
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        time::Duration,
    };

    #[gpui_kit::test]
    fn title_bar_tab_text_meets_wcag_aa_contrast(cx: &mut TestAppContext) {
        cx.update(|app| {
            gpui_kit::init(app);
            style::init(app);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, app);
                let theme = app.theme();
                let surfaces = TabSurfaces::new(app);
                for (state, foreground, background) in [
                    ("selected", theme.primary, surfaces.selected),
                    ("newly selected", theme.muted_foreground, surfaces.selected),
                    ("hovered", theme.muted_foreground, surfaces.hovered),
                    ("hovered selected", theme.primary, surfaces.hovered),
                    ("review count", theme.primary, surfaces.review_count),
                    ("activity count", theme.primary, theme.accent),
                    (
                        "activity needs attention",
                        theme.warning,
                        *theme.tokens.button_warning,
                    ),
                    (
                        "activity problem",
                        theme.danger,
                        *theme.tokens.button_danger,
                    ),
                ] {
                    let ratio = style::contrast_ratio(foreground, background);
                    assert!(ratio >= 4.5, "{mode:?} {state} has contrast {ratio:.3}:1");
                }
            }
        });
    }

    struct TitleBarFixture {
        title_bar: TitleBarRow,
        notifications: gpui_kit::Entity<crate::ui::toasts::Notifications>,
        route: Route,
        due: usize,
        ja: bool,
        back_to_study: Option<(String, String)>,
        activity_open: bool,
        running: usize,
        attention: usize,
        activity_problem: bool,
        navigation_focus: [FocusHandle; 4],
        activity_focus: FocusHandle,
        theme_focus: FocusHandle,
        last_route: Rc<RefCell<Option<Route>>>,
        toggled_activity: Rc<Cell<usize>>,
        toggled_theme: Rc<Cell<usize>>,
    }

    impl TitleBarFixture {
        fn new(cx: &mut Context<Self>) -> Self {
            Self {
                title_bar: TitleBarRow::new(),
                notifications: cx.new(|cx| crate::ui::toasts::Notifications::new(false, cx)),
                route: Route::Library,
                due: 3,
                ja: false,
                back_to_study: Some(("media-1".into(), "Lesson 1".into())),
                activity_open: false,
                running: 0,
                attention: 0,
                activity_problem: false,
                navigation_focus: std::array::from_fn(|_| cx.focus_handle()),
                activity_focus: cx.focus_handle(),
                theme_focus: cx.focus_handle(),
                last_route: Rc::new(RefCell::new(None)),
                toggled_activity: Rc::new(Cell::new(0)),
                toggled_theme: Rc::new(Cell::new(0)),
            }
        }
    }

    impl Render for TitleBarFixture {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let last_route = Rc::clone(&self.last_route);
            let toggled_activity = Rc::clone(&self.toggled_activity);
            let toggled_theme = Rc::clone(&self.toggled_theme);
            let actions = TitleBarActions {
                on_navigate: Rc::new(move |route, _, _| {
                    *last_route.borrow_mut() = Some(route);
                }),
                on_toggle_activity: Rc::new(move |_, _| {
                    toggled_activity.set(toggled_activity.get() + 1);
                }),
                on_toggle_theme: Rc::new(move |_, _| {
                    toggled_theme.set(toggled_theme.get() + 1);
                }),
                on_toggle_more: Rc::new(|_, _, _| {}),
            };
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.title_bar.render(
                    TitleBarProps {
                        route: &self.route,
                        due: self.due,
                        ja: self.ja,
                        resized: false,
                        navigation_focus: &self.navigation_focus,
                        activity_focus: &self.activity_focus,
                        theme_focus: &self.theme_focus,
                        notifications: &self.notifications,
                        activity: TitleBarActivity {
                            open: self.activity_open,
                            running: self.running,
                            attention: self.attention,
                            has_problem: self.activity_problem,
                            label: if self.ja {
                                format!(
                                    "処理状況を開く。{} 件の処理を実行中。{} 件の確認が必要です。",
                                    self.running, self.attention
                                )
                                .into()
                            } else {
                                format!(
                                "Open activity. {} operations running. {} items need attention.",
                                self.running, self.attention
                            )
                            .into()
                            },
                        },
                        back_to_study: self.back_to_study.clone(),
                        more_menu: None,
                        actions,
                    },
                    window,
                    cx,
                ))
        }
    }

    const TITLE_WIDTHS: [f32; 12] = [
        839., 840., 849., 850., 899., 900., 999., 1000., 1024., 1159., 1160., 1600.,
    ];

    #[gpui_kit::test]
    fn notification_width_changes_only_the_drag_gap(cx: &mut TestAppContext) {
        cx.update(|app| {
            gpui_kit::init(app);
            style::init(app);
            app.set_reduce_motion(true);
        });
        let view = cx.new(TitleBarFixture::new);
        let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
        let handle = visual.update(|window, _| window.window_handle());
        let controls = [
            "home-brand",
            "library",
            "cards",
            "review",
            "settings",
            "back-to-study",
            "activity",
            "theme-toggle",
            "title-bar-more",
            "minimize",
            "maximize",
            "close",
        ];
        for width in TITLE_WIDTHS {
            visual.simulate_window_resize(handle, size(px(width), px(443.)));
            for ja in [false, true] {
                for mode in [ThemeMode::Dark, ThemeMode::Light] {
                    visual.update(|window, app| {
                        Theme::change(mode, Some(window), app);
                        let notices = view.update(app, |fixture, cx| {
                            fixture.ja = ja;
                            fixture.due = 123;
                            cx.notify();
                            fixture.notifications.clone()
                        });
                        let text = if ja { "保存しました" } else { "Saved" };
                        let mut before = None;
                        for message in [text, &text.repeat(30)] {
                            notices.update(app, |notices, cx| {
                                notices.set_locale(ja, cx);
                                notices.push(
                                    crate::ui::toasts::ToastKind::Success,
                                    None,
                                    message,
                                    time::OffsetDateTime::UNIX_EPOCH,
                                    cx,
                                );
                            });
                            window.render_frame(app);
                            let positions =
                                controls.map(|id| window.try_find(id).map(|node| node.bounds()));
                            let button = window.find("notifications").bounds();
                            let drag = window.find("title-bar-drag").bounds();
                            assert!(drag.left() >= window.find("settings").bounds().right());
                            assert!(drag.size.width >= px(16.));
                            assert_eq!(drag.right(), button.left());
                            assert!(button.right() <= window.find("back-to-study").bounds().left());
                            assert_eq!(window.find("close").bounds().right(), px(width));
                            if let Some((old, right)) = before {
                                assert_eq!(positions, old);
                                assert_eq!(button.right(), right);
                            }
                            before = Some((positions, button.right()));
                            let summary = window.try_find("notification-summary");
                            let available = button.right() - drag.left() - px(16.);
                            assert_eq!(
                                summary.is_some(),
                                available >= px(120.),
                                "{width}px, Japanese={ja}, available={available:?}"
                            );
                            if let Some(summary) = summary {
                                assert!(summary.bounds().size.height <= button.size.height);
                                assert!(summary.bounds().right() <= button.right());
                                assert!(button.size.width <= px(320.));
                                assert!(message != text || button.size.width < px(140.));
                            } else {
                                assert_eq!(button.size.width, px(36.));
                            }
                        }
                    });
                }
            }
        }
    }

    #[gpui_kit::test]
    fn navigation_shows_full_labels_from_840_and_fits_review_count_to_content(
        cx: &mut TestAppContext,
    ) {
        cx.update(|app| {
            gpui_kit::init(app);
            style::init(app);
            app.set_reduce_motion(true);
        });
        let view = cx.new(TitleBarFixture::new);
        let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
        let handle = visual.update(|window, _| window.window_handle());
        let tabs = ["library", "cards", "review", "settings"];
        for width in TITLE_WIDTHS {
            visual.simulate_window_resize(handle, size(px(width), px(443.)));
            for ja in [false, true] {
                visual.update(|window, app| {
                    Theme::change(
                        if ja {
                            ThemeMode::Dark
                        } else {
                            ThemeMode::Light
                        },
                        Some(window),
                        app,
                    );
                    let mut before: Option<[_; 4]> = None;
                    for due in [0, 1, 12, 123] {
                        view.update(app, |fixture, cx| {
                            fixture.ja = ja;
                            fixture.due = due;
                            cx.notify();
                        });
                        window.render_frame(app);
                        let bounds = tabs.map(|id| window.find(id).bounds());
                        if let Some(previous) = before {
                            if width < 840. {
                                assert_eq!(bounds, previous);
                            } else {
                                assert_eq!(bounds[..2], previous[..2]);
                                assert_eq!(bounds[2].left(), previous[2].left());
                                assert!(bounds[2].size.width > previous[2].size.width,
                                    "{width}px, Japanese={ja}, due={due}, {bounds:?}");
                                assert_eq!(bounds[3].left() - bounds[2].right(),
                                    previous[3].left() - previous[2].right());
                            }
                        }
                        before = Some(bounds);
                        for (index, (id, bounds)) in tabs.into_iter().zip(bounds).enumerate() {
                            assert!(window.find(id).visible());
                            assert_eq!(bounds.size.height, px(NAV_HEIGHT));
                            let label = window.try_find(("title-navigation-label", index));
                            if width < 840. {
                                assert_eq!(bounds.size.width, px(COMPACT_TAB_WIDTH));
                                assert!(label.is_none());
                            } else {
                                let names = if ja {
                                    ["作品", "学習ノート", "復習", "設定"]
                                } else {
                                    ["Library", "Study notebook", "Review", "Settings"]
                                };
                                let label = label.expect("wide tab shows its full label").bounds();
                                assert!(label.left() >= bounds.left() + px(8.));
                                assert!(label.right() <= bounds.right() - px(8.));
                                let id = gpui_kit::ElementId::from(("title-navigation-label", index));
                                assert!(gpui_kit::base::test_support::texts(window)
                                    .into_iter()
                                    .any(|text| text.visible()
                                        && text.text() == names[index]
                                        && text.path().contains(&id)));
                            }
                        }
                        let drag = window.find("title-bar-drag").bounds().size.width;
                        assert!(drag >= px(16.));
                        let notifications = window.find("notifications").bounds();
                        assert_eq!(notifications.size.width, px(36.));
                        assert!(notifications.left() >= window.find("title-bar-drag").bounds().right());
                        assert!(notifications.right() <= window.find("back-to-study").bounds().left());
                        assert_eq!(
                            window.find("close").bounds().right(), px(width),
                            "Japanese={ja}, due={due}; tabs={bounds:?}, brand={:?}, drag={:?}, back={:?}, activity={:?}, theme={:?}",
                            window.find("home-brand").bounds(),
                            window.find("title-bar-drag").bounds(),
                            window.find("back-to-study").bounds(),
                            window.try_find("activity").map(|node|node.bounds()),
                            window.try_find("theme-toggle").map(|node|node.bounds()),
                        );
                        let badge = window.try_find("title-review-count");
                        assert_eq!(badge.is_some(), due > 0);
                        if let Some(badge) = badge {
                            assert!(badge.bounds().right() <= bounds[2].right());
                            assert!(badge.bounds().top() >= bounds[2].top());
                        } else if width >= 840. {
                            let label = window.find(("title-navigation-label", 2_usize)).bounds();
                            assert!(bounds[2].right() - label.right() <= px(10.));
                        }
                        assert!(window.find("back-to-study").visible());
                        assert_eq!(window.try_find("title-bar-more").is_some(), width < 840.);
                        assert_eq!(window.try_find("activity").is_some(), width >= 840.);
                        if due == 123 && [840., 849.].contains(&width) {
                            let measured = bounds.map(|tab| tab.size.width);
                            eprintln!("width={width}, Japanese={ja}, tab widths={measured:?}, drag={drag:?}");
                        }
                        let full_name = if due == 0 {
                            if ja {
                                "復習".to_owned()
                            } else {
                                "Review".to_owned()
                            }
                        } else if ja {
                            format!("復習、{due}件")
                        } else {
                            format!("Review, {due} due")
                        };
                        assert_eq!(window.find("review").label(), Some(full_name.as_str()));
                    }
                });
            }
        }
    }

    #[gpui_kit::test]
    fn direct_caption_icons_fit_840_with_maximum_counts_and_accept_keyboard_input(
        cx: &mut TestAppContext,
    ) {
        cx.update(|app| {
            gpui_kit::init(app);
            style::init(app);
            app.set_reduce_motion(true);
        });
        let view = cx.new(TitleBarFixture::new);
        let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
        let handle = visual.update(|window, _| window.window_handle());
        let direct = ["back-to-study", "activity", "theme-toggle"];
        for width in [840., 849.] {
            visual.simulate_window_resize(handle, size(px(width), px(443.)));
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                for ja in [false, true] {
                    visual.update(|window, app| {
                        Theme::change(mode, Some(window), app);
                        view.update(app, |fixture, cx| {
                            fixture.ja = ja;
                            fixture.due = 123;
                            fixture.running = 0;
                            fixture.attention = 0;
                            fixture.activity_problem = false;
                            cx.notify();
                        });
                        window.blur(app);
                        window.render_frame(app);
                        let initial = direct.map(|id| window.find(id).bounds());
                        let drag = window.find("title-bar-drag").bounds();
                        let review = window.find("review").bounds();
                        assert_eq!(window.find("close").bounds().right(), px(width));
                        assert!(window.try_find("title-bar-more").is_none());
                        assert!(drag.size.width >= px(16.));
                        assert!(drag.right() <= initial[0].left());
                        assert!(initial[2].right() <= window.find("minimize").bounds().left());
                        assert!(
                            initial
                                .windows(2)
                                .all(|pair| pair[0].right() <= pair[1].left())
                        );
                        for (id, bounds) in direct.into_iter().zip(initial) {
                            assert!(window.find(id).visible());
                            assert_eq!(bounds.size, size(px(36.), px(36.)));
                        }
                        for (running, attention, problem) in [
                            (1, 0, false),
                            (12, 0, false),
                            (123, 7, false),
                            (123, 7, true),
                            (0, 7, false),
                            (0, 0, false),
                        ] {
                            view.update(app, |fixture, cx| {
                                fixture.running = running;
                                fixture.attention = attention;
                                fixture.activity_problem = problem;
                                cx.notify();
                            });
                            window.render_frame(app);
                            assert_eq!(direct.map(|id| window.find(id).bounds()), initial);
                            assert_eq!(window.find("title-bar-drag").bounds(), drag);
                            assert_eq!(window.find("review").bounds(), review);
                            let activity_name = window.find("activity");
                            let activity_name = activity_name.label().unwrap();
                            assert!(activity_name.contains(&running.to_string()));
                            assert!(activity_name.contains(&attention.to_string()));
                            if running > 99 {
                                let marker = window.find("title-activity-count").bounds();
                                let actual = gpui_kit::base::test_support::texts(window)
                                    .into_iter()
                                    .find(|text| {
                                        text.text() == "99+"
                                            && text.path().contains(&"title-activity-count".into())
                                    })
                                    .expect("Activity count text is painted");
                                assert!(actual.visible());
                                assert!(actual.bounds().left() >= marker.left());
                                assert!(actual.bounds().right() <= marker.right());
                                assert!(marker.left() >= initial[1].left());
                                assert!(marker.right() <= initial[1].right());
                                assert!(marker.top() >= initial[1].top());
                                assert!(marker.bottom() <= initial[1].bottom());
                                let theme = app.theme();
                                let tint = if problem {
                                    *theme.tokens.button_danger
                                } else {
                                    *theme.tokens.button_warning
                                };
                                let scale = window.scale_factor();
                                assert!(window.painted_quads().iter().any(|quad| {
                                    quad.background.as_solid() == Some(tint)
                                        && (px(quad.bounds.origin.x.0 / scale) - marker.left())
                                            .abs()
                                            <= px(1.)
                                        && (px(quad.bounds.origin.y.0 / scale) - marker.top()).abs()
                                            <= px(1.)
                                        && (px(quad.bounds.size.width.0 / scale)
                                            - marker.size.width)
                                            .abs()
                                            <= px(1.)
                                        && (px(quad.bounds.size.height.0 / scale)
                                            - marker.size.height)
                                            .abs()
                                            <= px(1.)
                                }));
                            }
                            assert_eq!(
                                window.try_find("title-activity-attention").is_some(),
                                running == 0 && attention > 0,
                            );
                        }
                        for id in direct {
                            for _ in 0..14 {
                                window.press("tab", app);
                                if window.find(id).focused() == Some(true) {
                                    break;
                                }
                            }
                            assert_eq!(window.find(id).focused(), Some(true), "{id}");
                            if id == "activity" {
                                view.update(app, |fixture, cx| {
                                    fixture.running = 123;
                                    fixture.attention = 7;
                                    cx.notify();
                                });
                                window.render_frame(app);
                                assert_eq!(window.find(id).focused(), Some(true));
                                assert_eq!(window.find(id).bounds(), initial[1]);
                            }
                            let state = view.read(app);
                            let activity = state.toggled_activity.get();
                            let theme = state.toggled_theme.get();
                            window.press("enter", app);
                            let state = view.read(app);
                            match id {
                                "activity" => {
                                    assert_eq!(state.toggled_activity.get(), activity + 1)
                                }
                                "theme-toggle" => assert_eq!(state.toggled_theme.get(), theme + 1),
                                _ => assert_eq!(
                                    *state.last_route.borrow(),
                                    Some(Route::Study("media-1".into()))
                                ),
                            }
                        }
                        eprintln!(
                            "width={width}, Japanese={ja}, {mode:?}, direct={initial:?}, drag={:?}",
                            drag.size.width
                        );
                    });
                }
            }
        }
    }

    #[gpui_kit::test]
    fn compact_navigation_tooltips_follow_pointer_and_keyboard_focus(cx: &mut TestAppContext) {
        cx.update(|app| {
            gpui_kit::init(app);
            style::init(app);
            app.set_reduce_motion(true);
        });
        let view = cx.new(TitleBarFixture::new);
        let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
        let handle = visual.update(|window, _| window.window_handle());
        visual.simulate_window_resize(handle, size(px(839.), px(443.)));
        for (ja, hover_name, focus_name) in [
            (false, "Study notebook", "Settings"),
            (true, "学習ノート", "設定"),
        ] {
            visual.update(|window, app| {
                view.update(app, |fixture, cx| {
                    fixture.ja = ja;
                    cx.notify();
                });
                window.blur(app);
                window.render_frame(app);
                window.hover("title-bar-drag", app);
                window.hover("cards", app);
            });
            visual.executor().advance_clock(Duration::from_secs(1));
            visual.run_until_parked();
            visual.update(|window, app| {
                window.render_frame(app);
                let tooltip = window.find("title-navigation-tooltip");
                assert!(tooltip.visible());
                assert_eq!(tooltip.label(), Some(hover_name));
                window.hover("title-bar-drag", app);
            });
            visual.executor().advance_clock(Duration::from_secs(1));
            visual.run_until_parked();
            visual.update(|window, app| {
                for _ in 0..10 {
                    window.press("tab", app);
                    if window.find("settings").focused() == Some(true) {
                        break;
                    }
                }
                assert_eq!(window.find("settings").focused(), Some(true));
                let tooltip = window.find("title-navigation-tooltip");
                assert!(tooltip.visible());
                assert_eq!(tooltip.label(), Some(focus_name));
                assert!(tooltip.bounds().top() >= window.find("settings").bounds().bottom());
                window.press("tab", app);
                assert!(window.try_find("title-navigation-tooltip").is_none());
            });
        }
    }

    #[gpui_kit::test]
    fn title_bar_distinguishes_selected_hovered_and_keyboard_focused_tabs(cx: &mut TestAppContext) {
        cx.update(|app| {
            gpui_kit::init(app);
            style::init(app);
            app.set_reduce_motion(true);
        });
        let view = cx.new(TitleBarFixture::new);
        let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
        let handle = visual.update(|window, _| window.window_handle());
        visual.simulate_window_resize(handle, size(px(1280.), px(800.)));

        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for ja in [false, true] {
                visual.update(|window, app| {
                    Theme::change(mode, Some(window), app);
                    view.update(app, |fixture, cx| {
                        fixture.ja = ja;
                        cx.notify();
                    });
                    window.blur(app);
                    window.render_frame(app);
                    window.hover("cards", app);
                    for _ in 0..10 {
                        window.press("tab", app);
                        if window.find("review").focused() == Some(true) {
                            break;
                        }
                    }
                    let selected = window.find("library");
                    let hovered = window.find("cards");
                    let focused = window.find("review");
                    assert_eq!(
                        selected.label(),
                        Some(if ja {
                            "作品 (現在のページ)"
                        } else {
                            "Library (Current page)"
                        })
                    );
                    assert_eq!(
                        hovered.label(),
                        Some(if ja {
                            "学習ノート"
                        } else {
                            "Study notebook"
                        })
                    );
                    assert_eq!(
                        focused.label(),
                        Some(if ja { "復習、3件" } else { "Review, 3 due" })
                    );
                    assert_eq!(focused.focused(), Some(true), "{mode:?}, Japanese={ja}");

                    let scale = window.scale_factor();
                    let quads = window.painted_quads();
                    let centered_on =
                        |quad: &gpui_kit::Quad, bounds: gpui_kit::Bounds<gpui_kit::Pixels>| {
                            let center = quad.bounds.center();
                            (px(center.x.0 / scale) - bounds.center().x).abs() <= px(1.)
                                && (px(center.y.0 / scale) - bounds.center().y).abs() <= px(1.)
                        };
                    let surfaces = TabSurfaces::new(app);
                    assert!(
                        quads.iter().any(|quad| {
                            centered_on(quad, selected.bounds())
                                && quad.background.as_solid() == Some(surfaces.selected)
                        }),
                        "selected tab has a distinct fill in {mode:?}, Japanese={ja}"
                    );
                    assert!(
                        quads.iter().any(|quad| {
                            centered_on(quad, hovered.bounds())
                                && quad.background.as_solid() == Some(surfaces.hovered)
                        }),
                        "hovered tab has a distinct fill in {mode:?}, Japanese={ja}"
                    );
                    assert!(
                        quads.iter().any(|quad| {
                            centered_on(quad, focused.bounds())
                                && quad.border_widths.top.0 > 0.
                                && quad.border_color.a > 0.
                                && gpui_kit::Hsla {
                                    a: 1.,
                                    ..quad.border_color
                                } == app.theme().ring
                        }),
                        "keyboard-focused tab has an outline in {mode:?}, Japanese={ja}"
                    );
                });
            }
        }
    }

    #[gpui_kit::test]
    fn title_bar_renders_single_row_chrome_caption_buttons_and_settles_indicator(
        cx: &mut TestAppContext,
    ) {
        cx.update(|app| {
            gpui_kit::init(app);
            crate::ui::style::init(app);
            app.set_reduce_motion(false);
        });
        let view = cx.new(TitleBarFixture::new);
        let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
        let handle = visual.update(|window, _| window.window_handle());
        visual.simulate_window_resize(handle, size(px(1280.), px(800.)));

        visual.update(|window, app| {
            window.render_frame(app);
            let bar = window.find("title-bar").bounds();
            assert_eq!(bar.size.height, px(CAPTION_HEIGHT));
            assert_eq!(bar.size.width, px(1280.));

            let drag = window.find("title-bar-drag");
            assert_eq!(drag.role(), Some(Role::TitleBar));
            assert!(drag.bounds().size.width >= px(16.));
            assert_eq!(drag.bounds().size.height, px(CAPTION_HEIGHT - 1.));

            // Flush top-right 46x32px caption buttons.
            let min = window.find("minimize").bounds();
            let max = window.find("maximize").bounds();
            let close = window.find("close").bounds();
            for button in [min, max, close] {
                assert_eq!(button.size.width, px(CAPTION_BUTTON_WIDTH));
                assert_eq!(button.size.height, px(CAPTION_BUTTON_HEIGHT));
                assert_eq!(button.top(), px(0.));
            }
            assert_eq!(close.right(), px(1280.));
            assert_eq!(max.right(), close.left());
            assert_eq!(min.right(), max.left());

            assert!(window.find("back-to-study").visible());
            assert!(window.find("activity").visible());
            assert!(window.find("theme-toggle").visible());

            // Drag spacer mouse down suppresses window text selection.
            GlobalState::reset_text_selection_suppression(app);
            window.click("title-bar-drag", app);
            assert!(GlobalState::is_text_selection_suppressed(app));

            // Route tabs and utility controls invoke their callbacks and glide the underline.
            window.click("review", app);
            assert_eq!(*view.read(app).last_route.borrow(), Some(Route::Review));
            window.click("back-to-study", app);
            assert_eq!(
                *view.read(app).last_route.borrow(),
                Some(Route::Study("media-1".into()))
            );
            window.click("home-brand", app);
            assert_eq!(*view.read(app).last_route.borrow(), Some(Route::Library));
            window.click("activity", app);
            assert_eq!(view.read(app).toggled_activity.get(), 1);
            window.click("theme-toggle", app);
            assert_eq!(view.read(app).toggled_theme.get(), 1);

            view.update(app, |this, cx| {
                this.route = Route::Settings;
                cx.notify();
            });
            window.render_frame(app);
        });

        visual.executor().advance_clock(Duration::from_millis(700));
        let wide_brand = visual.update(|window, app| {
            window.simulate_next_frame(app);
            window.render_frame(app);
            assert_eq!(window.simulate_next_frame(app), 0);
            window.find("home-brand").bounds()
        });

        visual.simulate_window_resize(handle, size(px(900.), px(600.)));
        visual.update(|window, app| {
            window.render_frame(app);
            assert!(window.try_find("title-bar-more").is_none());
            assert!(window.find("activity").visible());
            assert!(window.find("theme-toggle").visible());
            assert!(window.find("back-to-study").bounds().size.width > px(36.));
        });

        visual.simulate_window_resize(handle, size(px(839.), px(600.)));
        visual.update(|window, app| {
            window.render_frame(app);
            let resume = window.find("back-to-study");
            assert!(resume.visible());
            assert_eq!(resume.bounds().size.width, px(36.));
            assert_eq!(resume.label(), Some("Back to Study"));
            assert_eq!(resume.description(), Some("Back to Study · Lesson 1"));
            assert!(window.try_find("activity").is_none());
            assert!(window.try_find("theme-toggle").is_none());
            assert!(window.find("title-bar-more").visible());
            assert!(window.find("home-brand").bounds().size.width < wide_brand.size.width);
            assert!(window.find("title-bar-drag").bounds().size.width >= px(16.));
            assert_eq!(window.find("close").bounds().right(), px(839.));
        });
    }
}
