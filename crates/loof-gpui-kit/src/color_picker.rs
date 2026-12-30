//! Color picker: a trigger (swatch and value) and a popup in the window with the
//! plane (saturation/value in HSV, chroma/lightness in OKLCH), the hue strip, the alpha
//! slider (checkerboard behind it), a field to type the code and preset swatches.
//!
//! **Alpha.** The slider goes from 0 to 100%; the color returned to the caller carries the alpha
//! (`Rgba::a`). The code field accepts `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()`
//! and `oklch()` with alpha (see [`crate::color`]); an invalid input shows a message under the
//! field and nothing is written. **Format.** [`ColorPicker::parse`] (or [`ColorPicker::format`])
//! gives the value's original notation: [`ColorPicker::on_change_text`] then receives the value
//! rewritten in that notation (`#rrggbbaa` by default); typing a code in another notation changes
//! the notation written. **Plane.** HSV by default, OKLCH (like the former Settings editor) when
//! the value is an `oklch()` or when the "OKLCH" segment is chosen.
//!
//! **Palette.** [`ColorPicker::palette`] offers named colors; an entry carrying a `reference` (a
//! Theme token, for example) calls [`ColorPicker::on_reference`] instead of writing the color, and
//! [`ColorPicker::reference`] says which one is linked (highlighted, its name replaces the value in
//! the trigger). [`ColorPicker::presets`] remains the simple form, without names.
//!
//! **Sections and color name**. A palette of about forty colors does not fit in one
//! block: an entry carries a section ([`PaletteColor::section`]: "Primary", "Plane", "Feedback"…),
//! the popup shows a row of **section titles** (one Tab stop, left and right arrows, the focus
//! follows) and the swatches of the chosen section; it opens on the section of the chosen color.
//! The **name** of the hovered swatch (or focused with the keyboard, otherwise the chosen one) is
//! displayed **right away** under the swatches, with its value: GPUI's tooltip only appears after a
//! 500 ms delay, too long to browse a palette. The swatches are browsed with arrow keys (one Tab
//! stop for the whole section). Without sections, the palette stays a flat row of swatches.
//!
//! **Theme list**. [`ColorPicker::theme_colors`] turns the popup into two columns: on the
//! left the named list of the Theme's colors (search, groups, name and value readable without
//! hover, a pinned "Custom" row), on the right the editor of the free color, at the bottom the
//! before/now, the name and the value that would be written, **OK** and **Cancel**. Choosing a
//! Theme color selects it and loads its value into the editor; touching the editor switches to
//! "Custom". The choice is returned as a reference ([`ColorChoice::Reference`]), never as a copy.
//! Nothing is final before OK: [`ColorPicker::on_preview`] receives each change (live preview),
//! [`ColorPicker::on_accept`] the choice at OK, [`ColorPicker::on_revert`] the request to restore
//! the old value (Cancel, Escape, click outside, focus gone, or OK without change). Keyboard: Tab
//! stops on the search, the list (a single stop, the checked row), the editor controls, OK and
//! Cancel; arrows, Home and End in the list; Enter means OK (except in the code field, which
//! applies its input); Escape means Cancel (in the code field, it first cancels the input).
//!
//! **Alpha of a Theme color**. In the Theme list, the alpha belongs to the color: the
//! alpha slider of a Theme color **keeps the token** and only changes its alpha ([`TokenAlpha`],
//! 100% gives the bare reference back); choosing another token keeps the current alpha; touching
//! the plane, the hue or the code writes a free color with its alpha. An alpha can be **linked** to
//! a numeric setting of the Theme ([`ColorPicker::alpha_link`]): it is shown with its origin ("18%
//! (Material border opacity)"), the slider replaces it with an alpha of its own (the link is
//! broken), and [`ColorPicker::default_alpha_link`] offers to restore it.
//!
//! **Sliders in place of the alpha**. [`ColorPicker::sliders`] adds, under the hue strip of
//! the Theme list, sliders of the caller's ([`PickerSlider`]): the veil of Acrylic and Thin is a color
//! with a `Strength` and a `Depth`, so it removes the alpha ([`ColorPicker::alpha`]) and gives those
//! two. Their values are chosen with the color and nothing of them is final before OK either:
//! [`ColorPicker::on_preview_values`] and [`ColorPicker::on_accept_values`] receive them with the
//! choice, Cancel gives back those of the opening. A [`SliderTrack::Coverage`] slider stands for the
//! alpha in the swatches (the trigger, the code, before and now).
//!
//! **Draft without the Theme list**. The editor alone given [`ColorPicker::on_preview`],
//! [`ColorPicker::on_accept`] or [`ColorPicker::on_revert`] works the same way: each gesture goes to
//! `on_preview`, **OK** and Enter to `on_accept`, **Cancel**, Escape and a click outside to
//! `on_revert`. Without them it stays the plain editor: [`ColorPicker::on_change`] at each gesture,
//! Escape and a click outside only close it.
//!
//! Keyboard: on the trigger, Enter, Space or Down open and put the focus on the plane; arrows in
//! the plane (Shift ×5 in OKLCH, ×10 in HSV), in the hue strip (1°, Shift 15°; Home and End at the
//! bounds) and in the alpha slider (1%, Shift 10%; Home = transparent, End = opaque); in the code
//! field, Enter applies and Escape cancels the input; Escape closes the popup and gives the focus
//! back to the trigger.

mod choice;
mod sliders;
mod theme_list;

use crate::ellipsis::Ellipsis;
use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Canvas, Context, Corners, Div, ElementId, Entity, FocusHandle,
    Focusable, Hsla, IntoElement, MouseButton, Pixels, RenderOnce, Rgba, ScrollHandle,
    SharedString, Subscription, Window, anchored, canvas, deferred, div, fill, linear_color_stop,
    linear_gradient, point, prelude::*, px, relative, size,
};

pub use choice::{AlphaLink, ColorChoice, TokenAlpha, alpha_summary, percent_text};
use choice::{Pick, Session};
pub use sliders::{PickerSlider, SliderTrack};

use crate::button::Button;
use crate::choice_cards::Choice;
use crate::color::{
    ColorError, ColorFormat, Hsv, Oklch, ParsedColor, alpha_key, alpha_percent, checker_cells,
    oklch_hue_color, parse_color, parse_color_input, serialize_color, serialize_oklch,
};
use crate::drag::{DragArea, OnDrag};
use crate::field::field_looks;
use crate::focus::Cancel;
use crate::icons::{Icon, icon};
use crate::interaction::{
    Axis, ControlState, ValueTone, event_is_activation, is_key, key, ring, stateful,
};
use crate::popup::placement;
use crate::roving;
use crate::segmented::{Segmented, segment_looks};
use crate::text_input::{TextInput, TextInputEvent};
use crate::tokens::{alpha_hsla, tokens};

/// Color change callback (alpha included).
pub type OnColor = Rc<dyn Fn(Rgba, &mut Window, &mut App)>;
/// Change callback, the value rewritten in the original notation.
pub type OnColorText = Rc<dyn Fn(&str, &mut Window, &mut App)>;
/// Callback for the choice of a linked palette color: the reference and the color it gives.
pub type OnReference = Rc<dyn Fn(&SharedString, Rgba, &mut Window, &mut App)>;
/// Theme list callback: the choice in progress (preview), or the choice at OK.
pub type OnChoice = Rc<dyn Fn(&ColorChoice, &mut Window, &mut App)>;
/// [`OnChoice`] with the values of the caller's sliders ([`ColorPicker::sliders`]), in their order.
pub type OnChoiceValues = Rc<dyn Fn(&ColorChoice, &[f32], &mut Window, &mut App)>;
/// Theme list callback: the choice is abandoned, the caller restores the old value.
pub type OnDismiss = Rc<dyn Fn(&mut Window, &mut App)>;

const PANEL_WIDTH: f32 = 232.;
const SQUARE_HEIGHT: f32 = 140.;
const STRIP_HEIGHT: f32 = 14.;
const READOUT_WIDTH: f32 = 38.;
const GAP: f32 = 4.;
/// Checkerboard of translucent colors: same tints as the former Settings alpha slider.
const CHECKER_LIGHT: u32 = 0xd7d9df;
const CHECKER_DARK: u32 = 0x747985;
/// The checkerboard under a translucent tile that carries a light text.
const CHECKER_DEEP_BASE: u32 = 0x2b2d33;
const CHECKER_DEEP_CELLS: u32 = 0x3e414a;

/// Height of the popup without presets or error message: border, margins, model row,
/// plane, hue, alpha, code row and the gaps between these five blocks.
const PANEL_BASE_HEIGHT: f32 =
    2. + 12. * 2. + 28. + SQUARE_HEIGHT + STRIP_HEIGHT * 2. + 36. + 10. * 4.;
const ERROR_HEIGHT: f32 = 10. + 16.;
const CHIPS_HEIGHT: f32 = 10. + 20.;
/// Under the alpha strip of the Theme list: the line that says what the alpha follows (or the button that
/// follows it again). It comes with the 10 px gap of the editor column.
const ALPHA_LINK_HEIGHT: f32 = 10. + 24.;
/// Usable width of the popup (border, margins deducted) and of a palette swatch with its gap.
const INNER_WIDTH: f32 = PANEL_WIDTH - 2. - 24.;
const CHIP: f32 = 20.;
const CHIP_GAP: f32 = 6.;
/// Height of a row of section titles, and of the line that gives the swatch's name.
const SECTION_ROW: f32 = 22.;
const NAME_HEIGHT: f32 = 16.;
/// Estimated width of a section title (for the popup height, which depends on the number of rows).
fn section_width(title: &str) -> f32 {
    title.chars().count() as f32 * 6.4 + 16.
}

/// Model of the plane and of the hue strip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorModel {
    /// HSV saturation/value square and hue.
    #[default]
    Hsv,
    /// OKLCH chroma/lightness plane and hue (the former Settings plane).
    Oklch,
}

impl ColorModel {
    fn id(self) -> &'static str {
        match self {
            Self::Hsv => "hsv",
            Self::Oklch => "oklch",
        }
    }

    fn from_id(id: &str) -> Self {
        if id == "oklch" {
            Self::Oklch
        } else {
            Self::Hsv
        }
    }
}

/// A named color offered by [`ColorPicker::palette`].
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteColor {
    pub label: SharedString,
    pub color: Rgba,
    /// What the color references (Theme token…); without it, the entry behaves like a
    /// preset.
    pub reference: Option<SharedString>,
    /// The section title where the color is filed ("Primary", "Plane"…): the popup shows one
    /// title per section and the swatches of the chosen one.
    pub section: Option<SharedString>,
    /// The full name that the Theme list gives as help and at the bottom ("Foundations · Primary ·
    /// Hover"); without it, the short name stands in.
    pub full_name: Option<SharedString>,
    /// Set on the entry that stands for no colour of its own but for what the consumer draws when
    /// nothing is chosen ([`PaletteColor::automatic`]).
    pub automatic: Option<Automatic>,
}

/// The reference the entry of [`PaletteColor::automatic`] returns in a [`choice::ColorChoice`]: the
/// caller writes its own word for it (`auto`), not a Theme reference.
pub const AUTO_REFERENCE: &str = "auto";

