//! The column of the full window: what each line looks like and opens, and the sheet the `+`
//! of `Bars` and `Docks` opens. The lines and what lights them are the model's
//! ([`loof_settings_model::column`]); this file paints them with the kit's sidebar pieces and their
//! tokens, so the Theme of Settings styles them like every entry.
//!
//! ```text
//! Home
//! Theme
//! ▭ Bars                    +       a title and its `+`, not a page (tooltip `Add a new bar`)
//! │  Top bar                        an object, `Off` when turned off
//! ▭ Docks                   +
//! │  Bottom dock
//! Modules · Popups · Launcher  Off
//! Library
//!                                   …
//! System · Updates                  at the foot
//! ```
//!
//! The lines are built once per version of the draft and of the screens ([`ColumnUi`]), never per
//! frame. Folded, the column keeps icons: a section is a hairline and its `+`, an object the
//! icon of its kind with its name in the tooltip.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, FontWeight, IntoElement, SharedString, Window, div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::choice_cards::Choice;
use loof_gpui_kit::dialog::Dialog;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::interaction::{event_is_activation, stateful};
use loof_gpui_kit::segmented::Segmented;
use loof_gpui_kit::sidebar::{SidebarChildren, SidebarItem, SidebarLabel, nav_looks};
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::column::{self, ColumnObject, Line, Showing, Target};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::overview::{Edge, MonitorInfo};
use loof_settings_model::your_changes::YourChanges;

use crate::app::Shell;

/// What the lines were built from: the version of the configuration draft, its revision (a Save
/// or an adoption starts a new draft) and the screens of the snapshot.
#[derive(Clone, Debug, PartialEq)]
struct Built {
    version: u64,
    revision: Option<String>,
    monitors: Vec<MonitorInfo>,
    /// What the counts of `Your changes` read: the Theme drafts as well.
    changes: u64,
}

/// The sheet `Add a new bar` / `Add a new dock` while it is open: the kind, the screen chosen (its
/// `monitor` value) and the edge chosen, if any.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AddSheet {
    pub(crate) kind: ObjectKind,
    pub(crate) screen: String,
    pub(crate) edge: Option<Edge>,
}

/// What the column keeps between two frames.
#[derive(Default)]
pub struct ColumnUi {
    lines: Option<(Built, Rc<Vec<Line>>)>,
    /// `Your changes`, kept until the drafts change ([`Shell::your_changes`]).
    changes: Option<(u64, Rc<YourChanges>)>,
    /// How many times the lines were built: a frame that changes nothing builds nothing.
    pub(crate) builds: usize,
    pub(crate) add: Option<AddSheet>,
}

impl std::fmt::Debug for ColumnUi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ColumnUi")
            .field("builds", &self.builds)
            .field("add", &self.add)
            .finish_non_exhaustive()
    }
}

/// The icon of a section and of its objects.
fn kind_icon(kind: ObjectKind) -> Icon {
    match kind {
        ObjectKind::StatusBar => Icon::NavStatusBars,
        ObjectKind::Dock => Icon::NavDocks,
    }
}

/// `the dock`, `the bar`: what the button of the sheet adds.
fn add_button_label(kind: ObjectKind) -> String {
    format!("Add the {}", kind.singular().to_lowercase())
}

/// The sentence under the title of the sheet.
fn add_sheet_help(kind: ObjectKind, many_screens: bool) -> String {
    let choose = if many_screens {
        "Choose its edge and its screen. Its page opens next."
    } else {
        "Choose its edge. Its page opens next."
    };
    match kind {
        ObjectKind::StatusBar => {
            format!("{choose} A bar never hides: for one that does, add a dock.")
        }
        ObjectKind::Dock => choose.to_owned(),
    }
}

impl Shell {
    /// The lines of the column, built again only when the draft or the screens changed.
    pub(crate) fn column_lines(&mut self) -> Rc<Vec<Line>> {
        let config = self.settings.config();
        let built = Built {
            version: config.version(),
            revision: config.revision().map(str::to_owned),
            monitors: self.objects.info.clone(),
            changes: self.settings.changes_stamp(),
        };
        if let Some((from, lines)) = &self.column.lines
            && *from == built
        {
            return lines.clone();
        }
        let lines = Rc::new(self.settings.column(&self.objects.info));
        self.column.builds += 1;
        self.column.lines = Some((built, lines.clone()));
        lines
    }

