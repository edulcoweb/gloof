//! The row of a setting: the one line of the Look face, of its short lists and of
//! Every value.
//!
//! ```text
//! [mark]  Label                              [control 154 px]
//!         ⛓ Shared background · Custom
//! ```
//!
//! - The **mark** says the inheritance of the row on the page of a Bar or a Dock: the
//!   full dot when the value is set for this object, the ring when another object keeps its own;
//!   its tooltip explains and acts ([`crate::carve::inherit_mark`]). The mark is the row's one
//!   tooltip: a value that follows another setting wears the grey link, and a row in
//!   several states the strongest sign, its tooltip saying each state in a sentence and offering
//!   every action on one row. A change not saved yet has no sign: it is the last sentence of
//!   a tooltip that is there for another reason, with `Undo` after the row's gesture; a row whose
//!   only news is that change wears nothing. On the page of the Theme a row wears the ring when a
//!   Bar or a Dock (or all of them) does not follow it, else the link, and opens no `Why`
//!   either. On Popups the link and the change go to the mark the same way ([`one_mark_page`]);
//!   its levels keep their line and `Why`.
//! - On the pages of an object nothing is written under the label about where the value applies
//!   or what it follows: no `This dock only`, no `Custom`, no `⛓ Shared background`, no sentence
//!   after a gesture, no `Undo` word, no `keeps its own · Follow`. No row opens `Why` there:
//!   the name is not a button and the bubble of the mark is the one place that explains. On the
//!   page of the Theme and on Popups neither the link nor `Undo` is written by the name either.
//! - The **meta line** says the source once; after a gesture it is replaced by one sentence that
//!   carries its own action (`All Docks · Undo`) until the next action.
//! - A value written here that **breaks a link** has, in place of the meta line, the
//!   `Unlink` glyph alone at rest, in the 3:1 grey of the controls; on hover or focus of the row it
//!   turns muted and names the link (`Shared background`, `All Status bars`), whose room was already
//!   kept, so nothing moves. Its tooltip says what the link would give, and a click opens Why on the
//!   action that follows it again. A `Custom` line keeps its word and only gets the tooltip.
//! - The **control** is the row's own widget ([`glue`](super::glue)): an inherited value is dashed
//!   and muted and stays editable. A line that has tiers is its strip of drawn corners and `Custom`
//!   with the slider
//!   under them ([`tiers_view`](super::tiers_view)); the head of a block of sides or corners leads
//!   with the button of its modal ([`sides_modal`](super::sides_modal)).
//! - There is no end slot, no Inherit and no ↺ on the row. Elsewhere (the popups, what all the
//!   modules share, a module type) where a value applies is `Applies to` above the rows, and moving
//!   it is `Move to …` in Why.
//! - During a gesture only the value moves; the **status line** says
//!   `Glass highlight 82 % · release to write · Esc cancels`.

use gpui::{
    AnyElement, Context, Div, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    Window, div, prelude::*, px, relative,
};
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::interaction::ControlState;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::inherit_mark::MarkAct;
use loof_settings_model::object_page::Section;
use loof_settings_model::theme_editor::look::{
    MetaSource, RowMark, RowModel, WINDOWS_KEEPS_ITS_BLUE, build_row, build_veil_row, only_phrase,
    only_words, windows_keeps_its_blue,
};

use crate::app::Shell;
use crate::carve::arrival::arrived_row;

/// The layout tokens of the row grid (`mark · label · control · end`): the grid is the same for
/// every row, so the controls line up from one row to the next. They are the row's, not a
/// surface's: the window around them sizes to its content.
pub(crate) mod layout {
    /// The mark column.
    pub const MARK: f32 = 8.;
    /// The gap between two columns.
    pub const GAP: f32 = 8.;
    /// The control column.
    pub const CONTROL: f32 = 154.;
    /// The control of the line `Veil`, which says three values (`Default · 35 % · 25 %`):
    /// it takes room from the label, and its right edge stays the column's.
    pub const VEIL_CONTROL: f32 = 204.;

