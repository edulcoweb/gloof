//! The square preview of a Library row: one size for the three libraries
//! (`catalog::LIBRARY_PREVIEW`, 80 px), and for a Theme a miniature **projected from its real
//! tokens** (`catalog::ThemePreview`) — shell background, Bar, Flyout and Dock — over a neutral
//! third-party window, so that opacity reads as translucency. A layer is drawn on the active base
//! with the layer applied, and what it does not touch is dimmed (mockup
//! `gloof-library-themes-v2.html`, "Preview anatomy").
//!
//! Scale factors from the Theme's units to the 80 px square are the mockup's, documented next to
//! each part. Nothing is painted by hand: a value either comes from the Theme, or is the neutral
//! scenery that is the same for every Theme (the third-party window, the five app colors).
//!
//! GPUI has no backdrop blur: translucency is the fill's alpha over the scenery, which is what the
//! eye reads at this size.
//!
//! A Setup is drawn by [`setup_mini`]: the Theme's own plane, and each Status bar and Dock of its
//! layout at the edge it rests against, with a pip for each Module of its Start, Center and End
//! zones. No wallpaper is drawn (a Setup only names one). The geometry is pure
//! ([`setup_strips`]) and tested without a window.

use gpui::{
    AnyElement, BoxShadow, Div, FontWeight, Hsla, IntoElement, ParentElement, Styled, div,
    linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px, rgb,
};
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::tokens::{Tokens, alpha_hsla};
use loof_settings_model::catalog::{LIBRARY_PREVIEW, LayerReach, ThemePreview, Visual};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::overview::Edge;
use loof_settings_model::setup::{LayoutSketch, ObjectSketch, ScreenSketch};

/// The opacity of a part a layer does not touch (`.mini .dim` of the mockup).
const DIM: f32 = 0.26;
/// The faint light edge of the miniature's frame, and of a Dock that has no frame of its own: one
/// strength, so the two read as the same line.
const FRAME_RIM: f32 = 0.06;

/// The third-party window: the same neutral grays for every Theme (it is someone else's app).
const WINDOW: u32 = 0x2b2d33;
const WINDOW_BAND: u32 = 0x363940;
const WINDOW_TEXT: u32 = 0x4a4d55;
const WINDOW_TEXT_SOFT: u32 = 0x42454c;

/// The five app icons of the Dock: fixed colors (they are the apps, not the Theme), filtered by the
/// Theme's icon saturation and brightness.
const APPS: [u32; 5] = [0x5b8def, 0xdba04a, 0x4aa97a, 0xcf6870, 0x8d93a0];

fn hsla(value: u32) -> Hsla {
    rgb(value).into()
}

fn tinted(value: u32, alpha: f32) -> Hsla {
    alpha_hsla(hsla(value), alpha)
}

/// CSS `saturate(s) brightness(b)` on `0xRRGGBB` (the filter matrix of the Filter Effects spec).
pub fn filter_color(rgb: u32, saturate: f32, brightness: f32) -> u32 {
    let s = saturate.max(0.);
    let (r, g, b) = (
        ((rgb >> 16) & 0xff) as f32,
        ((rgb >> 8) & 0xff) as f32,
        (rgb & 0xff) as f32,
    );
    let r2 = (0.213 + 0.787 * s) * r + (0.715 - 0.715 * s) * g + (0.072 - 0.072 * s) * b;
    let g2 = (0.213 - 0.213 * s) * r + (0.715 + 0.285 * s) * g + (0.072 - 0.072 * s) * b;
    let b2 = (0.213 - 0.213 * s) * r + (0.715 - 0.715 * s) * g + (0.072 + 0.928 * s) * b;
    let channel = |value: f32| (value * brightness.max(0.)).round().clamp(0., 255.) as u32;
    (channel(r2) << 16) | (channel(g2) << 8) | channel(b2)
}

/// The corner radius of a preview, from the radii of the Theme of Settings (Foundations): the small
/// radius of a control (with the pixel of its border) on a row's square, the radius of a card from the
/// size where the preview is made large (the grid).
pub fn preview_radius(t: &Tokens, side: f32) -> f32 {
    if side > LIBRARY_PREVIEW {
        t.radii.md
    } else {
        t.radii.sm + 1.
    }
}

