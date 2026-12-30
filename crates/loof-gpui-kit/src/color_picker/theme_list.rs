//! The two-column popup of the color picker: the named list of the Theme's colors on the
//! left, the free color editor on the right, the before/now, the name, the value, OK and Cancel
//! at the bottom. The pure logic (selection, filter) is in [`super::choice`]; here, the gestures of
//! the picker state and the drawing.
//!
//! The popup follows its content: the two columns have the height of the editor on the right, the
//! list on the left takes the room that remains and scrolls; only the width of the columns is set.

use crate::ellipsis::Ellipsis;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Corner, Div, ElementId, Entity, FocusHandle, Hsla, IntoElement,
    ParentElement, Pixels, Rgba, SharedString, Window, anchored, deferred, div, point, prelude::*,
    px,
};

use super::choice::{
    ColorChoice, Pick, SearchEscape, Session, alpha_summary, first_match, hex_of, list_groups,
    search_escape,
};
use super::{
    CHECKER_LIGHT, ERROR_HEIGHT, GAP, INNER_WIDTH, PANEL_BASE_HEIGHT, PaletteColor, PickHandler,
    PickerState, checker_layer, split_swatch, swatch,
};
use crate::button::Button;
use crate::focus::Cancel;
use crate::icons::{Icon, icon};
use crate::interaction::{Axis, is_key, key};
use crate::popup::placement;
use crate::roving;
use crate::scroll_area::ScrollArea;
use crate::tokens::{Tokens, alpha_hsla, hex, tokens};

/// The list column, margins included; the editor's is that of the original popup.
const LIST_WIDTH: f32 = 244.;
const EDITOR_WIDTH: f32 = INNER_WIDTH + 24.;
const ROW_HEIGHT: f32 = 28.;
/// The title of a column (16 px body) and its space below, then the footer: margins, buttons.
const TITLE_HEIGHT: f32 = 16. + 6.;
const FOOTER_HEIGHT: f32 = 1. + 10. + 28. + 10.;
pub(super) const SEARCH_PLACEHOLDER: &str = "Find a colour by name or value";

impl PickerState {
    /// Opens the Theme list: the selection starts from what the value is, the search is emptied,
    /// the focus will go to the checked row at the next draw.
    pub(super) fn open_themed(&mut self, cx: &mut gpui::Context<Self>) {
        self.focus_list = true;
        if self.open {
            cx.notify();
            return;
        }
        self.open = true;
        self.session = Some(Session::open_with(
            self.reference.clone(),
            self.value,
            self.link.clone(),
        ));
        self.sliders_at_open = self.slider_values.clone();
        self.format_at_open = self.format;
        self.clear_search_text(cx);
        cx.notify();
    }

    /// The choice in progress: the reference of the selected Theme color, or the editor's text.
    fn current_choice(&self, session: &Session) -> ColorChoice {
        session.choice(self.value, &self.text())
    }

    /// Shows the choice in progress to the caller (live preview).
    pub(super) fn preview(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let (Some(session), Some(handler)) = (self.session.as_ref(), self.on_preview.clone())
        else {
            return;
        };
        let choice = self.current_choice(session);
        let values = self.slider_values.clone();
        handler(&choice, &values, window, cx);
    }

    /// A Theme color is chosen: selected, its tint loaded into the editor (which moves),
    /// shown live. The current alpha is kept, link included: the token's tint is
    /// taken, not its alpha. Nothing is final before OK.
    fn pick_theme(
        &mut self,
        entry: &PaletteColor,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(reference) = entry.reference.clone() else {
            return;
        };
        let Some(session) = self.session.as_mut() else {
            return;
        };
        session.pick_theme(reference);
        let alpha = self.value.a;
        self.load(
            Rgba {
                a: alpha,
                ..entry.color
            },
            None,
        );
        self.sync_code(cx);
        self.preview(window, cx);
        cx.notify();
    }