    /// The width of the control of `row`.
    pub fn control_of(row: &loof_settings_model::theme_editor::look::RowModel) -> f32 {
        if row.veil.is_some() {
            VEIL_CONTROL
        } else {
            CONTROL
        }
    }
    /// A row is never lower than this, whatever it says.
    pub const MIN_HEIGHT: f32 = 44.;

    /// The control column of a slider whose column does not grow with the page: its track is
    /// [`loof_gpui_kit::slider::ROW_TRACK_COMFORT`] long.
    pub const SLIDER_CONTROL_COMFORT: f32 =
        CONTROL - loof_gpui_kit::slider::ROW_TRACK_MIN + loof_gpui_kit::slider::ROW_TRACK_COMFORT;
    /// The control column of every row with a slider (owner's decision of 6 Dec): one width on
    /// every page, against the right edge of the
    /// row. In it, from left to right, the buttons of fixed width (the steps, the button of the
    /// sides), `−`, the track, `+` and the field: the track takes what they leave, so the field and
    /// `+` line up on every row and the column always starts at the same place.
    pub const SLIDER_COLUMN: f32 = 380.;
    /// The least the label of a row with a slider keeps before the column gives up its width, down
    /// to [`CONTROL`] (Carve's column).
    pub const SLIDER_LABEL_MIN: f32 = 120.;

    /// The cell of [`SLIDER_COLUMN`]: it keeps its width while the label has
    /// [`SLIDER_LABEL_MIN`], then shrinks, never under [`CONTROL`].
    pub fn slider_cell(cell: gpui::Div) -> gpui::Div {
        use gpui::Styled;
        cell.w(gpui::px(SLIDER_COLUMN))
            .min_w(gpui::px(CONTROL))
            .flex_shrink()
    }

    /// The label of the row of [`slider_cell`]: what the column leaves, [`SLIDER_LABEL_MIN`] at
    /// least.
    pub fn slider_label(label: gpui::Div) -> gpui::Div {
        use gpui::Styled;
        label.flex_1().min_w(gpui::px(SLIDER_LABEL_MIN))
    }
}

/// A transient state of the row that the captures freeze. A live row is [`RowStage::Live`]: it
/// reads the hover, the focus, the gesture and the sentence from the window and from the face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowStage {
    Live,
    /// The pointer is on the row: the veil.
    Hover,
    /// The keyboard is in the row: the veil and the focus ring on the control.
    Focus,
    /// The gesture is in progress: only the value and the thumb move.
    During,
    /// The gesture has just ended: its sentence replaces the meta line.
    Just(String),
}

/// `Glass highlight 82 % · release to write · Esc cancels`.
pub(crate) fn during_text(label: &str, value: &str) -> String {
    format!("{label} {value} · release to write · Esc cancels")
}

/// `All popups · Glass highlight 82 % · release to write · Esc cancels`: the foot says the level the
/// gesture writes, first, since the text is cut at the end.
pub(crate) fn during_line(level: &str, label: &str, value: &str) -> String {
    format!("{level} · {}", during_text(label, value))
}

/// The object is a Bar, a Dock, all of a kind, or a module placed in one: its Appearance says the
/// inheritance by the mark alone.
pub(crate) fn on_object_page(object: &Object) -> bool {
    matches!(
        object,
        Object::Instance { .. } | Object::Type { .. } | Object::Module { .. }
    )
}

/// The page says where its rows take their value by the mark alone, and no row opens `Why` there:
/// the page of an object ([`on_object_page`]) and the page of the Theme, whose rows wear the ring
/// when an object does not follow them.
pub(crate) fn marked_page(object: &Object) -> bool {
    on_object_page(object) || matches!(object, Object::Root)
}

/// The page gives each row one mark and one tooltip for all it has to say: the pages
/// of [`marked_page`] and Popups. The link of the value and the row's change not saved yet are
/// sentences of that tooltip, never words under or after the name. Popups still has no ladder of
/// its own in the mark (its levels keep their line and `Why`): only the link and the change join it.
pub(crate) fn one_mark_page(object: &Object) -> bool {
    marked_page(object) || matches!(object, Object::Popups)
}

