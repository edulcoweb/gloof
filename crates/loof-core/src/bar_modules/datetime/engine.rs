//! The state of the timer, the Pomodoro, the stopwatch and the alarms, and what every command and
//! every deadline does to it. Pure: the instant is a parameter and the time zone is a trait, so
//! that the whole behaviour is tested without a clock, a thread or a toast.
//!
//! Every moment in it is an absolute instant (milliseconds since 1970, UTC). Nothing counts down:
//! the remaining time is the deadline minus the clock, so a sleep of the computer, a restart of the
//! core or a change of Bar changes nothing about when a timer ends.

use loof_ipc::datetime::{
    Alarm, Kind, MAX_ALARMS, MAX_LAPS, Phase, Repeat, Ringing, Run, Session, TimerStatus,
};
use serde::{Deserialize, Serialize};

use super::super::weather::zone::{Local, civil_from_days, days_from_civil};

/// An alarm that comes due this long after its time, or less, still rings: a computer that slept
/// through it wakes up to it. Later than that it is too late to be of use, and it is skipped.
pub(super) const GRACE_MS: i64 = 15 * 60 * 1000;

/// The most a custom or an extended timer may reach, in milliseconds.
const MAX_TIMER_MS: u64 = 720 * 60 * 1000;

/// The time of this computer.
pub(super) trait Zone: Send + Sync {
    /// The date and the clock of `epoch_ms` here.
    fn local(&self, epoch_ms: i64) -> Local;
    /// The instant of a date and a clock here; `None` for one the zone cannot place.
    fn instant(&self, date: (i32, u32, u32), hour: u32, minute: u32) -> Option<i64>;
}

/// What the end of something says, as a notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Notice {
    pub title: String,
    pub body: String,
    pub sound: bool,
}

/// What survives a restart of the core.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Saved {
    pub session: Option<Session>,
    /// Whether the end of the session plays a sound: the option of the Bar that started it.
    pub sound: bool,
    pub alarms: Vec<Stored>,
    pub next_id: u32,
}

/// An alarm and the sound of its ring.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Stored {
    #[serde(flatten)]
    pub alarm: Alarm,
    pub sound: bool,
}

/// The state, and the call of an alarm that rings (which a restart forgets).
#[derive(Debug, Default)]
pub(super) struct Engine {
    saved: Saved,
    ringing: Option<Ringing>,
}

fn minutes_text(milliseconds: u64) -> String {
    let minutes = milliseconds / 60_000;
    if minutes >= 1 && milliseconds.is_multiple_of(60_000) {
        format!("{minutes} min")
    } else {
        loof_ipc::datetime::clock_text(milliseconds)
    }
}

impl Engine {
    pub(super) fn from_saved(saved: Saved) -> Self {
        Self {
            saved,
            ringing: None,
        }
    }

    pub(super) fn saved(&self) -> &Saved {
        &self.saved
    }

    /// What the topic carries.
    pub(super) fn status(&self) -> TimerStatus {
        TimerStatus {
            session: self.saved.session.clone(),
            alarms: self
                .saved
                .alarms
                .iter()
                .map(|stored| stored.alarm.clone())
                .collect(),
            ringing: self.ringing.clone(),
        }
    }

    // ── Sessions ────────────────────────────────────────────────────────────────────────────

    /// A timer of `milliseconds`, replacing any session.
    pub(super) fn start_timer(&mut self, now: i64, milliseconds: u64, sound: bool) {
        let total = milliseconds.clamp(1000, MAX_TIMER_MS);
        self.saved.sound = sound;
        self.saved.session = Some(Session {
            kind: Kind::Timer,
            run: Run::Running,
            total_ms: total,
            deadline: Some(now + total as i64),
            ..Session::default()
        });
    }

    /// A Pomodoro from the start of its first focus.
    pub(super) fn start_pomodoro(
        &mut self,
        now: i64,
        focus_min: u32,
        break_min: u32,
        rounds: u32,
        sound: bool,
    ) {
        let (focus_min, break_min, rounds) = (focus_min.max(1), break_min.max(1), rounds.max(1));
        let total = u64::from(focus_min) * 60_000;
        self.saved.sound = sound;
        self.saved.session = Some(Session {
            kind: Kind::Pomodoro,
            run: Run::Running,
            total_ms: total,
            deadline: Some(now + total as i64),
            phase: Phase::Focus,
            round: 1,
            rounds,
            focus_min,
            break_min,
            ..Session::default()
        });
    }

