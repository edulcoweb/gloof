//! The Weather Module of the Bar: its chip. Its Flyout is in `flyouts/weather.rs`.
//!
//! The chip is the glyph of the weather and the temperature (`display` chooses: both, the
//! temperature, or the glyph), in the units of the `units` option (`auto` follows the measurement
//! system of Windows, which the core reads). The temperature sits in a box as wide as its widest
//! form, measured by the real font, with tabular figures: a change never moves the neighbours.
//!
//! The place is typed by the person (`latitude`, `longitude`): without one the chip is a dim
//! cloud and a dash, and its Flyout asks for a place. With one, the chip shows what the `weather`
//! topic says of that place, dimmed while the computer is offline. Before the first forecast, for
//! the data of a place just left, and while the service has nothing to give, it keeps the same dim
//! cloud and dash: it never leaves the Bar. The Bar tells the core which place and which
//! interval to follow every time its configuration changes.

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use loof_ipc::system::method::OPEN_SETTINGS;
use loof_ipc::weather::{TOPIC, Units, WATCH, Watch, WeatherStatus, interval_of, place_of};
use serde_json::{Map, Value, json};

use super::{Kind, Module};
use crate::bar::{Bar, RESOURCE_ICON, Reaction};
use crate::bar_theme::ChipKind;

/// The widest temperature each system of units writes, for the box of the figure.
const WIDEST_METRIC: &str = "-12°";
const WIDEST_IMPERIAL: &str = "100°";

/// What the chip shows of the weather.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Display {
    IconTemperature,
    Temperature,
    Icon,
}

/// The options of a Weather Module, as its declaration gives them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Options {
    pub display: Display,
    /// The `units` option as written (`auto`, `metric`, `imperial`).
    pub units: Option<String>,
    /// Latitude and longitude, both or none.
    pub place: Option<(f64, f64)>,
    pub interval: u32,
}

impl Options {
    pub(crate) fn parse(options: &Value) -> Self {
        Self {
            display: match options.get("display").and_then(Value::as_str) {
                Some("temperature") => Display::Temperature,
                Some("icon") => Display::Icon,
                _ => Display::IconTemperature,
            },
            units: options
                .get("units")
                .and_then(Value::as_str)
                .map(str::to_owned),
            place: place_of(options),
            interval: interval_of(options),
        }
    }

    /// What the Bar asks the core to follow.
    pub(crate) fn watch(&self) -> Watch {
        Watch {
            place: self.place,
            interval: self.interval,
        }
    }
}

/// The chip answers every click with its Flyout; only the action in the Flyout leads to Settings.
pub(super) fn reaction(_options: &Value) -> Reaction {
    Reaction::Control
}

/// The options the Flyout gets: those of the declaration and, as `settings_route`, the place of
/// the Module's options in Settings, which depends on the Bar or the Dock it stands on.
pub(crate) fn with_route(options: &Value, route: &str) -> Value {
    let mut options = match options {
        Value::Object(map) => map.clone(),
        _ => Map::new(),
    };
    options.insert("settings_route".to_owned(), Value::String(route.to_owned()));
    Value::Object(options)
}

/// What the chip draws: the glyph key, the text of the temperature, and whether it is dimmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Face {
    pub icon: String,
    pub temperature: String,
    pub dim: bool,
}

/// The face when there is nothing to tell yet: a dim cloud and a dash. The chip keeps its place
/// and its width while a forecast is awaited, so that the Bar never closes up around it.
fn waiting() -> Face {
    Face {
        icon: "cloud".into(),
        temperature: "—°".into(),
        dim: true,
    }
}

/// The face of the chip for `options` and the last payload of the topic. It is never absent: no
/// place, a forecast awaited, data of another place (the one before a change of place) and a
/// service with nothing to give all draw the dim cloud and the dash.
pub(crate) fn face(options: &Options, status: Option<&WeatherStatus>) -> Face {
    let Some(place) = options.place else {
        return waiting();
    };
    let Some(status) = status.filter(|status| status.is_for(place.0, place.1)) else {
        return waiting();
    };
    match &status.now {
        Some(now) => Face {
            icon: now.icon.clone(),
            temperature: Units::resolve(options.units.as_deref(), status.imperial)
                .temperature_text(now.temperature),
            dim: status.offline,
        },
        None => waiting(),
    }
}

