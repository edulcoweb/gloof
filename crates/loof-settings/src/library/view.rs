//! The painting of the Library: Themes · Layers · Effects · Modules · Setups tabs with counters, search
//! and quick filters, then **a full-width column of rows**:
//! 80 px square preview common to the three libraries ([`super::mini`]), identity (name,
//! version, author and provenance, traits line), state and actions on a single axis.
//!
//! - Themes and Layers (a Theme is chosen, a layer is stacked, so each has its tab): by
//!   provenance ("Yours" before "Built into gloof", empty: below). The base and the layers that are
//!   on the desktop, in the order they apply, are the `Composition` page of Carve, not a section
//!   here. The Layers tab keeps the section that says what a layer is. The body of a
//!   row opens its sheet (in the panel of Carve it previews and stays). On the page the
//!   Library changes nothing of the composition: a Theme or a layer opens on the page `Theme`
//!   (`Open in Theme`), where it is previewed and chosen (owner's decision of 6 Dec).
//! - Effects: an Effect is toggled like a layer, in the same live draft as Appearance › Effects;
//!   the packages the core set aside close the tab, with their reason and Delete.
//! - States: rest, hover (the whole row lightens), focus (ring on the row), active (primary tint
//!   and Active tag, never the `ok` green), Previewing (◐, draft not yet saved).
//! - Empty states as flat rows: nothing of yours, no layer, search with no result.
//!
//! **No editable setting** here. The sheet (Details button) follows a grammar common to the tabs:
//! header, main action to the owning section, "Used in" (each row opens the place), folded
//! Details, lifecycle (Export, Duplicate, Restore, Delete, immediate), provenance.
//!
//! The page also paints as a column of a given width ([`Shell::render_library_panel`]): the Library
//! panel of Carve (400 px). Same component; the sheet then replaces the list instead of sitting
//! beside it.
//!
//! The Setups tab has the same rows; what is proper to it is in [`super::setups`]. Its sheet is the
//! generic one, with `Try on` and `Share` for the main actions.
//!
//! All the text is in English.

use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{
    AnyElement, Context, Entity, FontWeight, Hsla, IntoElement, MouseButton, SharedString, div,
    prelude::*, px,
};
use loof_gpui_kit::banner::{Banner, BannerKind};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::choice_cards::Choice;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::segmented::Segmented;
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::tabs::{TabItem, Tabs};
use loof_gpui_kit::tokens::{Tokens, alpha_hsla, mix_hsla, tokens};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::catalog::actions::PackageAction;
use loof_settings_model::catalog::{
    self, Availability, Card, CardState, Group, LIBRARY_PREVIEW, Offer, Primary, Query, Section,
    Sheet, SheetAction, Usage, UsageFilter, UsageKind, UsedIn, Visual,
};
use loof_settings_model::route::{Element, LibraryTab};

use super::grid;
use super::mini::library_preview;
use crate::app::Shell;
use crate::section::PAGE_TOP;

/// The width of the panel the captures draw instead of the page, 0 for the page.
static PANEL_DEMO: AtomicU32 = AtomicU32::new(0);

/// The demonstrations of the captures: draw the Library as the panel of Carve, `width` wide.
pub(crate) fn demo_panel(width: Option<f32>) {
    PANEL_DEMO.store(width.map_or(0, |width| width as u32), Ordering::Relaxed);
}

/// Where the list is drawn: the width of its page and its side margin.
struct ListLayout {
    width: f32,
    pad: f32,
}

/// What a lifecycle button does of the shell.
type LifecycleRun = Box<dyn Fn(&mut Shell, &mut Context<Shell>)>;

/// Width of the sheet pane: the pane of every page (the window of a row), at the right of the
/// window, which pushes the page.
pub(super) const SHEET_WIDTH: f32 = loof_gpui_kit::row_window::WIDTH;
/// The preview in the sheet header: the projection of the rows' square, smaller.
const SHEET_PREVIEW: f32 = 56.;
/// The name in the sheet header.
const SHEET_NAME_SIZE: f32 = 16.;
/// Margins of a row: 8 px above and below the preview, 12 px on the sides.
pub(super) const ROW_PAD_X: f32 = 12.;
const ROW_PAD_Y: f32 = 8.;
/// Gap between the preview, the identity, the state and the actions.
const ROW_GAP: f32 = 16.;
/// Below this column width, the state goes under the identity and the traits line is hidden
/// (narrow fold of the mockup). It is the natural line of the Library, which the window opens at.
const NARROW_COLUMN: f32 = crate::layout::LIBRARY_LINE;
/// The narrowest column of the list: Carve's (520 px less its gutters), which the narrow layout of
/// the rows and the tight tabs are made for.
const TIGHT_COLUMN: f32 = 464.;

/// Whether the sheet of an object takes the column of the page (a cross leads back to the list)
/// rather than stand in the pane at the right of the window: the page `room` px wide (the window
/// less its sidebar) has no room for the pane, as the window of a row then floats.
fn sheet_takes_column(room: f32) -> bool {
    !crate::carve::row_window::pane_fits(room)
}

/// The tabs of the Library: the packages present. The layers have their own page,
/// `Layers`, under `Theme` in the column.
const TABS: [LibraryTab; 4] = [
    LibraryTab::Themes,
    LibraryTab::Effects,
    LibraryTab::Modules,
    LibraryTab::Setups,
];

pub(super) fn tab_id(tab: LibraryTab) -> &'static str {
    match tab {
        LibraryTab::Themes => "themes",
        LibraryTab::Layers => "layers",
        LibraryTab::Effects => "effects",
        LibraryTab::Modules => "modules",
        LibraryTab::Setups => "setups",
    }
}

fn tab_of(id: &str) -> Option<LibraryTab> {
    TABS.into_iter().find(|tab| tab_id(*tab) == id)
}

fn singular(tab: LibraryTab) -> &'static str {
    match tab {
        LibraryTab::Themes => "Theme",
        LibraryTab::Layers => "Layer",
        LibraryTab::Effects => "Effect",
        LibraryTab::Modules => "Module",
        LibraryTab::Setups => "shared desktop",
    }
}

/// The state of a Theme row, from the saved composition and its draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowState {
    Rest,
    /// In the saved composition.
    Active,
    /// In the draft only: the desktop previews it until Save or Discard.
    Previewing,
}

/// The state tag of a row: "Active" (primary accent, not the `ok` green), "◐ Previewing"
/// (information), or a discreet state ("Used in 2 objects").
#[derive(Clone, Copy)]
pub(crate) enum TagTone {
    Active,
    Previewing,
    Quiet,
}

pub(crate) fn state_tag(t: &Tokens, text: impl Into<SharedString>, tone: TagTone) -> AnyElement {
    let c = &t.colors;
    let (color, border, fill) = match tone {
        TagTone::Active => (
            c.accent_text_strong,
            c.control_border_selected,
            alpha_hsla(c.primary_500, 0.16),
        ),
        TagTone::Previewing => (
            t.cost.live,
            alpha_hsla(t.cost.live, 0.45),
            alpha_hsla(t.cost.live, 0.12),
        ),
        TagTone::Quiet => (c.text_muted, c.border_subtle, gpui::transparent_black()),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .h(px(20.))
        .px(px(8.))
        .rounded(px(t.radii.pill))
        .border_1()
        .border_color(border)
        .bg(fill)
        .text_color(color)
        .text_size(px(t.typography.small))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .map(|tag| match tone {
            TagTone::Active => tag.child(div().size(px(6.)).rounded_full().bg(c.primary_400)),
            TagTone::Previewing => tag.child(icon(Icon::Live, px(10.)).text_color(color)),
            TagTone::Quiet => tag,
        })
        .child(text.into())
        .into_any_element()
}

/// The traits line: "Glass · Rounded · Floating Dock", words separated by a dot.
pub(super) fn traits_line(t: &Tokens, traits: &[String]) -> AnyElement {
    let mut line = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(6.))
        .gap_y(px(2.))
        .text_size(px(t.typography.caption))
        .text_color(t.colors.text_muted);
    for (index, word) in traits.iter().enumerate() {
        if index > 0 {
            // The same `·` as the other lines of the Library, in the faint colour.
            line = line.child(
                div()
                    .flex_none()
                    .text_color(t.colors.text_faint)
                    .child("\u{b7}"),
            );
        }
        line = line.child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .child(SharedString::from(word.clone())),
        );
    }
    line.into_any_element()
}

