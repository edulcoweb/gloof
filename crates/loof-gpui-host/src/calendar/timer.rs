//! The Timer tab of the calendar Flyout (mockup,
//! section "Timer"): quick durations, a custom one, a Pomodoro, a stopwatch and simple alarms, and,
//! while something counts, a ring with the time left and the controls of the session.
//!
//! The core holds the state (`bar_modules/datetime.rs`) and publishes it when it changes; the Bar
//! keeps its last value, which this tab reads at every frame. Nothing here counts anything: the
//! remaining time is the session's deadline minus the clock, drawn again when its figure changes
//! (one task, only while a session counts and the Flyout is open; ten times a second for the
//! stopwatch, only while the Timer tab shows it). The tab starts and stops sessions with commands
//! through the Bar's link.
//!
//! The tab is a list of rows ([`rows`]), each of a fixed height, so that the Flyout, which sizes
//! to its content, knows its height from the rows alone; and a list of the keyboard's stops
//! ([`targets`]) derived from the same rows. Both are pure and tested without a window.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, FontFeatures, FontWeight, IntoElement, Timer, div, img, prelude::*, px,
};
use loof_ipc::datetime::{
    self as ipc, Alarm, ChipMode, Kind, Phase, Repeat, Run, Session, TimerStatus,
};
use serde_json::{Value, json};

use super::{Calendar, Ink};
use crate::dock::Command;
use crate::popup::nav::{Key, Look, Press};

/// Height of a caption ("TIMER").
const CAPTION: f32 = 22.;
/// The row of quick durations.
const PRESETS: f32 = 36.;
/// A row that names a thing and offers a control: the custom length, the Pomodoro, an alarm.
const ROW: f32 = 34.;
/// The "Add alarm" row, and the line of a folded list.
const SLIM: f32 = 30.;
/// The round controls of a running session.
const CONTROLS: f32 = 48.;
/// The row of text buttons of an ended session.
const BUTTONS: f32 = 44.;
/// The stopwatch's large figure.
const BIG: f32 = 64.;
/// A lap.
const LAP: f32 = 24.;
/// Space around the ring.
const RING_MARGIN: f32 = 14.;
/// The strip of tabs: 30 px and its 6 px of margin.
pub(super) const STRIP: f32 = 36.;
/// The play circle, and the buttons beside it.
const PLAY: f32 = 36.;
const SIDE: f32 = 28.;
/// How many laps are listed.
const LAPS_SHOWN: usize = 3;

// ── Options ───────────────────────────────────────────────────────────────────────────────────

/// The timer options of a date and time module (`timer_*`, `pomodoro_*`); absent or unknown values
/// are their defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub chip: ChipMode,
    /// Minutes, 1 to 6 of them.
    pub presets: Vec<u32>,
    pub focus: u32,
    pub rest: u32,
    pub rounds: u32,
    pub sound: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self::parse(&Value::Null)
    }
}

impl Options {
    pub fn parse(options: &Value) -> Self {
        let (focus, rest, rounds) = ipc::pomodoro_of(options);
        Self {
            chip: ChipMode::parse(options),
            presets: ipc::presets_of(options),
            focus,
            rest,
            rounds,
            sound: ipc::sound_of(options),
        }
    }
}

/// What the Flyout needs to show the timer: the Bar whose chip counts, and the options.
#[derive(Clone)]
pub struct Link {
    pub bar: gpui::WeakEntity<crate::bar::Bar>,
    pub options: Options,
}

/// The tab shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Calendar,
    Timer,
}

impl Tab {
    /// The Flyout opens on the Timer while something counts or calls, else on the Calendar.
    pub fn opening(status: &TimerStatus) -> Self {
        if status.session.is_some() || status.ringing.is_some() {
            Self::Timer
        } else {
            Self::Calendar
        }
    }
}

// ── State ─────────────────────────────────────────────────────────────────────────────────────

/// An alarm being added or changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Editor {
    /// `None`: a new alarm.
    pub id: Option<u32>,
    pub hour: u8,
    pub minute: u8,
    pub repeat: Repeat,
}

/// What the tab keeps between two frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// The custom length, in minutes.
    pub custom: u32,
    /// The list of alarms is open under a session (it is folded into one row there).
    pub alarms_open: bool,
    pub editor: Option<Editor>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            custom: 20,
            alarms_open: false,
            editor: None,
        }
    }
}

/// The next length of the custom stepper: 1 minute under 10, 5 under an hour, 15 over.
pub fn step_minutes(minutes: u32, up: bool) -> u32 {
    let step = |at: u32| match at {
        0..10 => 1,
        10..60 => 5,
        _ => 15,
    };
    let next = if up {
        minutes + step(minutes)
    } else {
        minutes.saturating_sub(step(minutes.saturating_sub(1)))
    };
    next.clamp(ipc::MIN_MINUTES, ipc::MAX_MINUTES)
}

// ── Rows ──────────────────────────────────────────────────────────────────────────────────────

/// A line of the tab, drawn from the status at every frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Caption(&'static str),
    Presets,
    Custom,
    PomodoroStart,
    StopwatchStart,
    /// An alarm rings: its call, with Dismiss.
    Ringing,
    Alarm(usize),
    AddAlarm,
    /// The list of alarms, folded into one line under a session.
    AlarmsFold,
    Ring,
    Detail,
    Controls,
    Buttons,
    Big,
    Lap(usize),
    EditorTime,
    EditorRepeat,
    EditorButtons,
}

impl Row {
    pub fn height(self, ring: f32) -> f32 {
        match self {
            Self::Caption(_) => CAPTION,
            Self::Presets => PRESETS,
            Self::Custom
            | Self::PomodoroStart
            | Self::StopwatchStart
            | Self::Ringing
            | Self::Alarm(_)
            | Self::Detail
            | Self::EditorTime
            | Self::EditorRepeat => ROW,
            Self::AddAlarm | Self::AlarmsFold => SLIM,
            Self::Ring => ring + RING_MARGIN,
            Self::Controls => CONTROLS,
            Self::Buttons | Self::EditorButtons => BUTTONS,
            Self::Big => BIG,
            Self::Lap(_) => LAP,
        }
    }
}

/// The rows of the tab for this status.
pub fn rows(state: &State, status: &TimerStatus) -> Vec<Row> {
    if state.editor.is_some() {
        return vec![
            Row::Caption(if state.editor.is_some_and(|editor| editor.id.is_some()) {
                "EDIT ALARM"
            } else {
                "NEW ALARM"
            }),
            Row::EditorTime,
            Row::EditorRepeat,
            Row::EditorButtons,
        ];
    }
    let mut rows = Vec::new();
    if status.ringing.is_some() {
        rows.push(Row::Ringing);
    }
    let alarms = |rows: &mut Vec<Row>| {
        for at in 0..status.alarms.len() {
            rows.push(Row::Alarm(at));
        }
        if status.alarms.len() < ipc::MAX_ALARMS {
            rows.push(Row::AddAlarm);
        }
    };
    match &status.session {
        None => {
            rows.extend([
                Row::Caption("TIMER"),
                Row::Presets,
                Row::Custom,
                Row::Caption("POMODORO"),
                Row::PomodoroStart,
                Row::Caption("STOPWATCH"),
                Row::StopwatchStart,
                Row::Caption("ALARMS"),
            ]);
            alarms(&mut rows);
        }
        Some(session) => {
            match session.kind {
                Kind::Timer | Kind::Pomodoro => {
                    rows.push(Row::Ring);
                    if session.run != Run::Ended {
                        // A paused timer says it is paused in the ring; the end it had no longer
                        // holds.
                        if session.kind == Kind::Pomodoro || session.run == Run::Running {
                            rows.push(Row::Detail);
                        }
                        rows.push(Row::Controls);
                    } else {
                        rows.push(Row::Buttons);
                    }
                }
                Kind::Stopwatch => {
                    rows.push(Row::Big);
                    rows.push(Row::Controls);
                    let shown = session.laps.len().min(LAPS_SHOWN);
                    rows.extend((0..shown).map(Row::Lap));
                }
            }
            if state.alarms_open || status.alarms.is_empty() {
                if !status.alarms.is_empty() {
                    rows.push(Row::AlarmsFold);
                }
                alarms(&mut rows);
            } else {
                rows.push(Row::AlarmsFold);
            }
        }
    }
    rows
}

/// The height of the rows together.
pub fn rows_height(rows: &[Row], ring: f32) -> f32 {
    rows.iter().map(|row| row.height(ring)).sum()
}

// ── Keyboard stops ────────────────────────────────────────────────────────────────────────────

/// What the keyboard reaches on the Timer tab, in Tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The strip of tabs: one stop, Left and Right switch.
    Tabs,
    Preset(usize),
    Less,
    More,
    StartCustom,
    StartPomodoro,
    StartStopwatch,
    DismissAlarm,
    /// The row of an alarm: it opens the editor.
    Alarm(usize),
    AlarmSwitch(usize),
    AddAlarm,
    AlarmsFold,
    Stop,
    PauseResume,
    /// The third control of a session: +1 min, skip or lap.
    Side,
    Extend,
    Restart,
    Dismiss,
    HourLess,
    HourMore,
    MinuteLess,
    MinuteMore,
    Repeat(Repeat),
    Cancel,
    Save,
    Delete,
    Action,
}

