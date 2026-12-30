//! Dropdown list: a trigger (field) and a menu in the window, drawn above the
//! rest (`deferred` + `anchored`), which closes on Escape, on an outside click and on choosing.
//!
//! Keyboard (trigger focused): Down, Up, Enter or Space open; in the menu, arrows and
//! Home/End move the highlight, Enter or Space choose, Escape closes without choosing
//! and gives the focus back to the trigger, Tab closes and lets the focus follow.

use crate::ellipsis::Ellipsis;
use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, ElementId, FocusHandle, IntoElement, MouseButton, Pixels, RenderOnce,
    SharedString, Window, anchored, canvas, deferred, div, prelude::*, px,
};

use crate::choice_cards::{Choice, OnSelect, selected_index};
use crate::field::field_looks;
use crate::focus::Cancel;
use crate::icons::{Icon, icon};
use crate::interaction::{ControlState, Step, key, stateful, step_index};
use crate::popup::placement;
use crate::tokens::tokens;

/// What a key does in the dropdown list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    /// Key ignored: it continues on its way (Tab, letters…).
    Pass,
    /// Key absorbed with no other effect (the menu moves or opens).
    Consumed,
    /// Closes without choosing.
    Close,
    /// Chooses the option of the given index and closes.
    Choose(usize),
}

/// State of the menu: open or not, highlighted option.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuState {
    pub open: bool,
    pub highlight: Option<usize>,
}

impl MenuState {
    /// Opens by highlighting the chosen option, or the first possible one.
    pub fn open(&mut self, selected: Option<usize>, enabled: &[bool]) {
        self.open = true;
        self.highlight = selected
            .filter(|index| enabled.get(*index).copied().unwrap_or(false))
            .or_else(|| step_index(None, enabled, Step::First));
    }

    pub fn close(&mut self) {
        self.open = false;
        self.highlight = None;
    }

    /// Applies a key. `key` follows GPUI's names (`down`, `enter`, `space`, `escape`…).
    pub fn on_key(
        &mut self,
        pressed: &str,
        selected: Option<usize>,
        enabled: &[bool],
    ) -> MenuAction {
        if !self.open {
            return match pressed {
                key::DOWN | key::UP | key::ENTER | key::SPACE => {
                    self.open(selected, enabled);
                    MenuAction::Consumed
                }
                _ => MenuAction::Pass,
            };
        }
        let step = match pressed {
            key::DOWN => Some(Step::Next),
            key::UP => Some(Step::Prev),
            key::HOME => Some(Step::First),
            key::END => Some(Step::Last),
            _ => None,
        };
        if let Some(step) = step {
            if let Some(next) = step_index(self.highlight, enabled, step) {
                self.highlight = Some(next);
            }
            return MenuAction::Consumed;
        }
        match pressed {
            key::ENTER | key::SPACE => match self.highlight {
                Some(index) => {
                    self.close();
                    MenuAction::Choose(index)
                }
                None => MenuAction::Consumed,
            },
            key::ESCAPE => {
                self.close();
                MenuAction::Close
            }
            key::TAB => {
                self.close();
                MenuAction::Pass
            }
            _ => MenuAction::Pass,
        }
    }
}

struct SelectState {
    menu: MenuState,
    focus: FocusHandle,
    trigger: Rc<Cell<Bounds<Pixels>>>,
}

#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    choices: Vec<Choice>,
    selected: Option<SharedString>,
    placeholder: SharedString,
    width: f32,
    fill: bool,
    disabled: bool,
    inherited: bool,
    editable_inherited: bool,
    error: bool,
    open: bool,
    preview: Option<ControlState>,
    on_select: Option<OnSelect>,
}

