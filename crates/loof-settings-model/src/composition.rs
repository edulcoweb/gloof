//! The composition (the `Composition` page of Carve): what the view draws, without GPUI
//! (compatibility guide R2).
//!
//! The **composition** (base Theme, ordered layers with their toggle) and the **modified
//! document** (base, layer or another installed Theme) are two distinct states. This module
//! projects the composition into display data, and carries the gestures that link the two: "Use as
//! base" of a Theme that is not in the composition.
//!
//! The layers listed are all the layers of the draft in their order of application: the ones of the
//! library, the ones that are off but keep their targets, and the ones started in this draft.
//!
//! All composition gestures touch only the **live draft** ([`CompositionDraft`]): the preview goes
//! through `settings.theme.preview`, Save sends `composition`, Discard returns to the active
//! composition. None writes anything until Save is pressed.
//!
//! [`CompositionDraft`]: crate::drafts::CompositionDraft

use crate::catalog::PreviewColors;
use crate::library::ThemeEntry;
use crate::registry::Registry;
use crate::state::SettingsModel;

/// An installed Theme, as the menus present it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeCard {
    pub id: String,
    pub name: String,
    /// « by you · v1.0.0 », « Layer · 6 settings · v2.0.0 »…
    pub detail: String,
    pub layer: bool,
    /// The four thumbnail colors (background, surface, accent, text).
    pub colors: PreviewColors,
    /// What a layer changes (`None` for a base Theme).
    pub footprint: Option<crate::catalog::LayerFootprint>,
}

/// A layer in the header list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerRow {
    pub card: ThemeCard,
    /// What it reaches, in words: `Everywhere`, or `dock-right, All Status bars`.
    pub reach: String,
    /// How many settings it holds.
    pub settings: usize,
    /// It ships with gloof: it keeps its name (it can be removed, and brought back).
    pub shipped: bool,
    /// It was started in this draft and is not in the library yet.
    pub started: bool,
    /// Position in the list, starting at 1 (the last layer wins).
    pub number: usize,
    /// The toggle: a disabled layer stays in the list.
    pub enabled: bool,
    pub can_move_up: bool,
    pub can_move_down: bool,
    /// It is the modified document.
    pub editing: bool,
}

/// The composition header: the base, its choices, the layers, and what can still be added.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompositionView {
    /// The base Theme of the draft.
    pub base: Option<ThemeCard>,
    /// The installed Themes that are not layers, in library order.
    pub base_choices: Vec<ThemeCard>,
    pub layers: Vec<LayerRow>,
    /// The installed layers that are not yet listed ("Add layer" menu).
    pub addable_layers: Vec<ThemeCard>,
    /// The draft composition differs from the active composition (◐ badge).
    pub dirty: bool,
}

/// A layer, as the `Theme` page lists it: its name and its switch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Addon {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

/// The layers of the composition, each with whether an object owns it: the ones
/// no object owns, in order.
fn addons_of<'a>(layers: impl Iterator<Item = (&'a LayerRow, bool)>) -> Vec<Addon> {
    layers
        .filter(|(_, owned)| !owned)
        .map(|(row, _)| Addon {
            id: row.card.id.clone(),
            name: row.card.name.clone(),
            enabled: row.enabled,
        })
        .collect()
}

fn detail_of(entry: &ThemeEntry) -> String {
    let version = entry.shown_version();
    let author = entry.author.as_deref().filter(|a| !a.is_empty());
    let mut parts: Vec<String> = Vec::new();
    if entry.is_layer() {
        parts.push("Theme layer".to_owned());
        let count = entry.values.len();
        parts.push(format!(
            "{count} setting{}",
            if count == 1 { "" } else { "s" }
        ));
    } else if let Some(author) = author {
        parts.push(format!("by {author}"));
    } else if entry.is_shipped() {
        parts.push("Built in".to_owned());
    }
    if let Some(version) = version {
        parts.push(format!("v{}", version.trim_start_matches('v')));
    }
    parts.join(" · ")
}

fn card_of(entry: &ThemeEntry, registry: &Registry) -> ThemeCard {
    let colors = if entry.is_layer() {
        PreviewColors::of_layer(&entry.values)
    } else {
        PreviewColors::of_values(&entry.values, registry)
    };
    ThemeCard {
        colors,
        id: entry.id.clone(),
        name: entry.name.clone(),
        detail: detail_of(entry),
        layer: entry.is_layer(),
        footprint: entry
            .is_layer()
            .then(|| crate::catalog::LayerFootprint::of(&entry.values)),
    }
}

