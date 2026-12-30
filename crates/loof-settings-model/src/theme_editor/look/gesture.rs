//! Gestures and their Undo: one property is one step of history, and the sentence
//! that follows a gesture carries its Undo.
//!
//! ```text
//! begin(property, before)  →  the view writes while it moves  →  finish()
//! ```
//!
//! A gesture is the whole of a drag, a card click, a key press. Two `←` presses in a row on the same
//! property are **one** step: the second `begin` reopens the step of the first, which keeps the value
//! from before the first press. Another property, [`GestureLog::seal`] (Tab, a click elsewhere) or an
//! Undo starts a new step.
//!
//! The log is pure data. It never writes: [`GestureLog::undo`] returns what to restore
//! ([`Undo::applied_to`]), removed keys included, and the caller applies it to the draft and tells the
//! shell. Nothing here keeps a timer: the end of a gesture is an event, not a delay.

use super::dead::DeadReason;
use crate::carve::{Object, Reach};
use crate::engine::Values;
use crate::layer_drafts::DocKey;

/// A key a gesture changed and what it held before (`None`: the key was not in the document), in the
/// document it was changed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Touch {
    pub key: String,
    pub before: Option<String>,
    pub doc: DocKey,
}

/// Where a step was taken: the object of the page and the level it wrote. An Undo brings the page
/// back there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub object: Object,
    pub reach: Reach,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    property: String,
    /// The document of the property: a step joins the one before only in the same document and at
    /// the same level.
    doc: DocKey,
    place: Place,
    touched: Vec<Touch>,
}

impl Step {
    fn note(&mut self, doc: &DocKey, key: &str, before: Option<String>) {
        if !self
            .touched
            .iter()
            .any(|touch| touch.key == key && touch.doc == *doc)
        {
            self.touched.push(Touch {
                key: key.to_owned(),
                before,
                doc: doc.clone(),
            });
        }
    }
}

/// What an Undo restores.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Undo {
    /// The property the step was about.
    pub property: String,
    /// The keys with the value they held before the step; `None` removes the key.
    pub restore: Vec<Touch>,
    /// Where the step was taken.
    pub place: Place,
}

impl Undo {
    /// The documents the step touched, the Theme first.
    pub fn docs(&self) -> Vec<DocKey> {
        let mut docs: Vec<DocKey> = Vec::new();
        for touch in &self.restore {
            if !docs.contains(&touch.doc) {
                docs.push(touch.doc.clone());
            }
        }
        docs.sort_by_key(|doc| !matches!(doc, DocKey::Theme));
        docs
    }

    /// The document `doc` with the keys of the step it holds back as they were.
    pub fn applied_to(&self, doc: &DocKey, values: &Values) -> Values {
        let mut next = values.clone();
        for touch in self.restore.iter().filter(|touch| touch.doc == *doc) {
            match &touch.before {
                Some(value) => {
                    next.insert(touch.key.clone(), value.clone());
                }
                None => {
                    next.remove(&touch.key);
                }
            }
        }
        next
    }
}

/// The sentence that follows a gesture, in place of the meta line, always ending with its action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sentence {
    /// `All Docks · Undo`, `Every Battery · Undo`, `Only the Flyout · Undo`: the level the key writes.
    Only(String),
    /// `Theme-wide · Set it for the Dock in Dock app response › · Undo`, or `Theme-wide · Undo`.
    ThemeWide { hint: Option<String> },
    /// `Affects the Status bar, the Dock and popups · Undo`: the heirs and the readers of the setting.
    Affects(Vec<String>),
    /// `Follows Accent again · Popups too · Undo`.
    FollowsAgain {
        source: String,
        also: Option<String>,
    },
    /// `Only dock-3 · Undo`: the gesture moved a value into the layer of that object.
    OnlyNamed(String),
    /// `Follows again · Undo`: a level takes its parent's values back, and the page already says
    /// whose.
    FollowsHere,
    /// `Back to default · Undo`: the line takes its registry default, which follows nothing the
    /// screen sets.
    BackToDefault,
    /// `Popups follow Accent again · Undo`.
    OthersFollow { who: String, source: String },
    /// `Moved to Shared background · Undo`.
    MovedTo(String),
    /// `Only in Frosted dock · Undo`.
    OnlyIn(String),
    /// `Applies only when Material is Custom Blur or Custom Glass · Undo`.
    OnlyWhen(DeadReason),
    /// A sentence of the palette: `300 regenerated too · Undo`, `Status colors no longer match
    /// the accent · Undo`.
    Said(String),
    /// `Undo`.
    Plain,
}

