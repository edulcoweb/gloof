//! The Microphone Module of the Bar: its chip. Its Flyout is in `flyouts/mic.rs`.
//!
//! The chip is the glyph of a microphone (struck through while the default input is muted), then
//! the level as the `value_display` option says. It is hidden when there is no input device, and,
//! with `show = "muted"`, while the input is live. A click mutes or unmutes (`click = "mute"`), or
//! opens the Flyout (`click = "flyout"`); with `click = "mute"` a right click opens the Flyout. The
//! wheel moves the level by [`loof_ipc::mic::WHEEL_STEP`] per notch.

use gpui::{AnyElement, Context, FontWeight, MouseButton, SharedString, div, img, prelude::*, px};
use loof_ipc::mic::{MicState, TOPIC, method};
use serde_json::{Value, json};

use crate::bar::{Bar, Gauge, RESOURCE_ICON, Reaction, ValueDisplay, wheel_steps};
use crate::bar_theme::ChipKind;

use super::Kind;

/// What a click on the chip does (`click`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Click {
    Mute,
    Flyout,
}

/// What the level shows next to the glyph (`value_display`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Display {
    None,
    Percentage,
    Vertical,
    Radial,
}

/// The options of the Module, as the config declares them: an absent or unknown value is the
/// product default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub click: Click,
    /// The wheel moves the level.
    pub wheel: bool,
    pub display: Display,
    /// Visible only while the input is muted (`show = "muted"`).
    pub only_muted: bool,
}

impl Options {
    pub(crate) fn parse(options: &Value) -> Self {
        let text = |key: &str| options.get(key).and_then(Value::as_str);
        Self {
            click: match text("click") {
                Some("flyout") => Click::Flyout,
                _ => Click::Mute,
            },
            wheel: text("wheel") != Some("none"),
            display: match text("value_display") {
                Some("percentage") => Display::Percentage,
                Some("vertical_gauge") => Display::Vertical,
                Some("radial_gauge") => Display::Radial,
                _ => Display::None,
            },
            only_muted: text("show") == Some("muted"),
        }
    }

    /// Whether the chip is drawn for `state`: there is an input, and, as a reminder, it is muted
    /// when that is all the Module is for.
    pub(crate) fn shows(&self, state: &MicState) -> bool {
        state.present && (!self.only_muted || state.muted)
    }

    /// A right click opens the Flyout when a left click does not.
    fn right_click_opens(&self) -> bool {
        self.click != Click::Flyout
    }
}

/// How a click answers: always a control, since both clicks do something.
pub(super) fn reaction(_options: &Value) -> Reaction {
    Reaction::Control
}

