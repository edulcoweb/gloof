//! Scratchpad: a persistent window, moved by its bar and resized by its edges, that wears a popup
//! surface of the Theme (Flyout, Panel or Overlay) with its frame, glass and material. It follows
//! the style of the Popup connection, so the Theme preview of Settings: the surface settings are
//! judged live, without reopening a popup.
//!
//! It is also a notepad for tuning a Theme: one multi-line notes area fills the window, in
//! the text colours and the item fill of the surface it wears, with **Clear** and **Close** below.
//! The notes live in `scratchpad.txt` ([`notes`]) and come back at the next opening. "Copy the key"
//! in the Theme editor of Settings appends the key as a line while the window is open
//! ([`append`]); a closed Scratchpad ignores it.

mod notes;
#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::time::Duration;

use gpui::{
    App, Bounds, Context, Entity, FocusHandle, FontWeight, KeyBinding, KeyDownEvent, Pixels,
    SharedString, Size, Subscription, Task, Window, WindowBackgroundAppearance, WindowBounds,
    WindowControlArea, WindowHandle, WindowKind, WindowOptions, div, point, prelude::*, px, size,
};
use loof_gpui_kit::focus::{FocusNext, FocusPrev, tab_navigation};
use loof_gpui_kit::interaction::event_is_activation;
use loof_gpui_kit::text_area::{self, AreaLook, TextArea};
use loof_gpui_kit::text_input::TextInputEvent;

use crate::popup_theme::Kind;

thread_local! {
    static WINDOW: Cell<Option<WindowHandle<Scratchpad>>> = const { Cell::new(None) };
    /// Material under the window, driven outside the GPUI updates (nested Win32 loops), with the
    /// window it was made for: a material left by a closed window is never reused by the next one.
    static MATERIAL: RefCell<Option<(isize, crate::materials::Surface)>> =
        const { RefCell::new(None) };
    /// The keys of the window are bound once.
    static KEYS_BOUND: Cell<bool> = const { Cell::new(false) };
}

/// Key context of the window: Tab and Shift+Tab move the focus between the notes and the buttons.
/// Bound here and not with the kit's global keys, which the other popups of the host leave unbound.
const KEY_CONTEXT: &str = "LoofScratchpad";
/// Pause in the typing before the notes are written.
const SAVE_DELAY: Duration = Duration::from_millis(300);
/// Shown, discreetly, while the notes are empty.
const PLACEHOLDER: &str = "Write notes here. Keys you copy from the Theme editor land here.";

/// Drag handle: six dots.
const GRIP: &str =
    r#"<path d="M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01" stroke-width="3"/>"#;
/// Pin above the other windows.
const PIN: &str = r#"<path d="M12 17v5"/><path d="M9 10.8a2 2 0 0 1-1.1 1.8l-1.8.9A2 2 0 0 0 5 15.2V17h14v-1.8a2 2 0 0 0-1.1-1.8l-1.8-.9A2 2 0 0 1 15 10.8V6h1a2 2 0 0 0 0-4H8a2 2 0 0 0 0 4h1z"/>"#;

/// Size at opening and minimum size, in logical pixels.
const OPEN_SIZE: (f32, f32) = (480., 440.);
const MIN_SIZE: (f32, f32) = (280., 260.);

/// Opens the Scratchpad at the center of the primary screen, or closes it if it is open.
pub fn toggle(cx: &mut App) {
    if !close(cx) {
        open(cx);
    }
}

/// Closes the Scratchpad if it is open; returns `true` if it was. The notes are written first.
pub fn close(cx: &mut App) -> bool {
    notes::flush();
    let closed = WINDOW.get().is_some_and(|handle| {
        handle
            .update(cx, |_, window, _| window.remove_window())
            .is_ok()
    });
    if closed {
        WINDOW.set(None);
        release_material();
    }
    closed
}

/// Appends `text` to the notes as a line, if the Scratchpad is open (a key copied in Settings).
/// A closed Scratchpad ignores it: nothing opens.
pub fn append(cx: &mut App, text: &str) {
    let Some(handle) = WINDOW.get() else {
        return;
    };
    let _ = handle.update(cx, |pad, _, cx| {
        pad.notes.update(cx, |notes, cx| {
            notes.append_line(text, cx);
        });
    });
}

/// New style of the Popup connection: the Scratchpad is redrawn with it.
pub fn refresh(cx: &mut App) {
    if let Some(handle) = WINDOW.get() {
        let _ = handle.update(cx, |pad, _, cx| {
            pad.synced = None;
            cx.notify();
        });
    }
}

fn open(cx: &mut App) {
    if let Some(handle) = open_with(cx, None, true) {
        WINDOW.set(Some(handle));
    }
}