/// The tags of an Effect: `Dock`, `Bar`, `Popup`, `Launcher`, each a small quiet pill, so that
/// where an Effect plays reads at a glance down a column of cards. Smaller and fainter than the state
/// tag of the same row, which stays the one thing that stands out.
pub(crate) fn tag_chips(t: &Tokens, tags: &[String]) -> AnyElement {
    let c = &t.colors;
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(4.))
        .children(tags.iter().map(|tag| {
            div()
                .flex_none()
                .h(px(16.))
                .px(px(6.))
                .flex()
                .items_center()
                .rounded(px(t.radii.pill))
                .bg(c.border_subtle)
                .text_color(c.text_muted)
                .text_size(px(t.typography.caption))
                .whitespace_nowrap()
                .child(SharedString::from(tag.clone()))
        }))
        .into_any_element()
}

/// What a press on the body of a row or a card does: it tries the item on the desktop.
/// What a click on the body of a row does: it opens the sheet of the item. The Library manages
/// resources: a click previews nothing on the desktop (owner's review of 6 Dec); `Preview` is a
/// button of the sheet, beside `Customize`. `Try on` is its own button too (it writes drafts).
pub(super) fn library_open_action(
    card: &Card,
    entity: &Entity<Shell>,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let entity = entity.clone();
    let tab = card.tab;
    let id = card.id.clone();
    move |_: &mut gpui::Window, cx: &mut gpui::App| {
        let id = id.clone();
        entity.update(cx, |shell, cx| shell.library_select(tab, Some(&id), cx));
    }
}

/// The dotted hole of an empty row, at the size of the preview.
fn hole(t: &Tokens, glyph: Icon) -> AnyElement {
    div()
        .flex_none()
        .size(px(LIBRARY_PREVIEW))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(t.radii.sm + 1.))
        .border_1()
        .border_dashed()
        .border_color(t.colors.border)
        .child(icon(glyph, px(22.)).text_color(t.colors.text_faint))
        .into_any_element()
}

// ---------------------------------------------------------------------------------------------
// Page
// ---------------------------------------------------------------------------------------------

impl Shell {
    /// The state of a Theme or Effect row: active according to what is saved (the composition, the
    /// Effect assignments), Previewing as long as the draft alone uses it.
    pub(super) fn library_row_state(&self, card: &Card) -> RowState {
        let (active, in_draft) = match card.tab {
            LibraryTab::Themes | LibraryTab::Layers => (
                matches!(card.state, CardState::Active(_)),
                self.library_theme_in_draft(card),
            ),
            LibraryTab::Effects => (
                matches!(
                    card.state,
                    CardState::UsedIn(_) | CardState::UsedInPopups(_)
                ),
                self.library_effect_in_draft(card),
            ),
            _ => {
                return if matches!(card.state, CardState::Active(_)) {
                    RowState::Active
                } else {
                    RowState::Rest
                };
            }
        };
        match (active, in_draft) {
            (false, true) => RowState::Previewing,
            (true, _) => RowState::Active,
            (false, false) => RowState::Rest,
        }
    }

    /// The composition draft uses this Theme (base of the draft, or active layer).
    fn library_theme_in_draft(&self, card: &Card) -> bool {
        let composition = self.settings.composition();
        if Self::library_is_layer(card) {
            composition.layer_enabled(&card.id)
        } else {
            composition.draft().base.as_deref() == Some(card.id.as_str())
        }
    }

    /// The Effects draft has this Effect on (the Library switch and Appearance › Effects edit the
    /// same assignment).
    fn library_effect_in_draft(&self, card: &Card) -> bool {
        // The composed assignment: an Effect of the Theme has none in the Effects draft.
        let catalog = self.settings.effects_catalog();
        catalog
            .effect(&card.id)
            .is_some_and(|effect| self.settings.effect_assignment(effect).enabled)
    }

    /// A Theme tab: base Themes, or layers. They share their rows, their sheet and their gestures.
    fn library_is_theme_tab(tab: LibraryTab) -> bool {
        matches!(tab, LibraryTab::Themes | LibraryTab::Layers)
    }

    fn library_is_layer(card: &Card) -> bool {
        matches!(&card.visual, Visual::Theme { layer: Some(_), .. })
    }

    /// The fallback Theme from which "New theme" starts (Gloof).
    fn library_factory_theme(&self) -> Option<String> {
        self.settings.library().and_then(|library| {
            library
                .themes
                .iter()
                .find(|theme| theme.undeletable && !theme.is_layer())
                .map(|theme| theme.id.clone())
        })
    }

    /// The route is Library: the current tab and the open sheet.
    pub(crate) fn library_position(&self) -> (LibraryTab, Option<String>) {
        match self.settings.router().current().element() {
            // An old route that names a layer under `themes` shows the `Layers` tab.
            Element::Library { tab, item } => match item {
                Some(id) => (catalog::tab_of_item(&self.settings, *tab, id), item.clone()),
                None => (*tab, None),
            },
            _ => (LibraryTab::Themes, None),
        }
    }

    pub(crate) fn render_library(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // The capture of the panel (`library-panel`): the column in a window of its own width.
        let demo = PANEL_DEMO.load(Ordering::Relaxed);
        if demo > 0 {
            let width = demo as f32;
            return div()
                .w(px(width))
                .h_full()
                .border_r_1()
                .border_color(tokens(cx).colors.border_subtle)
                .child(self.render_library_panel(width, cx))
                .into_any_element();
        }
        self.library_page(None, cx)
    }

    /// The Library as a column `width` wide: the panel of Carve. The same tabs, search, "On your
    /// desktop" and lists; the sheet replaces them (its close button leads back) rather than
    /// opening beside them, and the head wraps. Nothing in it reads the window.
    pub(crate) fn render_library_panel(
        &mut self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.library_page(Some(width), cx)
    }