/// The stops of the rows, the strip first and the bottom action last.
pub fn targets(
    rows: &[Row],
    status: &TimerStatus,
    options: &Options,
    state: &State,
) -> Vec<Target> {
    let mut targets = vec![Target::Tabs];
    let timer = status
        .session
        .as_ref()
        .is_some_and(|session| session.kind == Kind::Timer);
    for row in rows {
        match *row {
            Row::Caption(_) | Row::Ring | Row::Detail | Row::Big | Row::Lap(_) => {}
            Row::Presets => targets.extend((0..options.presets.len()).map(Target::Preset)),
            Row::Custom => targets.extend([Target::Less, Target::More, Target::StartCustom]),
            Row::PomodoroStart => targets.push(Target::StartPomodoro),
            Row::StopwatchStart => targets.push(Target::StartStopwatch),
            Row::Ringing => targets.push(Target::DismissAlarm),
            Row::Alarm(at) => targets.extend([Target::Alarm(at), Target::AlarmSwitch(at)]),
            Row::AddAlarm => targets.push(Target::AddAlarm),
            Row::AlarmsFold => targets.push(Target::AlarmsFold),
            Row::Controls => targets.extend([Target::Stop, Target::PauseResume, Target::Side]),
            Row::Buttons => {
                if timer {
                    targets.push(Target::Extend);
                }
                targets.extend([Target::Restart, Target::Dismiss]);
            }
            Row::EditorTime => targets.extend([
                Target::HourLess,
                Target::HourMore,
                Target::MinuteLess,
                Target::MinuteMore,
            ]),
            Row::EditorRepeat => targets.extend(Repeat::ALL.map(Target::Repeat)),
            Row::EditorButtons => {
                if state.editor.is_some_and(|editor| editor.id.is_some()) {
                    targets.push(Target::Delete);
                }
                targets.extend([Target::Cancel, Target::Save]);
            }
        }
    }
    targets.push(Target::Action);
    targets
}

// ── Commands ──────────────────────────────────────────────────────────────────────────────────

/// A command to the core: the full method and its params.
pub type Send = (&'static str, Value);

/// What a stop does: changes the state of the tab, and returns the commands to send.
pub fn press(
    state: &mut State,
    target: Target,
    status: &TimerStatus,
    options: &Options,
) -> Vec<Send> {
    use ipc::method as m;
    let session = status.session.as_ref();
    match target {
        Target::Tabs | Target::Action => vec![],
        Target::Preset(at) => options.presets.get(at).map_or_else(Vec::new, |minutes| {
            vec![(
                m::START_TIMER,
                json!({ "minutes": minutes, "sound": options.sound }),
            )]
        }),
        Target::Less => {
            state.custom = step_minutes(state.custom, false);
            vec![]
        }
        Target::More => {
            state.custom = step_minutes(state.custom, true);
            vec![]
        }
        Target::StartCustom => vec![(
            m::START_TIMER,
            json!({ "minutes": state.custom, "sound": options.sound }),
        )],
        Target::StartPomodoro => vec![(
            m::START_POMODORO,
            json!({
                "focus": options.focus, "rest": options.rest,
                "rounds": options.rounds, "sound": options.sound
            }),
        )],
        Target::StartStopwatch => vec![(m::START_STOPWATCH, json!({}))],
        Target::DismissAlarm => vec![(m::DISMISS_ALARM, json!({}))],
        Target::Alarm(at) => {
            if let Some(alarm) = status.alarms.get(at) {
                state.editor = Some(Editor {
                    id: Some(alarm.id),
                    hour: alarm.hour,
                    minute: alarm.minute,
                    repeat: alarm.repeat,
                });
            }
            vec![]
        }
        Target::AlarmSwitch(at) => status.alarms.get(at).map_or_else(Vec::new, |alarm| {
            vec![(
                m::UPDATE_ALARM,
                json!({ "id": alarm.id, "enabled": !alarm.enabled }),
            )]
        }),
        Target::AddAlarm => {
            state.editor = Some(Editor {
                id: None,
                hour: 7,
                minute: 30,
                repeat: Repeat::Once,
            });
            vec![]
        }
        Target::AlarmsFold => {
            state.alarms_open = !state.alarms_open;
            vec![]
        }
        Target::Stop => vec![(m::STOP, json!({}))],
        Target::PauseResume => session.map_or_else(Vec::new, |session| {
            vec![(
                if session.run == Run::Paused {
                    m::RESUME
                } else {
                    m::PAUSE
                },
                json!({}),
            )]
        }),
        Target::Side => session.map_or_else(Vec::new, |session| match session.kind {
            Kind::Timer => vec![(m::EXTEND, json!({ "seconds": 60 }))],
            Kind::Pomodoro => vec![(m::SKIP, json!({}))],
            Kind::Stopwatch => vec![(m::LAP, json!({}))],
        }),
        Target::Extend => vec![(m::EXTEND, json!({ "seconds": 60 }))],
        Target::Restart => vec![(m::RESTART, json!({}))],
        Target::Dismiss => vec![(m::DISMISS, json!({}))],
        Target::HourLess => edit(state, |editor| editor.hour = (editor.hour + 23) % 24),
        Target::HourMore => edit(state, |editor| editor.hour = (editor.hour + 1) % 24),
        Target::MinuteLess => edit(state, |editor| editor.minute = (editor.minute + 55) % 60),
        Target::MinuteMore => edit(state, |editor| editor.minute = (editor.minute + 5) % 60),
        Target::Repeat(repeat) => edit(state, |editor| editor.repeat = repeat),
        Target::Cancel => {
            state.editor = None;
            vec![]
        }
        Target::Save => {
            let Some(editor) = state.editor.take() else {
                return vec![];
            };
            let params = |extra: Value| {
                let mut params = json!({
                    "hour": editor.hour, "minute": editor.minute,
                    "repeat": editor.repeat.key(), "sound": options.sound
                });
                if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
                    params.extend(extra.clone());
                }
                params
            };
            match editor.id {
                None => vec![(m::ADD_ALARM, params(json!({})))],
                // Changing an alarm switches it on: the person has just set its time.
                Some(id) => vec![(
                    m::UPDATE_ALARM,
                    params(json!({ "id": id, "enabled": true })),
                )],
            }
        }
        Target::Delete => {
            let id = state.editor.take().and_then(|editor| editor.id);
            id.map_or_else(Vec::new, |id| vec![(m::REMOVE_ALARM, json!({ "id": id }))])
        }
    }
}

fn edit(state: &mut State, change: impl FnOnce(&mut Editor)) -> Vec<Send> {
    if let Some(editor) = state.editor.as_mut() {
        change(editor);
    }
    vec![]
}

// ── Words ─────────────────────────────────────────────────────────────────────────────────────

/// `25 min`, `1 h`, `1 h 30`.
pub fn minutes_label(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes:02}"),
    }
}

/// `25 min focus · 5 min break · 4 rounds`.
pub fn pomodoro_line(options: &Options) -> String {
    format!(
        "{} focus \u{b7} {} break \u{b7} {} {}",
        minutes_label(options.focus),
        minutes_label(options.rest),
        options.rounds,
        if options.rounds == 1 {
            "round"
        } else {
            "rounds"
        }
    )
}

/// The line under the remaining time: `Timer · 25 min`, `Focus · round 2 of 4`.
pub fn status_line(session: &Session) -> String {
    let length = minutes_label(session.total_ms.div_ceil(60_000) as u32);
    match (session.kind, session.run) {
        (Kind::Timer, Run::Ended) => "Timer ended".to_owned(),
        (Kind::Pomodoro, Run::Ended) => "Pomodoro complete".to_owned(),
        (Kind::Timer, Run::Paused) => format!("Paused \u{b7} {length}"),
        (Kind::Timer, _) => format!("Timer \u{b7} {length}"),
        (Kind::Pomodoro, run) => {
            let phase = match session.phase {
                Phase::Focus => "Focus",
                Phase::Break => "Break",
            };
            let paused = if run == Run::Paused {
                "Paused \u{b7} "
            } else {
                ""
            };
            format!(
                "{paused}{phase} \u{b7} round {} of {}",
                session.round, session.rounds
            )
        }
        (Kind::Stopwatch, _) => "Stopwatch".to_owned(),
    }
}

/// The stretch after this one, for the Detail line of a Pomodoro.
pub fn next_stretch(session: &Session) -> String {
    match session.phase {
        Phase::Focus if session.round >= session.rounds => "Done".to_owned(),
        Phase::Focus => format!("Break \u{b7} {}", minutes_label(session.break_min)),
        Phase::Break => format!("Focus \u{b7} {}", minutes_label(session.focus_min)),
    }
}

/// The clock `remaining_ms` after `(hour, minute, second)`.
pub fn clock_after((hour, minute, second): (u16, u16, u16), remaining_ms: u64) -> (u16, u16) {
    let day = 24 * 3600;
    let now = u64::from(hour) * 3600 + u64::from(minute) * 60 + u64::from(second);
    let at = (now + remaining_ms.div_ceil(1000)) % day;
    ((at / 3600) as u16, (at % 3600 / 60) as u16)
}

/// The label of the Timer tab and the text of the chip while something counts: the figure.
pub fn figure(session: &Session, now: i64) -> String {
    match session.kind {
        Kind::Stopwatch => ipc::elapsed_text(session.elapsed_ms(now)),
        _ => ipc::clock_text(session.remaining_ms(now)),
    }
}