    /// "Link alpha": the Theme color's alpha follows the row's default setting again;
    /// the slider moves to its value.
    pub(super) fn relink(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let (Some(link), Some(session)) = (self.default_link.clone(), self.session.as_mut()) else {
            return;
        };
        let alpha = link.value.clamp(0., 1.);
        if !session.relink(link) {
            return;
        }
        if self.alpha_enabled {
            self.value.a = alpha;
        }
        self.sync_code(cx);
        self.preview(window, cx);
        cx.notify();
    }

    /// The "Custom" row: the selection becomes free, with the editor's value.
    fn pick_custom(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        session.pick_custom();
        self.preview(window, cx);
        cx.notify();
    }

    /// OK: the choice is returned to the caller. Identical to the opening one, it changes nothing:
    /// what the preview wrote is restored as is.
    pub(super) fn accept(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some(session) = self.session.take() else {
            return;
        };
        let unchanged = session.unchanged(self.value)
            && super::sliders::same_values(&self.sliders_at_open, &self.slider_values);
        let choice = self.current_choice(&session);
        let values = self.slider_values.clone();
        if unchanged {
            self.load(session.before_color(), None);
            self.format = self.format_at_open;
            self.slider_values = self.sliders_at_open.clone();
        }
        self.finish_themed(cx);
        window.focus(&self.trigger);
        let handler = if unchanged {
            self.on_revert.clone().map(|revert| {
                Rc::new(
                    move |_: &ColorChoice, _: &[f32], window: &mut Window, cx: &mut App| {
                        revert(window, cx)
                    },
                ) as super::OnChoiceValues
            })
        } else {
            self.on_accept.clone()
        };
        if let Some(handler) = handler {
            handler(&choice, &values, window, cx);
        }
    }

    /// Cancel, Escape, click outside, focus gone: the old value comes back, in the popup and at the
    /// caller. `refocus`: give the focus back to the trigger (not when it has already gone
    /// elsewhere).
    pub(super) fn cancel(
        &mut self,
        refocus: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(session) = self.session.take() else {
            return;
        };
        self.load(session.before_color(), None);
        self.format = self.format_at_open;
        self.slider_values = self.sliders_at_open.clone();
        self.finish_themed(cx);
        if refocus {
            window.focus(&self.trigger);
        }
        if let Some(revert) = self.on_revert.clone() {
            revert(window, cx);
        }
    }

    fn finish_themed(&mut self, cx: &mut gpui::Context<Self>) {
        self.open = false;
        self.focus_list = false;
        self.palette_section = None;
        self.palette_hover = None;
        self.clear_search_text(cx);
        self.sync_code(cx);
        cx.notify();
    }

    fn clear_search_text(&mut self, cx: &mut gpui::Context<Self>) {
        self.search_query.clear();
        self.search.update(cx, |input, cx| input.set_value("", cx));
    }

    /// "Clear the search": the whole list comes back, the search takes the focus again.
    fn clear_search(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.clear_search_text(cx);
        self.search.read(cx).focus(window);
        cx.notify();
    }

    pub(super) fn on_search_event(
        &mut self,
        event: crate::text_input::TextInputEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        use crate::text_input::TextInputEvent;
        match event {
            TextInputEvent::Changed => {
                self.search_query = self.search.read(cx).value().to_owned();
                cx.notify();
            }
            // Enter picks the first row of the filtered list (it loads into the editor and shows
            // live) and the focus joins it; without a row, nothing happens. It is not OK.
            TextInputEvent::Submitted => {
                let query = self.search.read(cx).value().to_owned();
                let entries = self.entries.clone();
                if let Some(index) = first_match(&entries, &query) {
                    self.pick_theme(&entries[index], window, cx);
                    // The first row of the list comes right after "Custom".
                    self.focus_row = Some(1);
                    cx.notify();
                }
            }
            // Escape first empties a non-empty search; the next one cancels.
            TextInputEvent::Cancelled => match search_escape(self.search.read(cx).value()) {
                SearchEscape::ClearSearch => {
                    self.clear_search_text(cx);
                    cx.notify();
                }
                SearchEscape::Cancel => self.cancel(true, window, cx),
            },
        }
    }
}

