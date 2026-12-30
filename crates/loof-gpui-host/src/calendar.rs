//! Calendar Flyout of the date and time module: a press on the clock of a Bar or a
//! Dock opens a 320 px month calendar against it. The `click` option keeps the Windows settings on
//! click instead, or nothing.
//!
//! Its grammar is that of the module Flyouts: a 34 px header with the long date, and the
//! time when the chip does not show it; the title of the view and its buttons; the shortest day
//! names of the Windows locale; six weeks, so the height never changes from a month to the next; a
//! rule and one action, the Windows Date & time settings. Days do nothing: they neither light up
//! nor take the focus.
//!
//! The title is a button: a press on "October 2026" shows the twelve months of the year, a
//! press on "2026" a decade of years (the neighbouring years faint, and still clickable); choosing
//! a cell goes one level back down, Backspace goes down without choosing. The 220 px under the
//! title are the same in the three views, so the Flyout never changes size. ‹ › step the unit of
//! the view (month, year, decade). In Months and Years the arrows move a cursor, and the grid is a
//! single Tab stop. The Flyout always opens on the Days view of the current month.
//!
//! Nothing runs while it is closed: a page is computed when it is drawn. While it is open, a timer
//! at the next minute keeps the header and today's cell right, midnight included, and ends with
//! the popup. A change of unit slides the whole card as a band (220 ms, the Theme's entry easing;
//! the day names stay still, the title fades in with an 8 px offset), and the grid can be dragged
//! with the pointer to the neighbouring page. A change of level is a zoom anchored on the cell it
//! comes from or goes to (260 ms, one camera for both grids), which the patched GPUI makes
//! possible with `Window::loof_with_transformation`. Reduced motion makes every change instant,
//! the drag included, which still follows the pointer. Animations run only while they last.
//!
//! Opened from a Bar, the Flyout has a second tab under its header, the Timer (`timer.rs`):
//! quick durations, a Pomodoro, a stopwatch and simple alarms, and, while something counts, a ring
//! with the time left. It opens on the Timer while a session counts or calls, on the Calendar
//! otherwise. The Timer tab's height depends on what it shows, so the Flyout sizes to its rows and
//! resizes with them; the Calendar tab keeps its height whatever the month. From a Dock the
//! timer is not offered (its commands are the Bar's).

use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gpui::{
    App, Context, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Render,
    Timer, TransformationMatrix, Window, div, img, prelude::*, px, relative,
};
use loof_ipc::system::method;
use serde_json::{Value, json};

use crate::dock::Command;
use crate::popup::nav::{Key, Look, Nav, Press};

mod timer;

use timer::Tab;
#[cfg(test)]
pub(crate) use timer::states as timer_states;
pub use timer::{Link as TimerLink, Options as TimerOptions, figure as timer_figure, now_ms};

/// Width of the Flyout, that of the module Flyouts.
pub const WIDTH: f32 = 320.;

const INSET: f32 = 6.;
const HEADER: f32 = 34.;
const MONTH: f32 = 36.;
const WEEKDAYS: f32 = 24.;
const WEEK: f32 = 32.;
/// Six weeks and 4 px under them.
const GRID: f32 = 6. * WEEK + 4.;
/// A hairline and its 6 px margins.
const RULE: f32 = 13.;
const ACTION: f32 = 30.;
/// Column of the week numbers.
const WEEK_NUMBER: f32 = 26.;
const BUTTON: f32 = 28.;
/// The 220 px under the title: day names and six weeks, or three rows of cells.
const STAGE: f32 = WEEKDAYS + GRID;
/// Margin and gap of the 4 x 3 cells of the Months and Years views.
const CELL_PAD: f32 = 4.;
const CELL_GAP: f32 = 4.;

// Motion. Durations and thresholds are constants: the Theme has no setting for them, and the
// easings are those of the Flyout surface.
/// A change of unit: the card slides as a band.
const PAGE_MS: f32 = 220.;
/// A change of level: the zoom.
const LEVEL_MS: f32 = 260.;
/// The title fades in with this offset, in the direction of the movement.
const TITLE_SHIFT: f32 = 8.;
/// The share of a change of level the leaving view takes to fade.
const FADE_SHARE: f32 = 0.6;
/// The pointer travel, in px, before a press on the grid becomes a drag.
const DRAG_START: f32 = 6.;
/// A drag locks past this share of the width...
const DRAG_LOCK: f32 = 0.3;
/// ...or above this speed, in px/ms.
const DRAG_FLICK: f32 = 0.5;
/// The end of a drag lasts `PAGE_MS` times the share left to travel, but at least this long.
const DRAG_MIN_MS: f32 = 110.;
/// At the first and last years the page follows the pointer by this share only.
const RUBBER: f32 = 0.25;
/// A page that cannot go further comes back.
const REBOUND_MS: f32 = 180.;

// ── Options ──────────────────────────────────────────────────────────────────────────────────

/// What a click on the clock does (`click`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Click {
    /// The calendar Flyout.
    #[default]
    Flyout,
    /// The Windows Date & time settings.
    Tool,
    Nothing,
}

/// The day the weeks start on (`first_day`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FirstDay {
    /// The one set in Windows.
    #[default]
    Auto,
    Monday,
    Sunday,
    Saturday,
}

impl FirstDay {
    /// The day as Windows numbers it (0 = Monday … 6 = Sunday); `locale` for `Auto`.
    pub fn resolve(self, locale: u8) -> u8 {
        match self {
            Self::Auto => locale % 7,
            Self::Monday => 0,
            Self::Saturday => 5,
            Self::Sunday => 6,
        }
    }
}

/// The calendar options of a date and time module; an absent or unknown value is its default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub click: Click,
    pub week_numbers: bool,
    pub first_day: FirstDay,
    /// Alignment of the Flyout on the clock (`alignment`, end by default).
    pub align: crate::popup::Align,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            click: Click::default(),
            week_numbers: false,
            first_day: FirstDay::default(),
            align: crate::popup::Align::End,
        }
    }
}

impl Options {
    pub fn parse(options: &Value) -> Self {
        let text = |key: &str| options.get(key).and_then(Value::as_str);
        Self {
            click: match text("click") {
                Some("tool") => Click::Tool,
                Some("none") => Click::Nothing,
                _ => Click::Flyout,
            },
            week_numbers: options.get("week_numbers").and_then(Value::as_bool) == Some(true),
            first_day: match text("first_day") {
                Some("monday") => FirstDay::Monday,
                Some("sunday") => FirstDay::Sunday,
                Some("saturday") => FirstDay::Saturday,
                _ => FirstDay::Auto,
            },
            align: crate::popup::Align::from_options(options, crate::popup::Align::End),
        }
    }
}

// ── Dates ────────────────────────────────────────────────────────────────────────────────────

/// A day of the proleptic Gregorian calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl Date {
    pub fn new(year: i32, month: u32, day: u32) -> Self {
        Self { year, month, day }
    }

    /// Days since 1970-01-01 (`days_from_civil` of Howard Hinnant).
    fn days(self) -> i64 {
        let (month, day) = (i64::from(self.month), i64::from(self.day));
        let year = i64::from(self.year) - i64::from(month <= 2);
        let era = year.div_euclid(400);
        let of_era = year - era * 400;
        let of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
        let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
        era * 146_097 + of_cycle - 719_468
    }

    /// The day `days` after 1970-01-01 (`civil_from_days`).
    fn from_days(days: i64) -> Self {
        let days = days + 719_468;
        let era = days.div_euclid(146_097);
        let of_cycle = days - era * 146_097;
        let of_era = (of_cycle - of_cycle / 1460 + of_cycle / 36_524 - of_cycle / 146_096) / 365;
        let of_year = of_cycle - (365 * of_era + of_era / 4 - of_era / 100);
        let shifted = (5 * of_year + 2) / 153;
        let day = of_year - (153 * shifted + 2) / 5 + 1;
        let month = if shifted < 10 {
            shifted + 3
        } else {
            shifted - 9
        };
        Self {
            year: (of_era + era * 400 + i64::from(month <= 2)) as i32,
            month: month as u32,
            day: day as u32,
        }
    }

    fn plus(self, days: i64) -> Self {
        Self::from_days(self.days() + days)
    }

    /// 0 = Monday … 6 = Sunday, as Windows numbers the days; 1970-01-01 was a Thursday.
    pub fn weekday(self) -> u8 {
        (self.days() + 3).rem_euclid(7) as u8
    }

    fn month_of(self) -> (i32, u32) {
        (self.year, self.month)
    }
}

/// The month `delta` months after `year`/`month`.
pub fn add_months((year, month): (i32, u32), delta: i32) -> (i32, u32) {
    let index = year * 12 + month as i32 - 1 + delta;
    (index.div_euclid(12), index.rem_euclid(12) as u32 + 1)
}

/// The 42 days shown for a month: six weeks from the `first` day of the week on or before the 1st.
pub fn grid((year, month): (i32, u32), first: u8) -> [Date; 42] {
    let start = Date::new(year, month, 1);
    let back = (i64::from(start.weekday()) - i64::from(first)).rem_euclid(7);
    std::array::from_fn(|at| start.plus(at as i64 - back))
}

/// Which week of a year is its first (`LOCALE_IFIRSTWEEKOFYEAR`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FirstWeek {
    /// The week that holds January 1st (`0`).
    #[default]
    Holding,
    /// The first full week (`1`).
    Full,
    /// The first week with four days or more, ISO 8601 when weeks start on Monday (`2`).
    FourDays,
}

impl FirstWeek {
    fn parse(value: u32) -> Self {
        match value {
            1 => Self::Full,
            2 => Self::FourDays,
            _ => Self::Holding,
        }
    }
}

/// Number of the week starting on `start`, its weeks starting on `first`, under `rule`.
pub fn week_number(start: Date, first: u8, rule: FirstWeek) -> u32 {
    let week_one = |year: i32| {
        let january = Date::new(year, 1, 1);
        let offset = (i64::from(january.weekday()) - i64::from(first)).rem_euclid(7);
        let late = match rule {
            FirstWeek::Holding => false,
            FirstWeek::Full => offset != 0,
            FirstWeek::FourDays => 7 - offset < 4,
        };
        january.days() - offset + if late { 7 } else { 0 }
    };
    // The week belongs to the year of its last day, unless it comes before that year's first week.
    let year = start.plus(6).year;
    let day = start.days();
    let base = match week_one(year) {
        base if day >= base => base,
        _ => week_one(year - 1),
    };
    ((day - base) / 7 + 1) as u32
}

// ── Windows locale ───────────────────────────────────────────────────────────────────────────

/// What the calendar reads of the Windows user locale, once per opening.
#[derive(Clone, Debug, PartialEq)]
pub struct Locale {
    /// `LOCALE_IFIRSTDAYOFWEEK`: 0 = Monday … 6 = Sunday.
    pub first_day: u8,
    pub first_week: FirstWeek,
    /// Shortest day names, Monday first (`LOCALE_SSHORTESTDAYNAME1..7`).
    pub days: [String; 7],
    /// Abbreviated month names, January first (`LOCALE_SABBREVMONTHNAME1..12`).
    pub months: [String; 12],
}

impl Locale {
    pub fn user() -> Self {
        use windows::Win32::Globalization::{
            LOCALE_IFIRSTDAYOFWEEK, LOCALE_IFIRSTWEEKOFYEAR, LOCALE_SABBREVMONTHNAME1,
            LOCALE_SSHORTESTDAYNAME1,
        };
        let number = |kind: u32| info(kind).trim().parse::<u32>().unwrap_or(0);
        Self {
            first_day: (number(LOCALE_IFIRSTDAYOFWEEK) % 7) as u8,
            first_week: FirstWeek::parse(number(LOCALE_IFIRSTWEEKOFYEAR)),
            days: std::array::from_fn(|at| info(LOCALE_SSHORTESTDAYNAME1 + at as u32)),
            months: std::array::from_fn(|at| info(LOCALE_SABBREVMONTHNAME1 + at as u32)),
        }
    }
}

