//! The Library: cards, sheets, filters, blocks, and immediate actions that
//! adopt the core's response **without touching drafts in progress**.
//!
//! The parity cases come from the Themes, Effects and Modules catalogs of the old Settings
//! (`settings.js`: `themesLibraryPage`, `effectsPage`, `moduleLibraryCatalogPage`, double delete
//! gesture, packages blocked while in use).

use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::catalog::actions::{PackageAction, PackageOutcome, base64_encode};
use loof_settings_model::catalog::{
    Availability, CardState, Destination, INSTALLED_MODULE_SHEET_NOTICE, Offer, Primary, Query,
    SheetAction, Tag, UsageFilter, UsageKind, Visual, availability, count, groups, sheet,
};
use loof_settings_model::objects::Zone;
use loof_settings_model::route::{Element, InstanceTab, LibraryTab, ObjectTarget, Route};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

fn registry_json() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("readable fixture"))
        .expect("fixture JSON")
}

fn config() -> Value {
    json!({
        "defaults": {
            "bar": { "thickness": 44 },
            "dock": { "thickness": 60 },
            "modules": { "datetime": { "format": "HH:mm" } }
        },
        "surface": [
            { "type": "bar", "name": "top", "start": ["datetime"], "center": [], "end": [{ "type": "tides" }] },
            { "type": "dock", "name": "main-dock", "start": [], "center": [], "end": [] }
        ]
    })
}

fn appearance() -> Value {
    json!({
        "available": true,
        "revision": "sha256:theme-active",
        "values": {},
        "library": {
            "active_theme": "my-gloof",
            "active_layers": ["frame", "sep"],
            "themes": [
                { "id": "gloof", "name": "Gloof", "kind": "base", "revision": "r-gloof", "version": "1.0.0", "shipped_in": "0.1.0-beta.11",
                  "author": "gloof", "undeletable": true, "deletable": false,
                  "provenance": { "source": "bundled" },
                  "values": { "palette.primary.500": "#b853ca", "palette.plane.bg": "#08090a" } },
                { "id": "my-gloof", "name": "My Gloof", "kind": "base", "revision": "r-my", "version": "1.0.0",
                  "provenance": { "source": "duplicate", "item": "gloof" }, "deletable": false,
                  "values": { "palette.primary.500": "#336699" } },
                { "id": "nord", "name": "Nord", "kind": "base", "revision": "r-nord", "version": "1.0.0", "shipped_in": "0.1.0-beta.10",
                  "author": "gloof", "deletable": true, "provenance": { "source": "bundled" },
                  "description": "A calm Theme.",
                  "values": { "palette.primary.500": "#5e81ac", "palette.plane.surface": "#3b4252" },
                  "original": { "name": "Nord", "description": "A calm Theme.",
                                "values": { "palette.primary.500": "#5e81ac", "palette.plane.surface": "#2e3440" } } },
                { "id": "frame", "name": "Dock primary frame", "kind": "layer", "revision": "r-frame",
                  "version": "2.0.0", "author": "gloof", "deletable": false,
                  "values": { "dock.frame.margin.top": "20px" } },
                { "id": "sep", "name": "Separator appearance", "kind": "layer", "revision": "r-sep",
                  "version": "2.0.0", "author": "gloof", "deletable": false, "values": { "dock.separator.width": "2px" } },
                { "id": "shadows", "name": "Calm motion", "kind": "layer", "revision": "r-shadows",
                  "version": "1.0.0", "author": "Mira K.", "deletable": true, "values": { "shape.shadow": "soft" } }
            ],
            "stack": [],
            "composed_values": {}
        }
    })
}

fn effects() -> Value {
    json!({
        "available": true,
        "revision": "sha256:effects-1",
        "effects": [
            { "id": "magnify", "name": "Dock magnification", "version": "1.0.0", "author": "gloof",
              "targets": ["dock"], "zones": ["items"], "protected": true, "deletable": false,
              "description": "Magnifies the Dock items.", "parameters": { "scale": {} } },
            { "id": "glow", "name": "Glow", "version": "0.3.0", "author": "Mira K.",
              "targets": ["bar", "dock"], "zones": ["frame"], "protected": false, "deletable": true,
              "related_modules": ["tides"] },
            { "id": "pulse", "name": "Pulse", "version": "1.1.0",
              "targets": ["bar"], "zones": ["frame"], "protected": false, "deletable": true }
        ],
        "assignments": [
            { "effect": "magnify", "enabled": true, "scope": { "kind": "all_docks" } },
            { "effect": "glow", "enabled": false, "scope": { "kind": "all_surfaces" } }
        ],
        "surfaces": [
            { "id": "top", "kind": "bar" },
            { "id": "main-dock", "kind": "dock" },
            { "id": "side-dock", "kind": "dock" }
        ]
    })
}

fn modules() -> Value {
    json!({
        "available": true,
        "revision": "sha256:modules-1",
        "modules": [
            { "id": "tides", "name": "Tides", "version": "2.0.0", "author": "Mira K.",
              "description": "Shows the tides.", "surfaces": ["bar"], "topics": ["net"],
              "options": { "unit": {}, "city": {} }, "deletable": true },
            { "id": "countdown", "name": "Countdown", "version": "1.0.0",
              "surfaces": ["bar", "dock"], "options": {}, "deletable": true }
        ]
    })
}

fn model() -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:config".to_owned(),
            config: config(),
            registry: registry_json(),
            appearance: appearance(),
            effects: effects(),
        })
        .expect("valid snapshot");
    model.adopt_modules(&modules());
    model
}

fn card_of<'a>(
    groups: &'a [loof_settings_model::catalog::Group],
    id: &str,
) -> &'a loof_settings_model::catalog::Card {
    groups
        .iter()
        .flat_map(|group| group.cards.iter())
        .find(|card| card.id == id)
        .unwrap_or_else(|| panic!("card {id}"))
}

fn all(model: &SettingsModel, tab: LibraryTab) -> Vec<loof_settings_model::catalog::Group> {
    groups(model, tab, &Query::default())
}

// ---------------------------------------------------------------------------------------------
// Cards
// ---------------------------------------------------------------------------------------------

#[test]
fn theme_rows_carry_name_byline_traits_state_and_a_preview_of_their_tokens() {
    let model = model();
    let themes = all(&model, LibraryTab::Themes);
    // The Themes tab holds the bases only, by provenance: no section says the type, the
    // tab does. The layers have their own tab, and their "Built into gloof" is empty, without text.
    assert_eq!(
        themes
            .iter()
            .map(|group| (group.section.map(|section| section.title), group.title))
            .collect::<Vec<_>>(),
        [(None, "Yours"), (None, "Built into gloof")]
    );
    assert!(
        themes
            .iter()
            .flat_map(|group| &group.cards)
            .all(|card| card.tab == LibraryTab::Themes
                && !matches!(card.visual, Visual::Theme { layer: Some(_), .. }))
    );
    let layers = all(&model, LibraryTab::Layers);
    assert_eq!(
        layers
            .iter()
            .map(|group| (group.section.map(|section| section.title), group.title))
            .collect::<Vec<_>>(),
        [(Some("Layers"), "Yours")]
    );
    assert!(
        layers
            .iter()
            .flat_map(|group| &group.cards)
            .all(|card| card.tab == LibraryTab::Layers && card.tags.contains(&Tag::Layer))
    );
    let gloof = card_of(&themes, "gloof");
    assert_eq!(gloof.name, "Gloof");
    assert_eq!(gloof.version.as_deref(), Some("0.1.0-beta.11"));
    assert_eq!(gloof.author.as_deref(), Some("gloof"));
    assert_eq!(
        gloof.byline.as_deref(),
        Some("by gloof · the factory Theme")
    );
    // The group says `Built into gloof`: the row keeps only what the group does not say.
    assert_eq!(gloof.row_byline().as_deref(), Some("the factory Theme"));
    assert_eq!(gloof.state, CardState::Unused);
    assert!(gloof.tags.contains(&Tag::BuiltIn));
    let Visual::Theme { preview, layer } = &gloof.visual else {
        panic!("theme preview");
    };
    assert!(layer.is_none());
    assert_eq!((preview.primary, preview.bg), (0xb853ca, 0x08090a));
    // The traits come from the same tokens; the description adds the tone and the accent.
    assert_eq!(gloof.traits, ["Translucent", "Rounded", "Floating Dock"]);
    assert_eq!(
        gloof.description.as_deref(),
        Some("Translucent, Rounded, Floating Dock; dark, purple accent")
    );

    let mine = card_of(&themes, "my-gloof");
    assert_eq!(mine.state, CardState::Active("Active · base".into()));
    assert_eq!(mine.author.as_deref(), Some("you"));
    assert_eq!(mine.byline.as_deref(), Some("by you · created from Gloof"));
    let Visual::Theme { preview, .. } = &mine.visual else {
        panic!("theme preview");
    };
    assert_eq!(preview.primary, 0x336699);

    // The layers: the application order gives the rank (the view does not show it, it stays in
    // Appearance › Theme), the inactive ones are unused.
    assert_eq!(
        card_of(&layers, "frame").state,
        CardState::Active("Active · layer 1".into())
    );
    assert_eq!(
        card_of(&layers, "sep").state,
        CardState::Active("Active · layer 2".into())
    );
    assert_eq!(card_of(&layers, "shadows").state, CardState::Unused);
    let frame = card_of(&layers, "frame");
    assert!(frame.tags.contains(&Tag::Layer));
    // A layer is drawn on the active base (its accent) and says what it changes.
    let Visual::Theme { preview, layer } = &frame.visual else {
        panic!("layer preview");
    };
    assert_eq!(preview.primary, 0x336699, "drawn on My Gloof");
    let reach = layer.expect("a layer reaches some parts");
    assert!(reach.dock && !reach.bar && !reach.panels);
    assert_eq!(frame.traits, ["Changes Dock frame", "1 setting"]);
}

#[test]
fn a_search_finds_themes_by_their_traits_tone_and_accent() {
    let model = model();
    let ids_in = |tab: LibraryTab, search: &str| -> Vec<String> {
        groups(
            &model,
            tab,
            &Query {
                search: search.to_owned(),
                usage: UsageFilter::All,
            },
        )
        .iter()
        .flat_map(|group| group.cards.iter().map(|card| card.id.clone()))
        .collect()
    };
    let ids = |search: &str| ids_in(LibraryTab::Themes, search);
    assert_eq!(ids("purple"), ["gloof"], "the accent of Gloof");
    assert_eq!(ids("blue"), ["my-gloof", "nord"]);
    assert_eq!(ids("floating dock"), ["my-gloof", "gloof", "nord"]);
    // A layer is found on its own tab, and not on the Themes one.
    assert!(ids("dock frame").is_empty());
    assert_eq!(ids_in(LibraryTab::Layers, "dock frame"), ["frame"]);
    assert!(ids("glass").is_empty());
}