/// The trigger's text: the short name of the Theme color then its value, or "Custom" then the
/// value. No arrow or link word: the name is enough. A translucent Theme color or one with a linked
/// alpha states its alpha (`alpha`: "82%", "18% (Material border opacity)") in place of the value,
/// never the formula that writes it.
pub(super) fn trigger_text(
    palette: &[PaletteColor],
    reference: Option<&SharedString>,
    current: Rgba,
    shown: &str,
    alpha: Option<&str>,
    text: Hsla,
    t: &Tokens,
) -> Div {
    let entry = reference.and_then(|reference| {
        palette
            .iter()
            .find(|entry| entry.reference.as_ref() == Some(reference))
    });
    let row = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(t.typography.small));
    let value = |text: String| {
        div()
            .font_family(t.typography.mono.clone())
            .text_size(px(t.typography.caption))
            .text_color(t.colors.text_muted)
            .child(SharedString::from(text))
    };
    match entry {
        // `Auto` is no value: its name says all, its hint is in the list and the footer.
        Some(entry) if entry.automatic.is_some() => row.child(
            div()
                .min_w_0()
                .ellipsis()
                .text_color(text)
                .child(entry.short_name()),
        ),
        Some(entry) => row
            .child(
                div()
                    .min_w_0()
                    .ellipsis()
                    .text_color(text)
                    .child(entry.short_name()),
            )
            .child(match alpha {
                Some(alpha) => value(format!("· {alpha}")).min_w_0().ellipsis(),
                None => value(hex_of(current)).flex_none(),
            }),
        None => row
            .child(
                div()
                    .flex_none()
                    .text_color(t.colors.text_muted)
                    .child("Custom"),
            )
            .child(value(shown.to_owned()).min_w_0().ellipsis()),
    }
}

/// What the popup's draw reads from the picker state (taken at the start of the draw, once).
pub(super) struct Snapshot {
    pub session: Option<Session>,
    pub search: Entity<crate::text_input::TextInput>,
    pub query: String,
    pub scroll: gpui::ScrollHandle,
    pub panel_focus: FocusHandle,
    pub focus_list: bool,
    pub focus_row: Option<usize>,
    pub square_focus: FocusHandle,
}

pub(super) struct Popup<'a> {
    pub id: &'a ElementId,
    pub palette: &'a [PaletteColor],
    pub state: Entity<PickerState>,
    pub snapshot: Snapshot,
    /// The editor's color, alpha included, and the text that would be written for a free color.
    pub current: Rgba,
    pub shown: String,
    /// The value's reference, at opening (if the draw has no session).
    pub reference: Option<SharedString>,
    /// The free color editor (model, plane, hue, alpha, code, error).
    pub editor: Div,
    pub has_error: bool,
    /// The height of the notes under the alpha slider (link origin, effective result): the editor
    /// carries them.
    pub notes_height: f32,
    pub alpha: bool,
    /// The alpha the before and the now show when a slider of the caller's stands for it
    /// ([`super::SliderTrack::Coverage`]): at the opening, and now.
    pub coverage: (Option<f32>, Option<f32>),
    /// What the caller's sliders say (`35 % · 25 %`), after the value of the footer; empty without.
    pub values: String,
    pub trigger_bounds: Bounds<Pixels>,
    pub trigger_height: f32,
    pub trigger_area: Rc<std::cell::Cell<Bounds<Pixels>>>,
}

