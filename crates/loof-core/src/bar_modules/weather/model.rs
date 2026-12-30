//! What the Weather Module makes of MET Norway's answer, with nothing from Windows in it: the
//! parsing of the Locationforecast "compact" JSON, the conditions and their glyph from a symbol
//! code, what the temperature feels like, and the grouping of the series into the strip of hours
//! and the seven days. The computer's time zone and clock come in through [`Zone`].
//!
//! MET Norway's series is hourly for the first two and a half days, then every six hours for a
//! week. A day's extremes are those of the temperatures the series gives for that day (the
//! compact format carries no daily extremes), and its glyph is that of the entry nearest to noon.

use loof_ipc::weather::{Day, Hour, Now, State, WeatherStatus, truncated};
use serde::Deserialize;

use super::sun::sunrise_sunset;
use super::zone::{Zone, epoch_of};

/// Hours in the strip, the first being now.
pub(super) const HOURS: usize = 7;
/// Days of the forecast, today included.
pub(super) const DAYS: usize = 7;

#[derive(Deserialize)]
struct Document {
    properties: Properties,
}

#[derive(Deserialize)]
struct Properties {
    #[serde(default)]
    meta: Meta,
    timeseries: Vec<Series>,
}

#[derive(Default, Deserialize)]
struct Meta {
    updated_at: Option<String>,
}

#[derive(Deserialize)]
struct Series {
    time: String,
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    instant: Instant,
    next_1_hours: Option<Span>,
    next_6_hours: Option<Span>,
    next_12_hours: Option<Span>,
}

#[derive(Deserialize)]
struct Instant {
    details: Details,
}

#[derive(Default, Deserialize)]
struct Details {
    air_temperature: Option<f32>,
    relative_humidity: Option<f32>,
    wind_speed: Option<f32>,
    wind_from_direction: Option<f32>,
}

#[derive(Deserialize)]
struct Span {
    summary: Summary,
}

#[derive(Deserialize)]
struct Summary {
    symbol_code: String,
}

/// One instant of the series.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry {
    /// Seconds since 1970, UTC.
    pub time: i64,
    pub temperature: f32,
    pub humidity: f32,
    pub wind_speed: f32,
    pub wind_from: f32,
    pub symbol_1h: Option<String>,
    pub symbol_6h: Option<String>,
    pub symbol_12h: Option<String>,
}

impl Entry {
    /// The symbol that says the weather around this instant: the finest span there is.
    fn symbol(&self) -> Option<&str> {
        self.symbol_1h
            .as_deref()
            .or(self.symbol_6h.as_deref())
            .or(self.symbol_12h.as_deref())
    }

    /// The symbol that says the weather of the hours after this instant, for a day's glyph.
    fn symbol_of_the_day(&self) -> Option<&str> {
        self.symbol_6h
            .as_deref()
            .or(self.symbol_12h.as_deref())
            .or(self.symbol_1h.as_deref())
    }
}

/// The forecast, in order of time.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Forecast {
    pub entries: Vec<Entry>,
}

/// `2026-10-29T10:00:00Z` as seconds since 1970; `None` for anything else.
pub(super) fn iso_time(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 19 || !text.is_ascii() {
        return None;
    }
    let number = |from: usize, to: usize| text[from..to].parse::<u32>().ok();
    if bytes[4] != b'-' || bytes[7] != b'-' || !matches!(bytes[10], b'T' | b' ') {
        return None;
    }
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    Some(epoch_of(year as i32, month, day, hour, minute) + i64::from(second))
}