/// A part of the scenery, dimmed when the layer does not touch it.
fn part(element: Div, touched: bool) -> Div {
    if touched {
        element
    } else {
        element.opacity(DIM)
    }
}

/// The miniature of a Theme, `side` px square. `reach`: the parts a layer touches (`None` for a
/// base Theme). `active`: the row is the active one (the frame takes the selected border).
pub fn theme_mini(
    t: &Tokens,
    preview: &ThemePreview,
    reach: Option<LayerReach>,
    side: f32,
    active: bool,
) -> AnyElement {
    let u = side / 80.;
    let p = |value: f32| px(value * u);
    // `overflow_hidden` clips to the square: what touches a corner takes the frame's radius itself.
    let corner = px(preview_radius(t, side));
    let touches = |family: fn(&LayerReach) -> bool| reach.as_ref().is_none_or(family);
    let primary = hsla(preview.primary);
    let shadow = |opacity: f32, y: f32, blur: f32| BoxShadow {
        color: alpha_hsla(gpui::black(), opacity),
        offset: point(px(0.), p(y)),
        blur_radius: p(blur),
        spread_radius: px(0.),
    };

    // Shell background: the Theme's plane, and the primary halo in the top right corner.
    let background = part(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .rounded(corner)
            .bg(linear_gradient(
                165.,
                linear_color_stop(hsla(preview.bg), 0.),
                linear_color_stop(hsla(preview.surface), 1.),
            ))
            .child(
                div()
                    .absolute()
                    .top(p(-14.))
                    .right(p(-12.))
                    .size(p(34.))
                    .rounded_full()
                    .bg(alpha_hsla(primary, 0.16))
                    .shadow(vec![BoxShadow {
                        color: alpha_hsla(primary, 0.3),
                        offset: point(px(0.), px(0.)),
                        blur_radius: p(22.),
                        spread_radius: p(4.),
                    }]),
            ),
        touches(|reach| reach.background),
    );

    // The neutral third-party window, behind the Dock.
    let line = |top: f32, color: u32| {
        div()
            .absolute()
            .left(p(4.))
            .top(p(top))
            .w(p(20.))
            .h(p(1.3))
            .bg(hsla(color))
    };
    let window = part(
        div()
            .absolute()
            .left(p(5.))
            .top(p(31.))
            .w(p(36.))
            .h(p(38.))
            .rounded(p(2.5))
            .overflow_hidden()
            .bg(hsla(WINDOW))
            .child(div().h(p(4.)).bg(hsla(WINDOW_BAND)))
            .child(line(9., WINDOW_TEXT))
            .child(line(12.6, WINDOW_TEXT_SOFT))
            .child(line(16.2, WINDOW_TEXT_SOFT)),
        touches(|reach| reach.background),
    );

    // Bar: 7 px high, the gloofy look (primary dot and ring), modules as dashes or chips.
    let bar = &preview.bar;
    let chip_radius = (preview.radius * 0.25).min(2.);
    let mut bar_el = div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(p(7.))
        .rounded_t(corner)
        .bg(tinted(bar.color, bar.opacity))
        .child(
            div()
                .absolute()
                .left(p(4.))
                .top(p(2.3))
                .size(p(2.4))
                .rounded_full()
                .bg(primary),
        )
        .child(
            div()
                .absolute()
                .left(p(7.6))
                .top(p(2.3))
                .size(p(2.4))
                .rounded_full()
                .border_1()
                .border_color(hsla(preview.strong)),
        );
    for (x, w) in [(30., 8.), (40., 6.), (62., 9.)] {
        bar_el = bar_el.child(if bar.chips {
            div()
                .absolute()
                .left(p(x))
                .top(p(1.6))
                .w(p(w))
                .h(p(3.8))
                .rounded(p(chip_radius))
                .bg(hsla(bar.chip_color))
        } else {
            div()
                .absolute()
                .left(p(x))
                .top(p(3.))
                .w(p(w))
                .h(p(1.2))
                .rounded(px(1.))
                .bg(tinted(preview.text, 0.75))
        });
    }
    let bar_el = part(bar_el, touches(|reach| reach.bar));

    // Flyout: 32 × 30 px, radius × 0.35, the raised surface with its material and border (a popup
    // draws no shadow: its window follows the frame);
    // a title, two lines of text, a switch and two buttons.
    let fly = &preview.flyout;
    let border = if fly.border_width > 0. {
        tinted(fly.border_color, fly.border_opacity.max(0.35))
    } else {
        tinted(preview.border, 0.6)
    };
    let text_line = |top: f32, width: f32, height: f32, color: u32| {
        div()
            .absolute()
            .left(p(3.5))
            .top(p(top))
            .w(p(width))
            .h(p(height))
            .rounded(px(1.))
            .bg(hsla(color))
    };
    let button_radius = p(preview.radius_sm * 0.35);
    let flyout = part(
        div()
            .absolute()
            .right(p(4.))
            .top(p(10.))
            .w(p(32.))
            .h(p(30.))
            .rounded(p(fly.radius * 0.35))
            .bg(tinted(fly.color, fly.opacity))
            .border_1()
            .border_color(border)
            .child(text_line(3.5, 14., 1.8, preview.strong))
            .child(text_line(8.5, 22., 1.2, preview.muted))
            .child(text_line(12., 16., 1.2, preview.muted))
            .child(
                div()
                    .absolute()
                    .right(p(3.))
                    .top(p(8.))
                    .w(p(6.))
                    .h(p(3.4))
                    .rounded(p(1.7))
                    .bg(primary),
            )
            .child(
                div()
                    .absolute()
                    .left(p(3.))
                    .bottom(p(3.))
                    .w(p(12.))
                    .h(p(4.2))
                    .rounded(button_radius)
                    .bg(primary),
            )
            .child(
                div()
                    .absolute()
                    .left(p(17.))
                    .bottom(p(3.))
                    .w(p(10.))
                    .h(p(4.2))
                    .rounded(button_radius)
                    .border_1()
                    .border_color(hsla(preview.border)),
            ),
        touches(|reach| reach.panels),
    );

    // Dock: icon × 0.3, gap and side padding × 0.15, vertical padding × 0.33, radius × 0.3 bounded
    // by half the height; `fill` spans the width.
    let dock = &preview.dock;
    let count = APPS.len() as f32;
    let icon = dock.icon_size * 0.3;
    let gap = dock.gap * 0.15;
    let pad_x = dock.pad_x * 0.15;
    let pad_y = dock.pad_y * 0.33;
    let height = icon + 2. * pad_y;
    let width = count * icon + (count - 1.) * gap + 2. * pad_x;
    let row_width = count * icon + (count - 1.) * gap;
    let start = if dock.fill {
        (80. - 5. - row_width) / 2.
    } else {
        pad_x
    };
    let border_width = if dock.border_width > 0. {
        (dock.border_width * 0.3).max(0.7)
    } else {
        0.
    };
    // GPUI draws a border of whole pixels, and lays the children out inside it: the icons move back
    // by its width (in the units of the 80 px square). A Dock without a frame keeps a faint light
    // edge, like the miniature's own frame: on a plane of its own color (Gloof's Dock is the plane
    // surface), its extent would not read otherwise.
    let border_px: f32 = if border_width * u >= 1.5 { 2. } else { 1. };
    let inset = border_px / u;
    let dock_left = if dock.fill { 2.5 } else { (80. - width) / 2. };
    let mut dock_el = div()
        .absolute()
        .bottom(p(3.))
        .h(p(height))
        .rounded(p((dock.radius * 0.3).min(height / 2.)))
        .bg(tinted(dock.color, dock.opacity))
        .shadow(vec![shadow(preview_shadow(preview) * 0.5, 1.5, 4.)])
        .map(|dock_el| {
            if border_width <= 0. {
                return dock_el
                    .border_1()
                    .border_color(alpha_hsla(gpui::white(), FRAME_RIM));
            }
            let color = tinted(dock.border_color, dock.border_opacity);
            if border_px >= 2. {
                dock_el.border_2().border_color(color)
            } else {
                dock_el.border_1().border_color(color)
            }
        });
    dock_el = if dock.fill {
        dock_el.left(p(dock_left)).right(p(dock_left))
    } else {
        dock_el.left(p(dock_left)).w(p(width))
    };
    let motion = reach.as_ref().is_some_and(|reach| reach.motion);
    for (index, color) in APPS.into_iter().enumerate() {
        let lifted = motion && index == 2;
        dock_el = dock_el.child(
            div()
                .absolute()
                .left(p(start + index as f32 * (icon + gap) - inset))
                .top(p(pad_y - inset - if lifted { 2.5 } else { 0. }))
                .size(p(icon))
                .rounded(p(icon * 0.24))
                .bg(hsla(filter_color(
                    color,
                    dock.saturation * 0.8 / 100.,
                    dock.brightness / 100.,
                ))),
        );
    }
    let focus_width = (dock.focus_width * 0.3).min(icon + 1.);
    let focus_height = (dock.focus_height * 0.3).max(0.9);
    dock_el = dock_el.child(
        div()
            .absolute()
            .left(p(start + (icon + gap) + (icon - focus_width) / 2. - inset))
            .bottom(p((pad_y * 0.3).max(0.4) - inset))
            .w(p(focus_width))
            .h(p(focus_height))
            .rounded(p(dock.focus_radius * 0.3))
            .bg(primary),
    );
    let dock_el = part(dock_el, touches(|reach| reach.dock));

    // A motion layer: a short trail behind the lifted icon.
    let trail = motion.then(|| {
        let x = dock_left + start + 2. * (icon + gap);
        div()
            .absolute()
            .left(p(x - 7.))
            .bottom(p(3. + height + 1.))
            .flex()
            .gap(p(1.5))
            .children([0.25_f32, 0.5, 0.85].map(|alpha| {
                div()
                    .w(p(2.))
                    .h(p(1.2))
                    .rounded_full()
                    .bg(tinted(preview.strong, alpha))
            }))
    });

    div()
        .relative()
        .flex_none()
        .size(px(side))
        .overflow_hidden()
        .rounded(px(preview_radius(t, side)))
        .bg(hsla(preview.bg))
        .child(background)
        .child(window)
        .child(bar_el)
        .child(flyout)
        .child(dock_el)
        .children(trail)
        // The frame: a faint light edge, or the selected border on the active row.
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded(px(preview_radius(t, side)))
                .border_1()
                .border_color(if active {
                    t.colors.control_border_selected
                } else {
                    alpha_hsla(gpui::white(), FRAME_RIM)
                }),
        )
        .into_any_element()
}

