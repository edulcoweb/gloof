//! Finding the place of a Weather Module, for Settings: `module.weather.search` and
//! `module.weather.locate`. Both only answer a person's gesture; nothing here runs by itself, and
//! neither writes anything: what they find becomes the Module's options when it is chosen.
//!
//! - Search: what the person typed goes to Open-Meteo's geocoding API (GeoNames data), over HTTPS,
//!   with no key and nothing else about the computer.
//! - Locate: the position Windows gives, through its own location permission. There is still no
//!   geolocation by IP address: refused or unavailable, the answer says so and nothing is guessed.
//!
//! They run on the detail lane of `system_worker`, never on a read thread or the UI.

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use loof_ipc::weather::{LocateFailure, Located, Place, SEARCH_MIN_CHARS};
use serde_json::{Value, json};
use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator};
use windows::Win32::Globalization::GetUserDefaultLocaleName;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

const ENDPOINT: &str = "https://geocoding-api.open-meteo.com/v1/search";
/// How long a search may take: a person is typing.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(6);
/// How long Windows may take to find the position.
const LOCATE_TIMEOUT: Duration = Duration::from_secs(10);
/// How many places a search offers.
const COUNT: usize = 8;
/// The most an answer may weigh: eight places with their postcodes.
const LIMIT: u64 = 256 * 1024;
/// The most that is sent of what was typed.
const QUERY_MAX_CHARS: usize = 100;
/// The languages the service names places in; any other asks for English.
const LANGUAGES: [&str; 9] = ["en", "de", "fr", "es", "it", "pt", "ru", "tr", "hi"];

/// `module.weather.search` with `{ query }`: `{ places: [...] }`, empty for a query too short.
pub(super) fn search(params: &Value) -> Result<Value, String> {
    let query = query_of(params)?;
    if query.chars().count() < SEARCH_MIN_CHARS {
        return Ok(json!({ "places": [] }));
    }
    let places = parse(&fetch(&query)?)?;
    Ok(json!({ "places": places }))
}

/// What was typed, trimmed and bounded.
fn query_of(params: &Value) -> Result<String, String> {
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .ok_or("weather: search needs a query")?;
    Ok(query.trim().chars().take(QUERY_MAX_CHARS).collect())
}

fn fetch(query: &str) -> Result<String, String> {
    let config = ureq::Agent::config_builder()
        .user_agent(super::http::user_agent())
        .timeout_global(Some(SEARCH_TIMEOUT))
        .https_only(true)
        .build();
    let count = COUNT.to_string();
    let language = service_language(&locale());
    ureq::Agent::new_with_config(config)
        .get(ENDPOINT)
        .query("name", query)
        .query("count", &count)
        .query("language", &language)
        .query("format", "json")
        .call()
        .map_err(|error| format!("weather: the place search failed: {error}"))?
        .body_mut()
        .with_config()
        .limit(LIMIT)
        .read_to_string()
        .map_err(|error| format!("weather: the place search could not be read: {error}"))
}

/// The places of an answer. An answer with none has no `results` at all.
fn parse(body: &str) -> Result<Vec<Place>, String> {
    let answer: Value = serde_json::from_str(body)
        .map_err(|error| format!("weather: the place search is not JSON: {error}"))?;
    let results = answer.get("results").and_then(Value::as_array);
    Ok(results.into_iter().flatten().filter_map(place_of).collect())
}

fn place_of(result: &Value) -> Option<Place> {
    let text = |key: &str| result.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let name = text("name");
    if name.is_empty() {
        return None;
    }
    let detail: Vec<&str> = [text("admin1"), text("country")]
        .into_iter()
        .filter(|part| !part.is_empty() && *part != name)
        .collect();
    Some(Place {
        name: name.to_owned(),
        detail: detail.join(", "),
        latitude: result.get("latitude")?.as_f64()?,
        longitude: result.get("longitude")?.as_f64()?,
    })
}

/// The two letters of a language the service knows, from a locale name (`fr-FR`).
fn service_language(locale: &str) -> String {
    let language = locale.split('-').next().unwrap_or("").to_ascii_lowercase();
    if LANGUAGES.contains(&language.as_str()) {
        language
    } else {
        "en".to_owned()
    }
}

