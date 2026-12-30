//! Trace of what the Dock receives and draws while its list of icons changes, for
//! the recipe on a real screen: `LOOF_DOCK_TRACE=<file>`, read once when the host starts. Without
//! the variable nothing is built, opened or written: every call site asks [`on`] first, which is a
//! load of a static.
//!
//! The file holds one JSON object per line, in the order things happened; `t` is the time in
//! milliseconds since the host began tracing, `surface` the Dock that writes it:
//!
//! - `state`: a state of the core reached the Dock, with each entry's key, windows, focused
//!   window, minimized windows and whether it is pinned; `held`: it waits for a gesture to end.
//! - `shown`: the state was shown. `keys` (the icons now in the row), what the Dock decided about
//!   what changed (`ghosts` that deflate away, `deflates` of icons that stay, `arrived`
//!   applications, `held`: a departure that waits and `silent`: one handed over to another icon),
//!   and the `launches` and `starting` applications it knew.
//! - `frame`: one per rendered frame, for [`WINDOW_MS`] after every change of the list of icons and
//!   for as long as an answer of the Dock app response Effect is under way (a launch, a press, a
//!   deflate, an icon that leaves), whether the list changed or not.
//!   The lengths of the content and of the glass under it, where the content begins, the centre
//!   of each icon along the edge as the layout says (`model`) and as the last paint measured it
//!   (`painted`), the `shifts` that run, the `ghosts` with their room, size and opacity, the
//!   `deflates`, `presses` and `launches` under way, `drawn` (what the paint was handed for each
//!   icon that answers: lift, swell, halo and ring of a launch, how far a press sinks it, its size
//!   and opacity under a deflate), the `vanish`, `arrival` and `carry` of the drag and drop, the
//!   `waves` above 1 and the pointer.
//! - `context`: what the Dock knows that decides whether an answer plays, each time one of them
//!   changes (`why`: `style`, `configure`, `covered`, `auto-hide`): the `effect` it reads (`null`
//!   without the Dock app response Effect), whether Windows animations are `reduced_motion`, whether it
//!   `listed` applications, is `covered` or `hidden`, and `watching`: `null` when it shows the
//!   windows that close, otherwise why not.
//! - `click`: a click on an item reached the Dock (`activate`): the item, what it holds, and the
//!   `commands` that leave for the core.
//! - `perform`: an action of the Dock started (`dock::Dock::perform`), whatever started it: a click
//!   on an idle pin, a menu, a jump list, a drag off the Dock, a Flyout. Its `commands` leave next.
//! - `answer`: what the Dock decided about an answer of the Effect: `what` (`launch`, `press`,
//!   `deflate`, `leave`), the item, `source` (what made it answer: `dock_click` for a click or any
//!   action of the Dock, `focus_change` for a focus taken from anywhere, `launcher` and
//!   `first_window` for a start the core told, `window_closed` for a window that disappeared),
//!   `played`, and `reason` when nothing plays (also why an answer waits: an application that has
//!   no icon yet).
//!
//! Timestamps and lengths are enough to replay a sequence in `dock_sequences`.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use serde_json::{Map, Value, json};

use super::{Dock, Entry, click_commands};
use crate::dock_unpin::{DockAction, Spot};

/// The variable that names the file.
pub const ENV: &str = "LOOF_DOCK_TRACE";

/// How long after a change of the list of icons every frame is traced, in milliseconds.
pub const WINDOW_MS: u64 = 3_000;

/// A trace file open for writing.
pub struct Trace {
    file: Mutex<File>,
    start: Instant,
}

impl Trace {
    /// Creates `path` (an earlier trace is replaced).
    pub fn create(path: &Path) -> std::io::Result<Self> {
        Ok(Self {
            file: Mutex::new(File::create(path)?),
            start: Instant::now(),
        })
    }

    /// Writes one line: `fields` (an object) with the time and the kind of the event.
    pub fn write(&self, event: &str, fields: Value) {
        let line = line(self.start.elapsed().as_secs_f64() * 1000., event, fields);
        if let Ok(mut file) = self.file.lock() {
            // A trace that cannot be written is not worth a failure of the Dock.
            let _ = writeln!(file, "{line}").and_then(|()| file.flush());
        }
    }
}

