//! What the Updates page, the Overview card and the status banner say about the in-app update: the
//! status block (one state, one action), the history, the options, the words,
//! sizes and dates. All of it is pure, over [`loof_ipc::update`]: Settings asks, the core decides,
//! and this module only describes.
//!
//! The status block follows the reviewed mockup:
//! each piece of information once per state (the offered version in the title, the installed one in
//! the line; the reason and the log of a failure only in the history), at most one primary action.

use std::time::{Duration, Instant};

use loof_ipc::update::{
    Attempt, Available, Channel, LastState, LastUpdate, Phase, UpdateStatus, size_label,
};

use crate::datetime::Moment;
use crate::route::{Element, Route};

/// The full changelog of gloof, linked under the release notes. The page is to come on
/// gloof.app (to verify before the beta).
pub const CHANGELOG_URL: &str = "https://gloof.app/changelog";

/// History rows shown before *Show older*.
pub const HISTORY_SHOWN: usize = 5;

/// The core is busy with an update: no new check or apply until it is done.
pub fn is_busy(status: &UpdateStatus) -> bool {
    !matches!(status.phase, Phase::Idle | Phase::Failed { .. })
}

/// A check may start: the core can update and is not busy.
pub fn can_check(status: &UpdateStatus) -> bool {
    status.blocked.is_none() && !is_busy(status)
}

/// "Update and restart" (or the explicit choice) may start: a release is on offer and the core
/// can take it.
pub fn can_apply(status: &UpdateStatus) -> bool {
    can_check(status)
        && status
            .available
            .as_ref()
            .is_some_and(|available| !available.manual_download)
}

// ---------------------------------------------------------------------------------------------
// The status block
// ---------------------------------------------------------------------------------------------

/// The tint of the status block's icon: `ok` up to date, primary 500 for an offer (the
/// anchor at rest), primary 300 for work in progress (motion), `warn` for a failure or a rollback,
/// since nothing is lost, neutral when blocked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Offer,
    Motion,
    Warn,
    Muted,
}

/// The icon of the status block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    /// A check in a circle.
    UpToDate,
    /// The download arrow of the Updates page.
    Download,
    /// The circular arrow of Restart, turning (unless motion is reduced).
    Restart,
    /// A warning triangle.
    Warning,
    /// The arrow going back.
    Rollback,
    /// A circle struck through.
    Off,
}

/// The progress bar of the status block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Percent(u8),
    Indeterminate,
}

/// The one action of the status block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// *Check for updates*, or *Checking…* disabled while a check runs.
    Check { running: bool },
    /// *Update and restart*, the primary action of the page.
    Apply { version: String },
    /// *Download*: the release has another publisher, its setup is installed by hand once.
    Download,
    /// *Try again* the update: primary after a failed download, secondary after a failed start.
    Retry { version: String, primary: bool },
    /// *Try again* the check.
    RetryCheck,
    /// *Apply anyway…*: a danger button that opens its confirmation.
    ApplyAnyway { version: String },
}

impl Action {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Check { running: false } => "Check for updates",
            Self::Check { running: true } => "Checking\u{2026}",
            Self::Apply { .. } => "Update and restart",
            Self::Download => "Download",
            Self::Retry { .. } | Self::RetryCheck => "Try again",
            Self::ApplyAnyway { .. } => "Apply anyway",
        }
    }

    /// The primary button: at most one on the page.
    pub fn primary(&self) -> bool {
        matches!(
            self,
            Self::Apply { .. } | Self::Download | Self::Retry { primary: true, .. }
        )
    }

    pub fn danger(&self) -> bool {
        matches!(self, Self::ApplyAnyway { .. })
    }

    /// Shown but not usable: a check under way.
    pub fn disabled(&self) -> bool {
        matches!(self, Self::Check { running: true })
    }
}

/// The status block of the Updates page: an icon, a title, a line, at most one action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hero {
    pub glyph: Glyph,
    pub tone: Tone,
    pub title: String,
    /// The secondary line, without the *Details* link.
    pub line: Option<String>,
    /// The line ends with *Details*, which unfolds that transaction in the history.
    pub details: Option<String>,
    pub progress: Option<Progress>,
    pub action: Option<Action>,
}

impl Hero {
    fn new(glyph: Glyph, tone: Tone, title: String) -> Self {
        Self {
            glyph,
            tone,
            title,
            line: None,
            details: None,
            progress: None,
            action: None,
        }
    }

    fn line(mut self, line: impl Into<String>) -> Self {
        self.line = Some(line.into());
        self
    }

    fn action(mut self, action: Action) -> Self {
        self.action = Some(action);
        self
    }
}

/// "gloof restarts when it's ready": the download is no time to quit (the lesson of Zed).
const RESTARTS_WHEN_READY: &str = "gloof restarts when it's ready";

/// Why this release asks for a download, and what it costs: nothing.
const MANUAL_DOWNLOAD: &str = "gloof has a new signature, so install this one yourself. Your \
                               settings stay, and the next updates are automatic again";

/// The transaction whose *Details* the status block opens: the last one, when it rolled back or
/// stopped before installing the release on offer, and has something to show.
pub fn details_target(status: &UpdateStatus) -> Option<&LastUpdate> {
    let offered = status.available.as_ref()?;
    status.history.iter().find(|entry| {
        entry.target_version == offered.version
            && matches!(entry.state, LastState::RolledBack | LastState::Aborted)
            && (has_reason(entry) || !entry.log_tail.is_empty())
    })
}

fn has_reason(entry: &LastUpdate) -> bool {
    entry
        .reason
        .as_deref()
        .is_some_and(|reason| !reason.trim().is_empty())
}

/// A cause followed by what it means: "The connection dropped. Nothing changed."
fn nothing_changed(cause: Option<&str>) -> String {
    match cause
        .map(|cause| cause.trim().trim_end_matches('.'))
        .filter(|cause| !cause.is_empty())
    {
        Some(cause) => format!("{}. Nothing changed.", capitalized(cause)),
        None => "Nothing changed.".to_owned(),
    }
}

/// `text` with its first letter capitalized.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// "Twice", "3 times".
fn times(count: u32) -> String {
    match count {
        2 => "Twice".to_owned(),
        n => format!("{n} times"),
    }
}