    pub(super) fn start_stopwatch(&mut self, now: i64) {
        self.saved.session = Some(Session {
            kind: Kind::Stopwatch,
            run: Run::Running,
            since: Some(now),
            ..Session::default()
        });
    }

    pub(super) fn pause(&mut self, now: i64) {
        let Some(session) = self.saved.session.as_mut() else {
            return;
        };
        if session.run != Run::Running {
            return;
        }
        if session.kind == Kind::Stopwatch {
            session.rest_ms = session.elapsed_ms(now);
            session.since = None;
        } else {
            session.rest_ms = session.remaining_ms(now);
            session.deadline = None;
        }
        session.run = Run::Paused;
    }

    pub(super) fn resume(&mut self, now: i64) {
        let Some(session) = self.saved.session.as_mut() else {
            return;
        };
        if session.run != Run::Paused {
            return;
        }
        if session.kind == Kind::Stopwatch {
            session.since = Some(now);
        } else {
            session.deadline = Some(now + session.rest_ms as i64);
            session.rest_ms = 0;
        }
        session.run = Run::Running;
    }

    pub(super) fn stop(&mut self) {
        self.saved.session = None;
    }

    /// The Pomodoro goes to its next stretch at once; the final focus ends it.
    pub(super) fn skip(&mut self, now: i64) {
        let Some(session) = self.saved.session.as_mut() else {
            return;
        };
        if session.kind != Kind::Pomodoro || session.run == Run::Ended {
            return;
        }
        advance(session, now);
    }

    /// Adds `seconds` to a timer: to what is left of a running or paused one, and as a new start
    /// to one that has ended.
    pub(super) fn extend(&mut self, now: i64, seconds: u32) {
        let added = u64::from(seconds) * 1000;
        let Some(session) = self.saved.session.as_mut() else {
            return;
        };
        if session.kind != Kind::Timer || added == 0 {
            return;
        }
        match session.run {
            Run::Running => {
                let left = session.remaining_ms(now) + added;
                if left <= MAX_TIMER_MS {
                    session.deadline = Some(now + left as i64);
                    session.total_ms += added;
                }
            }
            Run::Paused => {
                if session.rest_ms + added <= MAX_TIMER_MS {
                    session.rest_ms += added;
                    session.total_ms += added;
                }
            }
            Run::Ended => {
                session.run = Run::Running;
                session.total_ms = added;
                session.deadline = Some(now + added as i64);
            }
        }
    }

    /// An ended timer or Pomodoro starts again with the same lengths.
    pub(super) fn restart(&mut self, now: i64) {
        let Some(session) = self.saved.session.as_ref() else {
            return;
        };
        if session.run != Run::Ended {
            return;
        }
        let sound = self.saved.sound;
        match session.kind {
            Kind::Timer => self.start_timer(now, session.total_ms, sound),
            Kind::Pomodoro => {
                let (focus, rest, rounds) = (session.focus_min, session.break_min, session.rounds);
                self.start_pomodoro(now, focus, rest, rounds, sound);
            }
            Kind::Stopwatch => {}
        }
    }

    /// The call of an end stops, and the ended session goes with it.
    pub(super) fn dismiss(&mut self) {
        if self
            .saved
            .session
            .as_ref()
            .is_some_and(|session| session.run == Run::Ended)
        {
            self.saved.session = None;
        }
    }

    pub(super) fn lap(&mut self, now: i64) {
        let Some(session) = self.saved.session.as_mut() else {
            return;
        };
        if session.kind != Kind::Stopwatch {
            return;
        }
        let elapsed = session.elapsed_ms(now);
        session.laps.push(elapsed);
        if session.laps.len() > MAX_LAPS {
            session.laps.remove(0);
        }
    }

    // ── Alarms ──────────────────────────────────────────────────────────────────────────────

    pub(super) fn add_alarm(
        &mut self,
        now: i64,
        zone: &dyn Zone,
        (hour, minute): (u8, u8),
        repeat: Repeat,
        sound: bool,
    ) -> Result<u32, String> {
        if hour > 23 || minute > 59 {
            return Err(
                "datetime: an alarm is at an hour from 0 to 23 and a minute from 0 to 59".into(),
            );
        }
        if self.saved.alarms.len() >= MAX_ALARMS {
            return Err(format!("datetime: at most {MAX_ALARMS} alarms"));
        }
        let highest = self
            .saved
            .alarms
            .iter()
            .map(|stored| stored.alarm.id)
            .max()
            .unwrap_or(0);
        self.saved.next_id = self.saved.next_id.max(highest) + 1;
        let id = self.saved.next_id;
        let mut alarm = Alarm {
            id,
            hour,
            minute,
            repeat,
            enabled: true,
            next: None,
        };
        alarm.next = next_fire(&alarm, now, zone);
        self.saved.alarms.push(Stored { alarm, sound });
        Ok(id)
    }