#[test]
fn an_empty_provenance_group_moves_below_the_built_in_one_and_only_without_a_filter() {
    let mut model = model();
    let mut appearance = appearance();
    let themes = appearance["library"]["themes"].as_array_mut().unwrap();
    themes.retain(|theme| theme["id"] == "gloof" || theme["id"] == "nord");
    appearance["library"]["active_theme"] = json!("gloof");
    appearance["library"]["active_layers"] = json!([]);
    model
        .adopt_appearance(&appearance, None)
        .expect("appearance");
    let list = all(&model, LibraryTab::Themes);
    assert_eq!(
        list.iter()
            .map(|group| (
                group.section.map(|section| section.title),
                group.title,
                group.cards.len()
            ))
            .collect::<Vec<_>>(),
        [(None, "Built into gloof", 2), (None, "Yours", 0)]
    );
    assert_eq!(
        list[1].empty,
        Some("Themes you create or import appear here.")
    );
    // The Layers tab has nothing at all: its section's own empty text says so.
    let layers = all(&model, LibraryTab::Layers);
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].title, "Yours");
    assert!(
        layers[0]
            .section
            .and_then(|section| section.empty)
            .is_some()
    );
    assert_eq!(
        layers[0].empty,
        Some("Layers you create or import appear here.")
    );
    // A filter hides empty groups.
    let filtered = groups(
        &model,
        LibraryTab::Themes,
        &Query {
            search: "nord".into(),
            usage: UsageFilter::All,
        },
    );
    assert_eq!(filtered.len(), 1);
}

#[test]
fn customize_opens_carve_at_the_right_document_and_a_module_row_opens_its_sheet() {
    let model = model();
    let themes = all(&model, LibraryTab::Themes);
    let Primary::Customize(place) = &card_of(&themes, "nord").primary else {
        panic!("Customize");
    };
    assert_eq!(place, &Destination::Theme("nord".into()));
    let effects = all(&model, LibraryTab::Effects);
    let Primary::Customize(place) = &card_of(&effects, "glow").primary else {
        panic!("Customize");
    };
    assert_eq!(
        place,
        &Destination::Carve(Selection::new(Object::effect("glow".to_owned())))
    );
    let modules = all(&model, LibraryTab::Modules);
    assert_eq!(card_of(&modules, "tides").primary, Primary::Details);
    assert_eq!(Primary::Details.label(), "Details");
}

#[test]
fn effect_cards_count_the_objects_the_saved_assignment_reaches() {
    let model = model();
    let effects = all(&model, LibraryTab::Effects);
    // all_docks on two Docks.
    assert_eq!(card_of(&effects, "magnify").state, CardState::UsedIn(2));
    assert_eq!(CardState::UsedIn(2).label(), "Used in 2 objects");
    assert_eq!(CardState::UsedIn(1).label(), "Used in 1 object");
    // Disabled, or without an assignment: unused.
    assert_eq!(card_of(&effects, "glow").state, CardState::Unused);
    assert_eq!(card_of(&effects, "pulse").state, CardState::Unused);
    assert_eq!(
        effects.iter().map(|group| group.title).collect::<Vec<_>>(),
        ["Imported", "Built into gloof"]
    );
    assert!(effects.iter().all(|group| group.section.is_none()));
    // The tags of an Effect say where it plays.
    assert_eq!(card_of(&effects, "glow").traits, ["Bar", "Dock"]);
    assert_eq!(
        card_of(&effects, "glow").byline.as_deref(),
        Some("by Mira K.")
    );
    assert_eq!(
        card_of(&effects, "magnify").author.as_deref(),
        Some("gloof")
    );
}

#[test]
fn module_cards_count_the_objects_that_place_them_and_split_installed_from_built_in() {
    let model = model();
    let modules = all(&model, LibraryTab::Modules);
    assert_eq!(
        modules.iter().map(|group| group.title).collect::<Vec<_>>(),
        ["Installed", "Built into gloof"]
    );
    // `tides` is placed in the `top` bar; `countdown` is not.
    assert_eq!(card_of(&modules, "tides").state, CardState::UsedIn(1));
    assert_eq!(card_of(&modules, "countdown").state, CardState::Unused);
    // A bundled Module: no version, author "gloof".
    let clock = card_of(&modules, "datetime");
    assert_eq!(clock.version, None);
    assert_eq!(clock.author.as_deref(), Some("gloof"));
    assert!(clock.tags.contains(&Tag::BuiltIn));
    assert_eq!(clock.state, CardState::UsedIn(1));
}

#[test]
fn search_and_usage_filters_narrow_the_grid_and_empty_groups_disappear() {
    let model = model();
    let by = |search: &str, usage| Query {
        search: search.to_owned(),
        usage,
    };
    let ids_in = |tab: LibraryTab, query: &Query| -> Vec<String> {
        groups(&model, tab, query)
            .iter()
            .flat_map(|group| group.cards.iter().map(|card| card.id.clone()))
            .collect()
    };
    let ids = |query: &Query| ids_in(LibraryTab::Themes, query);
    assert_eq!(ids(&by("nord", UsageFilter::All)), ["nord"]);
    assert_eq!(
        ids_in(LibraryTab::Layers, &by("MIRA", UsageFilter::All)),
        ["shadows"],
        "author, case-insensitive"
    );
    assert!(ids(&by("MIRA", UsageFilter::All)).is_empty());
    assert_eq!(ids(&by("", UsageFilter::InUse)), ["my-gloof"]);
    assert_eq!(
        ids_in(LibraryTab::Layers, &by("", UsageFilter::InUse)),
        ["frame", "sep"]
    );
    let unused = groups(&model, LibraryTab::Themes, &by("", UsageFilter::Unused));
    assert_eq!(
        unused
            .iter()
            .flat_map(|group| group.cards.iter().map(|card| card.id.as_str()))
            .collect::<Vec<_>>(),
        ["gloof", "nord"]
    );
    assert_eq!(
        ids_in(LibraryTab::Layers, &by("", UsageFilter::Unused)),
        ["shadows"]
    );
    // No Theme matches: no more group.
    assert!(groups(&model, LibraryTab::Themes, &by("zzz", UsageFilter::All)).is_empty());
    // Effects: search by target.
    let effects = groups(&model, LibraryTab::Effects, &by("bar", UsageFilter::All));
    assert_eq!(
        effects
            .iter()
            .flat_map(|group| group.cards.iter().map(|card| card.id.as_str()))
            .collect::<Vec<_>>(),
        ["glow", "pulse"]
    );
}

#[test]
fn tabs_report_counts_and_unavailable_sources() {
    let model = model();
    // Three base Themes and three layers: each has its tab and its counter.
    assert_eq!(count(&model, LibraryTab::Themes), 3);
    assert_eq!(count(&model, LibraryTab::Layers), 3);
    assert_eq!(count(&model, LibraryTab::Effects), 3);
    assert_eq!(
        count(&model, LibraryTab::Modules),
        28,
        "26 bundled, 2 installed"
    );
    // Setups: the library is only there once the core said so (`setups` of the snapshot).
    assert_eq!(count(&model, LibraryTab::Setups), 0);
    assert_eq!(
        availability(&model, LibraryTab::Themes),
        Availability::Ready
    );
    assert!(matches!(
        availability(&model, LibraryTab::Setups),
        Availability::Unavailable(_)
    ));
    assert!(all(&model, LibraryTab::Setups).is_empty());

    let empty = SettingsModel::new();
    assert!(matches!(
        availability(&empty, LibraryTab::Themes),
        Availability::Unavailable(_)
    ));
    assert!(matches!(
        availability(&empty, LibraryTab::Layers),
        Availability::Unavailable(_)
    ));
    assert!(matches!(
        availability(&empty, LibraryTab::Effects),
        Availability::Unavailable(_)
    ));
    assert!(matches!(
        availability(&empty, LibraryTab::Modules),
        Availability::Unavailable(_)
    ));
    assert!(matches!(
        availability(&empty, LibraryTab::Setups),
        Availability::Unavailable(_)
    ));
}

// ---------------------------------------------------------------------------------------------
// Sheets
// ---------------------------------------------------------------------------------------------

/// The zones a sheet draws, in order: an empty zone is not drawn.
fn zones(sheet: &loof_settings_model::catalog::Sheet) -> Vec<&'static str> {
    let mut zones = vec!["header"];
    if sheet.primary.is_some() || sheet.notice.is_some() {
        zones.push(if sheet.notice.is_some() {
            "notice"
        } else {
            "primary"
        });
    }
    if sheet.used_in.is_some() {
        zones.push("used in");
    }
    if !sheet.details.is_empty() {
        zones.push("details");
    }
    if sheet.lifecycle.any_shown() {
        zones.push("lifecycle");
    }
    if !sheet.provenance.is_empty() {
        zones.push("provenance");
    }
    zones
}

/// The lifecycle buttons a sheet shows: (Export, Duplicate, Restore, Delete).
fn shown(lifecycle: &loof_settings_model::catalog::Lifecycle) -> [bool; 4] {
    [
        lifecycle.export.is_shown(),
        lifecycle.duplicate.is_shown(),
        lifecycle.restore.is_shown(),
        lifecycle.delete.is_shown(),
    ]
}

fn detail<'a>(sheet: &'a loof_settings_model::catalog::Sheet, label: &str) -> Option<&'a str> {
    sheet
        .details
        .iter()
        .find(|(key, _)| key == label)
        .map(|(_, value)| value.as_str())
}

#[test]
fn the_active_base_theme_sheet_customizes_and_says_where_it_is_used() {
    let model = model();
    let mine = sheet(&model, LibraryTab::Themes, "my-gloof").expect("sheet");
    assert_eq!(
        zones(&mine),
        [
            "header",
            "primary",
            "used in",
            "details",
            "lifecycle",
            "provenance"
        ]
    );
    assert_eq!(
        mine.primary,
        Some(SheetAction::Customize(Destination::Theme(
            "my-gloof".into()
        )))
    );
    // The active base has no Activate: it leaves only when another base is activated.
    assert_eq!(mine.secondary, None);
    let row = &mine.used_in.as_ref().expect("used in").rows[0];
    assert_eq!(row.kind, UsageKind::Composition);
    assert_eq!(row.text, "Your desktop");
    assert_eq!(row.detail.as_deref(), Some("active theme"));
    assert!(!row.pending);
    assert_eq!(
        row.link.as_ref().expect("jump").destination,
        Destination::Carve(Selection::root())
    );
    // Delete is blocked, with one reason; Export and Duplicate stay.
    assert_eq!(shown(&mine.lifecycle), [true, true, false, true]);
    assert!(!mine.lifecycle.delete.is_enabled());
    assert!(mine.lifecycle.reason().expect("reason").contains("active"));
    assert_eq!(mine.provenance, "by you · v1.0.0 · Duplicated from Gloof");
    // Details: the identifier last; no provenance, version or author in them.
    assert_eq!(
        mine.details.last(),
        Some(&("Identifier".into(), "my-gloof".into()))
    );
    assert!(
        mine.details
            .iter()
            .all(|(key, _)| !["Package", "Source", "Version", "Author"].contains(&key.as_str()))
    );
}