/// The whole popup, anchored to the trigger's right edge (the color rows are on the right):
/// below if there is room, otherwise above.
pub(super) fn popup(view: Popup<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
    let t = tokens(cx);
    let Popup {
        id,
        palette,
        state,
        snapshot,
        current,
        shown,
        reference,
        editor,
        has_error,
        notes_height,
        alpha,
        coverage,
        values,
        trigger_bounds,
        trigger_height,
        trigger_area,
    } = view;
    let session = snapshot
        .session
        .clone()
        .unwrap_or_else(|| Session::open(reference, current));

    // ── The list: search, pinned Custom row, groups ──────────────────────────────────────────────
    let groups = list_groups(palette, &snapshot.query);
    let visible: Vec<usize> = groups
        .iter()
        .flat_map(|group| group.entries.iter().copied())
        .collect();
    let checked = match session.now() {
        Pick::Theme(reference) => visible
            .iter()
            .position(|&index| palette[index].reference.as_ref() == Some(reference))
            .map(|position| position + 1),
        Pick::Custom => Some(0),
    };
    // A single Tab stop for the list: the checked row, otherwise the first (Custom).
    let handles = roving::handles(
        (id.clone(), "theme-list-focus"),
        visible.len() + 1,
        Some(checked.unwrap_or(0)),
        window,
        cx,
    );
    if snapshot.focus_list {
        window.focus(&handles[checked.unwrap_or(0)]);
    }
    let enabled = Rc::new(vec![true; visible.len() + 1]);
    let handles = Rc::new(handles);

    // The index of each row among the children of the scrolling area (titles included), to
    // scroll it when the focus moves; the Custom row is pinned, outside the area.
    // Enter in the search has just picked the first row: the focus joins it.
    if let Some(row) = snapshot.focus_row {
        window.focus(&handles[row.min(handles.len() - 1)]);
    }
    let selected_reference = match session.now() {
        Pick::Theme(reference) => Some(reference),
        Pick::Custom => None,
    };
    let mut flat: Vec<usize> = vec![usize::MAX];
    let mut checked_flat = None;
    let mut scroller_children = 0usize;
    for group in &groups {
        if !group.title.is_empty() {
            scroller_children += 1;
        }
        for &index in &group.entries {
            if selected_reference.is_some()
                && palette[index].reference.as_ref() == selected_reference
            {
                checked_flat = Some(scroller_children);
            }
            flat.push(scroller_children);
            scroller_children += 1;
        }
    }
    let flat = Rc::new(flat);
    let to_reveal = match snapshot.focus_row {
        Some(row) => flat.get(row).copied().filter(|&child| child != usize::MAX),
        None => checked_flat.filter(|_| snapshot.focus_list),
    };
    if let Some(position) = to_reveal {
        // The area only knows its size after this draw: the checked row is brought into view at the
        // next. The computation is done here, on the measurements of a single draw (the popup still
        // moves in the first: `scroll_to_item`, which mixes those of two draws, would get it
        // wrong).
        let scroll = snapshot.scroll.clone();
        window.on_next_frame(move |window, _| {
            reveal(&scroll, position);
            window.refresh();
        });
    }

    let search_focus = {
        use gpui::Focusable;
        snapshot.search.read(cx).focus_handle(cx)
    };
    let on_search_down = {
        let handles = handles.clone();
        let target = checked.unwrap_or(0);
        move |event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App| {
            if is_key(&event.keystroke, key::DOWN) {
                window.focus(&handles[target]);
                cx.stop_propagation();
            }
        }
    };
    let search = div()
        .w_full()
        .on_key_down(on_search_down)
        .child(snapshot.search.clone());

    let selected_custom = matches!(session.now(), Pick::Custom);
    let custom_pick: PickHandler = {
        let state = state.clone();
        Rc::new(move |window, cx| {
            state.update(cx, |s, cx| s.pick_custom(window, cx));
        })
    };
    let custom_row = list_row(
        RowView {
            id: (id.clone(), "theme-row-custom").into(),
            handle: handles[0].clone(),
            selected: selected_custom,
            color: current,
            second: None,
            name: "Custom".into(),
            value: if selected_custom {
                SharedString::from(shown.clone())
            } else {
                SharedString::from("use the editor")
            },
            value_is_hint: !selected_custom,
            position: 0,
        },
        &RowKeys {
            handles: handles.clone(),
            enabled: enabled.clone(),
            flat: flat.clone(),
            scroll: snapshot.scroll.clone(),
            search: search_focus.clone(),
            state: state.clone(),
        },
        custom_pick.clone(),
        Some(snapshot.square_focus.clone()),
        &t,
    );

    // The area's children, flat: a title then its rows, per group.
    let mut children: Vec<AnyElement> = Vec::new();
    let keys = RowKeys {
        handles: handles.clone(),
        enabled: enabled.clone(),
        flat: flat.clone(),
        scroll: snapshot.scroll.clone(),
        search: search_focus.clone(),
        state: state.clone(),
    };
    let mut position = 1usize;
    for group in &groups {
        if !group.title.is_empty() {
            children.push(group_title(&group.title, &t).into_any_element());
        }
        for &index in &group.entries {
            let entry = &palette[index];
            let selected =
                selected_reference.is_some() && entry.reference.as_ref() == selected_reference;
            let pick: PickHandler = {
                let (state, entry) = (state.clone(), entry.clone());
                Rc::new(move |window, cx| {
                    state.update(cx, |s, cx| s.pick_theme(&entry, window, cx));
                })
            };
            children.push(
                list_row(
                    RowView {
                        id: (id.clone(), format!("theme-row-{index}")).into(),
                        handle: handles[position].clone(),
                        selected,
                        color: entry.color,
                        second: entry.automatic.as_ref().map(|auto| auto.second),
                        name: entry.label.clone(),
                        // `Auto` says what its two halves are for, in place of a value.
                        value: match &entry.automatic {
                            Some(auto) => auto.hint.clone(),
                            None => SharedString::from(hex_of(entry.color)),
                        },
                        value_is_hint: entry.automatic.is_some(),
                        position,
                    },
                    &keys,
                    pick,
                    None,
                    &t,
                )
                .into_any_element(),
            );
            position += 1;
        }
    }
    if groups.is_empty() {
        let clear_state = state.clone();
        children.push(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .px(px(8.))
                .py(px(14.))
                .text_size(px(t.typography.body))
                .text_color(t.colors.text_muted)
                .child(SharedString::from(format!(
                    "No Theme colour matches “{}”.",
                    snapshot.query.trim()
                )))
                .child(
                    Button::new((id.clone(), "theme-clear-search"), "Clear the search")
                        .small()
                        .on_click(move |window, cx| {
                            clear_state.update(cx, |s, cx| s.clear_search(window, cx));
                        }),
                )
                .into_any_element(),
        );
    }
    let list = ScrollArea::new((id.clone(), "theme-scroll"))
        .track_scroll(&snapshot.scroll)
        .unfocusable()
        .end_space(0.)
        .flex_1()
        .min_h_0()
        .children(children);

    let left = div().relative().flex_none().w(px(LIST_WIDTH)).child(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(12.))
            .child(column_title("Theme colours", None, &t))
            .child(search)
            .child(
                // The Custom row is pinned above the scrolling list.
                div()
                    .flex_none()
                    .pb(px(4.))
                    .border_b_1()
                    .border_color(t.colors.border_subtle)
                    .child(custom_row),
            )
            .child(list),
    );

    // ── The free color editor
    // ─────────────────────────────────────────────────────────────────────
    let right = div()
        .flex_none()
        .w(px(EDITOR_WIDTH))
        .p(px(12.))
        .border_l_1()
        .border_color(t.colors.border_subtle)
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(column_title(
            "Custom colour",
            Some("editing it selects Custom"),
            &t,
        ))
        .child(editor);

    // ── The footer: before/now, name and value, OK and Cancel
    // ─────────────────────────────────────
    let (name, value) = match session.now() {
        Pick::Theme(reference) => {
            let entry = palette
                .iter()
                .find(|entry| entry.reference.as_ref() == Some(reference));
            (
                entry.map_or_else(|| reference.clone(), PaletteColor::full_name),
                match entry.and_then(|entry| entry.automatic.as_ref()) {
                    // `Auto` has no value to spell: it says what it draws.
                    Some(auto) => auto.hint.to_string(),
                    // The token's hex, then its alpha when it has one of its own or follows a
                    // setting.
                    None => match alpha_summary(current.a, session.link()) {
                        Some(alpha) => format!("{} · {alpha}", hex_of(Rgba { a: 1., ..current })),
                        None => hex_of(current),
                    },
                },
            )
        }
        Pick::Custom => (SharedString::from("Custom"), shown.clone()),
    };
    // The values of the caller's sliders follow the color's, once.
    let value = if values.is_empty() {
        value
    } else {
        format!("{value} · {values}")
    };
    let ok_state = state.clone();
    let cancel_state = state.clone();
    let footer = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(12.))
        .py(px(10.))
        .border_t_1()
        .border_color(t.colors.border_subtle)
        .child(before_now(
            super::sliders::tinted(session.before_color(), coverage.0),
            super::sliders::tinted(current, coverage.1),
            &t,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .ellipsis()
                        .text_size(px(t.typography.small))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_strong)
                        .child(name),
                )
                .child(
                    div()
                        .ellipsis()
                        .font_family(t.typography.mono.clone())
                        .text_size(px(t.typography.caption))
                        .text_color(t.colors.text_muted)
                        .child(SharedString::from(value)),
                ),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .gap(px(8.))
                .child(
                    Button::new((id.clone(), "theme-ok"), "OK")
                        .primary()
                        .small()
                        .on_click(move |window, cx| {
                            ok_state.update(cx, |s, cx| s.accept(window, cx));
                        }),
                )
                .child(
                    Button::new((id.clone(), "theme-cancel"), "Cancel")
                        .small()
                        .on_click(move |window, cx| {
                            cancel_state.update(cx, |s, cx| s.cancel(true, window, cx));
                        }),
                ),
        );

    // ── The panel
    // ─────────────────────────────────────────────────────────────────────────────────
    let (outside_state, outside_bounds) = (state.clone(), trigger_area.clone());
    let (escape_state, key_state, enter_state) = (state.clone(), state.clone(), state.clone());
    let panel = div()
        .id((id.clone(), "panel"))
        .occlude()
        .track_focus(&snapshot.panel_focus)
        .flex()
        .flex_col()
        .border_1()
        .border_color(t.colors.border)
        .rounded(px(t.radii.md))
        .bg(t.colors.overlay)
        .shadow(vec![t.shadows.overlay.clone()])
        // A click outside the popup means Cancel (the trigger has its own gesture).
        .on_mouse_down_out(move |event, window, cx| {
            if outside_bounds.get().contains(&event.position) {
                return;
            }
            outside_state.update(cx, |s, cx| s.cancel(false, window, cx));
        })
        // Escape: the action takes precedence over a `Cancel` at the window root; the text fields
        // take their own (the code field first cancels its input).
        .on_action(move |_: &Cancel, window, cx| {
            escape_state.update(cx, |s, cx| s.cancel(true, window, cx));
        })
        .on_key_down(move |event, window, cx| {
            let stroke = &event.keystroke;
            if is_key(stroke, key::ESCAPE) {
                key_state.update(cx, |s, cx| s.cancel(true, window, cx));
                cx.stop_propagation();
            } else if is_key(stroke, key::ENTER) {
                // Enter means OK, except where someone has already taken it: the text fields (the
                // code applies its input), the buttons and the list rows.
                enter_state.update(cx, |s, cx| s.accept(window, cx));
                cx.stop_propagation();
            }
        })
        .child(div().flex().child(left).child(right))
        .child(footer);

    // Anchored to the trigger's right edge: below if there is room, otherwise above.
    let panel_height = PANEL_BASE_HEIGHT
        + TITLE_HEIGHT
        + FOOTER_HEIGHT
        + if has_error { ERROR_HEIGHT } else { 0. }
        + notes_height
        - if alpha { 0. } else { super::STRIP_HEIGHT + 10. };
    let (corner, _) = placement(
        f32::from(window.viewport_size().height),
        f32::from(trigger_bounds.origin.y),
        f32::from(trigger_bounds.origin.y + trigger_bounds.size.height),
        panel_height,
        trigger_height,
        GAP,
    );
    let right_edge = trigger_bounds.origin.x + trigger_bounds.size.width;
    let (anchor, at) = if corner == Corner::TopLeft {
        (
            Corner::TopRight,
            point(
                right_edge,
                trigger_bounds.origin.y + trigger_bounds.size.height + px(GAP),
            ),
        )
    } else {
        (
            Corner::BottomRight,
            point(right_edge, trigger_bounds.origin.y - px(GAP)),
        )
    };
    deferred(
        anchored()
            .anchor(anchor)
            .position(at)
            .snap_to_window_with_margin(px(8.))
            .child(panel),
    )
    .into_any_element()
}

