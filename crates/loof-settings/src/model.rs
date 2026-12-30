//! State of the diagnostics page: what the window displays, without GPUI. It is fed by the
//! client's notifications ([`Notice`]) and the core restart.

use std::collections::BTreeMap;

use loof_ipc::update::{UPDATE_TOPIC, UpdateStatus};
use serde_json::Value;

use crate::client::Notice;

/// State of the core link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// No news from the core: ticket not yet read, or connection in progress.
    Connecting,
    Connected,
    /// Connection impossible or lost; the client retries.
    Disconnected(String),
}

/// The link state that the header banner shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkNotice {
    Restarting,
    Reconnecting,
    Disconnected,
}

impl LinkNotice {
    pub fn text(self) -> &'static str {
        match self {
            Self::Restarting => "Restarting the core…",
            Self::Reconnecting => "Reconnecting to the core…",
            Self::Disconnected => {
                "The core is not connected. Settings keeps retrying; changes can't be saved until then."
            }
        }
    }
}

/// Core restart requested from this window.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Restart {
    #[default]
    Idle,
    /// `gloof-core.exe` relaunched, ticket of the replacement awaited.
    Waiting,
    Failed(String),
}

/// Control RPC round trip: `settings.validate` on the received configuration, launched at each
/// snapshot. It shows that the asynchronous calls succeed, without changing anything on the core
/// side.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Rpc {
    #[default]
    NotRun,
    Pending,
    Done {
        valid: bool,
        issues: usize,
        millis: u128,
    },
    Failed(String),
}

impl Rpc {
    /// Result of a `settings.validate` (`{ valid, issues }`).
    pub fn of_validation(result: &Value, millis: u128) -> Self {
        Self::Done {
            valid: result["valid"].as_bool().unwrap_or(false),
            issues: result["issues"].as_array().map_or(0, Vec::len),
            millis,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::NotRun => "—".into(),
            Self::Pending => "settings.validate…".into(),
            Self::Done {
                valid,
                issues,
                millis,
            } => format!(
                "settings.validate: {} ({issues} issue(s), {millis} ms)",
                if *valid { "valid" } else { "invalid" }
            ),
            Self::Failed(reason) => format!("settings.validate failed — {reason}"),
        }
    }
}

/// Registry received at snapshot: number of settings, in total and per document.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Params {
    pub total: usize,
    pub by_document: BTreeMap<String, usize>,
}

impl Params {
    /// Counts the settings of the canonical registry (`loof_registry::Registry::to_json()`).
    pub fn of_registry(registry: &Value) -> Self {
        let mut params = Self::default();
        for param in registry["params"].as_array().into_iter().flatten() {
            params.total += 1;
            let document = param["document"].as_str().unwrap_or("?");
            *params.by_document.entry(document.to_owned()).or_default() += 1;
        }
        params
    }

    /// "120 (config 80, theme 40)".
    pub fn summary(&self) -> String {
        if self.by_document.is_empty() {
            return self.total.to_string();
        }
        let split: Vec<String> = self
            .by_document
            .iter()
            .map(|(document, count)| format!("{document} {count}"))
            .collect();
        format!("{} ({})", self.total, split.join(", "))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub link: Link,
    pub restart: Restart,
    pub rpc: Rpc,
    /// Core version, of the ticket.
    pub core_version: Option<String>,
    /// Which build and installation the core is, from the ticket.
    pub build: loof_ipc::settings::BuildInfo,
    pub core_pid: Option<u32>,
    /// Last snapshot received, kept when the link is lost until the next one.
    pub params: Option<Params>,
    pub revision: Option<String>,
    /// The latest update status the core gave, by a call or on the `update` topic; kept when the
    /// link is lost, until the next one.
    pub update: Option<UpdateStatus>,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            link: Link::Connecting,
            restart: Restart::Idle,
            rpc: Rpc::NotRun,
            core_version: None,
            build: Default::default(),
            core_pid: None,
            params: None,
            revision: None,
            update: None,
        }
    }
}

impl Model {
    pub fn apply(&mut self, notice: &Notice) {
        match notice {
            Notice::Connecting => self.link = Link::Connecting,
            Notice::Connected(ticket) => {
                self.link = Link::Connected;
                self.core_pid = Some(ticket.core_pid);
                self.core_version = Some(ticket.app_version.clone());
                self.build = ticket.build.clone();
                // The replacement core is joined: the restart is complete.
                if self.restart == Restart::Waiting {
                    self.restart = Restart::Idle;
                }
            }
            Notice::Snapshot(snapshot) => {
                self.params = Some(Params::of_registry(&snapshot.registry));
                self.revision = Some(snapshot.revision.clone());
            }
            Notice::Event { topic, payload, .. } if topic == UPDATE_TOPIC => {
                // The payload is the whole status; one that cannot be read leaves the last one.
                if let Ok(status) = serde_json::from_value(payload.clone()) {
                    self.update = Some(status);
                }
            }
            Notice::Event { .. } => {}
            Notice::Disconnected(reason) => self.link = Link::Disconnected(reason.clone()),
        }
    }

