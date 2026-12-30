//! The detail of pending changes, line by line ("Main dock · Minimum thickness  110 → 96
//! px"), shown by the changes panel under each section (mockup 1, `.cp-row ul`).
//!
//! [`SettingsModel::pending_changes`] only gives the count; this module says **what**, before →
//! after, based on the baseline and the draft. A label comes from the registry (parameter label)
//! or, failing that, the key name. Lines are bounded by the caller ([`ChangeLines::visible`]): a
//! Theme with thirty values must not lengthen the panel endlessly.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::carve_pick::the_bar_of;
use crate::config_diff::{ZONES, zone_values};
use crate::cost::Entry;
use crate::nav::ObjectKind;
use crate::objects::declaration_parts;
use crate::state::SettingsModel;

/// A line: what changes, the value before and the value after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeLine {
    pub label: String,
    pub before: String,
    pub after: String,
}

/// The lines of an entry, with the count of those not shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangeLines {
    pub lines: Vec<ChangeLine>,
    /// How many more lines exist than those kept by [`ChangeLines::visible`].
    pub hidden: usize,
}

impl ChangeLines {
    /// The first `limit` lines; the rest is counted in `hidden` ("and 3 more").
    pub fn visible(mut lines: Vec<ChangeLine>, limit: usize) -> Self {
        let hidden = lines.len().saturating_sub(limit);
        lines.truncate(limit);
        Self { lines, hidden }
    }
}

/// A JSON value as read in a change line.
pub fn describe_value(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "default".to_owned(),
        Some(Value::Bool(true)) => "on".to_owned(),
        Some(Value::Bool(false)) => "off".to_owned(),
        Some(Value::String(text)) if text.is_empty() => "empty".to_owned(),
        Some(Value::String(text)) => text.clone(),
        // 111.0 (a whole TOML float) reads as 111.
        Some(Value::Number(number)) => match number.as_f64() {
            Some(float) if float.fract() == 0. && float.abs() < 1e15 => format!("{}", float as i64),
            _ => number.to_string(),
        },
        Some(Value::Array(items)) => match items.len() {
            1 => "1 item".to_owned(),
            count => format!("{count} items"),
        },
        Some(Value::Object(_)) => "edited".to_owned(),
    }
}

/// "Dock" of `defaults.dock.thickness`, "top" of `surface[top].thickness`: the segments of a
/// `config_diff` path, without the brackets.
pub(crate) fn segments(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_name = false;
    for character in path.chars() {
        match character {
            '[' => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
                in_name = true;
            }
            ']' => {
                out.push(std::mem::take(&mut current));
                in_name = false;
            }
            '.' if !in_name => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// The value of a `config_diff` path in a configuration document.
pub(crate) fn lookup<'a>(config: &'a Value, path: &str) -> Option<&'a Value> {
    let parts = segments(path);
    let mut node = config;
    let mut index = 0;
    while index < parts.len() {
        let part = &parts[index];
        if part == "surface" {
            let name = parts.get(index + 1)?;
            node = node
                .get("surface")?
                .as_array()?
                .iter()
                .find(|surface| surface.get("name").and_then(Value::as_str) == Some(name))?;
            index += 2;
        } else {
            node = node.get(part)?;
            index += 1;
        }
    }
    Some(node)
}

/// One Module of a zone put in standby, or brought back, and nothing else changed in the zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StandbyGesture {
    /// The type of the Module, as the configuration names it.
    pub module_type: String,
    /// In standby now (`false`: back on the bar).
    pub standby: bool,
}

/// The gesture that turns the zone `before` into `after`, if it is exactly one: the same Modules in
/// the same order, one of which only gained or lost `enabled = false`.
pub(crate) fn standby_gesture(before: &[Value], after: &[Value]) -> Option<StandbyGesture> {
    if before.len() != after.len() {
        return None;
    }
    let mut changed = before.iter().zip(after).filter(|(was, is)| was != is);
    let (was, is) = changed.next()?;
    if changed.next().is_some() {
        return None;
    }
    let (was, is) = (declaration_parts(was), declaration_parts(is));
    let kept = |(module_type, mut options): (String, Map<String, Value>)| {
        let standby = options.remove("enabled") == Some(Value::Bool(false));
        (module_type, options, standby)
    };
    let (was, is) = (kept(was), kept(is));
    (was.0 == is.0 && was.1 == is.1 && was.2 != is.2).then_some(StandbyGesture {
        module_type: is.0,
        standby: is.2,
    })
}

