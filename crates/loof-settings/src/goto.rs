//! The **Go to…** palette (Ctrl K): a search field and a list of grouped results,
//! placed at the top of the window above a scrim. The entries and the search are in the model
//! ([`loof_settings_model::goto`]); this module shows and drives them.
//!
//! Keyboard: the focus stays in the field; ↑ ↓ (and Home, End with Ctrl) move the highlight,
//! Enter opens the highlighted entry, Esc closes. An `@` being typed offers the setting types first
//! (`@color`): choosing one completes the query without closing the palette. A
//! truncated group says how many results it does not show. A click on an entry opens it, a click on
//! the scrim closes. A tool or a line of System opens the part that holds it and puts the focus on
//! it (the node of its route, [`Shell::open_system_node`]). The palette changes nothing: it
//! navigates, and going back returns to the page it was opened from. An entry that points to what
//! Carve edits (an object, a Theme setting, an Effect) opens Carve on the matching selection
//! ([`GotoTarget::landing`]).

use gpui::{
    AnyElement, Context, Entity, FontWeight, IntoElement, KeyDownEvent, ScrollHandle, SharedString,
    Window, actions, deferred, div, prelude::*, px,
};
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::FocusNext;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::text_input::{BareLook, TextInput, TextInputEvent};
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::carve::Object;
use loof_settings_model::column::Showing;
use loof_settings_model::goto::{self, GotoEntry, GotoGroup, GotoTarget, KindChoice, SearchScope};
use loof_settings_model::route::Element;
use loof_settings_model::route::legacy::Landing;

use crate::app::{DevPage, Labels, Shell};
use crate::frame::{Mode, Show};

actions!(loof_settings, [OpenGoto, GoBack, GoForward]);

/// The width of the palette.
const WIDTH: f32 = 620.;
/// The height of a result row.
const ROW_HEIGHT: f32 = 34.;

/// Ctrl K opens the palette, everywhere in the window; Alt+← and Alt+→ go back and
/// forward (the header no longer has a back button).
pub fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([
        gpui::KeyBinding::new("ctrl-k", OpenGoto, None),
        gpui::KeyBinding::new("alt-left", GoBack, None),
        gpui::KeyBinding::new("alt-right", GoForward, None),
    ]);
}

/// The state of the open palette.
pub struct GotoUi {
    input: Entity<TextInput>,
    /// The entries, computed at opening.
    entries: Vec<GotoEntry>,
    /// The setting types of the entries (`@color`), computed at opening.
    kinds: Vec<KindChoice>,
    /// The types offered for the `@` being typed: indexes into `kinds`.
    suggestions: Vec<usize>,
    /// The results of the current search: indexes into `entries`.
    found: Vec<usize>,
    /// The truncated groups and the number of entries they do not show.
    hidden: Vec<(GotoGroup, usize)>,
    /// The word of an `@` that no type recognizes.
    unknown_kind: Option<String>,
    /// The highlighted row, among the selectable rows: the types offered, then the
    /// results.
    highlight: usize,
    scroll: ScrollHandle,
    /// The page the search was opened from: its tag in the field, and the entries it keeps. `None`:
    /// everything (opened from Home, or the tag was removed).
    scope: Option<SearchScope>,
    /// The focus leaving the field closes the search.
    _blur: Option<gpui::Subscription>,
    /// `Backspace` in the empty field removes the tag.
    _backspace: Option<gpui::Subscription>,
}

/// A row of the list, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// The title of the list of offered types.
    KindsHeader,
    /// An offered type: its position among the selectable rows.
    Kind(usize),
    GroupHeader(GotoGroup),
    /// A result: its position among the selectable rows.
    Entry(usize),
    /// "+N more" under a truncated group.
    More(usize),
}

/// The step of the highlight a key asks for in the field: ↓ ↑, Page Down, Page Up, Ctrl+Home,
/// Ctrl+End. `None` for any other key, which the field keeps.
pub(crate) fn step_of(event: &KeyDownEvent) -> Option<isize> {
    let ctrl = event.keystroke.modifiers.control;
    Some(match event.keystroke.key.as_str() {
        "down" => 1,
        "up" => -1,
        "pagedown" => 6,
        "pageup" => -6,
        "home" if ctrl => isize::MIN,
        "end" if ctrl => isize::MAX,
        _ => return None,
    })
}

