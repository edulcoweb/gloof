//! The recipe, the scope tool, Why this value, the gestures and Every value on the real registry and
//! the Daylight v2 Theme.
//!
//! The numbers are those of the design:
//! 1.3, 2.4, 2.7, 2.11, 3.3, 3.4, 4.1 and 6.2.

use loof_settings_model::engine::Values;
use loof_settings_model::registry::Registry;
use loof_settings_model::theme_editor::look::{
    DecisionKind, EveryChips, Exception, GestureLog, ReachIndex, Recipe, Sentence, WhyAction,
    accent_writes, apply_why_action, density_writes, every_rows, glass_writes, roundness_writes,
    scope_of, why_of,
};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

fn registry() -> Registry {
    Registry::from_value(&loof_registry::Registry.to_json()).expect("the compiled registry")
}

fn daylight() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        // Daylight as shipped at first: these scenarios were written against its values.
        "/tests/fixtures/daylight-2026-11-17.json"
    );
    let text = std::fs::read_to_string(path).expect("the Daylight fixture");
    serde_json::from_str::<Value>(&text).expect("Daylight JSON")["values"].clone()
}

/// `Frosted dock`, spec 4.1: its own glass and border on top of the copy.
fn frosted_dock() -> Value {
    json!({
        "dock.background.color": "color-mix(in srgb, {palette.plane.surface} 35%, transparent)",
        "dock.frame.border.color": "color-mix(in srgb, {palette.primary.500} 45%, transparent)",
        "dock.background.grain.opacity": "0.14"
    })
}

/// Daylight (protected), `Daylight copy` (a silent copy, active) and `Frosted dock` (a layer).
fn model(layer_active: bool, edited: &str) -> SettingsModel {
    let values = daylight();
    let layers: Vec<&str> = if layer_active {
        vec!["frosted-dock"]
    } else {
        vec![]
    };
    let appearance = json!({
        "available": true,
        "revision": "r",
        "values": {},
        "library": {
            "active_theme": "daylight-copy",
            "active_layers": layers,
            "themes": [
                { "id": "daylight", "name": "Daylight", "kind": "base", "undeletable": true, "provenance": { "source": "bundled" },
                  "provenance": { "source": "bundled" }, "values": values },
                { "id": "daylight-copy", "name": "Daylight copy", "kind": "base",
                  "provenance": { "source": "duplicate", "item": "daylight" }, "values": values },
                { "id": "frosted-dock", "name": "Frosted dock", "kind": "layer",
                  "values": frosted_dock() }
            ],
            "stack": [],
            "composed_values": {}
        }
    });
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: json!({}),
            registry: loof_registry::Registry.to_json(),
            appearance,
            effects: json!({}),
        })
        .expect("the snapshot");
    model.open_document(edited).expect("the document");
    model
}

fn recipe(model: &SettingsModel) -> Recipe {
    let reach = ReachIndex::build(model.registry());
    Recipe::build(&model.look_input(), &reach)
}

fn titles(exceptions: &[Exception]) -> Vec<String> {
    exceptions.iter().map(Exception::title).collect()
}

/// The exceptions of a decision, shown and counted.
fn all_exceptions(recipe: &Recipe, kind: DecisionKind) -> Vec<Exception> {
    let decision = recipe.decision(kind);
    decision
        .exceptions
        .iter()
        .chain(&decision.more_list)
        .cloned()
        .collect()
}

fn set(model: &mut SettingsModel, values: Values) {
    model.theme_mut().set_values(values);
}

fn write(model: &mut SettingsModel, entries: &[(&str, &str)]) {
    let mut values = model.theme().values().clone();
    for (id, value) in entries {
        values.insert((*id).to_owned(), (*value).to_owned());
    }
    set(model, values);
}

// ---------------------------------------------------------------------------------------------
// The recipe
// ---------------------------------------------------------------------------------------------

#[test]
fn the_recipe_reads_the_five_decisions_and_lists_the_objects() {
    let model = model(false, "daylight-copy");
    let recipe = recipe(&model);
    let read: Vec<(&str, &str)> = recipe
        .decisions
        .iter()
        .map(|d| (d.label, d.reading.text.as_str()))
        .collect();
    assert_eq!(
        read,
        [
            ("Palette", "#e78b84"),
            ("Frame", "10 px"),
            ("Density", "Normal"),
            ("Material", "Thin"),
            ("Icons", "gloof")
        ]
    );
    let objects: Vec<&str> = recipe.objects.iter().map(|o| o.label).collect();
    assert_eq!(objects, ["Bar", "Dock", "Popups", "Modules"]);
    assert!(recipe.layers_on_top.is_empty());
}

