//! The row of a setting: everything a view needs to draw one line, as data.
//!
//! ```text
//! [mark]  Label                              [control 154 px]
//!         ⛓ Shared background · Custom
//! ```
//!
//! - The **mark** is the one sign of a changed setting: an `info` dot when the value differs
//!   from what gloof ships, a `warn` dot while a change is not saved (click opens Why).
//! - The **meta line** says the source once (`⛓ Shared background`, `Daylight`, `▤ Frosted dock`),
//!   then `Custom` when the value is detached. It is empty for a registry default and for a tier.
//! - A value written at the level the page edits that no longer follows a link it has carries that
//!   link ([`RowModel::broken`]): the view draws it as a discreet hint where the meta line
//!   would be, `Unlink` then the name of the source.
//! - The **control** is dashed and muted when the value is inherited ([`RowModel::inherited`]), and
//!   a row of four cards when the line has tiers ([`RowModel::tiers`]).
//!
//! What the screen shows only for a moment (hover, focus, the gesture in progress, the sentence after
//! it) is the view's, not the row's: the row of a Rest, a Hover, a Focus, a During and a Just-after
//! state is the same data.

use super::dead::{DeadReason, dead_lever};
use super::level::{Keeper, keepers};
use super::reading::{Reading, control_color, read_value};
use super::source::{Author, LookInput, Provenance, provenance};
use super::tiers::{TierSet, tiers_of};
use super::veil::Veil;
use super::why::{BrokenLink, link_with};
use crate::engine::{self, WidgetSpec};
use crate::registry::Registry;
use crate::theme_editor::hierarchy::label_of;

/// The one sign of a changed setting: a dot in the mark column of the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowMark {
    /// The value is what gloof ships here.
    None,
    /// The `warn` dot: changed since the last save.
    Unsaved,
    /// The `info` dot: the value differs from what gloof ships for the active Theme (a Theme line:
    /// [`super::LookInput::changed`]) or from the product default (a configuration row), and it is
    /// saved.
    Changed,
}

/// Where the meta line says the value comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MetaSource {
    /// `⛓ Shared background`: the value follows another setting.
    Follows(String),
    /// `▤ Frosted dock`: an active layer above writes it.
    Layer(String),
    /// `Daylight`: the Theme it comes from wrote it.
    Document(String),
}

/// The meta line: the source once, then `Custom` when the value is detached.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowMeta {
    pub source: Option<MetaSource>,
    pub custom: bool,
}

impl RowMeta {
    pub fn is_empty(&self) -> bool {
        self.source.is_none() && !self.custom
    }

    /// The line as it reads: `⛓ Shared background`, `Daylight · Custom`, `▤ Frosted dock`, `Custom`.
    pub fn text(&self) -> String {
        let mut parts = Vec::new();
        match &self.source {
            Some(MetaSource::Follows(name)) => parts.push(format!("⛓ {name}")),
            Some(MetaSource::Layer(name)) => parts.push(format!("▤ {name}")),
            Some(MetaSource::Document(name)) => parts.push(name.clone()),
            None => {}
        }
        if self.custom {
            parts.push("Custom".to_owned());
        }
        parts.join(" · ")
    }
}

/// A line of a short list or of Every value.
#[derive(Clone, Debug, PartialEq)]
pub struct RowModel {
    pub id: String,
    /// The registry id, shown in mono under the line in Every value.
    pub key: String,
    /// The label: the registry's, the decision's name for the four decisions, and (through
    /// [`build_rows`]) the parent's name added when the list has a homonym.
    pub label: String,
    /// The registry `kind`.
    pub kind: String,
    /// The control to draw (the factory of the Settings controls reads it).
    pub spec: WidgetSpec,
    /// What the line is worth, as the document or the registry writes it (`{shell.background.grain.opacity}`,
    /// `color-mix(…)`, `24px`).
    pub raw: String,
    /// The effective value the control edits: the references followed.
    pub value: String,
    /// The value in words.
    pub reading: Reading,
    /// The four cards of a line that has tiers.
    pub tiers: Option<TierSet>,
    pub provenance: Provenance,
    pub mark: RowMark,
    pub meta: RowMeta,
    /// The value is not written here: the control is dashed and muted (and editable).
    pub inherited: bool,
    /// The setting has no effect here: short lists leave it out, Every value says why.
    pub dead: Option<DeadReason>,
    /// A setting of the parent (`All popups`, `Every Separator`): the levels under it that keep a
    /// value of their own, which it does not reach.
    pub keepers: Vec<Keeper>,
    /// The page writes a layer and this line is written in it. The line says it with the
    /// hint of its broken link (`All Status bars`); taking the value back out is in Why.
    pub in_layer: bool,
    /// The link the value breaks: written here, by the Theme it comes from, the copy or the
    /// layer of the object, and no longer following its source or its parent level. `None` for an
    /// inherited value, a value a layer above sets and a literal default of the registry.
    pub broken: Option<BrokenLink>,
    /// The line `Veil`: the row of the color standing for the three settings of the veil,
    /// which its control edits together ([`build_veil_row`](super::veil::build_veil_row)). `None` for
    /// any other line.
    pub veil: Option<Veil>,
}