/// The locale of Windows, `fr-FR`; empty if it cannot be read.
fn locale() -> String {
    let mut buffer = [0u16; 85];
    // SAFETY: writes the name of the locale into a local buffer of the size it is told.
    let length = unsafe { GetUserDefaultLocaleName(&mut buffer) };
    let length = usize::try_from(length).unwrap_or(0).saturating_sub(1);
    String::from_utf16_lossy(&buffer[..length.min(buffer.len())])
}

/// `module.weather.locate`: where Windows says the computer is, or why it does not say.
pub(super) fn locate() -> Result<Value, String> {
    // On a thread of its own: the WinRT calls need their apartment, and a position that takes too
    // long must not hold the lane.
    let (answer, reply) = mpsc::channel();
    thread::spawn(move || {
        let _ = answer.send(ask_windows());
    });
    let located = reply
        .recv_timeout(LOCATE_TIMEOUT)
        .unwrap_or(Located::Failure(LocateFailure::Unavailable));
    Ok(located.to_value())
}

fn ask_windows() -> Located {
    // SAFETY: joins this thread, which ends with the call, to the multithreaded apartment.
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return Located::Failure(LocateFailure::Unavailable);
    }
    let allowed = Geolocator::RequestAccessAsync().and_then(|operation| operation.join());
    if !matches!(allowed, Ok(GeolocationAccessStatus::Allowed)) {
        return Located::Failure(LocateFailure::Denied);
    }
    let position = Geolocator::new()
        .and_then(|locator| locator.GetGeopositionAsync())
        .and_then(|operation| operation.join())
        .and_then(|position| position.Coordinate())
        .and_then(|coordinate| coordinate.Point())
        .and_then(|point| point.Position());
    match position {
        Ok(position) => Located::At {
            latitude: position.Latitude,
            longitude: position.Longitude,
        },
        Err(_) => Located::Failure(LocateFailure::Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_gives_its_places_with_where_they_are() {
        let body = r#"{ "results": [
            { "name": "Lyon", "latitude": 45.74906, "longitude": 4.84789,
              "admin1": "Auvergne-Rhône-Alpes", "country": "France", "population": 520774 },
            { "name": "Monaco", "latitude": 43.7, "longitude": 7.4, "country": "Monaco" },
            { "name": "", "latitude": 1.0, "longitude": 2.0 },
            { "name": "No coordinates" }
        ] }"#;
        let places = parse(body).unwrap();
        assert_eq!(places.len(), 2);
        assert_eq!(places[0].name, "Lyon");
        assert_eq!(places[0].detail, "Auvergne-Rhône-Alpes, France");
        assert_eq!(places[0].latitude, 45.74906);
        assert_eq!(
            places[1].detail, "",
            "a country named like the place adds nothing"
        );
    }

    #[test]
    fn an_answer_with_no_results_is_no_place_and_a_broken_one_an_error() {
        assert_eq!(
            parse(r#"{ "generationtime_ms": 0.5 }"#).unwrap(),
            Vec::new()
        );
        assert!(parse("<html>").is_err());
    }

    #[test]
    fn a_query_too_short_asks_nothing_and_no_query_is_refused() {
        assert_eq!(
            search(&json!({ "query": " L " })).unwrap(),
            json!({ "places": [] })
        );
        assert!(search(&json!({})).is_err());
    }

    #[test]
    fn what_is_sent_of_a_query_is_trimmed_and_bounded() {
        let long = "x".repeat(500);
        let query = query_of(&json!({ "query": format!("  {long}  ") })).unwrap();
        assert_eq!(query.chars().count(), QUERY_MAX_CHARS);
    }

    #[test]
    fn the_language_is_one_the_service_knows() {
        assert_eq!(service_language("fr-FR"), "fr");
        assert_eq!(service_language("PT-br"), "pt");
        assert_eq!(service_language("ja-JP"), "en");
        assert_eq!(service_language(""), "en");
    }
}
