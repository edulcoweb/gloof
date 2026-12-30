//! The gestures of Home on its map: the edge a carried object aims at, the edges it is
//! refused, what a drop writes, the guard of the last object that can be seen, and `Undo`.

use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects;
use loof_settings_model::options::EdgeAim;
use loof_settings_model::overview::{Edge, MonitorInfo};
use loof_settings_model::state::{InstanceUndo, Placed};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

const BAR: ObjectKind = ObjectKind::StatusBar;
const DOCK: ObjectKind = ObjectKind::Dock;

fn registry_json() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("readable fixture"))
        .expect("fixture JSON")
}

/// The objects of the mockup: a Status bar and a Dock on the primary screen, a Dock in standby, a
/// Status bar on the side screen and a Dock on a television that is unplugged.
fn config() -> Value {
    json!({
        "version": 9,
        "defaults": { "bar": { "thickness": 44 }, "dock": { "thickness": 60 } },
        "surface": [
            { "type": "bar", "name": "top", "edge": "top" },
            { "type": "dock", "name": "main-dock", "edge": "bottom" },
            { "type": "dock", "name": "side-dock", "edge": "left", "enabled": false },
            { "type": "bar", "name": "side-bar", "edge": "top", "monitor": "edid-side" },
            { "type": "dock", "name": "tv-dock", "edge": "bottom", "monitor": "edid-tv" }
        ]
    })
}

fn model_of(config: Value) -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:config".to_owned(),
            config,
            registry: registry_json(),
            appearance: json!({ "available": false }),
            effects: json!({ "available": false }),
        })
        .expect("valid snapshot");
    model
}

fn model() -> SettingsModel {
    model_of(config())
}

/// The screens of `offline.rs`: a primary 2560 x 1440 and a side 1920 x 1080 on its right.
fn screens() -> Vec<MonitorInfo> {
    MonitorInfo::from_snapshot(&json!([
        { "target": "edid-primary", "label": "Primary display", "primary": true,
          "bounds": { "x": 0, "y": 0, "width": 2560, "height": 1440 } },
        { "target": "edid-side", "label": "Side display", "primary": false,
          "bounds": { "x": 2560, "y": 360, "width": 1920, "height": 1080 } }
    ]))
}

/// A point of screen `index` of the map, at `(fx, fy)` of its rectangle.
fn point(model: &SettingsModel, index: usize, (fx, fy): (f32, f32)) -> (f32, f32) {
    let rect = model.screen_map(&screens()).monitors[index].rect;
    (rect.x + fx * rect.width, rect.y + fy * rect.height)
}

fn surface(model: &SettingsModel, kind: ObjectKind, name: &str) -> Value {
    objects::find_instance(model.config().draft(), kind, name)
        .cloned()
        .expect("the instance")
}

#[test]
fn over_a_screen_the_nearest_edge_its_type_takes_is_aimed_at() {
    let model = model();
    let map = model.screen_map(&screens());
    let aim = |index, at, kind| map.aim_at(point(&model, index, at), kind);
    assert_eq!(aim(0, (0.5, 0.86), DOCK), Some((0, Edge::Bottom)));
    assert_eq!(aim(0, (0.5, 0.1), DOCK), Some((0, Edge::Top)));
    assert_eq!(aim(1, (0.9, 0.55), DOCK), Some((1, Edge::Right)));
    assert_eq!(aim(1, (0.05, 0.5), DOCK), Some((1, Edge::Left)));
    // A Status bar's edges are the top and the bottom: near the left, it takes the nearer of the two.
    assert_eq!(aim(1, (0.05, 0.6), BAR), Some((1, Edge::Bottom)));
    assert_eq!(aim(1, (0.05, 0.3), BAR), Some((1, Edge::Top)));
    // Off every screen (under the side screen, which starts lower), nothing is aimed at.
    let side = map.monitors[1].rect;
    assert_eq!(map.aim_at((side.x + side.width / 2., 0.1), DOCK), None);
    assert_eq!(map.aim_at((-0.1, 0.5), DOCK), None);
}

#[test]
fn an_edge_held_by_another_object_is_refused_and_its_own_is_not() {
    let model = model();
    let places = model.edge_places(DOCK, &screens());
    let place = |monitor: &str, edge: Edge| {
        places
            .iter()
            .find(|place| place.monitor == monitor && place.edge == edge)
            .expect("the place")
    };
    // `main-dock` holds the bottom of the primary screen: refused to `side-dock`, its own to itself.
    let bottom = place("primary", Edge::Bottom);
    assert_eq!(bottom.taken_by, ["main-dock"]);
    assert_eq!(bottom.label, "Screen 1 \u{b7} Bottom");
    assert_eq!(bottom.aim_for("side-dock"), EdgeAim::Taken);
    assert_eq!(bottom.aim_for("main-dock"), EdgeAim::Own);
    // The top of the side screen is `side-bar`'s, which shares it with a Dock; its bottom is
    // free.
    assert_eq!(
        place("edid-side", Edge::Top).aim_for("side-dock"),
        EdgeAim::Free
    );
    assert_eq!(
        place("edid-side", Edge::Bottom).aim_for("side-dock"),
        EdgeAim::Free
    );
    // An object in standby holds no edge, and neither does one whose screen is missing: the
    // television's Dock would fall back on the primary screen, where it has no window.
    assert!(
        places
            .iter()
            .all(|place| !place.taken_by.iter().any(|name| name == "side-dock"))
    );
    assert!(
        places
            .iter()
            .all(|place| !place.taken_by.iter().any(|name| name == "tv-dock"))
    );
}

