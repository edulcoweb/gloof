//! What a Setup contains, in one sentence.
//!
//! `Theme Daylight · Layer Frosted dock · Effect Magnification · 1 Bar, 1 Dock`: the card of a Setup
//! says it before the gesture, the Try on band says it during. The sentence is computed here, from
//! the analysis the core gives for a Setup ([`SetupAnalysis`]) and the names of the Library, so that
//! both places say the same thing and the view only draws it.
//!
//! - A part that has nothing to say is left out (a Setup without Effects has no `Effect …` part).
//! - One layer or Effect is named (`Layer Frosted dock`); several are counted (`2 Layers`), and
//!   [`SetupContents::names`] lists them, for a tooltip.
//! - The names are those of the Library. A package the Library does not know by name (the Setup's
//!   own, not installed yet) shows its identifier made readable (`frosted-dock` is `Frosted dock`),
//!   never the identifier as it is written.
//! - A package the Setup names and nothing provides is left out: the core says so in the analysis
//!   (`missing`), and Try on says so for what this machine lacks ([`LeftOut`]). It is not applied,
//!   and the band says so on its own line (`Layer … is not installed and was left out`).

use loof_ipc::setup::{PackageKind, PackageSource, SetupAnalysis};

use crate::nav::ObjectKind;
use crate::setup::{LayoutSketch, LeftOut};
use crate::state::SettingsModel;

/// The Theme, layers, Effects and layout a Setup holds, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupContents {
    /// The base Theme.
    pub theme: Option<String>,
    /// The layers, in the order they apply.
    pub layers: Vec<String>,
    pub effects: Vec<String>,
    /// The Status bars of its layout.
    pub bars: usize,
    /// The Docks of its layout.
    pub docks: usize,
}

impl SetupContents {
    /// What `analysis` holds, with the names `model` knows. `left_out` is what a Try on found this
    /// machine lacks (empty for a card, which only has the analysis).
    pub fn of(model: &SettingsModel, analysis: &SetupAnalysis, left_out: &[LeftOut]) -> Self {
        let manifest = &analysis.manifest;
        let provided = |kind: PackageKind, id: &str| {
            !analysis.packages.iter().any(|package| {
                package.kind == kind && package.id == id && package.source == PackageSource::Missing
            }) && !left_out
                .iter()
                .any(|left| left.kind == kind && left.id == id)
        };
        let theme = manifest
            .theme
            .base
            .as_ref()
            .filter(|base| provided(PackageKind::Theme, &base.id))
            .map(|base| theme_name(model, &base.id));
        let layers = manifest
            .theme
            .layers
            .iter()
            .filter(|layer| provided(PackageKind::Layer, &layer.id))
            .map(|layer| theme_name(model, &layer.id))
            .collect();
        let effects = manifest
            .effects
            .iter()
            .filter(|effect| provided(PackageKind::Effect, &effect.id))
            .map(|effect| effect_name(model, &effect.id))
            .collect();
        let sketch = manifest
            .desktop
            .as_ref()
            .map(|desktop| LayoutSketch::of_desktop(model.registry(), desktop, &manifest.screens));
        Self {
            theme,
            layers,
            effects,
            bars: sketch
                .as_ref()
                .map_or(0, |sketch| sketch.count(ObjectKind::StatusBar)),
            docks: sketch
                .as_ref()
                .map_or(0, |sketch| sketch.count(ObjectKind::Dock)),
        }
    }

    /// The Setup holds nothing to name: no Theme, layer, Effect or Surface.
    pub fn is_empty(&self) -> bool {
        self.theme.is_none()
            && self.layers.is_empty()
            && self.effects.is_empty()
            && self.bars == 0
            && self.docks == 0
    }

    /// The parts of the sentence, in order: `Theme Daylight`, `Layer Frosted dock`,
    /// `Effect Magnification`, `1 Bar, 1 Dock`. The card draws them as its traits.
    pub fn parts(&self) -> Vec<String> {
        let mut parts = Vec::new();
        if let Some(theme) = &self.theme {
            parts.push(format!("Theme {theme}"));
        }
        parts.extend(named_or_counted("Layer", "Layers", &self.layers));
        parts.extend(named_or_counted("Effect", "Effects", &self.effects));
        let surfaces: Vec<String> = [(self.bars, "Bar", "Bars"), (self.docks, "Dock", "Docks")]
            .into_iter()
            .filter(|(count, ..)| *count > 0)
            .map(|(count, one, many)| {
                if count == 1 {
                    format!("1 {one}")
                } else {
                    format!("{count} {many}")
                }
            })
            .collect();
        if !surfaces.is_empty() {
            parts.push(surfaces.join(", "));
        }
        parts
    }