/// What the `Auto` entry draws and says in place of a color: its swatch is split in two
/// (the color the consumer takes from the text, and the one it takes from the accent) and its row
/// says in words what each half is for.
#[derive(Clone, Debug, PartialEq)]
pub struct Automatic {
    /// The second half of the swatch (`color` of the entry is the first).
    pub second: Rgba,
    /// The hint in place of a value: "Text, Accent for gloof drawings".
    pub hint: SharedString,
}

impl PaletteColor {
    pub fn new(label: impl Into<SharedString>, color: Rgba) -> Self {
        Self {
            label: label.into(),
            color,
            reference: None,
            section: None,
            full_name: None,
            automatic: None,
        }
    }

    /// The entry of a color that is not chosen: the consumer draws what it draws without one. It
    /// leads the list, stands for [`AUTO_REFERENCE`], and its swatch is split between `first` and
    /// `second`; `hint` says what each is, in place of a value.
    pub fn automatic(
        label: impl Into<SharedString>,
        first: Rgba,
        second: Rgba,
        hint: impl Into<SharedString>,
    ) -> Self {
        Self {
            automatic: Some(Automatic {
                second,
                hint: hint.into(),
            }),
            ..Self::new(label, first).referencing(AUTO_REFERENCE)
        }
    }

    pub fn with_full_name(mut self, name: impl Into<SharedString>) -> Self {
        self.full_name = Some(name.into());
        self
    }

    /// The short name, the trigger's: "Primary · Hover", the section title in front of the
    /// label except when it repeats it ("Primary").
    pub fn short_name(&self) -> SharedString {
        match &self.section {
            Some(section) if section != &self.label => {
                SharedString::from(format!("{section} · {}", self.label))
            }
            _ => self.label.clone(),
        }
    }

    /// The full name (see [`PaletteColor::with_full_name`]), otherwise the short name.
    pub fn full_name(&self) -> SharedString {
        self.full_name.clone().unwrap_or_else(|| self.short_name())
    }

    pub fn section(mut self, title: impl Into<SharedString>) -> Self {
        self.section = Some(title.into());
        self
    }

    pub fn referencing(mut self, reference: impl Into<SharedString>) -> Self {
        self.reference = Some(reference.into());
        self
    }
}

/// A palette section: its title and the indexes of its colors, in palette order.
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteSection {
    pub title: SharedString,
    pub entries: Vec<usize>,
}

/// Files the palette by section, in order of first appearance. Empty when no entry has
/// a section (the palette stays flat); the entries without a section of a mixed palette form the
/// last section, "Other".
pub fn palette_sections(palette: &[PaletteColor]) -> Vec<PaletteSection> {
    // The `Auto` entry is in none: the list leads with it, apart.
    let own = || palette.iter().filter(|entry| entry.automatic.is_none());
    if own().all(|entry| entry.section.is_none()) {
        return Vec::new();
    }
    let mut sections: Vec<PaletteSection> = Vec::new();
    let mut loose = Vec::new();
    for (index, entry) in palette.iter().enumerate() {
        if entry.automatic.is_some() {
            continue;
        }
        let Some(title) = &entry.section else {
            loose.push(index);
            continue;
        };
        match sections.iter_mut().find(|section| &section.title == title) {
            Some(section) => section.entries.push(index),
            None => sections.push(PaletteSection {
                title: title.clone(),
                entries: vec![index],
            }),
        }
    }
    if !loose.is_empty() {
        sections.push(PaletteSection {
            title: "Other".into(),
            entries: loose,
        });
    }
    sections
}

/// The entry is the one that the current value or the linked reference designates.
fn entry_selected(entry: &PaletteColor, reference: Option<&SharedString>, current: Rgba) -> bool {
    match (&entry.reference, reference) {
        (Some(own), Some(linked)) => own == linked,
        (Some(_), None) => false,
        (None, _) => reference.is_none() && same(entry.color, current),
    }
}

/// The number of rows of `count` swatches.
fn chip_rows(count: usize) -> usize {
    let per_row = ((INNER_WIDTH + CHIP_GAP) / (CHIP + CHIP_GAP))
        .floor()
        .max(1.) as usize;
    count.div_ceil(per_row).max(1)
}

/// The number of rows that the section titles take once wrapped.
fn section_rows(sections: &[PaletteSection]) -> usize {
    let (mut rows, mut used) = (1, 0.);
    for section in sections {
        let width = section_width(&section.title);
        if used > 0. && used + width > INNER_WIDTH {
            rows += 1;
            used = 0.;
        }
        used += width + 4.;
    }
    rows
}

/// The height of the palette block (titles, swatches of the largest section, name): constant so
/// that the popup does not jump from one section to another, and known before drawing in order to
/// place itself.
fn palette_height(palette: &[PaletteColor], sections: &[PaletteSection]) -> f32 {
    let chips = if sections.is_empty() {
        chip_rows(palette.len())
    } else {
        sections
            .iter()
            .map(|section| chip_rows(section.entries.len()))
            .max()
            .unwrap_or(1)
    };
    // The titles (if any) and the swatches, each followed by 6 px of space, then the name line.
    let titles = if sections.len() > 1 {
        section_rows(sections) as f32 * (SECTION_ROW + 4.) - 4. + 6.
    } else {
        0.
    };
    titles + chips as f32 * (CHIP + CHIP_GAP) - CHIP_GAP + 6. + NAME_HEIGHT
}

struct PickerState {
    open: bool,
    model: ColorModel,
    hsv: Hsv,
    lch: Oklch,
    /// Current color, alpha included.
    value: Rgba,
    /// Notation in which `on_change_text` writes.
    format: ColorFormat,
    /// The alpha slider is offered; otherwise the color stays opaque.
    alpha_enabled: bool,
    /// Last value given by the caller: a different value replaces the current color.
    external: Rgba,
    code: Entity<TextInput>,
    code_error: Option<ColorError>,
    trigger: FocusHandle,
    square: FocusHandle,
    hue: FocusHandle,
    alpha: FocusHandle,
    trigger_bounds: Rc<Cell<Bounds<Pixels>>>,
    square_area: DragArea,
    hue_area: DragArea,
    alpha_area: DragArea,
    /// The title of the chosen palette section; `None`: that of the chosen color.
    palette_section: Option<SharedString>,
    /// The index (in the palette) of the hovered swatch.
    palette_hover: Option<usize>,
    on_change: Option<OnColor>,
    on_change_text: Option<OnColorText>,
    /// The Theme list (see [`ColorPicker::theme_colors`]): everything that follows serves only it.
    themed: bool,
    /// The reference that the value carries, at the caller's last draw.
    reference: Option<SharedString>,
    /// The setting that the value's alpha follows, at the caller's last draw.
    link: Option<AlphaLink>,
    /// The setting that the alpha followed by default: "Link alpha" restores it.
    default_link: Option<AlphaLink>,
    /// The selection while the popup is open; `None` when closed.
    session: Option<Session>,
    search: Entity<TextInput>,
    search_query: String,
    list_scroll: ScrollHandle,
    /// The whole popup: when the focus leaves it, the choice is abandoned.
    panel_focus: FocusHandle,
    /// Put the focus on the list at the next draw (the popup has just opened).
    focus_list: bool,
    /// Put the focus on this row of the list at the next draw (Enter in the search).
    focus_row: Option<usize>,
    /// The colors of the list, at the last open draw: Enter in the search picks one.
    entries: Rc<Vec<PaletteColor>>,
    /// The notation at opening, which Cancel restores (a code typed in another one changes it).
    format_at_open: ColorFormat,
    on_preview: Option<OnChoiceValues>,
    on_accept: Option<OnChoiceValues>,
    on_revert: Option<OnDismiss>,
    /// The caller's sliders in place of the alpha, at its last draw ([`ColorPicker::sliders`]).
    sliders: Vec<PickerSlider>,
    /// Their values: the caller's while the popup is closed, the draft while it is open.
    slider_values: Vec<f32>,
    /// Their values at the opening, which Cancel restores.
    sliders_at_open: Vec<f32>,
    slider_focus: Vec<FocusHandle>,
    slider_areas: Vec<DragArea>,
    _subscriptions: Vec<Subscription>,
}

/// What an editor gesture touches: the color, or only its alpha.
#[derive(Clone, Copy)]
enum Gesture {
    Colour,
    Alpha,
}

fn same(a: Rgba, b: Rgba) -> bool {
    (a.r - b.r).abs() < 0.003
        && (a.g - b.g).abs() < 0.003
        && (a.b - b.b).abs() < 0.003
        && (a.a - b.a).abs() < 0.003
}

impl PickerState {
    /// The value written: in the current notation, the OKLCH chroma brought back to the gamut.
    fn text(&self) -> String {
        match self.format {
            ColorFormat::Oklch => serialize_oklch(self.lch.gamut_mapped(), self.value.a),
            format => serialize_color(self.value, format),
        }
    }

    /// Brings the code field back in line with the current color.
    fn sync_code(&mut self, cx: &mut Context<Self>) {
        let text = self.text();
        self.code_error = None;
        self.code.update(cx, |input, cx| {
            input.set_value(&text, cx);
            input.set_invalid(false, cx);
        });
    }