/// The shadow strength of the Dock: the alpha of its shadow colour (black at the shared shadow
/// opacity by default).
fn preview_shadow(preview: &ThemePreview) -> f32 {
    preview.dock.shadow
}

/// The square preview of any Library row: a Theme's miniature, an Effect's scene, a Module's mark.
pub fn library_preview(
    t: &Tokens,
    visual: &Visual,
    id: &str,
    name: &str,
    side: f32,
    active: bool,
) -> AnyElement {
    let frame = div()
        .relative()
        .flex_none()
        .size(px(side))
        .overflow_hidden()
        .rounded(px(preview_radius(t, side)))
        .border_1()
        .border_color(if active {
            t.colors.control_border_selected
        } else {
            t.colors.border_subtle
        });
    match visual {
        Visual::Theme { preview, layer } => theme_mini(t, preview, *layer, side, active),
        // What the Effect does, in the colors of the active Theme (`effect_art`), scaled to the
        // square.
        Visual::Effect { targets } => frame
            .child(crate::effect_art::effect_art(
                t,
                crate::effect_art::scene_of(id, targets.iter().map(String::as_str)),
                side,
                side / 150.,
            ))
            .into_any_element(),
        // The square form of the Setup's drawing (its row); the sheet draws it wider.
        Visual::Setup { look, sketch, .. } => {
            setup_mini(t, look.as_ref(), sketch.as_ref(), side, side)
        }
        Visual::Module { id, installed } => {
            // The Module's drawing when gloof has one (as in the "Add a Module" catalog), else its
            // initial.
            let mark: AnyElement = if crate::module_art::has_drawing(id) {
                gpui::svg()
                    .path(crate::module_art::path(id))
                    .size(px(26.))
                    .flex_none()
                    .text_color(loof_gpui_kit::tokens::mix_hsla(
                        t.colors.primary_300,
                        72.,
                        t.colors.text_muted,
                    ))
                    .into_any_element()
            } else {
                name.chars()
                    .next()
                    .map(|letter| letter.to_uppercase().to_string())
                    .unwrap_or_default()
                    .into_any_element()
            };
            frame
                .bg(t.colors.raised)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size(px(44.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(if *installed {
                            t.colors.primary_400
                        } else {
                            t.colors.border
                        })
                        .text_size(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_strong)
                        .child(mark),
                )
                .into_any_element()
        }
    }
}

// ---------------------------------------------------------------------------------------------
// A Setup: its look and the sketch of its layout
// ---------------------------------------------------------------------------------------------

/// The thickness of a Status bar and of a Dock, as a share of the height of the drawing.
const SETUP_BAR: f32 = 0.075;
const SETUP_DOCK: f32 = 0.16;
/// The most pips a zone draws: the number is told by the sheet, the drawing only suggests it.
const MOST_PIPS: usize = 4;
/// The icons a Dock without Modules suggests.
const EMPTY_DOCK_ICONS: usize = 5;

/// A rectangle of the drawing, in px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A Status bar or a Dock of the sketch, placed: its own rectangle and one rectangle for each
/// Module pip, in the order of the zones.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Strip {
    pub kind: ObjectKind,
    pub edge: Edge,
    pub rect: Rect,
    pub pips: Vec<Rect>,
}