/// A string of the Windows user locale.
fn info(kind: u32) -> String {
    use windows::Win32::Globalization::GetLocaleInfoEx;
    use windows::core::PCWSTR;
    let mut buffer = [0u16; 64];
    // SAFETY: local buffer; user default locale (null name).
    let written = unsafe { GetLocaleInfoEx(PCWSTR::null(), kind, Some(&mut buffer)) };
    let length = (written.max(1) as usize - 1).min(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
}

fn system_time(date: Date, hour: u16, minute: u16) -> windows::Win32::Foundation::SYSTEMTIME {
    windows::Win32::Foundation::SYSTEMTIME {
        wYear: date.year.clamp(1601, 30_827) as u16,
        wMonth: date.month as u16,
        wDay: date.day as u16,
        wHour: hour,
        wMinute: minute,
        ..Default::default()
    }
}

/// `date` in the user locale, with the format of `flags` (long date, year and month).
fn date_text(date: Date, flags: windows::Win32::Globalization::ENUM_DATE_FORMATS_FLAGS) -> String {
    format_date(date, flags, None)
}

/// A year in the user locale (its digits included): the pattern `yyyy` of `GetDateFormatEx`.
fn year_text(year: i32) -> String {
    use windows::Win32::Globalization::ENUM_DATE_FORMATS_FLAGS;
    format_date(
        Date::new(year, 1, 1),
        ENUM_DATE_FORMATS_FLAGS(0),
        Some("yyyy"),
    )
}

/// `date` in the user locale, with the format of `flags`, or with `pattern` (then `flags` is 0).
fn format_date(
    date: Date,
    flags: windows::Win32::Globalization::ENUM_DATE_FORMATS_FLAGS,
    pattern: Option<&str>,
) -> String {
    use windows::Win32::Globalization::GetDateFormatEx;
    use windows::core::PCWSTR;
    let time = system_time(date, 0, 0);
    let mut buffer = [0u16; 128];
    let wide: Option<Vec<u16>> = pattern.map(|text| text.encode_utf16().chain(Some(0)).collect());
    let format = wide
        .as_ref()
        .map_or_else(PCWSTR::null, |wide| PCWSTR(wide.as_ptr()));
    // SAFETY: local buffers; user default locale; `format` is null or the NUL-terminated `wide`,
    // which lives through the call.
    let written = unsafe {
        GetDateFormatEx(
            PCWSTR::null(),
            flags,
            Some(&time),
            format,
            Some(&mut buffer),
            PCWSTR::null(),
        )
    };
    let length = (written.max(1) as usize - 1).min(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
}

/// The time in the user locale, without seconds.
fn time_text(hour: u16, minute: u16) -> String {
    use windows::Win32::Globalization::{GetTimeFormatEx, TIME_NOSECONDS};
    use windows::core::PCWSTR;
    let time = system_time(Date::new(2000, 1, 1), hour, minute);
    let mut buffer = [0u16; 64];
    // SAFETY: local buffers; user default locale.
    let written = unsafe {
        GetTimeFormatEx(
            PCWSTR::null(),
            TIME_NOSECONDS,
            Some(&time),
            PCWSTR::null(),
            Some(&mut buffer),
        )
    };
    let length = (written.max(1) as usize - 1).min(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
}

// ── Opening ──────────────────────────────────────────────────────────────────────────────────

/// What the Flyout needs from the clock that opens it.
pub struct Parts {
    /// Popup owner: a second press on the clock closes rather than reopens.
    pub owner: String,
    pub anchor: crate::popup::Anchor,
    /// The popup link of the surface, for the bottom action.
    pub commands: Sender<Command>,
    pub options: Options,
    /// The clock shows no time: the header does.
    pub show_time: bool,
    /// The timer of a Bar's Date & time Module; `None` for a Dock, which has none.
    pub timer: Option<timer::Link>,
}

/// Height of the Flyout on its Calendar tab: it never changes, whatever the month.
fn height() -> f32 {
    height_of(false, MONTH + WEEKDAYS + GRID)
}

/// Height of a Flyout whose tab body is `body` tall, with the strip of tabs if it has one.
fn height_of(strip: bool, body: f32) -> f32 {
    let border = crate::popup_theme::current().flyout.border_vertical();
    let strip = if strip { timer::STRIP } else { 0. };
    2. * INSET + border + HEADER + strip + body + RULE + ACTION
}

/// The height of a Flyout with the Timer tab: the rows it shows.
fn timer_height(rows: &[timer::Row]) -> f32 {
    let ring = crate::popup_theme::current().timer.ring_size;
    height_of(true, timer::rows_height(rows, ring))
}

/// Opens the calendar of `parts`, on today's month, or on the Timer while a session counts.
pub fn open(cx: &mut App, parts: Parts) {
    let theme = crate::popup_theme::current();
    let height = match &parts.timer {
        None => height(),
        Some(link) => {
            let status = link
                .bar
                .upgrade()
                .and_then(|bar| bar.read(cx).timer_status().cloned())
                .unwrap_or_default();
            match Tab::opening(&status) {
                Tab::Calendar => height_of(true, MONTH + WEEKDAYS + GRID),
                Tab::Timer => timer_height(&timer::rows(&timer::State::default(), &status)),
            }
        }
    };
    let bounds = parts.anchor.place(
        parts.options.align,
        gpui::size(px(WIDTH), px(height)),
        theme.flyout_anchor_gap,
        theme.flyout_screen_margin,
    );
    let trigger = Some(parts.anchor.trigger());
    let owner = parts.owner.clone();
    crate::popup::open_popup(
        cx,
        owner,
        crate::popup_theme::Kind::Flyout,
        bounds,
        trigger,
        move |id, cx| Calendar::new(id, parts, cx),
    );
}

// ── Views ────────────────────────────────────────────────────────────────────────────────────

/// The first and the last year of the calendar: those `SYSTEMTIME` and `GetDateFormatEx` format.
pub const MIN_YEAR: i32 = 1601;
pub const MAX_YEAR: i32 = 9999;

fn year_in_range(year: i32) -> bool {
    (MIN_YEAR..=MAX_YEAR).contains(&year)
}

/// The first year of the decade of `year`.
pub fn decade_of(year: i32) -> i32 {
    year.div_euclid(10) * 10
}

/// The three levels of the Flyout, from the finest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Days,
    Months,
    Years,
}

/// What the stage shows: a card of weeks, of months, or of years. The key says which card, so two
/// pages are equal when they draw the same thing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    /// The weeks of a month.
    Days((i32, u32)),
    /// The twelve months of a year.
    Months(i32),
    /// A decade (its first year) and its two neighbours.
    Years(i32),
}

impl Page {
    fn view(self) -> View {
        match self {
            Self::Days(_) => View::Days,
            Self::Months(_) => View::Months,
            Self::Years(_) => View::Years,
        }
    }
}

/// Where the user is: the level, and what each level remembers. Pure, so every move is tested
/// without a window. A level keeps its place while another is shown: the Days view its month, the
/// Months view its year and cursor, the Years view its cursor (the page is the decade of it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Place {
    view: View,
    /// The month the Days view shows.
    shown: (i32, u32),
    /// The year the Months view shows.
    year: i32,
    /// The cursor of the Months view, 1 = January.
    month: u32,
    /// The cursor of the Years view.
    cursor: i32,
}

/// What a move of the cursor, or "today", does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Move {
    Stay,
    /// The cursor moves on the page, which stays.
    Cursor(Place),
    /// The page changes: +1 toward later ones, -1 toward earlier ones.
    Page(f32, Place),
}

impl Place {
    /// The Days view of `month`.
    fn at(month: (i32, u32)) -> Self {
        Self {
            view: View::Days,
            shown: month,
            year: month.0,
            month: month.1,
            cursor: month.0,
        }
    }

    fn page(self) -> Page {
        match self.view {
            View::Days => Page::Days(self.shown),
            View::Months => Page::Months(self.year),
            View::Years => Page::Years(decade_of(self.cursor)),
        }
    }

    /// The next (`+1`) or previous (`-1`) unit of the view: month, year or decade. `None` past
    /// the first and the last year.
    fn step(self, delta: i32) -> Option<Self> {
        match self.view {
            View::Days => {
                let shown = add_months(self.shown, delta);
                year_in_range(shown.0).then_some(Self { shown, ..self })
            }
            View::Months => year_in_range(self.year + delta).then_some(Self {
                year: self.year + delta,
                ..self
            }),
            View::Years => year_in_range(self.cursor + 10 * delta).then_some(Self {
                cursor: self.cursor + 10 * delta,
                ..self
            }),
        }
    }

    /// The level above, on what the level below shows: the Months view of the month, the Years
    /// view of the year. `None` on the last level.
    fn ascend(self) -> Option<Self> {
        match self.view {
            View::Days => Some(Self {
                view: View::Months,
                year: self.shown.0,
                month: self.shown.1,
                ..self
            }),
            View::Months => Some(Self {
                view: View::Years,
                cursor: self.year,
                ..self
            }),
            View::Years => None,
        }
    }

    /// The level below, without choosing anything: what was browsed is dropped.
    fn descend(self) -> Option<Self> {
        match self.view {
            View::Days => None,
            View::Months => Some(Self {
                view: View::Days,
                ..self
            }),
            View::Years => Some(Self {
                view: View::Months,
                ..self
            }),
        }
    }

    /// The level below, on the cell `at` (0..12) of the page. `None` for a cell without a year.
    fn pick(self, at: usize) -> Option<Self> {
        match self.view {
            View::Days => None,
            View::Months => Some(Self {
                view: View::Days,
                shown: (self.year, at as u32 + 1),
                ..self
            }),
            View::Years => {
                let year = decade_of(self.cursor) - 1 + at as i32;
                year_in_range(year).then_some(Self {
                    view: View::Months,
                    year,
                    month: self.shown.1,
                    ..self
                })
            }
        }
    }

    /// The cursor moved by `delta` cells (a row is 4), through the first and last cells of a page
    /// into the next one. Nothing in the Days view, whose days take no cursor.
    fn move_cursor(self, delta: i32) -> Move {
        match self.view {
            View::Days => Move::Stay,
            View::Months => {
                let (year, month) = add_months((self.year, self.month), delta);
                if !year_in_range(year) {
                    Move::Stay
                } else if year != self.year {
                    Move::Page(
                        delta.signum() as f32,
                        Self {
                            year,
                            month,
                            ..self
                        },
                    )
                } else {
                    Move::Cursor(Self { month, ..self })
                }
            }
            View::Years => {
                let cursor = self.cursor + delta;
                if !year_in_range(cursor) {
                    Move::Stay
                } else if decade_of(cursor) != decade_of(self.cursor) {
                    Move::Page(delta.signum() as f32, Self { cursor, ..self })
                } else {
                    Move::Cursor(Self { cursor, ..self })
                }
            }
        }
    }

    /// Back to today's month, year or decade: the view stays.
    fn today(self, today: Date) -> Move {
        let way = |later: bool| if later { 1. } else { -1. };
        match self.view {
            View::Days => {
                let month = today.month_of();
                if month == self.shown {
                    Move::Stay
                } else {
                    Move::Page(
                        way(month > self.shown),
                        Self {
                            shown: month,
                            ..self
                        },
                    )
                }
            }
            View::Months => {
                let to = Self {
                    year: today.year,
                    month: today.month,
                    ..self
                };
                if today.year == self.year {
                    Move::Cursor(to)
                } else {
                    Move::Page(way(today.year > self.year), to)
                }
            }
            View::Years => {
                let to = Self {
                    cursor: today.year,
                    ..self
                };
                if decade_of(today.year) == decade_of(self.cursor) {
                    Move::Cursor(to)
                } else {
                    Move::Page(way(today.year > self.cursor), to)
                }
            }
        }
    }

    /// The page is not the one of today: "Go to today" shows.
    fn away(self, today: Date) -> bool {
        match self.view {
            View::Days => self.shown != today.month_of(),
            View::Months => self.year != today.year,
            View::Years => decade_of(self.cursor) != decade_of(today.year),
        }
    }

    /// The cell of `page` that holds what the level below shows (the month the Days view has, the
    /// year the Months view has): it carries a mark, and a zoom comes from and goes to it.
    fn origin(self, page: Page) -> Option<usize> {
        match page {
            Page::Days(_) => None,
            Page::Months(year) => (self.shown.0 == year).then(|| self.shown.1 as usize - 1),
            Page::Years(decade) => {
                let at = self.year - decade + 1;
                (0..12).contains(&at).then_some(at as usize)
            }
        }
    }

    /// The cell the keyboard cursor stands on.
    fn cursor_index(self) -> Option<usize> {
        match self.view {
            View::Days => None,
            View::Months => Some(self.month as usize - 1),
            View::Years => Some((self.cursor - decade_of(self.cursor) + 1) as usize),
        }
    }
}

// ── Motion ───────────────────────────────────────────────────────────────────────────────────

/// What a change of page does to the progress of a band, in widths: the leaving page goes from 0
/// to `-dir`, the arriving one from `dir` to 0, so the two always touch (no gap, no overlap).
fn band_at(dir: f32, progress: f32) -> (f32, f32) {
    (-dir * progress, dir * (1. - progress))
}

/// The share of a width the pointer has dragged the page by. Without a neighbour (the first and
/// the last year) the page only follows by `RUBBER`.
fn drag_fraction(travel: f32, width: f32, neighbour: bool) -> f32 {
    let share = travel.abs() / width.max(1.);
    if neighbour {
        share.min(1.)
    } else {
        (share * RUBBER).min(1.)
    }
}

/// Does the page lock on release? Past `DRAG_LOCK` of the width, or thrown (`velocity` in px/ms,
/// negative toward the left) toward the neighbour at `dir` fast enough, once it has left a little.
fn locks(progress: f32, velocity: f32, dir: f32) -> bool {
    progress > DRAG_LOCK || (-dir * velocity > DRAG_FLICK && progress > 0.04)
}

/// How long the page takes to finish (to lock, or to come back) when `remaining` of the width is
/// left to travel.
fn finish_ms(remaining: f32) -> f32 {
    (PAGE_MS * remaining).max(DRAG_MIN_MS)
}

/// Where the cell `at` (0..12) of a 4 x 3 page of `width` x `height` sits: its centre and size.
fn cell_rect(at: usize, width: f32, height: f32) -> (f32, f32, f32, f32) {
    let cell_width = (width - 2. * CELL_PAD - 3. * CELL_GAP) / 4.;
    let cell_height = (height - 2. * CELL_PAD - 2. * CELL_GAP) / 3.;
    let x = CELL_PAD + (at % 4) as f32 * (cell_width + CELL_GAP);
    let y = CELL_PAD + (at / 4) as f32 * (cell_height + CELL_GAP);
    (
        x + cell_width / 2.,
        y + cell_height / 2.,
        cell_width,
        cell_height,
    )
}

/// A scale and a translation, in the coordinates of the stage: `p -> scale * p + (x, y)`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    scale: f32,
    x: f32,
    y: f32,
}

impl Pose {
    /// The same pose for a stage whose corner is at `corner` in the coordinates of the window.
    fn matrix(self, corner: (f32, f32)) -> TransformationMatrix {
        TransformationMatrix {
            rotation_scale: [[self.scale, 0.], [0., self.scale]],
            translation: [
                corner.0 * (1. - self.scale) + self.x,
                corner.1 * (1. - self.scale) + self.y,
            ],
        }
    }
}

/// The camera of a change of level: one for the two grids, anchored on a cell. The upper grid
/// (months, years) zooms from 1 to `k` about a fixed point chosen so that the cell ends up filling
/// the stage; the lower one starts at `1 / k`, inside that cell, and zooms with the same camera,
/// so it arrives at scale 1, centred. The scale is geometric (`k^t`), a constant speed to the eye.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Camera {
    /// Final zoom of the upper grid.
    k: f32,
    /// The fixed point of that zoom.
    fixed: (f32, f32),
    /// Centre of the cell, and of the stage.
    cell: (f32, f32),
    centre: (f32, f32),
}

impl Camera {
    /// `cell`: centre and size of the origin cell in the upper grid; the middle cell of a 4 x 3
    /// grid when there is none (a page browsed away from its origin).
    fn new(width: f32, height: f32, cell: Option<(f32, f32, f32, f32)>) -> Self {
        let centre = (width / 2., height / 2.);
        let (x, y, cell_width, cell_height) =
            cell.unwrap_or((centre.0, centre.1, width / 4., height / 3.));
        let k = (width / cell_width).max(height / cell_height).max(1.5);
        Self {
            k,
            fixed: ((centre.0 - k * x) / (1. - k), (centre.1 - k * y) / (1. - k)),
            cell: (x, y),
            centre,
        }
    }