/// The row edits a number with a slider (no veil, a number it can set): its control is the column
/// of [`layout::slider_cell`], with its steps when it has some.
pub(crate) fn is_slider_row(row: &RowModel) -> bool {
    row.veil.is_none()
        && matches!(
            row.spec,
            loof_settings_model::engine::WidgetSpec::Slider { .. }
        )
        && crate::kinds::split_number(&row.value).is_some()
}

/// The line under the label of a set's row that holds its chips, the width of the row after
/// the mark column.
pub(crate) fn chips_line(control: AnyElement) -> Div {
    div()
        .w_full()
        .pl(px(layout::MARK + layout::GAP))
        .child(control)
}

/// The row edits a set: its chips go under its label ([`layout`]).
pub(crate) fn is_set(row: &RowModel) -> bool {
    matches!(
        row.spec,
        loof_settings_model::engine::WidgetSpec::Set { .. }
    )
}

/// The mark column of a row with its sign: nothing, or the `warn` dot of a change not saved yet. A
/// value that differs from what gloof ships has no mark (owner's review of the redesign). The
/// configuration rows draw the same one, so that a changed setting reads alike everywhere.
pub(crate) fn mark_slot(mark: RowMark, t: &Tokens) -> Div {
    let slot = div()
        .flex_none()
        .w(px(layout::MARK))
        .flex()
        .justify_center();
    match mark {
        RowMark::Unsaved => slot.child(div().size(px(6.)).rounded_full().bg(t.colors.warn)),
        RowMark::None | RowMark::Changed => slot,
    }
}

impl Shell {
    /// The row of a setting, live. `row` is the caller's cached [`RowModel`].
    pub(crate) fn look_row(
        &mut self,
        row: &RowModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.look_row_staged(row, RowStage::Live, window, cx)
    }

