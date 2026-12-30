//! The places a value can live, from the setting itself up to the setting it follows. The
//! `◎ Where this applies` tool that drew them is gone; what stays is what `Move to …`
//! in Why needs: which step wider keeps the same value, and what stays out of it.
//!
//! ```text
//! dock.background.grain.opacity → shell.background.grain.opacity       Move to Shared background
//! surfaces.flyout.background.grain.opacity → surfaces.common.…   Move to All popups
//! Popups keep their own glass highlight (34 %) · Daylight      what a move leaves out
//! ```
//!
//! The rungs are the chain of a setting's structural sources, each named by its source. A rung exists
//! only if it has the same kind, a `simple` level and the setting would keep **the same value
//! afterwards**; there is no count and no `Everywhere`. Choosing a rung moves the value in one step:
//! written at the shared key, removed from the local one.
//!
//! # Performance
//!
//! One walk up the alias chain (two or three ids) and, per rung, one walk down the heirs of its key
//! (a handful) and one simulation of the write (a clone of the draft and a resolution). Why builds it
//! when it opens, not on the paint path.

use super::reading::read_value;
use super::recipe::{OBJECTS, object_label};
use super::row::row_label;
use super::source::{LookInput, provenance, source_label};
use crate::engine::{self, Values};
use crate::registry::{Registry, pure_alias};
use crate::theme_editor::derive::structural_source;
use crate::theme_editor::hierarchy::label_of;

/// A place a value can live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeRung {
    /// The setting the value is written at for this rung.
    pub key: String,
    /// The place by its source: `Shared background`, `All popups`. What `Move to …` says.
    pub name: String,
    /// The objects that follow the value at this rung, in the desktop's order.
    pub places: Vec<String>,
    /// The value lives here now.
    pub current: bool,
    /// What the objects that stay out of this rung say: `Popups keep their own glass highlight (34 %) ·
    /// Daylight`.
    pub keeps: Vec<String>,
    /// The draft after choosing the rung; `None` when choosing it writes nothing (the current rung,
    /// or a rung closer to the setting than the value is).
    after: Option<Values>,
}

impl ScopeRung {
    /// Choosing the rung writes something.
    pub fn moves(&self) -> bool {
        self.after.is_some()
    }
}

/// The scope of one setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeView {
    /// The setting the tool opened on.
    pub param: String,
    /// The setting itself first, then each source up the chain.
    pub rungs: Vec<ScopeRung>,
}

impl ScopeView {
    /// The index of the rung the value lives in.
    pub fn current(&self) -> Option<usize> {
        self.rungs.iter().position(|rung| rung.current)
    }

    /// The draft after choosing the rung `index`, in one step: the value is written at the rung's key
    /// and removed from the local one. `None` when it writes nothing.
    pub fn choose_rung(&self, index: usize) -> Option<Values> {
        self.rungs.get(index)?.after.clone()
    }
}

/// The scope of the setting `id` on the edited document, or `None` when it follows nothing
/// structurally (a radius that follows a tier, a setting with a literal default).
pub fn scope_of(input: &LookInput<'_>, id: &str) -> Option<ScopeView> {
    let registry = input.registry();
    let param = registry.param(id)?;
    if !param.in_theme_editor() {
        return None;
    }
    let mut chain: Vec<&str> = vec![param.id.as_str()];
    while let Some(source) = chain
        .last()
        .and_then(|last| structural_source(registry, last))
    {
        if chain.contains(&source) {
            break;
        }
        chain.push(source);
    }
    if chain.len() < 2 {
        return None;
    }
    let draft = input.values();
    // The value lives at the first key of the chain the draft writes; nothing written, it is the
    // top: the setting follows its source all the way.
    let current = chain
        .iter()
        .position(|key| draft.contains_key(*key))
        .unwrap_or(chain.len() - 1);
    let before = engine::effective_value_of(registry, draft, id).ok();
    let mut rungs = Vec::new();
    for (position, key) in chain.iter().enumerate() {
        if position != current && position > 0 && !is_eligible(registry, id, key) {
            continue;
        }
        let after = (position > current)
            .then(|| moved_up(registry, draft, &chain, current, position))
            .flatten()
            .filter(|next| engine::effective_value_of(registry, next, id).ok() == before);
        if position > current && after.is_none() {
            // The value would not stay the same, or there is nothing to move.
            continue;
        }
        let reach = reach_of(input, &chain, current, position);
        rungs.push(ScopeRung {
            key: (*key).to_owned(),
            name: capitalized(&source_label(registry, key)),
            places: reach.places,
            current: position == current,
            keeps: reach.keeps,
            after,
        });
    }
    Some(ScopeView {
        param: id.to_owned(),
        rungs,
    })
}

