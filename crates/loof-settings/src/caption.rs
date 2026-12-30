//! The one header of the window (owner's second review of 20 Nov): three bands
//! told apart by their grounds, each with one kind of control.
//!
//! ```text
//! [⌕ Search settings   Ctrl K      ] [◎ Select] [⤢ Expand] [x]                1 · the window   `raised`
//! ◈ ‹ main_dock ▾                       Rename  Turn off  Remove  ⋯         2 · the way       `surface`
//! [All docks | This dock only]  Changes apply to all docks.               3 · the scope     the page's
//! ```
//!
//! **Band 1, the window** ([`crate::header_rules`]): the search field, as wide as the line lets it be
//! (in the full window up to half the bound of a page, then the free room that moves the window),
//! `Select` (`Select on desktop`; `Done` while it is on, its icon alone when the line runs short),
//! the size (`Expand` in the compact form, `Compact` in the full window on the page of an object of
//! the desktop), both plain buttons, then the buttons of the window. In use, the search covers the
//! whole band, in both forms. Thinner than a line of the page: a small control and its
//! margins. On `raised`, the ground furthest from the page.
//!
//! **Band 2, the way** ([`Shell::header_with_title`]): the title of the page with what goes from it
//! (on the page of an object: the Theme, `‹`, the name, `▾`, then its actions). On `surface`, one step
//! nearer the page. In the column the title and its free room move the window.
//!
//! **Band 3, the scope** (`carve::options::scope`): on the page's own ground, with the hairline that
//! ends the header. Drawn by the page of an object, under this header.
//!
//! The full window has no native title bar. What the system asks of the header (`WM_NCHITTEST`, with no
//! frame of GPUI in between) is answered from the rectangles this module publishes while the frame is
//! laid out ([`probe`], `frame::header_hit`): the buttons are the system's (`-`, `□`, `x` press through
//! the window procedure, which keeps the Snap Layouts of `□`), the controls are the client's, the rest
//! of band 1 moves the window. In the column the window is not the system's: it has no `-` (a column
//! that was minimized could not be got back), `x` closes it, the gap after the search and the
//! title move the window by the move loop of `frame`, and a grip at the start of band 1 says so.

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, canvas, div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::tokens::Tokens;
use loof_gpui_kit::tooltip::{tooltip_text, tooltip_with_shortcut};
use loof_settings_model::carve::Object;

use crate::app::Shell;
use crate::frame::{self, CAPTION_BUTTON_WIDTH, Mode, Zone};
use crate::header_rules::{Header, HeaderState, LineRoom, SEARCH_MIN_WIDTH, Search, Size};

/// The gap between the controls of the header.
const CONTROL_GAP: f32 = 8.;
/// The grip of the column: its glyph, and its room, taken from the margin at the start of
/// band 1.
const GRIP_GLYPH: f32 = 14.;
const GRIP_WIDTH: f32 = 22.;
/// The size of the glyphs of the three buttons.
const GLYPH: f32 = 18.;
/// The room above and below the title of the page.
const TITLE_PAD_Y: f32 = 6.;
/// The widest mean advance of a glyph of a short label, as a share of its size: above the lowercase
/// sans serif of the shell, semibold. The line is planned before any font is measured.
const GLYPH_BOUND: f32 = 0.62;
/// A small button of the kit: its padding on both sides, its icon and the gap after it.
const BUTTON_CHROME: f32 = 2. * 10. + 14. + 7.;

/// The height of band 1: a small control and its margins, thinner than a line of the page.
pub(crate) fn band_height(t: &Tokens) -> f32 {
    t.spacing.control_height_sm + 2. * t.spacing.sm
}

/// The widest a small button of the kit with an icon and `words` gets.
fn button_width(words: &str, t: &Tokens) -> f32 {
    words.chars().count() as f32 * t.typography.small * GLYPH_BOUND + BUTTON_CHROME
}

/// What band 1 holds besides the search, in `form`, with `size` and the buttons of the window.
pub(crate) fn line_room(t: &Tokens, form: Mode, size: Option<Size>, selecting: bool) -> LineRoom {
    let size = size.map_or(0., |size| CONTROL_GAP + button_width(size.words(), t));
    let buttons = match form {
        Mode::Compact => CAPTION_BUTTON_WIDTH,
        Mode::Full => 3. * CAPTION_BUTTON_WIDTH,
    };
    LineRoom {
        rest: t.spacing.page_padding + 2. * CONTROL_GAP + size + buttons,
        select_labelled: button_width(Header::select_words(selecting), t),
    }
}