    /// The whole sentence: `Theme Daylight · Layer Frosted dock · Effect Magnification · 1 Bar, 1 Dock`.
    pub fn sentence(&self) -> String {
        self.parts().join(" · ")
    }

    /// The names behind a counted part (`2 Layers`), for a tooltip: `Layers: Frosted dock, Wide
    /// bar · Effects: Magnification, Glow`. `None` when every part already names what it holds.
    pub fn names(&self) -> Option<String> {
        let lists: Vec<String> = [("Layers", &self.layers), ("Effects", &self.effects)]
            .into_iter()
            .filter(|(_, names)| names.len() > 1)
            .map(|(title, names)| format!("{title}: {}", names.join(", ")))
            .collect();
        (!lists.is_empty()).then(|| lists.join(" · "))
    }
}

/// `Layer Frosted dock` for one, `2 Layers` for several, nothing for none.
fn named_or_counted(one: &str, many: &str, names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [name] => Some(format!("{one} {name}")),
        names => Some(format!("{} {many}", names.len())),
    }
}

/// The name of a Theme or layer: the Library's, otherwise its identifier made readable.
fn theme_name(model: &SettingsModel, id: &str) -> String {
    model
        .library()
        .and_then(|library| library.theme(id))
        .map(|entry| entry.name.trim())
        .filter(|name| !name.is_empty())
        .map_or_else(|| readable(id), str::to_owned)
}

/// The name of an Effect: the catalog's, otherwise its identifier made readable.
fn effect_name(model: &SettingsModel, id: &str) -> String {
    model
        .effects()
        .baseline()
        .effects
        .iter()
        .find(|effect| effect["id"] == id)
        .and_then(|effect| effect["name"].as_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(|| readable(id), str::to_owned)
}

/// An identifier as words: `frosted-dock` is `Frosted dock`.
fn readable(id: &str) -> String {
    let words = id
        .split(['-', '_', ' '])
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Unnamed".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identifier_is_made_readable_and_never_left_empty() {
        assert_eq!(readable("frosted-dock"), "Frosted dock");
        assert_eq!(readable("wide_bar"), "Wide bar");
        assert_eq!(readable("nord"), "Nord");
        assert_eq!(readable("--"), "Unnamed");
        assert_eq!(readable(""), "Unnamed");
    }

    #[test]
    fn the_sentence_names_one_counts_several_and_leaves_out_what_is_absent() {
        let mut contents = SetupContents {
            theme: Some("Daylight".into()),
            layers: vec!["Frosted dock".into()],
            effects: vec!["Magnification".into()],
            bars: 1,
            docks: 1,
        };
        assert_eq!(
            contents.sentence(),
            "Theme Daylight · Layer Frosted dock · Effect Magnification · 1 Bar, 1 Dock"
        );
        assert_eq!(contents.names(), None, "every part names what it holds");

        contents.layers.push("Wide bar".into());
        contents.effects.push("Glow".into());
        contents.docks = 2;
        assert_eq!(
            contents.sentence(),
            "Theme Daylight · 2 Layers · 2 Effects · 1 Bar, 2 Docks"
        );
        assert_eq!(
            contents.names().as_deref(),
            Some("Layers: Frosted dock, Wide bar · Effects: Magnification, Glow")
        );

        let look_only = SetupContents {
            theme: Some("Daylight".into()),
            ..SetupContents::default()
        };
        assert_eq!(look_only.sentence(), "Theme Daylight");
        assert!(SetupContents::default().is_empty());
        assert_eq!(SetupContents::default().sentence(), "");
        assert_eq!(SetupContents::default().names(), None);
        let docks_only = SetupContents {
            docks: 2,
            ..SetupContents::default()
        };
        assert_eq!(docks_only.sentence(), "2 Docks");
    }
}
