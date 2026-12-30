//! The part: a fold of a page, one open at a time, remembered.
//!
//! ```text
//! v Troubleshooting ?                                                       open: no summary
//!     ...rows
//! > Windows            Starts with Windows · Taskbar hidden · Economy    ●   folded: its summary
//! ```
//!
//! The chevron on the left unfolds in place. The part is 40 px high and its name is 13 px: it
//! structures the page, where Carve's (34 px, 11 px) sits under an object. A `warn` dot on the right
//! of a folded part says that a draft lives inside. [`Parts`] is the memory: which one is open, kept
//! in `settings-ui.json` as the fold of the bar is, and `None` once every part is folded.

use gpui::{
    AnyElement, App, ElementId, FocusHandle, FontWeight, IntoElement, SharedString, Window, div,
    prelude::*, px,
};
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::activatable_row;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::tokens::Tokens;
use loof_gpui_kit::tooltip::tooltip_text;
use serde_json::Value;

/// The height of the head of a part.
pub(crate) const PART_HEIGHT: f32 = 40.;
/// The column of the title in the head of a part.
pub(crate) const TITLE_COLUMN: f32 = 196.;
/// The rows of an open part are set in from its chevron.
pub(crate) const BODY_INDENT: f32 = 20.;

/// Which part is open. The page keeps one, and the saved value carries it to the next session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Parts {
    key: &'static str,
    open: Option<String>,
}

impl Parts {
    /// The first opening of a page: `default` is open.
    pub fn new(key: &'static str, default: &str) -> Self {
        Self {
            key,
            open: Some(default.to_owned()),
        }
    }

    /// What `saved` remembers, among the parts `known`: a part that exists is open again, `null` or
    /// an empty name means every part was folded, and anything else (no file, a part that no longer
    /// exists) is the first opening.
    pub fn restore(
        key: &'static str,
        default: &str,
        saved: Option<&Value>,
        known: &[&str],
    ) -> Self {
        let open = match saved {
            Some(Value::String(id)) if known.contains(&id.as_str()) => Some(id.clone()),
            Some(Value::String(id)) if id.is_empty() => None,
            Some(Value::Null) => None,
            _ => Some(default.to_owned()),
        };
        Self { key, open }
    }

    /// The memory of the profile; a test session keeps the first opening.
    pub fn load(key: &'static str, default: &str, known: &[&str]) -> Self {
        if crate::ui_prefs::test_session() {
            return Self::new(key, default);
        }
        Self::restore(key, default, crate::ui_prefs::read(key).as_ref(), known)
    }

    /// The value the profile keeps.
    pub fn saved_value(&self) -> Value {
        self.open.clone().map_or(Value::Null, Value::String)
    }

    /// Keeps the state in the profile; a test session writes nothing.
    pub fn save(&self) -> std::io::Result<()> {
        if crate::ui_prefs::test_session() {
            return Ok(());
        }
        crate::ui_prefs::write(self.key, self.saved_value())
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.open.as_deref() == Some(id)
    }

    /// The part that is open, if one is.
    pub fn current(&self) -> Option<&str> {
        self.open.as_deref()
    }

    /// A click on the head: a folded part opens and the open one folds; the open part folds and
    /// leaves them all folded.
    pub fn toggle(&mut self, id: &str) {
        if self.is_open(id) {
            self.open = None;
        } else {
            self.open = Some(id.to_owned());
        }
    }

    /// The page sends the user to a part (a link from Home, `Go to…`): it opens, and the one that
    /// was open folds. Returns whether anything changed.
    pub fn reveal(&mut self, id: &str) -> bool {
        if self.is_open(id) {
            return false;
        }
        self.open = Some(id.to_owned());
        true
    }

    /// `Esc` at the end of the chain: the open part folds. Returns whether there was one.
    pub fn fold(&mut self) -> bool {
        self.open.take().is_some()
    }
}

/// The head of a part and, when it is open, its rows.
pub(crate) struct Part {
    pub id: SharedString,
    pub title: SharedString,
    /// What the folded part holds, or what is set in it.
    pub summary: Option<SharedString>,
    /// What the part is for, said beside its title while it is open, where the summary stands
    /// while it is folded. No title keeps a `?`.
    pub about: Option<SharedString>,
    /// A draft lives inside.
    pub unsaved: bool,
    pub open: bool,
    /// The part shows its summary and does not unfold (`Windows` while there is no core).
    pub locked: bool,
    /// The head takes the keyboard focus from this handle, so that `Esc` and a link can send it
    /// there.
    pub focus: Option<FocusHandle>,
    pub body: Vec<AnyElement>,
}