    /// The upper grid at `t` (0 at rest, 1 zoomed into the cell).
    fn upper(&self, t: f32) -> Pose {
        let scale = self.k.powf(t);
        Pose {
            scale,
            x: (1. - scale) * self.fixed.0,
            y: (1. - scale) * self.fixed.1,
        }
    }

    /// The lower grid at `t` (0 inside the cell, 1 at rest).
    fn lower(&self, t: f32) -> Pose {
        let zoom = self.k.powf(t);
        let scale = zoom / self.k;
        Pose {
            scale,
            x: self.fixed.0 + zoom * (self.cell.0 - self.fixed.0) - scale * self.centre.0,
            y: self.fixed.1 + zoom * (self.cell.1 - self.fixed.1) - scale * self.centre.1,
        }
    }
}

/// A change of level at linear progress `u`: the camera time `t` (down: 0 to 1; up: 1 to 0, the
/// same film backwards), the opacity of the leaving view (it fades over the first `FADE_SHARE`)
/// and of the arriving one.
fn level_frame(
    u: f32,
    up: bool,
    enter: crate::dock::CubicBezier,
    exit: crate::dock::CubicBezier,
) -> (f32, f32, f32) {
    let arriving = enter.ease(u);
    let leaving = 1. - exit.ease((u / FADE_SHARE).min(1.));
    (if up { 1. - arriving } else { arriving }, leaving, arriving)
}

/// Linear progress of a motion of `ms` that began at `start`.
fn linear(start: Instant, ms: f32, now: Instant) -> f32 {
    if ms <= 0. {
        return 1.;
    }
    (now.saturating_duration_since(start).as_secs_f32() * 1000. / ms).clamp(0., 1.)
}

/// What time and the system tell a motion when something happens: `now` (which a capture pins), and
/// whether Windows asks for no animation.
#[derive(Clone, Copy, Debug)]
struct Tick {
    now: Instant,
    reduced: bool,
}

/// The easings of the Flyout surface, read from the Theme at each frame.
#[derive(Clone, Copy, Debug)]
struct Easings {
    enter: crate::dock::CubicBezier,
    exit: crate::dock::CubicBezier,
}

/// Two pages sliding as one band, the leaving one `a`, the arriving one `b`. `from` and `to` are
/// the progress (0: `a` in place, 1: `b` in place) the motion goes between: 0 to 1 for a change of
/// unit, a share to 1 or to 0 for the end of a drag. Without `b` (the first and last years) the
/// page only comes back from its elastic offset.
#[derive(Clone, Copy, Debug)]
struct Band {
    a: Page,
    b: Option<Page>,
    dir: f32,
    from: f32,
    to: f32,
    start: Instant,
    ms: f32,
    /// The title changes: it fades in.
    retitle: bool,
}

/// A change of level: the view that leaves, and the cell the camera is anchored on.
#[derive(Clone, Copy, Debug)]
struct Level {
    out: Page,
    up: bool,
    origin: Option<usize>,
    start: Instant,
    ms: f32,
}

/// A page held by the pointer: `p` is the share of the width it has travelled, toward `next` (the
/// page at `dir`) if there is one.
#[derive(Clone, Copy, Debug)]
struct Drag {
    page: Page,
    next: Option<Place>,
    dir: f32,
    p: f32,
}

#[derive(Clone, Copy, Debug)]
enum Motion {
    Band(Band),
    Level(Level),
    Drag(Drag),
}

/// A press on the stage, before it is a drag, and the pointer's last positions (for its speed).
#[derive(Clone, Debug)]
struct Grab {
    x: f32,
    y: f32,
    samples: Vec<(f32, Instant)>,
}

/// The title of a view that changes: the share of it that shows, and how far it still is from its
/// place.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Retitle {
    opacity: f32,
    shift: f32,
}

/// What the stage draws in a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Scene {
    /// One page at rest.
    Rest(Page),
    /// Two pages of the same level side by side, each at an offset in widths of the stage.
    Band {
        a: Page,
        a_at: f32,
        b: Option<(Page, f32)>,
        title: Option<Retitle>,
    },
    /// Two levels zoomed by one camera at `t`, each with its opacity.
    Levels {
        out: Page,
        incoming: Page,
        up: bool,
        t: f32,
        out_opacity: f32,
        in_opacity: f32,
        origin: Option<usize>,
        title: Retitle,
    },
}

/// What the keyboard reaches, in Tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    /// The strip of tabs, when the Flyout has a timer: Left and Right switch.
    Tabs,
    /// The title: a level up. Inert on the last level.
    Title,
    /// Back to today; only away from it.
    Today,
    Previous,
    Next,
    /// The cells of the Months and Years views: one stop, with a cursor inside.
    Grid,
    Action,
}

/// How a change of place is shown.
#[derive(Clone, Copy, Debug)]
enum How {
    /// Not at all (the cursor moves on the page).
    Still,
    /// The card slides as a band, from the progress `from` (a drag finishing) toward `dir`.
    Unit { dir: f32, from: f32 },
    /// The camera zooms about the cell `origin`.
    Level { up: bool, origin: Option<usize> },
}

/// The whole behaviour of the Flyout apart from the system: where the user is, what moves, what the
/// keyboard has. Time and the reduced-motion setting come in as a [`Tick`], so it is tested without
/// a window or a clock.
struct Model {
    today: Date,
    place: Place,
    motion: Option<Motion>,
    grab: Option<Grab>,
    /// A drag took place since the last press: the click that ends it chooses nothing.
    dragged: bool,
    /// Width of the stage, in px: the unit of a drag.
    width: f32,
    nav: Nav,
    /// The Flyout has a strip of tabs, which is the first stop of the keyboard.
    tabs: bool,
}

impl Model {
    fn new(today: Date, width: f32) -> Self {
        Self {
            today,
            place: Place::at(today.month_of()),
            motion: None,
            grab: None,
            dragged: false,
            width,
            nav: Nav::default(),
            tabs: false,
        }
    }

    fn targets(&self) -> Vec<Target> {
        let mut targets = Vec::with_capacity(7);
        if self.tabs {
            targets.push(Target::Tabs);
        }
        if self.place.view != View::Years {
            targets.push(Target::Title);
        }
        if self.place.away(self.today) {
            targets.push(Target::Today);
        }
        targets.extend([Target::Previous, Target::Next]);
        if self.place.view != View::Days {
            targets.push(Target::Grid);
        }
        targets.push(Target::Action);
        targets
    }

    fn look(&self, target: Target) -> Look {
        match self.targets().iter().position(|at| *at == target) {
            Some(at) => self.nav.look(at),
            None => Look::Hoverable,
        }
    }

    /// The keyboard takes the grid, as the first arrow does.
    fn focus_grid(&mut self) {
        if let Some(at) = self.targets().iter().position(|at| *at == Target::Grid) {
            self.nav = Nav::on(at);
        }
    }

    /// Any motion ends where it was going: a press during one starts from there, nothing queues.
    fn settle(&mut self) {
        self.motion = None;
        self.grab = None;
    }

    /// Shows `to`. A keyboard focus stays on its button; on one that leaves (Today with today's
    /// page, the Grid with the Days view) it goes to the nearest: from the Grid to the title, from
    /// the title to the Grid when the title goes inert, else to Next.
    fn go(&mut self, to: Place, how: How, tick: Tick) {
        let from = self.place;
        if to == from {
            return;
        }
        let before = self.targets();
        let focused = self.nav.current().and_then(|at| before.get(at).copied());
        self.settle();
        let (out, incoming) = (from.page(), to.page());
        self.place = to;
        if !tick.reduced && out != incoming {
            self.motion = match how {
                How::Still => None,
                How::Unit { dir, from } => Some(Motion::Band(Band {
                    a: out,
                    b: Some(incoming),
                    dir,
                    from,
                    to: 1.,
                    start: tick.now,
                    ms: finish_ms(1. - from),
                    retitle: true,
                })),
                How::Level { up, origin } => Some(Motion::Level(Level {
                    out,
                    up,
                    origin,
                    start: tick.now,
                    ms: LEVEL_MS,
                })),
            };
        }
        if let Some(focused) = focused {
            let want = match (focused, to.view) {
                (Target::Grid, View::Days) => Target::Title,
                (Target::Title, View::Years) => Target::Grid,
                (target, _) => target,
            };
            let after = self.targets();
            let at = after
                .iter()
                .position(|target| *target == want)
                .or_else(|| after.iter().position(|target| *target == Target::Next));
            self.nav = at.map_or_else(Nav::default, Nav::on);
        }
    }

    /// The next (`+1`) or previous (`-1`) month, year or decade.
    fn step(&mut self, delta: i32, tick: Tick) {
        if let Some(to) = self.place.step(delta) {
            let dir = delta.signum() as f32;
            self.go(to, How::Unit { dir, from: 0. }, tick);
        }
    }

    fn ascend(&mut self, tick: Tick) {
        if let Some(to) = self.place.ascend() {
            let origin = to.origin(to.page());
            self.go(to, How::Level { up: true, origin }, tick);
        }
    }

    /// Down a level without choosing.
    fn back(&mut self, tick: Tick) {
        let from = self.place;
        if let Some(to) = from.descend() {
            let origin = from.origin(from.page());
            self.go(to, How::Level { up: false, origin }, tick);
        }
    }

    /// Down a level on the cell `at`.
    fn pick(&mut self, at: usize, tick: Tick) {
        if let Some(to) = self.place.pick(at) {
            let origin = Some(at);
            self.go(to, How::Level { up: false, origin }, tick);
        }
    }

    fn go_today(&mut self, tick: Tick) {
        self.moved(self.place.today(self.today), tick);
    }

    /// The cursor of the Months and Years views, and the keyboard with it.
    fn cursor(&mut self, delta: i32, tick: Tick) {
        self.focus_grid();
        self.moved(self.place.move_cursor(delta), tick);
    }

    fn moved(&mut self, movement: Move, tick: Tick) {
        match movement {
            Move::Stay => {}
            Move::Cursor(to) => self.go(to, How::Still, tick),
            Move::Page(dir, to) => self.go(to, How::Unit { dir, from: 0. }, tick),
        }
    }

    fn activate(&mut self, target: Target, tick: Tick) {
        match target {
            Target::Title => self.ascend(tick),
            Target::Today => self.go_today(tick),
            Target::Previous => self.step(-1, tick),
            Target::Next => self.step(1, tick),
            Target::Grid => {
                if let Some(at) = self.place.cursor_index() {
                    self.pick(at, tick);
                }
            }
            // The Flyout's own: it switches the tab.
            Target::Tabs | Target::Action => {}
        }
    }

    /// The shortcuts, which act wherever the focus is. `key` is the name GPUI gives the keystroke.
    /// Days: ← → and PgUp PgDn change the month. Months and Years: the arrows move the cursor (a
    /// row is 4), PgUp PgDn change the year or decade, Backspace goes down a level. Home is today.
    fn key(&mut self, key: &str, tick: Tick) -> bool {
        match (self.place.view, key) {
            (_, "home") => self.go_today(tick),
            (View::Days, "left" | "pageup") => self.step(-1, tick),
            (View::Days, "right" | "pagedown") => self.step(1, tick),
            (View::Days, _) => return false,
            (_, "backspace") => self.back(tick),
            (_, "left") => self.cursor(-1, tick),
            (_, "right") => self.cursor(1, tick),
            (_, "up") => self.cursor(-4, tick),
            (_, "down") => self.cursor(4, tick),
            (_, "pageup") => {
                self.focus_grid();
                self.step(-1, tick);
            }
            (_, "pagedown") => {
                self.focus_grid();
                self.step(1, tick);
            }
            _ => return false,
        }
        true
    }

    // ── The pointer ──────────────────────────────────────────────────────────────────────────

    /// A press on the stage. It is a drag only once the pointer has travelled `DRAG_START`.
    fn press(&mut self, x: f32, y: f32, tick: Tick) {
        self.dragged = false;
        self.grab = (!matches!(self.motion, Some(Motion::Level(_)))).then(|| Grab {
            x,
            y,
            samples: vec![(x, tick.now)],
        });
    }

    /// The pointer moves with the button down. `true` when the stage changed.
    fn drag(&mut self, x: f32, y: f32, tick: Tick) -> bool {
        let Some(grab) = self.grab.as_mut() else {
            return false;
        };
        if !matches!(self.motion, Some(Motion::Drag(_))) {
            // Mostly horizontal, and far enough: a click on a cell is not in the way of this.
            let (across, down) = ((x - grab.x).abs(), (y - grab.y).abs());
            if across < DRAG_START || across < down {
                return false;
            }
            // It starts without a jump, from where the pointer is.
            grab.x = x;
            grab.samples.clear();
            self.dragged = true;
            self.motion = Some(Motion::Drag(Drag {
                page: self.place.page(),
                next: None,
                dir: 0.,
                p: 0.,
            }));
        }
        grab.samples.push((x, tick.now));
        while grab.samples.len() > 2
            && tick.now.saturating_duration_since(grab.samples[0].1) > SPEED_WINDOW
        {
            grab.samples.remove(0);
        }
        let travel = x - grab.x;
        if let Some(Motion::Drag(drag)) = self.motion.as_mut() {
            // Toward the left is the later page.
            let dir = match travel {
                t if t < 0. => 1.,
                t if t > 0. => -1.,
                _ => drag.dir,
            };
            if dir != drag.dir {
                drag.dir = dir;
                drag.next = self.place.step(dir as i32);
            }
            drag.p = drag_fraction(travel, self.width, drag.next.is_some());
        }
        true
    }

    /// The button is released. `true` when the stage changed. The page locks (past `DRAG_LOCK`, or
    /// thrown) or comes back; under reduced motion it does so at once.
    fn release(&mut self, tick: Tick) -> bool {
        let Some(grab) = self.grab.take() else {
            return false;
        };
        let Some(Motion::Drag(drag)) = self.motion else {
            return false;
        };
        self.motion = None;
        let speed = speed(&grab.samples, tick.now);
        match drag.next {
            Some(next) if locks(drag.p, speed, drag.dir) => self.go(
                next,
                How::Unit {
                    dir: drag.dir,
                    from: drag.p,
                },
                tick,
            ),
            Some(next) if !tick.reduced => {
                self.motion = Some(Motion::Band(Band {
                    a: drag.page,
                    b: Some(next.page()),
                    dir: drag.dir,
                    from: drag.p,
                    to: 0.,
                    start: tick.now,
                    ms: finish_ms(drag.p),
                    retitle: false,
                }));
            }
            None if !tick.reduced && drag.p > 0. => {
                self.motion = Some(Motion::Band(Band {
                    a: drag.page,
                    b: None,
                    dir: drag.dir,
                    from: drag.p,
                    to: 0.,
                    start: tick.now,
                    ms: REBOUND_MS,
                    retitle: false,
                }));
            }
            _ => {}
        }
        true
    }