    pub(super) fn update_alarm(
        &mut self,
        now: i64,
        zone: &dyn Zone,
        id: u32,
        change: AlarmChange,
    ) -> Result<(), String> {
        let stored = self
            .saved
            .alarms
            .iter_mut()
            .find(|stored| stored.alarm.id == id)
            .ok_or_else(|| format!("datetime: no alarm {id}"))?;
        let alarm = &mut stored.alarm;
        let hour = change.hour.unwrap_or(alarm.hour);
        let minute = change.minute.unwrap_or(alarm.minute);
        if hour > 23 || minute > 59 {
            return Err(
                "datetime: an alarm is at an hour from 0 to 23 and a minute from 0 to 59".into(),
            );
        }
        alarm.hour = hour;
        alarm.minute = minute;
        alarm.repeat = change.repeat.unwrap_or(alarm.repeat);
        alarm.enabled = change.enabled.unwrap_or(alarm.enabled);
        if let Some(sound) = change.sound {
            stored.sound = sound;
        }
        // Whatever changed, it next rings from now.
        stored.alarm.next = next_fire(&stored.alarm, now, zone);
        Ok(())
    }

    pub(super) fn remove_alarm(&mut self, id: u32) -> Result<(), String> {
        let before = self.saved.alarms.len();
        self.saved.alarms.retain(|stored| stored.alarm.id != id);
        if self.saved.alarms.len() == before {
            return Err(format!("datetime: no alarm {id}"));
        }
        Ok(())
    }

    pub(super) fn dismiss_alarm(&mut self) {
        self.ringing = None;
    }

    // ── Time ────────────────────────────────────────────────────────────────────────────────

    /// What has come due at `now`: the end of the session's stretch, the alarms. Returns what to
    /// tell the person. A Pomodoro that comes back after a long sleep passes one stretch per step:
    /// the next one starts from now.
    pub(super) fn step(&mut self, now: i64, zone: &dyn Zone) -> Vec<Notice> {
        let mut notices = Vec::new();
        let sound = self.saved.sound;
        if let Some(session) = self.saved.session.as_mut()
            && session.run == Run::Running
            && session.kind != Kind::Stopwatch
            && session.deadline.is_some_and(|deadline| deadline <= now)
        {
            let (title, body) = advance(session, now);
            notices.push(Notice { title, body, sound });
        }
        for stored in &mut self.saved.alarms {
            let alarm = &mut stored.alarm;
            let Some(next) = alarm.next.filter(|_| alarm.enabled) else {
                continue;
            };
            if next > now {
                continue;
            }
            if now - next <= GRACE_MS {
                self.ringing = Some(Ringing {
                    hour: alarm.hour,
                    minute: alarm.minute,
                });
                notices.push(Notice {
                    title: "Alarm".into(),
                    body: alarm.time(),
                    sound: stored.sound,
                });
            }
            if alarm.repeat == Repeat::Once {
                alarm.enabled = false;
                alarm.next = None;
            } else {
                alarm.next = next_fire(alarm, now, zone);
            }
        }
        notices
    }

    /// The next instant something comes due, if anything does.
    pub(super) fn next_deadline(&self) -> Option<i64> {
        let session = self
            .saved
            .session
            .as_ref()
            .filter(|session| session.run == Run::Running && session.kind != Kind::Stopwatch)
            .and_then(|session| session.deadline);
        let alarms = self
            .saved
            .alarms
            .iter()
            .filter(|stored| stored.alarm.enabled)
            .filter_map(|stored| stored.alarm.next);
        session.into_iter().chain(alarms).min()
    }

    /// After a restart: an alarm that is on and has no next one gets it from `now`. One that kept
    /// its stored instant keeps it, so that an alarm that came due while the core was away still
    /// rings (within [`GRACE_MS`]).
    pub(super) fn revive(&mut self, now: i64, zone: &dyn Zone) {
        for stored in &mut self.saved.alarms {
            let alarm = &mut stored.alarm;
            if !alarm.enabled {
                alarm.next = None;
            } else if alarm.next.is_none() {
                alarm.next = next_fire(alarm, now, zone);
            }
        }
    }
}