#[test]
fn an_inactive_base_theme_sheet_only_opens_in_theme_and_says_an_honest_empty_use() {
    let mut model = model();
    let nord = sheet(&model, LibraryTab::Themes, "nord").expect("sheet");
    assert_eq!(nord.role.as_deref(), Some("A calm Theme."));
    assert_eq!(
        nord.primary.as_ref().map(SheetAction::label).as_deref(),
        Some("Customize")
    );
    // The page `Theme` previews it: the Library offers nothing that changes the composition.
    assert_eq!(nord.secondary, None);
    let used = nord.used_in.as_ref().expect("used in");
    assert!(used.rows.is_empty());
    assert_eq!(used.empty, "Not part of your Theme composition.");
    // A preset changed since it shipped can be restored; every action is offered.
    assert_eq!(shown(&nord.lifecycle), [true, true, true, true]);
    assert_eq!(nord.lifecycle.reason(), None);
    assert_eq!(nord.provenance, "Built into gloof · v0.1.0-beta.10");
    assert_eq!(detail(&nord, "Original preset"), Some("Nord"));

    // Chosen in the draft (on the page `Theme`): Used in says it is not saved yet.
    model.composition_mut().set_base("nord");
    let previewed = sheet(&model, LibraryTab::Themes, "nord").expect("sheet");
    assert_eq!(previewed.secondary, None);
    let row = &previewed.used_in.as_ref().expect("used in").rows[0];
    assert!(row.pending);
    assert_eq!(row.detail.as_deref(), Some("added, not saved yet"));
    // … and the saved base says it leaves.
    let mine = sheet(&model, LibraryTab::Themes, "my-gloof").expect("sheet");
    let row = &mine.used_in.as_ref().expect("used in").rows[0];
    assert!(row.pending);
    assert_eq!(row.detail.as_deref(), Some("removed, not saved yet"));
}

#[test]
fn the_fallback_theme_sheet_customizes_duplicates_and_says_why_it_stays() {
    let model = model();
    let gloof = sheet(&model, LibraryTab::Themes, "gloof").expect("sheet");
    let primary = gloof.primary.clone().expect("primary");
    assert_eq!(primary.label(), "Customize");
    assert!(primary.navigates());
    assert_eq!(gloof.secondary, None);
    // Gloof is the user's like any other Theme: it exports and duplicates; it is the one that is
    // never deleted, and it says why.
    let reason = gloof.lifecycle.reason().expect("why it stays");
    assert!(reason.contains("fallback"), "{reason}");
    // Without a description, the role line is its traits.
    assert_eq!(
        gloof.role.as_deref(),
        Some("Translucent · Rounded · Floating Dock")
    );
    assert_eq!(gloof.provenance, "Built into gloof · v0.1.0-beta.11");
    assert_eq!(gloof.provenance.matches("gloof").count(), 1);
}

#[test]
fn a_layer_sheet_says_its_rank_and_restore_shows_only_for_a_changed_preset() {
    let model = model();
    let frame = sheet(&model, LibraryTab::Layers, "frame").expect("sheet");
    assert_eq!(frame.card.tab, LibraryTab::Layers);
    assert_eq!(detail(&frame, "Kind"), Some("Theme layer"));
    assert_eq!(detail(&frame, "Works with"), Some("Any theme"));
    let row = &frame.used_in.as_ref().expect("used in").rows[0];
    assert_eq!(row.kind, UsageKind::Layer);
    assert_eq!(row.detail.as_deref(), Some("layer 1"));
    // A layer has its switch on the row: no Activate.
    assert_eq!(frame.secondary, None);
    // An active layer is not deleted (the core refuses too); it exports and duplicates.
    assert!(matches!(frame.lifecycle.delete, Offer::Blocked(_)));
    assert!(frame.lifecycle.export.is_enabled());
    assert!(frame.lifecycle.duplicate.is_enabled());
    assert_eq!(frame.lifecycle.restore, Offer::Hidden);
    // The role line of a layer without description is what it changes.
    assert_eq!(
        frame.role.as_deref(),
        Some("Changes Dock frame · 1 setting")
    );
}

#[test]
fn deleting_a_theme_follows_the_core_rules_and_not_the_previewing_draft() {
    let mut model = model();
    // Gloof: the fallback Theme says it stays; the active one is blocked; the unused one is free.
    let delete = |model: &SettingsModel, id: &str| {
        sheet(model, LibraryTab::Themes, id)
            .expect("sheet")
            .lifecycle
            .delete
    };
    assert!(
        matches!(delete(&model, "gloof"), Offer::Blocked(reason) if reason.contains("fallback"))
    );
    assert!(matches!(delete(&model, "my-gloof"), Offer::Blocked(_)));
    assert_eq!(delete(&model, "shadows"), Offer::Enabled);
    // The composition draft that previews it does not block deletion: nothing of it is saved.
    model.composition_mut().toggle_layer("shadows");
    assert_eq!(delete(&model, "shadows"), Offer::Enabled);
    model.composition_mut().discard();
    assert_eq!(delete(&model, "shadows"), Offer::Enabled);
}

#[test]
fn restoring_the_original_preset_needs_a_difference_and_a_clean_document() {
    let mut model = model();
    let restore = |model: &SettingsModel| {
        sheet(model, LibraryTab::Themes, "nord")
            .expect("sheet")
            .lifecycle
            .restore
    };
    // `nord` differs from its original preset (surface): offered.
    assert_eq!(restore(&model), Offer::Enabled);
    // A Theme without an original preset: nothing.
    let mine = sheet(&model, LibraryTab::Themes, "my-gloof").expect("sheet");
    assert_eq!(mine.lifecycle.restore, Offer::Hidden);
    // The modified document with a draft: blocked, the draft is not overwritten.
    model.open_document("nord").expect("open");
    model
        .set_param_value("palette.primary.500", "#112233")
        .expect("edit");
    let Offer::Blocked(reason) = restore(&model) else {
        panic!("blocked");
    };
    assert!(reason.contains("unsaved changes"), "{reason}");
    assert!(
        model
            .package_request(&PackageAction::RestoreTheme { id: "nord".into() })
            .is_err()
    );
    // The editor with unsaved changes is a place it is used, not saved yet.
    let nord = sheet(&model, LibraryTab::Themes, "nord").expect("sheet");
    let editor = nord
        .used_in
        .as_ref()
        .expect("used in")
        .rows
        .iter()
        .find(|row| row.kind == UsageKind::Editor)
        .expect("editor row");
    assert!(editor.pending);
    // A preset that matches its original: Restore is not shown at all.
    let mut appearance = appearance();
    appearance["library"]["themes"][2]["values"] =
        appearance["library"]["themes"][2]["original"]["values"].clone();
    let mut model = self::model();
    model
        .adopt_appearance(&appearance, None)
        .expect("appearance");
    assert_eq!(restore(&model), Offer::Hidden);
}

#[test]
fn an_imported_effect_sheet_customizes_exports_duplicates_and_deletes() {
    let model = model();
    let glow = sheet(&model, LibraryTab::Effects, "glow").expect("sheet");
    assert_eq!(
        zones(&glow),
        [
            "header",
            "primary",
            "used in",
            "details",
            "lifecycle",
            "provenance"
        ]
    );
    assert_eq!(
        glow.primary,
        Some(SheetAction::Customize(Destination::Carve(Selection::new(
            Object::effect("glow".to_owned())
        ))))
    );
    // Its assignment is off: an empty Used in with the way to apply it.
    let used = glow.used_in.as_ref().expect("used in");
    assert!(used.rows.is_empty());
    assert_eq!(used.empty, "Not applied to any object.");
    let link = used.empty_link.as_ref().expect("link");
    assert_eq!(
        link.destination,
        Destination::Carve(Selection::new(Object::effect("glow".to_owned())))
    );
    assert!(!link.label.contains("Appearance"), "{}", link.label);
    // Export and Duplicate, like a Theme, then Delete.
    assert_eq!(shown(&glow.lifecycle), [true, true, false, true]);
    assert!(glow.lifecycle.export.is_enabled() && glow.lifecycle.duplicate.is_enabled());
    assert_eq!(glow.lifecycle.delete, Offer::Enabled);
    assert_eq!(
        glow.provenance,
        "by Mira K. · v0.3.0 · Imported from a file"
    );
    assert_eq!(detail(&glow, "Works with"), Some("Tides"));
    assert_eq!(
        glow.details.last(),
        Some(&("Identifier".into(), "glow".into()))
    );
    assert_eq!(glow.card.primary.label(), "Customize");

    // Enabled in the draft: Used in says where, not saved yet, and Delete is blocked.
    let mut model = model;
    model.effects_mut().edit(|content| {
        content.assignments[1]["enabled"] = json!(true);
    });
    let glow = sheet(&model, LibraryTab::Effects, "glow").expect("sheet");
    let rows = &glow.used_in.as_ref().expect("used in").rows;
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows.iter().all(|row| row.pending));
    assert!(matches!(glow.lifecycle.delete, Offer::Blocked(_)));
    assert!(glow.lifecycle.reason().is_some());
}

#[test]
fn a_built_in_effect_sheet_jumps_to_each_object_and_has_no_lifecycle() {
    let model = model();
    let magnify = sheet(&model, LibraryTab::Effects, "magnify").expect("sheet");
    assert_eq!(
        zones(&magnify),
        ["header", "primary", "used in", "details", "provenance"]
    );
    assert_eq!(magnify.role.as_deref(), Some("Magnifies the Dock items."));
    assert_eq!(detail(&magnify, "Applies to"), Some("Docks"));
    let rows = &magnify.used_in.as_ref().expect("used in").rows;
    assert_eq!(
        rows.iter().map(|row| row.text.as_str()).collect::<Vec<_>>(),
        ["main-dock", "side-dock"]
    );
    assert!(
        rows.iter()
            .all(|row| row.kind == UsageKind::Dock && !row.pending)
    );
    assert_eq!(
        rows[0].link.as_ref().expect("jump").destination,
        Destination::Route(Route::new(Element::Docks(Some(ObjectTarget::Instance {
            name: "main-dock".into(),
            tab: InstanceTab::Appearance
        }))))
    );
    assert_eq!(shown(&magnify.lifecycle), [false; 4]);
    assert_eq!(magnify.provenance, "Built into gloof · v1.0.0");
}

