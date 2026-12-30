use serde_json::{Value, json};

use super::*;
use crate::Snapshot;

const RESPONSE: &str = "gloof-dock-app-response";
const LIQUID: &str = "gloof-liquid";
const COPY: &str = "my-response";

fn response(id: &str) -> Value {
    json!({
        "id": id, "name": "Dock app response", "version": "1.3.0",
        "targets": ["dock"], "zones": ["dock.icon.unpin"],
        "parameters": {
            "unpin": { "kind": "choice", "default": "poof", "values": ["fade", "poof", "burn"] },
            "particles": { "kind": "number", "default": 7.0, "min": 3.0, "max": 14.0, "step": 1.0 },
            "ghost_level": { "kind": "number", "default": 0.3, "min": 0.0, "max": 1.0, "step": 0.1 }
        },
        "protected": id == RESPONSE, "deletable": id != RESPONSE
    })
}

fn liquid() -> Value {
    json!({
        "id": LIQUID, "name": "Liquid", "version": "1.0.0",
        "targets": ["dock", "bar", "surfaces"], "zones": ["dock.liquid"],
        "parameters": {
            "amount": { "kind": "number", "default": 1.0, "min": 0.0, "max": 2.0, "step": 0.05 }
        },
        "protected": true, "deletable": false
    })
}

fn model() -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: json!({ "surface": [
                { "type": "dock", "name": "dock-bottom", "edge": "bottom", "start": [],
                  "center": ["applications"], "end": [] },
                { "type": "dock", "name": "dock-right", "edge": "right", "start": [],
                  "center": ["applications"], "end": [] }
            ] }),
            registry: loof_registry::Registry.to_json(),
            appearance: json!({
                "available": true, "revision": "r", "values": {},
                "library": {
                    "active_theme": "daylight", "active_layers": [], "layer_targets": {},
                    "themes": [{ "id": "daylight", "name": "Daylight", "kind": "base",
                                 "values": { "effects.dock-app-response.particles": "9" } }],
                    "stack": [], "composed_values": {}
                }
            }),
            effects: json!({
                "available": true, "revision": "r",
                "effects": [response(RESPONSE), response(COPY), liquid()],
                "assignments": [],
                "surfaces": [{ "id": "dock-bottom", "kind": "dock" },
                             { "id": "dock-right", "kind": "dock" }]
            }),
        })
        .expect("the snapshot");
    model.open_document("daylight").expect("the document");
    model
}

fn effect(model: &SettingsModel, id: &str) -> EffectInfo {
    model.effects_catalog().effect(id).unwrap().clone()
}

fn theme(model: &SettingsModel, key: &str) -> Option<String> {
    model.theme().values().get(key).cloned()
}

#[test]
fn the_page_reads_an_effect_of_the_theme_from_the_theme() {
    let model = model();
    assert_eq!(
        model.theme_effect_node(RESPONSE).as_deref(),
        Some("dock-app-response")
    );
    assert_eq!(model.theme_effect_node(COPY), None);
    let assignment = model.effect_assignment(&effect(&model, RESPONSE));
    assert!(assignment.enabled);
    assert_eq!(assignment.parameters["particles"], json!(9.0));
    assert!(
        !assignment.parameters.contains_key("unpin"),
        "the Theme says nothing of it"
    );
    assert_eq!(assignment.scope, Scope::AllDocks);
}

#[test]
fn a_common_setting_goes_to_the_theme_and_its_default_leaves_it() {
    let mut model = model();
    assert!(
        model
            .edit_effect()
            .set_parameter(RESPONSE, None, "unpin", json!("burn"))
    );
    assert_eq!(
        theme(&model, "effects.dock-app-response.unpin").as_deref(),
        Some("burn")
    );
    assert!(
        model.effects().assignments().is_empty(),
        "nothing in the Effects draft"
    );
    let default = model
        .registry()
        .param("effects.dock-app-response.unpin")
        .unwrap()
        .default
        .clone();
    model
        .edit_effect()
        .set_parameter(RESPONSE, None, "unpin", json!(default));
    assert_eq!(
        theme(&model, "effects.dock-app-response.unpin"),
        None,
        "sparse"
    );
    // Undo brings the saved value back.
    model
        .edit_effect()
        .set_parameter(RESPONSE, None, "particles", json!(12.0));
    assert_eq!(
        theme(&model, "effects.dock-app-response.particles").as_deref(),
        Some("12")
    );
    model
        .edit_effect()
        .undo_parameter(RESPONSE, None, "particles");
    assert_eq!(
        theme(&model, "effects.dock-app-response.particles").as_deref(),
        Some("9")
    );
}