#[test]
fn a_module_with_its_own_icon_pack_is_an_exception_of_icons() {
    let mut model = model(false, "daylight-copy");
    assert!(
        recipe(&model)
            .decision(DecisionKind::Icons)
            .exceptions
            .is_empty()
    );
    write(
        &mut model,
        &[
            ("icons.pack", "lucide"),
            ("modules.cpu.icon.pack", "phosphor"),
            ("modules.net.icon.pack", "fluent"),
        ],
    );
    let recipe = recipe(&model);
    let icons = recipe.decision(DecisionKind::Icons);
    assert_eq!(icons.reading.text, "Lucide");
    let all = all_exceptions(&recipe, DecisionKind::Icons);
    let ids: Vec<&str> = all.iter().map(|exception| exception.id.as_str()).collect();
    assert_eq!(ids, ["modules.cpu.icon.pack", "modules.net.icon.pack"]);
}

#[test]
fn a_module_with_a_free_icon_is_one_exception_of_icons() {
    let mut model = model(false, "daylight-copy");
    write(
        &mut model,
        &[
            ("icons.pack", "lucide"),
            ("modules.net.icon", "phosphor:wifi-high"),
            // The free icon is the one choice of the module: its pack key is not a second exception.
            ("modules.net.icon.pack", "fluent"),
            ("modules.cpu.icon.pack", "phosphor"),
            // An icon no catalogue holds is no exception: the Bar ignores it.
            ("modules.vol.icon", "lucide:no-such-icon-at-all"),
        ],
    );
    let recipe = recipe(&model);
    let all = all_exceptions(&recipe, DecisionKind::Icons);
    let ids: Vec<&str> = all.iter().map(|exception| exception.id.as_str()).collect();
    assert_eq!(ids, ["modules.cpu.icon.pack", "modules.net.icon"]);
}

#[test]
fn task_1_the_accent_exceptions_are_the_borders_daylight_made_raised() {
    let model = model(false, "daylight-copy");
    let recipe = recipe(&model);
    let accent = recipe.decision(DecisionKind::Accent);
    let all = all_exceptions(&recipe, DecisionKind::Accent);
    let titles = titles(&all);
    for wanted in ["Dock · Border color", "Popups · Border color"] {
        let at = titles
            .iter()
            .position(|title| title == wanted)
            .unwrap_or_else(|| panic!("{wanted} in {titles:?}"));
        assert_eq!(all[at].reading.text, "Raised at 23 %");
        assert!(!all[at].custom);
        assert_eq!(all[at].layer, None);
    }
    // Three are shown, the others counted.
    assert_eq!(accent.exceptions.len(), 3.min(all.len()));
    assert_eq!(accent.more, all.len() - accent.exceptions.len());
    assert_eq!(accent.more_list.len(), accent.more);
    // The desktop's order: Status bar, Dock, Popups, Modules.
    let objects: Vec<&str> = titles
        .iter()
        .map(|title| title.split(" · ").next().unwrap())
        .collect();
    let mut sorted = objects.clone();
    sorted.sort_by_key(|name| {
        ["Bar", "Dock", "Popups", "Modules"]
            .iter()
            .position(|object| object == name)
    });
    assert_eq!(objects, sorted, "{titles:?}");
    // An advanced setting is Every value's, and a key that still reads the accent is no exception.
    assert!(all.iter().all(|e| e.id != "bar.composed.accent"));
    assert!(
        all.iter()
            .all(|e| e.id != "dock.modules.applications.indicators.open-window.shadow.color")
    );
}

#[test]
fn task_1_frame_has_the_corners_of_the_docks_custom_radius_as_exceptions() {
    let mut model = model(false, "daylight-copy");
    write(
        &mut model,
        &[
            ("dock.frame.radius.top-left", "24px"),
            ("dock.frame.radius.top-right", "24px"),
            ("dock.frame.radius.bottom-right", "24px"),
            ("dock.frame.radius.bottom-left", "24px"),
        ],
    );
    let recipe = recipe(&model);
    let frame = recipe.decision(DecisionKind::Frame);
    // The radius of the Dock is four corners: alike, they are one exception. Daylight's
    // Bar has no line under it, and its separators have an outline of their own.
    assert_eq!(
        titles(&frame.exceptions),
        [
            "Bar · Border width bottom",
            "Dock · Radius",
            "Modules · Outline width"
        ]
    );
    assert_eq!(frame.exceptions[1].id, "dock.frame.radius.top-left");
    assert_eq!(frame.exceptions[1].reading.text, "24 px");
    assert!(frame.exceptions[1].custom, "a literal is Custom");
    assert_eq!(frame.more, 0);
    // One corner apart, each says its own.
    write(&mut model, &[("dock.frame.radius.top-left", "12px")]);
    let apart = titles(&all_exceptions(&self::recipe(&model), DecisionKind::Frame));
    for wanted in ["Dock · Radius top left", "Dock · Radius top right"] {
        assert!(apart.iter().any(|title| title == wanted), "{apart:?}");
    }
}

