//! The modules of an object, in Carve's column: the band by zone with its `Add`, and a click on a
//! module selects it, on the face the page is on (its page replaces the object's; a drag on the
//! desktop moves it). The band is fixed under the body of an instance, right above the Effects foot
//! on `Look` and above the Save foot on `Options`; it stays on the pages of the instance's
//! parts. The page of a module has none, its `▾` lists the other modules of the object.
//! A module in standby is declared but not on the desktop: it stands in a `STANDBY` line,
//! dimmed, and its face opens with a banner that brings it back, where it was (`Back on the bar`)
//! or on a zone that is clicked (`Place`). An object in standby opens with the same
//! banner, and `Back on the desktop`.
//!
//! A right click on a chip, the Menu key or `Shift+F10` opens the `⋯` of the module where it is,
//! without leaving the page of the object (`chip_menu.rs`).
//!
//! Placing, moving and removing a module is live: the desktop shows it before Save.

use std::time::Instant;

use gpui::{
    AnyElement, Bounds, Context, FontWeight, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, SharedString, Window, canvas, div, fill, point, prelude::*, px, size,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::tokens::{Tokens, mix_hsla};
use loof_settings_model::carve::Object;

use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::{self, Occurrence, Zone};

use super::strip::{
    CHIP_GAP, CHIP_PAD, Chip, FADE, HEAD_HEIGHT, Layout, Line, Motion, PAD_BOTTOM, PAD_TOP,
    ROW_GAP, ROW_HEIGHT, Step, band_height,
};
use crate::app::Shell;
use crate::motion::reduced_motion;
use crate::pick::PlaceFrom;

/// The instance whose modules the band lists: the selected one. A selected module does not show
/// it any more: `‹` goes back to its instance.
pub(super) fn host_of(object: &Object) -> Option<(ObjectKind, &str)> {
    match object {
        Object::Instance { kind, name } => Some((*kind, name)),
        _ => None,
    }
}

/// Whether `module` is a module of the instance `object`.
pub(super) fn is_of(module: &Object, object: &Object) -> bool {
    match (module, host_of(object)) {
        (Object::Module { kind, instance, .. }, Some((host_kind, host_name))) => {
            *kind == host_kind && instance == host_name
        }
        _ => false,
    }
}

/// The key of a chip: its place in the configuration, which standby keeps.
pub(crate) fn chip_key(zone: Zone, index: usize) -> String {
    format!("{}-{index}", zone.key())
}

/// What the chips of a line are while it opens, closes or is still.
struct LineDraw {
    line: Line,
    chips: Vec<Chip>,
    /// How much of the line is drawn, in [0, 1].
    open: f32,
}

impl Shell {
    /// The lines of the band of `kind` `name`, from the draft.
    pub(super) fn opt_band_layout(&self, kind: ObjectKind, name: &str) -> Layout {
        let draft = self.settings.config().draft();
        let chip = |zone: Zone, occurrence: &Occurrence| Chip {
            key: chip_key(zone, occurrence.index),
            ident: format!("{}/{}", zone.key(), occurrence.module_type),
            label: self.obj_module_label(&occurrence.module_type),
            module: Object::module(
                kind,
                name.to_owned(),
                zone,
                occurrence.index,
                occurrence.module_type.clone(),
            ),
            standby: occurrence.standby(),
        };
        let mut lines: Layout = Zone::ALL
            .iter()
            .map(|zone| {
                // A module in standby stands in the `STANDBY` line, not in its zone.
                let chips = objects::occurrences(draft, kind, name, *zone)
                    .iter()
                    .filter(|occurrence| !occurrence.standby())
                    .map(|occurrence| chip(*zone, occurrence))
                    .collect();
                (Line::Zone(*zone), chips)
            })
            // A zone with no module has no line.
            .filter(|(_, chips): &(Line, Vec<Chip>)| !chips.is_empty())
            .collect();
        let held: Vec<Chip> = objects::standby_modules(draft, kind, name)
            .iter()
            .map(|(zone, occurrence)| chip(*zone, occurrence))
            .collect();
        if !held.is_empty() {
            lines.push((Line::Standby, held));
        }
        lines
    }

    /// Forgets the band drawn on the frame before: a page without it, so the band of the next one
    /// does not play what changed meanwhile.
    pub(crate) fn opt_band_hidden(&mut self) {
        let band = &mut self.carve.options.band;
        band.last = None;
        band.motion = None;
        band.menu = None;
    }

    /// The band of the modules of an instance: `Modules  + Add` and one line per zone, then
    /// the `STANDBY` line of the ones that are declared but not on the desktop, when there are some.
    /// Fixed height, one line per zone; a line longer than the band scrolls sideways, with a fade on
    /// the edge that says it goes on. `None` for anything but an instance.
    pub(crate) fn opt_modules_strip(
        &mut self,
        t: &Tokens,
        object: &Object,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (kind, name) = host_of(object)?;
        let (kind, name) = (kind, name.to_owned());
        let instance = Object::instance(kind, name.clone());
        let layout = self.opt_band_layout(kind, &name);
        let now = Instant::now();
        // What changed since the frame before plays, unless the system asks for reduced motion.
        let band = &mut self.carve.options.band;
        match band.last.as_ref() {
            Some((last, before)) if *last == instance => {
                if *before != layout {
                    band.motion = (!reduced_motion())
                        .then(|| Motion::between(before, &layout, now))
                        .flatten();
                }
            }
            _ => band.motion = None,
        }
        band.last = Some((instance, layout.clone()));
        if band.motion.as_ref().is_some_and(|motion| motion.done(now)) {
            band.motion = None;
        }
        let motion = band.motion.clone();
        if motion.is_some() {
            window.request_animation_frame();
        }
        // A chip that takes the focus (Tab) comes into view on its line.
        let focused = layout.iter().find_map(|(line, chips)| {
            chips.iter().enumerate().find_map(|(at, chip)| {
                band.focus
                    .get(&chip.key)
                    .filter(|handle| handle.is_focused(window))
                    .map(|_| (*line, at, chip.key.clone()))
            })
        });
        if focused.as_ref().map(|(_, _, key)| key) != band.focused.as_ref() {
            if let Some((line, at, _)) = &focused {
                band.scroll.entry(*line).or_default().scroll_to_item(*at);
            }
            band.focused = focused.map(|(_, _, key)| key);
        }

        // The lines in their order; one that closes is still drawn, closing, with the chips that
        // leave it.
        let draws: Vec<LineDraw> = Line::ALL
            .iter()
            .filter_map(|line| {
                let open = motion.as_ref().map_or(1., |m| m.line_open(*line, now));
                match layout.iter().find(|(at, _)| at == line) {
                    Some((_, chips)) => Some(LineDraw {
                        line: *line,
                        chips: chips.clone(),
                        open,
                    }),
                    None => motion
                        .as_ref()
                        .filter(|m| m.closes(*line))
                        .map(|_| LineDraw {
                            line: *line,
                            chips: Vec::new(),
                            open,
                        }),
                }
            })
            .collect();
        // The band has no title and no fold of its own any more: the section `Modules` of the page
        // names it and folds it.
        let folded = false;
        let count = layout.iter().map(|(_, chips)| chips.len()).sum::<usize>();
        let lines: f32 = draws.iter().map(|draw| draw.open).sum();
        let rows: Vec<AnyElement> = if folded {
            Vec::new()
        } else {
            draws
                .into_iter()
                .map(|draw| self.opt_band_line(t, draw, motion.as_ref(), now, window, cx))
                .collect()
        };
        let entity = cx.entity();
        let add = {
            let object = object.clone();
            super::add::plus(
                "opt-add-module",
                format!("Add a module to {}", kind.title(&name)),
            )
            .on_click(move |window, cx| {
                let object = object.clone();
                entity.update(cx, |shell, cx| shell.opt_open_add(object, window, cx));
            })
        };
        let c = &t.colors;
        let empty = count == 0;
        let heading = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(HEAD_HEIGHT))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.small))
                    .text_color(c.text_muted)
                    .when(empty, |note| {
                        note.child(SharedString::from(format!(
                            "No module yet. Add one to this {}.",
                            kind.singular()
                        )))
                    }),
            )
            .child(add);
        let (height, pad) = if folded || empty {
            (FOLDED_PAD * 2. + HEAD_HEIGHT, (FOLDED_PAD, FOLDED_PAD))
        } else {
            (band_height(lines), (PAD_TOP, PAD_BOTTOM))
        };
        Some(
            div()
                .id("opt-modules")
                .flex_none()
                .w_full()
                .h(px(height))
                .overflow_hidden()
                .flex()
                .flex_col()
                // `Add` ends at the right edge of the page's controls, like every control;
                // the lines of chips keep their margin.
                .pl(px(t.spacing.page_padding))
                .pt(px(pad.0))
                .pb(px(pad.1))
                .border_t_1()
                .border_color(c.border)
                .bg(c.surface)
                .child(heading)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .pr(px(t.spacing.page_padding))
                        .children(rows),
                )
                .into_any_element(),
        )
    }

    /// A line of the band: its name, then its chips on one line that scrolls sideways.
    fn opt_band_line(
        &mut self,
        t: &Tokens,
        draw: LineDraw,
        motion: Option<&Motion>,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.colors;
        let (id, title) = match draw.line {
            Line::Zone(zone) => (format!("opt-zone-{}", zone.key()), zone.label()),
            Line::Standby => ("opt-standby".to_owned(), "Off"),
        };
        let steps: Vec<Step> = motion
            .and_then(|motion| motion.lines.get(&draw.line).cloned())
            .unwrap_or_else(|| (0..draw.chips.len()).map(Step::Stay).collect());
        let (leaving, entering) = motion.map_or((1., 1.), |motion| {
            (motion.leaving(now), motion.entering(now))
        });
        let mut chips: Vec<AnyElement> = Vec::new();
        for step in steps {
            match step {
                Step::Stay(at) => {
                    if let Some(chip) = draw.chips.get(at) {
                        chips.push(self.opt_band_chip(t, chip, 1., window, cx));
                    }
                }
                Step::Enter(at) => {
                    if let Some(chip) = draw.chips.get(at) {
                        chips.push(self.opt_band_chip(t, chip, entering, window, cx));
                    }
                }
                Step::Leave(chip) => chips.push(ghost(t, &chip, 1. - leaving, window)),
            }
        }
        let empty = chips.is_empty();
        let scroll = self
            .carve
            .options
            .band
            .scroll
            .entry(draw.line)
            .or_default()
            .clone();
        let scroll_of_line = scroll.clone();
        // The fades say that the line goes on beyond the band, on that side: painted from the scroll
        // of this very frame, which the line has just laid out.
        let surface = c.surface;
        let fades = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let (offset, max) = (
                    -scroll_of_line.offset().x,
                    scroll_of_line.max_offset().width,
                );
                // In slices of the band's colour, each more opaque towards the edge: GPUI's
                // gradients do not carry a stop's transparency.
                let width = px(FADE).min(bounds.size.width);
                let slice = width / FADE_SLICES as f32;
                let mut paint_fade = |toward_end: bool| {
                    for at in 0..FADE_SLICES {
                        // Opacity of the slice, from the inside of the line to its edge.
                        let opacity = (at as f32 + 1.) / FADE_SLICES as f32;
                        let x = if toward_end {
                            bounds.right() - width + slice * at as f32
                        } else {
                            bounds.origin.x + width - slice * (at as f32 + 1.)
                        };
                        window.paint_quad(fill(
                            Bounds::new(point(x, bounds.origin.y), size(slice, bounds.size.height)),
                            surface.opacity(opacity),
                        ));
                    }
                };
                if offset > px(1.) {
                    paint_fade(false);
                }
                if offset < max - px(1.) {
                    paint_fade(true);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div()
            .id(SharedString::from(id.clone()))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .mt(px(ROW_GAP * draw.open))
            .h(px(ROW_HEIGHT * draw.open))
            .overflow_hidden()
            .opacity(draw.open)
            .child(
                div()
                    .flex_none()
                    .w(px(t.spacing.xxl * 2.))
                    .text_size(px(t.typography.caption))
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.text_muted)
                    .child(SharedString::from(title.to_uppercase())),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .id(SharedString::from(format!("{id}-chips")))
                            .size_full()
                            .flex()
                            .items_center()
                            .gap(px(CHIP_GAP))
                            .px(px(2.))
                            .overflow_x_scroll()
                            .track_scroll(&scroll)
                            .children(chips)
                            .when(empty, |line| {
                                line.child(
                                    div()
                                        .text_size(px(t.typography.small))
                                        .text_color(c.text_faint)
                                        .child("\u{2014}"),
                                )
                            }),
                    )
                    .child(fades),
            )
            .into_any_element()
    }

    /// A chip of the band: a click selects its module; a right click, the Menu key or `Shift+F10`
    /// opens its menu. `open` is how far a chip that comes is drawn.
    fn opt_band_chip(
        &mut self,
        t: &Tokens,
        chip: &Chip,
        open: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.colors;
        let handle = self
            .carve
            .options
            .band
            .focus
            .entry(chip.key.clone())
            .or_insert_with(|| loof_gpui_kit::focus::tab_stop_handle(cx))
            .clone();
        let menu = self
            .carve
            .options
            .band
            .menu
            .as_ref()
            .filter(|menu| menu.chip == chip.key)
            .cloned();
        // The chip keeps a held look while its menu is open.
        let held = menu.is_some();
        let lifted = mix_hsla(c.text_strong, 6., c.raised);
        let entity = cx.entity();
        let module = chip.module.clone();
        let element = loof_gpui_kit::focus::activatable_row(
            div()
                .id(SharedString::from(format!("opt-chip-{}", chip.key)))
                .track_focus(&handle)
                .flex_none()
                .flex()
                .items_center()
                .h(px(26.))
                .px(px(CHIP_PAD * open))
                .border_1()
                .border_color(if held { c.border } else { c.border_subtle })
                .rounded(px(t.radii.control))
                .bg(if held { lifted } else { c.raised })
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(t.typography.small))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c.text)
                .hover(move |chip| chip.border_color(c.border).bg(lifted))
                .opacity(open * if chip.standby { STANDBY_OPACITY } else { 1. })
                .when(open < 1., |chip_box| {
                    chip_box
                        .w(px(chip_width(t, &chip.label, window) * open))
                        .mr(px(-CHIP_GAP * (1. - open)))
                }),
            t,
            move |_, cx| {
                let module = module.clone();
                entity.update(cx, |shell, cx| {
                    // What stood open on the page of the instance (a popover of `Look`, its
                    // level prompt) belongs to the page left.
                    shell.look.crumb_menu = false;
                    shell.look.level_prompt = false;
                    shell.carve_select(module, cx);
                });
            },
        )
        .on_mouse_down(MouseButton::Right, {
            let (module, key) = (chip.module.clone(), chip.key.clone());
            cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                shell.opt_open_chip_menu(
                    module.clone(),
                    key.clone(),
                    Some(event.position),
                    window,
                    cx,
                );
                cx.stop_propagation();
            })
        })
        .on_key_down({
            let (module, key) = (chip.module.clone(), chip.key.clone());
            cx.listener(move |shell, event: &KeyDownEvent, window, cx| {
                let keys = &event.keystroke;
                if keys.key == "menu" || (keys.key == "f10" && keys.modifiers.shift) {
                    shell.opt_open_chip_menu(module.clone(), key.clone(), None, window, cx);
                    cx.stop_propagation();
                }
            })
        })
        .child(SharedString::from(chip.label.clone()));
        // The menu hangs from the chip's top left corner: a point, so that it does not move with the
        // height of the menu.
        let panel = menu.map(|menu| {
            div()
                .absolute()
                .top(px(-1.))
                .left(px(-1.))
                .size_0()
                .child(self.opt_chip_menu(t, &menu, cx))
        });
        element.children(panel).into_any_element()
    }

    /// `Place` on the banner: the column folds to one line and the zones of the object light up on
    /// the desktop. Nothing where the desktop cannot be asked.
    pub(crate) fn opt_place_standby(
        &mut self,
        object: Object,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.begin_standby_place(&object, PlaceFrom::Banner, window, cx) {
            self.opt_ui(cx, |ui| {
                ui.menu = false;
                ui.armed = None;
                ui.rename = None;
            });
        }
    }

    /// `In standby · not on your desktop` and the way back, at the top of the face of a module or an
    /// object that is declared but not shown. Nothing for any other selection.
    pub(crate) fn opt_standby_banner(
        &self,
        t: &Tokens,
        object: &Object,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Object::Instance { kind, name } = object {
            return self.opt_instance_standby_banner(t, *kind, name, cx);
        }
        let Object::Module {
            kind,
            instance,
            zone,
            index,
            module_type,
        } = object
        else {
            return None;
        };
        let draft = self.settings.config().draft();
        let held = objects::occurrence_at(draft, *kind, instance, *zone, *index)
            .filter(|occurrence| occurrence.module_type == *module_type)?;
        if !held.standby() {
            return None;
        }
        let entity = cx.entity();
        let label = self.obj_module_label(module_type);
        let back = {
            let (entity, object) = (entity.clone(), object.clone());
            Button::new("opt-back", super::actions::BACK_ON_THE_DESKTOP)
                .small()
                .tooltip(format!(
                    "Show {label} on {} {instance} again, where it was",
                    kind.singular()
                ))
                .on_click(move |_, cx| {
                    let object = object.clone();
                    entity.update(cx, |shell, cx| shell.opt_standby(object, false, cx));
                })
        };
        // Where the desktop can be asked, `Place` shows it again on the zone that is clicked.
        let place =
            (self.can_pick() && !self.settings.is_new_instance(*kind, instance)).then(|| {
                let object = object.clone();
                Button::new("opt-place", "Place")
                    .small()
                    .tooltip(format!(
                        "Show {label} again on a zone of {} {instance}",
                        kind.singular()
                    ))
                    .on_click(move |window, cx| {
                        let object = object.clone();
                        entity.update(cx, |shell, cx| shell.opt_place_standby(object, window, cx));
                    })
            });
        Some(standby_banner(
            t,
            std::iter::once(back.into_any_element())
                .chain(place.map(IntoElement::into_any_element))
                .collect(),
        ))
    }

    /// The banner of a Status bar or a Dock in standby: the same words and the way back,
    /// `Back on the desktop`, where it was. No `Place`: an object comes back on its own screen.
    fn opt_instance_standby_banner(
        &self,
        t: &Tokens,
        kind: ObjectKind,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !objects::instance_in_standby(self.settings.config().draft(), kind, name) {
            return None;
        }
        let entity = cx.entity();
        let back = {
            let name = name.to_owned();
            Button::new("opt-back", super::actions::BACK_ON_THE_DESKTOP)
                .small()
                .tooltip(format!("Show {name} on the desktop again, where it was"))
                .on_click(move |_, cx| {
                    let name = name.clone();
                    entity.update(cx, |shell, cx| {
                        shell.opt_instance_standby(kind, &name, false, cx)
                    });
                })
        };
        Some(standby_banner(t, vec![back.into_any_element()]))
    }
}