impl Bar {
    /// The chip of the Module at `id`. The last value of the `weather`
    /// topic is `self.values["weather"]`.
    pub(super) fn weather_chip(
        &mut self,
        options: &Value,
        id: String,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let options = Options::parse(options);
        let status = self.values.get(TOPIC).and_then(WeatherStatus::from_payload);
        let face = face(&options, status.as_ref());
        let imperial = Units::resolve(options.units.as_deref(), status.is_some_and(|s| s.imperial))
            == Units::Imperial;
        let color = if face.dim {
            self.theme.muted
        } else {
            self.theme.text
        };
        let mut chip = div()
            .id(SharedString::from(id.clone()))
            .flex()
            .items_center()
            .gap(px(6.))
            .map(|chip| self.control(Some(ChipKind::Weather)).apply(chip));
        if options.display != Display::Temperature {
            chip = chip.child(
                self.windy(
                    gpui::img(crate::glyphs::weather(
                        &face.icon,
                        self.theme.icons.weather,
                        self.theme.icon_inks.ink(ChipKind::Weather, color),
                        RESOURCE_ICON,
                        scale,
                    ))
                    .flex_none()
                    .size(px(RESOURCE_ICON)),
                ),
            );
        }
        if options.display != Display::Icon {
            chip = chip.child(super::gpu::fixed(
                face.temperature,
                if imperial {
                    WIDEST_IMPERIAL
                } else {
                    WIDEST_METRIC
                },
                crate::dock_theme::color(color),
            ));
        }
        let direct = (OPEN_SETTINGS, json!({}));
        Some(
            self.module_click(chip, &id, TOPIC, false, direct, cx)
                .into_any_element(),
        )
    }

