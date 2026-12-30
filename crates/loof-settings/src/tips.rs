//! The tips of the pages: one short card at the top of a page the first time it is visited,
//! for what the page does not say by itself. Five pages have one ([`Tip`]).
//!
//! A tip is shown once: `Got it` or leaving the page marks it seen (`tips_seen` in
//! `settings-ui.json`, the keys of [`Tip::key`]). None while the tour is open (`tour`), nor in a test
//! session (`ui_prefs::test_session`). `Show` of the tour in System › About brings them back.

use std::collections::BTreeSet;

use gpui::{AnyElement, Context, FontWeight, IntoElement, div, prelude::*, px};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::tokens::{Tokens, mix_hsla};
use loof_settings_model::carve::Object;
use loof_settings_model::route::Element;
use serde_json::Value;

use crate::app::Shell;
use crate::ui_prefs;

/// The tips seen, in `settings-ui.json`: a list of keys.
const KEY: &str = "tips_seen";

/// A page that has a tip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tip {
    Theme,
    Effects,
    /// The page of the Docks or of the Bars, all of them or one.
    Objects,
    Launcher,
    Library,
}

impl Tip {
    const ALL: [Self; 5] = [
        Self::Theme,
        Self::Effects,
        Self::Objects,
        Self::Launcher,
        Self::Library,
    ];

    /// Its key in the preferences file: stable.
    const fn key(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::Effects => "effects",
            Self::Objects => "objects",
            Self::Launcher => "launcher",
            Self::Library => "library",
        }
    }

    const fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Theme => (
                "Everything starts here",
                "Colors, corners and density change every bar, dock and popup at once. Open a line to try it.",
            ),
            Self::Effects => (
                "Turn one on to see it",
                "Each Effect has its switch. Your desktop shows it right away, before you save.",
            ),
            Self::Objects => (
                "One of them, or all",
                "The page of one Dock changes that Dock only. The page Docks changes them all. Bars work the same.",
            ),
            Self::Launcher => (
                "A search box for your apps",
                "Turn it on here, then choose the shortcut that opens it.",
            ),
            Self::Library => (
                "Make it yours",
                "Themes, Effects and Modules live here. Duplicate a Theme to keep your own version of it.",
            ),
        }
    }

    /// The tip of the page of an object of the editor.
    fn of_object(object: &Object) -> Option<Self> {
        match object {
            Object::Root => Some(Self::Theme),
            Object::Effects => Some(Self::Effects),
            Object::Type { .. } | Object::Instance { .. } => Some(Self::Objects),
            Object::Launcher => Some(Self::Launcher),
            _ => None,
        }
    }
}

/// The tips seen, and the one on screen.
#[derive(Debug, Default)]
pub struct Tips {
    seen: BTreeSet<Tip>,
    showing: Option<Tip>,
}

impl Tips {
    pub fn load() -> Self {
        Self {
            seen: read(ui_prefs::read(KEY).as_ref()),
            showing: None,
        }
    }

    /// The page shown is that of `page`: a tip left behind is seen. True when `seen` changed.
    fn visit(&mut self, page: Option<Tip>) -> bool {
        let left = self.showing.filter(|showing| Some(*showing) != page);
        self.showing = page.filter(|page| !self.seen.contains(page));
        left.is_some_and(|left| self.seen.insert(left))
    }

    /// `Got it`.
    fn dismiss(&mut self) -> bool {
        self.showing
            .take()
            .is_some_and(|showing| self.seen.insert(showing))
    }

    /// Every tip shows again at the next visit.
    pub(crate) fn forget(&mut self) {
        *self = Self::default();
        self.save();
    }

    fn save(&self) {
        let keys: Vec<Value> = self.seen.iter().map(|tip| Value::from(tip.key())).collect();
        if let Err(error) = ui_prefs::write(KEY, Value::Array(keys)) {
            log::warn!("the tips seen could not be saved: {error}");
        }
    }
}

/// The tips a saved value names; a key it does not know is left out.
fn read(value: Option<&Value>) -> BTreeSet<Tip> {
    let keys: Vec<&str> = value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    Tip::ALL
        .into_iter()
        .filter(|tip| keys.contains(&tip.key()))
        .collect()
}