/// `Off · not on your desktop` and its buttons: the one banner of a module and an object in
/// standby.
fn standby_banner(t: &Tokens, buttons: Vec<AnyElement>) -> AnyElement {
    div()
        .id("opt-standby-banner")
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .px(px(10.))
        .py(px(6.))
        .rounded(px(t.radii.control))
        .bg(t.colors.raised)
        .text_size(px(t.typography.small))
        .text_color(t.colors.text)
        .child(SharedString::from(STANDBY_NOTE))
        .child(div().flex().items_center().gap(px(6.)).children(buttons))
        .into_any_element()
}

/// A chip that left its line, closing where it was: `open` goes from 1 to 0.
fn ghost(t: &Tokens, chip: &Chip, open: f32, window: &mut Window) -> AnyElement {
    let c = &t.colors;
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(26.))
        .w(px(chip_width(t, &chip.label, window) * open))
        .mr(px(-CHIP_GAP * (1. - open)))
        .px(px(CHIP_PAD * open))
        .border_1()
        .border_color(c.border_subtle)
        .rounded(px(t.radii.control))
        .bg(c.raised)
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(px(t.typography.small))
        .font_weight(FontWeight::MEDIUM)
        .text_color(c.text)
        .opacity(open * if chip.standby { STANDBY_OPACITY } else { 1. })
        .child(SharedString::from(chip.label.clone()))
        .into_any_element()
}

