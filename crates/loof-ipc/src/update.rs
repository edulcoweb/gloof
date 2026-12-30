//! IPC vocabulary of the in-app update: Settings shows the version,
//! the update on offer, the recent transactions and the options, and asks; the core checks and
//! executes.
//!
//! Every method answers with the whole [`UpdateStatus`] (the followed [`Channel`] and the
//! *Check automatically* option included), and the core pushes it again on [`UPDATE_TOPIC`]
//! whenever it changes (check done, download progress, failure, restart, option changed). The event
//! reaches the Settings connection without a subscription, like `open_settings`.

use serde::{Deserialize, Serialize};

/// Settings-to-core command methods.
pub mod method {
    /// `{}` gives [`UpdateStatus`](super::UpdateStatus). Never touches the feed.
    pub const STATUS: &str = "settings.update.status";
    /// `{}` starts a check of the feed and gives the status in [`Phase::Checking`](super::Phase);
    /// the result follows on the topic.
    pub const CHECK: &str = "settings.update.check";
    /// [`ApplyRequest`](super::ApplyRequest) starts *Update and restart*: N−1 set aside, N
    /// downloaded and checked (progress on the topic), then the guardian takes over and the
    /// session stops. Gives the status in [`Phase::Downloading`](super::Phase).
    pub const APPLY: &str = "settings.update.apply";
    /// [`DismissRequest`](super::DismissRequest): the user has seen the outcome of that
    /// transaction; its banner no longer shows.
    pub const DISMISS: &str = "settings.update.dismiss";
    /// [`SetChannelRequest`](super::SetChannelRequest): the core follows that channel
    /// from now on (`update\channel.json`), forgets the offer of the previous one and checks the
    /// new one, answering in [`Phase::Checking`](super::Phase). Only a strictly newer release is
    /// ever offered: towards a more stable channel, gloof stays on its version until that channel
    /// has a newer one ([`UpdateStatus::channel_latest`](super::UpdateStatus)). Refused while
    /// blocked, busy, during an open transaction, or on a test channel.
    pub const SET_CHANNEL: &str = "settings.update.set_channel";
    /// [`SetAutoCheckRequest`](super::SetAutoCheckRequest): whether the core checks the
    /// feed on its own (`update\auto_check.json`, on by default). Off, nothing checks but the
    /// user's *Check for updates*. Refused while blocked.
    pub const SET_AUTO_CHECK: &str = "settings.update.set_auto_check";
    /// Bar only. [`OfferDismiss`](super::OfferDismiss): hides the Bar's update element
    /// until a more recent version is on offer. Settings keeps showing the update. Gives `{}`.
    pub const OFFER_DISMISS: &str = "update.offer.dismiss";
    /// Bar only. [`ThemesDismiss`](super::ThemesDismiss): hides the Bar's update element
    /// for the Theme updates it showed, until a Theme has a version it did not show. Settings keeps
    /// showing them. Gives `{}`.
    pub const THEMES_DISMISS: &str = "update.offer.dismiss_themes";
}

/// Topic of the pushed [`UpdateStatus`].
pub const UPDATE_TOPIC: &str = "update";

/// Topic of the [`OfferEvent`] the core pushes to the first Status bar of the primary monitor, and
/// to no other surface, without a subscription. It is sent at the bar's handshake and
/// whenever the offer changes.
pub const OFFER_TOPIC: &str = "update_offer";

/// Lines of `guardian.log` carried by [`LastUpdate::log_tail`] at most.
pub const LOG_TAIL_LINES: usize = 20;

/// Transactions carried by [`UpdateStatus::history`] at most, the most recent first.
pub const HISTORY_LEN: usize = 20;

/// The one way gloof writes a download size, in Settings and in the Bar: binary megabytes
/// written "MB" with one decimal, as the Windows Explorer does ("42.3 MB").
pub fn size_label(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
}

/// A public release channel. One line of versions for all of them: a version names one
/// package, listed in the feed of one channel or more (a promotion copies its entry, unchanged).
/// `alpha` was retired with the first beta (owner decision, 2026-10-26): `beta` alone until the
/// first stable release, then both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Beta,
    Stable,
}

impl Channel {
    /// From the least stable to the most stable.
    pub const ALL: [Self; 2] = [Self::Beta, Self::Stable];