/// A version as the user reads it. Until 1.0, a release without a pre-release suffix is a beta,
/// and says so: `0.2.0 beta`. A suffixed version (`0.1.0-beta.10`) already says what it is.
pub fn version_label(version: &str) -> String {
    if version.starts_with("0.") && !version.contains('-') {
        format!("{version} beta")
    } else {
        version.to_owned()
    }
}

/// The status block for this status at `now_ms` (local clock `utc_offset_secs` from UTC).
pub fn hero(status: &UpdateStatus, now_ms: u64, utc_offset_secs: i64) -> Hero {
    let current = &version_label(&status.current_version);
    if let Some(reason) = &status.blocked {
        return Hero::new(
            Glyph::Off,
            Tone::Muted,
            "Updates are off for this installation".to_owned(),
        )
        .line(format!("{current} \u{b7} {reason}"));
    }
    let offered = status.available.as_ref();
    let version = offered.map(|available| available.version.as_str());
    match &status.phase {
        Phase::Restarting => {
            return Hero::new(
                Glyph::Restart,
                Tone::Motion,
                match version {
                    Some(version) => format!("gloof restarts on {version}"),
                    None => "gloof restarts".to_owned(),
                },
            );
        }
        Phase::Downloading { percent } => {
            let mut hero = Hero::new(
                Glyph::Download,
                Tone::Motion,
                format!("Downloading {}", version.unwrap_or("the update")),
            )
            .line(format!("{percent}% \u{b7} {RESTARTS_WHEN_READY}"));
            hero.progress = Some(Progress::Percent((*percent).min(100)));
            return hero;
        }
        Phase::Preparing => {
            let mut hero = Hero::new(
                Glyph::Download,
                Tone::Motion,
                format!("Preparing {}", version.unwrap_or("the update")),
            )
            .line(RESTARTS_WHEN_READY);
            hero.progress = Some(Progress::Indeterminate);
            return hero;
        }
        Phase::Failed {
            message,
            attempt: Attempt::Update,
        } => return failed(status, offered, Some(message)),
        _ => {}
    }
    if let Some(available) = offered {
        if available.manual_download {
            return Hero::new(
                Glyph::Download,
                Tone::Offer,
                format!("{} is available", available.version),
            )
            .line(MANUAL_DOWNLOAD)
            .action(Action::Download);
        }
        // An attempt the guardian stopped before the swap: the same block as a failed download.
        let stopped = status.last().is_some_and(|last| {
            last.state == LastState::Aborted && last.target_version == available.version
        });
        if stopped && available.rollbacks == 0 {
            let reason = status.last().and_then(|last| last.reason.clone());
            return failed(status, offered, reason.as_deref());
        }
        if available.rollbacks > 0 {
            return rolled_back(status, available);
        }
        return Hero::new(
            Glyph::Download,
            Tone::Offer,
            format!("{} is available", available.version),
        )
        .line(format!(
            "{} \u{b7} you're on {current}",
            size_label(available.size_bytes)
        ))
        .action(Action::Apply {
            version: available.version.clone(),
        });
    }
    let checked = status
        .checked_unix_ms
        .map(|checked| when_text(checked, now_ms, utc_offset_secs));
    match (&status.phase, checked) {
        (Phase::Checking, Some(_)) => {
            Hero::new(Glyph::UpToDate, Tone::Ok, "gloof is up to date".to_owned())
                .line(format!("{current} \u{b7} checking\u{2026}"))
                .action(Action::Check { running: true })
        }
        (Phase::Checking, None) => {
            Hero::new(Glyph::Download, Tone::Muted, format!("gloof {current}"))
                .line("Checking\u{2026}")
                .action(Action::Check { running: true })
        }
        (Phase::Failed { message, .. }, checked) => Hero::new(
            Glyph::Warning,
            Tone::Warn,
            "gloof couldn't check for updates".to_owned(),
        )
        .line(match checked {
            Some(checked) => format!(
                "{} \u{b7} checked {checked}",
                message.trim().trim_end_matches('.')
            ),
            None => message.trim().trim_end_matches('.').to_owned(),
        })
        .action(Action::RetryCheck),
        (_, Some(checked)) => {
            Hero::new(Glyph::UpToDate, Tone::Ok, "gloof is up to date".to_owned())
                .line(format!("{current} \u{b7} checked {checked}"))
                .action(Action::Check { running: false })
        }
        (_, None) => Hero::new(Glyph::Download, Tone::Muted, format!("gloof {current}"))
            .line("Not checked yet")
            .action(Action::Check { running: false }),
    }
}

/// *The update didn't finish*: the cause, then *Try again* (primary: nothing was touched).
fn failed(status: &UpdateStatus, offered: Option<&Available>, cause: Option<&str>) -> Hero {
    let mut hero = Hero::new(
        Glyph::Warning,
        Tone::Warn,
        "The update didn't finish".to_owned(),
    )
    .line(nothing_changed(cause));
    hero.details = details_target(status).map(|entry| entry.transaction_id.clone());
    hero.action = Some(match offered {
        Some(available) if available.needs_explicit_choice => Action::ApplyAnyway {
            version: available.version.clone(),
        },
        Some(available) => Action::Retry {
            version: available.version.clone(),
            primary: true,
        },
        None => Action::RetryCheck,
    });
    hero
}

/// *N didn't start correctly*: gloof went back on its own. Once, *Try again* stays secondary;
/// twice or more, only *Apply anyway…* applies it.
fn rolled_back(status: &UpdateStatus, available: &Available) -> Hero {
    let current = &version_label(&status.current_version);
    let version = available.version.clone();
    let (line, action) = if available.needs_explicit_choice {
        (
            format!(
                "{}. gloof stays on {current} and no longer offers it",
                times(available.rollbacks)
            ),
            Action::ApplyAnyway { version },
        )
    } else {
        (
            format!("gloof went back to {current} with your settings"),
            Action::Retry {
                version,
                primary: false,
            },
        )
    };
    let mut hero = Hero::new(
        Glyph::Rollback,
        Tone::Warn,
        format!("{} didn't start correctly", available.version),
    )
    .line(line)
    .action(action);
    hero.details = details_target(status).map(|entry| entry.transaction_id.clone());
    hero
}

/// The confirmation of *Apply anyway…*: its title and what changes for the user.
pub fn apply_anyway_text(version: &str, current: &str) -> (String, String) {
    (
        format!("Apply {version} anyway?"),
        format!(
            "This time gloof keeps it even if it doesn't start correctly, and doesn't go back to \
             {current} on its own."
        ),
    )
}

