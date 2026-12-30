//! The Themes and Layers tabs: installed base Themes, and layers (a
//! Theme is chosen, a layer is stacked, so each has its tab). The row carries
//! the usage state based on the **saved** composition (the one the core applies), and
//! deletion is also blocked as long as the composition draft or the modified document
//! uses it: a draft must never point to a deleted Theme.
//!
//! Arrangement: by provenance ("Yours", then "Built into gloof"),
//! inside the tab of the type. The preview and traits line come from the Theme's real tokens
//! ([`super::preview`]).

use std::collections::BTreeSet;

use super::preview::{LayerReach, ThemePreview, layer_trait_line, theme_traits};
use super::{
    Availability, Card, CardState, Destination, Group, Lifecycle, Offer, Primary, Query, Section,
    Sheet, SheetAction, Tag, Usage, UsageKind, UsageLink, UsedIn, Visual,
};
use crate::carve::Selection;
use crate::engine::Values;
use crate::library::ThemeEntry;
use crate::route::LibraryTab;
use crate::state::SettingsModel;

pub(super) fn availability(model: &SettingsModel) -> Availability {
    if model.library().is_some() {
        Availability::Ready
    } else if model.library_error().is_empty() {
        Availability::Unavailable(
            "The Theme library is not available. The current CSS remains untouched.".into(),
        )
    } else {
        Availability::Unavailable(model.library_error().to_owned())
    }
}

/// The items of a tab: the base Themes, or the layers.
fn belongs(tab: LibraryTab, theme: &ThemeEntry) -> bool {
    theme.is_layer() == (tab == LibraryTab::Layers)
}

pub(super) fn count(model: &SettingsModel, tab: LibraryTab) -> usize {
    model.library().map_or(0, |library| {
        library
            .themes
            .iter()
            .filter(|theme| belongs(tab, theme))
            .count()
    })
}

fn customize(id: &str) -> Primary {
    Primary::Customize(Destination::Theme(id.to_owned()))
}

/// The author displayed: the package's, "you" for a copy or a local import.
fn author_of(theme: &ThemeEntry) -> Option<String> {
    theme
        .author
        .clone()
        .filter(|author| !author.is_empty())
        .or_else(|| {
            theme
                .provenance
                .as_ref()
                .filter(|provenance| matches!(provenance.source.as_str(), "duplicate" | "import"))
                .map(|_| "you".to_owned())
        })
}

fn state_of(model: &SettingsModel, theme: &ThemeEntry) -> CardState {
    let Some(library) = model.library() else {
        return CardState::Unused;
    };
    if theme.is_layer() {
        match library.active_layers.iter().position(|id| id == &theme.id) {
            Some(position) => CardState::Active(format!("Active · layer {}", position + 1)),
            None => CardState::Unused,
        }
    } else if library.active_theme.as_deref() == Some(theme.id.as_str()) {
        CardState::Active("Active · base".to_owned())
    } else {
        CardState::Unused
    }
}

/// A Theme shipped with gloof: the fallback one, or a bundled preset.
fn is_built_in(theme: &ThemeEntry) -> bool {
    theme.is_shipped()
}

/// The line under the name: the author ("by Mira K.", or as is if it describes itself, like
/// "Nord / gloof adaptation"), then the provenance when it says something ("created from
/// Gloof", "imported", "the factory Theme").
fn byline_of(model: &SettingsModel, theme: &ThemeEntry) -> Option<String> {
    let author = author_of(theme).map(|author| {
        if author.contains('/') {
            author
        } else {
            format!("by {author}")
        }
    });
    let origin = if theme.undeletable {
        Some("the factory Theme".to_owned())
    } else {
        match theme.provenance.as_ref().map(|p| (p.source.as_str(), p)) {
            Some(("duplicate", provenance)) => Some(match provenance.item.as_deref() {
                Some(item) => format!(
                    "created from {}",
                    model
                        .library()
                        .and_then(|library| library.theme(item))
                        .map_or(item, |source| source.name.as_str())
                ),
                None => "created here".to_owned(),
            }),
            Some(("import", _)) => Some("imported".to_owned()),
            _ => None,
        }
    };
    match (author, origin) {
        (Some(author), Some(origin)) => Some(format!("{author} · {origin}")),
        (author, origin) => author.or(origin),
    }
}