fn edge_slot(edge: Edge) -> usize {
    match edge {
        Edge::Top => 0,
        Edge::Bottom => 1,
        Edge::Left => 2,
        Edge::Right => 3,
    }
}

/// The rectangle at `along` / `across` of a drawing `size` for an object resting against `edge`:
/// along the edge, then away from it.
fn rect_at(edge: Edge, size: (f32, f32), along: (f32, f32), across: (f32, f32)) -> Rect {
    let (width, height) = size;
    let ((along, along_len), (across, across_len)) = (along, across);
    match edge {
        Edge::Top => Rect {
            x: along,
            y: across,
            w: along_len,
            h: across_len,
        },
        Edge::Bottom => Rect {
            x: along,
            y: height - across - across_len,
            w: along_len,
            h: across_len,
        },
        Edge::Left => Rect {
            x: across,
            y: along,
            w: across_len,
            h: along_len,
        },
        Edge::Right => Rect {
            x: width - across - across_len,
            y: along,
            w: across_len,
            h: along_len,
        },
    }
}

/// The objects of one screen placed in a `width` × `height` drawing, and the free area they leave.
/// Objects on the same edge stack inward in the order of the configuration.
pub(crate) fn setup_strips(screen: &ScreenSketch, width: f32, height: f32) -> (Vec<Strip>, Rect) {
    let mut used = [0f32; 4];
    let strips = screen
        .objects
        .iter()
        .map(|object| place_object(object, (width, height), &mut used))
        .collect();
    let (left, right) = (used[edge_slot(Edge::Left)], used[edge_slot(Edge::Right)]);
    let (top, bottom) = (used[edge_slot(Edge::Top)], used[edge_slot(Edge::Bottom)]);
    let free = Rect {
        x: left,
        y: top,
        w: (width - left - right).max(0.),
        h: (height - top - bottom).max(0.),
    };
    (strips, free)
}

