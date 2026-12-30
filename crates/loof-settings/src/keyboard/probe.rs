//! The sweep of a page by keyboard: the Tab stops of the body, Shift+Tab, and the activation of
//! each stop by Enter, Space, arrows or a letter, with what it changes (see `Sig`).

use gpui::FocusHandle;
use loof_settings_model::route::Route;
use serde_json::{Value, json};

use super::Run;

/// How many Tab stops at most are traversed before concluding a trap or a loop.
const MAX_STOPS: usize = 260;

/// The gestures that are tried, in order, on a stop that Enter did not make react: Space, a
/// digit confirmed by Enter (numeric field), an arrow (dropdown list: Down, Down, Enter;
/// cards and slider: Right) or a letter (text field).
///
/// The digit comes before the arrows: a number field answers Down like a list or a card grid, so
/// without a gesture of its own it would pass for one of them, and an expectation "a number field
/// edits" would be met by a card grid answering Up, proving nothing about the field.
const ATTEMPTS: [(&str, &[&str]); 9] = [
    ("enter", &["enter"]),
    ("space", &["space"]),
    ("number", &["9", "enter"]),
    ("list", &["down", "down", "enter"]),
    ("right", &["right"]),
    ("cards", &["right", "enter"]),
    ("up", &["up"]),
    ("open+arrow", &["enter", "wait", "right"]),
    ("letter", &["a"]),
];

/// What is expected of a page: a stop whose activation produces an effect that contains one of
/// these texts (see `Sig::effects`: `route -> …Docks(Some(…`, `pending …Theme`,
/// `+menu-tabs-overflow`).
pub(crate) struct Expect {
    pub name: &'static str,
    pub any: Vec<&'static str>,
    /// How many stops at least must produce the effect (1 by default).
    pub at_least: usize,
}

impl Expect {
    pub(crate) fn new(name: &'static str, any: &[&'static str]) -> Self {
        Self {
            name,
            any: any.to_vec(),
            at_least: 1,
        }
    }
}

/// What a stop did.
pub(crate) struct StopResult {
    pub index: usize,
    /// The gesture that made the stop react; `None`: none of the tries.
    pub attempt: Option<&'static str>,
    pub effects: Vec<String>,
    /// Space also activated the stop that Enter had activated (buttons, boxes, rows).
    pub space_too: Option<bool>,
    /// What the replay with Space produced (to understand a failure).
    pub space_effects: Vec<String>,
}