impl GotoUi {
    /// The field of the search: in the palette of the full window, across the header of the column.
    pub(crate) fn input(&self) -> Entity<TextInput> {
        self.input.clone()
    }

    /// Puts a text in the field, as if it had been typed (demonstrations, completion).
    pub fn set_query(&self, query: &str, cx: &mut gpui::App) {
        let query = query.to_owned();
        self.input.update(cx, |input, cx| {
            input.set_value(&query, cx);
            cx.emit(TextInputEvent::Changed);
        });
    }

    fn refresh(&mut self, query: &str) {
        self.suggestions = goto::completions(query, &self.kinds)
            .into_iter()
            .filter_map(|choice| self.kinds.iter().position(|kind| kind == choice))
            .collect();
        let outcome = goto::search_in(&self.entries, &self.kinds, query, self.scope.as_ref());
        self.found = outcome.indices;
        self.hidden = outcome.hidden;
        self.unknown_kind = outcome.unknown_kind;
        self.highlight = 0;
        self.scroll.scroll_to_item(0);
    }

    /// The tag of the page the search keeps to, if any.
    pub(crate) fn scope(&self) -> Option<&SearchScope> {
        self.scope.as_ref()
    }

    /// Removes the tag: the search becomes global, the query stays.
    fn clear_scope(&mut self, cx: &gpui::App) {
        if self.scope.take().is_some() {
            let query = self.input.read(cx).value().to_owned();
            self.refresh(&query);
        }
    }

    /// How many rows can be chosen (offered types and results).
    fn choosable(&self) -> usize {
        self.suggestions.len() + self.found.len()
    }

    /// The rows of the list: the offered types under their title, then each group of
    /// results under its own, followed by "+N more" if it is truncated.
    fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        if !self.suggestions.is_empty() {
            rows.push(Row::KindsHeader);
            rows.extend((0..self.suggestions.len()).map(Row::Kind));
        }
        let offset = self.suggestions.len();
        let mut group = None;
        for (index, &entry) in self.found.iter().enumerate() {
            let entry_group = self.entries[entry].group;
            if group != Some(entry_group) {
                if let Some(more) = group.and_then(|group| self.hidden_in(group)) {
                    rows.push(Row::More(more));
                }
                group = Some(entry_group);
                rows.push(Row::GroupHeader(entry_group));
            }
            rows.push(Row::Entry(offset + index));
        }
        if let Some(more) = group.and_then(|group| self.hidden_in(group)) {
            rows.push(Row::More(more));
        }
        rows
    }

    fn hidden_in(&self, group: GotoGroup) -> Option<usize> {
        self.hidden
            .iter()
            .find(|(hidden, _)| *hidden == group)
            .map(|(_, count)| *count)
    }

    /// The child index in the list where the selectable row `slot` is.
    fn child_index(&self, slot: usize) -> usize {
        self.rows()
            .iter()
            .position(|row| matches!(row, Row::Kind(s) | Row::Entry(s) if *s == slot))
            .unwrap_or(0)
    }
}