impl RowModel {
    /// What the line says of the levels it does not reach: `Flyout keeps its own`, and of the Docks
    /// and Status bars that wrote their own value of a module setting: `Docks keep their
    /// own value`.
    pub fn overridden_text(&self) -> Option<String> {
        let names: Vec<&str> = self
            .keepers
            .iter()
            .map(|keeper| keeper.label.as_str())
            .collect();
        let (verb, subject) = match names.as_slice() {
            [] => return None,
            [one] if one.ends_with('s') => ("keep their own", (*one).to_owned()),
            [one] => ("keeps its own", (*one).to_owned()),
            [one, two] => ("keep their own", format!("{one} and {two}")),
            [head @ .., last] => ("keep their own", format!("{} and {last}", head.join(", "))),
        };
        // A Dock or a Status bar holds one value of the module's setting.
        let thing = if self.keepers.iter().all(|keeper| keeper.object) {
            " value"
        } else {
            ""
        };
        Some(format!("{subject} {verb}{thing}"))
    }

    /// The keys a `Follow` removes: what the Docks and Status bars wrote of their own for this
    /// line. Empty when no level of that kind holds a written value.
    pub fn follow_keys(&self) -> Vec<String> {
        self.keepers
            .iter()
            .filter_map(|keeper| keeper.object_key.clone())
            .collect()
    }

    /// The level `Open` enters: the first one that keeps a written value.
    pub fn open_keeper(&self) -> Option<&Keeper> {
        self.keepers.iter().find(|keeper| keeper.written)
    }

    /// The labels of the levels that keep their own value.
    pub fn overridden_by(&self) -> Vec<String> {
        self.keepers
            .iter()
            .map(|keeper| keeper.label.clone())
            .collect()
    }
}

/// The name a setting goes by on its line.
///
/// The registry label, except the four decisions that the recipe names by what they decide:
/// `Accent color`, `Roundness`, `Density`, `Material`.
pub fn row_label(registry: &Registry, id: &str) -> String {
    match id {
        "palette.primary.500" => "Accent color".to_owned(),
        "shape.radius" => "Roundness".to_owned(),
        "density.preset" => "Density".to_owned(),
        "shell.background.material" => "Material".to_owned(),
        _ => label_of(registry, id),
    }
}

/// The meta line of a line: the source once, then `Custom`.
fn meta_of(provenance: &Provenance) -> RowMeta {
    let source = match &provenance.author {
        Author::Layer { name, .. } => Some(MetaSource::Layer(name.clone())),
        Author::Base { name, .. } => Some(MetaSource::Document(name.clone())),
        // The mark says "written here"; a registry default says nothing, unless it follows
        // another setting.
        Author::Copy => None,
        Author::Registry => provenance
            .alias_source
            .as_ref()
            .map(|alias| MetaSource::Follows(alias.label.clone())),
    };
    RowMeta {
        source,
        custom: provenance.detached,
    }
}

