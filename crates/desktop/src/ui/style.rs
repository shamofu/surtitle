// SPDX-License-Identifier: GPL-3.0-or-later
pub(crate) use super::motion_controls::Button;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable, Size, Theme, ThemeConfig, ThemeMode,
    button::ButtonVariants,
    kbd::Kbd,
    tab::{Tab, TabBar},
    tag::Tag,
};
use gpui_kit::{
    App, Context, Div, ElementId, FontFallbacks, FontWeight, Global, InteractiveElement,
    IntoElement, KeyDownEvent, Keystroke, ParentElement, Refineable, Render, RenderOnce,
    SharedString, Stateful, StatefulInteractiveElement, StyleRefinement, Styled, Window, div, font,
    prelude::FluentBuilder as _, px, relative,
};
use std::rc::Rc;

// Native authority for the application palette, typography scale, and radii.
// Screening Room (Dark) and Script Paper (Light) keep neutral video-friendly
// backdrops paired with one Studio Verdigris accent and distinct status hues.
const DISPLAY_FONTS: &[&str] = &[
    "Segoe UI Variable Display",
    "Segoe UI",
    "Yu Gothic UI",
    "Meiryo",
];
const UI_FONTS: &[&str] = &[
    "Segoe UI Variable Text",
    "Segoe UI",
    "Yu Gothic UI",
    "Meiryo",
];
const MONO_FONTS: &[&str] = &["Cascadia Code", "Consolas"];
pub(crate) const WORKSPACE_MAX_WIDTH: f32 = 1040.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SurfaceTokens {
    pub card: gpui_kit::Hsla,
    pub card_border: gpui_kit::Hsla,
    pub control_face: gpui_kit::Hsla,
    pub control_edge: gpui_kit::Hsla,
    pub accent_edge: gpui_kit::Hsla,
    pub flyout: gpui_kit::Hsla,
    pub flyout_border: gpui_kit::Hsla,
    pub located_ring: gpui_kit::Hsla,
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn surfaces(cx: &App) -> SurfaceTokens {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let opaque = |color: gpui_kit::Hsla| gpui_kit::Hsla { a: 1., ..color };
    let bg = opaque(theme.background);
    let card = opaque(bg.blend(theme.group_box));
    let card_border = opaque(card.blend(theme.border));
    let control_face = opaque(card.blend(theme.secondary));
    let control_edge = if dark {
        opaque(control_face.blend(gpui_kit::white().opacity(0.09)))
    } else {
        opaque(card_border.blend(gpui_kit::black().opacity(0.14)))
    };
    let accent_edge = opaque(theme.primary);
    let flyout = opaque(theme.popover);
    SurfaceTokens {
        card,
        card_border,
        control_face,
        control_edge,
        accent_edge,
        flyout,
        flyout_border: card_border,
        located_ring: accent_edge,
    }
}

#[cfg(test)]
pub(super) fn contrast_ratio(a: impl Into<gpui_kit::Rgba>, b: impl Into<gpui_kit::Rgba>) -> f64 {
    let relative_luminance = |color: gpui_kit::Rgba| {
        let linear = |value: f32| {
            let value = f64::from(value);
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    };
    let a = relative_luminance(a.into());
    let b = relative_luminance(b.into());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub(crate) const TEXT_DISPLAY: f32 = 28.;
pub(crate) const TEXT_HEADING: f32 = 20.;
pub(crate) const TEXT_SUBHEADING: f32 = 16.;
pub(crate) const TEXT_BODY: f32 = 15.;
pub(crate) const TEXT_LABEL: f32 = 14.;
pub(crate) const TEXT_CAPTION: f32 = 13.;

pub(crate) const RADIUS_SM: f32 = 6.;
pub(crate) const RADIUS_MD: f32 = 8.;
pub(crate) const RADIUS_LG: f32 = 12.;

struct Palette {
    background: &'static str,
    surface: &'static str,
    raised: &'static str,
    hover: &'static str,
    border: &'static str,
    text: &'static str,
    muted: &'static str,
    faint: &'static str,
    accent: &'static str,
    accent_text: &'static str,
    accent_soft: &'static str,
    warning: &'static str,
    warning_soft: &'static str,
    danger: &'static str,
    danger_soft: &'static str,
}

const DARK: Palette = Palette {
    background: "#101216",
    surface: "#171a21",
    raised: "#20252f",
    hover: "#282f3c",
    border: "#303846",
    text: "#f2f4f7",
    muted: "#a2aab8",
    faint: "#8f98a8",
    accent: "#46d1be",
    accent_text: "#0b1a18",
    accent_soft: "#162d2b",
    warning: "#f0b45a",
    warning_soft: "#342716",
    danger: "#f48a82",
    danger_soft: "#381e20",
};

const LIGHT: Palette = Palette {
    background: "#f4f5f7",
    surface: "#ffffff",
    raised: "#eaedf1",
    hover: "#e0e5ec",
    border: "#ced5df",
    text: "#141820",
    muted: "#505969",
    faint: "#5c6678",
    accent: "#0e6b63",
    accent_text: "#ffffff",
    accent_soft: "#e2f4f1",
    warning: "#8f4f08",
    warning_soft: "#fdf1dc",
    danger: "#b4232c",
    danger_soft: "#fdecec",
};

fn theme_config(mode: ThemeMode, sans: &SharedString, mono: &SharedString) -> Rc<ThemeConfig> {
    let palette = if mode.is_dark() { &DARK } else { &LIGHT };
    let mut config = ThemeConfig::default();
    config.name = if mode.is_dark() {
        "Surtitle Dark"
    } else {
        "Surtitle Light"
    }
    .into();
    config.mode = mode;
    config.font_family = Some(sans.clone());
    config.mono_font_family = Some(mono.clone());
    config.font_size = Some(15.);
    // The original code/keyboard face inherits the 15px body size.
    config.mono_font_size = Some(15.);
    config.shadow = Some(false);
    let colors = &mut config.colors;
    macro_rules! set {
        ($color:expr; $($field:ident),+ $(,)?) => {
            $(colors.$field = Some($color.into());)+
        };
    }
    set!(palette.background; background, sidebar, title_bar, status_bar, scrollbar, tab_bar);
    set!(palette.surface; button, accordion, popover, group_box, list, list_even, table, table_even, tab_active);
    set!(palette.raised; secondary, muted, list_head, table_head, table_foot,
        description_list_label, tab, tab_bar_segmented);
    set!(palette.hover; button_hover, button_active, secondary_hover, secondary_active,
        list_hover, table_hover);
    set!(palette.border; border, input, sidebar_border, title_bar_border, status_bar_border,
        table_row_border, window_border, scrollbar_thumb);
    set!(palette.text; foreground, button_foreground, secondary_foreground, accent_foreground,
        sidebar_foreground, sidebar_accent_foreground, popover_foreground, group_box_foreground,
        tab_foreground, tab_active_foreground);
    set!(palette.muted; muted_foreground, table_head_foreground, table_foot_foreground,
        description_list_label_foreground);
    set!(palette.faint; scrollbar_thumb_hover);
    set!(palette.accent; primary, ring, caret, link, link_hover, link_active, sidebar_primary,
        list_active_border, table_active_border, progress_bar, slider_bar);
    set!(palette.accent_text; primary_foreground, sidebar_primary_foreground);
    set!(palette.accent_soft; accent, sidebar_accent, list_active, table_active, selection, drop_target);
    set!(palette.warning; warning, warning_hover, warning_active, button_warning_foreground);
    set!(palette.warning_soft; button_warning, button_warning_hover, button_warning_active);
    set!(palette.danger; danger, danger_hover, danger_active, button_danger_foreground);
    set!(palette.danger_soft; button_danger, button_danger_hover, button_danger_active);
    Rc::new(config)
}

#[allow(dead_code)]
struct InstalledStyle {
    fallbacks: FontFallbacks,
    display_family: SharedString,
    display_fallbacks: FontFallbacks,
}
impl Global for InstalledStyle {}

thread_local! {
    static DISPLAY_STYLE: std::cell::RefCell<Option<(SharedString, FontFallbacks)>> =
        const { std::cell::RefCell::new(None) };
}

/// Install once after Kit initialization, before creating the first window root.
/// Appearance and reduced-motion preferences remain owned by DesktopView.
pub(crate) fn init(cx: &mut App) {
    let installed = cx.text_system().all_font_names();
    let available = |preferred: &[&str]| {
        preferred
            .iter()
            .filter_map(|name| {
                installed
                    .iter()
                    .find(|actual| actual.eq_ignore_ascii_case(name))
                    .cloned()
            })
            .collect::<Vec<_>>()
    };
    let sans = available(UI_FONTS);
    let display = available(DISPLAY_FONTS);
    let mono = available(MONO_FONTS);
    // Keep Kit's installed platform fallback on systems without Windows fonts;
    // passing a CSS comma-separated stack as a GPUI family would not work.
    let sans_family = sans
        .first()
        .map(|name| SharedString::from(name.clone()))
        .unwrap_or_else(|| cx.theme().font_family.clone());
    let display_family = display
        .first()
        .map(|name| SharedString::from(name.clone()))
        .unwrap_or_else(|| sans_family.clone());
    let display_fallbacks = FontFallbacks::from_fonts(if display.is_empty() {
        sans.clone()
    } else {
        display
    });
    DISPLAY_STYLE.with(|slot| {
        *slot.borrow_mut() = Some((display_family.clone(), display_fallbacks.clone()));
    });
    if cx.has_global::<InstalledStyle>() {
        return;
    }
    let mono_family = mono
        .first()
        .map(|name| SharedString::from(name.clone()))
        .unwrap_or_else(|| cx.theme().mono_font_family.clone());
    let light = theme_config(ThemeMode::Light, &sans_family, &mono_family);
    let dark = theme_config(ThemeMode::Dark, &sans_family, &mono_family);
    Theme::update(cx, |theme| {
        theme.light_theme = light;
        theme.dark_theme = dark;
        let current = if theme.mode.is_dark() {
            theme.dark_theme.clone()
        } else {
            theme.light_theme.clone()
        };
        theme.apply_config(&current);
        theme.motion.duration_fast = super::motion::CONTROL_HOVER;
        theme.motion.duration_normal = super::motion::PROGRESS;
        theme.motion.duration_slow = super::motion::PANEL;
        theme.motion.easing_enter = super::motion::entering_easing();
        theme.motion.easing_exit = super::motion::exiting_easing();
        theme.motion.easing_move = super::motion::resizing_easing();
        theme.motion.spring_control =
            gpui_kit::base::motion::Spring::new(super::motion::SPRING_CONTROL)
                .with_damping(0.96)
                .with_epsilon(0.01);
        theme.motion.spring_move = gpui_kit::base::motion::Spring::new(super::motion::SPRING_MOVE)
            .with_damping(0.95)
            .with_epsilon(0.01);
    });
    cx.set_global(InstalledStyle {
        fallbacks: FontFallbacks::from_fonts(sans),
        display_family,
        display_fallbacks,
    });
    gpui_kit::base::Root::register_plugin(cx, |_, cx| Typography {
        fallbacks: cx.global::<InstalledStyle>().fallbacks.clone(),
    });
}

struct Typography {
    fallbacks: FontFallbacks,
}
impl Render for Typography {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
impl gpui_kit::base::RootPlugin for Typography {
    fn style(&self, surface: &mut Stateful<Div>, _: &mut Window, cx: &mut App) {
        let mut body = font(cx.theme().font_family.clone());
        body.fallbacks = Some(self.fallbacks.clone());
        surface.style().refine(
            &StyleRefinement::default()
                .font(body)
                .text_size(cx.theme().font_size)
                .line_height(chrome_line_height()),
        );
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn chrome_line_height() -> gpui_kit::DefiniteLength {
    relative(1.4)
}

#[allow(dead_code)]
pub(crate) fn reading_line_height() -> gpui_kit::DefiniteLength {
    relative(1.6)
}

#[allow(dead_code)]
pub(crate) fn display_font(cx: &App) -> gpui_kit::Font {
    if let Some(installed) = cx.try_global::<InstalledStyle>() {
        let mut f = font(installed.display_family.clone());
        f.fallbacks = Some(installed.display_fallbacks.clone());
        return f;
    }
    font(cx.theme().font_family.clone())
}

fn resolved_display_font() -> Option<gpui_kit::Font> {
    DISPLAY_STYLE.with(|slot| {
        slot.borrow().as_ref().map(|(family, fallbacks)| {
            let mut f = font(family.clone());
            f.fallbacks = Some(fallbacks.clone());
            f
        })
    })
}

pub(crate) fn column() -> gpui_kit::Div {
    div().flex().flex_col().gap_3()
}
pub(crate) fn row() -> gpui_kit::Div {
    div().flex().items_center().gap_3()
}
pub(crate) fn title(id: &'static str, text: impl Into<SharedString>) -> gpui_kit::Stateful<Div> {
    let text = text.into();
    div()
        .id(id)
        .role(gpui_kit::accesskit::Role::Heading)
        .aria_level(1)
        .aria_label(text.clone())
        .when_some(resolved_display_font(), |el, display| el.font(display))
        .text_size(px(TEXT_DISPLAY))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(relative(1.35))
        .child(text)
}

pub(crate) fn section_title(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(TEXT_SUBHEADING))
        .font_weight(FontWeight::MEDIUM)
        .line_height(chrome_line_height())
        .child(text.into())
}

pub(crate) fn dialog_title(text: impl Into<SharedString>) -> Div {
    div()
        .when_some(resolved_display_font(), |el, display| el.font(display))
        .text_size(px(TEXT_HEADING))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(relative(1.35))
        .child(text.into())
}

/// Secondary text rendered with the theme's WCAG AA-verified `muted_foreground`
/// token instead of opacity fading.
#[derive(gpui_kit::IntoElement)]
pub(crate) struct MutedText {
    text: SharedString,
    style: StyleRefinement,
}

impl Styled for MutedText {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MutedText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut el = div()
            .text_size(px(TEXT_CAPTION))
            .line_height(relative(1.5))
            .text_color(cx.theme().muted_foreground)
            .child(self.text);
        el.style().refine(&self.style);
        el
    }
}

pub(crate) fn muted(text: impl Into<gpui_kit::SharedString>) -> MutedText {
    MutedText {
        text: text.into(),
        style: StyleRefinement::default(),
    }
}

pub(crate) fn inline_count(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .font_features(tabular_numbers())
        .child(text.into())
}

/// Reserve the widest localized state without changing a control's hit target.
/// The measuring labels never paint or enter the accessibility tree; callers
/// name their Button with the current action through `accessibility_label`.
pub(crate) fn state_label(current: impl Into<SharedString>, alternatives: &[&str]) -> Div {
    let current = current.into();
    div()
        .relative()
        .grid()
        .grid_cols_max_content(1)
        .whitespace_nowrap()
        .children(alternatives.iter().map(|text| {
            div()
                .col_start(1)
                .row_start(1)
                .invisible()
                .child((*text).to_owned())
        }))
        .child(
            div()
                .col_start(1)
                .row_start(1)
                .invisible()
                .child(current.clone()),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(current),
        )
}

/// Keep routine status changes from resizing a form's footer. Unlike labels,
/// these alternatives wrap at the available width, including narrow windows.
pub(crate) fn state_message(current: impl Into<SharedString>, alternatives: &[&str]) -> Div {
    let current = current.into();
    div()
        .relative()
        .grid()
        .grid_cols(1)
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .children(alternatives.iter().map(|text| {
            div()
                .col_start(1)
                .row_start(1)
                .invisible()
                .child((*text).to_owned())
        }))
        .child(
            div()
                .col_start(1)
                .row_start(1)
                .invisible()
                .child(current.clone()),
        )
        .child(div().absolute().inset_0().child(current))
}

pub(crate) fn tabular_numbers() -> gpui_kit::FontFeatures {
    gpui_kit::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

/// Prefer the same top row after filtering; when it was removed, retain its
/// nearest surviving successor (then predecessor) instead of an unrelated index.
pub(crate) fn retained_anchor(
    previous: &[String],
    index: usize,
    current: &[String],
) -> Option<usize> {
    previous
        .iter()
        .skip(index)
        .chain(previous.iter().take(index).rev())
        .find_map(|id| current.iter().position(|current| current == id))
}

pub(crate) fn language_name(code: &str, ja: bool) -> String {
    match (code, ja) {
        ("en", true) => "英語",
        ("en", false) => "English",
        ("ja", true) => "日本語",
        ("ja", false) => "Japanese",
        ("es", true) => "スペイン語",
        ("es", false) => "Spanish",
        ("fr", true) => "フランス語",
        ("fr", false) => "French",
        ("de", true) => "ドイツ語",
        ("de", false) => "German",
        ("ko", true) => "韓国語",
        ("ko", false) => "Korean",
        ("zh", true) => "中国語",
        ("zh", false) => "Chinese",
        _ => code,
    }
    .into()
}

pub(crate) fn brand() -> impl IntoElement {
    static IMAGE: std::sync::OnceLock<std::sync::Arc<gpui_kit::Image>> = std::sync::OnceLock::new();
    let image = IMAGE.get_or_init(|| {
        std::sync::Arc::new(gpui_kit::Image::from_bytes(
            gpui_kit::ImageFormat::Svg,
            include_bytes!("../../../../public/surtitle.svg").to_vec(),
        ))
    });
    gpui_kit::img(image.clone()).size(px(28.))
}

/// Distinguish ordinary actions from quiet utility controls while keeping
/// Kit's focus, disabled, and accessibility behavior on both.
pub(crate) fn button(id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .h(px(38.))
        .px(px(14.))
        .rounded(px(RADIUS_MD))
        .text_size(px(TEXT_LABEL))
        .font_weight(FontWeight::MEDIUM)
}

pub(crate) fn compact_button(id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .h(px(32.))
        .px(px(10.))
        .rounded(px(RADIUS_SM))
        .text_size(px(TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
}

pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
) -> Button {
    let label = label.into();
    button(id)
        .ghost()
        .w(px(36.))
        .h(px(36.))
        .p_0()
        .rounded(px(RADIUS_SM))
        .icon(Icon::new(icon).size(px(18.)))
        .accessibility_label(label.clone())
        .tooltip(label)
}

pub(crate) struct SegmentedOption {
    pub id: SharedString,
    pub label: SharedString,
    pub disabled: bool,
}

impl SegmentedOption {
    pub(crate) fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            disabled: false,
        }
    }
}

type SegmentedSelectHandler = Rc<dyn Fn(usize, &mut Window, &mut App) + 'static>;

/// Segmented selector built on `gpui-component`'s `TabBar::segmented()` with
/// roving keyboard focus (ArrowLeft/ArrowRight/Home/End/Enter/Space) and
/// test-support identity on both the container and each option.
#[derive(gpui_kit::IntoElement)]
pub(crate) struct SegmentedControl {
    id: ElementId,
    style: StyleRefinement,
    options: Vec<SegmentedOption>,
    selected_index: Option<usize>,
    disabled: bool,
    size: Size,
    accessibility_label: Option<SharedString>,
    on_select: Option<SegmentedSelectHandler>,
}

impl SegmentedControl {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            options: Vec::new(),
            selected_index: None,
            disabled: false,
            size: Size::Large,
            accessibility_label: None,
            on_select: None,
        }
    }

    pub(crate) fn options(mut self, options: impl IntoIterator<Item = SegmentedOption>) -> Self {
        self.options.extend(options);
        self
    }

    pub(crate) fn selected_index(mut self, index: Option<usize>) -> Self {
        self.selected_index = index;
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.accessibility_label = Some(label.into());
        self
    }

    pub(crate) fn on_select(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl Styled for SegmentedControl {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SegmentedControl {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let enabled: Vec<bool> = self
            .options
            .iter()
            .map(|opt| !self.disabled && !opt.disabled)
            .collect();
        let ring = cx.theme().ring;
        let primary = cx.theme().primary;
        let spring = cx.theme().motion.spring_move;
        let on_select = self.on_select.clone();
        let bar_enabled = enabled.clone();
        let option_bounds = super::nav_indicator::item_bounds_slots(self.options.len());
        let mut bar = TabBar::new((self.id.clone(), "bar"))
            .segmented()
            .with_size(self.size)
            .when_some(self.selected_index, |bar, ix| bar.selected_index(ix));
        if let Some(callback) = on_select.clone() {
            bar = bar.on_click(move |ix, window, cx| {
                if bar_enabled.get(*ix).copied().unwrap_or(false) {
                    callback(*ix, window, cx);
                }
            });
        }
        for (ix, opt) in self.options.into_iter().enumerate() {
            let opt_disabled = !enabled[ix];
            let key_enabled = enabled.clone();
            let key_select = on_select.clone();
            let tab = Tab::new()
                .aria_label(opt.label.clone())
                .disabled(opt_disabled)
                .text_size(px(TEXT_CAPTION))
                .when(!opt_disabled, |tab| {
                    tab.focus_visible(move |style| style.border_1().border_color(ring))
                        .on_key_down(move |event: &KeyDownEvent, window, cx| {
                            if event.keystroke.modifiers != Default::default() {
                                return;
                            }
                            let key = event.keystroke.key.as_str();
                            let target = match key {
                                "right" => (1..=key_enabled.len())
                                    .map(|step| (ix + step) % key_enabled.len())
                                    .find(|&next| key_enabled[next]),
                                "left" => (1..=key_enabled.len())
                                    .map(|step| (ix + key_enabled.len() - step) % key_enabled.len())
                                    .find(|&next| key_enabled[next]),
                                "home" => key_enabled.iter().position(|&ok| ok),
                                "end" => key_enabled.iter().rposition(|&ok| ok),
                                _ => None,
                            };
                            // TabBar owns the roving focus handle and processes this key
                            // as it bubbles. Filtering follows the newly focused option.
                            if let (Some(next), Some(callback)) = (target, &key_select) {
                                callback(next, window, cx);
                            }
                        })
                })
                .child(super::nav_indicator::NavItemProbe::new(
                    ix,
                    option_bounds.clone(),
                    div()
                        .id(opt.id)
                        .test_support()
                        .child(opt.label)
                        .into_any_element(),
                ));
            bar = bar.child(tab);
        }
        let host = super::nav_indicator::NavIndicatorHost::horizontal(
            self.id.clone(),
            bar,
            option_bounds,
            self.selected_index,
            primary,
            spring,
        )
        .variant(super::nav_indicator::NavIndicatorVariant::Underline {
            thickness: 2.5,
            outset: 6.0,
            edge_margin: 4.0,
            bottom_offset: 3.0,
            radius: 2.0,
        });
        let mut root = div()
            .id(self.id)
            .test_support()
            .when_some(self.accessibility_label, |el, label| el.aria_label(label))
            .child(host);
        root.style().refine(&self.style);
        root
    }
}

pub(crate) fn kbd_chip(stroke: &'static str) -> Kbd {
    Kbd::new(Keystroke::parse(stroke).expect("valid static shortcut keystroke")).outline()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusTone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

pub(crate) fn status_tag(label: impl Into<SharedString>, tone: StatusTone, cx: &App) -> Tag {
    let theme = cx.theme();
    let tag = match tone {
        StatusTone::Neutral => Tag::secondary(),
        StatusTone::Accent => Tag::custom(theme.accent, theme.primary, theme.primary.opacity(0.35)),
        StatusTone::Success => Tag::success().outline(),
        StatusTone::Warning => Tag::custom(
            theme.button_warning,
            theme.warning,
            theme.warning.opacity(0.45),
        ),
        StatusTone::Danger => Tag::custom(
            theme.button_danger,
            theme.danger,
            theme.danger.opacity(0.45),
        ),
    };
    tag.small().child(label.into())
}

pub(crate) fn job_status_tone(status: &str) -> StatusTone {
    match status {
        "completed" => StatusTone::Success,
        "running" => StatusTone::Accent,
        "queued" | "cancelled" => StatusTone::Neutral,
        "failed" => StatusTone::Danger,
        _ => StatusTone::Warning,
    }
}

/// Read Windows' current animation preference, including switching back from an
/// explicit app override. GPUI's base helper intentionally retains overrides.
pub fn system_reduced_motion() -> Option<bool> {
    #[cfg(all(windows, not(test)))]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let mut enabled = 0i32;
        let success = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut enabled as *mut i32).cast(),
                0,
            )
        };
        (success != 0).then_some(enabled == 0)
    }
    #[cfg(any(not(windows), test))]
    {
        // Fake-platform tests control App's preference directly. Reading the
        // real desktop here would overwrite it whenever a snapshot arrives.
        None
    }
}

#[cfg(test)]
mod kbd_tests {
    use super::*;

    #[test]
    fn dark_and_light_palettes_meet_wcag_aa_contrast() {
        let rgb = |hex: &str| {
            let value = u32::from_str_radix(hex.trim_start_matches('#'), 16)
                .expect("valid six-digit palette color");
            gpui_kit::rgb(value)
        };
        let contrast = |a, b| contrast_ratio(rgb(a), rgb(b));
        for (name, palette) in [("dark", &DARK), ("light", &LIGHT)] {
            for (fg_name, fg) in [
                ("text", palette.text),
                ("muted", palette.muted),
                ("faint", palette.faint),
                ("accent", palette.accent),
                ("warning", palette.warning),
                ("danger", palette.danger),
            ] {
                for (bg_name, bg) in [
                    ("background", palette.background),
                    ("surface", palette.surface),
                    ("raised", palette.raised),
                ] {
                    let ratio = contrast(fg, bg);
                    assert!(
                        ratio >= 4.5,
                        "{name} palette contrast {fg_name}({fg}) on {bg_name}({bg}) = {ratio:.2} < 4.5"
                    );
                }
            }
            assert!(contrast(palette.accent_text, palette.accent) >= 4.5);
            assert!(contrast(palette.accent, palette.accent_soft) >= 4.5);
            assert!(contrast(palette.warning, palette.warning_soft) >= 4.5);
            assert!(contrast(palette.danger, palette.danger_soft) >= 4.5);
        }
    }

    #[test]
    fn static_shortcut_keystrokes_parse_cleanly() {
        for key in [
            "space", "left", "right", "p", "n", "r", "l", "t", "m", "s", "[", "]", "f", "escape",
            "shift", "e", "z",
        ] {
            let _ = kbd_chip(key);
        }
    }

    #[gpui_kit::test]
    fn surface_tokens_and_popover_are_opaque_in_light_and_dark_themes(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        cx.update(|app| {
            gpui_kit::init(app);
            super::init(app);
        });
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            cx.update(|app| {
                Theme::change(mode, None, app);
                let tokens = super::surfaces(app);
                for (name, color) in [
                    ("card", tokens.card),
                    ("card_border", tokens.card_border),
                    ("control_face", tokens.control_face),
                    ("control_edge", tokens.control_edge),
                    ("accent_edge", tokens.accent_edge),
                    ("flyout", tokens.flyout),
                    ("flyout_border", tokens.flyout_border),
                    ("located_ring", tokens.located_ring),
                    ("theme.popover", app.theme().popover),
                ] {
                    assert_eq!(color.a, 1.0, "{mode:?} {name} must be opaque: {color:?}");
                }
                assert!(!app.theme().shadow, "{mode:?} shadow must be disabled");
            });
        }
    }
}
