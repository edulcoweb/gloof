//! The Modules tab: installed Modules (`modules` projection of the snapshot) and those gloof
//! bundles (the registry catalog). An installed Module can be deleted as long as no configuration
//! uses it; its default values are not edited here (Objects › Module defaults).

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::Value;

use super::{
    Availability, BUILT_INTO_GLOOF, Card, CardState, Group, INSTALLED_MODULE_SHEET_NOTICE,
    Lifecycle, Offer, Primary, Query, Sheet, SheetAction, Tag, Usage, UsageKind, UsageLink, UsedIn,
    Visual, by_author, join_names, provenance_line, role_of, surface_label, surfaces_of,
};
use crate::config_schema::ConfigScope;
use crate::objects::Zone;
use crate::route::{Element, InstanceTab, LibraryTab, ObjectTarget, Route};
use crate::state::SettingsModel;

/// An installed Module: the manifest the core exposes, without path or source (156).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct InstalledModule {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: Option<String>,
    pub description: Option<String>,
    /// `bar`, `dock`.
    pub surfaces: Vec<String>,
    pub topics: Vec<String>,
    /// The declared options, by key.
    pub options: serde_json::Map<String, Value>,
    pub illustration_data_uri: Option<String>,
    pub deletable: bool,
}

/// The `modules` projection of the snapshot: availability, revision and installed Modules.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModuleLibrary {
    available: bool,
    reason: String,
    revision: Option<String>,
    modules: Vec<InstalledModule>,
}

impl ModuleLibrary {
    /// Reads `{ available, reason, revision, modules }` (core snapshot or import response).
    /// An unreadable module is ignored, the rest of the catalog stays usable.
    pub fn from_value(value: &Value) -> Self {
        let modules = value
            .get("modules")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|entry| {
                        serde_json::from_value::<InstalledModule>(entry.clone()).ok()
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            // An import or deletion response does not carry `available`: it comes from an available
            // catalog.
            available: value
                .get("available")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| value.get("modules").is_some()),
            reason: value
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            revision: value
                .get("revision")
                .and_then(Value::as_str)
                .map(str::to_owned),
            modules,
        }
    }

    pub fn is_available(&self) -> bool {
        self.available
    }

    pub fn reason(&self) -> &str {
        &self.reason
    }

    pub fn revision(&self) -> Option<&str> {
        self.revision.as_deref()
    }

    pub fn modules(&self) -> &[InstalledModule] {
        &self.modules
    }

    pub fn installed(&self, id: &str) -> Option<&InstalledModule> {
        self.modules.iter().find(|module| module.id == id)
    }
}

// ---------------------------------------------------------------------------------------------
// Usage in the configuration
// ---------------------------------------------------------------------------------------------

/// A Module slot in a bar or a Dock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    /// `bar` or `dock` (value of the surface `type`).
    pub surface_type: String,
    pub surface_name: String,
    pub zone: &'static str,
    /// The declaration's position in its zone.
    pub index: usize,
}

const ZONES: [&str; 3] = ["start", "center", "end"];

fn declaration_type(declaration: &Value) -> Option<&str> {
    match declaration {
        Value::String(kind) => Some(kind),
        Value::Object(object) => object.get("type").and_then(Value::as_str),
        _ => None,
    }
}

/// Where the Module `module_type` is placed in `config`.
pub fn placements(config: &Value, module_type: &str) -> Vec<Placement> {
    let mut found = Vec::new();
    let surfaces = config.get("surface").and_then(Value::as_array);
    for surface in surfaces.into_iter().flatten() {
        let surface_type = surface.get("type").and_then(Value::as_str).unwrap_or("");
        let name = surface.get("name").and_then(Value::as_str).unwrap_or("");
        for zone in ZONES {
            let declarations = surface.get(zone).and_then(Value::as_array);
            for (index, declaration) in declarations.into_iter().flatten().enumerate() {
                if declaration_type(declaration) == Some(module_type) {
                    found.push(Placement {
                        surface_type: surface_type.to_owned(),
                        surface_name: name.to_owned(),
                        zone,
                        index,
                    });
                }
            }
        }
    }
    found
}

