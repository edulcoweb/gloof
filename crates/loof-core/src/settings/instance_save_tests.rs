//! The layers a client writes, through `settings.save` and `settings.theme.preview`, by
//! identifier: the layer that targets one instance alone is the case these tests lean on. No window,
//! no real configuration. Every test works in its own directory under the system temporary one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use loof_ipc::ToUi;
use serde_json::{Value, json};

use super::*;
use crate::style::Slice;

const SAVE: &str = loof_ipc::settings::method::SAVE;

fn root_of(name: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("loof-instance-save-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// A state over a fresh directory: the default Status bar `bar` and Dock `dock`, and with
/// `second_bar` two more Status bars, `side` and `top`. (A layer aimed at `bar` or `dock` is aimed at
/// every Status bar or Dock: those names are the types' too.)
fn state_with(name: &str, second_bar: bool) -> (SettingsState, PathBuf) {
    let root = root_of(name);
    let path = root.join("gloof.toml");
    let mut initial = config::Config::default();
    if second_bar {
        for name in ["side", "top"] {
            let mut extra = initial.surfaces[0].clone();
            extra.name = name.to_owned();
            initial.surfaces.push(extra);
        }
    }
    config::write_atomic(&path, &config::serialize_document(&initial).unwrap()).unwrap();
    (SettingsState::new_at(path, initial).unwrap(), root)
}

fn themes_dir(root: &Path) -> PathBuf {
    root.join("themes")
}

/// The documents of the Theme library, by file name.
fn library_files(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(themes_dir(root))
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn snapshot(state: &SettingsState) -> (String, Value, Value) {
    let ToUi::SettingsSnapshot {
        revision,
        config,
        appearance,
        ..
    } = state.snapshot().expect("snapshot")
    else {
        panic!("expected Settings snapshot")
    };
    (revision, config, appearance)
}

fn save(state: &SettingsState, params: &Value) -> Value {
    state.handle_command(SAVE, params).expect("a save answers")
}

fn values(entries: &[(&str, &str)]) -> Value {
    json!(
        entries
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect::<BTreeMap<_, _>>()
    )
}

fn disk_config(root: &Path) -> config::Config {
    toml::from_str(&std::fs::read_to_string(root.join("gloof.toml")).unwrap()).unwrap()
}

fn bar_values(opacity: &str) -> Value {
    values(&[("bar.background.grain.opacity", opacity)])
}

/// The identifier a test proposes for the layer it starts on the instance `name`.
fn id_of(name: &str) -> String {
    format!("{name}-layer")
}

/// The `layers` of a save that starts the layer of the instance `name` (named after it, aimed at it
/// alone).
fn start(name: &str, values: Value) -> Value {
    json!({ "layers": { id_of(name): { "name": name, "values": values, "targets": [name] } } })
}

/// The `layers` of a save that rewrites the layer `id` it read at `revision`.
fn rewrite(id: &str, values: Value, revision: &Value) -> Value {
    json!({ "layers": { id: { "values": values, "expected_revision": revision } } })
}

/// The Theme the Status bar `name` composes right now (saved, or the preview in progress).
fn bar_theme(state: &SettingsState, name: &str) -> BTreeMap<String, String> {
    let surface = SurfaceId::new_public(name).unwrap();
    (*state
        .style_snapshot()
        .unwrap()
        .stack
        .expect("a pile")
        .theme_for(Slice::Bar, &surface))
    .clone()
}

fn opacity_of(state: &SettingsState, name: &str) -> Option<String> {
    bar_theme(state, name)
        .get("bar.background.grain.opacity")
        .cloned()
}

/// The active layers and the table of targets, as the snapshot hands them to Settings.
fn library_of(state: &SettingsState) -> (Vec<String>, BTreeMap<String, Vec<String>>) {
    let (_, _, appearance) = snapshot(state);
    let library = &appearance["library"];
    (
        serde_json::from_value(library["active_layers"].clone()).unwrap(),
        serde_json::from_value(library["layer_targets"].clone()).unwrap(),
    )
}

#[test]
fn a_layer_started_with_a_target_is_created_active_and_last_without_a_restart() {
    let (state, root) = state_with("create", true);
    let config_before = std::fs::read(root.join("gloof.toml")).unwrap();
    let layers_before = library_of(&state).0;

    let saved = save(&state, &start("side", bar_values("0.4")));
    assert_eq!(saved["status"], "saved", "{saved}");
    assert_eq!(saved["restart_required"], false, "a style applies live");
    // The configuration is not the place of the style: it was not even written.
    assert_eq!(
        std::fs::read(root.join("gloof.toml")).unwrap(),
        config_before
    );
    assert_eq!(saved["revision"], revision_bytes(&config_before));

    // The layer is a document of the library, under the identifier the client proposed, named after
    // the instance, last in the order.
    let id = id_of("side");
    let (layers, targets) = library_of(&state);
    assert_eq!(layers.last(), Some(&id));
    assert_eq!(layers[..layers.len() - 1], layers_before[..]);
    assert_eq!(targets[&id], ["side"]);
    let file = themes_dir(&root).join(format!("{id}.toml"));
    let body = std::fs::read_to_string(&file).unwrap();
    assert!(body.contains("kind = \"layer\""), "{body}");
    assert!(body.contains("name = \"side\""), "{body}");
    assert!(body.contains("bar.background.grain.opacity"), "{body}");
    // The answer carries what the client needs to refresh.
    assert_eq!(
        saved["layers"][&id]["values"]["bar.background.grain.opacity"],
        "0.4"
    );
    assert_eq!(saved["layers"][&id]["name"], "side");
    assert_eq!(
        saved["layers"][&id]["revision"],
        revision_bytes(&std::fs::read(&file).unwrap())
    );
    assert_eq!(
        saved["composition"]["layers"]
            .as_array()
            .unwrap()
            .last()
            .unwrap(),
        id.as_str()
    );
    // And the library hands the layer over with its values: the interface reads it there.
    let (_, _, appearance) = snapshot(&state);
    let entry = appearance["library"]["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|theme| theme["id"] == id.as_str())
        .unwrap();
    assert_eq!(entry["values"]["bar.background.grain.opacity"], "0.4");
    assert!(appearance.get("instance_layers").is_none());
    assert_eq!(appearance["instance_problems"], json!([]));
    // The running `side` is styled by it; the other Status bar and the popups are not.
    assert_eq!(opacity_of(&state, "side").as_deref(), Some("0.4"));
    assert_ne!(opacity_of(&state, "bar").as_deref(), Some("0.4"));
    let snapshot = state.style_snapshot().unwrap();
    let popup = snapshot
        .stack
        .unwrap()
        .theme_for(Slice::Popup, &SurfaceId::new_public("side").unwrap());
    assert_ne!(
        popup
            .get("bar.background.grain.opacity")
            .map(String::as_str),
        Some("0.4"),
        "the popups only take the layers that apply everywhere"
    );
    // A layer with no setting is not created, and a name the library has gets a suffix.
    let empty = save(&state, &start("top", json!({})));
    assert_eq!(empty["status"], "saved", "{empty}");
    assert!(!themes_dir(&root).join("top-layer.toml").exists());
    let again = save(
        &state,
        &json!({ "layers": { "other": { "name": "side", "values": bar_values("0.6"), "targets": ["top"] } } }),
    );
    assert_eq!(again["layers"]["other"]["name"], "side 2", "{again}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn two_saves_in_a_row_see_no_false_conflict() {
    let (state, root) = state_with("two-saves", true);
    let (revision, stale_draft, _) = snapshot(&state);
    let first = save(&state, &start("side", bar_values("0.4")));
    assert_eq!(first["status"], "saved", "{first}");
    let id = id_of("side");
    let files = library_files(&root);

    // The draft of the configuration was read before the layer existed: it has nothing to lose. It
    // sends the revision the first answer gave, and the revision of the layer it edited.
    let mut draft = stale_draft;
    draft["hide_taskbar"] = json!(false);
    let mut request = rewrite(&id, bar_values("0.7"), &first["layers"][&id]["revision"]);
    request["expected_revision"] = first["revision"].clone();
    request["config"] = draft;
    let second = save(&state, &request);
    assert_eq!(second["status"], "saved", "{second}");
    assert!(!disk_config(&root).hide_taskbar);
    assert_eq!(library_files(&root), files, "the same file");
    assert_eq!(opacity_of(&state, "side").as_deref(), Some("0.7"));
    // The answers chain: each hands over the revision the next one expects.
    let third = save(
        &state,
        &rewrite(&id, bar_values("0.9"), &second["layers"][&id]["revision"]),
    );
    assert_eq!(third["status"], "saved", "{third}");
    // A real conflict is still one: the revisions of the first read are stale.
    let stale = save(
        &state,
        &json!({ "expected_revision": revision, "config": snapshot(&state).1 }),
    );
    assert_eq!(stale["status"], "conflict", "{stale}");
    let stale_layer = save(
        &state,
        &rewrite(&id, bar_values("0.1"), &first["layers"][&id]["revision"]),
    );
    assert_eq!(stale_layer["status"], "conflict", "{stale_layer}");
    assert_eq!(stale_layer["conflict_target"], "layer");
    assert_eq!(stale_layer["conflict_layer"], id.as_str());
    assert_eq!(
        stale_layer["current_layer_revision"],
        third["layers"][&id]["revision"]
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_layer_takes_any_key_of_the_theme_and_nothing_else() {
    let (state, root) = state_with("keys", true);
    let files = library_files(&root);
    let config_before = std::fs::read_to_string(root.join("gloof.toml")).unwrap();
    // Not a Theme setting: refused, nothing written.
    for key in ["bar.thickness", "dock.thickness"] {
        let saved = save(&state, &start("side", values(&[(key, "40")])));
        assert_eq!(saved["status"], "invalid", "{key}: {saved}");
        assert_eq!(saved["issues"][0]["path"], "$.layers");
    }
    assert_eq!(library_files(&root), files);
    assert_eq!(
        std::fs::read_to_string(root.join("gloof.toml")).unwrap(),
        config_before
    );
    // A new layer needs its name, an identifier must be one, and a value out of bounds is refused.
    let nameless = save(
        &state,
        &json!({ "layers": { "side-layer": { "values": bar_values("0.4") } } }),
    );
    assert_eq!(nameless["status"], "invalid", "{nameless}");
    let badly_named = save(
        &state,
        &json!({ "layers": { "Not An Id": { "name": "x", "values": bar_values("0.4") } } }),
    );
    assert_eq!(badly_named["status"], "invalid", "{badly_named}");
    let out_of_bounds = state.handle_command(SAVE, &start("side", bar_values("7")));
    assert!(
        out_of_bounds.is_err() || out_of_bounds.as_ref().unwrap()["status"] == "invalid",
        "{out_of_bounds:?}"
    );
    assert_eq!(library_files(&root), files);
    // A target that names no instance is settled: the layer is created and goes inactive.
    let nobody = save(&state, &start("nobody", bar_values("0.4")));
    assert_eq!(nobody["status"], "saved", "{nobody}");
    assert!(!library_of(&state).0.contains(&id_of("nobody")));
    // A key of the other type, or of the common settings, is no error: a surface that does not read
    // it is simply not changed by it.
    for key in [
        "dock.background.grain.opacity",
        "surfaces.common.background.grain.opacity",
        "palette.primary.500",
    ] {
        let value = if key.starts_with("palette") {
            "#112233"
        } else {
            "0.5"
        };
        let id = id_of("side");
        let saved = save(
            &state,
            &match library_revision(&state, &id) {
                Some(revision) => rewrite(&id, values(&[(key, value)]), &json!(revision)),
                None => start("side", values(&[(key, value)])),
            },
        );
        assert_eq!(saved["status"], "saved", "{key}: {saved}");
        assert_eq!(bar_theme(&state, "side")[key], value);
    }
    let _ = std::fs::remove_dir_all(root);
}

/// The revision of the layer `id` in the library, if it has one.
fn library_revision(state: &SettingsState, id: &str) -> Option<String> {
    let (_, _, appearance) = snapshot(state);
    appearance["library"]["themes"]
        .as_array()?
        .iter()
        .find(|theme| theme["id"] == id)
        .and_then(|theme| theme["revision"].as_str().map(str::to_owned))
}

// Windows: the read-only attribute is put back to what it was, not a Unix mode.
#[allow(clippy::permissions_set_readonly_false)]
#[test]
fn a_failure_after_the_layers_were_written_puts_everything_back() {
    let (state, root) = state_with("rollback", true);
    let first = save(&state, &start("side", bar_values("0.4")));
    let id = id_of("side");
    let layer_path = themes_dir(&root).join(format!("{id}.toml"));
    let layer_before = std::fs::read_to_string(&layer_path).unwrap();
    let library_before = std::fs::read_to_string(themes_dir(&root).join("library.toml")).unwrap();
    let config_before = std::fs::read_to_string(root.join("gloof.toml")).unwrap();
    let files_before = library_files(&root);
    let (layers_before, targets_before) = library_of(&state);

    // The Effects preflight only reads; a read-only state file fails the atomic replacement after
    // the layers, the composition and the configuration were written. One layer is rewritten and
    // one is made new, so that both ways back are walked.
    let (revision, mut draft, _) = snapshot(&state);
    draft["hide_taskbar"] = json!(false);
    let ToUi::SettingsSnapshot { effects, .. } = state.snapshot().unwrap() else {
        panic!("expected Settings snapshot")
    };
    let mut assignments = effects["assignments"].clone();
    for assignment in assignments.as_array_mut().unwrap() {
        assignment["enabled"] = json!(false);
    }
    let effects_state = root.join("effects").join("library.toml");
    let mut permissions = std::fs::metadata(&effects_state).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&effects_state, permissions).unwrap();

    let result = state.handle_command(
        SAVE,
        &json!({
            "expected_revision": revision,
            "config": draft,
            "layers": {
                "side-layer": {
                    "values": bar_values("0.9"),
                    "expected_revision": first["layers"]["side-layer"]["revision"]
                },
                "dock-layer": {
                    "name": "dock",
                    "values": values(&[("dock.background.grain.opacity", "0.5")]),
                    "targets": ["dock"]
                }
            },
            "composition": { "effects": {
                "expected_revision": effects["revision"],
                "assignments": assignments
            } }
        }),
    );

    let mut permissions = std::fs::metadata(&effects_state).unwrap().permissions();
    permissions.set_readonly(false);
    std::fs::set_permissions(&effects_state, permissions).unwrap();
    let refused = result.expect("a failed Effects write is a refusal, not a crash");
    assert_eq!(refused["status"], "invalid", "{refused}");
    assert_eq!(std::fs::read_to_string(&layer_path).unwrap(), layer_before);
    assert_eq!(
        std::fs::read_to_string(themes_dir(&root).join("library.toml")).unwrap(),
        library_before
    );
    assert_eq!(
        std::fs::read_to_string(root.join("gloof.toml")).unwrap(),
        config_before
    );
    assert_eq!(library_files(&root), files_before, "the new layer is gone");
    // And in memory.
    assert_eq!(opacity_of(&state, "side").as_deref(), Some("0.4"));
    assert_eq!(library_of(&state), (layers_before, targets_before));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_style_emptied_takes_its_layer_away_and_the_instance_follows_the_generic_again() {
    let (state, root) = state_with("emptied", true);
    let (_, _, before) = snapshot(&state);
    let layers_before = before["library"]["active_layers"].clone();
    let files_before = library_files(&root);
    let mut ids = Vec::new();
    for name in ["top", "side"] {
        let saved = save(&state, &start(name, bar_values("0.4")));
        assert_eq!(saved["status"], "saved", "{saved}");
        ids.push(id_of(name));
    }
    assert_ne!(ids[0], ids[1], "one layer per instance");
    assert_eq!(library_files(&root).len(), files_before.len() + 2);

    // Emptied: no value left, so no layer: the document, the order and the targets all let it go.
    let emptied = save(
        &state,
        &rewrite(
            &ids[1],
            json!({}),
            &json!(library_revision(&state, &ids[1]).unwrap()),
        ),
    );
    assert_eq!(emptied["status"], "saved", "{emptied}");
    assert_eq!(emptied["layers"][&ids[1]]["removed"], true);
    assert!(!themes_dir(&root).join(format!("{}.toml", ids[1])).exists());
    let (layers, targets) = library_of(&state);
    assert!(!layers.contains(&ids[1]) && !targets.contains_key(&ids[1]));
    assert!(layers.contains(&ids[0]), "the other instance keeps its own");
    assert_eq!(opacity_of(&state, "side"), opacity_of_default(&state));
    assert!(
        !std::fs::read_to_string(themes_dir(&root).join("library.toml"))
            .unwrap()
            .contains(&ids[1])
    );
    assert_eq!(layers.len(), layers_before.as_array().unwrap().len() + 1);
    let _ = std::fs::remove_dir_all(root);
}

/// What a Status bar that no layer reaches shows: the pile's global Theme.
fn opacity_of_default(state: &SettingsState) -> Option<String> {
    state
        .style_snapshot()
        .unwrap()
        .stack
        .unwrap()
        .global()
        .get("bar.background.grain.opacity")
        .cloned()
}

#[test]
fn deleting_an_instance_leaves_its_layer_in_the_library_inactive() {
    let (state, root) = state_with("deleted", true);
    save(&state, &start("side", bar_values("0.4")));
    let id = id_of("side");
    let file = themes_dir(&root).join(format!("{id}.toml"));
    let bytes = std::fs::read(&file).unwrap();

    // The Save that takes the instance away: same transaction, no draft writes before it.
    let (revision, mut draft, _) = snapshot(&state);
    draft["surface"]
        .as_array_mut()
        .unwrap()
        .retain(|surface| surface["name"] != "side");
    assert!(
        library_of(&state).0.contains(&id),
        "a draft has written nothing"
    );
    let removed = save(
        &state,
        &json!({ "expected_revision": revision, "config": draft }),
    );
    assert_eq!(removed["status"], "saved", "{removed}");
    let (layers, targets) = library_of(&state);
    assert!(!layers.contains(&id), "it is off");
    assert!(!targets.contains_key(&id), "and it targets nothing");
    assert_eq!(std::fs::read(&file).unwrap(), bytes, "its document stays");
    let (_, _, appearance) = snapshot(&state);
    let themes = appearance["library"]["themes"].as_array().unwrap();
    let entry = themes
        .iter()
        .find(|theme| theme["id"] == id.as_str())
        .unwrap();
    assert_eq!(entry["active"], false);
    assert_eq!(entry["values"]["bar.background.grain.opacity"], "0.4");
    // The disk agrees.
    let state_file = std::fs::read_to_string(themes_dir(&root).join("library.toml")).unwrap();
    assert!(!state_file.contains(&id), "{state_file}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_rename_carries_the_targets_when_the_client_says_so_and_drops_them_otherwise() {
    let (state, root) = state_with("rename", true);
    save(&state, &start("side", bar_values("0.4")));
    let id = id_of("side");
    let bytes = std::fs::read(themes_dir(&root).join(format!("{id}.toml"))).unwrap();

    // The client renamed the instance in its draft and moved the targets with it: one transaction.
    let (revision, mut draft, _) = snapshot(&state);
    draft["surface"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|surface| surface["name"] == "side")
        .unwrap()["name"] = json!("edge");
    let renamed = save(
        &state,
        &json!({
            "expected_revision": revision,
            "config": draft,
            "composition": { "targets": { id.clone(): ["edge"] } }
        }),
    );
    assert_eq!(renamed["status"], "saved", "{renamed}");
    let (layers, targets) = library_of(&state);
    assert!(layers.contains(&id));
    assert_eq!(targets[&id], ["edge"]);
    assert_eq!(
        std::fs::read(themes_dir(&root).join(format!("{id}.toml"))).unwrap(),
        bytes,
        "the document was not touched"
    );

    // One that did not say it: the old name names nothing any more. The layer goes inactive and
    // stays in the library.
    let (revision, mut draft, _) = snapshot(&state);
    draft["surface"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|surface| surface["name"] == "edge")
        .unwrap()["name"] = json!("rim");
    let lost = save(
        &state,
        &json!({ "expected_revision": revision, "config": draft }),
    );
    assert_eq!(lost["status"], "saved", "{lost}");
    let (layers, targets) = library_of(&state);
    assert!(!layers.contains(&id) && !targets.contains_key(&id));
    assert!(themes_dir(&root).join(format!("{id}.toml")).exists());
    // A target that names nothing the configuration has is no target: the save is not refused for
    // it, it is settled.
    let stray = save(
        &state,
        &json!({ "composition": {
            "layers": [id.clone()],
            "targets": { id.clone(): ["nobody", "type:dock"] }
        } }),
    );
    assert_eq!(stray["status"], "saved", "{stray}");
    assert_eq!(library_of(&state).1[&id], ["type:dock"]);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_composition_with_targets_is_one_transaction_and_validates_them() {
    let (state, root) = state_with("targets", true);
    save(&state, &start("side", bar_values("0.4")));
    let id = id_of("side");
    let (layers, _) = library_of(&state);
    let state_file = themes_dir(&root).join("library.toml");
    let before = std::fs::read_to_string(&state_file).unwrap();
    // A table that names a Theme that is not a layer, an empty list, a name no instance has.
    for bad in [
        json!({ "gloof": ["bar"] }),
        json!({ id.clone(): [] }),
        json!({ id.clone(): ["Not A Name"] }),
        json!({ "unknown-layer": ["bar"] }),
    ] {
        let refused = save(&state, &json!({ "composition": { "targets": bad } }));
        assert_eq!(refused["status"], "invalid", "{bad}: {refused}");
        assert!(
            refused["issues"][0]["path"]
                .as_str()
                .unwrap()
                .starts_with("$.composition.targets."),
            "{refused}"
        );
    }
    assert_eq!(std::fs::read_to_string(&state_file).unwrap(), before);
    // Widening the layer to two Status bars: the pile follows.
    let widened = save(
        &state,
        &json!({ "composition": { "targets": { id.clone(): ["side", "top"] } } }),
    );
    assert_eq!(widened["status"], "saved", "{widened}");
    assert_eq!(widened["composition"]["changed"], true);
    assert_eq!(opacity_of(&state, "top").as_deref(), Some("0.4"));
    assert_ne!(opacity_of(&state, "bar").as_deref(), Some("0.4"));
    // Turning it off keeps its targets; turning it on brings the same reach back.
    let off: Vec<String> = layers
        .iter()
        .filter(|layer| **layer != id)
        .cloned()
        .collect();
    let turned_off = save(&state, &json!({ "composition": { "layers": off } }));
    assert_eq!(turned_off["status"], "saved", "{turned_off}");
    let (active, targets) = library_of(&state);
    assert!(!active.contains(&id));
    assert_eq!(targets[&id], ["side", "top"], "sorted, kept");
    assert_ne!(opacity_of(&state, "top").as_deref(), Some("0.4"));
    let on = save(&state, &json!({ "composition": { "layers": layers } }));
    assert_eq!(on["status"], "saved", "{on}");
    assert_eq!(opacity_of(&state, "top").as_deref(), Some("0.4"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_styles_move_to_the_library_at_start_and_a_missing_file_is_reported_without_blocking() {
    let root = root_of("migration");
    let path = root.join("gloof.toml");
    let mut initial = config::Config::default();
    let mut side = initial.surfaces[0].clone();
    side.name = "side".to_owned();
    initial.surfaces.push(side);
    let (bar, dock, side) = (0, 1, 2);
    initial.surfaces[side].look = Some("look-aaaaaaaaaaaa".to_owned());
    initial.surfaces[bar].look = Some("look-cccccccccccc".to_owned());
    // The old file of `side`, and of nobody (`bar` points at a file that is not there). A file that
    // cannot be read does not block either.
    let old = themes_dir(&root).join("instances");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(
        old.join("look-aaaaaaaaaaaa.toml"),
        format!(
            "format = {}\nid = \"look-aaaaaaaaaaaa\"\nname = \"Instance style\"\nversion = \"1.0.0\"\nkind = \"layer\"\n\n[values]\n\"bar.background.grain.opacity\" = \"0.5\"\n",
            crate::themes::FORMAT_VERSION
        ),
    )
    .unwrap();
    std::fs::write(old.join("look-bbbbbbbbbbbb.toml"), "nonsense").unwrap();
    let mut body = config::serialize_document(&initial).unwrap();
    for (name, look) in [("side", "look-aaaaaaaaaaaa"), ("bar", "look-cccccccccccc")] {
        let marker = format!("name = \"{name}\"\n");
        assert!(body.contains(&marker), "{body}");
        body = body.replacen(&marker, &format!("{marker}look = \"{look}\"\n"), 1);
    }
    std::fs::write(&path, &body).unwrap();

    let state = SettingsState::new_at(path, initial).unwrap();
    let (_, config_json, appearance) = snapshot(&state);
    // `side` has a layer of the library now; `bar` follows its type; `dock` was never styled.
    let (layers, targets) = library_of(&state);
    let id = layers.last().expect("the layer of side").as_str();
    assert_eq!(targets[id], ["side"]);
    let layer = appearance["library"]["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|theme| theme["id"] == id)
        .unwrap();
    assert_eq!(layer["values"]["bar.background.grain.opacity"], "0.5");
    assert_eq!(opacity_of(&state, "side").as_deref(), Some("0.5"));
    assert_ne!(opacity_of(&state, "bar").as_deref(), Some("0.5"));
    let _ = dock;
    // Reported, not blocking.
    let problems = appearance["instance_problems"].to_string();
    assert!(problems.contains("look-cccccccccccc"), "{problems}");
    assert!(problems.contains("look-bbbbbbbbbbbb"), "{problems}");
    // The configuration lost `look`, in memory and on disk, and the old file went.
    assert!(
        config_json["surface"]
            .as_array()
            .unwrap()
            .iter()
            .all(|surface| surface.get("look").is_none())
    );
    assert!(
        !std::fs::read_to_string(root.join("gloof.toml"))
            .unwrap()
            .contains("look")
    );
    assert!(!old.join("look-aaaaaaaaaaaa.toml").exists());
    assert!(root.join("gloof.toml.instance-looks.bak").exists());
    // The instance still saves.
    let saved = save(
        &state,
        &start("dock", values(&[("dock.background.grain.opacity", "0.5")])),
    );
    assert_eq!(saved["status"], "saved", "{saved}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_preview_carries_the_layers_being_edited_and_ends_with_its_owner() {
    let (state, root) = state_with("preview", true);
    save(&state, &start("side", bar_values("0.4")));
    let files = library_files(&root);
    let preview = |owner: u64, layers: Value| {
        state.preview_theme_command(
            owner,
            &json!({ "theme_id": "gloof", "values": {}, "layers": layers }),
        )
    };
    // `side` being edited shows; `bar`, which has no layer, shows the draft it does not have.
    preview(1, json!({ "side-layer": { "values": bar_values("0.9") } })).unwrap();
    assert_eq!(opacity_of(&state, "side").as_deref(), Some("0.9"));
    // A layer the library does not have yet, being started, shows for this preview only.
    preview(
        1,
        json!({
            "side-layer": { "values": bar_values("0.9") },
            "dock-layer": {
                "name": "dock",
                "values": values(&[("dock.background.grain.opacity", "0.6")]),
                "targets": ["dock"]
            }
        }),
    )
    .unwrap();
    let dock_theme = state
        .style_snapshot()
        .unwrap()
        .stack
        .unwrap()
        .theme_for(Slice::Dock, &SurfaceId::new_public("dock").unwrap());
    assert_eq!(dock_theme["dock.background.grain.opacity"], "0.6");
    // Compare holds the saved look: an empty layer is no layer.
    preview(1, json!({ "side-layer": {} })).unwrap();
    assert_eq!(opacity_of(&state, "side"), opacity_of_default(&state));
    // One owner at a time, like the rest of the preview.
    assert!(preview(2, json!({})).is_err());
    // A key that is not a Theme setting is refused, and the preview in progress stays.
    assert!(
        preview(
            1,
            json!({ "side-layer": { "values": values(&[("bar.thickness", "40")]) } })
        )
        .is_err()
    );
    assert_eq!(opacity_of(&state, "side"), opacity_of_default(&state));
    // Nothing was written, and ending gives back the saved look.
    assert_eq!(library_files(&root), files);
    assert!(state.end_theme_preview(1));
    assert_eq!(opacity_of(&state, "side").as_deref(), Some("0.4"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_candidate_composition_previews_its_targets_too() {
    let (state, root) = state_with("preview-targets", true);
    save(&state, &start("side", bar_values("0.4")));
    let id = id_of("side");
    // The same layer, aimed at the Docks, no longer shows on `side`; aimed at `top`, it shows there.
    state
        .preview_theme_command(
            1,
            &json!({ "composition": { "targets": { id.clone(): ["type:dock"] } } }),
        )
        .unwrap();
    assert_ne!(opacity_of(&state, "side").as_deref(), Some("0.4"));
    let answer = state
        .preview_theme_command(
            1,
            &json!({ "composition": { "targets": { id.clone(): ["top"] } } }),
        )
        .unwrap();
    assert_eq!(opacity_of(&state, "top").as_deref(), Some("0.4"));
    assert_ne!(opacity_of(&state, "side").as_deref(), Some("0.4"));
    // The answer says which composition it showed.
    assert_eq!(answer["composition"]["targets"][&id], json!(["top"]));
    // Nothing is saved.
    assert!(state.end_theme_preview(1));
    assert_eq!(opacity_of(&state, "side").as_deref(), Some("0.4"));
    assert_eq!(library_of(&state).1[&id], ["side"]);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_value_out_of_range_in_a_style_is_refused_and_nothing_is_written() {
    let (state, root) = state_with("range", true);
    let files = library_files(&root);
    let refused = save(&state, &start("side", bar_values("7")));
    assert_eq!(refused["status"], "invalid", "{refused}");
    assert_eq!(refused["issues"][0]["path"], "$.layers");
    assert_eq!(library_files(&root), files);
    assert!(library_of(&state).1.is_empty());
    // The preview refuses it too, and keeps what was showing.
    assert!(
        state
            .preview_theme_command(
                1,
                &json!({ "layers": { "side-layer": { "values": bar_values("7") } } }),
            )
            .is_err()
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_styles_alone_are_a_preview_and_the_theme_stays_the_saved_one() {
    let (state, root) = state_with("preview-alone", true);
    save(&state, &start("side", bar_values("0.4")));
    // No Theme and no composition: Carve edited a layer and nothing else.
    let answer = state
        .preview_theme_command(
            1,
            &json!({ "layers": { "top-layer": {
                "name": "top", "values": bar_values("0.9"), "targets": ["top"]
            } } }),
        )
        .expect("a preview");
    assert_eq!(answer["status"], "previewing");
    assert_eq!(opacity_of(&state, "top").as_deref(), Some("0.9"));
    assert_eq!(opacity_of(&state, "side").as_deref(), Some("0.4"));
    // Without any of the three it is still refused: there is nothing to show.
    assert!(state.preview_theme_command(1, &json!({})).is_err());
    assert!(
        state
            .preview_theme_command(1, &json!({ "layers": {} }))
            .is_err()
    );
    assert!(state.end_theme_preview(1));
    assert_ne!(opacity_of(&state, "top").as_deref(), Some("0.9"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_setup_carries_the_layer_with_its_targets_and_an_older_one_is_still_read() {
    use loof_ipc::setup::{ExportResult, InspectResult, SetupManifest, method};
    let (state, root) = state_with("setup", true);
    save(&state, &start("side", bar_values("0.5")));
    let layer = id_of("side");

    let exported = state
        .handle_command(method::EXPORT, &json!({ "name": "Styled", "keep": true }))
        .unwrap();
    let exported: ExportResult = serde_json::from_value(exported).unwrap();
    let inspected = state
        .handle_command(
            method::INSPECT,
            &json!({ "filename": "x.gloof-setup", "archive_base64": exported.archive_base64 }),
        )
        .unwrap();
    let manifest = serde_json::from_value::<InspectResult>(inspected)
        .unwrap()
        .analysis
        .manifest;
    // The layer travels as a layer of the Theme, with its targets; the layout points at nothing.
    assert_eq!(manifest.format, loof_ipc::setup::FORMAT_WITH_TARGETS);
    assert!(manifest.looks.is_empty());
    let carried = manifest
        .theme
        .layers
        .iter()
        .find(|carried| carried.id == layer)
        .expect("the layer is in the Setup");
    assert!(carried.embedded);
    assert_eq!(carried.targets, ["side"]);
    assert!(
        manifest
            .desktop
            .as_ref()
            .unwrap()
            .surfaces
            .iter()
            .all(|surface| surface.get("look").is_none())
    );

    // Without the layout the layers still say where they apply; without any targeted layer a Setup
    // stays in the base format, and opens everywhere.
    let plain_state = state_with("setup-plain", false);
    let plain = plain_state
        .0
        .handle_command(method::EXPORT, &json!({ "name": "Plain" }))
        .unwrap();
    let plain: ExportResult = serde_json::from_value(plain).unwrap();
    let inspected = plain_state
        .0
        .handle_command(
            method::INSPECT,
            &json!({ "filename": "x.gloof-setup", "archive_base64": plain.archive_base64 }),
        )
        .unwrap();
    let plain = serde_json::from_value::<InspectResult>(inspected)
        .unwrap()
        .analysis
        .manifest;
    assert_eq!(plain.format, loof_ipc::setup::FORMAT);
    assert!(
        plain
            .theme
            .layers
            .iter()
            .all(|layer| layer.targets.is_empty())
    );

    // A Setup of the older format 2 carries the style of an instance in `looks`, which a Surface of
    // the layout points at. It is still read, and saving it makes the layer that targets the
    // instance, under a new identifier.
    let older = SetupManifest::from_value(&json!({
        "format": 2, "id": "older", "name": "Older", "version": "1.0.0",
        "requires": { "config": config::CURRENT_CONFIG_VERSION },
        "desktop": { "surfaces": [{ "type": "bar", "name": "top", "look": "look-aaaaaaaaaaaa" }] },
        "looks": [{ "id": "look-aaaaaaaaaaaa", "values": { "bar.background.grain.opacity": "0.3" } }],
    }))
    .unwrap();
    let drafts = crate::setups::instance_drafts(&older);
    assert_eq!(drafts["top"]["bar.background.grain.opacity"], "0.3");
    let (target, target_root) = state_with("setup-target", false);
    let mut top = disk_config(&target_root);
    top.surfaces[0].name = "top".to_owned();
    let installed = save(
        &target,
        &json!({
            "expected_revision": snapshot(&target).0,
            "config": serde_json::to_value(&top).unwrap(),
            "layers": { "top-layer": {
                "name": "top", "values": drafts["top"], "targets": ["top"]
            } }
        }),
    );
    assert_eq!(installed["status"], "saved", "{installed}");
    assert_ne!(id_of("top"), "look-aaaaaaaaaaaa");
    assert_eq!(library_of(&target).1[&id_of("top")], ["top"]);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(target_root);
}

#[test]
fn a_new_layer_takes_the_place_the_composition_gives_it_in_the_save_and_in_the_preview() {
    let (state, root) = state_with("middle", true);
    save(&state, &start("top", bar_values("0.4")));
    save(&state, &start("side", bar_values("0.5")));
    assert_eq!(
        library_of(&state).0[library_of(&state).0.len() - 2..],
        [id_of("top"), id_of("side")]
    );
    let in_the_middle = |active: bool| {
        let mut layers = library_of(&state).0;
        let at = layers.len() - 1;
        layers.insert(at, "middle".to_owned());
        json!({
            "composition": { "layers": layers },
            "layers": { "middle": {
                "name": "Middle", "values": bar_values("0.7"), "active": active
            } }
        })
    };
    // The preview builds the same pile, the layer between the two, without writing anything.
    let files = library_files(&root);
    state
        .preview_theme_command(1, &in_the_middle(true))
        .expect("a preview with the new layer in the list");
    // `side` comes after the middle layer, so its own value wins; `top` is before it, so the middle
    // layer (everywhere) wins over `top`'s.
    assert_eq!(opacity_of(&state, "side").as_deref(), Some("0.5"));
    assert_eq!(opacity_of(&state, "top").as_deref(), Some("0.7"));
    assert_eq!(library_files(&root), files);
    assert!(state.end_theme_preview(1));

    // The save keeps the place.
    let saved = save(&state, &in_the_middle(true));
    assert_eq!(saved["status"], "saved", "{saved}");
    let (layers, _) = library_of(&state);
    assert_eq!(
        layers[layers.len() - 3..],
        [id_of("top"), "middle".to_owned(), id_of("side")]
    );
    assert_eq!(saved["composition"]["layers"], json!(layers));
    assert_eq!(opacity_of(&state, "side").as_deref(), Some("0.5"));
    assert_eq!(opacity_of(&state, "top").as_deref(), Some("0.7"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_new_layer_that_is_off_is_kept_with_its_targets_and_not_listed_as_active() {
    let (state, root) = state_with("new-off", true);
    let saved = save(
        &state,
        &json!({
            "layers": { "kept": {
                "name": "Kept", "values": bar_values("0.4"), "targets": ["side"], "active": false
            } }
        }),
    );
    assert_eq!(saved["status"], "saved", "{saved}");
    let (layers, targets) = library_of(&state);
    assert!(!layers.contains(&"kept".to_owned()));
    assert_eq!(
        targets["kept"],
        ["side"],
        "it keeps its targets, to come back"
    );
    assert!(themes_dir(&root).join("kept.toml").exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_layer_with_no_setting_leaves_nothing_even_when_it_was_asked_for_a_place() {
    let (state, root) = state_with("nothing", true);
    let before = library_of(&state);
    let files = library_files(&root);
    let saved = save(
        &state,
        &json!({ "layers": { "empty": { "name": "Empty", "values": {}, "targets": ["side"] } } }),
    );
    assert_eq!(saved["status"], "saved", "{saved}");
    assert_eq!(library_of(&state), before);
    assert_eq!(library_files(&root), files);
    // A composition that lists a layer nobody creates is still refused.
    let listed = save(
        &state,
        &json!({
            "composition": { "layers": ["empty"] },
            "layers": { "empty": { "name": "Empty", "values": {} } }
        }),
    );
    assert_eq!(listed["status"], "invalid", "{listed}");
    assert_eq!(library_of(&state), before);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_shipped_layer_with_no_value_is_removed_remembered_and_brought_back() {
    let (state, root) = state_with("shipped", true);
    let id = "compact-dock";
    let original = {
        let (_, _, appearance) = snapshot(&state);
        appearance["library"]["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|theme| theme["id"] == id)
            .expect("the shipped layer")["values"]
            .clone()
    };
    // Active, aimed at the Docks, and changed by hand.
    let mut changed = original.clone();
    changed["dock.items.gap"] = json!("12px");
    let first = save(
        &state,
        &json!({
            "composition": { "layers": [id], "targets": { id: ["type:dock"] } },
            "layers": { id: {
                "values": changed,
                "expected_revision": library_revision(&state, id)
            } }
        }),
    );
    assert_eq!(first["status"], "saved", "{first}");
    assert_eq!(library_of(&state).0, [id]);
    let removed_of = |state: &SettingsState, kind: &str| -> Vec<String> {
        let (_, _, appearance) = snapshot(state);
        appearance["library"]["shipped_removed"][kind]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert!(removed_of(&state, "layers").is_empty());

    // Emptied: the layer goes like any other, leaves the composition, and the library
    // remembers that it was removed, in the same save.
    let emptied = save(
        &state,
        &rewrite(id, json!({}), &json!(library_revision(&state, id).unwrap())),
    );
    assert_eq!(emptied["status"], "saved", "{emptied}");
    assert_eq!(emptied["layers"][id]["removed"], true, "{emptied}");
    let (layers, targets) = library_of(&state);
    assert!(layers.is_empty() && !targets.contains_key(id));
    assert!(!themes_dir(&root).join(format!("{id}.toml")).exists());
    let library_toml = std::fs::read_to_string(themes_dir(&root).join("library.toml")).unwrap();
    assert!(
        library_toml.contains("dismissed_bundled") && library_toml.contains(id),
        "{library_toml}"
    );
    assert_eq!(removed_of(&state, "layers"), [id]);
    assert!(removed_of(&state, "themes").is_empty());
    // A library opened again on the same files does not install it back.
    let reopened = SettingsState::new_at(root.join("gloof.toml"), disk_config(&root)).unwrap();
    assert_eq!(removed_of(&reopened, "layers"), [id]);
    assert!(!themes_dir(&root).join(format!("{id}.toml")).exists());

    // Bring them back: as gloof ships them, not active, and no longer remembered as removed.
    let refused = state
        .handle_command(
            loof_ipc::settings::method::THEME_BRING_BACK,
            &json!({ "kind": "themes" }),
        )
        .unwrap_err();
    assert_eq!(refused.code, -32602);
    let nothing = state
        .handle_command(
            loof_ipc::settings::method::THEME_BRING_BACK,
            &json!({ "kind": "theme" }),
        )
        .unwrap_err();
    assert_eq!(nothing.code, -32602, "no shipped Theme was removed");
    let back = state
        .handle_command(
            loof_ipc::settings::method::THEME_BRING_BACK,
            &json!({ "kind": "layer" }),
        )
        .unwrap();
    assert_eq!(back["status"], "brought_back", "{back}");
    assert_eq!(back["theme_ids"], json!([id]));
    assert!(themes_dir(&root).join(format!("{id}.toml")).exists());
    assert!(removed_of(&state, "layers").is_empty());
    let (_, _, appearance) = snapshot(&state);
    let layer = appearance["library"]["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|theme| theme["id"] == id)
        .unwrap();
    assert_eq!(layer["values"], original, "as gloof ships it");
    assert!(library_of(&state).0.is_empty(), "back, but not on");
    let reopened = SettingsState::new_at(root.join("gloof.toml"), disk_config(&root)).unwrap();
    assert!(removed_of(&reopened, "layers").is_empty());

    // A layer of one's own is removed the same way, and nothing is remembered of it.
    let own = save(&state, &start("side", bar_values("0.4")));
    assert_eq!(own["status"], "saved", "{own}");
    let gone = save(
        &state,
        &rewrite(
            &id_of("side"),
            json!({}),
            &json!(library_revision(&state, &id_of("side")).unwrap()),
        ),
    );
    assert_eq!(gone["layers"][id_of("side")]["removed"], true, "{gone}");
    assert!(removed_of(&state, "layers").is_empty());
    let _ = std::fs::remove_dir_all(root);
}

// -- The updates to what gloof ships --------------------------------------------------

/// Puts an install back to before an update: the document of `id`, and its reference, are at 0.9.0
/// with `key` at `old`, as gloof shipped it then.
fn age(root: &Path, id: &str, key: &str, old: &str) {
    use crate::themes::ThemeProfile;
    for path in [
        themes_dir(root).join(format!("{id}.toml")),
        themes_dir(root).join("shipped").join(format!("{id}.toml")),
    ] {
        let mut profile: ThemeProfile =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        profile.version = "0.9.0".to_owned();
        profile.values.insert(key.to_owned(), old.to_owned());
        std::fs::write(&path, crate::themes::serialize(&profile).unwrap()).unwrap();
    }
}

fn reopen(root: &Path) -> SettingsState {
    SettingsState::new_at(root.join("gloof.toml"), disk_config(root)).unwrap()
}

fn entry_of(state: &SettingsState, id: &str) -> Value {
    let (_, _, appearance) = snapshot(state);
    appearance["library"]["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|theme| theme["id"] == id)
        .unwrap_or_else(|| panic!("no Theme `{id}`"))
        .clone()
}

fn reference_version(root: &Path, id: &str) -> String {
    use crate::themes::ThemeProfile;
    let body = std::fs::read_to_string(themes_dir(root).join("shipped").join(format!("{id}.toml")))
        .unwrap();
    toml::from_str::<ThemeProfile>(&body).unwrap().version
}

fn before_file(root: &Path, id: &str) -> std::path::PathBuf {
    themes_dir(root)
        .join("shipped")
        .join("before")
        .join(format!("{id}.toml"))
}

/// The entry of a Theme in the library a save echoes, as Settings reads it back.
fn answered_entry(saved: &Value, id: &str) -> Value {
    saved["appearance"]["library"]["themes"]
        .as_array()
        .unwrap_or_else(|| panic!("a save that answers updates echoes the library: {saved}"))
        .iter()
        .find(|theme| theme["id"] == id)
        .unwrap_or_else(|| panic!("no Theme `{id}`"))
        .clone()
}

/// Daylight aged to 0.9.0, then edited by the user: its accent (which gloof changes in 1.0.0)
/// and its `palette.primary.700` (which gloof does not touch) are theirs.
fn daylight_with_a_conflict(name: &str) -> (SettingsState, std::path::PathBuf) {
    let (state, root) = state_with(name, false);
    drop(state);
    age(&root, "daylight", "palette.primary.500", "#000001");
    let path = themes_dir(&root).join("daylight.toml");
    let mut profile: crate::themes::ThemeProfile =
        toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    profile
        .values
        .insert("palette.primary.500".to_owned(), "#abcdef".to_owned());
    profile
        .values
        .insert("palette.primary.700".to_owned(), "#fedcba".to_owned());
    std::fs::write(&path, crate::themes::serialize(&profile).unwrap()).unwrap();
    let state = reopen(&root);
    (state, root)
}

fn shipped_accent() -> String {
    crate::themes::shipped_documents()
        .into_iter()
        .find(|document| document.id == "daylight")
        .and_then(|document| document.values.get("palette.primary.500").cloned())
        .expect("Daylight ships its accent")
}

#[test]
fn an_update_changes_nothing_until_it_is_answered_and_each_answer_moves_its_reference() {
    let (state, root) = state_with("updates", false);
    drop(state);
    age(&root, "daylight", "palette.primary.500", "#000001");
    age(&root, "nord", "palette.primary.500", "#000002");
    age(&root, "compact-dock", "dock.items.gap", "20px");
    age(&root, "frosted-dock", "dock.background.blur-radius", "10px");
    let state = reopen(&root);

    // The snapshot says what each update would change, with the values.
    let update = entry_of(&state, "daylight")["update"].clone();
    assert_eq!(update["from"], "0.9.0");
    assert_eq!(update["to"], "1.0.0");
    assert_eq!(
        update["changes"],
        json!([{ "key": "palette.primary.500", "before": "#000001", "after": shipped_accent() }])
    );
    assert_eq!(update["kept"], json!([]));
    assert_eq!(update["mine"], json!([]));
    assert!(entry_of(&state, "daylight")["before"].is_null());
    assert!(entry_of(&state, "everforest")["update"].is_null());
    // `Your changes` compares with the document accepted last while an update waits, and
    // with the shipped one, given as `original`, otherwise.
    assert_eq!(
        entry_of(&state, "daylight")["reference"]["palette.primary.500"],
        "#000001"
    );
    assert!(entry_of(&state, "everforest")["reference"].is_null());
    assert_eq!(
        entry_of(&state, "daylight")["values"]["palette.primary.500"],
        "#000001",
        "nothing was applied"
    );

    // Keep: no setting changes, the reference moves with the save, and it is not offered again.
    let kept = save(
        &state,
        &json!({ "theme_updates": { "daylight": { "answer": "keep" } } }),
    );
    assert_eq!(kept["status"], "saved", "{kept}");
    assert!(answered_entry(&kept, "daylight")["update"].is_null());
    assert_eq!(
        entry_of(&state, "daylight")["values"]["palette.primary.500"],
        "#000001"
    );
    assert!(entry_of(&state, "daylight")["update"].is_null());
    assert!(entry_of(&state, "daylight")["before"].is_null());
    assert!(!before_file(&root, "daylight").exists());
    assert_eq!(reference_version(&root, "daylight"), "1.0.0");
    assert!(entry_of(&reopen(&root), "daylight")["update"].is_null());
    // A second answer has nothing to answer, and the save is refused whole.
    let again = save(
        &state,
        &json!({ "theme_updates": { "daylight": { "answer": "keep" } } }),
    );
    assert_eq!(again["status"], "invalid", "{again}");
    assert_eq!(again["issues"][0]["path"], "$.theme_updates", "{again}");

    // Update for a Theme the save does not write: the core applies it.
    let accepted = save(
        &state,
        &json!({ "theme_updates": { "nord": { "answer": "update" } } }),
    );
    assert_eq!(accepted["status"], "saved", "{accepted}");
    let nord = entry_of(&state, "nord");
    assert_eq!(nord["values"]["palette.primary.500"], "#5e81ac");
    assert_eq!(nord["version"], "1.0.0");
    assert!(nord["update"].is_null());
    assert_eq!(reference_version(&root, "nord"), "1.0.0");
    assert_eq!(nord["before"]["from"], "0.9.0");
    assert_eq!(nord["before"]["to"], "1.0.0");
    assert_eq!(nord["before"]["values"]["palette.primary.500"], "#000002");
    assert_eq!(
        answered_entry(&accepted, "nord"),
        nord,
        "the echo is the snapshot"
    );
    assert!(before_file(&root, "nord").exists());

    // Update for a layer the same save writes: the document is the draft's, at the shipped
    // version, and the reference moves in the same transaction.
    let shipped = entry_of(&state, "compact-dock")["original"]["values"].clone();
    let before = library_revision(&state, "compact-dock").unwrap();
    assert_eq!(
        entry_of(&state, "compact-dock")["values"]["dock.items.gap"],
        "20px"
    );
    assert_eq!(reference_version(&root, "compact-dock"), "0.9.0");
    let saved = save(
        &state,
        &json!({
            "layers": { "compact-dock": { "values": shipped, "expected_revision": before } },
            "theme_updates": { "compact-dock": { "answer": "update" } }
        }),
    );
    assert_eq!(saved["status"], "saved", "{saved}");
    assert_eq!(reference_version(&root, "compact-dock"), "1.0.0");
    let layer = entry_of(&state, "compact-dock");
    assert_eq!(layer["values"]["dock.items.gap"], "8px");
    assert_eq!(layer["version"], "1.0.0");
    assert!(layer["update"].is_null());
    assert_eq!(layer["before"]["values"]["dock.items.gap"], "20px");
    assert!(entry_of(&reopen(&root), "compact-dock")["update"].is_null());

    // Restore original also moves the reference.
    assert!(!entry_of(&state, "frosted-dock")["update"].is_null());
    let restored = state
        .handle_command(
            loof_ipc::settings::method::THEME_RESTORE,
            &json!({ "theme_id": "frosted-dock" }),
        )
        .unwrap();
    assert_eq!(restored["status"], "restored", "{restored}");
    assert!(entry_of(&state, "frosted-dock")["update"].is_null());
    assert_eq!(reference_version(&root, "frosted-dock"), "1.0.0");

    // A save that names a Theme gloof does not ship is refused whole.
    let unknown = save(
        &state,
        &json!({ "theme_updates": { "ghost": { "answer": "update" } } }),
    );
    assert_eq!(unknown["status"], "invalid", "{unknown}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_update_with_a_conflict_keeps_the_users_value_unless_gloofs_is_chosen() {
    let (state, root) = daylight_with_a_conflict("update-conflict");
    let update = entry_of(&state, "daylight")["update"].clone();
    assert_eq!(update["changes"], json!([]));
    assert_eq!(update["kept"][0]["key"], "palette.primary.500");
    assert_eq!(update["kept"][0]["yours"], "#abcdef");
    assert_eq!(
        update["mine"],
        json!([{ "key": "palette.primary.700", "value": "#fedcba" }])
    );
    let saved = save(
        &state,
        &json!({ "theme_updates": { "daylight": { "answer": "update" } } }),
    );
    assert_eq!(saved["status"], "saved", "{saved}");
    let daylight = entry_of(&state, "daylight");
    assert_eq!(
        daylight["values"]["palette.primary.500"], "#abcdef",
        "yours"
    );
    assert_eq!(daylight["values"]["palette.primary.700"], "#fedcba");
    assert_eq!(daylight["version"], "1.0.0");
    assert!(daylight["update"].is_null());
    let _ = std::fs::remove_dir_all(root);

    let (state, root) = daylight_with_a_conflict("update-conflict-use-shipped");
    let saved = save(
        &state,
        &json!({ "theme_updates": { "daylight": {
            "answer": "update", "use_shipped": ["palette.primary.500"]
        } } }),
    );
    assert_eq!(saved["status"], "saved", "{saved}");
    let daylight = entry_of(&state, "daylight");
    assert_eq!(
        daylight["values"]["palette.primary.500"],
        shipped_accent(),
        "gloof's"
    );
    assert_eq!(
        daylight["values"]["palette.primary.700"], "#fedcba",
        "still mine"
    );
    assert_eq!(
        daylight["before"]["values"]["palette.primary.500"],
        "#abcdef"
    );
    assert!(entry_of(&reopen(&root), "daylight")["update"].is_null());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_update_written_by_the_same_save_keeps_the_draft_and_takes_the_shipped_version() {
    let (state, root) = daylight_with_a_conflict("update-same-save");
    let document = entry_of(&state, "daylight");
    let mut values = document["values"].clone();
    values["palette.primary.500"] = json!("#123456");
    let saved = save(
        &state,
        &json!({
            "appearance": {
                "theme_id": "daylight",
                "expected_revision": document["revision"],
                "values": values
            },
            "theme_updates": { "daylight": { "answer": "update" } }
        }),
    );
    assert_eq!(saved["status"], "saved", "{saved}");
    let daylight = entry_of(&state, "daylight");
    assert_eq!(
        daylight["values"]["palette.primary.500"], "#123456",
        "the draft"
    );
    assert_eq!(daylight["version"], "1.0.0");
    assert_eq!(reference_version(&root, "daylight"), "1.0.0");
    assert_eq!(
        daylight["before"]["values"]["palette.primary.500"],
        "#abcdef"
    );
    assert!(entry_of(&reopen(&root), "daylight")["update"].is_null());

    // Going back in a save that writes the document: the draft's values, the version from before.
    let document = entry_of(&state, "daylight");
    let mut values = document["values"].clone();
    values["palette.primary.700"] = json!("#111111");
    let back = save(
        &state,
        &json!({
            "appearance": {
                "theme_id": "daylight",
                "expected_revision": document["revision"],
                "values": values
            },
            "theme_updates": { "daylight": { "answer": "back" } }
        }),
    );
    assert_eq!(back["status"], "saved", "{back}");
    let daylight = entry_of(&state, "daylight");
    assert_eq!(daylight["values"]["palette.primary.700"], "#111111");
    assert_eq!(daylight["version"], "0.9.0");
    assert_eq!(reference_version(&root, "daylight"), "0.9.0");
    assert!(!before_file(&root, "daylight").exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn go_back_returns_the_document_and_the_reference_and_the_update_waits_again() {
    let (state, root) = daylight_with_a_conflict("update-back");
    let document_path = themes_dir(&root).join("daylight.toml");
    let reference_path = themes_dir(&root).join("shipped").join("daylight.toml");
    let document_before = std::fs::read_to_string(&document_path).unwrap();
    let reference_before = std::fs::read_to_string(&reference_path).unwrap();
    // Nothing to go back to yet.
    let early = save(
        &state,
        &json!({ "theme_updates": { "daylight": { "answer": "back" } } }),
    );
    assert_eq!(early["status"], "invalid", "{early}");
    let saved = save(
        &state,
        &json!({ "theme_updates": { "daylight": {
            "answer": "update", "use_shipped": ["palette.primary.500"]
        } } }),
    );
    assert_eq!(saved["status"], "saved", "{saved}");
    assert!(before_file(&root, "daylight").exists());

    let back = save(
        &state,
        &json!({ "theme_updates": { "daylight": { "answer": "back" } } }),
    );
    assert_eq!(back["status"], "saved", "{back}");
    assert_eq!(
        std::fs::read_to_string(&document_path).unwrap(),
        document_before
    );
    assert_eq!(
        std::fs::read_to_string(&reference_path).unwrap(),
        reference_before
    );
    assert!(!before_file(&root, "daylight").exists());
    let daylight = answered_entry(&back, "daylight");
    assert!(!daylight["update"].is_null(), "waiting again");
    assert!(daylight["before"].is_null());
    assert_eq!(daylight["version"], "0.9.0");
    assert!(!entry_of(&reopen(&root), "daylight")["update"].is_null());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_answer_that_cannot_be_given_is_refused_and_writes_nothing() {
    let (state, root) = daylight_with_a_conflict("update-refused");
    let document = std::fs::read_to_string(themes_dir(&root).join("daylight.toml")).unwrap();
    for (what, answer) in [
        (
            "a setting that is no conflict",
            json!({ "answer": "update", "use_shipped": ["palette.primary.700"] }),
        ),
        ("nothing to go back to", json!({ "answer": "back" })),
    ] {
        let refused = save(&state, &json!({ "theme_updates": { "daylight": answer } }));
        assert_eq!(refused["status"], "invalid", "{what}: {refused}");
        assert_eq!(refused["issues"][0]["path"], "$.theme_updates", "{what}");
    }
    // A Theme with nothing waiting, and an answer that is none.
    let nothing = save(
        &state,
        &json!({ "theme_updates": { "everforest": { "answer": "update" } } }),
    );
    assert_eq!(nothing["status"], "invalid", "{nothing}");
    let unknown_answer = state.handle_command(
        SAVE,
        &json!({ "theme_updates": { "daylight": { "answer": "accept" } } }),
    );
    assert_eq!(unknown_answer.unwrap_err().code, -32602);
    // An empty map is nothing to save.
    let empty = state.handle_command(SAVE, &json!({ "theme_updates": {} }));
    assert_eq!(empty.unwrap_err().code, -32602, "nothing to save");
    assert_eq!(
        std::fs::read_to_string(themes_dir(&root).join("daylight.toml")).unwrap(),
        document
    );
    assert!(!before_file(&root, "daylight").exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_reference_that_cannot_be_written_undoes_the_save_that_answered_the_update() {
    let (state, root) = state_with("update-rollback", false);
    drop(state);
    age(&root, "everforest", "palette.primary.500", "#000003");
    let state = reopen(&root);
    let document = entry_of(&state, "everforest");
    assert!(!document["update"].is_null());
    let file = themes_dir(&root).join("everforest.toml");
    let before = std::fs::read_to_string(&file).unwrap();
    // The reference cannot be replaced: something that is no file stands in its place.
    let reference = themes_dir(&root).join("shipped").join("everforest.toml");
    std::fs::remove_file(&reference).unwrap();
    std::fs::create_dir(&reference).unwrap();
    let mut values = document["values"].clone();
    values["palette.primary.500"] = json!("#a7c080");
    let failed = state.handle_command(
        SAVE,
        &json!({
            "appearance": {
                "theme_id": "everforest",
                "expected_revision": document["revision"],
                "values": values
            },
            "theme_updates": { "everforest": { "answer": "update" } }
        }),
    );
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before, "undone");
    assert!(!before_file(&root, "everforest").exists());
    assert_eq!(
        entry_of(&state, "everforest")["values"]["palette.primary.500"],
        "#000003"
    );
    let _ = std::fs::remove_dir_all(root);
}