/// Brings the child `position` of the area into its window, by the shortest way: the checked row at
/// opening.
fn reveal(scroll: &gpui::ScrollHandle, position: usize) {
    let Some(item) = scroll.bounds_for_item(position) else {
        scroll.scroll_to_item(position);
        return;
    };
    let (view, offset) = (scroll.bounds(), scroll.offset());
    let mut y = offset.y;
    if item.top() + y < view.top() {
        y = view.top() - item.top();
    } else if item.bottom() + y > view.bottom() {
        y = view.bottom() - item.bottom();
    }
    scroll.set_offset(point(offset.x, y));
}

/// The title of a column, with a discreet note.
fn column_title(title: &'static str, note: Option<&'static str>, t: &Tokens) -> Div {
    div()
        .flex()
        .items_baseline()
        .gap(px(6.))
        .h(px(TITLE_HEIGHT - 6.))
        .text_size(px(t.typography.small))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(t.colors.text_muted)
        .child(title)
        .children(note.map(|note| {
            div()
                .text_size(px(t.typography.caption))
                .font_weight(gpui::FontWeight::NORMAL)
                .text_color(t.colors.text_faint)
                .child(note)
        }))
}

fn group_title(title: &SharedString, t: &Tokens) -> Div {
    div()
        .px(px(8.))
        .pt(px(8.))
        .pb(px(3.))
        .text_size(px(t.typography.small))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(t.colors.text_muted)
        .child(title.clone())
}