/// The line of an event: `{"t":…,"ev":…,…fields}`.
pub fn line(t_ms: f64, event: &str, fields: Value) -> String {
    let mut object = Map::new();
    object.insert("t".into(), json!((t_ms * 10.).round() / 10.));
    object.insert("ev".into(), json!(event));
    if let Value::Object(fields) = fields {
        object.extend(fields);
    }
    Value::Object(object).to_string()
}

fn sink() -> Option<&'static Trace> {
    static SINK: OnceLock<Option<Trace>> = OnceLock::new();
    SINK.get_or_init(|| {
        // Unit tests never write into the owner's files.
        if cfg!(test) {
            return None;
        }
        let path = std::env::var_os(ENV).filter(|path| !path.is_empty())?;
        match Trace::create(Path::new(&path)) {
            Ok(trace) => {
                eprintln!(
                    "[loof-gpui-host] Dock trace: {}",
                    Path::new(&path).display()
                );
                Some(trace)
            }
            Err(error) => {
                eprintln!("[loof-gpui-host] {ENV}: cannot write the trace ({error})");
                None
            }
        }
    })
    .as_ref()
}

/// Is the trace on?
pub fn on() -> bool {
    sink().is_some()
}

/// Rounds a length to a tenth of a pixel, for a line a person can read.
fn tenth(value: f32) -> f64 {
    (f64::from(value) * 10.).round() / 10.
}

/// Rounds a share to a hundredth: the size and the opacity of an icon under an answer.
fn hundredth(value: f32) -> f64 {
    (f64::from(value) * 100.).round() / 100.
}

fn tenths(values: impl IntoIterator<Item = f32>) -> Vec<f64> {
    values.into_iter().map(tenth).collect()
}

fn entry_json(entry: &Entry) -> Value {
    json!({
        "key": entry.key,
        "windows": entry.windows,
        "focused": entry.focused,
        "minimized": entry.minimized,
        "pinned": entry.pinned,
        "kind": format!("{:?}", entry.kind),
        "items": entry.items.iter().map(|item| item.key.as_str()).collect::<Vec<_>>(),
    })
}

impl Dock {
    /// A state of the core reaches the Dock; `held`: a gesture keeps it waiting.
    pub(super) fn trace_state(&self, entries: &[Entry], held: bool) {
        if let Some(trace) = sink() {
            trace.write("state", self.state_json(entries, held));
        }
    }

    fn state_json(&self, entries: &[Entry], held: bool) -> Value {
        json!({
            "surface": self.surface.to_string(),
            "held": held,
            "entries": entries.iter().map(entry_json).collect::<Vec<_>>(),
        })
    }

    /// The state was shown: what the Dock decided. `changed`: the list of icons is not the one
    /// shown before; every frame is traced for [`WINDOW_MS`] from now on.
    pub(super) fn trace_shown(&mut self, before: &[String], now: Instant) {
        let Some(trace) = sink() else {
            return;
        };
        let (shown, changed) = self.shown_json(before, now);
        if changed {
            self.traced_until = Some(now + std::time::Duration::from_millis(WINDOW_MS));
        }
        trace.write("shown", shown);
    }

