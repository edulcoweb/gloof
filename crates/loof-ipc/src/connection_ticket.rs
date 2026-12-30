//! Connection ticket of Settings: a file written by the core in the profile's local folder,
//! read and validated by the Settings application to open its WebSocket connection. A single
//! definition: the core writes it, every Settings reads it, and the
//! validation is that of the current protocol.

use serde::{Deserialize, Serialize};

use crate::PROTOCOL_VERSION;

/// Version of the ticket file format (distinct from [`PROTOCOL_VERSION`]).
pub const TICKET_VERSION: u32 = 1;

/// Name of the ticket file, in the profile's local folder.
pub const TICKET_FILE_NAME: &str = "settings-connection.json";

/// Length of the bearer token: 128 bits in lowercase hexadecimal.
const TOKEN_LEN: usize = 32;

/// Where the running gloof comes from: the same machine can run the public release, the
/// developer's daily installation and a development build on the same profile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    /// The public Velopack release, `%LOCALAPPDATA%\gloof\current`.
    Public,
    /// The developer's daily installation.
    Daily,
    /// A build run from a `target\` directory (`dev-run.ps1`).
    Development,
    /// The core did not say (a core older than this field), or said a provenance this build does
    /// not know (a newer core on the same profile): never a reason to refuse the whole ticket.
    /// Last, as `#[serde(other)]` requires.
    #[default]
    #[serde(other)]
    Unknown,
}

/// What the core knows of its own build and installation, given to Settings once: Settings never
/// reads the disk to find out which gloof it talks to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct BuildInfo {
    #[serde(default)]
    pub provenance: Provenance,
    /// The commit of the build, as `LOOF_BUILD_PROVENANCE` recorded it (`dev-run.ps1`,
    /// `package.ps1`); empty when not recorded (a plain `cargo build`).
    #[serde(default)]
    pub commit: String,
    /// The working tree had uncommitted changes when the build was made.
    #[serde(default)]
    pub dirty: bool,
    /// The day the build was made, `YYYY-MM-DD` (UTC); empty when unknown.
    #[serde(default)]
    pub built: String,
    /// The full path of the running core executable.
    #[serde(default)]
    pub exe: String,
    /// The profile name; empty for the default profile.
    #[serde(default)]
    pub profile: String,
}

/// Core endpoint that Settings must reach: local WebSocket port, bearer token reserved for
/// Settings alone, identity of the core that published the ticket.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ConnectionTicket {
    pub version: u32,
    pub protocol: u32,
    pub port: u16,
    pub token: String,
    pub core_pid: u32,
    #[serde(default)]
    pub app_version: String,
    /// Which build and installation this core is.
    #[serde(default)]
    pub build: BuildInfo,
}

impl ConnectionTicket {
    /// Ticket of the current core: format version and protocol of this build.
    pub fn new(port: u16, token: &str, core_pid: u32, app_version: String) -> Self {
        Self {
            version: TICKET_VERSION,
            protocol: PROTOCOL_VERSION,
            port,
            token: token.to_owned(),
            core_pid,
            app_version,
            build: BuildInfo::default(),
        }
    }

    /// The ticket with what the core knows of its build and installation.
    #[must_use]
    pub fn with_build(mut self, build: BuildInfo) -> Self {
        self.build = build;
        self
    }

    /// Reads then validates the content of a ticket file.
    pub fn parse(body: &str) -> Result<Self, String> {
        let ticket: Self = serde_json::from_str(body)
            .map_err(|error| format!("core connection ticket is invalid: {error}"))?;
        ticket.validate()?;
        Ok(ticket)
    }