/// The next alarm, in words: `Next 07:30`.
fn next_alarm_text(status: &TimerStatus) -> String {
    status.next_alarm().map_or_else(
        || "Off".to_owned(),
        |alarm| format!("Next {}", alarm.time()),
    )
}

/// A text colour that reads on `fill`: near-white on a dark fill, near-black on a light one.
pub fn on_fill(fill: loof_style::Rgba) -> loof_style::Rgba {
    let linear = |channel: f32| {
        if channel <= 0.03928 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * linear(fill.r) + 0.7152 * linear(fill.g) + 0.0722 * linear(fill.b);
    if luminance > 0.4 {
        loof_style::Rgba::new(0.07, 0.07, 0.09, 1.)
    } else {
        loof_style::Rgba::new(1., 1., 1., 1.)
    }
}

// ── Drawing ───────────────────────────────────────────────────────────────────────────────────

fn tabular<E: gpui::Styled>(mut element: E) -> E {
    element
        .text_style()
        .get_or_insert_with(Default::default)
        .font_features = Some(FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
    element
}

/// The ring colour of a session: the text colour of a measure, the success colour in a break.
fn ring_color(session: &Session, parts: &crate::popup_theme::TimerParts) -> loof_style::Rgba {
    if session.kind == Kind::Pomodoro && session.phase == Phase::Break {
        parts.ring_rest
    } else {
        parts.ring_progress
    }
}

impl Calendar {
    /// The status the Bar last received, or an idle one.
    pub(super) fn timer_status(&self, cx: &gpui::App) -> TimerStatus {
        self.parts
            .timer
            .as_ref()
            .and_then(|link| link.bar.upgrade())
            .and_then(|bar| bar.read(cx).timer_status().cloned())
            .unwrap_or_default()
    }

    pub(super) fn timer_options(&self) -> Options {
        self.parts
            .timer
            .as_ref()
            .map(|link| link.options.clone())
            .unwrap_or_default()
    }

    pub(super) fn timer_rows(&self, cx: &gpui::App) -> Vec<Row> {
        rows(&self.timer, &self.timer_status(cx))
    }

    pub(super) fn timer_targets(&self, cx: &gpui::App) -> Vec<Target> {
        let status = self.timer_status(cx);
        let rows = rows(&self.timer, &status);
        targets(&rows, &status, &self.timer_options(), &self.timer)
    }

    pub(super) fn timer_look(&self, targets: &[Target], target: Target) -> Look {
        match targets.iter().position(|at| *at == target) {
            Some(at) => self.timer_nav.look(at),
            None => Look::Hoverable,
        }
    }

    fn timer_send(&self, sends: Vec<Send>) {
        for (method, params) in sends {
            let _ = self.parts.commands.send(Command::notify(method, params));
        }
    }

    /// A stop of the Timer tab, by a click or by the keyboard.
    pub(super) fn timer_activate(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Tabs => self.switch_tab(Tab::Calendar, cx),
            Target::Action => {
                let _ = self
                    .parts
                    .commands
                    .send(Command::notify(ipc::method::OPEN_CLOCK, json!({})));
                crate::popup::close_later(self.id);
            }
            target => {
                let status = self.timer_status(cx);
                let options = self.timer_options();
                let sends = press(&mut self.timer, target, &status, &options);
                self.timer_send(sends);
            }
        }
        cx.notify();
    }

    /// Keys on the Timer tab: the arrows, Tab, Home, End and Enter, as on every popup.
    pub(super) fn timer_key_down(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let Some(key) = Key::from_stroke(&event.keystroke) else {
            return;
        };
        let targets = self.timer_targets(cx);
        let on_tabs = self
            .timer_nav
            .current()
            .and_then(|at| targets.get(at))
            .is_some_and(|target| *target == Target::Tabs);
        if on_tabs && matches!(key, Key::Back | Key::Forward) {
            self.switch_tab(Tab::Calendar, cx);
            cx.stop_propagation();
            return;
        }
        match self
            .timer_nav
            .press(key.flowing(), &vec![true; targets.len()], event.is_held)
        {
            Press::Ignored => return,
            Press::Moved => {}
            Press::Activate(at) => {
                if let Some(&target) = targets.get(at) {
                    self.timer_activate(target, cx);
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Keeps the task that draws the figure again alive exactly while something counts.
    pub(super) fn timer_ticker(&mut self, status: &TimerStatus, cx: &mut Context<Self>) {
        if self.ticker || !status.counts() {
            return;
        }
        self.ticker = true;
        cx.spawn(async move |calendar, cx| {
            loop {
                let wait = calendar
                    .update(cx, |calendar, cx| calendar.timer_wait(cx))
                    .ok()
                    .flatten();
                let Some(wait) = wait else {
                    let _ = calendar.update(cx, |calendar, _| calendar.ticker = false);
                    return;
                };
                Timer::after(wait).await;
                let alive = calendar.update(cx, |calendar, cx| {
                    cx.notify();
                    calendar.timer_wait(cx).is_some()
                });
                if !alive.unwrap_or(false) {
                    let _ = calendar.update(cx, |calendar, _| calendar.ticker = false);
                    return;
                }
            }
        })
        .detach();
    }

    /// How long until the next figure, or `None` when nothing counts any more (or the popup is gone).
    fn timer_wait(&self, cx: &gpui::App) -> Option<Duration> {
        if !crate::popup::is_open_id(self.id) {
            return None;
        }
        let status = self.timer_status(cx);
        let session = status.session.as_ref().filter(|session| session.counts())?;
        let tenths = self.tab == Tab::Timer
            && session.kind == Kind::Stopwatch
            && self.timer.editor.is_none();
        let now = now_ms();
        Some(Duration::from_millis(
            session.next_change_ms(now, tenths) + 15,
        ))
    }

    // ── The strip ─────────────────────────────────────────────────────────────────────────

    /// The strip of tabs under the header.
    pub(super) fn tab_strip(
        &self,
        status: &TimerStatus,
        keyboard: Look,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = crate::popup_theme::current();
        let parts = theme.timer;
        let color = crate::dock_theme::color;
        let now = now_ms();
        let tab = |tab: Tab, name: &'static str, extra: Option<AnyElement>| {
            let selected = self.tab == tab;
            div()
                .id(name)
                .flex_1()
                .h(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .px(px(12.))
                .rounded(px(parts.tab_radius))
                .border_1()
                .border_color(if selected {
                    color(parts.tab_selected_border)
                } else {
                    gpui::rgba(0)
                })
                .when(selected, |tab| tab.bg(color(parts.tab_selected_background)))
                .text_color(color(if selected {
                    parts.tab_selected_text
                } else {
                    parts.tab_text
                }))
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .cursor_pointer()
                .child(name)
                .children(extra)
                .on_click(cx.listener(move |calendar, _, _, cx| {
                    calendar.switch_tab(tab, cx);
                }))
        };
        let counting = status
            .session
            .as_ref()
            .filter(|session| session.run != Run::Ended || status.calls());
        let extra = counting.map(|session| {
            let progress = ring_color(session, &parts);
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(
                    if session.kind == Kind::Stopwatch {
                        img(crate::glyphs::timer("timer", progress, 12., scale))
                    } else {
                        img(crate::glyphs::timer_ring(
                            session.fraction(now),
                            0.18,
                            parts.ring_track,
                            progress,
                            12.,
                            scale,
                        ))
                    }
                    .size(px(12.)),
                )
                .child(tabular(div()).child(figure(session, now)))
                .into_any_element()
        });
        let strip = div()
            .id("calendar-tabs")
            .flex_none()
            .h(px(STRIP - 6.))
            .mx(px(4.))
            .mb(px(6.))
            .p(px(2.))
            .flex()
            .gap(px(2.))
            .rounded(px(parts.tabs_radius))
            .border_1()
            .border_color(color(parts.tabs_border))
            .text_size(px(12.))
            .child(tab(Tab::Calendar, "Calendar", None))
            .child(tab(Tab::Timer, "Timer", extra));
        // The keyboard's ring goes round the strip as a whole.
        match keyboard {
            Look::Focused => strip
                .relative()
                .child(crate::popup::focus_ring(parts.tabs_radius)),
            _ => strip,
        }
        .into_any_element()
    }

    // ── The body ──────────────────────────────────────────────────────────────────────────

    /// The Timer tab under the strip.
    pub(super) fn timer_body(
        &mut self,
        status: &TimerStatus,
        ink: &Ink,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let options = self.timer_options();
        let rows = rows(&self.timer, status);
        let targets = targets(&rows, status, &options, &self.timer);
        let mut body = div().flex().flex_col().w_full();
        for row in rows {
            let element = self.timer_row(row, status, &options, &targets, ink, scale, cx);
            body = body.child(element);
        }
        body.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn timer_row(
        &self,
        row: Row,
        status: &TimerStatus,
        options: &Options,
        targets: &[Target],
        ink: &Ink,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = crate::popup_theme::current();
        let parts = theme.timer;
        let color = crate::dock_theme::color;
        let height = row.height(parts.ring_size);
        let now = now_ms();
        let session = status.session.as_ref();
        let look = |target: Target| self.timer_look(targets, target);
        let glyph_color = crate::dock_theme::faded(theme.text, 0.86);
        let frame = || div().flex_none().h(px(height)).w_full();
        match row {
            Row::Caption(text) => frame()
                .px(px(10.))
                .flex()
                .items_end()
                .pb(px(3.))
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink.faint)
                .child(text)
                .into_any_element(),
            Row::Presets => {
                let count = options.presets.len();
                frame()
                    .px(px(6.))
                    .py(px(4.))
                    .flex()
                    .gap(px(4.))
                    .children(options.presets.iter().enumerate().map(|(at, minutes)| {
                        let target = Target::Preset(at);
                        let button = div()
                            .id(("preset", at))
                            .flex_1()
                            .min_w_0()
                            .h(px(parts.preset_height))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(parts.preset_radius))
                            .border_1()
                            .border_color(color(parts.preset_border))
                            .text_size(px(if count > 5 { 11. } else { 12. }))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color(parts.preset_text))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .child(minutes_label(*minutes));
                        crate::popup::highlight(
                            button,
                            look(target),
                            ink.hover,
                            parts.preset_radius,
                        )
                        .on_click(cx.listener(
                            move |calendar, _, _, cx| calendar.timer_activate(target, cx),
                        ))
                    }))
                    .into_any_element()
            }
            Row::Custom => frame()
                .px(px(10.))
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_color(ink.text).child("Custom"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(self.stepper(
                            "custom",
                            minutes_label(self.timer.custom),
                            (Target::Less, Target::More),
                            targets,
                            ink,
                            scale,
                            cx,
                        ))
                        .child(self.round_button(
                            "custom-start",
                            "play",
                            Target::StartCustom,
                            "Start the timer",
                            targets,
                            ink,
                            scale,
                            cx,
                        )),
                )
                .into_any_element(),
            Row::PomodoroStart => self.start_row(
                frame(),
                pomodoro_line(options),
                "pomodoro-start",
                Target::StartPomodoro,
                "Start the Pomodoro",
                targets,
                ink,
                scale,
                cx,
            ),
            Row::StopwatchStart => self.start_row(
                frame(),
                ipc::tenths_text(0),
                "stopwatch-start",
                Target::StartStopwatch,
                "Start the stopwatch",
                targets,
                ink,
                scale,
                cx,
            ),
            Row::Ringing => {
                let time = status
                    .ringing
                    .as_ref()
                    .map(|ringing| ringing.time())
                    .unwrap_or_default();
                frame()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                img(crate::glyphs::timer("alarm", glyph_color, 14., scale))
                                    .size(px(14.)),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(ink.strong)
                                    .child(format!("Alarm {time}")),
                            ),
                    )
                    .child(self.text_button(
                        "alarm-dismiss",
                        "Dismiss",
                        Target::DismissAlarm,
                        true,
                        targets,
                        ink,
                        cx,
                    ))
                    .into_any_element()
            }
            Row::Alarm(at) => {
                let Some(alarm) = status.alarms.get(at) else {
                    return frame().into_any_element();
                };
                self.alarm_row(frame(), at, alarm, targets, ink, cx)
            }
            Row::AddAlarm => {
                let add = div()
                    .id("alarm-add")
                    .h(px(height))
                    .mx(px(4.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(crate::popup_theme::radius()))
                    .cursor_pointer()
                    .text_color(ink.text)
                    .child(img(crate::glyphs::timer("plus", glyph_color, 12., scale)).size(px(12.)))
                    .child("Add alarm");
                crate::popup::highlight(
                    add,
                    look(Target::AddAlarm),
                    ink.hover,
                    crate::popup_theme::radius(),
                )
                .on_click(
                    cx.listener(|calendar, _, _, cx| calendar.timer_activate(Target::AddAlarm, cx)),
                )
                .into_any_element()
            }
            Row::AlarmsFold => {
                let open = self.timer.alarms_open;
                let fold = div()
                    .id("alarms-fold")
                    .h(px(height))
                    .mx(px(4.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(crate::popup_theme::radius()))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_color(ink.text)
                            .child(
                                img(crate::glyphs::timer("alarm", glyph_color, 14., scale))
                                    .size(px(14.)),
                            )
                            .child("Alarms"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_color(ink.muted)
                            .child(next_alarm_text(status))
                            .child(
                                img(crate::glyphs::chevron(
                                    if open { 90. } else { 0. },
                                    crate::dock_theme::faded(theme.muted, 1.),
                                    12.,
                                    scale,
                                ))
                                .size(px(12.)),
                            ),
                    );
                crate::popup::highlight(
                    fold,
                    look(Target::AlarmsFold),
                    ink.hover,
                    crate::popup_theme::radius(),
                )
                .on_click(
                    cx.listener(|calendar, _, _, cx| {
                        calendar.timer_activate(Target::AlarmsFold, cx)
                    }),
                )
                .into_any_element()
            }
            Row::Ring => {
                let Some(session) = session else {
                    return frame().into_any_element();
                };
                let side = parts.ring_size;
                let ended = session.run == Run::Ended;
                let remaining = if ended {
                    "00:00".to_owned()
                } else {
                    figure(session, now)
                };
                let muted = session.run == Run::Paused;
                frame()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        img(crate::glyphs::timer_ring(
                            session.fraction(now),
                            0.07,
                            parts.ring_track,
                            ring_color(session, &parts),
                            side,
                            scale,
                        ))
                        .size(px(side)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .child(
                                tabular(div())
                                    .text_size(px(28.))
                                    .font_weight(FontWeight(550.))
                                    .line_height(px(30.))
                                    .text_color(color(parts.remaining_text))
                                    .when(muted, |text| text.opacity(0.6))
                                    .child(remaining),
                            )
                            .child(
                                div()
                                    .mt(px(4.))
                                    .text_size(px(10.5))
                                    .text_color(color(parts.status_text))
                                    .child(status_line(session)),
                            ),
                    )
                    .into_any_element()
            }
            Row::Detail => {
                let Some(session) = session else {
                    return frame().into_any_element();
                };
                let (label, value) = if session.kind == Kind::Pomodoro {
                    ("Next".to_owned(), next_stretch(session))
                } else {
                    let (hour, minute) = clock_after(local_clock(), session.remaining_ms(now));
                    ("Ends at".to_owned(), super::time_text(hour, minute))
                };
                frame()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_color(ink.muted).child(label))
                    .child(tabular(div()).text_color(ink.text).child(value))
                    .into_any_element()
            }
            Row::Controls => {
                let Some(session) = session else {
                    return frame().into_any_element();
                };
                let paused = session.run == Run::Paused;
                let stopwatch = session.kind == Kind::Stopwatch;
                let left = self.round_button(
                    "stop",
                    "stop",
                    Target::Stop,
                    if stopwatch { "Reset" } else { "Stop" },
                    targets,
                    ink,
                    scale,
                    cx,
                );
                let middle = self.play_button(
                    if paused { "play" } else { "pause" },
                    if paused { "Resume" } else { "Pause" },
                    targets,
                    scale,
                    cx,
                );
                let right = match session.kind {
                    Kind::Timer => {
                        self.text_button("extend", "+1 min", Target::Side, false, targets, ink, cx)
                    }
                    Kind::Pomodoro => self.round_button(
                        "skip",
                        "next",
                        Target::Side,
                        "Skip",
                        targets,
                        ink,
                        scale,
                        cx,
                    ),
                    Kind::Stopwatch => {
                        self.text_button("lap", "Lap", Target::Side, false, targets, ink, cx)
                    }
                };
                frame()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(16.))
                    .child(left)
                    .child(middle)
                    .child(right)
                    .into_any_element()
            }
            Row::Buttons => {
                let Some(session) = session else {
                    return frame().into_any_element();
                };
                frame()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .when(session.kind == Kind::Timer, |row| {
                        row.child(self.text_button(
                            "extend",
                            "+1 min",
                            Target::Extend,
                            false,
                            targets,
                            ink,
                            cx,
                        ))
                    })
                    .child(self.text_button(
                        "restart",
                        "Restart",
                        Target::Restart,
                        false,
                        targets,
                        ink,
                        cx,
                    ))
                    .child(self.text_button(
                        "dismiss",
                        "Dismiss",
                        Target::Dismiss,
                        true,
                        targets,
                        ink,
                        cx,
                    ))
                    .into_any_element()
            }
            Row::Big => {
                let Some(session) = session else {
                    return frame().into_any_element();
                };
                frame()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        tabular(div())
                            .text_size(px(28.))
                            .font_weight(FontWeight(550.))
                            .text_color(color(parts.stopwatch_text))
                            .when(session.run == Run::Paused, |text| text.opacity(0.6))
                            .child(ipc::tenths_text(session.elapsed_ms(now))),
                    )
                    .into_any_element()
            }
            Row::Lap(at) => {
                let Some(session) = session else {
                    return frame().into_any_element();
                };
                // The newest first.
                let count = session.laps.len();
                let number = count - at;
                let time = session.laps[number - 1];
                let before = if number > 1 {
                    session.laps[number - 2]
                } else {
                    0
                };
                frame()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(11.))
                    .text_color(ink.muted)
                    .child(format!("Lap {number}"))
                    .child(tabular(div()).child(format!(
                        "{}  +{}",
                        ipc::tenths_text(time),
                        ipc::tenths_text(time.saturating_sub(before))
                    )))
                    .into_any_element()
            }
            Row::EditorTime => {
                let Some(editor) = self.timer.editor else {
                    return frame().into_any_element();
                };
                frame()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_color(ink.text).child("Time"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(self.stepper(
                                "hour",
                                format!("{:02}", editor.hour),
                                (Target::HourLess, Target::HourMore),
                                targets,
                                ink,
                                scale,
                                cx,
                            ))
                            .child(div().text_color(ink.muted).child(":"))
                            .child(self.stepper(
                                "minute",
                                format!("{:02}", editor.minute),
                                (Target::MinuteLess, Target::MinuteMore),
                                targets,
                                ink,
                                scale,
                                cx,
                            )),
                    )
                    .into_any_element()
            }
            Row::EditorRepeat => {
                let Some(editor) = self.timer.editor else {
                    return frame().into_any_element();
                };
                frame()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_color(ink.text).child("Repeat"))
                    .child(
                        div()
                            .flex()
                            .p(px(2.))
                            .gap(px(2.))
                            .rounded(px(parts.segmented_radius))
                            .border_1()
                            .border_color(color(parts.segmented_border))
                            .children(Repeat::ALL.map(|repeat| {
                                let selected = editor.repeat == repeat;
                                let target = Target::Repeat(repeat);
                                let segment = div()
                                    .id(repeat.key())
                                    .h(px(24.))
                                    .px(px(10.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(parts.segment_radius))
                                    .border_1()
                                    .border_color(if selected {
                                        color(parts.segment_selected_border)
                                    } else {
                                        gpui::rgba(0)
                                    })
                                    .when(selected, |segment| {
                                        segment.bg(color(parts.segment_selected_background))
                                    })
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if selected {
                                        color(parts.segment_selected_text)
                                    } else {
                                        ink.muted
                                    })
                                    .cursor_pointer()
                                    .child(repeat.label());
                                crate::popup::highlight(
                                    segment,
                                    look(target),
                                    ink.hover,
                                    parts.segment_radius,
                                )
                                .on_click(cx.listener(
                                    move |calendar, _, _, cx| calendar.timer_activate(target, cx),
                                ))
                            })),
                    )
                    .into_any_element()
            }
            Row::EditorButtons => {
                let editing = self.timer.editor.is_some_and(|editor| editor.id.is_some());
                frame()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .when(editing, |row| {
                        row.child(self.text_button(
                            "alarm-delete",
                            "Delete",
                            Target::Delete,
                            false,
                            targets,
                            ink,
                            cx,
                        ))
                    })
                    .child(self.text_button(
                        "alarm-cancel",
                        "Cancel",
                        Target::Cancel,
                        false,
                        targets,
                        ink,
                        cx,
                    ))
                    .child(self.text_button(
                        "alarm-save",
                        "Save",
                        Target::Save,
                        true,
                        targets,
                        ink,
                        cx,
                    ))
                    .into_any_element()
            }
        }
    }

    /// A row that names a start and offers its play button.
    #[allow(clippy::too_many_arguments)]
    fn start_row(
        &self,
        frame: gpui::Div,
        text: String,
        id: &'static str,
        target: Target,
        name: &'static str,
        targets: &[Target],
        ink: &Ink,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        frame
            .px(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                tabular(div())
                    .min_w_0()
                    .truncate()
                    .text_color(ink.text)
                    .child(text),
            )
            .child(self.round_button(id, "play", target, name, targets, ink, scale, cx))
            .into_any_element()
    }

    /// An alarm: its time and repeat (a press changes it), and its switch.
    fn alarm_row(
        &self,
        frame: gpui::Div,
        at: usize,
        alarm: &Alarm,
        targets: &[Target],
        ink: &Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = crate::popup_theme::current();
        let parts = theme.timer;
        let color = crate::dock_theme::color;
        let radius = crate::popup_theme::radius();
        let faded = |text: loof_style::Rgba| {
            color(if alarm.enabled {
                text
            } else {
                crate::dock_theme::faded(text, 0.5)
            })
        };
        let label = div()
            .id(("alarm", at))
            .flex_1()
            .h_full()
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(radius))
            .cursor_pointer()
            .child(
                tabular(div())
                    .font_weight(FontWeight::BOLD)
                    .text_color(faded(parts.alarm_time))
                    .child(alarm.time()),
            )
            .child(
                div()
                    .text_color(faded(parts.alarm_repeat))
                    .child(alarm.repeat.label()),
            );
        let label = crate::popup::highlight(
            label,
            self.timer_look(targets, Target::Alarm(at)),
            ink.hover,
            radius,
        )
        .on_click(
            cx.listener(move |calendar, _, _, cx| calendar.timer_activate(Target::Alarm(at), cx)),
        );
        let switch = self.switch(at, alarm.enabled, targets, cx);
        frame
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(label)
            .child(switch)
            .into_any_element()
    }

    /// A switch: a pill and a thumb. Primary when on, as the Flyouts' switches.
    fn switch(
        &self,
        at: usize,
        on: bool,
        targets: &[Target],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        let target = Target::AlarmSwitch(at);
        let track = if on {
            color(theme.primary)
        } else {
            color(crate::dock_theme::faded(theme.text, 0.22))
        };
        let thumb = if on {
            color(on_fill(theme.primary))
        } else {
            color(crate::dock_theme::faded(theme.text, 0.86))
        };
        let pill = div()
            .id(("alarm-switch", at))
            .relative()
            .flex_none()
            .w(px(30.))
            .h(px(18.))
            .rounded_full()
            .bg(track)
            .cursor_pointer()
            .child(
                div()
                    .absolute()
                    .top(px(3.))
                    .left(px(if on { 15. } else { 3. }))
                    .size(px(12.))
                    .rounded_full()
                    .bg(thumb),
            )
            .when(self.timer_look(targets, target) == Look::Focused, |pill| {
                pill.child(crate::popup::focus_ring(9.))
            })
            .on_click(cx.listener(move |calendar, _, _, cx| calendar.timer_activate(target, cx)));
        div().flex_none().px(px(6.)).child(pill).into_any_element()
    }

    /// `[−] 20 min [+]`.
    #[allow(clippy::too_many_arguments)]
    fn stepper(
        &self,
        id: &'static str,
        value: String,
        (less, more): (Target, Target),
        targets: &[Target],
        ink: &Ink,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(self.icon_button(id, "minus", less, "Less", 24., 12., targets, ink, scale, cx))
            .child(
                tabular(div())
                    .min_w(px(52.))
                    .flex()
                    .justify_center()
                    .font_weight(FontWeight::BOLD)
                    .text_color(ink.strong)
                    .child(value),
            )
            .child(self.icon_button(id, "plus", more, "More", 24., 12., targets, ink, scale, cx))
            .into_any_element()
    }

    /// A square-ish button holding a glyph.
    #[allow(clippy::too_many_arguments)]
    fn icon_button(
        &self,
        id: &'static str,
        key: &'static str,
        target: Target,
        _name: &'static str,
        side: f32,
        glyph: f32,
        targets: &[Target],
        ink: &Ink,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = crate::popup_theme::current();
        let radius = crate::popup_theme::radius();
        let button = div()
            .id(gpui::SharedString::from(format!("{id}-{key}")))
            .flex_none()
            .size(px(side))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius))
            .cursor_pointer()
            .child(
                img(crate::glyphs::timer(
                    key,
                    crate::dock_theme::faded(theme.text, 0.86),
                    glyph,
                    scale,
                ))
                .size(px(glyph)),
            );
        crate::popup::highlight(button, self.timer_look(targets, target), ink.hover, radius)
            .on_click(cx.listener(move |calendar, _, _, cx| calendar.timer_activate(target, cx)))
            .into_any_element()
    }

    /// A round button with a glyph (stop, skip, start).
    #[allow(clippy::too_many_arguments)]
    fn round_button(
        &self,
        id: &'static str,
        key: &'static str,
        target: Target,
        name: &'static str,
        targets: &[Target],
        ink: &Ink,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.icon_button(id, key, target, name, SIDE, 14., targets, ink, scale, cx)
    }

    /// The play or pause circle of a session: the one primary control of the Flyout.
    fn play_button(
        &self,
        key: &'static str,
        _name: &'static str,
        targets: &[Target],
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        let focused = self.timer_look(targets, Target::PauseResume) == Look::Focused;
        div()
            .id("timer-play")
            .relative()
            .flex_none()
            .size(px(PLAY))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(color(theme.primary))
            .hover(|style| style.bg(color(theme.primary_hover)))
            .cursor_pointer()
            .child(
                img(crate::glyphs::timer(
                    key,
                    on_fill(theme.primary),
                    14.,
                    scale,
                ))
                .size(px(14.)),
            )
            .when(focused, |button| {
                button.child(crate::popup::focus_ring(PLAY / 2.))
            })
            .on_click(
                cx.listener(|calendar, _, _, cx| calendar.timer_activate(Target::PauseResume, cx)),
            )
            .into_any_element()
    }

    /// A text button; `primary` fills it (the one answer a state invites).
    #[allow(clippy::too_many_arguments)]
    fn text_button(
        &self,
        id: &'static str,
        label: &'static str,
        target: Target,
        primary: bool,
        targets: &[Target],
        ink: &Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = crate::popup_theme::current();
        let parts = theme.timer;
        let color = crate::dock_theme::color;
        let focused = self.timer_look(targets, target) == Look::Focused;
        let button = div()
            .id(id)
            .relative()
            .flex_none()
            .h(px(SIDE))
            .px(px(12.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(parts.preset_radius))
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .cursor_pointer()
            .child(label);
        let button = if primary {
            button
                .bg(color(theme.primary))
                .text_color(color(on_fill(theme.primary)))
                .hover(|style| style.bg(color(theme.primary_hover)))
        } else {
            let hover = ink.hover;
            button
                .border_1()
                .border_color(color(parts.preset_border))
                .text_color(color(parts.preset_text))
                .hover(move |style| style.bg(hover))
        };
        button
            .when(focused, |button| {
                button.child(crate::popup::focus_ring(parts.preset_radius))
            })
            .on_click(cx.listener(move |calendar, _, _, cx| calendar.timer_activate(target, cx)))
            .into_any_element()
    }
}