impl Run<'_> {
    /// The window's Tab stops, from the root: the focus goes around (Tab) until it
    /// finds a stop already seen. Returns the position (in the round) of the page body's stops,
    /// the total, and whether the loop closed (no trap).
    pub(crate) async fn walk_stops(&mut self) -> (Vec<usize>, usize, bool) {
        self.with(|shell, window, _| window.focus(&shell.root_focus));
        self.sleep(super::SETTLE).await;
        let mut seen: Vec<FocusHandle> = Vec::new();
        let mut body = Vec::new();
        let mut looped = false;
        // Without a paint between two Tabs: the round is that of the page as it was just painted,
        // the same that `goto_stop` replays. (A virtualized list scrolls only between two paints;
        // its off-screen elements are swept by opening the page at other nodes.)
        for _ in 0..MAX_STOPS {
            self.key_now("tab");
            let Some(at) = self.focused() else { break };
            if seen.contains(&at) {
                looped = true;
                break;
            }
            let in_body =
                self.with(|shell, window, cx| shell.body_focus.contains_focused(window, cx));
            if in_body {
                body.push(seen.len());
            }
            seen.push(at);
        }
        let total = seen.len();
        self.last_ring = seen;
        (body, total, looped)
    }

    /// Places the focus on the `position` stop of the round, by replaying Tab from the root: the
    /// stop reached is the one a keyboard would reach.
    pub(crate) async fn goto_stop(&mut self, position: usize) {
        self.with(|shell, window, _| window.focus(&shell.root_focus));
        self.keys_fast("tab", position + 1).await;
    }

    /// A key, or "wait": a pause so that a panel that opens takes the focus.
    async fn press(&mut self, key: &str) {
        if key == "wait" {
            self.sleep(std::time::Duration::from_millis(120)).await;
        } else {
            self.key(key).await;
        }
    }

    /// Tries the gestures on the `position` stop; `Some((gesture, effects))` for the first that
    /// changes something. A menu or a field left open by a try is closed (Esc) before the next. The
    /// focus arrives by Tab only once; the following tries put it back on the same handle (a
    /// virtualized list that scrolls to show the stop changes node a moment later: we wait for that
    /// scroll before looking).
    async fn try_stop(&mut self, position: usize) -> Option<(&'static str, Vec<String>)> {
        self.goto_stop(position).await;
        self.sleep(std::time::Duration::from_millis(220)).await;
        let handle = self.focused();
        for (index, (label, keys)) in ATTEMPTS.iter().enumerate() {
            if index > 0
                && let Some(handle) = handle.clone()
            {
                self.with(|_, window, _| window.focus(&handle));
                self.sleep(super::SETTLE).await;
            }
            let before = self.sig();
            for key in *keys {
                self.press(key).await;
            }
            let after = self.sig();
            let effects = before.effects(&after);
            if std::env::var_os("LOOF_SETTINGS_GPUI_KEYBOARD_TRACE").is_some() {
                let line = format!(
                    "stop {position} {label}: {effects:?} flags {:?} -> {:?}",
                    before.flags, after.flags
                );
                if let Some(list) = self.facts["trace"].as_array_mut() {
                    list.push(json!(line));
                } else {
                    self.facts["trace"] = json!([line]);
                }
            }
            // A digit can also be typed into a text field (an instance name: it renames and changes the
            // route); only a number field commits it as a pending change without moving the route.
            let typed_into_text =
                *label == "number" && effects.iter().any(|effect| effect.starts_with("route ->"));
            if !effects.is_empty() && effects != ["focus"] && !typed_into_text {
                return Some((label, effects));
            }
            // Nothing: we close what the try may have opened, without touching the rest.
            self.key("escape").await;
        }
        None
    }

    /// Like `try_stop`, but a gesture that only moves the focus (a color picker that
    /// opens sends the focus there) counts too: it then returns `(gesture, ["focus"])`.
    pub(crate) async fn try_stop_or_focus(
        &mut self,
        position: usize,
    ) -> Option<(&'static str, Vec<String>)> {
        self.goto_stop(position).await;
        let before = self.sig();
        self.key("enter").await;
        self.sleep(std::time::Duration::from_millis(90)).await;
        let effects = before.effects(&self.sig());
        if !effects.is_empty() {
            return Some(("enter", effects));
        }
        self.key("escape").await;
        self.try_stop(position).await
    }

    /// Looks, among the body stops of the page open at `route`, for the first one where a gesture
    /// produces an effect that `wanted(gesture, effects)` accepts; returns its position in the
    /// round. Lighter than `probe_page`: it stops at the first find.
    pub(crate) async fn find_stop(
        &mut self,
        route: Route,
        wanted: impl Fn(&str, &[String]) -> bool,
    ) -> Option<usize> {
        self.reset(route.clone()).await;
        let (stops, _, _) = self.walk_stops().await;
        for position in stops {
            self.reset(route.clone()).await;
            if let Some((attempt, effects)) = self.try_stop_or_focus(position).await
                && wanted(attempt, &effects)
            {
                return Some(position);
            }
        }
        None
    }

    /// Sweeps the page `name` open at `route`: are its stops reached, does Shift+Tab come back,
    /// what does each stop do, and are the `expects` met. Adds the page to the report.
    pub(crate) async fn probe_page(&mut self, name: &str, route: Route, expects: &[Expect]) {
        self.reset(route.clone()).await;
        self.snapshot(name).await;
        let (stops, total, looped) = self.walk_stops().await;
        self.check(
            &format!("{name}: Tab walks the page and loops back (no keyboard trap)"),
            looped && total > 0,
            format!("{} page stops of {total}, looped {looped}", stops.len()),
        );
        // Shift+Tab from the second stop goes back to the first. The page starts fresh: the sweep
        // ended at the edge of a virtualized list (Theme), where a forward Tab waits for the
        // paint of the next page and absorbs the Tabs that follow in the same direction: without a
        // reset, `goto_stop` would not advance and Shift+Tab would start from the root.
        if stops.len() >= 2 {
            self.reset(route.clone()).await;
            self.goto_stop(stops[0]).await;
            let first = self.focused();
            self.goto_stop(stops[1]).await;
            self.key("shift-tab").await;
            let back = self.focused();
            self.check(
                &format!("{name}: Shift+Tab from the second stop reaches the first"),
                first.is_some() && back == first,
                "",
            );
        }
        // `LOOF_SETTINGS_GPUI_KEYBOARD_SNAPSHOT_STOPS=3,8` snapshots the stop (focus ring): enough
        // to see which control a stop designates.
        if let Ok(list) = std::env::var("LOOF_SETTINGS_GPUI_KEYBOARD_SNAPSHOT_STOPS") {
            for wanted in list
                .split(',')
                .filter_map(|n| n.trim().parse::<usize>().ok())
            {
                if let Some(position) = stops.get(wanted).copied() {
                    self.reset(route.clone()).await;
                    self.goto_stop(position).await;
                    self.sleep(std::time::Duration::from_millis(200)).await;
                    self.snapshot(&format!("{name}-stop-{wanted}")).await;
                }
            }
        }
        if std::env::var_os("LOOF_SETTINGS_GPUI_KEYBOARD_SNAPSHOT_ONLY").is_some() {
            return;
        }
        let mut results: Vec<StopResult> = Vec::new();
        for (index, position) in stops.iter().copied().enumerate() {
            self.reset(route.clone()).await;
            let Some((attempt, effects)) = self.try_stop(position).await else {
                results.push(StopResult {
                    index,
                    attempt: None,
                    effects: Vec::new(),
                    space_too: None,
                    space_effects: Vec::new(),
                });
                continue;
            };
            // Space activates like Enter: we reset the page and replay with Space.
            let mut space_too = None;
            let mut space_effects = Vec::new();
            // A stop that redoes a route change already seen at a previous stop is the same stop:
            // the Tab round of a page with a virtualized list closed on itself (the last built stop
            // does not always exist at replay), and the route is already that of the previous stop.
            // Replaying Space would say nothing more there.
            let wrapped_onto_a_seen_route =
                effects.iter().any(|effect| effect.starts_with("route ->"))
                    && results.iter().any(|earlier| earlier.effects == effects);
            if attempt == "enter" && !wrapped_onto_a_seen_route {
                self.reset(route.clone()).await;
                self.goto_stop(position).await;
                self.sleep(std::time::Duration::from_millis(220)).await;
                let before = self.sig();
                self.key("space").await;
                let after = self.sig();
                let spaced = before.effects(&after);
                space_effects = spaced.clone();
                // A toast already displayed (same message) is not said again: that effect cannot be
                // compared.
                let toast_only = effects.iter().all(|effect| effect.starts_with("+toast"));
                space_too = if toast_only {
                    None
                } else {
                    Some(!spaced.is_empty() && spaced != ["focus"])
                };
            }
            results.push(StopResult {
                index,
                attempt: Some(attempt),
                effects,
                space_too,
                space_effects,
            });
        }
        self.reset(route.clone()).await;
        let page_stops = stops.len();
        let joined: Vec<String> = results
            .iter()
            .map(|r| format!("{} | {}", r.attempt.unwrap_or("-"), r.effects.join(" | ")))
            .collect();
        for expect in expects {
            let hits: Vec<usize> = joined
                .iter()
                .enumerate()
                .filter(|(_, effects)| expect.any.iter().any(|text| effects.contains(text)))
                .map(|(stop, _)| stop)
                .collect();
            self.check(
                &format!("{name}: {}", expect.name),
                hits.len() >= expect.at_least,
                if hits.is_empty() {
                    format!("no stop of {page_stops} produced {:?}", expect.any)
                } else {
                    format!("{} stop(s): {:?}", hits.len(), hits)
                },
            );
        }
        let inert = results.iter().filter(|r| r.attempt.is_none()).count();
        let space_failed = results
            .iter()
            .filter(|r| r.space_too == Some(false))
            .map(|r| (r.index, r.space_effects.clone()))
            .collect::<Vec<_>>();
        self.check(
            &format!("{name}: Space activates what Enter activates"),
            space_failed.is_empty(),
            format!("stops where Space did nothing: {space_failed:?}"),
        );
        self.add_page(json!({
            "page": name,
            "stops": page_stops,
            "total_stops": total,
            "looped": looped,
            "stops_without_effect": inert,
            "results": results.iter().map(stop_json).collect::<Vec<Value>>(),
        }));
    }
}

