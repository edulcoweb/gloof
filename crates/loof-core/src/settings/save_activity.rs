//! What a `settings.save` leaves in the activity log: which documents it wrote, which
//! surfaces and Modules it added or took off the desktop, and, when it refuses, why. The core notes
//! it itself, so a Save is in the log whether or not Settings was still there to say so.
//!
//! The incident journal keeps its own `save_removes_surfaces` line, where it was; this log
//! notes the Save in its own format and does not replace it.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::config::Config;

/// What the save found out about the configuration it replaces, filled while it runs.
#[derive(Default)]
pub(super) struct SaveFacts {
    /// Surfaces added or taken off, Modules added or removed on those that stay.
    pub config: Option<Value>,
}

/// `surface - type` for each occurrence of a Module, with how many times it appears.
fn module_counts(config: &Config) -> BTreeMap<(String, String), i64> {
    let mut counts = BTreeMap::new();
    for surface in &config.surfaces {
        for decl in surface
            .start
            .iter()
            .chain(&surface.center)
            .chain(&surface.end)
        {
            *counts
                .entry((surface.name.clone(), decl.kind().to_owned()))
                .or_insert(0) += 1;
        }
    }
    counts
}

/// The surfaces and Modules that differ between the configuration the save replaces and the one it
/// writes. Module names are types (`clock`), never an option value.
pub(super) fn config_changes(previous: &Config, saved: &Config) -> Value {
    let names = |config: &Config| -> Vec<String> {
        config.surfaces.iter().map(|s| s.name.clone()).collect()
    };
    let (before, after) = (names(previous), names(saved));
    let removed: Vec<&String> = before.iter().filter(|n| !after.contains(n)).collect();
    let added: Vec<&String> = after.iter().filter(|n| !before.contains(n)).collect();
    let (held_before, held_after) = (module_counts(previous), module_counts(saved));
    let mut modules_added = Vec::new();
    let mut modules_removed = Vec::new();
    // A surface that goes or comes already says so; its Modules go with it.
    let stays = |name: &str| before.iter().any(|n| n == name) && after.iter().any(|n| n == name);
    for (key, count) in &held_after {
        let was = held_before.get(key).copied().unwrap_or(0);
        if stays(&key.0) {
            for _ in was..*count {
                modules_added.push(format!("{} - {}", key.0, key.1));
            }
        }
    }
    for (key, count) in &held_before {
        let is = held_after.get(key).copied().unwrap_or(0);
        if stays(&key.0) {
            for _ in is..*count {
                modules_removed.push(format!("{} - {}", key.0, key.1));
            }
        }
    }
    json!({
        "surfaces_added": added,
        "surfaces_removed": removed,
        "modules_added": modules_added,
        "modules_removed": modules_removed,
    })
}

/// Notes the outcome of a `settings.save`: `save` when it wrote, `save_refused` when it did not.
pub(super) fn note_save(
    params: &Value,
    outcome: &Result<Value, loof_ipc::RpcError>,
    facts: SaveFacts,
) {
    let present = |key: &str| params.get(key).is_some_and(|value| !value.is_null());
    let mut documents = Vec::new();
    let config_changed = params
        .get("config_changed")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| present("config"));
    if config_changed {
        documents.push("config");
    }
    for (key, name) in [
        ("appearance", "theme"),
        ("composition", "composition"),
        ("effects", "effects"),
        ("layers", "layers"),
    ] {
        if present(key) {
            documents.push(name);
        }
    }
    let layers_removed: Vec<&str> = params
        .get("layers")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, layer)| {
            layer
                .get("values")
                .and_then(Value::as_object)
                .is_some_and(|values| values.is_empty())
        })
        .map(|(id, _)| id.as_str())
        .collect();
    match outcome {
        Ok(response) if response.get("status").and_then(Value::as_str) == Some("saved") => {
            let mut details = facts.config.unwrap_or_else(|| json!({}));
            details["wrote"] = json!(documents);
            details["layers_removed"] = json!(layers_removed);
            details["restart_required"] = response
                .get("restart_required")
                .cloned()
                .unwrap_or(Value::Bool(false));
            crate::activity_log::note("save", details);
        }
        Ok(response) => {
            let status = response
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let codes: Vec<&str> = response
                .get("issues")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|issue| issue.get("code").and_then(Value::as_str))
                .collect();
            crate::activity_log::note(
                "save_refused",
                json!({
                    "result": status,
                    "conflict": response.get("conflict_target"),
                    "codes": codes,
                    "wrote": documents,
                }),
            );
        }
        Err(error) => crate::activity_log::note(
            "save_refused",
            json!({ "result": "error", "rpc_code": error.code, "wrote": documents }),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(toml: &str) -> Config {
        toml::from_str(toml).expect("a valid configuration")
    }

    #[test]
    fn it_names_surfaces_and_modules_that_come_and_go() {
        let before = config(
            r#"
            [[surface]]
            type = "bar"
            name = "main"
            start = ["clock", "cpu"]

            [[surface]]
            type = "dock"
            name = "dock-main"
            center = ["applications"]
            "#,
        );
        let after = config(
            r#"
            [[surface]]
            type = "bar"
            name = "main"
            start = ["clock", "ram"]
            "#,
        );
        let changes = config_changes(&before, &after);
        assert_eq!(changes["surfaces_removed"], json!(["dock-main"]));
        assert_eq!(changes["surfaces_added"], json!([]));
        assert_eq!(changes["modules_added"], json!(["main - ram"]));
        assert_eq!(changes["modules_removed"], json!(["main - cpu"]));
    }
}