/// The row of the setting `id`, or `None` when the registry does not know it or has no control for
/// its kind. A dead lever still has a row ([`RowModel::dead`]); the caller filters.
///
/// # Cost
///
/// One widget lookup, one resolution of the line's alias chain, one reading, one condition
/// evaluation (plus one per ancestor that has a `when`) and the palette generator for the five
/// primary steps: tens of microseconds, with no resolution of the document. The funnel builds at
/// most eight rows per frame and the view caches them by draft version, so `build_row` is never on
/// the paint path of a row.
pub fn build_row(input: &LookInput<'_>, id: &str) -> Option<RowModel> {
    let registry = input.registry();
    let param = registry.param(id)?;
    let spec = engine::widget_for(param).ok()?;
    let provenance = provenance(input, id);
    let raw = input.raw(id).unwrap_or_default().to_owned();
    let mut value = input.effective(id).unwrap_or_else(|| raw.clone());
    // A colour whose value goes through `var({id}, fallback)` (the `*.composed.*` colours) is the
    // colour it refers to: the picker edits it like any other, never as raw text.
    if param.kind == "color" {
        value = control_color(registry, input.stacked(), &value);
    }
    let reading = read_value(registry, input.stacked(), id, &raw);
    let mark = if provenance.draft {
        RowMark::Unsaved
    } else if input.changed(id) {
        RowMark::Changed
    } else {
        RowMark::None
    };
    let inherited = !provenance.written && !matches!(provenance.author, Author::Layer { .. });
    let broken = link_with(input, param, &provenance);
    Some(RowModel {
        broken,
        keepers: keepers(input, id),
        id: id.to_owned(),
        key: id.to_owned(),
        label: row_label(registry, id),
        kind: param.kind.clone(),
        spec,
        raw,
        value,
        reading,
        tiers: tiers_of(registry, input.stacked(), id),
        meta: meta_of(&provenance),
        mark,
        inherited,
        dead: dead_lever(input, id),
        in_layer: input.in_layer() && provenance.written,
        provenance,
        veil: None,
    })
}

/// The labels of a list of settings, unique inside it: a label that two lines share takes the
/// name of its parent node (`Open window color`, `Focus color`), unless it already says it.
pub fn unique_labels(registry: &Registry, ids: &[&str]) -> Vec<String> {
    let labels: Vec<String> = ids.iter().map(|id| row_label(registry, id)).collect();
    ids.iter()
        .zip(&labels)
        .map(|(id, label)| {
            let homonyms = labels.iter().filter(|other| *other == label).count();
            if homonyms < 2 {
                return label.clone();
            }
            let parent = id.rsplit_once('.').map(|(parent, _)| parent);
            match parent.filter(|parent| registry.node(parent).is_some()) {
                Some(parent) => {
                    let name = label_of(registry, parent);
                    if label.to_lowercase().contains(&name.to_lowercase()) {
                        label.clone()
                    } else {
                        format!("{name} {}", label.to_lowercase())
                    }
                }
                None => label.clone(),
            }
        })
        .collect()
}