/// The border of the surfaces is under Frame with the corners: what sets a width or an opacity
/// of its own is an exception of Frame, a border that still reads the Theme's is not.
#[test]
fn frame_has_the_borders_of_their_own_as_exceptions() {
    let mut model = model(false, "daylight-copy");
    let before = all_exceptions(&recipe(&model), DecisionKind::Frame);
    assert!(
        before
            .iter()
            .all(|e| e.place == "Bar" || !e.id.contains(".frame.border.")),
        "Daylight's borders follow the opacity of the Theme: {:?}",
        titles(&before)
    );
    write(
        &mut model,
        &[
            ("dock.frame.border.width.top", "3px"),
            ("dock.frame.border.color", "#112233"),
        ],
    );
    let after = titles(&all_exceptions(&recipe(&model), DecisionKind::Frame));
    for wanted in ["Dock · Border width top", "Dock · Border color"] {
        assert!(after.iter().any(|title| title == wanted), "{after:?}");
    }
}

/// The row of Frame says the radius and the border, and the border it says is the one the Theme
/// sets.
#[test]
fn the_row_of_frame_says_the_radius_and_the_border() {
    let mut model = model(false, "daylight-copy");
    let summary =
        |model: &SettingsModel| recipe(model).decision(DecisionKind::Frame).summary.clone();
    assert_eq!(summary(&model), "10 px, 1 px border");
    write(&mut model, &[("material.border.width", "3px")]);
    assert_eq!(summary(&model), "10 px, 3 px border");
    write(&mut model, &[("material.border.width", "0px")]);
    assert_eq!(summary(&model), "10 px, no border");
}

/// Frame moves the borders of the Bars, of the Docks and of the popups (Flyout, Panel, Launcher)
/// unless one sets its own.
#[test]
fn the_border_of_frame_reaches_the_bars_the_docks_and_the_popups() {
    let registry = registry();
    let reach = ReachIndex::build(&registry);
    let reached = reach.closure(&["material.border.width", "material.border.opacity"]);
    for surface in [
        "dock",
        "surfaces.common",
        "surfaces.flyout",
        "surfaces.panel",
        "launcher",
    ] {
        for key in ["border.color", "border.width.top", "border.width.left"] {
            let id = format!("{surface}.frame.{key}");
            assert!(reached.contains(id.as_str()), "{id}");
        }
    }
    for side in ["top", "right", "bottom", "left"] {
        for key in ["color", "width"] {
            let id = format!("bar.frame.border.{key}.{side}");
            assert!(reached.contains(id.as_str()), "{id}");
        }
    }
}

/// A Theme from before the Bar followed Frame keeps its four sides (format 23): one line says it, and
/// taking them off makes the Bar follow.
#[test]
fn the_border_a_bar_keeps_is_one_exception_until_it_is_reset() {
    let mut model = model(false, "daylight-copy");
    write(
        &mut model,
        &[
            ("bar.frame.border.width.top", "0px"),
            ("bar.frame.border.width.right", "0px"),
            ("bar.frame.border.width.bottom", "0px"),
            ("bar.frame.border.width.left", "0px"),
            ("bar.frame.border.color.top", "{palette.primary.500}"),
        ],
    );
    let of_the_bar = |model: &SettingsModel| -> Vec<String> {
        titles(&all_exceptions(&recipe(model), DecisionKind::Frame))
            .into_iter()
            .filter(|title| title.starts_with("Bar"))
            .collect()
    };
    assert_eq!(of_the_bar(&model), ["Bar · Border width"]);
    let mut values = model.theme().values().clone();
    values.retain(|id, _| !id.starts_with("bar.frame.border."));
    set(&mut model, values);
    assert!(of_the_bar(&model).is_empty());
}

#[test]
fn a_tier_alias_is_not_an_exception_to_frame() {
    let mut model = model(false, "daylight-copy");
    write(
        &mut model,
        &[
            ("dock.frame.radius.top-left", "{shape.radius-pill}"),
            ("dock.frame.radius.top-right", "{shape.radius-pill}"),
            ("dock.frame.radius.bottom-right", "{shape.radius-pill}"),
            ("dock.frame.radius.bottom-left", "{shape.radius-pill}"),
        ],
    );
    let recipe = recipe(&model);
    assert!(
        recipe
            .decision(DecisionKind::Frame)
            .exceptions
            .iter()
            .all(|exception| !exception.id.contains(".radius"))
    );
}

#[test]
fn density_reads_normal_and_the_targets_daylight_writes_are_its_exceptions() {
    let mut model = model(false, "daylight-copy");
    let recipe_before = recipe(&model);
    let density = recipe_before.decision(DecisionKind::Density);
    assert_eq!(density.reading.text, "Normal");
    let all = all_exceptions(&recipe_before, DecisionKind::Density);
    let ids: Vec<&str> = all.iter().map(|e| e.id.as_str()).collect();
    for wanted in [
        "bar.layout.gap",
        "dock.items.gap",
        "dock.items.icon-size",
        "dock.items.padding",
        "dock.frame.padding.top",
    ] {
        assert!(ids.contains(&wanted), "{wanted} in {ids:?}");
    }
    assert_eq!(density.exceptions.len(), 3);
    assert_eq!(density.more, all.len() - 3);
    // Writing the Normal value back makes it follow the decision again.
    write(&mut model, &[("dock.items.icon-size", "32px")]);
    let again = all_exceptions(&recipe(&model), DecisionKind::Density);
    assert!(again.iter().all(|e| e.id != "dock.items.icon-size"));
}

