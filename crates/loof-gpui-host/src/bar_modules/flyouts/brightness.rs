//! The Flyout of the Brightness Module of the Bar. Its chip is in `../brightness.rs`.
//!
//! One slider per screen that can be dimmed from here, the Bar's own screen first; the screens are
//! named only when there are several. The screens that cannot be dimmed are not listed, one line
//! counts them. The bottom action leads to the Windows night light settings (a link, not a switch:
//! Windows has no public way to toggle it).
//!
//! The levels come from the `brightness` topic: the core reads the external screens again when
//! this Flyout asks for its detail on opening, and the topic hears of the answers. A screen that has
//! not answered yet has a dash and no thumb.

use std::time::Duration;

use loof_ipc::brightness::{BrightnessDisplay, BrightnessStatus, NIGHT_LIGHT};
use serde_json::{Value, json};

use crate::module_flyout::{Feed, Line, Parts, State, header};

/// How long the slider keeps the value that was asked for while the topic has not agreed.
const ASKED: Duration = Duration::from_secs(1);

/// Whether a click on the chip opens this Flyout.
pub(super) fn has_flyout() -> bool {
    true
}

/// How often the open Flyout asks again for its detail; `None`: once, on opening. DDC/CI has no
/// event, so a monitor's own buttons are heard the next time the Flyout opens.
pub(super) fn cadence() -> Option<Duration> {
    None
}

/// The lines above the bottom action. `feed.value` is the last value of the `brightness` topic,
/// `detail` the answer of the core when the Flyout opened (the same shape).
pub(super) fn lines(
    parts: &Parts,
    detail: Option<&Value>,
    feed: &Feed,
    state: &State,
) -> Vec<Line> {
    let status = feed
        .value
        .as_ref()
        .or(detail)
        .and_then(BrightnessStatus::from_payload)
        .unwrap_or_default();
    let target = parts
        .options
        .get("screen")
        .and_then(Value::as_str)
        .unwrap_or("primary");
    let asked = state
        .brightness
        .as_ref()
        .map(|(device, percent, at)| (device.as_str(), *percent, at.elapsed()));
    build(&status, target, asked)
}

/// The percent a slider shows: what was just asked for until the topic agrees (or `ASKED` is
/// over), then the topic's own. `None`: not read yet.
fn shown(display: &BrightnessDisplay, asked: Option<(&str, f32, Duration)>) -> Option<f32> {
    match asked {
        Some((device, percent, age))
            if age < ASKED
                && display.device == device
                && display.percent.map(f32::from).map(f32::round) != Some(percent.round()) =>
        {
            Some(percent)
        }
        _ => display.percent.map(f32::from),
    }
}

/// What the line that counts the screens left out says.
fn hidden(count: usize) -> String {
    if count == 1 {
        "1 display can't be adjusted here.".to_owned()
    } else {
        format!("{count} displays can't be adjusted here.")
    }
}

/// The lines for `status`, the Bar being on the monitor `target`; `asked` is the value of the
/// slider the hand is on: its screen, its percent and for how long.
fn build(
    status: &BrightnessStatus,
    target: &str,
    asked: Option<(&str, f32, Duration)>,
) -> Vec<Line> {
    let own = status
        .screen_of(target)
        .map(|display| display.device.as_str());
    let mut screens: Vec<&BrightnessDisplay> = status.adjustable().collect();
    // The Bar's own screen first, the others as listed.
    screens.sort_by_key(|display| Some(display.device.as_str()) != own);
    let named = screens.len() > 1;
    let mut lines = vec![header("Brightness", None)];
    if screens.is_empty() {
        lines.push(Line::Message("No display can be adjusted here."));
    }
    for (index, display) in screens.into_iter().enumerate() {
        lines.push(Line::Brightness {
            index,
            device: display.device.clone(),
            name: named.then(|| display.name.clone()),
            percent: shown(display, asked),
        });
    }
    let left_out = status.unadjustable();
    if left_out > 0 {
        lines.push(Line::Notice(hidden(left_out)));
    }
    lines
}

/// The bottom action: the Windows night light settings.
pub(super) fn action(_parts: &Parts, _detail: Option<&Value>, _feed: &Feed) -> Option<Line> {
    Some(night_light())
}