impl Shell {
    /// The tip of the page shown, seen or not.
    fn tip_of_page(&self) -> Option<Tip> {
        if !self.on_carve_page() {
            let library = matches!(
                self.settings.router().current().element(),
                Element::Library { .. }
            );
            return (library && self.dev.is_none()).then_some(Tip::Library);
        }
        if self.carve.library {
            return Some(Tip::Library);
        }
        if self.all_is_open() {
            return None;
        }
        Tip::of_object(self.carve.selection().object())
    }

    /// The tip at the top of the page, the first time it is visited.
    pub(crate) fn render_tip(&mut self, t: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.tour.is_some() || ui_prefs::test_session() {
            return None;
        }
        let page = self.tip_of_page();
        if self.tips.visit(page) {
            self.tips.save();
        }
        let (title, text) = self.tips.showing?.words();
        let entity = cx.entity();
        let done = Button::new("tip-done", "Got it")
            .small()
            .on_click(move |_, cx| {
                entity.update(cx, |shell, cx| {
                    if shell.tips.dismiss() {
                        shell.tips.save();
                    }
                    cx.notify();
                });
            });
        Some(
            div()
                .flex_none()
                .px(px(t.spacing.page_padding))
                .py(px(t.spacing.md))
                .child(
                    div()
                        .id("page-tip")
                        .flex()
                        .items_center()
                        .gap(px(t.spacing.lg))
                        .p(px(t.spacing.md))
                        .border_1()
                        .border_color(t.colors.control_border_selected)
                        .rounded(px(t.radii.md))
                        .bg(mix_hsla(t.colors.primary_500, 12., t.colors.bg))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(t.typography.body))
                                .line_height(px(1.4 * t.typography.body))
                                .text_color(t.colors.text)
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.colors.text_strong)
                                        .child(title),
                                )
                                .child(text),
                        )
                        .child(done),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use loof_settings_model::nav::ObjectKind;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_tip_shows_until_its_page_is_left_then_never_again() {
        let mut tips = Tips::default();
        assert!(!tips.visit(Some(Tip::Theme)));
        assert_eq!(tips.showing, Some(Tip::Theme));
        // The same page, painted again.
        assert!(!tips.visit(Some(Tip::Theme)));
        assert_eq!(tips.showing, Some(Tip::Theme));
        // Left for a page without a tip.
        assert!(tips.visit(None));
        assert_eq!(tips.showing, None);
        assert!(!tips.visit(Some(Tip::Theme)));
        assert_eq!(tips.showing, None);
    }

    #[test]
    fn got_it_marks_the_tip_seen_on_the_spot() {
        let mut tips = Tips::default();
        tips.visit(Some(Tip::Effects));
        assert!(tips.dismiss());
        assert!(!tips.dismiss());
        tips.visit(Some(Tip::Effects));
        assert_eq!(tips.showing, None);
        // Another page still has its own.
        tips.visit(Some(Tip::Library));
        assert_eq!(tips.showing, Some(Tip::Library));
    }

    #[test]
    fn the_tips_seen_are_read_back_by_their_keys() {
        assert!(read(None).is_empty());
        assert!(read(Some(&json!("theme"))).is_empty());
        assert_eq!(
            read(Some(&json!(["theme", "gone", 4, "library"]))),
            BTreeSet::from([Tip::Theme, Tip::Library])
        );
        let keys: Vec<Value> = Tip::ALL.iter().map(|tip| tip.key().into()).collect();
        assert_eq!(read(Some(&Value::Array(keys))).len(), Tip::ALL.len());
    }

    #[test]
    fn the_pages_of_one_dock_and_of_all_docks_share_a_tip() {
        let kind = ObjectKind::Dock;
        let one = Object::instance(kind, "main_dock");
        assert_eq!(Tip::of_object(&one), Some(Tip::Objects));
        assert_eq!(Tip::of_object(&Object::Type { kind }), Some(Tip::Objects));
        assert_eq!(Tip::of_object(&Object::Root), Some(Tip::Theme));
        assert_eq!(Tip::of_object(&Object::Modules), None);
    }

    #[test]
    fn the_words_are_short_and_calm() {
        for tip in Tip::ALL {
            let (title, text) = tip.words();
            // Two lines at most in the full window.
            assert!(text.chars().count() <= 110, "{text}");
            assert!(!title.contains('!') && !text.contains('!'), "{tip:?}");
        }
    }
}