    /// Tells the core which place and which interval the Weather Module of this Bar follows, the
    /// first one if there are several (the core keeps one place). Nothing when the Bar has none.
    pub(in crate::bar) fn watch_weather(&self) {
        let options = self.zones.iter().flatten().find_map(|module| match module {
            Module::Extra(Kind::Weather, options) => Some(Options::parse(options)),
            _ => None,
        });
        if let Some(options) = options {
            self.send(WATCH, options.watch().params());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    fn options(value: Value) -> Options {
        Options::parse(&value)
    }

    fn lyon() -> Value {
        json!({ "latitude": "45.764", "longitude": "4.8357" })
    }

    /// The `weather` payload the captures feed: a ready forecast for Lyon.
    pub(crate) fn sample(icon: &str, temperature: f32, offline: bool) -> Value {
        json!({
            "latitude": 45.764, "longitude": 4.8357, "state": "ready", "offline": offline,
            "updated": "14:20",
            "now": { "temperature": temperature, "feels_like": temperature - 2., "humidity": 72.0,
                "wind_speed": 3.9, "wind_from": 225.0, "icon": icon,
                "condition": "Partly cloudy", "high": 16.0, "low": 7.0 }
        })
    }

    fn status(payload: Value) -> WeatherStatus {
        WeatherStatus::from_payload(&payload).unwrap()
    }

    #[test]
    fn the_options_default_to_the_glyph_and_the_temperature_without_a_place() {
        let defaults = Options::parse(&Value::Null);
        assert_eq!(
            defaults,
            Options {
                display: Display::IconTemperature,
                units: None,
                place: None,
                interval: 30
            }
        );
        let set = options(json!({
            "display": "temperature", "units": "imperial", "interval": 60,
            "latitude": "45,764", "longitude": 4.8357
        }));
        assert_eq!(set.display, Display::Temperature);
        assert_eq!(set.units.as_deref(), Some("imperial"));
        assert_eq!(set.place, Some((45.764, 4.8357)));
        assert_eq!(set.interval, 60);
        assert_eq!(
            set.watch(),
            Watch {
                place: Some((45.764, 4.8357)),
                interval: 60
            }
        );
        assert_eq!(options(json!({ "display": "icon" })).display, Display::Icon);
        // A bad value falls back, and one coordinate is no place.
        let bad = options(json!({ "display": 3, "latitude": "45.764", "interval": "x" }));
        assert_eq!(bad.display, Display::IconTemperature);
        assert_eq!(bad.place, None);
        assert_eq!(bad.interval, 30);
    }

    #[test]
    fn without_a_place_the_chip_is_a_dim_cloud_and_a_dash() {
        let face = face(&options(json!({})), None);
        assert_eq!(
            face,
            Face {
                icon: "cloud".into(),
                temperature: "—°".into(),
                dim: true
            }
        );
        // Whatever the topic holds, it is not for a place nobody set.
        let held = status(sample("sun", 22., false));
        assert!(super::face(&options(json!({})), Some(&held)).dim);
    }

    #[test]
    fn with_a_place_the_chip_shows_its_forecast_in_the_units_chosen() {
        let held = status(sample("partly", 14.4, false));
        let metric = face(&options(lyon()), Some(&held));
        assert_eq!(
            metric,
            Face {
                icon: "partly".into(),
                temperature: "14°".into(),
                dim: false
            }
        );
        let imperial =
            options(json!({ "units": "imperial", "latitude": "45.764", "longitude": "4.8357" }));
        assert_eq!(face(&imperial, Some(&held)).temperature, "58°");
        // `auto` follows what the core read of Windows.
        let american = status(json!({
            "latitude": 45.764, "longitude": 4.8357, "state": "ready", "imperial": true,
            "now": { "temperature": 0.0, "icon": "snow" }
        }));
        assert_eq!(face(&options(lyon()), Some(&american)).temperature, "32°");
    }

    #[test]
    fn the_chip_waits_for_the_forecast_and_ignores_the_data_of_another_place() {
        // Awaited: the chip keeps its place with the glyph and the dash of the empty state.
        let waiting = face(&options(json!({})), None);
        assert_eq!(face(&options(lyon()), None), waiting);
        let loading = status(json!({ "latitude": 45.764, "longitude": 4.8357 }));
        assert_eq!(face(&options(lyon()), Some(&loading)), waiting);
        let elsewhere = status(json!({
            "latitude": 60.0, "longitude": 10.0, "state": "ready",
            "now": { "temperature": 3.0, "icon": "snow" }
        }));
        assert_eq!(face(&options(lyon()), Some(&elsewhere)), waiting);
    }

    /// Choosing a place for a Weather that had none never takes the chip off the Bar, nor
    /// empties it, whatever the topic says in between.
    #[test]
    fn choosing_a_place_never_removes_the_chip_or_empties_it() {
        let dim = Face {
            icon: "cloud".into(),
            temperature: "—°".into(),
            dim: true,
        };
        // No place yet: the dim cloud and the dash.
        assert_eq!(face(&options(json!({})), None), dim);
        // The place is chosen; the core has not answered yet, or still holds the old payload.
        let chosen = options(lyon());
        assert_eq!(face(&chosen, None), dim);
        let stale = status(sample("sun", 22., false));
        let moved = options(json!({ "latitude": "48.8566", "longitude": "2.3522" }));
        assert_eq!(face(&moved, Some(&stale)), dim);
        // The core says it is loading (what `Engine::status` publishes before the forecast).
        let loading = status(json!({
            "latitude": 48.8566, "longitude": 2.3522, "state": "loading"
        }));
        assert_eq!(face(&moved, Some(&loading)), dim);
        // The service has nothing to give: same face.
        let unavailable = status(json!({
            "latitude": 48.8566, "longitude": 2.3522, "state": "unavailable"
        }));
        assert_eq!(face(&moved, Some(&unavailable)), dim);
        // The first forecast replaces it.
        let ready = status(json!({
            "latitude": 48.8566, "longitude": 2.3522, "state": "ready",
            "now": { "temperature": 11.0, "icon": "rain" }
        }));
        let shown = face(&moved, Some(&ready));
        assert_eq!(
            (shown.icon.as_str(), shown.temperature.as_str()),
            ("rain", "11°")
        );
        assert!(!shown.dim);
    }

    #[test]
    fn offline_dims_the_last_forecast_and_an_unavailable_service_is_a_dash() {
        let offline = status(sample("rain", 9., true));
        let face_offline = face(&options(lyon()), Some(&offline));
        assert!(face_offline.dim);
        assert_eq!(face_offline.temperature, "9°");
        let unavailable = status(json!({
            "latitude": 45.764, "longitude": 4.8357, "state": "unavailable"
        }));
        let face_unavailable = face(&options(lyon()), Some(&unavailable));
        assert!(face_unavailable.dim);
        assert_eq!(face_unavailable.temperature, "—°");
    }

    #[test]
    fn the_flyout_is_given_the_route_of_its_options() {
        assert_eq!(
            with_route(&json!({ "units": "metric" }), "objects/docks/d/modules"),
            json!({ "units": "metric", "settings_route": "objects/docks/d/modules" })
        );
        assert_eq!(
            with_route(&Value::Null, "objects/status-bars/top/modules"),
            json!({ "settings_route": "objects/status-bars/top/modules" })
        );
    }

    /// The chip in its states, under both shipped Themes, written to
    /// `<target>/captures-theme/<theme>/weather-chip-<state>.png`. `LOOF_THEME_CAPTURE_ONLY=<id>`
    /// keeps one Theme.
    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_weather_chip() {
        use gpui::{
            AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
            WindowOptions,
        };
        use std::time::{Duration, Instant};

        const SIZE: (f32, f32) = (120., 36.);
        let place = json!({ "latitude": "45.764", "longitude": "4.8357" });
        let with = |extra: Value| {
            let mut merged = place.clone();
            merged
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            merged
        };
        let states: Vec<(&str, Value, Option<Value>)> = vec![
            ("partly", place.clone(), Some(sample("partly", 14., false))),
            ("rain", place.clone(), Some(sample("rain", 9., false))),
            ("night", place.clone(), Some(sample("moon", 6., false))),
            ("sunny", place.clone(), Some(sample("sun", 22., false))),
            (
                "temperature",
                with(json!({ "display": "temperature" })),
                Some(sample("partly", 14., false)),
            ),
            (
                "icon",
                with(json!({ "display": "icon" })),
                Some(sample("partly", 14., false)),
            ),
            ("offline", place.clone(), Some(sample("partly", 14., true))),
            ("no-place", json!({}), None),
            ("cold", place.clone(), Some(sample("snow", -12., false))),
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
                        .join(format!("weather-chip-{state}.png")),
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
                                bar.configure(
                                    &json!({ "edge": "top", "end": [
                                        { "type": "weather", "options": options }
                                    ] }),
                                    true,
                                    cx,
                                );
                                if let Some(payload) = payload {
                                    bar.feed_at(TOPIC, payload, Instant::now());
                                }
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