/// The Module types placed in the Status bars and the Docks of `config`, without duplicates: what
/// Home counts as `modules used`, and what the Library's `In use` filter lists.
pub(crate) fn placed_types(config: &Value) -> BTreeSet<String> {
    let surfaces = config.get("surface").and_then(Value::as_array);
    surfaces
        .into_iter()
        .flatten()
        .filter(|surface| {
            matches!(
                surface.get("type").and_then(Value::as_str),
                Some("bar" | "dock")
            )
        })
        .flat_map(|surface| {
            ZONES
                .into_iter()
                .filter_map(|zone| surface.get(zone)?.as_array())
        })
        .flatten()
        .filter_map(declaration_type)
        .map(str::to_owned)
        .collect()
}

/// Does the Module type have default values in `config` (`defaults.modules.<type>`)?
pub fn has_defaults(config: &Value, module_type: &str) -> bool {
    config
        .pointer("/defaults/modules")
        .and_then(Value::as_object)
        .is_some_and(|modules| modules.contains_key(module_type))
}

/// The objects that place the Module, without duplicates, in configuration order.
fn objects_using(placements: &[Placement]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    placements
        .iter()
        .filter(|placement| {
            seen.insert((
                placement.surface_type.clone(),
                placement.surface_name.clone(),
            ))
        })
        .map(|placement| {
            if placement.surface_name.is_empty() {
                placement.surface_type.clone()
            } else {
                placement.surface_name.clone()
            }
        })
        .collect()
}

/// Where a deletion is blocked from: usages in the draft **and** in the saved configuration
/// (the core refuses based on the latter), "Default settings" included.
pub fn blockers(model: &SettingsModel, module_type: &str) -> Vec<String> {
    let mut labels = Vec::new();
    for config in [model.config().draft(), model.config().baseline()] {
        for placement in placements(config, module_type) {
            let label = format!("{} · {}", display_name(&placement), placement.zone);
            if !labels.contains(&label) {
                labels.push(label);
            }
        }
        if has_defaults(config, module_type) && !labels.iter().any(|l| l == "Default settings") {
            labels.push("Default settings".to_owned());
        }
    }
    labels
}

fn display_name(placement: &Placement) -> String {
    if placement.surface_name.is_empty() {
        placement.surface_type.clone()
    } else {
        placement.surface_name.clone()
    }
}

fn placement_route(placement: &Placement) -> Option<Route> {
    let target = Some(ObjectTarget::Instance {
        name: placement.surface_name.clone(),
        tab: InstanceTab::Modules,
    });
    if placement.surface_name.is_empty() {
        return None;
    }
    match placement.surface_type.as_str() {
        "bar" => Some(Route::new(Element::StatusBars(target))),
        "dock" => Some(Route::new(Element::Docks(target))),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Cards and sheet
// ---------------------------------------------------------------------------------------------

pub(super) fn availability(model: &SettingsModel) -> Availability {
    let library = model.modules();
    if library.is_available() {
        Availability::Ready
    } else if library.reason().is_empty() {
        Availability::Unavailable(
            "The Module library has not been received from the core yet.".into(),
        )
    } else {
        Availability::Unavailable(library.reason().to_owned())
    }
}

pub(super) fn count(model: &SettingsModel) -> usize {
    entries(model).len()
}

/// A catalog Module: installed or bundled, with what the registry says about it.
struct Entry<'a> {
    id: &'a str,
    name: String,
    description: Option<String>,
    applies_to: Vec<String>,
    installed: Option<&'a InstalledModule>,
}

fn entries(model: &SettingsModel) -> Vec<Entry<'_>> {
    let library = model.modules();
    let mut entries: Vec<Entry<'_>> = model
        .config_schema()
        .modules
        .iter()
        .map(|module| {
            let installed = library.installed(&module.type_name);
            Entry {
                id: &module.type_name,
                name: installed
                    .map(|installed| installed.name.clone())
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| module.label.clone()),
                description: installed
                    .and_then(|installed| installed.description.clone())
                    .or_else(|| module.description.clone()),
                applies_to: module
                    .applies_to
                    .split(',')
                    .filter(|part| !part.is_empty())
                    .map(str::to_owned)
                    .collect(),
                installed,
            }
        })
        .collect();
    // An installed Module that the registry does not carry yet (before the next snapshot) stays
    // visible.
    for installed in library.modules() {
        if !entries.iter().any(|entry| entry.id == installed.id) {
            entries.push(Entry {
                id: &installed.id,
                name: installed.name.clone(),
                description: installed.description.clone(),
                applies_to: installed.surfaces.clone(),
                installed: Some(installed),
            });
        }
    }
    entries
}