/// A change to an alarm: what is absent stays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct AlarmChange {
    pub hour: Option<u8>,
    pub minute: Option<u8>,
    pub repeat: Option<Repeat>,
    pub enabled: Option<bool>,
    pub sound: Option<bool>,
}

/// The end of the stretch a timer or a Pomodoro is in: a timer ends; a Pomodoro goes to its next
/// stretch, and the final focus ends it. Returns the notification's words.
fn advance(session: &mut Session, now: i64) -> (String, String) {
    fn end(session: &mut Session, title: &str, body: String) -> (String, String) {
        session.run = Run::Ended;
        session.deadline = None;
        session.rest_ms = 0;
        (title.to_owned(), body)
    }
    fn begin(session: &mut Session, now: i64, phase: Phase, minutes: u32) {
        session.phase = phase;
        session.total_ms = u64::from(minutes) * 60_000;
        session.deadline = Some(now + session.total_ms as i64);
        session.run = Run::Running;
        session.rest_ms = 0;
    }
    if session.kind == Kind::Timer {
        let body = minutes_text(session.total_ms);
        return end(session, "Timer ended", body);
    }
    match session.phase {
        Phase::Focus if session.round >= session.rounds => {
            let rounds = session.rounds;
            let word = if rounds == 1 { "round" } else { "rounds" };
            end(session, "Pomodoro complete", format!("{rounds} {word}"))
        }
        Phase::Focus => {
            let minutes = session.break_min;
            begin(session, now, Phase::Break, minutes);
            ("Break time".into(), format!("{minutes} min"))
        }
        Phase::Break => {
            session.round += 1;
            let minutes = session.focus_min;
            begin(session, now, Phase::Focus, minutes);
            (
                "Focus time".into(),
                format!(
                    "Round {} of {} · {minutes} min",
                    session.round, session.rounds
                ),
            )
        }
    }
}

/// The next time `alarm` rings after `after`, in `zone`: today if its time has not come, else the
/// next day its repeat allows. `None` for an alarm that is off.
pub(super) fn next_fire(alarm: &Alarm, after: i64, zone: &dyn Zone) -> Option<i64> {
    if !alarm.enabled {
        return None;
    }
    let today = zone.local(after);
    let first = days_from_civil(today.year, today.month, today.day);
    // A week and a day always hold the next weekday, and room for a local time the zone skips.
    (0..9).find_map(|offset| {
        let (year, month, day) = civil_from_days(first + offset);
        // 1970-01-01 was a Thursday; 0 is Sunday.
        let weekday = (first + offset + 4).rem_euclid(7);
        let allowed = match alarm.repeat {
            Repeat::Once | Repeat::Daily => true,
            Repeat::Weekdays => (1..=5).contains(&weekday),
        };
        if !allowed {
            return None;
        }
        zone.instant(
            (year, month, day),
            u32::from(alarm.hour),
            u32::from(alarm.minute),
        )
        .filter(|instant| *instant > after)
    })
}

#[cfg(test)]
mod tests {
    use super::super::super::weather::zone::{epoch_of, utc};
    use super::*;

    /// A zone at a fixed offset from UTC, in minutes.
    struct Fixed(i64);

    impl Zone for Fixed {
        fn local(&self, epoch_ms: i64) -> Local {
            utc(epoch_ms.div_euclid(1000) + self.0 * 60)
        }

        fn instant(
            &self,
            (year, month, day): (i32, u32, u32),
            hour: u32,
            minute: u32,
        ) -> Option<i64> {
            Some((epoch_of(year, month, day, hour, minute) - self.0 * 60) * 1000)
        }
    }

    const UTC: Fixed = Fixed(0);

    fn at(day: u32, hour: u32, minute: u32) -> i64 {
        epoch_of(2026, 10, day, hour, minute) * 1000
    }

    fn session(engine: &Engine) -> &Session {
        engine.saved.session.as_ref().unwrap()
    }

    #[test]
    fn a_timer_ends_at_its_deadline_and_calls_until_it_is_dismissed() {
        let mut engine = Engine::default();
        engine.start_timer(1_000, 25 * 60_000, true);
        assert_eq!(session(&engine).deadline, Some(1_000 + 1_500_000));
        assert_eq!(engine.next_deadline(), Some(1_501_000));
        assert!(engine.step(1_000_000, &UTC).is_empty());
        let notices = engine.step(1_501_000, &UTC);
        assert_eq!(
            notices,
            [Notice {
                title: "Timer ended".into(),
                body: "25 min".into(),
                sound: true
            }]
        );
        assert!(session(&engine).calls());
        assert_eq!(
            engine.next_deadline(),
            None,
            "an ended timer waits for no one"
        );
        assert!(engine.step(9_999_999, &UTC).is_empty(), "it ends once");
        engine.dismiss();
        assert_eq!(engine.saved.session, None);
    }

