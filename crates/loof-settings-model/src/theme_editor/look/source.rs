//! Who wrote a value: the author of a line, computed on the model side.
//!
//! The resolution of `loof-style` stays as it is. What the Look face needs is not the whole cascade
//! but one fact per line, from the documents Settings already holds: the edited draft, its saved
//! baseline, the Theme it is a copy of, the Themes below it when it is a layer, and the active layers
//! above it.
//!
//! | Where the value is                                                    | [`Author`]                    |
//! | --------------------------------------------------------------------- | ----------------------------- |
//! | in an active layer above the edited document                          | `Layer` (`▤ Frosted dock`)    |
//! | in the edited copy, equal to the same key of the Theme it comes from  | `Base` (`Daylight`)           |
//! | in the edited copy, different, or the Theme has no source             | `Copy` (the disc says it)     |
//! | in a bundled Theme edited as it is, unchanged                         | `Base` (itself)               |
//! | in a Theme below the edited layer                                     | `Base` or `Layer`             |
//! | nowhere: the registry default                                         | `Registry`                    |
//!
//! A value that follows another setting (`⛓ Shared background`) is a fact about the *registry
//! default*, so it only shows when nobody wrote the line.
//!
//! In layer mode the edited document is the layer the page of an object writes
//! ([`LookInput::for_layer`]): the Theme and the layers that precede it in the order are read below it,
//! the ones that follow it above (they win over it, and are the author of what they write). Layers
//! started in the draft, not in the library yet, take part like the others.

use super::reading::reference_name;
use super::tiers::{Tier, has_tiers, tier_of};
use crate::engine::{self, Layer, Values};
use crate::layer_drafts::LayerDrafts;
use crate::library::{StackEntry, ThemeEntry, ThemeLibrary};
use crate::nav::ObjectKind;
use crate::registry::{Param, Registry, pure_alias};
#[cfg(test)]
use crate::theme_editor::palette::palette_writes;

/// What the Look face reads: the edited Theme document, in its place in the composition.
///
/// Built once per change (the UI caches it by draft version): the constructor merges the documents
/// into the **stacked** values, which cost one pass over the keys (a few hundred). Everything else
/// borrows. Reading a line afterwards never resolves the whole document.
#[derive(Clone, Debug)]
pub struct LookInput<'a> {
    registry: &'a Registry,
    values: &'a Values,
    saved: &'a Values,
    name: &'a str,
    edited: Option<&'a ThemeEntry>,
    /// The Theme the edited document is a copy of (`provenance.item`), when it is installed.
    source: Option<&'a ThemeEntry>,
    /// The documents below the edited layer, the lowest first (empty for a base Theme).
    lower: Vec<Below<'a>>,
    /// The active layers above the edited document, the highest first.
    above: Vec<Above<'a>>,
    /// The lower documents, the draft, then the layers above: what the shell draws.
    stacked: Values,
    /// The layer the page writes, when it is in layer mode.
    facts: Option<LayerFacts>,
    /// The page writes a layer: the draft is its document, and the Theme under it (`outer`) is read
    /// beside it.
    in_layer: Option<InLayer<'a>>,
}

/// What the page of an object knows of the layer it writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerFacts {
    /// The identifier of the layer.
    pub id: String,
    /// Its name: `dock-right`.
    pub name: String,
    /// The type of the object whose page it is, and the object.
    pub kind: ObjectKind,
    pub instance: String,
    /// The keys the layer holds, in order.
    pub own: Vec<String>,
}

impl LayerFacts {
    /// The layer holds a value of its own.
    pub fn has_values(&self) -> bool {
        !self.own.is_empty()
    }
}

/// A page in layer mode: the Theme read as it is, beside the layer.
#[derive(Clone, Debug)]
struct InLayer<'a> {
    outer: Box<LookInput<'a>>,
}

#[derive(Clone, Copy, Debug)]
struct Below<'a> {
    is_layer: bool,
    id: &'a str,
    name: &'a str,
    values: &'a Values,
}

#[derive(Clone, Copy, Debug)]
struct Above<'a> {
    id: &'a str,
    name: &'a str,
    values: &'a Values,
}

impl<'a> LookInput<'a> {
    /// A bare document: no library, no layers. `values` is the draft, `saved` its baseline (the
    /// unsaved marks compare the two).
    pub fn new(registry: &'a Registry, values: &'a Values, saved: &'a Values) -> Self {
        let mut input = Self {
            registry,
            values,
            saved,
            name: "",
            edited: None,
            source: None,
            lower: Vec::new(),
            above: Vec::new(),
            stacked: Values::new(),
            facts: None,
            in_layer: None,
        };
        input.restack();
        input
    }

