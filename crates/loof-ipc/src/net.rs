//! The `net` topic: throughput of the network module and the state of the connection, as
//! the Windows network icon tells it.
//!
//! Every field has a default, so a payload from an older core (only `down`, `up`, `pct`,
//! `online`) still reads: `link` and `access` stay `None` and the Bar keeps today's static glyph.

use serde::{Deserialize, Serialize};

/// Topic the core publishes [`NetStatus`] on.
pub const TOPIC: &str = "net";

/// Kind of the link carrying the connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Link {
    Ethernet,
    Wifi,
    Cellular,
    /// No link at all.
    #[default]
    None,
    /// A link of another kind (a tunnel, an unknown interface type), or a name unknown to this
    /// version.
    #[serde(other)]
    Other,
}

/// What the connection reaches, as Windows rates it (`NetworkConnectivityLevel`), from the least
/// to the most.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    /// Nothing, or a level unknown to this version.
    #[default]
    None,
    /// The local network only: the router or the provider does not answer.
    Local,
    /// A captive portal holds the connection until someone signs in.
    Constrained,
    Internet,
}

impl<'de> Deserialize<'de> for Access {
    /// A level unknown to this version reads as `None`, the order of the variants staying that of
    /// the levels.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match String::deserialize(deserializer)?.as_str() {
            "internet" => Self::Internet,
            "constrained" => Self::Constrained,
            "local" => Self::Local,
            _ => Self::None,
        })
    }
}

/// Payload of [`TOPIC`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetStatus {
    /// Bytes per second received and sent over the last poll.
    pub down: u64,
    pub up: u64,
    /// Use of the busiest direction against the link speed, 0–100.
    pub pct: i64,
    /// A connection exists (a link with at least local access). Kept for older readers;
    /// `link` and `access` say more.
    pub online: bool,
    /// `None` from a core that does not read the connection.
    pub link: Option<Link>,
    pub access: Option<Access>,
    /// Signal bars Windows draws, 0–5, on a wireless link only.
    pub bars: Option<u8>,
    /// Name of the connection (the Wi-Fi profile name), never asked through a location prompt.
    pub name: Option<String>,
    /// The connection is metered, roaming or over its data limit.
    pub metered: bool,
    /// A VPN interface is up (heuristic, see the core's network provider).
    pub vpn: bool,
    /// Airplane mode is on.
    pub airplane: bool,
}

impl Default for NetStatus {
    fn default() -> Self {
        Self {
            down: 0,
            up: 0,
            pct: 0,
            online: true,
            link: None,
            access: None,
            bars: None,
            name: None,
            metered: false,
            vpn: false,
            airplane: false,
        }
    }
}

impl NetStatus {
    /// The status of a `net` payload; `None` when it is not an object.
    pub fn from_payload(payload: &serde_json::Value) -> Option<Self> {
        payload
            .is_object()
            .then(|| serde_json::from_value(payload.clone()).ok())
            .flatten()
    }
}

/// The one way gloof writes a transfer rate, in the Bar and its Flyout: binary units
/// (as [`crate::update::size_label`]), whole bytes and kilobytes, megabytes with one decimal under
/// a hundred. Never more than three digits before the unit, so a tick never widens the chip much.
pub fn rate_label(bytes_per_second: u64) -> String {
    const KB: f64 = 1024.;
    const MB: f64 = 1024. * 1024.;
    let bytes = bytes_per_second as f64;
    if bytes_per_second < 1000 {
        format!("{bytes_per_second} B/s")
    } else if bytes < 999.5 * KB {
        format!("{:.0} KB/s", (bytes / KB).max(1.))
    } else if bytes < 99.95 * MB {
        format!("{:.1} MB/s", bytes / MB)
    } else {
        format!("{:.0} MB/s", bytes / MB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_older_payload_reads_without_connection_fields() {
        let status =
            NetStatus::from_payload(&json!({ "down": 5, "up": 2, "pct": 3, "online": false }))
                .expect("status");
        assert_eq!((status.down, status.up, status.pct), (5, 2, 3));
        assert!(!status.online);
        assert_eq!((status.link, status.access), (None, None));
        assert!(NetStatus::from_payload(&json!({})).expect("empty").online);
        assert_eq!(NetStatus::from_payload(&json!(null)), None);
    }

    #[test]
    fn the_connection_fields_round_trip_and_unknown_words_fall_back() {
        let status = NetStatus {
            link: Some(Link::Wifi),
            access: Some(Access::Constrained),
            bars: Some(4),
            name: Some("Home-5G".into()),
            metered: true,
            ..NetStatus::default()
        };
        let value = serde_json::to_value(&status).unwrap();
        assert_eq!(value["link"], "wifi");
        assert_eq!(value["access"], "constrained");
        assert_eq!(NetStatus::from_payload(&value), Some(status));

        let future = NetStatus::from_payload(&json!({ "link": "satellite", "access": "space" }))
            .expect("status");
        assert_eq!(future.link, Some(Link::Other));
        assert_eq!(future.access, Some(Access::None));
    }

    #[test]
    fn rates_keep_three_digits_at_most() {
        assert_eq!(rate_label(0), "0 B/s");
        assert_eq!(rate_label(999), "999 B/s");
        assert_eq!(rate_label(1000), "1 KB/s");
        assert_eq!(rate_label(840 * 1024), "840 KB/s");
        assert_eq!(rate_label(1000 * 1024), "1.0 MB/s");
        assert_eq!(rate_label(2_516_582), "2.4 MB/s");
        assert_eq!(rate_label(120 * 1024 * 1024), "120 MB/s");
    }
}