    #[test]
    fn the_sound_is_the_one_the_session_was_started_with() {
        let mut engine = Engine::default();
        engine.start_timer(0, 60_000, false);
        assert!(!engine.step(60_000, &UTC)[0].sound);
    }

    #[test]
    fn pausing_keeps_what_is_left_and_resuming_makes_it_a_new_deadline() {
        let mut engine = Engine::default();
        engine.start_timer(0, 100_000, true);
        engine.pause(30_000);
        let paused = session(&engine).clone();
        assert_eq!(
            (paused.run, paused.deadline, paused.rest_ms),
            (Run::Paused, None, 70_000)
        );
        assert_eq!(engine.next_deadline(), None, "a paused timer arms nothing");
        engine.pause(40_000);
        assert_eq!(
            session(&engine).rest_ms,
            70_000,
            "a second pause changes nothing"
        );
        engine.resume(500_000);
        assert_eq!(session(&engine).deadline, Some(570_000));
        assert_eq!(
            session(&engine).total_ms,
            100_000,
            "the ring keeps its turn"
        );
        engine.resume(600_000);
        assert_eq!(
            session(&engine).deadline,
            Some(570_000),
            "resuming a running timer does nothing"
        );
    }

    #[test]
    fn extending_adds_to_what_is_left_and_restarts_an_ended_timer() {
        let mut engine = Engine::default();
        engine.start_timer(0, 60_000, true);
        engine.extend(20_000, 60);
        let running = session(&engine).clone();
        assert_eq!(running.deadline, Some(120_000));
        assert_eq!(running.total_ms, 120_000);
        engine.pause(30_000);
        engine.extend(31_000, 60);
        assert_eq!(session(&engine).rest_ms, 150_000);
        engine.resume(40_000);
        engine.step(190_000, &UTC);
        assert!(session(&engine).calls());
        engine.extend(200_000, 60);
        let again = session(&engine).clone();
        assert_eq!(
            (again.run, again.total_ms, again.deadline),
            (Run::Running, 60_000, Some(260_000))
        );
        engine.start_stopwatch(0);
        engine.extend(10, 60);
        assert_eq!(
            session(&engine).kind,
            Kind::Stopwatch,
            "a stopwatch cannot be extended"
        );
    }

    #[test]
    fn a_timer_cannot_be_extended_past_twelve_hours() {
        let mut engine = Engine::default();
        engine.start_timer(0, 719 * 60_000, true);
        engine.extend(0, 120);
        assert_eq!(
            session(&engine).deadline,
            Some(719 * 60_000),
            "the extension is refused"
        );
        engine.start_timer(0, 99_999 * 60_000, true);
        assert_eq!(session(&engine).total_ms, 720 * 60_000);
    }

    #[test]
    fn restarting_an_ended_timer_replays_its_length() {
        let mut engine = Engine::default();
        engine.start_timer(0, 90_000, true);
        engine.restart(10);
        assert_eq!(
            session(&engine).deadline,
            Some(90_000),
            "a running timer is not restarted"
        );
        engine.step(90_000, &UTC);
        engine.restart(100_000);
        let again = session(&engine).clone();
        assert_eq!(
            (again.run, again.total_ms, again.deadline),
            (Run::Running, 90_000, Some(190_000))
        );
    }

    #[test]
    fn a_pomodoro_alternates_focus_and_break_and_ends_on_its_last_focus() {
        let mut engine = Engine::default();
        engine.start_pomodoro(0, 25, 5, 2, true);
        let first = session(&engine).clone();
        assert_eq!(
            (first.phase, first.round, first.rounds, first.total_ms),
            (Phase::Focus, 1, 2, 1_500_000)
        );
        let notices = engine.step(1_500_000, &UTC);
        assert_eq!(notices[0].title, "Break time");
        assert_eq!(notices[0].body, "5 min");
        let rest = session(&engine).clone();
        assert_eq!(
            (rest.phase, rest.round, rest.run, rest.deadline),
            (Phase::Break, 1, Run::Running, Some(1_800_000))
        );
        let notices = engine.step(1_800_000, &UTC);
        assert_eq!(notices[0].title, "Focus time");
        assert_eq!(notices[0].body, "Round 2 of 2 · 25 min");
        assert_eq!(session(&engine).round, 2);
        let notices = engine.step(3_300_000, &UTC);
        assert_eq!(notices[0].title, "Pomodoro complete");
        assert_eq!(notices[0].body, "2 rounds");
        assert!(session(&engine).calls(), "the last focus has no break");
    }

