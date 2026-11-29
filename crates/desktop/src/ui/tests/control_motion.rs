// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use gpui_kit::{
    base::{Disableable, Selectable},
    test::TestEventExt,
};
use std::{cell::Cell, rc::Rc};

struct Buttons {
    calls: Rc<Cell<usize>>,
    loading: bool,
    disabled: bool,
}

struct ExplicitSurface {
    selected: bool,
}
impl Render for ExplicitSurface {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            style::button("explicit-surface")
                .bg(gpui_kit::rgb(0x0ea76d))
                .label("Keep visible")
                .role(gpui_kit::Role::CheckBox)
                .toggled(self.selected)
                .selected(self.selected),
        )
    }
}

#[gpui_kit::test]
fn caller_background_survives_normal_and_selected_checkbox_presentation(cx: &mut TestAppContext) {
    cx.update(|app| {
        gpui_kit::init(app);
        style::init(app);
        app.set_reduce_motion(true);
    });
    for selected in [false, true] {
        let (_, visual) = cx.add_window_view(|window, cx| {
            let content = cx.new(|_| ExplicitSurface { selected });
            Root::new(content, window, cx)
        });
        visual.update(|window, app| {
            window.render_frame(app);
            window.pointer_move(point(px(500.), px(500.)), None, app);
            window.render_frame(app);
            let marker: gpui_kit::Hsla = gpui_kit::rgb(0x0ea76d).into();
            assert!(
                window
                    .painted_quads()
                    .iter()
                    .any(|quad| quad.background.as_solid() == Some(marker)),
                "caller background must actually paint"
            );
            let control = window.find("explicit-surface");
            assert_eq!(control.role(), Some(gpui_kit::Role::CheckBox));
            assert_eq!(control.checked(), Some(selected));
            assert_eq!(control.label(), Some("Keep visible"));
            // Kit's internal plain label does not register ObservedText. Keep
            // its real name and measured, visible control geometry intact.
            assert!(control.visible());
            assert_eq!(control.bounds().size.height, px(40.));
            assert!(control.bounds().size.width > px(40.));
        });
    }
}
impl Render for Buttons {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let calls = self.calls.clone();
        div().id("motion-buttons").tab_group().size_full().child(
            style::button("motion-button")
                .label("Action")
                .w(px(120.))
                .loading(self.loading)
                .disabled(self.disabled)
                .on_click(move |_, _, _| calls.set(calls.get() + 1)),
        )
    }
}

#[gpui_kit::test]
fn loading_button_is_inert_and_announces_disabled(cx: &mut TestAppContext) {
    cx.update(|app| {
        gpui_kit::component::init(app);
        style::init(app);
    });
    for (loading, disabled) in [(true, false), (false, true)] {
        let calls = Rc::new(Cell::new(0));
        let (_, visual) = cx.add_window_view(|window, cx| {
            let buttons = cx.new(|_| Buttons {
                calls: calls.clone(),
                loading,
                disabled,
            });
            Root::new(buttons, window, cx)
        });
        visual.update(|window, app| {
            window.render_frame(app);
            assert_eq!(window.find("motion-button").disabled(), Some(true));
            window.click("motion-button", app);
            window.press("enter", app);
            window.press("space", app);
        });
        assert_eq!(calls.get(), 0);
    }
}

#[gpui_kit::test]
fn button_activation_once_and_fixed_hitbox_through_pointer_release(cx: &mut TestAppContext) {
    cx.update(|app| {
        gpui_kit::component::init(app);
        style::init(app);
        app.set_reduce_motion(false);
    });
    let calls = Rc::new(Cell::new(0));
    let (_, visual) = cx.add_window_view(|window, cx| {
        let buttons = cx.new(|_| Buttons {
            calls: calls.clone(),
            loading: false,
            disabled: false,
        });
        Root::new(buttons, window, cx)
    });
    visual.update(|window, app| {
        window.render_frame(app);
        // Normal pages establish an initial focus target when opened. Seed
        // that platform precondition before exercising real Tab/activation.
        window.focus_next(app);
        window.render_frame(app);
        let bounds = window.find("motion-button").bounds();
        window.pointer_down(bounds.center(), gpui_kit::MouseButton::Left, app);
        window.render_frame(app);
        assert_eq!(window.find("motion-button").bounds(), bounds);
        window.pointer_up(point(px(300.), px(300.)), gpui_kit::MouseButton::Left, app);
        window.click("motion-button", app);
        window.press("tab", app);
        assert_eq!(window.find("motion-button").focused(), Some(true));
        window.press("enter", app);
        window.press("space", app);
        assert_eq!(window.find("motion-button").bounds(), bounds);
    });
    assert_eq!(calls.get(), 3);
}

