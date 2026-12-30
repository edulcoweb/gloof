//! The Setups tab: the whole desktops of the library (`setups` projection of the snapshot), the
//! ones gloof ships and the ones the user kept or imported.
//!
//! A Setup is not edited here, nor in Appearance: it is **tried on** (a draft of the desktop, with
//! `Keep` and `Go back`, see [`crate::setup`]), shared and remixed. Importing, exporting and
//! deleting go through `settings.setup.*` and apply right away, outside the draft, like the other
//! packages ([`super::actions`]).
//!
//! What a card draws (the look, the layout sketch) is not in the snapshot, which lists identities
//! only: it comes from the analysis the core gives for a Setup of the library
//! (`settings.setup.inspect`), which the view asks for the Setups it shows and hands to
//! [`SetupLibrary::adopt_analysis`]. A card without its analysis yet is a plain card.

use std::collections::BTreeMap;

use loof_ipc::setup::{PackageSource, SetupAnalysis, SetupEntry};
use serde_json::Value;

use super::preview::ThemePreview;
use super::{
    Availability, BUILT_INTO_GLOOF, Card, CardState, Group, Lifecycle, Offer, Primary, Query,
    Sheet, SheetAction, Tag, Visual, by_author, join_names, provenance_line,
};
use crate::engine::Values;
use crate::route::LibraryTab;
use crate::setup::{LayoutSketch, dropped_sentence};
use crate::setup_contents::SetupContents;
use crate::state::SettingsModel;

/// The `setups` projection of the snapshot: availability and the Setups of the library, with the
/// analyses the view asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetupLibrary {
    available: bool,
    reason: String,
    entries: Vec<SetupEntry>,
    analyses: BTreeMap<String, SetupAnalysis>,
}