#[test]
fn glass_exceptions_are_the_objects_with_their_own_material() {
    let mut model = model(false, "daylight-copy");
    write(
        &mut model,
        &[("surfaces.common.background.material", "wallpaper")],
    );
    let recipe = recipe(&model);
    let glass = recipe.decision(DecisionKind::Material);
    assert_eq!(glass.reading.text, "Thin");
    assert_eq!(
        titles(&glass.exceptions),
        ["Bar · Material", "Popups · Material"]
    );
    assert_eq!(glass.exceptions[1].reading.text, "Windows Blur");
}

#[test]
fn step_4_1_an_exception_a_layer_also_writes_keeps_its_marker() {
    let model = model(true, "daylight-copy");
    let recipe = recipe(&model);
    assert_eq!(recipe.layers_on_top.len(), 1);
    assert_eq!(recipe.layers_on_top[0].name, "Frosted dock");
    let all = all_exceptions(&recipe, DecisionKind::Accent);
    let border = all
        .iter()
        .find(|e| e.id == "dock.frame.border.color")
        .expect("the Dock border");
    assert_eq!(
        border.reading.text, "Raised at 23 %",
        "the copy's value, not the layer's"
    );
    assert_eq!(border.layer.as_deref(), Some("Frosted dock"));
    let popups = all
        .iter()
        .find(|e| e.id == "surfaces.common.frame.border.color")
        .expect("the Popups border");
    assert_eq!(popups.layer, None);
}

#[test]
fn a_dead_lever_is_not_an_exception() {
    // The Status bar border has no width: its color shows nowhere.
    let model = model(false, "daylight-copy");
    let all = all_exceptions(&recipe(&model), DecisionKind::Accent);
    assert!(all.iter().all(|e| e.id != "bar.frame.border.color.bottom"));
}

// ---------------------------------------------------------------------------------------------
// The writers of the decisions
// ---------------------------------------------------------------------------------------------

#[test]
fn accent_writes_the_primary_scale_and_the_status_colors_only_when_asked() {
    let registry = registry();
    let none = Values::new();
    let primary = accent_writes(&registry, &none, "#9f784b", false).unwrap();
    assert_eq!(
        primary.get("palette.primary.500").map(String::as_str),
        Some("#9f784b")
    );
    assert!(
        primary.keys().all(|id| id.starts_with("palette.primary.")),
        "{primary:?}"
    );
    let with_status = accent_writes(&registry, &none, "#9f784b", true).unwrap();
    assert!(with_status.contains_key("palette.feedback.ok"));
    assert!(with_status.len() > primary.len());
}

#[test]
fn roundness_recomputes_large_by_the_registry_ratio() {
    let registry = registry();
    let model = model(false, "daylight-copy");
    // Touching Roundness: Large follows at 2.5 (22 px becomes 25 px).
    let next = roundness_writes(&registry, model.theme().values(), 10.).unwrap();
    assert_eq!(
        next.get("shape.radius-lg").map(String::as_str),
        Some("25px")
    );
    assert_eq!(next.get("shape.radius").map(String::as_str), Some("10px"));
}

#[test]
fn density_and_glass_go_through_their_macro_and_their_parameter() {
    let registry = registry();
    let model = model(false, "daylight-copy");
    let airy = density_writes(&registry, model.theme().values(), "airy").unwrap();
    assert_eq!(airy.get("density.preset").map(String::as_str), Some("airy"));
    assert_eq!(
        airy.get("dock.items.icon-size").map(String::as_str),
        Some("38px")
    );
    let blur = glass_writes(&registry, model.theme().values(), "blur").unwrap();
    assert_eq!(
        blur.get("shell.background.material").map(String::as_str),
        Some("blur")
    );
}

// ---------------------------------------------------------------------------------------------
// Why
// ---------------------------------------------------------------------------------------------

#[test]
fn step_3_3_why_the_dock_border_does_not_follow_the_accent() {
    let model = model(false, "daylight-copy");
    let why = why_of(&model.look_input(), "dock.frame.border.color").expect("a why");
    assert_eq!(
        why.answer,
        "Daylight set this border to Raised, so it doesn't follow the accent."
    );
    let chain: Vec<(&str, &str)> = why
        .chain
        .iter()
        .map(|line| (line.label.as_str(), line.value.as_str()))
        .collect();
    assert_eq!(
        chain,
        [
            (
                "Set by Daylight",
                "Raised #ffffff26 at Border opacity (23 %)"
            ),
            ("Default", "Primary at Border opacity"),
            ("Your accent", "#e78b84"),
        ]
    );
    assert_eq!(why.actions, [WhyAction::FollowAccent]);
    assert_eq!(why.action().unwrap().label(), "Use the value of the accent");
}

