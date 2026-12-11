// SPDX-License-Identifier: GPL-3.0-or-later
//! One-shot icon micro-motions on hover entry or icon swap.
//! Every motion settles at [`Pose::REST`] with zero pending frames and is
//! bypassed completely when `cx.reduce_motion()` is enabled.
#![allow(dead_code)]

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Div, ElementId, Hsla, InteractiveElement as _,
    IntoElement, Pixels, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Transformation, div, point, px, radians, size,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::PI;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Cubic-bezier timing sampled by icon motion curves.
fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let curve = |a: f32, b: f32, s: f32| {
        let u = 1. - s;
        3. * u * u * s * a + 3. * u * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0f32, 1f32);
    for _ in 0..24 {
        let mid = (low + high) / 2.;
        if curve(x1, x2, mid) < t {
            low = mid;
        } else {
            high = mid;
        }
    }
    curve(y1, y2, (low + high) / 2.)
}

fn ease_enter(t: f32) -> f32 {
    bezier(0.33, 1., 0.68, 1., t)
}

fn ease_move(t: f32) -> f32 {
    bezier(0.33, 0., 0.1, 1., t)
}

fn ease_out(t: f32) -> f32 {
    bezier(0.1, 0.9, 0.2, 1., t)
}

/// Out quickly and back at leisure: 0 at both ends, 1 a fifth of the way in.
fn there_and_back(t: f32) -> f32 {
    (PI * ease_enter(t)).sin()
}

/// What an icon does when its control is pointed at or its glyph swaps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum IconMotionKind {
    /// Turns from this many degrees back to rest.
    Spin(f32),
    /// Swings this many degrees and back.
    Swing(f32),
    /// Moves this far (px) and back.
    Nudge(f32, f32),
    /// Swells slightly and settles.
    Pop,
    /// Closes and opens, as an eye.
    Blink,
    /// Enters in place of the icon it replaced.
    Enter,
}

/// How an icon is transformed at one instant of its motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    pub scale: (f32, f32),
    /// Clockwise rotation in radians.
    pub turn: f32,
    pub shift: (f32, f32),
    pub alpha: f32,
}

impl Pose {
    pub const REST: Pose = Pose {
        scale: (1., 1.),
        turn: 0.,
        shift: (0., 0.),
        alpha: 1.,
    };
}

impl IconMotionKind {
    /// Selects a motion matching the icon's visual affordance.
    pub(crate) fn of(icon: IconName) -> Self {
        Self::of_path(icon.path().as_ref())
    }

    pub(crate) fn of_path(path: &str) -> Self {
        match path {
            "icons/settings.svg" | "icons/settings-2.svg" => Self::Spin(-60.),
            "icons/refresh-cw.svg" | "icons/rotate-cw.svg" => Self::Spin(-360.),
            "icons/rotate-ccw.svg" => Self::Spin(360.),
            "icons/sun.svg" | "icons/moon.svg" => Self::Swing(180.),
            "icons/sparkles.svg" => Self::Swing(18.),
            "icons/trash-2.svg" | "icons/trash.svg" => Self::Swing(-10.),
            "icons/download.svg" | "icons/arrow-down-to-line.svg" | "icons/chevron-down.svg" => {
                Self::Nudge(0., 2.)
            }
            "icons/chevron-up.svg" => Self::Nudge(0., -2.),
            "icons/external-link.svg" => Self::Nudge(1.5, -1.5),
            "icons/chevron-right.svg" | "icons/arrow-right.svg" => Self::Nudge(2., 0.),
            "icons/arrow-left.svg" => Self::Nudge(-2., 0.),
            "icons/keyboard.svg" => Self::Nudge(0., 1.),
            "icons/eye.svg" | "icons/eye-off.svg" => Self::Blink,
            _ => Self::Pop,
        }
    }

    pub(crate) fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Self::Spin(degrees) if degrees.abs() >= 180. => 620,
            Self::Spin(_) => 420,
            Self::Swing(_) => 460,
            Self::Nudge(..) => 420,
            Self::Pop => 320,
            Self::Blink => 240,
            Self::Enter => 260,
        })
    }

    /// Progress (0..1) of a play begun at `since` sampled at `now`, or `None`
    /// when no play is active or it has finished.
    pub(crate) fn played(self, since: Option<Instant>, now: Instant) -> Option<f32> {
        let t = now.saturating_duration_since(since?).as_secs_f32() / self.duration().as_secs_f32();
        (t < 1.).then_some(t)
    }

    /// Pose at normalized progress `t`; returns [`Pose::REST`] once `t >= 1.0`.
    pub(crate) fn pose(self, t: f32) -> Pose {
        if t >= 1. {
            return Pose::REST;
        }
        let t = t.max(0.);
        match self {
            Self::Spin(degrees) => Pose {
                turn: degrees.to_radians() * (1. - ease_move(t)),
                ..Pose::REST
            },
            Self::Swing(degrees) => Pose {
                turn: degrees.to_radians() * there_and_back(t),
                ..Pose::REST
            },
            Self::Nudge(x, y) => {
                let far = there_and_back(t);
                Pose {
                    shift: (x * far, y * far),
                    ..Pose::REST
                }
            }
            Self::Pop => {
                let scale = 1. + 0.14 * there_and_back(t);
                Pose {
                    scale: (scale, scale),
                    ..Pose::REST
                }
            }
            Self::Blink => Pose {
                scale: (1., 1. - 0.82 * (PI * t).sin()),
                ..Pose::REST
            },
            Self::Enter => {
                let scale = 0.6 + 0.4 * bezier(0.34, 1.56, 0.64, 1., t);
                Pose {
                    scale: (scale, scale),
                    alpha: ease_out((t / 0.5).min(1.)),
                    ..Pose::REST
                }
            }
        }
    }
}