    /// `Your changes`: built again only when the drafts changed, never per frame.
    pub(crate) fn your_changes(&mut self) -> Rc<YourChanges> {
        let stamp = self.settings.changes_stamp();
        if let Some((from, changes)) = &self.column.changes
            && *from == stamp
        {
            return changes.clone();
        }
        let changes = Rc::new(self.settings.your_changes());
        self.column.changes = Some((stamp, changes.clone()));
        changes
    }

    /// What the Bar or the Dock `name` is called, as the column calls it (`Bottom dock · Screen 2`):
    /// read from the lines kept, not built again per frame.
    pub(crate) fn object_title(&mut self, kind: ObjectKind, name: &str) -> String {
        self.column_lines()
            .iter()
            .find_map(|line| match line {
                Line::Object(object) if object.kind == kind && object.name == name => {
                    Some(object.title.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| kind.title(name))
    }

    /// The line the window lights: what the editor edits on its page, the page of Settings
    /// otherwise; none on a development page.
    pub(crate) fn column_lit(&self, lines: &[Line]) -> Option<usize> {
        if self.dev.is_some() {
            return None;
        }
        if self.on_carve_page() && self.all_on_layers() {
            // `Layers` is shown by the screen of `All settings` over the root.
            column::lit(
                lines,
                Showing::Editor(&loof_settings_model::carve::Object::Composition),
            )
        } else if self.on_carve_page()
            && let Object::Popups = self.carve.selection().object()
            && let loof_settings_model::carve::Reach::Narrow(key) = self.carve.selection().reach()
        {
            // The page of a kind of popup lights its own line.
            column::lit_popup(lines, key)
        } else if self.on_carve_page() {
            column::lit(lines, Showing::Editor(self.carve.selection().object()))
        } else {
            column::lit(lines, Showing::Page(self.settings.router().current()))
        }
    }

    /// A click on a line: a page of Settings, or the editor on its page (the scope on all of the
    /// kind, the form unchanged).
    pub(crate) fn column_open(
        &mut self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            Target::Page(route) => self.navigate(route, cx),
            // A kind of popup: the Popups at its level.
            Target::Popup(key) => {
                self.dev = None;
                self.look.all.open = None;
                let selection = Selection::new(Object::Popups)
                    .with_reach(loof_settings_model::carve::Reach::narrow(key));
                self.open_carve(selection, window, cx);
            }
            Target::Editor(object) => {
                self.dev = None;
                // `Layers` is the screen of `All settings` over the root: `Theme`, which is that
                // root, would select what is already selected and leave it there. An entry of the
                // column leaves the screen.
                if object != Object::Composition {
                    self.look.all.open = None;
                }
                self.open_carve(column::opening(object), window, cx);
            }
        }
    }

    /// The entry of a page: the kit's entry, `Off` at its end while the Launcher is off.
    pub(crate) fn column_page_entry(
        &self,
        line: &Line,
        selected: bool,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> SidebarItem {
        let entity = cx.entity();
        let off = line.off();
        // Folded, the entry is its icon: `Off` goes in its tooltip.
        let label = if compact && off {
            format!("{} \u{b7} Off", line.label())
        } else {
            line.label()
        };
        let target = line.target();
        let mut entry = SidebarItem::new(SharedString::from(line.id()), label)
            .selected(selected)
            .compact(compact)
            .on_click(move |window, cx| {
                if let Some(target) = target.clone() {
                    entity.update(cx, |shell, cx| shell.column_open(target, window, cx));
                }
            });
        if let Line::Page { page, .. } = line
            && let Some(glyph) = crate::navbar::nav_icon(page.id())
        {
            entry = entry.icon(glyph);
        }
        entry
    }

    /// `Off` at the end of an unfolded entry, over the place of the kit's chip.
    pub(crate) fn column_off_tag(t: &Tokens) -> AnyElement {
        Self::column_end_spot(t, vec![Self::column_off_word(t)])
    }

    /// The word `Off` of an entry.
    pub(crate) fn column_off_word(t: &Tokens) -> AnyElement {
        div()
            .text_size(px(t.typography.caption))
            .text_color(t.colors.text_muted)
            .child("Off")
            .into_any_element()
    }

    /// What sits at the end of an unfolded entry, over the place of the kit's chip: `Off`.
    pub(crate) fn column_end_spot(t: &Tokens, children: Vec<AnyElement>) -> AnyElement {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(t.spacing.md))
            .flex()
            .items_center()
            .gap(px(t.spacing.xs))
            .children(children)
            .into_any_element()
    }

    /// `Bars` or `Docks`: the heading of its section, which opens the page of all of its kind
    /// (`All bars`, `All docks`; a Tab stop that `Enter` and `Space` open, like every entry),
    /// and its `+` (an icon button with the tooltip `Add a new bar` / `Add a new dock`). `selected` lights the
    /// heading while the editor shows the page of all of its kind. Folded, the heading is a label
    /// and the `+` alone.
    pub(crate) fn column_section(
        &self,
        t: &Tokens,
        kind: ObjectKind,
        selected: bool,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let add = entity.clone();
        let plus = Button::icon_button(
            SharedString::from(format!("column-add-{}", kind.type_key())),
            Icon::Plus,
        )
        .small()
        // In the measure of the column: the height of its lines of text, not of a control.
        .height(22.)
        .tooltip(column::add_label(kind))
        .on_click(move |_, cx| {
            add.update(cx, |shell, cx| shell.open_add_object(kind, cx));
        });
        if compact {
            return div()
                .flex()
                .flex_col()
                .items_center()
                .child(SidebarLabel::new(kind.plural()).compact(true))
                .child(plus)
                .into_any_element();
        }
        let looks = nav_looks(selected, t);
        let (rest, hover) = (looks.normal.bg, looks.hover.bg);
        let target = Line::Section { kind }.target();
        let heading = div()
            .id(SharedString::from(format!(
                "column-section-{}",
                kind.type_key()
            )))
            .flex()
            .items_center()
            .gap(px(9.))
            .min_h(px(34.))
            .mt(px(t.spacing.sm))
            .pl(px(10.))
            .pr(px(t.spacing.xxs))
            // The border is there for the focus ring only.
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(px(t.radii.md))
            .bg(rest)
            .hover(move |style| style.bg(hover))
            .text_color(if selected {
                t.colors.text_strong
            } else {
                t.colors.text_muted
            })
            .child(icon(kind_icon(kind), px(19.)).text_color(t.colors.text_muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.base))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(kind.plural())),
            )
            .child(
                // The press of the `+` is the button's alone: the heading does not open under it.
                div()
                    .flex_none()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(plus),
            );
        loof_gpui_kit::focus::activatable_row(heading, t, move |window, cx| {
            if let Some(target) = target.clone() {
                entity.update(cx, |shell, cx| shell.column_open(target, window, cx));
            }
        })
        .into_any_element()
    }