/// The milliseconds since 1970 on this computer's clock: what the core's deadlines are in.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// The local hour, minute and second.
fn local_clock() -> (u16, u16, u16) {
    let now = crate::datetime::now();
    (now.hour, now.minute, now.second)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn status(value: Value) -> TimerStatus {
        TimerStatus::from_payload(&value).expect("a status")
    }

    fn running_timer() -> TimerStatus {
        status(json!({ "session": {
            "kind": "timer", "run": "running", "total_ms": 1_500_000, "deadline": 761_000 } }))
    }

    fn kinds(rows: &[Row]) -> Vec<&'static str> {
        rows.iter()
            .map(|row| match row {
                Row::Caption(text) => *text,
                Row::Presets => "presets",
                Row::Custom => "custom",
                Row::PomodoroStart => "pomodoro",
                Row::StopwatchStart => "stopwatch",
                Row::Ringing => "ringing",
                Row::Alarm(_) => "alarm",
                Row::AddAlarm => "add",
                Row::AlarmsFold => "fold",
                Row::Ring => "ring",
                Row::Detail => "detail",
                Row::Controls => "controls",
                Row::Buttons => "buttons",
                Row::Big => "big",
                Row::Lap(_) => "lap",
                Row::EditorTime => "time",
                Row::EditorRepeat => "repeat",
                Row::EditorButtons => "save",
            })
            .collect()
    }

    #[test]
    fn options_read_the_timer_keys_and_default_to_the_mockup() {
        let default = Options::default();
        assert_eq!(default.chip, ChipMode::Remaining);
        assert_eq!(default.presets, [1, 5, 10, 15, 25, 45]);
        assert_eq!((default.focus, default.rest, default.rounds), (25, 5, 4));
        assert!(default.sound);
        let own = Options::parse(&json!({
            "timer_chip": "ring", "timer_presets": ["3", 7], "pomodoro_focus": 50,
            "pomodoro_break": 10, "pomodoro_rounds": 2, "timer_sound": false
        }));
        assert_eq!(own.chip, ChipMode::Ring);
        assert_eq!(own.presets, [3, 7]);
        assert_eq!(
            (own.focus, own.rest, own.rounds, own.sound),
            (50, 10, 2, false)
        );
    }

    #[test]
    fn the_flyout_opens_on_the_timer_while_something_counts_or_calls() {
        assert_eq!(Tab::opening(&TimerStatus::default()), Tab::Calendar);
        assert_eq!(Tab::opening(&running_timer()), Tab::Timer);
        assert_eq!(
            Tab::opening(&status(json!({ "ringing": { "hour": 7, "minute": 30 } }))),
            Tab::Timer
        );
        // An alarm that is on rings later: the calendar stays the default.
        assert_eq!(
            Tab::opening(&status(json!({ "alarms": [{ "id": 1, "enabled": true }] }))),
            Tab::Calendar
        );
    }

    #[test]
    fn an_idle_timer_lists_every_start_and_the_alarms() {
        let idle = TimerStatus::default();
        let rows = rows(&State::default(), &idle);
        assert_eq!(
            kinds(&rows),
            [
                "TIMER",
                "presets",
                "custom",
                "POMODORO",
                "pomodoro",
                "STOPWATCH",
                "stopwatch",
                "ALARMS",
                "add"
            ]
        );
        let two = status(json!({ "alarms": [
            { "id": 1, "hour": 7, "minute": 30, "enabled": true },
            { "id": 2, "hour": 13, "minute": 0, "enabled": false }] }));
        let rows = super::rows(&State::default(), &two);
        assert_eq!(kinds(&rows)[7..], ["ALARMS", "alarm", "alarm", "add"]);
    }

    #[test]
    fn the_add_row_goes_when_the_alarms_are_full() {
        let alarms: Vec<Value> = (1..=ipc::MAX_ALARMS)
            .map(|id| json!({ "id": id, "enabled": true }))
            .collect();
        let full = status(json!({ "alarms": alarms }));
        assert!(!rows(&State::default(), &full).contains(&Row::AddAlarm));
    }

    #[test]
    fn a_running_session_folds_the_alarms_into_one_line() {
        let mut counting = running_timer();
        counting.alarms = vec![Alarm {
            id: 1,
            hour: 7,
            minute: 30,
            enabled: true,
            ..Alarm::default()
        }];
        let folded = rows(&State::default(), &counting);
        assert_eq!(kinds(&folded), ["ring", "detail", "controls", "fold"]);
        let open = State {
            alarms_open: true,
            ..State::default()
        };
        assert_eq!(
            kinds(&rows(&open, &counting)),
            ["ring", "detail", "controls", "fold", "alarm", "add"]
        );
        // With no alarm there is nothing to fold: only the way to add one.
        assert_eq!(
            kinds(&rows(&State::default(), &running_timer())),
            ["ring", "detail", "controls", "add"]
        );
    }

    #[test]
    fn a_paused_timer_has_no_end_to_announce_but_a_paused_pomodoro_has_its_next_stretch() {
        let paused =
            status(json!({ "session": { "kind": "timer", "run": "paused", "total_ms": 60_000 } }));
        assert_eq!(
            kinds(&rows(&State::default(), &paused)),
            ["ring", "controls", "add"]
        );
        let pomodoro = status(json!({ "session": { "kind": "pomodoro", "run": "paused" } }));
        assert_eq!(
            kinds(&rows(&State::default(), &pomodoro)),
            ["ring", "detail", "controls", "add"]
        );
    }

    #[test]
    fn each_state_of_a_session_has_its_own_rows() {
        let ended =
            status(json!({ "session": { "kind": "timer", "run": "ended", "total_ms": 60_000 } }));
        assert_eq!(
            kinds(&rows(&State::default(), &ended)),
            ["ring", "buttons", "add"]
        );
        let stopwatch = status(json!({ "session": {
            "kind": "stopwatch", "run": "running", "since": 0, "laps": [1000, 2000, 3000, 4000, 5000] } }));
        assert_eq!(
            kinds(&rows(&State::default(), &stopwatch)),
            ["big", "controls", "lap", "lap", "lap", "add"]
        );
        let ringing = status(json!({ "ringing": { "hour": 7, "minute": 30 } }));
        assert_eq!(kinds(&rows(&State::default(), &ringing))[0], "ringing");
    }

    #[test]
    fn the_editor_replaces_the_rows() {
        let new = State {
            editor: Some(Editor {
                id: None,
                hour: 7,
                minute: 30,
                repeat: Repeat::Once,
            }),
            ..State::default()
        };
        assert_eq!(
            kinds(&rows(&new, &running_timer())),
            ["NEW ALARM", "time", "repeat", "save"]
        );
        let change = State {
            editor: Some(Editor {
                id: Some(3),
                ..new.editor.unwrap()
            }),
            ..State::default()
        };
        assert_eq!(
            kinds(&rows(&change, &TimerStatus::default()))[0],
            "EDIT ALARM"
        );
    }

    #[test]
    fn heights_add_up_and_the_ring_sets_its_own() {
        assert_eq!(Row::Ring.height(124.), 138.);
        assert_eq!(Row::Ring.height(150.), 164.);
        let idle = rows(&State::default(), &TimerStatus::default());
        assert_eq!(
            rows_height(&idle, 124.),
            22. + 36. + 34. + 22. + 34. + 22. + 34. + 22. + 30.
        );
        // Every row has a height: none is zero, so none is lost.
        for row in rows(&State::default(), &running_timer()) {
            assert!(row.height(124.) > 0., "{row:?}");
        }
    }

    #[test]
    fn the_stops_follow_the_rows_with_the_strip_first_and_the_action_last() {
        let options = Options::default();
        let state = State::default();
        let idle = TimerStatus::default();
        let stops = targets(&rows(&state, &idle), &idle, &options, &state);
        assert_eq!(stops[0], Target::Tabs);
        assert_eq!(*stops.last().unwrap(), Target::Action);
        assert_eq!(stops[1..7], [0, 1, 2, 3, 4, 5].map(Target::Preset));
        assert_eq!(
            stops[7..10],
            [Target::Less, Target::More, Target::StartCustom]
        );
        assert!(stops.contains(&Target::StartPomodoro) && stops.contains(&Target::StartStopwatch));
        assert!(stops.contains(&Target::AddAlarm));
        let counting = running_timer();
        let stops = targets(&rows(&state, &counting), &counting, &options, &state);
        assert_eq!(
            stops,
            [
                Target::Tabs,
                Target::Stop,
                Target::PauseResume,
                Target::Side,
                Target::AddAlarm,
                Target::Action
            ]
        );
        let ended =
            status(json!({ "session": { "kind": "timer", "run": "ended", "total_ms": 60_000 } }));
        let stops = targets(&rows(&state, &ended), &ended, &options, &state);
        assert_eq!(
            stops[1..4],
            [Target::Extend, Target::Restart, Target::Dismiss]
        );
        let pomodoro = status(json!({ "session": { "kind": "pomodoro", "run": "ended" } }));
        let stops = targets(&rows(&state, &pomodoro), &pomodoro, &options, &state);
        assert_eq!(
            stops[1..3],
            [Target::Restart, Target::Dismiss],
            "no +1 min for a Pomodoro"
        );
    }

    fn sent(state: &mut State, target: Target, status: &TimerStatus) -> Vec<(&'static str, Value)> {
        press(state, target, status, &Options::default())
    }

    #[test]
    fn a_preset_a_custom_length_a_pomodoro_and_a_stopwatch_start_with_the_options() {
        let idle = TimerStatus::default();
        let mut state = State::default();
        assert_eq!(
            sent(&mut state, Target::Preset(4), &idle),
            [(
                "module.datetime.start_timer",
                json!({ "minutes": 25, "sound": true })
            )]
        );
        assert!(sent(&mut state, Target::Preset(9), &idle).is_empty());
        assert!(sent(&mut state, Target::More, &idle).is_empty());
        assert_eq!(state.custom, 25);
        assert_eq!(
            sent(&mut state, Target::StartCustom, &idle),
            [(
                "module.datetime.start_timer",
                json!({ "minutes": 25, "sound": true })
            )]
        );
        assert_eq!(
            sent(&mut state, Target::StartPomodoro, &idle),
            [(
                "module.datetime.start_pomodoro",
                json!({ "focus": 25, "rest": 5, "rounds": 4, "sound": true })
            )]
        );
        assert_eq!(
            sent(&mut state, Target::StartStopwatch, &idle),
            [("module.datetime.start_stopwatch", json!({}))]
        );
        let quiet = Options {
            sound: false,
            ..Options::default()
        };
        assert_eq!(
            press(&mut state, Target::Preset(0), &idle, &quiet),
            [(
                "module.datetime.start_timer",
                json!({ "minutes": 1, "sound": false })
            )]
        );
    }

    #[test]
    fn the_custom_stepper_moves_by_one_five_and_fifteen_within_its_bounds() {
        assert_eq!(step_minutes(5, true), 6);
        assert_eq!(step_minutes(9, true), 10);
        assert_eq!(step_minutes(10, true), 15);
        assert_eq!(step_minutes(55, true), 60);
        assert_eq!(step_minutes(60, true), 75);
        assert_eq!(step_minutes(720, true), 720);
        assert_eq!(step_minutes(10, false), 9);
        assert_eq!(step_minutes(15, false), 10);
        assert_eq!(step_minutes(60, false), 55);
        assert_eq!(step_minutes(75, false), 60);
        assert_eq!(step_minutes(1, false), 1);
    }

    #[test]
    fn the_controls_of_a_session_pause_resume_stop_and_do_what_its_kind_offers() {
        let timer = running_timer();
        let mut state = State::default();
        assert_eq!(
            sent(&mut state, Target::PauseResume, &timer)[0].0,
            "module.datetime.pause"
        );
        let paused =
            status(json!({ "session": { "kind": "timer", "run": "paused", "rest_ms": 5000 } }));
        assert_eq!(
            sent(&mut state, Target::PauseResume, &paused)[0].0,
            "module.datetime.resume"
        );
        assert_eq!(
            sent(&mut state, Target::Stop, &timer)[0].0,
            "module.datetime.stop"
        );
        assert_eq!(
            sent(&mut state, Target::Side, &timer),
            [("module.datetime.extend", json!({ "seconds": 60 }))]
        );
        let pomodoro = status(json!({ "session": { "kind": "pomodoro", "run": "running" } }));
        assert_eq!(
            sent(&mut state, Target::Side, &pomodoro)[0].0,
            "module.datetime.skip"
        );
        let stopwatch = status(json!({ "session": { "kind": "stopwatch", "run": "running" } }));
        assert_eq!(
            sent(&mut state, Target::Side, &stopwatch)[0].0,
            "module.datetime.lap"
        );
        assert_eq!(
            sent(&mut state, Target::Restart, &timer)[0].0,
            "module.datetime.restart"
        );
        assert_eq!(
            sent(&mut state, Target::Dismiss, &timer)[0].0,
            "module.datetime.dismiss"
        );
        assert_eq!(
            sent(&mut state, Target::DismissAlarm, &timer)[0].0,
            "module.datetime.dismiss_alarm"
        );
        assert!(sent(&mut state, Target::PauseResume, &TimerStatus::default()).is_empty());
    }

    #[test]
    fn an_alarm_is_added_through_the_editor_and_saved_with_the_option_sound() {
        let idle = TimerStatus::default();
        let mut state = State::default();
        assert!(sent(&mut state, Target::AddAlarm, &idle).is_empty());
        assert_eq!(
            state.editor,
            Some(Editor {
                id: None,
                hour: 7,
                minute: 30,
                repeat: Repeat::Once
            })
        );
        sent(&mut state, Target::HourMore, &idle);
        sent(&mut state, Target::MinuteMore, &idle);
        sent(&mut state, Target::Repeat(Repeat::Weekdays), &idle);
        let editor = state.editor.unwrap();
        assert_eq!(
            (editor.hour, editor.minute, editor.repeat),
            (8, 35, Repeat::Weekdays)
        );
        assert_eq!(
            sent(&mut state, Target::Save, &idle),
            [(
                "module.datetime.add_alarm",
                json!({ "hour": 8, "minute": 35, "repeat": "weekdays", "sound": true })
            )]
        );
        assert_eq!(state.editor, None);
    }

    #[test]
    fn the_time_steppers_wrap_around_the_clock() {
        let idle = TimerStatus::default();
        let mut state = State {
            editor: Some(Editor {
                id: None,
                hour: 0,
                minute: 0,
                repeat: Repeat::Once,
            }),
            ..State::default()
        };
        sent(&mut state, Target::HourLess, &idle);
        sent(&mut state, Target::MinuteLess, &idle);
        let editor = state.editor.unwrap();
        assert_eq!((editor.hour, editor.minute), (23, 55));
        sent(&mut state, Target::HourMore, &idle);
        sent(&mut state, Target::MinuteMore, &idle);
        let editor = state.editor.unwrap();
        assert_eq!((editor.hour, editor.minute), (0, 0));
    }

    #[test]
    fn an_alarm_is_changed_switched_and_deleted() {
        let two = status(json!({ "alarms": [
            { "id": 4, "hour": 6, "minute": 45, "repeat": "daily", "enabled": true },
            { "id": 9, "hour": 13, "minute": 0, "repeat": "once", "enabled": false }] }));
        let mut state = State::default();
        assert_eq!(
            sent(&mut state, Target::AlarmSwitch(1), &two),
            [(
                "module.datetime.update_alarm",
                json!({ "id": 9, "enabled": true })
            )]
        );
        assert_eq!(
            sent(&mut state, Target::AlarmSwitch(0), &two),
            [(
                "module.datetime.update_alarm",
                json!({ "id": 4, "enabled": false })
            )]
        );
        assert!(sent(&mut state, Target::Alarm(0), &two).is_empty());
        assert_eq!(
            state.editor,
            Some(Editor {
                id: Some(4),
                hour: 6,
                minute: 45,
                repeat: Repeat::Daily
            })
        );
        let rows = rows(&state, &two);
        let stops = targets(&rows, &two, &Options::default(), &state);
        assert!(
            stops.contains(&Target::Delete),
            "an existing alarm can be deleted"
        );
        sent(&mut state, Target::MinuteMore, &two);
        let save = sent(&mut state, Target::Save, &two);
        assert_eq!(save[0].0, "module.datetime.update_alarm");
        assert_eq!(save[0].1["id"], 4);
        assert_eq!(save[0].1["minute"], 50);
        assert_eq!(save[0].1["enabled"], true, "a changed alarm is on");
        sent(&mut state, Target::Alarm(1), &two);
        assert_eq!(
            sent(&mut state, Target::Delete, &two),
            [("module.datetime.remove_alarm", json!({ "id": 9 }))]
        );
        sent(&mut state, Target::AddAlarm, &two);
        sent(&mut state, Target::Cancel, &two);
        assert_eq!(state.editor, None);
        assert!(sent(&mut state, Target::Delete, &two).is_empty());
        let before = state.alarms_open;
        sent(&mut state, Target::AlarmsFold, &two);
        assert_eq!(state.alarms_open, !before);
    }

    #[test]
    fn the_words_name_the_length_the_stretch_and_the_round() {
        assert_eq!(minutes_label(25), "25 min");
        assert_eq!(minutes_label(60), "1 h");
        assert_eq!(minutes_label(90), "1 h 30");
        assert_eq!(minutes_label(720), "12 h");
        assert_eq!(
            pomodoro_line(&Options::default()),
            "25 min focus \u{b7} 5 min break \u{b7} 4 rounds"
        );
        let one = Options {
            rounds: 1,
            ..Options::default()
        };
        assert!(pomodoro_line(&one).ends_with("1 round"));
        let session = |value: Value| status(json!({ "session": value })).session.unwrap();
        assert_eq!(
            status_line(&session(
                json!({ "kind": "timer", "run": "running", "total_ms": 1_500_000 })
            )),
            "Timer \u{b7} 25 min"
        );
        assert_eq!(
            status_line(&session(
                json!({ "kind": "timer", "run": "paused", "total_ms": 1_500_000 })
            )),
            "Paused \u{b7} 25 min"
        );
        assert_eq!(
            status_line(&session(
                json!({ "kind": "timer", "run": "ended", "total_ms": 60_000 })
            )),
            "Timer ended"
        );
        let focus = session(json!({
            "kind": "pomodoro", "run": "running", "phase": "focus", "round": 2, "rounds": 4,
            "focus_min": 25, "break_min": 5 }));
        assert_eq!(status_line(&focus), "Focus \u{b7} round 2 of 4");
        assert_eq!(next_stretch(&focus), "Break \u{b7} 5 min");
        let rest = Session {
            phase: Phase::Break,
            ..focus.clone()
        };
        assert_eq!(status_line(&rest), "Break \u{b7} round 2 of 4");
        assert_eq!(next_stretch(&rest), "Focus \u{b7} 25 min");
        let last = Session { round: 4, ..focus };
        assert_eq!(next_stretch(&last), "Done");
        assert_eq!(
            status_line(&session(json!({ "kind": "pomodoro", "run": "ended" }))),
            "Pomodoro complete"
        );
    }

    #[test]
    fn the_end_of_a_timer_is_a_clock_time_after_now() {
        assert_eq!(clock_after((15, 7, 0), 761_000), (15, 19));
        assert_eq!(clock_after((23, 55, 30), 600_000), (0, 5));
        assert_eq!(clock_after((9, 0, 59), 1), (9, 1));
    }

    #[test]
    fn a_label_reads_on_a_fill_of_any_lightness() {
        let dark = loof_style::Rgba::new(0.72, 0.32, 0.79, 1.);
        let light = loof_style::Rgba::new(0.95, 0.9, 0.4, 1.);
        assert!(on_fill(dark).r > 0.9);
        assert!(on_fill(light).r < 0.2);
    }
}