    /// A color gesture (plane, hue, code, swatch): in the Theme list, the selection becomes free.
    fn emit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.emit_gesture(Gesture::Colour, window, cx);
    }

    fn emit_gesture(&mut self, gesture: Gesture, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_code(cx);
        let value = self.value;
        if let Some(handler) = self.on_change.clone() {
            handler(value, window, cx);
        }
        if let Some(handler) = self.on_change_text.clone() {
            handler(&self.text(), window, cx);
        }
        // A gesture in the Theme list editor, and the caller shows the result live: the
        // plane, the hue and the code make the selection free; the alpha keeps the token.
        if let Some(session) = self.session.as_mut() {
            match gesture {
                Gesture::Colour => session.pick_custom(),
                Gesture::Alpha => session.touch_alpha(),
            }
        }
        if self.session.is_some() {
            self.preview(window, cx);
        }
        cx.notify();
    }

    fn set_hsv(&mut self, hsv: Hsv, window: &mut Window, cx: &mut Context<Self>) {
        let alpha = self.value.a;
        let rgb = Rgba {
            a: alpha,
            ..hsv.to_rgba()
        };
        self.hsv = hsv;
        self.lch = Oklch::from_rgba_keeping_hue(rgb, self.lch);
        self.value = rgb;
        self.emit(window, cx);
    }

    fn set_oklch(&mut self, lch: Oklch, window: &mut Window, cx: &mut Context<Self>) {
        let lch = lch.gamut_mapped();
        let rgb = Rgba {
            a: self.value.a,
            ..lch.to_rgba()
        };
        self.lch = lch;
        self.hsv = Hsv::from_rgba_keeping_hue(rgb, self.hsv);
        self.value = rgb;
        self.emit(window, cx);
    }

    fn set_alpha(&mut self, alpha: f32, window: &mut Window, cx: &mut Context<Self>) {
        if !self.alpha_enabled {
            return;
        }
        self.value.a = alpha.clamp(0., 1.);
        self.emit_gesture(Gesture::Alpha, window, cx);
    }

    /// A slider of the caller's moves: the color and its selection stay what they are, the values go
    /// to the caller live.
    fn set_slider(
        &mut self,
        index: usize,
        value: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slider) = self.sliders.get(index) else {
            return;
        };
        let value = slider.snap(value);
        let Some(current) = self.slider_values.get_mut(index) else {
            return;
        };
        if (*current - value).abs() < f32::EPSILON {
            return;
        }
        *current = value;
        if self.session.is_some() {
            self.preview(window, cx);
        }
        cx.notify();
    }

    /// The handles of the caller's sliders, made as they come.
    fn sync_sliders(&mut self, sliders: &[PickerSlider], cx: &mut Context<Self>) {
        while self.slider_focus.len() < sliders.len() {
            self.slider_focus
                .push(cx.focus_handle().tab_index(0).tab_stop(true));
            self.slider_areas.push(DragArea::new());
        }
        let drafting = self.themed && self.open;
        if !drafting || self.slider_values.len() != sliders.len() {
            self.slider_values = sliders
                .iter()
                .map(|slider| slider.snap(slider.value))
                .collect();
        }
        self.sliders = sliders.to_vec();
    }

    /// Takes a whole color (alpha included) with no notation of its own: preset.
    fn load(&mut self, color: Rgba, oklch: Option<Oklch>) {
        let color = if self.alpha_enabled {
            color
        } else {
            Rgba { a: 1., ..color }
        };
        self.hsv = Hsv::from_rgba_keeping_hue(color, self.hsv);
        self.lch = oklch.unwrap_or_else(|| Oklch::from_rgba_keeping_hue(color, self.lch));
        self.value = color;
    }

    fn set_color(&mut self, color: Rgba, window: &mut Window, cx: &mut Context<Self>) {
        self.load(color, None);
        self.emit(window, cx);
    }

    /// Takes a parsed input: its notation becomes the one written.
    fn set_parsed(&mut self, parsed: ParsedColor, window: &mut Window, cx: &mut Context<Self>) {
        self.format = parsed.format;
        if parsed.format == ColorFormat::Oklch {
            self.model = ColorModel::Oklch;
        }
        self.load(parsed.color, parsed.oklch);
        self.emit(window, cx);
    }

    fn commit_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.code.read(cx).value().to_owned();
        if text == self.text() {
            return;
        }
        match parse_color_input(&text) {
            Ok(parsed) => self.set_parsed(parsed, window, cx),
            Err(error) => {
                self.code_error = Some(error);
                self.code
                    .update(cx, |input, cx| input.set_invalid(true, cx));
                cx.notify();
            }
        }
    }

    fn on_code_event(
        &mut self,
        event: TextInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextInputEvent::Changed => {
                let text = self.code.read(cx).value().to_owned();
                self.code_error = parse_color_input(&text).err();
                let invalid = self.code_error.is_some();
                self.code
                    .update(cx, |input, cx| input.set_invalid(invalid, cx));
                cx.notify();
            }
            TextInputEvent::Submitted => self.commit_code(window, cx),
            TextInputEvent::Cancelled => {
                // Escape first cancels the input in progress, then closes (Cancel in the Theme
                // list).
                if self.code.read(cx).value() != self.text() {
                    self.sync_code(cx);
                    cx.notify();
                } else if self.themed || self.session.is_some() {
                    self.cancel(true, window, cx);
                } else {
                    self.close(cx);
                    window.focus(&self.trigger);
                }
            }
        }
    }

    /// Opens the editor alone with a draft: the color of the opening is what Cancel gives
    /// back, each gesture is shown live through `on_preview`.
    fn open_draft(&mut self, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.session = Some(Session::open(None, self.value));
        self.format_at_open = self.format;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.palette_section = None;
        self.palette_hover = None;
        self.sync_code(cx);
        cx.notify();
    }
}

#[derive(IntoElement)]
pub struct ColorPicker {
    id: ElementId,
    value: Rgba,
    format: Option<ColorFormat>,
    oklch: Option<Oklch>,
    model: Option<ColorModel>,
    alpha: bool,
    demo_code: Option<String>,
    presets: Vec<Rgba>,
    palette: Vec<PaletteColor>,
    reference: Option<SharedString>,
    alpha_link: Option<AlphaLink>,
    default_alpha_link: Option<AlphaLink>,
    width: f32,
    label: Option<SharedString>,
    disabled: bool,
    inherited: bool,
    editable_inherited: bool,
    tone: ValueTone,
    error: bool,
    open: bool,
    preview: Option<ControlState>,
    on_change: Option<OnColor>,
    on_change_text: Option<OnColorText>,
    on_reference: Option<OnReference>,
    themed: bool,
    sliders: Vec<PickerSlider>,
    on_preview: Option<OnChoiceValues>,
    on_accept: Option<OnChoiceValues>,
    on_revert: Option<OnDismiss>,
    /// The trigger is a filled tile of this height ([`ColorPicker::chip`]).
    chip: Option<f32>,
    /// A sample of text on the tile ([`ColorPicker::chip_text`], [`ColorPicker::chip_ink`]).
    chip_face: Option<ChipFace>,
    /// The rounding of the tile ([`ColorPicker::chip_radius`]).
    chip_radius: f32,
}

/// The sample of text a tile shows.
#[derive(Clone)]
enum ChipFace {
    /// The tile is the color, the text is `color` on it: a plane under a text.
    Over { text: SharedString, color: Rgba },
    /// The tile is `fill`, the text is the color: a text on a plane.
    Ink { fill: Rgba, text: SharedString },
}

impl ColorPicker {
    pub fn new(id: impl Into<ElementId>, value: Rgba) -> Self {
        Self {
            id: id.into(),
            value,
            format: None,
            oklch: None,
            model: None,
            alpha: true,
            demo_code: None,
            presets: Vec::new(),
            palette: Vec::new(),
            reference: None,
            alpha_link: None,
            default_alpha_link: None,
            width: 150.,
            label: None,
            disabled: false,
            inherited: false,
            editable_inherited: false,
            tone: ValueTone::Normal,
            error: false,
            open: false,
            preview: None,
            on_change: None,
            on_change_text: None,
            on_reference: None,
            themed: false,
            sliders: Vec::new(),
            on_preview: None,
            on_accept: None,
            on_revert: None,
            chip: None,
            chip_face: None,
            chip_radius: 0.,
        }
    }

    /// The trigger is a tile filled with the color, `height` pixels high and as wide as its parent,
    /// with no value and no chevron: a step of a palette or a plane. Its tooltip and its
    /// rounding are the caller's; the popup is the same.
    pub fn chip(mut self, height: f32) -> Self {
        self.chip = Some(height);
        self
    }

    /// The rounding of a tile ([`ColorPicker::chip`]): half its height draws a dot.
    pub fn chip_radius(mut self, radius: f32) -> Self {
        self.chip_radius = radius;
        self
    }

    /// A tile ([`ColorPicker::chip`]) that shows `text` in `color` on the color: a plane, with the
    /// text that sits on it.
    pub fn chip_text(mut self, text: impl Into<SharedString>, color: Rgba) -> Self {
        self.chip_face = Some(ChipFace::Over {
            text: text.into(),
            color,
        });
        self
    }

    /// A tile ([`ColorPicker::chip`]) filled with `fill` that shows `text` in the color: a text, on
    /// the plane it sits on.
    pub fn chip_ink(mut self, fill: Rgba, text: impl Into<SharedString>) -> Self {
        self.chip_face = Some(ChipFace::Ink {
            fill,
            text: text.into(),
        });
        self
    }

    /// A picker for a written value (`#b853ca80`, `rgb(…)`, `oklch(…)`): the color, the
    /// original notation (that of [`ColorPicker::on_change_text`]) and, for OKLCH, the exact
    /// triplet read. `Err` when the value is not a readable color (to be shown as plain text).
    pub fn parse(id: impl Into<ElementId>, text: &str) -> Result<Self, ColorError> {
        let parsed = parse_color(text)?;
        let mut picker = Self::new(id, parsed.color).format(parsed.format);
        picker.oklch = parsed.oklch;
        Ok(picker)
    }

    /// Notation in which [`ColorPicker::on_change_text`] writes (`#rrggbbaa` without this call).
    pub fn format(mut self, format: ColorFormat) -> Self {
        self.format = Some(format);
        self
    }

    /// Model of the plane at opening (HSV, or OKLCH when the value is an `oklch()`).
    pub fn model(mut self, model: ColorModel) -> Self {
        self.model = Some(model);
        self
    }

    /// Offers (by default) or removes the alpha slider: without it, the color stays opaque (a
    /// palette generator, a color that carries no transparency).
    pub fn alpha(mut self, enabled: bool) -> Self {
        self.alpha = enabled;
        self
    }

    /// Text of the code field at creation, validated like an input: shows the error message
    /// of an invalid input in the gallery and the captures, never in the product.
    pub fn demo_code(mut self, text: impl Into<String>) -> Self {
        self.demo_code = Some(text.into());
        self
    }

    /// Swatches offered in the popup (palette colors, for example).
    pub fn presets(mut self, presets: impl IntoIterator<Item = Rgba>) -> Self {
        self.presets.extend(presets);
        self
    }

    /// Named colors offered in the popup, some of which may be references (Theme tokens):
    /// see [`PaletteColor`] and [`ColorPicker::on_reference`].
    pub fn palette(mut self, palette: impl IntoIterator<Item = PaletteColor>) -> Self {
        self.palette.extend(palette);
        self
    }

    /// The popup becomes the Theme list (see the module documentation): `colors` are the Theme
    /// colors offered, each with its reference ([`PaletteColor::referencing`]) and its section. The
    /// trigger shows the short name and the value of the Theme color that
    /// [`ColorPicker::reference`] designates, otherwise "Custom" and the value. The callbacks
    /// [`ColorPicker::on_preview`], [`ColorPicker::on_accept`] and [`ColorPicker::on_revert`]
    /// replace [`ColorPicker::on_change`], [`ColorPicker::on_change_text`] and
    /// [`ColorPicker::on_reference`], which this mode does not call.
    pub fn theme_colors(mut self, colors: impl IntoIterator<Item = PaletteColor>) -> Self {
        self.palette.extend(colors);
        self.themed = true;
        self
    }