    /// A Bar or a Dock under its section: its name and `Off` when it is turned off.
    /// A Tab stop that `Enter` and `Space` open, like every entry.
    pub(crate) fn column_object(
        &self,
        t: &Tokens,
        object: &ColumnObject,
        selected: bool,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let line = Line::Object(object.clone());
        let id_text = format!("column-{}-{}", object.kind.type_key(), object.name);
        if compact {
            let entity = cx.entity();
            let target = line.target();
            let open = move |window: &mut Window, cx: &mut App| {
                if let Some(target) = target.clone() {
                    entity.update(cx, |shell, cx| shell.column_open(target, window, cx));
                }
            };
            let id = SharedString::from(id_text);
            let label = if object.off {
                format!("{} \u{b7} Off", object.title)
            } else {
                object.title.clone()
            };
            return SidebarItem::new(id, label)
                .icon(kind_icon(object.kind))
                .selected(selected)
                .compact(true)
                .on_click(open)
                .into_any_element();
        }
        self.column_child(t, &line, id_text, &object.title, object.off, selected, cx)
    }

    /// A line under a guide line, unfolded: an object under `Bars` or `Docks`, a kind of popup
    /// under `Popups`. One look for all, so their highlight lines up.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn column_child(
        &self,
        t: &Tokens,
        line: &Line,
        id_text: String,
        title: &str,
        off: bool,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let target = line.target();
        let open = move |window: &mut Window, cx: &mut App| {
            if let Some(target) = target.clone() {
                entity.update(cx, |shell, cx| shell.column_open(target, window, cx));
            }
        };
        let id = SharedString::from(id_text.clone());
        let c = t.colors;
        let mut looks = nav_looks(selected, t);
        looks.normal.border = gpui::transparent_black();
        looks.hover.border = gpui::transparent_black();
        let style = looks.style(false, false, None);
        let open = Rc::new(open);
        let key = open.clone();
        let row = div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(7.))
            .w_full()
            .min_h(px(32.))
            .px(px(7.))
            .py(px(4.))
            .border_1()
            .rounded(px(t.radii.md))
            .cursor_pointer()
            .tab_index(0)
            .on_click(move |event, window, cx| {
                // The key down below already opened it: GPUI's keyboard click comes on release.
                if !event.is_keyboard() {
                    open(window, cx);
                }
            })
            .on_key_down(move |event, window, cx| {
                if event_is_activation(event) {
                    key(window, cx);
                    cx.stop_propagation();
                }
            });
        // A name too long for the column even at its widest ends in `…`: its tooltip says it whole.
        let cut = crate::nav_mode::name_is_cut(
            title,
            t.typography.label,
            crate::nav_mode::sidebar_width_in(false, self.viewport_width.get()),
        );
        stateful(row, &style)
            .child(
                div()
                    .id(SharedString::from(format!("{id_text}-name")))
                    .flex_1()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.label))
                    .when(off, |label| {
                        label.opacity(crate::carve::options::STANDBY_OPACITY)
                    })
                    .when(cut, |label| {
                        label.tooltip(loof_gpui_kit::tooltip::tooltip_text(SharedString::from(
                            title.to_owned(),
                        )))
                    })
                    .child(SharedString::from(title.to_owned())),
            )
            .when(off, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(px(t.typography.caption))
                        .text_color(c.text_muted)
                        .child("Off"),
                )
            })
            .into_any_element()
    }

    /// The objects of a section, under its guide line.
    pub(crate) fn column_children(children: Vec<AnyElement>) -> AnyElement {
        let mut group = SidebarChildren::new();
        group.extend(children);
        group.into_any_element()
    }

    // -----------------------------------------------------------------------------------------
    // The sheet `Add a new bar` / `Add a new dock`
    // -----------------------------------------------------------------------------------------

    /// The `+` of a section: the desktop is asked where the new object goes, by a Place
    /// ([`Shell::begin_place_object`]), and a small dialog of the window only cancels it. Outside
    /// the window's own update, since a Place takes the keyboard.
    pub(crate) fn open_add_object(&mut self, kind: ObjectKind, cx: &mut Context<Self>) {
        let Some(handle) = self.window.downcast::<Shell>() else {
            self.open_add_sheet(kind, cx);
            return;
        };
        cx.spawn(async move |_, cx| {
            let _ = handle.update(cx, |shell, window, cx| {
                shell.place_new_object(kind, window, cx);
            });
        })
        .detach();
    }

    /// Starts the Place of a new object, from the page of its kind when no page of the editor is
    /// open (a Place belongs to one). The sheet is what is left when a Place cannot start.
    fn place_new_object(&mut self, kind: ObjectKind, window: &mut Window, cx: &mut Context<Self>) {
        if !self.on_carve_page() {
            self.dev = None;
            self.open_carve(
                Selection::new(loof_settings_model::Object::Type { kind }),
                window,
                cx,
            );
        }
        if !self.begin_place_object(kind, window, cx) {
            self.open_add_sheet(kind, cx);
        }
    }

    /// The sheet that asks for the screen and the edge, on the main screen and its first free edge.
    fn open_add_sheet(&mut self, kind: ObjectKind, cx: &mut Context<Self>) {
        self.column.add = Some(AddSheet {
            kind,
            screen: "primary".to_owned(),
            edge: None,
        });
        cx.notify();
    }

    /// While a new object is placed on the desktop: what is placed, what to do, and
    /// `Cancel`. Not for a `Move`, whose page keeps its foot line.
    fn render_place_object(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let placing = self.picking.placing_object.as_ref()?;
        if placing.moving.is_some() {
            return None;
        }
        let (title, _) = placing.line();
        let (dismiss, cancel) = (cx.entity(), cx.entity());
        let dialog = Dialog::new("place-object")
            .title(title)
            .description("Click a free edge of your desktop to put it there.")
            .on_dismiss(move |_, cx| {
                dismiss.update(cx, |shell, cx| shell.end_object_place(cx));
            })
            .action(
                Button::new("place-object-cancel", "Cancel")
                    .key_hint("Esc")
                    .on_click(move |_, cx| {
                        cancel.update(cx, |shell, cx| shell.end_object_place(cx));
                    }),
            );
        Some(dialog.into_any_element())
    }

    pub(crate) fn close_add_object(&mut self, cx: &mut Context<Self>) {
        if self.column.add.take().is_some() {
            cx.notify();
        }
    }

    /// The new object goes on the edge and the screen chosen, as an unsaved change, and its page
    /// opens (the scope on all of its kind, the form unchanged).
    fn add_object_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.column.add.clone() else {
            return;
        };
        let sheet = self
            .settings
            .add_object_sheet(open.kind, &self.objects.info);
        let Some(screen) = sheet.screen(&open.screen) else {
            return;
        };
        let target = screen.target.clone();
        let Some(edge) = chosen_edge(screen, open.edge) else {
            return;
        };
        let mut added = None;
        self.obj_edit_config(|config, _| added = sheet.add(config, &target, edge), cx);
        self.column.add = None;
        if let Some(object) = added {
            self.dev = None;
            self.open_carve(Selection::new(object), window, cx);
        }
        cx.notify();
    }

    /// The sheet, over the whole window while it is open: the screen (with several), the edges with
    /// the reason a taken one cannot be chosen, `Cancel` and `Add the dock`.
    pub(crate) fn render_add_object(
        &mut self,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(placing) = self.render_place_object(cx) {
            return Some(placing);
        }
        let open = self.column.add.clone()?;
        let sheet = self
            .settings
            .add_object_sheet(open.kind, &self.objects.info);
        let screen = sheet.screen(&open.screen)?.clone();
        let edge = chosen_edge(&screen, open.edge);
        let entity = cx.entity();
        let screens = sheet.many_screens().then(|| {
            let entity = entity.clone();
            div()
                .flex()
                .flex_col()
                .gap(px(t.spacing.xs))
                .child(field_label(t, "Screen"))
                .child(
                    Segmented::new("add-object-screen")
                        .choices(
                            sheet
                                .screens
                                .iter()
                                .map(|screen| Choice::new(screen.target.clone(), screen.label())),
                        )
                        .selected(screen.target.clone())
                        .on_select(move |key, _, cx| {
                            let key = key.to_string();
                            entity.update(cx, |shell, cx| {
                                if let Some(add) = shell.column.add.as_mut() {
                                    add.screen = key;
                                    add.edge = None;
                                }
                                cx.notify();
                            });
                        }),
                )
                .child(muted(t, "Screen 1 is the main screen."))
        });
        let edges = {
            let entity = entity.clone();
            let control =
                Segmented::new("add-object-edge").choices(screen.edges.iter().map(|offered| {
                    Choice::new(offered.edge.key(), offered.label)
                        .disabled(offered.taken_by.is_some())
                }));
            let control = match edge {
                Some(edge) => control.selected(edge.key()),
                None => control,
            };
            let offered: Vec<Edge> = screen.edges.iter().map(|offered| offered.edge).collect();
            control.on_select(move |key, _, cx| {
                let Some(wanted) = offered
                    .iter()
                    .copied()
                    .find(|edge| edge.key() == key.as_ref())
                else {
                    return;
                };
                entity.update(cx, |shell, cx| {
                    if let Some(add) = shell.column.add.as_mut() {
                        add.edge = Some(wanted);
                    }
                    cx.notify();
                });
            })
        };
        // Why a taken edge cannot be chosen, once each.
        let reasons: Vec<AnyElement> = screen
            .edges
            .iter()
            .filter_map(|offered| {
                let reason = offered.taken_by.as_ref()?;
                Some(muted(t, &format!("{}: {reason}", offered.label)))
            })
            .collect();
        let full = edge.is_none().then(|| {
            muted(
                t,
                if sheet.many_screens() {
                    "Every edge of this screen is taken."
                } else {
                    "Every edge is taken."
                },
            )
        });
        let close = entity.clone();
        let cancel = entity.clone();
        let confirm = entity.clone();
        let dialog = Dialog::new("add-object")
            .title(sheet.title())
            .description(add_sheet_help(open.kind, sheet.many_screens()))
            .on_dismiss(move |_, cx| {
                close.update(cx, |shell, cx| shell.close_add_object(cx));
            })
            .children(screens)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(t.spacing.xs))
                    .child(field_label(t, "Edge"))
                    .child(edges)
                    .children(reasons)
                    .children(full),
            )
            .action(
                Button::new("add-object-cancel", "Cancel").on_click(move |_, cx| {
                    cancel.update(cx, |shell, cx| shell.close_add_object(cx));
                }),
            )
            .action(
                Button::new("add-object-confirm", add_button_label(open.kind))
                    .primary()
                    .disabled(edge.is_none())
                    .on_click(move |window, cx| {
                        confirm.update(cx, |shell, cx| shell.add_object_confirm(window, cx));
                    }),
            );
        Some(dialog.into_any_element())
    }
}