/// The shared background color set to Accent 700 no longer follows Surface. Surface is
/// set in Foundations (Palette › Planes, and All settings), so the line shows the hint and Why offers
/// `Follow Surface again`, which removes the key.
#[test]
fn a_default_that_follows_a_palette_plane_offers_to_follow_it_again() {
    use loof_settings_model::theme_editor::look::{LookInput, link_of};
    let registry = registry();
    let saved: Values = serde_json::from_value(daylight()).unwrap();
    let mut values = saved.clone();
    values.insert(
        "shell.background.color".to_owned(),
        "color-mix(in srgb, {palette.primary.700} calc({material.opacity} * 100%), transparent)"
            .to_owned(),
    );
    let input = LookInput::new(&registry, &values, &saved);
    const ID: &str = "shell.background.color";
    let link = link_of(&input, ID).expect("the link to Surface");
    assert_eq!(link.source, "Surface");
    let why = why_of(&input, ID).expect("a why");
    assert!(
        why.answer
            .ends_with("this background to Deep primary, so it doesn't follow Surface."),
        "{}",
        why.answer
    );
    let follow = WhyAction::FollowAgain {
        source: "Surface".to_owned(),
    };
    assert_eq!(why.action(), Some(&follow));
    assert_eq!(why.action().unwrap().label(), "Use the value of Surface");
    let next = apply_why_action(&input, ID, &follow).unwrap();
    assert!(!next.contains_key(ID));

    // Unwritten, it follows Surface.
    let input = LookInput::new(&registry, &next, &saved);
    assert_eq!(link_of(&input, ID), None);
    let why = why_of(&input, ID).expect("a why");
    assert_eq!(why.answer, "This background follows Surface.");
    assert!(why.actions.is_empty());
}

#[test]
fn step_3_4_follow_the_accent_removes_the_key_in_a_copy() {
    let mut model = model(false, "daylight-copy");
    let input = model.look_input();
    let why = why_of(&input, "dock.frame.border.color").unwrap();
    let after = apply_why_action(&input, "dock.frame.border.color", why.action().unwrap())
        .expect("a write");
    assert!(!after.contains_key("dock.frame.border.color"));
    assert_eq!(
        after.len(),
        model.theme().values().len() - 1,
        "nothing else moves"
    );
    set(&mut model, after);
    // The line follows again: no longer an exception, and Why says so.
    let all = all_exceptions(&recipe(&model), DecisionKind::Accent);
    assert!(all.iter().all(|e| e.id != "dock.frame.border.color"));
    let why = why_of(&model.look_input(), "dock.frame.border.color").unwrap();
    assert_eq!(why.answer, "This border follows the accent.");
    assert!(why.actions.is_empty());
}

#[test]
fn a_layer_that_sets_the_value_is_edited_not_followed() {
    let model = model(true, "daylight-copy");
    let input = model.look_input();
    let why = why_of(&input, "dock.frame.border.color").unwrap();
    assert_eq!(
        why.answer,
        "Frosted dock sets this border, on top of the Theme."
    );
    assert_eq!(why.chain[0].label, "Set by Frosted dock");
    assert_eq!(why.chain[0].value, "Primary #e78b84 at 45 %");
    assert_eq!(why.chain[1].label, "Under it, Daylight");
    assert_eq!(
        why.chain[1].value,
        "Raised #ffffff26 at Border opacity (23 %)"
    );
    assert!(why.chain.len() <= 4);
    let action = why.action().cloned().expect("an action");
    assert_eq!(action.label(), "Edit Frosted dock");
    assert_eq!(
        apply_why_action(&input, "dock.frame.border.color", &action),
        None
    );
}

#[test]
fn step_6_2_a_chip_that_is_off_is_a_notice_with_its_own_action() {
    let model = model(false, "daylight-copy");
    let input = model.look_input();
    let why = why_of(&input, "modules.bat.chip.background.color").expect("a why");
    assert_eq!(why.answer, "Module chips are off in this Theme.");
    let action = why.action().cloned().expect("an action");
    assert_eq!(action.label(), "Turn on for Battery");
    let after = apply_why_action(&input, "modules.bat.chip.background.color", &action).unwrap();
    assert_eq!(
        after.get("modules.bat.chip.enabled").map(String::as_str),
        Some("1")
    );
}