    /// The row of a setting with a transient state frozen (the captures).
    pub(crate) fn look_row_staged(
        &mut self,
        row: &RowModel,
        stage: RowStage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        // A button under the pointer writes nothing: the line reads as it did before the preview.
        let frozen = self
            .look
            .preview_reading(&row.id)
            .map(|(mark, meta)| RowModel {
                mark,
                meta: meta.clone(),
                ..row.clone()
            });
        let row = frozen.as_ref().unwrap_or(row);
        let id = row.id.clone();
        let group = SharedString::from(format!("look-row-{id}"));
        // The keyboard inside the row shows what the pointer on it shows.
        let focus = window.use_keyed_state(
            SharedString::from(format!("look-row-focus-{id}")),
            cx,
            |_, cx| cx.focus_handle(),
        );
        let focus = focus.read(cx).clone();
        let within = focus.contains_focused(window, cx);
        if within {
            self.look.focused_row = Some(row.id.clone());
        } else if self.look.focused_row.as_deref() == Some(row.id.as_str()) {
            self.look.focused_row = None;
        }
        let showing = matches!(stage, RowStage::Hover | RowStage::Focus) || within;
        let forced = matches!(stage, RowStage::Focus).then_some(ControlState::Focus);

        // A row that heads a block of sides or corners leads its control with the button that opens
        // the modal of each; a split block's shared control is read-only.
        let block = self
            .look
            .block_rows
            .get(&id)
            .and_then(|head| head.block.clone())
            .filter(|block| block.members.len() > 1 && block.rows.len() > 1);
        let split = block.as_ref().is_some_and(|block| block.split);
        // A slider has the column of every slider (owner's decision of 6 Dec): the button of its
        // block and its steps lead it, the track takes the rest. A split block shows a readout.
        let slider = !split && is_slider_row(row);
        let keys = self.look_row_keys(row);
        let label = self.look_label(row, &keys, &t, cx);
        let lead = block
            .as_ref()
            .map(|block| self.look_sides_button(row, block, window, cx));
        // A set lays its chips under the label, across the row, on as many lines as they need:
        // a narrow column cannot hold them side by side.
        let chips = block.is_none() && is_set(row);
        let line = div()
            .id(SharedString::from(format!("look-row-{id}")))
            .track_focus(&focus)
            .group(group.clone())
            .w_full()
            .flex()
            .min_h(px(layout::MIN_HEIGHT))
            .py(px(4.))
            .border_b_1()
            .border_color(t.colors.border_subtle)
            .hover(|style| style.bg(t.colors.control_bg_hover))
            .when(showing, |row| row.bg(t.colors.control_bg_hover));
        let mut line = if chips {
            line.flex_col().gap(px(layout::GAP / 2.)).child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(layout::GAP))
                    .child(label),
            )
        } else {
            line.items_center().gap(px(layout::GAP)).child(label)
        };
        line = if chips {
            let control = self.look_control_filling(row, forced, window, cx);
            line.child(chips_line(control))
        } else if slider {
            line.child(
                self.look_slider_column(row, lead, forced, window, cx)
                    .cell(),
            )
        } else {
            let control = self.look_row_control(row, split, lead, forced, window, cx);
            line.child(control.cell())
        };
        let line = crate::carve::anchor::anchored_row(
            line,
            crate::carve::anchor::Anchoring {
                id: id.clone(),
                anchor: self.look.anchor.clone(),
                handle: self.scroll_handle("carve-scroll"),
                focused: within,
            },
        );
        // The row `Open in…` led to pulses and wears its rule; its keyboard is its own.
        let arrived = self.page_arrival_of(&self.look_row_keys(row), true);
        if let Some(arrived) = &arrived {
            arrived.set_within(within);
        }
        arrived_row(line, arrived, &t)
    }

    /// The page is the one of a Bar, of a Dock or of all of a kind: its rows say their inheritance
    /// by the mark alone.
    fn look_on_object_page(&self) -> bool {
        on_object_page(self.carve.selection().object())
    }

    /// The Theme keys the row stands for: the members of a composed row (the sides of a padding,
    /// set together), the three settings of the line `Veil`, else its own key.
    pub(crate) fn look_row_keys(&self, row: &RowModel) -> Vec<String> {
        match self.look.blocks.get(&row.id) {
            Some(members) if !members.is_empty() => members.clone(),
            _ => loof_settings_model::inherit_mark::row_keys(row),
        }
    }

    /// An action of the mark of the Theme row that stands for `keys`, on the page of a Bar or a
    /// Dock.
    pub(crate) fn look_mark_act(&mut self, keys: &[String], act: &MarkAct, cx: &mut Context<Self>) {
        match act {
            MarkAct::UseParent => self.look_follow_parent(keys, cx),
            MarkAct::MakeUse(holder) => {
                if self.settings.theme_make_use(holder, keys) {
                    self.look_refresh_colours();
                    self.changed(cx);
                }
            }
            MarkAct::OpenIn(holder) => {
                // On the page of a placed module: the same module in that object, wherever it is
                // placed there (the first); anywhere else, the object itself.
                let module = match self.carve.selection().object() {
                    Object::Module { module_type, .. } => {
                        self.settings
                            .first_place_of(holder.kind, &holder.name, module_type)
                    }
                    _ => None,
                };
                let selection = module.unwrap_or_else(|| {
                    Selection::new(Object::instance(holder.kind, holder.name.clone())).designated()
                });
                // The row is in `Appearance`: its section opens, and the row arrives. A part of the
                // Theme that holds it folded shows it all the same: a row with a value of its own is
                // always listed.
                let key = keys.first().map_or("", String::as_str);
                self.row_window_follow(crate::carve::row_window::real::look_row_id(key));
                self.page_arrive(selection.object(), Some(&Section::Appearance), key, cx);
                self.look_goto(selection, cx);
            }
            MarkAct::MakeUseModule(holder) => {
                if self.settings.theme_make_use_module(holder) {
                    self.look_refresh_colours();
                    self.changed(cx);
                }
            }
            MarkAct::OpenInModule(holder) => {
                // The module placed in that object, on the row that holds its value.
                if let Some(selection) = self.settings.module_place_of(holder) {
                    let key = holder.keys.first().map_or("", String::as_str);
                    self.row_window_follow(crate::carve::row_window::real::look_row_id(key));
                    self.page_arrive(selection.object(), Some(&Section::Appearance), key, cx);
                    self.look_goto(selection, cx);
                }
            }
            // The page of the Theme: a Bar or a Dock, or all of them, that do not follow the row.
            MarkAct::MakeUseLink(holder) => {
                if self.settings.theme_make_use_link(holder) {
                    self.look_refresh_colours();
                    self.changed(cx);
                }
            }
            MarkAct::OpenInLink(holder) => {
                // The object's own row, which follows this one: its section opens and it arrives.
                let selection = self.settings.link_place_of(holder);
                let key = holder.keys.first().map_or("", String::as_str);
                self.row_window_follow(crate::carve::row_window::real::look_row_id(key));
                self.page_arrive(selection.object(), Some(&Section::Appearance), key, cx);
                self.look_goto(selection, cx);
            }
            // Only the lines of `On desktop` open all of a kind; no row of a page offers it.
            // Only the lines of the Effects of the popups set a kind apart.
            MarkAct::OpenInAll(_) | MarkAct::MakePopupUse(_) | MarkAct::OpenInPopup(_) => {}
        }
    }

    /// The label: the target of the window of the row (its name and its one sign) and, under
    /// it, the line that says why a setting does nothing, or where a value that has no window of its
    /// own comes from. `t` are the tokens, `keys` the Theme keys the row stands for.
    fn look_label(
        &mut self,
        row: &RowModel,
        keys: &[String],
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on_object = self.look_on_object_page();
        let name = self.look_row_target(t, row, keys, cx);
        // The Windows mark takes no colour: the line says it where it would say where it follows.
        let windows = windows_keeps_its_blue(self.settings.theme().values(), &row.id);
        // On the pages that give each row one window the line keeps nothing of the inheritance: the
        // window says where the value comes from, and the link of the value, followed or left.
        let one_mark = one_mark_page(self.carve.selection().object());
        let quiet = one_mark.then(|| {
            let mut quiet = row.clone();
            // `Custom` is the window's to say (its Own mark and its table), never the line's.
            quiet.meta.custom = false;
            if on_object {
                let own = self.look_own_words();
                if let (Some(MetaSource::Layer(name)), Some((own, _))) = (&quiet.meta.source, &own)
                    && name == own
                {
                    quiet.meta.source = None;
                }
            }
            if matches!(quiet.meta.source, Some(MetaSource::Follows(_))) {
                quiet.meta.source = None;
            }
            quiet
        });
        let row = quiet.as_ref().unwrap_or(row);
        let meta = if windows {
            Some(
                meta_base(t)
                    .child(SharedString::from(WINDOWS_KEEPS_ITS_BLUE))
                    .into_any_element(),
            )
        } else {
            let own = self.look_own_words();
            meta_line(row, own.as_ref(), t)
        };
        // The label of a row with a slider leaves the column its width; a split block shows a
        // readout instead of the slider.
        let split = self
            .look
            .block_rows
            .get(&row.id)
            .and_then(|head| head.block.as_ref())
            .is_some_and(|block| block.members.len() > 1 && block.rows.len() > 1 && block.split);
        let label = if !split && is_slider_row(row) {
            layout::slider_label(div())
        } else {
            div().flex_1().min_w_0()
        };
        label
            // A line with tiers gives its control the room it needs, down to a name that stays read.
            .when(row.tiers.is_some(), |label| {
                label.min_w(px(super::tiers_view::LABEL_MIN))
            })
            .flex()
            .flex_col()
            // The name never gives its room: the line under it is cut first.
            .child(div().flex().items_center().flex_none().child(name))
            .children(meta)
            .into_any_element()
    }

    /// The name of the own appearance of the object of the page, and how a row says it applies
    /// there (`This bar only`); `None` without one.
    fn look_own_words(&self) -> Option<(String, String)> {
        let host = loof_settings_model::layer_mode::host_of(self.carve.selection())?;
        let id = self.settings.own_layer(&host)?;
        Some((self.settings.layer_name(&id), host.kind.this_only()))
    }

    /// The status line: what the window says while a gesture is in progress, or while a modal
    /// previews on the desktop. `None` the rest of the time. The footer of the window places it.
    pub(crate) fn look_status_text(&self) -> Option<String> {
        // The icon modal previews its choice on the desktop; nothing is written before OK.
        if self.look.preview.is_some()
            || self
                .look
                .icons
                .as_ref()
                .is_some_and(|modal| modal.session.is_previewing())
            || self
                .look
                .module_icons
                .as_ref()
                .is_some_and(|modal| modal.session.is_previewing())
        {
            return Some("Preview on your desktop · nothing written".to_owned());
        }
        let property = self.look.gesture_on()?;
        let input = self.settings.look_input_at(&self.look.at);
        // The veil's gesture is on its colour, and its line says the three values.
        let row = build_veil_row(&input, property).or_else(|| build_row(&input, property))?;
        let level = match input.layer() {
            Some(facts) if input.writes_layer(property) => facts.kind.this_only(),
            _ => only_words(&only_phrase(input.registry(), property)),
        };
        Some(during_line(&level, &row.label, &row.reading.text))
    }

    /// [`Shell::look_status_text`] as an element, in the muted 11 px of the Settings status line.
    pub(crate) fn look_status_line(&self, t: &Tokens) -> Option<AnyElement> {
        let text = self.look_status_text()?;
        Some(
            div()
                .text_size(px(t.typography.small))
                .text_color(t.colors.text_muted)
                .ellipsis()
                .child(SharedString::from(text))
                .into_any_element(),
        )
    }
}