    // ── The frame ────────────────────────────────────────────────────────────────────────────

    /// What to draw at `now`, and whether a timed motion is still under way (another frame is
    /// then due). A motion that has run its time is over: the page it was going to is at rest.
    fn scene(&mut self, now: Instant, easings: Easings) -> (Scene, bool) {
        let rest = (Scene::Rest(self.place.page()), false);
        match self.motion {
            None => rest,
            Some(Motion::Drag(drag)) => {
                let (a_at, b_at) = band_at(drag.dir, drag.p);
                let b = drag.next.map(|next| (next.page(), b_at));
                (
                    Scene::Band {
                        a: drag.page,
                        a_at,
                        b,
                        title: None,
                    },
                    false,
                )
            }
            Some(Motion::Band(band)) => {
                let u = linear(band.start, band.ms, now);
                if u >= 1. {
                    self.motion = None;
                    return rest;
                }
                let eased = easings.enter.ease(u);
                let progress = band.from + (band.to - band.from) * eased;
                let (a_at, b_at) = band_at(band.dir, progress);
                let title = band.retitle.then_some(Retitle {
                    opacity: eased,
                    shift: band.dir * TITLE_SHIFT * (1. - eased),
                });
                (
                    Scene::Band {
                        a: band.a,
                        a_at,
                        b: band.b.map(|page| (page, b_at)),
                        title,
                    },
                    true,
                )
            }
            Some(Motion::Level(level)) => {
                let u = linear(level.start, level.ms, now);
                if u >= 1. {
                    self.motion = None;
                    return rest;
                }
                let (t, out_opacity, in_opacity) =
                    level_frame(u, level.up, easings.enter, easings.exit);
                (
                    Scene::Levels {
                        out: level.out,
                        incoming: self.place.page(),
                        up: level.up,
                        t,
                        out_opacity,
                        in_opacity,
                        origin: level.origin,
                        title: Retitle {
                            opacity: in_opacity,
                            shift: 0.,
                        },
                    },
                    true,
                )
            }
        }
    }
}

/// The pointer's samples older than this do not count for its speed.
const SPEED_WINDOW: Duration = Duration::from_millis(100);
/// A pointer that stood still this long before the release throws nothing.
const SPEED_STILL: Duration = Duration::from_millis(80);

/// The speed of the pointer at the release, in px/ms (negative toward the left).
fn speed(samples: &[(f32, Instant)], now: Instant) -> f32 {
    let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
        return 0.;
    };
    let span = last.1.saturating_duration_since(first.1).as_secs_f32() * 1000.;
    if span <= 0. || now.saturating_duration_since(last.1) > SPEED_STILL {
        return 0.;
    }
    (last.0 - first.0) / span
}

// ── View ─────────────────────────────────────────────────────────────────────────────────────

/// Width of the stage: that of the Flyout less its padding and border.
fn stage_width() -> f32 {
    let border = crate::popup_theme::current().flyout.border_horizontal();
    WIDTH - 2. * INSET - border
}

pub struct Calendar {
    id: u64,
    parts: Parts,
    locale: Locale,
    long_date: String,
    time: Option<String>,
    model: Model,
    focus: gpui::FocusHandle,
    claimed: bool,
    /// The tab shown; always the Calendar without a timer.
    tab: Tab,
    /// What the Timer tab keeps between two frames (`timer.rs`).
    timer: timer::State,
    timer_nav: Nav,
    /// The task that draws the figure of a counting session again is running.
    ticker: bool,
    /// The height the window has, in px; it follows the rows of the Timer tab.
    applied: f32,
    /// A resize is on its way.
    resizing: bool,
    /// The Bar's status of the timer changes: the Flyout draws it again.
    _follow: Option<gpui::Subscription>,
    /// A capture pins the clock to freeze a motion at a chosen moment.
    #[cfg(test)]
    pinned: Option<Instant>,
}

impl Calendar {
    fn new(id: u64, parts: Parts, cx: &mut Context<Self>) -> Self {
        // At the next minute, while the popup is open: the header and today's cell follow.
        cx.spawn(async move |calendar, cx| {
            loop {
                let second = crate::datetime::now().second;
                let wait = Duration::from_secs(60 - u64::from(second.min(59)));
                Timer::after(wait + Duration::from_millis(20)).await;
                if !crate::popup::is_open_id(id) {
                    return;
                }
                let alive = calendar.update(cx, |calendar, cx| {
                    calendar.read_now();
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
        let bar = parts.timer.as_ref().and_then(|link| link.bar.upgrade());
        let follow = bar.map(|bar| cx.observe(&bar, |_, _, cx| cx.notify()));
        let mut calendar = Self {
            id,
            parts,
            locale: Locale::user(),
            long_date: String::new(),
            time: None,
            model: Model::new(Date::new(1970, 1, 1), stage_width()),
            focus: cx.focus_handle(),
            claimed: false,
            tab: Tab::Calendar,
            timer: timer::State::default(),
            timer_nav: Nav::default(),
            ticker: false,
            applied: height(),
            resizing: false,
            _follow: follow,
            #[cfg(test)]
            pinned: None,
        };
        if calendar.parts.timer.is_some() {
            calendar.model.tabs = true;
            calendar.tab = Tab::opening(&calendar.timer_status(cx));
        }
        calendar.applied = calendar.wanted_height(cx);
        calendar.read_now();
        // Always the Days view of the current month, whatever the last visit was.
        calendar.model.place = Place::at(calendar.model.today.month_of());
        calendar
    }

    /// Today, the long date and the time, read again. A calendar left on today's month follows it
    /// into the next one at midnight.
    fn read_now(&mut self) {
        use windows::Win32::Globalization::DATE_LONGDATE;
        let moment = crate::datetime::now();
        let today = Date::new(
            i32::from(moment.year),
            u32::from(moment.month),
            u32::from(moment.day),
        );
        let model = &mut self.model;
        if model.place.shown == model.today.month_of() {
            model.place.shown = today.month_of();
        }
        if today != model.today {
            self.long_date = date_text(today, DATE_LONGDATE);
            model.today = today;
        }
        self.time = self
            .parts
            .show_time
            .then(|| time_text(moment.hour, moment.minute));
    }

    fn first_day(&self) -> u8 {
        self.parts.options.first_day.resolve(self.locale.first_day)
    }

    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(pinned) = self.pinned {
            return pinned;
        }
        Instant::now()
    }

    fn tick(&self) -> Tick {
        Tick {
            now: self.now(),
            reduced: crate::materials::reduced_motion(),
        }
    }

    /// Shows `tab`: the keyboard's highlight starts again, and the window follows the rows.
    fn switch_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.parts.timer.is_none() || self.tab == tab {
            return;
        }
        self.tab = tab;
        self.model.settle();
        self.model.nav.clear();
        self.timer_nav.clear();
        cx.notify();
    }

    /// The other tab than the one shown.
    fn other_tab(&self) -> Tab {
        match self.tab {
            Tab::Calendar => Tab::Timer,
            Tab::Timer => Tab::Calendar,
        }
    }

    /// The height the window should have for what is shown.
    fn wanted_height(&self, cx: &gpui::App) -> f32 {
        if self.parts.timer.is_none() {
            return height();
        }
        match self.tab {
            Tab::Calendar => height_of(true, MONTH + WEEKDAYS + GRID),
            Tab::Timer => timer_height(&self.timer_rows(cx)),
        }
    }

    /// Asks the window for the height of what is shown, once, outside the frame: Windows answers a
    /// resize with synchronous messages that GPUI would lose inside an update.
    fn follow_height(&mut self, cx: &mut Context<Self>) {
        let wanted = self.wanted_height(cx);
        if (wanted - self.applied).abs() < 0.5 || self.resizing {
            return;
        }
        self.resizing = true;
        let theme = crate::popup_theme::current();
        let bounds = self.parts.anchor.place(
            self.parts.options.align,
            gpui::size(px(WIDTH), px(wanted)),
            theme.flyout_anchor_gap,
            theme.flyout_screen_margin,
        );
        let id = self.id;
        cx.spawn(async move |calendar, cx| {
            let done = crate::popup::resize(id, crate::popup_theme::Kind::Flyout, bounds);
            let _ = calendar.update(cx, |calendar, _| {
                calendar.resizing = false;
                if done {
                    calendar.applied = wanted;
                }
            });
        })
        .detach();
    }

    fn activate(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Tabs => {
                let other = self.other_tab();
                self.switch_tab(other, cx);
            }
            Target::Action => {
                let _ = self
                    .parts
                    .commands
                    .send(Command::notify(method::DATETIME_SETTINGS, json!({})));
                crate::popup::close_later(self.id);
            }
            target => {
                let tick = self.tick();
                self.model.activate(target, tick);
            }
        }
    }

    /// A click on a cell. The click that ends a drag chooses nothing.
    fn pick(&mut self, at: usize) {
        if !self.model.dragged {
            let tick = self.tick();
            self.model.pick(at, tick);
        }
    }

    fn key_down(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        if self.tab == Tab::Timer {
            return self.timer_key_down(event, cx);
        }
        let stroke = &event.keystroke;
        let modifiers = &stroke.modifiers;
        // On the strip of tabs, Left and Right switch them.
        let on_strip = self
            .model
            .nav
            .current()
            .and_then(|at| self.model.targets().get(at).copied())
            == Some(Target::Tabs);
        if on_strip
            && !(modifiers.control || modifiers.alt || modifiers.platform)
            && matches!(stroke.key.as_str(), "left" | "right")
        {
            self.switch_tab(Tab::Timer, cx);
            cx.stop_propagation();
            return;
        }
        if !(modifiers.control || modifiers.alt || modifiers.platform) {
            let tick = self.tick();
            if self.model.key(stroke.key.as_str(), tick) {
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        let Some(key) = Key::from_stroke(stroke) else {
            return;
        };
        let targets = self.model.targets();
        match self
            .model
            .nav
            .press(key, &vec![true; targets.len()], event.is_held)
        {
            Press::Ignored => return,
            Press::Moved => {}
            Press::Activate(at) => {
                if let Some(&target) = targets.get(at) {
                    self.activate(target, cx);
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn pointer_moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.tab == Tab::Timer {
            // The pointer takes the highlight back from the keyboard.
            if self.timer_nav.current().is_some() {
                self.timer_nav.clear();
                cx.notify();
            }
            return;
        }
        let tick = self.tick();
        // The pointer takes the highlight back from the keyboard.
        let mut changed = self.model.nav.current().is_some();
        self.model.nav.clear();
        if event.pressed_button == Some(MouseButton::Left) {
            let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
            changed |= self.model.drag(x, y, tick);
        } else {
            // A release that never reached the window.
            changed |= self.model.release(tick);
        }
        if changed {
            cx.notify();
        }
    }

    fn pointer_released(&mut self, cx: &mut Context<Self>) {
        let tick = self.tick();
        if self.model.release(tick) {
            cx.notify();
        }
    }

    /// One of the month buttons: a 28 px glyph that answers the pointer and the keyboard.
    fn button(
        &self,
        target: Target,
        id: &'static str,
        glyph: Arc<gpui::Image>,
        hover: gpui::Rgba,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        crate::popup::highlight(
            div()
                .id(id)
                .flex_none()
                .size(px(BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::popup_theme::radius()))
                .cursor_pointer()
                .child(img(glyph).size(px(14.))),
            self.model.look(target),
            hover,
            crate::popup_theme::radius(),
        )
        .on_click(cx.listener(move |calendar, _, _, cx| {
            calendar.activate(target, cx);
            cx.notify();
        }))
        .into_any_element()
    }

    /// The text of the title of `page`: "October 2026", "2026", "2020 – 2029" (the years the
    /// calendar has).
    fn title_text(&self, page: Page) -> String {
        match page {
            Page::Days(month) => date_text(
                Date::new(month.0, month.1, 1),
                windows::Win32::Globalization::DATE_YEARMONTH,
            ),
            Page::Months(year) => year_text(year),
            Page::Years(decade) => format!(
                "{} \u{2013} {}",
                year_text(decade.max(MIN_YEAR)),
                year_text((decade + 9).min(MAX_YEAR))
            ),
        }
    }

    /// The title: a button up a level, whose text sits at the same place in the three views. On the
    /// last level it is only a text.
    fn title(
        &self,
        text: String,
        retitle: Option<Retitle>,
        ink: &Ink,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let label = div()
            .relative()
            .min_w_0()
            .truncate()
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ink.strong)
            .when_some(retitle, |label, retitle| {
                label.left(px(retitle.shift)).opacity(retitle.opacity)
            })
            .child(text);
        if self.model.place.view == View::Years {
            return title_box(div()).child(label).into_any_element();
        }
        crate::popup::highlight(
            title_box(div().id("calendar-title"))
                .cursor_pointer()
                .child(label),
            self.model.look(Target::Title),
            ink.hover,
            crate::popup_theme::radius(),
        )
        .on_click(cx.listener(|calendar, _, _, cx| {
            calendar.activate(Target::Title, cx);
            cx.notify();
        }))
        .into_any_element()
    }

    /// The row of the day names.
    fn weekdays(&self, ink: &Ink) -> gpui::Div {
        let first = self.first_day();
        div()
            .flex_none()
            .h(px(WEEKDAYS))
            .px(px(4.))
            .flex()
            .items_center()
            .when(self.parts.options.week_numbers, |row| {
                row.child(div().flex_none().w(px(WEEK_NUMBER)))
            })
            .children((0..7).map(|at| {
                let day = (usize::from(first) + at) % 7;
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink.faint)
                    .child(self.locale.days[day].clone())
            }))
    }

    /// Six weeks of the month `shown`.
    fn weeks(&self, shown: (i32, u32), ink: &Ink) -> gpui::Div {
        let first = self.first_day();
        let days = grid(shown, first);
        let week_numbers = self.parts.options.week_numbers;
        div()
            .size_full()
            .px(px(4.))
            .flex()
            .flex_col()
            .children(days.chunks(7).map(|week| {
                div()
                    .flex_none()
                    .h(px(WEEK))
                    .flex()
                    .items_center()
                    .when(week_numbers, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .w(px(WEEK_NUMBER))
                                .flex()
                                .justify_center()
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ink.faint)
                                .child(
                                    week_number(week[0], first, self.locale.first_week).to_string(),
                                ),
                        )
                    })
                    .children(week.iter().map(|day| {
                        let today = *day == self.model.today;
                        let outside = (day.year, day.month) != shown;
                        div().flex_1().flex().justify_center().child(
                            div()
                                .w(px(32.))
                                .h(px(28.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(crate::popup_theme::radius()))
                                .text_size(px(12.))
                                .when(today, |cell| {
                                    cell.bg(ink.today)
                                        .text_color(ink.strong)
                                        .font_weight(FontWeight::BOLD)
                                })
                                .when(!today, |cell| {
                                    cell.text_color(if outside { ink.outside } else { ink.text })
                                })
                                .child(day.day.to_string()),
                        )
                    }))
            }))
    }

    /// A cell of the Months and Years views. `live`: it answers the pointer and carries the
    /// cursor; a page that only passes through a motion is a picture.
    fn cell(
        &self,
        at: usize,
        cell: Cell,
        live: bool,
        ink: &Ink,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(text) = cell.text else {
            // A year the calendar does not have: an empty place, so the grid keeps its shape.
            return div().flex_1().into_any_element();
        };
        let body = div()
            .relative()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(crate::popup_theme::radius()))
            .text_size(px(13.))
            .font_weight(if cell.today {
                FontWeight::BOLD
            } else {
                FontWeight::SEMIBOLD
            })
            .text_color(if cell.today || cell.origin {
                ink.strong
            } else if cell.faint {
                ink.faint
            } else {
                ink.text
            })
            // Today is the same full cell as in the Days view; the view the user comes from keeps
            // the fill of a hovered cell, which also takes them back without choosing.
            .when(cell.today, |body| body.bg(ink.today))
            .when(cell.origin && !cell.today, |body| body.bg(ink.hover))
            .child(text);
        if !live {
            return body.into_any_element();
        }
        let look = self.model.look(Target::Grid);
        let ringed = cell.cursor && look == Look::Focused;
        let mut body = body.id(("calendar-cell", at)).cursor_pointer();
        match look {
            // Over today's cell a hovered veil goes on the fill, so the text keeps its contrast.
            Look::Hoverable if cell.today => {
                body = body.child(
                    div()
                        .id(("calendar-veil", at))
                        .absolute()
                        .top_0()
                        .right_0()
                        .bottom_0()
                        .left_0()
                        .rounded(px(crate::popup_theme::radius()))
                        .hover(|style| style.bg(ink.veil)),
                );
            }
            Look::Hoverable => {
                let (fill, strong) = (ink.hover, ink.strong);
                body = body.hover(move |style| style.bg(fill).text_color(strong));
            }
            Look::Plain | Look::Focused => {}
        }
        if ringed {
            body = body
                .when(!cell.today, |body| body.bg(ink.hover))
                .child(crate::popup::focus_ring(crate::popup_theme::radius()));
        }
        body.on_click(cx.listener(move |calendar, _, _, cx| {
            calendar.pick(at);
            cx.notify();
        }))
        .into_any_element()
    }

    /// The twelve cells of `page`, in three rows of four.
    fn cells(
        &self,
        page: Page,
        live: bool,
        ink: &Ink,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let place = self.model.place;
        let today = self.model.today;
        let origin = place.origin(page);
        let cursor = live
            .then(|| place.cursor_index().filter(|_| place.page() == page))
            .flatten();
        (0..12)
            .map(|at| {
                let cell = match page {
                    Page::Months(year) => Cell {
                        text: Some(self.locale.months[at].clone()),
                        today: year == today.year && today.month as usize == at + 1,
                        origin: origin == Some(at),
                        faint: false,
                        cursor: cursor == Some(at),
                    },
                    Page::Years(decade) => {
                        // The last year of the decade before and the first of the next.
                        let year = decade - 1 + at as i32;
                        Cell {
                            text: year_in_range(year).then(|| year_text(year)),
                            today: year == today.year,
                            origin: origin == Some(at),
                            faint: at == 0 || at == 11,
                            cursor: cursor == Some(at),
                        }
                    }
                    Page::Days(_) => Cell::default(),
                };
                self.cell(at, cell, live, ink, cx)
            })
            .collect()
    }

    /// A card: the weeks of a month, or the cells of a year or a decade.
    fn page(&self, page: Page, live: bool, ink: &Ink, cx: &mut Context<Self>) -> gpui::AnyElement {
        match page {
            Page::Days(month) => self.weeks(month, ink).into_any_element(),
            Page::Months(_) | Page::Years(_) => {
                let mut cells = self.cells(page, live, ink, cx).into_iter();
                div()
                    .size_full()
                    .p(px(CELL_PAD))
                    .flex()
                    .flex_col()
                    .gap(px(CELL_GAP))
                    .children((0..3).map(|_| {
                        div()
                            .flex_1()
                            .flex()
                            .gap(px(CELL_GAP))
                            .children(cells.by_ref().take(4))
                    }))
                    .into_any_element()
            }
        }
    }

    /// A view of the stage: its cards, each at an offset in widths, under the day names for the
    /// Days view. It fills the stage, so a camera can take it whole.
    fn pane(
        &self,
        view: View,
        cards: Vec<(Page, f32, bool)>,
        ink: &Ink,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut area = div().relative().flex_1();
        for (page, at, live) in cards {
            area = area.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w_full()
                    .left(relative(at))
                    .child(self.page(page, live, ink, cx)),
            );
        }
        div()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .left_0()
            .flex()
            .flex_col()
            .when(view == View::Days, |pane| pane.child(self.weekdays(ink)))
            .child(area)
    }
}

/// The box of the title, a button of the height of the others.
fn title_box<E: Styled>(element: E) -> E {
    element
        .flex_initial()
        .min_w_0()
        .h(px(BUTTON))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(crate::popup_theme::radius()))
}