/// The values a Theme's preview draws: its own for a base; for a layer,
/// those of the active base Theme with the layer applied.
fn preview_values(model: &SettingsModel, theme: &ThemeEntry) -> Values {
    if !theme.is_layer() {
        return theme.values.clone();
    }
    let mut values = model
        .library()
        .and_then(|library| library.active_base())
        .map(|base| base.values.clone())
        .unwrap_or_default();
    values.extend(
        theme
            .values
            .iter()
            .map(|(id, value)| (id.clone(), value.clone())),
    );
    values
}

/// The preview, traits line and accessible description of a Theme. For a base, the tone and
/// accent are not displayed (the validated line of the mockup) but the description carries them,
/// and the search reads them.
fn traits_of(model: &SettingsModel, theme: &ThemeEntry) -> (ThemePreview, Vec<String>, String) {
    let preview = ThemePreview::of_values(&preview_values(model, theme), model.registry());
    if theme.is_layer() {
        let line = layer_trait_line(&theme.values, model.registry());
        let description = format!("{}; drawn on your active base Theme", line.join(", "));
        (preview, line, description)
    } else {
        let traits = theme_traits(&preview);
        let line = traits.line.iter().map(|&word| word.to_owned()).collect();
        (preview, line, traits.description())
    }
}

fn card(model: &SettingsModel, theme: &ThemeEntry) -> Card {
    let layer = theme.is_layer();
    let (preview, traits, description) = traits_of(model, theme);
    let mut tags = Vec::new();
    if is_built_in(theme) {
        tags.push(Tag::BuiltIn);
    }
    if layer {
        tags.push(Tag::Layer);
    }
    Card {
        tab: if layer {
            LibraryTab::Layers
        } else {
            LibraryTab::Themes
        },
        id: theme.id.clone(),
        name: theme.name.clone(),
        version: theme.shown_version().map(str::to_owned),
        author: author_of(theme),
        byline: byline_of(model, theme),
        traits,
        description: Some(description),
        visual: Visual::Theme {
            preview,
            layer: layer.then(|| LayerReach::of(&theme.values)),
        },
        state: state_of(model, theme),
        tags,
        primary: customize(&theme.id),
    }
}

const LAYERS: Section = Section {
    title: "Layers",
    hint: "Each layer that is on changes a few settings on top of your theme, in order.",
    empty: Some(
        "A layer changes only a few settings, such as a wider dock or a frosted frame, on top of any theme. Import a .gloof-theme layer to add one.",
    ),
};

/// The "Yours" provenance group: created, imported or installed.
const YOURS: &str = "Yours";
const YOURS_HINT: &str = "created, imported or installed";
const BUILT_IN: &str = "Built into gloof";

pub(super) fn groups(model: &SettingsModel, tab: LibraryTab, query: &Query) -> Vec<Group> {
    let Some(library) = model.library() else {
        return Vec::new();
    };
    // [yours, shipped]
    let mut buckets: [Vec<Card>; 2] = Default::default();
    for theme in library.themes.iter().filter(|theme| belongs(tab, theme)) {
        let card = card(model, theme);
        let fields = [
            theme.id.as_str(),
            theme.name.as_str(),
            theme.author.as_deref().unwrap_or(""),
            theme.description.as_deref().unwrap_or(""),
            theme.kind.as_deref().unwrap_or(""),
            card.byline.as_deref().unwrap_or(""),
            card.description.as_deref().unwrap_or(""),
        ]
        .into_iter()
        .chain(card.traits.iter().map(String::as_str));
        if !query.matches_text(fields) {
            continue;
        }
        buckets[usize::from(is_built_in(theme))].push(card);
    }
    let [yours, built_in] = buckets;
    // The tab says the type: the Themes tab has no section, and the Layers tab keeps the one that
    // explains what a layer is.
    let section = (tab == LibraryTab::Layers).then_some(LAYERS);
    vec![
        Group {
            section,
            title: YOURS,
            hint: Some(YOURS_HINT),
            cards: yours,
            empty: Some(if tab == LibraryTab::Layers {
                "Layers you create or import appear here."
            } else {
                "Themes you create or import appear here."
            }),
        },
        Group {
            section,
            title: BUILT_IN,
            hint: None,
            cards: built_in,
            empty: None,
        },
    ]
}

