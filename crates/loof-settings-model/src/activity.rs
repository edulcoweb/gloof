//! The gestures of the editor for the activity log, and how the log reads back.
//!
//! The configuration draft is the one place every module and object gesture goes through
//! (`ConfigDraft::edit` and `set_draft`), so it compares the desktop it holds before and after each
//! change ([`Layout`], [`diff`]) and queues what differs, in the vocabulary of
//! `loof_ipc::activity`. Nothing is written here and nothing calls the core: the queue is emptied
//! by the application (`SettingsState::take_activity`), which sends it in one light command.
//!
//! Only structure goes in, never a value: the type of a Module, the name of an object, a zone. No
//! option value, no text a user typed beyond the names of objects.

use std::collections::BTreeMap;

use loof_ipc::activity::{Entry, Event};
use serde_json::{Value, json};

use crate::datetime::Moment;

const ZONES: [&str; 3] = ["start", "center", "end"];

// -------------------------------------------------------------------------------------------------
// The queue
// -------------------------------------------------------------------------------------------------

/// Events waiting to be sent. It is not part of what a draft is: two drafts compare equal whatever
/// they have queued, and a clone starts with nothing queued.
#[derive(Debug, Default)]
pub struct Queue(Vec<Event>);

impl Queue {
    pub fn push(&mut self, event: Event) {
        self.0.push(event);
    }

    pub fn extend(&mut self, events: impl IntoIterator<Item = Event>) {
        self.0.extend(events);
    }

