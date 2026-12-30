//! The `datetime` topic: the timer, the Pomodoro, the stopwatch and the alarms of the Date &
//! time Module, which its calendar Flyout starts and its chip counts.
//!
//! The core holds the state, because a timer must outlive a Bar, a restart of the host and a sleep
//! of the computer, and because two Bars show the same one. Every moment in the state is an
//! **absolute** instant (milliseconds since 1970, UTC), never a countdown: the topic is published
//! when the state changes (a start, a pause, an end), never once a second. The Bar draws the
//! remaining time itself, from its own clock, only while something counts.
//!
//! Every field has a default, so a host and a core of different versions still understand each
//! other.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Topic the core publishes [`TimerStatus`] on.
pub const TOPIC: &str = "datetime";

/// The names of the commands of the Module, `module.datetime.<name>` (the namespace of
/// [`crate::bar_modules`]).
pub mod command {
    /// `{ minutes?, seconds?, sound }`: a timer of that length, replacing any session.
    pub const START_TIMER: &str = "start_timer";
    /// `{ focus, rest, rounds, sound }` (minutes, minutes, rounds): a Pomodoro from its first focus.
    pub const START_POMODORO: &str = "start_pomodoro";
    /// `{}`: a stopwatch from zero.
    pub const START_STOPWATCH: &str = "start_stopwatch";
    /// `{}`: holds the running session where it is.
    pub const PAUSE: &str = "pause";
    /// `{}`: lets a paused session go on.
    pub const RESUME: &str = "resume";
    /// `{}`: ends the session, whatever it is (stop, reset).
    pub const STOP: &str = "stop";
    /// `{}`: the Pomodoro goes to its next stretch at once.
    pub const SKIP: &str = "skip";
    /// `{ seconds }`: adds time to a timer, ended or not.
    pub const EXTEND: &str = "extend";
    /// `{}`: an ended timer or Pomodoro starts again with the same lengths.
    pub const RESTART: &str = "restart";
    /// `{}`: the call of an end stops, and the ended session goes with it.
    pub const DISMISS: &str = "dismiss";
    /// `{}`: the stopwatch notes its time.
    pub const LAP: &str = "lap";
    /// `{ hour, minute, repeat, sound }`: a new alarm, on.
    pub const ADD_ALARM: &str = "add_alarm";
    /// `{ id, hour?, minute?, repeat?, enabled? }`: changes an alarm.
    pub const UPDATE_ALARM: &str = "update_alarm";
    /// `{ id }`: forgets an alarm.
    pub const REMOVE_ALARM: &str = "remove_alarm";
    /// `{}`: stops the call of the alarm that rings.
    pub const DISMISS_ALARM: &str = "dismiss_alarm";
    /// `{}`: opens the Windows Clock application (the Flyout links to it, it does not copy it).
    pub const OPEN_CLOCK: &str = "open_clock";
}

/// The same commands as the full methods a surface sends: `module.datetime.<name>`.
pub mod method {
    pub const START_TIMER: &str = "module.datetime.start_timer";
    pub const START_POMODORO: &str = "module.datetime.start_pomodoro";
    pub const START_STOPWATCH: &str = "module.datetime.start_stopwatch";
    pub const PAUSE: &str = "module.datetime.pause";
    pub const RESUME: &str = "module.datetime.resume";
    pub const STOP: &str = "module.datetime.stop";
    pub const SKIP: &str = "module.datetime.skip";
    pub const EXTEND: &str = "module.datetime.extend";
    pub const RESTART: &str = "module.datetime.restart";
    pub const DISMISS: &str = "module.datetime.dismiss";
    pub const LAP: &str = "module.datetime.lap";
    pub const ADD_ALARM: &str = "module.datetime.add_alarm";
    pub const UPDATE_ALARM: &str = "module.datetime.update_alarm";
    pub const REMOVE_ALARM: &str = "module.datetime.remove_alarm";
    pub const DISMISS_ALARM: &str = "module.datetime.dismiss_alarm";
    pub const OPEN_CLOCK: &str = "module.datetime.open_clock";
}

