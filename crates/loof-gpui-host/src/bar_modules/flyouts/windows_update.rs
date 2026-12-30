//! The Flyout of the Windows Update Module of the Bar. Its chip is in `../windows_update.rs`.
//!
//! While Windows waits for a restart: the planned time and the active hours, the updates that wait
//! for it (three at most; the full list lives in Windows Update) and Restart now, which asks first,
//! in place, with the focus on Cancel. Without a restart (`show = "pending"`): the updates ready to
//! install, and no button, since Windows installs them. The bottom action opens Windows Update.
//!
//! The list comes from the Windows Update Agent, which takes seconds: the Flyout opens with what the
//! core has, and asks for its detail again when the topic's `rev` moves, which is how the list
//! arrives. It never polls.

use std::time::Duration;

use gpui::{Context, FontWeight, div, prelude::*, px};
use loof_ipc::windows_update::{
    ActiveHours, ListKind, LocalTime, WindowsUpdateDetail, WindowsUpdateState, method,
};
use serde_json::{Value, json};

use crate::module_flyout::{Feed, Figure, Ink, Line, ModuleFlyout, Parts, State, Target, header};
use crate::popup::nav::Look;

/// Whether a click on the chip opens this Flyout.
pub(super) fn has_flyout() -> bool {
    true
}

/// The Flyout asks once, on opening, and again when the topic's `rev` moves.
pub(super) fn cadence() -> Option<Duration> {
    None
}

fn read(detail: Option<&Value>) -> Option<WindowsUpdateDetail> {
    detail.and_then(|detail| serde_json::from_value(detail.clone()).ok())
}

// ── Text ─────────────────────────────────────────────────────────────────────────────────────

/// Days since 1970-01-01 of a calendar date (proleptic Gregorian).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn days(time: &LocalTime) -> i64 {
    days_from_civil(
        i64::from(time.year),
        i64::from(time.month),
        i64::from(time.day),
    )
}

