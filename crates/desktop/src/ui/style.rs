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
    App, Context, Div, ElementId, FocusHandle, FontFallbacks, FontWeight, Global,
    InteractiveElement, IntoElement, KeyDownEvent, Keystroke, ParentElement, Pixels, Refineable,
    Render, RenderOnce, SharedString, Stateful, StatefulInteractiveElement, StyleRefinement,
    Styled, Window, div, font, prelude::FluentBuilder as _, px, relative,
};
use std::rc::Rc;

// Native authority for the original application palette and typography. Theme
// registration keeps light/dark/system switches on the same tokens, including
// the Base projection used by selectable text, inputs and scrollbars.
const UI_FONTS: &[&str] = &["Segoe UI Variable", "Segoe UI", "Yu Gothic UI", "Meiryo"];
const MONO_FONTS: &[&str] = &["Cascadia Code", "Consolas"];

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
    background: "#181d26",
    surface: "#222b37",
    raised: "#2c3747",
    hover: "#344258",
    border: "#405064",
    text: "#edf2f7",
    muted: "#b1bdcd",
    faint: "#a5b3c6",
    accent: "#91b4ff",
    accent_text: "#162a4e",
    accent_soft: "#293d60",
    warning: "#f1c584",
    warning_soft: "#4d4233",
    danger: "#ffb1ad",
    danger_soft: "#523b42",
};

const LIGHT: Palette = Palette {
    background: "#f4f6fa",
    surface: "#ffffff",
    raised: "#eaf0f8",
    hover: "#e0e9f5",
    border: "#ced7e3",
    text: "#1d293b",
    muted: "#52637a",
    faint: "#586a83",
    accent: "#315fbd",
    accent_text: "#ffffff",
    accent_soft: "#e7efff",
    warning: "#8a5a16",
    warning_soft: "#fcf0d9",
    danger: "#b14343",
    danger_soft: "#fbe8e8",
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

struct InstalledStyle {
    fallbacks: FontFallbacks,
}
impl Global for InstalledStyle {}

/// Install once after Kit initialization, before creating the first window root.
/// Appearance and reduced-motion preferences remain owned by DesktopView.
pub(crate) fn init(cx: &mut App) {
    if cx.has_global::<InstalledStyle>() {
        return;
    }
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
    let mono = available(MONO_FONTS);
    // Keep Kit's installed platform fallback on systems without Windows fonts;
    // passing a CSS comma-separated stack as a GPUI family would not work.
    let sans_family = sans
        .first()
        .map(|name| SharedString::from(name.clone()))
        .unwrap_or_else(|| cx.theme().font_family.clone());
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
                .line_height(relative(1.6)),
        );
    }
}

pub(crate) fn column() -> gpui_kit::Div {
    div().flex().flex_col().gap_3()
}
pub(crate) fn row() -> gpui_kit::Div {
    div().flex().items_center().gap_3()
}
pub(crate) fn title(text: impl Into<gpui_kit::SharedString>) -> gpui_kit::Div {
    div()
        .text_size(px(28.))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(relative(1.4))
        .child(text.into())
}
pub(crate) fn muted(text: impl Into<gpui_kit::SharedString>) -> gpui_kit::Div {
    div().text_size(px(13.)).opacity(0.75).child(text.into())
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

/// The original interface distinguishes ordinary actions from quiet utility
/// controls. Keep Kit's focus/disabled/accessibility behavior on both.
pub(crate) fn button(id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .h(px(40.))
        .px(px(16.))
        .rounded(px(8.))
        .text_size(px(14.))
}

pub(crate) fn compact_button(id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .h(px(36.))
        .px(px(12.))
        .rounded(px(6.))
        .text_size(px(13.))
}

pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
) -> Button {
    let label = label.into();
    button(id)
        .ghost()
        .w(px(40.))
        .p_0()
        .rounded(px(6.))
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
    fill: bool,
    size: Size,
    text_size: Pixels,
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
            fill: false,
            size: Size::Large,
            text_size: px(13.),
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

    pub(crate) fn fill(mut self) -> Self {
        self.fill = true;
        self.text_size = px(14.);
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.options.len();
        let enabled: Vec<bool> = self
            .options
            .iter()
            .map(|opt| !self.disabled && !opt.disabled)
            .collect();
        let handles: Vec<FocusHandle> = (0..count)
            .map(|ix| {
                window
                    .use_keyed_state(
                        (
                            self.id.clone(),
                            SharedString::from(format!("seg-focus-{ix}")),
                        ),
                        cx,
                        |_, cx| cx.focus_handle(),
                    )
                    .read(cx)
                    .clone()
            })
            .collect();
        let roving_ix = self
            .selected_index
            .filter(|&ix| enabled.get(ix).copied().unwrap_or(false))
            .or_else(|| enabled.iter().position(|&ok| ok));
        let ring = cx.theme().ring;
        let fill = self.fill;
        let text_size = self.text_size;
        let on_select = self.on_select.clone();
        let bar_enabled = enabled.clone();
        let mut bar = TabBar::new((self.id.clone(), "bar"))
            .segmented()
            .with_size(self.size)
            .when(fill, |bar| bar.w_full())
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
            let handle = handles[ix].clone();
            let key_handles = handles.clone();
            let key_enabled = enabled.clone();
            let key_select = on_select.clone();
            let tab = Tab::new()
                .aria_label(opt.label.clone())
                .disabled(opt_disabled)
                .text_size(text_size)
                .when(fill, |tab| tab.flex_grow(1.).w_full())
                .when(!opt_disabled, |tab| {
                    tab.track_focus(&handle.tab_stop(roving_ix == Some(ix)))
                        .focus_visible(move |style| style.border_1().border_color(ring))
                        .on_key_down(move |event: &KeyDownEvent, window, cx| {
                            if event.keystroke.modifiers != Default::default() {
                                return;
                            }
                            let key = event.keystroke.key.as_str();
                            let target = match key {
                                "enter" | "space" => Some(ix),
                                "right" | "arrowright" => (1..=key_enabled.len())
                                    .map(|step| (ix + step) % key_enabled.len())
                                    .find(|&next| key_enabled[next]),
                                "left" | "arrowleft" => (1..=key_enabled.len())
                                    .map(|step| (ix + key_enabled.len() - step) % key_enabled.len())
                                    .find(|&next| key_enabled[next]),
                                "home" => key_enabled.iter().position(|&ok| ok),
                                "end" => key_enabled.iter().rposition(|&ok| ok),
                                _ => None,
                            };
                            if let Some(next) = target {
                                if next != ix {
                                    key_handles[next].focus(window, cx);
                                }
                                if let Some(callback) = &key_select {
                                    callback(next, window, cx);
                                }
                                cx.stop_propagation();
                            }
                        })
                })
                .child(div().id(opt.id).test_support().child(opt.label));
            bar = bar.child(tab);
        }
        let mut root = div()
            .id(self.id)
            .test_support()
            .when_some(self.accessibility_label, |el, label| el.aria_label(label))
            .when(fill, |el| el.w_full())
            .child(bar);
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

pub(crate) fn count_tag(label: impl Into<SharedString>, cx: &App) -> Tag {
    status_tag(label, StatusTone::Neutral, cx).font_features(tabular_numbers())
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
    fn static_shortcut_keystrokes_parse_cleanly() {
        for key in [
            "space", "left", "right", "p", "n", "r", "l", "t", "m", "s", "[", "]", "f", "escape",
            "shift", "e", "z",
        ] {
            let _ = kbd_chip(key);
        }
    }
}