#[test]
fn a_drop_brings_an_object_back_and_writes_only_what_changes() {
    let mut model = model();
    let placed = model.place_instance(DOCK, "side-dock", &screens(), "edid-side", Edge::Bottom);
    assert_eq!(placed, Some(Placed::Back));
    assert_eq!(
        surface(&model, DOCK, "side-dock"),
        json!({ "type": "dock", "name": "side-dock", "edge": "bottom", "monitor": "edid-side" }),
        "`enabled` is gone, the screen and the edge are the ones aimed at"
    );
    assert!(model.instance_changed("side-dock"));
    // Let go where it now is: nothing to write.
    assert_eq!(
        model.place_instance(DOCK, "side-dock", &screens(), "edid-side", Edge::Bottom),
        None
    );
}

#[test]
fn a_drop_on_the_primary_screen_writes_primary_and_keeps_an_edge_that_does_not_change() {
    let mut model = model();
    // Back on its own edge of its own screen: only `enabled` goes.
    let placed = model.place_instance(DOCK, "side-dock", &screens(), "primary", Edge::Left);
    assert_eq!(placed, Some(Placed::Back));
    assert_eq!(
        surface(&model, DOCK, "side-dock"),
        json!({ "type": "dock", "name": "side-dock", "edge": "left" })
    );
    // The television's Dock is not in standby: it is moved, `monitor` and `edge` written, `primary`
    // for the primary screen as Place writes it.
    let placed = model.place_instance(DOCK, "tv-dock", &screens(), "primary", Edge::Right);
    assert_eq!(placed, Some(Placed::Moved));
    assert_eq!(
        surface(&model, DOCK, "tv-dock"),
        json!({ "type": "dock", "name": "tv-dock", "edge": "right", "monitor": "primary" })
    );
    // A Dock moved to another edge of its screen keeps its `monitor` as it is (none, here).
    let placed = model.place_instance(DOCK, "main-dock", &screens(), "primary", Edge::Top);
    assert_eq!(placed, Some(Placed::Moved));
    assert_eq!(
        surface(&model, DOCK, "main-dock"),
        json!({ "type": "dock", "name": "main-dock", "edge": "top" })
    );
    assert_eq!(
        model.place_instance(DOCK, "ghost", &screens(), "primary", Edge::Top),
        None
    );
}

#[test]
fn an_object_without_its_screen_does_not_keep_the_last_one_on_the_desktop() {
    // `top` and the television's Dock: the Dock has no window while its screen is missing.
    let mut model = model_of(json!({
        "version": 9,
        "surface": [
            { "type": "bar", "name": "top", "edge": "top" },
            { "type": "dock", "name": "tv-dock", "monitor": "edid-tv" }
        ]
    }));
    assert_eq!(model.unseen_instances(&screens()), ["tv-dock"]);
    assert!(!model.can_put_in_standby(BAR, "top", &screens()));
    assert!(!model.can_delete_this_instance(BAR, "top", &screens()));
    assert!(!model.set_instance_standby(BAR, "top", true, &screens()));
    assert!(!model.delete_instance(BAR, "top", &screens()));
    // The screens not known, nothing says the television is missing.
    assert!(model.unseen_instances(&[]).is_empty());
    assert!(model.can_put_in_standby(BAR, "top", &[]));
    // The Dock may go: `top` stays in sight.
    assert!(model.can_put_in_standby(DOCK, "tv-dock", &screens()));
    assert!(model.delete_instance(DOCK, "tv-dock", &screens()));
}

#[test]
fn undo_gives_back_the_draft_of_before_the_gesture_unless_it_changed_since() {
    let mut model = model();
    let before = model.config().draft().clone();
    assert!(model.set_instance_standby(DOCK, "main-dock", true, &screens()));
    let after = model.config().draft().clone();
    assert!(model.undo_instance_gesture(&before, &after, &InstanceUndo::Draft));
    assert_eq!(model.config().draft(), &before);

    // A removal comes back where it was.
    let copy = model.duplicate_instance(DOCK, "main-dock").expect("a copy");
    let duplicated = model.config().draft().clone();
    assert!(model.undo_instance_gesture(&before, &duplicated, &InstanceUndo::Duplicated(copy)));
    assert_eq!(model.config().draft(), &before);
    assert!(model.delete_instance(DOCK, "main-dock", &screens()));
    let removed = model.config().draft().clone();
    assert!(model.undo_instance_gesture(
        &before,
        &removed,
        &InstanceUndo::Deleted("main-dock".to_owned())
    ));
    assert_eq!(model.config().draft(), &before);

    // Something else changed the draft since: nothing is taken back.
    assert!(model.set_instance_standby(DOCK, "main-dock", true, &screens()));
    let stale = model.config().draft().clone();
    assert!(model.set_instance_standby(DOCK, "main-dock", false, &screens()));
    assert!(!model.undo_instance_gesture(&before, &stale, &InstanceUndo::Draft));
    assert_eq!(model.config().draft(), &before, "the later gesture stays");
}
