//! The Effects tab: the catalog of installed Effects (`effects` projection of the snapshot). The
//! Library manages their presence (import, export, duplicate, delete); activation, scope and
//! parameters live on the page of the Effect in Carve (primary action **Customize**). Importing and
//! deleting go through `settings.save`, exporting and duplicating through their dedicated RPCs;
//! everything applies right away, outside the draft: see [`super::actions`].

use std::collections::BTreeSet;

use loof_style::popup_motion::PresentationKind;
use serde_json::Value;

use super::{
    Availability, Card, CardState, Destination, Group, Lifecycle, Offer, Primary, Query, Sheet,
    SheetAction, Tag, Usage, UsageKind, UsageLink, UsedIn, Visual, join_names, surface_label,
};
use crate::carve::{Object, Selection};
use crate::route::{Element, InstanceTab, LibraryTab, ObjectTarget, Route};
use crate::state::SettingsModel;

pub(super) fn availability(model: &SettingsModel) -> Availability {
    let effects = model.effects();
    if effects.is_available() {
        Availability::Ready
    } else if effects.unavailable_reason().is_empty() {
        Availability::Unavailable(
            "The Effect library could not be opened. Your theme stays as it is.".to_owned(),
        )
    } else {
        Availability::Unavailable(effects.unavailable_reason().to_owned())
    }
}

pub(super) fn count(model: &SettingsModel) -> usize {
    model.effects().baseline().effects.len()
}

fn text<'a>(effect: &'a Value, key: &str) -> Option<&'a str> {
    effect
        .get(key)
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
}

fn strings(effect: &Value, key: &str) -> Vec<String> {
    effect
        .get(key)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The tags of an Effect on its card: where its motion plays, in the words of the desktop,
/// `Dock`, `Bar`, `Popup` and `Launcher`. An Effect of the popup surfaces carries the last two: the
/// Launcher is an Overlay, which the word `Popup` alone does not say. They are search targets too.
pub(crate) fn tags_of(targets: &[String]) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for target in targets {
        let words: &[&str] = match target.as_str() {
            "dock" => &["Dock"],
            "bar" => &["Bar"],
            "surfaces" => &["Popup", "Launcher"],
            "notification_panel" => &["Notification panel"],
            _ => &[],
        };
        for word in words {
            if !tags.iter().any(|tag| tag == word) {
                tags.push((*word).to_owned());
            }
        }
    }
    tags
}

fn is_protected(effect: &Value) -> bool {
    effect.get("protected").and_then(Value::as_bool) == Some(true)
}

/// What precedes the name of a Presentation (`flyout`, `panel`, `overlay`) among the places an Effect
/// is applied to, so that none is taken for an instance of the same name.
const POPUP_PREFIX: &str = "popup:";