impl Shell {
    /// Opens the palette (Ctrl K, Go to… field). No effect on a development page or if
    /// it is already open.
    pub(crate) fn open_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.goto.is_some() || self.close_prompt.is_some() {
            return;
        }
        self.changes_open = false;
        // One field over band 1 (owner's review of 23 Nov): the outline, the magnifier and the tag of
        // the page are the band's (`caption`), the words go in a field with no frame of its own, as
        // tall as the inside of that outline.
        let look = {
            let t = loof_gpui_kit::tokens::tokens(cx);
            BareLook::borderless(&t, t.spacing.control_height_sm - 2.)
        };
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Search settings (@ filters by type)")
                .with_bare_look(look)
                .with_insets(0., 0.)
        });
        cx.subscribe_in(
            &input,
            window,
            |shell, input, event: &TextInputEvent, window, cx| match event {
                TextInputEvent::Changed => {
                    let query = input.read(cx).value().to_owned();
                    if let Some(goto) = &mut shell.goto {
                        goto.refresh(&query);
                    }
                    cx.notify();
                }
                TextInputEvent::Submitted => shell.goto_choose(None, window, cx),
                TextInputEvent::Cancelled => shell.close_goto(window, cx),
            },
        )
        .detach();
        input.read(cx).focus(window);
        // Over band 1, in both forms, the search closes when the focus leaves it (owner's third
        // review of 20 Nov), and gives the controls of the band back.
        let blur = {
            let handle = gpui::Focusable::focus_handle(input.read(cx), cx);
            Some(cx.on_blur(&handle, window, |shell, window, cx| {
                shell.close_goto(window, cx);
            }))
        };
        // `Backspace` in the empty field removes the tag of the page; before the field sees it, which
        // has nothing to delete.
        let here = window.window_handle();
        let weak = cx.weak_entity();
        let backspace = cx.intercept_keystrokes(move |event, window, cx| {
            let stroke = &event.keystroke;
            if window.window_handle() != here
                || stroke.key != "backspace"
                || stroke.modifiers.alt
                || stroke.modifiers.platform
            {
                return;
            }
            let removed = weak
                .update(cx, |shell, cx| {
                    let Some(ui) = shell.goto.as_mut() else {
                        return false;
                    };
                    if ui.scope.is_none() || !ui.input.read(cx).value().is_empty() {
                        return false;
                    }
                    ui.clear_scope(cx);
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if removed {
                cx.stop_propagation();
            }
        });
        let entries = goto::entries(&self.settings, &Labels(&self.settings, &self.objects.info));
        let kinds = goto::kinds(&entries);
        let mut ui = GotoUi {
            input,
            entries,
            kinds,
            suggestions: Vec::new(),
            found: Vec::new(),
            hidden: Vec::new(),
            unknown_kind: None,
            highlight: 0,
            scroll: ScrollHandle::new(),
            scope: self.search_scope(),
            _blur: blur,
            _backspace: Some(backspace),
        };
        ui.refresh("");
        self.goto = Some(ui);
        cx.notify();
    }

    /// The page the search opens on, as its tag: what the window shows, by its displayed name. None
    /// from Home or a development page.
    fn search_scope(&self) -> Option<SearchScope> {
        if self.dev.is_some() {
            return None;
        }
        if self.on_carve_page() {
            let object = self.carve.selection().object();
            let label = match object {
                Object::Root | Object::Composition => {
                    loof_settings_model::column::Page::Theme.label().to_owned()
                }
                Object::Modules | Object::AllModules => loof_settings_model::column::Page::Modules
                    .label()
                    .to_owned(),
                Object::Popups => loof_settings_model::column::Page::Popups.label().to_owned(),
                Object::Launcher => loof_settings_model::column::Page::Launcher
                    .label()
                    .to_owned(),
                _ => self.carve_selection_title(&loof_settings_model::carve::Selection::new(
                    object.clone(),
                )),
            };
            SearchScope::of(Showing::Editor(object), label)
        } else {
            let route = self.settings.router().current();
            let label = loof_settings_model::nav::current_item(route)
                .map_or_else(|| "Settings".to_owned(), |item| item.label.to_owned());
            SearchScope::of(Showing::Page(route), label)
        }
    }

    /// Removes the tag of the page from the search (its `×`, `Backspace` in the empty field).
    pub(crate) fn clear_goto_scope(&mut self, cx: &mut Context<Self>) {
        if let Some(ui) = self.goto.as_mut() {
            ui.clear_scope(cx);
            cx.notify();
        }
    }

    /// Closes the palette and gives the focus back to the root.
    pub(crate) fn close_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.goto.take().is_some() {
            window.focus(&self.root_focus);
            cx.notify();
        }
    }

    /// Opens a row: `slot` among the selectable rows, or the highlighted one. An offered type
    /// completes the query (`@co` becomes `@color `) and leaves the palette open.
    fn goto_choose(&mut self, slot: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ui) = &self.goto else {
            return;
        };
        let slot = slot.unwrap_or(ui.highlight);
        if let Some(&kind) = ui.suggestions.get(slot) {
            let query = goto::complete(ui.input.read(cx).value(), &ui.kinds[kind].token);
            ui.set_query(&query, cx);
            return;
        }
        let Some(ui) = self.goto.take() else {
            return;
        };
        window.focus(&self.root_focus);
        let Some(entry) = slot
            .checked_sub(ui.suggestions.len())
            .and_then(|index| ui.found.get(index))
            .map(|&index| ui.entries[index].clone())
        else {
            cx.notify();
            return;
        };
        match entry.target.landing(self.carve.selection()) {
            None => {
                if entry.target == GotoTarget::Diagnostics {
                    self.show_dev(Some(DevPage::Diagnostics), window, cx);
                }
            }
            // What Carve edits opens in Carve (the keyboard run sheet keeps the window as it is). A
            // Theme setting no page holds opens `All settings` on it; the page shown stays
            // the way back.
            Some(Landing::Carve(selection)) => {
                if !crate::inert::is_on() {
                    if let GotoTarget::EveryValue { key } = &entry.target {
                        if !self.on_carve_page() {
                            self.open_carve(selection, window, cx);
                        }
                        self.look_open_every(&entry.title, Some(key), cx);
                        cx.notify();
                        return;
                    }
                    self.open_carve(selection, window, cx);
                    // A row of the page of an object: its section unfolds and comes into view.
                    if let (GotoTarget::ObjectOption { .. }, Some(key)) =
                        (&entry.target, &entry.key)
                    {
                        self.page_reveal_param(key);
                    }
                }
            }
            // A page is in full Settings: from Carve, the window goes there.
            Some(Landing::Page(route)) => {
                // A line of System opens its part and takes the focus.
                let node = matches!(route.element(), Element::Advanced)
                    .then(|| route.node().map(str::to_owned))
                    .flatten();
                self.navigate(route, cx);
                if self.mode == Mode::Compact {
                    self.request_mode(Mode::Full, Show::Keep, true, cx);
                }
                if let Some(node) = node {
                    self.open_system_node(&node, cx);
                }
            }
        }
        cx.notify();
    }

    /// Moves the highlight by `step` ([`step_of`]).
    pub(crate) fn goto_step(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(ui) = &mut self.goto else {
            return;
        };
        if ui.choosable() == 0 {
            return;
        }
        let last = ui.choosable() - 1;
        ui.highlight = match step {
            isize::MIN => 0,
            isize::MAX => last,
            step => ui.highlight.saturating_add_signed(step).min(last),
        };
        let child = ui.child_index(ui.highlight);
        ui.scroll.scroll_to_item(child);
        cx.notify();
    }

    /// The tag of the page the search keeps to, in front of the field: the page's name and its `×`,
    /// which makes the search global. `None` without a tag.
    pub(crate) fn render_goto_scope(
        &self,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scope = self.goto.as_ref()?.scope()?;
        let c = t.colors;
        let entity = cx.entity();
        // Its `×` shows at rest, in the text of the tag (an icon takes no colour from its parent),
        // stronger under the pointer; the press neither takes the focus from the field nor moves the
        // window (the whole field is a control of the band, `caption`).
        let clear = div()
            .id("search-scope-clear")
            .group("search-scope-clear")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(18.))
            .rounded(px(t.radii.sm))
            .cursor_pointer()
            .hover(move |style| style.bg(c.control_bg_hover))
            .tooltip(loof_gpui_kit::tooltip::tooltip_text("Search everywhere"))
            .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(move |_, _, cx| entity.update(cx, |shell, cx| shell.clear_goto_scope(cx)))
            .child(
                icon(Icon::Close, px(12.))
                    .text_color(c.text)
                    .group_hover("search-scope-clear", move |style| {
                        style.text_color(c.text_strong)
                    }),
            );
        Some(
            div()
                .id("search-scope")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(2.))
                .h(px(22.))
                .pl(px(8.))
                .pr(px(3.))
                .rounded(px(t.radii.sm))
                .bg(c.control_bg_selected)
                .text_size(px(t.typography.caption))
                .text_color(c.text)
                .child(
                    div()
                        .max_w(px(160.))
                        .ellipsis()
                        .child(SharedString::from(scope.label.clone())),
                )
                .child(clear)
                .into_any_element(),
        )
    }

    /// The palette, if it is open.
    pub(crate) fn render_goto(
        &mut self,
        t: &Tokens,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // Carve's column has no room for the identifiers and the example.
        let column = self.mode == Mode::Compact;
        let ui = self.goto.as_ref()?;
        let c = t.colors;
        let entity = cx.entity();
        let mut list = div()
            .id("goto-results")
            .flex()
            .flex_col()
            .max_h(px(420.))
            .overflow_y_scroll()
            .track_scroll(&ui.scroll)
            .p(px(6.));
        let pick = |slot: usize| {
            let pick = entity.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                pick.update(cx, |shell, cx| shell.goto_choose(Some(slot), window, cx));
            }
        };
        let offset = ui.suggestions.len();
        for row in ui.rows() {
            list = match row {
                Row::KindsHeader => list.child(group_title(t, "Filter by type")),
                Row::GroupHeader(group) => list.child(group_title(t, group.label())),
                Row::Kind(slot) => {
                    let choice = &ui.kinds[ui.suggestions[slot]];
                    list.child(kind_row(t, slot, choice, slot == ui.highlight).on_click(pick(slot)))
                }
                Row::Entry(slot) => {
                    let entry = &ui.entries[ui.found[slot - offset]];
                    list.child(
                        result_row(t, slot, entry, slot == ui.highlight, column)
                            .on_click(pick(slot)),
                    )
                }
                Row::More(count) => list.child(
                    div()
                        .px(px(10.))
                        .pt(px(2.))
                        .pb(px(6.))
                        .text_size(px(t.typography.caption))
                        .text_color(c.text_faint)
                        .child(format!("+{count} more · add a word to narrow down")),
                ),
            };
        }
        if ui.choosable() == 0 {
            let text = match &ui.unknown_kind {
                Some(word) => {
                    let known: Vec<String> = ui
                        .kinds
                        .iter()
                        .take(3)
                        .map(|choice| format!("@{}", choice.token))
                        .collect();
                    format!(
                        "No setting type is called “@{word}”. Try {}, or type @ to see them all.",
                        known.join(", ")
                    )
                }
                None => match &ui.scope {
                    Some(scope) => format!("Nothing matches in {}.", scope.label),
                    None => "Nothing matches.".to_owned(),
                },
            };
            list = list.child(
                div()
                    .px(px(10.))
                    .py(px(14.))
                    .text_color(c.text_muted)
                    .child(text),
            );
        }
        let example = entity.clone();
        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(14.))
            .py(px(8.))
            .border_t_1()
            .border_color(c.border_subtle)
            .text_size(px(t.typography.caption))
            .text_color(c.text_faint)
            .child("↑↓ to choose · Enter to open · Esc to close")
            .when(!column, |footer| {
                footer.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child("Type @ to filter by type, as in")
                        .child(
                            div()
                                .id("goto-example")
                                .px(px(4.))
                                .rounded(px(4.))
                                .cursor_pointer()
                                .font_family(t.typography.mono.clone())
                                .text_color(c.text_muted)
                                .hover(move |style| style.bg(c.control_bg_hover))
                                .on_click(move |_, _, cx| {
                                    example.update(cx, |shell, cx| {
                                        if let Some(goto) = &shell.goto {
                                            goto.set_query("@color ", cx);
                                        }
                                    });
                                })
                                .child("@color"),
                        ),
                )
            });
        let close = entity.clone();
        let keys = entity.clone();
        // The field of the header takes the words (`caption`), in both forms: the results hang under
        // its band, and the band stays where it is, above the scrim. A page of Settings in the full
        // window lays the palette out over the whole window: the results stand under the band, past
        // the sidebar.
        let top = crate::caption::band_height(t);
        let beside = if column || self.on_carve_page() {
            0.
        } else {
            self.viewport_width.get() - self.header_width()
        };
        let panel = div()
            .id("goto-panel")
            .occlude()
            .w(px(WIDTH))
            .max_w_full()
            .flex()
            .flex_col()
            .border_1()
            .border_color(c.border)
            .rounded(px(t.radii.md))
            .bg(c.overlay)
            .shadow(vec![t.shadows.overlay.clone()])
            // Tab does not leave the palette.
            .on_action(|_: &FocusNext, _, _| {})
            .on_action(|_: &loof_gpui_kit::focus::FocusPrev, _, _| {})
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                if let Some(step) = step_of(event) {
                    cx.stop_propagation();
                    keys.update(cx, |shell, cx| shell.goto_step(step, cx));
                }
            })
            .child(list)
            .child(footer);
        let scrim = div()
            .id("goto-scrim")
            .absolute()
            .top(px(top))
            .left_0()
            .right_0()
            .bottom_0()
            .pt(px(4.))
            .pl(px(beside + 8.))
            .pr(px(8.));
        Some(
            deferred(
                scrim
                    .occlude()
                    .flex()
                    .flex_col()
                    .items_center()
                    .bg(gpui::hsla(0., 0., 0., 0.35))
                    .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        close.update(cx, |shell, cx| shell.close_goto(window, cx));
                    })
                    .child(panel),
            )
            .with_priority(6)
            .into_any_element(),
        )
    }
}