#[test]
fn an_installed_module_sheet_shows_a_notice_instead_of_edit_defaults() {
    let model = model();
    let tides = sheet(&model, LibraryTab::Modules, "tides").expect("sheet");
    assert_eq!(
        zones(&tides),
        [
            "header",
            "notice",
            "used in",
            "details",
            "lifecycle",
            "provenance"
        ]
    );
    // Not displayed: nothing to set up yet, a notice says why.
    assert_eq!(tides.primary, None);
    assert_eq!(tides.notice, Some(INSTALLED_MODULE_SHEET_NOTICE));
    assert_eq!(detail(&tides, "Settings"), Some("2 settings"));
    assert_eq!(detail(&tides, "Topics"), Some("net"));
    // One row per occurrence, which the jump selects on the Status bar's Modules tab.
    let rows = &tides.used_in.as_ref().expect("used in").rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, UsageKind::StatusBar);
    assert_eq!(rows[0].text, "top");
    assert_eq!(rows[0].detail.as_deref(), Some("end zone"));
    let link = rows[0].link.as_ref().expect("jump");
    assert_eq!(
        link.destination,
        Destination::Route(Route::new(Element::StatusBars(Some(
            ObjectTarget::Instance {
                name: "top".into(),
                tab: InstanceTab::Modules
            }
        ))))
    );
    assert_eq!(link.select, Some((Zone::End, 0)));
    // Used: Delete is blocked while the configuration places it, with one reason.
    let Offer::Blocked(reason) = &tides.lifecycle.delete else {
        panic!("blocked");
    };
    assert!(reason.contains("top"), "{reason}");
    assert_eq!(tides.lifecycle.reason(), Some(reason.as_str()));
    assert_eq!(
        tides.provenance,
        "by Mira K. · v2.0.0 · Installed from a file"
    );

    // Unused: nowhere to place it yet, and free to delete.
    let countdown = sheet(&model, LibraryTab::Modules, "countdown").expect("sheet");
    let used = countdown.used_in.as_ref().expect("used in");
    assert!(used.rows.is_empty());
    assert_eq!(used.empty, "Not placed anywhere.");
    assert_eq!(used.empty_link, None);
    assert_eq!(countdown.lifecycle.delete, Offer::Enabled);
    assert_eq!(countdown.provenance, "v1.0.0 · Installed from a file");
}

#[test]
fn a_built_in_module_sheet_edits_its_defaults_and_jumps_to_each_occurrence() {
    let mut model = model();
    let clock = sheet(&model, LibraryTab::Modules, "datetime").expect("sheet");
    assert_eq!(
        zones(&clock),
        ["header", "primary", "used in", "details", "provenance"]
    );
    let primary = clock.primary.clone().expect("primary");
    assert_eq!(primary.label(), "Edit defaults");
    assert!(primary.navigates());
    assert_eq!(
        primary,
        SheetAction::EditDefaults(Route::new(Element::ModuleDefaults(Some("datetime".into()))))
    );
    assert_eq!(clock.notice, None);
    let rows = &clock.used_in.as_ref().expect("used in").rows;
    assert_eq!(
        rows.iter()
            .map(|row| (row.kind, row.text.as_str()))
            .collect::<Vec<_>>(),
        [
            (UsageKind::StatusBar, "top"),
            (UsageKind::Defaults, "Module defaults")
        ]
    );
    assert_eq!(
        rows[0].link.as_ref().expect("jump").select,
        Some((Zone::Start, 0))
    );
    assert_eq!(shown(&clock.lifecycle), [false; 4]);
    assert_eq!(clock.provenance, "Built into gloof");

    // Removed from the draft: the saved occurrence stays, said not saved yet, without a selection.
    model.config_mut().edit(|draft| {
        draft["surface"][0]["start"] = json!([]);
    });
    let clock = sheet(&model, LibraryTab::Modules, "datetime").expect("sheet");
    let row = &clock.used_in.as_ref().expect("used in").rows[0];
    assert!(row.pending);
    assert_eq!(row.detail.as_deref(), Some("removed, not saved yet"));
    assert_eq!(row.link.as_ref().expect("jump").select, None);

    // A built-in Module placed nowhere: one sentence and the way to place it.
    let modules = all(&model, LibraryTab::Modules);
    let unused = modules
        .iter()
        .filter(|group| group.title == "Built into gloof")
        .flat_map(|group| group.cards.iter())
        .find(|card| card.state == CardState::Unused)
        .expect("an unused built-in Module");
    let unused = sheet(&model, LibraryTab::Modules, &unused.id).expect("sheet");
    let used = unused.used_in.as_ref().expect("used in");
    assert!(used.rows.is_empty());
    assert!(
        used.empty.starts_with("Not placed in any"),
        "{}",
        used.empty
    );
    assert!(used.empty_link.is_some());
}

#[test]
fn a_module_blocks_deletion_while_the_saved_configuration_still_places_it() {
    let mut model = model();
    // Removed from the draft only: the core would still refuse (it reads the saved configuration).
    model.config_mut().edit(|draft| {
        draft["surface"][0]["end"] = json!([]);
    });
    let Offer::Blocked(reason) = sheet(&model, LibraryTab::Modules, "tides")
        .expect("sheet")
        .lifecycle
        .delete
    else {
        panic!("blocked by the saved configuration");
    };
    assert!(reason.contains("top"), "{reason}");
}

// ---------------------------------------------------------------------------------------------
// Immediate actions
// ---------------------------------------------------------------------------------------------

fn appearance_with(extra: Value) -> Value {
    let mut appearance = appearance();
    appearance["library"]["themes"]
        .as_array_mut()
        .expect("themes")
        .push(extra);
    appearance
}

#[test]
fn duplicating_a_theme_adopts_the_library_and_leaves_every_draft_alone() {
    let mut model = model();
    // Drafts of each kind, in progress.
    model.config_mut().edit(|draft| {
        draft["defaults"]["dock"]["thickness"] = json!(72);
    });
    model.open_document("my-gloof").expect("open");
    model
        .set_param_value("palette.primary.500", "#112233")
        .expect("edit");
    model.composition_mut().toggle_layer("shadows");
    model.effects_mut().edit(|content| {
        content.assignments[0]["enabled"] = json!(false);
    });
    let pending_before = model.pending_changes();
    let config_before = model.config().draft().clone();
    let theme_before = model.theme().values().clone();

    let request = model
        .package_request(&PackageAction::DuplicateTheme {
            id: "nord".into(),
            name: "Nord copy".into(),
            description: None,
        })
        .expect("request");
    assert_eq!(request.method(), "settings.theme.duplicate");
    assert_eq!(
        request.params(),
        &json!({ "theme_id": "nord", "name": "Nord copy" })
    );
    // A copy named in the dialog carries its own description.
    let named = model
        .package_request(&PackageAction::DuplicateTheme {
            id: "nord".into(),
            name: "Fjord".into(),
            description: Some("Colder".into()),
        })
        .expect("request");
    assert_eq!(
        named.params(),
        &json!({ "theme_id": "nord", "name": "Fjord", "description": "Colder" })
    );
    let response = json!({
        "status": "duplicated",
        "theme_id": "nord-copy",
        "appearance": {
            "available": true,
            "library": appearance_with(json!({
                "id": "nord-copy", "name": "Nord copy", "kind": "base", "revision": "r-copy",
                "deletable": true, "provenance": { "source": "duplicate", "item": "nord" },
                "values": {}
            }))["library"].clone()
        }
    });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &response)
        .expect("outcome")
    else {
        panic!("done");
    };
    assert!(
        done.message.contains("Duplicated “Nord” as “Nord copy”"),
        "{}",
        done.message
    );
    assert!(
        done.message.contains("Applied immediately"),
        "{}",
        done.message
    );
    assert!(done.message.contains("unsaved changes are untouched"));
    assert_eq!(done.select, Some((LibraryTab::Themes, "nord-copy".into())));
    // The library has the new Theme…
    assert_eq!(count(&model, LibraryTab::Themes), 4);
    assert_eq!(count(&model, LibraryTab::Layers), 3);
    // … and nothing else moved: same drafts, same pending changes.
    assert_eq!(model.pending_changes(), pending_before);
    assert_eq!(model.config().draft(), &config_before);
    assert_eq!(model.theme().values(), &theme_before);
    assert!(
        model.theme().is_dirty() && model.composition().is_dirty() && model.effects().is_dirty()
    );
    assert_eq!(model.theme().document_id(), Some("my-gloof"));
}

#[test]
fn deleting_a_theme_removes_its_card_and_refuses_a_blocked_one_before_any_call() {
    let mut model = model();
    let blocked = model.package_request(&PackageAction::DeleteTheme {
        id: "my-gloof".into(),
    });
    assert!(blocked.is_err(), "active: never called");
    assert!(
        model
            .package_request(&PackageAction::DeleteTheme { id: "gloof".into() })
            .is_err(),
        "protected"
    );
    let request = model
        .package_request(&PackageAction::DeleteTheme {
            id: "shadows".into(),
        })
        .expect("request");
    assert_eq!(request.method(), "settings.theme.delete");
    let mut library = appearance()["library"].clone();
    library["themes"]
        .as_array_mut()
        .expect("themes")
        .retain(|theme| theme["id"] != "shadows");
    let response = json!({
        "status": "deleted", "theme_id": "shadows", "active_theme": "my-gloof",
        "appearance": { "available": true, "library": library }
    });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &response)
        .expect("outcome")
    else {
        panic!("done");
    };
    assert!(
        done.message.starts_with("Deleted “Calm motion”"),
        "{}",
        done.message
    );
    // The layer was deleted from its own tab.
    assert_eq!(done.removed, Some((LibraryTab::Layers, "shadows".into())));
    assert_eq!(count(&model, LibraryTab::Themes), 3);
    assert_eq!(count(&model, LibraryTab::Layers), 2);
}

#[test]
fn exporting_a_theme_returns_the_file_for_the_view_to_write() {
    let mut model = model();
    let request = model
        .package_request(&PackageAction::ExportTheme { id: "nord".into() })
        .expect("request");
    assert_eq!(request.method(), "settings.theme.export");
    let response = json!({ "status": "exported", "filename": "nord.gloof-theme", "content": "name = \"Nord\"" });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &response)
        .expect("outcome")
    else {
        panic!("done");
    };
    let file = done.export.expect("file");
    assert_eq!(file.filename, "nord.gloof-theme");
    assert_eq!(file.content, b"name = \"Nord\"");
    assert_eq!(done.message, "Exported “Nord”");
    // A response with no content is an error, not an empty file.
    assert!(
        model
            .apply_package_response(&request, &json!({ "status": "exported" }))
            .is_err()
    );
}

#[test]
fn importing_a_theme_selects_it_without_activating_it() {
    let mut model = model();
    let request = model
        .package_request(&PackageAction::ImportTheme {
            content: "name = \"Dusk\"".into(),
        })
        .expect("request");
    assert_eq!(request.method(), "settings.theme.import");
    assert_eq!(request.params(), &json!({ "content": "name = \"Dusk\"" }));
    let library = appearance_with(json!({
        "id": "dusk", "name": "Dusk", "kind": "base", "revision": "r-dusk", "deletable": true,
        "provenance": { "source": "import" }, "values": {}
    }))["library"]
        .clone();
    let response = json!({ "status": "imported", "theme_id": "dusk",
        "appearance": { "available": true, "library": library } });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &response)
        .expect("outcome")
    else {
        panic!("done");
    };
    assert_eq!(done.select, Some((LibraryTab::Themes, "dusk".into())));
    assert!(done.message.contains("not active until you choose it"));
    // The active composition did not change.
    assert_eq!(
        model.library().expect("library").active_theme.as_deref(),
        Some("my-gloof")
    );
}