/// Opens the window: at `at` (the center of the primary screen by default), shown and focused or,
/// for the in-process tests, hidden. `None` when the system refuses the window.
fn open_with(
    cx: &mut App,
    at: Option<Bounds<Pixels>>,
    shown: bool,
) -> Option<WindowHandle<Scratchpad>> {
    if !KEYS_BOUND.replace(true) {
        text_area::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
            KeyBinding::new("shift-tab", FocusPrev, Some(KEY_CONTEXT)),
        ]);
    }
    let display = cx.primary_display().map(|display| display.bounds());
    let wanted = size(px(OPEN_SIZE.0), px(OPEN_SIZE.1));
    let bounds = at.unwrap_or_else(|| {
        display.map_or(Bounds::new(point(px(120.), px(120.)), wanted), |screen| {
            Bounds::centered_at(screen.center(), wanted)
        })
    });
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: shown,
            show: shown,
            kind: WindowKind::Normal,
            is_movable: true,
            is_resizable: true,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            window_min_size: Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))),
            ..Default::default()
        },
        |window, cx| {
            window.set_window_title("gloof Scratchpad");
            crate::native::make_plain_window(window);
            if let Some(hwnd) = crate::native::hwnd_of(window) {
                crate::native::watch_size_move(hwnd);
                // Pinned at opening, above the applications, and given the foreground (Settings,
                // which asked, has it); outside the opening: Windows answers with synchronous
                // messages.
                cx.spawn(async move |_| {
                    crate::native::set_topmost(hwnd, true);
                    if shown {
                        crate::native::bring_to_front(hwnd);
                    }
                })
                .detach();
            }
            window.on_window_should_close(cx, |_, _| {
                notes::flush();
                WINDOW.set(None);
                release_material();
                true
            });
            let area = cx.new(|cx| {
                let mut area = TextArea::new(cx)
                    .with_placeholder(PLACEHOLDER)
                    .with_max_bytes(notes::MAX_BYTES);
                if let Some(saved) = notes::load() {
                    area.set_value(&saved, cx);
                }
                area
            });
            // Typing can start at once.
            area.read(cx).focus(window);
            cx.new(|cx| {
                // Moved to another screen, the render sets the material again, whose capture then
                // follows its new screen.
                cx.observe_window_bounds(window, |_: &mut Scratchpad, _, cx| cx.notify())
                    .detach();
                let saving = cx.subscribe(&area, |pad, area, event: &TextInputEvent, cx| {
                    if *event == TextInputEvent::Changed {
                        notes::queue(area.read(cx).value().to_owned());
                        pad.save_soon(cx);
                    }
                });
                Scratchpad {
                    kind: Kind::Panel,
                    hwnd: crate::native::hwnd_of(window),
                    synced: None,
                    pinned: true,
                    notes: area,
                    clear: cx.focus_handle().tab_stop(true),
                    close: cx.focus_handle().tab_stop(true),
                    save: None,
                    _saving: saving,
                }
            })
        },
    );
    opened
        .inspect_err(|error| eprintln!("[loof-gpui-host] Scratchpad not opened ({error})"))
        .ok()
}

fn release_material() {
    MATERIAL.with(|material| match material.try_borrow_mut() {
        Ok(mut material) => *material = None,
        // The next window replaces it anyway: its owner is no longer the window.
        Err(_) => eprintln!("[loof-gpui-host] Scratchpad material busy at closing, released later"),
    });
}

/// What decides the material: displayed surface, client area, scale and screen.
#[derive(Clone, Copy, PartialEq)]
struct Synced {
    surface: crate::popup_theme::Surface,
    viewport: Size<Pixels>,
    scale: f32,
    monitor: isize,
}

struct Scratchpad {
    kind: Kind,
    hwnd: Option<isize>,
    /// Last state given to the material; `None` makes it be redone.
    synced: Option<Synced>,
    /// Pinned above the other windows.
    pinned: bool,
    /// The notes.
    notes: Entity<TextArea>,
    /// Focus stops of the two buttons, after the notes in the Tab order.
    clear: FocusHandle,
    close: FocusHandle,
    /// The pending write of the notes, replaced (so postponed) by every change.
    save: Option<Task<()>>,
    _saving: Subscription,
}

impl Scratchpad {
    /// Writes the notes once the typing pauses; every change postpones it.
    fn save_soon(&mut self, cx: &mut Context<Self>) {
        self.save = Some(cx.spawn(async move |_, _| {
            gpui::Timer::after(SAVE_DELAY).await;
            notes::flush();
        }));
    }