/// A source rung has the same kind and the `simple` level, and is a live setting of the Theme.
fn is_eligible(registry: &Registry, id: &str, key: &str) -> bool {
    let (Some(param), Some(source)) = (registry.param(id), registry.param(key)) else {
        return false;
    };
    source.document == "theme"
        && source.kind == param.kind
        && source.level == "simple"
        && source.status != "orphan"
}

/// The draft with the value of `chain[current]` moved to `chain[target]`: written there, removed from
/// the local key. `None` when the value is not written anywhere (it already is the top's).
fn moved_up(
    registry: &Registry,
    draft: &Values,
    chain: &[&str],
    current: usize,
    target: usize,
) -> Option<Values> {
    let raw = draft.get(chain[current])?;
    let mut next = draft.clone();
    next.remove(chain[current]);
    engine::set_value(registry, &next, chain[target], raw).ok()
}

struct Reach {
    places: Vec<String>,
    keeps: Vec<String>,
}

/// The objects that follow the rung `target` and the ones that keep their own value.
fn reach_of(input: &LookInput<'_>, chain: &[&str], current: usize, target: usize) -> Reach {
    let registry = input.registry();
    if target == 0 {
        return Reach {
            places: vec![place_of(registry, chain[0])],
            keeps: Vec::new(),
        };
    }
    let draft = input.values();
    let mut followers: Vec<String> = Vec::new();
    let mut keepers: Vec<String> = Vec::new();
    let mut queue = vec![chain[target]];
    let mut seen: Vec<&str> = vec![chain[target]];
    while let Some(at) = queue.pop() {
        for heir in registry.heirs_of(at) {
            let heir = heir.as_str();
            if seen.contains(&heir) {
                continue;
            }
            let Some(param) = registry.param(heir) else {
                continue;
            };
            if !param.in_theme_editor() || param.derived {
                continue;
            }
            seen.push(heir);
            // What moves, and what is unwritten, follows; a heir written with another value keeps it.
            let moving = chain[..=current].contains(&heir);
            let follows_here = moving
                || draft
                    .get(heir)
                    .is_none_or(|raw| pure_alias(raw) == Some(at));
            if follows_here {
                followers.push(heir.to_owned());
                queue.push(heir);
            } else {
                keepers.push(heir.to_owned());
            }
        }
    }
    let mut places: Vec<String> = Vec::new();
    for follower in &followers {
        let place = place_of(registry, follower);
        if !places.contains(&place) {
            places.push(place);
        }
    }
    places.sort_by_key(|place| {
        OBJECTS
            .iter()
            .position(|object| object.label == place)
            .unwrap_or(OBJECTS.len())
    });
    let mut kept_places: Vec<String> = Vec::new();
    let mut keeps: Vec<String> = Vec::new();
    for keeper in &keepers {
        let place = place_of(registry, keeper);
        if kept_places.contains(&place) {
            continue;
        }
        let raw = input.values().get(keeper).cloned().unwrap_or_default();
        let reading = read_value(registry, input.stacked(), keeper, &raw);
        let author = provenance(input, keeper).author_name;
        let verb = if place.ends_with('s') {
            "keep"
        } else {
            "keeps"
        };
        let mut line = format!(
            "{place} {verb} their own {} ({})",
            row_label(registry, keeper).to_lowercase(),
            reading.text
        );
        if !author.is_empty() {
            line.push_str(" · ");
            line.push_str(&author);
        }
        keeps.push(line);
        kept_places.push(place);
    }
    Reach { places, keeps }
}