/// The width of a chip whose label is `label`: its text, its padding and its border.
fn chip_width(t: &Tokens, label: &str, window: &mut Window) -> f32 {
    let mut font = gpui::font(t.typography.font.clone());
    font.weight = FontWeight::MEDIUM;
    let run = gpui::TextRun {
        len: label.len(),
        font,
        color: t.colors.text,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = window.text_system().shape_line(
        SharedString::from(label.to_owned()),
        px(t.typography.small),
        &[run],
        None,
    );
    f32::from(text.width) + CHIP_PAD * 2. + 2.
}

/// The padding of the folded band, above and under its head.
const FOLDED_PAD: f32 = 4.;

/// The slices of a fade.
const FADE_SLICES: usize = 16;

/// How much of a chip in standby is drawn, and of the name of an object in standby in the lists.
pub(crate) const STANDBY_OPACITY: f32 = 0.55;

/// What the banner of a module in standby says.
const STANDBY_NOTE: &str = "Off \u{b7} not on your desktop";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_band_is_the_instances_and_not_the_page_of_a_module() {
        let dock = Object::instance(ObjectKind::Dock, "main");
        let module = Object::module(ObjectKind::Dock, "main", Zone::End, 0, "battery");
        assert_eq!(host_of(&dock), Some((ObjectKind::Dock, "main")));
        assert_eq!(host_of(&module), None);
        assert_eq!(host_of(&Object::module_type("battery")), None);
        assert_eq!(host_of(&Object::Launcher), None);
        assert_eq!(
            host_of(&Object::Type {
                kind: ObjectKind::Dock
            }),
            None
        );
    }

    #[test]
    fn a_chip_keeps_its_key_in_standby() {
        assert_eq!(chip_key(Zone::End, 1), "end-1");
    }
}