/// The before and the now, side by side on a checkerboard (the color may be translucent).
fn before_now(before: Rgba, now: Rgba, t: &Tokens) -> Div {
    div()
        .relative()
        .flex_none()
        .flex()
        .w(px(88.))
        .h(px(24.))
        .rounded(px(6.))
        .overflow_hidden()
        .border_1()
        .border_color(t.colors.border)
        .bg(Hsla::from(hex(CHECKER_LIGHT)))
        .child(checker_layer(8., 5.))
        .child(div().relative().flex_1().h_full().bg(Hsla::from(before)))
        .child(div().relative().flex_1().h_full().bg(Hsla::from(now)))
}

/// What a row of the list shows.
struct RowView {
    id: ElementId,
    handle: FocusHandle,
    selected: bool,
    color: Rgba,
    /// The second half of a split swatch (the `Auto` entry).
    second: Option<Rgba>,
    name: SharedString,
    value: SharedString,
    /// The value is an indication ("use the editor"), not a value: running text, muted.
    value_is_hint: bool,
    /// Its place among the list's handles (0: Custom).
    position: usize,
}

/// What a row needs for the keyboard.
struct RowKeys {
    handles: Rc<Vec<FocusHandle>>,
    enabled: Rc<Vec<bool>>,
    flat: Rc<Vec<usize>>,
    scroll: gpui::ScrollHandle,
    search: FocusHandle,
    state: Entity<PickerState>,
}