#[test]
fn switched_off_it_stays_off_in_the_theme() {
    let mut model = model();
    model.edit_effect().set_effect_enabled(RESPONSE, false);
    assert_eq!(
        theme(&model, "effects.dock-app-response.enabled").as_deref(),
        Some("0")
    );
    assert!(!model.effect_assignment(&effect(&model, RESPONSE)).enabled);
    model.edit_effect().set_effect_enabled(RESPONSE, true);
    assert_eq!(theme(&model, "effects.dock-app-response.enabled"), None);
}

#[test]
fn what_an_instance_keeps_goes_to_its_layer() {
    let mut model = model();
    let mut edit = model.edit_effect();
    edit.set_override(RESPONSE, "dock-right", true);
    edit.set_override_enabled(RESPONSE, "dock-right", Some(false));
    edit.set_parameter(RESPONSE, Some("dock-right"), "particles", json!(4.0));
    let layer = model
        .layer_alone("dock-right")
        .expect("a layer for the Dock");
    let values = model.layer_values(&layer);
    assert_eq!(values["effects.dock-app-response.enabled"], "0");
    assert_eq!(values["effects.dock-app-response.particles"], "4");
    assert_eq!(
        theme(&model, "effects.dock-app-response.enabled"),
        None,
        "the Theme keeps it on"
    );
    let assignment = model.effect_assignment(&effect(&model, RESPONSE));
    let own = &assignment.overrides["dock-right"];
    assert_eq!(own.enabled, Some(false));
    assert_eq!(own.parameters["particles"], json!(4.0));
    // `Reset to all docks` empties it.
    model
        .edit_effect()
        .set_override(RESPONSE, "dock-right", false);
    assert!(
        !model
            .layer_values(&layer)
            .keys()
            .any(|key| key.starts_with("effects.")),
        "{:?}",
        model.layer_values(&layer)
    );
}

#[test]
fn the_popups_and_the_docks_of_liquid_are_switches_of_the_theme() {
    let mut model = model();
    model
        .edit_effect()
        .set_scope_presentation(LIQUID, PresentationKind::Panel, true);
    assert_eq!(theme(&model, "effects.liquid.panel").as_deref(), Some("1"));
    assert!(
        model
            .effect_assignment(&effect(&model, LIQUID))
            .popup_kinds()
            .contains(&PresentationKind::Panel)
    );
    model.edit_effect().set_kind_on(LIQUID, Target::Dock, false);
    assert_eq!(theme(&model, "effects.liquid.dock").as_deref(), Some("0"));
    model.edit_effect().set_kind_on(LIQUID, Target::Dock, true);
    assert_eq!(theme(&model, "effects.liquid.dock"), None);
}

#[test]
fn an_effect_the_theme_does_not_carry_stays_in_the_effects_draft() {
    let mut model = model();
    model.edit_effect().set_effect_enabled(COPY, true);
    assert!(model.effects().assignment(COPY).unwrap().enabled);
    assert!(
        !model
            .theme()
            .values()
            .keys()
            .any(|key| key.contains("my-response"))
    );
}

#[test]
fn reset_forgets_what_the_theme_says_of_the_effect() {
    let mut model = model();
    model.edit_effect().set_effect_enabled(RESPONSE, false);
    assert!(model.edit_effect().reset_effect(RESPONSE));
    assert!(
        !model
            .theme()
            .values()
            .keys()
            .any(|key| key.starts_with("effects.dock-app-response."))
    );
}

#[test]
fn the_line_of_an_instance_turns_the_effect_off_in_its_layer() {
    let mut model = model();
    // The page of the Dock reads the Theme: the Effect follows it there.
    let here = |model: &SettingsModel| {
        crate::objects::instance_effects(
            &model.effects_view(false),
            &model.effects_view(true),
            ObjectKind::Dock,
            "dock-right",
        )
        .into_iter()
        .find(|effect| effect.id == RESPONSE)
        .map(|effect| effect.state)
    };
    assert_eq!(here(&model), Some(crate::objects::EffectHere::Follows));
    assert_eq!(model.effect_line_mark(RESPONSE, Some("dock-right")), None);
    assert!(model.edit_effect().set_instance_effect(
        RESPONSE,
        ObjectKind::Dock,
        "dock-right",
        false
    ));
    let layer = model.layer_alone("dock-right").expect("its layer");
    assert_eq!(
        model.layer_values(&layer)["effects.dock-app-response.enabled"],
        "0"
    );
    assert_eq!(here(&model), Some(crate::objects::EffectHere::OffHere));
    // Its line wears the dot; the line of all the Docks, the ring.
    assert_eq!(
        model.effect_line_mark(RESPONSE, Some("dock-right")),
        Some(true)
    );
    assert_eq!(model.effect_line_mark(RESPONSE, Some("dock-bottom")), None);
    assert_eq!(model.effect_line_mark(RESPONSE, None), Some(false));
    assert_eq!(model.effect_own_instances(RESPONSE), ["dock-right"]);
    // Following again empties the layer of it.
    assert!(model.edit_effect().set_instance_effect(
        RESPONSE,
        ObjectKind::Dock,
        "dock-right",
        true
    ));
    assert!(
        !model
            .layer_values(&layer)
            .keys()
            .any(|key| key.starts_with("effects."))
    );
    assert_eq!(model.effect_line_mark(RESPONSE, None), None);
}