fn painted_surface_width(window: &Window) -> f32 {
    window
        .painted_quads()
        .into_iter()
        .filter(|quad| {
            !quad.background.is_transparent()
                && quad.bounds.size.height.0 > 30. * window.scale_factor()
                && quad.bounds.size.height.0 < 50. * window.scale_factor()
        })
        .map(|quad| quad.bounds.size.width.0 / window.scale_factor())
        .fold(0., f32::max)
}

#[gpui_kit::test]
fn button_paints_scaled_surface_retargets_and_releases_outside(cx: &mut TestAppContext) {
    cx.update(|app| {
        gpui_kit::component::init(app);
        style::init(app);
        app.set_reduce_motion(false);
    });
    let calls = Rc::new(Cell::new(0));
    let (_, visual) = cx.add_window_view(|window, cx| {
        let buttons = cx.new(|_| Buttons {
            calls: calls.clone(),
            loading: false,
            disabled: false,
        });
        Root::new(buttons, window, cx)
    });
    let original = visual.update(|window, app| {
        window.render_frame(app);
        let bounds = window.find("motion-button").bounds();
        window.pointer_move(bounds.center(), None, app);
        window.render_frame(app);
        bounds
    });
    visual
        .executor()
        .advance_clock(crate::ui::motion::CONTROL_HOVER);
    visual.update(|window, app| {
        window.render_frame(app);
        let sf = window.scale_factor();
        let dx = (120_f32 * (1.01 - 1.)).clamp(-4., 2.);
        let expected_hover = (((120. + dx * 0.5) * sf).round() - (-dx * 0.5 * sf).round()) / sf;
        assert!(
            (painted_surface_width(window) - expected_hover).abs() < 0.15,
            "actual painted hover width: {} vs {expected_hover}",
            painted_surface_width(window)
        );
        window.pointer_down(original.center(), gpui_kit::MouseButton::Left, app);
        window.render_frame(app);
        assert!(
            (painted_surface_width(window) - expected_hover).abs() < 0.15,
            "press retargets the actual hover pose"
        );
    });
    visual
        .executor()
        .advance_clock(crate::ui::motion::CONTROL_PRESS);
    visual.update(|window, app| {
        window.render_frame(app);
        let sf = window.scale_factor();
        let dx = (120_f32 * (0.97 - 1.)).clamp(-4., 2.);
        let expected_press = (((120. + dx * 0.5) * sf).round() - (-dx * 0.5 * sf).round()) / sf;
        assert!(
            (painted_surface_width(window) - expected_press).abs() < 0.15,
            "actual painted press width: {} vs {expected_press}",
            painted_surface_width(window)
        );
        assert_eq!(window.find("motion-button").bounds(), original);
        window.pointer_up(point(px(300.), px(300.)), gpui_kit::MouseButton::Left, app);
        window.render_frame(app);
    });
    visual
        .executor()
        .advance_clock(crate::ui::motion::CONTROL_RELEASE);
    visual.update(|window, app| {
        window.render_frame(app);
        assert!((painted_surface_width(window) - 120.).abs() < 0.1);
        assert_eq!(window.find("motion-button").bounds(), original);
    });
    assert_eq!(calls.get(), 0);
}

struct SurfaceSizing {
    flat: bool,
    width: f32,
}
impl Render for SurfaceSizing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut button = style::button("sized-button")
            .label("Action")
            .w(px(self.width));
        if self.flat {
            button = button.flat_surface();
        }
        div().size_full().child(button)
    }
}

#[gpui_kit::test]
fn flat_surface_keeps_exact_bounds_on_hover_and_press(cx: &mut TestAppContext) {
    cx.update(|app| {
        gpui_kit::component::init(app);
        style::init(app);
        app.set_reduce_motion(false);
    });
    let (_, visual) = cx.add_window_view(|window, cx| {
        let view = cx.new(|_| SurfaceSizing {
            flat: true,
            width: 120.,
        });
        Root::new(view, window, cx)
    });
    let original = visual.update(|window, app| {
        window.render_frame(app);
        let bounds = window.find("sized-button").bounds();
        window.pointer_move(bounds.center(), None, app);
        window.render_frame(app);
        bounds
    });
    visual.executor().advance_clock(Duration::from_millis(200));
    visual.update(|window, app| {
        window.render_frame(app);
        assert!((painted_surface_width(window) - 120.).abs() < 0.05);
        window.pointer_down(original.center(), gpui_kit::MouseButton::Left, app);
        window.render_frame(app);
    });
    visual.executor().advance_clock(Duration::from_millis(100));
    visual.update(|window, app| {
        window.render_frame(app);
        assert!((painted_surface_width(window) - 120.).abs() < 0.05);
        assert_eq!(window.find("sized-button").bounds(), original);
        window.pointer_up(point(px(300.), px(300.)), gpui_kit::MouseButton::Left, app);
        window.render_frame(app);
    });
    visual.executor().advance_clock(Duration::from_millis(240));
    visual.update(|window, app| {
        window.render_frame(app);
        assert!((painted_surface_width(window) - 120.).abs() < 0.05);
    });
}

