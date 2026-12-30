//! The activity log in Settings: the gestures Settings sends to the core, and the sheet that
//! reads the core's ring back. System › Troubleshooting has one line, *Activity log*, with a button
//! that opens the sheet: the most recent events first, with their time, in plain English. No editor
//! and no filter.
//!
//! This file stands alone so the line can move with the rest of the page: [`Shell::activity_log_line`]
//! is the row, [`Shell::activity_sheet`] the modal, and [`Shell::flush_activity`] the one place that
//! sends. Nothing waits for the core and nothing here touches the disk: the core owns the file.

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, ScrollHandle, SharedString, Window,
    div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::dialog::{Dialog, DialogKind};
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::tokens::Tokens;
use loof_ipc::activity::{Entries, Entry, Record};
use loof_settings_model::activity;
use serde_json::json;

use super::Tool;
use crate::app::Shell;
use crate::model::Link;
use crate::section::Row;

/// The sheet draws its rows one by one, so it shows the most recent of the ring, not all of it.
const SHOWN: usize = 500;

/// What the sheet keeps.
#[derive(Default)]
pub(crate) struct Sheet {
    pub(crate) open: bool,
    loading: bool,
    entries: Vec<Entry>,
    /// Why the log could not be read.
    failed: Option<String>,
    scroll: ScrollHandle,
}

impl Shell {
    /// Sends what the draft queued since the last call: one light command, grouped, that no gesture
    /// waits for. A core that is away or refuses it loses the batch, which is acceptable.
    pub(crate) fn flush_activity(&mut self, cx: &mut Context<Self>) {
        let events = self.settings.take_activity();
        if events.is_empty() || crate::inert::is_on() {
            return;
        }
        let call = self
            .client
            .call(loof_ipc::activity::method::RECORD, json!(Record { events }));
        cx.spawn(async move |_, _| {
            if let Err(error) = call.await {
                eprintln!("[loof-settings] activity log: {error}");
            }
        })
        .detach();
    }

    /// The *Activity log* row of Troubleshooting.
    pub(crate) fn activity_log_line(&self, entity: &Entity<Shell>) -> Row {
        let entity = entity.clone();
        let button = Button::new("open-activity-log", "View")
            .disabled(self.conn.link != Link::Connected)
            .small()
            .on_click(move |_, cx| {
                entity.update(cx, |shell, cx| shell.open_activity_log(cx));
            })
            .into_any_element();
        let row = self.sys_row(Tool::ActivityLog.line_id(), "Activity log", button);
        let row = if self.core_missing() {
            row.reading(super::parts::NEEDS_CORE)
        } else {
            row
        };
        row.about(
            "The last 2,000 gestures in the editor and restarts of the shell, kept on this PC \
                 to find out what happened. It holds object names and Module types, never the \
                 content of an application. It goes into the diagnostic bundle.",
        )
    }

