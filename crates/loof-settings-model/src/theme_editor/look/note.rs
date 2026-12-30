//! What a change of Theme says about the objects that keep a layer of their own: one sentence and
//! one action, no page of its own.
//!
//! ```text
//! main keeps its own look · Review
//! main and side keep their own look · Review
//! Some bars keep their own look · Review
//! ```
//!
//! The sentence shows while a Theme (or a layer) is being changed and an object has a layer that holds
//! values: the new Theme does not reach them. `Review` opens the object, in its layer, on `All`, with
//! the `Changed` filter, which is the exact list of what the layer holds.

use crate::carve::{Object, Selection};
use crate::layer_mode::Host;
use crate::nav::ObjectKind;
use crate::state::SettingsModel;

/// The words next to a change of Theme, and where `Review` leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceNote {
    /// `main keeps its own look`.
    pub text: String,
    /// The action next to it.
    pub action: &'static str,
    /// The instances that keep values of their own, in the order of the configuration.
    pub names: Vec<String>,
    /// The page `Review` opens: the first of them, in its layer (its page for this object only).
    pub review: Selection,
    /// Each of them, with the settings its layer holds, for the page that shows the note.
    pub keepers: Vec<NoteKeeper>,
}

/// An instance that keeps values of its own, and the names of the settings it keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteKeeper {
    pub kind: ObjectKind,
    pub name: String,
    /// The labels of the settings its layer holds, once each, in the order of their keys.
    pub labels: Vec<String>,
}

impl InstanceNote {
    /// The note as the page of `object` shows it: only the instances whose layer reaches
    /// what the page sets. The page of the Docks names the Docks; the popups and the Launcher, which
    /// no instance's layer reaches, say nothing.
    pub fn on_page(&self, object: &Object) -> Option<InstanceNote> {
        let reaches = |kind: ObjectKind| match object {
            Object::Type { kind: page } => *page == kind,
            Object::Popups | Object::Launcher => false,
            _ => true,
        };
        let keepers: Vec<NoteKeeper> = self
            .keepers
            .iter()
            .filter(|keeper| reaches(keeper.kind))
            .cloned()
            .collect();
        note_of(keepers)
    }
}

/// The sentence and its action for `keepers`; `None` when there is none.
fn note_of(keepers: Vec<NoteKeeper>) -> Option<InstanceNote> {
    let first = keepers.first()?;
    let names: Vec<String> = keepers.iter().map(|keeper| keeper.name.clone()).collect();
    let text = match keepers.as_slice() {
        [one] => format!("{} keeps its own {}", one.name, what(&one.labels)),
        [one, two] => format!("{} and {} keep settings of their own", one.name, two.name),
        _ => {
            let bars = keepers
                .iter()
                .any(|keeper| keeper.kind == ObjectKind::StatusBar);
            let docks = keepers.iter().any(|keeper| keeper.kind == ObjectKind::Dock);
            let kind = match (bars, docks) {
                (true, false) => "bars",
                (false, true) => "docks",
                _ => "surfaces",
            };
            format!("Some {kind} keep settings of their own")
        }
    };
    Some(InstanceNote {
        text,
        action: "Review",
        review: Selection::new(Object::instance(first.kind, first.name.clone())).designated(),
        names,
        keepers,
    })
}

/// What one instance keeps, in words: `setting for Liquid`, `settings for Liquid and Radius`,
/// `settings for Liquid, Radius and 2 more`.
fn what(labels: &[String]) -> String {
    match labels {
        [] => "look".to_owned(),
        [one] => format!("setting for {one}"),
        [one, two] => format!("settings for {one} and {two}"),
        [one, two, rest @ ..] => format!("settings for {one}, {two} and {} more", rest.len()),
    }
}

impl SettingsModel {
    /// The sentence for the instances that keep their own look, while a change of Theme is pending.
    /// `None` without a change of Theme, or when no instance holds a value of its own.
    pub fn instance_look_note(&self) -> Option<InstanceNote> {
        if !self.composition().is_dirty() {
            return None;
        }
        let keepers: Vec<NoteKeeper> = [ObjectKind::StatusBar, ObjectKind::Dock]
            .into_iter()
            .flat_map(|kind| {
                self.instance_names_of(kind)
                    .into_iter()
                    .map(move |name| (kind, name))
            })
            .filter_map(|(kind, name)| {
                let layer = self.object_layer(&Host::new(kind, name.clone()))?;
                let values = self.layer_values(&layer);
                if values.is_empty() {
                    return None;
                }
                let mut labels: Vec<String> = Vec::new();
                for key in values.keys() {
                    let label = self
                        .registry()
                        .param(key)
                        .map_or_else(|| key.clone(), |param| param.label.clone());
                    if !labels.contains(&label) {
                        labels.push(label);
                    }
                }
                Some(NoteKeeper { kind, name, labels })
            })
            .collect();
        note_of(keepers)
    }
}