fn card(model: &SettingsModel, entry: &Entry<'_>) -> Card {
    let objects = objects_using(&placements(model.config().draft(), entry.id));
    let saved = objects_using(&placements(model.config().baseline(), entry.id));
    let used: BTreeSet<&String> = objects.iter().chain(saved.iter()).collect();
    let state = if used.is_empty() {
        CardState::Unused
    } else {
        CardState::UsedIn(used.len())
    };
    let author = entry
        .installed
        .and_then(|installed| installed.author.clone())
        .or_else(|| entry.installed.is_none().then(|| "gloof".to_owned()));
    Card {
        tab: LibraryTab::Modules,
        id: entry.id.to_owned(),
        name: entry.name.clone(),
        version: entry.installed.map(|installed| installed.version.clone()),
        byline: author.as_ref().map(|author| format!("by {author}")),
        author,
        traits: surfaces_of(&entry.applies_to),
        description: None,
        visual: Visual::Module {
            id: entry.id.to_owned(),
            installed: entry.installed.is_some(),
        },
        state,
        tags: vec![if entry.installed.is_some() {
            Tag::Installed
        } else {
            Tag::BuiltIn
        }],
        primary: Primary::Details,
    }
}

pub(super) fn groups(model: &SettingsModel, query: &Query) -> Vec<Group> {
    if !model.modules().is_available() {
        return Vec::new();
    }
    let mut installed = Vec::new();
    let mut built_in = Vec::new();
    for entry in entries(model) {
        let topics: Vec<&str> = entry
            .installed
            .map(|installed| installed.topics.iter().map(String::as_str).collect())
            .unwrap_or_default();
        let author = entry
            .installed
            .and_then(|installed| installed.author.as_deref())
            .unwrap_or("");
        let fields = [entry.id, entry.name.as_str(), author]
            .into_iter()
            .chain(entry.description.as_deref())
            .chain(topics);
        if !query.matches_text(fields) {
            continue;
        }
        let card = card(model, &entry);
        if entry.installed.is_some() {
            installed.push(card);
        } else {
            built_in.push(card);
        }
    }
    vec![
        Group {
            section: None,
            title: "Installed",
            hint: Some("Imported from a package. Stored, but not displayed yet."),
            cards: installed,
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
    let entries = entries(model);
    let entry = entries.iter().find(|entry| entry.id == id)?;
    let card = card(model, entry);

    let applies: Vec<&str> = entry
        .applies_to
        .iter()
        .map(|kind| surface_label(kind))
        .collect();
    let option_count = match entry.installed {
        Some(installed) => installed.options.len(),
        None => model
            .config_schema()
            .params_in(ConfigScope::Module, |param| {
                param.module.as_deref() == Some(id)
            })
            .len(),
    };
    let mut details = vec![(
        "Applies to".to_owned(),
        if applies.is_empty() {
            "No compatible object declared".to_owned()
        } else {
            applies.join(" · ")
        },
    )];
    details.push((
        "Settings".to_owned(),
        match option_count {
            0 => "None".to_owned(),
            1 => "1 setting".to_owned(),
            count => format!("{count} settings"),
        },
    ));
    if let Some(installed) = entry.installed
        && !installed.topics.is_empty()
    {
        details.push(("Topics".to_owned(), installed.topics.join(" · ")));
    }
    let related: Vec<String> = model
        .effects()
        .draft()
        .effects
        .iter()
        .filter(|effect| {
            effect["related_modules"]
                .as_array()
                .is_some_and(|modules| modules.iter().any(|module| module == id))
        })
        .map(|effect| {
            effect["name"]
                .as_str()
                .or_else(|| effect["id"].as_str())
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    if !related.is_empty() {
        details.push(("Works with".to_owned(), join_names(&related)));
    }
    details.push(("Identifier".to_owned(), id.to_owned()));

    // Used in: each occurrence of the draft, which the jump selects on its page, then the saved
    // ones the draft removes, then the default settings.
    let draft = placements(model.config().draft(), id);
    let saved = placements(model.config().baseline(), id);
    let place = |placement: &Placement| {
        (
            placement.surface_type.clone(),
            placement.surface_name.clone(),
            placement.zone,
        )
    };
    let saved_places: BTreeSet<_> = saved.iter().map(place).collect();
    let draft_places: BTreeSet<_> = draft.iter().map(place).collect();
    let mut rows = Vec::new();
    for placement in &draft {
        let mut line = placement_row(placement);
        if let Some(link) = line.link.as_mut() {
            link.select = Zone::from_key(placement.zone).map(|zone| (zone, placement.index));
        }
        rows.push(if saved_places.contains(&place(placement)) {
            line
        } else {
            line.pending("added, not saved yet")
        });
    }
    let mut removed = BTreeSet::new();
    for placement in &saved {
        if !draft_places.contains(&place(placement)) && removed.insert(place(placement)) {
            rows.push(placement_row(placement).pending("removed, not saved yet"));
        }
    }
    let defaults_route = Route::new(Element::ModuleDefaults(Some(id.to_owned())));
    if has_defaults(model.config().draft(), id) || has_defaults(model.config().baseline(), id) {
        rows.push(
            Usage::new(UsageKind::Defaults, "Module defaults")
                .detail("default settings")
                .link(UsageLink::new(
                    "Open Module defaults",
                    defaults_route.clone(),
                )),
        );
    }
    let on_docks = entry.applies_to.iter().any(|kind| kind == "dock");
    let on_bars = entry.applies_to.iter().any(|kind| kind == "bar") || !on_docks;
    let (empty, empty_link) = match (entry.installed, on_bars, on_docks) {
        // It cannot be placed until a host runs it.
        (Some(_), _, _) => ("Not placed anywhere.", None),
        (None, true, true) => (
            "Not placed in any Bar or Dock.",
            Some(UsageLink::new(
                "Open Bars",
                Route::new(Element::StatusBars(None)),
            )),
        ),
        (None, false, true) => (
            "Not placed in any Dock.",
            Some(UsageLink::new(
                "Open Docks",
                Route::new(Element::Docks(None)),
            )),
        ),
        (None, _, false) => (
            "Not placed in any Bar.",
            Some(UsageLink::new(
                "Open Bars",
                Route::new(Element::StatusBars(None)),
            )),
        ),
    };

    let lifecycle = Lifecycle {
        delete: match entry.installed {
            None => Offer::Hidden,
            Some(installed) => {
                let blocked = blockers(model, id);
                if !installed.deletable {
                    Offer::Blocked("This Module cannot be deleted.".to_owned())
                } else if blocked.is_empty() {
                    Offer::Enabled
                } else {
                    Offer::Blocked(format!(
                        "Used by {}. Remove it from the configuration and save first.",
                        join_names(&blocked)
                    ))
                }
            }
        },
        ..Lifecycle::none()
    };
    // A built-in Module leads to its defaults; an installed one is not displayed: there is
    // nothing to set up yet, a notice says why.
    let (primary, notice) = match entry.installed {
        None => (Some(SheetAction::EditDefaults(defaults_route)), None),
        Some(_) => (None, Some(INSTALLED_MODULE_SHEET_NOTICE)),
    };
    let provenance = match entry.installed {
        None => BUILT_INTO_GLOOF.to_owned(),
        Some(installed) => provenance_line([
            installed.author.as_deref().map(by_author),
            Some(format!("v{}", installed.version)).filter(|version| version != "v"),
            Some("Installed from a file".to_owned()),
        ]),
    };
    Some(Sheet {
        role: role_of(entry.description.as_deref(), &[]),
        primary,
        secondary: None,
        notice,
        used_in: Some(UsedIn {
            rows,
            empty: empty.to_owned(),
            empty_link,
        }),
        details,
        lifecycle,
        provenance,
        card,
    })
}

/// A « Used in » row for one placement: the Status bar or Dock, its zone, and the jump to its
/// Modules tab.
fn placement_row(placement: &Placement) -> Usage {
    let kind = if placement.surface_type == "dock" {
        UsageKind::Dock
    } else {
        UsageKind::StatusBar
    };
    let name = display_name(placement);
    let line = Usage::new(kind, name.clone()).detail(format!("{} zone", placement.zone));
    match placement_route(placement) {
        Some(route) => line.link(UsageLink::new(format!("Open {name}"), route)),
        None => line,
    }
}
