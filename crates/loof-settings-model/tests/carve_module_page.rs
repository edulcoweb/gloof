//! The page of a module in Carve: `Applications` and `Tray` have their
//! Look in it, the parts a Dock and a Status bar keep for them follow their own, and the layer of the
//! object they are placed in is where a page of the module writes. On the real registry, with no
//! window.

use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::drafts::EffectsContent;
use loof_settings_model::effects::{Assignment, Catalog};
use loof_settings_model::layer_drafts::DocKey;
use loof_settings_model::layer_mode::Host;
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::Zone;
use loof_settings_model::options::Target;
use loof_settings_model::theme_editor::look::{
    Chips, FunnelRow, FunnelView, IN_A_DOCK, IN_A_STATUS_BAR, STATUS_BAR_ONLY, effects_footer,
};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

const DOCK: ObjectKind = ObjectKind::Dock;
const BAR: ObjectKind = ObjectKind::StatusBar;

const INDICATORS: &str = "dock.modules.applications.indicators";
const OPEN_WINDOW: &str = "dock.modules.applications.indicators.open-window";
const OPEN_COLOR: &str = "dock.modules.applications.indicators.open-window.color";
const FOCUS_COLOR: &str = "dock.modules.applications.indicators.focus.color";
const TINT: &str = "modules.applications.icons.tint";

fn config() -> Value {
    json!({
        "surface": [
            { "type": "dock", "name": "dock-right", "edge": "right", "start": [],
              "center": [{ "type": "applications", "show_open_indicator": true }],
              "end": [] },
            { "type": "dock", "name": "dock-bottom", "edge": "bottom", "start": [],
              "center": ["applications"], "end": [] },
            { "type": "bar", "name": "top", "edge": "top", "start": [], "center": [],
              "end": [{ "type": "applications" }] }
        ]
    })
}

fn model_with(config: Value, effects: Value) -> SettingsModel {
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
            config,
            registry: loof_registry::Registry.to_json(),
            appearance,
            effects,
        })
        .expect("the snapshot");
    model.open_document("plain").expect("the document");
    model
}

fn model() -> SettingsModel {
    model_with(config(), json!({}))
}

/// The `applications` of the Dock `dock-right`, at the center, first, designated on the desktop: its
/// page writes for this one only.
fn applications() -> Selection {
    Selection::new(Object::module(
        DOCK,
        "dock-right",
        Zone::Center,
        0,
        "applications",
    ))
    .designated()
}

fn with_part(mut selection: Selection, part: &str) -> Selection {
    assert!(selection.descend_part(part), "{part}");
    selection
}

fn parts(view: &FunnelView) -> Vec<(&str, Option<&str>)> {
    match &view.chips {
        Chips::Parts { parts, .. } => parts
            .iter()
            .map(|part| (part.label.as_str(), part.word))
            .collect(),
        other => panic!("not Parts: {other:?}"),
    }
}

fn labels(view: &FunnelView) -> Vec<&str> {
    view.crumbs
        .iter()
        .map(|crumb| crumb.label.as_str())
        .collect()
}

fn row_ids(view: &FunnelView) -> Vec<&str> {
    view.rows.iter().map(|row| row.row.id.as_str()).collect()
}

// ---------------------------------------------------------------------------------------------
// The parts
// ---------------------------------------------------------------------------------------------

#[test]
fn applications_lists_its_own_parts_then_the_dock_s_then_the_status_bar_s() {
    let model = model();
    // The icon treatment is the object's: a module placed in one has it, its type does not.
    let expected = [
        ("Indicators", Some(IN_A_DOCK)),
        ("Window list on hover", None),
        ("Size", Some(IN_A_STATUS_BAR)),
        ("Chip", Some(STATUS_BAR_ONLY)),
    ];
    // Placed, it lists what its object reads, and nothing of the other.
    let in_dock = [
        ("Icon treatment", None),
        ("Adaptive icon contrast", None),
        ("Indicators", Some(IN_A_DOCK)),
        ("Window list on hover", None),
    ];
    let in_bar = [
        ("Icon treatment", None),
        ("Adaptive icon contrast", None),
        ("Window list on hover", None),
        ("Size", Some(IN_A_STATUS_BAR)),
        ("Chip", Some(STATUS_BAR_ONLY)),
    ];
    for (selection, expected) in [
        (
            Selection::new(Object::module_type("applications")),
            &expected[..],
        ),
        (applications(), &in_dock[..]),
        (
            Selection::new(Object::module(BAR, "top", Zone::End, 0, "applications")),
            &in_bar[..],
        ),
    ] {
        let view = model.funnel(&selection);
        assert_eq!(parts(&view), expected, "{selection:?}");
        assert_eq!(labels(&view), ["Theme", "Modules", "Applications"]);
        assert!(matches!(
            view.chips,
            Chips::Parts {
                add_module: false,
                ..
            }
        ));
    }
}