/// Reads MET Norway's compact answer. An answer without a single instant is an error: there is
/// nothing to show.
pub(super) fn parse(body: &str) -> Result<Forecast, String> {
    let document: Document = serde_json::from_str(body)
        .map_err(|error| format!("weather: the answer is not a forecast ({error})"))?;
    let mut entries: Vec<Entry> = document
        .properties
        .timeseries
        .into_iter()
        .filter_map(|series| {
            let time = iso_time(&series.time)?;
            let details = series.data.instant.details;
            let symbol = |span: Option<Span>| span.map(|span| span.summary.symbol_code);
            Some(Entry {
                time,
                temperature: details.air_temperature?,
                humidity: details.relative_humidity.unwrap_or(0.),
                wind_speed: details.wind_speed.unwrap_or(0.),
                wind_from: details.wind_from_direction.unwrap_or(0.),
                symbol_1h: symbol(series.data.next_1_hours),
                symbol_6h: symbol(series.data.next_6_hours),
                symbol_12h: symbol(series.data.next_12_hours),
            })
        })
        .collect();
    entries.sort_by_key(|entry| entry.time);
    if entries.is_empty() {
        return Err("weather: the forecast has no instant".to_owned());
    }
    // `meta.updated_at` is when MET Norway made the forecast: not what the Module shows (it shows
    // when it last asked), but a forecast that cannot say so is not a forecast either.
    let _ = document.properties.meta.updated_at;
    Ok(Forecast { entries })
}

/// The glyph key and the words for a MET Norway symbol code (`partlycloudy_day`,
/// `lightrainshowersandthunder_night`...). An unknown code is a cloud and says nothing more.
pub(super) fn describe(symbol: &str) -> (&'static str, String) {
    let (base, night) = match symbol.rsplit_once('_') {
        Some((base, "night")) => (base, true),
        Some((base, "day" | "polartwilight")) => (base, false),
        _ => (symbol, false),
    };
    let (base, thunder) = match base.strip_suffix("andthunder") {
        Some(base) => (base, true),
        None => (base, false),
    };
    let (intensity, kind) = if let Some(kind) = base.strip_prefix("light") {
        ("Light ", kind)
    } else if let Some(kind) = base.strip_prefix("heavy") {
        ("Heavy ", kind)
    } else {
        ("", base)
    };
    let (kind, showers) = match kind.strip_suffix("showers") {
        Some(kind) => (kind, true),
        None => (kind, false),
    };
    let precipitation = |word: &str| {
        let words = if showers {
            // "Showers", "Light showers", "Sleet showers".
            if word == "rain" {
                format!("{intensity}showers")
            } else {
                format!("{intensity}{word} showers")
            }
        } else {
            format!("{intensity}{word}")
        };
        capitalised(&words)
    };
    let glyph = |day: &'static str, night_glyph: &'static str| {
        if night { night_glyph } else { day }
    };
    let (icon, text) = match kind {
        "clearsky" => (glyph("sun", "moon"), "Clear".to_owned()),
        "fair" => (glyph("partly", "partly_night"), "Mostly clear".to_owned()),
        "partlycloudy" => (glyph("partly", "partly_night"), "Partly cloudy".to_owned()),
        "cloudy" => ("cloud", "Cloudy".to_owned()),
        "fog" => ("fog", "Fog".to_owned()),
        "rain" => ("rain", precipitation("rain")),
        "sleet" => ("rain", precipitation("sleet")),
        "snow" => ("snow", precipitation("snow")),
        _ => ("cloud", "Cloudy".to_owned()),
    };
    if thunder {
        ("storm", "Thunderstorm".to_owned())
    } else {
        (icon, text)
    }
}