    /// The channel's name in the feed (`releases.<name>.json`) and on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Beta => "beta",
            Self::Stable => "stable",
        }
    }

    /// The public channel of that exact name; `None` for a test channel such as `b1`.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|channel| channel.as_str() == name)
    }

    /// Stability rank: `beta` 0 < `stable` 1.
    pub fn rank(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetChannelRequest {
    pub channel: Channel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetAutoCheckRequest {
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

/// Everything Settings shows about updates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStatus {
    /// The installed release (`current\sq.version`), or `<crate version>-dev` outside an install.
    pub current_version: String,
    /// Why this core does not update, for the user: development build, candidate session, profile,
    /// no update source. `None` when it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
    pub phase: Phase,
    /// The release the feed offers, from the last check; `None` when up to date or never checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<Available>,
    /// When the last check ended, successful or not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_unix_ms: Option<u64>,
    /// The recent transactions of this install, open or closed, the most recent first, at most
    /// [`HISTORY_LEN`]. The first one is the last transaction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<LastUpdate>,
    /// The channel this installation follows: the user's choice (`update\channel.json`), else the
    /// one inscribed in the installed package. `None` outside an installation or on a test channel
    /// (the disposable identity's `b1`): the channel cannot be chosen then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<Channel>,
    /// The latest release of the followed channel when it is not newer than the installed one,
    /// from the last check: equal, gloof is up to date; older, gloof stays on its version until
    /// the channel has a newer one. `None` when a release is on offer, the channel has none yet,
    /// or nothing was checked since the channel was chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_latest: Option<String>,
    /// The public channels whose manifest held no release at the last check, the followed one
    /// included: Settings keeps listing *Stable* before the first stable release, with
    /// "No release yet". A channel whose manifest could not be read is in neither state and is
    /// not listed here. Empty before the first check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub empty_channels: Vec<Channel>,
    /// *Check automatically* (`update\auto_check.json`): the core checks the feed on its own,
    /// a few minutes after the start and then every few hours. On by default.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub auto_check: bool,
    /// The release notes of the installed release (Markdown), from its package manifest
    /// (`current\sq.version`); empty outside an installation or when the package has none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub installed_notes_markdown: String,
}

/// What the core is doing about updates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Checking,
    /// N being downloaded, `percent` from 0 to 100.
    Downloading {
        percent: u8,
    },
    /// N downloaded: checks, then the hand-over to the guardian.
    Preparing,
    /// The guardian took over: the session stops, gloof comes back on N.
    Restarting,
    /// The last check or update failed; nothing was changed. `message` is the cause, short, for
    /// the user.
    Failed {
        message: String,
        /// What failed; an update when absent.
        #[serde(default)]
        attempt: Attempt,
    },
}

/// What a [`Phase::Failed`] tried.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Attempt {
    /// A check of the feed (the user's: an autonomous check that fails only logs).
    Check,
    /// *Update and restart*: the download, the verification or the hand-over.
    #[default]
    Update,
}

/// A release on offer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Available {
    pub version: String,
    /// Release notes as the feed gives them (Markdown), possibly empty.
    #[serde(default)]
    pub notes_markdown: String,
    pub size_bytes: u64,
    /// Automatic rollbacks of this version so far.
    pub rollbacks: u32,
    /// Two rollbacks or more: only the explicit choice
    /// ([`ApplyRequest::accept_unproven`]) applies it.
    pub needs_explicit_choice: bool,
    /// Signed by another publisher than the installed release: the guardian would refuse it, so the
    /// core never applies it and the user downloads its setup once.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual_download: bool,
}

/// How a transaction ended, or that it is still running.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LastState {
    Committed,
    /// N failed its probation: N−1 was re-applied with its data.
    RolledBack,
    /// Stopped before the swap: N−1 was never touched.
    Aborted,
    /// Not closed yet (the guardian is still driving it).
    InProgress,
}

/// One update transaction of the install, as Settings shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastUpdate {
    pub transaction_id: String,
    pub state: LastState,
    pub source_version: String,
    pub target_version: String,
    /// Why it left its normal path, as the guardian recorded it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Applied by explicit choice, without waiting for the health proof.
    #[serde(default)]
    pub unproven: bool,
    pub updated_unix_ms: u64,
    /// The user dismissed its outcome ([`method::DISMISS`]).
    #[serde(default)]
    pub acknowledged: bool,
    /// The last [`LOG_TAIL_LINES`] lines of the guardian's log, for the diagnostic of a rollback
    /// or an abort; empty for a commit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log_tail: Vec<String>,
    /// A repair of the installed version (`settings.system.repair.start`), not an update:
    /// its source and target are the same version.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repair: bool,
}