    /// The page of an object in layer mode: `values` is the draft of the layer and
    /// `saved` its baseline; the Theme (`theme`, with the layers that reach the object) is read
    /// below it as the shell stacks them. `order` is the order of the active layers: those before the
    /// layer are read below it, those after it above (they win over it). A layer accepts any key of
    /// the Theme, so every gesture of the page writes it.
    #[must_use]
    pub fn for_layer(
        theme: LookInput<'a>,
        values: &'a Values,
        saved: &'a Values,
        facts: LayerFacts,
        order: &[String],
    ) -> Self {
        let at = order
            .iter()
            .position(|id| *id == facts.id)
            .unwrap_or(order.len());
        let rank = |id: &str| {
            order
                .iter()
                .position(|own| own == id)
                .unwrap_or(order.len())
        };
        let mut lower: Vec<Below<'a>> = theme.lower.clone();
        lower.push(Below {
            is_layer: theme.is_layer(),
            id: theme.edited.map_or("", |entry| entry.id.as_str()),
            name: theme.name,
            values: theme.values,
        });
        lower.extend(
            theme
                .above
                .iter()
                .rev()
                .filter(|above| above.id != facts.id && rank(above.id) < at)
                .map(|above| Below {
                    is_layer: true,
                    id: above.id,
                    name: above.name,
                    values: above.values,
                }),
        );
        let above: Vec<Above<'a>> = theme
            .above
            .iter()
            .filter(|above| above.id != facts.id && rank(above.id) > at)
            .copied()
            .collect();
        let mut input = Self {
            registry: theme.registry,
            values,
            saved,
            name: "",
            edited: None,
            source: None,
            lower,
            above,
            stacked: Values::new(),
            facts: Some(facts),
            in_layer: Some(InLayer {
                outer: Box::new(theme),
            }),
        };
        input.restack();
        input
    }

    /// What the page knows of the layer it writes.
    pub fn layer(&self) -> Option<&LayerFacts> {
        self.facts.as_ref()
    }

    /// The page writes a layer.
    pub fn in_layer(&self) -> bool {
        self.in_layer.is_some()
    }