#[test]
fn the_tray_has_a_size_in_each_object_and_its_chip() {
    let model = model();
    let view = model.funnel(&Selection::new(Object::module_type("systray")));
    assert_eq!(
        parts(&view),
        [
            ("Size", Some(IN_A_DOCK)),
            ("Size", Some(IN_A_STATUS_BAR)),
            ("Chip", Some(STATUS_BAR_ONLY)),
        ]
    );
}

#[test]
fn the_indicators_have_sub_parts_and_the_one_setting_they_hold() {
    let model = model();
    let view = model.funnel(&with_part(applications(), INDICATORS));
    assert_eq!(
        labels(&view),
        ["Theme", "Modules", "Applications", "Indicators"]
    );
    // `Open window › Focus › Counter`, in that order, and `Shared edge line`: the others are one click
    // away, on the page of each sub-part.
    assert_eq!(
        parts(&view),
        [
            ("Open window", Some(IN_A_DOCK)),
            ("Focus", Some(IN_A_DOCK)),
            ("Counter", Some(IN_A_DOCK)),
        ]
    );
    assert_eq!(
        row_ids(&view),
        ["dock.modules.applications.indicators.edge-offset"]
    );
    assert_eq!(view.rows[0].label, "Shared edge line");
    assert!(view.phrase.starts_with("In a Dock"), "{}", view.phrase);
    // A sub-part is a page of settings and nothing more: it is its own last level.
    let Chips::Parts { parts, .. } = &view.chips else {
        unreachable!()
    };
    let open = model.funnel(&parts[0].target);
    assert_eq!(
        labels(&open),
        [
            "Theme",
            "Modules",
            "Applications",
            "Indicators",
            "Open window"
        ]
    );
    assert_eq!(open.chips, Chips::None);
    assert!(
        row_ids(&open)
            .iter()
            .all(|id| id.starts_with("dock.modules.applications.indicators.open-window."))
    );
    assert!(row_ids(&open).contains(&OPEN_COLOR));
    // `‹` from the sub-part is `Indicators`, then the module.
    let mut up = parts[0].target.clone();
    assert!(up.up());
    assert_eq!(up, with_part(applications(), INDICATORS));
    assert!(up.up());
    assert_eq!(up, applications());
}

#[test]
fn a_node_with_settings_only_is_one_part_called_size_and_the_crumbs_say_it() {
    let model = model();
    let size = with_part(applications(), "bar.modules.applications");
    let view = model.funnel(&size);
    assert_eq!(labels(&view), ["Theme", "Modules", "Applications", "Size"]);
    assert_eq!(
        row_ids(&view),
        [
            "bar.modules.applications.icon-size",
            "bar.modules.applications.gap"
        ]
    );
    assert!(view.phrase.starts_with(IN_A_STATUS_BAR), "{}", view.phrase);
    // The window title says it too.
    assert_eq!(
        loof_settings_model::theme_editor::look::part_label(model.registry(), "dock.modules.tray")
            .as_deref(),
        Some("Size")
    );
    // The Tray's three settings are lengths too; a container keeps its label.
    for node in ["bar.modules.tray", "bar.modules.applications"] {
        assert_eq!(
            loof_settings_model::theme_editor::look::part_label(model.registry(), node).as_deref(),
            Some("Size"),
            "{node}"
        );
    }
    assert_eq!(
        loof_settings_model::theme_editor::look::part_label(model.registry(), INDICATORS)
            .as_deref(),
        Some("Indicators")
    );
}

