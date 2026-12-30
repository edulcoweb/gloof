//! The Brightness Module of the Bar: its chip. Its Flyout is in `flyouts/brightness.rs`.
//!
//! The chip is the sun and the brightness of the screen the Bar is on, which the `brightness` topic
//! lists with the others and the Bar finds by its own `monitor` target (the way a surface finds its
//! screen). The sun dims into dots under half of the brightness. The value is a percentage in a
//! box as wide as `100%`, measured by the real font (the wheel never moves its neighbours), a
//! vertical or a circular gauge, or nothing: the sun alone.
//!
//! The chip draws nothing while that screen cannot be dimmed from here (no WMI level, no answer to
//! DDC/CI) and before its level has been read. A click opens the Flyout; the wheel changes the
//! brightness of the screen by `step` percent a notch, relative to the level the core holds, so
//! that quick notches add up.

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use loof_ipc::brightness::{BrightnessDisplay, BrightnessStatus, NIGHT_LIGHT, STEP, TOPIC};
use serde_json::{Map, Value, json};

use crate::bar::{Bar, Gauge, RESOURCE_ICON, Reaction, ValueDisplay, wheel_steps};

/// The widest percentage the value's box keeps room for.
const WIDEST_PERCENT: &str = "100%";

/// Under this brightness the sun is drawn dim.
pub(crate) const DIM_UNDER: u8 = 50;

/// The options of a Brightness Module, as its declaration gives them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Options {
    /// `wheel = "level"` (the default): the wheel changes the brightness.
    pub wheel: bool,
    /// Percent a notch of the wheel (or a key of the Flyout) moves the brightness by, 1 to 20.
    pub step: i32,
    /// How the value is shown; `None`: the sun alone.
    pub display: Option<ValueDisplay>,
}

impl Options {
    pub(crate) fn parse(options: &Value) -> Self {
        let text = |key: &str| options.get(key).and_then(Value::as_str);
        Self {
            wheel: text("wheel") != Some("none"),
            step: options
                .get("step")
                .and_then(Value::as_i64)
                .map_or(5, |step| step.clamp(1, 20) as i32),
            display: match text("value_display") {
                Some("none") => None,
                Some("vertical_gauge") => Some(ValueDisplay::Vertical),
                Some("radial_gauge") => Some(ValueDisplay::Radial),
                _ => Some(ValueDisplay::Percentage),
            },
        }
    }
}

/// A click opens the Flyout, wherever on the chip.
pub(super) fn reaction(_options: &Value) -> Reaction {
    Reaction::Control
}

/// The options the Flyout of a Bar gets: those of the declaration and, as `screen`, the monitor
/// target of the Bar, which it needs to put the Bar's own screen first.
pub(super) fn with_screen(options: &Value, screen: &str) -> Value {
    let mut options = match options {
        Value::Object(map) => map.clone(),
        _ => Map::new(),
    };
    options.insert("screen".to_owned(), Value::String(screen.to_owned()));
    Value::Object(options)
}

/// The brightness the chip shows for `display`: none while it cannot be dimmed or has not been read.
pub(crate) fn shown(display: &BrightnessDisplay) -> Option<u8> {
    display.adjustable.then_some(display.percent).flatten()
}

/// The change of the brightness for `steps` notches of the wheel.
pub(crate) fn wheel_delta(steps: i32, step: i32) -> i32 {
    steps * step
}