/// A rectangle published for `WM_NCHITTEST`: put it inside the element it describes, which must be
/// `relative()`. It paints nothing and takes no event; its bounds are known once the frame is laid
/// out, which is when [`frame::publish_header_hit`] reads them.
pub(crate) fn probe(zone: Zone) -> AnyElement {
    canvas(
        move |bounds, _, _| {
            let (x, y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            frame::publish_header_hit(zone, [x, y, x + width, y + height]);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// A control of the header: it reaches GPUI, whatever the system would make of that place.
fn control(element: AnyElement, publish: bool) -> AnyElement {
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .when(publish, |slot| slot.child(probe(Zone::Control)))
        .child(element)
        .into_any_element()
}

impl Shell {
    /// Whether the header publishes its rectangles: the system asks about them in the whole window with
    /// no native bar, and the self-test reads them in both forms.
    pub(crate) fn publishes_header(&self) -> bool {
        frame::frameless()
    }

    /// The page shows an object that stands on the desktop: a Bar, a Dock, a placed module, the
    /// Popups. `Compact` has something to stand against there.
    pub(crate) fn page_is_anchored(&self) -> bool {
        // `All settings` is anchored by the page it returns to.
        let page = self
            .look
            .all
            .back()
            .unwrap_or_else(|| self.carve.selection());
        self.on_carve_page()
            && !self.carve.library
            && matches!(
                page.object(),
                Object::Instance { .. } | Object::Module { .. } | Object::Popups
            )
    }

    /// What the line of the header holds now ([`crate::header_rules`]).
    pub(crate) fn header_state(&self) -> HeaderState {
        HeaderState {
            form: self.mode,
            anchored: self.page_is_anchored(),
            selecting: self.picking.active,
            search_open: self.goto.is_some(),
        }
    }

    /// The header of the window: band 1, the controls of the window, then band 2, `title`, the title
    /// of the page, on the left edge of the window on every page.
    pub(crate) fn window_header(
        &mut self,
        t: &Tokens,
        window: &Window,
        title: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let extended = self.is_extended();
        // While the form changes (`form_motion`) the full window draws part of itself: 0 is the
        // compact form's look, 1 the full window's.
        let fullness = self.form_fullness();
        let changing = self.form_changing();
        let publish = self.publishes_header();
        let hwnd = self.frame.hwnd();
        let header_width = self.header_width();
        let state = self.header_state();
        let plan = Header::of(state);
        let labelled = crate::header_rules::select_labelled(
            header_width,
            line_room(t, state.form, plan.size, state.selecting),
        );
        let mut line = div()
            .id("window-header")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(px(band_height(t)))
            .pl(px(t.spacing.page_padding))
            .bg(t.colors.raised);
        if publish {
            line = line.child(probe(Zone::Caption));
        }
        let search = self.render_search_field(t, plan.search, cx);
        // In use, the search covers the whole band, in both forms (owner's third review of 20 Nov):
        // the tag of the page and the query read in full; `Esc` or the focus leaving it gives the
        // other controls back.
        if plan.covers_line() {
            line = line.pr(px(t.spacing.page_padding)).child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .when(publish, |slot| slot.child(probe(Zone::Control)))
                    .child(search),
            );
            return self.header_with_title(t, line.into_any_element(), title);
        }
        // The column has no title bar to take it by: a grip at the very start of the line says where
        // it moves from, and moves it. The full window is the system's.
        if !extended && !changing {
            // It stands in the margin of the line, so the search still starts where the page does.
            line = line.pl(px(t.spacing.page_padding - GRIP_WIDTH)).child(
                div()
                    .id("window-grip")
                    .group("window-grip")
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .h_full()
                    .w(px(GRIP_WIDTH))
                    .tooltip(tooltip_text("Move the window"))
                    .on_mouse_down(MouseButton::Left, move |_, _, _| frame::start_move(hwnd))
                    .child(
                        icon(Icon::Grip, px(GRIP_GLYPH))
                            .text_color(t.colors.text_muted)
                            .group_hover("window-grip", |grip| {
                                grip.text_color(t.colors.text_strong)
                            }),
                    ),
            );
        }
        line = line.child(
            div()
                .relative()
                .flex()
                // In the full window the field is half the bound of a page at most, and leaves the
                // rest of the line to move the window; in the column it takes all the room.
                .map(|slot| {
                    if changing {
                        // From the column's (all the room) to the window's (half the bound), as the
                        // free room of the line goes over to the gap that moves the window.
                        let mut slot = slot
                            .flex_basis(px(crate::layout::PAGE_MAX_WIDTH / 2. * fullness))
                            .flex_shrink();
                        slot.style().flex_grow = Some(1. - fullness);
                        slot
                    } else if extended {
                        slot.w(px(crate::layout::PAGE_MAX_WIDTH / 2.)).flex_shrink()
                    } else {
                        slot.flex_1()
                    }
                })
                .min_w(px(SEARCH_MIN_WIDTH))
                .items_center()
                .when(publish, |slot| slot.child(probe(Zone::Control)))
                .child(search),
        );
        // The free room of the line moves the window: the system's in the full window, where it
        // grows; in the column the gap after the search, where the field takes the rest.
        line = line.child(
            div()
                .id("header-room")
                .h_full()
                .min_w(px(CONTROL_GAP))
                .map(|room| {
                    if changing {
                        let mut room = room.flex_basis(px(0.)).flex_shrink();
                        room.style().flex_grow = Some(fullness);
                        room
                    } else if extended {
                        room.flex_1()
                    } else {
                        room.flex_none()
                    }
                })
                .when(!extended, |room| {
                    room.on_mouse_down(MouseButton::Left, move |_, _, _| frame::start_move(hwnd))
                }),
        );
        // No `Select` while a shared desktop is tried on: it drops and places.
        if !self.locked_by_try_on() {
            let button = self.pick_button(labelled, cx);
            let button = self.tour_marked(crate::tour::Mark::Select, control(button, publish));
            line = line.child(button);
        }
        if changing {
            // `Expand` (the column's) and `Compact` (the window's) cross-fade, each giving up its
            // room as the other takes it.
            let column = Header::of(HeaderState {
                form: Mode::Compact,
                ..state
            });
            for (size, full) in [(column.size, false), (plan.size, true)] {
                let Some(size) = size else {
                    continue;
                };
                let weight = crate::form_motion::presence(full, fullness);
                if weight <= 0. {
                    continue;
                }
                let button = self.size_button(size, cx);
                line = line.child(fading(
                    div()
                        .ml(px(CONTROL_GAP))
                        .child(control(button, publish))
                        .into_any_element(),
                    weight,
                    CONTROL_GAP + button_width(size.words(), t),
                ));
            }
        } else if let Some(size) = plan.size {
            let button = self.size_button(size, cx);
            line = line.child(div().ml(px(CONTROL_GAP)).child(control(button, publish)));
        }
        line = line.child(div().ml(px(CONTROL_GAP)).h_full().child(if extended {
            self.window_buttons(t, window, publish, fullness)
        } else {
            self.column_buttons(t, cx)
        }));
        self.header_with_title(t, line.into_any_element(), title)
    }

    /// Band 1, then band 2, the title of the page under it: both fixed, only the page scrolls. In
    /// the column the title moves the window (the page's own grip).
    fn header_with_title(&self, t: &Tokens, line: AnyElement, title: AnyElement) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(line)
            .child(
                div()
                    .id("page-title")
                    .flex()
                    .flex_none()
                    .items_center()
                    .min_w_0()
                    .overflow_hidden()
                    .px(px(t.spacing.page_padding))
                    .py(px(TITLE_PAD_Y))
                    .bg(t.colors.surface)
                    .child(div().flex().flex_1().min_w_0().items_center().child(title)),
            )
            .into_any_element()
    }

    /// The size button, its icon and its word: `Expand` in the column, `Compact` in the full window,
    /// a button of the same kind as `Select`. The page, its scope, its scroll and the unsaved changes
    /// stay.
    fn size_button(&self, size: Size, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        match size {
            Size::Expand { enabled } => Button::new("form-expand", size.words())
                .icon(Icon::Expand)
                .small()
                .disabled(!enabled)
                .on_click(move |_, cx| entity.update(cx, |shell, cx| shell.expand_form(cx)))
                .into_any_element(),
            Size::Compact => Button::new("form-compact", size.words())
                .icon(Icon::Compact)
                .small()
                .on_click(move |_, cx| entity.update(cx, |shell, cx| shell.compact_form(cx)))
                .into_any_element(),
        }
    }

    /// `-`, `□` (`❐` when maximized) and `x` of the full window. They are painted here and pressed by
    /// the system: hovered, GPUI sees the pointer move (`WM_NCMOUSEMOVE`) and lights them. While the
    /// form changes (`fullness` under 1) `-` and `□`, which the column does not have, fade and give
    /// up their room: `x` is the column's too.
    fn window_buttons(
        &self,
        t: &Tokens,
        window: &Window,
        publish: bool,
        fullness: f32,
    ) -> AnyElement {
        let maximized = window.is_maximized();
        let own = |button: gpui::Stateful<gpui::Div>| {
            if fullness < 1. {
                fading(button.into_any_element(), fullness, CAPTION_BUTTON_WIDTH)
            } else {
                button.into_any_element()
            }
        };
        div()
            .flex()
            .flex_none()
            .h_full()
            .child(own(caption_button(
                t,
                "window-minimize",
                Icon::Minus,
                "Minimize",
                None,
                false,
                publish.then_some(Zone::Minimize),
            )))
            .child(own(caption_button(
                t,
                "window-maximize",
                if maximized {
                    Icon::WindowRestore
                } else {
                    Icon::WindowMaximize
                },
                if maximized { "Restore" } else { "Maximize" },
                None,
                false,
                publish.then_some(Zone::Maximize),
            )))
            .child(caption_button(
                t,
                "window-close",
                Icon::Close,
                "Close",
                None,
                true,
                publish.then_some(Zone::Close),
            ))
            .into_any_element()
    }

    /// The compact form's one button: `x` (it closes it). No `-`: the compact form is not a window of
    /// the taskbar to come back to, and no `□`.
    fn column_buttons(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let close = {
            let entity = cx.entity();
            caption_button(t, "carve-close", Icon::Close, "Close", None, true, None)
                .cursor_pointer()
                .on_click(move |_, _, cx| entity.update(cx, |shell, cx| shell.leave_carve(cx)))
        };
        div()
            .flex()
            .flex_none()
            .h_full()
            .child(close)
            .into_any_element()
    }

    /// The search field of band 1, in both forms: its magnifier, its words and `Ctrl K` inside its
    /// outline. At rest a click (or Enter, Space, `Ctrl K`) opens the search: the field itself takes
    /// the words ([`Search::Input`]) over the whole band, the tag of the page it keeps to between the
    /// magnifier and the words, all inside the one outline, and the results hang under the band
    /// (`goto`). `Esc` or the focus leaving it closes it.
    fn render_search_field(
        &self,
        t: &Tokens,
        search: Search,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let field = div()
            .id("search-field")
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(t.spacing.md))
            .h(px(t.spacing.control_height_sm))
            .px(px(t.spacing.md))
            .border_1()
            .rounded(px(t.radii.sm))
            .bg(c.control_bg)
            .text_size(px(t.typography.label))
            .text_color(c.text_muted)
            .child(
                icon(Icon::Search, px(14.))
                    .flex_none()
                    .text_color(c.text_muted),
            );
        let input = (search == Search::Input)
            .then(|| self.goto.as_ref().map(|ui| ui.input()))
            .flatten();
        match input {
            Some(input) => {
                let tag = self.render_goto_scope(t, cx);
                let keys = cx.entity();
                // One field (owner's review of 23 Nov): one outline, one height, one focus ring
                // around the magnifier, the tag and the words, which have no frame of their own
                // (`goto`, `BareLook::borderless`). A press on its margin leaves the focus in the words.
                field
                    .border_color(c.focus_ring)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    // Tab stays in the field: its results are the only way on from it.
                    .on_action(|_: &loof_gpui_kit::focus::FocusNext, _, _| {})
                    .on_action(|_: &loof_gpui_kit::focus::FocusPrev, _, _| {})
                    .on_key_down(move |event: &KeyDownEvent, _, cx| {
                        if let Some(step) = crate::goto::step_of(event) {
                            cx.stop_propagation();
                            keys.update(cx, |shell, cx| shell.goto_step(step, cx));
                        }
                    })
                    // The tag of the page the search keeps to (`Backspace` in the empty field
                    // removes it).
                    .children(tag)
                    .child(div().flex_1().min_w_0().child(input))
                    .into_any_element()
            }
            None => {
                let field = field
                    .border_color(c.border)
                    .cursor_pointer()
                    .tab_index(0)
                    .hover(move |style| style.border_color(c.control_border_hover))
                    .on_click(cx.listener(|shell, _, window, cx| shell.open_goto(window, cx)))
                    .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                        if loof_gpui_kit::interaction::event_is_activation(event) {
                            shell.open_goto(window, cx);
                            cx.stop_propagation();
                        }
                    }));
                loof_gpui_kit::focus::focus_ring(field, t)
                    .child(div().flex_1().min_w_0().ellipsis().child("Search settings"))
                    .child(div().flex_none().child(crate::goto::kbd(t, "Ctrl K")))
                    .into_any_element()
            }
        }
    }
}