/// The shortest and the longest timer, in minutes: the bounds of a preset and of the custom length.
pub const MIN_MINUTES: u32 = 1;
pub const MAX_MINUTES: u32 = 720;
/// How many presets the Flyout offers at most.
pub const MAX_PRESETS: usize = 6;
/// The presets of a Module that sets none, in minutes.
pub const DEFAULT_PRESETS: [u32; 6] = [1, 5, 10, 15, 25, 45];
/// The Pomodoro of a Module that sets none: minutes of focus, minutes of break, rounds.
pub const DEFAULT_FOCUS: u32 = 25;
pub const DEFAULT_BREAK: u32 = 5;
pub const DEFAULT_ROUNDS: u32 = 4;
/// The bounds of the Pomodoro's options.
pub const FOCUS_RANGE: (u32, u32) = (5, 90);
pub const BREAK_RANGE: (u32, u32) = (1, 30);
pub const ROUNDS_RANGE: (u32, u32) = (1, 12);
/// How many laps the stopwatch keeps.
pub const MAX_LAPS: usize = 20;
/// How many alarms the state holds.
pub const MAX_ALARMS: usize = 6;

/// What counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Timer,
    Pomodoro,
    Stopwatch,
}

/// Where a session is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Run {
    #[default]
    Running,
    Paused,
    /// The length has run out and the call goes on until it is dismissed.
    Ended,
}

/// The stretch a Pomodoro is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Focus,
    Break,
}

/// The one session that counts: a timer, a Pomodoro or a stopwatch.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub kind: Kind,
    pub run: Run,
    /// The length of the stretch in progress, in milliseconds: the ring's whole turn. Zero for a
    /// stopwatch.
    pub total_ms: u64,
    /// Running timer or Pomodoro: the instant the stretch ends.
    pub deadline: Option<i64>,
    /// Paused timer or Pomodoro: what is left. Stopwatch: what it had counted before the run it is
    /// in began.
    pub rest_ms: u64,
    /// Running stopwatch: the instant the run in progress began.
    pub since: Option<i64>,
    pub phase: Phase,
    /// The Pomodoro's round, from 1.
    pub round: u32,
    pub rounds: u32,
    /// The lengths of the Pomodoro's stretches, in minutes, for the line that names the next.
    pub focus_min: u32,
    pub break_min: u32,
    /// The stopwatch's laps, in milliseconds since zero, oldest first.
    pub laps: Vec<u64>,
}

impl Session {
    /// What is left of the stretch at `now`, in milliseconds. Zero for an ended session and for a
    /// stopwatch.
    pub fn remaining_ms(&self, now: i64) -> u64 {
        match (self.kind, self.run) {
            (Kind::Stopwatch, _) | (_, Run::Ended) => 0,
            (_, Run::Paused) => self.rest_ms,
            (_, Run::Running) => self
                .deadline
                .map_or(self.rest_ms, |deadline| (deadline - now).max(0) as u64),
        }
    }

    /// What the stopwatch has counted at `now`, in milliseconds.
    pub fn elapsed_ms(&self, now: i64) -> u64 {
        match (self.run, self.since) {
            (Run::Running, Some(since)) => self.rest_ms + (now - since).max(0) as u64,
            _ => self.rest_ms,
        }
    }

    /// The share of the ring that is left, 0–1 (a stopwatch has none: 0).
    pub fn fraction(&self, now: i64) -> f32 {
        if self.total_ms == 0 {
            return 0.;
        }
        (self.remaining_ms(now) as f64 / self.total_ms as f64).clamp(0., 1.) as f32
    }

    /// Whether the clock of the Bar must tick for it: it counts.
    pub fn counts(&self) -> bool {
        self.run == Run::Running
    }

    /// How long until the figure it shows changes, in milliseconds, at `now`: a countdown shows
    /// whole seconds rounded up, a stopwatch whole seconds rounded down (`tenths`: a tenth of a
    /// second, the stopwatch of the Flyout). The tick that follows the figure, not the wall clock,
    /// so that a figure never lags by up to a second.
    pub fn next_change_ms(&self, now: i64, tenths: bool) -> u64 {
        if self.kind == Kind::Stopwatch {
            let step = if tenths { 100 } else { 1000 };
            return step - self.elapsed_ms(now) % step;
        }
        let left = self.remaining_ms(now);
        if left == 0 {
            1000
        } else {
            (left - 1) % 1000 + 1
        }
    }

    /// Whether it calls: the length has run out.
    pub fn calls(&self) -> bool {
        self.run == Run::Ended
    }
}

/// How an alarm comes back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    /// At the next time the clock says it, and then off.
    #[default]
    Once,
    /// Monday to Friday.
    Weekdays,
    Daily,
}

impl Repeat {
    pub const ALL: [Self; 3] = [Self::Once, Self::Weekdays, Self::Daily];