    /// Asks the core for the ring and opens the sheet on it.
    pub(crate) fn open_activity_log(&mut self, cx: &mut Context<Self>) {
        if self.advanced.activity.loading || crate::inert::is_on() {
            return;
        }
        // What the draft queued reaches the core first, so the sheet shows it.
        self.flush_activity(cx);
        self.advanced.activity.open = true;
        self.advanced.activity.loading = true;
        self.advanced.activity.failed = None;
        cx.notify();
        let call = self
            .client
            .call(loof_ipc::activity::method::READ, json!({}));
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                let sheet = &mut shell.advanced.activity;
                sheet.loading = false;
                match outcome
                    .map_err(|error| error.to_string())
                    .and_then(|value| {
                        serde_json::from_value::<Entries>(value).map_err(|error| error.to_string())
                    }) {
                    Ok(read) => sheet.entries = read.events,
                    Err(error) => {
                        sheet.entries.clear();
                        sheet.failed = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn close_activity_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.advanced.activity.open = false;
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// The sheet, while it is open.
    pub(crate) fn activity_sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sheet = &self.advanced.activity;
        if !sheet.open {
            return None;
        }
        let t = loof_gpui_kit::tokens::tokens(cx);
        let entity = cx.entity();
        let close = move |window: &mut Window, cx: &mut App| {
            entity.update(cx, |shell, cx| shell.close_activity_log(window, cx));
        };
        let (now, offset) = crate::updates::clock();
        let body: AnyElement = if sheet.loading {
            note(&t, "Reading the log\u{2026}")
        } else if let Some(error) = &sheet.failed {
            note(&t, format!("The log could not be read: {error}"))
        } else if sheet.entries.is_empty() {
            note(&t, "Nothing recorded yet.")
        } else {
            let rows = sheet.entries.iter().take(SHOWN).map(|entry| {
                let refused = matches!(entry.event.as_str(), "save_refused" | "save_blocked");
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(t.spacing.md))
                    .py(px(5.))
                    .border_b_1()
                    .border_color(t.colors.border_subtle)
                    .child(
                        div()
                            .flex_none()
                            .w(px(104.))
                            .font_family(t.typography.mono.clone())
                            .text_size(px(t.typography.small))
                            .text_color(t.colors.text_muted)
                            .child(SharedString::from(activity::stamp(
                                entry.timestamp_unix_ms,
                                now,
                                offset,
                            ))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(t.typography.small))
                            .text_color(if refused {
                                t.colors.warn
                            } else {
                                t.colors.text
                            })
                            .child(SharedString::from(activity::describe(entry))),
                    )
            });
            ScrollArea::new("activity-log-scroll")
                .track_scroll(&sheet.scroll)
                .h(px(body_height(self.viewport_height.get())))
                .children(rows)
                .into_any_element()
        };
        let more = sheet.entries.len().saturating_sub(SHOWN);
        let description = if more > 0 {
            format!("The {SHOWN} most recent events, newest first. {more} older ones are kept.")
        } else {
            "Newest first. Times are this PC's.".to_owned()
        };
        Some(
            Dialog::new("activity-log-dialog")
                .kind(DialogKind::Plain)
                .width(640.)
                .title("Activity log")
                .description(description)
                .on_dismiss({
                    let close = close.clone();
                    move |window, cx| close(window, cx)
                })
                .child(body)
                .action(Button::new("activity-log-close", "Close").on_click(close))
                .into_any_element(),
        )
    }
}

/// The height of the list in the sheet, at most: the card around it (padding, title, two lines of
/// description, the Close row) takes about 175 px, and the sheet keeps a margin above and below.
const BODY_HEIGHT: f32 = 360.;
const CARD_CHROME: f32 = 220.;
/// ...and never less than a few rows, the window scrolls past that.
const BODY_MIN_HEIGHT: f32 = 120.;

/// The list takes what the window leaves the card: 260 px at the minimum height (480), so that the
/// sheet does not come out of the window.
fn body_height(viewport: f32) -> f32 {
    (viewport - CARD_CHROME).clamp(BODY_MIN_HEIGHT, BODY_HEIGHT)
}

fn note(t: &Tokens, text: impl Into<SharedString>) -> AnyElement {
    div()
        .py(px(t.spacing.lg))
        .text_size(px(t.typography.small))
        .font_weight(FontWeight::NORMAL)
        .text_color(t.colors.text_muted)
        .child(text.into())
        .into_any_element()
}

impl Shell {
    /// The captures without a core (`LOOF_SETTINGS_GPUI_OFFLINE`): `advanced-activity-log` opens the
    /// sheet on a made-up ring, newest first, with a refused Save and an event from another day.
    /// Nothing in it was recorded.
    pub(crate) fn apply_activity_demo(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        if name != "advanced-activity-log" {
            return false;
        }
        let (now, _) = crate::updates::clock();
        let ago = |minutes: u64| now.saturating_sub(minutes * 60_000);
        let event = |minutes: u64, source: &str, event: &str, details: serde_json::Value| Entry {
            timestamp_unix_ms: ago(minutes),
            source: source.to_owned(),
            event: event.to_owned(),
            details,
        };
        const DAY: u64 = 24 * 60;
        self.advanced.activity.entries = vec![
            event(
                2,
                "settings",
                "save",
                json!({ "wrote": ["gloof.toml", "theme"], "modules_added": ["weather"], "restart_required": false }),
            ),
            event(
                3,
                "settings",
                "module_moved",
                json!({ "module": "weather", "from_surface": "main", "to_surface": "main", "from_zone": "end", "to_zone": "end", "from_index": 3, "to_index": 0 }),
            ),
            event(
                4,
                "settings",
                "module_added",
                json!({ "surface": "main", "zone": "end", "module": "weather", "asleep": false }),
            ),
            event(
                9,
                "settings",
                "save_blocked",
                json!({ "reasons": ["surfaces_lost"], "surfaces": ["dock-main"] }),
            ),
            event(
                10,
                "settings",
                "object_removed",
                json!({ "kind": "dock", "name": "dock-main", "modules": 4 }),
            ),
            event(
                14,
                "settings",
                "save_refused",
                json!({ "result": "conflict", "conflict": "gloof.toml" }),
            ),
            event(15, "settings", "discard", json!({ "scope": "all" })),
            event(21, "settings", "undo", json!({ "what": "Look" })),
            event(95, "core", "ui_host_recovered", json!({})),
            event(96, "core", "ui_host_degraded", json!({})),
            event(
                DAY + 600,
                "core",
                "core_started",
                json!({ "version": "0.2.0-beta.1" }),
            ),
            event(
                3 * DAY + 30,
                "settings",
                "object_renamed",
                json!({ "kind": "bar", "from": "bar", "to": "main" }),
            ),
            event(40 * DAY, "core", "shell_shutdown", json!({})),
        ];
        self.advanced.activity.open = true;
        if self.dev.is_none() {
            self.navigate(
                loof_settings_model::route::Route::new(
                    loof_settings_model::route::Element::Advanced,
                ),
                cx,
            );
            // The sheet opens over the Troubleshooting part, which holds its line.
            self.pick_advanced_section("troubleshooting", None, cx);
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_fits_the_sheet_in_the_smallest_window() {
        // The minimum window is 480 px high: the card (the list and about 175 px around it) stays
        // inside it. The opening height (644) and the old 900 keep the whole list.
        assert_eq!(body_height(480.), 260.);
        assert!(body_height(480.) + 175. <= 480.);
        assert_eq!(body_height(644.), BODY_HEIGHT);
        assert_eq!(body_height(900.), BODY_HEIGHT);
        assert_eq!(body_height(100.), BODY_MIN_HEIGHT);
    }
}