    /// Keeps the status a call of `settings.update.*` answered with.
    pub fn adopt_update(&mut self, result: &Value) -> Result<(), serde_json::Error> {
        self.update = Some(serde_json::from_value(result.clone())?);
        Ok(())
    }

    /// Label of the connection state, the restart in progress taking precedence.
    pub fn connection_label(&self) -> String {
        if self.restart == Restart::Waiting {
            return "Restarting the core…".into();
        }
        match &self.link {
            Link::Connecting => "Connecting…".into(),
            Link::Connected => "Connected".into(),
            Link::Disconnected(reason) => format!("Disconnected — {reason}"),
        }
    }

    /// What the header banner says about the link: nothing when the core is
    /// connected, nor during the very first connection; the detail stays in the diagnostics.
    pub fn link_notice(&self) -> Option<LinkNotice> {
        if self.restart == Restart::Waiting {
            return Some(LinkNotice::Restarting);
        }
        match &self.link {
            Link::Connected => None,
            // A connection already established that is being redone.
            Link::Connecting if self.core_pid.is_some() => Some(LinkNotice::Reconnecting),
            Link::Connecting => None,
            Link::Disconnected(_) => Some(LinkNotice::Disconnected),
        }
    }

    /// The restart is offered only when connected, and not already in progress.
    pub fn can_restart(&self) -> bool {
        self.link == Link::Connected && self.restart != Restart::Waiting
    }
}

#[cfg(test)]
mod tests {
    use loof_ipc::settings::ConnectionTicket;
    use serde_json::json;

    use super::*;
    use crate::client::Snapshot;

    fn ticket(core_pid: u32, version: &str) -> ConnectionTicket {
        ConnectionTicket::new(
            4000,
            "0123456789abcdef0123456789abcdef",
            core_pid,
            version.into(),
        )
    }

    fn snapshot(revision: &str, registry: Value) -> Notice {
        Notice::Snapshot(Box::new(Snapshot {
            revision: revision.into(),
            config: json!({}),
            registry,
            appearance: json!({}),
            monitors: json!([]),
            effects: json!({}),
            modules: json!({}),
            config_load: Default::default(),
        }))
    }

    #[test]
    fn counts_the_registry_parameters_by_document() {
        let params = Params::of_registry(&json!({"params": [
            {"id": "a", "document": "config"},
            {"id": "b", "document": "config"},
            {"id": "c", "document": "theme"},
            {"id": "d"},
        ]}));
        assert_eq!(params.total, 4);
        assert_eq!(params.summary(), "4 (? 1, config 2, theme 1)");
        assert_eq!(Params::of_registry(&json!({})).summary(), "0");
        assert_eq!(Params::of_registry(&json!({"params": "x"})).total, 0);
    }

    #[test]
    fn a_session_goes_from_connecting_to_a_snapshot() {
        let mut model = Model::default();
        assert_eq!(model.connection_label(), "Connecting…");
        assert!(!model.can_restart());

        model.apply(&Notice::Connecting);
        model.apply(&Notice::Connected(ticket(42, "0.1.0-dev")));
        assert_eq!(model.connection_label(), "Connected");
        assert_eq!(model.core_pid, Some(42));
        assert_eq!(model.core_version.as_deref(), Some("0.1.0-dev"));
        assert!(model.can_restart());

        model.apply(&snapshot(
            "rev-1",
            json!({"params": [{"document": "config"}, {"document": "theme"}]}),
        ));
        assert_eq!(model.revision.as_deref(), Some("rev-1"));
        assert_eq!(model.params.as_ref().unwrap().total, 2);
    }

    #[test]
    fn the_connection_brings_the_build_of_the_core() {
        use loof_ipc::settings::{BuildInfo, Provenance};
        let mut model = Model::default();
        assert_eq!(model.build.provenance, Provenance::Unknown);
        let build = BuildInfo {
            provenance: Provenance::Daily,
            commit: "1a2b3c4d".into(),
            ..Default::default()
        };
        model.apply(&Notice::Connected(
            ticket(42, "0.1.0-dev").with_build(build.clone()),
        ));
        assert_eq!(model.build, build);
        // Kept when the link is lost, until the next connection.
        model.apply(&Notice::Disconnected("gone".into()));
        assert_eq!(model.build, build);
    }