    /// The Theme read on its own, when the page writes a layer.
    pub fn outer(&self) -> Option<&LookInput<'a>> {
        self.in_layer.as_ref().map(|at| &*at.outer)
    }

    /// Whether a gesture on `id` writes the layer rather than the Theme: every gesture of a page in
    /// layer mode does, a layer taking any key of the Theme, except on what has one value
    /// for the whole desktop ([`super::written_in_theme`]), which is the Theme's on every page.
    pub fn writes_layer(&self, id: &str) -> bool {
        self.in_layer.is_some() && !super::written_in_theme(self.registry, id)
    }

    /// Places the document in the composition. `edited` is its library entry (it carries
    /// `provenance.item` and `protected`), `name` the draft name (a copy's, when renamed; empty
    /// takes the entry's) and `active_layers` the draft composition's layers in application order.
    #[must_use]
    pub fn with_document(
        mut self,
        library: Option<&'a ThemeLibrary>,
        edited: Option<&'a ThemeEntry>,
        name: &'a str,
        active_layers: &[String],
        drafts: Option<&'a LayerDrafts>,
    ) -> Self {
        self.edited = edited;
        self.name = if name.is_empty() {
            edited.map_or("", |entry| entry.name.as_str())
        } else {
            name
        };
        self.source = edited
            .and_then(|entry| entry.provenance.as_ref())
            .filter(|provenance| provenance.source == "duplicate")
            .and_then(|provenance| provenance.item.as_deref())
            .and_then(|item| library?.theme(item))
            .filter(|source| edited.is_none_or(|entry| entry.id != source.id));
        self.lower = library
            .zip(edited)
            .map_or_else(Vec::new, |(library, edited)| lower_of(library, edited));
        self.above = library
            .zip(edited)
            .map_or_else(Vec::new, |(library, edited)| {
                above_of(library, active_layers, edited, drafts)
            });
        self.restack();
        self
    }

    /// Keeps the layers that reach the surface the page is on, so that a layer aimed at
    /// `dock-right` is never the author of a value on `dock-main` or on `All Docks`. A layer that is
    /// not in the table of targets applies everywhere. `kind` is the type of the page (`bar`,
    /// `dock`), `instance` the instance it is on; `targets` is the table of the draft composition; a page that is neither (`None`, `None`) only sees
    /// the layers that apply everywhere. A layer reaches the page when it names the instance, or
    /// `type:<kind>`.
    #[must_use]
    pub fn with_reach(
        mut self,
        targets: &std::collections::BTreeMap<String, Vec<String>>,
        kind: Option<&str>,
        instance: Option<&str>,
    ) -> Self {
        let reaches = |id: &str| match targets.get(id) {
            None => true,
            Some(list) => list.iter().any(|target| {
                instance == Some(target.as_str())
                    || target
                        .strip_prefix("type:")
                        .is_some_and(|ty| Some(ty) == kind)
            }),
        };
        self.above.retain(|above| reaches(above.id));
        self.lower
            .retain(|below| !below.is_layer || reaches(below.id));
        self.restack();
        self
    }

    fn restack(&mut self) {
        let mut stacked = Values::new();
        for below in &self.lower {
            stacked.extend(below.values.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        stacked.extend(self.values.iter().map(|(k, v)| (k.clone(), v.clone())));
        for above in self.above.iter().rev() {
            stacked.extend(above.values.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        self.stacked = stacked;
    }

    pub fn registry(&self) -> &'a Registry {
        self.registry
    }

    /// The draft of the edited document.
    pub fn values(&self) -> &'a Values {
        self.values
    }

    /// The saved baseline of the edited document.
    pub fn saved(&self) -> &'a Values {
        self.saved
    }

    /// What the shell draws: the documents below, the draft, the layers above. References and
    /// conditions are read here.
    pub fn stacked(&self) -> &Values {
        &self.stacked
    }

    /// The name of the edited document (`Daylight copy`).
    pub fn document_name(&self) -> &str {
        self.name
    }

    pub fn edited(&self) -> Option<&'a ThemeEntry> {
        self.edited
    }

    /// The edited document is a layer.
    pub fn is_layer(&self) -> bool {
        self.edited.is_some_and(ThemeEntry::is_layer)
    }

    /// The edited document ships with gloof (provenance `bundled`).
    pub fn is_built_in(&self) -> bool {
        self.edited.is_some_and(ThemeEntry::is_shipped)
    }

    /// The Theme the edited document is a copy of.
    pub fn source(&self) -> Option<&'a ThemeEntry> {
        self.source
    }

    /// What gloof ships for the edited document: its reference when gloof ships it, else the
    /// one of the shipped Theme it is a copy of. `None` in layer mode (the layer of an object is the
    /// user's alone) and for a document gloof does not ship and is no copy of one.
    pub fn reference(&self) -> Option<&'a Values> {
        if self.in_layer.is_some() {
            return None;
        }
        self.edited
            .and_then(ThemeEntry::shipped_reference)
            .or_else(|| self.source.and_then(ThemeEntry::shipped_reference))
    }

    /// The line `id` differs from what gloof ships at the place the page writes: in layer mode,
    /// any value the layer of the object holds; in a Theme, a value (or a key removed) that is not
    /// the one of [`Self::reference`]. A Theme of the library with no reference (the user's own, an
    /// import) has no change of this kind: it is not « as it ships ». A bare document, with no
    /// library to say, counts what it holds.
    pub fn changed(&self, id: &str) -> bool {
        if self.in_layer.is_some() || self.edited.is_none() {
            return self.values.contains_key(id);
        }
        self.reference()
            .is_some_and(|reference| reference.get(id) != self.values.get(id))
    }

    /// The highest active layer above the edited document that writes `id`.
    pub fn layer_over(&self, id: &str) -> Option<(&'a str, &'a str)> {
        self.above
            .iter()
            .find(|layer| layer.values.contains_key(id))
            .map(|layer| (layer.id, layer.name))
    }

    /// The active layers above the edited document that write at least one key, the highest
    /// first, as `(id, name)`: the recipe's `Layers on top`.
    pub fn layers_on_top(&self) -> Vec<(&'a str, &'a str)> {
        self.above
            .iter()
            .filter(|layer| !layer.values.is_empty())
            .map(|layer| (layer.id, layer.name))
            .collect()
    }

    /// The effective value of `id` on the stacked values.
    pub fn effective(&self, id: &str) -> Option<String> {
        engine::resolve(self.registry, &self.stacked, id)
            .ok()
            .map(|resolved| resolved.value)
    }

    /// The raw text the line is worth on the stacked values: the value that is written, or the
    /// registry default.
    pub fn raw(&self, id: &str) -> Option<&str> {
        self.stacked
            .get(id)
            .map(String::as_str)
            .or_else(|| self.registry.param(id).map(|param| param.default.as_str()))
    }

    /// The raw text the line would be worth if the edited document held no key for it: the nearest
    /// document below that writes it, else the registry default. In layer mode it is what the line
    /// takes from the Theme when it follows it again.
    pub fn raw_below(&self, id: &str) -> Option<&str> {
        self.lower
            .iter()
            .rev()
            .find_map(|below| below.values.get(id))
            .map(String::as_str)
            .or_else(|| self.registry.param(id).map(|param| param.default.as_str()))
    }

    /// The documents the shell stacks as engine layers, the lowest priority first, each named by its
    /// document: the Themes below an edited layer, the draft, then the active layers above it. This
    /// is what [`engine::cascade_of`] reads for Why.
    pub fn cascade(&self) -> Vec<Layer> {
        let mut layers: Vec<Layer> = self
            .lower
            .iter()
            .map(|below| Layer::new(below.name, below.values.clone()))
            .collect();
        layers.push(Layer::new(self.name, self.values.clone()));
        layers.extend(
            self.above
                .iter()
                .rev()
                .map(|above| Layer::new(above.name, above.values.clone())),
        );
        layers
    }
}