/// The families of settings a document declares: "Dock", "Status bar"… from the first
/// segment of the ids of its values.
fn families(values: &Values) -> Vec<&'static str> {
    let mut seen = BTreeSet::new();
    for id in values.keys() {
        let first = id.split('.').next().unwrap_or("");
        let label = match first {
            "dock" => "Docks",
            "bar" => "Bars",
            "palette" | "shape" | "material" | "shell" => "Colors and foundations",
            "surfaces" | "surface" | "popup" | "popups" => "Surfaces",
            "" => continue,
            _ => "Other settings",
        };
        seen.insert(label);
    }
    seen.into_iter().collect()
}

/// The sheet of a base Theme or a layer: the card says which tab it lives in.
pub(super) fn sheet(model: &SettingsModel, id: &str) -> Option<Sheet> {
    let library = model.library()?;
    let theme = library.theme(id)?;
    let card = card(model, theme);
    let layer = theme.is_layer();

    let mut details = vec![
        (
            "Kind".to_owned(),
            if layer { "Theme layer" } else { "Theme" }.to_owned(),
        ),
        (
            "Works with".to_owned(),
            if layer {
                "Any theme"
            } else {
                "Stands alone: one theme is active at a time"
            }
            .to_owned(),
        ),
    ];
    let families = families(&theme.values);
    if !families.is_empty() {
        details.push(("Covers".to_owned(), families.join(" · ")));
    }
    details.push((
        "Settings it sets".to_owned(),
        theme.values.len().to_string(),
    ));
    if let Some(original) = &theme.original {
        details.push(("Original preset".to_owned(), original.name.clone()));
    }
    details.push(("Identifier".to_owned(), id.to_owned()));

    // Used in: the saved composition, and what the draft does to it.
    let composition = UsageLink::new("Open Theme", Destination::Carve(Selection::root()));
    let place = if layer {
        UsageKind::Layer
    } else {
        UsageKind::Composition
    };
    let draft = model.composition().draft();
    let in_draft = if layer {
        draft.layers.iter().any(|layer_id| layer_id == id)
    } else {
        draft.base.as_deref() == Some(id)
    };
    let in_active = card.state.is_in_use();
    let role_in = |layers: &[String]| -> String {
        if layer {
            let order = layers
                .iter()
                .position(|layer_id| layer_id == id)
                .map_or(1, |position| position + 1);
            format!("layer {order}")
        } else {
            "active theme".to_owned()
        }
    };
    let mut rows = Vec::new();
    let row = Usage::new(place, "Your desktop").link(composition.clone());
    match (in_active, in_draft) {
        (true, true) => rows.push(row.detail(role_in(&library.active_layers))),
        (true, false) => rows.push(row.pending("removed, not saved yet")),
        (false, true) => rows.push(row.pending("added, not saved yet")),
        (false, false) => {}
    }
    let editing_dirty = model.theme().is_dirty() && model.theme().document_id() == Some(id);
    if editing_dirty {
        rows.push(
            Usage::new(UsageKind::Editor, "Theme")
                .pending("unsaved changes")
                .link(UsageLink::new(
                    "Open Theme",
                    Destination::Theme(id.to_owned()),
                )),
        );
    }

    let lifecycle = Lifecycle {
        export: Offer::Enabled,
        duplicate: Offer::Enabled,
        // Restore shows only for a preset changed since it shipped.
        restore: match &theme.original {
            None => Offer::Hidden,
            Some(original)
                if original.values == theme.values
                    && original.name == theme.name
                    && original.description.clone().unwrap_or_default()
                        == theme.description.clone().unwrap_or_default() =>
            {
                Offer::Hidden
            }
            Some(_) if editing_dirty => Offer::Blocked(
                "Save or discard your unsaved changes to this Theme first.".to_owned(),
            ),
            Some(_) => Offer::Enabled,
        },
        delete: delete_offer(model, theme, editing_dirty),
    };

    // The page `Theme` previews and chooses it: the Library offers no other action on the
    // composition (owner's decision of 6 Dec).
    let primary = SheetAction::Customize(Destination::Theme(id.to_owned()));

    Some(Sheet {
        role: super::role_of(theme.description.as_deref(), &card.traits),
        primary: Some(primary),
        secondary: None,
        notice: None,
        used_in: Some(UsedIn {
            rows,
            empty: "Not part of your Theme composition.".to_owned(),
            empty_link: None,
        }),
        details,
        lifecycle,
        provenance: provenance_of(model, theme),
        card,
    })
}