/// The edge the sheet adds on: the one chosen while it is free, else the first free one.
fn chosen_edge(
    screen: &loof_settings_model::options::AddScreen,
    wanted: Option<Edge>,
) -> Option<Edge> {
    wanted
        .filter(|wanted| {
            screen
                .edges
                .iter()
                .any(|offered| offered.edge == *wanted && offered.taken_by.is_none())
        })
        .or_else(|| screen.first_free())
}

/// The name of a control of the sheet.
fn field_label(t: &Tokens, text: &'static str) -> AnyElement {
    div()
        .text_size(px(t.typography.label))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.text_strong)
        .child(text)
        .into_any_element()
}

/// A muted sentence of the sheet.
fn muted(t: &Tokens, text: &str) -> AnyElement {
    div()
        .text_size(px(t.typography.small))
        .text_color(t.colors.text_muted)
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_settings_model::options::{AddEdge, AddScreen};

    #[test]
    fn the_sheet_says_what_it_adds_and_what_a_bar_cannot_do() {
        assert_eq!(add_button_label(ObjectKind::Dock), "Add the dock");
        assert_eq!(add_button_label(ObjectKind::StatusBar), "Add the bar");
        assert_eq!(
            add_sheet_help(ObjectKind::Dock, false),
            "Choose its edge. Its page opens next."
        );
        assert!(
            add_sheet_help(ObjectKind::StatusBar, true)
                .starts_with("Choose its edge and its screen.")
        );
        assert!(add_sheet_help(ObjectKind::StatusBar, false).ends_with("add a dock."));
    }

    #[test]
    fn the_sheet_adds_on_the_edge_chosen_while_it_is_free() {
        let screen = AddScreen {
            number: 1,
            target: "primary".to_owned(),
            edges: vec![
                AddEdge {
                    edge: Edge::Top,
                    label: "Top",
                    taken_by: Some("The top bar is there.".to_owned()),
                },
                AddEdge {
                    edge: Edge::Bottom,
                    label: "Bottom",
                    taken_by: None,
                },
                AddEdge {
                    edge: Edge::Left,
                    label: "Left",
                    taken_by: None,
                },
            ],
        };
        assert_eq!(chosen_edge(&screen, None), Some(Edge::Bottom));
        assert_eq!(chosen_edge(&screen, Some(Edge::Left)), Some(Edge::Left));
        // A taken edge is never the one added on.
        assert_eq!(chosen_edge(&screen, Some(Edge::Top)), Some(Edge::Bottom));
    }
}