#[test]
fn a_value_that_follows_a_source_says_so() {
    let mut model = model(false, "daylight-copy");
    write(&mut model, &[("shell.background.grain.opacity", "0.2")]);
    let why = why_of(&model.look_input(), "bar.background.grain.opacity").unwrap();
    assert_eq!(why.answer, "This glass grain follows Shared background.");
    let chain: Vec<(&str, &str)> = why
        .chain
        .iter()
        .map(|line| (line.label.as_str(), line.value.as_str()))
        .collect();
    assert_eq!(
        chain,
        [("Default", "Shared background"), ("which is", "20 %")]
    );
    assert!(why.actions.is_empty());
}

// ---------------------------------------------------------------------------------------------
// The scope tool and the gestures
// ---------------------------------------------------------------------------------------------

#[test]
fn step_2_4_where_this_applies_names_the_places_without_counts() {
    let mut model = model(false, "daylight-copy");
    write(
        &mut model,
        &[
            ("surfaces.common.background.grain.opacity", "0"),
            ("dock.background.grain.opacity", "0.82"),
        ],
    );
    let input = model.look_input();
    let scope = scope_of(&input, "dock.background.grain.opacity").expect("a scope");
    let keys: Vec<&str> = scope.rungs.iter().map(|rung| rung.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "dock.background.grain.opacity",
            "shell.background.grain.opacity"
        ]
    );
    assert_eq!(scope.rungs[1].name, "Shared background");
    assert_eq!(scope.current(), Some(0));
    assert_eq!(
        scope.rungs[1].keeps,
        ["Popups keep their own grain opacity (0 %) · Daylight copy"]
    );
    // Choosing the rung: one step, written at the shared key, removed from the local one.
    let moved = scope.choose_rung(1).expect("it moves");
    assert_eq!(
        moved
            .get("shell.background.grain.opacity")
            .map(String::as_str),
        Some("0.82")
    );
    assert!(!moved.contains_key("dock.background.grain.opacity"));
    assert_eq!(
        moved.len(),
        model.theme().values().len(),
        "one key out, one in"
    );
    assert_eq!(scope.choose_rung(0), None, "already there");
    // The sentence and its Undo.
    let mut log = GestureLog::new();
    log.begin("dock.background.grain.opacity", Some("0.82"));
    log.extend("shell.background.grain.opacity", None);
    log.finish();
    assert_eq!(
        log.sentence(Sentence::MovedTo("Shared background".into())),
        "Moved to Shared background · Undo"
    );
    let undo = log.undo().unwrap();
    assert_eq!(
        undo.applied_to(&loof_settings_model::layer_drafts::DocKey::Theme, &moved),
        *model.theme().values()
    );
    // A radius follows a tier of the shape scale, which is a foundation: nothing to move to.
    assert!(scope_of(&input, "dock.frame.radius.top-left").is_none());
}

#[test]
fn step_2_7_two_key_presses_on_tray_spacing_are_one_step() {
    let mut model = model(false, "daylight-copy");
    let id = "dock.modules.tray.gap";
    let original = model.theme().values().clone();
    let mut log = GestureLog::new();
    for px in ["6px", "5px"] {
        let before = model.theme().values().get(id).cloned();
        log.begin(id, before.as_deref());
        write(&mut model, &[(id, px)]);
        log.finish();
    }
    assert_eq!(log.len(), 1, "one history step");
    assert_eq!(
        model.theme().values().get(id).map(String::as_str),
        Some("5px")
    );
    assert_eq!(
        log.sentence(Sentence::Only("all Docks".into())),
        "All Docks · Undo"
    );
    let undo = log.undo().unwrap();
    assert_eq!(
        undo.applied_to(
            &loof_settings_model::layer_drafts::DocKey::Theme,
            model.theme().values()
        ),
        original,
        "the key Daylight does not write is gone again"
    );
    assert!(log.is_empty());
}

// ---------------------------------------------------------------------------------------------
// Every value
// ---------------------------------------------------------------------------------------------