    pub fn label(self) -> &'static str {
        match self {
            Self::Once => "Once",
            Self::Weekdays => "Weekdays",
            Self::Daily => "Daily",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|repeat| repeat.key() == text)
    }

    /// The key of the command and of the file.
    pub fn key(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Weekdays => "weekdays",
            Self::Daily => "daily",
        }
    }
}

/// A simple alarm.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alarm {
    pub id: u32,
    pub hour: u8,
    pub minute: u8,
    pub repeat: Repeat,
    pub enabled: bool,
    /// The next time it rings, while it is on.
    pub next: Option<i64>,
}

impl Alarm {
    /// `07:30`.
    pub fn time(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

/// The alarm that rings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ringing {
    pub hour: u8,
    pub minute: u8,
}

impl Ringing {
    pub fn time(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

/// Payload of [`TOPIC`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimerStatus {
    pub session: Option<Session>,
    pub alarms: Vec<Alarm>,
    pub ringing: Option<Ringing>,
}

impl TimerStatus {
    /// Reads a payload; `None` for anything that is not an object.
    pub fn from_payload(payload: &Value) -> Option<Self> {
        serde_json::from_value(payload.clone()).ok()
    }

    /// Whether the clock of a Bar must tick at 1 Hz for it: something counts.
    pub fn counts(&self) -> bool {
        self.session.as_ref().is_some_and(Session::counts)
    }

    /// Whether something calls: an ended session, or an alarm that rings.
    pub fn calls(&self) -> bool {
        self.ringing.is_some() || self.session.as_ref().is_some_and(Session::calls)
    }