/// The documents under a layer being edited: the base of the stack, then the layers that precede it.
fn lower_of<'a>(library: &'a ThemeLibrary, edited: &ThemeEntry) -> Vec<Below<'a>> {
    if !edited.is_layer() {
        return Vec::new();
    }
    let below = |entry: &'a StackEntry| Below {
        is_layer: entry.kind != "base",
        id: &entry.id,
        name: &entry.name,
        values: &entry.values,
    };
    match library.stack.iter().position(|entry| entry.id == edited.id) {
        Some(position) => library.stack[..position].iter().map(below).collect(),
        // An inactive layer sits on the active base, whatever the other layers are.
        None => library
            .stack
            .iter()
            .filter(|entry| entry.kind == "base")
            .map(below)
            .collect(),
    }
}

/// The active layers that mask the edited document, the highest first (`OverridingLayers`, without
/// copying the values). A layer being edited shows its draft, and one started here (not in the library
/// yet) is there too.
fn above_of<'a>(
    library: &'a ThemeLibrary,
    active_layers: &[String],
    edited: &ThemeEntry,
    drafts: Option<&'a LayerDrafts>,
) -> Vec<Above<'a>> {
    let above: &[String] = if edited.is_layer() {
        match active_layers.iter().position(|id| *id == edited.id) {
            Some(position) => &active_layers[position + 1..],
            None => return Vec::new(),
        }
    } else {
        active_layers
    };
    above
        .iter()
        .rev()
        .filter_map(|id| {
            if let Some(drafts) = drafts
                && !drafts.is_removed(id)
                && let (Some(own), Some(name), Some(values)) =
                    (drafts.id_of(id), drafts.name(id), drafts.values(id))
            {
                return Some(Above {
                    id: own,
                    name,
                    values,
                });
            }
            library.theme(id).map(|entry| Above {
                id: &entry.id,
                name: &entry.name,
                values: &entry.values,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Provenance
// ---------------------------------------------------------------------------------------------

/// Who wrote the value a line shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Author {
    /// Nobody: the registry default.
    Registry,
    /// A Theme other than the user's own writing: the Theme the edited copy comes from, the
    /// protected Theme being edited as it is, or the Theme under an edited layer.
    Base { doc: String, name: String },
    /// The edited document itself: a value the user wrote, or that differs from its source. Its
    /// name is [`Provenance::author_name`].
    Copy,
    /// An active layer above the edited document (`▤ Frosted dock`).
    Layer { id: String, name: String },
}

/// Where a line that follows another setting gets its value (`⛓ Shared background`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AliasSource {
    /// The setting it follows.
    pub id: String,
    /// How the screen names it: `Shared background`, `All popups`, `Default radius`, `Accent`.
    pub label: String,
}

/// The facts of one line, from the documents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provenance {
    pub author: Author,
    /// The name to show for the author: `Daylight`, `Daylight copy`, `Frosted dock`; empty for the
    /// registry.
    pub author_name: String,
    /// The setting the line's value follows, when the value (written or default) is an alias.
    pub alias_source: Option<AliasSource>,
    /// The edited document holds a key for the line.
    pub written: bool,
    /// The key differs from the saved baseline (added, changed or removed since the last save).
    pub draft: bool,
    /// `Custom`: a free value on a line that has a source or tiers, or a primary step that
    /// Accent color no longer generates.
    pub detached: bool,
    /// The tier the value follows (a line "linked to a step").
    pub step: Option<Tier>,
}

/// The facts of the line `id`. Constant time in the size of the documents (map lookups), apart from
/// the five primary steps, which generate the palette once (a few microseconds).
pub fn provenance(input: &LookInput<'_>, id: &str) -> Provenance {
    let registry = input.registry;
    let written = input.values.contains_key(id);
    let draft = input.values.get(id) != input.saved.get(id);
    let (author, author_name, raw) = author_of(input, id);
    let raw = raw.unwrap_or_default();
    let alias_source = pure_alias(&raw).map(|target| AliasSource {
        id: target.to_owned(),
        label: source_label(registry, target),
    });
    let step = tier_of(registry, &input.stacked, &raw);
    let detached = written
        && !matches!(author, Author::Layer { .. })
        && registry
            .param(id)
            .is_some_and(|param| is_detached(input, param, &raw));
    Provenance {
        author,
        author_name,
        alias_source,
        written,
        draft,
        detached,
        step,
    }
}

/// The author of the value on the stacked values, its display name, and the raw text it wrote.
fn author_of(input: &LookInput<'_>, id: &str) -> (Author, String, Option<String>) {
    if let Some(layer) = input
        .above
        .iter()
        .find(|layer| layer.values.contains_key(id))
    {
        return (
            Author::Layer {
                id: layer.id.to_owned(),
                name: layer.name.to_owned(),
            },
            layer.name.to_owned(),
            layer.values.get(id).cloned(),
        );
    }
    if let Some(raw) = input.values.get(id) {
        // What the user's copy would be if nobody touched it: its source, or itself when it ships
        // with gloof and is edited as it is.
        let origin: Option<(&Values, String, String)> = match (input.source, input.edited) {
            (Some(source), _) => Some((&source.values, source.id.clone(), source.name.clone())),
            (None, Some(edited)) if input.is_built_in() => {
                Some((input.saved, edited.id.clone(), edited.name.clone()))
            }
            _ => None,
        };
        if let Some((values, doc, name)) = origin
            && values.get(id) == Some(raw)
        {
            return (
                Author::Base {
                    doc,
                    name: name.clone(),
                },
                name,
                Some(raw.clone()),
            );
        }
        // In layer mode, the writer is the layer.
        let writer = match (&input.in_layer, &input.facts) {
            (Some(_), Some(facts)) => facts.name.clone(),
            _ => input.name.to_owned(),
        };
        return (Author::Copy, writer, Some(raw.clone()));
    }
    if let Some(below) = input
        .lower
        .iter()
        .rev()
        .find(|below| below.values.contains_key(id))
    {
        let author = if below.is_layer {
            Author::Layer {
                id: below.id.to_owned(),
                name: below.name.to_owned(),
            }
        } else {
            Author::Base {
                doc: below.id.to_owned(),
                name: below.name.to_owned(),
            }
        };
        return (author, below.name.to_owned(), below.values.get(id).cloned());
    }
    (
        Author::Registry,
        String::new(),
        input.registry.param(id).map(|param| param.default.clone()),
    )
}

/// P9: a free value where a source or tiers exist.
fn is_detached(input: &LookInput<'_>, param: &Param, raw: &str) -> bool {
    // A step of the scale is free once it is no longer what the accent gives it.
    if super::accent::STEPS.contains(&param.id.as_str()) && param.id != super::accent::ACCENT {
        return !super::accent::follows_accent_raw(input, &param.id, raw);
    }
    if !matches!(param.kind.as_str(), "length" | "number" | "color") {
        return false;
    }
    let has_source = param.default.contains('{') || has_tiers(input.registry, param);
    // A mix of a reference (`Raised at 23%`) is not free: only a value with no reference is.
    has_source && !raw.contains('{')
}

/// How the screen names the setting a line follows (`⛓ Shared background`).
///
/// The shared surfaces are named by their role (the registry labels still say `Shell`, `Surfaces ›
/// Common`), a tier by its step, a palette color by its name in a reading; anything else by its
/// registry label.
pub fn source_label(registry: &Registry, id: &str) -> String {
    if let Some(tier) = Tier::from_param_id(id) {
        return tier.source_label().to_owned();
    }
    // The accent, as the sentences that follow it say it (the value reads `Primary`).
    if let Some(step) = id.strip_prefix("palette.primary.") {
        return if step == "500" {
            "Accent".to_owned()
        } else {
            format!("Accent {step}")
        };
    }
    if id.starts_with("shell.background.") {
        return "Shared background".to_owned();
    }
    if id.starts_with("surfaces.common.") {
        return "All popups".to_owned();
    }
    if id.starts_with("modules.common.") {
        return "All modules".to_owned();
    }
    // The popup a setting follows by name (the Launcher follows the Flyout card).
    if let Some(popup) = ["flyout", "panel", "overlay"]
        .iter()
        .find(|popup| id.starts_with(&format!("surfaces.{popup}.")))
        && let Some(node) = registry.node(&format!("surfaces.{popup}"))
    {
        return node.label.clone();
    }
    if id.starts_with("palette.") {
        return reference_name(registry, id);
    }
    registry
        .param(id)
        .map_or_else(|| id.to_owned(), |param| param.label.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Provenance as LibraryProvenance;

    fn registry() -> Registry {
        Registry::from_value(&serde_json::json!({
            "facets": [], "roots": [], "nodes": [], "macros": [],
            "params": [
                { "id": "shape.radius", "label": "Default radius", "kind": "length", "default": "8px", "document": "theme", "level": "simple" },
                { "id": "shape.radius-sm", "label": "Small radius", "kind": "length", "default": "5px", "document": "theme", "level": "simple" },
                { "id": "shape.radius-lg", "label": "Large radius", "kind": "length", "default": "20px", "document": "theme", "level": "simple" },
                { "id": "shape.radius-pill", "label": "Radius pill", "kind": "length", "default": "999px", "document": "theme", "level": "advanced" },
                { "id": "shell.background.grain.opacity", "label": "Glass highlight", "kind": "number", "default": "1", "min": 0, "max": 1, "document": "theme", "level": "simple" },
                { "id": "dock.opacity", "label": "Glass highlight", "kind": "number", "default": "{shell.background.grain.opacity}", "min": 0, "max": 1, "document": "theme", "level": "simple" },
                { "id": "dock.radius", "label": "Radius", "kind": "length", "default": "{shape.radius-lg}", "document": "theme", "level": "simple" },
                { "id": "dock.size", "label": "Icon size", "kind": "length", "default": "32px", "document": "theme", "level": "simple" },
                { "id": "dock.tint", "label": "Tint", "kind": "color", "default": "{palette.primary.500}", "document": "theme", "level": "simple" },
                { "id": "palette.primary.500", "label": "Primary", "aliases": ["--primary-500"], "kind": "color", "default": "#b853ca", "document": "theme", "level": "simple" },
                { "id": "palette.primary.200", "label": "Attention", "aliases": ["--primary-200"], "kind": "color", "default": "#dab9df", "document": "theme", "level": "simple" }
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

    fn theme(id: &str, name: &str, kind: &str, entries: &[(&str, &str)]) -> ThemeEntry {
        ThemeEntry {
            id: id.into(),
            name: name.into(),
            kind: Some(kind.into()),
            values: values(entries),
            ..ThemeEntry::default()
        }
    }

    struct World {
        library: ThemeLibrary,
        active: Vec<String>,
    }

    /// `daylight` (shipped) and its copy `copy`, with a layer `frost` on top.
    fn world(copy: &[(&str, &str)], layer_active: bool) -> World {
        let daylight = ThemeEntry {
            provenance: Some(LibraryProvenance {
                source: "bundled".into(),
                item: None,
            }),
            ..theme(
                "daylight",
                "Daylight",
                "base",
                &[("dock.radius", "24px"), ("dock.size", "35px")],
            )
        };
        let copy = ThemeEntry {
            provenance: Some(LibraryProvenance {
                source: "duplicate".into(),
                item: Some("daylight".into()),
            }),
            ..theme("copy", "Daylight copy", "base", copy)
        };
        let frost = theme("frost", "Frosted dock", "layer", &[("dock.opacity", "0.5")]);
        World {
            library: ThemeLibrary {
                active_theme: Some("copy".into()),
                themes: vec![daylight, copy, frost],
                ..ThemeLibrary::default()
            },
            active: if layer_active {
                vec!["frost".to_owned()]
            } else {
                Vec::new()
            },
        }
    }

    fn input_of<'a>(
        registry: &'a Registry,
        world: &'a World,
        draft: &'a Values,
        saved: &'a Values,
        edited: &str,
    ) -> LookInput<'a> {
        LookInput::new(registry, draft, saved).with_document(
            Some(&world.library),
            world.library.theme(edited),
            "",
            &world.active,
            None,
        )
    }

    #[test]
    fn a_key_the_copy_shares_with_its_source_is_written_by_the_source() {
        let registry = registry();
        let world = world(&[("dock.radius", "24px"), ("dock.size", "40px")], false);
        let draft = world.library.theme("copy").unwrap().values.clone();
        let input = input_of(&registry, &world, &draft, &draft, "copy");
        let radius = provenance(&input, "dock.radius");
        assert_eq!(
            radius.author,
            Author::Base {
                doc: "daylight".into(),
                name: "Daylight".into()
            }
        );
        assert_eq!(radius.author_name, "Daylight");
        // A key that differs is the copy's own.
        let size = provenance(&input, "dock.size");
        assert_eq!(size.author, Author::Copy);
        assert_eq!(size.author_name, "Daylight copy");
        // A key nobody wrote is the registry's.
        let tint = provenance(&input, "dock.tint");
        assert_eq!(tint.author, Author::Registry);
        assert_eq!(tint.author_name, "");
    }

    #[test]
    fn a_shipped_theme_edited_as_it_is_is_its_own_base_until_a_key_changes() {
        let registry = registry();
        let world = world(&[], false);
        let saved = world.library.theme("daylight").unwrap().values.clone();
        let mut draft = saved.clone();
        let input = input_of(&registry, &world, &draft, &saved, "daylight");
        assert_eq!(
            provenance(&input, "dock.radius").author,
            Author::Base {
                doc: "daylight".into(),
                name: "Daylight".into()
            }
        );
        draft.insert("dock.radius".into(), "{shape.radius-pill}".into());
        let input = input_of(&registry, &world, &draft, &saved, "daylight");
        let changed = provenance(&input, "dock.radius");
        assert_eq!(changed.author, Author::Copy);
        assert!(changed.draft && changed.written);
        assert_eq!(changed.step, Some(Tier::Pill));
    }

    #[test]
    fn a_theme_without_a_source_writes_everything_itself() {
        let registry = registry();
        let mine = theme("mine", "Mine", "base", &[("dock.size", "20px")]);
        let library = ThemeLibrary {
            themes: vec![mine.clone()],
            ..ThemeLibrary::default()
        };
        let draft = mine.values.clone();
        let input = LookInput::new(&registry, &draft, &draft).with_document(
            Some(&library),
            library.theme("mine"),
            "",
            &[],
            None,
        );
        assert_eq!(provenance(&input, "dock.size").author, Author::Copy);
    }

    #[test]
    fn an_active_layer_above_masks_the_document_and_signs_the_line() {
        let registry = registry();
        let world = world(&[("dock.opacity", "0.9")], true);
        let draft = world.library.theme("copy").unwrap().values.clone();
        let input = input_of(&registry, &world, &draft, &draft, "copy");
        let masked = provenance(&input, "dock.opacity");
        assert_eq!(
            masked.author,
            Author::Layer {
                id: "frost".into(),
                name: "Frosted dock".into()
            }
        );
        assert_eq!(input.effective("dock.opacity").as_deref(), Some("0.5"));
        assert_eq!(input.layers_on_top(), [("frost", "Frosted dock")]);
        // The layer is not above itself, and an inactive layer masks nothing.
        let layer_input = input_of(&registry, &world, &draft, &draft, "frost");
        assert!(layer_input.layers_on_top().is_empty());
        let idle = self::world(&[("dock.opacity", "0.9")], false);
        let input = input_of(&registry, &idle, &draft, &draft, "copy");
        assert_eq!(provenance(&input, "dock.opacity").author, Author::Copy);
    }

    #[test]
    fn the_theme_under_an_edited_layer_signs_what_the_layer_does_not_write() {
        let registry = registry();
        let mut world = world(&[("dock.size", "40px")], true);
        world.library.stack = vec![
            StackEntry {
                kind: "base".into(),
                id: "copy".into(),
                name: "Daylight copy".into(),
                values: values(&[("dock.size", "40px")]),
            },
            StackEntry {
                kind: "layer".into(),
                id: "frost".into(),
                name: "Frosted dock".into(),
                values: values(&[("dock.opacity", "0.5")]),
            },
        ];
        let draft = values(&[("dock.opacity", "0.5")]);
        let input = input_of(&registry, &world, &draft, &draft, "frost");
        let below = provenance(&input, "dock.size");
        assert_eq!(
            below.author,
            Author::Base {
                doc: "copy".into(),
                name: "Daylight copy".into()
            }
        );
        assert!(!below.written, "the layer does not hold the key");
        assert_eq!(input.effective("dock.size").as_deref(), Some("40px"));
        // Its own keys are the layer's own writing.
        assert_eq!(provenance(&input, "dock.opacity").author, Author::Copy);
    }

    #[test]
    fn a_default_that_follows_another_setting_names_its_source() {
        let registry = registry();
        let world = world(&[], false);
        let draft = Values::new();
        let input = input_of(&registry, &world, &draft, &draft, "copy");
        let opacity = provenance(&input, "dock.opacity");
        assert_eq!(
            opacity.alias_source,
            Some(AliasSource {
                id: "shell.background.grain.opacity".into(),
                label: "Shared background".into()
            })
        );
        let radius = provenance(&input, "dock.radius");
        assert_eq!(radius.alias_source.unwrap().label, "Large radius");
        assert_eq!(radius.step, Some(Tier::Large));
        assert_eq!(provenance(&input, "dock.size").alias_source, None);
    }

    #[test]
    fn a_free_value_where_a_source_or_tiers_exist_is_custom() {
        let registry = registry();
        let world = world(&[], false);
        let draft = values(&[
            ("dock.radius", "24px"),
            ("dock.size", "35px"),
            ("dock.opacity", "0.82"),
            ("dock.tint", "{palette.primary.500}"),
        ]);
        let input = input_of(&registry, &world, &draft, &draft, "copy");
        assert!(provenance(&input, "dock.radius").detached, "a free radius");
        assert!(
            provenance(&input, "dock.opacity").detached,
            "a free opacity"
        );
        assert!(
            !provenance(&input, "dock.size").detached,
            "no source, no tiers"
        );
        assert!(
            !provenance(&input, "dock.tint").detached,
            "it is a reference"
        );
        let pill = values(&[("dock.radius", "{shape.radius-pill}")]);
        let input = input_of(&registry, &world, &pill, &pill, "copy");
        assert!(
            !provenance(&input, "dock.radius").detached,
            "a tier is not custom"
        );
    }

    #[test]
    fn a_primary_step_is_custom_once_accent_color_no_longer_generates_it() {
        let registry = registry();
        let world = world(&[], false);
        let generated = palette_writes(&registry, "#b853ca");
        let step_200 = generated
            .iter()
            .find(|(id, _)| id == "palette.primary.200")
            .map(|(_, value)| value.as_str());
        // Accent color writes the anchor with its scale.
        let anchor = values(&[
            ("palette.primary.500", "#b853ca"),
            (
                "palette.primary.200",
                step_200.expect("the generator writes the 200 step"),
            ),
        ]);
        let input = input_of(&registry, &world, &anchor, &anchor, "copy");
        assert!(!provenance(&input, "palette.primary.200").detached);
        let typed = values(&[
            ("palette.primary.500", "#b853ca"),
            ("palette.primary.200", "#ffd27a"),
        ]);
        let input = input_of(&registry, &world, &typed, &typed, "copy");
        assert!(provenance(&input, "palette.primary.200").detached);
        // With no accent written, the scale is the default accent's: its steps are not custom.
        let none = values(&[]);
        let input = input_of(&registry, &world, &none, &none, "copy");
        assert!(!provenance(&input, "palette.primary.200").detached);
    }

    #[test]
    fn the_draft_flag_compares_with_the_saved_baseline() {
        let registry = registry();
        let world = world(&[], false);
        let saved = values(&[("dock.size", "35px")]);
        let draft = values(&[("dock.size", "36px"), ("dock.radius", "10px")]);
        let input = input_of(&registry, &world, &draft, &saved, "copy");
        assert!(provenance(&input, "dock.size").draft);
        assert!(provenance(&input, "dock.radius").draft, "added");
        assert!(!provenance(&input, "dock.tint").draft);
        let removed = Values::new();
        let input = input_of(&registry, &world, &removed, &saved, "copy");
        assert!(
            provenance(&input, "dock.size").draft,
            "removed since the save"
        );
    }

    #[test]
    fn the_shared_surfaces_are_named_by_their_role() {
        let registry = registry();
        assert_eq!(
            source_label(&registry, "shell.background.grain.opacity"),
            "Shared background"
        );
        assert_eq!(
            source_label(&registry, "surfaces.common.frame.radius"),
            "All popups"
        );
        assert_eq!(
            source_label(&registry, "modules.common.chip.enabled"),
            "All modules"
        );
        assert_eq!(source_label(&registry, "shape.radius"), "Default radius");
        assert_eq!(source_label(&registry, "shape.radius-pill"), "Pill");
        assert_eq!(source_label(&registry, "palette.primary.500"), "Accent");
        assert_eq!(source_label(&registry, "dock.size"), "Icon size");
        assert_eq!(source_label(&registry, "ghost"), "ghost");
    }
}