#[test]
fn restoring_the_original_preset_calls_the_dedicated_method_and_follows_a_clean_editor() {
    let mut model = model();
    model.open_document("nord").expect("open");
    let request = model
        .package_request(&PackageAction::RestoreTheme { id: "nord".into() })
        .expect("request");
    // A dedicated call: no more `settings.save` limited to this Theme.
    assert_eq!(request.method(), "settings.theme.restore");
    assert_eq!(request.params(), &json!({ "theme_id": "nord" }));

    let mut library = appearance()["library"].clone();
    for theme in library["themes"].as_array_mut().expect("themes") {
        if theme["id"] == "nord" {
            theme["revision"] = json!("r-nord-2");
            theme["values"] =
                json!({ "palette.primary.500": "#5e81ac", "palette.plane.surface": "#2e3440" });
        }
    }
    let response = json!({
        "status": "restored", "theme_id": "nord",
        "appearance": { "available": true, "library": library }
    });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &response)
        .expect("outcome")
    else {
        panic!("done");
    };
    assert!(
        done.message
            .contains("Restored “Nord” to its original preset")
    );
    // The clean editor follows: new revision, original values, no draft.
    assert_eq!(model.theme().revision(), Some("r-nord-2"));
    assert_eq!(
        model
            .theme()
            .values()
            .get("palette.plane.surface")
            .map(String::as_str),
        Some("#2e3440")
    );
    assert!(!model.theme().is_dirty());
    // The active composition did not change.
    assert_eq!(
        model.library().expect("library").active_theme.as_deref(),
        Some("my-gloof")
    );
    // And the sheet no longer offers restoration: the Theme equals its preset (it
    // is no longer shown at all).
    assert_eq!(
        sheet(&model, LibraryTab::Themes, "nord")
            .expect("sheet")
            .lifecycle
            .restore,
        Offer::Hidden
    );
}

#[test]
fn a_rename_alone_still_offers_the_restore() {
    let mut library = appearance()["library"].clone();
    for theme in library["themes"].as_array_mut().expect("themes") {
        if theme["id"] == "nord" {
            theme["values"] =
                json!({ "palette.primary.500": "#5e81ac", "palette.plane.surface": "#2e3440" });
            theme["name"] = json!("My Nord");
        }
    }
    let mut model = model();
    model
        .adopt_library_appearance(&json!({ "available": true, "library": library }))
        .expect("adopt");
    assert_eq!(
        sheet(&model, LibraryTab::Themes, "nord")
            .expect("sheet")
            .lifecycle
            .restore,
        Offer::Enabled
    );
}

#[test]
fn importing_an_effect_inspects_then_installs_without_consuming_the_effects_draft() {
    let mut model = model();
    // An Effects draft in progress: a modified assignment.
    model.effects_mut().edit(|content| {
        content.assignments[1]["enabled"] = json!(true);
    });
    let archive = base64_encode(b"PK-archive");
    let request = model
        .package_request(&PackageAction::ImportEffect {
            filename: "aura.gloof-effect".into(),
            archive_base64: archive.clone(),
        })
        .expect("request");
    assert_eq!(request.method(), "settings.effect.inspect");
    assert_eq!(
        request.params(),
        &json!({ "filename": "aura.gloof-effect", "archive_base64": archive })
    );
    let inspected =
        json!({ "status": "valid", "effect": { "id": "aura", "name": "Aura" }, "warnings": [] });
    let PackageOutcome::Next(save) = model
        .apply_package_response(&request, &inspected)
        .expect("outcome")
    else {
        panic!("the install is a second call");
    };
    assert_eq!(save.method(), "settings.save");
    let params = save.params();
    // The SAVED assignments go out (not those of the draft), with the Effects revision.
    assert_eq!(params["config_changed"], json!(false));
    assert_eq!(
        params["effects"]["expected_revision"],
        json!("sha256:effects-1")
    );
    assert_eq!(params["effects"]["assignments"][1]["enabled"], json!(false));
    assert_eq!(
        params["effects"]["imports"],
        json!([{ "filename": "aura.gloof-effect", "archive_base64": archive }])
    );
    assert!(params.get("config").is_none() && params.get("appearance").is_none());

    let mut installed = effects();
    installed["revision"] = json!("sha256:effects-2");
    installed["effects"].as_array_mut().expect("effects").push(
        json!({ "id": "aura", "name": "Aura", "version": "1.0.0", "targets": ["dock"],
                      "zones": ["frame"], "protected": false, "deletable": true }),
    );
    installed["import_warnings"] = json!(["Free selectors were dropped."]);
    let saved = json!({ "status": "saved", "saved": true, "revision": "sha256:config",
        "effects": installed, "restart_required": false, "issues": [] });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&save, &saved)
        .expect("outcome")
    else {
        panic!("done");
    };
    assert!(
        done.message.starts_with("Installed “Aura”"),
        "{}",
        done.message
    );
    assert!(done.message.contains("Applied immediately"));
    assert_eq!(done.select, Some((LibraryTab::Effects, "aura".into())));
    assert_eq!(done.warnings, ["Free selectors were dropped."]);
    // The baseline advanced, the draft keeps its modification and sees the new Effect.
    assert_eq!(model.effects().revision(), Some("sha256:effects-2"));
    assert!(
        model.effects().is_dirty(),
        "the draft assignment is still pending"
    );
    assert_eq!(
        model.effects().draft().assignments[1]["enabled"],
        json!(true)
    );
    assert!(
        model
            .effects()
            .draft()
            .effects
            .iter()
            .any(|effect| effect["id"] == "aura")
    );
    assert_eq!(count(&model, LibraryTab::Effects), 4);
    // Nothing stayed pending on the imports side: the archive is not in the draft.
    assert!(model.effects().imports().is_empty());
}

#[test]
fn importing_an_effect_that_is_already_installed_is_refused_after_the_inspection() {
    let mut model = model();
    let request = model
        .package_request(&PackageAction::ImportEffect {
            filename: "glow.gloof-effect".into(),
            archive_base64: "AAAA".into(),
        })
        .expect("request");
    let inspected =
        json!({ "status": "valid", "effect": { "id": "glow", "name": "Glow" }, "warnings": [] });
    let error = model
        .apply_package_response(&request, &inspected)
        .expect_err("duplicate");
    assert!(error.0.contains("already installed"), "{error}");
}

#[test]
fn deleting_an_effect_sends_the_saved_assignments_without_it_and_keeps_the_draft() {
    let mut model = model();
    model.effects_mut().edit(|content| {
        content.assignments[0]["enabled"] = json!(false);
    });
    // `pulse` is free; `glow` is disabled: free too.
    assert!(
        model
            .package_request(&PackageAction::DeleteEffect {
                id: "magnify".into()
            })
            .is_err(),
        "protected"
    );
    let request = model
        .package_request(&PackageAction::DeleteEffect { id: "glow".into() })
        .expect("request");
    assert_eq!(request.method(), "settings.save");
    let params = request.params();
    assert_eq!(params["effects"]["deletions"], json!(["glow"]));
    // The deleted Effect's assignment is no longer there; that of `magnify` is there as saved.
    assert_eq!(
        params["effects"]["assignments"],
        json!([{ "effect": "magnify", "enabled": true, "scope": { "kind": "all_docks" } }])
    );
    let mut after = effects();
    after["revision"] = json!("sha256:effects-2");
    after["effects"]
        .as_array_mut()
        .expect("effects")
        .retain(|effect| effect["id"] != "glow");
    after["assignments"] =
        json!([{ "effect": "magnify", "enabled": true, "scope": { "kind": "all_docks" } }]);
    let saved = json!({ "status": "saved", "saved": true, "revision": "sha256:config",
        "effects": after, "restart_required": false, "issues": [] });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &saved)
        .expect("outcome")
    else {
        panic!("done");
    };
    assert!(
        done.message.starts_with("Deleted “Glow”"),
        "{}",
        done.message
    );
    assert_eq!(done.removed, Some((LibraryTab::Effects, "glow".into())));
    assert_eq!(count(&model, LibraryTab::Effects), 2);
    // The Effects draft (magnify off) is still there, and no longer has an assignment for `glow`.
    assert!(model.effects().is_dirty());
    assert_eq!(
        model.effects().draft().assignments[0]["enabled"],
        json!(false)
    );
    assert!(
        model
            .effects()
            .draft()
            .assignments
            .iter()
            .all(|assignment| assignment["effect"] != "glow")
    );
}

#[test]
fn exporting_an_imported_effect_returns_its_archive_and_a_built_in_one_is_refused() {
    let mut model = model();
    assert!(
        model
            .package_request(&PackageAction::ExportEffect {
                id: "magnify".into()
            })
            .is_err(),
        "a built-in Effect has no lifecycle"
    );
    let request = model
        .package_request(&PackageAction::ExportEffect { id: "glow".into() })
        .expect("request");
    assert_eq!(request.method(), "settings.effect.export");
    assert_eq!(request.params(), &json!({ "effect_id": "glow" }));
    let archive = b"PK\x03\x04 effect.toml";
    let response = json!({ "status": "exported", "filename": "glow.gloof-effect",
        "archive_base64": base64_encode(archive) });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &response)
        .expect("outcome")
    else {
        panic!("done");
    };
    let file = done.export.expect("file");
    assert_eq!(file.filename, "glow.gloof-effect");
    assert_eq!(file.content, archive);
    assert_eq!(done.message, "Exported “Glow”");
    // An archive that is not base64 is an error, not a broken file.
    assert!(
        model
            .apply_package_response(
                &request,
                &json!({ "status": "exported", "archive_base64": "not base64!" })
            )
            .is_err()
    );
}

#[test]
fn duplicating_an_effect_adopts_the_new_library_and_keeps_the_effects_draft() {
    let mut model = model();
    // An Effects draft in progress (magnify turned off).
    model.effects_mut().edit(|content| {
        content.assignments[0]["enabled"] = json!(false);
    });
    let pending_before = model.pending_changes();
    let request = model
        .package_request(&PackageAction::DuplicateEffect {
            id: "glow".into(),
            name: "Glow copy".into(),
        })
        .expect("request");
    assert_eq!(request.method(), "settings.effect.duplicate");
    assert_eq!(
        request.params(),
        &json!({ "effect_id": "glow", "name": "Glow copy" })
    );
    let mut after = effects();
    after["revision"] = json!("sha256:effects-2");
    after["effects"]
        .as_array_mut()
        .expect("effects")
        .push(json!({
            "id": "glow-copy", "name": "Glow copy", "version": "1.0.0",
            "provenance": { "source": "duplicate", "item": "glow" },
            "targets": ["bar", "dock"], "zones": ["frame"], "protected": false, "deletable": true
        }));
    let response = json!({ "status": "duplicated", "effect_id": "glow-copy", "effects": after });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &response)
        .expect("outcome")
    else {
        panic!("done");
    };
    assert!(
        done.message.contains("Duplicated “Glow” as “Glow copy”"),
        "{}",
        done.message
    );
    assert!(done.message.contains("Applied immediately"));
    assert_eq!(done.select, Some((LibraryTab::Effects, "glow-copy".into())));
    // The library has the copy, under the core's new revision…
    assert_eq!(count(&model, LibraryTab::Effects), 4);
    assert_eq!(model.effects().revision(), Some("sha256:effects-2"));
    let copy = sheet(&model, LibraryTab::Effects, "glow-copy").expect("sheet");
    assert_eq!(copy.provenance, "by you · v1.0.0 · Duplicated from Glow");
    assert!(copy.lifecycle.export.is_enabled() && copy.lifecycle.duplicate.is_enabled());
    // … and the Effects draft is untouched.
    assert_eq!(model.pending_changes(), pending_before);
    assert_eq!(
        model.effects().draft().assignments[0]["enabled"],
        json!(false)
    );
    assert!(model.effects().is_dirty());
    // A response without the library is an error, not an empty catalog.
    assert!(
        model
            .apply_package_response(
                &request,
                &json!({ "status": "duplicated", "effect_id": "x" })
            )
            .is_err()
    );
}