    #[test]
    fn the_banner_speaks_only_when_the_link_is_not_good() {
        let mut model = Model::default();
        // The first connection shows nothing.
        assert_eq!(model.link_notice(), None);
        model.apply(&Notice::Connected(ticket(1, "a")));
        assert_eq!(model.link_notice(), None);
        model.apply(&Notice::Disconnected("ticket missing: os error 3".into()));
        assert_eq!(model.link_notice(), Some(LinkNotice::Disconnected));
        model.apply(&Notice::Connecting);
        assert_eq!(model.link_notice(), Some(LinkNotice::Reconnecting));
        model.restart = Restart::Waiting;
        assert_eq!(model.link_notice(), Some(LinkNotice::Restarting));
        // Without a joined core, a failure is also stated.
        let mut fresh = Model::default();
        fresh.apply(&Notice::Disconnected("no ticket".into()));
        assert_eq!(fresh.link_notice(), Some(LinkNotice::Disconnected));
    }

    #[test]
    fn a_lost_link_keeps_the_last_snapshot_until_the_next_one() {
        let mut model = Model::default();
        model.apply(&Notice::Connected(ticket(1, "a")));
        model.apply(&snapshot("rev-1", json!({"params": []})));
        model.apply(&Notice::Disconnected("closed by the core".into()));
        assert_eq!(
            model.connection_label(),
            "Disconnected — closed by the core"
        );
        assert_eq!(model.revision.as_deref(), Some("rev-1"));
        assert!(!model.can_restart());

        model.apply(&Notice::Connected(ticket(2, "a")));
        model.apply(&snapshot("rev-2", json!({"params": []})));
        assert_eq!(model.revision.as_deref(), Some("rev-2"));
        assert_eq!(model.core_pid, Some(2));
    }

    #[test]
    fn a_restart_ends_when_the_replacement_core_is_reached() {
        let mut model = Model::default();
        model.apply(&Notice::Connected(ticket(1, "a")));
        model.restart = Restart::Waiting;
        assert_eq!(model.connection_label(), "Restarting the core…");
        assert!(!model.can_restart());

        model.apply(&Notice::Disconnected("closed by the core".into()));
        assert_eq!(model.connection_label(), "Restarting the core…");
        model.apply(&Notice::Connected(ticket(2, "a")));
        assert_eq!(model.restart, Restart::Idle);
        assert_eq!(model.connection_label(), "Connected");
    }

    #[test]
    fn the_rpc_probe_reports_the_validation_the_core_returned() {
        let done = Rpc::of_validation(&json!({"valid": true, "issues": []}), 12);
        assert_eq!(done.label(), "settings.validate: valid (0 issue(s), 12 ms)");
        let invalid = Rpc::of_validation(&json!({"valid": false, "issues": [{}, {}]}), 3);
        assert_eq!(
            invalid.label(),
            "settings.validate: invalid (2 issue(s), 3 ms)"
        );
        assert_eq!(Rpc::NotRun.label(), "—");
        assert_eq!(Rpc::Pending.label(), "settings.validate…");
        assert_eq!(
            Rpc::Failed("Core disconnected".into()).label(),
            "settings.validate failed — Core disconnected"
        );
    }

    #[test]
    fn the_update_topic_replaces_the_status_and_an_unreadable_payload_keeps_it() {
        let status = |version: &str, percent: u8| {
            json!({
                "current_version": version,
                "phase": { "kind": "downloading", "percent": percent },
                "available": {
                    "version": "0.1.0-alpha.9",
                    "size_bytes": 42,
                    "rollbacks": 0,
                    "needs_explicit_choice": false
                }
            })
        };
        let event = |payload: Value| Notice::Event {
            topic: UPDATE_TOPIC.into(),
            seq: 1,
            payload,
        };
        let mut model = Model::default();
        assert_eq!(model.update, None);
        model.apply(&event(status("0.1.0-alpha.8", 40)));
        let first = model.update.clone().expect("the status was read");
        assert_eq!(first.current_version, "0.1.0-alpha.8");
        assert_eq!(
            first.phase,
            loof_ipc::update::Phase::Downloading { percent: 40 }
        );
        assert_eq!(first.available.as_ref().unwrap().notes_markdown, "");

        model.apply(&event(status("0.1.0-alpha.8", 80)));
        assert_ne!(model.update, Some(first.clone()));
        let second = model.update.clone().unwrap();
        model.apply(&event(json!({ "phase": "garbled" })));
        assert_eq!(model.update, Some(second));
        // A lost link keeps it, and a call result replaces it like an event does.
        model.apply(&Notice::Disconnected("closed by the core".into()));
        assert!(model.update.is_some());
        assert!(model.adopt_update(&status("0.1.0-alpha.8", 100)).is_ok());
        assert!(model.adopt_update(&json!({})).is_err());
        assert_eq!(
            model.update.unwrap().phase,
            loof_ipc::update::Phase::Downloading { percent: 100 }
        );
    }

    #[test]
    fn events_do_not_change_the_page() {
        let mut model = Model::default();
        let before = model.clone();
        model.apply(&Notice::Event {
            topic: "cpu".into(),
            seq: 1,
            payload: json!({}),
        });
        assert_eq!(model, before);
    }
}