struct Play {
    plays: u64,
    since: Option<Instant>,
    path: SharedString,
    entered: bool,
}

/// Tracks one-shot icon animations across controls by control key.
#[derive(Clone, Default)]
pub(crate) struct IconMotions {
    plays: Rc<RefCell<HashMap<SharedString, Play>>>,
}

impl IconMotions {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Renders `icon` for `control`, playing its hover or swap motion once when
    /// active and settling at [`Pose::REST`] with zero pending frames.
    pub(crate) fn moving_icon(
        &self,
        control: impl Into<SharedString>,
        icon: IconName,
        color: Option<Hsla>,
        side: Option<Pixels>,
        cx: &App,
    ) -> AnyElement {
        let control = control.into();
        let path = icon.path();
        let still = cx.reduce_motion();
        let now = cx.background_executor().now();
        let (plays, entered, since) = {
            let mut all = self.plays.borrow_mut();
            if all.len() > 512 && !all.contains_key(&control) {
                all.clear();
            }
            let play = all.entry(control).or_insert_with(|| Play {
                plays: 0,
                since: None,
                path: path.clone(),
                entered: false,
            });
            if play.path != path {
                play.path = path.clone();
                if !still {
                    play.plays += 1;
                    play.since = Some(now);
                    play.entered = true;
                }
            }
            (play.plays, play.entered, play.since)
        };

        let mut glyph = Icon::new(icon);
        if let Some(color) = color {
            glyph = glyph.text_color(color);
        }
        if let Some(side) = side {
            glyph = glyph.size(side);
        }

        let motion = if entered {
            IconMotionKind::Enter
        } else {
            IconMotionKind::of(icon)
        };
        let Some(since) = since.filter(|&at| !still && motion.played(Some(at), now).is_some())
        else {
            return glyph.into_any_element();
        };
        let start_t = motion.played(Some(since), now).unwrap_or(1.);
        let remaining = motion.duration().mul_f32((1. - start_t).clamp(0., 1.));
        if remaining.is_zero() {
            return glyph.into_any_element();
        }

        glyph
            .with_animation(
                ElementId::NamedInteger("icon-motion".into(), plays),
                Animation::new(remaining),
                move |glyph, delta| {
                    let t = (start_t + (1. - start_t) * delta).clamp(0., 1.);
                    let pose = motion.pose(t);
                    if pose == Pose::REST {
                        return glyph;
                    }
                    let mut transform = Transformation::scale(size(pose.scale.0, pose.scale.1))
                        .with_rotation(radians(pose.turn))
                        .with_translation(point(px(pose.shift.0), px(pose.shift.1)));
                    if pose.alpha < 1. {
                        transform = transform.with_alpha(pose.alpha);
                    }
                    glyph.transform(transform)
                },
            )
            .into_any_element()
    }