// ---------------------------------------------------------------------------------------------
// The Overview card
// ---------------------------------------------------------------------------------------------

/// The Overview card: the title and the line of the status block, word for word, and one action:
/// *View update* (primary) while a release waits, *Open Updates* otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub hero: Hero,
    pub view_update: bool,
}

pub fn card(status: &UpdateStatus, now_ms: u64, utc_offset_secs: i64) -> Card {
    let hero = hero(status, now_ms, utc_offset_secs);
    let view_update = matches!(hero.action, Some(Action::Apply { .. } | Action::Download));
    Card { hero, view_update }
}

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

/// One line of the history: the versions, when, how it ended, and what *Details* unfolds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryRow {
    pub transaction_id: String,
    pub versions: String,
    pub when: String,
    pub outcome: &'static str,
    pub tone: Tone,
    /// The reason the guardian recorded, shown first when unfolded.
    pub reason: Option<String>,
    /// The tail of the guardian's log.
    pub log: Vec<String>,
}

impl HistoryRow {
    /// Only a failure unfolds, and only when it has something to say.
    pub fn has_details(&self) -> bool {
        self.tone == Tone::Warn && (self.reason.is_some() || !self.log.is_empty())
    }
}

/// How a transaction ended, in words. A repair has its own.
pub fn outcome_text(entry: &LastUpdate) -> &'static str {
    if entry.repair {
        return match entry.state {
            LastState::Committed => "Repaired",
            LastState::RolledBack => "Repair undone",
            LastState::Aborted => "Stopped before repairing",
            LastState::InProgress => "In progress",
        };
    }
    match entry.state {
        LastState::Committed if entry.unproven => "Applied anyway",
        LastState::Committed => "Updated",
        LastState::RolledBack => "Rolled back",
        LastState::Aborted => "Stopped before installing",
        LastState::InProgress => "In progress",
    }
}

/// The rows of the history, the most recent first.
pub fn history_rows(status: &UpdateStatus, now_ms: u64, utc_offset_secs: i64) -> Vec<HistoryRow> {
    status
        .history
        .iter()
        .map(|entry| HistoryRow {
            transaction_id: entry.transaction_id.clone(),
            versions: if entry.repair {
                format!("Repair of {}", entry.target_version)
            } else {
                format!("{} \u{2192} {}", entry.source_version, entry.target_version)
            },
            when: when_text(entry.updated_unix_ms, now_ms, utc_offset_secs),
            outcome: outcome_text(entry),
            tone: match entry.state {
                LastState::Committed => Tone::Ok,
                LastState::RolledBack | LastState::Aborted => Tone::Warn,
                LastState::InProgress => Tone::Motion,
            },
            reason: entry
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|reason| !reason.is_empty())
                .map(str::to_owned),
            log: entry.log_tail.clone(),
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------------------------

/// The description of *Check automatically*.
pub const AUTO_CHECK_TEXT: &str = "A few minutes after gloof starts, then every 6 hours.";

/// The channels as the list shows them, from the most stable to the least.
pub const CHANNELS: [Channel; 2] = [Channel::Stable, Channel::Beta];

pub fn channel_label(channel: Channel) -> &'static str {
    match channel {
        Channel::Beta => "Beta",
        Channel::Stable => "Stable",
    }
}

/// One short line per channel; the row shows the chosen one's, with a stop.
pub fn channel_description(channel: Channel) -> &'static str {
    match channel {
        Channel::Beta => "The next stable version, earlier",
        Channel::Stable => "Versions that went through beta",
    }
}

/// What the list says under a channel: its line, or "No release yet" while its manifest holds no
/// release (*Stable* stays in the list before 1.0). The core reports it with each check.
pub fn channel_choice_description(channel: Channel, status: &UpdateStatus) -> &'static str {
    if status.empty_channels.contains(&channel) {
        NO_RELEASE_YET
    } else {
        channel_description(channel)
    }
}

/// The line of a channel that has no release yet.
pub const NO_RELEASE_YET: &str = "No release yet";

/// The note under *Channel* after a move to a more stable channel, as long as that channel has no
/// release newer than the installed one: gloof never goes back.
pub fn channel_note(status: &UpdateStatus) -> Option<String> {
    let channel = status.channel?;
    let settled = status.blocked.is_none()
        && status.available.is_none()
        && status.checked_unix_ms.is_some()
        && !matches!(status.phase, Phase::Checking);
    let behind = status.channel_latest.as_deref() != Some(status.current_version.as_str());
    (settled && behind).then(|| {
        let release = match channel {
            Channel::Beta => "a beta",
            Channel::Stable => "a stable release",
        };
        format!(
            "You stay on {} until {release} newer than it comes out.",
            status.current_version
        )
    })
}

// ---------------------------------------------------------------------------------------------
// The banner of the other pages
// ---------------------------------------------------------------------------------------------

/// The title of the banner shown, on any page but Updates, after an automatic rollback or abort.
pub fn banner_title(last: &LastUpdate) -> String {
    if last.repair {
        return match last.state {
            LastState::Aborted => format!("The repair of {} stopped", last.target_version),
            _ => format!("The repair of {} was undone", last.target_version),
        };
    }
    match last.state {
        LastState::Aborted => format!("gloof stayed on {}", last.source_version),
        _ => format!("gloof went back to {}", last.source_version),
    }
}

