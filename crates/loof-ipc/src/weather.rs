//! The `weather` topic: the forecast of the one place a Bar's Weather Module names, from MET
//! Norway's Locationforecast, as the Module shows it.
//!
//! The core fetches (one conditional request, never before the response's `Expires`) and the
//! topic carries what the chip and the Flyout draw, in SI units: degrees Celsius and metres per
//! second. The host converts to the units the person chose. Times and day names are already text,
//! in the language and the clock of Windows (the computer's own time zone), because only the core
//! has the zone and the locale at hand and nothing in the host needs them as numbers.
//!
//! Every field has a default, so a host and a core of different versions still understand each
//! other.
//!
//! The Bar tells the core where to look with [`WATCH`]: its Weather Module's coordinates and
//! interval. The core has no other source of a place and never guesses one (no IP geolocation).
//!
//! Settings finds a place with [`SEARCH`] (what the person typed) and [`LOCATE`] (the position
//! Windows gives, under its own permission). What it chooses becomes the Module's options.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Topic the core publishes [`WeatherStatus`] on.
pub const TOPIC: &str = "weather";

/// The command with which a Bar says what to follow: [`Watch`].
pub const WATCH: &str = "module.weather.watch";

/// The command with which Settings looks for a place: `{ query }`, answered `{ places: [Place] }`.
pub const SEARCH: &str = "module.weather.search";

/// The command with which Settings asks where the computer is: answered as [`Located`].
pub const LOCATE: &str = "module.weather.locate";

/// The fewest characters a search needs.
pub const SEARCH_MIN_CHARS: usize = 2;

/// The shortest and the longest interval between two requests, in minutes: the option's bounds.
pub const MIN_INTERVAL: u32 = 15;
pub const MAX_INTERVAL: u32 = 120;
pub const DEFAULT_INTERVAL: u32 = 30;

/// How far the data has got.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Nothing yet: a request is on its way, or no place is set.
    #[default]
    Loading,
    Ready,
    /// The service answered, or failed, and there is no earlier forecast to show.
    Unavailable,
}

/// The conditions now.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Now {
    pub temperature: f32,
    /// What the temperature feels like (wind chill or heat index, computed locally).
    pub feels_like: f32,
    pub humidity: f32,
    /// Metres per second.
    pub wind_speed: f32,
    /// The direction the wind blows from, in degrees clockwise from north.
    pub wind_from: f32,
    /// The key of the glyph: `sun`, `moon`, `partly`, `partly_night`, `cloud`, `rain`, `snow`,
    /// `fog` or `storm`.
    pub icon: String,
    /// `Partly cloudy`, `Light rain`...
    pub condition: String,
    /// Today's extremes, over what the forecast still says of today.
    pub high: Option<f32>,
    pub low: Option<f32>,
}

/// One hour of the strip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hour {
    /// `Now`, then the hour in the clock of Windows.
    pub label: String,
    pub temperature: f32,
    pub icon: String,
}

/// One day of the week.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    /// `Today`, then the short name of the weekday.
    pub name: String,
    pub icon: String,
    pub low: f32,
    pub high: f32,
}

/// Payload of [`TOPIC`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeatherStatus {
    /// The place the data is for, truncated to 4 decimals as MET Norway's terms ask. A Bar whose
    /// own place is another one does not show it.
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub state: State,
    /// There is no connection: the data, if any, is the last that was fetched.
    pub offline: bool,
    /// Windows' measurement system is the American one (the units `auto` follows).
    pub imperial: bool,
    /// When the data was last checked, in the clock of Windows (`14:20`); empty before the first.
    pub updated: String,
    pub now: Option<Now>,
    /// The hours that follow, starting with now.
    pub hours: Vec<Hour>,
    /// Today and the six days after it.
    pub days: Vec<Day>,
    /// Today's sunrise and sunset, computed locally; empty in a polar day or night.
    pub sunrise: String,
    pub sunset: String,
}