/// What a cell of the Months and Years views shows.
#[derive(Default)]
struct Cell {
    /// `None`: a year the calendar does not have.
    text: Option<String>,
    today: bool,
    /// The month or the year the level below shows.
    origin: bool,
    /// The neighbouring years: `text-faint`, still clickable.
    faint: bool,
    cursor: bool,
}

/// Which of the two views of a change of level an element carries, and where the camera is.
#[derive(Clone, Copy)]
struct Shot {
    t: f32,
    lower: bool,
    origin: Option<usize>,
}

/// Paints its child through the camera of a change of level. Layout and hit areas stay those of
/// the untransformed child: the pose is only applied when painting (`Window::loof_with_transformation`
/// of the patched GPUI, as the Dock's and the kit's `Tilted` do), so a view in motion is a picture
/// that does not answer the pointer.
struct Zoomed {
    child: gpui::AnyElement,
    shot: Shot,
}

impl IntoElement for Zoomed {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl gpui::Element for Zoomed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let cell = self.shot.origin.map(|at| cell_rect(at, width, height));
        let camera = Camera::new(width, height, cell);
        let pose = if self.shot.lower {
            camera.lower(self.shot.t)
        } else {
            camera.upper(self.shot.t)
        };
        let corner = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        window.loof_with_transformation(pose.matrix(corner), |window| self.child.paint(window, cx));
    }
}

/// Colours of this frame, from the Theme of the popups.
struct Ink {
    strong: gpui::Rgba,
    text: gpui::Rgba,
    muted: gpui::Rgba,
    /// `text-faint`: the small captions, and the neighbouring years.
    faint: gpui::Rgba,
    /// The days of the neighbouring months: an inactive state.
    outside: gpui::Rgba,
    /// `primary-600`, which carries the strong text (5.3:1): the notch of badges.
    today: gpui::Rgba,
    hover: gpui::Rgba,
    /// The hover over today's cell: a light veil on its fill rather than another fill.
    veil: gpui::Rgba,
    rule: gpui::Rgba,
}

impl Ink {
    fn new() -> Self {
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        let faded = crate::dock_theme::faded;
        Self {
            strong: color(theme.strong),
            text: color(faded(theme.text, 0.86)),
            muted: color(theme.muted),
            faint: color(faded(theme.muted, 0.72)),
            outside: color(faded(theme.muted, 0.5)),
            today: color(theme.primary_strong),
            hover: crate::popup::row_hover(),
            veil: color(faded(theme.text, 0.1)),
            rule: color(faded(theme.text, 0.1)),
        }
    }
}

/// The "Go to today" glyph: a calendar marked with a dot, like today's cell.
fn today_glyph(color: gpui::Rgba, scale: f32) -> Arc<gpui::Image> {
    let (c, a) = crate::module_flyout::svg_paint(color);
    crate::glyphs::image(crate::glyphs::svg_document(
        &format!(
            r#"<g fill="none" stroke="{c}" stroke-opacity="{a:.3}" stroke-width="1.3" stroke-linecap="round"><rect x="2" y="3" width="10" height="9" rx="2"/><path d="M2 5.8h10M5 1.8v2M9 1.8v2"/></g><circle cx="7" cy="8.8" r="1.3" fill="{c}" fill-opacity="{a:.3}"/>"#
        ),
        "0 0 14 14",
        14.,
        14.,
        scale,
    ))
}

impl Render for Calendar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span = crate::frame_trace::span("render calendar");
        crate::popup::claim_focus(window, &self.focus, &mut self.claimed);
        let theme = crate::popup_theme::current();
        let ink = Ink::new();
        let scale = window.scale_factor();
        // The curves of the Flyout's own entrance and exit (Popup motion's): the month and
        // level changes of the calendar move like the popup does.
        let motion = theme.motion(crate::popup_theme::Kind::Flyout);
        let easings = Easings {
            enter: motion.enter_curve(),
            exit: motion.exit_curve(),
        };
        // A timed motion asks for the next frame, and only while it lasts.
        let now = self.now();
        let (scene, animating) = self.model.scene(now, easings);
        if animating {
            window.request_animation_frame();
        }
        let glyph = crate::dock_theme::faded(theme.text, 0.86);

        let header = div()
            .flex_none()
            .h(px(HEADER))
            .px(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(ink.strong)
                    .child(self.long_date.clone()),
            )
            .children(self.time.clone().map(|time| {
                div()
                    .flex_none()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink.strong)
                    .child(time)
            }));

        // The strip of tabs, and the Timer tab, which has no month, no grid and no motion.
        let status = self.timer_status(cx);
        let has_timer = self.parts.timer.is_some();
        if has_timer {
            self.timer_ticker(&status, cx);
            self.follow_height(cx);
        }
        let strip_look = if self.tab == Tab::Timer {
            let targets = self.timer_targets(cx);
            self.timer_look(&targets, timer::Target::Tabs)
        } else {
            self.model.look(Target::Tabs)
        };
        let strip = has_timer.then(|| self.tab_strip(&status, strip_look, scale, cx));
        if has_timer && self.tab == Tab::Timer {
            let targets = self.timer_targets(cx);
            let body = self.timer_body(&status, &ink, scale, cx);
            let rule = div()
                .flex_none()
                .h(px(RULE))
                .px(px(10.))
                .flex()
                .items_center()
                .child(div().w_full().h(px(1.)).bg(ink.rule));
            let action = crate::popup::highlight(
                div()
                    .id("calendar-action")
                    .flex_none()
                    .h(px(ACTION))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(crate::popup_theme::radius()))
                    .cursor_pointer()
                    .text_color(ink.text)
                    .child("Open Clock")
                    .child(
                        img(crate::module_flyout::external_glyph(ink.muted, scale)).size(px(12.)),
                    ),
                self.timer_look(&targets, timer::Target::Action),
                ink.hover,
                crate::popup_theme::radius(),
            )
            .on_click(cx.listener(|calendar, _, _, cx| {
                calendar.timer_activate(timer::Target::Action, cx);
            }));
            return self
                .card(cx)
                .child(header)
                .children(strip)
                .child(body)
                .child(rule)
                .child(action);
        }

        let retitle = match scene {
            Scene::Band { title, .. } => title,
            Scene::Levels { title, .. } => Some(title),
            Scene::Rest(_) => None,
        };
        let title = self.title(self.title_text(self.model.place.page()), retitle, &ink, cx);
        let away = self.model.place.away(self.model.today);
        let month = div()
            .flex_none()
            .h(px(MONTH))
            .pl(px(2.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(title)
            .child(div().flex_1())
            .when(away, |row| {
                row.child(self.button(
                    Target::Today,
                    "calendar-today",
                    today_glyph(crate::dock_theme::color(glyph), scale),
                    ink.hover,
                    cx,
                ))
            })
            .child(self.button(
                Target::Previous,
                "calendar-previous",
                crate::glyphs::chevron(180., glyph, 14., scale),
                ink.hover,
                cx,
            ))
            .child(self.button(
                Target::Next,
                "calendar-next",
                crate::glyphs::chevron(0., glyph, 14., scale),
                ink.hover,
                cx,
            ));

        // The stage: the same 220 px for the three views. A change of unit slides the cards of a
        // view as a band; a change of level zooms two views by one camera.
        let stage = div()
            .id("calendar-stage")
            .flex_none()
            .relative()
            .h(px(STAGE))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|calendar, event: &MouseDownEvent, _, _| {
                    let tick = calendar.tick();
                    let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                    calendar.model.press(x, y, tick);
                }),
            );
        let stage = match scene {
            Scene::Rest(page) => {
                stage.child(self.pane(page.view(), vec![(page, 0., true)], &ink, cx))
            }
            Scene::Band { a, a_at, b, .. } => {
                let current = self.model.place.page();
                let dragging = matches!(self.model.motion, Some(Motion::Drag(_)));
                let mut cards = vec![(a, a_at, !dragging && a == current)];
                if let Some((page, at)) = b {
                    cards.push((page, at, !dragging && page == current));
                }
                stage.child(self.pane(a.view(), cards, &ink, cx))
            }
            Scene::Levels {
                out,
                incoming,
                up,
                t,
                out_opacity,
                in_opacity,
                origin,
                ..
            } => {
                let leaving = self
                    .pane(out.view(), vec![(out, 0., false)], &ink, cx)
                    .opacity(out_opacity);
                let arriving = self
                    .pane(incoming.view(), vec![(incoming, 0., false)], &ink, cx)
                    .opacity(in_opacity);
                // The leaving view is the lower one when going up.
                stage
                    .child(Zoomed {
                        child: leaving.into_any_element(),
                        shot: Shot {
                            t,
                            lower: up,
                            origin,
                        },
                    })
                    .child(Zoomed {
                        child: arriving.into_any_element(),
                        shot: Shot {
                            t,
                            lower: !up,
                            origin,
                        },
                    })
            }
        };

        let rule = div()
            .flex_none()
            .h(px(RULE))
            .px(px(10.))
            .flex()
            .items_center()
            .child(div().w_full().h(px(1.)).bg(ink.rule));
        let action = crate::popup::highlight(
            div()
                .id("calendar-action")
                .flex_none()
                .h(px(ACTION))
                .px(px(10.))
                .flex()
                .items_center()
                .justify_between()
                .rounded(px(crate::popup_theme::radius()))
                .cursor_pointer()
                .text_color(ink.text)
                .child("Date & time settings")
                .child(img(crate::module_flyout::external_glyph(ink.muted, scale)).size(px(12.))),
            self.model.look(Target::Action),
            ink.hover,
            crate::popup_theme::radius(),
        )
        .on_click(cx.listener(|calendar, _, _, cx| {
            calendar.activate(Target::Action, cx);
            cx.notify();
        }));

        self.card(cx)
            .child(header)
            .children(strip)
            .child(month)
            .child(stage)
            .child(rule)
            .child(action)
    }
}