impl LastUpdate {
    /// Whether Settings shows the banner of an automatic rollback or abort.
    pub fn wants_banner(&self) -> bool {
        matches!(self.state, LastState::RolledBack | LastState::Aborted) && !self.acknowledged
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyRequest {
    /// The version of [`Available::version`]; the core refuses any other.
    pub version: String,
    /// The explicit choice after two rollbacks: commit N as soon as it runs.
    #[serde(default)]
    pub accept_unproven: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DismissRequest {
    pub transaction_id: String,
}

impl UpdateStatus {
    /// The last transaction of this install, open or closed.
    pub fn last(&self) -> Option<&LastUpdate> {
        self.history.first()
    }

    /// The release Settings signals with its dot, and the Bar with its call: on offer,
    /// applicable on its own (not rolled back twice), on a core that can update, and no
    /// preparation under way. A check under way keeps the previous offer.
    pub fn signalled(&self) -> Option<&Available> {
        let preparing = matches!(
            self.phase,
            Phase::Downloading { .. } | Phase::Preparing | Phase::Restarting
        );
        self.available.as_ref().filter(|available| {
            self.blocked.is_none() && !preparing && !available.needs_explicit_choice
        })
    }

    /// What the Bar shows: the signalled release with its call, unless the user hid
    /// that very version there; or, whatever was hidden, the download and the preparation under
    /// way, so that nobody quits gloof thinking nothing happens. Nothing while gloof restarts.
    pub fn bar_offer(&self, dismissed_version: Option<&str>) -> Option<UpdateOffer> {
        if self.blocked.is_some() {
            return None;
        }
        let available = self.available.as_ref()?;
        let state = match &self.phase {
            Phase::Downloading { percent } => OfferState::Downloading { percent: *percent },
            Phase::Preparing => OfferState::Preparing,
            Phase::Restarting => return None,
            phase => {
                let signalled = self
                    .signalled()
                    .filter(|available| dismissed_version != Some(available.version.as_str()));
                signalled?;
                match phase {
                    Phase::Failed {
                        attempt: Attempt::Update,
                        ..
                    } => OfferState::Failed,
                    _ if available.rollbacks > 0 => OfferState::RolledBack,
                    _ => OfferState::Available,
                }
            }
        };
        Some(UpdateOffer {
            version: available.version.clone(),
            size_bytes: available.size_bytes,
            state,
        })
    }
}

/// The update the Bar's element shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateOffer {
    pub version: String,
    pub size_bytes: u64,
    /// Where that update stands; [`OfferState::Available`] when absent.
    #[serde(default)]
    pub state: OfferState,
}

/// Where the update the Bar shows stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OfferState {
    /// On offer.
    #[default]
    Available,
    /// The last *Update and restart* failed; nothing changed, it is offered again.
    Failed,
    /// It rolled back once; it is offered again.
    RolledBack,
    /// Being downloaded (the user started it): no call, the progress.
    Downloading { percent: u8 },
    /// Downloaded, being checked before the restart: no call.
    Preparing,
}

impl OfferState {
    /// The element calls (its dot): something waits for the user, rather than runs.
    pub fn calls(self) -> bool {
        !matches!(self, Self::Downloading { .. } | Self::Preparing)
    }
}

/// A shipped Theme or layer whose new version waits for an answer in Settings › Updates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeWaiting {
    pub id: String,
    pub name: String,
    /// The version gloof ships now.
    pub version: String,
}

/// Payload of [`OFFER_TOPIC`]: the update of gloof (`offer`, `null` without one) and the Theme
/// updates (`themes`, absent without one) the Bar's element shows. It shows nothing when both are
/// empty; a version of gloof comes first, with its orchid dot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferEvent {
    pub offer: Option<UpdateOffer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub themes: Vec<ThemeWaiting>,
}

impl OfferEvent {
    /// An update of gloof alone, or nothing.
    pub fn gloof(offer: Option<UpdateOffer>) -> Self {
        Self {
            offer,
            themes: Vec::new(),
        }
    }