fn place_object(object: &ObjectSketch, size: (f32, f32), used: &mut [f32; 4]) -> Strip {
    let (width, height) = size;
    let slot = edge_slot(object.edge);
    let length = if object.edge.is_vertical() {
        height
    } else {
        width
    };
    let counts = object.modules.map(|count| count.min(MOST_PIPS));
    match object.kind {
        ObjectKind::StatusBar => {
            let thickness = (height * SETUP_BAR).max(5.);
            let rect = rect_at(object.edge, size, (0., length), (used[slot], thickness));
            let pip = thickness * 1.1;
            let step = pip * 1.3;
            let breadth = |count: usize| {
                if count == 0 {
                    0.
                } else {
                    count as f32 * step - (step - pip)
                }
            };
            let starts = [
                length * 0.05,
                (length - breadth(counts[1])) / 2.,
                length * 0.95 - breadth(counts[2]),
            ];
            let mut pips = Vec::new();
            for (zone, count) in counts.into_iter().enumerate() {
                for index in 0..count {
                    pips.push(rect_at(
                        object.edge,
                        size,
                        (starts[zone] + index as f32 * step, pip),
                        (used[slot] + thickness * 0.22, thickness * 0.56),
                    ));
                }
            }
            used[slot] += thickness;
            Strip {
                kind: object.kind,
                edge: object.edge,
                rect,
                pips,
            }
        }
        ObjectKind::Dock => {
            let thickness = (height * SETUP_DOCK).max(9.);
            let margin = thickness * 0.18;
            let icon = thickness * 0.6;
            let step = icon * 1.35;
            let mut groups: Vec<usize> = counts.into_iter().filter(|count| *count > 0).collect();
            if groups.is_empty() {
                groups.push(EMPTY_DOCK_ICONS);
            }
            let icons: usize = groups.iter().sum();
            let gap = step * 0.8;
            let padding = thickness * 0.3;
            let content = icons as f32 * step - (step - icon)
                + (groups.len() - 1) as f32 * gap
                + 2. * padding;
            let dock_length = content.min(length * 0.92);
            let origin = (length - dock_length) / 2.;
            let across = used[slot] + margin;
            let rect = rect_at(
                object.edge,
                size,
                (origin, dock_length),
                (across, thickness),
            );
            let mut pips = Vec::new();
            let mut cursor = origin + padding;
            for (position, count) in groups.into_iter().enumerate() {
                if position > 0 {
                    cursor += gap;
                }
                for _ in 0..count {
                    pips.push(rect_at(
                        object.edge,
                        size,
                        (cursor, icon),
                        (across + (thickness - icon) / 2., icon),
                    ));
                    cursor += step;
                }
                cursor -= step - icon;
            }
            used[slot] += thickness + 2. * margin;
            Strip {
                kind: object.kind,
                edge: object.edge,
                rect,
                pips,
            }
        }
    }
}