    /// Clear: empties the notes at once, without a question. Ctrl+Z brings them back, so the focus
    /// returns to the notes, where that key is heard.
    fn clear_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notes.update(cx, |notes, cx| {
            notes.clear(cx);
        });
        self.notes.read(cx).focus(window);
    }

    /// Close: the notes are written, the window goes.
    fn close_window(&mut self, window: &mut Window) {
        notes::flush();
        WINDOW.set(None);
        release_material();
        window.remove_window();
    }

    /// Sets the material of the surface under the window when its shape or style changes. During
    /// the render, like the Dock: the modal resize loop of Windows lets no deferred task through,
    /// the background would not follow the window.
    fn sync_material(&mut self, window: &Window, surface: crate::popup_theme::Surface) {
        let wanted = Synced {
            surface,
            viewport: window.viewport_size(),
            scale: window.scale_factor(),
            monitor: self
                .hwnd
                .map_or(0, |hwnd| crate::fullscreen::monitor_of(hwnd).0 as isize),
        };
        if self.synced == Some(wanted) {
            return;
        }
        // Gesture in progress: the last frame stretches, the exact render waits for the release.
        if crate::native::is_sizing()
            && self.synced.is_some_and(|synced| {
                synced.surface == surface
                    && synced.scale == wanted.scale
                    && synced.monitor == wanted.monitor
            })
        {
            MATERIAL.with(|slot| {
                if let Ok(mut slot) = slot.try_borrow_mut()
                    && let Some((_, material)) = slot.as_mut()
                    && let Err(error) = material.stretch(geometry(&wanted))
                {
                    eprintln!("[loof-gpui-host] cannot stretch the Scratchpad ({error})");
                }
            });
            return;
        }
        let Some(hwnd) = self.hwnd else {
            return;
        };
        let placed = MATERIAL.with(|slot| {
            let Ok(mut slot) = slot.try_borrow_mut() else {
                return false;
            };
            // A material made for another window (one closed without releasing it) is dropped:
            // reused, it would draw under a window that no longer exists, and this one would
            // show no background at all.
            let owner = hwnd;
            if slot
                .as_ref()
                .is_some_and(|(made_for, _)| *made_for != owner)
            {
                *slot = None;
            }
            if slot.is_none() {
                match crate::materials::Surface::new(hwnd) {
                    Ok(material) => *slot = Some((owner, material)),
                    Err(error) => {
                        eprintln!("[loof-gpui-host] Scratchpad material unavailable ({error})");
                        return false;
                    }
                }
            }
            let Some((_, material)) = slot.as_mut() else {
                return false;
            };
            let geometry = geometry(&wanted);
            let result = if wanted.surface.material == loof_style::Material::Off {
                material.conceal()
            } else {
                material.set(
                    wanted.surface.material,
                    wanted.surface.blur_radius,
                    wanted.surface.veil,
                    crate::popup_theme::glass_on(&wanted.surface),
                    wanted.scale,
                    geometry,
                )
            };
            match result {
                Ok(()) => {
                    let resized = self.synced.is_some_and(|synced| {
                        synced.viewport != wanted.viewport || synced.scale != wanted.scale
                    });
                    if resized {
                        material.redraw();
                    }
                    true
                }
                Err(error) => {
                    eprintln!("[loof-gpui-host] Scratchpad material not applied ({error})");
                    false
                }
            }
        });
        // A failure (capture busy) is retried at the next frame.
        self.synced = placed.then_some(wanted);
    }
}

/// Material geometry: the whole client area, at the surface's radius, in physical pixels.
fn geometry(wanted: &Synced) -> crate::material_geometry::GlassGeometry {
    let radius = wanted.surface.radius * wanted.scale;
    crate::material_geometry::GlassGeometry {
        left: 0.,
        top: 0.,
        right: (f32::from(wanted.viewport.width) * wanted.scale).round(),
        bottom: (f32::from(wanted.viewport.height) * wanted.scale).round(),
        radius_top_left: radius,
        radius_top_right: radius,
        radius_bottom_right: radius,
        radius_bottom_left: radius,
    }
}

impl Render for Scratchpad {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::popup_theme::draw_on(self.kind);
        let theme = crate::popup_theme::current();
        let surface = *theme.surface(self.kind);
        self.sync_material(window, surface);
        // During the gesture, one more frame guarantees the exact render at the release.
        if self.synced.is_none() || crate::native::is_sizing() {
            window.request_animation_frame();
        }
        let color = crate::dock_theme::color;
        let (text, muted, item, primary) = (theme.text, theme.muted, surface.item, theme.primary);
        let lerp = |a: f32, b: f32| a + (b - a) * 0.1;
        // `.popup-item:hover`: `color-mix(item 90%, text)`.
        let item_hover = color(loof_style::Rgba::new(
            lerp(item.r, text.r),
            lerp(item.g, text.g),
            lerp(item.b, text.b),
            item.a,
        ));
        let inset = if self.kind == Kind::Flyout { 6. } else { 20. };