    /// Theme list: the choice changes (a Theme color chosen, a gesture in the editor). Called
    /// at each step of a drag, to show the result live before OK.
    pub fn on_preview(
        self,
        handler: impl Fn(&ColorChoice, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_preview_values(move |choice, _, window, cx| handler(choice, window, cx))
    }

    /// [`ColorPicker::on_preview`] with the values of the sliders ([`ColorPicker::sliders`]), in
    /// their order: a slider that moves is a change of the choice too.
    pub fn on_preview_values(
        mut self,
        handler: impl Fn(&ColorChoice, &[f32], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_preview = Some(Rc::new(handler));
        self
    }

    /// Theme list: OK, with the choice to write. Not called when the choice is that of the opening
    /// (it is then [`ColorPicker::on_revert`], which leaves nothing of the preview).
    pub fn on_accept(
        self,
        handler: impl Fn(&ColorChoice, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_accept_values(move |choice, _, window, cx| handler(choice, window, cx))
    }

    /// [`ColorPicker::on_accept`] with the values of the sliders, in their order. Not called when the
    /// color and the values are those of the opening.
    pub fn on_accept_values(
        mut self,
        handler: impl Fn(&ColorChoice, &[f32], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_accept = Some(Rc::new(handler));
        self
    }

    /// Theme list: sliders of the caller's under the hue strip, each with its label and its value
    /// (the `Strength` and the `Depth` of the veil, in place of its alpha, which the caller
    /// removes with [`ColorPicker::alpha`]). Their values come back with the choice
    /// ([`ColorPicker::on_preview_values`], [`ColorPicker::on_accept_values`]). The popup without the
    /// Theme list draws none.
    pub fn sliders(mut self, sliders: impl IntoIterator<Item = PickerSlider>) -> Self {
        self.sliders.extend(sliders);
        self
    }

    /// Theme list: the choice is abandoned (Cancel, Escape, click outside, focus gone) or changed
    /// nothing; the caller restores exactly the old value, reference or literal.
    pub fn on_revert(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_revert = Some(Rc::new(handler));
        self
    }

    /// The currently linked reference (a `reference` of the palette): the entry is highlighted and
    /// its name replaces the value in the trigger.
    pub fn reference(mut self, reference: Option<SharedString>) -> Self {
        self.reference = reference;
        self
    }

    /// Theme list: the numeric setting that the value's alpha follows (the value's alpha is its
    /// value). It is shown with its origin, and the alpha slider breaks it.
    pub fn alpha_link(mut self, link: Option<AlphaLink>) -> Self {
        self.alpha_link = link;
        self
    }

    /// Theme list: the setting that the alpha followed by default. As long as the alpha of a Theme
    /// color is its own, "Link alpha" puts it back on that setting.
    pub fn default_alpha_link(mut self, link: Option<AlphaLink>) -> Self {
        self.default_alpha_link = link;
        self
    }

    /// The editor's alpha, when it is not that of the given value: that of a Theme color
    /// (the token's tint, at the alpha that the row applies to it).
    pub fn with_alpha(mut self, alpha: f32) -> Self {
        self.value.a = alpha.clamp(0., 1.);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// What the closed field says in place of the name of the Theme colour and the value: the
    /// colour in words (`Raised at 23%`), for a field too narrow for both.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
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

    /// The tone of the written value (see [`ValueTone`]).
    pub fn tone(mut self, tone: ValueTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    /// Popup open at creation (gallery, captures).
    pub fn initially_open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn preview(mut self, state: ControlState) -> Self {
        self.preview = Some(state);
        self
    }

    /// Color change, alpha included (`Rgba::a`). Called at each step of a drag.
    pub fn on_change(mut self, handler: impl Fn(Rgba, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }

    /// Color change, the value rewritten in the original notation ([`ColorPicker::parse`]
    /// or [`ColorPicker::format`]): `#rrggbb`, or `#rrggbbaa` if translucent; `rgb(r, g, b)` or
    /// `rgba(r, g, b, a)`; `oklch(L% C H)` or `oklch(L% C H / a)`.
    pub fn on_change_text(
        mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change_text = Some(Rc::new(handler));
        self
    }

    /// Choice of a palette entry that carries a reference: the picker then does not write the
    /// color, it hands over to the caller (who writes `{ theme: "--token" }`, for example).
    pub fn on_reference(
        mut self,
        handler: impl Fn(&SharedString, Rgba, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_reference = Some(Rc::new(handler));
        self
    }
}

fn gradient_stop(color: Rgba, alpha: f32, at: f32) -> gpui::LinearColorStop {
    linear_color_stop(Hsla::from(Rgba { a: alpha, ..color }), at)
}

const WHITE: Rgba = Rgba {
    r: 1.,
    g: 1.,
    b: 1.,
    a: 1.,
};
const BLACK: Rgba = Rgba {
    r: 0.,
    g: 0.,
    b: 0.,
    a: 1.,
};

/// The dark cells of the checkerboard, drawn on a full-size absolute area. The cells that
/// touch a corner take the corner's radius so as not to stick out of the rounded shape.
fn checker_layer(cell: f32, radius: f32) -> Canvas<()> {
    checker_layer_in(cell, radius, CHECKER_DARK)
}

/// [`checker_layer`] with cells of `color`.
fn checker_layer_in(cell: f32, radius: f32, color: u32) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let dark = Hsla::from(crate::tokens::hex(color));
            for (x, y, w, h) in checker_cells(width, height, cell) {
                let reach = radius.min(w).min(h);
                let (left, top) = (x <= 0.01, y <= 0.01);
                let (right, bottom) = (x + w >= width - 0.01, y + h >= height - 0.01);
                let corners = Corners {
                    top_left: px(if left && top { reach } else { 0. }),
                    top_right: px(if right && top { reach } else { 0. }),
                    bottom_left: px(if left && bottom { reach } else { 0. }),
                    bottom_right: px(if right && bottom { reach } else { 0. }),
                };
                let cell_bounds = Bounds {
                    origin: bounds.origin + point(px(x), px(y)),
                    size: size(px(w), px(h)),
                };
                window.paint_quad(fill(cell_bounds, dark).corner_radii(corners));
            }
        },
    )
    .absolute()
    .size_full()
}

/// A color swatch: the checkerboard behind a translucent color, a solid color otherwise.
/// To be completed by the caller (identifier, click, border): the container is positioned.
pub fn swatch(color: Rgba, size: f32, radius: f32) -> Div {
    let base = div()
        .relative()
        .flex_none()
        .size(px(size))
        .rounded(px(radius));
    if color.a >= 0.999 {
        return base.bg(Hsla::from(color));
    }
    base.bg(Hsla::from(crate::tokens::hex(CHECKER_LIGHT)))
        .child(checker_layer(
            (size / 4.).max(3.).floor(),
            (radius - 1.).max(0.),
        ))
        .child(
            div()
                .absolute()
                .size_full()
                .rounded(px((radius - 1.).max(0.)))
                .bg(Hsla::from(color)),
        )
}

/// The swatch of the `Auto` entry: two halves, left and right, side by side.
pub fn split_swatch(first: Rgba, second: Rgba, size: f32, radius: f32) -> Div {
    div()
        .relative()
        .flex_none()
        .flex()
        .size(px(size))
        .rounded(px(radius))
        .overflow_hidden()
        .child(div().flex_1().h_full().bg(Hsla::from(first)))
        .child(div().flex_1().h_full().bg(Hsla::from(second)))
}

impl RenderOnce for ColorPicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        // The editor alone with a draft: its gestures are previewed, OK and Cancel end them.
        let drafts = !self.themed
            && (self.on_preview.is_some() || self.on_accept.is_some() || self.on_revert.is_some());
        let initial = self.open;
        let initial_value = self.value;
        let initial_format = self.format.unwrap_or_default();
        let initial_oklch = self.oklch;
        let demo_code = self.demo_code.clone();
        let initial_alpha = self.alpha;
        let initial_themed = self.themed;
        let initial_reference = self.reference.clone();
        let initial_link = self.alpha_link.clone();
        let initial_sliders: Vec<f32> = self
            .sliders
            .iter()
            .map(|slider| slider.snap(slider.value))
            .collect();
        let initial_model = self
            .model
            .unwrap_or(if initial_format == ColorFormat::Oklch {
                ColorModel::Oklch
            } else {
                ColorModel::Hsv
            });
        let state = window.use_keyed_state::<PickerState>(
            (self.id.clone(), "state"),
            cx,
            move |window, cx| {
                let hsv = Hsv::from_rgba(initial_value);
                let lch = initial_oklch.unwrap_or_else(|| Oklch::from_rgba(initial_value));
                let text = match initial_format {
                    ColorFormat::Oklch => serialize_oklch(lch.gamut_mapped(), initial_value.a),
                    format => serialize_color(initial_value, format),
                };
                let code_text = demo_code.unwrap_or_else(|| text.clone());
                let code_error = parse_color_input(&code_text).err();
                let code = cx.new(|cx| {
                    let mut input = TextInput::new(cx).with_value(&code_text);
                    // An invalid demo text: error border from the first draw.
                    if code_error.is_some() {
                        input.set_invalid(true, cx);
                    }
                    input
                });
                let code_focus = code.read(cx).focus_handle(cx);
                let weak = cx.weak_entity();
                let blur = window.on_focus_out(&code_focus, cx, move |_, window, cx| {
                    weak.update(cx, |state, cx| state.commit_code(window, cx))
                        .ok();
                });
                let events = cx.subscribe_in(
                    &code,
                    window,
                    |state: &mut PickerState,
                     _,
                     event: &TextInputEvent,
                     window: &mut Window,
                     cx: &mut Context<PickerState>| {
                        state.on_code_event(*event, window, cx);
                    },
                );
                // The Theme list: the search field, and the popup's focus exit (Tab past
                // Cancel, a click on another control) which abandons the choice.
                let search = cx
                    .new(|cx| TextInput::new(cx).with_placeholder(theme_list::SEARCH_PLACEHOLDER));
                let search_events = cx.subscribe_in(
                    &search,
                    window,
                    |state: &mut PickerState,
                     _,
                     event: &TextInputEvent,
                     window: &mut Window,
                     cx: &mut Context<PickerState>| {
                        state.on_search_event(*event, window, cx);
                    },
                );
                let panel_focus = cx.focus_handle();
                let weak_panel = cx.weak_entity();
                let leave = window.on_focus_out(&panel_focus, cx, move |_, window, cx| {
                    weak_panel
                        .update(cx, |state, cx| state.cancel(false, window, cx))
                        .ok();
                });
                PickerState {
                    open: initial,
                    model: initial_model,
                    hsv,
                    lch,
                    value: initial_value,
                    format: initial_format,
                    alpha_enabled: initial_alpha,
                    external: initial_value,
                    code,
                    code_error,
                    trigger: cx.focus_handle().tab_index(0).tab_stop(true),
                    square: cx.focus_handle().tab_index(0).tab_stop(true),
                    hue: cx.focus_handle().tab_index(0).tab_stop(true),
                    alpha: cx.focus_handle().tab_index(0).tab_stop(true),
                    trigger_bounds: Rc::new(Cell::new(Bounds::default())),
                    square_area: DragArea::new(),
                    hue_area: DragArea::new(),
                    alpha_area: DragArea::new(),
                    palette_section: None,
                    palette_hover: None,
                    on_change: None,
                    on_change_text: None,
                    themed: initial_themed,
                    reference: initial_reference.clone(),
                    link: initial_link.clone(),
                    default_link: None,
                    session: (initial && initial_themed).then(|| {
                        Session::open_with(
                            initial_reference.clone(),
                            initial_value,
                            initial_link.clone(),
                        )
                    }),
                    search,
                    search_query: String::new(),
                    list_scroll: ScrollHandle::new(),
                    panel_focus,
                    focus_list: initial && initial_themed,
                    focus_row: None,
                    entries: Rc::new(Vec::new()),
                    format_at_open: initial_format,
                    on_preview: None,
                    on_accept: None,
                    on_revert: None,
                    sliders: Vec::new(),
                    slider_values: initial_sliders.clone(),
                    sliders_at_open: initial_sliders,
                    slider_focus: Vec::new(),
                    slider_areas: Vec::new(),
                    _subscriptions: vec![blur, events, search_events, leave],
                }
            },
        );
        // Synchronizes with the caller: a new value from it replaces the current color; as long as
        // it gives back the same one (or the echo of what we just wrote, rounded), the choice in
        // progress (and its hue) is kept, whether it follows it (controlled component) or not.
        let (given, given_oklch, given_format) = (self.value, self.oklch, self.format);
        let snapshot = state.update(cx, |s, cx| {
            s.on_change = self.on_change.clone();
            s.on_change_text = self.on_change_text.clone();
            s.alpha_enabled = self.alpha;
            s.themed = self.themed;
            s.reference = self.reference.clone();
            s.link = self.alpha_link.clone();
            s.default_link = self.default_alpha_link.clone();
            s.on_preview = self.on_preview.clone();
            s.on_accept = self.on_accept.clone();
            s.on_revert = self.on_revert.clone();
            s.sync_sliders(&self.sliders, cx);
            if !s.open {
                s.palette_section = None;
                s.palette_hover = None;
                s.session = None;
            }
            // When open, the Theme list (or the editor's draft) keeps its choice: what the caller
            // shows live is only the echo of it, which must not be reread.
            let drafting = s.open && (s.themed || s.session.is_some());
            if drafting {
                s.entries = Rc::new(self.palette.clone());
            }
            if !drafting && !same(s.external, given) {
                s.external = given;
                if !same(s.value, given) {
                    if let Some(format) = given_format {
                        s.format = format;
                    }
                    s.load(given, given_oklch);
                    s.sync_code(cx);
                }
            }
            (
                s.open,
                s.model,
                s.hsv,
                s.lch,
                s.value,
                s.format,
                s.code_error,
                s.trigger.clone(),
                s.square.clone(),
                s.hue.clone(),
                s.alpha.clone(),
                s.code.clone(),
                s.trigger_bounds.clone(),
                s.square_area.clone(),
                s.hue_area.clone(),
                s.alpha_area.clone(),
                s.text(),
                s.palette_section.clone(),
                s.palette_hover,
            )
        });
        let (
            open,
            model,
            hsv,
            lch,
            current,
            _format,
            code_error,
            trigger_focus,
            square_focus,
            hue_focus,
            alpha_focus,
            code,
            trigger_bounds,
            square_area,
            hue_area,
            alpha_area,
            shown,
            chosen_section,
            palette_hover,
        ) = snapshot;
        // The Theme list: the selection and the handles the popup needs.
        let themed_view = self.themed.then(|| {
            state.update(cx, |s, _| theme_list::Snapshot {
                session: s.session.clone(),
                search: s.search.clone(),
                query: s.search_query.clone(),
                scroll: s.list_scroll.clone(),
                panel_focus: s.panel_focus.clone(),
                focus_list: std::mem::take(&mut s.focus_list),
                focus_row: s.focus_row.take(),
                square_focus: s.square.clone(),
            })
        });
        // The reference that the trigger names: that of the draft when the popup is open, otherwise
        // that of the value.
        let shown_reference: Option<SharedString> =
            match themed_view.as_ref().and_then(|view| view.session.as_ref()) {
                Some(session) => match session.now() {
                    Pick::Theme(reference) => Some(reference.clone()),
                    Pick::Custom => None,
                },
                None => self.reference.clone(),
            };
        // What the trigger says about the alpha of a Theme color: "82%", or "18% (Material border
        // opacity)" when it is linked; nothing for an opaque color (its value says it then).
        let theme_link: Option<AlphaLink> =
            match themed_view.as_ref().and_then(|view| view.session.as_ref()) {
                Some(session) => session.link().cloned(),
                None => self.alpha_link.clone(),
            };
        let trigger_alpha = shown_reference
            .as_ref()
            .and_then(|_| alpha_summary(current.a, theme_link.as_ref()));
        // The caller's sliders, and the color the swatches show: at its coverage when a slider
        // stands for the alpha.
        let (slider_values, sliders_at_open, slider_focus, slider_areas) = if self.themed {
            state.update(cx, |s, _| {
                (
                    s.slider_values.clone(),
                    s.sliders_at_open.clone(),
                    s.slider_focus.clone(),
                    s.slider_areas.clone(),
                )
            })
        } else {
            Default::default()
        };
        let own_sliders: &[PickerSlider] = if self.themed { &self.sliders } else { &[] };
        let coverage = sliders::coverage(own_sliders, &slider_values);
        let shown_swatch = sliders::tinted(current, coverage);
        let disabled = self.disabled || self.preview == Some(ControlState::Disabled);
        let open = open && !disabled;
        let focused = trigger_focus.is_focused(window);
        let forced = self
            .preview
            .or((open && !focused && !square_focus.is_focused(window))
                .then_some(ControlState::Focus));
        let style = field_looks(&t).inheriting_style(
            self.inherited,
            self.editable_inherited,
            self.disabled,
            self.error,
            forced,
            &t,
        );
        let opaque = Rgba { a: 1., ..current };
        let (value_color, value_weight) = self.tone.resolve(style.base.text, style.dashed, &t);
        let height = t.spacing.field_height;
        let linked = self
            .reference
            .as_ref()
            .and_then(|reference| {
                self.palette
                    .iter()
                    .find(|entry| entry.reference.as_ref() == Some(reference))
            })
            .map(|entry| entry.label.clone());

        let mut trigger = div()
            .id((self.id.clone(), "trigger"))
            .relative()
            .flex()
            .items_center()
            .gap(px(9.))
            .w_full()
            .h(px(height))
            .px(px(8.))
            .border_1()
            .rounded(px(t.radii.control))
            .track_focus(&trigger_focus)
            .child(
                match shown_reference.as_ref().and_then(|reference| {
                    self.palette
                        .iter()
                        .find(|entry| entry.reference.as_ref() == Some(reference))
                        .and_then(|entry| Some((entry.color, entry.automatic.as_ref()?.second)))
                }) {
                    // `Auto` has two colors, not the one the editor holds.
                    Some((first, second)) => split_swatch(first, second, 20., 5.),
                    None => swatch(shown_swatch, 20., 5.),
                }
                .border_1()
                .border_color(alpha_hsla(t.colors.text_strong, 0.25)),
            )
            .child(if let Some(label) = self.label.clone() {
                div()
                    .flex_1()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.small))
                    .font_weight(value_weight)
                    .text_color(value_color)
                    .child(label)
            } else if self.themed {
                theme_list::trigger_text(
                    &self.palette,
                    shown_reference.as_ref(),
                    current,
                    &shown,
                    trigger_alpha.as_deref(),
                    value_color,
                    &t,
                )
                .font_weight(value_weight)
            } else {
                match linked {
                    Some(label) => div()
                        .flex_1()
                        .min_w_0()
                        .ellipsis()
                        .text_size(px(t.typography.small))
                        .font_weight(value_weight)
                        .text_color(value_color)
                        .child(label),
                    None => div()
                        .flex_1()
                        .min_w_0()
                        .ellipsis()
                        .font_family(t.typography.mono.clone())
                        .text_size(px(t.typography.small))
                        .font_weight(value_weight)
                        .text_color(value_color)
                        .child(SharedString::from(shown.clone())),
                }
            })
            .child(
                icon(
                    if open {
                        Icon::ChevronUp
                    } else {
                        Icon::ChevronDown
                    },
                    px(14.),
                )
                .text_color(t.colors.text_muted),
            )
            .child({
                let bounds = trigger_bounds.clone();
                canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {})
                    .absolute()
                    .size_full()
            });
        if let Some(chip) = self.chip {
            // A tile: the color alone, a ring when it has the focus or its popup is open.
            let ring_color = t.colors.focus_ring;
            let (fill, sample) = match self.chip_face.clone() {
                None => (shown_swatch, None),
                Some(ChipFace::Over { text, color }) => (shown_swatch, Some((text, color))),
                Some(ChipFace::Ink { fill, text }) => (fill, Some((text, shown_swatch))),
            };
            // A translucent fill shows the checkerboard under it, as a swatch does: what is behind
            // it on the desktop decides the rest (Daylight's planes).
            let translucent = fill.a < 0.999;
            let radius = self.chip_radius;
            // A light text on the tile reads on a dark checkerboard, a dark one on the usual light one.
            let light_text = sample
                .as_ref()
                .is_some_and(|(_, color)| Hsla::from(*color).l > 0.6);
            let (checker_base, checker_cells_color) = if light_text {
                (CHECKER_DEEP_BASE, CHECKER_DEEP_CELLS)
            } else {
                (CHECKER_LIGHT, CHECKER_DARK)
            };
            trigger = div()
                .id((self.id.clone(), "trigger"))
                .relative()
                .w_full()
                .h(px(chip))
                .rounded(px(radius))
                .track_focus(&trigger_focus)
                .when(!translucent, |tile| tile.bg(fill))
                .when(translucent, |tile| {
                    tile.bg(Hsla::from(crate::tokens::hex(checker_base)))
                        .child(checker_layer_in(6., radius, checker_cells_color))
                        .child(
                            div()
                                .absolute()
                                .size_full()
                                .rounded(px(radius))
                                .bg(Hsla::from(fill)),
                        )
                })
                .children(sample.map(|(text, color)| {
                    div()
                        .absolute()
                        .left(px(7.))
                        .bottom(px(3.))
                        .text_size(px(t.typography.body))
                        .text_color(color)
                        .child(text)
                }))
                .when(focused || open, |tile| {
                    tile.shadow(vec![crate::interaction::ring(ring_color)])
                })
                .hover(|tile| tile.opacity(0.88))
                .child({
                    let bounds = trigger_bounds.clone();
                    canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {})
                        .absolute()
                        .size_full()
                });
        }
        trigger = if disabled {
            trigger.cursor_not_allowed()
        } else {
            trigger.cursor_pointer()
        };
        if self.chip.is_none() {
            trigger = stateful(trigger, &style);
        }
        if !disabled {
            let click_state = state.clone();
            let click_trigger = trigger_focus.clone();
            let key_state = state.clone();
            let key_square = square_focus.clone();
            let themed = self.themed;
            trigger = trigger
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.focus(&click_trigger);
                    click_state.update(cx, |s, cx| {
                        // The Theme list: reopening the same row closes it, which is Cancel.
                        if (themed || drafts) && s.open {
                            s.cancel(true, window, cx);
                        } else if themed {
                            s.open_themed(cx);
                        } else if drafts {
                            s.open_draft(cx);
                        } else {
                            s.open = !s.open;
                            cx.notify();
                        }
                    });
                })
                .on_key_down(move |event, window, cx| {
                    let stroke = &event.keystroke;
                    if event_is_activation(event) || is_key(stroke, key::DOWN) {
                        key_state.update(cx, |s, cx| {
                            if themed {
                                s.open_themed(cx);
                            } else if drafts {
                                s.open_draft(cx);
                            } else {
                                s.open = true;
                                cx.notify();
                            }
                        });
                        if !themed {
                            window.focus(&key_square);
                        }
                        cx.stop_propagation();
                    }
                });
        }

        // The layout probe of the tests reads the trigger's rectangle, to aim a click at it.
        if crate::probe::is_on() {
            let probe_id = self.id.clone();
            trigger = trigger.child(
                gpui::canvas(
                    move |area, _, _| crate::probe::record(format!("color {probe_id:?}"), area),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        }

        let mut root = div()
            .id(self.id.clone())
            .relative()
            .when_some(self.chip, |root, _| root.w_full())
            .when(self.chip.is_none(), |root| root.w(px(self.width)))
            .child(trigger);

        if open {
            // ── Plane: saturation/value square (HSV) or chroma/lightness (OKLCH) ──────────────
            let (sx, sy) = match model {
                ColorModel::Hsv => hsv.square_position(),
                ColorModel::Oklch => lch.plane_position(),
            };
            let square_drag: OnDrag = {
                let state = state.clone();
                Rc::new(move |x, y, window, cx| {
                    state.update(cx, |s, cx| match s.model {
                        ColorModel::Hsv => {
                            let next = s.hsv.with_square_position(x, y);
                            s.set_hsv(next, window, cx);
                        }
                        ColorModel::Oklch => {
                            let next = s.lch.with_plane_position(x, y);
                            s.set_oklch(next, window, cx);
                        }
                    });
                })
            };
            let square_press = square_drag.clone();
            let square_key_state = state.clone();
            let square_area_press = square_area.clone();
            let square_focus_press = square_focus.clone();
            let plane_background =
                match model {
                    ColorModel::Hsv => {
                        div()
                            .absolute()
                            .size_full()
                            .rounded(px(5.))
                            .bg(Hsla::from(hsv.hue_color()))
                            .child(div().absolute().size_full().rounded(px(5.)).bg(
                                linear_gradient(
                                    90.,
                                    gradient_stop(WHITE, 1., 0.),
                                    gradient_stop(WHITE, 0., 1.),
                                ),
                            ))
                            .child(div().absolute().size_full().rounded(px(5.)).bg(
                                linear_gradient(
                                    180.,
                                    gradient_stop(BLACK, 0., 0.),
                                    gradient_stop(BLACK, 1., 1.),
                                ),
                            ))
                    }
                    // The former Settings background: from gray to the hue along the chroma, white
                    // at the top and black at the bottom (an approximation: the swatch, for its
                    // part, is exact).
                    ColorModel::Oklch => div()
                        .absolute()
                        .size_full()
                        .rounded(px(5.))
                        .bg(linear_gradient(
                            90.,
                            gradient_stop(Oklch::new(0.65, 0., lch.h).to_rgba(), 1., 0.),
                            gradient_stop(Oklch::new(0.65, 0.4, lch.h).to_rgba(), 1., 1.),
                        ))
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .w_full()
                                .h(relative(0.44))
                                .rounded_t(px(5.))
                                .bg(linear_gradient(
                                    180.,
                                    gradient_stop(WHITE, 0.88, 0.),
                                    gradient_stop(WHITE, 0., 1.),
                                )),
                        )
                        .child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .w_full()
                                .h(relative(0.56))
                                .rounded_b(px(5.))
                                .bg(linear_gradient(
                                    180.,
                                    gradient_stop(BLACK, 0., 0.),
                                    gradient_stop(BLACK, 0.88, 1.),
                                )),
                        ),
                };
            let square = div()
                .id((self.id.clone(), "square"))
                .relative()
                .w_full()
                .h(px(SQUARE_HEIGHT))
                .rounded(px(6.))
                .track_focus(&square_focus)
                .cursor_crosshair()
                .border_1()
                .border_color(t.colors.border_subtle)
                .focus(|s| s.border_color(t.colors.primary_400))
                .child(plane_background)
                .child(square_area.tracker(square_drag))
                .child(
                    div()
                        .absolute()
                        .left(relative(sx))
                        .top(relative(sy))
                        .ml(px(-6.))
                        .mt(px(-6.))
                        .size(px(12.))
                        .rounded_full()
                        .border_2()
                        .border_color(t.colors.text_strong)
                        .bg(Hsla::from(opaque))
                        .shadow(vec![gpui::BoxShadow {
                            color: gpui::black().opacity(0.6),
                            offset: gpui::point(px(0.), px(1.)),
                            blur_radius: px(3.),
                            spread_radius: px(0.),
                        }]),
                )
                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    window.focus(&square_focus_press);
                    square_area_press.press(event.position, &square_press, window, cx);
                })
                .on_key_down(move |event, window, cx| {
                    let stroke = &event.keystroke;
                    if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform
                    {
                        return;
                    }
                    let consumed = square_key_state.update(cx, |s, cx| {
                        let big = stroke.modifiers.shift;
                        match s.model {
                            ColorModel::Hsv => match s.hsv.square_key(&stroke.key, big) {
                                Some(next) => {
                                    s.set_hsv(next, window, cx);
                                    true
                                }
                                None => false,
                            },
                            ColorModel::Oklch => match s.lch.plane_key(&stroke.key, big) {
                                Some(next) => {
                                    s.set_oklch(next, window, cx);
                                    true
                                }
                                None => false,
                            },
                        }
                    });
                    if consumed {
                        cx.stop_propagation();
                    }
                });

            // ── Hue strip ─────────────────────────────────────────────────────────────────
            let hue_drag: OnDrag = {
                let state = state.clone();
                Rc::new(move |x, _y, window, cx| {
                    state.update(cx, |s, cx| match s.model {
                        ColorModel::Hsv => {
                            let next = Hsv::new(x * 359.999, s.hsv.s, s.hsv.v);
                            s.set_hsv(next, window, cx);
                        }
                        ColorModel::Oklch => {
                            let next = Oklch::new(s.lch.l, s.lch.c, x * 359.999);
                            s.set_oklch(next, window, cx);
                        }
                    });
                })
            };
            let hue_press = hue_drag.clone();
            let hue_key_state = state.clone();
            let hue_area_press = hue_area.clone();
            let hue_focus_press = hue_focus.clone();
            let (hue_degrees, hue_thumb) = match model {
                ColorModel::Hsv => (hsv.h, hsv.hue_color()),
                ColorModel::Oklch => (lch.h, oklch_hue_color(lch.h)),
            };
            let mut strip = div().absolute().size_full().flex().rounded(px(7.));
            let stops: Vec<Rgba> = (0..=6)
                .map(|step| {
                    let degrees = step as f32 * 60.;
                    match model {
                        ColorModel::Hsv => Hsv::new(degrees, 1., 1.).to_rgba(),
                        ColorModel::Oklch => oklch_hue_color(degrees),
                    }
                })
                .collect();
            for pair in stops.windows(2) {
                strip = strip.child(div().flex_1().h_full().bg(linear_gradient(
                    90.,
                    gradient_stop(pair[0], 1., 0.),
                    gradient_stop(pair[1], 1., 1.),
                )));
            }
            let hue = div()
                .id((self.id.clone(), "hue"))
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(STRIP_HEIGHT))
                .rounded(px(7.))
                .track_focus(&hue_focus)
                .cursor_pointer()
                .child(strip)
                .child(hue_area.tracker(hue_drag))
                .child(
                    div()
                        .absolute()
                        .left(relative(hue_degrees / 360.))
                        .top(px(-2.))
                        .ml(px(-3.))
                        .w(px(6.))
                        .h(px(STRIP_HEIGHT + 4.))
                        .rounded(px(3.))
                        .border_2()
                        .border_color(t.colors.text_strong)
                        .bg(Hsla::from(hue_thumb)),
                )
                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    window.focus(&hue_focus_press);
                    hue_area_press.press(event.position, &hue_press, window, cx);
                })
                .on_key_down(move |event, window, cx| {
                    let stroke = &event.keystroke;
                    if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform
                    {
                        return;
                    }
                    let consumed = hue_key_state.update(cx, |s, cx| {
                        let big = stroke.modifiers.shift;
                        match s.model {
                            ColorModel::Hsv => match s.hsv.hue_key(&stroke.key, big) {
                                Some(next) => {
                                    s.set_hsv(next, window, cx);
                                    true
                                }
                                None => false,
                            },
                            ColorModel::Oklch => match s.lch.hue_key(&stroke.key, big) {
                                Some(next) => {
                                    s.set_oklch(next, window, cx);
                                    true
                                }
                                None => false,
                            },
                        }
                    });
                    if consumed {
                        cx.stop_propagation();
                    }
                });

            // ── Alpha slider, checkerboard behind ─────────────────────────────────────────
            let alpha_drag: OnDrag = {
                let state = state.clone();
                Rc::new(move |x, _y, window, cx| {
                    state.update(cx, |s, cx| {
                        let percent = (x * 100.).round() / 100.;
                        s.set_alpha(percent, window, cx);
                    });
                })
            };
            let alpha_press = alpha_drag.clone();
            let alpha_key_state = state.clone();
            let alpha_area_press = alpha_area.clone();
            let alpha_focus_press = alpha_focus.clone();
            let alpha = div()
                .id((self.id.clone(), "alpha"))
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(STRIP_HEIGHT))
                .rounded(px(7.))
                .bg(Hsla::from(crate::tokens::hex(CHECKER_LIGHT)))
                .track_focus(&alpha_focus)
                .cursor_pointer()
                .child(checker_layer(7., 7.))
                .child(
                    div()
                        .absolute()
                        .size_full()
                        .rounded(px(7.))
                        .bg(linear_gradient(
                            90.,
                            gradient_stop(opaque, 0., 0.),
                            gradient_stop(opaque, 1., 1.),
                        )),
                )
                .child(alpha_area.tracker(alpha_drag))
                .child(
                    div()
                        .absolute()
                        .left(relative(current.a))
                        .top(px(-2.))
                        .ml(px(-3.))
                        .w(px(6.))
                        .h(px(STRIP_HEIGHT + 4.))
                        .rounded(px(3.))
                        .border_2()
                        .border_color(t.colors.text_strong)
                        .bg(Hsla::from(Rgba { a: 1., ..opaque })),
                )
                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    window.focus(&alpha_focus_press);
                    alpha_area_press.press(event.position, &alpha_press, window, cx);
                })
                .on_key_down(move |event, window, cx| {
                    let stroke = &event.keystroke;
                    if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform
                    {
                        return;
                    }
                    let consumed = alpha_key_state.update(cx, |s, cx| {
                        match alpha_key(s.value.a, &stroke.key, stroke.modifiers.shift) {
                            Some(next) => {
                                s.set_alpha(next, window, cx);
                                true
                            }
                            None => false,
                        }
                    });
                    if consumed {
                        cx.stop_propagation();
                    }
                });

            let readout = |text: String| {
                div()
                    .flex_none()
                    .w(px(READOUT_WIDTH))
                    .text_right()
                    .font_family(t.typography.mono.clone())
                    .text_size(px(t.typography.caption))
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(text))
            };
            let strip_row = |bar: gpui::Stateful<Div>, text: String| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(bar)
                    .child(readout(text))
            };

            // ── Plane model ───────────────────────────────────────────────────────────────
            let model_state = state.clone();
            let model_row = Segmented::new((self.id.clone(), "model"))
                .fill()
                .choices([
                    Choice::new(ColorModel::Hsv.id(), "HSV"),
                    Choice::new(ColorModel::Oklch.id(), "OKLCH"),
                ])
                .selected(model.id())
                .on_select(move |choice, _, cx| {
                    let next = ColorModel::from_id(choice);
                    model_state.update(cx, |s, cx| {
                        s.model = next;
                        cx.notify();
                    });
                });

            // ── Code field and color swatch ───────────────────────────────────────────────
            let code_row = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    swatch(shown_swatch, 30., 6.)
                        .border_1()
                        .border_color(alpha_hsla(t.colors.text_strong, 0.25)),
                )
                .child(div().flex_1().min_w_0().child(code));
            let error_line = code_error.map(|error| {
                div()
                    .text_size(px(t.typography.caption))
                    .text_color(t.colors.danger)
                    .child(SharedString::from(error.message()))
            });

            // ── Preset swatches and palette ───────────────────────────────────────────────
            let chip = |index: String, color: Rgba, selected: bool| {
                swatch(color, 20., 5.)
                    .border_1()
                    .border_color(if selected {
                        t.colors.accent_text
                    } else {
                        alpha_hsla(t.colors.text_strong, 0.2)
                    })
                    .when(selected, |s| {
                        s.shadow(vec![crate::interaction::ring(t.colors.focus_ring)])
                    })
                    .id((self.id.clone(), index))
                    .cursor_pointer()
                    .hover(|s| s.border_color(t.colors.text_strong))
            };
            let presets = (!self.presets.is_empty() && !self.themed).then(|| {
                let mut row = div().flex().flex_wrap().gap(px(6.));
                for (index, color) in self.presets.iter().copied().enumerate() {
                    let state = state.clone();
                    row = row.child(
                        chip(format!("preset-{index}"), color, same(color, current)).on_click(
                            move |_, window, cx| {
                                state.update(cx, |s, cx| s.set_color(color, window, cx));
                            },
                        ),
                    );
                }
                row
            });
            let sections = palette_sections(&self.palette);
            let palette_height_px = palette_height(&self.palette, &sections);
            let palette = (!self.palette.is_empty() && !self.themed).then(|| {
                palette_block(
                    PaletteView {
                        id: &self.id,
                        palette: &self.palette,
                        sections: &sections,
                        reference: self.reference.as_ref(),
                        on_reference: self.on_reference.clone(),
                        current,
                        state: state.clone(),
                        chosen: chosen_section.clone(),
                        hovered: palette_hover,
                    },
                    &t,
                    window,
                    cx,
                )
            });

            // ── Under the alpha slider of a Theme color: its origin, the effective result ──
            let picking_theme = matches!(
                themed_view
                    .as_ref()
                    .and_then(|view| view.session.as_ref())
                    .map(Session::now),
                Some(Pick::Theme(_))
            );
            let caption = || {
                div()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.caption))
                    .text_color(t.colors.text_muted)
            };
            let link_row: Option<AnyElement> = if !(self.themed && self.alpha) {
                None
            } else if let Some(link) = &theme_link {
                Some(
                    caption()
                        .h(px(ALPHA_LINK_HEIGHT - 10.))
                        .flex()
                        .items_center()
                        .child(SharedString::from(format!("Linked to {}", link.label)))
                        .into_any_element(),
                )
            } else if picking_theme && let Some(default) = &self.default_alpha_link {
                let relink_state = state.clone();
                Some(
                    div()
                        .h(px(ALPHA_LINK_HEIGHT - 10.))
                        .flex()
                        .items_center()
                        .child(
                            Button::new((self.id.clone(), "alpha-relink"), "Link alpha")
                                .ghost()
                                .small()
                                .icon(Icon::Link)
                                .tooltip(format!("Use the value of {}", default.label))
                                .on_click(move |window, cx| {
                                    relink_state.update(cx, |s, cx| s.relink(window, cx));
                                }),
                        )
                        .into_any_element(),
                )
            } else {
                None
            };
            // ── The caller's sliders, in place of the alpha ─────────────────────────
            let slider_rows: Vec<Div> = own_sliders
                .iter()
                .enumerate()
                .filter_map(|(index, slider)| {
                    Some(slider_row(
                        SliderView {
                            id: &self.id,
                            index,
                            slider,
                            value: *slider_values.get(index)?,
                            color: opaque,
                            focus: slider_focus.get(index)?.clone(),
                            area: slider_areas.get(index)?.clone(),
                            state: state.clone(),
                        },
                        &t,
                    ))
                })
                .collect();
            let notes_height = if link_row.is_some() {
                ALPHA_LINK_HEIGHT
            } else {
                0.
            } + slider_rows.len() as f32 * (SLIDER_HEIGHT + 10.);

            // ── The editor: model, plane, hue, alpha, code ────────────────────────────────
            let has_error = error_line.is_some();
            let editor = div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(model_row)
                .child(square)
                .child(strip_row(hue, format!("{}°", hue_degrees.round() as i32)))
                .children(
                    self.alpha
                        .then(|| strip_row(alpha, format!("{}%", alpha_percent(current.a)))),
                )
                .children(slider_rows)
                .children(link_row)
                .child(code_row)
                .children(error_line);

            // ── The Theme list: two columns, OK and Cancel ────────────────────────────────
            if let Some(view) = themed_view {
                root = root.child(theme_list::popup(
                    theme_list::Popup {
                        id: &self.id,
                        palette: &self.palette,
                        state: state.clone(),
                        snapshot: view,
                        current,
                        shown: shown.clone(),
                        reference: self.reference.clone(),
                        editor,
                        has_error,
                        notes_height,
                        alpha: self.alpha,
                        coverage: (sliders::coverage(own_sliders, &sliders_at_open), coverage),
                        values: sliders::summary(own_sliders, &slider_values),
                        trigger_bounds: trigger_bounds.get(),
                        trigger_height: height,
                        trigger_area: trigger_bounds.clone(),
                    },
                    window,
                    cx,
                ));
                return root;
            }

            // ── Panel ─────────────────────────────────────────────────────────────────────
            let outside_state = state.clone();
            let outside_bounds = trigger_bounds.clone();
            let escape_state = state.clone();
            let escape_focus = trigger_focus.clone();
            let panel_height = PANEL_BASE_HEIGHT
                + if has_error { ERROR_HEIGHT } else { 0. }
                + if presets.is_some() { CHIPS_HEIGHT } else { 0. }
                + if palette.is_some() {
                    10. + palette_height_px
                } else {
                    0.
                }
                - if self.alpha { 0. } else { STRIP_HEIGHT + 10. }
                + if drafts {
                    10. + DRAFT_FOOTER_HEIGHT
                } else {
                    0.
                };
            // With a draft, OK and Cancel end it; Escape and a click outside are Cancel.
            let footer = drafts.then(|| {
                let (ok_state, cancel_state) = (state.clone(), state.clone());
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        Button::new((self.id.clone(), "draft-ok"), "OK")
                            .primary()
                            .small()
                            .on_click(move |window, cx| {
                                ok_state.update(cx, |s, cx| s.accept(window, cx));
                            }),
                    )
                    .child(
                        Button::new((self.id.clone(), "draft-cancel"), "Cancel")
                            .small()
                            .on_click(move |window, cx| {
                                cancel_state.update(cx, |s, cx| s.cancel(true, window, cx));
                            }),
                    )
            });
            let enter_state = state.clone();
            let panel = div()
                .id((self.id.clone(), "panel"))
                .occlude()
                .flex()
                .flex_col()
                .gap(px(10.))
                .w(px(PANEL_WIDTH))
                .p(px(12.))
                .border_1()
                .border_color(t.colors.border)
                .rounded(px(t.radii.md))
                .bg(t.colors.overlay)
                .shadow(vec![t.shadows.overlay.clone()])
                .on_mouse_down_out(move |event, window, cx| {
                    if outside_bounds.get().contains(&event.position) {
                        return;
                    }
                    outside_state.update(cx, |s, cx| {
                        if drafts {
                            s.cancel(false, window, cx);
                        } else {
                            s.close(cx);
                        }
                    });
                })
                // Escape: the action takes precedence over a `Cancel` at the window root. In the
                // code field, the field takes it (cancels the input, then closes); elsewhere it
                // closes the panel (Cancel with a draft) and gives the focus back to the trigger.
                .on_action({
                    let escape_state = escape_state.clone();
                    let escape_focus = escape_focus.clone();
                    move |_: &Cancel, window, cx| {
                        escape_state.update(cx, |s, cx| {
                            if drafts {
                                s.cancel(true, window, cx);
                            } else {
                                s.close(cx);
                            }
                        });
                        window.focus(&escape_focus);
                    }
                })
                .on_key_down(move |event, window, cx| {
                    let stroke = &event.keystroke;
                    if is_key(stroke, key::ESCAPE) {
                        escape_state.update(cx, |s, cx| {
                            if drafts {
                                s.cancel(true, window, cx);
                            } else {
                                s.close(cx);
                            }
                        });
                        window.focus(&escape_focus);
                        cx.stop_propagation();
                    } else if drafts && is_key(stroke, key::ENTER) {
                        // Enter means OK, except where someone has already taken it: the code field
                        // applies its input, the buttons press themselves.
                        enter_state.update(cx, |s, cx| s.accept(window, cx));
                        cx.stop_propagation();
                    }
                })
                .child(editor)
                .children(presets)
                .children(palette)
                .children(footer);

            let measured = trigger_bounds.get();
            let (corner, offset) = placement(
                f32::from(window.viewport_size().height),
                f32::from(measured.origin.y),
                f32::from(measured.origin.y + measured.size.height),
                panel_height,
                height,
                GAP,
            );
            root = root.child(deferred(
                anchored()
                    .anchor(corner)
                    .offset(offset)
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            ));
        }
        root
    }
}