    #[test]
    fn skipping_goes_to_the_next_stretch_without_a_notice() {
        let mut engine = Engine::default();
        engine.start_pomodoro(0, 25, 5, 2, true);
        engine.skip(60_000);
        let rest = session(&engine).clone();
        assert_eq!((rest.phase, rest.deadline), (Phase::Break, Some(360_000)));
        engine.skip(100_000);
        assert_eq!(
            (session(&engine).phase, session(&engine).round),
            (Phase::Focus, 2)
        );
        engine.skip(110_000);
        assert!(session(&engine).calls(), "skipping the last focus ends it");
        engine.skip(120_000);
        assert!(session(&engine).calls());
        engine.start_timer(0, 60_000, true);
        engine.skip(10);
        assert_eq!(
            session(&engine).deadline,
            Some(60_000),
            "only a Pomodoro skips"
        );
    }

    #[test]
    fn a_restarted_pomodoro_begins_again_with_its_lengths() {
        let mut engine = Engine::default();
        engine.start_pomodoro(0, 30, 10, 1, true);
        engine.step(1_800_000, &UTC);
        assert!(session(&engine).calls());
        engine.restart(2_000_000);
        let again = session(&engine).clone();
        assert_eq!(
            (again.run, again.round, again.total_ms),
            (Run::Running, 1, 1_800_000)
        );
        assert_eq!(again.break_min, 10);
    }

    #[test]
    fn a_stopwatch_pauses_resumes_and_notes_laps() {
        let mut engine = Engine::default();
        engine.start_stopwatch(1_000);
        engine.lap(4_000);
        engine.pause(6_000);
        assert_eq!(session(&engine).elapsed_ms(99_000), 5_000);
        engine.lap(9_000);
        engine.resume(10_000);
        assert_eq!(session(&engine).elapsed_ms(12_000), 7_000);
        assert_eq!(session(&engine).laps, [3_000, 5_000]);
        assert_eq!(
            engine.next_deadline(),
            None,
            "a stopwatch needs no deadline"
        );
        assert!(engine.step(i64::MAX / 2, &UTC).is_empty());
        for n in 0..30 {
            engine.lap(20_000 + n);
        }
        assert_eq!(session(&engine).laps.len(), MAX_LAPS);
        engine.stop();
        assert_eq!(engine.saved.session, None);
    }

    #[test]
    fn a_new_session_replaces_the_one_before() {
        let mut engine = Engine::default();
        engine.start_stopwatch(0);
        engine.start_timer(5, 60_000, true);
        assert_eq!(session(&engine).kind, Kind::Timer);
        engine.start_pomodoro(5, 25, 5, 4, true);
        assert_eq!(session(&engine).kind, Kind::Pomodoro);
    }

    #[test]
    fn an_alarm_rings_at_its_next_time_and_a_once_alarm_goes_off() {
        let mut engine = Engine::default();
        let id = engine
            .add_alarm(at(28, 6, 0), &UTC, (7, 30), Repeat::Once, true)
            .unwrap();
        let alarm = engine.status().alarms[0].clone();
        assert_eq!(
            (alarm.id, alarm.next, alarm.enabled),
            (id, Some(at(28, 7, 30)), true)
        );
        assert_eq!(engine.next_deadline(), Some(at(28, 7, 30)));
        assert!(engine.step(at(28, 7, 29), &UTC).is_empty());
        let notices = engine.step(at(28, 7, 30), &UTC);
        assert_eq!(notices[0].title, "Alarm");
        assert_eq!(notices[0].body, "07:30");
        assert_eq!(
            engine.status().ringing,
            Some(Ringing {
                hour: 7,
                minute: 30
            })
        );
        let after = engine.status().alarms[0].clone();
        assert_eq!((after.enabled, after.next), (false, None));
        engine.dismiss_alarm();
        assert_eq!(engine.status().ringing, None);
    }