/// The line under the label, muted 11 px.
fn meta_base(t: &Tokens) -> Div {
    div()
        .flex()
        .items_center()
        // One height whatever the line holds (a glyph and a name, or `Custom` alone): the row must
        // not change height when a value leaves the link it followed.
        .h(px((t.typography.small * 1.3).ceil()))
        .flex_none()
        .gap(px(4.))
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(px(t.typography.small))
        .line_height(relative(1.3))
        .text_color(t.colors.text_muted)
}

/// The source once (`⛓ Shared background`, `▤ Frosted dock`), then `Custom`; or, for a dead lever,
/// why it does nothing. `None` for a registry default, and for a value of the Theme itself that
/// breaks nothing. It only tells: where a value comes from and the way back are the window's.
fn meta_line(row: &RowModel, own: Option<&(String, String)>, t: &Tokens) -> Option<AnyElement> {
    if let Some(reason) = &row.dead {
        // Why the setting does nothing is a sentence: it wraps instead of being cut.
        return Some(
            div()
                .min_w_0()
                .text_size(px(t.typography.small))
                .line_height(relative(1.3))
                .text_color(t.colors.text_muted)
                .child(SharedString::from(reason.words()))
                .into_any_element(),
        );
    }
    let source = row
        .meta
        .source
        .as_ref()
        .filter(|source| !matches!(source, MetaSource::Document(_)));
    if source.is_none() && !row.meta.custom {
        return None;
    }
    let mut line = meta_base(t);
    match source {
        Some(MetaSource::Follows(name)) => {
            line = line
                .child(icon(Icon::Link, px(11.)).text_color(t.colors.text_muted))
                .child(SharedString::from(name.clone()));
        }
        // The object's own appearance says where the value applies; a layer of the Library is
        // named, in `info`.
        Some(MetaSource::Layer(name)) => match own.filter(|(own, _)| own == name) {
            Some((_, words)) => line = line.child(SharedString::from(words.clone())),
            None => {
                line = line
                    .child(icon(Icon::Layers, px(11.)).text_color(t.colors.info))
                    .child(
                        div()
                            .text_color(t.colors.info)
                            .child(SharedString::from(name.clone())),
                    );
            }
        },
        _ => {}
    }
    if row.meta.custom {
        if source.is_some() {
            line = line.child("·");
        }
        line = line.child("Custom");
    }
    Some(
        line.id(SharedString::from(format!("look-meta-{}", row.id)))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_foot_says_the_level_before_the_rest_which_is_cut_first() {
        assert_eq!(
            during_line("All popups", "Glass highlight", "82 %"),
            "All popups · Glass highlight 82 % · release to write · Esc cancels"
        );
    }

    #[test]
    fn nothing_of_the_scope_tool_is_left_in_the_views() {
        // `◎ Where this applies` is gone: no button, no popover, no word of it.
        for (name, source) in [
            ("row_view.rs", include_str!("row_view.rs")),
            ("inspector.rs", include_str!("inspector.rs")),
            ("every_view.rs", include_str!("every_view.rs")),
            ("recipe_view.rs", include_str!("recipe_view.rs")),
            ("glue.rs", include_str!("glue.rs")),
        ] {
            assert!(!source.contains("\"◎\""), "{name} draws the scope button");
            assert!(!source.contains("\"Where this applies\""), "{name} says it");
            let element = format!("look-{}-{{", "scope");
            assert!(!source.contains(&element), "{name} has its element");
        }
    }

    #[test]
    fn a_line_of_a_layer_goes_back_through_why_not_through_a_reset_on_the_row() {
        // `In this layer · Reset` left the row; the hint names `All Status bars` and Why
        // carries `Follow All Status bars`.
        let source = include_str!("row_view.rs");
        let words = format!("\"In this {}\"", "layer");
        assert!(!source.contains(&words), "the row says it");
        let element = format!("look-{}-{{", "reset");
        assert!(!source.contains(&element), "the row has its element");
    }

    #[test]
    fn a_row_name_is_the_target_of_its_window_and_opens_no_why() {
        // The name of every row is the target of its window; the meta line, the name and the
        // hint of a link no longer open `Why this value`, and no word of a hover is left after it.
        let source = include_str!("row_view.rs");
        let (code, _) = source.split_once("#[cfg(test)]").expect("a test module");
        assert!(code.contains("look_row_target("));
        for gone in [
            "Popover::Why",
            "why_focus_pending",
            "row_word(",
            "offer_line",
        ] {
            assert!(!code.contains(gone), "the row still has {gone}");
        }
        assert!(on_object_page(&Object::instance(
            loof_settings_model::nav::ObjectKind::Dock,
            "main"
        )));
        assert!(!on_object_page(&Object::Popups));
        assert!(!on_object_page(&Object::AllModules));
        assert!(!on_object_page(&Object::module_type("clock")));
    }

    #[test]
    fn the_theme_page_keeps_the_grammar_of_its_own_lines() {
        // It is no object page, but its rows say their inheritance by the window alone.
        assert!(marked_page(&Object::Root));
        assert!(!on_object_page(&Object::Root));
        assert!(marked_page(&Object::Type {
            kind: loof_settings_model::nav::ObjectKind::Dock
        }));
        for object in [
            Object::Popups,
            Object::AllModules,
            Object::module_type("clock"),
            Object::effect("gloof-dock-organic-motion"),
        ] {
            assert!(!marked_page(&object), "{object:?}");
        }
    }

    #[test]
    fn the_status_line_of_a_gesture_says_how_it_ends() {
        assert_eq!(
            during_text("Glass highlight", "82 %"),
            "Glass highlight 82 % · release to write · Esc cancels"
        );
    }

    #[test]
    fn the_columns_leave_the_label_the_rest_of_a_narrow_window() {
        // 400 px window, 16 px gutters: the label keeps more than a third of the row, and the slot
        // that `◎` had (28 px and its gap) is the label's now, since the control is `CONTROL` in
        // the table and the decisions too.
        let row = 400. - 2. * 16. - 6.;
        let fixed = layout::MARK + layout::CONTROL + 2. * layout::GAP;
        assert!(row - fixed >= 120.);
        assert!(row - fixed >= 148. + 28. + layout::GAP, "{}", row - fixed);
        // The line `Veil` still leaves its label and its source (`Shared background`) room.
        let veil = layout::MARK + layout::VEIL_CONTROL + 2. * layout::GAP;
        assert!(row - veil >= 120., "{}", row - veil);
    }
}