/// An Effect the Theme keeps off is turned on for one Dock, in its layer.
#[test]
fn the_line_of_an_instance_turns_on_an_effect_the_theme_keeps_off() {
    let mut model = model();
    model.edit_effect().set_effect_enabled(RESPONSE, false);
    let here = |model: &SettingsModel, dock: &str| {
        crate::objects::instance_effects(
            &model.effects_view(false),
            &model.effects_view(true),
            ObjectKind::Dock,
            dock,
        )
        .into_iter()
        .find(|effect| effect.id == RESPONSE)
        .map(|effect| effect.state)
    };
    assert_eq!(
        here(&model, "dock-right"),
        Some(crate::objects::EffectHere::OffEverywhere)
    );
    assert!(model.edit_effect().set_instance_effect(
        RESPONSE,
        ObjectKind::Dock,
        "dock-right",
        true
    ));
    let layer = model.layer_alone("dock-right").expect("its layer");
    assert_eq!(
        model.layer_values(&layer)["effects.dock-app-response.enabled"],
        "1"
    );
    assert_eq!(
        here(&model, "dock-right"),
        Some(crate::objects::EffectHere::OnHere)
    );
    assert_eq!(
        here(&model, "dock-bottom"),
        Some(crate::objects::EffectHere::OffEverywhere)
    );
}

#[test]
fn the_lines_of_a_page_read_the_effects_of_the_theme() {
    let model = model();
    let assignments = model.effect_assignments();
    let response = assignments
        .iter()
        .find(|assignment| assignment.effect == RESPONSE)
        .expect("the Theme's view");
    assert_eq!(response.parameters["particles"], json!(9.0));
    assert!(
        assignments
            .iter()
            .all(|assignment| assignment.effect != COPY),
        "a copy with no assignment has none"
    );
}

#[test]
fn what_an_old_setup_brought_moves_into_the_theme_at_keep() {
    let mut model = model();
    let mut setup = Assignment::new_inactive(&effect(&model, RESPONSE), &[]);
    setup.enabled = true;
    setup.scope = Scope::AllDocks;
    setup.parameters.insert("particles".to_owned(), json!(5.0));
    let setup = setup.to_value();
    model.effects_mut().edit(|content| {
        content.assignments.push(setup.clone());
    });
    assert_eq!(model.move_setup_effects_into_theme(), 1);
    assert!(
        model.effects().assignment(RESPONSE).is_none(),
        "out of the draft"
    );
    assert_eq!(
        theme(&model, "effects.dock-app-response.particles").as_deref(),
        Some("5")
    );
    assert_eq!(model.move_setup_effects_into_theme(), 0, "once");
}

/// An old Setup tried on writes its settings for an Effect the Theme carries into the Effects
/// draft; `Keep` moves them into the Theme, where the page of the Effect then reads them.
#[test]
fn an_old_setup_tried_on_then_kept_writes_its_effect_into_the_theme() {
    let mut model = model();
    let setup: loof_ipc::setup::SetupAnalysis = serde_json::from_value(json!({
        "manifest": {
            "format": 1, "id": "old", "name": "Old", "version": "1.0.0",
            "effects": [
                { "id": RESPONSE, "enabled": true, "scope": { "kind": "all_docks" },
                  "params": { "particles": 5.0 } }
            ]
        },
        "screens": [],
        "compatibility": { "config_version": 12, "current_config_version": 12, "gloof_ok": true }
    }))
    .expect("an analysis");
    assert!(!model.has_setup_effects_for_theme());
    model.try_on_setup(&setup);
    assert!(model.trying_on().is_some(), "trying on");
    assert!(
        model.has_setup_effects_for_theme(),
        "the Try on wrote the Effects draft"
    );
    // Keep.
    assert_eq!(model.move_setup_effects_into_theme(), 1);
    assert!(!model.has_setup_effects_for_theme());
    assert_eq!(
        theme(&model, "effects.dock-app-response.particles").as_deref(),
        Some("5")
    );
    assert_eq!(
        model
            .effect_assignment(&effect(&model, RESPONSE))
            .parameters["particles"],
        json!(5.0),
        "the page reads the kept value from the Theme"
    );
}