#[test]
fn an_invalid_effect_is_listed_with_its_reason_and_can_be_deleted() {
    use loof_settings_model::effects::InvalidEffect;

    let mut with_invalid = effects();
    with_invalid["invalid_effects"] = json!([
        { "id": "stale", "reason": "Effect `stale` values target unknown registry token `gone`",
          "deletable": true },
        { "id": "bundled-stale", "reason": "unreadable", "deletable": false }
    ]);
    with_invalid["assignments"]
        .as_array_mut()
        .expect("assignments")
        .push(json!({ "effect": "stale", "enabled": true, "scope": { "kind": "all_docks" } }));
    let mut model = model();
    model.adopt_effects(&with_invalid);

    // The library stays available: the valid Effects are there, the invalid ones are listed.
    let draft = model.effects();
    assert!(draft.is_available());
    assert!(!draft.is_dirty());
    assert_eq!(count(&model, LibraryTab::Effects), 3);
    assert_eq!(
        draft.invalid_effects(),
        [
            InvalidEffect {
                id: "stale".into(),
                reason: "Effect `stale` values target unknown registry token `gone`".into(),
                deletable: true,
            },
            InvalidEffect {
                id: "bundled-stale".into(),
                reason: "unreadable".into(),
                deletable: false,
            },
        ]
    );

    let refused = model
        .package_request(&PackageAction::DeleteEffect {
            id: "bundled-stale".into(),
        })
        .expect_err("not deletable");
    assert!(refused.0.contains("cannot be deleted"), "{refused}");

    let request = model
        .package_request(&PackageAction::DeleteEffect { id: "stale".into() })
        .expect("request");
    let params = request.params();
    assert_eq!(params["effects"]["deletions"], json!(["stale"]));
    assert!(
        params["effects"]["assignments"]
            .as_array()
            .expect("assignments")
            .iter()
            .all(|assignment| assignment["effect"] != "stale")
    );

    let mut after = effects();
    after["revision"] = json!("sha256:effects-2");
    after["invalid_effects"] =
        json!([{ "id": "bundled-stale", "reason": "unreadable", "deletable": false }]);
    let saved = json!({ "status": "saved", "saved": true, "revision": "sha256:config",
        "effects": after, "restart_required": false, "issues": [] });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &saved)
        .expect("outcome")
    else {
        panic!("done");
    };
    assert!(
        done.message.starts_with("Deleted “stale”"),
        "{}",
        done.message
    );
    assert_eq!(model.effects().invalid_effects().len(), 1);
    assert!(
        !model.effects().is_dirty(),
        "the draft follows the new library"
    );
}

#[test]
fn an_effects_conflict_is_reported_and_blocks_further_actions() {
    let mut model = model();
    let request = model
        .package_request(&PackageAction::DeleteEffect { id: "pulse".into() })
        .expect("request");
    let conflict = json!({ "status": "conflict", "saved": false, "conflict_target": "effects",
        "current_effects_revision": "sha256:other", "issues": [] });
    let error = model
        .apply_package_response(&request, &conflict)
        .expect_err("conflict");
    assert!(error.0.contains("changed outside"), "{error}");
    assert!(
        model
            .package_request(&PackageAction::DeleteEffect { id: "pulse".into() })
            .is_err(),
        "the baseline is stale: no more action before the next snapshot"
    );
}

#[test]
fn importing_a_module_announces_no_restart_and_adopts_the_registry() {
    let mut model = model();
    // A configuration draft in progress.
    model.config_mut().edit(|draft| {
        draft["defaults"]["dock"]["thickness"] = json!(80);
    });
    let pending_before = model.pending_changes();
    let request = model
        .package_request(&PackageAction::ImportModule {
            filename: "ticker.gloof-module".into(),
            archive_base64: "AAAA".into(),
        })
        .expect("request");
    assert_eq!(request.method(), "settings.module.import");
    let mut installed = modules();
    installed["modules"].as_array_mut().expect("modules").push(
        json!({ "id": "ticker", "name": "Ticker", "version": "1.0.0",
                      "surfaces": ["bar"], "options": {}, "deletable": true }),
    );
    let response = json!({ "status": "imported", "restart_required": true,
        "modules": installed, "registry": registry_json() });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &response)
        .expect("outcome")
    else {
        panic!("done");
    };
    // The host does not run installed Modules; the message promises neither display nor
    // restart.
    assert!(
        done.message.starts_with("Installed “Ticker”"),
        "{}",
        done.message
    );
    assert!(
        done.message
            .contains("cannot display installed Modules yet"),
        "{}",
        done.message
    );
    assert!(!done.message.contains("restart"), "{}", done.message);
    assert!(
        !done.message.contains("Applied immediately"),
        "{}",
        done.message
    );
    let ticker = sheet(&model, LibraryTab::Modules, "ticker").expect("sheet");
    // Not displayed: the sheet says so in place of Edit defaults.
    assert_eq!(ticker.notice, Some(INSTALLED_MODULE_SHEET_NOTICE));
    assert_eq!(ticker.primary, None);
    assert_eq!(done.select, Some((LibraryTab::Modules, "ticker".into())));
    assert_eq!(count(&model, LibraryTab::Modules), 29);
    assert_eq!(
        model.pending_changes(),
        pending_before,
        "drafts do not move"
    );
}

#[test]
fn deleting_a_module_is_refused_while_used_and_removes_the_card_otherwise() {
    let mut model = model();
    assert!(
        model
            .package_request(&PackageAction::DeleteModule { id: "tides".into() })
            .is_err(),
        "placed in the `top` bar"
    );
    assert!(
        model
            .package_request(&PackageAction::DeleteModule {
                id: "datetime".into()
            })
            .is_err(),
        "bundled"
    );
    let request = model
        .package_request(&PackageAction::DeleteModule {
            id: "countdown".into(),
        })
        .expect("request");
    assert_eq!(request.method(), "settings.module.delete");
    assert_eq!(request.params(), &json!({ "id": "countdown" }));
    let mut remaining = modules();
    remaining["modules"]
        .as_array_mut()
        .expect("modules")
        .retain(|module| module["id"] != "countdown");
    let response = json!({ "status": "deleted", "module_id": "countdown",
        "modules": remaining, "registry": registry_json() });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &response)
        .expect("outcome")
    else {
        panic!("done");
    };
    assert!(
        done.message.starts_with("Deleted “Countdown”"),
        "{}",
        done.message
    );
    assert_eq!(
        done.removed,
        Some((LibraryTab::Modules, "countdown".into()))
    );
    assert!(model.modules().installed("countdown").is_none());
}

#[test]
fn an_unavailable_source_refuses_its_imports() {
    let model = SettingsModel::new();
    assert!(
        model
            .package_request(&PackageAction::ImportTheme {
                content: "x".into()
            })
            .is_err()
    );
    assert!(
        model
            .package_request(&PackageAction::ImportEffect {
                filename: "a.gloof-effect".into(),
                archive_base64: "AAAA".into()
            })
            .is_err()
    );
    assert!(
        model
            .package_request(&PackageAction::ImportModule {
                filename: "a.gloof-module".into(),
                archive_base64: "AAAA".into()
            })
            .is_err()
    );
}

/// Popup motion applies to the popup surfaces: its sheet says which of Flyouts, Panels and
/// Overlays, one row each, and a change of Applies to that is not saved yet shows as pending.
#[test]
fn the_sheet_of_an_effect_on_the_popup_surfaces_lists_the_presentations_it_applies_to() {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:config".to_owned(),
            config: config(),
            registry: registry_json(),
            appearance: appearance(),
            effects: json!({
                "available": true,
                "revision": "sha256:effects-1",
                "effects": [
                    { "id": "gloof-surface-motion", "name": "Popup motion", "version": "1.0.0",
                      "author": "gloof", "targets": ["surfaces"],
                      "zones": ["surfaces.motion.enter", "surfaces.motion.exit"],
                      "protected": true, "deletable": false,
                      "parameters": { "enter": { "kind": "choice", "default": "zoom",
                                                 "values": ["none", "zoom"] } } }
                ],
                "assignments": [
                    { "effect": "gloof-surface-motion", "enabled": true,
                      "scope": { "kind": "presentations", "kinds": ["flyout", "panel", "overlay"] } }
                ],
                "surfaces": [{ "id": "main-dock", "kind": "dock" }]
            }),
        })
        .expect("valid snapshot");
    let effects = all(&model, LibraryTab::Effects);
    let card = card_of(&effects, "gloof-surface-motion");
    assert_eq!(card.state, CardState::UsedInPopups(3));
    assert_eq!(card.state.label(), "Used in 3 popup kinds");
    assert_eq!(CardState::UsedInPopups(1).label(), "Used in 1 popup kind");
    assert_eq!(card.traits, ["Popup", "Launcher"]);
    let sheet = sheet(&model, LibraryTab::Effects, "gloof-surface-motion").expect("sheet");
    assert_eq!(
        detail(&sheet, "Applies to"),
        Some("Flyouts · Panels · Overlays")
    );
    let rows = &sheet.used_in.as_ref().expect("used in").rows;
    assert_eq!(
        rows.iter().map(|row| row.text.as_str()).collect::<Vec<_>>(),
        ["Flyouts", "Panels", "Overlays"]
    );
    assert!(
        rows.iter()
            .all(|row| row.kind == UsageKind::Presentations && !row.pending)
    );
    // A row opens the page of its kind of popup: `Open in Effects` opens the Effect.
    assert_eq!(
        rows[0].link.as_ref().expect("jump").destination,
        Destination::Carve(
            Selection::new(Object::Popups)
                .with_reach(loof_settings_model::carve::Reach::narrow("flyout"))
        )
    );
    // Leaving the Panels out in the draft: that row is not saved yet.
    model.effects_mut().set_scope_presentation(
        "gloof-surface-motion",
        loof_style::popup_motion::PresentationKind::Panel,
        false,
    );
    let sheet =
        loof_settings_model::catalog::sheet(&model, LibraryTab::Effects, "gloof-surface-motion")
            .expect("sheet");
    let rows = &sheet.used_in.as_ref().expect("used in").rows;
    let panels = rows
        .iter()
        .find(|row| row.text == "Panels")
        .expect("Panels");
    assert!(panels.pending, "{:?}", panels.detail);
    assert_eq!(panels.detail.as_deref(), Some("removed, not saved yet"));
    assert_eq!(rows.iter().filter(|row| !row.pending).count(), 2);
}