    #[test]
    fn an_alarm_whose_time_has_passed_rings_tomorrow() {
        let mut engine = Engine::default();
        engine
            .add_alarm(at(28, 8, 0), &UTC, (7, 30), Repeat::Daily, true)
            .unwrap();
        assert_eq!(engine.status().alarms[0].next, Some(at(29, 7, 30)));
        // At the very minute it is the next day's, not an alarm already due.
        engine
            .add_alarm(at(28, 7, 30), &UTC, (7, 30), Repeat::Once, true)
            .unwrap();
        assert_eq!(engine.status().alarms[1].next, Some(at(29, 7, 30)));
    }

    #[test]
    fn a_daily_alarm_rings_again_the_next_day() {
        let mut engine = Engine::default();
        engine
            .add_alarm(at(28, 6, 0), &UTC, (7, 30), Repeat::Daily, false)
            .unwrap();
        let notices = engine.step(at(28, 7, 30), &UTC);
        assert!(!notices[0].sound);
        let alarm = engine.status().alarms[0].clone();
        assert_eq!((alarm.enabled, alarm.next), (true, Some(at(29, 7, 30))));
    }

    #[test]
    fn a_weekday_alarm_skips_the_weekend() {
        // Friday 30 October 2026, after the time: the next Monday, 2 November.
        let mut engine = Engine::default();
        engine
            .add_alarm(at(30, 8, 0), &UTC, (7, 30), Repeat::Weekdays, true)
            .unwrap();
        assert_eq!(
            engine.status().alarms[0].next,
            Some(epoch_of(2026, 11, 2, 7, 30) * 1000)
        );
        // Thursday morning it is still the same day.
        let mut thursday = Engine::default();
        thursday
            .add_alarm(at(29, 6, 0), &UTC, (7, 30), Repeat::Weekdays, true)
            .unwrap();
        assert_eq!(thursday.status().alarms[0].next, Some(at(29, 7, 30)));
    }

    #[test]
    fn an_alarm_follows_the_zone_of_the_computer() {
        // UTC+2: 07:30 there is 05:30 UTC.
        let paris = Fixed(120);
        let mut engine = Engine::default();
        engine
            .add_alarm(at(28, 0, 0), &paris, (7, 30), Repeat::Once, true)
            .unwrap();
        assert_eq!(engine.status().alarms[0].next, Some(at(28, 5, 30)));
        // UTC-5: it is 20:00 on the 27th there at 01:00 UTC on the 28th, so 22:00 is 03:00 UTC.
        let new_york = Fixed(-300);
        let mut engine = Engine::default();
        engine
            .add_alarm(at(28, 1, 0), &new_york, (22, 0), Repeat::Once, true)
            .unwrap();
        assert_eq!(engine.status().alarms[0].next, Some(at(28, 3, 0)));
    }

    #[test]
    fn an_alarm_that_came_due_during_a_sleep_rings_late_but_one_from_long_ago_does_not() {
        let mut engine = Engine::default();
        engine
            .add_alarm(at(28, 6, 0), &UTC, (7, 30), Repeat::Daily, true)
            .unwrap();
        let notices = engine.step(at(28, 7, 44), &UTC);
        assert_eq!(notices.len(), 1, "fourteen minutes late is still of use");
        assert_eq!(engine.status().alarms[0].next, Some(at(29, 7, 30)));
        engine.dismiss_alarm();
        // The computer sleeps through the next one: hours late, skipped and scheduled again.
        let notices = engine.step(at(29, 11, 0), &UTC);
        assert!(notices.is_empty());
        assert_eq!(engine.status().ringing, None);
        assert_eq!(engine.status().alarms[0].next, Some(at(30, 7, 30)));
        let mut once = Engine::default();
        once.add_alarm(at(28, 6, 0), &UTC, (7, 30), Repeat::Once, true)
            .unwrap();
        assert!(once.step(at(28, 12, 0), &UTC).is_empty());
        assert!(
            !once.status().alarms[0].enabled,
            "a missed once alarm goes off"
        );
    }