#[gpui_kit::test]
fn wide_button_surface_scale_is_pixel_bounded(cx: &mut TestAppContext) {
    cx.update(|app| {
        gpui_kit::component::init(app);
        style::init(app);
        app.set_reduce_motion(false);
    });
    let (_, visual) = cx.add_window_view(|window, cx| {
        let view = cx.new(|_| SurfaceSizing {
            flat: false,
            width: 500.,
        });
        Root::new(view, window, cx)
    });
    let original = visual.update(|window, app| {
        window.render_frame(app);
        let bounds = window.find("sized-button").bounds();
        assert_eq!(bounds.size.width, px(500.));
        window.pointer_move(bounds.center(), None, app);
        window.render_frame(app);
        bounds
    });
    visual
        .executor()
        .advance_clock(crate::ui::motion::CONTROL_HOVER);
    visual.update(|window, app| {
        window.render_frame(app);
        assert!(
            (painted_surface_width(window) - 502.).abs() < 0.1,
            "wide hover surface must clamp at +2px: {}",
            painted_surface_width(window)
        );
        window.pointer_down(original.center(), gpui_kit::MouseButton::Left, app);
        window.render_frame(app);
    });
    visual
        .executor()
        .advance_clock(crate::ui::motion::CONTROL_PRESS);
    visual.update(|window, app| {
        window.render_frame(app);
        assert!(
            (painted_surface_width(window) - 496.).abs() < 0.1,
            "wide press surface must clamp at -4px: {}",
            painted_surface_width(window)
        );
        assert_eq!(window.find("sized-button").bounds(), original);
    });
}

struct WipeView {
    progress: f32,
    reverse: bool,
}
impl Render for WipeView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(200.))
            .h(px(40.))
            .child(super::super::motion_controls::wipe_direction(
                div()
                    .size_full()
                    .bg(gpui_kit::rgb(0x00ff00))
                    .into_any_element(),
                Some(
                    div()
                        .size_full()
                        .bg(gpui_kit::rgb(0xff0000))
                        .into_any_element(),
                ),
                self.progress,
                self.reverse,
            ))
    }
}

#[gpui_kit::test]
fn wipe_direction_sweeps_forward_and_reverse(cx: &mut TestAppContext) {
    cx.update(|app| {
        gpui_kit::init(app);
        style::init(app);
    });
    for (reverse, outgoing_range, current_range) in [
        (false, (50., 200.), (0., 50.)),
        (true, (0., 150.), (150., 200.)),
    ] {
        let (_, visual) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| WipeView {
                progress: 0.25,
                reverse,
            });
            Root::new(view, window, cx)
        });
        visual.update(|window, app| {
            window.render_frame(app);
            let outgoing_color: gpui_kit::Hsla = gpui_kit::rgb(0xff0000).into();
            let current_color: gpui_kit::Hsla = gpui_kit::rgb(0x00ff00).into();
            let clip_for = |color: gpui_kit::Hsla| {
                let quad = window
                    .painted_quads()
                    .into_iter()
                    .find(|quad| quad.background.as_solid() == Some(color))
                    .expect("wipe quad painted");
                let visible = quad.bounds.intersect(&quad.content_mask.bounds);
                (
                    visible.left().0 / window.scale_factor(),
                    visible.right().0 / window.scale_factor(),
                )
            };
            let out = clip_for(outgoing_color);
            let cur = clip_for(current_color);
            assert!(
                (out.0 - outgoing_range.0).abs() < 0.1 && (out.1 - outgoing_range.1).abs() < 0.1,
                "reverse={reverse}: outgoing={out:?}"
            );
            assert!(
                (cur.0 - current_range.0).abs() < 0.1 && (cur.1 - current_range.1).abs() < 0.1,
                "reverse={reverse}: current={cur:?}"
            );
        });
    }
}