fn minutes_of_day(time: &LocalTime) -> i64 {
    i64::from(time.hour) * 60 + i64::from(time.minute)
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// When Windows plans to restart, as the Flyout says it at `now`: `Tonight, 03:00` for the small
/// hours that come next, then `Today`, `Tomorrow`, the weekday for the week, the date after that.
/// A time already past is only the clock.
fn when_text(planned: &LocalTime, now: &LocalTime) -> String {
    let gap = days(planned) - days(now);
    let ahead = gap * 1440 + minutes_of_day(planned) - minutes_of_day(now);
    let clock = planned.clock();
    if ahead <= 0 {
        return clock;
    }
    if planned.hour < 5 && (0..=1).contains(&gap) && ahead <= 12 * 60 {
        return format!("Tonight, {clock}");
    }
    match gap {
        0 => format!("Today, {clock}"),
        1 => format!("Tomorrow, {clock}"),
        2..=6 => {
            // 1970-01-01 was a Thursday.
            let weekday = (days(planned) + 4).rem_euclid(7) as usize;
            format!("{}, {clock}", WEEKDAYS[weekday])
        }
        _ => format!(
            "{} {}, {clock}",
            planned.day,
            MONTHS[usize::from(planned.month.clamp(1, 12)) - 1]
        ),
    }
}

/// `08:00 – 18:00`.
fn hours_text(hours: ActiveHours) -> String {
    format!("{:02}:00 – {:02}:00", hours.start, hours.end)
}

/// `3 updates`, `1 update`.
fn count_text(count: u32) -> String {
    format!("{count} update{}", if count == 1 { "" } else { "s" })
}

// ── Lines ────────────────────────────────────────────────────────────────────────────────────

/// A plain row: a muted label and its value.
fn row(label: &str, value: String) -> Line {
    Line::Fact {
        label: label.to_owned(),
        value: Figure::plain(value),
        app: false,
    }
}

/// The most characters of an update's title that fit the row of the Flyout. GPUI clips a long text
/// at the edge of its box without an ellipsis, so the title is cut here, on characters.
const TITLE_FITS: usize = 42;

/// `title` within `fits` characters: a long one loses the middle, so that the number of the update
/// (`(KB5068861)`), which is what identifies it, stays at the end.
fn fit_title(title: &str, fits: usize) -> String {
    let title = title.trim();
    if title.chars().count() <= fits {
        return title.to_owned();
    }
    let number = title
        .rfind(" (KB")
        .filter(|at| title.ends_with(')') && title[*at..].len() <= 16)
        .map(|at| title[at + 1..].to_owned());
    let (kept, tail) = match number {
        Some(number) => (
            fits.saturating_sub(number.chars().count() + 2),
            format!("… {number}"),
        ),
        None => (fits.saturating_sub(1), "…".to_owned()),
    };
    let head: String = title.chars().take(kept).collect();
    format!("{}{tail}", head.trim_end())
}

/// An update of the list: its title in the text colour.
fn entry(title: &str) -> Line {
    Line::Fact {
        label: fit_title(title, TITLE_FITS),
        value: Figure::plain(""),
        app: true,
    }
}

/// The updates of the list: a caption, then one row each.
fn updates(lines: &mut Vec<Line>, caption: &'static str, detail: &WindowsUpdateDetail) {
    if !detail.known {
        if detail.searching {
            lines.push(Line::Message("Checking for updates…"));
        }
        return;
    }
    if detail.updates.is_empty() {
        return;
    }
    lines.push(Line::Caption(caption));
    lines.extend(detail.updates.iter().map(|update| entry(&update.title)));
}

/// The lines for `state` and `detail` at the local time `now`; `confirming`: Restart now has been
/// pressed and is waiting for its answer.
fn build(
    state: &WindowsUpdateState,
    detail: &WindowsUpdateDetail,
    confirming: bool,
    now: &LocalTime,
) -> Vec<Line> {
    if state.restart {
        let mut lines = vec![Line::Header {
            title: "Windows Update",
            value: Some("Restart required".to_owned()),
            muted: false,
            warn: true,
        }];
        if let Some(planned) = &state.scheduled {
            lines.push(row("Scheduled restart", when_text(planned, now)));
        }
        if let Some(hours) = detail.active_hours {
            lines.push(row("Active hours", hours_text(hours)));
        }
        if confirming {
            lines.push(Line::Confirm {
                title: "Restart now?",
                message: "Apps will close. Save your work first.",
                cancel: "Cancel",
                accept: "Restart",
            });
        } else {
            if detail.kind == ListKind::Waiting {
                updates(&mut lines, "Waiting for restart", detail);
            }
            lines.push(Line::Button {
                label: "Restart now",
                target: Target::Restart,
            });
        }
        return lines;
    }
    let count = if detail.known && detail.kind == ListKind::Ready {
        detail.total
    } else {
        state.pending
    };
    let value = if detail.known && detail.kind == ListKind::Ready && count == 0 {
        Some("Up to date".to_owned())
    } else {
        (count > 0).then(|| count_text(count))
    };
    let mut lines = vec![Line::Header {
        title: "Windows Update",
        value,
        muted: true,
        warn: false,
    }];
    if detail.kind == ListKind::Ready {
        updates(&mut lines, "Ready to install", detail);
        if detail.known && detail.updates.is_empty() {
            lines.push(Line::Message("Nothing is waiting to be installed."));
        } else if !detail.known && !detail.searching {
            lines.push(Line::Message("Updates are unavailable."));
        }
    }
    lines
}

/// The local time, for the words of the planned restart.
fn local_now() -> LocalTime {
    let now = crate::datetime::now();
    LocalTime {
        year: now.year,
        month: now.month as u8,
        day: now.day as u8,
        hour: now.hour as u8,
        minute: now.minute as u8,
    }
}

/// The lines above the bottom action. `parts.options` are the options of the Module's
/// declaration, `feed.value` the last value of its topic, and `detail` the raw answer of
/// `system.module_detail` for `windows_update`, `None` before the first one.
pub(super) fn lines(
    _parts: &Parts,
    detail: Option<&Value>,
    feed: &Feed,
    state: &State,
) -> Vec<Line> {
    let detail = read(detail);
    // The topic is the freshest word on the restart; the detail answers while it is still silent.
    let topic = feed
        .value
        .as_ref()
        .and_then(|value| serde_json::from_value::<WindowsUpdateState>(value.clone()).ok())
        .or_else(|| detail.as_ref().map(|detail| detail.state.clone()))
        .unwrap_or_default();
    let Some(detail) = detail else {
        // The core has not answered yet; a restart is already known from the topic.
        if topic.restart {
            return build(
                &topic,
                &WindowsUpdateDetail::default(),
                state.confirming,
                &local_now(),
            );
        }
        return vec![
            header("Windows Update", None),
            Line::Message("Checking for updates…"),
        ];
    };
    build(&topic, &detail, state.confirming, &local_now())
}

/// The bottom action (a `Line::Action`), under a rule: Windows Update itself, where the whole list
/// and the choice of the time of the restart are.
pub(super) fn action(_parts: &Parts, _detail: Option<&Value>, _feed: &Feed) -> Option<Line> {
    Some(Line::Action {
        label: "Open Windows Update",
        method: method::OPEN,
        params: json!({}),
    })
}

// ── Drawing ──────────────────────────────────────────────────────────────────────────────────

/// A 30 px button of the Flyout: outlined, or the one primary (orchid) control.
fn button(
    ink: &Ink,
    id: &'static str,
    label: &'static str,
    primary: bool,
    look: Look,
    radius: f32,
) -> gpui::Stateful<gpui::Div> {
    let base = div()
        .id(id)
        .relative()
        .flex_none()
        .h(px(30.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius))
        .border_1()
        .cursor_pointer()
        .whitespace_nowrap()
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label);
    let base = if primary {
        base.bg(ink.accent)
            .border_color(ink.accent)
            .text_color(gpui::white())
    } else {
        base.border_color(ink.track).text_color(ink.text)
    };
    match look {
        Look::Hoverable if primary => {
            let lifted = crate::dock_theme::color(crate::popup_theme::current().primary_hover);
            base.hover(move |style| style.bg(lifted))
        }
        Look::Hoverable => {
            let (fill, strong) = (ink.hover, ink.strong);
            base.hover(move |style| style.bg(fill).text_color(strong))
        }
        Look::Plain => base,
        Look::Focused => base.child(crate::popup::focus_ring(radius)),
    }
}