pub(crate) fn capitalised(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

impl SettingsModel {
    /// The change lines of an entry, in the order the model finds them (configuration:
    /// path order; Theme: composition first, then values by id; Effects: by Effect).
    pub fn change_lines(&self, entry: Entry) -> Vec<ChangeLine> {
        match entry {
            Entry::Theme => self.theme_change_lines(),
            Entry::Effects => self.effects_change_lines(),
            config_entry => self.config_change_lines(config_entry),
        }
    }

    fn config_change_lines(&self, entry: Entry) -> Vec<ChangeLine> {
        let baseline = self.config().baseline();
        let draft = self.config().draft();
        self.config_changes()
            .into_iter()
            .filter(|change| change.entry == entry)
            .map(|change| {
                if let Some(line) = self.standby_line(&change.path) {
                    return line;
                }
                let (before, after) = (lookup(baseline, &change.path), lookup(draft, &change.path));
                // A whole instance is not compared value by value: it comes, or it goes.
                let whole_instance =
                    segments(&change.path).len() == 2 && change.path.starts_with("surface[");
                let (before_text, after_text) = match (whole_instance, before, after) {
                    (true, None, _) => ("none".to_owned(), "added".to_owned()),
                    (true, _, None) => ("defined".to_owned(), "removed".to_owned()),
                    _ => (describe_value(before), describe_value(after)),
                };
                ChangeLine {
                    label: self.config_label(&change.path, draft),
                    before: before_text,
                    after: after_text,
                }
            })
            .collect()
    }

    /// The gesture of a zone that only put a Module in standby or brought it back: the Module's
    /// label, whether it is in standby now, and the object (`Dock main`). `path` is the zone's
    /// (`surface[main].end`); `None` for any other change.
    fn standby_change(&self, path: &str) -> Option<(String, bool, ObjectKind, String)> {
        let (name, zone) = match segments(path).as_slice() {
            [root, name, zone] if root == "surface" && ZONES.contains(&zone.as_str()) => {
                (name.clone(), zone.clone())
            }
            _ => return None,
        };
        let (baseline, draft) = (self.config().baseline(), self.config().draft());
        let gesture = standby_gesture(
            &zone_values(baseline, &name, &zone)?,
            &zone_values(draft, &name, &zone)?,
        )?;
        let kind = lookup(draft, &format!("surface[{name}]"))?
            .get("type")
            .and_then(Value::as_str)
            .and_then(ObjectKind::of_type_key)?;
        Some((
            self.module_label(&gesture.module_type),
            gesture.standby,
            kind,
            kind.title(&name),
        ))
    }

    /// The sentence of a zone that only put a Module in standby or brought it back, one per gesture:
    /// `Battery put in standby`, `Battery back on the bar` (`on the Dock` on a Dock); the recap groups
    /// them under the object.
    pub(crate) fn standby_sentence(&self, path: &str) -> Option<String> {
        let (label, standby, _, _) = self.standby_change(path)?;
        Some(if standby {
            format!("{label} turned off")
        } else {
            format!("{label} turned on")
        })
    }

    /// The line of that gesture: the Module and its object, from one state to the other.
    fn standby_line(&self, path: &str) -> Option<ChangeLine> {
        let (label, standby, kind, place) = self.standby_change(path)?;
        let (on_the_bar, in_standby) = (format!("on {}", the_bar_of(kind)), "off".to_owned());
        let (before, after) = if standby {
            (on_the_bar, in_standby)
        } else {
            (in_standby, on_the_bar)
        };
        Some(ChangeLine {
            label: format!("{label} ({place})"),
            before,
            after,
        })
    }

    /// "Main dock · Minimum thickness": the instance (or "Defaults"), then the label of the
    /// parameter from the registry.
    pub(crate) fn config_label(&self, path: &str, config: &Value) -> String {
        let schema = self.config_schema();
        let parts = segments(path);
        let key_label = |label: Option<&str>, key: &str| match label {
            Some(label) if !label.is_empty() => label.to_owned(),
            _ => capitalised(&key.replace(['_', '-'], " ")),
        };
        match parts.as_slice() {
            [root, name, key] if root == "surface" => {
                let kind = lookup(config, &format!("surface[{name}]"))
                    .and_then(|surface| surface.get("type"))
                    .and_then(Value::as_str);
                let label = kind
                    .and_then(|kind| schema.surface_parameter(kind, key))
                    .map(|param| param.label.as_str());
                format!("{name} · {}", key_label(label, key))
            }
            [root, name] if root == "surface" => name.clone(),
            [root, kind, key] if root == "defaults" && kind != "modules" => {
                let label = schema
                    .surface_default_parameter(kind, key)
                    .map(|param| param.label.as_str());
                format!("Defaults · {}", key_label(label, key))
            }
            [root, modules, module, key, ..] if root == "defaults" && modules == "modules" => {
                let name = schema
                    .module_definition(module)
                    .map_or_else(|| capitalised(module), |module| module.label.clone());
                let label = schema
                    .module_parameter(module, key)
                    .map(|param| param.label.as_str());
                format!("{name} · {}", key_label(label, key))
            }
            [key] => {
                let label = schema.root_parameter(key).map(|param| param.label.as_str());
                key_label(label, key)
            }
            _ => path.to_owned(),
        }
    }

    fn theme_change_lines(&self) -> Vec<ChangeLine> {
        let mut lines = Vec::new();
        let composition = self.composition();
        let change = composition.change();
        let name_of = |id: &str| {
            self.library()
                .and_then(|library| library.theme(id))
                .map_or_else(|| id.to_owned(), |entry| entry.name.clone())
        };
        if let Some(base) = &change.base {
            lines.push(ChangeLine {
                label: "Theme".to_owned(),
                before: composition
                    .active()
                    .base
                    .as_deref()
                    .map_or_else(|| "none".to_owned(), name_of),
                after: name_of(base),
            });
        }
        if let Some(layers) = &change.layers {
            let names = |ids: &[String], saved: bool| match ids {
                [] => "none".to_owned(),
                ids => ids
                    .iter()
                    .map(|id| {
                        if saved {
                            self.layer_saved_name(id)
                        } else {
                            self.layer_name(id)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            lines.push(ChangeLine {
                label: "Layers".to_owned(),
                before: names(&composition.active().layers, true),
                after: names(layers, false),
            });
        }
        for line in self.layer_target_lines() {
            lines.push(ChangeLine {
                label: format!("{} applies to", line.label),
                ..line
            });
        }
        let theme = self.theme();
        if theme.name().trim() != theme.baseline_name() {
            lines.push(ChangeLine {
                label: "Name".to_owned(),
                before: theme.baseline_name().to_owned(),
                after: theme.name().trim().to_owned(),
            });
        }
        if theme.description().trim() != theme.baseline_description() {
            lines.push(ChangeLine {
                label: "Description".to_owned(),
                before: "edited".to_owned(),
                after: "edited".to_owned(),
            });
        }
        let (baseline, values) = (theme.baseline_values(), theme.values());
        let keys: BTreeSet<&String> = baseline.keys().chain(values.keys()).collect();
        for key in keys {
            if baseline.get(key) == values.get(key) {
                continue;
            }
            let label = self.theme_label(key);
            let show = |value: Option<&String>| value.cloned().unwrap_or_else(|| "default".into());
            lines.push(ChangeLine {
                label,
                before: show(baseline.get(key)),
                after: show(values.get(key)),
            });
        }
        lines
    }

    /// "Palette · Primary 500": the tree node that carries the parameter, then its label.
    /// Where a Theme setting stands in its object, and its own name: `Frame › Border` and
    /// `Top` for `dock.frame.border.top`. The path is what tells two settings of the same name apart
    /// (`Frame › Padding › Top`); it leaves out the object itself, which the heading of the list
    /// names, and is empty for a setting that hangs straight under it.
    pub(crate) fn theme_path(&self, id: &str) -> (String, String) {
        let registry = self.registry();
        let Some(param) = registry.param(id) else {
            return (String::new(), id.to_owned());
        };
        let segments: Vec<&str> = id.split('.').collect();
        // The nodes that are the object: `dock`, `bar`, `modules.<type>`, `surfaces.<popup>`.
        let skip = match segments.first().copied() {
            Some("dock" | "bar") => 1,
            Some("modules" | "surfaces") => 2,
            _ => 0,
        };
        let mut path: Vec<String> = Vec::new();
        for end in (skip + 1)..segments.len() {
            let Some(node) = registry.node(&segments[..end].join(".")) else {
                continue;
            };
            if node.label.is_empty()
                || node.label == param.label
                || path.last() == Some(&node.label)
            {
                continue;
            }
            path.push(node.label.clone());
        }
        (path.join(" \u{203a} "), param.label.clone())
    }

    pub(crate) fn theme_label(&self, id: &str) -> String {
        let registry = self.registry();
        let Some(param) = registry.param(id) else {
            return id.to_owned();
        };
        let mut prefix = id;
        while let Some((parent, _)) = prefix.rsplit_once('.') {
            if let Some(node) = registry.node(parent)
                && node.label != param.label
                && !node.label.is_empty()
            {
                return format!("{} · {}", node.label, param.label);
            }
            prefix = parent;
        }
        param.label.clone()
    }

    fn effects_change_lines(&self) -> Vec<ChangeLine> {
        let effects = self.effects();
        let enabled = |assignment: Option<&Value>| {
            assignment
                .and_then(|assignment| assignment.get("enabled"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };
        let display = |id: &str| {
            effects
                .draft()
                .effects
                .iter()
                .chain(effects.baseline().effects.iter())
                .find(|effect| effect["id"] == id)
                .and_then(|effect| effect["name"].as_str())
                .map_or_else(|| id.to_owned(), str::to_owned)
        };
        let find = |list: &[Value], id: &str| -> Option<Value> {
            list.iter()
                .find(|assignment| assignment["effect"] == id)
                .cloned()
        };
        let ids: BTreeSet<String> = effects
            .baseline()
            .assignments
            .iter()
            .chain(effects.draft().assignments.iter())
            .filter_map(|assignment| assignment["effect"].as_str().map(str::to_owned))
            .collect();
        let mut lines = Vec::new();
        for id in ids {
            let before = find(&effects.baseline().assignments, &id);
            let after = find(&effects.draft().assignments, &id);
            if before == after {
                continue;
            }
            let (was, is) = (enabled(before.as_ref()), enabled(after.as_ref()));
            let (before_text, after_text) = if was != is {
                (on_off(was), on_off(is))
            } else {
                ("settings".to_owned(), "edited".to_owned())
            };
            lines.push(ChangeLine {
                label: display(&id),
                before: before_text,
                after: after_text,
            });
        }
        for import in effects.imports() {
            lines.push(ChangeLine {
                label: display(&import.effect_id),
                before: "not installed".to_owned(),
                after: "imported".to_owned(),
            });
        }
        for id in effects.deletions() {
            lines.push(ChangeLine {
                label: display(id),
                before: "installed".to_owned(),
                after: "deleted".to_owned(),
            });
        }
        lines
    }
}

fn on_off(on: bool) -> String {
    if on { "on" } else { "off" }.to_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn paths_are_split_without_brackets() {
        assert_eq!(
            segments("surface[main].thickness"),
            ["surface", "main", "thickness"]
        );
        assert_eq!(
            segments("defaults.dock.thickness"),
            ["defaults", "dock", "thickness"]
        );
        assert_eq!(segments("hide_taskbar"), ["hide_taskbar"]);
    }

    #[test]
    fn lookup_follows_instances_by_name() {
        let config = json!({
            "surface": [{ "name": "a", "thickness": 40 }, { "name": "b", "thickness": 50 }],
            "defaults": { "dock": { "thickness": 60 } },
        });
        assert_eq!(lookup(&config, "surface[b].thickness"), Some(&json!(50)));
        assert_eq!(lookup(&config, "defaults.dock.thickness"), Some(&json!(60)));
        assert_eq!(lookup(&config, "surface[c].thickness"), None);
    }

    #[test]
    fn values_read_like_a_sentence() {
        assert_eq!(describe_value(Some(&json!(true))), "on");
        assert_eq!(describe_value(Some(&json!(false))), "off");
        assert_eq!(describe_value(None), "default");
        assert_eq!(describe_value(Some(&json!(["a", "b"]))), "2 items");
        assert_eq!(describe_value(Some(&json!("#fff"))), "#fff");
        assert_eq!(describe_value(Some(&json!(111.0))), "111");
        assert_eq!(describe_value(Some(&json!(0.95))), "0.95");
    }

    #[test]
    fn extra_lines_are_counted_not_listed() {
        let lines: Vec<ChangeLine> = (0..7)
            .map(|index| ChangeLine {
                label: format!("l{index}"),
                before: "a".into(),
                after: "b".into(),
            })
            .collect();
        let visible = ChangeLines::visible(lines, 4);
        assert_eq!((visible.lines.len(), visible.hidden), (4, 3));
    }
}
