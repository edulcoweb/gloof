//! The GPUI Settings Library: Themes, Layers, Effects, Modules and Setups tabs, a
//! column of rows with a square preview, sheet in a side pane, immediate lifecycle actions.
//! Each tab is a list or a grid of cards, one choice for the whole Library ([`grid`]).
//! What is on the desktop (the base Theme and the layers in the order they apply) is not here: it is
//! the `Composition` page of Carve. The Library is the stock of what can be added.
//!
//! All that is decided (cards, states, blocks, requests, adoption of the answers without touching
//! the drafts) is in `loof_settings_model::catalog`, tested without a window. Here:
//!
//! | File | Role |
//! | --- | --- |
//! | [`files`] | GPUI's native file pickers (`prompt_for_paths`, `prompt_for_new_path`), reading of archives, writing of exports |
//! | [`actions`] | the page's gestures: tab, selection, the name and description of a Theme, double-gesture deletion, calls to the core |
//! | [`grid`] | the choice between list and grid, and the card of an item |
//! | [`view`] | the painting: tabs, toolbar, sections and rows, sheet, empty states |
//! | [`mini`] | the square preview common to the three libraries (80 px), the thumbnail of a Theme projected from its tokens, the drawing of a Setup |
//! | [`setups`] | the Setups tab: what is proper to it, and what the sheet of a Setup adds |
//! | [`share`] | `Share`: the dialog that turns the saved desktop into a `.gloof-setup` file |
//! | [`selftest`] | end-to-end test against a real core (`LOOF_SETTINGS_GPUI_LIBRARY_SELFTEST`) |
//!
//! The state specific to the page ([`LibraryUi`]) contains nothing but what the page shows: the
//! search, the usage filter, the armed deletion, the action in progress, the last message and the
//! Details fold of the sheet. The
//! drafts stay in the Settings model, which the Library never modifies.

pub mod actions;
pub mod demo;
pub mod files;
pub mod grid;
pub mod mini;
pub(crate) mod open_file;
pub mod selftest;
pub mod setups;
pub mod share;
pub(crate) mod theme_card;
pub(crate) mod theme_info;
pub mod view;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use gpui::{AppContext as _, Context, Entity, SharedString, Task};
use loof_gpui_kit::banner::BannerKind;
use loof_gpui_kit::text_input::TextInput;
use loof_settings_model::catalog::UsageFilter;
use loof_settings_model::route::LibraryTab;

use crate::app::Shell;

/// The double-gesture deletion: the first press arms, the second, within this delay, deletes
/// (2.4 s like the old Settings).
pub const ARM_TIMEOUT: Duration = Duration::from_millis(2_400);

/// An import the core refused because the Setup is in the library already: the user chooses
/// between updating it and keeping both.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflicting {
    pub params: loof_ipc::setup::ImportParams,
    /// What the core said, which names the Setup.
    pub text: SharedString,
}

/// The last message of the page: confirmation of an immediate action, import warning or
/// refusal. It stays until it is closed or another action replaces it.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub kind: BannerKind,
    pub text: SharedString,
}

/// How « Save your changes first? » is answered before a Try on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TryOnAnswer {
    /// The drafts go, then the Setup is tried on.
    Discard,
    /// The single Save opens; the Setup is tried on once it went through.
    Save,
}

/// The Theme a `Duplicate` of the Theme page just made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CopyOffer {
    pub(crate) id: String,
    pub(crate) name: String,
}

pub struct LibraryUi {
    pub(crate) search: Entity<TextInput>,
    pub(crate) usage: UsageFilter,
    /// The items are drawn as rows or as cards: one choice for every tab, kept from one session to the next.
    pub(crate) layout: grid::LibraryLayout,
    /// The Library is drawn as the panel of Carve, not as the page of Settings: what edits says
    /// `Customize` there, and `Carve this Theme` in Settings.
    pub(crate) panel: bool,
    /// The sheet of an item opens beside the list, not in its place: a row then opens it with a
    /// click and needs no button of its own for it.
    pub(crate) sheet_beside: bool,
    /// The pane beside the list stays open once an item opened it: a tab without a selection shows
    /// it empty, so that the list does not move; only its cross closes it (owner's decision of
    /// 6 Dec).
    pub(crate) pane_open: bool,
    /// The armed deletion: the item whose first press took place.
    pub(crate) armed: Option<(LibraryTab, String)>,
    pub(crate) arm_timer: Option<Task<()>>,
    /// The immediate action in progress: the buttons are inactive, the label says which.
    pub(crate) busy: Option<SharedString>,
    pub(crate) notice: Option<Notice>,
    /// The last folder of an export or an import, to reopen the picker there.
    pub(crate) last_dir: Option<PathBuf>,
    /// The sheet's Details zone is open: folded by default, remembered for the session.
    pub(crate) details_open: bool,
    /// The Setups whose analysis was asked of the core (once each).
    pub(crate) analysing: BTreeSet<String>,
    /// The import that waits for the user's choice.
    pub(crate) conflict: Option<Conflicting>,
    /// The Share dialog, while it is open.
    pub(crate) share: Option<share::ShareUi>,
    /// The Setup whose Try on waits for the drafts to be saved or discarded: the dialog
    /// that asks is open.
    pub(crate) try_on_ask: Option<String>,
    /// The Setup tried on once the Save the dialog opened went through.
    pub(crate) try_on_after_save: Option<String>,
    /// A `Duplicate` of the Theme page is under way: its copy is offered once made.
    pub(crate) offer_copy: bool,
    /// The copy just made, and the dialog that asks whether to use it now (`Use it`, `Not now`).
    pub(crate) copy_offer: Option<CopyOffer>,
    /// The name and description dialog (`Rename`, `Duplicate`), shared by the Theme page and the
    /// Library.
    pub(crate) theme_info: Option<theme_info::ThemeInfo>,
    /// A shared file double clicked: the dialog that asks before adding it.
    pub(crate) file_offer: Option<open_file::FileOffer>,
    /// The file of that dialog is being imported: once in, a Theme is previewed.
    pub(crate) preview_import: bool,
}

impl LibraryUi {
    pub fn new(cx: &mut Context<Shell>) -> Self {
        let search =
            cx.new(|cx| TextInput::new(cx).with_placeholder("Search names, authors, traits"));
        // Typing repaints the list: the text is reread at render.
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            search,
            usage: UsageFilter::All,
            layout: grid::LibraryLayout::load(),
            panel: false,
            sheet_beside: false,
            pane_open: false,
            armed: None,
            arm_timer: None,
            busy: None,
            notice: None,
            last_dir: None,
            details_open: false,
            analysing: BTreeSet::new(),
            conflict: None,
            share: None,
            try_on_ask: None,
            try_on_after_save: None,
            offer_copy: false,
            copy_offer: None,
            theme_info: None,
            file_offer: None,
            preview_import: false,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    pub fn is_armed(&self, tab: LibraryTab, id: &str) -> bool {
        self.armed
            .as_ref()
            .is_some_and(|(armed_tab, armed_id)| *armed_tab == tab && armed_id == id)
    }
}