/// The line of an Effect on the page of an object is a row like the others: its window says the
/// instance that keeps settings of its own, with the way back.
#[test]
fn the_window_of_an_effect_line_says_who_keeps_settings_of_their_own() {
    use crate::inherit_mark::{Holder, MarkAct};
    use crate::nav::ObjectKind;
    use crate::row_window::{BlockAct, EffectLineParts, RowState, effect_line_window};
    let parts = |own: Option<(&str, &str)>, keepers: Vec<Holder>| EffectLineParts {
        name: "Liquid".to_owned(),
        crumb: "main-dock \u{203a} Effects".to_owned(),
        description: Some("A liquid feel.".to_owned()),
        own: own.map(|(me, level)| (me.to_owned(), level.to_owned())),
        keepers,
        popup_own: None,
        popup_keepers: Vec::new(),
    };
    let plain = effect_line_window(parts(None, Vec::new()));
    assert_eq!(plain.sign(), None);
    assert!(plain.blocks.is_empty());

    let own = effect_line_window(parts(Some(("main-dock", "all docks")), Vec::new()));
    assert_eq!(own.sign(), Some(RowState::Own));
    let block = &own.blocks[0];
    assert_eq!(
        block.says.plain(),
        "main-dock has its own settings for this Effect."
    );
    assert_eq!(block.actions[0].label.plain(), "Use the value of all docks");
    assert_eq!(block.actions[0].act, BlockAct::Mark(MarkAct::UseParent));

    let holder = Holder {
        kind: ObjectKind::Dock,
        name: "side-dock".to_owned(),
    };
    let kept = effect_line_window(parts(None, vec![holder.clone()]));
    assert_eq!(kept.sign(), Some(RowState::Kept));
    let labels: Vec<String> = kept.blocks[0]
        .actions
        .iter()
        .map(|action| action.label.plain())
        .collect();
    assert_eq!(
        labels,
        ["Make side-dock use these settings", "Open in side-dock"]
    );
    assert_eq!(
        kept.blocks[0].actions[1].act,
        BlockAct::Mark(MarkAct::OpenIn(holder))
    );
}

#[test]
fn an_effect_of_a_module_fits_only_an_object_where_the_module_is_placed() {
    use crate::carve::Object;
    use crate::nav::ObjectKind;
    let mut model = model();
    let mut drag = effect(&model, LIQUID);
    drag.zones = vec!["module.systray.drag".to_owned()];
    let low = Object::instance(ObjectKind::Dock, "dock-bottom");
    assert!(!model.effect_fits(&drag, &low), "no systray on that dock");
    assert!(model.effect_fits(&effect(&model, LIQUID), &low));
    model.config_mut().edit(|config| {
        config["surface"][0]["end"] = json!(["systray"]);
    });
    assert!(model.effect_fits(&drag, &low), "the systray is placed");
    assert!(
        !model.effect_fits(&drag, &Object::instance(ObjectKind::Dock, "dock-right")),
        "the other dock still has none"
    );
}

#[test]
fn a_switch_on_a_popup_turns_the_effect_on_or_off_there_alone() {
    let mut model = model();
    let kinds = |model: &SettingsModel| {
        let assignment = model.effect_assignment(&effect(model, LIQUID));
        PresentationKind::ALL
            .into_iter()
            .filter(|kind| assignment.applies_to_presentation(*kind))
            .collect::<Vec<_>>()
    };
    model.edit_effect().set_effect_enabled(LIQUID, true);
    model
        .edit_effect()
        .switch_here(LIQUID, SwitchPlace::Popups(None), true);
    assert_eq!(kinds(&model), PresentationKind::ALL.to_vec());
    // Off on the Flyouts: the Panels, the Overlays and the Docks keep it.
    model.edit_effect().switch_here(
        LIQUID,
        SwitchPlace::Popups(Some(PresentationKind::Flyout)),
        false,
    );
    assert_eq!(
        kinds(&model),
        vec![PresentationKind::Panel, PresentationKind::Overlay]
    );
    assert!(model.effect_assignment(&effect(&model, LIQUID)).enabled);
    assert_eq!(theme(&model, "effects.liquid.dock"), None);
    // Off on every popup: still on for the Docks.
    model
        .edit_effect()
        .switch_here(LIQUID, SwitchPlace::Popups(None), false);
    assert!(kinds(&model).is_empty());
    assert!(model.effect_assignment(&effect(&model, LIQUID)).enabled);
    // An Effect switched off comes on where it is turned on, alone.
    model.edit_effect().set_effect_enabled(LIQUID, false);
    model.edit_effect().switch_here(
        LIQUID,
        SwitchPlace::Popups(Some(PresentationKind::Panel)),
        true,
    );
    assert_eq!(kinds(&model), vec![PresentationKind::Panel]);
    assert_eq!(theme(&model, "effects.liquid.dock").as_deref(), Some("0"));
}