impl Part {
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>, open: bool) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            summary: None,
            about: None,
            unsaved: false,
            open,
            locked: false,
            focus: None,
            body: Vec::new(),
        }
    }

    pub fn summary(mut self, summary: impl Into<SharedString>) -> Self {
        self.summary = Some(summary.into());
        self
    }

    pub fn about(mut self, about: impl Into<SharedString>) -> Self {
        self.about = Some(about.into());
        self
    }

    pub fn unsaved(mut self, unsaved: bool) -> Self {
        self.unsaved = unsaved;
        self
    }

    pub fn locked(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    pub fn focus(mut self, focus: Option<FocusHandle>) -> Self {
        self.focus = focus;
        self
    }

    pub fn body(mut self, rows: impl IntoIterator<Item = AnyElement>) -> Self {
        self.body.extend(rows);
        self
    }

    /// The part, with `on_toggle` for a click on its head or Enter and Space on it.
    pub fn render(
        self,
        t: &Tokens,
        on_toggle: impl Fn(&mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let c = &t.colors;
        let element = ElementId::from(self.id.clone());
        let open = self.open && !self.locked;
        let head = div()
            .id(ElementId::from(SharedString::from(format!(
                "part-{}",
                self.id
            ))))
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_h(px(PART_HEIGHT))
            // The ring of the focus needs a border of its own, transparent at rest.
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(px(t.radii.control))
            .child(
                div()
                    .flex_none()
                    .child(
                        icon(
                            if open {
                                Icon::ChevronDown
                            } else {
                                Icon::ChevronRight
                            },
                            px(14.),
                        )
                        .text_color(c.text_muted),
                    )
                    .when(self.locked, |chevron| chevron.opacity(0.35)),
            )
            // The title has a column of a fixed width, so that every summary starts at the same x
            // (the prototype's `.phead` grid).
            .child(
                div()
                    .w(px(TITLE_COLUMN))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(t.typography.label))
                            .text_color(c.text_strong)
                            .child(self.title),
                    ),
            )
            // Folded, the part says what it holds; open, it says nothing of what its rows say, only
            // what it is for when it has a sentence for that. The text sits in a block inside the
            // `flex_1` box: see `Row::render` on the cached cut of an ellipsis.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t.typography.small))
                    .text_color(c.text_muted)
                    .child(
                        div()
                            .ellipsis()
                            .children(if open { self.about } else { self.summary }),
                    ),
            )
            .children((self.unsaved && !open).then(|| {
                div()
                    .id((element.clone(), "unsaved"))
                    .flex_none()
                    .mr(px(4.))
                    .size(px(6.))
                    .rounded_full()
                    .bg(c.warn)
                    .tooltip(tooltip_text("Not saved yet"))
            }));
        let head = if self.locked {
            head.into_any_element()
        } else {
            let head = match &self.focus {
                Some(handle) => head.track_focus(handle),
                None => head,
            };
            activatable_row(head, t, on_toggle)
                .hover(|style| style.bg(c.control_bg_hover))
                .into_any_element()
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(div().border_b_1().border_color(c.border_subtle).child(head))
            .children(open.then(|| {
                div()
                    .flex()
                    .flex_col()
                    .pl(px(BODY_INDENT))
                    .children(self.body)
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const KNOWN: [&str; 3] = ["troubleshooting", "windows", "about"];

    fn parts() -> Parts {
        Parts::new("system_part", "troubleshooting")
    }

    #[test]
    fn the_first_opening_is_the_default_part() {
        let parts = parts();
        assert!(parts.is_open("troubleshooting"));
        assert!(!parts.is_open("windows"));
        assert_eq!(parts.current(), Some("troubleshooting"));
    }

    #[test]
    fn one_part_is_open_at_a_time() {
        let mut parts = parts();
        parts.toggle("windows");
        assert!(parts.is_open("windows"));
        assert!(!parts.is_open("troubleshooting"));
    }

    #[test]
    fn the_open_part_folds_and_all_of_them_can_be_folded() {
        let mut parts = parts();
        parts.toggle("troubleshooting");
        assert_eq!(parts.current(), None);
        // Folded, a click opens one again.
        parts.toggle("about");
        assert!(parts.is_open("about"));
        // `Esc` folds the open one, then has nothing left to fold.
        assert!(parts.fold());
        assert!(!parts.fold());
        assert_eq!(parts.current(), None);
    }

    #[test]
    fn being_sent_to_a_part_opens_it_once() {
        let mut parts = parts();
        assert!(parts.reveal("windows"));
        assert!(parts.is_open("windows"));
        assert!(!parts.reveal("windows"));
        assert!(!parts.is_open("troubleshooting"));
    }

    #[test]
    fn the_open_part_is_remembered_and_so_is_none() {
        let mut parts = parts();
        parts.toggle("about");
        let saved = parts.saved_value();
        assert_eq!(saved, json!("about"));
        let again = Parts::restore("system_part", "troubleshooting", Some(&saved), &KNOWN);
        assert_eq!(again, parts);
        // Every part folded is a state of its own, not a missing one.
        parts.toggle("about");
        let saved = parts.saved_value();
        assert_eq!(saved, Value::Null);
        let again = Parts::restore("system_part", "troubleshooting", Some(&saved), &KNOWN);
        assert_eq!(again.current(), None);
        let empty = Parts::restore("system_part", "troubleshooting", Some(&json!("")), &KNOWN);
        assert_eq!(empty.current(), None);
    }

    #[test]
    fn nothing_usable_saved_is_the_first_opening() {
        for saved in [None, Some(json!("a part that is gone")), Some(json!(3))] {
            let parts = Parts::restore("system_part", "troubleshooting", saved.as_ref(), &KNOWN);
            assert_eq!(parts.current(), Some("troubleshooting"), "{saved:?}");
        }
    }
}