/// « +1 screen », « +2 screens »: the screens the drawing does not show.
pub(crate) fn more_screens_text(sketch: &LayoutSketch) -> Option<String> {
    match sketch.screens.len().saturating_sub(1) {
        0 => None,
        1 => Some("+1 screen".to_owned()),
        count => Some(format!("+{count} screens")),
    }
}

fn positioned(rect: Rect) -> Div {
    div()
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(rect.w))
        .h(px(rect.h))
}

/// The drawing of a Setup, `width` × `height` px: the plane of its Theme, and its layout, the
/// primary screen's, with each Status bar and Dock at its edge and a pip for each of their Modules.
/// A Setup that carries no layout (it changes the look only) shows its Theme as a Theme does; one
/// that has not been read yet is an empty frame.
pub fn setup_mini(
    t: &Tokens,
    look: Option<&ThemePreview>,
    sketch: Option<&LayoutSketch>,
    width: f32,
    height: f32,
) -> AnyElement {
    let radius = px(preview_radius(t, width.min(height)));
    let frame = div()
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .overflow_hidden()
        .rounded(radius);
    let Some(look) = look else {
        return frame
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_dashed()
            .border_color(t.colors.border)
            .child(
                icon(Icon::Layers, px((height * 0.3).clamp(14., 28.)))
                    .text_color(t.colors.text_faint),
            )
            .into_any_element();
    };
    let plane = linear_gradient(
        165.,
        linear_color_stop(hsla(look.bg), 0.),
        linear_color_stop(hsla(look.surface), 1.),
    );
    let rim = div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .rounded(radius)
        .border_1()
        .border_color(alpha_hsla(gpui::white(), FRAME_RIM));
    let placed = sketch.and_then(|sketch| sketch.screens.first().map(|screen| (sketch, screen)));
    let Some((sketch, screen)) = placed else {
        // The look alone: the Theme's miniature, centered on its plane.
        return frame
            .bg(plane)
            .flex()
            .items_center()
            .justify_center()
            .child(theme_mini(t, look, None, height.min(width), false))
            .child(rim)
            .into_any_element();
    };

    let (strips, free) = setup_strips(screen, width, height);
    // The neutral third-party window, in the free area: someone else's app, the same for every Setup.
    let window = positioned(Rect {
        x: free.x + free.w * 0.2,
        y: free.y + free.h * 0.18,
        w: free.w * 0.5,
        h: free.h * 0.55,
    })
    .rounded(px(2.5))
    .overflow_hidden()
    .bg(hsla(WINDOW))
    .child(div().h(px((free.h * 0.1).max(2.))).bg(hsla(WINDOW_BAND)));
    let mut drawing = frame.bg(plane).child(window);
    let bar = &look.bar;
    let dock = &look.dock;
    for strip in &strips {
        match strip.kind {
            ObjectKind::StatusBar => {
                drawing = drawing.child(positioned(strip.rect).bg(tinted(bar.color, bar.opacity)));
                for pip in &strip.pips {
                    let pip = positioned(*pip);
                    drawing = drawing.child(if bar.chips {
                        pip.rounded(px(1.5)).bg(hsla(bar.chip_color))
                    } else {
                        // Without chips a Module is a dash of text.
                        pip.rounded(px(1.)).bg(tinted(look.text, 0.7))
                    });
                }
            }
            ObjectKind::Dock => {
                let round = (dock.radius * 0.25).min(strip.rect.h.min(strip.rect.w) / 2.);
                drawing = drawing.child(
                    positioned(strip.rect)
                        .rounded(px(round))
                        .bg(tinted(dock.color, dock.opacity))
                        .border_1()
                        .border_color(if dock.border_width > 0. {
                            tinted(dock.border_color, dock.border_opacity)
                        } else {
                            alpha_hsla(gpui::white(), FRAME_RIM)
                        }),
                );
                for (index, pip) in strip.pips.iter().enumerate() {
                    let color = filter_color(
                        APPS[index % APPS.len()],
                        dock.saturation * 0.8 / 100.,
                        dock.brightness / 100.,
                    );
                    drawing =
                        drawing.child(positioned(*pip).rounded(px(pip.w * 0.24)).bg(hsla(color)));
                }
            }
        }
    }
    // The Theme's accent, a dot on the window: two Setups of the same layout still differ by it.
    let dot = (height * 0.05).max(3.);
    drawing = drawing.child(
        positioned(Rect {
            x: free.x + free.w * 0.2 + free.w * 0.5 - 2. * dot,
            y: free.y + free.h * 0.18 + free.h * 0.55 * 0.5,
            w: dot,
            h: dot,
        })
        .rounded_full()
        .bg(hsla(look.primary)),
    );
    if let Some(text) = more_screens_text(sketch) {
        drawing = drawing.child(
            div()
                .absolute()
                .right(px(width - free.x - free.w + 4.))
                .bottom(px(height - free.y - free.h + 4.))
                .px(px(5.))
                .h(px(14.))
                .flex()
                .items_center()
                .rounded(px(t.radii.pill))
                .bg(alpha_hsla(gpui::black(), 0.55))
                .text_size(px(t.typography.micro))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui::white())
                .child(text),
        );
    }
    drawing.child(rim).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_filter_follows_the_css_matrix() {
        // Identity.
        assert_eq!(filter_color(0x5b8def, 1., 1.), 0x5b8def);
        // No saturation: a gray of the same luminance weights.
        let gray = filter_color(0xff0000, 0., 1.);
        let (r, g, b) = (gray >> 16, (gray >> 8) & 0xff, gray & 0xff);
        assert!(r == g && g == b, "{gray:06x}");
        // Brightness scales and clamps.
        assert_eq!(filter_color(0x808080, 1., 2.), 0xffffff);
        assert_eq!(filter_color(0x808080, 1., 0.), 0x000000);
    }

    fn object(kind: ObjectKind, edge: Edge, modules: [usize; 3]) -> ObjectSketch {
        ObjectSketch {
            kind,
            name: "x".to_owned(),
            edge,
            modules,
        }
    }

    fn screen(objects: Vec<ObjectSketch>) -> ScreenSketch {
        ScreenSketch {
            role: loof_ipc::setup::ScreenRole::Primary,
            index: None,
            objects,
        }
    }

    #[test]
    fn a_bar_spans_its_edge_and_has_a_pip_for_each_module_up_to_four_a_zone() {
        let bar = object(ObjectKind::StatusBar, Edge::Top, [2, 1, 9]);
        let (strips, free) = setup_strips(&screen(vec![bar]), 160., 100.);
        let strip = &strips[0];
        assert_eq!((strip.rect.x, strip.rect.y, strip.rect.w), (0., 0., 160.));
        assert!(strip.rect.h >= 5.);
        // 2 + 1 + the 4 a zone draws at most.
        assert_eq!(strip.pips.len(), 7);
        for pip in &strip.pips {
            assert!(pip.y >= strip.rect.y && pip.y + pip.h <= strip.rect.y + strip.rect.h);
            assert!(pip.x >= 0. && pip.x + pip.w <= 160.);
        }
        // Start pips lie before the center ones, which lie before the end ones.
        assert!(strip.pips[1].x < strip.pips[2].x && strip.pips[2].x < strip.pips[3].x);
        assert_eq!((free.y, free.h), (strip.rect.h, 100. - strip.rect.h));
    }

    #[test]
    fn a_dock_floats_at_its_edge_and_a_side_dock_is_the_transposed_drawing() {
        let bottom = object(ObjectKind::Dock, Edge::Bottom, [0, 3, 0]);
        let side = object(ObjectKind::Dock, Edge::Left, [0, 3, 0]);
        let (below, _) = setup_strips(&screen(vec![bottom]), 160., 160.);
        let (left, free) = setup_strips(&screen(vec![side]), 160., 160.);
        let (below, left) = (&below[0], &left[0]);
        assert_eq!(below.pips.len(), 3);
        // Centered along the edge, away from it by a margin.
        assert!((below.rect.x * 2. + below.rect.w - 160.).abs() < 0.01);
        assert!(below.rect.y + below.rect.h < 160.);
        // The same drawing, turned: x and y trade places on a square screen.
        assert!((left.rect.x - (160. - below.rect.y - below.rect.h)).abs() < 0.01);
        assert!((left.rect.y - below.rect.x).abs() < 0.01);
        assert!((left.rect.w - below.rect.h).abs() < 0.01);
        assert!(free.x > left.rect.w);
    }

    #[test]
    fn a_dock_without_modules_suggests_a_few_icons_and_objects_stack_inward() {
        let first = object(ObjectKind::StatusBar, Edge::Top, [0, 0, 0]);
        let second = object(ObjectKind::StatusBar, Edge::Top, [1, 0, 0]);
        let dock = object(ObjectKind::Dock, Edge::Bottom, [0, 0, 0]);
        let (strips, free) = setup_strips(&screen(vec![first, second, dock]), 160., 100.);
        assert_eq!(strips[2].pips.len(), EMPTY_DOCK_ICONS);
        assert!((strips[1].rect.y - (strips[0].rect.y + strips[0].rect.h)).abs() < 0.01);
        assert!(free.y > strips[1].rect.y);
        assert!(free.h < 100. - strips[0].rect.h - strips[1].rect.h);
    }

    #[test]
    fn the_screens_the_drawing_does_not_show_are_counted() {
        let one = LayoutSketch {
            screens: vec![screen(vec![])],
        };
        assert_eq!(more_screens_text(&one), None);
        let two = LayoutSketch {
            screens: vec![screen(vec![]), screen(vec![])],
        };
        assert_eq!(more_screens_text(&two).as_deref(), Some("+1 screen"));
        let three = LayoutSketch {
            screens: vec![screen(vec![]), screen(vec![]), screen(vec![])],
        };
        assert_eq!(more_screens_text(&three).as_deref(), Some("+2 screens"));
    }
}