/// The OK and Cancel of the editor's draft: small buttons.
const DRAFT_FOOTER_HEIGHT: f32 = 28.;

/// The height of a slider of the caller's in the editor: its line and its strip.
const SLIDER_HEIGHT: f32 = sliders::SLIDER_LINE + sliders::SLIDER_GAP + STRIP_HEIGHT;

/// What a slider of the caller's draws from.
struct SliderView<'a> {
    id: &'a ElementId,
    index: usize,
    slider: &'a PickerSlider,
    value: f32,
    /// The color of the editor, opaque: the strip is painted in it.
    color: Rgba,
    focus: FocusHandle,
    area: DragArea,
    state: Entity<PickerState>,
}

/// A slider of the caller's: its label and its value on a line, its strip under it, the thumb at its
/// value. A drag or a click sets it, the arrows move it (Shift ten steps), Home and End reach the
/// bounds.
fn slider_row(view: SliderView<'_>, t: &crate::tokens::Tokens) -> Div {
    let SliderView {
        id,
        index,
        slider,
        value,
        color,
        focus,
        area,
        state,
    } = view;
    let drag: OnDrag = {
        let (state, slider) = (state.clone(), slider.clone());
        Rc::new(move |x, _y, window, cx| {
            let next = slider.value_at(x);
            state.update(cx, |s, cx| s.set_slider(index, next, window, cx));
        })
    };
    let press = drag.clone();
    let (press_area, press_focus) = (area.clone(), focus.clone());
    let (key_state, key_slider) = (state, slider.clone());
    let fill = match slider.track {
        SliderTrack::Coverage => div()
            .absolute()
            .size_full()
            .rounded(px(7.))
            .bg(linear_gradient(
                90.,
                gradient_stop(color, 0., 0.),
                gradient_stop(color, 1., 1.),
            )),
        SliderTrack::Depth => div()
            .absolute()
            .size_full()
            .rounded(px(7.))
            .bg(linear_gradient(
                90.,
                gradient_stop(crate::tokens::hex(CHECKER_LIGHT), 1., 0.),
                gradient_stop(sliders::deep(color), 1., 1.),
            )),
    };
    let checker = (slider.track == SliderTrack::Coverage).then(|| checker_layer(7., 7.));
    let focus_ring = ring(t.colors.focus_ring);
    let strip = div()
        .id((id.clone(), format!("slider-{index}")))
        .relative()
        .w_full()
        .h(px(STRIP_HEIGHT))
        .rounded(px(7.))
        .bg(Hsla::from(crate::tokens::hex(CHECKER_LIGHT)))
        .track_focus(&focus)
        .cursor_pointer()
        .focus(move |s| s.shadow(vec![focus_ring.clone()]))
        .children(checker)
        .child(fill)
        .child(area.tracker(drag))
        .child(
            div()
                .absolute()
                .left(relative(slider.position(value)))
                .top(px(-2.))
                .ml(px(-3.))
                .w(px(6.))
                .h(px(STRIP_HEIGHT + 4.))
                .rounded(px(3.))
                .border_2()
                .border_color(t.colors.text_strong)
                .bg(Hsla::from(WHITE)),
        )
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            window.focus(&press_focus);
            press_area.press(event.position, &press, window, cx);
        })
        .on_key_down(move |event, window, cx| {
            let stroke = &event.keystroke;
            if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform {
                return;
            }
            let consumed = key_state.update(cx, |s, cx| {
                let current = s
                    .slider_values
                    .get(index)
                    .copied()
                    .unwrap_or(key_slider.value);
                match key_slider.key(current, &stroke.key, stroke.modifiers.shift) {
                    Some(next) => {
                        s.set_slider(index, next, window, cx);
                        true
                    }
                    None => false,
                }
            });
            if consumed {
                cx.stop_propagation();
            }
        });
    div()
        .flex()
        .flex_col()
        .gap(px(sliders::SLIDER_GAP))
        .child(
            div()
                .h(px(sliders::SLIDER_LINE))
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(t.typography.caption))
                .text_color(t.colors.text_muted)
                .child(slider.label.clone())
                .child(
                    div()
                        .font_family(t.typography.mono.clone())
                        .text_color(t.colors.text)
                        .child(SharedString::from(slider.readout(value))),
                ),
        )
        .child(strip)
}