    #[test]
    fn an_alarm_can_be_changed_switched_and_removed() {
        let mut engine = Engine::default();
        let id = engine
            .add_alarm(at(28, 6, 0), &UTC, (7, 30), Repeat::Once, true)
            .unwrap();
        engine
            .update_alarm(
                at(28, 6, 0),
                &UTC,
                id,
                AlarmChange {
                    hour: Some(9),
                    repeat: Some(Repeat::Daily),
                    ..AlarmChange::default()
                },
            )
            .unwrap();
        let alarm = engine.status().alarms[0].clone();
        assert_eq!(
            (alarm.hour, alarm.minute, alarm.repeat, alarm.next),
            (9, 30, Repeat::Daily, Some(at(28, 9, 30)))
        );
        let off = AlarmChange {
            enabled: Some(false),
            ..AlarmChange::default()
        };
        engine.update_alarm(at(28, 6, 0), &UTC, id, off).unwrap();
        assert_eq!(engine.status().alarms[0].next, None);
        assert_eq!(engine.next_deadline(), None);
        let on = AlarmChange {
            enabled: Some(true),
            ..AlarmChange::default()
        };
        engine.update_alarm(at(28, 10, 0), &UTC, id, on).unwrap();
        assert_eq!(engine.status().alarms[0].next, Some(at(29, 9, 30)));
        assert!(
            engine
                .update_alarm(0, &UTC, 99, AlarmChange::default())
                .is_err()
        );
        let late = AlarmChange {
            hour: Some(24),
            ..AlarmChange::default()
        };
        assert!(engine.update_alarm(0, &UTC, id, late).is_err());
        engine.remove_alarm(id).unwrap();
        assert!(engine.status().alarms.is_empty());
        assert!(engine.remove_alarm(id).is_err());
    }

    #[test]
    fn alarms_are_bounded_and_their_ids_are_never_reused() {
        let mut engine = Engine::default();
        assert!(
            engine
                .add_alarm(0, &UTC, (24, 0), Repeat::Once, true)
                .is_err()
        );
        assert!(
            engine
                .add_alarm(0, &UTC, (0, 60), Repeat::Once, true)
                .is_err()
        );
        let first = engine
            .add_alarm(0, &UTC, (1, 0), Repeat::Once, true)
            .unwrap();
        engine.remove_alarm(first).unwrap();
        let second = engine
            .add_alarm(0, &UTC, (1, 0), Repeat::Once, true)
            .unwrap();
        assert!(second > first);
        for _ in 1..MAX_ALARMS {
            engine
                .add_alarm(0, &UTC, (1, 0), Repeat::Once, true)
                .unwrap();
        }
        assert!(
            engine
                .add_alarm(0, &UTC, (1, 0), Repeat::Once, true)
                .is_err()
        );
    }

    #[test]
    fn the_next_deadline_is_the_soonest_of_the_session_and_the_alarms() {
        let mut engine = Engine::default();
        engine
            .add_alarm(at(28, 6, 0), &UTC, (7, 30), Repeat::Once, true)
            .unwrap();
        assert_eq!(engine.next_deadline(), Some(at(28, 7, 30)));
        engine.start_timer(at(28, 6, 0), 10 * 60_000, true);
        assert_eq!(engine.next_deadline(), Some(at(28, 6, 10)));
        engine.pause(at(28, 6, 1));
        assert_eq!(engine.next_deadline(), Some(at(28, 7, 30)));
    }

    #[test]
    fn the_state_survives_a_restart_and_an_overdue_session_ends_at_once() {
        let mut engine = Engine::default();
        engine.start_timer(0, 60_000, true);
        engine
            .add_alarm(0, &UTC, (7, 30), Repeat::Daily, true)
            .unwrap();
        let text = serde_json::to_string(engine.saved()).unwrap();
        let mut revived = Engine::from_saved(serde_json::from_str(&text).unwrap());
        revived.revive(120_000, &UTC);
        assert_eq!(revived.saved(), engine.saved());
        let notices = revived.step(120_000, &UTC);
        assert_eq!(
            notices[0].title, "Timer ended",
            "it ended while the core was away"
        );
        assert!(session(&revived).calls());
        // A file of an older core, or a damaged one, reads with defaults.
        let old: Saved = serde_json::from_str("{}").unwrap();
        assert_eq!(Engine::from_saved(old).status(), TimerStatus::default());
    }

    #[test]
    fn an_alarm_switched_off_in_the_file_has_no_next() {
        let mut saved = Saved::default();
        saved.alarms.push(Stored {
            alarm: Alarm {
                id: 1,
                hour: 7,
                minute: 0,
                enabled: false,
                next: Some(5),
                ..Alarm::default()
            },
            sound: true,
        });
        saved.alarms.push(Stored {
            alarm: Alarm {
                id: 2,
                hour: 7,
                minute: 0,
                enabled: true,
                next: None,
                ..Alarm::default()
            },
            sound: true,
        });
        let mut engine = Engine::from_saved(saved);
        engine.revive(at(28, 6, 0), &UTC);
        assert_eq!(engine.status().alarms[0].next, None);
        assert_eq!(engine.status().alarms[1].next, Some(at(28, 7, 0)));
    }
}