/// The states of the timer as the core would publish them, relative to now: what the captures of
/// the chip and of the Flyout feed the Bar with.
#[cfg(test)]
pub(crate) mod states {
    use serde_json::{Value, json};

    use super::now_ms;

    fn alarms() -> Value {
        json!([
            { "id": 1, "hour": 7, "minute": 30, "repeat": "weekdays", "enabled": true,
              "next": now_ms() + 15 * 3_600_000 },
            { "id": 2, "hour": 13, "minute": 0, "repeat": "once", "enabled": false }
        ])
    }

    /// The state called `name`, with the alarms of the mockup.
    pub(crate) fn status(name: &str) -> Value {
        let now = now_ms();
        let mut status = match name {
            "idle" => json!({}),
            "running" => json!({ "session": {
                "kind": "timer", "run": "running", "total_ms": 1_500_000,
                "deadline": now + 761_000 } }),
            "paused" => json!({ "session": {
                "kind": "timer", "run": "paused", "total_ms": 1_500_000, "rest_ms": 761_000 } }),
            "finished" => json!({ "session": {
                "kind": "timer", "run": "ended", "total_ms": 1_500_000 } }),
            "focus" => json!({ "session": {
                "kind": "pomodoro", "run": "running", "phase": "focus", "round": 2, "rounds": 4,
                "focus_min": 25, "break_min": 5, "total_ms": 1_500_000,
                "deadline": now + 1_100_000 } }),
            "break" => json!({ "session": {
                "kind": "pomodoro", "run": "running", "phase": "break", "round": 2, "rounds": 4,
                "focus_min": 25, "break_min": 5, "total_ms": 300_000,
                "deadline": now + 252_000 } }),
            "stopwatch" => json!({ "session": {
                "kind": "stopwatch", "run": "running", "since": now - 192_400,
                "laps": [61_300, 130_800] } }),
            "alarm" => json!({ "ringing": { "hour": 7, "minute": 30 } }),
            other => panic!("no state {other}"),
        };
        status["alarms"] = alarms();
        status
    }
}