impl Sentence {
    /// `Theme-wide`, with the way to set it for the object alone: `Set it for the Dock in App
    /// response ›`.
    pub fn theme_wide_for(object: &str, effect: &str) -> Self {
        Self::ThemeWide {
            hint: Some(format!("Set it for {object} in {effect} ›")),
        }
    }

    /// The sentence, without repeating what the document already said.
    fn text(&self) -> String {
        let lead = match self {
            Self::Only(place) => Some(super::recipe::only_words(place)),
            Self::OnlyNamed(name) => Some(format!("Only {name}")),
            Self::ThemeWide { hint } => Some(match hint {
                Some(hint) => format!("Theme-wide · {hint}"),
                None => "Theme-wide".to_owned(),
            }),
            Self::Affects(places) => Some(format!("Affects {}", join_and(places))),
            Self::FollowsAgain { source, also } => Some(match also {
                Some(also) => format!("Follows {source} again · {also} too"),
                None => format!("Follows {source} again"),
            }),
            Self::FollowsHere => Some("Follows again".to_owned()),
            Self::BackToDefault => Some("Back to default".to_owned()),
            Self::OthersFollow { who, source } => {
                let verb = if who.ends_with('s') {
                    "follow"
                } else {
                    "follows"
                };
                Some(format!("{who} {verb} {source} again"))
            }
            Self::MovedTo(place) => Some(format!("Moved to {place}")),
            Self::OnlyIn(layer) => Some(format!("Only in {layer}")),
            Self::OnlyWhen(reason) => reason.applies_only_when(),
            Self::Said(text) => Some(text.clone()),
            Self::Plain => None,
        };
        match lead {
            Some(lead) => format!("{lead} · Undo"),
            None => "Undo".to_owned(),
        }
    }
}

/// `a`, `a and b`, `a, b and c`.
fn join_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    }
}

/// The steps of the history of the edited document.
#[derive(Clone, Debug, Default)]
pub struct GestureLog {
    steps: Vec<Step>,
    /// The last step is being edited: between `begin` and `finish`.
    open: bool,
    /// The open gesture created its step (it did not join the last one).
    created: bool,
    /// The next gesture does not join the last step (Tab, a click elsewhere, an Undo).
    sealed: bool,
}