/// A part of the header that one form has and the other not, while the form changes (`form_motion`):
/// it shows at `weight` (0 to 1) and takes as much of its room (`room`, at least its width) as it
/// weighs; what it no longer has room for is cut, never squeezed.
pub(crate) fn fading(element: AnyElement, weight: f32, room: f32) -> AnyElement {
    let weight = weight.clamp(0., 1.);
    div()
        .flex()
        .flex_none()
        .h_full()
        .items_center()
        .overflow_hidden()
        .max_w(px(room * weight))
        .opacity(weight)
        .child(
            div()
                .flex()
                .flex_none()
                .h_full()
                .items_center()
                .child(element),
        )
        .into_any_element()
}

/// One of the three buttons of the window: a flat rectangle as tall as band 1, `x` turns red.
fn caption_button(
    t: &Tokens,
    id: &'static str,
    glyph: Icon,
    words: &'static str,
    shortcut: Option<&'static str>,
    close: bool,
    zone: Option<Zone>,
) -> gpui::Stateful<gpui::Div> {
    let colors = t.colors;
    let hover = if close {
        colors.danger
    } else {
        colors.control_bg_hover
    };
    let ink = colors.text;
    let ink_hover = if close {
        gpui::white()
    } else {
        colors.text_strong
    };
    let button = div()
        .id(id)
        .group(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(CAPTION_BUTTON_WIDTH))
        .h_full()
        .hover(move |style| style.bg(hover))
        .when_some(zone, |button, zone| button.child(probe(zone)))
        .child(
            icon(glyph, px(GLYPH))
                .text_color(ink)
                .group_hover(id, move |style| style.text_color(ink_hover)),
        );
    match shortcut {
        Some(shortcut) => button.tooltip(tooltip_with_shortcut(words, shortcut)),
        None => button.tooltip(tooltip_text(words)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header_rules::select_labelled;

    /// The search folded at its narrowest, `Select` with its word, `Expand` with its
    /// word and `x`: the line of the column holds them at its narrowest, without wrapping.
    #[test]
    fn the_line_of_the_column_keeps_every_word_at_its_narrowest() {
        let t = Tokens::fallback();
        for selecting in [false, true] {
            let room = line_room(
                &t,
                Mode::Compact,
                Some(Size::Expand {
                    enabled: !selecting,
                }),
                selecting,
            );
            assert!(
                select_labelled(frame::COMPACT_MIN.0, room),
                "{room:?} at {} px",
                frame::COMPACT_MIN.0
            );
        }
    }

    /// The full window at its narrowest page gives up the word of `Select` before the
    /// line wraps; with its icon alone, the line holds.
    #[test]
    fn the_narrow_full_window_keeps_select_as_its_icon_and_holds() {
        let t = Tokens::fallback();
        let room = line_room(&t, Mode::Full, Some(Size::Compact), false);
        let narrow = crate::layout::MIN_PAGE_SIZE.0;
        let icon_only = SEARCH_MIN_WIDTH + t.spacing.control_height_sm + room.rest;
        assert!(icon_only <= narrow, "{icon_only} px needed, {narrow} px");
        // A wide window has the words.
        assert!(select_labelled(crate::layout::PAGE_MAX_WIDTH, room));
    }

    /// Band 1 is thinner than the header was, and holds a small control with a margin on each side.
    #[test]
    fn band_one_is_a_small_control_and_its_margins() {
        let t = Tokens::fallback();
        assert!(band_height(&t) < t.spacing.header_height);
        assert!(band_height(&t) > t.spacing.control_height_sm);
    }
}