impl Select {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            choices: Vec::new(),
            selected: None,
            placeholder: "Select…".into(),
            width: 240.,
            fill: false,
            disabled: false,
            inherited: false,
            editable_inherited: false,
            error: false,
            open: false,
            preview: None,
            on_select: None,
        }
    }

    pub fn choice(mut self, choice: Choice) -> Self {
        self.choices.push(choice);
        self
    }

    pub fn choices(mut self, choices: impl IntoIterator<Item = Choice>) -> Self {
        self.choices.extend(choices);
        self
    }

    pub fn selected(mut self, id: impl Into<SharedString>) -> Self {
        self.selected = Some(id.into());
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// The select takes the whole width of its container (a single column such as Carve's)
    /// instead of [`Select::width`].
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    /// The control shows an inherited, locked value: no gesture edits it, it
    /// stays readable (value in `text-muted`, dashed border).
    pub fn inherited(mut self, inherited: bool) -> Self {
        self.inherited = inherited;
        self.disabled |= inherited;
        self
    }

    /// The control shows an inherited value and stays editable: the muted value and
    /// the dashed border of [`inherited`](Self::inherited), without the lock.
    pub fn editable_inherited(mut self, inherited: bool) -> Self {
        self.inherited = inherited;
        self.editable_inherited = inherited;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    /// Menu open at creation (gallery, captures). The open state is then the widget's own.
    pub fn initially_open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn preview(mut self, state: ControlState) -> Self {
        self.preview = Some(state);
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

// Sizes follow the design-system scale (4 px grid): the `Tokens::spacing`
// steps they equal are named in each comment. They stay constants because `option_height` and the
// menu placement need them before any layout, without a `Tokens`.
/// Gap between the trigger and the menu, in px (`spacing.xs`).
const MENU_GAP: f32 = 4.;
const MENU_MAX_HEIGHT: f32 = 264.;
/// Inner padding of the menu panel, in px (`spacing.md`).
const MENU_PADDING: f32 = 8.;
/// Horizontal padding of an option, in px (`spacing.lg`).
const OPTION_PADDING_X: f32 = 12.;
/// Gap between the label column and the check of the selected option, in px (`spacing.lg`).
const OPTION_CONTENT_GAP: f32 = 12.;
/// Side of the chevron and of the check, in px.
const ICON_SIZE: f32 = 16.;
/// What an option keeps on its right for the check of the selected one (icon and gap), in px.
const OPTION_CHECK: f32 = ICON_SIZE + OPTION_CONTENT_GAP;
/// Height of an option without description, then with a one-line description, in px.
const OPTION_HEIGHT: f32 = 32.;
const DESCRIBED_OPTION_HEIGHT: f32 = 40.;
/// Gap between two options, in px.
const OPTION_GAP: f32 = 1.;

/// Estimated height of an option, its gap included, before layout: a description wraps under the
/// label, and each extra line makes the option taller (the menu then opens above the trigger when
/// it would not fit below). `text_width` is the width left to the text, `caption` the font size of
/// the description.
pub fn option_height(choice: &Choice, text_width: f32, caption: f32) -> f32 {
    let Some(description) = &choice.description else {
        return OPTION_HEIGHT + OPTION_GAP;
    };
    // An average glyph is a little over half the font size wide.
    let per_line = (text_width / (caption * 0.56)).max(1.);
    let lines = (description.chars().count() as f32 / per_line)
        .ceil()
        .max(1.);
    DESCRIBED_OPTION_HEIGHT + (lines - 1.) * (caption * 1.4).ceil() + OPTION_GAP
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let initially_open = self.open;
        let state =
            window.use_keyed_state::<SelectState>((self.id.clone(), "state"), cx, move |_, cx| {
                SelectState {
                    menu: MenuState {
                        open: initially_open,
                        highlight: None,
                    },
                    focus: cx.focus_handle().tab_index(0).tab_stop(true),
                    trigger: Rc::new(Cell::new(Bounds::default())),
                }
            });
        let (menu, focus, trigger_bounds) = {
            let s = state.read(cx);
            (s.menu, s.focus.clone(), s.trigger.clone())
        };
        let selected = selected_index(&self.choices, self.selected.as_ref());
        let enabled: Rc<Vec<bool>> =
            Rc::new(self.choices.iter().map(|choice| !choice.disabled).collect());
        let disabled = self.disabled || self.preview == Some(ControlState::Disabled);
        let open = menu.open && !disabled;
        let focused = focus.is_focused(window);
        // When open, the trigger keeps the focus look.
        let forced = self
            .preview
            .or((open && !focused).then_some(ControlState::Focus));
        let style = field_looks(&t).inheriting_style(
            self.inherited,
            self.editable_inherited,
            self.disabled,
            self.error,
            forced,
            &t,
        );
        let current_label = selected
            .map(|index| self.choices[index].label.clone())
            .unwrap_or_else(|| self.placeholder.clone());
        let has_value = selected.is_some();
        let height = t.spacing.field_height;

        let mut trigger = div()
            .id((self.id.clone(), "trigger"))
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(t.spacing.lg))
            .w_full()
            .h(px(height))
            .px(px(t.spacing.lg))
            .border_1()
            .rounded(px(t.radii.control))
            .text_size(px(t.typography.body))
            .track_focus(&focus)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ellipsis()
                    .text_color(if has_value && !disabled {
                        style.base.text
                    } else if has_value {
                        t.colors.text_muted
                    } else {
                        t.colors.text_faint
                    })
                    .child(current_label),
            )
            .child(
                icon(
                    if open {
                        Icon::ChevronUp
                    } else {
                        Icon::ChevronDown
                    },
                    px(ICON_SIZE),
                )
                .text_color(t.colors.text_muted),
            )
            .child({
                let bounds = trigger_bounds.clone();
                canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {})
                    .absolute()
                    .size_full()
            });
        trigger = if disabled {
            trigger.cursor_not_allowed()
        } else {
            trigger.cursor_pointer()
        };
        trigger = stateful(trigger, &style);

        if !disabled {
            let toggle_state = state.clone();
            let toggle_enabled = enabled.clone();
            let toggle_focus = focus.clone();
            let key_state = state.clone();
            let key_enabled = enabled.clone();
            let key_handler = self.on_select.clone();
            let ids: Rc<Vec<SharedString>> = Rc::new(
                self.choices
                    .iter()
                    .map(|choice| choice.id.clone())
                    .collect(),
            );
            let cancel_state = state.clone();
            trigger = trigger
                // Escape closes the open menu. It is an action, so it takes precedence over a
                // `Cancel` at the window root (which closes the next layer) and over `on_key_down`:
                // an open menu is always the most recent layer. When closed, the key continues.
                .on_action(move |_: &Cancel, _, cx| {
                    let closed = cancel_state.update(cx, |s, cx| {
                        let was_open = s.menu.open;
                        if was_open {
                            s.menu.close();
                            cx.notify();
                        }
                        was_open
                    });
                    if !closed {
                        cx.propagate();
                    }
                })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.focus(&toggle_focus);
                    toggle_state.update(cx, |s, cx| {
                        if s.menu.open {
                            s.menu.close();
                        } else {
                            s.menu.open(selected, &toggle_enabled);
                        }
                        cx.notify();
                    });
                })
                .on_key_down(move |event, window, cx| {
                    let stroke = &event.keystroke;
                    if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform
                    {
                        return;
                    }
                    let action = key_state.update(
                        cx,
                        |s: &mut SelectState, cx: &mut Context<SelectState>| {
                            let action = s.menu.on_key(&stroke.key, selected, &key_enabled);
                            if action != MenuAction::Pass {
                                cx.notify();
                            }
                            action
                        },
                    );
                    match action {
                        MenuAction::Pass => {}
                        MenuAction::Consumed | MenuAction::Close => cx.stop_propagation(),
                        MenuAction::Choose(index) => {
                            if let Some(handler) = &key_handler {
                                handler(&ids[index], window, cx);
                            }
                            cx.stop_propagation();
                        }
                    }
                });
        }

        let mut root = div()
            .id(self.id.clone())
            .relative()
            .when(self.fill, |root| root.w_full())
            .when(!self.fill, |root| root.w(px(self.width)))
            .child(trigger);

        // A filling select opens a menu as wide as its trigger.
        let menu_width = if self.fill {
            f32::from(trigger_bounds.get().size.width).max(160.)
        } else {
            self.width
        };
        if open {
            let mut list = div()
                .id((self.id.clone(), "menu-scroll"))
                .flex()
                .flex_col()
                .gap(px(OPTION_GAP))
                .max_h(px(MENU_MAX_HEIGHT))
                .overflow_y_scroll();
            for (index, choice) in self.choices.iter().enumerate() {
                let is_selected = selected == Some(index);
                let highlighted = menu.highlight == Some(index);
                let choice_enabled = enabled[index];
                // `flex_none`: in the scrolling column, an option keeps the height of its content (a
                // description on two lines) instead of shrinking to its minimum and overlapping the
                // next one.
                let mut row = div()
                    .id((self.id.clone(), format!("opt-{index}")))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(OPTION_CONTENT_GAP))
                    .min_h(px(if choice.description.is_some() {
                        DESCRIBED_OPTION_HEIGHT
                    } else {
                        OPTION_HEIGHT
                    }))
                    .px(px(OPTION_PADDING_X))
                    .py(px(t.spacing.xs))
                    .border_1()
                    .rounded(px(t.radii.control))
                    .border_color(if is_selected {
                        t.colors.control_border_selected
                    } else {
                        crate::tokens::transparent()
                    })
                    .bg(if is_selected {
                        t.colors.control_bg_selected
                    } else if highlighted {
                        t.colors.control_bg_hover
                    } else {
                        crate::tokens::transparent()
                    })
                    .opacity(if choice_enabled { 1. } else { 0.42 });
                if choice_enabled {
                    let hover_state = state.clone();
                    let pick_state = state.clone();
                    let pick_focus = focus.clone();
                    let pick = self.on_select.clone();
                    let id = choice.id.clone();
                    row = row
                        .cursor_pointer()
                        .hover(|r| r.bg(t.colors.control_bg_hover))
                        .on_hover(move |hovered, _, cx| {
                            if *hovered {
                                hover_state.update(cx, |s, cx| {
                                    if s.menu.highlight != Some(index) {
                                        s.menu.highlight = Some(index);
                                        cx.notify();
                                    }
                                });
                            }
                        })
                        .on_click(move |_, window, cx| {
                            pick_state.update(cx, |s, cx| {
                                s.menu.close();
                                cx.notify();
                            });
                            window.focus(&pick_focus);
                            if let Some(handler) = &pick {
                                handler(&id, window, cx);
                            }
                        });
                } else {
                    row = row.cursor_not_allowed();
                }
                row = row
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_size(px(t.typography.body))
                                    .text_color(if is_selected {
                                        t.colors.text_strong
                                    } else {
                                        t.colors.text
                                    })
                                    .child(choice.label.clone()),
                            )
                            .when_some(choice.description.clone(), |col, text| {
                                col.child(
                                    div()
                                        .text_size(px(t.typography.caption))
                                        .text_color(t.colors.text_muted)
                                        .child(text),
                                )
                            }),
                    )
                    .when(is_selected, |r| {
                        r.child(icon(Icon::Check, px(ICON_SIZE)).text_color(t.colors.accent_text))
                    });
                list = list.child(row);
            }
            let outside_state = state.clone();
            let outside_bounds = trigger_bounds.clone();
            let panel = div()
                .id((self.id.clone(), "menu"))
                .occlude()
                .w(px(menu_width))
                .p(px(MENU_PADDING))
                .border_1()
                .border_color(t.colors.border)
                .rounded(px(t.radii.md))
                .bg(t.colors.overlay)
                .shadow(vec![t.shadows.overlay.clone()])
                .on_mouse_down_out(move |event, _, cx| {
                    // A press on the trigger is handled by the trigger (toggle).
                    if outside_bounds.get().contains(&event.position) {
                        return;
                    }
                    outside_state.update(cx, |s, cx| {
                        s.menu.close();
                        cx.notify();
                    });
                })
                .child(list);
            // Below the trigger if there is room, otherwise above.
            let text_width =
                menu_width - 2. * (MENU_PADDING + 1. + OPTION_PADDING_X + 1.) - OPTION_CHECK;
            let rows_height: f32 = self
                .choices
                .iter()
                .map(|choice| option_height(choice, text_width, t.typography.caption))
                .sum();
            let menu_height = rows_height.min(MENU_MAX_HEIGHT) + 2. * (MENU_PADDING + 1.);
            let measured = trigger_bounds.get();
            let (corner, offset) = placement(
                f32::from(window.viewport_size().height),
                f32::from(measured.origin.y),
                f32::from(measured.origin.y + measured.size.height),
                menu_height,
                height,
                MENU_GAP,
            );
            root = root.child(deferred(
                anchored()
                    .anchor(corner)
                    .offset(offset)
                    .snap_to_window_with_margin(px(t.spacing.md))
                    .child(panel),
            ));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENABLED: [bool; 4] = [true, false, true, true];

    #[test]
    fn closed_menu_opens_on_arrows_enter_and_space_only() {
        for pressed in ["down", "up", "enter", "space"] {
            let mut menu = MenuState::default();
            assert_eq!(
                menu.on_key(pressed, None, &ENABLED),
                MenuAction::Consumed,
                "{pressed}"
            );
            assert!(menu.open);
        }
        let mut menu = MenuState::default();
        assert_eq!(menu.on_key("a", None, &ENABLED), MenuAction::Pass);
        assert_eq!(menu.on_key("tab", None, &ENABLED), MenuAction::Pass);
        assert!(!menu.open);
    }

    #[test]
    fn opening_highlights_the_selection_or_the_first_enabled() {
        let mut menu = MenuState::default();
        menu.open(Some(2), &ENABLED);
        assert_eq!(menu.highlight, Some(2));
        menu.open(None, &ENABLED);
        assert_eq!(menu.highlight, Some(0));
        // A disabled selection is not highlighted.
        menu.open(Some(1), &ENABLED);
        assert_eq!(menu.highlight, Some(0));
        menu.open(None, &[false, false]);
        assert_eq!(menu.highlight, None);
    }

    #[test]
    fn arrows_skip_disabled_options_and_stop_at_the_ends() {
        let mut menu = MenuState::default();
        menu.open(Some(0), &ENABLED);
        menu.on_key("down", Some(0), &ENABLED);
        assert_eq!(menu.highlight, Some(2));
        menu.on_key("down", Some(0), &ENABLED);
        assert_eq!(menu.highlight, Some(3));
        assert_eq!(menu.on_key("down", Some(0), &ENABLED), MenuAction::Consumed);
        assert_eq!(menu.highlight, Some(3), "no wrap-around");
        menu.on_key("home", Some(0), &ENABLED);
        assert_eq!(menu.highlight, Some(0));
        menu.on_key("end", Some(0), &ENABLED);
        assert_eq!(menu.highlight, Some(3));
        menu.on_key("up", Some(0), &ENABLED);
        assert_eq!(menu.highlight, Some(2));
    }

    #[test]
    fn enter_chooses_and_closes() {
        let mut menu = MenuState::default();
        menu.open(None, &ENABLED);
        menu.on_key("down", None, &ENABLED);
        assert_eq!(menu.on_key("enter", None, &ENABLED), MenuAction::Choose(2));
        assert!(!menu.open);
        menu.open(None, &ENABLED);
        assert_eq!(menu.on_key("space", None, &ENABLED), MenuAction::Choose(0));
    }

    // The menu placement counts the lines of a description: a long one makes its option taller.
    #[test]
    fn a_long_description_makes_its_option_taller() {
        let bare = Choice::new("pop", "Pop");
        assert_eq!(option_height(&bare, 180., 10.), OPTION_HEIGHT + OPTION_GAP);
        let short = bare.clone().description("Bubble");
        assert_eq!(
            option_height(&short, 180., 10.),
            DESCRIBED_OPTION_HEIGHT + OPTION_GAP
        );
        let long = bare.description("The icon is struck by sparks and shrinks to a point.");
        let two_lines = option_height(&long, 180., 10.);
        assert_eq!(two_lines, DESCRIBED_OPTION_HEIGHT + 14. + OPTION_GAP);
        assert!(
            option_height(&long, 400., 10.) < two_lines,
            "one line when wide"
        );
    }

    #[test]
    fn escape_closes_without_choosing_and_tab_lets_focus_move() {
        let mut menu = MenuState::default();
        menu.open(None, &ENABLED);
        assert_eq!(menu.on_key("escape", None, &ENABLED), MenuAction::Close);
        assert!(!menu.open);
        menu.open(None, &ENABLED);
        assert_eq!(menu.on_key("tab", None, &ENABLED), MenuAction::Pass);
        assert!(!menu.open);
    }
}