impl Calendar {
    /// The frame of the Flyout, with the keys and the pointer of its tabs.
    fn card(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        crate::popup::frame(crate::popup_theme::Kind::Flyout)
            .id("calendar")
            .p(px(INSET))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|calendar, event: &gpui::KeyDownEvent, _, cx| {
                calendar.key_down(event, cx)
            }))
            .on_mouse_move(cx.listener(|calendar, event: &MouseMoveEvent, _, cx| {
                calendar.pointer_moved(event, cx)
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|calendar, _: &MouseUpEvent, _, cx| calendar.pointer_released(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|calendar, _: &MouseUpEvent, _, cx| calendar.pointer_released(cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_default_to_the_calendar_on_the_windows_first_day() {
        assert_eq!(Options::parse(&Value::Null), Options::default());
        assert_eq!(
            Options::parse(&json!({ "click": "nope", "week_numbers": "yes", "first_day": 3 })),
            Options::default()
        );
        assert_eq!(
            Options::parse(&json!({
                "click": "tool",
                "week_numbers": true,
                "first_day": "sunday",
                "alignment": "start"
            })),
            Options {
                click: Click::Tool,
                week_numbers: true,
                first_day: FirstDay::Sunday,
                align: crate::popup::Align::Start,
            }
        );
        assert_eq!(
            Options::parse(&json!({ "click": "none" })).click,
            Click::Nothing
        );
        assert_eq!(FirstDay::Auto.resolve(6), 6);
        assert_eq!(FirstDay::Monday.resolve(6), 0);
        assert_eq!(FirstDay::Saturday.resolve(0), 5);
        assert_eq!(FirstDay::Sunday.resolve(0), 6);
    }

    #[test]
    fn days_round_trip_and_know_their_weekday() {
        assert_eq!(Date::new(1970, 1, 1).days(), 0);
        assert_eq!(Date::new(1970, 1, 1).weekday(), 3);
        // The mockup's today, a Thursday.
        assert_eq!(Date::new(2026, 10, 22).weekday(), 3);
        assert_eq!(Date::new(2000, 2, 29).plus(1), Date::new(2000, 3, 1));
        assert_eq!(Date::new(1900, 2, 28).plus(1), Date::new(1900, 3, 1));
        assert_eq!(Date::new(2024, 12, 31).plus(1), Date::new(2025, 1, 1));
        for days in -800_000..800_000_i64 {
            if days % 997 == 0 {
                assert_eq!(Date::from_days(days).days(), days);
            }
        }
    }

    #[test]
    fn months_step_across_years() {
        assert_eq!(add_months((2026, 10), 1), (2026, 11));
        assert_eq!(add_months((2026, 12), 1), (2027, 1));
        assert_eq!(add_months((2026, 1), -1), (2025, 12));
        assert_eq!(add_months((2026, 10), -22), (2024, 12));
    }

    #[test]
    fn the_grid_starts_on_the_first_day_of_the_week() {
        // October 2026 starts on a Thursday.
        let monday = grid((2026, 10), 0);
        assert_eq!(monday[0], Date::new(2026, 9, 28));
        assert_eq!(monday[41], Date::new(2026, 11, 8));
        let sunday = grid((2026, 10), 6);
        assert_eq!(sunday[0], Date::new(2026, 9, 27));
        let saturday = grid((2026, 10), 5);
        assert_eq!(saturday[0], Date::new(2026, 9, 26));
        // A month that starts on the first day still shows its 1st first.
        assert_eq!(grid((2026, 6), 0)[0], Date::new(2026, 6, 1));
        assert!(
            grid((2026, 2), 0)
                .windows(2)
                .all(|pair| pair[0].plus(1) == pair[1])
        );
    }

    #[test]
    fn week_numbers_follow_the_windows_rule() {
        let iso = |date| week_number(date, 0, FirstWeek::FourDays);
        assert_eq!(iso(Date::new(2026, 10, 19)), 43);
        assert_eq!(iso(Date::new(2025, 12, 29)), 1);
        assert_eq!(iso(Date::new(2026, 12, 28)), 53);
        assert_eq!(iso(Date::new(2027, 1, 4)), 1);
        assert_eq!(iso(Date::new(2020, 12, 28)), 53);
        // United States: Sunday weeks, the week of January 1st is the first.
        let us = |date| week_number(date, 6, FirstWeek::Holding);
        assert_eq!(us(Date::new(2026, 12, 27)), 1);
        assert_eq!(us(Date::new(2026, 10, 18)), 43);
        // The first full week.
        let full = |date| week_number(date, 0, FirstWeek::Full);
        assert_eq!(full(Date::new(2026, 1, 5)), 1);
        assert_eq!(full(Date::new(2025, 12, 29)), 52);
    }

    // ── Views and motion ──────────────────────────────────────────────────────────────

    fn today() -> Date {
        // The mockup's today.
        Date::new(2026, 10, 22)
    }

    fn model() -> Model {
        Model::new(today(), 308.)
    }

    fn easings() -> Easings {
        Easings {
            enter: crate::dock::CubicBezier(0.2, 0.8, 0.2, 1.),
            exit: crate::dock::CubicBezier(0.4, 0., 1., 1.),
        }
    }

    fn at(now: Instant) -> Tick {
        Tick {
            now,
            reduced: false,
        }
    }

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-3, "{a} is not {b}");
    }

    fn pose_of(pose: Pose, x: f32, y: f32) -> (f32, f32) {
        (pose.scale * x + pose.x, pose.scale * y + pose.y)
    }

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn decades_hold_ten_years_and_page_by_ten() {
        assert_eq!(decade_of(2026), 2020);
        assert_eq!(decade_of(2020), 2020);
        assert_eq!(decade_of(2029), 2020);
        assert_eq!(decade_of(1601), 1600);
        let mut place = Place::at((2026, 10)).ascend().unwrap().ascend().unwrap();
        assert_eq!(place.page(), Page::Years(2020));
        place = place.step(1).unwrap();
        assert_eq!(place.page(), Page::Years(2030));
        // The cursor goes with the page: 2026 -> 2036.
        assert_eq!(place.cursor, 2036);
        place = place.step(-1).unwrap().step(-1).unwrap();
        assert_eq!(place.page(), Page::Years(2010));
    }

    #[test]
    fn the_units_stop_at_the_first_and_the_last_year() {
        let first = Place::at((1601, 1));
        assert_eq!(first.step(-1), None);
        assert_eq!(first.step(1).unwrap().shown, (1601, 2));
        let last = Place::at((9999, 12));
        assert_eq!(last.step(1), None);
        assert_eq!(last.step(-1).unwrap().shown, (9999, 11));
        let months = Place::at((1601, 6)).ascend().unwrap();
        assert_eq!(months.step(-1), None);
        assert_eq!(months.step(1).unwrap().year, 1602);
        let months = Place::at((9999, 6)).ascend().unwrap();
        assert_eq!(months.step(1), None);
        // The decades: 1600 is the first page and 9990 the last.
        let years = Place::at((1605, 1)).ascend().unwrap().ascend().unwrap();
        assert_eq!(years.page(), Page::Years(1600));
        assert_eq!(years.step(-1), None);
        let years = Place::at((9995, 1)).ascend().unwrap().ascend().unwrap();
        assert_eq!(years.page(), Page::Years(9990));
        assert_eq!(years.step(1), None);
        assert!(years.step(-1).is_some());
        // A cursor never leaves the calendar.
        let end = Place {
            cursor: 9999,
            ..years
        };
        assert_eq!(end.move_cursor(1), Move::Stay);
        let first_years = Place::at((1601, 1)).ascend().unwrap().ascend().unwrap();
        let start = Place {
            cursor: 1601,
            ..first_years
        };
        assert_eq!(start.move_cursor(-2), Move::Stay);
        // No year is picked from a cell without one (the first two cells of 1600 are 1599, 1600).
        assert_eq!(first_years.pick(0), None);
        assert_eq!(first_years.pick(1), None);
        assert_eq!(first_years.pick(2).unwrap().year, 1601);
    }

    #[test]
    fn the_title_climbs_and_a_cell_comes_back_down() {
        let days = Place::at((2026, 10));
        let months = days.ascend().unwrap();
        assert_eq!(
            (months.view, months.year, months.month),
            (View::Months, 2026, 10)
        );
        let years = months.ascend().unwrap();
        assert_eq!((years.view, years.cursor), (View::Years, 2026));
        assert_eq!(years.ascend(), None);
        // A year picked: the Months view of it, on the month the Days view showed. The page 2020
        // starts with 2019, so the cell 2 is 2021.
        let picked = years.pick(2).unwrap();
        assert_eq!(
            (picked.view, picked.year, picked.month),
            (View::Months, 2021, 10)
        );
        // A month picked: the Days view of it. Nothing else changes the month.
        let picked = months.pick(2).unwrap();
        assert_eq!((picked.view, picked.shown), (View::Days, (2026, 3)));
        assert_eq!(days.pick(0), None);
        // Down without choosing drops what was browsed.
        let browsed = months.step(3).unwrap();
        assert_eq!(browsed.year, 2029);
        let back = browsed.descend().unwrap();
        assert_eq!((back.view, back.shown), (View::Days, (2026, 10)));
        assert_eq!(days.descend(), None);
        let back = years.step(1).unwrap().descend().unwrap();
        assert_eq!((back.view, back.year), (View::Months, 2026));
    }

    #[test]
    fn the_cursor_crosses_the_pages_and_keeps_its_cell() {
        let months = Place::at((2026, 10)).ascend().unwrap();
        assert_eq!(months.cursor_index(), Some(9));
        // Right and left within the year.
        assert!(matches!(months.move_cursor(1), Move::Cursor(p) if p.month == 11));
        // A row down from October is a month of next year: the page turns, forward.
        match months.move_cursor(4) {
            Move::Page(dir, p) => {
                assert_eq!(dir, 1.);
                assert_eq!((p.year, p.month), (2027, 2));
            }
            other => panic!("{other:?}"),
        }
        // December -> January of the next year; January -> December of the last.
        let december = Place {
            month: 12,
            ..months
        };
        assert!(matches!(
            december.move_cursor(1),
            Move::Page(d, p) if d == 1. && (p.year, p.month) == (2027, 1)
        ));
        let january = Place { month: 1, ..months };
        assert!(matches!(
            january.move_cursor(-1),
            Move::Page(d, p) if d == -1. && (p.year, p.month) == (2025, 12)
        ));
        // Years: 2026 sits at index 7 of the 2019..2030 page.
        let years = months.ascend().unwrap();
        assert_eq!(years.cursor_index(), Some(7));
        assert!(matches!(years.move_cursor(-4), Move::Cursor(p) if p.cursor == 2022));
        // 2029 + 1 is on the next decade: forward; 2020 - 1 on the previous.
        let edge = Place {
            cursor: 2029,
            ..years
        };
        assert!(matches!(
            edge.move_cursor(1),
            Move::Page(d, p) if d == 1. && p.cursor == 2030 && p.page() == Page::Years(2030)
        ));
        let edge = Place {
            cursor: 2020,
            ..years
        };
        assert!(matches!(
            edge.move_cursor(-1),
            Move::Page(d, p) if d == -1. && p.cursor == 2019
        ));
        // The days take no cursor.
        assert_eq!(Place::at((2026, 10)).move_cursor(1), Move::Stay);
    }

    #[test]
    fn today_stays_in_the_view() {
        let day = today();
        // Days: the month slides back to today's, in the direction it lies.
        let later = Place::at((2027, 3));
        assert!(matches!(
            later.today(day),
            Move::Page(d, p) if d == -1. && p.shown == (2026, 10)
        ));
        let earlier = Place::at((2026, 2));
        assert!(matches!(earlier.today(day), Move::Page(d, _) if d == 1.));
        assert_eq!(Place::at((2026, 10)).today(day), Move::Stay);
        // Months: another year slides; the same year only moves the cursor.
        let months = Place::at((2026, 2)).ascend().unwrap();
        assert!(matches!(
            months.today(day),
            Move::Cursor(p) if p.month == 10 && p.view == View::Months
        ));
        let other = months.step(2).unwrap();
        assert!(matches!(
            other.today(day),
            Move::Page(d, p) if d == -1. && p.year == 2026 && p.month == 10
        ));
        // Years: likewise with the decade.
        let years = months.ascend().unwrap();
        assert!(matches!(years.today(day), Move::Cursor(p) if p.cursor == 2026));
        let other = years.step(-2).unwrap();
        assert!(matches!(
            other.today(day),
            Move::Page(d, p) if d == 1. && p.cursor == 2026 && p.view == View::Years
        ));
        // "Go to today" shows when the page is not today's.
        assert!(!Place::at((2026, 10)).away(day));
        assert!(Place::at((2026, 11)).away(day));
        assert!(!months.away(day) && months.step(1).unwrap().away(day));
        assert!(!years.away(day) && years.step(1).unwrap().away(day));
        // A cursor off today's cell on today's page is not away.
        assert!(!Place { month: 3, ..months }.away(day));
    }

    #[test]
    fn the_origin_cell_is_what_the_lower_level_shows() {
        let months = Place::at((2026, 10)).ascend().unwrap();
        assert_eq!(months.origin(Page::Months(2026)), Some(9));
        // Another year than the Days view's has no origin.
        assert_eq!(months.origin(Page::Months(2027)), None);
        assert_eq!(months.origin(Page::Days((2026, 10))), None);
        let years = months.ascend().unwrap();
        assert_eq!(years.origin(Page::Years(2020)), Some(7));
        assert_eq!(years.origin(Page::Years(2030)), None);
        // A neighbour year is a cell too: 2029 is the first cell of the page of 2030 (2029..2040)
        // and the eleventh of the page of 2020.
        let months = Place::at((2029, 10)).ascend().unwrap();
        assert_eq!(months.origin(Page::Years(2030)), Some(0));
        assert_eq!(months.origin(Page::Years(2020)), Some(10));
    }

    #[test]
    fn the_stage_follows_the_place_with_a_page_for_each_level() {
        let place = Place::at((2026, 10));
        assert_eq!(place.page(), Page::Days((2026, 10)));
        assert_eq!(place.page().view(), View::Days);
        let months = place.ascend().unwrap();
        assert_eq!(months.page(), Page::Months(2026));
        // Browsing the years moves the page, not the place of the other levels.
        let years = months.ascend().unwrap().step(1).unwrap();
        assert_eq!(years.page(), Page::Years(2030));
        assert_eq!((years.shown, years.year), ((2026, 10), 2026));
    }

    #[test]
    fn a_band_is_continuous_at_every_moment() {
        for dir in [1., -1.] {
            for step in 0..=10 {
                let (out, incoming) = band_at(dir, step as f32 / 10.);
                // The two cards always touch: one width apart, no gap and no overlap.
                near(incoming - out, dir);
            }
            assert_eq!(band_at(dir, 0.), (-0., dir));
            near(band_at(dir, 0.5).0, -dir / 2.);
            near(band_at(dir, 0.5).1, dir / 2.);
            assert_eq!(band_at(dir, 1.), (-dir, 0.));
        }
    }

    #[test]
    fn a_drag_follows_locks_or_comes_back() {
        // Without a neighbour the page only follows by a quarter.
        near(drag_fraction(-100., 308., true), 100. / 308.);
        near(drag_fraction(-100., 308., false), 100. / 308. * 0.25);
        near(drag_fraction(400., 308., true), 1.);
        // Past 30 % of the width it locks, whatever the speed.
        assert!(locks(0.31, 0., 1.));
        assert!(!locks(0.29, 0., 1.));
        assert!(!locks(0.3, 0., 1.));
        // Below that, a throw locks it: toward the later page (dir +1) means leftward, negative.
        assert!(locks(0.1, -0.6, 1.));
        assert!(!locks(0.1, -0.4, 1.));
        // A throw the other way does not carry the page it is not dragging toward.
        assert!(!locks(0.1, 0.6, 1.));
        assert!(locks(0.1, 0.6, -1.));
        // And a throw needs the page to have left a little.
        assert!(!locks(0.02, -0.9, 1.));
        // The end of a drag takes the time left, 110 ms at least.
        near(finish_ms(1.), 220.);
        near(finish_ms(0.5), 110.);
        near(finish_ms(0.2), 110.);
        near(finish_ms(0.8), 176.);
    }

    #[test]
    fn the_camera_is_anchored_on_the_cell() {
        let (width, height) = (308., 220.);
        let cell = cell_rect(11, width, height);
        // Cells of 72 x 68 in 4 x 3, 4 px apart.
        near(cell.2, 72.);
        near(cell.3, 68.);
        near(cell.0, 4. + 3. * 76. + 36.);
        near(cell.1, 4. + 2. * 72. + 34.);
        let camera = Camera::new(width, height, Some(cell));
        near(camera.k, 308. / 72.);
        // The upper grid: at rest at 0; at 1 the cell fills the stage and its centre is the stage's.
        let upper = |t| camera.upper(t);
        assert_eq!(
            upper(0.),
            Pose {
                scale: 1.,
                x: 0.,
                y: 0.
            }
        );
        let (x, y) = pose_of(upper(1.), cell.0, cell.1);
        near(x, width / 2.);
        near(y, height / 2.);
        near(upper(1.).scale, camera.k);
        // Geometric: halfway is the square root of the final zoom.
        near(upper(0.5).scale, camera.k.sqrt());
        // The lower grid: at 0 it sits in the cell, at 1 at rest.
        let lower = |t| camera.lower(t);
        near(lower(0.).scale, 1. / camera.k);
        let (x, y) = pose_of(lower(0.), width / 2., height / 2.);
        near(x, cell.0);
        near(y, cell.1);
        near(lower(1.).scale, 1.);
        near(lower(1.).x, 0.);
        near(lower(1.).y, 0.);
        // The same camera: the lower grid is the upper one, in its cell, at every moment.
        for t in [0., 0.25, 0.5, 0.75, 1.] {
            near(lower(t).scale / upper(t).scale, 1. / camera.k);
            let (x, y) = pose_of(lower(t), width / 2., height / 2.);
            let (cx, cy) = pose_of(upper(t), cell.0, cell.1);
            near(x, cx);
            near(y, cy);
        }
        // Without a cell (a page browsed away from its origin) it zooms about the middle.
        let centred = Camera::new(width, height, None);
        let (x, y) = pose_of(centred.upper(1.), width / 2., height / 2.);
        near(x, width / 2.);
        near(y, height / 2.);
        near(centred.k, 4.);
    }

    #[test]
    fn a_pose_becomes_a_matrix_about_the_corner_of_the_stage() {
        let pose = Pose {
            scale: 2.,
            x: 10.,
            y: -4.,
        };
        let matrix = pose.matrix((100., 50.));
        // A point of the stage, in window coordinates: corner + local.
        let local = (30., 20.);
        let moved = matrix.apply(gpui::point(px(100. + local.0), px(50. + local.1)));
        let (x, y) = pose_of(pose, local.0, local.1);
        near(f32::from(moved.x), 100. + x);
        near(f32::from(moved.y), 50. + y);
    }

    #[test]
    fn a_change_of_level_plays_the_same_film_up_and_down() {
        let Easings { enter, exit } = easings();
        // Down: the camera goes forward, the leaving view fades out, the arriving one in.
        assert_eq!(level_frame(0., false, enter, exit), (0., 1., 0.));
        let (t, leaving, arriving) = level_frame(1., false, enter, exit);
        near(t, 1.);
        near(leaving, 0.);
        near(arriving, 1.);
        // Up: backwards.
        near(level_frame(0., true, enter, exit).0, 1.);
        near(level_frame(1., true, enter, exit).0, 0.);
        // The leaving view is gone after 60 % of the time; halfway it is on its way.
        near(level_frame(0.6, false, enter, exit).1, 0.);
        near(level_frame(0.8, false, enter, exit).1, 0.);
        let half = level_frame(0.5, false, enter, exit);
        assert!(half.1 > 0. && half.1 < 1.);
        assert!(half.2 > 0.5 && half.2 < 1., "the easing is front-loaded");
        near(half.0, half.2);
        near(level_frame(0.5, true, enter, exit).0, 1. - half.2);
    }

    #[test]
    fn a_change_of_unit_slides_for_220_ms_then_rests() {
        let start = Instant::now();
        let mut model = model();
        model.step(1, at(start));
        assert_eq!(model.place.shown, (2026, 11));
        let (scene, animating) = model.scene(start, easings());
        assert!(animating);
        match scene {
            Scene::Band { a, a_at, b, title } => {
                assert_eq!(a, Page::Days((2026, 10)));
                near(a_at, 0.);
                assert_eq!(b, Some((Page::Days((2026, 11)), 1.)));
                let title = title.unwrap();
                near(title.opacity, 0.);
                near(title.shift, 8.);
            }
            other => panic!("{other:?}"),
        }
        // Halfway through the time the band is past halfway (a front-loaded easing), and whole.
        let (scene, animating) = model.scene(start + ms(110), easings());
        assert!(animating);
        let Scene::Band { a_at, b, title, .. } = scene else {
            panic!()
        };
        let b_at = b.unwrap().1;
        assert!(a_at < -0.5);
        near(b_at - a_at, 1.);
        assert!(title.unwrap().opacity > 0.5);
        // After 220 ms: at rest on the new page, no more frames.
        let (scene, animating) = model.scene(start + ms(220), easings());
        assert_eq!(scene, Scene::Rest(Page::Days((2026, 11))));
        assert!(!animating);
        assert!(model.motion.is_none());
        // Backwards, the cards come from the other side.
        model.step(-1, at(start));
        let (scene, _) = model.scene(start, easings());
        assert!(matches!(scene, Scene::Band { b: Some((_, x)), .. } if x == -1.));
    }

    #[test]
    fn a_change_of_level_zooms_for_260_ms_then_rests() {
        let start = Instant::now();
        let mut model = model();
        model.ascend(at(start));
        assert_eq!(model.place.view, View::Months);
        let (scene, animating) = model.scene(start, easings());
        assert!(animating);
        match scene {
            Scene::Levels {
                out,
                incoming,
                up,
                t,
                out_opacity,
                in_opacity,
                origin,
                title,
            } => {
                assert_eq!(out, Page::Days((2026, 10)));
                assert_eq!(incoming, Page::Months(2026));
                assert!(up);
                // Up: the film runs backwards from the cell zoomed in.
                near(t, 1.);
                near(out_opacity, 1.);
                near(in_opacity, 0.);
                assert_eq!(origin, Some(9));
                near(title.opacity, 0.);
                near(title.shift, 0.);
            }
            other => panic!("{other:?}"),
        }
        let Scene::Levels { t, .. } = model.scene(start + ms(130), easings()).0 else {
            panic!()
        };
        assert!(t > 0. && t < 1.);
        // Not over at 259 ms, over at 260.
        assert!(model.scene(start + ms(259), easings()).1);
        let (scene, animating) = model.scene(start + ms(260), easings());
        assert_eq!(scene, Scene::Rest(Page::Months(2026)));
        assert!(!animating);
        // Down on a picked cell: anchored on it, camera forward.
        model.pick(2, at(start));
        let (scene, _) = model.scene(start, easings());
        assert!(matches!(
            scene,
            Scene::Levels {
                up: false,
                origin: Some(2),
                out: Page::Months(2026),
                incoming: Page::Days((2026, 3)),
                ..
            }
        ));
        // Down without choosing comes from the cell of the month the Days view had.
        let mut model = self::model();
        model.ascend(at(start));
        model.back(at(start));
        let (scene, _) = model.scene(start, easings());
        assert!(matches!(
            scene,
            Scene::Levels {
                up: false,
                origin: Some(9),
                ..
            }
        ));
        assert_eq!(model.place, Place::at((2026, 10)));
    }

    #[test]
    fn reduced_motion_makes_every_change_instant() {
        let still = Tick {
            now: Instant::now(),
            reduced: true,
        };
        let mut model = model();
        model.step(1, still);
        model.ascend(still);
        model.ascend(still);
        // The page of 2020 starts with 2019: the cell 4 is 2023.
        model.pick(4, still);
        assert!(model.motion.is_none());
        assert_eq!(model.place.view, View::Months);
        assert_eq!(model.place.year, 2023);
        let (scene, animating) = model.scene(still.now, easings());
        assert_eq!(scene, Scene::Rest(Page::Months(2023)));
        assert!(!animating);
        // A drag still follows the pointer, and locks without animation.
        model.press(200., 100., still);
        assert!(model.drag(150., 100., still));
        assert!(matches!(model.motion, Some(Motion::Drag(_))));
        assert!(model.drag(20., 100., still));
        assert!(model.release(still));
        assert!(model.motion.is_none());
        assert_eq!(model.place.year, 2024);
        // Cancelled, it is back at once.
        model.press(200., 100., still);
        model.drag(180., 100., still);
        model.drag(170., 100., still);
        assert!(model.release(still));
        assert!(model.motion.is_none());
        assert_eq!(model.place.year, 2024);
    }

    #[test]
    fn the_keyboard_has_a_map_for_each_view() {
        let tick = at(Instant::now());
        let mut model = model();
        // Days: the arrows and the pages change the month, Backspace does nothing.
        assert!(model.key("right", tick));
        assert!(model.key("pagedown", tick));
        assert!(model.key("left", tick));
        assert_eq!(model.place.shown, (2026, 11));
        assert!(!model.key("backspace", tick));
        assert!(!model.key("up", tick));
        assert!(model.key("home", tick));
        assert_eq!(model.place.shown, (2026, 10));
        // Months: the arrows move a cursor (and the keyboard takes the grid).
        model.ascend(tick);
        assert!(model.key("down", tick));
        assert_eq!((model.place.year, model.place.month), (2027, 2));
        assert_eq!(model.targets()[model.nav.current().unwrap()], Target::Grid);
        assert!(model.key("left", tick));
        assert_eq!(model.place.month, 1);
        assert!(model.key("pageup", tick));
        assert_eq!((model.place.year, model.place.month), (2026, 1));
        // Home: today, in the view.
        assert!(model.key("home", tick));
        assert_eq!(
            (model.place.view, model.place.year, model.place.month),
            (View::Months, 2026, 10)
        );
        // Years.
        model.ascend(tick);
        assert!(model.key("pagedown", tick));
        assert_eq!(model.place.cursor, 2036);
        assert!(model.key("up", tick));
        assert_eq!(model.place.cursor, 2032);
        assert!(model.key("home", tick));
        assert_eq!(model.place.cursor, 2026);
        // Backspace goes down one level, then another; nothing is chosen.
        assert!(model.key("backspace", tick));
        assert_eq!(model.place.view, View::Months);
        assert!(model.key("backspace", tick));
        assert_eq!(model.place, Place::at((2026, 10)));
        assert!(!model.key("a", tick));
    }

    #[test]
    fn the_grid_is_one_tab_stop_and_the_last_title_is_inert() {
        let tick = at(Instant::now());
        let mut model = model();
        use Target::*;
        assert_eq!(model.targets(), [Title, Previous, Next, Action]);
        model.step(1, tick);
        assert_eq!(model.targets(), [Title, Today, Previous, Next, Action]);
        model.ascend(tick);
        assert_eq!(model.targets(), [Title, Previous, Next, Grid, Action]);
        model.ascend(tick);
        assert_eq!(model.targets(), [Previous, Next, Grid, Action]);
    }

    #[test]
    fn the_keyboard_focus_follows_its_target_across_the_levels() {
        let tick = at(Instant::now());
        let mut model = model();
        model.ascend(tick);
        // On the title: it stays on it going up, then moves to the grid when the title goes inert.
        model.nav = Nav::on(0);
        model.ascend(tick);
        assert_eq!(model.targets()[model.nav.current().unwrap()], Target::Grid);
        // On the grid: down by Backspace to the Months view, it stays; the Days view has no grid,
        // the title takes it.
        model.back(tick);
        assert_eq!(model.targets()[model.nav.current().unwrap()], Target::Grid);
        model.back(tick);
        assert_eq!(model.targets()[model.nav.current().unwrap()], Target::Title);
        // On Today, which leaves with the away page, it goes to Next.
        model.step(1, tick);
        let today = model
            .targets()
            .iter()
            .position(|at| *at == Target::Today)
            .unwrap();
        model.nav = Nav::on(today);
        model.go_today(tick);
        assert_eq!(model.targets()[model.nav.current().unwrap()], Target::Next);
        // A pointer-driven Flyout shows no focus after a change.
        let mut model = self::model();
        model.step(1, tick);
        model.ascend(tick);
        assert_eq!(model.nav.current(), None);
    }

    #[test]
    fn a_press_during_a_motion_ends_it_and_starts_from_where_it_went() {
        let start = Instant::now();
        let mut model = model();
        model.step(1, at(start));
        model.step(1, at(start + ms(50)));
        assert_eq!(model.place.shown, (2026, 12));
        let (scene, _) = model.scene(start + ms(50), easings());
        // The card that leaves is the one that was arriving: no queue.
        assert!(matches!(
            scene,
            Scene::Band {
                a: Page::Days((2026, 11)),
                ..
            }
        ));
    }

    #[test]
    fn a_drag_starts_past_6_px_and_across_the_grid_only() {
        let start = Instant::now();
        let mut model = model();
        model.press(100., 100., at(start));
        // A click does not move; a vertical move is not a drag.
        assert!(!model.drag(104., 100., at(start)));
        assert!(!model.drag(100., 130., at(start)));
        assert!(model.motion.is_none() && !model.dragged);
        // Across, and far enough: it starts from where the pointer is, without a jump.
        assert!(model.drag(90., 101., at(start)));
        assert!(model.dragged);
        let Some(Motion::Drag(drag)) = model.motion else {
            panic!()
        };
        near(drag.p, 0.);
        // Another 77 px toward the left: a quarter of the width, toward the later month.
        model.drag(13., 101., at(start));
        let Some(Motion::Drag(drag)) = model.motion else {
            panic!()
        };
        assert_eq!(drag.dir, 1.);
        assert_eq!(drag.next.unwrap().shown, (2026, 11));
        near(drag.p, 77. / 308.);
        let (scene, animating) = model.scene(start, easings());
        assert!(
            !animating,
            "a drag follows the pointer, it asks for no frames"
        );
        let Scene::Band { a_at, b, title, .. } = scene else {
            panic!()
        };
        near(a_at, -77. / 308.);
        near(b.unwrap().1, 1. - 77. / 308.);
        assert!(title.is_none());
        // Under 30 % and still, it comes back: the place is the same.
        let still = start + ms(500);
        assert!(model.release(at(still)));
        assert_eq!(model.place.shown, (2026, 10));
        let Some(Motion::Band(band)) = model.motion else {
            panic!()
        };
        near(band.from, 77. / 308.);
        near(band.to, 0.);
        near(band.ms, 110.);
        // Dragged back toward the earlier month, the neighbour is built on the other side.
        model.press(100., 100., at(still));
        model.drag(120., 100., at(still));
        model.drag(160., 100., at(still));
        let Some(Motion::Drag(drag)) = model.motion else {
            panic!()
        };
        assert_eq!((drag.dir, drag.next.unwrap().shown), (-1., (2026, 9)));
    }

    #[test]
    fn a_dragged_page_locks_past_30_percent_or_when_thrown() {
        let start = Instant::now();
        // A long drag, slow: locks on the next month and finishes the rest of the way.
        let mut model = model();
        model.press(250., 100., at(start));
        model.drag(240., 100., at(start));
        model.drag(100., 100., at(start + ms(600)));
        model.drag(140., 100., at(start + ms(1200)));
        // 100 px: a third of the width.
        assert!(model.release(at(start + ms(1500))));
        assert_eq!(model.place.shown, (2026, 11));
        let Some(Motion::Band(band)) = model.motion else {
            panic!()
        };
        near(band.from, 100. / 308.);
        near(band.to, 1.);
        near(band.ms, 220. * (1. - 100. / 308.));
        // A flick: a short drag at a speed above 0.5 px/ms.
        let mut model = self::model();
        model.press(250., 100., at(start));
        model.drag(240., 100., at(start + ms(1)));
        model.drag(200., 100., at(start + ms(40)));
        model.drag(180., 100., at(start + ms(60)));
        assert!(model.release(at(start + ms(70))));
        assert_eq!(model.place.shown, (2026, 11));
        // The same drag, stopped before the release, throws nothing.
        let mut model = self::model();
        model.press(250., 100., at(start));
        model.drag(240., 100., at(start + ms(1)));
        model.drag(200., 100., at(start + ms(40)));
        model.drag(180., 100., at(start + ms(60)));
        assert!(model.release(at(start + ms(400))));
        assert_eq!(model.place.shown, (2026, 10));
        // A dragged unit is the unit of the view: a year in the Months view, to the right the
        // earlier one.
        let mut model = self::model();
        model.ascend(at(start));
        model.settle();
        model.press(10., 100., at(start));
        model.drag(30., 100., at(start));
        model.drag(200., 100., at(start + ms(800)));
        assert!(model.release(at(start + ms(1500))));
        assert_eq!(model.place.year, 2025);
        assert_eq!(model.place.view, View::Months);
    }

    #[test]
    fn at_the_first_and_last_year_the_page_resists_and_comes_back() {
        let start = Instant::now();
        let mut model = model();
        model.place = Place::at((1601, 1));
        model.press(100., 100., at(start));
        model.drag(120., 100., at(start));
        // Toward the earlier page, which does not exist: a quarter of the travel.
        model.drag(220., 100., at(start));
        let Some(Motion::Drag(drag)) = model.motion else {
            panic!()
        };
        assert!(drag.next.is_none());
        near(drag.p, 100. / 308. * 0.25);
        let (scene, _) = model.scene(start, easings());
        let Scene::Band { a_at, b, .. } = scene else {
            panic!()
        };
        near(a_at, 100. / 308. * 0.25);
        assert!(b.is_none());
        let released = start + ms(500);
        assert!(model.release(at(released)));
        assert_eq!(model.place.shown, (1601, 1));
        let Some(Motion::Band(band)) = model.motion else {
            panic!()
        };
        assert!(band.b.is_none());
        near(band.ms, 180.);
        // The offset goes back to nothing, in time, then the page rests.
        let (scene, animating) = model.scene(released + ms(180), easings());
        assert_eq!(scene, Scene::Rest(Page::Days((1601, 1))));
        assert!(!animating);
    }

    #[test]
    fn the_click_that_ends_a_drag_chooses_nothing_and_a_new_press_clears_it() {
        let start = Instant::now();
        let mut model = model();
        model.press(100., 100., at(start));
        model.drag(80., 100., at(start));
        assert!(model.dragged);
        model.release(at(start));
        assert!(model.dragged);
        model.press(100., 100., at(start));
        assert!(!model.dragged);
        // No press during a change of level: the picture does not answer the pointer.
        model.ascend(at(start));
        model.press(100., 100., at(start));
        assert!(model.grab.is_none());
    }

    #[test]
    fn a_key_during_a_drag_drops_it() {
        let start = Instant::now();
        let mut model = model();
        model.press(100., 100., at(start));
        model.drag(80., 100., at(start));
        model.drag(60., 100., at(start));
        assert!(model.key("pagedown", at(start)));
        assert_eq!(model.place.shown, (2026, 11));
        // The drag is gone: only the band of the key is under way.
        assert!(matches!(model.motion, Some(Motion::Band(_))));
        assert!(!model.release(at(start)));
    }
}

/// The views and their motion must produce pixels in a real GPUI window, read back
/// in-process.
///
/// The Flyout is the real `Calendar` in a transparent window outside every screen; the capture
/// reads its own swap chain (`loof_gpui_kit::capture`), never the screen. The clock is pinned, so a
/// motion stops at the moment asked for. The images go to `target/captures-b8-calendar`. It opens a
/// window for a few seconds, so it is ignored by default:
/// `cargo test calendar::capture -- --ignored`.
#[cfg(test)]
mod capture {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{
        Application, Bounds, Entity, WindowBackgroundAppearance, WindowBounds, WindowKind,
        WindowOptions,
    };

    use super::*;
    use crate::module_flyout::capture::{Hosted, park};

    type Script = Box<dyn Fn(&mut Calendar, Instant)>;

    fn easings() -> Easings {
        Easings {
            enter: crate::dock::CubicBezier(0.2, 0.8, 0.2, 1.),
            exit: crate::dock::CubicBezier(0.4, 0., 1., 1.),
        }
    }

    fn run(steps: Vec<(&'static str, Vec<Duration>, Script)>) -> std::path::PathBuf {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/captures-b8-calendar");
        std::fs::create_dir_all(&out).expect("output folder");
        let target = out.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let (commands, _core) = std::sync::mpsc::channel();
            let screen = Bounds::new(
                gpui::point(px(0.), px(0.)),
                gpui::size(px(1920.), px(1080.)),
            );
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
                options: Options::default(),
                show_time: true,
                timer: None,
            };
            let slot: Rc<RefCell<Option<Entity<Calendar>>>> = Rc::default();
            let kept = slot.clone();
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
                        let calendar = cx.new(|cx| Calendar::new(1, parts, cx));
                        *kept.borrow_mut() = Some(calendar.clone());
                        cx.new(|_| Hosted(calendar.into()))
                    },
                )
                .expect("window");
            cx.spawn(async move |cx| {
                let size = (WIDTH, height());
                for _ in 0..2 {
                    let _ = handle.update(cx, |_, window, _| park(window, size));
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                }
                let calendar = slot.borrow().clone().expect("calendar");
                // One moment of reference for the whole run: a step acts at `base`, a shot is
                // taken `after` it.
                let base = Instant::now();
                for (name, shots, script) in steps {
                    let _ = calendar.update(cx, |calendar, cx| {
                        calendar.pinned = Some(base);
                        script(calendar, base);
                        cx.notify();
                    });
                    for after in shots {
                        let _ = calendar.update(cx, |calendar, cx| {
                            calendar.pinned = Some(base + after);
                            cx.notify();
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(350))
                            .await;
                        let file = target.join(format!("{name}-{}ms.png", after.as_millis()));
                        let result = loof_gpui_kit::capture::capture_to(handle, cx, &file).await;
                        if let Err(error) = &result {
                            eprintln!("[capture] {name}: {error}");
                        }
                    }
                    // A step ends settled, whatever its shots: the next one starts from rest.
                    let _ = calendar.update(cx, |calendar, cx| {
                        let later = base + Duration::from_secs(5);
                        calendar.pinned = Some(later);
                        let _ = calendar.model.scene(later, easings());
                        cx.notify();
                    });
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        out
    }

    fn moving(at: Instant) -> Tick {
        Tick {
            now: at,
            reduced: false,
        }
    }

    fn after(ms: &[u64]) -> Vec<Duration> {
        ms.iter().map(|ms| Duration::from_millis(*ms)).collect()
    }

    #[test]
    #[ignore = "opens a GPUI window outside every screen and reads its own swap chain"]
    fn the_views_and_their_motion_paint_in_a_cpu_window() {
        let rest = after(&[0]);
        let step = |script: fn(&mut Calendar, Instant)| -> Script { Box::new(script) };
        let out = run(vec![
            ("01-days", rest.clone(), step(|_, _| {})),
            (
                "02-days-next",
                after(&[40, 110, 180]),
                step(|c, t| c.model.step(1, moving(t))),
            ),
            (
                "03-months-up",
                after(&[0, 65, 130, 195, 260]),
                step(|c, t| c.model.ascend(moving(t))),
            ),
            (
                "04-months-next",
                after(&[110]),
                step(|c, t| c.model.step(1, moving(t))),
            ),
            (
                "05-months-cursor",
                rest.clone(),
                step(|c, t| {
                    c.model.step(-1, moving(t));
                    c.model.key("right", moving(t));
                }),
            ),
            (
                "06-years-up",
                after(&[0, 65, 130, 195]),
                step(|c, t| c.model.ascend(moving(t))),
            ),
            (
                "07-years-cursor",
                rest.clone(),
                step(|c, t| {
                    c.model.key("right", moving(t));
                }),
            ),
            (
                "08-years-next",
                after(&[110]),
                step(|c, t| c.model.step(1, moving(t))),
            ),
            (
                "09-years-pick",
                after(&[65, 130, 195]),
                step(|c, t| c.model.pick(5, moving(t))),
            ),
            (
                "10-months-pick",
                after(&[65, 130, 195]),
                step(|c, t| c.model.pick(3, moving(t))),
            ),
            (
                "11-days-drag",
                rest.clone(),
                step(|c, t| {
                    c.model.press(200., 120., moving(t));
                    c.model.drag(180., 120., moving(t));
                    c.model.drag(100., 120., moving(t));
                }),
            ),
            (
                "12-days-drag-released",
                rest.clone(),
                step(|c, t| {
                    c.model.release(moving(t));
                    c.model.go_today(moving(t));
                }),
            ),
        ]);
        let size = |name: &str| {
            std::fs::metadata(out.join(name))
                .unwrap_or_else(|_| panic!("{name} was not written"))
                .len()
        };
        assert!(size("01-days-0ms.png") > 0);
        // A frame in the middle of a zoom is not the view at rest.
        assert_ne!(
            std::fs::read(out.join("03-months-up-130ms.png")).unwrap(),
            std::fs::read(out.join("03-months-up-260ms.png")).unwrap()
        );
        assert_ne!(
            std::fs::read(out.join("02-days-next-110ms.png")).unwrap(),
            std::fs::read(out.join("02-days-next-180ms.png")).unwrap()
        );
    }
}
