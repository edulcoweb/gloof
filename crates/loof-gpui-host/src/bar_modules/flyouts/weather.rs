//! The Flyout of the Weather Module of the Bar. Its chip is in `../weather.rs`.
//!
//! The place and its note in the header, the conditions now, the feels-like, the wind (an arrow
//! that points where it goes, as on Yr), the humidity and the sunrise and sunset, the next hours,
//! the seven days with a bar from each day's low to its high on the scale of the week, and the
//! credit MET Norway's terms ask for, always visible. The bottom action opens the Module's options
//! in Settings (a link that stays in gloof: a chevron).
//!
//! Offline, the last forecast stays as far as the conditions now, with the time it is from; the
//! rest waits for the connection. Without a place the Flyout asks for one. Everything comes from
//! the `weather` topic: there is no detail.

use std::time::Duration;

use loof_ipc::system::method::OPEN_SETTINGS;
use loof_ipc::weather::{Day, State, Units, WeatherStatus, compass, place_of};
use serde_json::{Value, json};

use crate::module_flyout::{Feed, Figure, Line, Parts, State as ViewState, header};

/// The credit MET Norway's terms of service ask for (CC BY 4.0).
const ATTRIBUTION: &str = "Weather data from MET Norway";

/// Whether a click on the chip opens this Flyout.
pub(super) fn has_flyout() -> bool {
    true
}

/// How often the open Flyout asks again for its detail; `None`: it has none.
pub(super) fn cadence() -> Option<Duration> {
    None
}

/// The lines above the bottom action. `parts.options` are the options of the Module's declaration
/// (and the route of its options in Settings), `feed.value` the last value of the `weather` topic.
pub(super) fn lines(
    parts: &Parts,
    _detail: Option<&Value>,
    feed: &Feed,
    _state: &ViewState,
) -> Vec<Line> {
    let status = feed.value.as_ref().and_then(WeatherStatus::from_payload);
    build(&parts.options, status.as_ref())
}

/// The name shown at the top: the one typed, else `Weather`.
fn title(options: &Value) -> String {
    options
        .get("location_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("Weather")
        .to_owned()
}

/// The lines for `status`, as seen by a Module declared with `options`.
fn build(options: &Value, status: Option<&WeatherStatus>) -> Vec<Line> {
    let Some(place) = place_of(options) else {
        return vec![
            header("Weather", None),
            Line::Message("Set a location to see the weather."),
        ];
    };
    let title = title(options);
    // What the topic holds for another place is not for this Module.
    let status = status.filter(|status| status.is_for(place.0, place.1));
    let Some((status, now)) = status.and_then(|status| Some((status, status.now.as_ref()?))) else {
        let unavailable = status.is_some_and(|status| status.state == State::Unavailable);
        return vec![
            Line::Heading { title, value: None },
            Line::Message(if unavailable {
                "Weather data is unavailable right now."
            } else {
                "Loading the forecast…"
            }),
            Line::Attribution(ATTRIBUTION),
        ];
    };
    let units = Units::resolve(
        options.get("units").and_then(Value::as_str),
        status.imperial,
    );
    let extremes = match (now.high, now.low) {
        (Some(high), Some(low)) => format!(
            "H {}  L {}",
            units.temperature_text(high),
            units.temperature_text(low)
        ),
        _ => String::new(),
    };
    let mut lines = vec![
        Line::Heading {
            title,
            value: if status.offline {
                Some("Offline".to_owned())
            } else {
                (!status.updated.is_empty()).then(|| format!("Updated {}", status.updated))
            },
        },
        Line::Conditions {
            icon: now.icon.clone(),
            temperature: units.temperature_text(now.temperature),
            condition: now.condition.clone(),
            extremes,
        },
    ];
    if status.offline {
        lines.push(Line::Notice(format!(
            "No connection. Showing the forecast from {}.",
            status.updated
        )));
        lines.push(Line::Attribution(ATTRIBUTION));
        return lines;
    }
    let fact = |label: &str, value: String| Line::Fact {
        label: label.to_owned(),
        value: Figure::plain(value),
        app: false,
    };
    let (speed, unit) = units.wind(now.wind_speed);
    lines.push(fact("Feels like", units.temperature_text(now.feels_like)));
    lines.push(Line::Wind {
        degrees: now.wind_from,
        text: format!("{speed} {unit} {}", compass(now.wind_from)),
    });
    lines.push(fact("Humidity", format!("{:.0}%", now.humidity)));
    lines.push(fact(
        "Sunrise · sunset",
        if status.sunrise.is_empty() || status.sunset.is_empty() {
            "—".to_owned()
        } else {
            format!("{} · {}", status.sunrise, status.sunset)
        },
    ));
    if !status.hours.is_empty() {
        lines.push(Line::Caption("Next hours"));
        lines.push(Line::Hours(
            status
                .hours
                .iter()
                .map(|hour| {
                    (
                        hour.label.clone(),
                        hour.icon.clone(),
                        units.temperature_text(hour.temperature),
                    )
                })
                .collect(),
        ));
    }
    if !status.days.is_empty() {
        lines.push(Line::Caption("7 days"));
        let (lowest, highest) = week_range(&status.days);
        for day in &status.days {
            let (from, to) = bar_of(day, lowest, highest);
            lines.push(Line::Day {
                name: day.name.clone(),
                icon: day.icon.clone(),
                low: units.temperature_text(day.low),
                high: units.temperature_text(day.high),
                from,
                to,
            });
        }
    }
    lines.push(Line::Attribution(ATTRIBUTION));
    lines
}

/// The lowest low and the highest high of the week: the scale of the bars.
fn week_range(days: &[Day]) -> (f32, f32) {
    days.iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), day| {
            (low.min(day.low), high.max(day.high))
        })
}