pub(crate) fn kbd(t: &Tokens, text: &'static str) -> AnyElement {
    div()
        .px(px(5.))
        .border_1()
        .border_color(t.colors.border_subtle)
        .rounded(px(4.))
        .font_family(t.typography.mono.clone())
        .text_size(px(t.typography.micro))
        .text_color(t.colors.text_faint)
        .child(text)
        .into_any_element()
}

fn group_title(t: &Tokens, label: &str) -> AnyElement {
    div()
        .px(px(10.))
        .pt(px(8.))
        .pb(px(4.))
        .text_size(px(t.typography.micro))
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_faint)
        .child(label.to_uppercase())
        .into_any_element()
}

/// An offered type: `@color`, its readable label and the number of settings that carry it.
fn kind_row(
    t: &Tokens,
    slot: usize,
    choice: &KindChoice,
    highlighted: bool,
) -> gpui::Stateful<gpui::Div> {
    let c = t.colors;
    let count = if choice.count == 1 {
        "1 setting".to_owned()
    } else {
        format!("{} settings", choice.count)
    };
    div()
        .id(("goto-kind", slot))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .h(px(ROW_HEIGHT))
        .px(px(10.))
        .rounded(px(t.radii.sm))
        .cursor_pointer()
        .when(highlighted, |row| row.bg(c.control_bg_selected))
        .hover(move |style| style.bg(c.control_bg_hover))
        .child(
            icon(Icon::Search, px(14.))
                .flex_none()
                .text_color(c.text_muted),
        )
        .child(
            div()
                .flex_none()
                .font_family(t.typography.mono.clone())
                .text_size(px(t.typography.body))
                .text_color(if highlighted { c.text_strong } else { c.text })
                .child(format!("@{}", choice.token)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .ellipsis()
                .text_size(px(t.typography.caption))
                .text_color(c.text_muted)
                .children(goto::kind_label(&choice.token)),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(t.typography.caption))
                .text_color(c.text_faint)
                .child(count),
        )
}