#[test]
fn the_dock_and_the_status_bar_have_no_module_among_their_parts() {
    let model = model();
    for object in [
        Object::instance(DOCK, "dock-right"),
        Object::instance(BAR, "top"),
        Object::Type { kind: DOCK },
        Object::Type { kind: BAR },
    ] {
        let view = model.funnel(&Selection::new(object));
        let labels: Vec<&str> = parts(&view).into_iter().map(|(label, _)| label).collect();
        assert!(
            !labels.contains(&"Applications") && !labels.contains(&"Tray"),
            "{labels:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The layer of the object
// ---------------------------------------------------------------------------------------------

fn segment_labels(model: &SettingsModel, selection: &Selection) -> Vec<String> {
    model
        .funnel(selection)
        .levels
        .segments
        .iter()
        .map(|segment| segment.label.clone())
        .collect()
}

fn dock_right() -> Host {
    Host::new(DOCK, "dock-right")
}

#[test]
fn a_module_offers_no_level_to_choose_in_a_dock_nor_anywhere() {
    let model = model();
    // `In Docks`, `In Status bars` and `Only dock-right` are gone from the page: what
    // differs on an object is a layer.
    for selection in [
        with_part(applications(), INDICATORS),
        with_part(applications(), OPEN_WINDOW),
        with_part(applications(), "modules.applications.icons"),
        with_part(applications(), "bar.modules.applications"),
        applications(),
        Selection::new(Object::module_type("applications")),
        Selection::new(Object::module(BAR, "top", Zone::End, 0, "applications")),
    ] {
        assert!(
            segment_labels(&model, &selection).is_empty(),
            "{selection:?}"
        );
    }
    // The popups keep theirs.
    let mut flyout = Selection::new(Object::Popups);
    flyout.descend_part("surfaces.flyout.background");
    assert_eq!(
        segment_labels(&model, &flyout),
        ["All popups", "Flyout", "Overlay", "Panel"]
    );
}

#[test]
fn the_layer_of_the_object_is_where_a_page_of_its_module_writes() {
    // `Dock › Look › Applications › Open window`: the same keys, the same document, whatever the
    // part and the module's own settings included.
    let mut model = model();
    let id = model.start_layer(&dock_right());
    let at = with_part(applications(), OPEN_WINDOW);
    assert_eq!(model.layer_mode(&at).map(|mode| mode.id), Some(id.clone()));
    assert_eq!(model.look_doc(&at, OPEN_COLOR), DocKey::Layer(id.clone()));
    assert_eq!(model.look_page_doc(&at), DocKey::Layer(id.clone()));
    model
        .write_look(&model.look_doc(&at, OPEN_COLOR), OPEN_COLOR, "#ff0000")
        .expect("written");
    assert_eq!(model.layer_values(&id)[OPEN_COLOR], "#ff0000");
    assert!(!model.theme().is_dirty(), "the Theme is not touched");
    // The other Dock has no layer: it edits the Theme.
    let other = Selection::new(Object::module(
        DOCK,
        "dock-bottom",
        Zone::Center,
        0,
        "applications",
    ));
    assert!(model.layer_mode(&other).is_none());
    assert_eq!(model.look_page_doc(&other), DocKey::Theme);
    // The page lists the key with the layer as its author.
    let view = model.funnel(&at);
    let row = view
        .rows
        .iter()
        .find(|row| row.row.id == OPEN_COLOR)
        .expect("the color");
    assert!(!row.inherited, "the layer wrote it");
    // The old way, from the Dock, is not a path any more.
    let mut dock = Selection::new(Object::instance(DOCK, "dock-right"));
    assert!(!dock.descend_part("dock.modules.applications"));
}

#[test]
fn a_setting_of_the_module_itself_is_written_in_the_layer_at_the_key_the_dock_reads() {
    let mut model = model();
    let id = model.start_layer(&dock_right());
    let icons = with_part(applications(), "modules.applications.icons");
    // Every key of the page goes to the layer, the module's own `modules.*` too…
    assert_eq!(model.look_doc(&icons, TINT), DocKey::Layer(id.clone()));
    assert_eq!(
        model.look_doc(&icons, "bar.modules.applications.gap"),
        DocKey::Layer(id.clone())
    );
    // …and the line is the one the Dock reads (`dock.modules.…`), not the root a Theme variation
    // could mask.
    let view = model.funnel(&icons);
    assert!(
        row_ids(&view)
            .iter()
            .all(|row| row.starts_with("dock.modules.applications.icons.")),
        "{:?}",
        row_ids(&view)
    );
    let tint = "dock.modules.applications.icons.tint";
    model
        .write_look(&model.look_doc(&icons, tint), tint, "#112233")
        .expect("written");
    assert_eq!(model.layer_values(&id)[tint], "#112233");
    assert!(!model.theme().is_dirty());
    assert!(!model.theme().values().contains_key(TINT));
    // `Every Applications`, from the list of the modules, is the Theme whatever the layers.
    let every = Selection::new(Object::module_type("applications"));
    assert!(model.layer_mode(&every).is_none());
    assert_eq!(model.look_page_doc(&every), DocKey::Theme);
    // A Status bar without a layer stays in the Theme.
    let in_bar = Selection::new(Object::module(BAR, "top", Zone::End, 0, "applications"));
    assert_eq!(model.look_page_doc(&in_bar), DocKey::Theme);
}

// ---------------------------------------------------------------------------------------------
// Effects
// ---------------------------------------------------------------------------------------------

fn effects() -> Value {
    json!({
        "effects": [
            { "id": "gloof-dock-app-response", "name": "Dock app response", "version": "1",
              "targets": ["dock"] },
            { "id": "gloof-dock-organic-motion", "name": "Dock organic motion", "version": "1",
              "targets": ["dock"] }
        ],
        "assignments": [
            { "effect": "gloof-dock-app-response", "enabled": true,
              "scope": { "kind": "surfaces", "ids": ["dock-bottom"] } }
        ],
        "surfaces": [
            { "id": "dock-right", "kind": "dock" },
            { "id": "dock-bottom", "kind": "dock" }
        ]
    })
}

fn footer(selection: &Selection) -> Vec<String> {
    let content = EffectsContent::from_value(&effects());
    let catalog = Catalog::parse(&content, None);
    let assignments: Vec<Assignment> = content
        .assignments
        .iter()
        .filter_map(Assignment::parse)
        .collect();
    effects_footer(selection, &catalog, &assignments)
        .iter()
        .map(|line| line.line())
        .collect()
}

#[test]
fn the_footer_of_applications_names_the_effects_of_the_dock_that_draw_its_marks() {
    // The one that follows what the module draws (the icons answer, the focus indicator glides:
    // Dock app response, which took Dock focus follow over), and not Dock organic motion, which is
    // the Dock's.
    assert_eq!(
        footer(&applications()),
        ["Dock app response · Not applied to this Dock"]
    );
    assert_eq!(
        footer(&Selection::new(Object::module(
            DOCK,
            "dock-bottom",
            Zone::Center,
            0,
            "applications"
        ))),
        ["Dock app response · On here"]
    );
    // The module type has no Dock: « here » is any.
    assert_eq!(
        footer(&Selection::new(Object::module_type("applications"))),
        ["Dock app response · On here"]
    );
    // They stay on the Dock too, and the other modules have none.
    assert_eq!(
        footer(&Selection::new(Object::instance(DOCK, "dock-bottom"))).len(),
        2
    );
    assert!(footer(&Selection::new(Object::module_type("systray"))).is_empty());
}

// ---------------------------------------------------------------------------------------------
// A mark that is not drawn
// ---------------------------------------------------------------------------------------------

#[test]
fn the_page_of_the_counter_lists_every_setting_of_both_styles() {
    use loof_settings_model::theme_editor::look::{counter_style_without, subtree_ids};
    let model = model();
    let view = model.funnel(&with_part(applications(), COUNTER));
    let listed = row_ids(&view);
    // The last level: what it left out was on no page (the dots had none of their settings).
    for id in subtree_ids(model.registry(), COUNTER) {
        assert!(listed.contains(&id.as_str()), "{id} is not listed");
    }
    let shown_with = |style: &str| -> Vec<&str> {
        view.rows
            .iter()
            .filter(|row| counter_style_without(&row.id) != Some(style))
            .map(|row| row.label.as_str())
            .collect()
    };
    assert_eq!(
        shown_with("dots"),
        [
            "Edge offset",
            "Along-edge offset",
            "Radius",
            "Dot color",
            "Dot width",
            "Dot height",
            "Dot gap",
            "Dot angle"
        ]
    );
    assert_eq!(
        shown_with("number"),
        [
            "Edge offset",
            "Along-edge offset",
            "Radius",
            "Background",
            "Text color",
            "Number size",
            "Badge padding",
            "Glow color",
            "Glow blur"
        ]
    );
}

#[test]
fn the_page_of_the_counter_says_when_it_is_off() {
    let mut model = model();
    let page = with_part(applications(), COUNTER);
    assert!(model.hidden_note(&page).is_none(), "on by default");
    let target = Target::Occurrence {
        kind: DOCK,
        name: "dock-right".into(),
        zone: Zone::Center,
        index: 0,
    };
    model.write_option(&target, "show_window_counter", Some(json!(false)));
    let note = model.hidden_note(&page).expect("hidden here");
    assert_eq!(note.text, "Hidden: Counter is off on its page.");
    assert_eq!(note.target, target);
    assert_eq!(note.write, None, "back to the default, nothing is kept");
}

#[test]
fn the_page_of_the_open_window_says_when_the_indicator_is_off_and_turns_it_on_in_the_draft() {
    let mut model = model();
    let open = |selection: Selection| with_part(selection, OPEN_WINDOW);
    // `dock-right` has it on; `dock-bottom` has not (the product's default is off).
    assert!(model.hidden_note(&open(applications())).is_none());
    let off = open(Selection::new(Object::module(
        DOCK,
        "dock-bottom",
        Zone::Center,
        0,
        "applications",
    )));
    let note = model.hidden_note(&off).expect("hidden here");
    assert_eq!(note.text, "Hidden: Open window is off on its page.");
    assert_eq!(note.action, "Turn on");
    assert_eq!(
        note.target,
        Target::Occurrence {
            kind: DOCK,
            name: "dock-bottom".into(),
            zone: Zone::Center,
            index: 0
        }
    );
    // The other pages of the module, and the sub-parts that are not the dot, say nothing.
    for part in [INDICATORS, FOCUS_COLOR.rsplit_once('.').unwrap().0] {
        let mut selection = off.clone();
        assert!(selection.descend_part(part));
        assert!(model.hidden_note(&selection).is_none(), "{part}");
    }
    // `Turn on` writes the option in the draft, like a row of Options, and the note goes.
    model.write_option(&note.target, &note.key, note.write.clone());
    assert!(model.has_pending_changes());
    assert!(model.hidden_note(&off).is_none());
    // The defaults of the type: the same, one line for all.
    let by_type = open(Selection::new(Object::module_type("applications")));
    let note = model.hidden_note(&by_type).expect("off by default");
    assert_eq!(note.target, Target::ModuleDefaults("applications".into()));
    model.write_option(&note.target, &note.key, note.write.clone());
    assert!(model.hidden_note(&by_type).is_none());
    // A Status bar draws no indicator: the option is not there for it.
    let in_bar = open(Selection::new(Object::module(
        BAR,
        "top",
        Zone::End,
        0,
        "applications",
    )));
    assert!(model.hidden_note(&in_bar).is_none());
}

// ---------------------------------------------------------------------------------------------
// The slot of a module: Module slots, Hover color in Items, Shared by all modules
// ---------------------------------------------------------------------------------------------

const SHARED: [&str; 3] = [
    "modules.common.radius",
    "modules.common.padding.right",
    "modules.common.hover.color",
];
const HOVER: &str = "dock.modules.common.hover.color";

fn top() -> Selection {
    Selection::new(Object::instance(BAR, "top"))
}

fn labels_of(rows: &[FunnelRow]) -> Vec<&str> {
    rows.iter().map(|row| row.label.as_str()).collect()
}

fn owned(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

#[test]
fn a_status_bar_ends_its_parts_with_module_slots_and_a_dock_has_none() {
    let model = model();
    for selection in [Selection::new(Object::Type { kind: BAR }), top()] {
        let view = model.funnel(&selection);
        let Chips::Parts { parts, .. } = &view.chips else {
            panic!("a Status bar has parts")
        };
        let names: Vec<&str> = parts.iter().map(|part| part.label.as_str()).collect();
        assert_eq!(
            names,
            [
                "Background",
                "Frame",
                "Layout",
                "Icon treatment",
                "Adaptive icon contrast",
                "Module slots"
            ],
            "{selection:?}"
        );
        let slots = parts.last().unwrap();
        // It carries the page of what all the modules share, and says where it writes: no word leads
        // to a narrower level any more.
        assert_eq!(slots.target, Selection::new(Object::AllModules));
        assert_eq!(slots.writes, Some("Writes All modules."));
        assert!(
            parts[..3].iter().all(|part| part.writes.is_none()),
            "the parts of the object itself say nothing of the kind"
        );
    }
    for selection in [
        Selection::new(Object::Type { kind: DOCK }),
        Selection::new(Object::instance(DOCK, "dock-right")),
    ] {
        let view = model.funnel(&selection);
        assert!(
            !parts(&view)
                .iter()
                .any(|(label, _)| *label == "Module slots"),
            "{selection:?}"
        );
    }
}

#[test]
fn module_slots_shows_the_lines_of_all_modules_and_writes_them_in_the_theme() {
    let mut model = model();
    let view = model.funnel(&top());
    let Chips::Parts { parts, .. } = &view.chips else {
        panic!("a Status bar has parts")
    };
    let slots = parts.last().unwrap();
    // The lines come from the funnel of the part's own target: no second editor.
    let page = model.funnel(&slots.target);
    assert_eq!(
        labels_of(&page.slots),
        ["Text size", "Radius", "Padding", "Hover color"]
    );
    let ids: Vec<&str> = page.slots.iter().map(|row| row.row.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            // A Bar draws the text of its modules at this size.
            "modules.common.text-size",
            SHARED[0],
            SHARED[1],
            SHARED[2]
        ]
    );
    // `Padding` is one line for both sides.
    let padding = page
        .slots
        .iter()
        .find(|row| row.label == "Padding")
        .unwrap();
    let block = padding.block.as_ref().expect("both sides on one line");
    assert_eq!(
        block.members,
        owned(&[
            "modules.common.padding.right",
            "modules.common.padding.left"
        ])
    );
    let sides: Vec<&str> = block.rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(sides.len(), 2, "one row per side: {sides:?}");
    // First `All modules`: the Theme's `modules.common.*`, never a key of an object or of an instance.
    assert!(ids.iter().all(|id| id.starts_with("modules.common.")));
    // On the page of the all-modules, whatever the layers: the Theme.
    let id = model.start_layer(&Host::new(BAR, "top"));
    let shared = Selection::new(Object::AllModules);
    for key in &ids {
        assert_eq!(model.look_doc(&shared, key), DocKey::Theme, "{key}");
    }
    model
        .write_look(&model.look_doc(&shared, SHARED[0]), SHARED[0], "5px")
        .expect("written");
    assert_eq!(
        model
            .look_draft(&DocKey::Theme)
            .get(SHARED[0])
            .map(String::as_str),
        Some("5px")
    );
    assert!(model.layer_values(&id).is_empty());
}

/// The switch in the title of `Chip` under `Module slots` is the row `<part>.enabled` of the
/// page of what all the modules share, read from the Theme. On the page of a Bar that writes for this
/// Bar only, its gesture must still write the Theme: written in the layer of the Bar, the row keeps
/// reading off and the part never unfolds.
#[test]
fn the_chip_switch_under_module_slots_writes_the_theme_even_from_a_bar_of_its_own() {
    use loof_settings_model::options::Scope;
    const CHIP_ENABLED: &str = "modules.common.chip.enabled";
    let mut config = config();
    config["surface"].as_array_mut().unwrap().push(json!({
        "type": "bar", "name": "low", "edge": "bottom", "start": [], "center": [], "end": []
    }));
    let mut model = model_with(config, json!({}));
    // Two Bars: the page of `top` can write for this Bar only, in its own appearance.
    let here = top().designated();
    assert_eq!(
        model.page_scope(&here).map(|scope| scope.scope),
        Some(Scope::Here)
    );
    let layer = model.start_layer(&Host::new(BAR, "top"));
    assert_eq!(
        model.look_doc(&here, "bar.layout.gap"),
        DocKey::Layer(layer.clone()),
        "a setting of the Bar is written in its layer"
    );

    // `Module slots`, then its `Chip`, as the page of the Bar unfolds them.
    let view = model.funnel(&here);
    let Chips::Parts { parts, .. } = &view.chips else {
        panic!("a Status bar has parts")
    };
    let slots = parts.last().unwrap().clone();
    assert_eq!(slots.writes, Some("Writes All modules."));
    let shared = model.funnel(&slots.target);
    let Chips::Parts { parts, .. } = &shared.chips else {
        panic!("the chip is a part of the page")
    };
    let chip = parts[0].clone();
    assert_eq!(format!("{}.enabled", chip.node), CHIP_ENABLED);
    let switch_of = |model: &SettingsModel| {
        let page = model.funnel(&chip.target);
        let row = &page.rows[0];
        assert_eq!(row.row.id, CHIP_ENABLED);
        (row.row.value.clone(), page.rows.len())
    };
    assert_eq!(switch_of(&model).0, "0");

    // Every line of `Module slots`, the switch of the chip included, is the Theme's from this page.
    for row in shared.slots.iter().chain(&model.funnel(&chip.target).rows) {
        assert_eq!(
            model.look_doc(&here, &row.row.id),
            DocKey::Theme,
            "{}",
            row.row.id
        );
        assert!(!model.look_input_at(&here).writes_layer(&row.row.id));
    }
    assert!(model.look_input_at(&here).writes_layer("bar.layout.gap"));

    // The gesture of the switch, as the page makes it: the row reads on, with its lines to unfold.
    let doc = model.look_doc(&here, CHIP_ENABLED);
    model.write_look(&doc, CHIP_ENABLED, "true").expect("on");
    assert_eq!(switch_of(&model), ("true".to_owned(), 5));
    assert_eq!(
        model
            .look_draft(&DocKey::Theme)
            .get(CHIP_ENABLED)
            .map(String::as_str),
        Some("true")
    );
    assert!(model.layer_values(&layer).is_empty());
    // And off again.
    model.write_look(&doc, CHIP_ENABLED, "false").expect("off");
    assert!(matches!(switch_of(&model).0.as_str(), "0" | "false"));
}

fn parts_of(view: &FunnelView) -> Vec<(&str, Option<&str>)> {
    parts(view)
}

#[test]
fn items_gain_the_hover_of_the_modules_a_dock_wears_in_its_tile() {
    let model = model();
    let items = with_part(Selection::new(Object::Type { kind: DOCK }), "dock.items");
    let view = model.funnel(&items);
    let ids = row_ids(&view);
    assert_eq!(
        ids[..3],
        ["dock.items.radius", HOVER, "dock.items.icon-size"]
    );
    assert_eq!(view.rows[1].label, "Hover color");
    // The Dock reads this variation (`Common::from_style(style, "dock")`), which follows All modules.
    let param = model.registry().param(HOVER).expect("the variation");
    assert_eq!(
        param.generated_from.as_deref(),
        Some("modules.common.hover.color")
    );
    assert_eq!(param.consumers, ["dock"]);
    // A given Dock accepts it as its own: `This dock only`, in its layer.
    let dock = Selection::new(Object::instance(DOCK, "dock-right")).designated();
    let parent = with_part(dock, "dock.items");
    let mut model = model;
    let id = model.start_layer(&dock_right());
    assert_eq!(model.look_doc(&parent, HOVER), DocKey::Layer(id));
    assert!(row_ids(&model.funnel(&parent)).contains(&HOVER));
    // A Status bar draws its own: the variation of the Status bar is not the Dock's.
    let bar = model.registry().param("bar.modules.common.hover.color");
    assert_eq!(bar.expect("the Status bar's").consumers, ["bar"]);
}

#[test]
fn shared_by_all_modules_is_one_page_with_no_level_to_choose() {
    let model = model();
    let all = model.funnel(&Selection::new(Object::AllModules));
    // The shape and the hover flat, the chip as the one part, in a Status bar.
    assert!(
        all.levels.segments.is_empty(),
        "no `All modules · Status bars · Docks`"
    );
    // `Icon color` and `Text size` lead the lines of the page.
    let mut expected = vec!["modules.common.icon-color", "modules.common.text-size"];
    expected.extend(SHARED);
    assert_eq!(row_ids(&all), expected);
    assert_eq!(
        labels_of(&all.rows),
        [
            "Icon color",
            "Text size",
            "Radius",
            "Padding",
            "Hover color"
        ]
    );
    assert_eq!(parts_of(&all), [("Chip", Some(IN_A_STATUS_BAR))]);
    // The switch of the chip is neither a line of the page nor one of `Module slots`: it is
    // the row `<part>.enabled` of the part `Chip`, which the title of the part takes, and the lines
    // of the chip are the ones that part unfolds.
    const CHIP_ENABLED: &str = "modules.common.chip.enabled";
    assert!(!row_ids(&all).contains(&CHIP_ENABLED));
    assert!(!all.slots.iter().any(|row| row.row.id == CHIP_ENABLED));
    let Chips::Parts { parts, add_module } = &all.chips else {
        panic!("the chip is a part of the page")
    };
    assert!(!add_module);
    let chip = &parts[0];
    assert_eq!(chip.node, "modules.common.chip");
    assert_eq!(format!("{}.enabled", chip.node), CHIP_ENABLED);
    let chip_page = model.funnel(&chip.target);
    assert_eq!(
        labels_of(&chip_page.rows),
        [
            "Enable chip",
            "Fill color",
            "Border color",
            "Text color",
            "Chip radius"
        ]
    );
    assert_eq!(row_ids(&chip_page)[0], CHIP_ENABLED);
    let lead = all.lead.as_ref().expect("a sentence on the page");
    assert_eq!(lead.text, "On a Dock, a module wears the tile of Items.");
    assert_eq!(lead.action, "Open Items");
    assert_eq!(lead.target.object(), &Object::Type { kind: DOCK });
    assert_eq!(lead.target.part(), Some("dock.items"));
    assert_eq!(
        model.funnel(&lead.target).node.as_deref(),
        Some("dock.items")
    );
    assert_eq!(
        loof_settings_model::theme_editor::look::DIFFERENT_ON_SOME,
        "Different on some objects? Open one and choose Only"
    );
}

// ---------------------------------------------------------------------------------------------
// The indicator options, set in their parts
// ---------------------------------------------------------------------------------------------

const COUNTER: &str = "dock.modules.applications.indicators.counter";

#[test]
fn the_indicator_options_are_set_in_the_parts_of_the_appearance_not_in_a_section_of_their_own() {
    use loof_settings_model::object_page::Section;
    let model = model();
    let type_page = Selection::new(Object::ModuleType {
        module_type: "applications".into(),
    });
    for selection in [applications(), type_page] {
        let page = model.object_page(&selection).expect("the page");
        let titles: Vec<&str> = page
            .sections
            .iter()
            .map(|own| own.section.title())
            .collect();
        assert!(!titles.contains(&"Indicators"), "{titles:?}");
        // The page of a module type has two sections of the first level: its groups and its
        // `Appearance` are the sub-sections of `Defaults`, and `On desktop` ends the page.
        let titles: Vec<&str> = if selection.object().module_type_key().is_some()
            && !matches!(selection.object(), Object::Module { .. })
        {
            assert_eq!(titles.first(), Some(&"Defaults"));
            assert_eq!(titles.last(), Some(&"On desktop"));
            titles[1..titles.len() - 1].to_vec()
        } else {
            titles
        };
        assert_eq!(titles[titles.len() - 2..], ["Appearance", "Effects"]);
        let hosted = |part: &str| -> Vec<(&str, Option<&str>, bool)> {
            page.hosted_rows(part)
                .into_iter()
                .map(|(hosted, row)| {
                    assert_eq!(row.row.field.key, hosted.key);
                    (hosted.key, hosted.label, hosted.title_switch)
                })
                .collect()
        };
        // The module type page and the placed module in a Dock: the same options, the switch
        // first in its part.
        assert_eq!(
            hosted(OPEN_WINDOW),
            [
                ("show_open_indicator", None, true),
                ("hide_open_indicator_when_focused", None, false),
            ],
            "{selection:?}"
        );
        assert_eq!(
            hosted(COUNTER),
            [
                ("show_window_counter", None, true),
                ("window_counter", Some("Style"), false),
                ("window_counter_from_one", Some("From one window"), false),
            ]
        );
        // They are rows of the page like the others: `Open in…` reveals them in `Appearance`.
        for key in [
            "show_window_counter",
            "window_counter",
            "window_counter_from_one",
            "show_open_indicator",
            "hide_open_indicator_when_focused",
        ] {
            assert_eq!(
                page.section_of_key(key),
                Some(&Section::Appearance),
                "{key}"
            );
        }
        // The other groups of the module keep their rows.
        assert!(page.section_of_key("show").is_some());
    }
}

#[test]
fn the_indicator_options_stay_where_they_were_when_the_theme_is_not_there() {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: config(),
            registry: loof_registry::Registry.to_json(),
            appearance: json!({ "available": false }),
            effects: json!({}),
        })
        .expect("the snapshot");
    let page = model.object_page(&applications()).expect("the page");
    assert!(page.hosted.is_empty());
    assert!(
        page.sections
            .iter()
            .any(|own| own.section.title() == "Indicators" && !own.rows.is_empty())
    );
}

#[test]
fn a_module_in_a_status_bar_hosts_only_the_indicator_option_its_bar_has() {
    let model = model();
    let in_a_bar = Selection::new(Object::module(BAR, "top", Zone::End, 0, "applications"));
    let page = model.object_page(&in_a_bar).expect("the page");
    // The Dock-only options are not on a Bar's page. `Hide when focused` carries no `applies_to` in
    // the registry, so a Bar has it: it is reached in the part, like on a Dock.
    let keys: Vec<&str> = page.hosted.iter().map(|hosted| hosted.key).collect();
    // The `Window list on hover` part is shared by both: a Bar hosts its three options too.
    assert_eq!(
        keys,
        [
            "hide_open_indicator_when_focused",
            "preview",
            "preview_layout",
            "preview_thumbnails"
        ]
    );
    assert!(page.section_of_key("window_counter").is_none());
    assert!(
        page.sections
            .iter()
            .all(|own| own.section.title() != "Indicators")
    );
}

const PREVIEWS: &str = "modules.applications.previews";

#[test]
fn the_window_list_options_are_set_in_the_part_window_list_on_hover_its_switch_in_its_title() {
    use loof_settings_model::object_page::Section;
    let model = model();
    let in_a_bar = Selection::new(Object::module(BAR, "top", Zone::End, 0, "applications"));
    let type_page = Selection::new(Object::module_type("applications"));
    for selection in [applications(), in_a_bar, type_page] {
        let page = model.object_page(&selection).expect("the page");
        let hosted: Vec<(&str, bool)> = page
            .hosted_rows(PREVIEWS)
            .into_iter()
            .map(|(hosted, row)| {
                assert_eq!(row.row.field.key, hosted.key);
                (hosted.key, hosted.title_switch)
            })
            .collect();
        assert_eq!(
            hosted,
            [
                ("preview", true),
                ("preview_layout", false),
                ("preview_thumbnails", false),
            ],
            "{selection:?}"
        );
        // The group has nothing left: it is no section of the page any more.
        assert!(
            page.sections
                .iter()
                .all(|own| own.section.title() != "Window list"),
            "{selection:?}"
        );
        for key in ["preview", "preview_layout", "preview_thumbnails"] {
            assert_eq!(
                page.section_of_key(key),
                Some(&Section::Appearance),
                "{key}"
            );
        }
    }
}