impl SetupLibrary {
    /// Reads the projection: either the bare list of entries, or `{ available, reason, setups }`.
    /// An entry that cannot be read is ignored, the rest of the library stays usable.
    pub fn from_value(value: &Value) -> Self {
        let (list, available, reason) = match value {
            Value::Array(_) => (Some(value), true, String::new()),
            _ => (
                value.get("setups"),
                value
                    .get("available")
                    .and_then(Value::as_bool)
                    .unwrap_or_else(|| value.get("setups").is_some()),
                value
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            ),
        };
        let entries = list
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|entry| serde_json::from_value::<SetupEntry>(entry.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        Self {
            available,
            reason,
            entries,
            analyses: BTreeMap::new(),
        }
    }

    /// The library after an import, an export that kept the Setup, or a deletion: the answers carry
    /// the list. The analyses of Setups that are still there and unchanged stay.
    pub fn adopt_entries(&mut self, entries: Vec<SetupEntry>) {
        self.available = true;
        self.reason.clear();
        let analyses = std::mem::take(&mut self.analyses);
        self.analyses = analyses
            .into_iter()
            .filter(|(id, analysis)| {
                entries
                    .iter()
                    .any(|entry| &entry.id == id && entry.version == analysis.manifest.version)
            })
            .collect();
        self.entries = entries;
    }

    /// Keeps what the core said about a Setup of the library (the look, the layout, the packages).
    pub fn adopt_analysis(&mut self, id: &str, analysis: SetupAnalysis) {
        if self.entries.iter().any(|entry| entry.id == id) {
            self.analyses.insert(id.to_owned(), analysis);
        }
    }

    pub fn is_available(&self) -> bool {
        self.available
    }

    pub fn reason(&self) -> &str {
        &self.reason
    }

    pub fn entries(&self) -> &[SetupEntry] {
        &self.entries
    }

    pub fn entry(&self, id: &str) -> Option<&SetupEntry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    pub fn analysis(&self, id: &str) -> Option<&SetupAnalysis> {
        self.analyses.get(id)
    }

    /// The Setups whose analysis the view has yet to ask for (`settings.setup.inspect` with the
    /// id).
    pub fn unanalysed(&self) -> impl Iterator<Item = &str> {
        self.entries
            .iter()
            .map(|entry| entry.id.as_str())
            .filter(|id| !self.analyses.contains_key(*id))
    }
}

pub(super) fn availability(model: &SettingsModel) -> Availability {
    let setups = model.setups();
    if setups.is_available() {
        Availability::Ready
    } else if setups.reason().is_empty() {
        Availability::Unavailable("The shared desktops could not be opened.".to_owned())
    } else {
        Availability::Unavailable(setups.reason().to_owned())
    }
}

pub(super) fn count(model: &SettingsModel) -> usize {
    model.setups().entries().len()
}

fn author_of(entry: &SetupEntry) -> Option<String> {
    entry
        .author
        .clone()
        .filter(|author| !author.is_empty())
        .or_else(|| entry.bundled.then(|| "gloof".to_owned()))
}

/// « Remix of Harbor by Joe ».
pub fn remix_text(remix: &loof_ipc::setup::RemixOf) -> String {
    match remix.author.as_deref().filter(|author| !author.is_empty()) {
        Some(author) => format!("Remix of {} by {author}", remix.name),
        None => format!("Remix of {}", remix.name),
    }
}

/// The line under the name: the author, then the remix it is made from.
fn byline_of(entry: &SetupEntry) -> Option<String> {
    let line = provenance_line([
        author_of(entry).map(|author| by_author(&author)),
        entry.remix_of.as_ref().map(remix_text),
    ]);
    (!line.is_empty()).then_some(line)
}

/// What the card says about the Setup: what it contains, once the core has analysed it, and
/// until then what the library entry alone tells. The two do not both appear: the sentence replaces
/// `Look and layout`.
fn traits_of(entry: &SetupEntry, contents: Option<&SetupContents>) -> Vec<String> {
    let mut traits = match contents.map(SetupContents::parts) {
        Some(parts) if !parts.is_empty() => parts,
        _ => vec![
            if entry.has_desktop {
                "Appearance and layout"
            } else {
                "Appearance only"
            }
            .to_owned(),
        ],
    };
    if entry.has_wallpaper {
        traits.push("Wallpaper".to_owned());
    }
    traits
}

/// The Theme the Setup draws with: its base over the library, then its layers, as far as they are
/// installed.
fn look_of(model: &SettingsModel, analysis: &SetupAnalysis) -> Option<ThemePreview> {
    let library = model.library()?;
    let theme = &analysis.manifest.theme;
    let base = theme
        .base
        .as_ref()
        .and_then(|base| library.theme(&base.id))
        .or_else(|| library.active_base())?;
    let mut values: Values = base.values.clone();
    for layer in &theme.layers {
        if let Some(layer) = library.theme(&layer.id).filter(|entry| entry.is_layer()) {
            values.extend(
                layer
                    .values
                    .iter()
                    .map(|(id, value)| (id.clone(), value.clone())),
            );
        }
    }
    Some(ThemePreview::of_values(&values, model.registry()))
}

fn sketch_of(model: &SettingsModel, analysis: &SetupAnalysis) -> Option<LayoutSketch> {
    let manifest = &analysis.manifest;
    manifest
        .desktop
        .as_ref()
        .map(|desktop| LayoutSketch::of_desktop(model.registry(), desktop, &manifest.screens))
}

fn card(model: &SettingsModel, entry: &SetupEntry) -> Card {
    let analysis = model.setups().analysis(&entry.id);
    let trying = model
        .trying_on()
        .is_some_and(|try_on| try_on.setup().id == entry.id);
    let contents = analysis.map(|analysis| SetupContents::of(model, analysis, &[]));
    Card {
        tab: LibraryTab::Setups,
        id: entry.id.clone(),
        name: entry.name.clone(),
        version: Some(entry.version.clone()).filter(|version| !version.is_empty()),
        author: author_of(entry),
        byline: byline_of(entry),
        traits: traits_of(entry, contents.as_ref()),
        description: entry.description.clone(),
        visual: Visual::Setup {
            has_preview: entry.has_preview,
            look: analysis.and_then(|analysis| look_of(model, analysis)),
            sketch: analysis.and_then(|analysis| sketch_of(model, analysis)),
            contents,
        },
        state: if trying {
            CardState::Active("Trying on".to_owned())
        } else {
            CardState::Unused
        },
        tags: vec![if entry.bundled {
            Tag::BuiltIn
        } else {
            Tag::Installed
        }],
        primary: Primary::TryOn(entry.id.clone()),
    }
}

const YOURS: &str = "Yours";
const YOURS_HINT: &str = "kept, imported or made here";
const BUILT_IN: &str = "Built into gloof";

pub(super) fn groups(model: &SettingsModel, query: &Query) -> Vec<Group> {
    if !model.setups().is_available() {
        return Vec::new();
    }
    let mut yours = Vec::new();
    let mut built_in = Vec::new();
    for entry in model.setups().entries() {
        let card = card(model, entry);
        let remix = entry.remix_of.as_ref();
        let fields = [
            Some(entry.id.as_str()),
            Some(entry.name.as_str()),
            entry.author.as_deref(),
            entry.description.as_deref(),
            remix.map(|remix| remix.name.as_str()),
            remix.and_then(|remix| remix.author.as_deref()),
        ]
        .into_iter()
        .flatten()
        .chain(card.traits.iter().map(String::as_str));
        if !query.matches_text(fields) {
            continue;
        }
        if entry.bundled {
            built_in.push(card);
        } else {
            yours.push(card);
        }
    }
    vec![
        Group {
            section: None,
            title: YOURS,
            hint: Some(YOURS_HINT),
            cards: yours,
            empty: Some("Desktops you share or import appear here."),
        },
        Group {
            section: None,
            title: BUILT_IN,
            hint: None,
            cards: built_in,
            empty: None,
        },
    ]
}

pub(super) fn sheet(model: &SettingsModel, id: &str) -> Option<Sheet> {
    let entry = model.setups().entry(id)?;
    let card = card(model, entry);
    let analysis = model.setups().analysis(id);

    let mut details = vec![("Version".to_owned(), entry.version.clone())];
    if let Some(analysis) = analysis {
        let manifest = &analysis.manifest;
        if let Some(base) = &manifest.theme.base {
            details.push(("Theme".to_owned(), theme_name(model, &base.id)));
        }
        if !manifest.theme.layers.is_empty() {
            let names: Vec<String> = manifest
                .theme
                .layers
                .iter()
                .map(|layer| theme_name(model, &layer.id))
                .collect();
            details.push(("Layers".to_owned(), join_names(&names)));
        }
        if !manifest.effects.is_empty() {
            let names: Vec<String> = manifest
                .effects
                .iter()
                .map(|effect| effect_name(model, &effect.id))
                .collect();
            details.push(("Effects".to_owned(), join_names(&names)));
        }
        details.push((
            "Layout".to_owned(),
            match sketch_of(model, analysis) {
                Some(sketch) => sketch.summary(),
                None => "None: it changes the look only".to_owned(),
            },
        ));
        if let Some(wallpaper) = &manifest.wallpaper {
            let text = provenance_line([
                wallpaper.title.clone(),
                wallpaper.credit.clone(),
                wallpaper
                    .embedded_file
                    .is_some()
                    .then(|| "included".to_owned()),
            ]);
            if !text.is_empty() {
                details.push(("Wallpaper".to_owned(), text));
            }
        }
        let needs: Vec<String> = analysis
            .missing()
            .map(|package| package.id.clone())
            .collect();
        if !needs.is_empty() {
            details.push(("Not installed".to_owned(), join_names(&needs)));
        }
        // What the archive embeds comes with it.
        let embedded = analysis
            .packages
            .iter()
            .filter(|package| package.source == PackageSource::Embedded)
            .count();
        if embedded > 0 {
            details.push((
                "Brings".to_owned(),
                match embedded {
                    1 => "1 Theme or Effect of its own".to_owned(),
                    count => format!("{count} Themes and Effects of its own"),
                },
            ));
        }
        for dropped in &analysis.dropped {
            details.push(("Not included".to_owned(), dropped_sentence(dropped)));
        }
    }
    details.push(("Identifier".to_owned(), id.to_owned()));

    let trying = model
        .trying_on()
        .is_some_and(|try_on| try_on.setup().id == id);
    let delete = if entry.bundled {
        Offer::Hidden
    } else if trying {
        Offer::Blocked("You are trying it on. Keep it or go back first.".to_owned())
    } else {
        Offer::Enabled
    };
    let provenance = if entry.bundled {
        provenance_line([
            Some(BUILT_INTO_GLOOF.to_owned()),
            Some(format!("v{}", entry.version)),
        ])
    } else {
        provenance_line([
            author_of(entry).map(|author| by_author(&author)),
            Some(format!("v{}", entry.version)),
            entry.remix_of.as_ref().map(remix_text),
        ])
    };
    Some(Sheet {
        role: super::role_of(entry.description.as_deref(), &card.traits),
        primary: Some(SheetAction::TryOn { id: id.to_owned() }),
        secondary: None,
        notice: None,
        used_in: None,
        details,
        lifecycle: Lifecycle {
            // Exporting is `Share`: it captures the desktop as it is saved, not a Setup of the
            // library, so the sheet has no Export of its own.
            export: Offer::Hidden,
            duplicate: Offer::Hidden,
            restore: Offer::Hidden,
            delete,
        },
        provenance,
        card,
    })
}

fn theme_name(model: &SettingsModel, id: &str) -> String {
    model
        .library()
        .and_then(|library| library.theme(id))
        .map_or_else(|| id.to_owned(), |entry| entry.name.clone())
}

fn effect_name(model: &SettingsModel, id: &str) -> String {
    model
        .effects()
        .baseline()
        .effects
        .iter()
        .find(|effect| effect["id"] == id)
        .and_then(|effect| effect["name"].as_str())
        .map_or_else(|| id.to_owned(), str::to_owned)
}