    /// `panel`: the width of the column when it is the panel of Carve, `None` for the page.
    fn library_page(&mut self, panel: Option<f32>, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens(cx);
        let entity = cx.entity();
        let (tab, item) = self.library_position();
        // The words of what leads to Carve depend on where the Library is drawn.
        self.library.panel = panel.is_some();
        if tab == LibraryTab::Setups {
            // The cards draw what the core says about each Setup; ask for what is missing.
            self.library_analyse_setups(cx);
        }
        let pad = t.spacing.page_padding;
        // In the panel, and in a window too narrow for the pane, the sheet takes the column.
        let sheet_in_column = panel.is_some() || sheet_takes_column(self.header_width());
        self.library.sheet_beside = !sheet_in_column;
        let query = Query {
            search: self.library.search.read(cx).value().to_owned(),
            usage: self.library.usage,
        };
        let availability = catalog::availability(&self.settings, tab);
        let groups = catalog::groups(&self.settings, tab, &query);
        let sheet = item
            .as_deref()
            .and_then(|id| catalog::sheet(&self.settings, tab, id));
        // The sheet beside the list is the pane at the right of the window, as the window of a row
        // is on every other page: it pushes the page.
        let beside = !sheet_in_column && matches!(availability, Availability::Ready);
        if beside && sheet.is_some() {
            self.library.pane_open = true;
        }
        let pane = match &sheet {
            Some(sheet) if beside => Some(self.render_sheet(&t, tab, sheet, false, &entity)),
            None if beside && self.library.pane_open => Some(self.render_empty_pane(&t, &entity)),
            _ => None,
        };
        // The page is what the sidebar and the pane leave, up to its bound (it is centered beyond).
        let width = panel.unwrap_or_else(|| {
            let room = self.header_width() - if pane.is_some() { SHEET_WIDTH } else { 0. };
            room.clamp(0., crate::layout::PAGE_MAX_WIDTH)
        });

        let content: AnyElement = match &availability {
            Availability::Ready => match (&sheet, sheet_in_column) {
                // In the panel, and in a narrow page, the sheet takes the column; its cross goes back
                // to the list.
                (Some(sheet), true) => div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_sheet(&t, tab, sheet, true, &entity))
                    .into_any_element(),
                _ => {
                    let list = self.library_render_list(
                        &t,
                        tab,
                        &groups,
                        &query,
                        ListLayout { width, pad },
                        &entity,
                    );
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(list)
                        .into_any_element()
                }
            },
            Availability::Unavailable(reason) => div()
                .flex_1()
                .p(px(t.spacing.page_padding))
                .child(Banner::new(
                    "library-unavailable",
                    BannerKind::Warning,
                    format!("{} unavailable. {reason}", tab.label()),
                ))
                .into_any_element(),
        };
        let notice = self.library.notice.clone().map(|notice| {
            let entity = entity.clone();
            div().flex_none().px(px(pad)).pt(px(12.)).child(
                Banner::new("library-notice", notice.kind, notice.text).dismissible(
                    move |_, cx| {
                        entity.update(cx, |shell, cx| shell.library_dismiss_notice(cx));
                    },
                ),
            )
        });
        let busy = self.library.busy.clone().map(|label| {
            div()
                .flex_none()
                .px(px(pad))
                .pt(px(12.))
                .text_size(px(t.typography.body))
                .text_color(t.colors.text_muted)
                .child(label)
        });
        let library = div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_library_head(tab, panel.is_some(), pad, width, &entity, cx))
            .children(notice)
            .children(busy)
            .child(content)
            .children(self.library_removed_line(&t, tab, pad, &entity));
        let dialogs = [
            self.render_share_dialog(cx),
            self.render_conflict_dialog(cx),
            self.render_try_on_ask_dialog(cx),
            self.render_file_offer_dialog(cx),
            // In Carve's panel, Carve draws it over the whole window.
            panel
                .is_none()
                .then(|| self.render_theme_info_dialog(cx))
                .flatten(),
        ];
        // The page stops at its bound and centers; the panel of Carve is its own column. The
        // dialogs hang on the whole page, not on the centered column: their scrim covers it all.
        if panel.is_some() {
            library
                .children(dialogs.into_iter().flatten())
                .into_any_element()
        } else {
            div()
                .size_full()
                .flex()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(crate::layout::centered(library).h_full()),
                )
                .children(pane)
                .children(dialogs.into_iter().flatten())
                .into_any_element()
        }
    }

    /// Tabs with counters, search, quick filters, New theme and Import.
    fn render_library_head(
        &self,
        tab: LibraryTab,
        panel: bool,
        pad: f32,
        width: f32,
        entity: &Entity<Shell>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The switch of list and grid ends the row of the tabs, once for every tab; where the page cannot
        // hold a grid it would change nothing. On the narrowest page (Carve's column) the tabs draw
        // closer so that it fits beside them.
        let column = width - 2. * pad;
        let layout_switch =
            (!panel && grid::columns(column).is_some()).then(|| self.library_layout_switch(entity));
        let tabs = {
            let entity = entity.clone();
            Tabs::new("library-tabs")
                .tight(panel || column <= TIGHT_COLUMN)
                .when_some(layout_switch, |tabs, switch| tabs.trailing(switch))
                .tabs(TABS.map(|candidate| {
                    TabItem::new(tab_id(candidate), candidate.label())
                        .count(catalog::count(&self.settings, candidate))
                }))
                .selected(tab_id(tab))
                .on_select(move |id, _, cx| {
                    if let Some(next) = tab_of(id) {
                        entity.update(cx, |shell, cx| shell.library_open_tab(next, cx));
                    }
                })
        };
        let importable = !super::files::extensions(tab).is_empty();
        let import = {
            let entity = entity.clone();
            Button::new("library-import", "Import")
                .icon(Icon::Upload)
                .disabled(!importable || self.library.is_busy())
                .tooltip(if importable {
                    format!(
                        "Import a {} file. Applied immediately, no Save needed.",
                        super::files::extensions_label(tab)
                    )
                } else {
                    "Nothing to import here.".to_owned()
                })
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.library_import(tab, cx));
                })
        };
        // "New theme": a copy of the fallback Theme (immediate).
        let new_theme = (tab == LibraryTab::Themes)
            .then(|| self.library_factory_theme())
            .flatten()
            .map(|factory| {
                let entity = entity.clone();
                Button::icon_button("library-new-theme", Icon::Plus)
                    .disabled(self.library.is_busy())
                    .tooltip("New theme from Gloof. Created immediately, no Save needed.")
                    .on_click(move |_, cx| {
                        let factory = factory.clone();
                        entity.update(cx, |shell, cx| shell.library_duplicate(&factory, cx));
                    })
            });
        let filter = {
            let entity = entity.clone();
            Segmented::new("library-usage-filter")
                .choices(UsageFilter::ALL.map(|filter| Choice::new(filter.id(), filter.label())))
                .selected(self.library.usage.id())
                .on_select(move |id, _, cx| {
                    if let Some(filter) = UsageFilter::from_id(id) {
                        entity.update(cx, |shell, cx| {
                            shell.library.usage = filter;
                            cx.notify();
                        });
                    }
                })
        };
        // `Share` captures the saved desktop: it belongs to the Setups tab.
        let share = (tab == LibraryTab::Setups).then(|| self.share_button("library-share", entity));
        // The page gives the search 260 px, which it gives back down to 140 when the window is at its
        // narrowest (the line does not wrap there, and `Import` stays in the window); the panel lets
        // it take the free room of its line, and the line wraps.
        let search = if panel {
            div().flex_1().min_w(px(160.))
        } else {
            div().flex_shrink().w(px(260.)).min_w(px(140.))
        }
        .child(self.library.search.clone());
        let _ = cx;
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(12.))
            .px(px(pad))
            // The panel of Carve keeps its own top; the page starts where every rubric does.
            .pt(px(if panel { 14. } else { PAGE_TOP }))
            .child(tabs)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(panel, |row| row.flex_wrap())
                    .child(search)
                    // The usage filter is for Themes and Effects: a Setup is not "in use".
                    .when(tab != LibraryTab::Setups, |row| row.child(filter))
                    .when(!panel, |row| row.child(div().flex_1()))
                    .children(new_theme)
                    .children(share)
                    .child(import),
            )
            .into_any_element()
    }

    /// The column: type sections, provenance groups, rows and empty states.
    fn library_render_list(
        &mut self,
        t: &Tokens,
        tab: LibraryTab,
        groups: &[Group],
        query: &Query,
        layout: ListLayout,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let ListLayout { width, pad } = layout;
        let column = width - 2. * pad;
        let setups = tab == LibraryTab::Setups;
        if setups {
            self.settle_try_on();
        }
        let narrow = column < NARROW_COLUMN;
        let mut page = div().flex().flex_col().px(px(pad)).pt(px(4.)).pb(px(34.));
        // Setups keeps its groups through a search: nothing found in any of them is an empty search.
        let setups_not_found =
            setups && !query.is_neutral() && groups.iter().all(|group| group.cards.is_empty());
        if groups.is_empty() || setups_not_found {
            page = page.pt(px(16.)).child(if query.is_neutral() {
                self.library_empty_line(
                    t,
                    hole(t, Icon::NavLibrary),
                    format!("No {} installed", singular(tab)),
                    format!(
                        "Import a {} file to extend the Library.",
                        super::files::extensions_label(tab)
                    ),
                    vec![self.library_import_line_button(tab, "empty-import", entity)],
                )
            } else {
                self.library_search_empty_line(t, tab, query, entity)
            });
        }
        let mut current: Option<Option<Section>> = None;
        let mut first = true;
        for (index, group) in groups.iter().enumerate() {
            if current != Some(group.section) {
                current = Some(group.section);
                if let Some(section) = group.section {
                    page = page.child(section_header(t, section, first));
                    // A section with no item: its own empty row, not its groups.
                    let has_cards = groups[index..]
                        .iter()
                        .take_while(|other| other.section == group.section)
                        .any(|other| !other.cards.is_empty());
                    if !has_cards && let Some(text) = section.empty {
                        page = page.child(self.library_empty_line(
                            t,
                            hole(t, Icon::Layers),
                            format!("No {}", section.title.to_lowercase()),
                            text.to_owned(),
                            vec![self.library_import_line_button(
                                tab,
                                "empty-section-import",
                                entity,
                            )],
                        ));
                    }
                }
                first = false;
            }
            let section_empty = group.section.is_some_and(|section| {
                section.empty.is_some()
                    && groups
                        .iter()
                        .filter(|other| other.section == group.section)
                        .all(|other| other.cards.is_empty())
            });
            if section_empty {
                continue;
            }
            // A search that matches nothing in a group of Setups says nothing about it.
            if setups && group.cards.is_empty() && (!query.is_neutral() || group.empty.is_none()) {
                continue;
            }
            page = page.child(provenance_label(t, group));
            if group.cards.is_empty() {
                if let Some(text) = group.empty {
                    page = page.child(if setups {
                        self.setups_empty_line(t, text, entity)
                    } else {
                        self.library_slim_empty_line(t, tab, text, entity)
                    });
                }
                continue;
            }
            // The grid, where the chosen layout is a grid and the column holds one.
            if self.library.layout == grid::LibraryLayout::Grid
                && let Some(count) = grid::columns(column)
            {
                page =
                    page.child(self.library_render_cards(t, &group.cards, column, count, entity));
                continue;
            }
            let mut rows = div().flex().flex_col();
            let mut previous_lit = false;
            for (position, card) in group.cards.iter().enumerate() {
                let state = self.library_row_state(card);
                let lit = state == RowState::Active;
                if position > 0 {
                    // The rule between two rows, from the identity; absent around a tinted row.
                    rows = rows.child(
                        div()
                            .h(px(1.))
                            .ml(px(ROW_PAD_X + LIBRARY_PREVIEW + ROW_GAP))
                            .mr(px(ROW_PAD_X))
                            .when(!previous_lit && !lit, |line| {
                                line.bg(t.colors.border_subtle)
                            }),
                    );
                }
                rows = rows.child(self.library_render_row(t, card, state, narrow, entity));
                previous_lit = lit;
            }
            page = page.child(rows);
        }
        if tab == LibraryTab::Effects {
            page = page.children(self.library_set_aside(t, entity));
        }
        ScrollArea::new(SharedString::from(format!("library-list-{}", tab_id(tab))))
            .track_scroll(&self.scroll_handle(&format!("library-list-{}", tab_id(tab))))
            .flex_1()
            .min_w_0()
            .h_full()
            .child(page)
            .into_any_element()
    }

    /// A row: preview, identity, state and actions on a single axis. The body (the whole row) is
    /// a Tab stop that opens the editor (a Module: its sheet); the actions are siblings that
    /// keep their own state.
    fn library_render_row(
        &self,
        t: &Tokens,
        card: &Card,
        state: RowState,
        narrow: bool,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let c = &t.colors;
        let tab = card.tab;
        let id = card.id.clone();
        let open = library_open_action(card, entity);
        let tinted = state == RowState::Active;
        let (rest, hover): (Hsla, Hsla) = if tinted {
            (
                mix_hsla(c.primary_500, 7., c.surface),
                mix_hsla(c.primary_500, 10., c.raised),
            )
        } else {
            (gpui::transparent_black(), c.control_bg_hover)
        };
        // Like the byline row and the sheet name: the default alignment keeps the width of the
        // name (an `items_baseline` row left the name with none, only the byline showed). The
        // siblings of the name sit on its line by their own wrapper.
        let mut title = div().flex().gap(px(8.)).min_w_0().child(
            div()
                .min_w_0()
                .ellipsis()
                .text_size(px(t.typography.label))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_strong)
                .child(card.name.clone()),
        );
        if let Some(version) = &card.version {
            title = title.child(
                div().flex_none().flex().items_end().child(
                    div()
                        .text_size(px(t.typography.caption))
                        .text_color(c.text_faint)
                        .child(format!("v{version}")),
                ),
            );
        }
        // The group already says whose they are ("Built into gloof"): "by gloof" on every row only
        // repeats it; another author stays.
        let byline = card.row_byline();
        let mut tag = self.library_row_tag(t, card, state);
        let narrow_tag = if narrow { tag.take() } else { None };
        let identity = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(title)
            // A row like the title: the truncated text keeps its width there.
            .children(byline.map(|byline| {
                div().flex().min_w_0().child(
                    div()
                        .min_w_0()
                        .ellipsis()
                        .text_size(px(t.typography.small))
                        .text_color(c.text_muted)
                        .child(byline),
                )
            }))
            // Narrow: the traits are hidden (the preview description keeps them), the state
            // goes under the identity. A Module keeps them whatever the width: the surfaces it
            // fits are what tells two Modules apart. A Setup too: they say what it holds,
            // and its tooltip names the layers and Effects it only counts.
            // An Effect says where it plays with its tags, whatever the width.
            .when(
                tab == LibraryTab::Effects && !card.traits.is_empty(),
                |identity| identity.child(tag_chips(t, &card.traits)),
            )
            .when(
                tab != LibraryTab::Effects
                    && (!narrow || matches!(tab, LibraryTab::Modules | LibraryTab::Setups))
                    && !card.traits.is_empty(),
                |identity| {
                    let names = match &card.visual {
                        Visual::Setup {
                            contents: Some(contents),
                            ..
                        } => contents.names(),
                        _ => None,
                    };
                    identity.child(
                        div()
                            .id(SharedString::from(format!("row-traits-{id}")))
                            .when_some(names, |line, names| line.tooltip(tooltip_text(names)))
                            .child(traits_line(t, &card.traits)),
                    )
                },
            )
            .children(narrow_tag.map(|tag| div().mt(px(2.)).flex().child(tag)));
        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .min_w(px(108.))
            // The actions are siblings of the body: pressing them does not open the row.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(self.library_row_actions(card, entity));
        loof_gpui_kit::focus::activatable_row(
            div()
                .id(SharedString::from(format!("row-open-{}-{id}", tab_id(tab))))
                .flex()
                .items_center()
                .gap(px(ROW_GAP))
                .min_h(px(LIBRARY_PREVIEW + 2. * ROW_PAD_Y))
                .px(px(ROW_PAD_X))
                .py(px(ROW_PAD_Y))
                .rounded(px(t.radii.sm + 1.))
                .border_1()
                .border_color(gpui::transparent_black())
                .bg(rest)
                .hover(move |row| row.bg(hover)),
            t,
            open,
        )
        .child(library_preview(
            t,
            &card.visual,
            &card.id,
            &card.name,
            LIBRARY_PREVIEW,
            tinted,
        ))
        .child(identity)
        .when(!narrow, |row| {
            row.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .min_w(px(76.))
                    .children(tag),
            )
        })
        .child(actions)
        .into_any_element()
    }

    /// The state tag of a row: Active, Previewing, or the discreet usage of an Effect or a Module.
    pub(super) fn library_row_tag(
        &self,
        t: &Tokens,
        card: &Card,
        state: RowState,
    ) -> Option<AnyElement> {
        let tag = self.library_state_tag(t, card, state);
        // A shipped Theme or layer with an update waiting says so on its row: a quiet
        // badge beside its state, never a notification.
        if Self::library_is_theme_tab(card.tab) && self.settings.update_waiting(&card.id).is_some()
        {
            let badge = state_tag(t, "Update", TagTone::Quiet);
            return Some(match tag {
                Some(tag) => div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(tag)
                    .child(badge)
                    .into_any_element(),
                None => badge,
            });
        }
        tag
    }

    fn library_state_tag(&self, t: &Tokens, card: &Card, state: RowState) -> Option<AnyElement> {
        match (state, &card.state) {
            (RowState::Previewing, _) => Some(state_tag(t, "Previewing", TagTone::Previewing)),
            (RowState::Active, _) if Self::library_is_theme_tab(card.tab) => {
                Some(state_tag(t, "Active", TagTone::Active))
            }
            (RowState::Active, _) if card.tab == LibraryTab::Setups => {
                Some(state_tag(t, card.state.label(), TagTone::Active))
            }
            (_, CardState::UsedIn(_) | CardState::UsedInPopups(_)) => {
                Some(state_tag(t, card.state.label(), TagTone::Quiet))
            }
            _ => None,
        }
    }

    /// The sibling actions of a row. Base: Edit, Details. Layer: Edit, Details, and its switch in
    /// the panel of Carve only (on the page, `Open in Theme` leads to it). Effect: Edit, Details.
    /// Module: Details (the body already opens its sheet). Setup: Try on, Details.
    ///
    /// Where the sheet opens beside the list, the body of a row opens it and the sheet holds
    /// `Customize`: Edit and Details would only repeat them, so the row leaves them out.
    pub(super) fn library_row_actions(
        &self,
        card: &Card,
        entity: &Entity<Shell>,
    ) -> Vec<AnyElement> {
        let tab = card.tab;
        let key = format!("{}-{}", tab_id(tab), card.id);
        let mut actions: Vec<AnyElement> = Vec::new();
        let layer = Self::library_is_layer(card);
        let in_draft = Self::library_is_theme_tab(tab) && self.library_theme_in_draft(card);
        let beside = self.library.sheet_beside;
        match &card.primary {
            Primary::Customize(_) if beside => {}
            Primary::Customize(destination) => {
                let (entity, destination) = (entity.clone(), destination.clone());
                actions.push(
                    Button::icon_button(SharedString::from(format!("row-edit-{key}")), Icon::Edit)
                        .tooltip(if self.library.panel {
                            format!("Edit {}", card.name)
                        } else {
                            card.primary.edit_words(card.tab, false).to_owned()
                        })
                        .on_click(move |_, cx| {
                            let destination = destination.clone();
                            entity.update(cx, |shell, cx| shell.library_open(destination, cx));
                        })
                        .into_any_element(),
                );
            }
            // Never the body of the row: `Try on` writes drafts. The Setup being tried on says so
            // with its tag alone: the band under the header holds `Go back` and `Keep`, so the
            // information appears once.
            Primary::TryOn(_) => {
                if !matches!(card.state, CardState::Active(_)) {
                    let (entity, id) = (entity.clone(), card.id.clone());
                    actions.push(
                        Button::new(SharedString::from(format!("row-try-{key}")), "Try on")
                            .small()
                            .disabled(self.library.is_busy())
                            .tooltip(
                                "Your desktop previews it; nothing is saved until you Keep it. Your Windows wallpaper stays.",
                            )
                            .on_click(move |_, cx| {
                                let id = id.clone();
                                entity.update(cx, |shell, cx| shell.library_try_on(&id, cx));
                            })
                            .into_any_element(),
                    );
                }
            }
            Primary::Details => {}
        }
        if !beside {
            let (entity, id) = (entity.clone(), card.id.clone());
            actions.push(
                Button::icon_button(SharedString::from(format!("row-details-{key}")), Icon::More)
                    .tooltip("Details")
                    .on_click(move |_, cx| {
                        let id = id.clone();
                        entity.update(cx, |shell, cx| shell.library_select(tab, Some(&id), cx));
                    })
                    .into_any_element(),
            );
        }
        // On the page, the Library changes nothing of the composition (owner's decision of 6 Dec).
        if layer && self.library.panel {
            let (entity, id) = (entity.clone(), card.id.clone());
            let checked = in_draft;
            actions.push(
                div()
                    .ml(px(6.))
                    .child(
                        Switch::new(SharedString::from(format!("row-switch-{key}")), checked)
                            .compact()
                            .on_toggle(move |on, _, cx| {
                                let id = id.clone();
                                entity.update(cx, |shell, cx| {
                                    if on {
                                        shell.theme_add_layer(&id, cx);
                                    } else {
                                        shell.theme_layer_enabled(&id, false, cx);
                                    }
                                });
                            }),
                    )
                    .into_any_element(),
            );
        }
        // No switch for an Effect: the Library holds the packages; where an Effect plays is set on
        // the page of an object or of the Effect.
        actions
    }

    /// Import, as a button of an empty row.
    fn library_import_line_button(
        &self,
        tab: LibraryTab,
        id: &'static str,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let entity = entity.clone();
        Button::new(id, "Import")
            .small()
            .icon(Icon::Upload)
            .disabled(super::files::extensions(tab).is_empty() || self.library.is_busy())
            .on_click(move |_, cx| {
                entity.update(cx, |shell, cx| shell.library_import(tab, cx));
            })
            .into_any_element()
    }

    /// A full empty row: the hole in place of the preview, a title, a text, actions.
    fn library_empty_line(
        &self,
        t: &Tokens,
        hole: AnyElement,
        title: String,
        text: String,
        actions: Vec<AnyElement>,
    ) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .min_h(px(LIBRARY_PREVIEW + 2. * ROW_PAD_Y))
            .px(px(ROW_PAD_X))
            .py(px(ROW_PAD_Y))
            .child(hole)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(t.typography.label))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.text)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(t.typography.small))
                            .text_color(t.colors.text_muted)
                            .child(text),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .children(actions),
            )
            .into_any_element()
    }

    /// The Effect packages the core has set aside, last in the Effects tab (they left
    /// Appearance › Effects, which only shows what is applied). Each row gives its reason and, if
    /// the package allows it, the double-gesture deletion; the outcome shows in the page notice.
    fn library_set_aside(&self, t: &Tokens, entity: &Entity<Shell>) -> Option<AnyElement> {
        let invalid = self.settings.effects().invalid_effects();
        if invalid.is_empty() {
            return None;
        }
        let busy = self.library.is_busy();
        let group = Group {
            section: None,
            title: "Set aside",
            hint: Some("Could not be loaded, so applied nowhere. The other Effects keep working."),
            cards: Vec::new(),
            empty: None,
        };
        let rows = invalid.into_iter().map(|effect| {
            let armed = self.library.is_armed(LibraryTab::Effects, &effect.id);
            let mut actions: Vec<AnyElement> = Vec::new();
            if effect.deletable {
                if armed {
                    let entity = entity.clone();
                    actions.push(
                        Button::new(
                            SharedString::from(format!("set-aside-cancel-{}", effect.id)),
                            "Cancel",
                        )
                        .small()
                        .ghost()
                        .on_click(move |_, cx| {
                            entity.update(cx, |shell, cx| shell.library_cancel_delete(cx));
                        })
                        .into_any_element(),
                    );
                }
                let (entity, id) = (entity.clone(), effect.id.clone());
                actions.push(
                    Button::new(
                        SharedString::from(format!("set-aside-delete-{}", effect.id)),
                        if armed {
                            "Click again to delete"
                        } else {
                            "Delete"
                        },
                    )
                    .small()
                    .danger()
                    .disabled(busy)
                    .on_click(move |_, cx| {
                        let id = id.clone();
                        entity.update(cx, |shell, cx| {
                            shell.library_delete(LibraryTab::Effects, &id, cx)
                        });
                    })
                    .into_any_element(),
                );
            }
            let reason = if effect.reason.is_empty() {
                "The package could not be read.".to_owned()
            } else {
                effect.reason
            };
            div()
                .flex()
                .items_center()
                .gap(px(ROW_GAP))
                .min_h(px(LIBRARY_PREVIEW + 2. * ROW_PAD_Y))
                .px(px(ROW_PAD_X))
                .py(px(ROW_PAD_Y))
                .child(hole(t, Icon::Warning))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(px(t.typography.label))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.colors.text_strong)
                                .child(effect.id),
                        )
                        .child(
                            div()
                                .text_size(px(t.typography.small))
                                .text_color(t.colors.warn)
                                .child(reason),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .children(actions),
                )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .child(provenance_label(t, &group))
                .children(rows)
                .into_any_element(),
        )
    }

    /// An empty provenance group ("Yours"): a thin row, under the filled groups.
    fn library_slim_empty_line(
        &self,
        t: &Tokens,
        tab: LibraryTab,
        text: &'static str,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let new_theme = (tab == LibraryTab::Themes)
            .then(|| self.library_factory_theme())
            .flatten()
            .map(|factory| {
                let entity = entity.clone();
                Button::new("empty-new-theme", "New theme")
                    .small()
                    .ghost()
                    .icon(Icon::Plus)
                    .disabled(self.library.is_busy())
                    .on_click(move |_, cx| {
                        let factory = factory.clone();
                        entity.update(cx, |shell, cx| shell.library_duplicate(&factory, cx));
                    })
                    .into_any_element()
            });
        div()
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .min_h(px(44.))
            .px(px(ROW_PAD_X))
            .py(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.colors.text_muted)
                    .child(text),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .children(new_theme)
                    .child(self.library_import_line_button(
                        tab,
                        if tab == LibraryTab::Layers {
                            "empty-yours-layers-import"
                        } else {
                            "empty-yours-import"
                        },
                        entity,
                    )),
            )
            .into_any_element()
    }

    /// A search with no result: a row of the column, with Clear search.
    pub(super) fn library_search_empty_line(
        &self,
        t: &Tokens,
        tab: LibraryTab,
        query: &Query,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let search = query.search.trim();
        let title = if search.is_empty() {
            format!("No matching {}", singular(tab))
        } else {
            format!("No {} matches “{search}”", singular(tab))
        };
        let text = if Self::library_is_theme_tab(tab) {
            "Search looks at names, authors and traits such as Glass or Square."
        } else {
            "Search looks at names, authors and the surfaces a package targets."
        };
        let clear = {
            let entity = entity.clone();
            Button::new("empty-clear-search", "Clear search")
                .small()
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        shell
                            .library
                            .search
                            .update(cx, |input, cx| input.set_value("", cx));
                        shell.library.usage = UsageFilter::All;
                        cx.notify();
                    });
                })
                .into_any_element()
        };
        self.library_empty_line(
            t,
            hole(t, Icon::Search),
            title,
            text.to_owned(),
            vec![clear],
        )
    }

    // -----------------------------------------------------------------------------------------
    // Sheet in a side pane: header, main action, Used in, Details, lifecycle,
    // provenance, always in this order; an empty area is not painted.
    // -----------------------------------------------------------------------------------------

    fn render_sheet(
        &self,
        t: &Tokens,
        tab: LibraryTab,
        sheet: &Sheet,
        full_width: bool,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let item = sheet.card.id.as_str();
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            // In the panel the sheet shares the margin of the rest of the column.
            .px(px(if full_width {
                t.spacing.page_padding
            } else {
                16.
            }))
            .py(px(16.))
            .child(self.sheet_header(t, tab, sheet, entity))
            .children(self.sheet_setup_picture(t, sheet))
            .children(self.sheet_action(t, sheet, entity))
            .children(self.sheet_update_line(t, sheet, entity))
            .children(
                sheet
                    .used_in
                    .as_ref()
                    .map(|used| self.sheet_used_in(t, tab, item, used, entity)),
            )
            .children(
                (!sheet.details.is_empty()).then(|| self.sheet_details(t, &sheet.details, entity)),
            )
            .child(self.sheet_footer(t, tab, sheet, entity));
        // Beside the list the sheet has its own width and a rule; in the panel it is the column.
        let pane = if full_width {
            div().w_full().min_w_0().h_full()
        } else {
            div()
                .w(px(SHEET_WIDTH))
                .flex_none()
                .h_full()
                .border_l_1()
                .border_color(t.colors.border_subtle)
        };
        pane.bg(t.colors.surface)
            .child(
                ScrollArea::new(SharedString::from(format!("library-sheet-{}", tab_id(tab))))
                    .track_scroll(&self.scroll_handle(&format!("library-sheet-{}", tab_id(tab))))
                    .size_full()
                    .child(body),
            )
            .into_any_element()
    }

    /// The pane beside the list when the tab has no selection: it stays where it was, so that the
    /// list does not move from one tab to the next; its cross closes it.
    fn render_empty_pane(&self, t: &Tokens, entity: &Entity<Shell>) -> AnyElement {
        let close = {
            let entity = entity.clone();
            Button::icon_button("sheet-close-empty", Icon::Close)
                .ghost()
                .small()
                .tooltip("Close details")
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.library_close_pane(cx));
                })
        };
        div()
            .w(px(SHEET_WIDTH))
            .flex_none()
            .h_full()
            .border_l_1()
            .border_color(t.colors.border_subtle)
            .bg(t.colors.surface)
            .flex()
            .flex_col()
            .p(px(16.))
            .child(div().flex().justify_end().child(close))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(t.typography.body))
                    .text_color(t.colors.text_muted)
                    .child("Select an item to see its details"),
            )
            .into_any_element()
    }

    /// Area 1: the 56 px preview, the name, a role line, the cross. Neither category nor provenance: the tab says one, the sheet foot the other.
    fn sheet_header(
        &self,
        t: &Tokens,
        tab: LibraryTab,
        sheet: &Sheet,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let card = &sheet.card;
        let close = {
            let entity = entity.clone();
            Button::icon_button("sheet-close", Icon::Close)
                .ghost()
                .small()
                .tooltip("Close details")
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.library_select(tab, None, cx));
                })
        };
        let name = div().flex().gap(px(t.spacing.md)).min_w_0().child(
            div()
                .min_w_0()
                .ellipsis()
                .text_size(px(SHEET_NAME_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text_strong)
                .child(card.name.clone()),
        );
        let is_setup = matches!(card.visual, Visual::Setup { .. });
        div()
            .flex()
            .items_start()
            .gap(px(12.))
            // A Setup is drawn wide, under the header.
            .when(!is_setup, |header| {
                header.child(library_preview(
                    t,
                    &card.visual,
                    &card.id,
                    &card.name,
                    SHEET_PREVIEW,
                    false,
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .pt(px(4.))
                    .child(name)
                    // « by Mira · Remix of Harbor by Joe »
                    .children(card.byline.clone().filter(|_| is_setup).map(|byline| {
                        div()
                            .text_size(px(t.typography.small))
                            .text_color(t.colors.text_muted)
                            .child(byline)
                    }))
                    // All of it: GPUI cuts a clamp of several lines without an ellipsis, so none is set.
                    .children(sheet.role.clone().map(|role| {
                        div()
                            .text_size(px(t.typography.body))
                            .text_color(t.colors.text_muted)
                            .child(role)
                    })),
            )
            .child(div().flex_none().child(close))
            .into_any_element()
    }

    /// The line of the sheet of a Theme or layer that has an update waiting: the same
    /// mention as on its row, with the versions, and the way to Updates, where it is decided.
    fn sheet_update_line(
        &self,
        t: &Tokens,
        sheet: &Sheet,
        entity: &Entity<Shell>,
    ) -> Option<AnyElement> {
        let id = sheet.card.id.clone();
        let update = self.settings.update_waiting(&id)?;
        let versions = format!("{} \u{2192} {}", update.from, update.to);
        let review = {
            let (entity, id) = (entity.clone(), id.clone());
            Button::new("sheet-update-review", "Review in Updates")
                .small()
                .on_click(move |_, cx| {
                    let id = id.clone();
                    entity.update(cx, |shell, cx| shell.review_theme_update(&id, cx));
                })
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(state_tag(t, "Update available", TagTone::Quiet))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ellipsis()
                        .text_size(px(t.typography.small))
                        .text_color(t.colors.text_muted)
                        .child(versions),
                )
                .child(div().flex_none().child(review))
                .into_any_element(),
        )
    }

    /// The discreet line at the foot of the `Themes` and `Layers` tabs when shipped ones were
    /// removed: `3 shipped Themes removed`, and `Bring them back`, immediate like `Import`.
    fn library_removed_line(
        &self,
        t: &Tokens,
        tab: LibraryTab,
        pad: f32,
        entity: &Entity<Shell>,
    ) -> Option<AnyElement> {
        let layers = match tab {
            LibraryTab::Themes => false,
            LibraryTab::Layers => true,
            _ => return None,
        };
        let library = self.settings.library()?;
        let count = if layers {
            library.shipped_removed.layers.len()
        } else {
            library.shipped_removed.themes.len()
        };
        if count == 0 {
            return None;
        }
        let kind = match (layers, count) {
            (false, 1) => "Theme",
            (false, _) => "Themes",
            (true, 1) => "Layer",
            (true, _) => "Layers",
        };
        let bring_back = {
            let entity = entity.clone();
            Button::new("library-bring-back", "Bring them back")
                .small()
                .ghost()
                .disabled(self.library.is_busy())
                .tooltip(
                    "Reinstalls them as gloof ships them. Applied immediately, no Save needed.",
                )
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        shell.library_run(
                            PackageAction::BringBack { layers },
                            super::actions::ExportTarget::None,
                            cx,
                        );
                    });
                })
        };
        Some(
            div()
                .id("library-removed-line")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(pad))
                .py(px(6.))
                .border_t_1()
                .border_color(t.colors.border_subtle)
                .child(
                    div()
                        .text_size(px(t.typography.small))
                        .text_color(t.colors.text_muted)
                        .child(format!("{count} shipped {kind} removed")),
                )
                .child(bring_back)
                .into_any_element(),
        )
    }

    /// Area 2: the main action, which leads to the owning section, and Activate beside it for an
    /// inactive base; or the notice that says why there is none (an installed Module).
    fn sheet_action(
        &self,
        t: &Tokens,
        sheet: &Sheet,
        entity: &Entity<Shell>,
    ) -> Option<AnyElement> {
        if let Some(notice) = sheet.notice {
            return Some(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(t.radii.sm + 1.))
                    .bg(mix_hsla(t.colors.info, 8., t.colors.surface))
                    .child(
                        div()
                            .flex_none()
                            .pt(px(1.))
                            .child(icon(Icon::Info, px(16.)).text_color(t.colors.info)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(t.spacing.xs))
                            .child(
                                div()
                                    .text_size(px(t.typography.body))
                                    .text_color(t.colors.text)
                                    .child(notice.title),
                            )
                            .child(
                                div()
                                    .text_size(px(t.typography.small))
                                    .text_color(t.colors.text_muted)
                                    .child(notice.text),
                            ),
                    )
                    .into_any_element(),
            );
        }
        let primary = sheet.primary.as_ref()?;
        let busy = self.library.is_busy();
        // A Setup being tried on says so on its button: the band of Carve has Keep and Go back.
        let trying = matches!(sheet.card.state, CardState::Active(_))
            && matches!(primary, SheetAction::TryOn { .. });
        let button = |id: &'static str, action: &SheetAction| {
            let run = action.clone();
            let entity = entity.clone();
            let mut button = Button::new(
                id,
                if trying {
                    "Trying on".to_owned()
                } else {
                    action.label_in(sheet.card.tab, self.library.panel)
                },
            )
            .disabled(trying || (busy && !action.navigates()))
            .on_click(move |_, cx| {
                let run = run.clone();
                entity.update(cx, |shell, cx| shell.library_sheet_action(run, cx));
            });
            // `Open in Effects` and `Open in Theme` are action links of their own: their icon leads
            // the verb.
            let opens_in = matches!(
                sheet.card.tab,
                LibraryTab::Effects | LibraryTab::Themes | LibraryTab::Layers
            );
            if opens_in && matches!(action, SheetAction::Customize(_)) {
                button = button.icon(Icon::External);
            } else if action.navigates() {
                button = button.trailing_icon(Icon::ArrowRight);
            }
            button
        };
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(button("sheet-primary", primary).primary())
                .children(
                    sheet
                        .secondary
                        .as_ref()
                        .map(|secondary| button("sheet-secondary", secondary)),
                )
                .children(self.sheet_preview(sheet, entity))
                .children(self.sheet_add(sheet, entity))
                // `Share` is for the current desktop, not for this Setup: it is a Setups gesture.
                .children(
                    (sheet.card.tab == LibraryTab::Setups)
                        .then(|| self.share_button("sheet-share", entity)),
                )
                .into_any_element(),
        )
    }

    /// `Preview` beside `Open in Effects` (owner's review of 6 Dec): the desktop previews the
    /// Effect, Save keeps it. A click on the row previews nothing. A Theme or a layer is previewed
    /// on the page `Theme`, where `Open in Theme` leads (owner's decision of 6 Dec); what the draft
    /// already uses has nothing to preview.
    fn sheet_preview(&self, sheet: &Sheet, entity: &Entity<Shell>) -> Option<AnyElement> {
        let card = &sheet.card;
        let previewable = match card.tab {
            LibraryTab::Effects => !self.library_effect_in_draft(card),
            LibraryTab::Themes | LibraryTab::Layers | LibraryTab::Modules | LibraryTab::Setups => {
                false
            }
        };
        if !previewable {
            return None;
        }
        let (entity, tab, id) = (entity.clone(), card.tab, card.id.clone());
        Some(
            Button::new("sheet-preview", "Preview")
                .icon(Icon::Eye)
                .disabled(self.library.is_busy())
                .tooltip("Your desktop previews it; Save keeps it.")
                .on_click(move |_, cx| {
                    let id = id.clone();
                    entity.update(cx, |shell, cx| {
                        shell.carve_library_preview(tab, &id, cx);
                    });
                })
                .into_any_element(),
        )
    }

    /// `Add` on a Module type, in Carve: the desktop is asked where it goes, among the zones of
    /// every Dock and Status bar that takes it. Grey, with the reason in its tooltip, when there is
    /// nowhere to put it. Not offered where the desktop cannot be asked (full Settings).
    fn sheet_add(&self, sheet: &Sheet, entity: &Entity<Shell>) -> Option<AnyElement> {
        if sheet.card.tab != LibraryTab::Modules || !self.can_pick() {
            return None;
        }
        let module_type = sheet.card.id.clone();
        let blocked = self.library_add(&module_type).err();
        let entity = entity.clone();
        let button = Button::new("sheet-add", "Add")
            .icon(Icon::Plus)
            .disabled(blocked.is_some())
            .on_click(move |window, cx| {
                let module_type = module_type.clone();
                entity.update(cx, |shell, cx| {
                    shell.begin_library_place(&module_type, window, cx);
                });
            });
        Some(match blocked {
            // A button that is off has no tooltip of its own.
            Some(reason) => div()
                .id("sheet-add-blocked")
                .tooltip(tooltip_text(reason))
                .child(button)
                .into_any_element(),
            None => button.into_any_element(),
        })
    }

    /// Area 3, "Used in": one row per place, clickable as a whole, which opens the page and
    /// highlights the item there; empty, a sentence and the path to use it.
    fn sheet_used_in(
        &self,
        t: &Tokens,
        tab: LibraryTab,
        item: &str,
        used: &UsedIn,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let mut zone = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(sheet_heading(t, "Used in"));
        if used.rows.is_empty() {
            let link = used.empty_link.clone().map(|link| {
                let entity = entity.clone();
                let label = link.label.clone();
                loof_gpui_kit::focus::activatable_row(
                    div()
                        .id("sheet-empty-link")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(4.))
                        .ml(px(-4.))
                        .rounded(px(t.radii.sm))
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .text_size(px(t.typography.small))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.colors.accent_text)
                        .hover(|style| style.text_color(t.colors.accent_text_strong)),
                    t,
                    move |_, cx| {
                        let link = link.clone();
                        entity.update(cx, |shell, cx| shell.library_jump(link, cx));
                    },
                )
                .child(label)
                .child(icon(Icon::ChevronRight, px(12.)).text_color(t.colors.accent_text))
            });
            zone = zone.child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(t.typography.body))
                            .text_color(t.colors.text_muted)
                            .child(used.empty.clone()),
                    )
                    .children(link),
            );
        } else {
            for (index, row) in used.rows.iter().enumerate() {
                zone = zone.child(self.sheet_usage_row(t, tab, item, index, row, entity));
            }
        }
        zone.into_any_element()
    }

    /// A "Used in" row: pictogram, place, precision (in `info` as long as the draft is not
    /// saved), chevron. Without a link, it reads without being clicked.
    fn sheet_usage_row(
        &self,
        t: &Tokens,
        tab: LibraryTab,
        item: &str,
        index: usize,
        row: &Usage,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let c = &t.colors;
        let glyph = match row.kind {
            UsageKind::Composition => Icon::Palette,
            UsageKind::Layer => Icon::Layers,
            UsageKind::Editor => Icon::Edit,
            UsageKind::StatusBar => Icon::NavStatusBars,
            UsageKind::Dock => Icon::NavDocks,
            UsageKind::NotificationPanel | UsageKind::Presentations => Icon::NavEffects,
            UsageKind::Defaults => Icon::NavModuleDefaults,
        };
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_baseline()
            .gap(px(t.spacing.md))
            .child(
                div()
                    .flex_none()
                    .max_w_full()
                    .ellipsis()
                    .text_size(px(t.typography.body))
                    .text_color(c.text_strong)
                    .child(row.text.clone()),
            )
            .children(row.detail.clone().map(|detail| {
                div()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.small))
                    .text_color(if row.pending { c.info } else { c.text_muted })
                    .child(detail)
            }));
        let line = div()
            .id(SharedString::from(format!(
                "usage-{}-{item}-{index}",
                tab_id(tab)
            )))
            .flex()
            .items_center()
            .gap(px(t.spacing.md))
            .min_h(px(36.))
            .px(px(8.))
            .mx(px(-8.))
            .rounded(px(t.radii.sm + 1.))
            .border_1()
            .border_color(gpui::transparent_black())
            .child(icon(glyph, px(16.)).text_color(c.text_muted))
            .child(text);
        match row.link.clone() {
            Some(link) => {
                let entity = entity.clone();
                loof_gpui_kit::focus::activatable_row(
                    line.hover(|style| {
                        style
                            .bg(c.control_bg_hover)
                            .border_color(c.control_border_hover)
                    }),
                    t,
                    move |_, cx| {
                        let link = link.clone();
                        entity.update(cx, |shell, cx| shell.library_jump(link, cx));
                    },
                )
                .child(icon(Icon::ChevronRight, px(12.)).text_color(c.text_faint))
                .into_any_element()
            }
            None => line.into_any_element(),
        }
    }

    /// Area 4, "Details", folded by default (identifier included); the fold remembers its state
    /// during the session.
    fn sheet_details(
        &self,
        t: &Tokens,
        details: &[(String, String)],
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let open = self.library.details_open;
        let toggle = {
            let entity = entity.clone();
            loof_gpui_kit::focus::activatable_row(
                div()
                    .id("sheet-details")
                    .flex()
                    .items_center()
                    .gap(px(t.spacing.md))
                    .h(px(24.))
                    .px(px(4.))
                    .ml(px(-4.))
                    .rounded(px(t.radii.sm))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_muted)
                    .hover(|style| style.text_color(t.colors.text_strong)),
                t,
                move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        shell.library.details_open = !shell.library.details_open;
                        cx.notify();
                    });
                },
            )
            .child(
                icon(
                    if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    px(12.),
                )
                .text_color(t.colors.text_muted),
            )
            .child("Details")
        };
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .pt(px(12.))
            .border_t_1()
            .border_color(t.colors.border_subtle)
            .child(toggle)
            .when(open, |zone| {
                zone.child(div().w_full().flex().flex_col().gap(px(4.)).children(
                    details.iter().map(|(label, value)| {
                        div()
                            .flex()
                            .gap(px(12.))
                            .text_size(px(t.typography.small))
                            .child(
                                div()
                                    .w(px(96.))
                                    .flex_none()
                                    .text_color(t.colors.text_muted)
                                    .child(label.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(t.colors.text)
                                    .child(value.clone()),
                            )
                    }),
                ))
            })
            .into_any_element()
    }

    /// Areas 5 and 6: the lifecycle (Export, Duplicate, Restore, then Delete on the right with its
    /// double gesture) and a single reason when an action is blocked; provenance last.
    fn sheet_footer(
        &self,
        t: &Tokens,
        tab: LibraryTab,
        sheet: &Sheet,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let lifecycle = &sheet.lifecycle;
        let id = sheet.card.id.as_str();
        let busy = self.library.is_busy();
        let offer_button = |offer: &Offer,
                            button_id: &'static str,
                            label: &'static str,
                            run: LifecycleRun|
         -> Option<AnyElement> {
            if !offer.is_shown() {
                return None;
            }
            let entity = entity.clone();
            let mut button = Button::new(button_id, label)
                .small()
                .disabled(busy || !offer.is_enabled());
            if let Offer::Blocked(reason) = offer {
                button = button.tooltip(reason.clone());
            }
            Some(
                button
                    .on_click(move |_, cx| {
                        entity.update(cx, |shell, cx| run(shell, cx));
                    })
                    .into_any_element(),
            )
        };
        let export = {
            let item = id.to_owned();
            offer_button(
                &lifecycle.export,
                "sheet-export",
                "Export",
                Box::new(move |shell, cx| {
                    shell.library_export(tab, &item, super::actions::ExportTarget::Prompt, cx);
                }),
            )
        };
        let duplicate = {
            let item = id.to_owned();
            offer_button(
                &lifecycle.duplicate,
                "sheet-duplicate",
                "Duplicate",
                Box::new(move |shell, cx| match tab {
                    LibraryTab::Effects => shell.library_duplicate_effect(&item, cx),
                    // The copy is named first.
                    _ => shell.theme_info_duplicate(&item, false, cx),
                }),
            )
        };
        let restore = {
            let item = id.to_owned();
            offer_button(
                &lifecycle.restore,
                "sheet-restore",
                "Restore",
                Box::new(move |shell, cx| shell.library_restore(&item, cx)),
            )
        };

        // Deletion is the double gesture: "Delete", then "Click again to delete" for 2.4 s.
        let armed = self.library.is_armed(tab, id);
        let delete: Option<AnyElement> = match &lifecycle.delete {
            Offer::Hidden => None,
            Offer::Blocked(reason) => Some(
                Button::new("sheet-delete", "Delete")
                    .small()
                    .danger()
                    .disabled(true)
                    .tooltip(reason.clone())
                    .into_any_element(),
            ),
            Offer::Enabled => {
                let delete_entity = entity.clone();
                let item = id.to_owned();
                let mut row = div().flex().items_center().gap(px(t.spacing.md));
                if armed {
                    let cancel = entity.clone();
                    row = row.child(
                        Button::new("sheet-delete-cancel", "Cancel")
                            .small()
                            .ghost()
                            .on_click(move |_, cx| {
                                cancel.update(cx, |shell, cx| shell.library_cancel_delete(cx));
                            }),
                    );
                }
                Some(
                    row.child(
                        Button::new(
                            "sheet-delete",
                            if armed {
                                "Click again to delete"
                            } else {
                                "Delete"
                            },
                        )
                        .small()
                        .danger()
                        .disabled(busy)
                        .on_click(move |_, cx| {
                            let item = item.clone();
                            delete_entity
                                .update(cx, |shell, cx| shell.library_delete(tab, &item, cx));
                        }),
                    )
                    .into_any_element(),
                )
            }
        };
        // The name and the description, in the dialog the Theme page shares.
        let rename = (Self::library_is_theme_tab(tab) && self.settings.theme_details(id).is_some())
            .then(|| {
                let item = id.to_owned();
                let entity = entity.clone();
                Button::new("sheet-rename", "Rename")
                    .small()
                    .disabled(busy)
                    .on_click(move |_, cx| {
                        entity.update(cx, |shell, cx| shell.theme_info_rename(&item, cx));
                    })
                    .into_any_element()
            });
        let actions: Vec<AnyElement> = [rename, export, duplicate, restore]
            .into_iter()
            .flatten()
            .collect();
        let any = !actions.is_empty() || delete.is_some();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pt(px(12.))
            .border_t_1()
            .border_color(t.colors.border_subtle)
            .when(any, |footer| {
                footer.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(t.spacing.md))
                        .children(actions)
                        // Delete stays on the right, even on a line of its own once armed: it grows
                        // into what is left and aligns its end. An auto margin would do the same, but
                        // GPUI's layout then drops the gaps of the whole line.
                        .children(
                            delete
                                .map(|delete| div().flex_grow().flex().justify_end().child(delete)),
                        ),
                )
            })
            .children(lifecycle.reason().map(|reason| {
                div()
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.text_muted)
                    .child(reason.to_owned())
            }))
            .child(
                div()
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.text_faint)
                    .child(sheet.provenance.clone()),
            )
            .into_any_element()
    }
}