// ---------------------------------------------------------------------------------------------
// Setups
// ---------------------------------------------------------------------------------------------

fn setup_entries() -> Value {
    json!({
        "available": true,
        "setups": [
            { "id": "night-harbor", "name": "Night Harbor", "author": "Mira", "version": "1.2.0",
              "description": "A dark, quiet desktop.",
              "remix_of": { "id": "harbor", "name": "Harbor", "author": "Joe" },
              "bundled": false, "has_preview": true, "has_desktop": true, "has_wallpaper": true },
            { "id": "gloof-calm", "name": "Calm", "version": "1.0.0", "bundled": true,
              "has_desktop": false }
        ]
    })
}

fn analysis_of_night_harbor() -> loof_ipc::setup::SetupAnalysis {
    serde_json::from_value(json!({
        "manifest": {
            "format": 1, "id": "night-harbor", "name": "Night Harbor", "author": "Mira",
            "version": "1.2.0",
            "requires": { "config": 12 },
            "theme": { "base": { "id": "nord" }, "layers": [{ "id": "frame" }, { "id": "gone" }] },
            "effects": [{ "id": "magnify" }, { "id": "ghost" }],
            "desktop": { "surfaces": [
                { "type": "dock", "name": "left-dock", "screen": "main", "edge": "left" },
                { "type": "dock", "name": "bottom-dock", "screen": "main", "edge": "bottom" }
            ] },
            "screens": [{ "id": "main", "role": "primary" }],
            "wallpaper": { "title": "Harbor at dusk", "credit": "Sam" }
        },
        "packages": [{ "kind": "layer", "id": "gone", "source": "missing" }],
        "dropped": [{ "kind": "third_party_modules", "count": 2, "names": ["weather", "notes"] }],
        "compatibility": { "config_version": 12, "current_config_version": 12, "gloof_ok": true }
    }))
    .expect("an analysis")
}

fn model_with_setups() -> SettingsModel {
    let mut model = model();
    model.adopt_setups(&setup_entries());
    model
}

#[test]
fn setups_are_listed_yours_first_and_built_in_second_with_their_remix_line() {
    let model = model_with_setups();
    assert_eq!(count(&model, LibraryTab::Setups), 2);
    assert_eq!(
        availability(&model, LibraryTab::Setups),
        Availability::Ready
    );
    let setups = all(&model, LibraryTab::Setups);
    assert_eq!(
        setups
            .iter()
            .map(|group| (group.title, group.cards.len()))
            .collect::<Vec<_>>(),
        [("Yours", 1), ("Built into gloof", 1)]
    );
    let night = card_of(&setups, "night-harbor");
    assert_eq!(night.name, "Night Harbor");
    assert_eq!(night.version.as_deref(), Some("1.2.0"));
    assert_eq!(
        night.byline.as_deref(),
        Some("by Mira · Remix of Harbor by Joe")
    );
    assert_eq!(night.traits, ["Appearance and layout", "Wallpaper"]);
    assert_eq!(night.primary, Primary::TryOn("night-harbor".into()));
    assert_eq!(night.primary.label(), "Try on");
    assert_eq!(night.tags, [Tag::Installed]);
    // Until the core's analysis arrives, the card is a plain card.
    assert!(matches!(
        night.visual,
        Visual::Setup {
            has_preview: true,
            look: None,
            sketch: None,
            contents: None
        }
    ));

    let calm = card_of(&setups, "gloof-calm");
    assert_eq!(calm.author.as_deref(), Some("gloof"), "gloof's own");
    assert_eq!(calm.byline.as_deref(), Some("by gloof"));
    assert_eq!(calm.row_byline(), None, "the group says it");
    assert_eq!(calm.traits, ["Appearance only"]);
    assert_eq!(calm.tags, [Tag::BuiltIn]);
}

#[test]
fn an_empty_yours_group_keeps_its_sentence_and_a_search_reads_the_remix() {
    let mut model = model();
    model.adopt_setups(&json!([
        { "id": "gloof-calm", "name": "Calm", "version": "1.0.0", "bundled": true }
    ]));
    let setups = all(&model, LibraryTab::Setups);
    assert_eq!(
        setups.iter().map(|group| group.title).collect::<Vec<_>>(),
        ["Built into gloof", "Yours"]
    );
    assert_eq!(
        setups[1].empty,
        Some("Desktops you share or import appear here.")
    );

    let model = model_with_setups();
    let query = |search: &str| Query {
        search: search.to_owned(),
        usage: UsageFilter::All,
    };
    for (search, found) in [
        ("joe", 1),
        ("harbor", 1),
        ("mira", 1),
        ("calm", 1),
        ("zzz", 0),
    ] {
        let cards: usize = groups(&model, LibraryTab::Setups, &query(search))
            .iter()
            .map(|group| group.cards.len())
            .sum();
        assert_eq!(cards, found, "{search}");
    }
}

#[test]
fn the_analysis_gives_a_card_its_look_and_its_layout_sketch() {
    let mut model = model_with_setups();
    assert_eq!(
        model.setups().unanalysed().collect::<Vec<_>>(),
        ["night-harbor", "gloof-calm"]
    );
    model.adopt_setup_analysis("night-harbor", analysis_of_night_harbor());
    // An analysis of something the library does not hold is not kept.
    model.adopt_setup_analysis("stranger", analysis_of_night_harbor());
    assert_eq!(
        model.setups().unanalysed().collect::<Vec<_>>(),
        ["gloof-calm"]
    );
    let setups = all(&model, LibraryTab::Setups);
    let night = card_of(&setups, "night-harbor");
    let Visual::Setup {
        look,
        sketch,
        contents,
        ..
    } = &night.visual
    else {
        panic!("a Setup visual");
    };
    // Nord is the base, the layer `frame` is installed, `gone` is not.
    assert_eq!(look.as_ref().expect("a look").primary, 0x5e81ac);
    assert_eq!(sketch.as_ref().expect("a sketch").summary(), "2 Docks");
    // The card says what the Setup contains, in place of `Look and layout`: the Theme and the
    // layer by name, the Effects counted (the second one is not in the catalog, its name is its
    // identifier made readable), the layout by object. The layer `gone` is not installed and left
    // out, like Try on leaves it out. The wallpaper stays a word of its own.
    assert_eq!(
        night.traits,
        [
            "Theme Nord",
            "Layer Dock primary frame",
            "2 Effects",
            "2 Docks",
            "Wallpaper"
        ]
    );
    let contents = contents.as_ref().expect("what it contains");
    assert_eq!(
        contents.sentence(),
        "Theme Nord · Layer Dock primary frame · 2 Effects · 2 Docks"
    );
    assert_eq!(
        contents.names().as_deref(),
        Some("Effects: Dock magnification, Ghost")
    );
    // A Setup that is not analysed yet keeps the plain words of its entry.
    let calm = card_of(&setups, "gloof-calm");
    assert_eq!(calm.traits, ["Appearance only"]);
}

#[test]
fn a_setup_sheet_tries_on_says_what_it_holds_and_deletes_only_what_is_yours() {
    let mut model = model_with_setups();
    model.adopt_setup_analysis("night-harbor", analysis_of_night_harbor());
    let night = sheet(&model, LibraryTab::Setups, "night-harbor").expect("sheet");
    assert_eq!(
        night.primary,
        Some(SheetAction::TryOn {
            id: "night-harbor".into()
        })
    );
    assert_eq!(night.primary.as_ref().unwrap().label(), "Try on");
    assert!(!night.primary.as_ref().unwrap().navigates());
    assert_eq!(night.role.as_deref(), Some("A dark, quiet desktop."));
    assert_eq!(
        night.provenance,
        "by Mira · v1.2.0 · Remix of Harbor by Joe"
    );
    assert_eq!(detail(&night, "Theme"), Some("Nord"));
    assert_eq!(detail(&night, "Layers"), Some("Dock primary frame, gone"));
    assert_eq!(detail(&night, "Effects"), Some("Dock magnification, ghost"));
    assert_eq!(detail(&night, "Layout"), Some("2 Docks"));
    assert_eq!(detail(&night, "Wallpaper"), Some("Harbor at dusk · Sam"));
    assert_eq!(detail(&night, "Not installed"), Some("gone"));
    assert_eq!(
        detail(&night, "Not included"),
        Some("2 Modules are not included (weather, notes)")
    );
    assert_eq!(detail(&night, "Identifier"), Some("night-harbor"));
    // Sharing captures the desktop, so a Setup of the library has Delete only.
    assert_eq!(shown(&night.lifecycle), [false, false, false, true]);
    assert_eq!(night.lifecycle.delete, Offer::Enabled);

    let calm = sheet(&model, LibraryTab::Setups, "gloof-calm").expect("sheet");
    assert_eq!(calm.provenance, "Built into gloof · v1.0.0");
    assert_eq!(shown(&calm.lifecycle), [false; 4]);
    assert_eq!(
        detail(&calm, "Layout"),
        None,
        "no analysis yet: only what the snapshot says"
    );
    assert!(sheet(&model, LibraryTab::Setups, "nothing").is_none());
}

#[test]
fn importing_a_setup_adopts_its_themes_and_effects_without_touching_drafts() {
    let mut model = model_with_setups();
    model
        .config_mut()
        .edit(|config| config["defaults"]["bar"]["thickness"] = json!(50));
    let params = loof_ipc::setup::ImportParams {
        filename: "harbor.gloof-setup".into(),
        archive_base64: "AAAA".into(),
        conflict: loof_ipc::setup::Conflict::Ask,
    };
    let request = model
        .package_request(&PackageAction::ImportSetup(params))
        .expect("request");
    assert_eq!(request.method(), "settings.setup.import");
    assert_eq!(
        request.params(),
        &json!({ "filename": "harbor.gloof-setup", "archive_base64": "AAAA", "conflict": "ask" })
    );
    assert_eq!(request.action().tab(), LibraryTab::Setups);

    let mut themes = appearance()["library"].clone();
    themes["themes"].as_array_mut().unwrap().push(json!({
        "id": "harbor-accent", "name": "Harbor accent", "kind": "layer", "revision": "r-ha",
        "deletable": true, "provenance": { "source": "setup", "item": "dusk" }, "values": {}
    }));
    let mut catalog = effects();
    catalog["effects"].as_array_mut().unwrap().push(json!({
        "id": "ripple", "name": "Ripple", "targets": ["dock"], "protected": false,
        "deletable": true
    }));
    let response = json!({
        "status": "imported",
        "setup_id": "dusk",
        "installed": [
            { "kind": "layer", "id": "harbor-accent", "source": "embedded" },
            { "kind": "effect", "id": "ripple", "source": "embedded" }
        ],
        "dropped": [{ "kind": "third_party_modules", "count": 1, "names": ["notes"] }],
        "setups": [
            { "id": "dusk", "name": "Dusk", "author": "Sam", "version": "1.0.0", "has_desktop": true }
        ],
        "appearance": { "available": true, "library": themes },
        "effects": catalog
    });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &response)
        .expect("outcome")
    else {
        panic!("done");
    };
    assert!(
        done.message
            .starts_with("Added “Dusk” by Sam to your shared desktops. Applied immediately"),
        "{}",
        done.message
    );
    assert!(done.message.contains("It brought 1 Theme and 1 Effect."));
    assert!(
        done.message
            .contains("changes nothing on your desktop until you try it on")
    );
    assert_eq!(done.select, Some((LibraryTab::Setups, "dusk".into())));
    assert_eq!(done.warnings, ["1 Module is not included (notes)"]);
    // The library, the Themes and the Effects follow; the draft does not move.
    assert_eq!(count(&model, LibraryTab::Setups), 1);
    // The embedded layer is in the Layers tab, not in Themes.
    assert_eq!(count(&model, LibraryTab::Themes), 3);
    assert_eq!(count(&model, LibraryTab::Layers), 4);
    assert_eq!(count(&model, LibraryTab::Effects), 4);
    assert_eq!(model.config().draft()["defaults"]["bar"]["thickness"], 50);
    assert!(
        model.config().is_dirty() && !model.effects().is_dirty(),
        "only the user's own draft is pending"
    );
}