/// The object of a setting, as the scope names it: `Dock`, `Popups`; the node's label elsewhere.
fn place_of(registry: &Registry, id: &str) -> String {
    object_label(id).map_or_else(
        || {
            label_of(
                registry,
                id.rsplit_once('.').map_or(id, |(parent, _)| parent),
            )
        },
        str::to_owned,
    )
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{ThemeEntry, ThemeLibrary};

    fn registry() -> Registry {
        Registry::from_value(&serde_json::json!({
            "facets": [], "roots": [], "macros": [],
            "nodes": [{ "id": "surfaces.flyout", "label": "Flyout", "facet": "frame" }],
            "params": [
                { "id": "shell.background.grain.opacity", "label": "Glass highlight", "kind": "number", "default": "1", "min": 0, "max": 1, "document": "theme", "level": "simple" },
                { "id": "bar.background.grain.opacity", "label": "Glass highlight", "kind": "number", "default": "{shell.background.grain.opacity}", "min": 0, "max": 1, "document": "theme", "level": "simple" },
                { "id": "dock.background.grain.opacity", "label": "Glass highlight", "kind": "number", "default": "{shell.background.grain.opacity}", "min": 0, "max": 1, "document": "theme", "level": "simple" },
                { "id": "surfaces.common.background.grain.opacity", "label": "Glass highlight", "kind": "number", "default": "{shell.background.grain.opacity}", "min": 0, "max": 1, "document": "theme", "level": "simple" },
                { "id": "surfaces.flyout.background.grain.opacity", "label": "Glass highlight", "kind": "number", "default": "{surfaces.common.background.grain.opacity}", "min": 0, "max": 1, "document": "theme", "level": "simple" },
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

    fn view(draft: &Values, id: &str) -> Option<ScopeView> {
        let registry = registry();
        let library = ThemeLibrary {
            themes: vec![ThemeEntry {
                id: "mine".into(),
                name: "Mine".into(),
                ..ThemeEntry::default()
            }],
            ..ThemeLibrary::default()
        };
        let input = LookInput::new(&registry, draft, draft).with_document(
            Some(&library),
            library.theme("mine"),
            "",
            &[],
            None,
        );
        scope_of(&input, id)
    }

    #[test]
    fn a_setting_that_follows_nothing_has_no_scope() {
        let draft = values(&[("dock.size", "40px")]);
        assert!(view(&draft, "dock.size").is_none());
        assert!(view(&draft, "ghost").is_none());
    }

    #[test]
    fn the_rungs_are_the_setting_then_the_source_with_the_objects_that_follow() {
        let draft = values(&[
            ("dock.background.grain.opacity", "0.82"),
            ("surfaces.common.background.grain.opacity", "0.34"),
        ]);
        let scope = view(&draft, "dock.background.grain.opacity").expect("a scope");
        let keys: Vec<&str> = scope.rungs.iter().map(|rung| rung.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "dock.background.grain.opacity",
                "shell.background.grain.opacity"
            ]
        );
        assert_eq!(scope.rungs[1].name, "Shared background");
        assert_eq!(scope.rungs[1].places, ["Bar", "Dock"]);
        assert_eq!(scope.current(), Some(0));
        assert_eq!(
            scope.rungs[1].keeps,
            ["Popups keep their own glass highlight (34 %) · Mine"],
            "the popups keep their value"
        );
        assert!(!scope.rungs[0].moves());
        assert!(scope.rungs[1].moves());
    }

    #[test]
    fn a_rung_is_named_by_its_source() {
        let draft = values(&[("surfaces.flyout.background.grain.opacity", "0.34")]);
        let scope = view(&draft, "surfaces.flyout.background.grain.opacity").expect("a scope");
        let names: Vec<&str> = scope.rungs.iter().map(|rung| rung.name.as_str()).collect();
        assert!(names.contains(&"All popups"), "{names:?}");
    }

    #[test]
    fn choosing_the_shared_rung_moves_the_value_in_one_step() {
        let draft = values(&[("dock.background.grain.opacity", "0.82")]);
        let scope = view(&draft, "dock.background.grain.opacity").expect("a scope");
        let moved = scope.choose_rung(1).expect("it moves");
        assert_eq!(
            moved,
            values(&[("shell.background.grain.opacity", "0.82")]),
            "written at the shared key, removed from the local one"
        );
        // The current rung and a nonexistent one write nothing.
        assert_eq!(scope.choose_rung(0), None);
        assert_eq!(scope.choose_rung(9), None);
    }

    #[test]
    fn a_setting_that_already_follows_is_at_the_top_and_the_lower_rung_writes_nothing() {
        let scope = view(&Values::new(), "dock.background.grain.opacity").expect("a scope");
        assert_eq!(scope.current(), Some(1));
        assert!(scope.rungs.iter().all(|rung| !rung.moves()));
    }

    #[test]
    fn a_rung_that_would_change_the_value_is_not_offered() {
        // The Flyout is 0.5 and the popups 0.34: moving the Flyout's value to the shared key would
        // leave it following the popups' 0.34.
        let draft = values(&[
            ("surfaces.flyout.background.grain.opacity", "0.5"),
            ("surfaces.common.background.grain.opacity", "0.34"),
        ]);
        let scope = view(&draft, "surfaces.flyout.background.grain.opacity").expect("a scope");
        let keys: Vec<&str> = scope.rungs.iter().map(|rung| rung.key.as_str()).collect();
        assert_eq!(keys[0], "surfaces.flyout.background.grain.opacity");
        assert!(
            !keys.contains(&"shell.background.grain.opacity"),
            "{keys:?}"
        );
        // The popups' own key is a rung: the same value, for every popup.
        assert!(
            keys.contains(&"surfaces.common.background.grain.opacity"),
            "{keys:?}"
        );
    }
}