#[test]
fn step_2_11_every_value_of_the_dock_lists_the_changes_with_their_source() {
    let mut model = model(false, "daylight-copy");
    write(
        &mut model,
        &[
            ("dock.background.grain.opacity", "0.82"),
            ("dock.modules.tray.gap", "5px"),
        ],
    );
    let input = model.look_input();
    let changed = every_rows(
        &input,
        Some("dock"),
        "",
        EveryChips {
            changed: true,
            custom: false,
        },
    );
    assert_eq!(changed.title, "Dock · every key, with its source");
    let lines: Vec<(&str, &str, &str, bool)> = changed
        .rows()
        .map(|r| {
            (
                r.row.key.as_str(),
                r.row.reading.text.as_str(),
                r.from.as_str(),
                r.custom,
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            (
                "dock.background.grain.opacity",
                "82 %",
                "Daylight copy",
                true
            ),
            ("dock.modules.tray.gap", "5 px", "Daylight copy", false),
        ]
    );
    // `Custom` alone: the free values, the 82% opacity among them.
    let custom = every_rows(
        &input,
        Some("dock"),
        "",
        EveryChips {
            changed: false,
            custom: true,
        },
    );
    assert!(
        custom
            .rows()
            .any(|r| r.row.key == "dock.background.grain.opacity" && r.from == "Daylight copy")
    );
    assert!(custom.rows().all(|r| r.custom));
    // Without a filter, an orphan says `Unused` and a dead lever says why.
    let all = every_rows(&input, Some("dock"), "", EveryChips::default());
    let from = |key: &str| {
        all.rows()
            .find(|r| r.row.key == key)
            .map(|r| r.from.clone())
    };
    assert_eq!(
        from("dock.background.blur-radius").as_deref(),
        Some("Needs Blur or Glass")
    );
    assert_eq!(
        from("dock.items.border.color").as_deref(),
        Some("Border width is 0")
    );
    assert!(all.rows().any(|r| r.from == "Unused"), "an orphan");
    assert!(all.rows().count() > 40, "every key of the Dock");
    // The filter has no syntax; nothing found says so.
    let filtered = every_rows(&input, Some("dock"), "tray SPACING", EveryChips::default());
    assert_eq!(
        filtered
            .rows()
            .map(|r| r.row.key.as_str())
            .collect::<Vec<_>>(),
        ["dock.modules.tray.gap"]
    );
    let none = every_rows(&input, Some("dock"), "zzzz", EveryChips::default());
    assert_eq!(none.empty, Some("Nothing matches."));
    assert!(none.items.is_empty());
}

#[test]
fn every_value_is_bounded_by_the_selection() {
    let model = model(false, "daylight-copy");
    let input = model.look_input();
    let dock = every_rows(&input, Some("dock"), "", EveryChips::default());
    let whole = every_rows(&input, None, "", EveryChips::default());
    assert!(whole.rows().count() > dock.rows().count() * 2);
    assert!(dock.rows().all(|r| r.row.key.starts_with("dock.")));
    assert_eq!(whole.title, "Theme · every key, with its source");
}

// ---------------------------------------------------------------------------------------------
// Move to … and the Why of a narrower level
// ---------------------------------------------------------------------------------------------

#[test]
fn a_value_written_at_an_object_can_move_to_the_shared_background_in_one_step() {
    let mut model = model(false, "daylight-copy");
    write(
        &mut model,
        &[
            ("surfaces.common.background.grain.opacity", "0"),
            ("dock.background.grain.opacity", "0.82"),
        ],
    );
    let input = model.look_input();
    let why = why_of(&input, "dock.background.grain.opacity").expect("a why");
    let labels: Vec<String> = why.actions.iter().map(WhyAction::label).collect();
    assert_eq!(
        labels,
        [
            "Use the value of Shared background",
            "Move to Shared background"
        ]
    );
    assert_eq!(
        why.keeps,
        ["Popups keep their own grain opacity (0 %) · Daylight copy"],
        "what a move leaves out is said"
    );
    let moved = apply_why_action(&input, "dock.background.grain.opacity", &why.actions[1])
        .expect("it moves");
    assert_eq!(
        moved
            .get("shell.background.grain.opacity")
            .map(String::as_str),
        Some("0.82")
    );
    assert!(!moved.contains_key("dock.background.grain.opacity"));
    assert_eq!(moved.len(), model.theme().values().len(), "one in, one out");
}

#[test]
fn a_value_nobody_wrote_has_nothing_to_move() {
    let model = model(false, "daylight-copy");
    let why = why_of(&model.look_input(), "bar.background.grain.opacity").unwrap();
    assert!(why.actions.is_empty() && why.keeps.is_empty());
}

#[test]
fn the_why_of_a_flyout_that_keeps_its_own_value_follows_or_moves_to_all_popups() {
    let mut model = model(false, "daylight-copy");
    let own = "surfaces.flyout.background.grain.opacity";
    write(
        &mut model,
        &[
            ("surfaces.common.background.grain.opacity", "0"),
            (own, "0.5"),
        ],
    );
    let input = model.look_input();
    let why = why_of(&input, own).expect("a why");
    assert_eq!(
        why.answer,
        "Flyout has its own glass grain, so it doesn't follow All popups."
    );
    let labels: Vec<String> = why.actions.iter().map(WhyAction::label).collect();
    assert_eq!(
        labels,
        ["Use the value of All popups", "Move to All popups"]
    );
    // Follow: the Flyout's key is gone.
    let followed = apply_why_action(&input, own, &why.actions[0]).expect("a write");
    assert!(!followed.contains_key(own));
    // Move: written at the parent, removed from the Flyout, nothing else touched.
    let moved = apply_why_action(&input, own, &why.actions[1]).expect("it moves");
    assert_eq!(
        moved
            .get("surfaces.common.background.grain.opacity")
            .map(String::as_str),
        Some("0.5")
    );
    assert!(!moved.contains_key(own));
    assert_eq!(
        moved.len(),
        model.theme().values().len() - 1,
        "the Flyout's key is out; the parent's was already written"
    );
}

#[test]
fn the_why_of_a_variation_names_its_parent_and_a_plural_level_in_the_plural() {
    let mut model = model(false, "daylight-copy");
    let own = "dock.modules.separator.width";
    write(&mut model, &[(own, "3px")]);
    let input = model.look_input();
    let why = why_of(&input, own).expect("a why");
    assert_eq!(
        why.answer,
        "Docks have their own width, so they don't follow Every Separator."
    );
    let labels: Vec<String> = why.actions.iter().map(WhyAction::label).collect();
    assert_eq!(
        labels,
        [
            "Use the value of Every Separator",
            "Move to Every Separator"
        ]
    );
    let moved = apply_why_action(&input, own, &why.actions[1]).expect("it moves");
    assert_eq!(
        moved.get("modules.separator.width").map(String::as_str),
        Some("3px")
    );
    assert!(!moved.contains_key(own));
}

#[test]
fn glass_unfolded_lists_the_simple_settings_of_the_shared_background() {
    use loof_settings_model::theme_editor::look::glass_rows;
    let model = model(false, "daylight-copy");
    let rows = glass_rows(&model.look_input());
    let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    // The veil of Thin, which the Daylight copy uses, is a simple setting of the background.
    assert!(ids.contains(&"shell.background.veil.color"), "{ids:?}");
    assert!(ids.contains(&"shell.background.color"), "{ids:?}");
    assert!(
        ids.iter().all(|id| id.starts_with("shell.background.")
            && !id.starts_with("shell.background.custom-glass.")
            && !id.starts_with("shell.background.grain.")),
        "the settings of a group are under its head: {ids:?}"
    );
    assert!(
        !ids.contains(&"shell.background.material"),
        "the material is the decision's own control"
    );
    // Writing one of them says who it reaches, from the registry.
    let input = model.look_input();
    let mut log = GestureLog::new();
    let sentence = log.sentence(Sentence::Affects(
        loof_settings_model::theme_editor::look::affected_places(
            input.registry(),
            "shell.background.grain.opacity",
        ),
    ));
    assert_eq!(sentence, "Affects the Bar, the Dock and popups · Undo");
}

/// Under Custom Glass, Material unfolds `Lens`, `Grain`, then `Neon contours` and `Chromatic
/// motion` with their switch; a stage's settings show once its switch is on. Another material has no
/// stage of Custom Glass.
#[test]
fn custom_glass_groups_its_settings_and_its_stages_have_a_switch() {
    use loof_settings_model::theme_editor::look::{GlassGroup, glass_groups, glass_rows};
    let ids = |rows: &[loof_settings_model::theme_editor::look::RowModel]| -> Vec<String> {
        rows.iter().map(|row| row.id.clone()).collect()
    };
    let titles = |groups: &[GlassGroup]| -> Vec<&str> {
        groups.iter().map(|group| group.title).collect::<Vec<_>>()
    };
    let mut model = model(false, "daylight-copy");
    write(&mut model, &[("shell.background.material", "custom-glass")]);
    let groups = glass_groups(&model.look_input());
    assert_eq!(
        titles(&groups),
        ["Lens", "Grain", "Neon contours", "Chromatic motion"]
    );
    let refraction = &groups[0];
    assert!(refraction.switch.is_none() && refraction.is_on());
    // Refraction, the thirteen settings of the shader pass, how deep the content sits in
    // the Glass and its thickness.
    assert_eq!(refraction.rows.len(), 17, "{:?}", ids(&refraction.rows));
    let neon = &groups[2];
    assert_eq!(
        neon.switch.as_ref().map(|row| row.id.as_str()),
        Some("shell.neon.enabled")
    );
    assert!(
        !neon.is_on() && neon.rows.is_empty(),
        "off: the switch only"
    );
    // The plain lines keep only what no group holds: three lines, not thirteen.
    let plain = ids(&glass_rows(&model.look_input()));
    assert!(plain.len() <= 4, "{plain:?}");

    write(&mut model, &[("shell.neon.enabled", "1")]);
    let groups = glass_groups(&model.look_input());
    let neon = groups
        .iter()
        .find(|group| group.node == "shell.neon")
        .expect("Neon contours");
    assert!(neon.is_on());
    assert_eq!(
        ids(&neon.rows),
        [
            "shell.neon.intensity",
            "shell.neon.sensitivity",
            "shell.neon.softness",
            "shell.neon.separation",
            "shell.neon.primary",
            "shell.neon.secondary",
        ]
    );
    let motion = groups
        .iter()
        .find(|group| group.node == "shell.chromatic-motion")
        .expect("Chromatic motion");
    assert!(!motion.is_on() && motion.rows.is_empty());

    write(&mut model, &[("shell.background.material", "acrylic")]);
    let groups = glass_groups(&model.look_input());
    assert_eq!(titles(&groups), ["Grain"]);
}
