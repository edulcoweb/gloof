//! "Tokens" page: the token set, as the kit provides it.

use crate::tokens::{Tokens, format_hex};
use gpui::{AnyElement, Context, Hsla, IntoElement, div, prelude::*, px};

use super::Gallery;
use super::layout::section;

fn swatch(t: &Tokens, name: &str, color: Hsla) -> AnyElement {
    let rgba = color.to_rgb();
    let text = if rgba.a < 0.995 {
        format!("{} @{:.0}%", format_hex(rgba), rgba.a * 100.)
    } else {
        format_hex(rgba)
    };
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .w(px(210.))
        .child(
            div()
                .flex_none()
                .size(px(22.))
                .rounded(px(5.))
                .border_1()
                .border_color(t.colors.border)
                .bg(color),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(t.colors.text)
                        .child(name.to_owned()),
                )
                .child(
                    div()
                        .text_size(px(9.))
                        .font_family(t.typography.mono.clone())
                        .text_color(t.colors.text_muted)
                        .child(text),
                ),
        )
        .into_any_element()
}

fn grid(items: Vec<AnyElement>) -> impl IntoElement {
    div().flex().flex_wrap().gap(px(10.)).children(items)
}

pub fn render(_gallery: &Gallery, t: &Tokens, _cx: &mut Context<Gallery>) -> AnyElement {
    let c = &t.colors;
    let surfaces = vec![
        swatch(t, "bg", c.bg),
        swatch(t, "surface", c.surface),
        swatch(t, "raised", c.raised),
        swatch(t, "overlay", c.overlay),
        swatch(t, "border-subtle", c.border_subtle),
        swatch(t, "border", c.border),
        swatch(t, "sidebar-bg", c.sidebar_bg),
        swatch(t, "card-bg", c.card_bg),
    ];
    let text = vec![
        swatch(t, "text-strong", c.text_strong),
        swatch(t, "text", c.text),
        swatch(t, "text-muted", c.text_muted),
        swatch(t, "text-faint = text-subtle*", c.text_faint),
    ];
    let primary = vec![
        swatch(t, "primary-200", c.primary_200),
        swatch(t, "primary-300", c.primary_300),
        swatch(t, "primary-400", c.primary_400),
        swatch(t, "primary-500", c.primary_500),
        swatch(t, "primary-600", c.primary_600),
        swatch(t, "primary-700", c.primary_700),
        swatch(t, "secondary-500*", c.secondary_500),
    ];
    let status = vec![
        swatch(t, "ok", c.ok),
        swatch(t, "warn", c.warn),
        swatch(t, "danger", c.danger),
        swatch(t, "info", c.info),
        swatch(t, "cost-restart", t.cost.restart),
        swatch(t, "cost-live", t.cost.live),
        swatch(t, "cost-instant", t.cost.instant),
    ];
    let control = vec![
        swatch(t, "control-bg-rest (= control-bg*)", c.control_bg_rest),
        swatch(t, "control-bg-hover", c.control_bg_hover),
        swatch(t, "control-bg-selected", c.control_bg_selected),
        swatch(t, "control-bg-pressed", c.control_bg_pressed),
        swatch(t, "control-border-rest", c.control_border_rest),
        swatch(t, "control-border-hover", c.control_border_hover),
        swatch(t, "control-border-selected", c.control_border_selected),
        swatch(t, "focus-ring", c.focus_ring),
    ];

    div()
        .child(section(
            t,
            "Surfaces and borders",
            "settings-theme.css :root, same block as the mockups",
        ))
        .child(grid(surfaces))
        .child(section(
            t,
            "Text",
            "* undefined in the CSS (--text-subtle): alias of text-faint",
        ))
        .child(grid(text))
        .child(section(
            t,
            "Primary ramp",
            "* --secondary-500 was never defined: derived from info",
        ))
        .child(grid(primary))
        .child(section(
            t,
            "Status and cost",
            "cost marks name existing hues",
        ))
        .child(grid(status))
        .child(section(
            t,
            "Control contract",
            "--control-* derived from the palette (color-mix)",
        ))
        .child(grid(control))
        .into_any_element()
}
