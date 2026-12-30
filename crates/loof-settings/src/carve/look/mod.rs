//! The Look face of Carve, the row.
//!
//! The model half (`loof_settings_model::theme_editor::look`) says what a line is: a
//! [`RowModel`](loof_settings_model::theme_editor::look::RowModel) with its mark, its meta line, its
//! reading and its tiers. This half draws it and writes it:
//!
//! | File            | Role                                                                          |
//! | --------------- | ----------------------------------------------------------------------------- |
//! | `mod.rs`        | [`LookUi`]: what the face remembers between two frames                        |
//! | `row_view.rs`   | the row: mark, label, meta line or sentence, control, the status line         |
//! | `theme_card_menu.rs` | the menu of a Theme's card in `Change Theme`: `Duplicate` (right click, Menu key) |
//! | `tiers_view.rs` | the drawn corners and `Custom` of a line that has tiers, with the preview on the desktop, and the control under them |
//! | `theme_modal.rs`| `Change Theme`: the cards of the Themes, the desktop of the one picked, Cancel and Apply |
//! | `sides_modal.rs`| the button of a block row (`Set each side`) and its modal, one line per side or corner |
//! | `glue.rs`       | the control of a row: a compact widget per [`WidgetSpec`], editable when inherited |
//! | `actions.rs`    | the writes: one step per gesture, Undo, the scope, Why, the silent copy        |
//! | `board.rs`      | the row board of the captures (`LOOF_SETTINGS_GPUI_SHELL_DEMO=look-rows`)      |
//! | `cache.rs`      | the recipe and the funnel of the selection, built once per version of the draft |
//! | `recipe_view.rs`| the root: the four decisions with their controls and exceptions, the objects   |
//! | `inspector.rs`  | an object, a part, a state: crumbs, band, phrase, chips, rows, Effects footer  |
//! | `every_view.rs` | the editable table of every key under the selection: a decision's exceptions   |
//! | `all_view.rs`   | `All settings`: where, what, `Why this value`, `Layers`, `Your changes`  |
//! | `wallpaper.rs`  | the three colors of the picture file, first on the line of `Accent color`, read in a task, cached by stamp |
//! | `eyedropper.rs` | `Picker`: the state of the gesture; `eyedropper/zone.rs` the area it reads and the bubble, `native.rs` Win32 |
//! | `demo.rs`       | the scenarios of the captures (`LOOF_SETTINGS_GPUI_SHELL_DEMO=carve-look…`)    |
//! | `selftest.rs`   | the in-process test of the face (`LOOF_SETTINGS_GPUI_CARVE_LOOK_SELFTEST`)     |
//! | `real_selftest.rs` | Carve against a real core (`LOOF_SETTINGS_GPUI_CARVE_REALTEST`) |
//!
//! [`render`] is the one entry: the shell calls it with the selection and places what it returns
//! ([`Body`]).
//!
//! # What the views share
//!
//! - [`Shell::look_row`](crate::app::Shell) draws one row, whose name is the target of its window
//!   ([`crate::carve::row_window`]); `look_row_staged` forces a transient state for the
//!   captures.
//! - [`Shell::look_status_line`](crate::app::Shell) is the status line (during a gesture, or while a
//!   modal previews on the desktop); the footer of the window places it.
//! - [`Shell::look_write`](crate::app::Shell), `look_decide` (a decision of the recipe),
//!   `look_commit`, `look_cancel_gesture` (Esc), `look_undo` and
//!   `look_why_action` are the gestures.
//! - [`Shell::look_active`](crate::app::Shell) is true while Carve shows the Look face: the Theme
//!   editor's control writes then go through [`Shell::look_write`](crate::app::Shell).
//!
//! # Performance
//!
//! A row is built from a [`RowModel`](loof_settings_model::theme_editor::look::RowModel) the caller
//! caches by draft version; drawing it is a handful of elements and one control. A gesture writes
//! the draft on every step (the live preview, coalesced by `Shell::changed`) and keeps one entry in
//! the history; nothing runs on a timer, the end of a gesture is an event.