fn stop_json(result: &StopResult) -> Value {
    json!({
        "stop": result.index,
        "attempt": result.attempt,
        "effects": result.effects,
        "space_too": result.space_too,
    })
}

#[cfg(test)]
mod tests {
    use loof_settings_model::nav::ObjectKind;
    use loof_settings_model::{SettingsModel, Snapshot as ModelSnapshot};
    use serde_json::{Value, json};

    use super::ATTEMPTS;

    fn position(label: &str) -> usize {
        ATTEMPTS
            .iter()
            .position(|(name, _)| *name == label)
            .unwrap_or_else(|| panic!("no `{label}` gesture"))
    }

    /// A number field answers Down like a list or a card grid: its gesture must come before theirs, or
    /// it is taken for one of them.
    #[test]
    fn the_number_gesture_is_tried_before_the_arrow_gestures() {
        let number = position("number");
        for later in ["list", "right", "cards", "up"] {
            assert!(number < position(later), "`number` before `{later}`");
        }
        assert!(position("space") < number);
    }

    /// The digit the `number` gesture types is a valid value of every number field of a Dock's
    /// Properties page, and changes it: the gesture proves a field only if it writes a change.
    #[test]
    fn the_number_gesture_changes_every_number_field_of_a_dock() {
        let demo = crate::offline::demo_snapshot();
        let config: Value = json!({
            "defaults": { "dock": { "auto_hide": true } },
            "surface": [{ "type": "dock", "name": "main-dock", "thickness": 96 }]
        });
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&ModelSnapshot {
                revision: demo.revision,
                config: config.clone(),
                registry: demo.registry,
                appearance: demo.appearance,
                effects: demo.effects,
            })
            .expect("the demo registry is valid");
        let digit = ATTEMPTS[position("number")].1[0]
            .parse::<f64>()
            .expect("the gesture types a digit");
        let fields = loof_settings_model::objects::instance_fields(
            model.registry(),
            &config,
            ObjectKind::Dock,
            "main-dock",
        );
        let numbers: Vec<_> = fields
            .iter()
            .filter(|field| matches!(field.kind.as_str(), "number" | "integer"))
            .collect();
        let keys: Vec<&str> = numbers.iter().map(|field| field.key.as_str()).collect();
        assert!(
            numbers.len() >= 3,
            "the Dock Properties page has number fields to reach: {keys:?}"
        );
        for field in numbers {
            let (min, max) = (field.min.unwrap_or(f64::MIN), field.max.unwrap_or(f64::MAX));
            assert!(
                (min..=max).contains(&digit),
                "{} accepts {digit} ({min}..{max})",
                field.key
            );
            assert_ne!(
                field.effective().and_then(Value::as_f64),
                Some(digit),
                "{} already holds {digit}",
                field.key
            );
        }
    }
}