    /// Whether the Bar's element shows anything.
    pub fn shows(&self) -> bool {
        self.offer.is_some() || !self.themes.is_empty()
    }
}

/// Params of [`method::THEMES_DISMISS`]: the Theme updates the element showed. The core hides
/// those still waiting and ignores the others.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemesDismiss {
    pub themes: Vec<ThemeWaiting>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferDismiss {
    /// The version the element showed; the core ignores a stale one.
    pub version: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn idle() -> UpdateStatus {
        UpdateStatus {
            current_version: "0.1.0-alpha.8".into(),
            blocked: None,
            phase: Phase::Idle,
            available: None,
            checked_unix_ms: Some(1),
            history: Vec::new(),
            channel: None,
            channel_latest: None,
            empty_channels: Vec::new(),
            auto_check: true,
            installed_notes_markdown: String::new(),
        }
    }

    fn release(rollbacks: u32) -> Available {
        Available {
            version: "0.1.0-alpha.9".into(),
            notes_markdown: String::new(),
            size_bytes: 42,
            rollbacks,
            needs_explicit_choice: rollbacks >= 2,
            manual_download: false,
        }
    }

    #[test]
    fn a_manual_download_is_signalled_and_only_written_when_true() {
        let automatic = serde_json::to_value(release(0)).unwrap();
        assert!(automatic.get("manual_download").is_none());
        let manual = Available {
            manual_download: true,
            ..release(0)
        };
        let value = serde_json::to_value(&manual).unwrap();
        assert_eq!(value["manual_download"], true);
        let status = UpdateStatus {
            available: Some(manual),
            ..idle()
        };
        assert!(status.signalled().is_some());
        assert_eq!(status.bar_offer(None).unwrap().state, OfferState::Available);
    }

    #[test]
    fn the_status_reads_as_settings_expects_it() {
        let status = UpdateStatus {
            phase: Phase::Downloading { percent: 40 },
            available: Some(Available {
                notes_markdown: "- Faster Dock".into(),
                ..release(0)
            }),
            ..idle()
        };
        let value = serde_json::to_value(&status).unwrap();
        assert_eq!(
            value["phase"],
            json!({ "kind": "downloading", "percent": 40 })
        );
        assert!(value.get("blocked").is_none());
        // The defaults are not written: on by default, nothing installed to tell, no history.
        for absent in [
            "auto_check",
            "installed_notes_markdown",
            "history",
            "channel",
            "channel_latest",
            "empty_channels",
        ] {
            assert!(value.get(absent).is_none(), "{absent}");
        }
        assert_eq!(
            serde_json::from_value::<UpdateStatus>(value).unwrap(),
            status
        );
        let bare: UpdateStatus = serde_json::from_value(json!({
            "current_version": "0.1.0-dev",
            "phase": { "kind": "idle" }
        }))
        .unwrap();
        assert_eq!(bare.phase, Phase::Idle);
        assert!(bare.available.is_none() && bare.last().is_none());
        assert!(bare.auto_check, "on unless the core says otherwise");
        assert_eq!((bare.channel, bare.channel_latest), (None, None));
    }

    #[test]
    fn the_channel_and_the_options_are_fields_of_the_status() {
        let status = UpdateStatus {
            current_version: "0.4.2".into(),
            checked_unix_ms: Some(7),
            channel: Some(Channel::Stable),
            channel_latest: Some("0.4.0".into()),
            auto_check: false,
            installed_notes_markdown: "- Notes".into(),
            ..idle()
        };
        let value = serde_json::to_value(&status).unwrap();
        assert_eq!(value["channel"], "stable");
        assert_eq!(value["channel_latest"], "0.4.0");
        assert_eq!(value["auto_check"], false);
        assert_eq!(value["installed_notes_markdown"], "- Notes");
        assert_eq!(
            serde_json::from_value::<UpdateStatus>(value).unwrap(),
            status
        );
        let request: SetAutoCheckRequest =
            serde_json::from_value(json!({ "enabled": false })).unwrap();
        assert!(!request.enabled);
        assert!(serde_json::from_value::<SetAutoCheckRequest>(json!({})).is_err());
    }

    #[test]
    fn a_failure_says_what_it_tried_an_update_by_default() {
        let check = Phase::Failed {
            message: "gloof.app didn't answer".into(),
            attempt: Attempt::Check,
        };
        assert_eq!(
            serde_json::to_value(&check).unwrap(),
            json!({ "kind": "failed", "message": "gloof.app didn't answer", "attempt": "check" })
        );
        let old: Phase =
            serde_json::from_value(json!({ "kind": "failed", "message": "x" })).unwrap();
        assert_eq!(
            old,
            Phase::Failed {
                message: "x".into(),
                attempt: Attempt::Update
            }
        );
    }

    #[test]
    fn the_history_is_the_most_recent_first() {
        let entry = |id: &str| LastUpdate {
            transaction_id: id.into(),
            state: LastState::Committed,
            source_version: "a".into(),
            target_version: "b".into(),
            reason: None,
            unproven: false,
            updated_unix_ms: 0,
            acknowledged: false,
            log_tail: vec![],
            repair: false,
        };
        let status = UpdateStatus {
            history: vec![entry("new"), entry("old")],
            ..idle()
        };
        assert_eq!(status.last().unwrap().transaction_id, "new");
        let value = serde_json::to_value(&status).unwrap();
        assert_eq!(value["history"][1]["transaction_id"], "old");
    }

    #[test]
    fn one_size_format_binary_megabytes_with_one_decimal() {
        assert_eq!(size_label(44_400_000), "42.3 MB");
        assert_eq!(size_label(0), "0.0 MB");
        assert_eq!(size_label(1024 * 1024), "1.0 MB");
        assert_eq!(size_label(1_100_000), "1.0 MB");
        assert_eq!(size_label(1_150_000), "1.1 MB");
    }

    #[test]
    fn the_bar_offers_what_settings_signals_unless_hidden() {
        let mut status = UpdateStatus {
            available: Some(release(0)),
            ..idle()
        };
        let offer = |state| UpdateOffer {
            version: "0.1.0-alpha.9".into(),
            size_bytes: 42,
            state,
        };
        let available = offer(OfferState::Available);
        assert_eq!(status.bar_offer(None), Some(available.clone()));
        assert_eq!(status.bar_offer(Some("0.1.0-alpha.7")), Some(available));
        // Hidden in the Bar: Settings still signals it.
        assert_eq!(status.bar_offer(Some("0.1.0-alpha.9")), None);
        assert!(status.signalled().is_some());
        // A check under way keeps the offer; so does a failed check, which is not the Bar's.
        status.phase = Phase::Checking;
        assert!(status.signalled().is_some());
        assert_eq!(status.bar_offer(None).unwrap().state, OfferState::Available);
        status.phase = Phase::Failed {
            message: "x".into(),
            attempt: Attempt::Check,
        };
        assert_eq!(status.bar_offer(None).unwrap().state, OfferState::Available);
        // A failed update is offered again, as such.
        status.phase = Phase::Failed {
            message: "x".into(),
            attempt: Attempt::Update,
        };
        assert_eq!(status.bar_offer(None).unwrap().state, OfferState::Failed);
        assert!(status.bar_offer(Some("0.1.0-alpha.9")).is_none());
        status.phase = Phase::Idle;
        status.available = Some(release(1));
        assert_eq!(
            status.bar_offer(None).unwrap().state,
            OfferState::RolledBack
        );
        status.available = Some(release(2));
        assert!(status.signalled().is_none(), "rolled back twice");
        assert!(status.bar_offer(None).is_none());
        status.available = Some(release(0));
        status.blocked = Some("No update source yet".into());
        assert!(status.signalled().is_none());
        assert!(status.bar_offer(None).is_none());
        status.blocked = None;
        status.available = None;
        assert_eq!(status.bar_offer(None), None);
        assert_eq!(
            serde_json::to_value(OfferEvent::gloof(None)).unwrap(),
            json!({ "offer": null })
        );
    }

    #[test]
    fn the_theme_updates_ride_with_the_offer_and_stay_optional() {
        let daylight = ThemeWaiting {
            id: "daylight".into(),
            name: "Daylight".into(),
            version: "1.1.0".into(),
        };
        let event = OfferEvent {
            offer: None,
            themes: vec![daylight.clone()],
        };
        assert!(event.shows());
        assert!(!OfferEvent::gloof(None).shows());
        let value = serde_json::to_value(&event).unwrap();
        assert_eq!(
            value,
            json!({ "offer": null, "themes": [{ "id": "daylight", "name": "Daylight", "version": "1.1.0" }] })
        );
        assert_eq!(serde_json::from_value::<OfferEvent>(value).unwrap(), event);
        // A Bar or a core of an older version understands the other side.
        assert_eq!(
            serde_json::from_value::<OfferEvent>(json!({ "offer": null })).unwrap(),
            OfferEvent::gloof(None)
        );
        let dismiss = ThemesDismiss {
            themes: vec![daylight],
        };
        assert_eq!(
            serde_json::from_value::<ThemesDismiss>(serde_json::to_value(&dismiss).unwrap())
                .unwrap(),
            dismiss
        );
        assert_eq!(method::THEMES_DISMISS, "update.offer.dismiss_themes");
    }

    #[test]
    fn the_bar_follows_the_download_and_the_preparation_even_when_hidden() {
        for rollbacks in [0, 2] {
            let mut status = UpdateStatus {
                available: Some(release(rollbacks)),
                phase: Phase::Downloading { percent: 40 },
                ..idle()
            };
            // The dot does not call meanwhile: Settings has nothing to signal.
            assert!(status.signalled().is_none());
            let downloading = status.bar_offer(Some("0.1.0-alpha.9")).unwrap();
            assert_eq!(downloading.state, OfferState::Downloading { percent: 40 });
            assert!(!downloading.state.calls());
            status.phase = Phase::Preparing;
            let preparing = status.bar_offer(None).unwrap();
            assert_eq!(preparing.state, OfferState::Preparing);
            assert!(!preparing.state.calls());
            status.phase = Phase::Restarting;
            assert_eq!(status.bar_offer(None), None);
        }
        for state in [
            OfferState::Available,
            OfferState::Failed,
            OfferState::RolledBack,
        ] {
            assert!(state.calls());
        }
        // An offer without a state (an older core) is an offer.
        let old: UpdateOffer =
            serde_json::from_value(json!({ "version": "1", "size_bytes": 3 })).unwrap();
        assert_eq!(old.state, OfferState::Available);
        assert_eq!(
            serde_json::to_value(OfferState::Downloading { percent: 3 }).unwrap(),
            json!({ "kind": "downloading", "percent": 3 })
        );
    }

    #[test]
    fn channels_are_lowercase_and_ranked_from_beta_to_stable() {
        for (channel, name, rank) in [(Channel::Beta, "beta", 0), (Channel::Stable, "stable", 1)] {
            assert_eq!(serde_json::to_value(channel).unwrap(), json!(name));
            assert_eq!(
                serde_json::from_value::<Channel>(json!(name)).unwrap(),
                channel
            );
            assert_eq!((channel.as_str(), channel.rank()), (name, rank));
            assert_eq!(Channel::from_name(name), Some(channel));
        }
        assert!(Channel::Beta < Channel::Stable);
        // `alpha` is retired: a test channel like any other.
        for unknown in ["alpha", "b1", "Beta", "", "win"] {
            assert_eq!(Channel::from_name(unknown), None, "{unknown}");
        }
        assert!(serde_json::from_value::<Channel>(json!("Stable")).is_err());
        let request: SetChannelRequest =
            serde_json::from_value(json!({ "channel": "stable" })).unwrap();
        assert_eq!(request.channel, Channel::Stable);
        assert!(serde_json::from_value::<SetChannelRequest>(json!({ "channel": "b1" })).is_err());
        assert!(serde_json::from_value::<SetChannelRequest>(json!({})).is_err());
    }

    #[test]
    fn only_an_unseen_rollback_or_abort_wants_a_banner() {
        let mut last = LastUpdate {
            transaction_id: "t".into(),
            state: LastState::RolledBack,
            source_version: "a".into(),
            target_version: "b".into(),
            reason: Some("no health proof within 120 s".into()),
            unproven: false,
            updated_unix_ms: 0,
            acknowledged: false,
            log_tail: vec![],
            repair: false,
        };
        assert!(last.wants_banner());
        last.acknowledged = true;
        assert!(!last.wants_banner());
        for state in [LastState::Committed, LastState::InProgress] {
            last.state = state;
            last.acknowledged = false;
            assert!(!last.wants_banner());
        }
        last.state = LastState::Aborted;
        assert!(last.wants_banner());
        let request: ApplyRequest = serde_json::from_value(json!({ "version": "b" })).unwrap();
        assert!(!request.accept_unproven);
    }
}