pub(crate) mod actions;
pub(crate) mod all_view;
pub(crate) mod board;
pub(crate) mod cache;
pub(crate) mod demo;
pub(crate) mod every_view;
pub(crate) mod eyedropper;
pub(crate) mod glue;
pub(crate) mod icons_modal;
pub(crate) mod inspector;
pub(crate) mod layer_ui;
pub(crate) mod module_icons;
pub(crate) mod real_selftest;
pub(crate) mod recipe_view;
pub(crate) mod row_view;
pub(crate) mod selftest;
pub(crate) mod sides_modal;
pub(crate) mod system_icons;
pub(crate) mod theme_card_menu;
pub(crate) mod theme_modal;
pub(crate) mod theme_modal_selftest;
pub(crate) mod tiers_view;
pub(crate) mod wallpaper;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

/// Where each icon line of the page was last painted, by the id of its target.
pub(crate) type ModuleIconTriggers = Rc<RefCell<HashMap<&'static str, gpui::Bounds<gpui::Pixels>>>>;

use gpui::{
    AnyElement, Context, Entity, IntoElement, ListAlignment, ListState, ParentElement, Styled,
    Window, px,
};
use loof_gpui_kit::text_input::TextInput;
use loof_settings_model::carve::Selection;
use loof_settings_model::engine::Values;
use loof_settings_model::layer_drafts::DocKey;
use loof_settings_model::theme_editor::look::{
    DecisionKind, EveryChips, FunnelRow, GestureLog, Place, RowMark, RowMeta,
};
use loof_settings_model::theme_editor::tree::RootInfo;

use crate::app::Shell;
use inspector::Notices;

/// The gesture in progress: from the first write to its commit (release, Enter, blur, a click).
#[derive(Clone, Debug)]
pub(crate) struct Gesture {
    /// The setting the gesture is about.
    pub property: String,
    /// The document the setting is written in: the Theme, or a layer.
    pub doc: DocKey,
    /// The draft of that document as it was before the first write: Esc gives it back.
    pub snapshot: Values,
}

/// The sentence that follows the last gesture, in place of the meta line of its row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct After {
    /// The setting whose row says it.
    pub property: String,
    /// `All Docks · Undo`.
    pub text: String,
}

/// The write of a decision of the recipe that is more than one setting: the palette of the accent,
/// the scale of the roundness, the preset of the density. (Material is one setting.)
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DecisionWrite {
    /// The primary scale from `anchor` (`#rrggbb`), and the status colors when `with_status`.
    Accent { anchor: String, with_status: bool },
    /// The default radius in pixels; the small and large steps follow by the registry's ratios.
    Roundness(f64),
    /// `compact`, `normal` or `airy`.
    Density(String),
    /// The icon pack of the modules: `gloof`, `lucide`, `fluent` or `phosphor`.
    Icons(String),
}

impl DecisionWrite {
    /// The decision it belongs to.
    pub fn kind(&self) -> DecisionKind {
        match self {
            Self::Accent { .. } => DecisionKind::Accent,
            Self::Roundness(_) => DecisionKind::Frame,
            Self::Density(_) => DecisionKind::Density,
            Self::Icons(_) => DecisionKind::Icons,
        }
    }
}

/// A tier button the pointer is on: the draft shows it, nothing is written (the picker's pattern).
#[derive(Clone, Debug)]
pub(crate) struct TierPreview {
    pub id: String,
    /// The document the preview shows it in.
    pub doc: DocKey,
    /// The draft of that document before the preview; leaving the button, or Esc, gives it back.
    pub snapshot: Values,
    /// How the line read before the preview: a button under the pointer changes neither its sign nor
    /// its meta line, or the buttons would move under the pointer.
    pub reading: Option<(RowMark, RowMeta)>,
}

/// The tier preview can no longer be undone by its button, which only hears of a mouse move over it
/// while it is drawn: the pointer left the window, or the selection moved and the button is gone.
pub(crate) fn tier_preview_is_stale(
    window_hovered: bool,
    previewed_on: Option<&Selection>,
    selection: &Selection,
) -> bool {
    !window_hovered || previewed_on != Some(selection)
}

/// The line a jump marks for a moment (`Go to…`, an old route), and whether the list still has to
/// scroll to it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EveryFlash {
    pub key: String,
    pub since: Instant,
    pub reveal: bool,
}

/// What `Every value` keeps: where it is open, its filter, its chips and its list.
pub(crate) struct EveryUi {
    /// `Every value` is open on this selection. Leaving the selection closes it.
    pub open: Option<Selection>,
    /// A decision whose exceptions are the only lines shown (`More exceptions`).
    pub only: Option<DecisionKind>,
    pub chips: EveryChips,
    /// The `Filter` field, created with the first table.
    pub filter: Option<Entity<TextInput>>,
    /// The table of the registry, which only depends on it.
    pub tree: Option<(usize, Rc<Vec<RootInfo>>)>,
    /// The table as last built, with what it was built from.
    pub built: Option<every_view::Built>,
    pub list: ListState,
    pub flash: Option<EveryFlash>,
}