impl GestureLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// A gesture starts on `property` (the id of the setting), which held `before` in the document
    /// (`None`: no key). The same property as the last step, not sealed, joins it and keeps its first
    /// `before`; anything else opens a new step. A gesture still open on another property is closed.
    pub fn begin(&mut self, property: &str, before: Option<&str>) {
        self.begin_in(&DocKey::Theme, &Place::default(), property, before);
    }

    /// [`GestureLog::begin`] in the document `doc`, taken at `place`. A step joins the one before only
    /// in the same document and at the same level: the same property at another level is another step.
    pub fn begin_in(&mut self, doc: &DocKey, place: &Place, property: &str, before: Option<&str>) {
        let joins = !self.sealed
            && self.steps.last().is_some_and(|step| {
                step.property == property && step.doc == *doc && step.place == *place
            });
        if !joins {
            self.steps.push(Step {
                property: property.to_owned(),
                doc: doc.clone(),
                place: place.clone(),
                touched: Vec::new(),
            });
        }
        self.sealed = false;
        self.open = true;
        self.created = !joins;
        if let Some(step) = self.steps.last_mut() {
            step.note(doc, property, before.map(str::to_owned));
        }
    }

    /// The open gesture also changes `key` (Accent writes a scale, a rung moves a value): what it
    /// held before. Ignored outside a gesture, and for a key the step already holds.
    pub fn extend(&mut self, key: &str, before: Option<&str>) {
        let doc = self
            .steps
            .last()
            .map_or(DocKey::Theme, |step| step.doc.clone());
        self.extend_in(&doc, key, before);
    }

    /// [`GestureLog::extend`] for a key of another document than the step's (a gesture on the style
    /// of an instance that also writes the Theme).
    pub fn extend_in(&mut self, doc: &DocKey, key: &str, before: Option<&str>) {
        if !self.open {
            return;
        }
        if let Some(step) = self.steps.last_mut() {
            step.note(doc, key, before.map(str::to_owned));
        }
    }

    /// The gesture ends (release, Enter, blur, a card click). The step stays on the history.
    pub fn finish(&mut self) {
        self.open = false;
    }

    /// The gesture just finished joined a step whose keys may all have come back to where the step
    /// began (a toggle off then on): `back` says, for each key the step touched, whether it now
    /// holds what it held before (the caller reads its documents; the log never does). If all are
    /// back the step changes nothing and is dropped, so its Undo is not offered. `true` when it was
    /// dropped; a step with one key still different, or an open gesture, stays.
    pub fn settle(&mut self, back: impl Fn(&Touch) -> bool) -> bool {
        if self.open {
            return false;
        }
        let all_back = self
            .steps
            .last()
            .is_some_and(|step| !step.touched.is_empty() && step.touched.iter().all(back));
        if all_back {
            self.steps.pop();
            self.sealed = true;
        }
        all_back
    }

    /// Esc during the gesture: nothing was written, so the step the gesture created is dropped. A
    /// step reopened from an earlier press stays as it was.
    pub fn cancel(&mut self) {
        if self.open && self.created {
            self.steps.pop();
        }
        self.open = false;
    }

    /// The next gesture is a new step even on the same property (the focus left it).
    pub fn seal(&mut self) {
        self.open = false;
        self.sealed = true;
    }

    /// Undoes the last step: what to restore, removed keys included. The history is sealed, so the
    /// next gesture is a new step.
    pub fn undo(&mut self) -> Option<Undo> {
        self.open = false;
        self.sealed = true;
        let step = self.steps.pop()?;
        Some(Undo {
            property: step.property,
            restore: step.touched,
            place: step.place,
        })
    }

    /// The last step: the property it was about and the keys it touched.
    pub fn last_step(&self) -> Option<(&str, &[Touch])> {
        self.steps
            .last()
            .map(|step| (step.property.as_str(), step.touched.as_slice()))
    }

    /// The instance `from` is now `to`: the level a step was taken at follows it, so that an Undo still
    /// reaches the object it belongs to. The layers it wrote are known by identifier and do not move.
    pub fn rename_instance(&mut self, from: &str, to: &str) {
        for step in &mut self.steps {
            // A module placed in the instance follows it too.
            if let Object::Instance { name, .. } | Object::Module { instance: name, .. } =
                &mut step.place.object
                && name == from
            {
                *name = to.to_owned();
            }
        }
    }

    /// The document and the place of the last step.
    pub fn last_place(&self) -> Option<(&DocKey, &Place)> {
        self.steps.last().map(|step| (&step.doc, &step.place))
    }

    /// There is a step to undo.
    pub fn can_undo(&self) -> bool {
        !self.steps.is_empty()
    }

    /// How many steps the history holds.
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// The history of another document: nothing carries over.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The sentence to show after a gesture, always ending with its `Undo`.
    pub fn sentence(&mut self, kind: Sentence) -> String {
        kind.text()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(entries: &[(&str, &str)]) -> Values {
        entries
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn two_key_presses_in_a_row_on_one_property_are_one_step() {
        let mut log = GestureLog::new();
        let mut doc = Values::new();
        // `←` on Tray spacing: 7 px (the default) → 6 px → 5 px.
        for (before, after) in [(None, "6px"), (Some("6px"), "5px")] {
            log.begin("dock.modules.tray.gap", before);
            doc.insert("dock.modules.tray.gap".into(), after.into());
            log.finish();
        }
        assert_eq!(log.len(), 1);
        let undo = log.undo().expect("one step");
        assert_eq!(undo.property, "dock.modules.tray.gap");
        assert_eq!(
            undo.applied_to(&DocKey::Theme, &doc),
            Values::new(),
            "back to before the first press, the key removed"
        );
        assert!(!log.can_undo());
    }

    #[test]
    fn another_property_a_seal_or_an_undo_starts_a_new_step() {
        let mut log = GestureLog::new();
        log.begin("a", None);
        log.finish();
        log.begin("b", None);
        log.finish();
        assert_eq!(log.len(), 2);
        log.begin("b", Some("1"));
        log.finish();
        assert_eq!(log.len(), 2, "same property: joined");
        log.seal();
        log.begin("b", Some("2"));
        log.finish();
        assert_eq!(log.len(), 3, "sealed: a step of its own");
        log.undo();
        log.begin("b", Some("3"));
        log.finish();
        assert_eq!(log.len(), 3, "after an undo the next gesture is new");
    }

    #[test]
    fn undo_restores_values_and_removed_keys() {
        let mut log = GestureLog::new();
        let mut doc = values(&[("dock.frame.border.color", "raised"), ("other", "x")]);
        // Follow the accent: the key is removed; Popups too is another key of the same step.
        log.begin("dock.frame.border.color", Some("raised"));
        doc.remove("dock.frame.border.color");
        log.extend("surfaces.common.frame.border.color", Some("raised"));
        log.finish();
        let undo = log.undo().expect("a step");
        let back = undo.applied_to(&DocKey::Theme, &doc);
        assert_eq!(
            back.get("dock.frame.border.color").map(String::as_str),
            Some("raised")
        );
        assert_eq!(
            back.get("surfaces.common.frame.border.color")
                .map(String::as_str),
            Some("raised")
        );
        assert_eq!(back.get("other").map(String::as_str), Some("x"));
    }

    #[test]
    fn extend_keeps_the_first_before_and_is_ignored_outside_a_gesture() {
        let mut log = GestureLog::new();
        log.extend("k", Some("1"));
        assert!(log.is_empty());
        log.begin("a", Some("0"));
        log.extend("k", Some("1"));
        log.extend("k", Some("2"));
        log.extend("a", Some("9"));
        log.finish();
        let undo = log.undo().unwrap();
        assert_eq!(
            undo.restore,
            [
                Touch {
                    key: "a".into(),
                    before: Some("0".into()),
                    doc: DocKey::Theme
                },
                Touch {
                    key: "k".into(),
                    before: Some("1".into()),
                    doc: DocKey::Theme
                }
            ]
        );
    }

    #[test]
    fn a_step_belongs_to_its_document_and_its_level() {
        let main = DocKey::Layer("main-layer".into());
        let at_main = Place {
            object: Object::Root,
            reach: Reach::narrow("flyout"),
        };
        let mut log = GestureLog::new();
        log.begin_in(&main, &at_main, "bar.opacity", None);
        log.extend_in(&DocKey::Theme, "palette.primary.500", Some("#fff"));
        log.finish();
        // The same property in the Theme, or at another level, is a step of its own.
        log.begin("bar.opacity", None);
        log.finish();
        log.begin_in(&main, &at_main, "bar.opacity", Some("1"));
        log.finish();
        assert_eq!(log.len(), 3);
        // The same property, document and level joins.
        log.begin_in(&main, &at_main, "bar.opacity", Some("0.9"));
        log.finish();
        assert_eq!(log.len(), 3);
        let undo = log.undo().expect("a step");
        assert_eq!(undo.place, at_main);
        assert_eq!(undo.docs(), vec![main.clone()]);
        log.undo();
        log.undo();
        let theme_and_instance = {
            log.begin_in(&main, &at_main, "bar.opacity", None);
            log.extend_in(&DocKey::Theme, "palette.primary.500", Some("#fff"));
            log.finish();
            log.undo().expect("a step")
        };
        assert_eq!(theme_and_instance.docs(), [DocKey::Theme, main.clone()]);
        let theme = values(&[("palette.primary.500", "#000")]);
        let instance = values(&[("bar.opacity", "0.5")]);
        assert_eq!(
            theme_and_instance.applied_to(&DocKey::Theme, &theme),
            values(&[("palette.primary.500", "#fff")])
        );
        assert_eq!(
            theme_and_instance.applied_to(&main, &instance),
            Values::new()
        );
    }

    #[test]
    fn a_rename_takes_the_level_along_and_the_layer_stays_by_its_identifier() {
        let layer = DocKey::Layer("main-layer".into());
        let place = Place {
            object: Object::module(
                crate::nav::ObjectKind::StatusBar,
                "main",
                crate::objects::Zone::End,
                0,
                "cpu",
            ),
            reach: Reach::Parent,
        };
        let mut log = GestureLog::new();
        log.begin_in(&layer, &place, "bar.opacity", Some("1"));
        log.extend_in(&DocKey::Theme, "palette.primary.500", None);
        log.finish();
        log.rename_instance("main", "top");
        let undo = log.undo().expect("a step");
        assert_eq!(undo.docs(), [DocKey::Theme, layer.clone()]);
        assert_eq!(
            undo.place.object,
            Object::module(
                crate::nav::ObjectKind::StatusBar,
                "top",
                crate::objects::Zone::End,
                0,
                "cpu"
            )
        );
        assert_eq!(
            undo.applied_to(&layer, &values(&[("bar.opacity", "0.5")]))["bar.opacity"],
            "1"
        );
        // And back: the undoing of a rename is a rename too.
        let mut log = GestureLog::new();
        log.begin_in(&layer, &place, "bar.opacity", Some("1"));
        log.finish();
        log.rename_instance("main", "top");
        log.rename_instance("top", "main");
        assert_eq!(log.undo().unwrap().place, place);
    }

    /// What the caller says for each key: back where it began, the key absent before counting as
    /// back when it now holds `default`.
    fn back_in<'a>(doc: &'a Values, default: &'a str) -> impl Fn(&Touch) -> bool + 'a {
        move |touch| match (&touch.before, doc.get(&touch.key)) {
            (before, now) if before.as_deref() == now.map(String::as_str) => true,
            (None, Some(now)) => now == default,
            _ => false,
        }
    }

    #[test]
    fn a_toggle_off_then_on_leaves_no_step_and_no_undo() {
        let mut log = GestureLog::new();
        let mut doc = values(&[("bar.icons.tint", "on")]);
        log.begin("bar.icons.tint", Some("on"));
        doc.insert("bar.icons.tint".into(), "off".into());
        log.finish();
        assert!(!log.settle(back_in(&doc, "on")), "off: a real change");
        assert_eq!(log.len(), 1);
        log.begin("bar.icons.tint", Some("off"));
        doc.insert("bar.icons.tint".into(), "on".into());
        log.finish();
        assert!(log.settle(back_in(&doc, "on")));
        assert!(!log.can_undo(), "no step, so the sentence offers no Undo");
        // The next gesture is a step of its own.
        log.begin("bar.icons.tint", Some("on"));
        log.finish();
        assert_eq!(log.len(), 1);
    }

    #[test]
    fn a_key_absent_before_and_written_with_its_default_counts_as_back() {
        let mut log = GestureLog::new();
        let mut doc = Values::new();
        log.begin("k", None);
        doc.insert("k".into(), "off".into());
        log.finish();
        log.begin("k", Some("off"));
        doc.insert("k".into(), "on".into());
        log.finish();
        assert!(log.settle(back_in(&doc, "on")));
        assert!(log.is_empty());
    }

    #[test]
    fn a_step_that_really_changed_keeps_its_undo() {
        let mut log = GestureLog::new();
        let doc = values(&[("k", "off")]);
        log.begin("k", Some("on"));
        log.finish();
        assert!(!log.settle(back_in(&doc, "on")));
        assert_eq!(log.len(), 1);
        assert!(log.undo().is_some());
        // An absent key now written with another value changed too.
        log.begin("k", None);
        log.finish();
        assert!(!log.settle(back_in(&doc, "on")));
        assert_eq!(log.len(), 1);
    }

    #[test]
    fn a_step_of_several_keys_with_only_one_back_keeps_its_undo() {
        let mut log = GestureLog::new();
        let doc = values(&[("a", "1"), ("b", "changed")]);
        log.begin("a", Some("1"));
        log.extend("b", Some("2"));
        log.finish();
        assert!(!log.settle(back_in(&doc, "none")));
        assert_eq!(log.len(), 1);
    }

    #[test]
    fn a_gesture_still_open_is_not_settled() {
        let mut log = GestureLog::new();
        let doc = values(&[("k", "1")]);
        log.begin("k", Some("1"));
        assert!(!log.settle(back_in(&doc, "1")));
        assert_eq!(log.len(), 1);
    }

    #[test]
    fn escape_drops_a_gesture_that_wrote_nothing() {
        let mut log = GestureLog::new();
        log.begin("a", None);
        log.cancel();
        assert!(log.is_empty());
        // A step reopened from an earlier press stays.
        log.begin("a", None);
        log.finish();
        log.begin("a", Some("1"));
        log.cancel();
        assert_eq!(log.len(), 1);
        log.begin("b", Some("1"));
        log.extend("c", None);
        log.cancel();
        assert_eq!(log.len(), 1, "a new step is dropped whatever it noted");
    }

    #[test]
    fn the_sentences_are_those_of_the_spec() {
        let mut log = GestureLog::new();
        let said = |log: &mut GestureLog, kind| log.sentence(kind);
        assert_eq!(
            said(&mut log, Sentence::Only("the Flyout".into())),
            "Only the Flyout · Undo"
        );
        assert_eq!(
            said(&mut log, Sentence::Only("all Docks".into())),
            "All Docks · Undo"
        );
        assert_eq!(
            said(&mut log, Sentence::Only("all popups".into())),
            "All popups · Undo"
        );
        assert_eq!(
            said(&mut log, Sentence::FollowsHere),
            "Follows again · Undo"
        );
        assert_eq!(
            said(&mut log, Sentence::OnlyNamed("main".into())),
            "Only main · Undo"
        );
        assert_eq!(
            said(&mut log, Sentence::Only("every Battery".into())),
            "Every Battery · Undo"
        );
        assert_eq!(
            said(
                &mut log,
                Sentence::theme_wide_for("the Dock", "Dock app response")
            ),
            "Theme-wide · Set it for the Dock in Dock app response › · Undo"
        );
        assert_eq!(
            said(&mut log, Sentence::ThemeWide { hint: None }),
            "Theme-wide · Undo"
        );
        assert_eq!(
            said(
                &mut log,
                Sentence::Affects(vec![
                    "the Bar".into(),
                    "the Dock".into(),
                    "window previews".into()
                ])
            ),
            "Affects the Bar, the Dock and window previews · Undo"
        );
        assert_eq!(
            said(
                &mut log,
                Sentence::FollowsAgain {
                    source: "Accent".into(),
                    also: Some("Popups".into())
                }
            ),
            "Follows Accent again · Popups too · Undo"
        );
        assert_eq!(
            said(
                &mut log,
                Sentence::OthersFollow {
                    who: "Popups".into(),
                    source: "Accent".into()
                }
            ),
            "Popups follow Accent again · Undo"
        );
        assert_eq!(
            said(&mut log, Sentence::MovedTo("Shared background".into())),
            "Moved to Shared background · Undo"
        );
        assert_eq!(
            said(&mut log, Sentence::OnlyIn("Frosted dock".into())),
            "Only in Frosted dock · Undo"
        );
        assert_eq!(
            said(
                &mut log,
                Sentence::OnlyWhen(DeadReason::Needs {
                    param: "shell.background.material".into(),
                    label: "Material".into(),
                    values: vec!["Blur".into(), "Glass".into()]
                })
            ),
            "Applies only when Material is Blur or Glass · Undo"
        );
        assert_eq!(
            said(&mut log, Sentence::OnlyWhen(DeadReason::Unused)),
            "Undo"
        );
    }
}