/// Where the bar of `day` starts and ends on the scale `lowest` to `highest`, from 0 to 1. A week
/// of one temperature fills the whole bar.
fn bar_of(day: &Day, lowest: f32, highest: f32) -> (f32, f32) {
    let span = highest - lowest;
    if span <= f32::EPSILON {
        return (0., 1.);
    }
    (
        ((day.low - lowest) / span).clamp(0., 1.),
        ((day.high - lowest) / span).clamp(0., 1.),
    )
}

/// The bottom action: the options of the Module in Settings, or, without a place, the way to set
/// one.
pub(super) fn action(parts: &Parts, _detail: Option<&Value>, _feed: &Feed) -> Option<Line> {
    Some(link(&parts.options))
}

fn link(options: &Value) -> Line {
    let route = options.get("settings_route").and_then(Value::as_str);
    Line::InternalAction {
        label: if place_of(options).is_some() {
            "Location and units"
        } else {
            "Set location"
        },
        method: OPEN_SETTINGS,
        params: route.map_or_else(|| json!({}), |route| json!({ "route": route })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Value {
        json!({ "location_name": " Lyon ", "latitude": "45.764", "longitude": "4.8357", "settings_route": "objects/status-bars/bar/modules#modules.weather" })
    }

    /// A ready forecast for Lyon: 14° partly cloudy, seven hours and seven days.
    fn forecast() -> Value {
        let hours: Vec<Value> = ["Now", "16:00", "17:00", "18:00", "19:00", "20:00", "21:00"]
            .iter()
            .enumerate()
            .map(|(index, label)| {
                json!({ "label": label, "icon": if index < 3 { "partly" } else { "rain" },
                    "temperature": 14.0 - index as f64 })
            })
            .collect();
        let days: Vec<Value> = [("Today", 7.0, 16.0), ("Thu", 8.0, 13.0), ("Fri", 6.0, 12.0)]
            .iter()
            .map(|(name, low, high)| json!({ "name": name, "icon": "partly", "low": low, "high": high }))
            .collect();
        json!({
            "latitude": 45.764, "longitude": 4.8357, "state": "ready", "updated": "14:20",
            "now": { "temperature": 14.0, "feels_like": 12.0, "humidity": 72.0,
                "wind_speed": 3.9, "wind_from": 225.0, "icon": "partly",
                "condition": "Partly cloudy", "high": 16.0, "low": 7.0 },
            "hours": hours, "days": days, "sunrise": "07:16", "sunset": "17:38"
        })
    }

    fn status(payload: Value) -> WeatherStatus {
        WeatherStatus::from_payload(&payload).unwrap()
    }

    fn fact(label: &str, value: &str) -> Line {
        Line::Fact {
            label: label.into(),
            value: Figure::plain(value),
            app: false,
        }
    }

    #[test]
    fn a_ready_forecast_has_the_conditions_the_details_the_hours_and_the_days() {
        let lines = build(&options(), Some(&status(forecast())));
        assert_eq!(
            lines[0],
            Line::Heading {
                title: "Lyon".into(),
                value: Some("Updated 14:20".into())
            }
        );
        assert_eq!(
            lines[1],
            Line::Conditions {
                icon: "partly".into(),
                temperature: "14°".into(),
                condition: "Partly cloudy".into(),
                extremes: "H 16°  L 7°".into(),
            }
        );
        assert_eq!(lines[2], fact("Feels like", "12°"));
        assert_eq!(
            lines[3],
            Line::Wind {
                degrees: 225.,
                text: "14 km/h SW".into()
            }
        );
        assert_eq!(lines[4], fact("Humidity", "72%"));
        assert_eq!(lines[5], fact("Sunrise · sunset", "07:16 · 17:38"));
        assert_eq!(lines[6], Line::Caption("Next hours"));
        let Line::Hours(hours) = &lines[7] else {
            panic!("{:?}", lines[7]);
        };
        assert_eq!(hours.len(), 7);
        assert_eq!(hours[0], ("Now".into(), "partly".into(), "14°".into()));
        assert_eq!(hours[6], ("21:00".into(), "rain".into(), "8°".into()));
        assert_eq!(lines[8], Line::Caption("7 days"));
        assert!(matches!(&lines[9], Line::Day { name, .. } if name == "Today"));
        // The credit is always the last line before the action.
        assert_eq!(lines.last(), Some(&Line::Attribution(ATTRIBUTION)));
    }

    #[test]
    fn the_bars_of_the_days_are_drawn_on_the_scale_of_the_week() {
        let lines = build(&options(), Some(&status(forecast())));
        let bars: Vec<(f32, f32)> = lines
            .iter()
            .filter_map(|line| match line {
                Line::Day { from, to, .. } => Some((*from, *to)),
                _ => None,
            })
            .collect();
        // The week runs from 6 to 16 degrees.
        assert_eq!(bars.len(), 3);
        assert!((bars[0].0 - 0.1).abs() < 1e-5 && (bars[0].1 - 1.0).abs() < 1e-5);
        assert!((bars[1].0 - 0.2).abs() < 1e-5 && (bars[1].1 - 0.7).abs() < 1e-5);
        assert!((bars[2].0 - 0.0).abs() < 1e-5 && (bars[2].1 - 0.6).abs() < 1e-5);
        // A week of one temperature fills the bars, and nothing divides by zero.
        let flat = Day {
            low: 5.,
            high: 5.,
            ..Day::default()
        };
        assert_eq!(bar_of(&flat, 5., 5.), (0., 1.));
        assert_eq!(week_range(&[flat]), (5., 5.));
    }

    #[test]
    fn the_units_follow_the_option_and_then_windows() {
        let mut imperial = options();
        imperial["units"] = json!("imperial");
        let lines = build(&imperial, Some(&status(forecast())));
        assert!(
            matches!(&lines[1], Line::Conditions { temperature, extremes, .. }
            if temperature == "57°" && extremes == "H 61°  L 45°")
        );
        assert_eq!(
            lines[3],
            Line::Wind {
                degrees: 225.,
                text: "9 mph SW".into()
            }
        );
        // `auto` on an American Windows.
        let mut american = forecast();
        american["imperial"] = json!(true);
        let lines = build(&options(), Some(&status(american)));
        assert!(matches!(&lines[1], Line::Conditions { temperature, .. } if temperature == "57°"));
    }

    #[test]
    fn without_a_place_the_flyout_asks_for_one() {
        let lines = build(
            &json!({ "settings_route": "objects/status-bars/bar/modules#modules.weather" }),
            None,
        );
        assert_eq!(
            lines,
            vec![
                header("Weather", None),
                Line::Message("Set a location to see the weather.")
            ]
        );
        assert!(matches!(
            link(&json!({ "settings_route": "objects/status-bars/bar/modules#modules.weather" })),
            Line::InternalAction {
                label: "Set location",
                ..
            }
        ));
    }

    #[test]
    fn a_forecast_that_is_awaited_or_unavailable_says_so_with_the_credit() {
        let loading = build(&options(), None);
        assert_eq!(
            loading,
            vec![
                Line::Heading {
                    title: "Lyon".into(),
                    value: None
                },
                Line::Message("Loading the forecast…"),
                Line::Attribution(ATTRIBUTION),
            ]
        );
        let unavailable =
            status(json!({ "latitude": 45.764, "longitude": 4.8357, "state": "unavailable" }));
        assert_eq!(
            build(&options(), Some(&unavailable))[1],
            Line::Message("Weather data is unavailable right now.")
        );
        // The data of another place is not this Module's.
        let mut elsewhere = forecast();
        elsewhere["latitude"] = json!(60.0);
        assert_eq!(
            build(&options(), Some(&status(elsewhere)))[1],
            Line::Message("Loading the forecast…")
        );
        // Without a name the title is the Module's.
        let mut nameless = options();
        nameless["location_name"] = json!("  ");
        assert!(
            matches!(&build(&nameless, None)[0], Line::Heading { title, .. } if title == "Weather")
        );
    }

    #[test]
    fn offline_keeps_the_conditions_and_says_when_they_are_from() {
        let mut offline = forecast();
        offline["offline"] = json!(true);
        let lines = build(&options(), Some(&status(offline)));
        assert_eq!(
            lines[0],
            Line::Heading {
                title: "Lyon".into(),
                value: Some("Offline".into())
            }
        );
        assert!(matches!(&lines[1], Line::Conditions { .. }));
        assert_eq!(
            lines[2],
            Line::Notice("No connection. Showing the forecast from 14:20.".into())
        );
        assert_eq!(lines[3], Line::Attribution(ATTRIBUTION));
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn the_bottom_action_opens_the_options_of_the_module_in_settings() {
        assert_eq!(
            link(&options()),
            Line::InternalAction {
                label: "Location and units",
                method: OPEN_SETTINGS,
                params: json!({ "route": "objects/status-bars/bar/modules#modules.weather" }),
            }
        );
        // A Flyout that does not know its route opens Settings where it was.
        assert!(matches!(
            link(&json!({ "latitude": "1", "longitude": "2" })),
            Line::InternalAction { params, .. } if params == json!({})
        ));
    }

    /// The Flyout in its states (the forecast, offline, no place, unavailable) under a shipped
    /// Theme, written to `<target>/captures-theme/<theme>/weather-flyout-<state>.png`. GPUI runs
    /// one application per process: one Theme per run, `LOOF_THEME_CAPTURE_ONLY=<id>`, and this test
    /// alone (named in full, not with the chip's, which would run in the same process and leave the
    /// first window of this one without a frame).
    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_weather_flyout() {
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
        // The full week of the mockup.
        let mut full = forecast();
        full["days"] = json!([
            { "name": "Today", "icon": "partly", "low": 7.0, "high": 16.0 },
            { "name": "Thu", "icon": "rain", "low": 8.0, "high": 13.0 },
            { "name": "Fri", "icon": "cloud", "low": 6.0, "high": 12.0 },
            { "name": "Sat", "icon": "sun", "low": 4.0, "high": 14.0 },
            { "name": "Sun", "icon": "sun", "low": 5.0, "high": 15.0 },
            { "name": "Mon", "icon": "partly", "low": 7.0, "high": 15.0 },
            { "name": "Tue", "icon": "rain", "low": 8.0, "high": 12.0 }
        ]);
        full["hours"][6]["icon"] = json!("moon");
        let mut offline = full.clone();
        offline["offline"] = json!(true);
        offline["updated"] = json!("09:20");
        let states: Vec<(&str, Value, Value)> = vec![
            ("forecast", options(), full),
            ("offline", options(), offline),
            (
                "no-place",
                json!({ "settings_route": "objects/status-bars/bar/modules#modules.weather" }),
                json!({}),
            ),
            (
                "unavailable",
                options(),
                json!({ "latitude": 45.764, "longitude": 4.8357, "state": "unavailable" }),
            ),
        ];
        let (packs, suffix) = crate::theme_captures::capture_icons();
        let expected = states.len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (state, options, payload) in states {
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
                        &json!({ "edge": "top", "end": [{ "type": "weather" }] }),
                        true,
                        cx,
                    );
                    bar.feed_at("weather", payload, Instant::now());
                    bar
                });
                let parts = Parts {
                    module: DetailModule::Weather,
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
                    icons: packs,
                    warn: loof_style::Rgba::new(0.9, 0.4, 0.4, 1.),
                    options,
                };
                // The Bar belongs to its surface in the shell; here the test keeps it alive.
                std::mem::forget(bar);
                let feed = Feed::read(&parts, cx);
                let height = Content::of(&parts, None, &feed, &ViewState::default()).height();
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
                    dir.join(format!("weather-flyout-{state}{suffix}.png")),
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