impl WeatherStatus {
    /// Reads a payload; `None` for anything that is not an object.
    pub fn from_payload(payload: &Value) -> Option<Self> {
        serde_json::from_value(payload.clone()).ok()
    }

    /// Whether the data is for the place `latitude`, `longitude` (a coordinate truncated to 4
    /// decimals, as the status carries it).
    pub fn is_for(&self, latitude: f64, longitude: f64) -> bool {
        self.latitude.zip(self.longitude).is_some_and(|(lat, lon)| {
            same_coordinate(lat, latitude) && same_coordinate(lon, longitude)
        })
    }
}

fn same_coordinate(a: f64, b: f64) -> bool {
    (truncated(a) - truncated(b)).abs() < 0.000_05
}

/// A coordinate cut (not rounded) to 4 decimals, as MET Norway's terms ask of a request.
pub fn truncated(coordinate: f64) -> f64 {
    (coordinate * 10_000.).trunc() / 10_000.
}

/// A coordinate as an option gives it: a number, or the text a person typed (`45.764`, `45,764`),
/// within `±limit`. `None` for anything else, including an empty text (unset).
pub fn coordinate(value: &Value, limit: f64) -> Option<f64> {
    let number = match value {
        Value::Number(number) => number.as_f64()?,
        Value::String(text) => text.trim().replace(',', ".").parse::<f64>().ok()?,
        _ => return None,
    };
    (number.is_finite() && number.abs() <= limit).then_some(number)
}

/// The place of a Weather Module's options: its latitude and its longitude, both or none.
pub fn place_of(options: &Value) -> Option<(f64, f64)> {
    let latitude = coordinate(options.get("latitude")?, 90.)?;
    let longitude = coordinate(options.get("longitude")?, 180.)?;
    Some((latitude, longitude))
}

/// The interval of a Weather Module's options, in minutes, within its bounds.
pub fn interval_of(options: &Value) -> u32 {
    options
        .get("interval")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_INTERVAL, |minutes| {
            minutes.clamp(u64::from(MIN_INTERVAL), u64::from(MAX_INTERVAL)) as u32
        })
}

/// A place a search found.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub name: String,
    /// Where it is: `Auvergne-Rhône-Alpes, France`.
    pub detail: String,
    pub latitude: f64,
    pub longitude: f64,
}

/// The places of the answer to [`SEARCH`]; none for an answer of another shape.
pub fn places_of(answer: &Value) -> Vec<Place> {
    answer
        .get("places")
        .cloned()
        .and_then(|places| serde_json::from_value(places).ok())
        .unwrap_or_default()
}

/// Why the position is not known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocateFailure {
    /// Windows does not share the location with desktop apps.
    Denied,
    /// Windows could not find it, or took too long.
    Unavailable,
}

/// The answer to [`LOCATE`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Located {
    At { latitude: f64, longitude: f64 },
    Failure(LocateFailure),
}

impl Located {
    pub fn to_value(self) -> Value {
        match self {
            Self::At {
                latitude,
                longitude,
            } => serde_json::json!({ "latitude": latitude, "longitude": longitude }),
            Self::Failure(LocateFailure::Denied) => serde_json::json!({ "failure": "denied" }),
            Self::Failure(LocateFailure::Unavailable) => {
                serde_json::json!({ "failure": "unavailable" })
            }
        }
    }

    /// Reads an answer; anything else is `Unavailable`.
    pub fn from_value(value: &Value) -> Self {
        if value.get("failure").and_then(Value::as_str) == Some("denied") {
            return Self::Failure(LocateFailure::Denied);
        }
        match (
            value.get("latitude").and_then(Value::as_f64),
            value.get("longitude").and_then(Value::as_f64),
        ) {
            (Some(latitude), Some(longitude)) => Self::At {
                latitude,
                longitude,
            },
            _ => Self::Failure(LocateFailure::Unavailable),
        }
    }
}