/// The Flyout and the chip in their states under a shipped Theme, written to
/// `<target>/captures-theme/<theme>/`. GPUI runs one application per process: one Theme per run
/// (`LOOF_THEME_CAPTURE_ONLY=<id>`), and one test per run, named in full.
#[cfg(test)]
mod capture {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use gpui::{
        AppContext, Application, Bounds, Entity, WindowBackgroundAppearance, WindowBounds,
        WindowKind, WindowOptions, px,
    };
    use serde_json::json;

    use super::*;
    use crate::calendar::{Parts, WIDTH};
    use crate::module_flyout::capture::{Hosted, park};

    fn dir(theme: &str) -> std::path::PathBuf {
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target")
            });
        let dir = target.join("captures-theme").join(theme);
        std::fs::create_dir_all(&dir).expect("output folder");
        dir
    }

    /// A Bar whose clock is declared with `options`, fed with the state `name`.
    fn bar_in(
        cx: &mut gpui::App,
        name: &str,
        options: serde_json::Value,
    ) -> Entity<crate::bar::Bar> {
        let (commands, core) = std::sync::mpsc::channel();
        std::mem::forget(core);
        cx.new(|cx| {
            let mut bar = crate::bar::Bar::new(
                loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                std::path::PathBuf::new(),
                commands,
                false,
            );
            bar.configure(
                &json!({ "edge": "top", "end": [{ "type": "datetime", "options": options }] }),
                true,
                cx,
            );
            bar.feed_at("datetime", states::status(name), Instant::now());
            bar
        })
    }

    struct Case {
        name: &'static str,
        status: &'static str,
        /// Opens on this tab instead of the one the state chooses.
        tab: Option<Tab>,
        editor: Option<Editor>,
        alarms_open: bool,
    }

    const fn case(name: &'static str, status: &'static str) -> Case {
        Case {
            name,
            status,
            tab: None,
            editor: None,
            alarms_open: false,
        }
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_timer_flyout() {
        let themes = crate::theme_captures::themes();
        assert_eq!(
            themes.len(),
            1,
            "one Theme per run: LOOF_THEME_CAPTURE_ONLY=<id>"
        );
        let (theme, values) = themes.into_iter().next().expect("a Theme");
        crate::popup_theme::set_style(&crate::theme_captures::style(
            loof_style::popup::tokens(),
            &values,
        ));
        let out = dir(theme);
        let cases = vec![
            Case {
                tab: Some(Tab::Timer),
                ..case("idle", "idle")
            },
            case("running", "running"),
            case("paused", "paused"),
            case("finished", "finished"),
            case("pomodoro-focus", "focus"),
            case("pomodoro-break", "break"),
            case("stopwatch", "stopwatch"),
            case("alarm-ringing", "alarm"),
            Case {
                tab: Some(Tab::Calendar),
                ..case("calendar-counting", "running")
            },
            Case {
                tab: Some(Tab::Timer),
                editor: Some(Editor {
                    id: None,
                    hour: 7,
                    minute: 30,
                    repeat: Repeat::Weekdays,
                }),
                ..case("alarm-editor", "idle")
            },
            Case {
                alarms_open: true,
                ..case("running-alarms-open", "running")
            },
        ];
        let expected = cases.len();
        let written = Rc::new(RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for case in cases {
                let bar = bar_in(cx, case.status, json!({}));
                let screen = Bounds::new(
                    gpui::point(px(0.), px(0.)),
                    gpui::size(px(1920.), px(1080.)),
                );
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let parts = Parts {
                    owner: "test".into(),
                    anchor: crate::popup::Anchor {
                        span: (px(0.), px(24.)),
                        edge: px(0.),
                        side: crate::args::Edge::Top,
                        screen,
                        work: screen,
                    },
                    commands,
                    options: crate::calendar::Options::default(),
                    show_time: true,
                    timer: Some(Link {
                        bar: bar.downgrade(),
                        options: Options::default(),
                    }),
                };
                // The Bar belongs to its surface in the shell; here the test keeps it alive.
                std::mem::forget(bar);
                let slot: Rc<RefCell<Option<Entity<Calendar>>>> = Rc::default();
                let kept = slot.clone();
                let (tab, editor, alarms_open) = (case.tab, case.editor, case.alarms_open);
                let handle = cx
                    .open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                gpui::point(px(0.), px(0.)),
                                gpui::size(px(1.), px(1.)),
                            ))),
                            titlebar: None,
                            focus: false,
                            show: false,
                            kind: WindowKind::PopUp,
                            is_movable: false,
                            is_resizable: false,
                            window_background: WindowBackgroundAppearance::Transparent,
                            ..Default::default()
                        },
                        |_, cx| {
                            let calendar = cx.new(|cx| {
                                let mut calendar = Calendar::new(1, parts, cx);
                                if let Some(tab) = tab {
                                    calendar.tab = tab;
                                }
                                calendar.timer.editor = editor;
                                calendar.timer.alarms_open = alarms_open;
                                calendar
                            });
                            *kept.borrow_mut() = Some(calendar.clone());
                            cx.new(|_| Hosted(calendar.into()))
                        },
                    )
                    .expect("window");
                windows.push((
                    handle,
                    slot,
                    out.join(format!("timer-flyout-{}.png", case.name)),
                ));
            }
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    for (handle, slot, _) in &windows {
                        let calendar = slot.borrow().clone().expect("calendar");
                        let height = calendar
                            .update(cx, |calendar, cx| calendar.wanted_height(cx))
                            .unwrap_or(400.);
                        let _ = handle.update(cx, |_, window, _| park(window, (WIDTH, height)));
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                }
                for (handle, _, path) in &windows {
                    match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                        Ok(()) => done.borrow_mut().push(path.clone()),
                        Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                    }
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        for path in written.borrow().iter() {
            eprintln!("[capture] {}", path.display());
        }
        assert_eq!(written.borrow().len(), expected, "a capture failed");
    }
}