    /// Overlay probe placed inside a `relative()` control to trigger `control`'s
    /// icon motion once per hover entry.
    pub(crate) fn icon_probe(&self, control: impl Into<SharedString>) -> Stateful<Div> {
        let control = control.into();
        let plays = self.plays.clone();
        div()
            .id(ElementId::NamedChild(
                ElementId::from(control.clone()).into(),
                "icon-probe".into(),
            ))
            .absolute()
            .inset_0()
            .hover(|style| style)
            .on_hover(move |hovered, window, cx| {
                if *hovered
                    && !cx.reduce_motion()
                    && let Some(play) = plays.borrow_mut().get_mut(&control)
                {
                    play.plays += 1;
                    play.since = Some(cx.background_executor().now());
                    play.entered = false;
                    window.refresh();
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{IconMotionKind, IconMotions, Pose, there_and_back};
    use gpui_kit::assets::IconName;
    use gpui_kit::base::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Context, Render, TestAppContext, Window, div, prelude::*, px};
    use std::time::{Duration, Instant};

    const ALL: [IconMotionKind; 8] = [
        IconMotionKind::Spin(-60.),
        IconMotionKind::Spin(360.),
        IconMotionKind::Swing(-18.),
        IconMotionKind::Nudge(2., 0.),
        IconMotionKind::Nudge(1.5, -1.5),
        IconMotionKind::Pop,
        IconMotionKind::Blink,
        IconMotionKind::Enter,
    ];

    fn at_rest(pose: Pose) -> bool {
        (pose.scale.0 - 1.).abs() < 1e-4
            && (pose.scale.1 - 1.).abs() < 1e-4
            && pose.turn.abs() < 1e-4
            && pose.shift.0.abs() < 1e-4
            && pose.shift.1.abs() < 1e-4
            && pose.alpha > 0.9999
    }

    #[test]
    fn play_runs_once_and_stops_when_complete() {
        let since = Instant::now();
        let at = |ms: u64| since + Duration::from_millis(ms);
        let motion = IconMotionKind::Spin(-60.);
        assert_eq!(motion.played(None, at(0)), None);
        let t = motion.played(Some(since), at(210)).unwrap();
        assert!((t - 0.5).abs() < 1e-3, "{t}");
        assert_eq!(motion.played(Some(since), since + motion.duration()), None);
        assert_eq!(motion.played(Some(since), at(60_000)), None);
        assert_eq!(motion.played(Some(at(5)), since), Some(0.));
    }

    #[test]
    fn every_motion_converges_to_pose_rest() {
        for motion in ALL {
            assert_eq!(motion.pose(1.), Pose::REST, "{motion:?}");
            assert_eq!(motion.pose(1.5), Pose::REST, "{motion:?}");
            assert!(motion.duration().as_millis() <= 700, "{motion:?}");
            let last = motion.pose(0.995);
            assert!((last.scale.0 - 1.).abs() < 0.02, "{motion:?}");
            assert!((last.scale.1 - 1.).abs() < 0.02, "{motion:?}");
            assert!(last.turn.abs() < 0.03, "{motion:?}");
            assert!(
                last.shift.0.abs() < 0.1 && last.shift.1.abs() < 0.1,
                "{motion:?}"
            );
            assert!(last.alpha > 0.99, "{motion:?}");
        }
    }

    #[test]
    fn return_motions_start_at_rest_and_respect_bounds() {
        assert!(there_and_back(0.).abs() < 1e-5);
        assert!(there_and_back(0.2) > 0.9);
        for motion in [
            IconMotionKind::Swing(-18.),
            IconMotionKind::Nudge(2., 0.),
            IconMotionKind::Pop,
            IconMotionKind::Blink,
        ] {
            assert!(at_rest(motion.pose(0.)), "{motion:?}");
        }
        let far = (0..=100)
            .map(|step| {
                IconMotionKind::Nudge(2., -1.)
                    .pose(step as f32 / 100.)
                    .shift
            })
            .fold((0f32, 0f32), |far, at| (far.0.max(at.0), far.1.min(at.1)));
        assert!(far.0 > 1.9 && far.0 <= 2.);
        assert!(far.1 < -0.95 && far.1 >= -1.);
    }

    #[test]
    fn icon_paths_resolve_expected_motions() {
        assert_eq!(
            IconMotionKind::of(IconName::Settings2),
            IconMotionKind::Spin(-60.)
        );
        assert_eq!(
            IconMotionKind::of(IconName::RefreshCw),
            IconMotionKind::Spin(-360.)
        );
        assert_eq!(
            IconMotionKind::of(IconName::Sun),
            IconMotionKind::Swing(180.)
        );
        assert_eq!(IconMotionKind::of(IconName::Eye), IconMotionKind::Blink);
        assert_eq!(
            IconMotionKind::of(IconName::Download),
            IconMotionKind::Nudge(0., 2.)
        );
    }

    struct IconMotionFixture {
        motions: IconMotions,
        dark: bool,
    }

    impl Render for IconMotionFixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let icon = if self.dark {
                IconName::Sun
            } else {
                IconName::Moon
            };
            div().size_full().p_4().child(
                div()
                    .id("icon-motion-btn")
                    .relative()
                    .size(px(36.))
                    .child(
                        self.motions
                            .moving_icon("theme-btn", icon, None, Some(px(18.)), cx),
                    )
                    .child(self.motions.icon_probe("theme-btn")),
            )
        }
    }

    #[gpui_kit::test]
    fn icon_swap_and_reduce_motion_settle_with_zero_pending_frames(cx: &mut TestAppContext) {
        cx.update(|app| {
            gpui_kit::init(app);
            crate::ui::style::init(app);
            app.set_reduce_motion(false);
        });
        let view = cx.new(|_| IconMotionFixture {
            motions: IconMotions::new(),
            dark: true,
        });
        let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
        visual.update(|window, app| {
            window.render_frame(app);
            assert_eq!(window.simulate_next_frame(app), 0);
            view.update(app, |this, cx| {
                this.dark = false;
                cx.notify();
            });
            window.render_frame(app);
        });
        // Advance past Enter duration (260ms) so the animation completes and stops.
        visual.executor().advance_clock(Duration::from_millis(300));
        visual.update(|window, app| {
            // Drain the frame callback already queued while the animation was running.
            window.simulate_next_frame(app);
            window.render_frame(app);
            assert_eq!(window.simulate_next_frame(app), 0);
            // Under reduced motion, icon swap must not schedule any animation frames.
            app.set_reduce_motion(true);
            view.update(app, |this, cx| {
                this.dark = true;
                cx.notify();
            });
            window.render_frame(app);
            assert_eq!(window.simulate_next_frame(app), 0);
        });
    }
}