        // The notes take what the surface already offers: its text colours and its item fill, so
        // the surface stays judgeable behind them. The Theme can change live: the look follows.
        let look = AreaLook {
            font_size: 13.,
            line_height: 20.,
            padding: 12.,
            text: color(text).into(),
            placeholder: color(muted).into(),
            caret: color(theme.strong).into(),
            selection: color(crate::dock_theme::faded(primary, 0.4)).into(),
            scrollbar: color(crate::dock_theme::faded(muted, 0.45)).into(),
        };
        self.notes.update(cx, |notes, cx| notes.set_look(look, cx));

        let choice = |kind: Kind, label: &'static str| {
            let selected = self.kind == kind;
            div()
                .id(SharedString::from(label))
                .px_2()
                .py_1()
                .rounded(px(6.))
                .text_size(px(12.))
                .when(selected, |choice| {
                    choice.bg(color(item)).font_weight(FontWeight::SEMIBOLD)
                })
                .when(!selected, |choice| {
                    choice
                        .text_color(color(muted))
                        .hover(move |style| style.bg(item_hover))
                })
                .child(label)
                .on_click(cx.listener(move |pad, _, _, cx| {
                    pad.kind = kind;
                    cx.notify();
                }))
        };
        let scale = window.scale_factor();
        let icon = |body: &str, tint: loof_style::Rgba| {
            gpui::img(crate::glyphs::system_action(body, tint, 16., scale)).size(px(16.))
        };
        let pinned = self.pinned;
        let toolbar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .pb(px(12.))
            .child(
                // Handle: shows where to grab the window to move it.
                div()
                    .id("scratchpad-grip")
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .hover(move |style| style.bg(item_hover))
                    .window_control_area(WindowControlArea::Drag)
                    .child(icon(GRIP, muted)),
            )
            .child(
                // Only the title area moves the window: the controls keep their clicks.
                div()
                    .id("scratchpad-drag")
                    .flex_1()
                    .min_w_0()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .window_control_area(WindowControlArea::Drag)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Scratchpad"),
            )
            .child(choice(Kind::Flyout, "Flyout"))
            .child(choice(Kind::Panel, "Panel"))
            .child(choice(Kind::Overlay, "Overlay"))
            .child(
                div()
                    .id("scratchpad-pin")
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .when(pinned, |pin| pin.bg(color(item)))
                    .hover(move |style| style.bg(item_hover))
                    .child(icon(PIN, if pinned { primary } else { muted }))
                    .on_click(cx.listener(|pad, _, _, cx| {
                        pad.pinned = !pad.pinned;
                        if let Some(hwnd) = pad.hwnd {
                            let pinned = pad.pinned;
                            // Outside the update: Windows answers with synchronous messages.
                            cx.spawn(async move |_, _| crate::native::set_topmost(hwnd, pinned))
                                .detach();
                        }
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("scratchpad-close")
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .hover(|style| style.bg(gpui::rgba(0xffffff1f)))
                    .child("×")
                    .on_click(cx.listener(|pad, _, window, _| pad.close_window(window))),
            );

        // A button is an item of the surface; the keyboard focus rings it with primary-400, the
        // step above rest, over the hover fill. Enter and Space activate it.
        // The border is there at rest too, transparent, so the focus moves nothing.
        let ring = color(theme.primary_hover);
        let button =
            |id: &'static str,
             label: &'static str,
             handle: &FocusHandle,
             activate: fn(&mut Scratchpad, &mut Window, &mut Context<Scratchpad>)| {
                div()
                    .id(id)
                    .track_focus(handle)
                    .px(px(10.))
                    .py(px(4.))
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .rounded(px(theme.radius))
                    .bg(color(item))
                    .hover(move |style| style.bg(item_hover))
                    .focus(move |style| style.bg(item_hover).border_color(ring))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |pad, _, window, cx| activate(pad, window, cx)))
                    .on_key_down(cx.listener(move |pad, event: &KeyDownEvent, window, cx| {
                        if event_is_activation(event) {
                            activate(pad, window, cx);
                            cx.stop_propagation();
                        }
                    }))
            };
        let clear = button("scratchpad-clear", "Clear", &self.clear, Self::clear_notes);
        let close = button(
            "scratchpad-close-button",
            "Close",
            &self.close,
            |pad, window, _| pad.close_window(window),
        );
        tab_navigation(div().size_full().key_context(KEY_CONTEXT)).child(
            crate::popup::frame(self.kind)
                .p(px(inset))
                .font_weight(FontWeight::MEDIUM)
                .child(toolbar)
                .child(
                    // The notes fill the window, on the item fill of the surface.
                    div()
                        .flex_1()
                        .min_h_0()
                        .rounded(px(theme.radius))
                        .bg(color(item))
                        .overflow_hidden()
                        .child(self.notes.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .pt(px(12.))
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(clear)
                        .child(close),
                ),
        )
    }
}
