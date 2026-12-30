//! Page « Color picker ».

use crate::color::ColorFormat;
use crate::color_picker::{ColorModel, ColorPicker, PaletteColor, PickerSlider, SliderTrack};
use crate::interaction::ControlState;
use crate::tokens::{Tokens, hex};
use gpui::{AnyElement, Context, IntoElement, Rgba, div, prelude::*, px};

use super::Gallery;
use super::layout::{eid, section, states_list};

/// The hues of Settings' palette, offered as swatches.
fn presets(t: &Tokens) -> Vec<Rgba> {
    let p = &t.palette;
    vec![
        p.primary_300,
        p.primary_500,
        p.primary_700,
        p.ok,
        p.warn,
        p.danger,
        p.info,
        hex(0xffffff),
    ]
}

/// The same named hues, filed by section as in Settings (the popup shows one title per
/// section and the name of the hovered swatch).
fn palette(t: &Tokens) -> Vec<PaletteColor> {
    let p = &t.palette;
    let section = |title: &'static str, colors: Vec<(&'static str, Rgba, &'static str)>| {
        colors
            .into_iter()
            .map(|(label, color, token)| {
                PaletteColor::new(label, color)
                    .referencing(token)
                    .section(title)
            })
            .collect::<Vec<_>>()
    };
    [
        section(
            "Primary",
            vec![
                ("Attention", p.primary_200, "--primary-200"),
                ("Motion", p.primary_300, "--primary-300"),
                ("Hover", p.primary_400, "--primary-400"),
                ("Primary", p.primary_500, "--primary-500"),
                ("Pressed", p.primary_600, "--primary-600"),
                ("Deep primary", p.primary_700, "--primary-700"),
            ],
        ),
        section(
            "Plane",
            vec![
                ("Bg", p.bg, "--bg"),
                ("Surface", p.surface, "--surface"),
                ("Raised", p.raised, "--raised"),
                ("Overlay", p.overlay, "--overlay"),
            ],
        ),
        section(
            "Text",
            vec![
                ("Muted text", p.text_muted, "--text-muted"),
                ("Body text", p.text, "--text"),
                ("Strong text", p.text_strong, "--text-strong"),
            ],
        ),
        section(
            "Border",
            vec![
                ("Subtle border", p.border_subtle, "--border-subtle"),
                ("Border", p.border, "--border"),
            ],
        ),
        section(
            "Feedback",
            vec![
                ("Success", p.ok, "--ok"),
                ("Warning", p.warn, "--warn"),
                ("Danger", p.danger, "--danger"),
                ("Information", p.info, "--info"),
            ],
        ),
    ]
    .concat()
}

pub fn render(gallery: &Gallery, t: &Tokens, cx: &mut Context<Gallery>) -> AnyElement {
    let entity = cx.entity();
    let states = states_list(t, 200., |state| {
        let picker = ColorPicker::new(eid("color", state.label()), hex(0xb853ca));
        match state {
            ControlState::Normal => picker,
            other => picker.preview(other),
        }
        .into_any_element()
    });
    // Values written: the original notation, the alpha in each.
    let values = div().flex().gap(px(24.)).children(
        [
            "#b853ca",
            "#b853ca80",
            "rgba(184, 83, 202, 0.5)",
            "oklch(65% 0.2 310 / 0.4)",
        ]
        .into_iter()
        .enumerate()
        .filter_map(|(index, text)| {
            ColorPicker::parse(("value", index), text)
                .ok()
                .map(|picker| picker.width(190.))
        }),
    );
    let live = div()
        .flex()
        .gap(px(24.))
        .child(
            ColorPicker::new("live-color", gallery.live.color)
                .presets(presets(t))
                .on_change(move |color, _, cx| {
                    entity.update(cx, |gallery, cx| {
                        gallery.live.color = color;
                        cx.notify();
                    })
                }),
        )
        // Popups open right away, drawn in the window above the rest: HSV with an alpha
        // and presets, OKLCH with a translucent `oklch()` value and the Theme palette,
        // an invalid input.
        .child(
            div().w(px(250.)).child(
                ColorPicker::parse("open-color", "#47c78a80")
                    .unwrap_or_else(|_| ColorPicker::new("open-color", hex(0x47c78a)))
                    .presets(presets(t))
                    .initially_open(true),
            ),
        )
        .child(
            div().w(px(250.)).child(
                ColorPicker::parse("open-oklch", "oklch(65% 0.2 310 / 0.4)")
                    .unwrap_or_else(|_| ColorPicker::new("open-oklch", hex(0xb853ca)))
                    .model(ColorModel::Oklch)
                    .palette(palette(t))
                    .reference(Some("--primary-500".into()))
                    .initially_open(true),
            ),
        )
        .child(
            div().w(px(250.)).child(
                ColorPicker::new("open-invalid", hex(0xb853ca))
                    .format(ColorFormat::Hex)
                    .demo_code("rgba(300, 0, 0, 1)")
                    .initially_open(true),
            ),
        );
    div()
        .child(section(t, "Color picker", "trigger states"))
        .child(states)
        .child(section(
            t,
            "Written values",
            "hex with alpha, rgba() and oklch() keep their own notation",
        ))
        .child(values)
        .child(section(
            t,
            "Live and open popups",
            "alpha slider on a checkerboard; HSV or OKLCH plane; typed code with a validation message",
        ))
        .child(live)
        .child(section(
            t,
            "Theme colour list",
            "two columns: the named Theme colours with search, the custom colour editor, OK and Cancel; the popup follows its content",
        ))
        // Open right away, on a Theme color; the popup's room is reserved under the trigger.
        .child(
            div().w(px(270.)).h(px(420.)).child(
                ColorPicker::new("open-theme-list", hex(0xbe61ce))
                    .width(270.)
                    .theme_colors(palette(t))
                    .reference(Some("--primary-400".into()))
                    .initially_open(true),
            ),
        )
        .child(section(
            t,
            "Sliders in place of the alpha",
            "the veil of Acrylic and Thin: no alpha, a Strength the swatches show and a Depth, chosen with the colour and written at OK",
        ))
        .child(
            div().w(px(270.)).h(px(500.)).child(
                ColorPicker::new("open-veil", hex(0x58506e))
                    .width(270.)
                    .alpha(false)
                    .theme_colors(palette(t))
                    .sliders([
                        PickerSlider::new("Strength", 0.35),
                        PickerSlider::new("Depth", 0.25).track(SliderTrack::Depth),
                    ])
                    .label("Default · 35 % · 25 %")
                    .initially_open(true),
            ),
        )
        .into_any_element()
}
