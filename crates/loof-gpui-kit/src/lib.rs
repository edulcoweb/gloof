//! GPUI widget kit of gloof.
//!
//! Generic controls of GPUI Settings, with no dependency on the Settings model.
//!
//! | Need | Module |
//! | --- | --- |
//! | Token set (colors, radii, spacing, typography, shadows, cost) | [`tokens`] |
//! | Embedded SVG icons (to be registered: [`icons::KitAssets`]) | [`icons`] |
//! | Button (primary, secondary, ghost, danger, icon) | [`button`] |
//! | Switch, checkbox | [`switch`], [`checkbox`] |
//! | Choice cards (< 4 options), segmented control | [`choice_cards`], [`segmented`] |
//! | Several choices at once among short labels (checkable chips) | [`chips`] |
//! | Grid of illustrated choices (brand, surface, alignment…) | [`icon_grid`] |
//! | Choice cards with animated preview (name, description, demo on hover), playback rule | [`preview_cards`], [`playback`] |
//! | Multicolor SVG drawing rasterized at the window's scale | [`svg_image`] |
//! | Painted element rotated and scaled around its center | [`transformed`] |
//! | Slider with numeric field, numeric field | [`slider`], [`number_field`] |
//! | Dropdown list, color picker | [`select`], [`color_picker`] |
//! | Scrolling area, scrollbar of a variable-row list | [`scroll_area`], [`list_scrollbar`] |
//! | Tabs, breadcrumb, sidebar entries, cost chip, wordmark | [`tabs`], [`breadcrumb`], [`sidebar`], [`cost`], [`wordmark`] |
//! | Overflow of a row of tabs onto one line ("+3 ▾" selector) | [`overflow`] |
//! | Modal dialog, anchored popover, toast, tooltip, banner | [`dialog`], [`popover`], [`toast`], [`tooltip`], [`banner`] |
//! | One-line text field with IME, virtualized list | [`text_input`], [`virtual_list`] |
//! | Multi-line text area with IME (wrapping, scrolling, undo) | [`text_area`] |
//! | Keyboard: actions, Tab loop, arrow groups | [`focus`], [`roving`], [`interaction`] |
//! | One line of text cut with `…` where it does not fit | [`ellipsis`] |
//! | Reserved slots ("modified" dot, Reset/Undo/Inherit buttons) of a row | [`reserve`] |
//! | The window of a row (target, blocks, actions; floating or in a pane) | [`row_window`] |
//! | Kit gallery (visual acceptance test bench), openable in a running application | [`gallery`] |
//!
//! Starting an application:
//!
//! ```text
//! Application::new().with_assets(KitAssets).run(|cx| {
//!     loof_gpui_kit::presentation::register()?;     // DirectComposition provider (Windows)
//!     Tokens::fallback().install(cx);               // or Tokens::from_palette(&palette, radii)
//!     loof_gpui_kit::init(cx);                      // Tab, Enter, Escape, text field, list
//!     // window root: focus::tab_navigation(div().id("root")).relative().size_full()
//! });
//! ```
//!
//! Common conventions:
//!
//! - A widget is a `RenderOnce` builder with an identifier (`Button::new("save", "Save")`) when the
//!   business state belongs to the application (value, selection, open or not for a dialog): it
//!   receives the value and an `on_*(value, &mut Window, &mut App)` callback. Purely visual state
//!   (popup open, drag in progress, input in progress) lives in the GPUI element state
//!   (`Window::use_keyed_state`), with no `Entity` to manage on the caller's side.
//! - Five visual states (normal, hover, focus, disabled, error) computed from the tokens
//!   ([`interaction::Looks`]); `.preview(state)` freezes one of them for the gallery.
//! - Keyboard navigation through GPUI primitives, **a single infrastructure** ([`focus`]):
//!   `tab_index` (Tab order), actions for Tab, Shift+Tab, Enter and Escape (bound by [`init`]),
//!   focus handles ([`roving`]) for single-selection groups, `on_key_down` for Enter,
//!   Space, Escape and arrows in the controls ([`interaction`]). See the doc of [`focus`] for
//!   the sharing of roles.
//! - GPUI does not pass the text color on to SVGs: an icon tints itself.
//!
//! The `text_input`, `virtual_list` and `focus` modules are the prerequisites
//! the kit must meet, the rest builds on them.

pub mod app_picker;
#[cfg(test)]
mod audit;
pub mod banner;
pub mod breadcrumb;
pub mod button;
#[cfg(windows)]
pub mod capture;
pub mod checkbox;
pub mod chips;
pub mod choice_cards;
pub mod color;
pub mod color_picker;
pub mod cost;
pub mod dialog;
pub mod drag;
pub mod ellipsis;
pub mod field;
pub mod gallery;
pub mod icon_grid;
pub mod icon_modal;
pub mod icons;
pub mod interaction;
pub mod link;
pub mod list_scrollbar;
pub mod module_icon_modal;
pub mod number;
pub mod number_field;
pub mod overflow;
pub mod playback;
pub mod png;
pub mod popover;
pub mod popup;
pub mod pose;
#[cfg(windows)]
pub mod presentation;
pub mod preview_cards;
pub mod probe;
pub mod reserve;
pub mod roving;
pub mod row_window;
pub mod scroll_area;
pub mod segmented;
pub mod select;
pub mod sidebar;
pub mod slider;
pub mod svg_image;
pub mod switch;
pub mod tabs;
pub mod toast;
pub mod tokens;
pub mod tooltip;
pub mod transformed;
pub mod wordmark;

/// The GPUI the kit is compiled against, re-exported so that its consumers share
/// exactly the patched version.
pub use gpui;

pub mod focus;
pub mod text_area;
pub mod text_input;
pub mod virtual_list;

/// Initialization of the kit keyboard, once per application: the key bindings of the focus
/// ([`focus::bind_keys`]), of the text field ([`text_input::bind_keys`]), of the text area
/// ([`text_area::bind_keys`]) and of the virtualized list ([`virtual_list::bind_keys`]).
pub fn init(cx: &mut gpui::App) {
    focus::bind_keys(cx);
    text_input::bind_keys(cx);
    text_area::bind_keys(cx);
    virtual_list::bind_keys(cx);
}
