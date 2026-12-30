//! Button: primary, secondary, ghost, danger, and icon button. Enter and Space activate it
//! when it has focus; Tab reaches it in document order.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FocusHandle, FontWeight, Hsla, IntoElement, RenderOnce,
    SharedString, Svg, Window, div, prelude::*, px,
};

use crate::icons::{Icon, icon};
use crate::interaction::{ControlState, Look, Looks, event_is_activation, ring, stateful};
use crate::tokens::{
    TEXT_CONTRAST, Tokens, alpha_hsla, contrast_ratio, mix_hsla, tokens, transparent,
};
use crate::tooltip::{tooltip_text, tooltip_with_shortcut};

/// Visual family of a button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ButtonKind {
    /// Main action of the area (only one per area).
    Primary,
    #[default]
    Secondary,
    /// Frameless at rest: discreet actions (Discard, action links).
    Ghost,
    /// Destructive action; the `Error` state represents the armed gesture (confirmation).
    Danger,
}

/// Size: 34 px, 28 px compact, or that of a toolbar (the height and rounding of a
/// segment, 30 px and `radii.md`) for buttons set beside a [`crate::segmented::Segmented`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ButtonSize {
    #[default]
    Md,
    Sm,
    Toolbar,
}

/// Name of the buttons' hover group (the icons react to it).
const BUTTON_GROUP: &str = "kit-button";

/// Activation callback, called on click as on Enter/Space.
pub type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

/// The background closest to `wanted` (sliding toward `fallback`) on which `text` has 4.5:1: the
/// primary button's hover lightens the background as long as its text stays readable.
fn lighter_fill_for(text: Hsla, wanted: Hsla, fallback: Hsla) -> Hsla {
    let text = text.to_rgb();
    (0..=20)
        .map(|step| mix_hsla(fallback, step as f32 * 5., wanted))
        .find(|fill| contrast_ratio(text, fill.to_rgb()) >= TEXT_CONTRAST + 0.03)
        .unwrap_or(fallback)
}

/// Look of a button family in each of the five states (mockups: `.btn`, `.btn.primary`,
/// `.btn.ghost`, `.btn.danger`, `.btn.armed`).
/// Text, limit and focus reach the audit contrasts (`audit.rs`) whatever the Theme.
pub fn button_looks(kind: ButtonKind, t: &Tokens) -> Looks {
    let looks = raw_button_looks(kind, t);
    match kind {
        // A button with neither border nor fill (Ghost) is identified by its text.
        ButtonKind::Ghost => looks,
        _ => looks.bounded(t),
    }
    .legible(t)
    .focusable(t)
}