impl ModuleFlyout {
    /// The button row of the Flyout (Restart now).
    pub(in crate::module_flyout) fn primary_button(
        &self,
        ink: &Ink,
        label: &'static str,
        target: Target,
        look: &dyn Fn(Target) -> Look,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let radius = crate::popup_theme::current().radius;
        div()
            .flex_none()
            .h(px(crate::module_flyout::BUTTONS))
            .px(px(10.))
            .pt(px(6.))
            .flex()
            .items_start()
            .child(
                button(
                    ink,
                    "module-flyout-button",
                    label,
                    true,
                    look(target),
                    radius,
                )
                .on_click(cx.listener(move |flyout, _, _, cx| flyout.activate(target, cx))),
            )
            .into_any_element()
    }

    /// The confirmation that replaces the button: the question, its consequence, and the two answers
    /// on the right, the keyboard on Cancel when it opens.
    pub(in crate::module_flyout) fn confirmation(
        &self,
        ink: &Ink,
        (title, message): (&'static str, &'static str),
        (cancel, accept): (&'static str, &'static str),
        look: &dyn Fn(Target) -> Look,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = crate::popup_theme::current();
        let confirm = theme.windows_update_confirm;
        div()
            .flex_none()
            .h(px(crate::module_flyout::CONFIRM))
            .px(px(4.))
            .pt(px(4.))
            .pb(px(6.))
            .child(
                div()
                    .size_full()
                    .p(px(confirm.padding))
                    .rounded(px(confirm.radius))
                    .bg(crate::dock_theme::color(confirm.background))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(16.))
                            .line_height(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink.strong)
                            .child(title),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .h(px(16.))
                            .line_height(px(16.))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_color(ink.muted)
                            .child(message),
                    )
                    .child(
                        div()
                            .mt(px(10.))
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                button(
                                    ink,
                                    "module-flyout-cancel",
                                    cancel,
                                    false,
                                    look(Target::Cancel),
                                    theme.radius,
                                )
                                .on_click(cx.listener(
                                    |flyout, _, _, cx| flyout.activate(Target::Cancel, cx),
                                )),
                            )
                            .child(
                                button(
                                    ink,
                                    "module-flyout-confirm",
                                    accept,
                                    true,
                                    look(Target::Confirm),
                                    theme.radius,
                                )
                                .on_click(cx.listener(
                                    |flyout, _, _, cx| flyout.activate(Target::Confirm, cx),
                                )),
                            ),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, px};
    use loof_ipc::module_detail::DetailModule;
    use loof_ipc::windows_update::UpdateItem;

    use super::*;
    use crate::module_flyout::Content;

    fn at(day: u8, hour: u8, minute: u8) -> LocalTime {
        // October 2026: the 29th is a Thursday.
        LocalTime {
            year: 2026,
            month: 10,
            day,
            hour,
            minute,
        }
    }

    fn parts() -> Parts {
        let (commands, _) = std::sync::mpsc::channel();
        Parts {
            module: DetailModule::WindowsUpdate,
            owner: "test".into(),
            anchor: crate::popup::Anchor {
                span: (px(0.), px(10.)),
                edge: px(0.),
                side: crate::args::Edge::Top,
                screen: Bounds::default(),
                work: Bounds::default(),
            },
            source: crate::module_flyout::Source::Bar(gpui::WeakEntity::new_invalid()),
            commands,
            resource_monitor: false,
            icons: Default::default(),
            warn: loof_style::Rgba::new(1., 0.7, 0.3, 1.),
            options: Value::Null,
        }
    }

    fn titles(names: &[&str]) -> Vec<UpdateItem> {
        names
            .iter()
            .map(|name| UpdateItem {
                title: (*name).to_owned(),
            })
            .collect()
    }

    fn waiting(scheduled: Option<LocalTime>) -> (WindowsUpdateState, WindowsUpdateDetail) {
        let state = WindowsUpdateState {
            restart: true,
            scheduled,
            ..WindowsUpdateState::default()
        };
        let detail = WindowsUpdateDetail {
            state: state.clone(),
            active_hours: Some(ActiveHours { start: 8, end: 18 }),
            kind: ListKind::Waiting,
            known: true,
            total: 3,
            updates: titles(&[
                "Cumulative Update (KB1)",
                "Defender definitions",
                ".NET (KB2)",
            ]),
            ..WindowsUpdateDetail::default()
        };
        (state, detail)
    }

    #[test]
    fn it_has_a_flyout_that_asks_once() {
        assert!(has_flyout());
        assert_eq!(cadence(), None);
    }

    #[test]
    fn the_planned_restart_is_said_the_way_a_person_would() {
        let now = at(29, 22, 0);
        // The small hours that come next.
        assert_eq!(when_text(&at(30, 3, 0), &now), "Tonight, 03:00");
        // Later the same evening, and the next afternoon.
        assert_eq!(when_text(&at(29, 23, 30), &now), "Today, 23:30");
        assert_eq!(when_text(&at(30, 14, 5), &now), "Tomorrow, 14:05");
        // The week, then further.
        assert_eq!(when_text(&at(31, 9, 0), &now), "Sat, 09:00");
        let in_november = |day| LocalTime {
            month: 11,
            ..at(day, 9, 0)
        };
        assert_eq!(when_text(&in_november(2), &now), "Mon, 09:00");
        assert_eq!(when_text(&in_november(20), &now), "20 Nov, 09:00");
        // A time that has passed is only a time.
        assert_eq!(when_text(&at(29, 21, 0), &now), "21:00");
        // After midnight, the small hours of the same day are "Today", not "Tonight".
        assert_eq!(when_text(&at(30, 3, 0), &at(30, 1, 0)), "Tonight, 03:00");
        assert_eq!(when_text(&at(30, 14, 0), &at(30, 1, 0)), "Today, 14:00");
    }

    #[test]
    fn a_long_title_loses_its_middle_and_keeps_its_number() {
        let long = "2026-10 Cumulative Update for Windows 11 Version 25H2 (KB5068861)";
        let fitted = fit_title(long, 42);
        assert_eq!(fitted, "2026-10 Cumulative Update for… (KB5068861)");
        assert!(fitted.chars().count() <= 42, "{fitted}");
        // Without a number, the end goes.
        let plain = fit_title(
            "Security Intelligence Update for Microsoft Defender Antivirus",
            42,
        );
        assert_eq!(plain.chars().count(), 42);
        assert!(plain.ends_with('…'));
        // A title that fits stays as it is, trimmed.
        assert_eq!(
            fit_title("  Microsoft Edge Update ", 42),
            "Microsoft Edge Update"
        );
        assert_eq!(
            fit_title(".NET 9.0 Security Update (KB5068332)", 42),
            ".NET 9.0 Security Update (KB5068332)"
        );
    }

    #[test]
    fn the_hours_and_the_counts_are_said_in_english() {
        assert_eq!(
            hours_text(ActiveHours { start: 8, end: 18 }),
            "08:00 – 18:00"
        );
        assert_eq!(
            hours_text(ActiveHours { start: 6, end: 0 }),
            "06:00 – 00:00"
        );
        assert_eq!(count_text(1), "1 update");
        assert_eq!(count_text(3), "3 updates");
    }

    #[test]
    fn a_restart_lists_the_time_the_hours_what_waits_and_a_button() {
        let (state, detail) = waiting(Some(at(30, 3, 0)));
        let lines = build(&state, &detail, false, &at(29, 22, 0));
        assert_eq!(
            lines,
            vec![
                Line::Header {
                    title: "Windows Update",
                    value: Some("Restart required".to_owned()),
                    muted: false,
                    warn: true,
                },
                row("Scheduled restart", "Tonight, 03:00".to_owned()),
                row("Active hours", "08:00 – 18:00".to_owned()),
                Line::Caption("Waiting for restart"),
                entry("Cumulative Update (KB1)"),
                entry("Defender definitions"),
                entry(".NET (KB2)"),
                Line::Button {
                    label: "Restart now",
                    target: Target::Restart,
                },
            ]
        );
    }

    #[test]
    fn without_a_planned_time_only_the_active_hours_are_said() {
        let (state, detail) = waiting(None);
        let lines = build(&state, &detail, false, &at(29, 22, 0));
        assert!(!lines.contains(&row("Scheduled restart", String::new())));
        assert!(
            lines.iter().all(
                |line| !matches!(line, Line::Fact { label, .. } if label == "Scheduled restart")
            )
        );
        assert!(lines.contains(&row("Active hours", "08:00 – 18:00".to_owned())));
    }

    #[test]
    fn restart_now_asks_in_place_and_hides_the_list() {
        let (state, detail) = waiting(Some(at(30, 3, 0)));
        let lines = build(&state, &detail, true, &at(29, 22, 0));
        let confirm = Line::Confirm {
            title: "Restart now?",
            message: "Apps will close. Save your work first.",
            cancel: "Cancel",
            accept: "Restart",
        };
        assert!(lines.contains(&confirm));
        assert!(
            !lines
                .iter()
                .any(|line| matches!(line, Line::Button { .. } | Line::Caption(_)))
        );
        // The keyboard reaches Cancel, then Restart, and nothing else of the block.
        let content = Content { lines };
        assert_eq!(content.targets(), [Target::Cancel, Target::Confirm]);
    }

    #[test]
    fn the_list_of_a_search_still_running_is_announced() {
        let (state, mut detail) = waiting(None);
        detail.known = false;
        detail.searching = true;
        detail.updates.clear();
        let lines = build(&state, &detail, false, &at(29, 22, 0));
        assert!(lines.contains(&Line::Message("Checking for updates…")));
        assert!(!lines.iter().any(|line| matches!(line, Line::Caption(_))));
        // The button does not wait for the list.
        assert!(matches!(lines.last(), Some(Line::Button { .. })));
    }

    #[test]
    fn pending_updates_have_a_list_and_no_button() {
        let state = WindowsUpdateState {
            pending: 3,
            watching: true,
            ..WindowsUpdateState::default()
        };
        let detail = WindowsUpdateDetail {
            state: state.clone(),
            kind: ListKind::Ready,
            known: true,
            total: 3,
            updates: titles(&["A", "B", "C"]),
            ..WindowsUpdateDetail::default()
        };
        let lines = build(&state, &detail, false, &at(29, 22, 0));
        assert_eq!(
            lines,
            vec![
                Line::Header {
                    title: "Windows Update",
                    value: Some("3 updates".to_owned()),
                    muted: true,
                    warn: false,
                },
                Line::Caption("Ready to install"),
                entry("A"),
                entry("B"),
                entry("C"),
            ]
        );
    }

    #[test]
    fn nothing_waiting_is_said_once_the_search_answered() {
        let state = WindowsUpdateState::default();
        let detail = WindowsUpdateDetail {
            kind: ListKind::Ready,
            known: true,
            ..WindowsUpdateDetail::default()
        };
        let lines = build(&state, &detail, false, &at(29, 22, 0));
        assert_eq!(
            lines,
            vec![
                Line::Header {
                    title: "Windows Update",
                    value: Some("Up to date".to_owned()),
                    muted: true,
                    warn: false,
                },
                Line::Message("Nothing is waiting to be installed."),
            ]
        );
        // A search that failed says so, and one that runs says nothing yet.
        let failed = WindowsUpdateDetail {
            kind: ListKind::Ready,
            ..WindowsUpdateDetail::default()
        };
        assert!(
            build(&state, &failed, false, &at(29, 22, 0))
                .contains(&Line::Message("Updates are unavailable."))
        );
    }

    #[test]
    fn the_bottom_action_opens_windows_update() {
        let action = action(&parts(), None, &Feed::default()).expect("an action");
        assert_eq!(
            action,
            Line::Action {
                label: "Open Windows Update",
                method: method::OPEN,
                params: json!({}),
            }
        );
        let (state, detail) = waiting(None);
        let content = Content {
            lines: build(&state, &detail, false, &at(29, 22, 0)),
        };
        // The keyboard reaches Restart now; the action is added under a rule by the Flyout.
        assert_eq!(content.targets(), [Target::Restart]);
    }
}