    /// The line of a state shown after `before`, and whether the list of icons changed.
    fn shown_json(&self, before: &[String], now: Instant) -> (Value, bool) {
        let keys: Vec<&str> = self.apps.iter().map(|app| app.entry.key.as_str()).collect();
        let changed = before.iter().map(String::as_str).ne(keys.iter().copied())
            || !self.ghosts.is_empty()
            || !self.close_answers.is_empty();
        let line = json!({
                "surface": self.surface.to_string(),
                "keys": keys,
                "changed": changed,
                "ghosts": self.ghosts.iter().map(|ghost| json!({
                    "key": ghost.leave.entry.key,
                    "at": ghost.leave.at,
                    "separator": ghost.leave.separator,
                    "held": ghost.leave.waiting(now),
                    "silent": ghost.leave.is_silent(),
                    "wave": tenth(ghost.wave),
                })).collect::<Vec<_>>(),
                "deflates": self.close_answers.iter().map(|deflate| deflate.key.as_str()).collect::<Vec<_>>(),
                "starting": self.arrived.iter()
                    .filter(|(key, _)| self.starting(key, now))
                    .map(|(key, at)| json!({
                        "key": key,
                        "ago_ms": tenth(now.saturating_duration_since(*at).as_secs_f32() * 1000.),
                    }))
                    .collect::<Vec<_>>(),
                "launches": self.launches.iter().map(|launch| launch.key.as_str()).collect::<Vec<_>>(),
                "focused": self.focused_app,
                "watching": self.closures_unwatched(),
        });
        (line, changed)
    }

    /// One rendered frame, while a change of the list of icons is recent or an answer of the App
    /// response Effect is under way.
    pub(super) fn trace_frame(&self, now: Instant) {
        let Some(trace) = sink() else {
            return;
        };
        if !self.answering() && self.traced_until.is_none_or(|until| now >= until) {
            return;
        }
        trace.write("frame", self.frame_json(now));
    }

    /// Is an answer of the Dock app response Effect under way: a launch, a press, a deflate, an icon
    /// that leaves?
    pub(super) fn answering(&self) -> bool {
        !(self.launches.is_empty()
            && self.focus_answers.is_empty()
            && self.close_answers.is_empty()
            && self.ghosts.is_empty())
    }

    /// What the Dock reads of the Effect, or `null`.
    fn effect_json(&self) -> Value {
        self.app_response.map_or(Value::Null, |effect| {
            json!({
                "launch": format!("{:?}", effect.launch),
                "focus": format!("{:?}", effect.focus),
                "close": format!("{:?}", effect.close),
                "intensity": effect.intensity,
                "duration_ms": effect.duration_ms,
                "timeout_s": effect.timeout_s,
            })
        })
    }

    /// What the Dock knows that decides whether an answer plays; `why` it is written now.
    pub(super) fn trace_context(&self, why: &str) {
        if let Some(trace) = sink() {
            trace.write("context", self.context_json(why));
        }
    }

    fn context_json(&self, why: &str) -> Value {
        json!({
            "surface": self.surface.to_string(),
            "why": why,
            "effect": self.effect_json(),
            "reduced_motion": self.reduced_motion,
            "listed": self.listed,
            "covered": self.covered,
            "hidden": self.hide.hidden,
            "edge": format!("{:?}", self.options.edge),
            "watching": self.closures_unwatched(),
        })
    }

    /// An action of the Dock starts.
    pub(super) fn trace_perform(&self, action: &DockAction, spot: Spot) {
        if let Some(trace) = sink() {
            trace.write("perform", self.perform_json(action, spot));
        }
    }

    fn perform_json(&self, action: &DockAction, spot: Spot) -> Value {
        json!({
            "surface": self.surface.to_string(),
            "action": format!("{action:?}"),
            "spot": format!("{spot:?}"),
            "commands": action.commands().iter().map(|(method, _)| *method).collect::<Vec<_>>(),
        })
    }

    /// A click reached item `index`.
    pub(super) fn trace_click(&self, index: usize) {
        if let Some(trace) = sink() {
            trace.write("click", self.click_json(index));
        }
    }

    fn click_json(&self, index: usize) -> Value {
        let Some(app) = self.apps.get(index) else {
            return json!({ "surface": self.surface.to_string(), "index": index, "key": null });
        };
        let entry = &app.entry;
        json!({
            "surface": self.surface.to_string(),
            "index": index,
            "key": entry.key,
            "kind": format!("{:?}", entry.kind),
            "windows": entry.windows,
            "focused": entry.focused,
            "minimized": entry.minimized,
            "commands": click_commands(entry).iter().map(|(method, _)| *method).collect::<Vec<_>>(),
        })
    }