    /// The next alarm that is on.
    pub fn next_alarm(&self) -> Option<&Alarm> {
        self.alarms
            .iter()
            .filter(|alarm| alarm.enabled)
            .filter_map(|alarm| alarm.next.map(|next| (next, alarm)))
            .min_by_key(|(next, _)| *next)
            .map(|(_, alarm)| alarm)
    }
}

/// `12:41` under an hour, `1:02:41` over it: whole seconds, rounded up, so that a figure never
/// reads zero before the end.
pub fn clock_text(remaining_ms: u64) -> String {
    let seconds = remaining_ms.div_ceil(1000);
    figures(seconds)
}

/// The same for a stopwatch, which counts up: whole seconds, rounded down.
pub fn elapsed_text(elapsed_ms: u64) -> String {
    figures(elapsed_ms / 1000)
}

/// `03:12.4`: the stopwatch of the Flyout, with its tenths.
pub fn tenths_text(elapsed_ms: u64) -> String {
    format!("{}.{}", figures(elapsed_ms / 1000), elapsed_ms % 1000 / 100)
}

fn figures(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// The presets of a Module's options: whole minutes within bounds, distinct, at most
/// [`MAX_PRESETS`], in the order given. The defaults if none is valid.
pub fn presets_of(options: &Value) -> Vec<u32> {
    let mut presets: Vec<u32> = Vec::new();
    if let Some(list) = options.get("timer_presets").and_then(Value::as_array) {
        for item in list {
            let minutes = item
                .as_u64()
                .or_else(|| item.as_str().and_then(|text| text.trim().parse().ok()));
            if let Some(minutes) = minutes
                .filter(|minutes| {
                    (u64::from(MIN_MINUTES)..=u64::from(MAX_MINUTES)).contains(minutes)
                })
                .map(|minutes| minutes as u32)
                && !presets.contains(&minutes)
                && presets.len() < MAX_PRESETS
            {
                presets.push(minutes);
            }
        }
    }
    if presets.is_empty() {
        DEFAULT_PRESETS.to_vec()
    } else {
        presets
    }
}

fn bounded(options: &Value, key: &str, default: u32, (low, high): (u32, u32)) -> u32 {
    options
        .get(key)
        .and_then(Value::as_u64)
        .map_or(default, |value| {
            value.clamp(u64::from(low), u64::from(high)) as u32
        })
}

/// The Pomodoro of a Module's options: minutes of focus, minutes of break, rounds.
pub fn pomodoro_of(options: &Value) -> (u32, u32, u32) {
    (
        bounded(options, "pomodoro_focus", DEFAULT_FOCUS, FOCUS_RANGE),
        bounded(options, "pomodoro_break", DEFAULT_BREAK, BREAK_RANGE),
        bounded(options, "pomodoro_rounds", DEFAULT_ROUNDS, ROUNDS_RANGE),
    )
}

/// What the chip shows of a counting session (`timer_chip`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChipMode {
    /// The ring and the remaining time after the clock.
    #[default]
    Remaining,
    /// The ring alone.
    Ring,
    /// Nothing: the clock stays the clock.
    None,
}

impl ChipMode {
    pub fn parse(options: &Value) -> Self {
        match options.get("timer_chip").and_then(Value::as_str) {
            Some("ring") => Self::Ring,
            Some("none") => Self::None,
            _ => Self::Remaining,
        }
    }
}

/// Whether the end of a session or an alarm plays a sound (`timer_sound`, on by default).
pub fn sound_of(options: &Value) -> bool {
    options.get("timer_sound").and_then(Value::as_bool) != Some(false)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn running(deadline: i64, total_ms: u64) -> Session {
        Session {
            kind: Kind::Timer,
            run: Run::Running,
            total_ms,
            deadline: Some(deadline),
            ..Session::default()
        }
    }

    #[test]
    fn a_running_session_counts_down_to_its_deadline_and_a_paused_one_holds() {
        let session = running(100_000, 60_000);
        assert_eq!(session.remaining_ms(40_000), 60_000);
        assert_eq!(session.remaining_ms(99_000), 1_000);
        assert_eq!(session.remaining_ms(120_000), 0, "never below zero");
        assert!((session.fraction(70_000) - 0.5).abs() < 1e-6);
        assert!(session.counts() && !session.calls());
        let paused = Session {
            run: Run::Paused,
            deadline: None,
            rest_ms: 25_000,
            ..session.clone()
        };
        assert_eq!(paused.remaining_ms(1), 25_000);
        assert_eq!(paused.remaining_ms(10_000_000), 25_000);
        assert!(!paused.counts());
        let ended = Session {
            run: Run::Ended,
            ..session
        };
        assert_eq!(ended.remaining_ms(0), 0);
        assert!(ended.calls() && !ended.counts());
    }

    #[test]
    fn a_stopwatch_adds_the_run_in_progress_to_what_it_had() {
        let stopwatch = Session {
            kind: Kind::Stopwatch,
            run: Run::Running,
            rest_ms: 5_000,
            since: Some(10_000),
            ..Session::default()
        };
        assert_eq!(stopwatch.elapsed_ms(13_000), 8_000);
        assert_eq!(stopwatch.remaining_ms(13_000), 0);
        assert_eq!(stopwatch.fraction(13_000), 0.);
        let paused = Session {
            run: Run::Paused,
            since: None,
            ..stopwatch
        };
        assert_eq!(paused.elapsed_ms(99_000), 5_000);
    }

    #[test]
    fn a_tick_waits_for_the_next_change_of_the_figure_not_for_the_wall_clock() {
        let timer = running(100_000, 100_000);
        // 1.5 s left shows 00:02 and shows 00:01 in half a second.
        assert_eq!(timer.next_change_ms(98_500, false), 500);
        // Exactly 1 s left shows 00:01 for a whole second more.
        assert_eq!(timer.next_change_ms(99_000, false), 1000);
        assert_eq!(timer.next_change_ms(98_999, false), 1);
        assert_eq!(timer.next_change_ms(100_000, false), 1000);
        let stopwatch = Session {
            kind: Kind::Stopwatch,
            run: Run::Running,
            rest_ms: 1_250,
            since: Some(0),
            ..Session::default()
        };
        assert_eq!(stopwatch.next_change_ms(0, false), 750);
        assert_eq!(stopwatch.next_change_ms(0, true), 50);
        assert_eq!(stopwatch.next_change_ms(750, false), 1000);
    }

    #[test]
    fn the_figures_round_the_countdown_up_and_the_stopwatch_down() {
        assert_eq!(clock_text(761_000), "12:41");
        assert_eq!(clock_text(760_001), "12:41");
        assert_eq!(clock_text(1), "00:01");
        assert_eq!(clock_text(0), "00:00");
        assert_eq!(clock_text(3_761_000), "1:02:41");
        assert_eq!(elapsed_text(192_900), "03:12");
        assert_eq!(tenths_text(192_450), "03:12.4");
        assert_eq!(tenths_text(0), "00:00.0");
    }

    #[test]
    fn the_status_reads_with_defaults_and_ignores_what_it_does_not_know() {
        let status = TimerStatus::from_payload(&json!({
            "session": { "kind": "pomodoro", "phase": "break", "round": 2, "future": 1 },
            "alarms": [{ "id": 3, "hour": 7, "minute": 30, "repeat": "weekdays", "enabled": true, "next": 50 }],
            "other": true
        }))
        .unwrap();
        let session = status.session.as_ref().unwrap();
        assert_eq!(
            (session.kind, session.phase, session.round),
            (Kind::Pomodoro, Phase::Break, 2)
        );
        assert_eq!(session.run, Run::Running);
        assert_eq!(status.alarms[0].time(), "07:30");
        assert_eq!(status.next_alarm().map(|alarm| alarm.id), Some(3));
        assert_eq!(
            TimerStatus::from_payload(&json!({})),
            Some(TimerStatus::default())
        );
        assert_eq!(TimerStatus::from_payload(&json!("nope")), None);
        assert!(!TimerStatus::default().counts() && !TimerStatus::default().calls());
    }

    #[test]
    fn the_next_alarm_is_the_soonest_one_that_is_on() {
        let alarm = |id, next, enabled| Alarm {
            id,
            next,
            enabled,
            ..Alarm::default()
        };
        let status = TimerStatus {
            alarms: vec![
                alarm(1, Some(900), true),
                alarm(2, Some(100), false),
                alarm(3, Some(300), true),
                alarm(4, None, true),
            ],
            ..TimerStatus::default()
        };
        assert_eq!(status.next_alarm().map(|alarm| alarm.id), Some(3));
    }

    #[test]
    fn presets_are_whole_minutes_within_bounds_distinct_and_at_most_six() {
        assert_eq!(presets_of(&json!({})), DEFAULT_PRESETS);
        assert_eq!(
            presets_of(
                &json!({ "timer_presets": [3, "10", 3, 0, 721, "x", 7.5, 720, 1, 2, 4, 6] })
            ),
            [3, 10, 720, 1, 2, 4]
        );
        assert_eq!(presets_of(&json!({ "timer_presets": [] })), DEFAULT_PRESETS);
        assert_eq!(
            presets_of(&json!({ "timer_presets": "5" })),
            DEFAULT_PRESETS
        );
    }

    #[test]
    fn the_pomodoro_and_the_chip_read_their_options_within_bounds() {
        assert_eq!(pomodoro_of(&json!({})), (25, 5, 4));
        assert_eq!(
            pomodoro_of(
                &json!({ "pomodoro_focus": 1, "pomodoro_break": 99, "pomodoro_rounds": 20 })
            ),
            (5, 30, 12)
        );
        assert_eq!(ChipMode::parse(&json!({})), ChipMode::Remaining);
        assert_eq!(
            ChipMode::parse(&json!({ "timer_chip": "ring" })),
            ChipMode::Ring
        );
        assert_eq!(
            ChipMode::parse(&json!({ "timer_chip": "none" })),
            ChipMode::None
        );
        assert_eq!(
            ChipMode::parse(&json!({ "timer_chip": "x" })),
            ChipMode::Remaining
        );
        assert!(sound_of(&json!({})));
        assert!(!sound_of(&json!({ "timer_sound": false })));
    }

    #[test]
    fn the_methods_are_the_commands_of_the_namespace_of_the_module() {
        use crate::bar_modules::{module_command, parse_module_command};
        use crate::module_detail::DetailModule;
        for (method, name) in [
            (method::START_TIMER, command::START_TIMER),
            (method::START_POMODORO, command::START_POMODORO),
            (method::START_STOPWATCH, command::START_STOPWATCH),
            (method::PAUSE, command::PAUSE),
            (method::RESUME, command::RESUME),
            (method::STOP, command::STOP),
            (method::SKIP, command::SKIP),
            (method::EXTEND, command::EXTEND),
            (method::RESTART, command::RESTART),
            (method::DISMISS, command::DISMISS),
            (method::LAP, command::LAP),
            (method::ADD_ALARM, command::ADD_ALARM),
            (method::UPDATE_ALARM, command::UPDATE_ALARM),
            (method::REMOVE_ALARM, command::REMOVE_ALARM),
            (method::DISMISS_ALARM, command::DISMISS_ALARM),
            (method::OPEN_CLOCK, command::OPEN_CLOCK),
        ] {
            assert_eq!(method, module_command("datetime", name));
            assert_eq!(
                parse_module_command(method),
                Some((DetailModule::Datetime, name))
            );
        }
        assert_eq!(DetailModule::Datetime.slug(), TOPIC);
    }

    #[test]
    fn a_repeat_round_trips_by_its_key() {
        for repeat in Repeat::ALL {
            assert_eq!(Repeat::parse(repeat.key()), Some(repeat));
        }
        assert_eq!(Repeat::parse("weekly"), None);
    }
}