/// Coordinates as the Module's text options hold them: four decimals, as MET Norway asks.
pub fn coordinates_text(latitude: f64, longitude: f64) -> (String, String) {
    (
        format!("{:.4}", truncated(latitude)),
        format!("{:.4}", truncated(longitude)),
    )
}

/// What a Bar asks the core to follow: a place, or nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Watch {
    /// Latitude and longitude, truncated to 4 decimals; `None`: no place is set.
    pub place: Option<(f64, f64)>,
    /// The floor between two requests, in minutes.
    pub interval: u32,
}

impl Watch {
    /// The `{ latitude?, longitude?, interval }` the Bar sends.
    pub fn params(&self) -> Value {
        let mut params = serde_json::json!({ "interval": self.interval });
        if let Some((latitude, longitude)) = self.place {
            params["latitude"] = latitude.into();
            params["longitude"] = longitude.into();
        }
        params
    }

    /// Reads the params of [`WATCH`]. A place needs both coordinates, within their range; none at
    /// all is "no place". Anything else is refused.
    pub fn from_params(params: &Value) -> Result<Self, String> {
        let present = |key: &str| params.get(key).is_some_and(|value| !value.is_null());
        let interval = match params.get("interval") {
            None | Some(Value::Null) => DEFAULT_INTERVAL,
            Some(value) => value
                .as_u64()
                .filter(|minutes| {
                    (u64::from(MIN_INTERVAL)..=u64::from(MAX_INTERVAL)).contains(minutes)
                })
                .ok_or("weather: interval is a number of minutes from 15 to 120")?
                as u32,
        };
        let place = match (present("latitude"), present("longitude")) {
            (false, false) => None,
            (true, true) => {
                let latitude = coordinate(&params["latitude"], 90.);
                let longitude = coordinate(&params["longitude"], 180.);
                match (latitude, longitude) {
                    (Some(latitude), Some(longitude)) => {
                        Some((truncated(latitude), truncated(longitude)))
                    }
                    _ => return Err("weather: latitude is -90 to 90, longitude -180 to 180".into()),
                }
            }
            _ => return Err("weather: a place needs both latitude and longitude".into()),
        };
        Ok(Self { place, interval })
    }
}

/// The units a Weather Module shows its figures in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Units {
    /// Degrees Celsius, kilometres per hour.
    Metric,
    /// Degrees Fahrenheit, miles per hour.
    Imperial,
}

impl Units {
    /// The units of the `units` option (`auto`, `metric`, `imperial`; anything else is `auto`):
    /// `auto` follows `imperial_locale`, Windows' measurement system as the core read it.
    pub fn resolve(option: Option<&str>, imperial_locale: bool) -> Self {
        match option {
            Some("metric") => Self::Metric,
            Some("imperial") => Self::Imperial,
            _ if imperial_locale => Self::Imperial,
            _ => Self::Metric,
        }
    }

    /// A temperature in degrees Celsius, in these units and whole.
    pub fn temperature(self, celsius: f32) -> i32 {
        let value = match self {
            Self::Metric => celsius,
            Self::Imperial => celsius * 9. / 5. + 32.,
        };
        value.round() as i32
    }

    /// `14°`, `-3°`: a temperature as the chip and the Flyout write it.
    pub fn temperature_text(self, celsius: f32) -> String {
        format!("{}°", self.temperature(celsius))
    }

    /// A wind speed in metres per second, in these units and whole, with the unit's name.
    pub fn wind(self, metres_per_second: f32) -> (i32, &'static str) {
        match self {
            Self::Metric => ((metres_per_second * 3.6).round() as i32, "km/h"),
            Self::Imperial => ((metres_per_second * 2.236_94).round() as i32, "mph"),
        }
    }
}

/// The Settings route of the options of the Weather Module of the status bar `surface` (the path
/// form `system.open_settings` takes): the Modules page of the bar, at the Module's node.
pub fn settings_route(surface: &str) -> String {
    format!("objects/status-bars/{surface}/modules#modules.weather")
}