    /// What the Dock decided about an answer of the Effect to item `key`: `what` plays unless
    /// `refusal` says why not.
    pub(super) fn trace_answer(&self, what: &str, key: &str, source: &str, refusal: Option<&str>) {
        if let Some(trace) = sink() {
            trace.write("answer", self.answer_json(what, key, source, refusal));
        }
    }

    fn answer_json(&self, what: &str, key: &str, source: &str, refusal: Option<&str>) -> Value {
        json!({
            "surface": self.surface.to_string(),
            "what": what,
            "key": key,
            "source": source,
            "played": refusal.is_none(),
            "reason": refusal,
            "effect": self.effect_json(),
        })
    }

    fn frame_json(&self, now: Instant) -> Value {
        let left = self.content_left();
        let centers = self.centers();
        let key_at = |index: usize| {
            self.apps
                .get(index)
                .map_or("", |app| app.entry.key.as_str())
        };
        json!({
                "surface": self.surface.to_string(),
                "keys": self.apps.iter().map(|app| app.entry.key.as_str()).collect::<Vec<_>>(),
                "content_width": tenth(self.content_width()),
                "content_left": tenth(left),
                "glass_width": tenth(self.capsule_width(&self.theme, now)),
                "model": tenths(centers.iter().enumerate().map(|(index, center)| {
                    left + center + self.shifts.get(index).map_or(0., |shift| shift.value(now))
                })),
                "painted": tenths(self.slot_centers.borrow().iter().copied()),
                "painted_keys": self.painted_keys,
                "shifts": self.shifts.iter().enumerate()
                    .filter(|(_, shift)| shift.running(now))
                    .map(|(index, shift)| json!({
                        "i": index,
                        "key": key_at(index),
                        "from": tenth(shift.from),
                        "to": tenth(shift.to),
                        "value": tenth(shift.value(now)),
                    }))
                    .collect::<Vec<_>>(),
                "separator_shift": self.separator_shift.running(now)
                    .then(|| tenth(self.separator_shift.value(now))),
                "ghosts": self.ghosts.iter().map(|ghost| {
                    let look = ghost.leave.pose(now);
                    json!({
                        "key": ghost.leave.entry.key,
                        "at": ghost.leave.at,
                        "room": tenth(ghost.leave.room(now)),
                        "scale": tenth(look.scale),
                        "opacity": tenth(look.opacity),
                        "held": ghost.leave.waiting(now),
                        "silent": ghost.leave.is_silent(),
                    })
                }).collect::<Vec<_>>(),
                "deflates": self.close_answers.iter().map(|answer| {
                    let look = answer.pose(now);
                    json!({
                        "key": answer.key,
                        "animation": answer.animation,
                        "scale": tenth(look.scale),
                        "opacity": tenth(look.opacity),
                        "dissolved": hundredth(look.dissolved),
                        "collapse": hundredth(look.collapse),
                    })
                }).collect::<Vec<_>>(),
                "presses": self.focus_answers.iter()
                    .map(|press| {
                        let pose = press.pose(now);
                        json!({
                            "key": press.key,
                            "animation": press.animation,
                            "sunk": tenth(press.sunk(now)),
                            "veil": hundredth(pose.veil),
                            "grow": tenth(pose.grow),
                            "lift": tenth(pose.lift),
                            "ring": pose.ring.is_some(),
                        })
                    })
                    .collect::<Vec<_>>(),
                "launches": self.launches.iter()
                    .map(|launch| json!({ "key": launch.key, "waiting": launch.waiting() }))
                    .collect::<Vec<_>>(),
                "drawn": self.apps.iter().filter_map(|app| {
                    let key = app.entry.key.as_str();
                    let launch = self.launch_pose(&app.entry, now);
                    let look = self.answer_pose(key, now);
                    let sunk = (-look.lift).max(0.);
                    (launch.is_some() || !look.at_rest())
                        .then(|| {
                            let pose = launch.unwrap_or_default();
                            json!({
                                "key": key,
                                "lift": tenth(pose.lift),
                                "grow": tenth(pose.grow),
                                "glow": hundredth(pose.glow),
                                "ring": pose.ring.map(|ring| json!({
                                    "outset": tenth(ring.outset),
                                    "opacity": hundredth(ring.opacity),
                                    "head": tenth(ring.head),
                                    "sweep": tenth(ring.sweep),
                                })),
                                "sunk": tenth(sunk),
                                "scale": hundredth(look.scale),
                                "opacity": hundredth(look.opacity),
                                "lifted": tenth(look.lift.max(0.)),
                                "veil": hundredth(look.veil),
                                "dissolved": hundredth(look.dissolved),
                                "collapse": hundredth(look.collapse),
                            })
                        })
                }).collect::<Vec<_>>(),
                "vanish": self.vanish.as_ref().filter(|vanish| vanish.running(now))
                    .map(|vanish| tenth(vanish.progress(now))),
                "arrival": self.arrival.as_ref().is_some_and(|arrival| arrival.waits(now)),
                "carry": self.carry.as_ref().map(|carry| carry.tile.as_str()),
                "drag": self.drag.as_ref().map(|drag| drag.from),
                "waves": self.apps.iter()
                    .filter(|app| (app.wave.value(now) - 1.).abs() > 0.005)
                    .map(|app| json!({
                        "key": app.entry.key,
                        "wave": tenth(app.wave.value(now)),
                    }))
                    .collect::<Vec<_>>(),
                "pointer": self.pointer.map(tenth),
                "over_item": self.over_item,
                "over_capsule": self.over_capsule,
                "focus_slide": self.focus_slide.running(&self.theme.focus, now),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_one_json_object_with_the_time_and_the_kind_first() {
        let text = line(
            12.345,
            "frame",
            json!({ "keys": ["a", "b"], "content_width": 80.5 }),
        );
        assert!(!text.contains('\n'));
        let parsed: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(parsed["ev"], "frame");
        assert_eq!(parsed["t"], 12.3);
        assert_eq!(parsed["keys"], json!(["a", "b"]));
        assert_eq!(parsed["content_width"], 80.5);
    }

    #[test]
    fn a_trace_writes_one_line_per_event_into_the_file_it_names() {
        let dir = std::env::temp_dir().join(format!("loof-dock-trace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("directory");
        let path = dir.join("trace.jsonl");
        let trace = Trace::create(&path).expect("file");
        trace.write("state", json!({ "held": false, "entries": [] }));
        trace.write("shown", json!({ "keys": ["a"] }));
        let text = std::fs::read_to_string(&path).expect("read back");
        let events: Vec<String> = text
            .lines()
            .map(|line| {
                serde_json::from_str::<Value>(line).expect("json")["ev"]
                    .as_str()
                    .expect("kind")
                    .to_owned()
            })
            .collect();
        assert_eq!(events, ["state", "shown"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A frame names what the row holds and what leaves it, with the lengths the Dock computes,
    /// and a state says what the core published; every field a recipe needs is there.
    #[test]
    fn a_frame_says_what_the_row_holds_and_what_leaves_it() {
        use super::super::sequences::{Replay, Setup, window};
        let mut replay = Replay::new(
            Setup {
                response: true,
                unpin: false,
            },
            &["a"],
            vec![window(1, "a"), window(2, "x")],
        );
        replay.run(2_000);
        replay.close(2);
        replay.run(100);
        let now = replay.now();
        let dock = &replay.dock;

        let frame = dock.frame_json(now);
        assert_eq!(frame["keys"], json!(["a"]));
        assert_eq!(frame["content_width"], tenth(dock.content_width()));
        assert_eq!(
            frame["glass_width"],
            tenth(dock.capsule_width(&dock.theme, now))
        );
        assert_eq!(frame["model"].as_array().map(Vec::len), Some(1));
        let ghost = &frame["ghosts"][0];
        assert_eq!(ghost["key"], "x");
        assert_eq!(ghost["at"], 1);
        assert_eq!(ghost["silent"], false);
        assert!(ghost["room"].as_f64().is_some_and(|room| room > 0.99));
        assert!(frame["deflates"].as_array().is_some_and(Vec::is_empty));
        for field in [
            "content_left",
            "painted",
            "shifts",
            "launches",
            "waves",
            "pointer",
            "focus_slide",
        ] {
            assert!(frame.get(field).is_some(), "{field}");
        }

        let (shown, changed) = dock.shown_json(&["a".to_owned(), "x".to_owned()], now);
        assert!(changed);
        assert_eq!(shown["keys"], json!(["a"]));
        assert_eq!(shown["ghosts"][0]["held"], false);
        assert_eq!(shown["starting"], json!([]));

        let state = dock.state_json(&[dock.apps[0].entry.clone()], true);
        assert_eq!(state["held"], true);
        assert_eq!(state["entries"][0]["key"], "a");
        assert_eq!(state["entries"][0]["pinned"], true);
        assert_eq!(state["entries"][0]["windows"], json!([1]));
    }

    /// An acceptance run that finds nothing plays needs to know why: the click that reached the
    /// Dock, the action it started, each decision with its reason, what the Dock reads of the
    /// Effect and of the system, and the frames of an answer under way even when the list of icons
    /// did not change.
    #[test]
    fn a_click_and_each_decision_it_leads_to_are_told_with_their_reason() {
        use super::super::sequences::{Replay, Setup, window};
        use loof_ipc::dock::method;
        let mut replay = Replay::new(
            Setup {
                response: true,
                unpin: false,
            },
            &["idle"],
            vec![window(1, "open")],
        );
        replay.run(2_000);
        let now = replay.now();
        let dock = &mut replay.dock;

        // The context says what the Dock reads.
        let context = dock.context_json("style");
        assert_eq!(context["why"], "style");
        assert_eq!(context["effect"]["launch"], "Bounce");
        assert_eq!(context["effect"]["close"], "Deflate");
        assert_eq!(context["reduced_motion"], false);
        assert_eq!(context["watching"], Value::Null);
        assert!(!dock.answering());

        // A click on the open application: what it holds, what leaves, and a press that plays.
        let at = dock.apps.iter().position(|app| app.entry.key == "open");
        let click = dock.click_json(at.expect("the open application"));
        assert_eq!(click["key"], "open");
        assert_eq!(click["windows"], json!([1]));
        assert_eq!(click["commands"], json!([method::FOCUS]));
        let played = dock.answer_json("press", "open", "dock_click", None);
        assert_eq!(
            (played["played"].as_bool(), &played["reason"]),
            (Some(true), &Value::Null)
        );
        assert_eq!(played["source"], "dock_click");

        // A click on the idle pin launches it: the action is told with the command that leaves.
        let idle = dock
            .apps
            .iter()
            .position(|app| app.entry.key == "idle")
            .expect("the idle pin");
        assert_eq!(dock.click_json(idle)["commands"], json!([method::LAUNCH]));
        let action = DockAction::Launch { key: "idle".into() };
        let performed = dock.perform_json(&action, Spot::Rest);
        assert_eq!(performed["commands"], json!([method::LAUNCH]));
        assert!(
            performed["action"]
                .as_str()
                .is_some_and(|text| text.contains("idle"))
        );
        dock.activate(idle, now);
        assert!(dock.answering(), "a launch is under way");

        // The frame of a launch says what the paint is handed, though the list did not change.
        let frame = dock.frame_json(now + std::time::Duration::from_millis(300));
        let drawn = &frame["drawn"][0];
        assert_eq!(drawn["key"], "idle");
        assert!(drawn["lift"].as_f64().is_some_and(|lift| lift > 9.));
        assert_eq!(frame["launches"][0]["key"], "idle");

        // A refusal is told with its reason.
        dock.reduced_motion = true;
        let refused = dock.answer_json("launch", "idle", "launcher", dock.launch_refusal("zzz"));
        assert_eq!(refused["played"], false);
        assert_eq!(refused["source"], "launcher");
        assert_eq!(refused["reason"], "animations of Windows are off");
        assert_eq!(
            dock.context_json("style")["watching"],
            "animations of Windows are off"
        );
    }

    #[test]
    fn without_the_variable_nothing_is_traced() {
        // Unit tests never trace, whatever the environment says.
        assert!(!on());
    }
}
