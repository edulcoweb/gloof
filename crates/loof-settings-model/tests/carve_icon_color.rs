//! The line `Icon color` of the Look face: on `All modules` and on each module that
//! draws an icon in one ink, parent first, with `Auto` as its default. On the real registry, with no
//! window.

use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::engine::Values;
use loof_settings_model::theme_editor::look::{
    FunnelRow, FunnelView, ICON_COLOR_REST, MetaSource, RowMark, WINDOWS_KEEPS_ITS_BLUE, WhyAction,
    apply_why_action, icon_color_key, why_of, windows_keeps_its_blue,
};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::json;

const ALL: &str = "modules.common.icon-color";

fn model() -> SettingsModel {
    let appearance = json!({
        "available": true,
        "revision": "r",
        "values": {},
        "library": {
            "active_theme": "plain",
            "active_layers": [],
            "themes": [{ "id": "plain", "name": "Plain", "kind": "base", "values": {} }],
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
    model.open_document("plain").expect("the document");
    model
}

fn write(model: &mut SettingsModel, entries: &[(&str, &str)]) {
    let mut values: Values = model.theme().values().clone();
    for (id, value) in entries {
        values.insert((*id).to_owned(), (*value).to_owned());
    }
    model.theme_mut().set_values(values);
}

fn page(model: &SettingsModel, object: Object) -> FunnelView {
    model.funnel(&Selection::new(object))
}

fn icon_color(view: &FunnelView) -> &FunnelRow {
    view.rows
        .iter()
        .find(|row| row.row.id.ends_with(ICON_COLOR_REST))
        .expect("an Icon color line")
}

fn row_ids(view: &FunnelView) -> Vec<&str> {
    view.rows.iter().map(|row| row.row.id.as_str()).collect()
}

/// The configuration keys of the modules that draw an icon in one ink, and their registry segment.
const MODULES: [(&str, &str); 16] = [
    ("start", "start"),
    ("system_menu", "system-menu"),
    ("notifications", "notifications"),
    ("cpu", "cpu"),
    ("ram", "ram"),
    ("disk", "disk"),
    ("net", "net"),
    ("vol", "vol"),
    ("mic", "mic"),
    ("gpu", "gpu"),
    ("bluetooth", "bluetooth"),
    ("brightness", "brightness"),
    ("weather", "weather"),
    ("language", "language"),
    // Media's playback controls and Date & time's icon.
    ("media", "media"),
    ("datetime", "datetime"),
];

#[test]
fn all_modules_and_each_module_that_draws_an_icon_lists_icon_color_first() {
    let model = model();
    let all = page(&model, Object::AllModules);
    assert_eq!(row_ids(&all)[0], ALL, "{:?}", row_ids(&all));
    assert_eq!(all.rows[0].row.label, "Icon color");
    for (config, segment) in MODULES {
        let view = page(&model, Object::module_type(config));
        // First: the view puts the `Icons` line above it where the module has one.
        assert_eq!(
            row_ids(&view)[0],
            icon_color_key(segment),
            "{config}: {:?}",
            row_ids(&view)
        );
        assert_eq!(view.rows[0].row.label, "Icon color", "{config}");
    }
    // The modules that draw no icon in one ink have no such line.
    // The Systray's icons, gloof's included, are bitmaps: Icon treatment recolors them.
    for config in ["applications", "systray", "privacy", "windows_update"] {
        let view = page(&model, Object::module_type(config));
        assert!(
            !row_ids(&view)
                .iter()
                .any(|id| id.ends_with(ICON_COLOR_REST)),
            "{config}"
        );
    }
}

#[test]
fn icon_color_is_auto_by_default_and_a_module_follows_all_modules() {
    let model = model();
    let all = page(&model, Object::AllModules);
    let parent = &icon_color(&all).row;
    assert_eq!(parent.value, "auto");
    assert_eq!(parent.reading.text, "Auto");
    assert_eq!(parent.reading.swatch, None, "auto is no colour to draw");
    assert!(parent.meta.is_empty() || parent.meta.source.is_none());
    for (config, _) in MODULES {
        let view = page(&model, Object::module_type(config));
        let row = &icon_color(&view).row;
        assert_eq!(row.value, "auto", "{config}");
        assert_eq!(row.reading.text, "Auto", "{config}");
        assert!(row.inherited, "{config}: it follows All modules");
        assert_eq!(row.mark, RowMark::None, "{config}");
        assert_eq!(
            row.meta.source,
            Some(MetaSource::Follows("All modules".to_owned())),
            "{config}"
        );
    }
}

#[test]
fn a_colour_on_all_modules_reaches_every_module_that_follows_and_an_override_wins() {
    let mut model = model();
    write(&mut model, &[(ALL, "#47c78a")]);
    assert_eq!(
        icon_color(&page(&model, Object::AllModules)).row.value,
        "#47c78a"
    );
    assert_eq!(
        icon_color(&page(&model, Object::AllModules)).row.mark,
        RowMark::Unsaved
    );
    for (config, _) in MODULES {
        let view = page(&model, Object::module_type(config));
        let row = &icon_color(&view).row;
        assert_eq!(row.value, "#47c78a", "{config}");
        assert!(row.inherited, "{config}");
    }
    // One module sets its own: it keeps it, `auto` included, and the others still follow.
    write(
        &mut model,
        &[
            ("modules.cpu.icon-color", "#ff0000"),
            ("modules.net.icon-color", "auto"),
        ],
    );
    let own = |config: &str| {
        icon_color(&page(&model, Object::module_type(config)))
            .row
            .clone()
    };
    assert_eq!(own("cpu").value, "#ff0000");
    assert!(!own("cpu").inherited);
    assert_eq!(own("net").value, "auto");
    assert_eq!(own("net").reading.text, "Auto");
    assert_eq!(own("vol").value, "#47c78a");
    assert!(own("vol").inherited);
}

#[test]
fn an_overridden_line_has_the_unlink_mark_and_why_offers_to_follow_all_modules_again() {
    let mut model = model();
    write(&mut model, &[("modules.cpu.icon-color", "#ff0000")]);
    let view = page(&model, Object::module_type("cpu"));
    let row = &icon_color(&view).row;
    let link = row.broken.as_ref().expect("the link it breaks");
    assert_eq!(link.source, "All modules");
    let input = model.look_input();
    let why = why_of(&input, "modules.cpu.icon-color").expect("a Why");
    let action = why.action().expect("an action");
    assert_eq!(action.label(), "Use the value of All modules");
    assert!(matches!(action, WhyAction::FollowAgain { source } if source == "All modules"));
    // Following again removes the key: the module reads All modules again.
    let after = apply_why_action(&input, "modules.cpu.icon-color", action).expect("the write");
    assert!(!after.contains_key("modules.cpu.icon-color"));
}

#[test]
fn a_theme_colour_is_a_colour_and_reads_by_its_name() {
    let mut model = model();
    write(&mut model, &[(ALL, "{palette.accent.rest}")]);
    let row = icon_color(&page(&model, Object::module_type("start")))
        .row
        .clone();
    assert!(row.value.starts_with('#'), "{}", row.value);
    assert_ne!(row.reading.text, "Auto");
    assert_ne!(row.reading.text, "Custom color");
}

#[test]
fn the_windows_mark_keeps_its_blue_and_the_line_says_so() {
    let mut model = model();
    write(&mut model, &[("modules.start.icon", "gloof:windows")]);
    let values = model.theme().values().clone();
    assert!(windows_keeps_its_blue(&values, "modules.start.icon-color"));
    assert!(!windows_keeps_its_blue(
        &values,
        "modules.system-menu.icon-color"
    ));
    assert_eq!(WINDOWS_KEEPS_ITS_BLUE, "Windows keeps its blue");
    // The line is still there: another icon will take the colour.
    let view = page(&model, Object::module_type("start"));
    assert_eq!(icon_color(&view).row.id, "modules.start.icon-color");
}