impl Default for EveryUi {
    fn default() -> Self {
        Self {
            open: None,
            only: None,
            chips: EveryChips::default(),
            filter: None,
            tree: None,
            built: None,
            list: ListState::new(0, ListAlignment::Top, px(240.)),
            flash: None,
        }
    }
}

impl std::fmt::Debug for EveryUi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EveryUi")
            .field("open", &self.open)
            .field("only", &self.only)
            .field("chips", &self.chips)
            .finish_non_exhaustive()
    }
}

/// What the Look face remembers between two frames. It lives in the `Shell`, so a trip to full
/// Settings and back loses nothing.
#[derive(Debug, Default)]
pub struct LookUi {
    /// The history of the edited document: one property is one step, in the Theme or in a layer.
    pub(crate) log: GestureLog,
    /// The selection the page being edited stands on: it says which document a key is written in and
    /// at which level. The shell sets it before every write.
    pub(crate) at: Selection,
    /// Where the last Undo took the page: the object and the level of the step it undid.
    pub(crate) restored: Option<Place>,
    /// The document the history belongs to; another document starts a new history.
    pub(crate) document: Option<String>,
    pub(crate) gesture: Option<Gesture>,
    pub(crate) after: Option<After>,
    pub(crate) preview: Option<TierPreview>,
    /// The selection the tier preview was started on.
    pub(crate) preview_on: Option<Selection>,
    /// The recipe and the funnel of the selection, built once per version of the draft.
    pub(crate) cache: cache::Cache,
    /// The decision that is open on the recipe (one at a time).
    pub(crate) open: Option<DecisionKind>,
    /// The groups of Material that fold and are unfolded (`shell.background.custom-glass`,
    /// `shell.background.grain`): folded by default.
    pub(crate) glass_open: HashSet<&'static str>,
    /// The icon modal, open over the window (the `Icons` decision).
    pub(crate) icons: Option<icons_modal::IconsModal>,
    /// Where the `Icons` row was last painted: the modal opens under its right edge.
    pub(crate) icons_trigger: Rc<Cell<gpui::Bounds<gpui::Pixels>>>,
    /// `Change Theme`, open over the window.
    pub(crate) theme_modal: Option<theme_modal::ThemeModal>,
    /// The menu open on a Theme's card of `Change Theme` (`Duplicate`).
    pub(crate) theme_card_menu: Option<theme_card_menu::ThemeCardMenu>,
    /// The focus of each card of `Change Theme`, by its Theme.
    pub(crate) theme_card_focus: HashMap<String, gpui::FocusHandle>,
    /// The icon modal of a module, open over the window.
    pub(crate) module_icons: Option<module_icons::ModuleIconsModal>,
    /// Where each icon line of the page was last painted, by the id of its target (the module, the
    /// System menu, an action, Start): the modal opens under the line that opened it.
    pub(crate) module_icons_triggers: ModuleIconTriggers,
    /// The main colors of the wallpaper, under `Accent color`: read in a task, kept by
    /// the stamp of the file.
    pub(crate) wallpaper: wallpaper::WallpaperColors,
    /// `Picker` is on: the eyedropper has the pointer.
    pub(crate) eyedropper: bool,
    pub(crate) every: EveryUi,
    /// `All settings`, while it is open.
    pub(crate) all: all_view::AllUi,
    /// The `▾` of the title is open: the objects next to the one edited.
    pub(crate) crumb_menu: bool,
    /// The part unfolded in each object, by Theme node, as the Settings preferences keep it.
    pub(crate) open_parts: HashSet<String>,
    /// The preference has been read.
    pub(crate) parts_loaded: bool,
    /// The pointer is on `▾`: a press there is its own click, not one outside its menu.
    pub(crate) neighbours_hovered: bool,
    /// The Effect page asks what going narrower costs (`Only main-dock`).
    pub(crate) level_prompt: bool,
    /// The popup of the layers that is open over the window: `Only dock-right…`, or the sheet of a
    /// layer.
    pub(crate) layer_popup: Option<layer_ui::LayerPopup>,
    /// The setting whose first write for one object alone started its own appearance: its row says
    /// what the object stops following once the gesture ends ([`Shell::look_commit`]).
    pub(crate) started_own: Option<String>,
    /// The field of the name in the sheet of a layer, with the layer it was made for.
    pub(crate) layer_name: Option<(String, gpui::Entity<TextInput>)>,
    /// The row that holds the keyboard focus, as the last paint saw it (the selftest reads where
    /// `Tab` went).
    pub(crate) focused_row: Option<String>,
    /// Where the row being set stood at its last paint: it keeps its place when rows come or go
    /// above it. The rows of the options of the page share it.
    pub(crate) anchor: crate::carve::anchor::Anchor,
    /// The members of the `compose` rows of the inspector, by the id of their first member: a write
    /// on the row goes to all of them.
    pub(crate) blocks: HashMap<String, Vec<String>>,
    /// The `compose` rows of the inspector as last drawn, by the id of their first member: what the
    /// row says about its block (`Set each side`, split or not) and what the modal of the block draws.
    pub(crate) block_rows: HashMap<String, FunnelRow>,
    /// The modal of a block, open over the window: one line per side or corner. While it is open every
    /// write is a member's alone ([`actions::write_now`]).
    pub(crate) sides: Option<sides_modal::SidesModal>,
    /// The active base Look last opened its document for. Look opens the base again when the base
    /// changes (a Setup kept, another Theme activated): otherwise it would go on writing the
    /// Theme that was active before, under that Theme's name.
    pub(crate) opened: Option<String>,
    /// The Scratchpad was opened from the Popups (the core cannot say, and its own cross closes it
    /// without telling Settings: the next press then opens it again).
    pub(crate) scratchpad: bool,
}