    pub fn take(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.0)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Clone for Queue {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PartialEq for Queue {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

// -------------------------------------------------------------------------------------------------
// What a configuration holds
// -------------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
struct Slot {
    module: String,
    asleep: bool,
}

#[derive(Clone, Debug)]
struct Surface {
    name: String,
    kind: String,
    zones: [Vec<Slot>; 3],
}

/// The objects of a configuration, their zones and the Modules in each: what the activity log
/// follows.
#[derive(Clone, Debug, Default)]
pub struct Layout(Vec<Surface>);

impl Layout {
    pub fn of(config: &Value) -> Self {
        let Some(surfaces) = config.get("surface").and_then(Value::as_array) else {
            return Self::default();
        };
        Self(
            surfaces
                .iter()
                .filter_map(|surface| {
                    let name = surface.get("name")?.as_str()?.to_owned();
                    let kind = surface
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let zones = ZONES.map(|zone| {
                        surface
                            .get(zone)
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .map(slot)
                            .collect()
                    });
                    Some(Surface { name, kind, zones })
                })
                .collect(),
        )
    }

    fn surface(&self, name: &str) -> Option<&Surface> {
        self.0.iter().find(|surface| surface.name == name)
    }
}

fn slot(declaration: &Value) -> Slot {
    match declaration {
        Value::String(module) => Slot {
            module: module.clone(),
            asleep: false,
        },
        other => Slot {
            module: other
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            asleep: other.get("enabled").and_then(Value::as_bool) == Some(false),
        },
    }
}

// -------------------------------------------------------------------------------------------------
// What changed
// -------------------------------------------------------------------------------------------------

fn event(kind: &str, details: Value) -> Event {
    Event::new(kind, details)
}

/// The module that moved inside a zone, if one single module did: `(module, from, to)`.
fn single_move(before: &[Slot], after: &[Slot]) -> Option<(String, usize, usize)> {
    let types = |slots: &[Slot]| slots.iter().map(|s| s.module.clone()).collect::<Vec<_>>();
    let (before, after) = (types(before), types(after));
    for from in 0..before.len() {
        let mut rest = before.clone();
        let module = rest.remove(from);
        for to in 0..=rest.len() {
            if to == from {
                continue;
            }
            let mut moved = rest.clone();
            moved.insert(to, module.clone());
            if moved == after {
                return Some((module, from, to));
            }
        }
    }
    None
}

/// The events that turn `before` into `after`: objects added or removed, Modules added, removed,
/// moved, put in standby or brought back. A Module that leaves a place and comes up in another in
/// the same change is one move.
pub fn diff(before: &Layout, after: &Layout) -> Vec<Event> {
    let mut events = Vec::new();
    for surface in &before.0 {
        if after.surface(&surface.name).is_none() {
            let modules: usize = surface.zones.iter().map(Vec::len).sum();
            events.push(event(
                "object_removed",
                json!({ "kind": surface.kind, "name": surface.name, "modules": modules }),
            ));
        }
    }
    for surface in &after.0 {
        if before.surface(&surface.name).is_none() {
            events.push(event(
                "object_added",
                json!({ "kind": surface.kind, "name": surface.name }),
            ));
        }
    }
    // Modules that left a zone or reached one, on the objects both configurations have.
    let mut gone: Vec<(String, &str, String)> = Vec::new();
    let mut came: Vec<(String, &str, String, bool)> = Vec::new();
    for now in &after.0 {
        let Some(was) = before.surface(&now.name) else {
            continue;
        };
        for (index, zone) in ZONES.iter().enumerate() {
            let (b, a) = (&was.zones[index], &now.zones[index]);
            if b == a {
                continue;
            }
            let same_types =
                b.len() == a.len() && b.iter().zip(a).all(|(x, y)| x.module == y.module);
            if same_types {
                for (x, y) in b.iter().zip(a) {
                    if x.asleep != y.asleep {
                        let kind = if y.asleep {
                            "module_standby"
                        } else {
                            "module_awake"
                        };
                        events.push(event(
                            kind,
                            json!({ "surface": now.name, "zone": zone, "module": y.module }),
                        ));
                    }
                }
                continue;
            }
            let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
            for slot in b {
                *counts.entry(&slot.module).or_default() -= 1;
            }
            for slot in a {
                *counts.entry(&slot.module).or_default() += 1;
            }
            if counts.values().all(|n| *n == 0) {
                // The same Modules in another order.
                match single_move(b, a) {
                    Some((module, from, to)) => events.push(event(
                        "module_moved",
                        json!({
                            "from_surface": now.name, "from_zone": zone, "from_index": from,
                            "to_surface": now.name, "to_zone": zone, "to_index": to,
                            "module": module,
                        }),
                    )),
                    None => events.push(event(
                        "module_reordered",
                        json!({ "surface": now.name, "zone": zone, "count": a.len() }),
                    )),
                }
                continue;
            }
            for (module, n) in counts {
                for _ in 0..n.max(0) {
                    let asleep = a.iter().any(|s| s.module == module && s.asleep);
                    came.push((now.name.clone(), zone, module.to_owned(), asleep));
                }
                for _ in 0..(-n).max(0) {
                    gone.push((now.name.clone(), zone, module.to_owned()));
                }
            }
        }
    }
    for (surface, zone, module, asleep) in came {
        match gone.iter().position(|(_, _, m)| *m == module) {
            Some(at) => {
                let (from_surface, from_zone, _) = gone.remove(at);
                events.push(event(
                    "module_moved",
                    json!({
                        "from_surface": from_surface, "from_zone": from_zone,
                        "to_surface": surface, "to_zone": zone, "module": module,
                    }),
                ));
            }
            None => events.push(event(
                "module_added",
                json!({ "surface": surface, "zone": zone, "module": module, "asleep": asleep }),
            )),
        }
    }
    for (surface, zone, module) in gone {
        events.push(event(
            "module_removed",
            json!({ "surface": surface, "zone": zone, "module": module }),
        ));
    }
    events
}

// -------------------------------------------------------------------------------------------------
// Reading the log back
// -------------------------------------------------------------------------------------------------

fn text<'a>(details: &'a Value, key: &str) -> &'a str {
    details.get(key).and_then(Value::as_str).unwrap_or("?")
}

fn count(details: &Value, key: &str) -> i64 {
    details.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn names(details: &Value, key: &str) -> Vec<String> {
    details
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn object_word(kind: &str) -> &'static str {
    match kind {
        "bar" => "bar",
        "dock" => "dock",
        _ => "object",
    }
}

/// A reason a Save did not go out, in plain words.
fn blocked_reason(reason: &str, surfaces: &[String]) -> String {
    match reason {
        "nothing_to_save" => "nothing to save".to_owned(),
        "conflict" => "changed elsewhere".to_owned(),
        "missing_revision" => "no revision to save on".to_owned(),
        "theme_invalid" => "the Theme is not valid".to_owned(),
        "effects_invalid" => "an Effect is not valid".to_owned(),
        "effects_unavailable" => "Effects are not available".to_owned(),
        "surfaces_lost" if surfaces.is_empty() => "it would remove surfaces".to_owned(),
        "surfaces_lost" => format!("it would remove {}", list(surfaces)),
        other => other.replace('_', " "),
    }
}

fn list(items: &[String]) -> String {
    items.join(", ")
}

/// One line of the log in plain English.
pub fn describe(entry: &Entry) -> String {
    let d = &entry.details;
    match entry.event.as_str() {
        "module_added" => {
            let standby = if d.get("asleep").and_then(Value::as_bool) == Some(true) {
                ", off"
            } else {
                ""
            };
            format!(
                "Added module {} to {} ({}){standby}",
                text(d, "module"),
                text(d, "surface"),
                text(d, "zone")
            )
        }
        "module_removed" => format!(
            "Removed module {} from {} ({})",
            text(d, "module"),
            text(d, "surface"),
            text(d, "zone")
        ),
        "module_moved" => {
            let (from, to) = (text(d, "from_surface"), text(d, "to_surface"));
            if from == to && text(d, "from_zone") == text(d, "to_zone") {
                format!(
                    "Moved module {} in {} ({}) from position {} to {}",
                    text(d, "module"),
                    from,
                    text(d, "from_zone"),
                    count(d, "from_index") + 1,
                    count(d, "to_index") + 1
                )
            } else {
                format!(
                    "Moved module {} from {} ({}) to {} ({})",
                    text(d, "module"),
                    from,
                    text(d, "from_zone"),
                    to,
                    text(d, "to_zone")
                )
            }
        }
        "module_reordered" => format!(
            "Reordered the {} modules of {} ({})",
            count(d, "count"),
            text(d, "surface"),
            text(d, "zone")
        ),
        "module_standby" => format!(
            "Turned off module {} on {}",
            text(d, "module"),
            text(d, "surface")
        ),
        "module_awake" => format!(
            "Turned on module {} on {}",
            text(d, "module"),
            text(d, "surface")
        ),
        "object_added" => format!("Added {} {}", object_word(text(d, "kind")), text(d, "name")),
        "object_removed" => format!(
            "Removed {} {} ({} modules)",
            object_word(text(d, "kind")),
            text(d, "name"),
            count(d, "modules")
        ),
        "object_renamed" => format!(
            "Renamed {} {} to {}",
            object_word(text(d, "kind")),
            text(d, "from"),
            text(d, "to")
        ),
        "undo" => format!("Undo ({})", text(d, "what")),
        "discard" => match text(d, "scope") {
            "all" => "Discarded all unsaved changes".to_owned(),
            scope => format!("Discarded the unsaved changes of {scope}"),
        },
        "save_blocked" => {
            let surfaces = names(d, "surfaces");
            let reasons: Vec<String> = names(d, "reasons")
                .iter()
                .map(|reason| blocked_reason(reason, &surfaces))
                .collect();
            format!("Save blocked: {}", list(&reasons))
        }
        "save" => {
            let mut line = format!("Saved {}", list(&names(d, "wrote")));
            for (key, label) in [
                ("surfaces_added", "added"),
                ("surfaces_removed", "removed"),
                ("modules_added", "added module"),
                ("modules_removed", "removed module"),
                ("layers_removed", "removed layer"),
            ] {
                let items = names(d, key);
                if !items.is_empty() {
                    line.push_str(&format!("; {label} {}", list(&items)));
                }
            }
            if d.get("restart_required").and_then(Value::as_bool) == Some(true) {
                line.push_str("; restart needed");
            }
            line
        }
        "save_refused" => {
            let mut line = format!("Save refused ({})", text(d, "result"));
            if let Some(target) = d.get("conflict").and_then(Value::as_str) {
                line.push_str(&format!(": {target} changed elsewhere"));
            }
            let codes = names(d, "codes");
            if !codes.is_empty() {
                line.push_str(&format!(": {}", list(&codes)));
            }
            line
        }
        "core_started" => match d.get("version").and_then(Value::as_str) {
            Some(version) => format!("gloof started (version {version})"),
            None => "gloof started".to_owned(),
        },
        "shell_shutdown" => "gloof stopped".to_owned(),
        "shell_handover" => "gloof handed over to a new instance".to_owned(),
        "ui_host_started" => format!("Shell started (session {})", count(d, "generation")),
        "ui_host_exited" => match d.get("exit_code").and_then(Value::as_i64) {
            Some(code) => format!("Shell exited (code {code})"),
            None => "Shell exited".to_owned(),
        },
        "ui_host_degraded" => "Shell stopped answering".to_owned(),
        "ui_host_recovered" => "Shell recovered".to_owned(),
        other => other.replace('_', " "),
    }
}

/// When an event happened, as the sheet shows it: the clock time with seconds the same day, then the
/// date and time.
pub fn stamp(unix_ms: u64, now_ms: u64, utc_offset_secs: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let then: Moment = crate::update::moment_at(unix_ms, utc_offset_secs);
    let now: Moment = crate::update::moment_at(now_ms, utc_offset_secs);
    let clock = format!("{:02}:{:02}:{:02}", then.hour, then.minute, then.second);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(config: Value) -> Layout {
        Layout::of(&config)
    }

    fn kinds(events: &[Event]) -> Vec<&str> {
        events.iter().map(|e| e.event.as_str()).collect()
    }

    fn base() -> Value {
        json!({ "surface": [
            { "type": "bar", "name": "main", "start": ["clock", "cpu"], "end": ["ram"] },
            { "type": "dock", "name": "dock-main", "center": ["applications"] },
        ] })
    }

    #[test]
    fn a_module_added_removed_and_moved_are_told_apart() {
        let before = layout(base());

        let mut config = base();
        config["surface"][0]["start"] = json!(["clock", "cpu", "net"]);
        let events = diff(&before, &layout(config));
        assert_eq!(kinds(&events), ["module_added"]);
        assert_eq!(events[0].details["module"], "net");
        assert_eq!(events[0].details["zone"], "start");

        let mut config = base();
        config["surface"][0]["start"] = json!(["clock"]);
        let events = diff(&before, &layout(config));
        assert_eq!(kinds(&events), ["module_removed"]);
        assert_eq!(events[0].details["module"], "cpu");

        // Across zones and across objects: one move, not a removal and an addition.
        let mut config = base();
        config["surface"][0]["start"] = json!(["clock"]);
        config["surface"][0]["end"] = json!(["ram", "cpu"]);
        let events = diff(&before, &layout(config));
        assert_eq!(kinds(&events), ["module_moved"]);
        assert_eq!(events[0].details["from_zone"], "start");
        assert_eq!(events[0].details["to_zone"], "end");

        let mut config = base();
        config["surface"][0]["start"] = json!(["clock"]);
        config["surface"][1]["center"] = json!(["applications", "cpu"]);
        let events = diff(&before, &layout(config));
        assert_eq!(kinds(&events), ["module_moved"]);
        assert_eq!(events[0].details["to_surface"], "dock-main");
    }

    #[test]
    fn a_reorder_inside_a_zone_names_the_module_that_moved() {
        let before = layout(base());
        let mut config = base();
        config["surface"][0]["start"] = json!(["cpu", "clock"]);
        let events = diff(&before, &layout(config));
        assert_eq!(kinds(&events), ["module_moved"]);
        assert_eq!(
            events[0].details["from_surface"],
            events[0].details["to_surface"]
        );
        assert_eq!(events[0].details["from_zone"], events[0].details["to_zone"]);
    }

    #[test]
    fn standby_and_waking_are_not_removals() {
        let before = layout(base());
        let mut config = base();
        config["surface"][0]["start"] = json!(["clock", { "type": "cpu", "enabled": false }]);
        let asleep = layout(config);
        let events = diff(&before, &asleep);
        assert_eq!(kinds(&events), ["module_standby"]);
        assert_eq!(events[0].details["module"], "cpu");
        assert_eq!(kinds(&diff(&asleep, &before)), ["module_awake"]);
    }

    #[test]
    fn objects_come_and_go_with_their_module_count() {
        let before = layout(base());
        let mut config = base();
        config["surface"].as_array_mut().unwrap().pop();
        config["surface"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "type": "bar", "name": "second" }));
        let events = diff(&before, &layout(config));
        assert_eq!(kinds(&events), ["object_removed", "object_added"]);
        assert_eq!(events[0].details["name"], "dock-main");
        assert_eq!(events[0].details["modules"], 1);
        assert_eq!(events[1].details["name"], "second");
    }