/// The title of a sheet area: "USED IN".
fn sheet_heading(t: &Tokens, title: &'static str) -> AnyElement {
    div()
        .text_size(px(t.typography.micro))
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_faint)
        .child(title.to_uppercase())
        .into_any_element()
}

/// The title of a type section: "Layers  Each enabled layer changes a few settings…"
fn section_header(t: &Tokens, section: Section, first: bool) -> AnyElement {
    div()
        .flex()
        .items_baseline()
        .gap(px(12.))
        .mt(px(if first { 14. } else { 26. }))
        .pb(px(8.))
        .border_b_1()
        .border_color(t.colors.border_subtle)
        .child(
            div()
                .flex_none()
                .text_size(px(t.typography.body))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text_strong)
                .child(section.title),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .ellipsis()
                .text_size(px(t.typography.small))
                .text_color(t.colors.text_muted)
                .child(section.hint),
        )
        .into_any_element()
}

/// The label of a provenance group: "Yours  created, imported or installed". In sentence case, as
/// written: `Built into gloof` keeps gloof in lowercase.
pub(super) fn provenance_label(t: &Tokens, group: &Group) -> AnyElement {
    div()
        .flex()
        .items_baseline()
        .gap(px(10.))
        .mt(px(14.))
        .mb(px(2.))
        .px(px(ROW_PAD_X))
        .child(
            div()
                .flex_none()
                .text_size(px(t.typography.micro))
                .font_weight(FontWeight::BOLD)
                .text_color(t.colors.text_faint)
                .child(group.title),
        )
        .children(group.hint.map(|hint| {
            div()
                .min_w_0()
                .ellipsis()
                .text_size(px(t.typography.caption))
                .text_color(t.colors.text_faint)
                .child(hint)
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sheet is the pane of every page: beside the list where the window of a row is a
    /// pane, in the column where it floats, at the same width.
    #[test]
    fn the_sheet_is_the_pane_of_the_page_unless_the_window_is_too_narrow() {
        assert_eq!(NARROW_COLUMN, 660.);
        assert_eq!(SHEET_WIDTH, loof_gpui_kit::row_window::WIDTH);
        assert!(sheet_takes_column(520.));
        assert!(!sheet_takes_column(crate::layout::PAGE_MAX_WIDTH));
        for room in [600., 839., 840., 1200.] {
            assert_eq!(
                sheet_takes_column(room),
                !crate::carve::row_window::pane_fits(room)
            );
        }
    }
}