/// The surfaces targeted by the assignment (`effectSurfaces` of the old Settings), or `0` if it
/// is disabled.
pub(crate) fn applied_surfaces(
    effect: &Value,
    assignment: &Value,
    surfaces: &[Value],
) -> Vec<String> {
    if assignment.get("enabled").and_then(Value::as_bool) == Some(false) {
        return Vec::new();
    }
    let targets = strings(effect, "targets");
    let eligible: Vec<(&str, &str)> = surfaces
        .iter()
        .filter_map(|surface| Some((surface["id"].as_str()?, surface["kind"].as_str()?)))
        .filter(|(_, kind)| targets.iter().any(|target| target == kind))
        .collect();
    let scope = &assignment["scope"];
    let ids = |kinds: &[&str]| -> Vec<String> {
        eligible
            .iter()
            .filter(|(_, kind)| kinds.contains(kind))
            .map(|(id, _)| (*id).to_owned())
            .collect()
    };
    match scope["kind"].as_str().unwrap_or("") {
        "all_bars" => ids(&["bar"]),
        "all_docks" => ids(&["dock"]),
        "all_surfaces" => ids(&["bar", "dock"]),
        "all_notification_panels" => {
            if targets.iter().any(|target| target == "notification_panel") {
                vec!["notification panel".to_owned()]
            } else {
                Vec::new()
            }
        }
        // The Presentations share the one surface of the PopupHost, but each is a place of its own
        // in « Used in »: `popup:flyout`, `popup:panel`, `popup:overlay`, in that order.
        "presentations" => {
            if !targets.iter().any(|target| target == "surfaces") {
                return Vec::new();
            }
            let chosen: BTreeSet<&str> = scope["kinds"]
                .as_array()
                .map(|list| list.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            PresentationKind::ALL
                .into_iter()
                .filter(|kind| chosen.contains(kind.name()))
                .map(|kind| format!("{POPUP_PREFIX}{}", kind.name()))
                .collect()
        }
        // `surfaces`, and `per_kind`: every Bar or every Dock in `all`, plus the `ids`.
        _ => {
            let wanted: BTreeSet<&str> = scope["ids"]
                .as_array()
                .map(|list| list.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let every: BTreeSet<&str> = scope["all"]
                .as_array()
                .map(|list| list.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            eligible
                .iter()
                .filter(|(id, kind)| wanted.contains(id) || every.contains(kind))
                .map(|(id, _)| (*id).to_owned())
                .collect()
        }
    }
}

/// The objects where the Effect is applied according to `assignments` (saved or from the draft).
fn applied_in(effect: &Value, assignments: &[Value], surfaces: &[Value]) -> Vec<String> {
    let id = effect["id"].as_str().unwrap_or("");
    assignments
        .iter()
        .filter(|assignment| assignment["effect"] == id)
        .flat_map(|assignment| applied_surfaces(effect, assignment, surfaces))
        .collect()
}

fn card(model: &SettingsModel, effect: &Value) -> Option<Card> {
    let id = text(effect, "id")?;
    let baseline = model.effects().baseline();
    // An Effect of the Theme has no assignment of its own: where it plays is what the
    // Theme and the layers compose.
    let catalog = model.effects_catalog();
    let applied = match catalog
        .effect(id)
        .filter(|_| model.theme_effect_node(id).is_some())
    {
        Some(info) => {
            let assignment = model.effect_assignment(info);
            if assignment.enabled {
                catalog
                    .effect_surfaces(info, &assignment)
                    .into_iter()
                    .map(|surface| {
                        if surface.virtual_surface {
                            format!("{POPUP_PREFIX}{}", surface.id.trim_end_matches('s'))
                        } else {
                            surface.id
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            }
        }
        None => applied_in(effect, &baseline.assignments, &baseline.surfaces),
    };
    let state = if applied.is_empty() {
        CardState::Unused
    } else if applied.iter().all(|place| place.starts_with(POPUP_PREFIX)) {
        CardState::UsedInPopups(applied.len())
    } else {
        CardState::UsedIn(applied.len())
    };
    let protected = is_protected(effect);
    let author = text(effect, "author")
        .map(str::to_owned)
        .or_else(|| protected.then(|| "gloof".to_owned()));
    Some(Card {
        tab: LibraryTab::Effects,
        id: id.to_owned(),
        name: text(effect, "name").unwrap_or(id).to_owned(),
        version: text(effect, "version").map(str::to_owned),
        author: author.clone(),
        byline: author.map(|author| format!("by {author}")),
        traits: tags_of(&strings(effect, "targets")),
        description: None,
        visual: Visual::Effect {
            targets: strings(effect, "targets"),
        },
        state,
        tags: vec![if protected {
            Tag::BuiltIn
        } else {
            Tag::Installed
        }],
        primary: Primary::Customize(Destination::Carve(Selection::new(Object::effect(
            id.to_owned(),
        )))),
    })
}

pub(super) fn groups(model: &SettingsModel, query: &Query) -> Vec<Group> {
    if !model.effects().is_available() {
        return Vec::new();
    }
    let mut imported = Vec::new();
    let mut built_in = Vec::new();
    for effect in &model.effects().baseline().effects {
        let targets = strings(effect, "targets");
        let zones = strings(effect, "zones");
        let tags = tags_of(&targets);
        let fields = [
            text(effect, "id"),
            text(effect, "name"),
            text(effect, "description"),
            text(effect, "author"),
        ]
        .into_iter()
        .flatten()
        .chain(targets.iter().map(String::as_str))
        .chain(tags.iter().map(String::as_str))
        .chain(zones.iter().map(String::as_str));
        if !query.matches_text(fields) {
            continue;
        }
        let Some(card) = card(model, effect) else {
            continue;
        };
        if is_protected(effect) {
            built_in.push(card);
        } else {
            imported.push(card);
        }
    }
    vec![
        Group {
            section: None,
            title: "Imported",
            hint: Some("Effects imported from a .gloof-effect package."),
            cards: imported,
            empty: None,
        },
        Group {
            section: None,
            title: "Built into gloof",
            hint: None,
            cards: built_in,
            empty: None,
        },
    ]
}

pub(super) fn sheet(model: &SettingsModel, id: &str) -> Option<Sheet> {
    let baseline = model.effects().baseline();
    let effect = baseline.effects.iter().find(|effect| effect["id"] == id)?;
    let card = card(model, effect)?;
    let targets = strings(effect, "targets");
    let zones = strings(effect, "zones");
    let hooks = strings(effect, "module_hooks");
    let related = strings(effect, "related_modules");

    let mut compatibility = Vec::new();
    compatibility.push((
        "Applies to".to_owned(),
        if targets.is_empty() {
            "No render target declared".to_owned()
        } else {
            targets
                .iter()
                .map(|target| surface_label(target))
                .collect::<Vec<_>>()
                .join(" · ")
        },
    ));
    if !zones.is_empty() {
        compatibility.push(("Zones".to_owned(), zones.join(" · ")));
    }
    if !hooks.is_empty() {
        compatibility.push(("Module hooks".to_owned(), hooks.join(" · ")));
    }
    let parameter_count = effect
        .get("parameters")
        .and_then(Value::as_object)
        .map_or(0, serde_json::Map::len);
    compatibility.push((
        "Parameters".to_owned(),
        match parameter_count {
            0 => "None".to_owned(),
            1 => "1 parameter".to_owned(),
            count => format!("{count} parameters"),
        },
    ));

    let related_names: Vec<String> = related
        .iter()
        .map(|module| {
            model
                .modules()
                .installed(module)
                .map(|installed| installed.name.clone())
                .or_else(|| {
                    model
                        .config_schema()
                        .module_definition(module)
                        .map(|definition| definition.label.clone())
                })
                .unwrap_or_else(|| module.clone())
        })
        .collect();
    if !related_names.is_empty() {
        compatibility.push(("Works with".to_owned(), join_names(&related_names)));
    }
    compatibility.push(("Identifier".to_owned(), id.to_owned()));

    // Used in: each object the saved assignment reaches, then what the draft changes.
    let applied = applied_in(effect, &baseline.assignments, &baseline.surfaces);
    let draft = model.effects().draft();
    let drafted = applied_in(effect, &draft.assignments, &draft.surfaces);
    let customize = Destination::Carve(Selection::new(Object::effect(id.to_owned())));
    let open_effect = format!("Open {}", text(effect, "name").unwrap_or(id));
    let kind_of = |surface: &str| -> Option<String> {
        baseline
            .surfaces
            .iter()
            .chain(draft.surfaces.iter())
            .find(|candidate| candidate["id"] == surface)
            .and_then(|candidate| candidate["kind"].as_str())
            .map(str::to_owned)
    };
    // A Status bar or a Dock opens on its Appearance tab, where its Effects are; the notification
    // panel has no page of its own, so its row opens the Effect.
    let row = |surface: &str| -> Usage {
        if let Some(kind) = surface.strip_prefix(POPUP_PREFIX) {
            let label = match kind {
                "flyout" => "Flyouts",
                "panel" => "Panels",
                _ => "Overlays",
            };
            // The page of that kind of popup, where the Effect plays: `Open in Effects` already
            // opens the Effect itself.
            let page = Selection::new(Object::Popups).with_reach(crate::carve::Reach::narrow(kind));
            return Usage::new(UsageKind::Presentations, label).link(UsageLink::new(
                format!("Open {label}"),
                Destination::Carve(page),
            ));
        }
        let instance = Some(ObjectTarget::Instance {
            name: surface.to_owned(),
            tab: InstanceTab::Appearance,
        });
        let open = format!("Open {surface}");
        match kind_of(surface).as_deref() {
            Some("bar") => Usage::new(UsageKind::StatusBar, surface).link(UsageLink::new(
                open,
                Route::new(Element::StatusBars(instance)),
            )),
            Some("dock") => Usage::new(UsageKind::Dock, surface)
                .link(UsageLink::new(open, Route::new(Element::Docks(instance)))),
            _ => Usage::new(UsageKind::NotificationPanel, "Notification panel")
                .link(UsageLink::new(open_effect.clone(), customize.clone())),
        }
    };
    let mut rows: Vec<Usage> = Vec::new();
    for surface in &applied {
        let line = row(surface);
        rows.push(if drafted.contains(surface) {
            line
        } else {
            line.pending("removed, not saved yet")
        });
    }
    for surface in drafted.iter().filter(|surface| !applied.contains(surface)) {
        rows.push(row(surface).pending("added, not saved yet"));
    }

    let imported = !is_protected(effect);
    let delete = if !imported || effect.get("deletable").and_then(Value::as_bool) == Some(false) {
        Offer::Hidden
    } else if !applied.is_empty() || !drafted.is_empty() {
        Offer::Blocked("Applied to your objects. Turn it off and save first.".to_owned())
    } else if model.effects().revision().is_none() {
        Offer::Blocked("The Effect library is not loaded from the core yet.".to_owned())
    } else {
        Offer::Enabled
    };
    // An imported Effect is exported and duplicated like a Theme; a built-in one has no
    // lifecycle at all.
    let package = if imported {
        Offer::Enabled
    } else {
        Offer::Hidden
    };
    Some(Sheet {
        role: super::role_of(text(effect, "description"), &[]),
        primary: Some(SheetAction::Customize(customize.clone())),
        secondary: None,
        notice: None,
        used_in: Some(UsedIn {
            rows,
            empty: "Not applied to any object.".to_owned(),
            empty_link: Some(UsageLink::new(open_effect, customize)),
        }),
        details: compatibility,
        lifecycle: Lifecycle {
            export: package.clone(),
            duplicate: package,
            restore: Offer::Hidden,
            delete,
        },
        provenance: provenance_of(model, effect),
        card,
    })
}

/// The provenance line of an Effect: « Built into gloof · v1.0.0 », « by Mira K. · v0.3.0 ·
/// Imported from a file », « by you · v1.0.0 · Duplicated from Aura ».
fn provenance_of(model: &SettingsModel, effect: &Value) -> String {
    let version = text(effect, "version").map(|version| format!("v{version}"));
    if is_protected(effect) {
        return super::provenance_line([Some(super::BUILT_INTO_GLOOF.to_owned()), version]);
    }
    let duplicated_from = (effect["provenance"]["source"] == "duplicate").then(|| {
        let source = effect["provenance"]["item"].as_str().unwrap_or_default();
        model
            .effects()
            .baseline()
            .effects
            .iter()
            .find(|candidate| candidate["id"] == source)
            .and_then(|candidate| text(candidate, "name"))
            .unwrap_or(if source.is_empty() {
                "another Effect"
            } else {
                source
            })
            .to_owned()
    });
    let author = text(effect, "author")
        .map(str::to_owned)
        .or_else(|| duplicated_from.is_some().then(|| "you".to_owned()));
    super::provenance_line([
        author.map(|author| super::by_author(&author)),
        version,
        Some(match duplicated_from {
            Some(source) => format!("Duplicated from {source}"),
            None => "Imported from a file".to_owned(),
        }),
    ])
}