impl Bar {
    /// The chip of the Module at `id`; `None` draws nothing. The last value of the `brightness`
    /// topic is `self.values["brightness"]`.
    pub(super) fn brightness_chip(
        &mut self,
        options: &Value,
        id: String,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let options = Options::parse(options);
        let status = self
            .values
            .get(TOPIC)
            .and_then(BrightnessStatus::from_payload)?;
        let display = status.screen_of(&self.screen)?;
        let percent = shown(display)?;
        let device = display.device.clone();
        let sun = crate::glyphs::sun(
            percent < DIM_UNDER,
            self.theme
                .icon_inks
                .ink(crate::bar_theme::ChipKind::Brightness, self.theme.muted),
            RESOURCE_ICON,
            scale,
        );
        let text = crate::dock_theme::color(self.theme.text);
        let chip = match options.display {
            Some(gauge @ (ValueDisplay::Vertical | ValueDisplay::Radial)) => self.gauge_chip(
                id.clone(),
                TOPIC,
                "",
                Some(sun),
                Gauge {
                    icon: true,
                    display: gauge,
                    resource_monitor: false,
                    align: crate::popup::Align::End,
                },
                Some(i64::from(percent)),
                String::new(),
                false,
                scale,
            ),
            value => {
                let chip = div()
                    .id(SharedString::from(id.clone()))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .map(|chip| {
                        self.control(Some(crate::bar_theme::ChipKind::Brightness))
                            .apply(chip)
                    })
                    .child(self.windy(gpui::img(sun).flex_none().size(px(RESOURCE_ICON))));
                if value.is_some() {
                    chip.child(super::gpu::fixed(
                        format!("{percent}%"),
                        WIDEST_PERCENT,
                        text,
                    ))
                } else {
                    chip
                }
            }
        };
        let direct = (NIGHT_LIGHT, json!({}));
        let chip = self.module_click(chip, &id, TOPIC, false, direct, cx);
        Some(if options.wheel {
            chip.on_scroll_wheel(
                cx.listener(move |bar, event: &gpui::ScrollWheelEvent, _, _| {
                    let delta = match event.delta {
                        gpui::ScrollDelta::Lines(lines) => f32::from(px(lines.y * 40.)),
                        gpui::ScrollDelta::Pixels(pixels) => f32::from(pixels.y),
                    };
                    let (steps, rest) = wheel_steps(bar.wheel + delta);
                    bar.wheel = rest;
                    if steps != 0 {
                        // A wheel up is a positive delta: brighter.
                        bar.send(
                            STEP,
                            json!({ "device": device, "delta": wheel_delta(steps, options.step) }),
                        );
                    }
                }),
            )
            .into_any_element()
        } else {
            chip.into_any_element()
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    fn display(
        device: &str,
        primary: bool,
        adjustable: bool,
        percent: Option<u8>,
    ) -> BrightnessDisplay {
        BrightnessDisplay {
            device: device.into(),
            physical_id: Some(format!("edid:{device}")),
            primary,
            adjustable,
            percent,
            ..BrightnessDisplay::default()
        }
    }

    fn status() -> BrightnessStatus {
        BrightnessStatus {
            displays: vec![
                display(r"\\.\DISPLAY1", true, true, Some(70)),
                display(r"\\.\DISPLAY2", false, false, None),
                display(r"\\.\DISPLAY3", false, true, None),
                display(r"\\.\DISPLAY4", false, true, Some(25)),
            ],
        }
    }

    #[test]
    fn the_options_default_to_a_wheel_of_five_and_a_percentage() {
        let options = Options::parse(&Value::Null);
        assert_eq!(
            options,
            Options {
                wheel: true,
                step: 5,
                display: Some(ValueDisplay::Percentage)
            }
        );
        assert_eq!(Options::parse(&json!({})), options);
    }

    #[test]
    fn each_option_is_read_and_a_bad_one_falls_back() {
        let set = Options::parse(&json!({
            "wheel": "none", "step": 10, "value_display": "radial_gauge"
        }));
        assert!(!set.wheel);
        assert_eq!(set.step, 10);
        assert_eq!(set.display, Some(ValueDisplay::Radial));
        for (name, display) in [
            ("percentage", Some(ValueDisplay::Percentage)),
            ("vertical_gauge", Some(ValueDisplay::Vertical)),
            ("radial_gauge", Some(ValueDisplay::Radial)),
            ("none", None),
        ] {
            let parsed = Options::parse(&json!({ "value_display": name }));
            assert_eq!(parsed.display, display, "{name}");
        }
        let bad = Options::parse(&json!({ "wheel": 3, "step": "big", "value_display": "graph" }));
        assert_eq!(bad, Options::parse(&Value::Null));
        // The step stays within what the registry allows.
        assert_eq!(Options::parse(&json!({ "step": 0 })).step, 1);
        assert_eq!(Options::parse(&json!({ "step": 90 })).step, 20);
    }

    #[test]
    fn the_chip_is_hidden_for_a_screen_that_cannot_be_dimmed_or_is_not_read() {
        let status = status();
        let shown_on = |target: &str| status.screen_of(target).and_then(shown);
        assert_eq!(shown_on("primary"), Some(70));
        assert_eq!(shown_on(r"\\.\DISPLAY2"), None);
        assert_eq!(shown_on(r"\\.\DISPLAY3"), None);
        assert_eq!(shown_on(r"\\.\DISPLAY4"), Some(25));
    }

    #[test]
    fn the_wheel_moves_the_brightness_by_the_step() {
        assert_eq!(wheel_delta(2, 5), 10);
        assert_eq!(wheel_delta(-3, 10), -30);
        assert_eq!(DIM_UNDER, 50);
    }

    #[test]
    fn the_flyout_is_given_the_screen_of_its_bar() {
        let declared = json!({ "step": 10 });
        assert_eq!(
            with_screen(&declared, r"\\.\DISPLAY2"),
            json!({ "step": 10, "screen": r"\\.\DISPLAY2" })
        );
        assert_eq!(
            with_screen(&Value::Null, "primary"),
            json!({ "screen": "primary" })
        );
    }

    /// The `brightness` payload the captures feed: one screen, the Bar's own, at `percent`.
    pub(crate) fn sample(percent: u8) -> Value {
        json!({ "displays": [{
            "device": r"\\.\DISPLAY1", "primary": true, "name": "Built-in display",
            "internal": true, "adjustable": true, "percent": percent
        }] })
    }

    /// The chip in its states, under both shipped Themes, written to
    /// `<target>/captures-theme/<theme>/brightness-chip-<state>.png`: bright and dim with the
    /// percentage, the two gauges, and the sun alone. `LOOF_THEME_CAPTURE_ONLY=<id>` keeps one
    /// Theme.
    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_brightness_chip() {
        use gpui::{
            AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
            WindowOptions,
        };
        use std::time::{Duration, Instant};

        const SIZE: (f32, f32) = (110., 36.);
        let states: Vec<(&str, Value, Value)> = vec![
            ("bright", json!({}), sample(70)),
            ("dim", json!({}), sample(25)),
            (
                "vertical",
                json!({ "value_display": "vertical_gauge" }),
                sample(70),
            ),
            (
                "radial",
                json!({ "value_display": "radial_gauge" }),
                sample(70),
            ),
            ("icon", json!({ "value_display": "none" }), sample(70)),
            ("full", json!({}), sample(100)),
        ];
        let mut shots = Vec::new();
        for (theme, values) in crate::theme_captures::themes() {
            let style = crate::theme_captures::style(
                &[loof_style::bar::tokens(), loof_style::systray::drag()].concat(),
                &values,
            );
            for (state, options, payload) in &states {
                shots.push((
                    super::super::gpu::tests::captures_dir(theme)
                        .join(format!("brightness-chip-{state}.png")),
                    options.clone(),
                    payload.clone(),
                    style.clone(),
                ));
            }
        }
        let expected = shots.len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (path, options, payload, style) in shots {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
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
                            cx.new(|cx| {
                                let mut bar = Bar::new(
                                    loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                                    std::path::PathBuf::new(),
                                    commands,
                                    false,
                                );
                                bar.set_style(&style, true);
                                bar.without_material();
                                bar.set_screen("primary");
                                bar.configure(
                                    &json!({ "edge": "top", "end": [
                                        { "type": "brightness", "options": options }
                                    ] }),
                                    true,
                                    cx,
                                );
                                bar.feed_at(TOPIC, payload, Instant::now());
                                bar
                            })
                        },
                    )
                    .expect("window");
                windows.push((handle, path));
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