#[test]
fn a_kind_of_popup_set_apart_shows_on_the_line_of_all_the_popups_and_on_its_own() {
    use crate::carve::{Object, Selection};
    use crate::inherit_mark::MarkAct;
    use crate::row_window::{BlockAct, RowState};
    let mut model = model();
    model.edit_effect().set_effect_enabled(LIQUID, true);
    model
        .edit_effect()
        .switch_here(LIQUID, SwitchPlace::Popups(None), true);
    let all = Selection::new(Object::Popups);
    let mut flyout = Selection::new(Object::Popups);
    flyout.descend_part("surfaces.flyout");
    assert_eq!(model.effect_line_window(LIQUID, &all).unwrap().sign(), None);
    model.edit_effect().switch_here(
        LIQUID,
        SwitchPlace::Popups(Some(PresentationKind::Flyout)),
        false,
    );
    let window = model.effect_line_window(LIQUID, &all).unwrap();
    assert_eq!(window.sign(), Some(RowState::Kept));
    assert_eq!(
        window.blocks[0].says.plain(),
        "Flyouts do not follow the other popups: this Effect is off there."
    );
    assert_eq!(
        window.blocks[0].actions[0].act,
        BlockAct::Mark(MarkAct::MakePopupUse(PresentationKind::Flyout))
    );
    let own = model.effect_line_window(LIQUID, &flyout).unwrap();
    assert_eq!(own.sign(), Some(RowState::Own));
    assert_eq!(
        own.blocks[0].actions[0].label.plain(),
        "Use the value of all popups"
    );
}

/// The settings of an Effect the Theme carries are rows of the Theme: every one the registry
/// declares, today's and any added later, wears its mark through
/// the generic ladder, with no line of code of its own: the dot on the Dock that keeps its own
/// value, the ring on all the Docks.
#[test]
fn every_setting_of_an_effect_the_registry_declares_wears_its_mark_with_no_code_of_its_own() {
    use crate::carve::{Object, Selection};
    use crate::nav::ObjectKind;
    use crate::options::Scope;
    use crate::row_window::RowState;
    use crate::theme_editor::look::build_row;

    let mut model = model();
    let prefix = "effects.dock-app-response.";
    let params: Vec<(String, String)> = model
        .registry()
        .params()
        .iter()
        .filter(|param| param.id.starts_with(prefix) && !param.derived)
        .map(|param| (param.id.clone(), param.default.clone()))
        .collect();
    assert!(params.len() > 5, "{params:?}");
    let host = Host::new(ObjectKind::Dock, "dock-right");
    let layer = model.start_layer(&host);
    model.edit_layer_values(&layer, |values| {
        for (key, default) in &params {
            values.insert(key.clone(), default.clone());
        }
    });
    let mut here = Selection::new(Object::instance(ObjectKind::Dock, "dock-right"));
    assert!(here.set_scope(Scope::Here));
    let all = Selection::new(Object::Type {
        kind: ObjectKind::Dock,
    });
    for (key, _) in &params {
        for (selection, sign) in [(&here, RowState::Own), (&all, RowState::Kept)] {
            let input = model.look_input_at(selection);
            let row = build_row(&input, key);
            drop(input);
            let row = row.unwrap_or_else(|| panic!("{key} is a row of the Theme"));
            assert_eq!(
                model.look_row_sign(selection, &row, std::slice::from_ref(key)),
                Some(sign),
                "{key} on {:?}",
                selection.object()
            );
        }
    }
}

/// A parameter of an Effect the Theme carries that the registry has no key for is not a setting:
/// nothing could write it or read it (`source_opacity`). A copy keeps all of its own.
#[test]
fn a_parameter_without_a_theme_key_is_not_offered() {
    let model = model();
    let names = |id: &str| -> Vec<String> {
        effect(&model, id)
            .params
            .iter()
            .map(|spec| spec.name.clone())
            .collect()
    };
    assert!(!names(RESPONSE).contains(&"ghost_level".to_owned()));
    assert!(names(RESPONSE).contains(&"particles".to_owned()));
    assert!(names(COPY).contains(&"ghost_level".to_owned()));
}