fn night_light() -> Line {
    Line::Action {
        label: "Night light settings",
        method: NIGHT_LIGHT,
        params: json!({}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(
        device: &str,
        name: &str,
        primary: bool,
        adjustable: bool,
        percent: Option<u8>,
    ) -> BrightnessDisplay {
        BrightnessDisplay {
            device: device.into(),
            physical_id: None,
            primary,
            name: name.into(),
            internal: false,
            adjustable,
            percent,
        }
    }

    fn slider(index: usize, device: &str, name: Option<&str>, percent: Option<f32>) -> Line {
        Line::Brightness {
            index,
            device: device.into(),
            name: name.map(str::to_owned),
            percent,
        }
    }

    fn header_line() -> Line {
        header("Brightness", None)
    }

    #[test]
    fn one_screen_has_a_slider_and_no_name() {
        let status = BrightnessStatus {
            displays: vec![screen("a", "Built-in display", true, true, Some(70))],
        };
        assert_eq!(
            build(&status, "primary", None),
            vec![header_line(), slider(0, "a", None, Some(70.))]
        );
    }

    #[test]
    fn several_screens_are_named_with_the_bars_own_first_and_the_others_counted() {
        let status = BrightnessStatus {
            displays: vec![
                screen("a", "Built-in display", true, true, Some(70)),
                screen("b", "LG HDR 4K", false, true, Some(45)),
                screen("c", "Old TV", false, false, None),
            ],
        };
        assert_eq!(
            build(&status, "b", None),
            vec![
                header_line(),
                slider(0, "b", Some("LG HDR 4K"), Some(45.)),
                slider(1, "a", Some("Built-in display"), Some(70.)),
                Line::Notice("1 display can't be adjusted here.".into()),
            ]
        );
        // A Bar on the screen that cannot be dimmed: the others keep their order.
        let lines = build(&status, "c", None);
        assert_eq!(
            lines[1],
            slider(0, "a", Some("Built-in display"), Some(70.))
        );
        assert_eq!(lines[2], slider(1, "b", Some("LG HDR 4K"), Some(45.)));
    }

    #[test]
    fn a_screen_still_being_read_has_no_value_yet() {
        let status = BrightnessStatus {
            displays: vec![
                screen("a", "Built-in display", true, true, Some(70)),
                screen("b", "LG HDR 4K", false, true, None),
            ],
        };
        let lines = build(&status, "primary", None);
        assert_eq!(lines[2], slider(1, "b", Some("LG HDR 4K"), None));
    }

    #[test]
    fn the_screens_left_out_are_counted_in_the_plural() {
        let status = BrightnessStatus {
            displays: vec![
                screen("a", "A", true, true, Some(10)),
                screen("b", "B", false, false, None),
                screen("c", "C", false, false, None),
            ],
        };
        let lines = build(&status, "primary", None);
        assert_eq!(
            lines.last(),
            Some(&Line::Notice("2 displays can't be adjusted here.".into()))
        );
        let none = BrightnessStatus {
            displays: vec![screen("b", "B", true, false, None)],
        };
        assert_eq!(
            build(&none, "primary", None),
            vec![
                header_line(),
                Line::Message("No display can be adjusted here."),
                Line::Notice("1 display can't be adjusted here.".into()),
            ]
        );
        assert_eq!(
            build(&BrightnessStatus::default(), "primary", None),
            vec![
                header_line(),
                Line::Message("No display can be adjusted here.")
            ]
        );
    }

    #[test]
    fn a_slider_just_moved_shows_what_was_asked_until_the_topic_agrees() {
        let status = BrightnessStatus {
            displays: vec![
                screen("a", "A", true, true, Some(70)),
                screen("b", "B", false, true, Some(45)),
            ],
        };
        let at = |lines: &[Line], index: usize| match &lines[index] {
            Line::Brightness { percent, .. } => *percent,
            other => panic!("{other:?}"),
        };
        let fresh = Some(("b", 20., Duration::from_millis(300)));
        let lines = build(&status, "a", fresh);
        // Only the screen that was moved shows it.
        assert_eq!(at(&lines, 1), Some(70.));
        assert_eq!(at(&lines, 2), Some(20.));
        // The topic agreed.
        let status = BrightnessStatus {
            displays: vec![
                screen("a", "A", true, true, Some(70)),
                screen("b", "B", false, true, Some(20)),
            ],
        };
        assert_eq!(at(&build(&status, "a", fresh), 2), Some(20.));
        // The request was lost: after the delay the topic's word wins.
        let late = Some(("b", 5., ASKED));
        assert_eq!(at(&build(&status, "a", late), 2), Some(20.));
    }

    #[test]
    fn the_action_opens_the_night_light_settings() {
        assert_eq!(
            night_light(),
            Line::Action {
                label: "Night light settings",
                method: NIGHT_LIGHT,
                params: json!({}),
            }
        );
    }

    /// The Flyout in three states (two screens with one left out, a single screen, a screen still
    /// being read) under a shipped Theme, written to
    /// `<target>/captures-theme/<theme>/brightness-flyout-<state>.png`. GPUI runs one application
    /// per process: one Theme per run, `LOOF_THEME_CAPTURE_ONLY=<id>`.
    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_brightness_flyout() {
        use crate::module_flyout::capture::{Hosted, park};
        use crate::module_flyout::{Content, ModuleFlyout, WIDTH};
        use gpui::{
            AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
            WindowOptions, px,
        };
        use loof_ipc::module_detail::DetailModule;
        use std::time::Instant;

        let themes = crate::theme_captures::themes();
        assert_eq!(
            themes.len(),
            1,
            "one Theme per run: LOOF_THEME_CAPTURE_ONLY=<id>"
        );
        let (theme, values) = themes.into_iter().next().expect("a Theme");
        crate::popup_theme::set_style(&crate::theme_captures::style(
            loof_style::popup::tokens(),
            &values,
        ));
        let dir = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target")
            })
            .join("captures-theme")
            .join(theme);
        std::fs::create_dir_all(&dir).expect("output folder");
        let screen = |device: &str, name: &str, primary: bool, adjustable: bool, percent: Value| {
            json!({ "device": device, "primary": primary, "name": name,
                "internal": primary, "adjustable": adjustable, "percent": percent })
        };
        let states: Vec<(&str, Value)> = vec![
            (
                "screens",
                json!({ "displays": [
                    screen("A", "Built-in display", true, true, json!(70)),
                    screen("B", "LG HDR 4K", false, true, json!(45)),
                    screen("C", "Old TV", false, false, Value::Null),
                ] }),
            ),
            (
                "one",
                json!({ "displays": [screen("A", "Built-in display", true, true, json!(70))] }),
            ),
            (
                "reading",
                json!({ "displays": [
                    screen("A", "Built-in display", true, true, json!(70)),
                    screen("B", "LG HDR 4K", false, true, Value::Null),
                ] }),
            ),
        ];
        let expected = states.len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (state, payload) in states {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let bar = cx.new(|cx| {
                    let mut bar = crate::bar::Bar::new(
                        loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                        std::path::PathBuf::new(),
                        commands.clone(),
                        false,
                    );
                    bar.configure(
                        &json!({ "edge": "top", "end": [{ "type": "brightness" }] }),
                        true,
                        cx,
                    );
                    bar.feed_at("brightness", payload, Instant::now());
                    bar
                });
                let parts = Parts {
                    module: DetailModule::Brightness,
                    owner: "test".into(),
                    anchor: crate::popup::Anchor {
                        span: (px(0.), px(24.)),
                        edge: px(0.),
                        side: crate::args::Edge::Top,
                        screen: Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1920.), px(1080.)),
                        ),
                        work: Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1920.), px(1080.)),
                        ),
                    },
                    source: crate::module_flyout::Source::Bar(bar.downgrade()),
                    commands,
                    resource_monitor: false,
                    icons: Default::default(),
                    warn: loof_style::Rgba::new(0.9, 0.4, 0.4, 1.),
                    options: json!({ "screen": "primary" }),
                };
                // The Bar belongs to its surface in the shell; here the test keeps it alive.
                std::mem::forget(bar);
                let feed = Feed::read(&parts, cx);
                let height = Content::of(&parts, None, &feed, &State::default()).height();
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
                            window_background: WindowBackgroundAppearance::Transparent,
                            ..Default::default()
                        },
                        |_, cx| {
                            let flyout = cx.new(|cx| ModuleFlyout::new(1, parts, None, height, cx));
                            cx.new(|_| Hosted(flyout.into()))
                        },
                    )
                    .expect("window");
                windows.push((
                    handle,
                    height,
                    dir.join(format!("brightness-flyout-{state}.png")),
                ));
            }
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    for (handle, height, _) in &windows {
                        let _ = handle.update(cx, |_, window, _| park(window, (WIDTH, *height)));
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                }
                for (handle, _, path) in &windows {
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