/// The text of that banner.
pub fn banner_text(last: &LastUpdate) -> String {
    let target = &last.target_version;
    let reason = last.reason.as_deref().filter(|reason| !reason.is_empty());
    if last.repair {
        return match (last.state, reason) {
            (LastState::Aborted, Some(reason)) => {
                format!("It stopped before changing anything: {reason}")
            }
            (LastState::Aborted, None) => "It stopped before changing anything.".to_owned(),
            (_, Some(reason)) => format!(
                "gloof did not start correctly after the repair and came back as it was: {reason}"
            ),
            (_, None) => {
                "gloof did not start correctly after the repair and came back as it was.".to_owned()
            }
        };
    }
    match (last.state, reason) {
        (LastState::Aborted, Some(reason)) => {
            format!("The update to {target} stopped before installing: {reason}")
        }
        (LastState::Aborted, None) => format!("The update to {target} stopped before installing."),
        (_, Some(reason)) => format!("{target} did not start correctly: {reason}"),
        (_, None) => format!("{target} did not start correctly."),
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The local civil time of a Unix time in milliseconds, for a given offset from UTC.
pub fn moment_at(unix_ms: u64, utc_offset_secs: i64) -> Moment {
    let secs = (unix_ms / 1000) as i64 + utc_offset_secs;
    let days = secs.div_euclid(86_400);
    let of_day = secs.rem_euclid(86_400);
    // Civil date from a day count (Howard Hinnant's algorithm).
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    Moment {
        year: year.clamp(0, i64::from(u16::MAX)) as u16,
        month: month as u8,
        day: day as u8,
        hour: (of_day / 3600) as u8,
        minute: (of_day % 3600 / 60) as u8,
        second: (of_day % 60) as u8,
    }
}

/// The offset from UTC of the local clock: the local time of `utc_now_ms`, read as if it were UTC,
/// minus that instant, rounded to a quarter of an hour (the two clocks are not read together).
pub fn utc_offset_secs(local_now: &Moment, utc_now_ms: u64) -> i64 {
    let local_secs = days_from_civil(
        i64::from(local_now.year),
        i64::from(local_now.month),
        i64::from(local_now.day),
    ) * 86_400
        + i64::from(local_now.hour) * 3600
        + i64::from(local_now.minute) * 60
        + i64::from(local_now.second);
    let raw = local_secs - (utc_now_ms / 1000) as i64;
    (raw as f64 / 900.).round() as i64 * 900
}

/// The day count since 1970-01-01 of a civil date (the inverse of [`moment_at`]).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// When something happened: "just now", "12 min ago", then the clock time the same day ("14:07"),
/// then the date ("18 Oct, 14:07", with the year when it is not this one).
pub fn when_text(unix_ms: u64, now_ms: u64, utc_offset_secs: i64) -> String {
    let ago = now_ms.saturating_sub(unix_ms) / 1000;
    if ago < 60 {
        return "just now".to_owned();
    }
    if ago < 3600 {
        return format!("{} min ago", ago / 60);
    }
    let then = moment_at(unix_ms, utc_offset_secs);
    let now = moment_at(now_ms, utc_offset_secs);
    let clock = format!("{:02}:{:02}", then.hour, then.minute);
    if (then.year, then.month, then.day) == (now.year, now.month, now.day) {
        return clock;
    }
    let month = MONTHS[usize::from(then.month.clamp(1, 12)) - 1];
    if then.year == now.year {
        format!("{} {month}, {clock}", then.day)
    } else {
        format!("{} {month} {}, {clock}", then.day, then.year)
    }
}

// ---------------------------------------------------------------------------------------------
// The update dot
// ---------------------------------------------------------------------------------------------

/// How long one pulse of the dot lasts: an update waits, it does not urge.
pub const PULSE_PERIOD: Duration = Duration::from_millis(2200);
/// How many pulses the dot gives when it appears; then it stays still.
pub const PULSE_COUNT: u32 = 3;
/// The pause between two frames while the dot pulses (about 30 per second).
pub const PULSE_FRAME: Duration = Duration::from_millis(33);

/// Where the update dot shows: on the group segment of the breadcrumb and at the end of the
/// Updates row of the page menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpdateDots {
    pub segment: bool,
    pub row: bool,
}

/// The dots for this status on this page. Both show while a release is signalled
/// ([`UpdateStatus::signalled`]), whether or not the Bar's element was hidden; the segment's goes
/// on the Updates page itself, which already says everything.
pub fn update_dots(status: Option<&UpdateStatus>, current: &Route) -> UpdateDots {
    let signalled = status.is_some_and(|status| status.signalled().is_some());
    UpdateDots {
        segment: signalled && !matches!(current.element(), Element::Updates),
        row: signalled,
    }
}

/// The glow around the dot, from 0 to 1, `elapsed` after the dot appeared: a raised cosine,
/// `0.5 - 0.5 cos(2 pi phase)`, for [`PULSE_COUNT`] periods, then nothing. Under reduced motion
/// there is none.
pub fn pulse_glow(elapsed: Duration, reduced_motion: bool) -> f32 {
    if !is_pulsing(elapsed, reduced_motion) {
        return 0.;
    }
    let phase = (elapsed.as_secs_f32() / PULSE_PERIOD.as_secs_f32()).fract();
    0.5 - 0.5 * (std::f32::consts::TAU * phase).cos()
}

/// The dot still pulses `elapsed` after it appeared: the window redraws only as long as it does.
pub fn is_pulsing(elapsed: Duration, reduced_motion: bool) -> bool {
    !reduced_motion && elapsed < PULSE_PERIOD * PULSE_COUNT
}

/// When the dot appeared: the pulses count from there. The window opening with an offer, or a
/// release other than the one the dot was already signalling, starts them again; so does the dot
/// coming back after it went away.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DotPulse {
    version: Option<String>,
    since: Option<Instant>,
}

impl DotPulse {
    /// Takes note of the version [`UpdateStatus::signalled`] gives (`None`: no dot). Whether the
    /// pulses started (again).
    pub fn observe(&mut self, signalled: Option<&str>, now: Instant) -> bool {
        if self.version.as_deref() == signalled {
            return false;
        }
        self.version = signalled.map(str::to_owned);
        self.since = signalled.map(|_| now);
        self.since.is_some()
    }

    fn elapsed(&self, now: Instant) -> Option<Duration> {
        self.since.map(|since| now.saturating_duration_since(since))
    }

    /// The glow at `now` (0 when still, or when there is no dot).
    pub fn glow(&self, now: Instant, reduced_motion: bool) -> f32 {
        self.elapsed(now)
            .map_or(0., |elapsed| pulse_glow(elapsed, reduced_motion))
    }

