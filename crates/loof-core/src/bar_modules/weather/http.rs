//! The one request the Module makes: MET Norway's Locationforecast 2.0, compact format, over
//! HTTPS (`ureq`, which the core already builds with its own TLS: nothing new is linked).
//!
//! MET Norway's terms of service, which this follows: an identifying `User-Agent` with a contact
//! (`gloof/<version> https://gloof.app`), coordinates of at most four decimals, no request before
//! the `Expires` of the last answer, and `If-Modified-Since` on the next one, whose `304` costs
//! them nothing. Nothing is cached on disk: a restart asks again, once.

use std::time::Duration;

use super::zone::epoch_of;

/// The endpoint, without its query.
const ENDPOINT: &str = "https://api.met.no/weatherapi/locationforecast/2.0/compact";

/// How long a request may take altogether, connection included.
const TIMEOUT: Duration = Duration::from_secs(20);

/// The most an answer may weigh: the compact forecast of a place is about 40 KB.
const LIMIT: u64 = 2 * 1024 * 1024;

/// What the service answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Reply {
    pub status: u16,
    pub body: String,
    /// When the answer stops being the one to use, from `Expires`.
    pub expires: Option<i64>,
    /// `Last-Modified` as sent, to give back as `If-Modified-Since`.
    pub last_modified: Option<String>,
}

/// What asks the service, which the tests replace.
pub(super) trait Fetcher: Send + Sync {
    /// Asks for the forecast of `place`. `Err`: the service could not be reached (no connection, a
    /// timeout, a broken answer); a status other than 200 is a [`Reply`].
    fn get(&self, place: (f64, f64), if_modified_since: Option<&str>) -> Result<Reply, String>;
}

/// `gloof/<version> https://gloof.app`, as MET Norway's terms require: who is asking, and where to
/// reach them.
pub(super) fn user_agent() -> String {
    format!("gloof/{} https://gloof.app", env!("CARGO_PKG_VERSION"))
}

/// The address for `place`, its coordinates cut to four decimals.
pub(super) fn url(place: (f64, f64)) -> String {
    format!(
        "{ENDPOINT}?lat={:.4}&lon={:.4}",
        loof_ipc::weather::truncated(place.0),
        loof_ipc::weather::truncated(place.1)
    )
}

/// An HTTP date (`Thu, 29 Oct 2026 09:30:00 GMT`, RFC 9110's preferred form) as seconds since
/// 1970; `None` for anything else.
pub(super) fn http_date(text: &str) -> Option<i64> {
    let (_, rest) = text.trim().split_once(", ")?;
    let mut parts = rest.split(' ');
    let day: u32 = parts.next()?.parse().ok()?;
    let month_name = parts.next()?;
    let month = MONTHS
        .iter()
        .position(|name| name.eq_ignore_ascii_case(month_name))? as u32
        + 1;
    let year: i32 = parts.next()?.parse().ok()?;
    let mut clock = parts.next()?.split(':');
    let (hour, minute, second): (u32, u32, i64) = (
        clock.next()?.parse().ok()?,
        clock.next()?.parse().ok()?,
        clock.next()?.parse().ok()?,
    );
    if parts.next()? != "GMT" || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60
    {
        return None;
    }
    Some(epoch_of(year, month, day, hour, minute) + second)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The real service.
pub(super) struct Service {
    agent: ureq::Agent,
}

impl Service {
    pub(super) fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .user_agent(user_agent())
            .timeout_global(Some(TIMEOUT))
            // A 304, a 403 or a 429 is an answer to read, not a failure of the call.
            .http_status_as_error(false)
            .https_only(true)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
        }
    }
}

impl Fetcher for Service {
    fn get(&self, place: (f64, f64), if_modified_since: Option<&str>) -> Result<Reply, String> {
        let mut request = self.agent.get(url(place));
        if let Some(date) = if_modified_since {
            request = request.header("If-Modified-Since", date);
        }
        let mut response = request
            .call()
            .map_err(|error| format!("weather: the request failed: {error}"))?;
        let status = response.status().as_u16();
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        let expires = header("expires").as_deref().and_then(http_date);
        let last_modified = header("last-modified");
        let body = if status == 200 {
            response
                .body_mut()
                .with_config()
                .limit(LIMIT)
                .read_to_string()
                .map_err(|error| format!("weather: the answer could not be read: {error}"))?
        } else {
            String::new()
        };
        Ok(Reply {
            status,
            body,
            expires,
            last_modified,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_names_gloof_and_cuts_the_coordinates() {
        let agent = user_agent();
        assert!(
            agent.starts_with("gloof/") && agent.ends_with(" https://gloof.app"),
            "{agent}"
        );
        assert_eq!(
            url((45.76409, -4.83579)),
            "https://api.met.no/weatherapi/locationforecast/2.0/compact?lat=45.7640&lon=-4.8357"
        );
        assert_eq!(
            url((0., 10.5)),
            "https://api.met.no/weatherapi/locationforecast/2.0/compact?lat=0.0000&lon=10.5000"
        );
    }

    #[test]
    fn an_http_date_reads_as_seconds_since_1970() {
        assert_eq!(http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(
            http_date("Thu, 29 Oct 2026 09:30:12 GMT"),
            Some(epoch_of(2026, 10, 29, 9, 30) + 12)
        );
        assert_eq!(
            http_date(" Sun, 06 Nov 1994 08:49:37 GMT "),
            Some(784_111_777)
        );
        for bad in [
            "",
            "tomorrow",
            "29 Oct 2026 09:30:12 GMT",
            "Thu, 29 Foo 2026 09:30:12 GMT",
            "Thu, 29 Oct 2026 09:30:12 CET",
            "Thu, 32 Oct 2026 09:30:12 GMT",
            "Thu, 29 Oct 2026 25:30:12 GMT",
        ] {
            assert_eq!(http_date(bad), None, "{bad}");
        }
    }
}