/// The state the `mic` topic last carried; nothing known is no input.
fn state_of(value: Option<&Value>) -> MicState {
    value
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

/// The widest text of the percentage display, which fixes the box it sits in.
const WIDEST: &str = "100%";

impl Bar {
    /// The chip of the Module at `id`; `None` draws nothing. The last value of the `mic` topic
    /// is `self.values["mic"]`.
    pub(super) fn mic_chip(
        &mut self,
        options: &Value,
        id: String,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let options = Options::parse(options);
        let state = state_of(self.values.get(TOPIC));
        if !options.shows(&state) {
            return None;
        }
        let with_value = options.display != Display::None;
        // The glyph leads a value in the muted colour; alone, it is the chip's content.
        let glyph = crate::glyphs::mic(
            state.muted,
            self.theme.icon_inks.ink(
                crate::bar_theme::ChipKind::Mic,
                if with_value {
                    self.theme.muted
                } else {
                    self.theme.text
                },
            ),
            RESOURCE_ICON,
            scale,
        );
        let level = if state.muted { 0 } else { state.pct };
        let chip =
            match options.display {
                Display::Vertical | Display::Radial => self.gauge_chip(
                    id.clone(),
                    TOPIC,
                    "MIC",
                    Some(glyph),
                    Gauge {
                        icon: true,
                        display: if options.display == Display::Vertical {
                            ValueDisplay::Vertical
                        } else {
                            ValueDisplay::Radial
                        },
                        resource_monitor: false,
                        align: crate::popup::Align::End,
                    },
                    Some(level),
                    String::new(),
                    false,
                    scale,
                ),
                Display::None | Display::Percentage => {
                    let value =
                        (options.display == Display::Percentage).then(|| {
                            let color = crate::dock_theme::color(if state.muted {
                                self.theme.muted
                            } else {
                                self.theme.text
                            });
                            // A box as wide as the widest figure, the figure right-aligned in it: the Bar
                            // never shifts when the level crosses 10 or 100.
                            div()
                                .relative()
                                .flex_none()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(div().invisible().child(WIDEST))
                                .child(div().absolute().top_0().right_0().text_color(color).child(
                                    SharedString::from(format!("{}%", state.pct.clamp(0, 100))),
                                ))
                        });
                    div()
                        .id(SharedString::from(id.clone()))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .map(|chip| self.control(Some(ChipKind::Mic)).apply(chip))
                        .child(self.windy(img(glyph).flex_none().size(px(RESOURCE_ICON))))
                        .children(value)
                }
            };
        let key = id;
        let probe_key = key.clone();
        let chip = chip
            .relative()
            .child(crate::bar::probe(&self.layout, move |layout, bounds| {
                layout.items.insert(probe_key.clone(), bounds);
            }));
        let chip = match options.click {
            // The Flyout opens on the press, like the Bar's other popups: a second press closes it.
            Click::Flyout => chip.on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let key = key.clone();
                    move |bar, event: &gpui::MouseDownEvent, window, cx| {
                        bar.open_module_flyout(Kind::Mic, &key, event.position.x, window, cx)
                    }
                }),
            ),
            Click::Mute => chip.on_click(cx.listener(|bar, _, _, _| {
                bar.send(method::TOGGLE_MUTE, json!({}));
            })),
        };
        let chip = if options.right_click_opens() {
            chip.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |bar, event: &gpui::MouseDownEvent, window, cx| {
                    // Its Flyout is its menu: the Bar behind it offers nothing.
                    cx.stop_propagation();
                    bar.open_module_flyout(Kind::Mic, &key, event.position.x, window, cx)
                }),
            )
        } else {
            chip
        };
        Some(if options.wheel {
            chip.on_scroll_wheel(cx.listener(|bar, event: &gpui::ScrollWheelEvent, _, _| {
                let delta = match event.delta {
                    gpui::ScrollDelta::Lines(lines) => f32::from(px(lines.y * 40.)),
                    gpui::ScrollDelta::Pixels(pixels) => f32::from(pixels.y),
                };
                let (steps, rest) = wheel_steps(bar.wheel + delta);
                bar.wheel = rest;
                if steps != 0 {
                    // Wheel up (positive delta in GPUI) raises the level.
                    bar.send(
                        method::ADJUST_LEVEL,
                        json!({ "delta": i64::from(steps) * loof_ipc::mic::WHEEL_STEP }),
                    );
                }
            }))
            .into_any_element()
        } else {
            chip.into_any_element()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(present: bool, pct: i64, muted: bool) -> MicState {
        MicState {
            present,
            pct,
            muted,
        }
    }

    #[test]
    fn the_defaults_are_the_registry_ones() {
        let options = Options::parse(&Value::Null);
        assert_eq!(
            options,
            Options {
                click: Click::Mute,
                wheel: true,
                display: Display::None,
                only_muted: false,
            }
        );
        assert_eq!(Options::parse(&json!({})), options);
        // An unknown value is the default, not an error.
        assert_eq!(
            Options::parse(&json!({ "click": "toaster", "value_display": 3, "show": "never" })),
            options
        );
    }

    #[test]
    fn each_option_reads_its_values() {
        let options = Options::parse(&json!({
            "click": "flyout",
            "wheel": "none",
            "value_display": "radial_gauge",
            "show": "muted"
        }));
        assert_eq!(options.click, Click::Flyout);
        assert!(!options.wheel);
        assert_eq!(options.display, Display::Radial);
        assert!(options.only_muted);
        for (value, display) in [
            ("none", Display::None),
            ("percentage", Display::Percentage),
            ("vertical_gauge", Display::Vertical),
            ("radial_gauge", Display::Radial),
        ] {
            assert_eq!(
                Options::parse(&json!({ "value_display": value })).display,
                display
            );
        }
    }

    #[test]
    fn the_chip_hides_without_an_input_and_when_it_has_nothing_to_remind() {
        let always = Options::parse(&json!({}));
        assert!(always.shows(&state(true, 62, false)));
        assert!(always.shows(&state(true, 62, true)));
        assert!(!always.shows(&state(false, 0, false)));
        assert!(!always.shows(&MicState::default()));
        let reminder = Options::parse(&json!({ "show": "muted" }));
        assert!(!reminder.shows(&state(true, 62, false)));
        assert!(reminder.shows(&state(true, 62, true)));
        assert!(!reminder.shows(&state(false, 0, true)));
    }

    #[test]
    fn a_right_click_opens_the_flyout_only_when_the_left_one_does_not() {
        assert!(Options::parse(&json!({ "click": "mute" })).right_click_opens());
        assert!(Options::parse(&json!({})).right_click_opens());
        assert!(!Options::parse(&json!({ "click": "flyout" })).right_click_opens());
    }

    #[test]
    fn no_topic_value_is_no_input() {
        assert_eq!(state_of(None), MicState::default());
        assert_eq!(state_of(Some(&json!("garbage"))), MicState::default());
        assert_eq!(
            state_of(Some(&json!({ "present": true, "pct": 40, "muted": true }))),
            state(true, 40, true)
        );
    }

    #[test]
    fn the_module_always_answers_the_hand() {
        assert_eq!(reaction(&Value::Null), Reaction::Control);
        assert_eq!(reaction(&json!({ "click": "flyout" })), Reaction::Control);
    }
}

/// The chip under a shipped Theme, drawn off screen and captured in-process, as the Bar of
/// `crate::theme_captures` is: a Bar holding just this Module, fed with a payload for each state.
/// GPUI runs one application per process: one Theme per run.
///
/// ```powershell
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_mic_chip -- --ignored
/// ```
#[cfg(test)]
mod captures {
    use std::time::{Duration, Instant};

    use gpui::{AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds};
    use gpui::{WindowKind, WindowOptions};

    use super::*;

    /// A surface laid on a plain ground, as the desktop would show behind it.
    struct Ground {
        color: u32,
        child: gpui::AnyView,
    }

    impl gpui::Render for Ground {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut Context<Self>,
        ) -> impl gpui::IntoElement {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgb(self.color))
                .child(self.child.clone())
        }
    }

    /// The states of the chip: file name, the Module's options and the `mic` payload.
    fn states() -> Vec<(&'static str, Value, Value)> {
        let live = |pct: i64| json!({ "present": true, "pct": pct, "muted": false });
        let muted = json!({ "present": true, "pct": 62, "muted": true });
        vec![
            ("live", json!({}), live(62)),
            ("muted", json!({}), muted.clone()),
            (
                "percentage",
                json!({ "value_display": "percentage" }),
                live(62),
            ),
            (
                "percentage-5",
                json!({ "value_display": "percentage" }),
                live(5),
            ),
            (
                "percentage-100",
                json!({ "value_display": "percentage" }),
                live(100),
            ),
            (
                "percentage-muted",
                json!({ "value_display": "percentage" }),
                muted.clone(),
            ),
            (
                "vertical",
                json!({ "value_display": "vertical_gauge" }),
                live(62),
            ),
            (
                "radial",
                json!({ "value_display": "radial_gauge" }),
                live(62),
            ),
            // Nothing is drawn: the chip is a reminder, and the input is live.
            ("hidden-reminder", json!({ "show": "muted" }), live(62)),
        ]
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_mic_chip() {
        const SIZE: (f32, f32) = (150., 36.);
        let themes = crate::theme_captures::themes();
        assert_eq!(
            themes.len(),
            1,
            "one Theme per run: LOOF_THEME_CAPTURE_ONLY=<id>"
        );
        let (theme, values) = themes.into_iter().next().expect("a Theme");
        let style = crate::theme_captures::style(
            &[loof_style::bar::tokens(), loof_style::systray::drag()].concat(),
            &values,
        );
        // The ground that stands behind the Theme: a dark desktop for a dark Theme.
        let ground = if theme == "daylight" {
            0xf1e4dc
        } else {
            0x1c1c22
        };
        let out = crate::theme_captures::out_dir(theme);
        let expected = states().len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (name, options, payload) in states() {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let style = style.clone();
                let handle = cx
                    .open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                gpui::point(px(0.), px(0.)),
                                gpui::size(px(1.), px(1.)),
                            ))),
                            titlebar: None,
                            focus: false,
                            show: false,
                            kind: WindowKind::PopUp,
                            is_movable: false,
                            is_resizable: false,
                            window_background: WindowBackgroundAppearance::Opaque,
                            ..Default::default()
                        },
                        |_, cx| {
                            let child: gpui::AnyView = cx
                                .new(|cx| {
                                    let mut bar = Bar::new(
                                        loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                                        std::path::PathBuf::new(),
                                        commands,
                                        false,
                                    );
                                    bar.set_style(&style, true);
                                    bar.without_material();
                                    bar.configure(
                                        &json!({
                                            "edge": "top",
                                            "end": [{ "type": "mic", "options": options }]
                                        }),
                                        true,
                                        cx,
                                    );
                                    bar.feed_at(TOPIC, payload, Instant::now());
                                    bar
                                })
                                .into();
                            cx.new(|_| Ground {
                                color: ground,
                                child,
                            })
                        },
                    )
                    .expect("window");
                windows.push((handle, out.join(format!("mic-chip-{name}.png"))));
            }
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    for (handle, _) in &windows {
                        let _ = handle.update(cx, |_, window, _| {
                            crate::module_flyout::capture::park(window, SIZE)
                        });
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                }
                for (handle, path) in &windows {
                    match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                        Ok(()) => done.borrow_mut().push(path.clone()),
                        Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                    }
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        for path in written.borrow().iter() {
            eprintln!("[capture] {}", path.display());
        }
        assert_eq!(written.borrow().len(), expected, "a capture failed");
    }
}