impl SettingsModel {
    /// The composition header, based on the draft.
    pub fn composition_view(&self) -> CompositionView {
        let Some(library) = self.library() else {
            return CompositionView::default();
        };
        let registry = self.registry();
        let composition = self.composition();
        let edited = self.theme().document_id();
        let base = composition
            .draft()
            .base
            .as_deref()
            .and_then(|id| library.theme(id))
            .map(|entry| card_of(entry, registry));
        let base_choices = library
            .themes
            .iter()
            .filter(|entry| !entry.is_layer())
            .map(|entry| card_of(entry, registry))
            .collect();
        let slots = composition.layer_slots();
        let layers = slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| !self.layers().is_removed(&slot.id))
            .filter_map(|(index, slot)| {
                let card = if self.layers().is_started(&slot.id) {
                    self.started_card(&slot.id)
                } else {
                    library
                        .theme(&slot.id)
                        .map(|entry| card_of(entry, registry))?
                };
                Some(LayerRow {
                    reach: self.layer_reach(&slot.id),
                    settings: self.layer_setting_count(&slot.id),
                    shipped: self.layer_is_shipped(&slot.id),
                    started: self.layers().is_started(&slot.id),
                    editing: edited == Some(slot.id.as_str()),
                    card,
                    number: index + 1,
                    enabled: slot.enabled,
                    can_move_up: index > 0,
                    can_move_down: index + 1 < slots.len(),
                })
            })
            .collect();
        let addable_layers = library
            .themes
            .iter()
            .filter(|entry| entry.is_layer() && !composition.lists_layer(&entry.id))
            .filter(|entry| !self.layers().is_removed(&entry.id))
            .map(|entry| card_of(entry, registry))
            .collect();
        CompositionView {
            base,
            base_choices,
            layers,
            addable_layers,
            dirty: composition.is_dirty(),
        }
    }

    /// What the layer reaches, in words: `Everywhere`, its targets (`dock-right, All Status bars`), or
    /// `Nowhere` for a layer that is off with no target left.
    pub fn layer_reach(&self, id: &str) -> String {
        let card = self.layer_card(id);
        if !card.targets.is_empty() {
            card.targets
        } else if self.layer_is_everywhere(id) {
            "Everywhere".to_owned()
        } else {
            "Nowhere".to_owned()
        }
    }

    /// The layer is on and aimed at no object in particular: it applies to every surface.
    pub fn layer_is_everywhere(&self, id: &str) -> bool {
        self.layer_targets(id).is_none() && self.active_layers().iter().any(|own| own == id)
    }

    /// The card of a layer started in this draft: the library does not have it yet.
    fn started_card(&self, id: &str) -> ThemeCard {
        let values = self.layer_values(id);
        ThemeCard {
            id: id.to_owned(),
            name: self.layer_name(id),
            detail: format!(
                "Theme layer \u{b7} {}",
                crate::layer_mode::plural(values.len(), "setting")
            ),
            layer: true,
            colors: PreviewColors::of_layer(values),
            footprint: Some(crate::catalog::LayerFootprint::of(values)),
        }
    }

    /// The layers of the `Theme` page: the layers of the draft composition that no object
    /// owns (a layer aimed at a Bar or a Dock is that object's own look), in their order, with their
    /// switch. Ordering and removing them stays in the advanced management of the composition.
    pub fn addons(&self) -> Vec<Addon> {
        addons_of(
            self.composition_view()
                .layers
                .iter()
                .map(|row| (row, self.layer_targets(&row.card.id).is_some())),
        )
    }

    /// Changes the base Theme of the draft. Refused (`false`) for an unknown Theme or a layer:
    /// a layer cannot be activated as a base.
    pub fn composition_set_base(&mut self, theme_id: &str) -> bool {
        let installed_base = self
            .library()
            .and_then(|library| library.theme(theme_id))
            .is_some_and(|entry| !entry.is_layer());
        if installed_base {
            self.composition_mut().set_base(theme_id);
        }
        installed_base
    }

    /// Adds an installed layer at the end of the list, enabled. Refused (`false`) for an unknown
    /// Theme or one that is not a layer.
    pub fn composition_add_layer(&mut self, layer_id: &str) -> bool {
        let installed_layer = self
            .library()
            .and_then(|library| library.theme(layer_id))
            .is_some_and(ThemeEntry::is_layer);
        installed_layer && self.composition_mut().add_layer(layer_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, enabled: bool) -> LayerRow {
        LayerRow {
            card: ThemeCard {
                id: id.to_owned(),
                name: id.to_uppercase(),
                detail: String::new(),
                layer: true,
                colors: PreviewColors {
                    bg: 0,
                    surface: 0,
                    accent: 0,
                    text: 0,
                    info: 0,
                },
                footprint: None,
            },
            reach: String::new(),
            settings: 1,
            shipped: false,
            started: false,
            number: 1,
            enabled,
            can_move_up: false,
            can_move_down: false,
            editing: false,
        }
    }

    #[test]
    fn the_add_ons_are_the_layers_no_object_owns_with_their_switch() {
        let layers = [
            row("frost", true),
            row("only-dock", true),
            row("quiet", false),
        ];
        let owned = ["only-dock"];
        let addons = addons_of(
            layers
                .iter()
                .map(|layer| (layer, owned.contains(&layer.card.id.as_str()))),
        );
        assert_eq!(
            addons,
            [
                Addon {
                    id: "frost".into(),
                    name: "FROST".into(),
                    enabled: true
                },
                Addon {
                    id: "quiet".into(),
                    name: "QUIET".into(),
                    enabled: false
                },
            ]
        );
    }
}