/// The same route for the Weather Module of the Dock `surface`.
pub fn dock_settings_route(surface: &str) -> String {
    format!("objects/docks/{surface}/modules#modules.weather")
}

/// The point of the compass the wind blows from, for `degrees` clockwise from north.
pub fn compass(degrees: f32) -> &'static str {
    const POINTS: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    POINTS[((degrees.rem_euclid(360.) / 45.).round() as usize) % 8]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_search_answer_reads_back_and_another_shape_is_no_place() {
        let place = Place {
            name: "Lyon".into(),
            detail: "France".into(),
            latitude: 45.74906,
            longitude: 4.84789,
        };
        let answer = json!({ "places": [place.clone()] });
        assert_eq!(places_of(&answer), vec![place]);
        assert!(places_of(&json!({})).is_empty());
        assert!(places_of(&json!({ "places": "no" })).is_empty());
    }

    #[test]
    fn a_position_round_trips_and_anything_else_is_unavailable() {
        for located in [
            Located::At {
                latitude: 45.7,
                longitude: 4.8,
            },
            Located::Failure(LocateFailure::Denied),
            Located::Failure(LocateFailure::Unavailable),
        ] {
            assert_eq!(Located::from_value(&located.to_value()), located);
        }
        assert_eq!(
            Located::from_value(&json!({ "latitude": 1.0 })),
            Located::Failure(LocateFailure::Unavailable)
        );
    }

    #[test]
    fn coordinates_are_written_at_four_decimals_cut_not_rounded() {
        assert_eq!(
            coordinates_text(45.74906, -4.84789),
            ("45.7490".to_owned(), "-4.8478".to_owned())
        );
    }

    #[test]
    fn a_payload_reads_with_defaults_from_an_older_or_newer_peer() {
        let status = WeatherStatus::from_payload(&json!({
            "state": "ready", "latitude": 45.764, "longitude": 4.8357,
            "now": { "temperature": 14.0, "icon": "partly", "future": 1 },
            "later": true
        }))
        .unwrap();
        assert_eq!(status.state, State::Ready);
        assert_eq!(status.now.unwrap().temperature, 14.0);
        assert!(status.hours.is_empty() && !status.offline);
        assert_eq!(WeatherStatus::from_payload(&json!(3)), None);
        assert_eq!(
            WeatherStatus::from_payload(&json!({})),
            Some(WeatherStatus::default())
        );
    }

    #[test]
    fn coordinates_are_cut_not_rounded_to_four_decimals() {
        assert_eq!(truncated(45.76409), 45.7640);
        assert_eq!(truncated(-4.83579), -4.8357);
        assert_eq!(truncated(0.0), 0.0);
        let status = WeatherStatus {
            latitude: Some(45.7640),
            longitude: Some(4.8357),
            ..WeatherStatus::default()
        };
        assert!(status.is_for(45.76409, 4.83579));
        assert!(!status.is_for(45.7641, 4.8357));
        assert!(!WeatherStatus::default().is_for(0., 0.));
    }

    #[test]
    fn a_coordinate_is_a_number_or_the_text_of_one_within_its_range() {
        assert_eq!(coordinate(&json!(45.764), 90.), Some(45.764));
        assert_eq!(coordinate(&json!(" 45,764 "), 90.), Some(45.764));
        assert_eq!(coordinate(&json!("-4.8357"), 180.), Some(-4.8357));
        for bad in [
            json!(""),
            json!("north"),
            json!(91),
            json!("-90.5"),
            json!(null),
            json!(true),
            json!("NaN"),
            json!("inf"),
        ] {
            assert_eq!(coordinate(&bad, 90.), None, "{bad}");
        }
        assert_eq!(coordinate(&json!(180), 180.), Some(180.));
    }

    #[test]
    fn a_place_needs_both_coordinates_and_the_interval_stays_in_its_bounds() {
        assert_eq!(
            place_of(&json!({ "latitude": "45.764", "longitude": 4.8357 })),
            Some((45.764, 4.8357))
        );
        assert_eq!(place_of(&json!({ "latitude": "45.764" })), None);
        assert_eq!(place_of(&json!({ "latitude": "", "longitude": "" })), None);
        assert_eq!(place_of(&json!({ "latitude": 91, "longitude": 0 })), None);
        assert_eq!(interval_of(&json!({})), 30);
        assert_eq!(interval_of(&json!({ "interval": 5 })), 15);
        assert_eq!(interval_of(&json!({ "interval": 500 })), 120);
        assert_eq!(interval_of(&json!({ "interval": 45 })), 45);
    }

    #[test]
    fn the_watch_command_round_trips_and_refuses_what_is_not_a_place() {
        let watch = Watch {
            place: Some((45.7640, 4.8357)),
            interval: 45,
        };
        assert_eq!(Watch::from_params(&watch.params()), Ok(watch));
        let none = Watch {
            place: None,
            interval: 30,
        };
        assert_eq!(Watch::from_params(&none.params()), Ok(none));
        assert_eq!(Watch::from_params(&json!({})), Ok(none));
        // The core truncates what it is given.
        assert_eq!(
            Watch::from_params(&json!({ "latitude": 45.76409, "longitude": 4.83579 }))
                .unwrap()
                .place,
            Some((45.7640, 4.8357))
        );
        for bad in [
            json!({ "latitude": 45.0 }),
            json!({ "longitude": 4.0 }),
            json!({ "latitude": 91, "longitude": 4 }),
            json!({ "latitude": "x", "longitude": 4 }),
            json!({ "latitude": 45, "longitude": 4, "interval": 5 }),
            json!({ "latitude": 45, "longitude": 4, "interval": "30" }),
        ] {
            assert!(Watch::from_params(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_command_is_in_the_namespace_of_the_module() {
        use crate::module_detail::DetailModule;
        assert_eq!(
            crate::bar_modules::parse_module_command(WATCH),
            Some((DetailModule::Weather, "watch"))
        );
    }

    #[test]
    fn the_units_follow_the_option_then_windows_and_convert_whole_figures() {
        assert_eq!(Units::resolve(Some("metric"), true), Units::Metric);
        assert_eq!(Units::resolve(Some("imperial"), false), Units::Imperial);
        assert_eq!(Units::resolve(Some("auto"), true), Units::Imperial);
        assert_eq!(Units::resolve(None, false), Units::Metric);
        assert_eq!(Units::resolve(Some("bogus"), true), Units::Imperial);
        assert_eq!(Units::Metric.temperature_text(14.4), "14°");
        assert_eq!(Units::Metric.temperature_text(-3.4), "-3°");
        assert_eq!(Units::Metric.temperature_text(-0.2), "0°");
        assert_eq!(Units::Imperial.temperature_text(0.), "32°");
        assert_eq!(Units::Imperial.temperature_text(-40.), "-40°");
        assert_eq!(Units::Metric.wind(3.9), (14, "km/h"));
        assert_eq!(Units::Imperial.wind(3.9), (9, "mph"));
        assert_eq!(Units::Metric.wind(0.), (0, "km/h"));
    }

    #[test]
    fn the_wind_is_named_by_the_point_of_the_compass_it_blows_from() {
        for (degrees, point) in [
            (0., "N"),
            (20., "N"),
            (45., "NE"),
            (90., "E"),
            (135., "SE"),
            (180., "S"),
            (225., "SW"),
            (270., "W"),
            (315., "NW"),
            (350., "N"),
            (360., "N"),
            (-45., "NW"),
        ] {
            assert_eq!(compass(degrees), point, "{degrees}");
        }
    }

    #[test]
    fn the_route_to_the_options_is_one_settings_accepts() {
        let route = settings_route("bar");
        assert_eq!(route, "objects/status-bars/bar/modules#modules.weather");
        assert!(crate::system::is_valid_route_text(&route));
    }
}