/// What choosing a swatch does (click, Enter, Space).
type PickHandler = Rc<dyn Fn(&mut Window, &mut App)>;

// ── Palette: section titles, swatches, name ──────────────────────────────────────────────────

struct PaletteView<'a> {
    id: &'a ElementId,
    palette: &'a [PaletteColor],
    sections: &'a [PaletteSection],
    reference: Option<&'a SharedString>,
    on_reference: Option<OnReference>,
    current: Rgba,
    state: Entity<PickerState>,
    /// The section the user chose; `None`: that of the chosen color, or the first.
    chosen: Option<SharedString>,
    hovered: Option<usize>,
}

/// The palette block: the section titles (if there are several), the swatches of the active
/// section, and the line with the name of the hovered, focused or chosen swatch.
fn palette_block(
    view: PaletteView<'_>,
    t: &crate::tokens::Tokens,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let PaletteView {
        id,
        palette,
        sections,
        reference,
        on_reference,
        current,
        state,
        chosen,
        hovered,
    } = view;

    // The active section: the chosen one, otherwise that of the chosen color, otherwise the first.
    let selected_entry = palette
        .iter()
        .position(|entry| entry_selected(entry, reference, current));
    let active_section = (!sections.is_empty()).then(|| {
        chosen
            .as_ref()
            .and_then(|title| sections.iter().position(|s| &s.title == title))
            .or_else(|| {
                selected_entry
                    .and_then(|entry| sections.iter().position(|s| s.entries.contains(&entry)))
            })
            .unwrap_or(0)
    });
    let visible: Vec<usize> = match active_section {
        Some(index) => sections[index].entries.clone(),
        None => (0..palette.len()).collect(),
    };

    // The section's swatches: one Tab stop, arrow keys to go from one to the other.
    let active_chip = visible
        .iter()
        .position(|entry| Some(*entry) == selected_entry);
    let handles = roving::handles(
        (id.clone(), "palette-focus"),
        visible.len(),
        active_chip,
        window,
        cx,
    );
    let focused_chip = handles
        .iter()
        .position(|handle| handle.is_focused(window))
        .map(|position| visible[position]);
    let enabled = vec![true; visible.len()];
    let mut chips = div().flex().flex_wrap().gap(px(CHIP_GAP));
    for (position, &index) in visible.iter().enumerate() {
        let entry = palette[index].clone();
        let selected = entry_selected(&entry, reference, current);
        let pick: PickHandler = {
            let state = state.clone();
            let on_reference = on_reference.clone();
            let entry = entry.clone();
            Rc::new(
                move |window, cx| match (entry.reference.as_ref(), on_reference.as_ref()) {
                    (Some(reference), Some(handler)) => {
                        state.update(cx, |s, cx| {
                            s.load(entry.color, None);
                            s.sync_code(cx);
                            cx.notify();
                        });
                        handler(reference, entry.color, window, cx);
                    }
                    _ => state.update(cx, |s, cx| s.set_color(entry.color, window, cx)),
                },
            )
        };
        let key_pick = pick.clone();
        let hover_state = state.clone();
        let key_handles = handles.clone();
        let key_enabled = enabled.clone();
        let focus_ring = ring(t.colors.focus_ring);
        let chip = swatch(entry.color, CHIP, 5.)
            .border_1()
            .border_color(if selected {
                t.colors.accent_text
            } else {
                alpha_hsla(t.colors.text_strong, 0.2)
            })
            .when(selected, |s| s.shadow(vec![ring(t.colors.focus_ring)]))
            .id((id.clone(), format!("palette-{index}")))
            .track_focus(&handles[position])
            .cursor_pointer()
            .hover(|s| s.border_color(t.colors.text_strong))
            .focus(move |s| {
                s.border_color(t.colors.text_strong)
                    .shadow(vec![focus_ring.clone()])
            })
            .on_hover(move |hovered, _, cx| {
                hover_state.update(cx, |s, cx| {
                    if *hovered {
                        s.palette_hover = Some(index);
                    } else if s.palette_hover == Some(index) {
                        s.palette_hover = None;
                    }
                    cx.notify();
                });
            })
            .on_click(move |_, window, cx| pick(window, cx))
            .on_key_down(move |event, window, cx| {
                if event_is_activation(event) {
                    key_pick(window, cx);
                    cx.stop_propagation();
                } else if roving::navigate(
                    event,
                    Axis::Both,
                    Some(position),
                    &key_enabled,
                    &key_handles,
                    window,
                )
                .is_some()
                {
                    // The focus moved: the name line follows the focused swatch.
                    cx.stop_propagation();
                }
            });
        chips = chips.child(chip);
    }

    // The section titles: one Tab stop, left and right arrows, the focus follows.
    let titles = (sections.len() > 1).then(|| {
        let count = sections.len();
        let active = active_section.unwrap_or(0);
        let title_handles = roving::handles(
            (id.clone(), "palette-sections"),
            count,
            Some(active),
            window,
            cx,
        );
        let enabled = vec![true; count];
        let names: Rc<Vec<SharedString>> =
            Rc::new(sections.iter().map(|s| s.title.clone()).collect());
        let mut row = div().flex().flex_wrap().gap(px(4.));
        for (index, section) in sections.iter().enumerate() {
            let style = segment_looks(index == active, t).style(false, false, None);
            let (select_state, select_name) = (state.clone(), section.title.clone());
            let (key_state, key_names) = (state.clone(), names.clone());
            let (key_handles, key_enabled) = (title_handles.clone(), enabled.clone());
            let key_name = section.title.clone();
            let pill = div()
                .id((id.clone(), format!("palette-section-{index}")))
                .track_focus(&title_handles[index])
                .flex()
                .items_center()
                .px(px(8.))
                .h(px(SECTION_ROW))
                .rounded(px(t.radii.pill))
                .border_1()
                .text_size(px(t.typography.caption))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .cursor_pointer();
            let pill = stateful(pill, &style)
                .on_click(move |_, _, cx| {
                    select_state.update(cx, |s, cx| {
                        s.palette_section = Some(select_name.clone());
                        cx.notify();
                    });
                })
                .on_key_down(move |event, window, cx| {
                    if event_is_activation(event) {
                        key_state.update(cx, |s, cx| {
                            s.palette_section = Some(key_name.clone());
                            cx.notify();
                        });
                        cx.stop_propagation();
                    } else if let Some(target) = roving::navigate(
                        event,
                        Axis::Horizontal,
                        Some(index),
                        &key_enabled,
                        &key_handles,
                        window,
                    ) {
                        key_state.update(cx, |s, cx| {
                            s.palette_section = Some(key_names[target].clone());
                            cx.notify();
                        });
                        cx.stop_propagation();
                    }
                })
                .child(section.title.clone());
            row = row.child(pill);
        }
        row
    });

    // The name: the hovered swatch, otherwise the one with keyboard focus, otherwise the chosen
    // one.
    let named = hovered.or(focused_chip).or(selected_entry);
    let name_line = match named {
        Some(index) => {
            let entry = &palette[index];
            div()
                .flex()
                .items_baseline()
                .gap(px(8.))
                .child(
                    div()
                        .min_w_0()
                        .ellipsis()
                        .text_size(px(t.typography.caption))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_strong)
                        .child(match &entry.section {
                            // The section title qualifies a label that does not say what
                            // it is about ("Bg", "Border"), except when it repeats it.
                            Some(section) if section != &entry.label => {
                                SharedString::from(format!("{section} › {}", entry.label))
                            }
                            _ => entry.label.clone(),
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .font_family(t.typography.mono.clone())
                        .text_size(px(t.typography.caption))
                        .text_color(t.colors.text_muted)
                        .child(SharedString::from(serialize_color(
                            entry.color,
                            ColorFormat::Hex,
                        ))),
                )
        }
        None => div()
            .text_size(px(t.typography.caption))
            .text_color(t.colors.text_faint)
            .child("Hover a color to see its name"),
    };

    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .children(titles)
        .child(chips)
        .child(
            div()
                .h(px(NAME_HEIGHT))
                .flex()
                .items_center()
                .child(name_line),
        )
}

#[cfg(test)]
mod palette_tests {
    use super::*;

    fn entry(label: &str, section: Option<&str>) -> PaletteColor {
        let entry = PaletteColor::new(label.to_owned(), Rgba::default());
        match section {
            Some(title) => entry.section(title.to_owned()),
            None => entry,
        }
    }

    #[test]
    fn a_palette_without_sections_stays_flat() {
        let flat = [entry("a", None), entry("b", None)];
        assert!(palette_sections(&flat).is_empty());
        assert_eq!(palette_height(&flat, &[]), CHIP + NAME_HEIGHT + 6.);
    }

    #[test]
    fn sections_keep_the_order_of_first_appearance_and_collect_loose_entries_last() {
        let palette = [
            entry("1", Some("Primary")),
            entry("2", Some("Plane")),
            entry("3", None),
            entry("4", Some("Primary")),
        ];
        let sections = palette_sections(&palette);
        let shape: Vec<(&str, &[usize])> = sections
            .iter()
            .map(|s| (s.title.as_ref(), s.entries.as_slice()))
            .collect();
        assert_eq!(
            shape,
            [
                ("Primary", &[0, 3][..]),
                ("Plane", &[1][..]),
                ("Other", &[2][..])
            ]
        );
    }

    #[test]
    fn the_block_is_as_tall_as_its_tallest_section_whichever_one_shows() {
        let many = |title: &str, count: usize| -> Vec<PaletteColor> {
            (0..count)
                .map(|i| entry(&i.to_string(), Some(title)))
                .collect()
        };
        let palette = [many("A", 3), many("B", 12)].concat();
        let sections = palette_sections(&palette);
        let tall = palette_height(&palette, &sections);
        let short_only = palette_height(&palette[..3], &palette_sections(&palette[..3]));
        assert!(tall > short_only, "{tall} > {short_only}");
        assert_eq!(chip_rows(8), 1);
        assert_eq!(chip_rows(9), 2);
    }
}