/// The provenance line of a Theme: « Built into gloof · v0.1.0-beta.11 » (the release that shipped
/// it), « by Mira K. · v2.1.0 ·
/// Imported from a file », « by you · Duplicated from Gloof ».
fn provenance_of(model: &SettingsModel, theme: &ThemeEntry) -> String {
    let version = theme.shown_version().map(|version| format!("v{version}"));
    let author = author_of(theme);
    if is_built_in(theme) {
        let author = author
            .filter(|author| author != "gloof")
            .map(|author| super::by_author(&author));
        return super::provenance_line([Some(super::BUILT_INTO_GLOOF.to_owned()), author, version]);
    }
    let origin = match theme.provenance.as_ref().map(|p| (p.source.as_str(), p)) {
        Some(("duplicate", provenance)) => format!(
            "Duplicated from {}",
            provenance
                .item
                .as_deref()
                .map(|item| {
                    model
                        .library()
                        .and_then(|library| library.theme(item))
                        .map_or(item, |source| source.name.as_str())
                })
                .unwrap_or("another Theme")
        ),
        Some(("import", _)) => "Imported from a file".to_owned(),
        _ => "Created locally".to_owned(),
    };
    super::provenance_line([
        author.map(|author| super::by_author(&author)),
        version,
        Some(origin),
    ])
}

/// Deleting a Theme: never the fallback one, never the active one (the core refuses too), never
/// as long as its document has unsaved changes. A Theme the composition draft alone uses, the one
/// a click of the Library previews, can go: the draft is a preview held in memory, and whoever
/// deletes takes it out of the draft first.
fn delete_offer(model: &SettingsModel, theme: &ThemeEntry, editing_dirty: bool) -> Offer {
    if theme.undeletable {
        return Offer::Blocked(format!(
            "{} is the fallback Theme: there is always one, so it stays.",
            theme.name
        ));
    }
    let (active_base, active_layer) = model.library().map_or((false, false), |library| {
        (
            library.active_theme.as_deref() == Some(theme.id.as_str()),
            library.active_layers.iter().any(|layer| layer == &theme.id),
        )
    });
    if active_base {
        return Offer::Blocked(
            "This base Theme is active. Use another one as base and save first.".to_owned(),
        );
    }
    if active_layer {
        return Offer::Blocked("This layer is on. Turn it off and save first.".to_owned());
    }
    if editing_dirty {
        return Offer::Blocked(
            "Save or discard your unsaved changes to this Theme first.".to_owned(),
        );
    }
    if !theme.deletable {
        return Offer::Blocked("This Theme cannot be deleted.".to_owned());
    }
    Offer::Enabled
}