/// The preference of the parts unfolded (`settings-ui.json`).
const OPEN_PARTS_KEY: &str = "carve-open-parts";

/// The parts left unfolded, none during a test.
pub(crate) fn load_open_parts() -> HashSet<String> {
    if crate::ui_prefs::test_session() {
        return HashSet::new();
    }
    crate::ui_prefs::read(OPEN_PARTS_KEY)
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

/// Keeps the parts unfolded. A preference that could not be written costs one click next time.
pub(crate) fn store_open_parts(parts: &HashSet<String>) {
    if crate::ui_prefs::test_session() {
        return;
    }
    let mut sorted: Vec<&String> = parts.iter().collect();
    sorted.sort();
    let _ = crate::ui_prefs::write(OPEN_PARTS_KEY, serde_json::json!(sorted));
}

impl LookUi {
    /// The history is the edited document's: another document forgets the old one.
    pub(crate) fn sync_document(&mut self, document: Option<&str>) {
        if self.document.as_deref() == document {
            return;
        }
        self.document = document.map(str::to_owned);
        self.log.clear();
        self.gesture = None;
        self.after = None;
        self.preview = None;
    }

    /// A Discard: the draft is back at its baseline, so no step of the history can be undone. An `Undo`
    /// would write back a value that was just discarded.
    pub(crate) fn forget_history(&mut self) {
        self.log.clear();
        self.gesture = None;
        self.after = None;
        self.preview = None;
    }

    /// The instance `from` is now `to` (a rename in `Options`, or its undoing): the history follows it.
    /// A layer is known by its identifier, which a rename leaves alone.
    pub(crate) fn rename_instance(&mut self, from: &str, to: &str) {
        self.log.rename_instance(from, to);
    }

    /// The setting a gesture is in progress on.
    pub(crate) fn gesture_on(&self) -> Option<&str> {
        self.gesture
            .as_ref()
            .map(|gesture| gesture.property.as_str())
    }

    /// How the line `id` read before the button under the pointer, while one is previewed.
    pub(crate) fn preview_reading(&self, id: &str) -> Option<(RowMark, &RowMeta)> {
        let preview = self.preview.as_ref().filter(|preview| preview.id == id)?;
        preview.reading.as_ref().map(|(mark, meta)| (*mark, meta))
    }

    /// The sentence the row of `id` shows after its gesture.
    pub(crate) fn sentence_of(&self, id: &str) -> Option<&str> {
        self.after
            .as_ref()
            .filter(|after| after.property == id)
            .map(|after| after.text.as_str())
    }
}

/// What the Look face hands the shell to place in the body of the window.
pub(crate) enum Body {
    /// A body that scrolls in the window's scroll area, with an optional strip glued under it (the
    /// Effects of an object).
    Scroll {
        content: AnyElement,
        pinned: Option<AnyElement>,
    },
    /// A body that fills the window and scrolls by itself: a virtualized list (`Every value`).
    Fill(AnyElement),
}

/// A line of text in the body, for the faces that cannot show anything yet.
fn note(shell: &Shell, text: &str, cx: &mut Context<Shell>) -> Body {
    let _ = shell;
    let t = loof_gpui_kit::tokens::tokens(cx);
    Body::Scroll {
        content: gpui::div()
            .text_size(px(t.typography.small))
            .text_color(t.colors.text_muted)
            .child(gpui::SharedString::from(text.to_owned()))
            .into_any_element(),
        pinned: None,
    }
}

/// The Look face for `selection`: the root page, the inspector on an object, a part or a state, and
/// the table when `All` is on.
pub(crate) fn render(
    shell: &mut Shell,
    selection: &Selection,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Body {
    render_with(shell, selection, Notices::InBody, window, cx)
}

/// [`render`] with the place of the notices (the layer being edited, who keeps their own look, the
/// layer that writes part of the page): the `Appearance` section of an object carries them in its
/// title line ([`Notices::InTitle`]).
pub(crate) fn render_with(
    shell: &mut Shell,
    selection: &Selection,
    notices: Notices,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Body {
    // The blocks are those of the page drawn this frame: a page that draws none (`Every value`) leaves
    // none, so that no write fans out from a row of an older page.
    shell.look.blocks.clear();
    shell.look.block_rows.clear();
    if shell.settings.registry().params().is_empty() {
        return note(shell, "Connect to the running core to edit the Theme.", cx);
    }
    if !shell.settings.appearance_available() {
        let reason = shell.settings.appearance_unavailable_reason();
        let text = format!(
            "The Theme cannot be edited: the core's Theme library is {}.",
            if reason.is_empty() {
                "not available"
            } else {
                reason
            }
        );
        return note(shell, &text, cx);
    }
    // Look edits the active base: the document is opened when the face first shows, and again
    // whenever the base changed since. A layer opened on purpose (`Customize`) stays while the base
    // it was opened under does.
    let base = shell.settings.active_theme_id().map(str::to_owned);
    if base.is_some() && shell.look.opened != base && shell.look_open_document() {
        shell.look.opened = base;
    }
    let stamp = cache::Stamp::of(&shell.settings);
    // `All` is a mode: it follows the selection, except to the root, whose page is the recipe (the
    // table of the whole Theme is only opened there on purpose). The exceptions of a decision do not
    // outlive it.
    if shell
        .look
        .every
        .open
        .as_ref()
        .is_some_and(|open| open != selection)
    {
        shell.look.every.open = (!selection.is_root()).then(|| selection.clone());
        shell.look.every.only = None;
    }
    // At the root the table is the whole Theme: a decision's exceptions, or a jump to a setting no
    // object holds (`Go to…`, an old route).
    if shell.look.every.open.is_some() {
        return every_view::render(shell, selection, &stamp, cx);
    }
    if selection.is_root() {
        return recipe_view::render(shell, &stamp, window, cx);
    }
    inspector::render(shell, selection, &stamp, notices, window, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_document_forgets_the_history() {
        let mut ui = LookUi::default();
        ui.sync_document(Some("daylight"));
        ui.log.begin("dock.background.grain.opacity", None);
        ui.log.finish();
        ui.after = Some(After {
            property: "dock.background.grain.opacity".to_owned(),
            text: "All Docks · Undo".to_owned(),
        });
        ui.sync_document(Some("daylight"));
        assert!(ui.log.can_undo(), "the same document keeps its history");
        ui.sync_document(Some("daylight-copy"));
        assert!(!ui.log.can_undo());
        assert!(ui.after.is_none());
    }

    #[test]
    fn the_sentence_belongs_to_one_row() {
        let ui = LookUi {
            after: Some(After {
                property: "dock.background.grain.opacity".to_owned(),
                text: "All Docks · Undo".to_owned(),
            }),
            ..LookUi::default()
        };
        assert_eq!(
            ui.sentence_of("dock.background.grain.opacity"),
            Some("All Docks · Undo")
        );
        assert_eq!(ui.sentence_of("dock.frame.radius.top-left"), None);
    }
}