/// The rows of a short list, in order: the dead levers left out, the labels unique.
///
/// The cost is `ids.len()` times that of [`build_row`]; the list is eight lines at most.
pub fn build_rows(input: &LookInput<'_>, ids: &[&str]) -> Vec<RowModel> {
    let mut rows: Vec<RowModel> = ids
        .iter()
        .filter_map(|id| build_row(input, id))
        .filter(|row| row.dead.is_none())
        .collect();
    let kept: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    let labels = unique_labels(input.registry(), &kept);
    for (row, label) in rows.iter_mut().zip(labels) {
        row.label = label;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Values;
    use crate::library::{ThemeEntry, ThemeLibrary};

    fn registry() -> Registry {
        Registry::from_value(&serde_json::json!({
            "facets": [], "roots": [], "macros": [],
            "nodes": [
                { "id": "dock", "label": "Dock", "facet": "frame" },
                { "id": "dock.focus", "label": "Focus", "facet": "frame" },
                { "id": "dock.open-window", "label": "Open window", "facet": "frame" },
                { "id": "dock.frame", "label": "Frame", "facet": "frame" },
                { "id": "dock.items", "label": "Items", "facet": "frame" }
            ],
            "params": [
                { "id": "shape.radius", "label": "Default radius", "kind": "length", "default": "8px", "document": "theme", "level": "simple" },
                { "id": "shape.radius-sm", "label": "Small radius", "kind": "length", "default": "5px", "document": "theme", "level": "simple" },
                { "id": "shape.radius-lg", "label": "Large radius", "kind": "length", "default": "20px", "document": "theme", "level": "simple" },
                { "id": "shape.radius-pill", "label": "Radius pill", "kind": "length", "default": "999px", "document": "theme", "level": "advanced" },
                { "id": "shell.opacity", "label": "Glass highlight", "kind": "number", "default": "1", "min": 0, "max": 1, "document": "theme", "level": "simple" },
                { "id": "dock.opacity", "label": "Glass highlight", "kind": "number", "default": "{shell.opacity}", "min": 0, "max": 1, "document": "theme", "level": "simple" },
                { "id": "dock.frame.radius", "label": "Radius", "kind": "length", "default": "{shape.radius-lg}", "document": "theme", "level": "simple" },
                { "id": "dock.items.radius", "label": "Radius", "kind": "length", "default": "{shape.radius}", "document": "theme", "level": "simple" },
                { "id": "dock.focus.color", "label": "Color", "kind": "color", "default": "#b853ca", "document": "theme", "level": "simple" },
                { "id": "dock.open-window.color", "label": "Color", "kind": "color", "default": "#b853ca", "document": "theme", "level": "simple" },
                { "id": "dock.border.color", "label": "Border color", "kind": "color", "default": "#fff", "document": "theme", "level": "simple" },
                { "id": "dock.border.width", "label": "Border width", "kind": "length", "default": "0px", "document": "theme", "level": "simple" },
                { "id": "dock.size", "label": "Icon size", "kind": "length", "default": "32px", "document": "theme", "level": "simple" }
            ]
        }))
        .unwrap()
    }

    fn values(entries: &[(&str, &str)]) -> Values {
        entries
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn row(registry: &Registry, draft: &Values, saved: &Values, id: &str) -> RowModel {
        let input = LookInput::new(registry, draft, saved);
        build_row(&input, id).expect("a row")
    }

    #[test]
    fn a_literal_of_the_registry_is_an_exception_to_all_popups_though_nothing_is_written() {
        let registry = Registry::from_value(&serde_json::json!({
            "facets": [], "roots": [], "macros": [], "nodes": [],
            "params": [
                { "id": "surfaces.common.frame.radius", "label": "Radius", "kind": "length", "default": "8px", "document": "theme", "level": "simple" },
                { "id": "surfaces.flyout.frame.radius", "label": "Radius", "kind": "length", "default": "{surfaces.common.frame.radius}", "document": "theme", "level": "simple" },
                { "id": "surfaces.overlay.frame.radius", "label": "Radius", "kind": "length", "default": "0px", "document": "theme", "level": "simple" },
                { "id": "surfaces.panel.frame.radius", "label": "Radius", "kind": "length", "default": "{surfaces.common.frame.radius}", "document": "theme", "level": "simple" }
            ]
        }))
        .unwrap();
        let none = Values::new();
        let common = row(&registry, &none, &none, "surfaces.common.frame.radius");
        assert_eq!(
            common.overridden_by(),
            ["Overlay"],
            "the written values were all it saw"
        );
        assert_eq!(
            common.overridden_text().as_deref(),
            Some("Overlay keeps its own")
        );
        // A written value is one as well, and the heirs that follow are not.
        let draft = values(&[("surfaces.panel.frame.radius", "4px")]);
        let written = row(&registry, &draft, &draft, "surfaces.common.frame.radius");
        assert_eq!(written.overridden_by(), ["Overlay", "Panel"]);
    }

    #[test]
    fn a_registry_default_that_follows_a_setting_is_dashed_and_names_its_source_once() {
        let registry = registry();
        let none = Values::new();
        let rest = row(&registry, &none, &none, "dock.opacity");
        assert!(rest.inherited);
        assert_eq!(rest.mark, RowMark::None);
        assert_eq!(rest.meta.text(), "⛓ Glass highlight");
        assert_eq!(rest.reading.text, "100 %");
        assert_eq!(rest.value, "1");
        assert_eq!(rest.raw, "{shell.opacity}");
    }

    #[test]
    fn a_literal_default_says_nothing_and_a_tier_reads_as_its_card() {
        let registry = registry();
        let none = Values::new();
        let size = row(&registry, &none, &none, "dock.size");
        assert!(size.meta.is_empty() && size.inherited && size.tiers.is_none());
        let radius = row(&registry, &none, &none, "dock.frame.radius");
        assert_eq!(radius.reading.text, "Large");
        assert_eq!(radius.meta.text(), "⛓ Large radius");
        assert_eq!(
            radius.tiers.unwrap().current,
            Some(crate::theme_editor::look::Tier::Large)
        );
    }

    #[test]
    fn a_change_since_the_save_is_a_warn_dot_and_a_saved_change_an_info_dot() {
        let registry = registry();
        let saved = Values::new();
        let draft = values(&[("dock.size", "40px")]);
        let unsaved = row(&registry, &draft, &saved, "dock.size");
        assert_eq!(unsaved.mark, RowMark::Unsaved);
        assert!(!unsaved.inherited);
        let written = row(&registry, &draft, &draft, "dock.size");
        assert_eq!(written.mark, RowMark::Changed);
        assert!(written.meta.is_empty(), "the dot says it");
        assert_eq!(written.reading.text, "40 px");
    }

    #[test]
    fn a_detached_value_adds_custom_to_the_meta_line_and_chooses_no_card() {
        let registry = registry();
        let draft = values(&[("dock.frame.radius", "24px")]);
        let custom = row(&registry, &draft, &draft, "dock.frame.radius");
        assert_eq!(custom.meta.text(), "Custom");
        assert!(
            custom
                .tiers
                .as_ref()
                .is_some_and(|set| set.current.is_none())
        );
        let pill = values(&[("dock.frame.radius", "{shape.radius-pill}")]);
        let linked = row(&registry, &pill, &pill, "dock.frame.radius");
        assert_eq!(linked.reading.text, "Pill");
        assert!(
            linked.meta.is_empty(),
            "a tier is not custom, the card says it"
        );
    }

    #[test]
    fn a_layer_signs_the_line_and_the_control_is_not_dashed() {
        let registry = registry();
        let frost = ThemeEntry {
            id: "frost".into(),
            name: "Frosted dock".into(),
            kind: Some("layer".into()),
            values: values(&[("dock.opacity", "0.5")]),
            ..ThemeEntry::default()
        };
        let base = ThemeEntry {
            id: "base".into(),
            name: "Base".into(),
            kind: Some("base".into()),
            ..ThemeEntry::default()
        };
        let library = ThemeLibrary {
            themes: vec![base, frost],
            ..ThemeLibrary::default()
        };
        let none = Values::new();
        let input = LookInput::new(&registry, &none, &none).with_document(
            Some(&library),
            library.theme("base"),
            "",
            &["frost".to_owned()],
            None,
        );
        let masked = build_row(&input, "dock.opacity").unwrap();
        assert_eq!(masked.meta.text(), "▤ Frosted dock");
        assert!(!masked.inherited);
        assert_eq!(masked.reading.text, "50 %");
        assert_eq!(masked.mark, RowMark::None);
    }

    #[test]
    fn a_dead_lever_has_a_row_but_a_short_list_leaves_it_out() {
        let registry = registry();
        let none = Values::new();
        let input = LookInput::new(&registry, &none, &none);
        let dead = build_row(&input, "dock.border.color").unwrap();
        assert_eq!(
            dead.dead.as_ref().map(DeadReason::words).as_deref(),
            Some("Border width is 0")
        );
        let rows = build_rows(&input, &["dock.size", "dock.border.color", "dock.opacity"]);
        let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["dock.size", "dock.opacity"]);
    }

    #[test]
    fn a_homonym_takes_the_name_of_its_parent_node() {
        let registry = registry();
        let none = Values::new();
        let input = LookInput::new(&registry, &none, &none);
        let rows = build_rows(
            &input,
            &["dock.focus.color", "dock.open-window.color", "dock.size"],
        );
        let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(labels, ["Focus color", "Open window color", "Icon size"]);
        // Two radii in one list: the frame's and the items'.
        let radii = build_rows(&input, &["dock.frame.radius", "dock.items.radius"]);
        let labels: Vec<&str> = radii.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(labels, ["Frame radius", "Items radius"]);
    }

    #[test]
    fn the_four_decisions_go_by_the_name_of_what_they_decide() {
        let registry = registry();
        assert_eq!(row_label(&registry, "shape.radius"), "Roundness");
        assert_eq!(row_label(&registry, "palette.primary.500"), "Accent color");
        assert_eq!(row_label(&registry, "density.preset"), "Density");
        assert_eq!(
            row_label(&registry, "shell.background.material"),
            "Material"
        );
        assert_eq!(row_label(&registry, "dock.size"), "Icon size");
    }

    #[test]
    fn an_unknown_setting_has_no_row() {
        let registry = registry();
        let none = Values::new();
        let input = LookInput::new(&registry, &none, &none);
        assert!(build_row(&input, "ghost").is_none());
    }
}