fn result_row(
    t: &Tokens,
    slot: usize,
    entry: &GotoEntry,
    highlighted: bool,
    column: bool,
) -> gpui::Stateful<gpui::Div> {
    let c = t.colors;
    div()
        .id(("goto-result", slot))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .h(px(ROW_HEIGHT))
        .px(px(10.))
        .rounded(px(t.radii.sm))
        .cursor_pointer()
        .when(highlighted, |row| row.bg(c.control_bg_selected))
        .hover(move |style| style.bg(c.control_bg_hover))
        .child(
            icon(
                crate::navbar::nav_icon(entry.page_id()).unwrap_or(Icon::NavOverview),
                px(14.),
            )
            .flex_none()
            .text_color(c.text_muted),
        )
        .child(
            div()
                .flex_none()
                .max_w(px(220.))
                .ellipsis()
                .text_size(px(t.typography.body))
                .text_color(if highlighted { c.text_strong } else { c.text })
                .child(SharedString::from(entry.title.clone())),
        )
        .children(entry.key.as_ref().filter(|_| !column).map(|key| {
            div()
                .flex_1()
                .min_w_0()
                .ellipsis()
                .font_family(t.typography.mono.clone())
                .text_size(px(t.typography.caption))
                .text_color(c.text_faint)
                .child(SharedString::from(key.clone()))
        }))
        .when(entry.key.is_none() && !column, |row| {
            row.child(div().flex_1())
        })
        .child(
            div()
                .when(column, |path| path.flex_1().min_w_0().ellipsis())
                .when(!column, |path| path.flex_none().max_w(px(220.)).ellipsis())
                .text_size(px(t.typography.caption))
                .text_color(c.text_muted)
                .child(SharedString::from(entry.path.clone())),
        )
}