#[test]
fn sharing_needs_a_name_and_gives_the_archive_with_what_was_left_out() {
    let mut model = model_with_setups();
    let mut params = model.share_draft();
    assert!(params.include_desktop && !params.keep && params.wallpaper.is_none());
    assert!(
        model
            .package_request(&PackageAction::ExportSetup(params.clone()))
            .is_err(),
        "a Setup has a name"
    );
    params.name = "  My desk  ".into();
    params.keep = true;
    let request = model
        .package_request(&PackageAction::ExportSetup(params.clone()))
        .expect("request");
    assert_eq!(request.method(), "settings.setup.export");
    assert_eq!(request.params()["name"], "  My desk  ");
    assert_eq!(request.params()["keep"], true);
    assert_eq!(request.params()["include_desktop"], true);

    let response = json!({
        "status": "exported",
        "filename": "my-desk.gloof-setup",
        "archive_base64": base64_encode(b"PK-archive"),
        "left_out": [{ "kind": "pinned_items", "count": 3 }],
        "warnings": ["The wallpaper has location data."],
        "setups": [
            { "id": "my-desk", "name": "My desk", "version": "1.0.0", "has_desktop": true }
        ]
    });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &response)
        .expect("outcome")
    else {
        panic!("done");
    };
    assert_eq!(
        done.message,
        "Shared “My desk”. It is also in your shared desktops."
    );
    let file = done.export.expect("a file to write");
    assert_eq!(file.filename, "my-desk.gloof-setup");
    assert_eq!(file.content, b"PK-archive");
    assert_eq!(
        done.warnings,
        [
            "Pinned items are not included",
            "The wallpaper has location data."
        ]
    );
    assert_eq!(count(&model, LibraryTab::Setups), 1, "kept in the library");

    // A garbled archive is an error, not a file.
    let broken = json!({ "status": "exported", "filename": "x", "archive_base64": "not base64!" });
    assert!(model.apply_package_response(&request, &broken).is_err());
}

#[test]
fn deleting_a_setup_is_refused_for_a_built_in_one_and_removes_a_yours() {
    let mut model = model_with_setups();
    assert!(
        model
            .package_request(&PackageAction::DeleteSetup {
                id: "gloof-calm".into()
            })
            .is_err(),
        "a Setup that ships with gloof stays"
    );
    assert!(
        model
            .package_request(&PackageAction::DeleteSetup { id: "nope".into() })
            .is_err()
    );
    let request = model
        .package_request(&PackageAction::DeleteSetup {
            id: "night-harbor".into(),
        })
        .expect("request");
    assert_eq!(request.method(), "settings.setup.delete");
    assert_eq!(request.params(), &json!({ "id": "night-harbor" }));
    let response = json!({
        "status": "deleted",
        "setup_id": "night-harbor",
        "setups": [{ "id": "gloof-calm", "name": "Calm", "version": "1.0.0", "bundled": true }]
    });
    let PackageOutcome::Done(done) = model
        .apply_package_response(&request, &response)
        .expect("outcome")
    else {
        panic!("done");
    };
    assert!(done.message.starts_with("Deleted “Night Harbor”."));
    assert_eq!(
        done.removed,
        Some((LibraryTab::Setups, "night-harbor".into()))
    );
    assert_eq!(count(&model, LibraryTab::Setups), 1);

    // Nothing to import into a library that is not there.
    let mut offline = SettingsModel::new();
    assert!(
        offline
            .package_request(&PackageAction::ImportSetup(loof_ipc::setup::ImportParams {
                filename: "a.gloof-setup".into(),
                archive_base64: "AAAA".into(),
                conflict: loof_ipc::setup::Conflict::Ask,
            }))
            .is_err()
    );
    offline.adopt_setups(&json!({ "available": false, "reason": "No Setup library." }));
    assert_eq!(
        availability(&offline, LibraryTab::Setups),
        Availability::Unavailable("No Setup library.".into())
    );
}

#[test]
fn the_old_route_of_a_layer_leads_to_the_layers_page() {
    use loof_settings_model::carve::{Object, Selection};
    use loof_settings_model::catalog::{canonical_route, tab_of_item};
    use loof_settings_model::route::legacy::Landing;
    use loof_settings_model::route::{Element, Route};

    let model = model();
    let layer = Route::from_path("library/themes/frame").expect("an old route");
    // The layer's route moves to `library/layers/frame`, the alias of the `Layers` page of the
    // column.
    assert_eq!(
        canonical_route(&model, layer.clone()).to_path(),
        "library/layers/frame"
    );
    assert_eq!(
        model.resolve_route(&layer),
        Landing::Carve(Selection::new(Object::Composition))
    );
    let landed = |route: &Route| match model.resolve_route(route) {
        Landing::Page(page) => page,
        Landing::Carve(_) => panic!("a Library page"),
    };
    // A base Theme, an unknown item and a tab without an item stay where they are.
    for path in [
        "library/themes/nord",
        "library/themes/gone",
        "library/themes",
    ] {
        let route = Route::from_path(path).expect("route");
        assert_eq!(landed(&route), route, "{path}");
    }
    assert_eq!(
        Route::from_path("library/layers").expect("route"),
        Route::new(Element::Library {
            tab: LibraryTab::Layers,
            item: None,
        })
    );
    // The layer's own route is already the canonical one; the node survives the move.
    let own = Route::from_path("library/layers/frame").expect("route");
    assert_eq!(canonical_route(&model, own.clone()), own);
    let noded = Route::from_path("library/themes/frame#details").expect("route");
    assert_eq!(canonical_route(&model, noded).node(), Some("details"));
    assert_eq!(
        tab_of_item(&model, LibraryTab::Themes, "frame"),
        LibraryTab::Layers
    );
    assert_eq!(
        tab_of_item(&model, LibraryTab::Themes, "nord"),
        LibraryTab::Themes
    );
    // Without a library there is nothing to tell: the route is kept.
    let empty = SettingsModel::new();
    let kept = Route::from_path("library/themes/frame").expect("route");
    assert_eq!(canonical_route(&empty, kept.clone()), kept);
}

/// A route may name the usage filter the Library opens on: Home's cards lead to `In use`.
#[test]
fn a_library_route_carries_its_usage_filter_in_its_path() {
    use loof_settings_model::catalog::{canonical_route, tab_route, tab_route_filtered};
    let route = tab_route_filtered(LibraryTab::Effects, UsageFilter::InUse);
    assert_eq!(route.usage(), Some(UsageFilter::InUse));
    assert_eq!(route.to_path(), "library/effects?usage=in-use");
    assert_eq!(Route::from_path(&route.to_path()), Ok(route.clone()));
    // With a node, the filter comes first and the node last.
    let noded = route.clone().with_node("details");
    assert_eq!(noded.to_path(), "library/effects?usage=in-use#details");
    assert_eq!(Route::from_path(&noded.to_path()), Ok(noded));
    // A route without a filter keeps its path, and is not the filtered one.
    let plain = tab_route(LibraryTab::Effects);
    assert_eq!(plain.usage(), None);
    assert_eq!(plain.to_path(), "library/effects");
    assert_ne!(plain, route);
    // An unknown filter or query is refused.
    assert!(Route::from_path("library/effects?usage=nope").is_err());
    assert!(Route::from_path("library/effects?other=in-use").is_err());
    // The canonical form keeps the filter.
    let model = model();
    assert_eq!(canonical_route(&model, route.clone()), route);
}

/// What leads to Carve says so in Settings and keeps its old words in the panel of Carve.
#[test]
fn what_leads_to_carve_says_carve_this_in_settings_and_keeps_its_words_in_the_panel() {
    use loof_settings_model::catalog::carve_this;
    assert_eq!(carve_this(LibraryTab::Themes), Some("Open in Theme"));
    assert_eq!(carve_this(LibraryTab::Layers), Some("Open in Theme"));
    assert_eq!(carve_this(LibraryTab::Effects), Some("Open in Effects"));
    assert_eq!(carve_this(LibraryTab::Modules), Some("Customize Module"));
    assert_eq!(carve_this(LibraryTab::Setups), None);

    let model = model();
    let gloof = sheet(&model, LibraryTab::Themes, "gloof").expect("sheet");
    let customize = gloof.primary.expect("primary");
    // A Theme or a layer opens on the page `Theme`, from the panel too (owner's decision of 6 Dec).
    assert_eq!(
        customize.label_in(LibraryTab::Themes, false),
        "Open in Theme"
    );
    assert_eq!(
        customize.label_in(LibraryTab::Themes, true),
        "Open in Theme"
    );
    assert_eq!(
        customize.label_in(LibraryTab::Layers, false),
        "Open in Theme"
    );
    assert_eq!(
        customize.label_in(LibraryTab::Effects, false),
        "Open in Effects"
    );
    assert_eq!(
        customize.label_in(LibraryTab::Effects, true),
        "Open in Effects"
    );

    let clock = sheet(&model, LibraryTab::Modules, "datetime").expect("sheet");
    let defaults = clock.primary.expect("primary");
    assert_eq!(
        defaults.label_in(LibraryTab::Modules, false),
        "Customize Module"
    );
    assert_eq!(
        defaults.label_in(LibraryTab::Modules, true),
        "Edit defaults"
    );

    // The pencil of a row: the same words, from the panel too for a Theme.
    let themes = groups(&model, LibraryTab::Themes, &Query::default());
    let card = themes
        .iter()
        .flat_map(|group| &group.cards)
        .find(|card| card.id == "gloof")
        .expect("card");
    assert_eq!(card.primary.edit_words(card.tab, false), "Open in Theme");
    assert_eq!(card.primary.edit_words(card.tab, true), "Open in Theme");
    // Details and Try on are not carved: their words do not change.
    assert_eq!(
        Primary::Details.edit_words(LibraryTab::Modules, false),
        "Details"
    );
    assert_eq!(
        SheetAction::TryOn { id: "x".into() }.label_in(LibraryTab::Setups, false),
        "Try on"
    );
}