fn raw_button_looks(kind: ButtonKind, t: &Tokens) -> Looks {
    let c = &t.colors;
    let focus_ring = ring(c.focus_ring);
    let disabled_opacity = 0.42;
    let armed = Look {
        bg: mix_hsla(c.danger, 14., c.raised),
        border: c.danger,
        text: c.danger,
        ring: Some(ring(alpha_hsla(c.danger, 0.22))),
        opacity: 1.,
    };
    let (normal, hover, focus) = match kind {
        ButtonKind::Primary => (
            Look {
                bg: c.primary_600,
                border: c.primary_400,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
            Look {
                // Lighter than rest, but not more than the text can bear (4.5:1): hover
                // lightens the background without changing the text color.
                bg: lighter_fill_for(c.text_strong, c.primary_500, c.primary_600),
                border: c.primary_300,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.primary_600,
                border: c.primary_200,
                text: c.text_strong,
                ring: Some(focus_ring),
                opacity: 1.,
            },
        ),
        ButtonKind::Secondary => (
            Look {
                bg: c.control_bg_rest,
                border: c.control_border_rest,
                text: c.text,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.control_bg_hover,
                border: c.control_border_hover,
                text: c.text_strong,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.control_bg_rest,
                border: c.primary_600,
                text: c.text_strong,
                ring: Some(focus_ring),
                opacity: 1.,
            },
        ),
        ButtonKind::Ghost => (
            Look {
                bg: transparent(),
                border: transparent(),
                text: c.text_muted,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.raised,
                border: transparent(),
                text: c.text,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: transparent(),
                border: c.primary_600,
                text: c.text,
                ring: Some(focus_ring),
                opacity: 1.,
            },
        ),
        ButtonKind::Danger => (
            Look {
                bg: c.control_bg_rest,
                border: c.control_border_rest,
                text: c.danger,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: mix_hsla(c.danger, 10., c.control_bg_rest),
                border: mix_hsla(c.danger, 45., c.border),
                text: c.danger,
                ring: None,
                opacity: 1.,
            },
            Look {
                bg: c.control_bg_rest,
                border: c.danger,
                text: c.danger,
                ring: Some(focus_ring),
                opacity: 1.,
            },
        ),
    };
    let disabled = Look {
        opacity: disabled_opacity,
        ..normal.clone()
    };
    // In error, a non-destructive button takes the same red as the armed gesture.
    Looks {
        normal,
        hover,
        focus,
        disabled,
        error: armed,
    }
}

/// Button with a label, an icon, or both.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    icon: Option<Icon>,
    trailing_icon: Option<Icon>,
    kind: ButtonKind,
    size: ButtonSize,
    /// A height other than the size's (px), see [`Button::height`].
    height: Option<f32>,
    disabled: bool,
    error: bool,
    /// Open (the button of a panel that is displayed): selection tone (`--control-bg-selected`).
    selected: bool,
    /// Tinted at rest, still answering the pointer: a function that must stand out without being
    /// the primary action.
    tinted: bool,
    /// Lit: a secondary button that is on (Pick while it picks): same fill as at rest, border
    /// primary-400, text and glyph primary-300. Never an orchid fill: that is `Primary`'s alone.
    lit: bool,
    /// Highlighted in this color (the `info` of a button that says something differs): border and
    /// glyph in it, over a soft fill of it.
    highlight: Option<gpui::Hsla>,
    /// Elements between the label and the trailing icon (cost counters of the Changes button).
    inline: Vec<AnyElement>,
    preview: Option<ControlState>,
    tooltip: Option<SharedString>,
    /// The shortcut displayed in the tooltip.
    shortcut: Option<SharedString>,
    on_click: Option<Handler>,
    /// A focus the caller holds, to move it there (the entries of a menu, by the arrows).
    focus: Option<FocusHandle>,
    /// A handle pressed and carried, see [`Button::grab`].
    grab: bool,
    /// The key that does the same from the keyboard, see [`Button::key_hint`].
    key_hint: Option<SharedString>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: Some(label.into()),
            icon: None,
            trailing_icon: None,
            kind: ButtonKind::default(),
            size: ButtonSize::default(),
            height: None,
            disabled: false,
            error: false,
            selected: false,
            tinted: false,
            lit: false,
            highlight: None,
            inline: Vec::new(),
            preview: None,
            tooltip: None,
            shortcut: None,
            on_click: None,
            focus: None,
            grab: false,
            key_hint: None,
        }
    }

    /// The key that does the same as the button (`Esc` on `Cancel`), shown after the label as a
    /// small keycap: the tooltip's shortcut text (monospace, faint) in a thin outline. It only says
    /// the key; the caller handles it.
    pub fn key_hint(mut self, key: impl Into<SharedString>) -> Self {
        self.key_hint = Some(key.into());
        self
    }

    /// A handle the user presses and carries out of the window (`Drag to place`): the grab cursor,
    /// no tab stop, and no click; the caller listens to the press and the release around it.
    pub fn grab(mut self) -> Self {
        self.grab = true;
        self
    }

    /// Square button reduced to an icon. Give it a tooltip (`.tooltip`): it has no label.
    pub fn icon_button(id: impl Into<ElementId>, icon: Icon) -> Self {
        Self {
            label: None,
            icon: Some(icon),
            ..Self::new(id, "")
        }
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn primary(self) -> Self {
        self.kind(ButtonKind::Primary)
    }

    pub fn ghost(self) -> Self {
        self.kind(ButtonKind::Ghost)
    }

    pub fn danger(self) -> Self {
        self.kind(ButtonKind::Danger)
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub fn small(self) -> Self {
        self.size(ButtonSize::Sm)
    }

    /// The size of a toolbar: at the height of a segment.
    pub fn toolbar(self) -> Self {
        self.size(ButtonSize::Toolbar)
    }

    /// A height of its own, for a button that ends a line of taller controls (the `⋯` after
    /// Carve's faces): the size keeps its rounding and its padding, an icon button stays
    /// square.
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    /// Icon before the label.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Icon after the label (chevron of a menu, for example).
    pub fn trailing_icon(mut self, icon: Icon) -> Self {
        self.trailing_icon = Some(icon);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Armed gesture / error: red background and border.
    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    /// The button of an open panel: selection background and border, like a sidebar entry.
    pub fn tinted(mut self) -> Self {
        self.tinted = true;
        self
    }

    /// The outlined button that is on: orchid border and text on the fill of rest (`.pickbtn.on`).
    pub fn lit(mut self, lit: bool) -> Self {
        self.lit = lit;
        self
    }

    /// The button is highlighted in `color`, at rest and under the pointer: its border and its glyph
    /// in the color, a soft fill of it behind. It stays a button that acts.
    pub fn highlight(mut self, color: Option<gpui::Hsla>) -> Self {
        self.highlight = color;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Adds an element between the label and the trailing icon (a cost chip, for example).
    pub fn inline(mut self, element: impl IntoElement) -> Self {
        self.inline.push(element.into_any_element());
        self
    }

    /// Freezes the look in a state (gallery, captures) instead of following the mouse and keyboard.
    pub fn preview(mut self, state: ControlState) -> Self {
        self.preview = Some(state);
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// The keyboard shortcut, to the right of the tooltip text (`.tooltip`).
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Tracks the focus `handle`: the caller can give the button the focus.
    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus = Some(handle);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let mut looks = button_looks(self.kind, &t);
        if self.selected {
            let selected = Look {
                bg: t.colors.control_bg_selected,
                border: t.colors.control_border_selected,
                text: t.colors.text_strong,
                ring: None,
                opacity: 1.,
            };
            looks.hover = selected.clone();
            looks.normal = selected;
        }
        if self.tinted {
            looks.normal.bg = t.colors.control_bg_selected;
            looks.normal.border = t.colors.control_border_selected;
            looks.normal.text = t.colors.text_strong;
            looks.hover.bg = alpha_hsla(t.colors.primary_500, 0.28);
            looks.hover.border = t.colors.control_border_selected;
            looks.hover.text = t.colors.text_strong;
        }
        if self.lit {
            for look in [&mut looks.normal, &mut looks.hover] {
                look.border = t.colors.primary_400;
                look.text = t.colors.primary_300;
            }
        }
        if let Some(color) = self.highlight {
            for look in [&mut looks.normal, &mut looks.hover] {
                look.border = color;
                look.text = color;
                look.bg = mix_hsla(color, 16., t.colors.control_bg_rest);
            }
        }
        let style = looks.style(self.disabled, self.error, self.preview);
        let disabled = style.state == ControlState::Disabled;
        let (height, radius) = match self.size {
            ButtonSize::Md => (t.spacing.control_height, t.radii.md),
            ButtonSize::Sm => (t.spacing.control_height_sm, t.radii.control),
            ButtonSize::Toolbar => (t.spacing.toolbar_control_height(), t.radii.md),
        };
        let height = self.height.unwrap_or(height);
        let icon_only = self.label.is_none();
        let mut button = div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .h(px(height))
            .border_1()
            .rounded(px(radius))
            .text_size(px(t.typography.small))
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .font_family(t.typography.font.clone());
        button = if icon_only {
            button.w(px(height))
        } else {
            button.px(px(if self.size == ButtonSize::Md {
                12.
            } else {
                10.
            }))
        };
        let mut button = if disabled {
            button.cursor_not_allowed()
        } else if self.grab {
            button.cursor_grab()
        } else {
            button.cursor_pointer().tab_index(0)
        };
        if let Some(handle) = self.focus.as_ref().filter(|_| !disabled) {
            button = button.track_focus(handle);
        }
        button = stateful(button, &style);
        if icon_only {
            // Icon buttons are more discreet at rest (`.icon-btn`: muted text).
            button = button.when(
                style.state == ControlState::Normal && self.highlight.is_none(),
                |b| b.text_color(t.colors.text_muted),
            );
        }
        if let Some(tip) = self.tooltip.filter(|_| !disabled) {
            button = match self.shortcut {
                Some(keys) => button.tooltip(tooltip_with_shortcut(tip, keys)),
                None => button.tooltip(tooltip_text(tip)),
            };
        }
        if let Some(handler) = self.on_click.filter(|_| !disabled) {
            let on_key = handler.clone();
            button = button
                .on_click(move |event, window, cx| {
                    // GPUI also sends a keyboard click to a focused element on the key UP of
                    // Enter/Space; the key down below already activated: ignore it, else the
                    // handler runs twice per press.
                    if !event.is_keyboard() {
                        handler(window, cx);
                    }
                })
                .on_key_down(move |event, window, cx| {
                    if event_is_activation(event) {
                        on_key(window, cx);
                        cx.stop_propagation();
                    }
                });
        }
        // GPUI does not pass the text color on to SVGs: the icon carries its own, at rest
        // (muted for an icon button) and on hover (button group).
        let rest_color =
            if icon_only && style.state == ControlState::Normal && self.highlight.is_none() {
                t.colors.text_muted
            } else {
                style.base.text
            };
        let hover_color = style.hover.as_ref().map(|look| look.text);
        let tint = move |glyph: Svg| {
            let glyph = glyph.text_color(rest_color);
            match hover_color {
                Some(color) => glyph.group_hover(BUTTON_GROUP, move |s| s.text_color(color)),
                None => glyph,
            }
        };
        button
            .group(BUTTON_GROUP)
            .when_some(self.icon, |b, which| b.child(tint(icon(which, px(16.)))))
            // The label carries its own size and weight: the refinement of the focus state
            // (a colour and a ring) must not leave it at the window's default size.
            .when_some(self.label, |b, label| {
                b.child(
                    div()
                        .text_size(px(t.typography.small))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
            })
            .when_some(self.key_hint, |b, key| {
                b.child(
                    div()
                        .flex_none()
                        .px(px(t.spacing.xs))
                        .border_1()
                        .border_color(t.colors.control_border_rest)
                        .rounded(px(t.radii.sm))
                        .text_size(px(t.typography.small - 1.))
                        .font_weight(FontWeight::NORMAL)
                        .font_family(t.typography.mono.clone())
                        .text_color(t.colors.text_faint)
                        .child(key),
                )
            })
            .children(self.inline)
            .when_some(self.trailing_icon, |b, which| {
                b.child(tint(icon(which, px(14.))))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::cell::{Cell, RefCell};
    use std::time::Duration;

    use gpui::{
        Application, Bounds, FocusHandle, Focusable, TitlebarOptions, WindowBounds, WindowKind,
        WindowOptions,
    };
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SendMessageW, WM_KEYDOWN, WM_KEYUP,
    };

    struct Host {
        focus: FocusHandle,
        with_handle: bool,
        count: Rc<Cell<usize>>,
    }

    impl Focusable for Host {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let count = self.count.clone();
            let button = Button::new("b", "Go").on_click(move |_, _| count.set(count.get() + 1));
            div().size_full().child(if self.with_handle {
                button.focus_handle(self.focus.clone())
            } else {
                button
            })
        }
    }

    /// Enter and Space on a focused Button call its handler once per press: the key down
    /// activates, and GPUI's keyboard click on the key up (sent to a focused element with a click
    /// listener) is ignored. Real platform, hidden window, no `test-support`. The keys are sent as
    /// `WM_KEYDOWN` / `WM_KEYUP` to the window (`Window::dispatch_event` has a private result type).
    ///
    /// Run alone (one `Application` per process):
    /// `cargo test -p loof-gpui-kit enter_activates_a_focused_button_once -- --ignored`
    #[test]
    #[ignore = "opens a hidden GPUI window; one Application per process"]
    fn enter_activates_a_focused_button_once() {
        let results = Rc::new(RefCell::new(Vec::<(bool, &str, usize)>::new()));
        let out = results.clone();
        Application::new().run(move |cx| {
            std::mem::forget(crate::presentation::register().expect("presentation"));
            let mut windows = Vec::new();
            for with_handle in [true, false] {
                let count = Rc::new(Cell::new(0));
                let handle = cx
                    .open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                gpui::point(px(0.), px(0.)),
                                gpui::size(px(200.), px(100.)),
                            ))),
                            titlebar: Some(TitlebarOptions {
                                title: Some(format!("kit-button-{with_handle}").into()),
                                ..Default::default()
                            }),
                            focus: false,
                            show: false,
                            kind: WindowKind::PopUp,
                            is_movable: false,
                            is_resizable: false,
                            window_background: gpui::WindowBackgroundAppearance::Opaque,
                            ..Default::default()
                        },
                        |_, cx| {
                            cx.new(|cx| Host {
                                focus: cx.focus_handle().tab_stop(true),
                                with_handle,
                                count: count.clone(),
                            })
                        },
                    )
                    .unwrap();
                windows.push((handle, with_handle, count));
            }
            cx.spawn(async move |cx| {
                for (handle, with_handle, count) in windows {
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let _ = handle.update(cx, |host, window, cx| {
                        if with_handle {
                            window.focus(&host.focus);
                        } else {
                            // No handle given: the button's own tab stop takes the focus.
                            window.focus_next();
                        }
                        window.refresh();
                        let _ = cx;
                    });
                    for key in ["enter", "space"] {
                        cx.background_executor()
                            .timer(Duration::from_millis(300))
                            .await;
                        let before = count.get();
                        // The window procedure gets the very messages the keyboard sends.
                        let title =
                            windows::core::HSTRING::from(format!("kit-button-{with_handle}"));
                        let hwnd = unsafe { FindWindowW(None, &title) }.expect("window");
                        let vkey = WPARAM(if key == "enter" { 0x0D } else { 0x20 });
                        unsafe {
                            SendMessageW(hwnd, WM_KEYDOWN, Some(vkey), Some(LPARAM(1)));
                            SendMessageW(
                                hwnd,
                                WM_KEYUP,
                                Some(vkey),
                                Some(LPARAM(0xC000_0001u32 as isize)),
                            );
                        }
                        out.borrow_mut()
                            .push((with_handle, key, count.get() - before));
                    }
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let results = results.borrow();
        assert_eq!(results.len(), 4, "every press ran: {results:?}");
        for (with_handle, key, calls) in results.iter() {
            assert_eq!(*calls, 1, "{key}, focus handle: {with_handle}");
        }
    }

    #[test]
    fn each_kind_has_five_distinct_looks() {
        let t = Tokens::fallback();
        for kind in [
            ButtonKind::Primary,
            ButtonKind::Secondary,
            ButtonKind::Ghost,
            ButtonKind::Danger,
        ] {
            let looks = button_looks(kind, &t);
            assert_ne!(looks.normal, looks.hover, "{kind:?} hover");
            assert_ne!(looks.normal, looks.focus, "{kind:?} focus");
            assert!(looks.focus.ring.is_some(), "{kind:?} focus ring");
            assert!(looks.disabled.opacity < 1., "{kind:?} disabled");
            assert_eq!(looks.error.border, t.colors.danger, "{kind:?} error");
        }
    }

    #[test]
    fn primary_uses_the_orchid_ramp() {
        let t = Tokens::fallback();
        let looks = button_looks(ButtonKind::Primary, &t);
        assert_eq!(looks.normal.bg, t.colors.primary_600);
        // Hover lightens rest (primary-600) toward primary-500 without going under 4.5:1 for
        // its text: neither darker than rest, nor lighter than primary-500.
        let lightness = |color: gpui::Hsla| color.l;
        assert!(lightness(looks.hover.bg) >= lightness(t.colors.primary_600));
        assert!(lightness(looks.hover.bg) <= lightness(t.colors.primary_500));
        assert!(
            crate::tokens::contrast_ratio(t.colors.text_strong.to_rgb(), looks.hover.bg.to_rgb())
                >= crate::tokens::TEXT_CONTRAST
        );
    }

    #[test]
    fn a_toolbar_button_is_as_tall_as_a_segment() {
        let t = Tokens::fallback();
        // Segments are `control_height_sm`, in a frame with a one-line border on each side.
        assert_eq!(
            t.spacing.toolbar_control_height(),
            t.spacing.control_height_sm + 2.
        );
        assert!(t.spacing.toolbar_control_height() > t.spacing.control_height_sm);
        assert!(t.spacing.toolbar_control_height() < t.spacing.control_height);
    }

    #[test]
    fn ghost_is_borderless_until_focus() {
        let t = Tokens::fallback();
        let looks = button_looks(ButtonKind::Ghost, &t);
        assert_eq!(looks.normal.border.a, 0.);
        assert!(looks.focus.border.a > 0.);
    }
}