/// A row of the list: check mark, swatch, name, value. A click or Space chooses it, Enter chooses
/// it then confirms; Up, Down, Home and End browse the list (Up on the first returns to the
/// search). `then_focus`: the focus that a click makes it follow (the Custom row sends to the
/// editor).
fn list_row(
    view: RowView,
    keys: &RowKeys,
    pick: PickHandler,
    then_focus: Option<FocusHandle>,
    t: &Tokens,
) -> gpui::Stateful<Div> {
    let RowView {
        id,
        handle,
        selected,
        color,
        second,
        name,
        value,
        value_is_hint,
        position,
    } = view;
    let (click_pick, key_pick) = (pick.clone(), pick);
    let (handles, enabled, flat, scroll) = (
        keys.handles.clone(),
        keys.enabled.clone(),
        keys.flat.clone(),
        keys.scroll.clone(),
    );
    let (search, state) = (keys.search.clone(), keys.state.clone());
    let (hover, text_strong) = (t.colors.raised, t.colors.text_strong);
    let focus_border = t.colors.primary_400;
    div()
        .id(id)
        .track_focus(&handle)
        .flex()
        .items_center()
        .gap(px(8.))
        .flex_none()
        .w_full()
        .h(px(ROW_HEIGHT))
        .pl(px(8.))
        // Room on the right for the scrollbar, which sits on the edge of the area.
        .pr(px(14.))
        .border_1()
        .border_color(gpui::transparent_black())
        .rounded(px(t.radii.control))
        .text_size(px(t.typography.body))
        .text_color(if selected { text_strong } else { t.colors.text })
        .cursor_pointer()
        .when(selected, |row| row.bg(hover))
        .hover(move |row| row.bg(hover).text_color(text_strong))
        .focus(move |row| row.border_color(focus_border))
        .child(if selected {
            icon(Icon::Check, px(12.))
                .text_color(t.colors.accent_text)
                .into_any_element()
        } else {
            div().flex_none().w(px(12.)).into_any_element()
        })
        .child(
            match second {
                Some(second) => split_swatch(color, second, 14., 4.),
                None => swatch(color, 14., 4.),
            }
            .border_1()
            .border_color(alpha_hsla(t.colors.text_strong, 0.2)),
        )
        .child(div().flex_1().min_w_0().ellipsis().child(name))
        .child(if value_is_hint {
            div()
                .flex_none()
                .text_size(px(t.typography.caption))
                .text_color(t.colors.text_faint)
                .child(value)
        } else {
            div()
                .flex_none()
                .font_family(t.typography.mono.clone())
                .text_size(px(t.typography.caption))
                .text_color(t.colors.text_muted)
                .child(value)
        })
        .on_click(move |_, window, cx| {
            click_pick(window, cx);
            if let Some(focus) = &then_focus {
                window.focus(focus);
            }
        })
        .on_key_down(move |event, window, cx| {
            let stroke = &event.keystroke;
            if is_key(stroke, key::ENTER) {
                key_pick(window, cx);
                state.update(cx, |s, cx| s.accept(window, cx));
                cx.stop_propagation();
            } else if is_key(stroke, key::SPACE) {
                key_pick(window, cx);
                cx.stop_propagation();
            } else if position == 0 && is_key(stroke, key::UP) {
                window.focus(&search);
                cx.stop_propagation();
            } else if let Some(target) = roving::navigate(
                event,
                Axis::Vertical,
                Some(position),
                &enabled,
                &handles,
                window,
            ) {
                // The focus moved: the row enters the scrolling area.
                if let Some(&child) = flat.get(target)
                    && child != usize::MAX
                {
                    scroll.scroll_to_item(child);
                }
                cx.stop_propagation();
            }
        })
}