    /// Refuses a ticket of another format, of another protocol or with an unusable endpoint.
    pub fn validate(&self) -> Result<(), String> {
        if self.version != TICKET_VERSION {
            return Err(format!(
                "unsupported connection ticket version: {}",
                self.version
            ));
        }
        if self.protocol != PROTOCOL_VERSION {
            return Err(format!(
                "protocol mismatch: core={}, settings={}",
                self.protocol, PROTOCOL_VERSION
            ));
        }
        if self.port == 0 || self.core_pid == 0 {
            return Err("connection ticket has an invalid native endpoint".into());
        }
        if self.token.len() != TOKEN_LEN
            || !self
                .token
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
            return Err("connection ticket bearer is malformed".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    fn valid() -> ConnectionTicket {
        ConnectionTicket::new(43123, TOKEN, 42, "0.1.0-b1.9".into())
    }

    #[test]
    fn a_ticket_written_by_the_core_is_read_back_and_validated() {
        let body = serde_json::to_string(&valid()).unwrap();
        assert_eq!(ConnectionTicket::parse(&body).unwrap(), valid());
    }

    #[test]
    fn the_ticket_keeps_the_json_shape_the_settings_renderer_reads() {
        let json: serde_json::Value = serde_json::to_value(valid()).unwrap();
        assert_eq!(json["version"], 1);
        assert_eq!(json["protocol"], PROTOCOL_VERSION);
        assert_eq!(json["port"], 43123);
        assert_eq!(json["token"], TOKEN);
        assert_eq!(json["core_pid"], 42);
        assert_eq!(json["app_version"], "0.1.0-b1.9");
    }

    #[test]
    fn a_ticket_without_app_version_still_parses() {
        let body = format!(
            r#"{{"version":1,"protocol":{PROTOCOL_VERSION},"port":7,"token":"{TOKEN}","core_pid":9}}"#
        );
        assert_eq!(ConnectionTicket::parse(&body).unwrap().app_version, "");
    }

    fn built() -> BuildInfo {
        BuildInfo {
            provenance: Provenance::Daily,
            commit: "1a2b3c4d".into(),
            dirty: true,
            built: "2026-10-20".into(),
            exe: r"C:\Users\alex\AppData\Local\gloof-daily\bin\gloof-core.exe".into(),
            profile: "work".into(),
        }
    }

    #[test]
    fn the_build_travels_in_the_ticket_in_snake_case() {
        let ticket = valid().with_build(built());
        let json: serde_json::Value = serde_json::to_value(&ticket).unwrap();
        assert_eq!(json["build"]["provenance"], "daily");
        assert_eq!(json["build"]["commit"], "1a2b3c4d");
        assert_eq!(json["build"]["dirty"], true);
        assert_eq!(json["build"]["built"], "2026-10-20");
        let body = serde_json::to_string(&ticket).unwrap();
        assert_eq!(ConnectionTicket::parse(&body).unwrap().build, built());
    }

    #[test]
    fn a_ticket_from_a_core_without_build_info_says_unknown() {
        let body = format!(
            r#"{{"version":1,"protocol":{PROTOCOL_VERSION},"port":7,"token":"{TOKEN}","core_pid":9,"app_version":"0.1.0-alpha.5"}}"#
        );
        let ticket = ConnectionTicket::parse(&body).unwrap();
        assert_eq!(ticket.build, BuildInfo::default());
        assert_eq!(ticket.build.provenance, Provenance::Unknown);
        // A partial build object still parses: each field has its default.
        let body = format!(
            r#"{{"version":1,"protocol":{PROTOCOL_VERSION},"port":7,"token":"{TOKEN}","core_pid":9,"build":{{"provenance":"public"}}}}"#
        );
        let ticket = ConnectionTicket::parse(&body).unwrap();
        assert_eq!(ticket.build.provenance, Provenance::Public);
        assert_eq!(ticket.build.commit, "");
    }

    #[test]
    fn a_provenance_this_build_does_not_know_is_unknown_not_a_refusal() {
        // A newer core on the same profile, read by an older Settings.
        let body = format!(
            r#"{{"version":1,"protocol":{PROTOCOL_VERSION},"port":7,"token":"{TOKEN}","core_pid":9,"build":{{"provenance":"nightly","commit":"1a2b3c4d"}}}}"#
        );
        let ticket = ConnectionTicket::parse(&body).unwrap();
        assert_eq!(ticket.build.provenance, Provenance::Unknown);
        assert_eq!(ticket.build.commit, "1a2b3c4d");
    }

    #[test]
    fn dedicated_ticket_is_strictly_validated() {
        assert!(valid().validate().is_ok());
        let tweak = |change: &dyn Fn(&mut ConnectionTicket)| {
            let mut ticket = valid();
            change(&mut ticket);
            ticket.validate().unwrap_err()
        };
        assert!(tweak(&|t| t.token = "not-a-capability".into()).contains("bearer"));
        assert!(tweak(&|t| t.token = TOKEN.to_uppercase()).contains("bearer"));
        assert!(tweak(&|t| t.token = TOKEN[1..].into()).contains("bearer"));
        assert!(tweak(&|t| t.version = 2).contains("version"));
        assert!(tweak(&|t| t.protocol = PROTOCOL_VERSION + 1).contains("protocol mismatch"));
        assert!(tweak(&|t| t.port = 0).contains("endpoint"));
        assert!(tweak(&|t| t.core_pid = 0).contains("endpoint"));
    }

    #[test]
    fn garbage_is_not_a_ticket() {
        assert!(ConnectionTicket::parse("").is_err());
        assert!(ConnectionTicket::parse("{}").is_err());
        assert!(ConnectionTicket::parse("[1,2]").is_err());
    }
}