fn capitalised(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

/// What the temperature feels like: the wind chill of Environment Canada's formula in the cold and
/// the wind, the heat index of the US National Weather Service in the heat and the damp, else the
/// temperature itself. `speed` in metres per second.
pub(super) fn feels_like(temperature: f32, humidity: f32, speed: f32) -> f32 {
    let kmh = speed * 3.6;
    if temperature <= 10. && kmh > 4.8 {
        let gust = kmh.powf(0.16);
        return 13.12 + 0.6215 * temperature - 11.37 * gust + 0.3965 * temperature * gust;
    }
    let fahrenheit = f64::from(temperature) * 9. / 5. + 32.;
    if fahrenheit >= 80. && humidity >= 40. {
        // The regression's coefficients carry more digits than an `f32` holds.
        let (t, r) = (fahrenheit, f64::from(humidity));
        let index = -42.379 + 2.049_015_23 * t + 10.143_331_27 * r
            - 0.224_755_41 * t * r
            - 0.006_837_83 * t * t
            - 0.054_817_17 * r * r
            + 0.001_228_74 * t * t * r
            + 0.000_852_82 * t * r * r
            - 0.000_001_99 * t * t * r * r;
        return ((index - 32.) * 5. / 9.) as f32;
    }
    temperature
}

/// The instant nearest to `now` that is not after it: the conditions now. The first one when the
/// series starts later.
fn current(forecast: &Forecast, now: i64) -> &Entry {
    forecast
        .entries
        .iter()
        .rev()
        .find(|entry| entry.time <= now)
        .unwrap_or(&forecast.entries[0])
}

/// The status of a forecast fetched for `place`, last checked at `checked`, as seen at `now`.
pub(super) fn status(
    forecast: &Forecast,
    place: (f64, f64),
    now: i64,
    checked: i64,
    zone: &dyn Zone,
) -> WeatherStatus {
    let entry = current(forecast, now);
    let today = zone.local(now).date();
    let (icon, condition) = entry.symbol().map_or(("cloud", String::new()), describe);

    // Today's extremes, over the instants of today the forecast still holds.
    let of_today: Vec<f32> = forecast
        .entries
        .iter()
        .filter(|candidate| {
            candidate.time >= entry.time && zone.local(candidate.time).date() == today
        })
        .map(|candidate| candidate.temperature)
        .collect();
    let high = of_today.iter().copied().reduce(f32::max);
    let low = of_today.iter().copied().reduce(f32::min);

    let mut hours = vec![Hour {
        label: "Now".to_owned(),
        temperature: entry.temperature,
        icon: icon.to_owned(),
    }];
    for next in forecast
        .entries
        .iter()
        .filter(|candidate| candidate.time > entry.time)
        .take(HOURS - 1)
    {
        hours.push(Hour {
            label: zone.time(next.time),
            temperature: next.temperature,
            icon: next
                .symbol()
                .map_or("cloud", |symbol| describe(symbol).0)
                .to_owned(),
        });
    }

    let sun = sunrise_sunset(today, place.0, place.1);
    WeatherStatus {
        latitude: Some(truncated(place.0)),
        longitude: Some(truncated(place.1)),
        state: State::Ready,
        offline: false,
        imperial: zone.imperial(),
        updated: zone.time(checked),
        now: Some(Now {
            temperature: entry.temperature,
            feels_like: feels_like(entry.temperature, entry.humidity, entry.wind_speed),
            humidity: entry.humidity,
            wind_speed: entry.wind_speed,
            wind_from: entry.wind_from,
            icon: icon.to_owned(),
            condition,
            high,
            low,
        }),
        hours,
        days: days(forecast, entry.time, today, zone),
        sunrise: sun.map(|(rise, _)| zone.time(rise)).unwrap_or_default(),
        sunset: sun.map(|(_, set)| zone.time(set)).unwrap_or_default(),
    }
}

/// Today and the days after it, in the order of the calendar.
fn days(forecast: &Forecast, from: i64, today: (i32, u32, u32), zone: &dyn Zone) -> Vec<Day> {
    type Group<'a> = ((i32, u32, u32), Vec<&'a Entry>);
    let mut groups: Vec<Group> = Vec::new();
    for entry in forecast.entries.iter().filter(|entry| entry.time >= from) {
        let date = zone.local(entry.time).date();
        match groups.last_mut() {
            Some((last, entries)) if *last == date => entries.push(entry),
            _ => groups.push((date, vec![entry])),
        }
    }
    groups
        .into_iter()
        .filter(|(date, entries)| *date == today || entries.len() >= 2)
        .take(DAYS)
        .enumerate()
        .map(|(index, (_, entries))| {
            let noon = |entry: &&&Entry| {
                let local = zone.local(entry.time);
                (i64::from(local.hour) * 60 + i64::from(local.minute) - 720).abs()
            };
            let middle = entries
                .iter()
                .min_by_key(noon)
                .copied()
                .unwrap_or(entries[0]);
            let temperatures = entries.iter().map(|entry| entry.temperature);
            Day {
                name: if index == 0 {
                    "Today".to_owned()
                } else {
                    zone.weekday(middle.time)
                },
                icon: middle
                    .symbol_of_the_day()
                    .map_or("cloud", |symbol| describe(symbol).0)
                    .to_owned(),
                low: temperatures.clone().fold(f32::INFINITY, f32::min),
                high: temperatures.fold(f32::NEG_INFINITY, f32::max),
            }
        })
        .collect()
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::{Value, json};

    use super::super::zone::Utc;
    use super::*;

    /// A compact answer like MET Norway's: hourly for 60 hours from 2026-10-29 10:00 UTC, then
    /// every six hours up to ten days. The temperature swings 7 to 16 degrees through each day; it
    /// rains on the evenings of the first day.
    pub(crate) fn fixture() -> Value {
        let start = epoch_of(2026, 10, 29, 10, 0);
        let mut series = Vec::new();
        let mut at = start;
        let end = start + 10 * 86_400;
        while at < end {
            let hours_in = (at - start) / 3_600;
            let hour = ((at / 3_600) % 24) as f32;
            let temperature = 11.5 + 4.5 * ((hour - 9.) / 24. * std::f32::consts::TAU).sin();
            let rainy = (8..14).contains(&hours_in);
            let night = !(7. ..19.).contains(&hour);
            let one = if rainy {
                "rain".to_owned()
            } else if night {
                "clearsky_night".to_owned()
            } else {
                "partlycloudy_day".to_owned()
            };
            let mut data = json!({
                "instant": { "details": {
                    "air_temperature": temperature,
                    "relative_humidity": 72.0,
                    "wind_speed": 3.9,
                    "wind_from_direction": 225.0,
                    "air_pressure_at_sea_level": 1011.0
                } },
                "next_6_hours": { "summary": { "symbol_code": one.clone() }, "details": {} },
                "next_12_hours": { "summary": { "symbol_code": "cloudy" } }
            });
            if hours_in < 60 {
                data["next_1_hours"] = json!({ "summary": { "symbol_code": one } });
            }
            let (year, month, day) = {
                let local = super::super::zone::utc(at);
                (local.year, local.month, local.day)
            };
            let clock = super::super::zone::utc(at);
            series.push(json!({
                "time": format!("{year:04}-{month:02}-{day:02}T{:02}:00:00Z", clock.hour),
                "data": data
            }));
            at += if hours_in < 60 { 3_600 } else { 6 * 3_600 };
        }
        json!({
            "type": "Feature",
            "geometry": { "type": "Point", "coordinates": [4.8357, 45.764, 170] },
            "properties": {
                "meta": { "updated_at": "2026-10-29T09:15:55Z", "units": { "air_temperature": "celsius" } },
                "timeseries": series
            }
        })
    }

    fn forecast() -> Forecast {
        parse(&fixture().to_string()).unwrap()
    }

    #[test]
    fn an_iso_time_reads_as_seconds_since_1970() {
        assert_eq!(iso_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            iso_time("2026-10-29T09:15:55Z"),
            Some(epoch_of(2026, 10, 29, 9, 15) + 55)
        );
        for bad in [
            "",
            "2026-10-29",
            "2026/10/29T09:15:55Z",
            "2026-13-29T09:15:55Z",
            "2026-10-29T25:15:55Z",
        ] {
            assert_eq!(iso_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_compact_answer_is_read_in_order_with_its_symbols() {
        let forecast = forecast();
        assert!(forecast.entries.len() > 80);
        assert!(
            forecast
                .entries
                .windows(2)
                .all(|pair| pair[0].time < pair[1].time)
        );
        let first = &forecast.entries[0];
        assert_eq!(first.time, epoch_of(2026, 10, 29, 10, 0));
        assert_eq!(first.symbol_1h.as_deref(), Some("partlycloudy_day"));
        assert_eq!(first.humidity, 72.0);
        // After the hourly part there is no one-hour symbol: the finer span that exists is used.
        let late = forecast.entries.last().unwrap();
        assert_eq!(late.symbol_1h, None);
        assert!(late.symbol().is_some());
    }

    #[test]
    fn an_answer_that_is_not_a_forecast_is_refused() {
        assert!(parse("not json").is_err());
        assert!(parse("{}").is_err());
        let empty = json!({ "properties": { "timeseries": [] } });
        assert!(
            parse(&empty.to_string())
                .unwrap_err()
                .contains("no instant")
        );
        // An instant without a temperature is left out, not a failure of the rest.
        let partial = json!({ "properties": { "timeseries": [
            { "time": "2026-10-29T10:00:00Z", "data": { "instant": { "details": {} } } },
            { "time": "2026-10-29T11:00:00Z", "data": { "instant": { "details": { "air_temperature": 4.0 } } } }
        ] } });
        assert_eq!(parse(&partial.to_string()).unwrap().entries.len(), 1);
    }

    #[test]
    fn a_symbol_code_says_its_glyph_and_its_words() {
        let cases = [
            ("clearsky_day", "sun", "Clear"),
            ("clearsky_night", "moon", "Clear"),
            ("clearsky_polartwilight", "sun", "Clear"),
            ("fair_day", "partly", "Mostly clear"),
            ("partlycloudy_day", "partly", "Partly cloudy"),
            ("partlycloudy_night", "partly_night", "Partly cloudy"),
            ("cloudy", "cloud", "Cloudy"),
            ("fog", "fog", "Fog"),
            ("lightrain", "rain", "Light rain"),
            ("rain", "rain", "Rain"),
            ("heavyrain", "rain", "Heavy rain"),
            ("rainshowers_day", "rain", "Showers"),
            ("lightrainshowers_night", "rain", "Light showers"),
            ("heavyrainshowers_day", "rain", "Heavy showers"),
            ("sleet", "rain", "Sleet"),
            ("lightsleetshowers_day", "rain", "Light sleet showers"),
            ("snow", "snow", "Snow"),
            ("heavysnow", "snow", "Heavy snow"),
            ("snowshowers_night", "snow", "Snow showers"),
            ("rainandthunder", "storm", "Thunderstorm"),
            ("lightrainshowersandthunder_day", "storm", "Thunderstorm"),
            ("snowandthunder", "storm", "Thunderstorm"),
            ("somethingnew", "cloud", "Cloudy"),
        ];
        for (symbol, icon, words) in cases {
            assert_eq!(describe(symbol), (icon, words.to_owned()), "{symbol}");
        }
    }

    #[test]
    fn the_temperature_feels_colder_in_the_wind_and_hotter_in_the_damp() {
        // Wind chill: -5 degrees at 30 km/h is about -12 (Environment Canada's table).
        let chill = feels_like(-5., 60., 30. / 3.6);
        assert!((-13.0..=-11.0).contains(&chill), "{chill}");
        // No wind, no chill; a light breeze (under 4.8 km/h) neither.
        assert_eq!(feels_like(5., 60., 0.), 5.);
        assert_eq!(feels_like(5., 60., 1.), 5.);
        // Heat index: 32 degrees at 70 % humidity feels like about 41.
        let heat = feels_like(32., 70., 1.);
        assert!((39.0..=43.0).contains(&heat), "{heat}");
        // Hot and dry, or mild: the temperature.
        assert_eq!(feels_like(32., 20., 1.), 32.);
        assert_eq!(feels_like(18., 90., 8.), 18.);
    }

    #[test]
    fn the_status_says_now_the_next_hours_and_seven_days() {
        let zone = Utc { imperial: false };
        let now = epoch_of(2026, 10, 29, 10, 20);
        let checked = epoch_of(2026, 10, 29, 10, 15);
        let status = status(&forecast(), (45.76409, 4.8357), now, checked, &zone);
        assert_eq!(status.state, State::Ready);
        assert_eq!(
            (status.latitude, status.longitude),
            (Some(45.7640), Some(4.8357))
        );
        assert_eq!(status.updated, "10:15");
        assert!(!status.imperial && !status.offline);

        let now_block = status.now.as_ref().unwrap();
        assert_eq!(now_block.icon, "partly");
        assert_eq!(now_block.condition, "Partly cloudy");
        assert_eq!(now_block.humidity, 72.);
        assert_eq!(now_block.wind_from, 225.);
        assert!(now_block.high.unwrap() >= now_block.low.unwrap());
        assert!(now_block.feels_like <= now_block.temperature);

        // Now, then the six hours that follow, labelled by the clock.
        let labels: Vec<&str> = status
            .hours
            .iter()
            .map(|hour| hour.label.as_str())
            .collect();
        assert_eq!(
            labels,
            ["Now", "11:00", "12:00", "13:00", "14:00", "15:00", "16:00"]
        );
        assert_eq!(status.hours[0].temperature, now_block.temperature);

        assert_eq!(status.days.len(), DAYS);
        assert_eq!(status.days[0].name, "Today");
        // 2026-10-30 was a Friday.
        assert_eq!(status.days[1].name, "Fri");
        assert_eq!(status.days[2].name, "Sat");
        for day in &status.days {
            assert!(day.low < day.high, "{day:?}");
            assert!(!day.icon.is_empty());
        }
        // The extremes of a whole day of the fixture are 7 and 16 degrees.
        assert!(
            (status.days[1].low - 7.).abs() < 0.6,
            "{:?}",
            status.days[1]
        );
        assert!(
            (status.days[1].high - 16.).abs() < 0.6,
            "{:?}",
            status.days[1]
        );

        // Sunrise and sunset of Lyon at the end of October, in UTC here: about 05:50 and 16:20.
        assert!(
            status.sunrise.starts_with("05:") || status.sunrise.starts_with("06:"),
            "{}",
            status.sunrise
        );
        assert!(status.sunset.starts_with("16:") || status.sunset.starts_with("17:"));
    }

    #[test]
    fn rain_in_the_evening_shows_in_the_hours_that_follow() {
        let zone = Utc { imperial: true };
        let now = epoch_of(2026, 10, 29, 18, 30);
        let status = status(&forecast(), (45.764, 4.8357), now, now, &zone);
        let icons: Vec<&str> = status.hours.iter().map(|hour| hour.icon.as_str()).collect();
        assert_eq!(icons[0], "rain");
        assert!(icons.contains(&"rain") && icons.contains(&"moon"));
        assert!(status.imperial);
    }

    #[test]
    fn a_forecast_that_starts_after_now_is_shown_from_its_first_instant() {
        let zone = Utc { imperial: false };
        let status = status(
            &forecast(),
            (45.764, 4.8357),
            epoch_of(2026, 10, 29, 6, 0),
            0,
            &zone,
        );
        assert_eq!(status.hours[0].label, "Now");
        assert_eq!(status.hours[1].label, "11:00");
    }

    #[test]
    fn a_polar_place_has_no_sunrise_to_show() {
        let zone = Utc { imperial: false };
        let now = epoch_of(2026, 12, 21, 10, 20);
        let mut data = fixture();
        // The same series, shifted by the test's clock: only the place matters here.
        data["properties"]["timeseries"] = json!([
            { "time": "2026-12-21T10:00:00Z", "data": { "instant": { "details": { "air_temperature": -20.0 } } } },
            { "time": "2026-12-21T11:00:00Z", "data": { "instant": { "details": { "air_temperature": -21.0 } } } }
        ]);
        let forecast = parse(&data.to_string()).unwrap();
        let status = status(&forecast, (80., 0.), now, now, &zone);
        assert_eq!((status.sunrise.as_str(), status.sunset.as_str()), ("", ""));
        // A forecast of two instants still has its day, and no icon where there is no symbol.
        assert_eq!(status.days.len(), 1);
        assert_eq!(status.now.unwrap().icon, "cloud");
    }
}