/// The Flyout under a shipped Theme, drawn off screen and captured in-process (see
/// `crate::theme_captures`): the real `ModuleFlyout`, fed by a real `Bar` and a detail for each
/// state. One Theme per run.
///
/// ```powershell
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_windows_update_flyout -- --ignored
/// ```
#[cfg(test)]
mod captures {
    use std::time::{Duration, Instant};

    use gpui::{AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds};
    use gpui::{WindowKind, WindowOptions, px};
    use loof_ipc::module_detail::DetailModule;
    use loof_ipc::windows_update::UpdateItem;

    use super::*;
    use crate::module_flyout::{Content, Detail, ModuleFlyout, WIDTH, capture};

    /// One state of the Flyout: file name, the topic, the detail, whether Restart now asked first.
    struct Scene {
        name: &'static str,
        topic: WindowsUpdateState,
        detail: WindowsUpdateDetail,
        confirming: bool,
    }

    fn items(titles: &[&str]) -> Vec<UpdateItem> {
        titles
            .iter()
            .map(|title| UpdateItem {
                title: (*title).to_owned(),
            })
            .collect()
    }

    /// Planned for tomorrow at 03:00 by the clock of the capture machine: the words are whatever
    /// `when_text` makes of that, so the scene is not bound to a date.
    fn planned() -> LocalTime {
        let now = local_now();
        // Walking the calendar forward one day at a time is enough for one step.
        let (mut year, mut month, mut day) = (now.year, now.month, now.day + 1);
        let length = |year: u16, month: u8| match month {
            2 if year.is_multiple_of(4)
                && (!year.is_multiple_of(100) || year.is_multiple_of(400)) =>
            {
                29
            }
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        if day > length(year, month) {
            day = 1;
            month += 1;
            if month > 12 {
                month = 1;
                year += 1;
            }
        }
        LocalTime {
            year,
            month,
            day,
            hour: 3,
            minute: 0,
        }
    }

    fn scenes() -> Vec<Scene> {
        let list = items(&[
            "2026-10 Cumulative Update for Windows 11 Version 25H2 (KB5068861)",
            "Security Intelligence Update for Microsoft Defender Antivirus",
            ".NET 9.0 Security Update (KB5068332)",
        ]);
        let restart = |scheduled: Option<LocalTime>| WindowsUpdateState {
            restart: true,
            scheduled,
            rev: 1,
            ..WindowsUpdateState::default()
        };
        let waiting = |state: &WindowsUpdateState| WindowsUpdateDetail {
            state: state.clone(),
            active_hours: Some(ActiveHours { start: 8, end: 18 }),
            kind: ListKind::Waiting,
            known: true,
            total: 3,
            updates: list.clone(),
            ..WindowsUpdateDetail::default()
        };
        let scheduled = restart(Some(planned()));
        let unplanned = restart(None);
        let ready = WindowsUpdateState {
            pending: 3,
            watching: true,
            rev: 1,
            ..WindowsUpdateState::default()
        };
        vec![
            Scene {
                name: "restart",
                detail: waiting(&scheduled),
                topic: scheduled.clone(),
                confirming: false,
            },
            Scene {
                name: "confirm",
                detail: waiting(&scheduled),
                topic: scheduled,
                confirming: true,
            },
            Scene {
                name: "no-time",
                detail: waiting(&unplanned),
                topic: unplanned.clone(),
                confirming: false,
            },
            Scene {
                name: "searching",
                detail: WindowsUpdateDetail {
                    state: unplanned.clone(),
                    kind: ListKind::Waiting,
                    searching: true,
                    ..WindowsUpdateDetail::default()
                },
                topic: unplanned,
                confirming: false,
            },
            Scene {
                name: "pending",
                detail: WindowsUpdateDetail {
                    state: ready.clone(),
                    kind: ListKind::Ready,
                    known: true,
                    total: 3,
                    updates: items(&[
                        "2026-10 Cumulative Update for Windows 11 (KB5068861)",
                        "Microsoft Edge Update",
                        "Windows Malicious Software Removal Tool",
                    ]),
                    ..WindowsUpdateDetail::default()
                },
                topic: ready,
                confirming: false,
            },
        ]
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_windows_update_flyout() {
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
        let out = crate::theme_captures::out_dir(theme);
        let expected = scenes().len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (index, scene) in scenes().into_iter().enumerate() {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let bar = cx.new(|_| {
                    crate::bar::Bar::new(
                        loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                        std::path::PathBuf::new(),
                        commands.clone(),
                        false,
                    )
                });
                bar.update(cx, |bar, _| {
                    bar.feed_at(
                        loof_ipc::windows_update::TOPIC,
                        serde_json::to_value(&scene.topic).expect("a payload"),
                        Instant::now(),
                    );
                });
                let parts = Parts {
                    module: DetailModule::WindowsUpdate,
                    owner: "test".into(),
                    anchor: crate::popup::Anchor {
                        span: (px(0.), px(24.)),
                        edge: px(0.),
                        side: crate::args::Edge::Top,
                        screen: Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1920.), px(1080.)),
                        ),
                        work: Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1920.), px(1080.)),
                        ),
                    },
                    source: crate::module_flyout::Source::Bar(bar.downgrade()),
                    commands,
                    resource_monitor: false,
                    icons: Default::default(),
                    warn: loof_style::Rgba::new(0.91, 0.70, 0.29, 1.),
                    options: Value::Null,
                };
                // The Bar belongs to its surface in the shell; here the test keeps it alive.
                std::mem::forget(bar);
                let detail = Detail::Extra(
                    DetailModule::WindowsUpdate,
                    serde_json::to_value(&scene.detail).expect("a detail"),
                );
                let feed = Feed::read(&parts, cx);
                let state = State {
                    confirming: scene.confirming,
                    ..State::default()
                };
                let content = Content::of(&parts, Some(&detail), &feed, &state);
                let height = content.height();
                // The keyboard is on Cancel when the confirmation opens.
                let cancel = content
                    .targets()
                    .iter()
                    .position(|target| *target == Target::Cancel);
                let confirming = scene.confirming;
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
                            let flyout = cx.new(|cx| {
                                let mut flyout = ModuleFlyout::new(
                                    1 + index as u64,
                                    parts,
                                    Some(detail),
                                    height,
                                    cx,
                                );
                                flyout.state.confirming = confirming;
                                if let Some(at) = cancel {
                                    flyout.nav = crate::popup::nav::Nav::on(at);
                                }
                                flyout
                            });
                            cx.new(|_| capture::Hosted(flyout.into()))
                        },
                    )
                    .expect("window");
                windows.push((
                    handle,
                    height,
                    out.join(format!("windows-update-flyout-{}.png", scene.name)),
                ));
            }
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    for (handle, height, _) in &windows {
                        let _ = handle
                            .update(cx, |_, window, _| capture::park(window, (WIDTH, *height)));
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