    #[test]
    fn a_value_change_says_nothing() {
        let before = layout(base());
        let mut config = base();
        config["surface"][0]["thickness"] = json!(60);
        config["surface"][0]["start"] = json!(["clock", "cpu"]);
        assert!(diff(&before, &layout(config)).is_empty());
    }

    #[test]
    fn a_queue_is_no_part_of_a_draft() {
        let mut queue = Queue::default();
        queue.push(Event::new("undo", json!({})));
        assert_eq!(queue.clone().take().len(), 0);
        assert_eq!(queue, Queue::default());
        assert_eq!(queue.take().len(), 1);
    }

    #[test]
    fn the_lines_read_in_plain_english() {
        let entry = |event: &str, details: Value| Entry {
            timestamp_unix_ms: 0,
            source: "settings".into(),
            event: event.into(),
            details,
        };
        assert_eq!(
            describe(&entry(
                "module_added",
                json!({ "surface": "main", "zone": "start", "module": "clock" })
            )),
            "Added module clock to main (start)"
        );
        assert_eq!(
            describe(&entry(
                "save",
                json!({ "wrote": ["config", "theme"], "surfaces_removed": ["dock-main"],
                        "restart_required": true })
            )),
            "Saved config, theme; removed dock-main; restart needed"
        );
        assert_eq!(
            describe(&entry("somethingnew_happened", json!({}))),
            "somethingnew happened"
        );
    }

    #[test]
    fn the_time_is_a_clock_today_and_a_date_before() {
        let day = 86_400_000;
        assert_eq!(stamp(day + 3_723_000, day + 9_000_000, 0), "01:02:03");
        assert_eq!(stamp(3_723_000, day * 3, 0), "1 Jan, 01:02:03");
    }
}