    /// The dot is pulsing at `now`: a redraw is due.
    pub fn pulsing(&self, now: Instant, reduced_motion: bool) -> bool {
        self.elapsed(now)
            .is_some_and(|elapsed| is_pulsing(elapsed, reduced_motion))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-10-20 14:07:09 UTC.
    const NOW: u64 = 1_792_505_229_000;

    fn status() -> UpdateStatus {
        UpdateStatus {
            current_version: "0.1.0-alpha.8".into(),
            blocked: None,
            phase: Phase::Idle,
            available: None,
            checked_unix_ms: Some(NOW - 2 * 60_000),
            history: Vec::new(),
            channel: Some(Channel::Beta),
            channel_latest: Some("0.1.0-alpha.8".into()),
            empty_channels: Vec::new(),
            auto_check: true,
            installed_notes_markdown: String::new(),
        }
    }

    fn available(rollbacks: u32) -> Available {
        Available {
            version: "0.1.0-alpha.9".into(),
            notes_markdown: String::new(),
            size_bytes: 44_400_000,
            rollbacks,
            needs_explicit_choice: rollbacks >= 2,
            manual_download: false,
        }
    }

    fn last(state: LastState, reason: Option<&str>) -> LastUpdate {
        LastUpdate {
            transaction_id: "t1".into(),
            state,
            source_version: "0.1.0-alpha.8".into(),
            target_version: "0.1.0-alpha.9".into(),
            reason: reason.map(str::to_owned),
            unproven: false,
            updated_unix_ms: NOW - 3_600_000,
            acknowledged: false,
            log_tail: vec!["[guardian] swap".into()],
            repair: false,
        }
    }

    fn offering(rollbacks: u32) -> UpdateStatus {
        UpdateStatus {
            available: Some(available(rollbacks)),
            channel_latest: None,
            ..status()
        }
    }

    #[test]
    fn a_release_before_one_dot_zero_says_it_is_a_beta() {
        assert_eq!(version_label("0.2.0"), "0.2.0 beta");
        assert_eq!(version_label("0.2.1"), "0.2.1 beta");
        assert_eq!(version_label("0.1.0-beta.10"), "0.1.0-beta.10");
        assert_eq!(version_label("1.0.0"), "1.0.0");
    }

    fn hero_of(status: &UpdateStatus) -> Hero {
        hero(status, NOW, 0)
    }

    /// Title, line, the action's label and whether it is primary.
    fn words(hero: &Hero) -> (String, Option<String>, Option<(&'static str, bool)>) {
        (
            hero.title.clone(),
            hero.line.clone(),
            hero.action
                .as_ref()
                .map(|action| (action.label(), action.primary())),
        )
    }

    #[test]
    fn up_to_date_never_checked_and_checking() {
        let up = hero_of(&status());
        assert_eq!((up.glyph, up.tone), (Glyph::UpToDate, Tone::Ok));
        assert_eq!(
            words(&up),
            (
                "gloof is up to date".into(),
                Some("0.1.0-alpha.8 \u{b7} checked 2 min ago".into()),
                Some(("Check for updates", false))
            )
        );
        let mut checking = status();
        checking.phase = Phase::Checking;
        let hero = hero_of(&checking);
        assert_eq!(hero.title, "gloof is up to date", "the title stays");
        assert_eq!(
            hero.line.as_deref(),
            Some("0.1.0-alpha.8 \u{b7} checking\u{2026}")
        );
        assert!(hero.action.as_ref().unwrap().disabled());
        assert_eq!(hero.action.unwrap().label(), "Checking\u{2026}");
        let never = UpdateStatus {
            checked_unix_ms: None,
            ..status()
        };
        assert_eq!(
            words(&hero_of(&never)),
            (
                "gloof 0.1.0-alpha.8".into(),
                Some("Not checked yet".into()),
                Some(("Check for updates", false))
            )
        );
    }

    #[test]
    fn a_failed_check_says_why_and_when() {
        let failed = UpdateStatus {
            phase: Phase::Failed {
                message: "gloof.app didn't answer.".into(),
                attempt: Attempt::Check,
            },
            checked_unix_ms: Some(NOW - 3 * 3_600_000),
            ..status()
        };
        let hero = hero_of(&failed);
        assert_eq!(hero.tone, Tone::Warn);
        assert_eq!(
            words(&hero),
            (
                "gloof couldn't check for updates".into(),
                Some("gloof.app didn't answer \u{b7} checked 11:07".into()),
                Some(("Try again", false))
            )
        );
        assert_eq!(hero.action, Some(Action::RetryCheck));
        // With a release on offer, a failed check changes nothing of the offer.
        let offered = UpdateStatus {
            available: Some(available(0)),
            ..failed
        };
        assert_eq!(hero_of(&offered).title, "0.1.0-alpha.9 is available");
    }

    #[test]
    fn an_offer_is_the_one_primary_action_and_names_each_version_once() {
        let hero = hero_of(&offering(0));
        assert_eq!((hero.glyph, hero.tone), (Glyph::Download, Tone::Offer));
        assert_eq!(
            words(&hero),
            (
                "0.1.0-alpha.9 is available".into(),
                Some("42.3 MB \u{b7} you're on 0.1.0-alpha.8".into()),
                Some(("Update and restart", true))
            )
        );
        // A check under way keeps the offer.
        let checking = UpdateStatus {
            phase: Phase::Checking,
            ..offering(0)
        };
        assert_eq!(hero_of(&checking), hero);
        let card = card(&offering(0), NOW, 0);
        assert!(card.view_update);
        assert!(!self::card(&status(), NOW, 0).view_update);
    }

    #[test]
    fn a_new_signature_asks_for_a_download_instead_of_an_update() {
        let status = UpdateStatus {
            available: Some(Available {
                manual_download: true,
                ..available(0)
            }),
            // An automatic attempt the guardian refused earlier does not change the block.
            history: vec![last(LastState::Aborted, Some("signature"))],
            ..offering(0)
        };
        let hero = hero_of(&status);
        assert_eq!((hero.glyph, hero.tone), (Glyph::Download, Tone::Offer));
        assert_eq!(hero.title, "0.1.0-alpha.9 is available");
        assert!(hero.line.as_deref().unwrap().contains("new signature"));
        assert_eq!(hero.action, Some(Action::Download));
        assert!(!can_apply(&status) && can_check(&status));
        assert!(card(&status, NOW, 0).view_update);
    }

    #[test]
    fn the_download_and_the_preparation_have_no_action_and_a_bar() {
        let downloading = UpdateStatus {
            phase: Phase::Downloading { percent: 40 },
            ..offering(0)
        };
        let hero = hero_of(&downloading);
        assert_eq!((hero.glyph, hero.tone), (Glyph::Download, Tone::Motion));
        assert_eq!(
            words(&hero),
            (
                "Downloading 0.1.0-alpha.9".into(),
                Some("40% \u{b7} gloof restarts when it's ready".into()),
                None
            )
        );
        assert_eq!(hero.progress, Some(Progress::Percent(40)));
        let preparing = UpdateStatus {
            phase: Phase::Preparing,
            ..offering(0)
        };
        let hero = hero_of(&preparing);
        assert_eq!(hero.title, "Preparing 0.1.0-alpha.9");
        assert_eq!(hero.line.as_deref(), Some("gloof restarts when it's ready"));
        assert_eq!(hero.progress, Some(Progress::Indeterminate));
        assert!(hero.action.is_none());
        let restarting = UpdateStatus {
            phase: Phase::Restarting,
            ..offering(0)
        };
        let hero = hero_of(&restarting);
        assert_eq!(
            (hero.glyph, hero.title.as_str()),
            (Glyph::Restart, "gloof restarts on 0.1.0-alpha.9")
        );
        assert!(hero.line.is_none() && hero.action.is_none() && hero.progress.is_none());
    }

    #[test]
    fn a_failed_update_gives_its_cause_and_a_primary_try_again() {
        let failed = UpdateStatus {
            phase: Phase::Failed {
                message: "The connection dropped during the download".into(),
                attempt: Attempt::Update,
            },
            ..offering(0)
        };
        let hero = hero_of(&failed);
        assert_eq!((hero.glyph, hero.tone), (Glyph::Warning, Tone::Warn));
        assert_eq!(
            words(&hero),
            (
                "The update didn't finish".into(),
                Some("The connection dropped during the download. Nothing changed.".into()),
                Some(("Try again", true))
            )
        );
        assert_eq!(hero.details, None, "no transaction to show");
        // Stopped by the guardian before the swap: the same block, with Details.
        let stopped = UpdateStatus {
            history: vec![last(LastState::Aborted, Some("disk full"))],
            ..offering(0)
        };
        let hero = hero_of(&stopped);
        assert_eq!(hero.title, "The update didn't finish");
        assert_eq!(hero.line.as_deref(), Some("Disk full. Nothing changed."));
        assert_eq!(hero.details.as_deref(), Some("t1"));
    }

    #[test]
    fn a_rollback_keeps_try_again_secondary_and_two_ask_for_the_explicit_choice() {
        let once = UpdateStatus {
            history: vec![last(LastState::RolledBack, Some("no health proof"))],
            ..offering(1)
        };
        let hero = hero_of(&once);
        assert_eq!((hero.glyph, hero.tone), (Glyph::Rollback, Tone::Warn));
        assert_eq!(
            words(&hero),
            (
                "0.1.0-alpha.9 didn't start correctly".into(),
                Some("gloof went back to 0.1.0-alpha.8 with your settings".into()),
                Some(("Try again", false))
            )
        );
        assert_eq!(hero.details.as_deref(), Some("t1"));
        let twice = UpdateStatus {
            available: Some(available(2)),
            ..once.clone()
        };
        let hero = hero_of(&twice);
        assert_eq!(
            hero.line.as_deref(),
            Some("Twice. gloof stays on 0.1.0-alpha.8 and no longer offers it")
        );
        let action = hero.action.unwrap();
        assert!(action.danger() && !action.primary());
        assert_eq!(action.label(), "Apply anyway");
        let thrice = UpdateStatus {
            available: Some(available(3)),
            ..once
        };
        assert!(
            hero_of(&thrice)
                .line
                .unwrap()
                .starts_with("3 times. gloof stays")
        );
        assert_eq!(
            apply_anyway_text("0.1.0-alpha.9", "0.1.0-alpha.8"),
            (
                "Apply 0.1.0-alpha.9 anyway?".into(),
                "This time gloof keeps it even if it doesn't start correctly, and doesn't go \
                 back to 0.1.0-alpha.8 on its own."
                    .into()
            )
        );
    }

    #[test]
    fn a_blocked_core_says_why_and_offers_nothing() {
        let blocked = UpdateStatus {
            blocked: Some("Development build: only an installed release updates itself.".into()),
            ..offering(0)
        };
        let hero = hero_of(&blocked);
        assert_eq!((hero.glyph, hero.tone), (Glyph::Off, Tone::Muted));
        assert_eq!(
            words(&hero),
            (
                "Updates are off for this installation".into(),
                Some(
                    "0.1.0-alpha.8 \u{b7} Development build: only an installed release updates \
                     itself."
                        .into()
                ),
                None
            )
        );
        assert!(!can_check(&blocked) && !can_apply(&blocked));
    }

    #[test]
    fn one_primary_action_at_most_in_every_state() {
        let phases = [
            Phase::Idle,
            Phase::Checking,
            Phase::Downloading { percent: 1 },
            Phase::Preparing,
            Phase::Restarting,
            Phase::Failed {
                message: "x".into(),
                attempt: Attempt::Update,
            },
            Phase::Failed {
                message: "x".into(),
                attempt: Attempt::Check,
            },
        ];
        for rollbacks in [None, Some(0), Some(1), Some(2)] {
            for phase in &phases {
                let status = UpdateStatus {
                    phase: phase.clone(),
                    available: rollbacks.map(available),
                    ..status()
                };
                let hero = hero_of(&status);
                // The offered version shows in the title or not at all, never in the line.
                if let Some(line) = &hero.line {
                    assert!(!line.contains("alpha.9"), "{phase:?} {rollbacks:?}: {line}");
                }
                // An action only where the core is free to act.
                if is_busy(&status) && !matches!(phase, Phase::Checking) {
                    assert!(hero.action.is_none(), "{phase:?}");
                }
            }
        }
    }

    #[test]
    fn the_history_tells_each_transaction_in_one_line() {
        let mut committed = last(LastState::Committed, None);
        committed.source_version = "0.1.0-alpha.7".into();
        committed.target_version = "0.1.0-alpha.8".into();
        committed.log_tail.clear();
        committed.updated_unix_ms = NOW - 24 * 3_600_000;
        let mut unproven = committed.clone();
        unproven.unproven = true;
        let status = UpdateStatus {
            history: vec![
                last(
                    LastState::RolledBack,
                    Some(" no health proof within 120 s "),
                ),
                committed,
                unproven,
                last(LastState::Aborted, None),
                last(LastState::InProgress, None),
            ],
            ..status()
        };
        let rows = history_rows(&status, NOW, 0);
        assert_eq!(rows[0].versions, "0.1.0-alpha.8 \u{2192} 0.1.0-alpha.9");
        assert_eq!(rows[0].when, "13:07");
        assert_eq!((rows[0].outcome, rows[0].tone), ("Rolled back", Tone::Warn));
        assert_eq!(
            rows[0].reason.as_deref(),
            Some("no health proof within 120 s")
        );
        assert!(rows[0].has_details());
        assert_eq!(rows[1].when, "19 Oct, 14:07");
        assert_eq!((rows[1].outcome, rows[1].tone), ("Updated", Tone::Ok));
        assert!(!rows[1].has_details(), "only failures unfold");
        assert_eq!(rows[2].outcome, "Applied anyway");
        assert_eq!(rows[3].outcome, "Stopped before installing");
        assert!(rows[3].has_details(), "its log");
        assert_eq!(
            (rows[4].outcome, rows[4].tone),
            ("In progress", Tone::Motion)
        );
    }

    #[test]
    fn the_channels_go_from_the_most_stable_and_say_what_they_bring() {
        let labels: Vec<_> = CHANNELS
            .iter()
            .map(|channel| channel_label(*channel))
            .collect();
        assert_eq!(labels, ["Stable", "Beta"]);
        assert_eq!(
            channel_description(Channel::Beta),
            "The next stable version, earlier"
        );
        assert_eq!(
            channel_description(Channel::Stable),
            "Versions that went through beta"
        );
    }

    #[test]
    fn a_channel_without_a_release_says_so_in_the_list() {
        // Nothing known yet (before the first check): the usual lines.
        let unknown = status();
        for channel in CHANNELS {
            assert_eq!(
                channel_choice_description(channel, &unknown),
                channel_description(channel)
            );
        }
        // Stable has no release before 1.0: it stays in the list and says so, the others do not.
        let before_one = UpdateStatus {
            empty_channels: vec![Channel::Stable],
            ..status()
        };
        assert_eq!(
            channel_choice_description(Channel::Stable, &before_one),
            "No release yet"
        );
        assert_eq!(
            channel_choice_description(Channel::Beta, &before_one),
            channel_description(Channel::Beta)
        );
        assert!(CHANNELS.contains(&Channel::Stable));
    }

    #[test]
    fn the_channel_note_shows_while_a_more_stable_channel_is_behind() {
        // Up to date on the channel: no note.
        assert_eq!(channel_note(&status()), None);
        let behind = UpdateStatus {
            channel: Some(Channel::Beta),
            channel_latest: Some("0.1.0-alpha.3".into()),
            ..status()
        };
        assert_eq!(
            channel_note(&behind).as_deref(),
            Some("You stay on 0.1.0-alpha.8 until a beta newer than it comes out.")
        );
        // No release yet on that channel.
        let empty = UpdateStatus {
            channel: Some(Channel::Stable),
            channel_latest: None,
            ..status()
        };
        assert!(
            channel_note(&empty)
                .unwrap()
                .contains("until a stable release newer")
        );
        // Not while it checks, nor before the first check, nor with an offer.
        for quiet in [
            UpdateStatus {
                phase: Phase::Checking,
                ..behind.clone()
            },
            UpdateStatus {
                checked_unix_ms: None,
                ..behind.clone()
            },
            UpdateStatus {
                available: Some(available(0)),
                ..behind.clone()
            },
            UpdateStatus {
                channel: None,
                ..behind
            },
        ] {
            assert_eq!(channel_note(&quiet), None);
        }
    }

    #[test]
    fn buttons_are_offered_only_when_the_core_can_update_and_is_idle() {
        let mut status = status();
        assert!(can_check(&status) && !can_apply(&status));
        status.available = Some(available(0));
        assert!(can_apply(&status));
        status.phase = Phase::Failed {
            message: "x".into(),
            attempt: Attempt::Update,
        };
        assert!(
            can_check(&status) && can_apply(&status),
            "a failure can be retried"
        );
        for phase in [
            Phase::Checking,
            Phase::Downloading { percent: 1 },
            Phase::Preparing,
            Phase::Restarting,
        ] {
            status.phase = phase;
            assert!(is_busy(&status));
            assert!(!can_check(&status) && !can_apply(&status));
        }
    }

    #[test]
    fn the_banner_of_the_other_pages_tells_the_rollback_or_the_abort() {
        let rolled = last(LastState::RolledBack, Some("no health proof within 120 s"));
        assert_eq!(banner_title(&rolled), "gloof went back to 0.1.0-alpha.8");
        assert_eq!(
            banner_text(&rolled),
            "0.1.0-alpha.9 did not start correctly: no health proof within 120 s"
        );
        let aborted = last(LastState::Aborted, Some("disk full"));
        assert_eq!(banner_title(&aborted), "gloof stayed on 0.1.0-alpha.8");
        assert_eq!(
            banner_text(&aborted),
            "The update to 0.1.0-alpha.9 stopped before installing: disk full"
        );
        assert_eq!(
            banner_text(&last(LastState::RolledBack, None)),
            "0.1.0-alpha.9 did not start correctly."
        );
    }

    #[test]
    fn a_repair_has_its_own_words_in_the_history_and_the_banner() {
        let repair = |state, reason| LastUpdate {
            source_version: "0.1.0-alpha.9".into(),
            repair: true,
            ..last(state, reason)
        };
        let status = UpdateStatus {
            history: vec![repair(LastState::Committed, None)],
            ..status()
        };
        let rows = history_rows(&status, NOW, 0);
        assert_eq!(rows[0].versions, "Repair of 0.1.0-alpha.9");
        assert_eq!(rows[0].outcome, "Repaired");
        let rolled = repair(LastState::RolledBack, Some("no health proof within 120 s"));
        assert_eq!(outcome_text(&rolled), "Repair undone");
        assert_eq!(
            banner_title(&rolled),
            "The repair of 0.1.0-alpha.9 was undone"
        );
        assert_eq!(
            banner_text(&rolled),
            "gloof did not start correctly after the repair and came back as it was: no health proof within 120 s"
        );
        let aborted = repair(LastState::Aborted, None);
        assert_eq!(outcome_text(&aborted), "Stopped before repairing");
        assert_eq!(
            banner_title(&aborted),
            "The repair of 0.1.0-alpha.9 stopped"
        );
        assert_eq!(
            banner_text(&aborted),
            "It stopped before changing anything."
        );
    }

    #[test]
    fn a_unix_time_becomes_a_civil_time_and_back() {
        let ms = NOW;
        let utc = moment_at(ms, 0);
        assert_eq!(
            (
                utc.year, utc.month, utc.day, utc.hour, utc.minute, utc.second
            ),
            (2026, 10, 20, 14, 7, 9)
        );
        // Two hours ahead of UTC crosses midnight.
        let late = moment_at(ms + 10 * 3600 * 1000, 2 * 3600);
        assert_eq!((late.month, late.day, late.hour), (10, 21, 2));
        // A leap day, and the epoch.
        let leap = moment_at(1_709_208_000_000, 0);
        assert_eq!((leap.year, leap.month, leap.day), (2024, 2, 29));
        let epoch = moment_at(0, 0);
        assert_eq!((epoch.year, epoch.month, epoch.day), (1970, 1, 1));
        assert_eq!(
            days_from_civil(2026, 10, 20) * 86_400 + 14 * 3600 + 7 * 60 + 9,
            1_792_505_229
        );
    }

    #[test]
    fn the_utc_offset_is_read_from_the_two_clocks_to_a_quarter_hour() {
        let ms = NOW;
        let local = moment_at(ms + 500, 2 * 3600);
        assert_eq!(utc_offset_secs(&local, ms), 7200);
        let india = moment_at(ms + 1500, 5 * 3600 + 1800);
        assert_eq!(utc_offset_secs(&india, ms), 19_800);
        let west = moment_at(ms, -5 * 3600);
        assert_eq!(utc_offset_secs(&west, ms), -18_000);
    }

    #[test]
    fn a_time_is_relative_within_the_hour_then_a_clock_then_a_date() {
        let now = NOW;
        let at = |ago_secs: u64| now - ago_secs * 1000;
        assert_eq!(when_text(at(5), now, 0), "just now");
        assert_eq!(when_text(at(12 * 60), now, 0), "12 min ago");
        assert_eq!(when_text(at(3 * 3600), now, 0), "11:07");
        // Yesterday, then another year.
        assert_eq!(when_text(at(24 * 3600), now, 0), "19 Oct, 14:07");
        assert_eq!(when_text(at(400 * 24 * 3600), now, 0), "15 Sep 2025, 14:07");
        // A clock in the future is not "ago".
        assert_eq!(when_text(now + 5000, now, 0), "just now");
    }

    fn signalling() -> UpdateStatus {
        let mut status = status();
        status.available = Some(available(0));
        status
    }

    #[test]
    fn the_dots_show_while_a_release_is_signalled_and_the_segment_gives_way_on_updates() {
        let overview = Route::new(Element::Overview);
        let updates = Route::new(Element::Updates);
        let both = UpdateDots {
            segment: true,
            row: true,
        };
        assert_eq!(update_dots(Some(&signalling()), &overview), both);
        assert_eq!(
            update_dots(Some(&signalling()), &updates),
            UpdateDots {
                segment: false,
                row: true
            }
        );
        assert_eq!(update_dots(None, &overview), UpdateDots::default());
        assert_eq!(
            update_dots(Some(&status()), &overview),
            UpdateDots::default()
        );
        // Not signalled: blocked core, preparation under way, rolled back twice.
        let mut blocked = signalling();
        blocked.blocked = Some("development build".into());
        let mut preparing = signalling();
        preparing.phase = Phase::Preparing;
        let mut unproven = status();
        unproven.available = Some(available(2));
        for status in [blocked, preparing, unproven] {
            assert_eq!(update_dots(Some(&status), &overview), UpdateDots::default());
        }
        // A check under way keeps the offer.
        let mut checking = signalling();
        checking.phase = Phase::Checking;
        assert_eq!(update_dots(Some(&checking), &overview), both);
    }

    #[test]
    fn the_glow_is_a_raised_cosine_for_three_periods_then_nothing() {
        let at = |millis: u64| pulse_glow(Duration::from_millis(millis), false);
        assert!(at(0).abs() < 1e-6);
        assert!((at(1100) - 1.).abs() < 1e-4, "peak at half a period");
        assert!((at(550) - 0.5).abs() < 1e-3);
        assert!(at(2200).abs() < 1e-4, "back to nothing at the next period");
        assert!((at(2200 + 1100) - 1.).abs() < 1e-4);
        assert!((at(4400 + 1100) - 1.).abs() < 1e-4, "third pulse");
        assert_eq!(at(6600), 0., "then still");
        assert_eq!(at(60_000), 0.);
        assert!(is_pulsing(Duration::from_millis(6599), false));
        assert!(!is_pulsing(Duration::from_millis(6600), false));
    }

    #[test]
    fn reduced_motion_never_pulses() {
        for millis in [0, 1100, 3000, 6000] {
            let elapsed = Duration::from_millis(millis);
            assert_eq!(pulse_glow(elapsed, true), 0.);
            assert!(!is_pulsing(elapsed, true));
        }
        let mut pulse = DotPulse::default();
        let start = Instant::now();
        pulse.observe(Some("1.0.0"), start);
        assert!(!pulse.pulsing(start + Duration::from_millis(1100), true));
        assert_eq!(pulse.glow(start + Duration::from_millis(1100), true), 0.);
    }

    #[test]
    fn the_pulses_start_when_the_dot_appears_and_again_for_a_new_version() {
        let start = Instant::now();
        let later = |millis: u64| start + Duration::from_millis(millis);
        let mut pulse = DotPulse::default();
        assert!(!pulse.observe(None, start), "no dot, nothing to pulse");
        assert!(!pulse.pulsing(start, false));
        assert!(pulse.observe(Some("1.0.0"), start), "the dot appears");
        assert!(pulse.pulsing(later(100), false));
        assert!(pulse.glow(later(1100), false) > 0.99);
        // The same version signalled again (a new status): the pulses go on, not start over.
        assert!(!pulse.observe(Some("1.0.0"), later(5000)));
        assert!(pulse.pulsing(later(6000), false));
        assert!(
            !pulse.pulsing(later(6600), false),
            "three pulses, then still"
        );
        assert_eq!(pulse.glow(later(10_000), false), 0.);
        // A new version pulses again from its own start.
        assert!(pulse.observe(Some("1.0.1"), later(10_000)));
        assert!(pulse.pulsing(later(10_100), false));
        assert!(pulse.glow(later(11_100), false) > 0.99);
        // The dot goes away, then comes back: it appears again.
        assert!(!pulse.observe(None, later(20_000)));
        assert!(!pulse.pulsing(later(20_100), false));
        assert!(pulse.observe(Some("1.0.1"), later(30_000)));
        assert!(pulse.pulsing(later(30_100), false));
    }
}
