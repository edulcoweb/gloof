//! "Shape and type" page: radii, typography, shadows.

use crate::tokens::Tokens;
use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use super::Gallery;
use super::layout::section;

pub fn render(_gallery: &Gallery, t: &Tokens, _cx: &mut Context<Gallery>) -> AnyElement {
    let c = &t.colors;
    let mut radii = div().flex().gap(px(18.));
    for (name, value) in [
        ("sm", t.radii.sm),
        ("control", t.radii.control),
        ("md", t.radii.md),
        ("lg", t.radii.lg),
    ] {
        radii = radii.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .size(px(56.))
                        .border_1()
                        .border_color(c.primary_400)
                        .bg(c.raised)
                        .rounded(px(value)),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(c.text_muted)
                        .child(format!("{name} {value}px")),
                ),
        );
    }

    let mut type_scale = div().flex().flex_col().gap(px(4.));
    for (name, size) in [
        ("micro", t.typography.micro),
        ("caption", t.typography.caption),
        ("small", t.typography.small),
        ("body", t.typography.body),
        ("label", t.typography.label),
        ("base", t.typography.base),
        ("title", t.typography.title),
    ] {
        type_scale = type_scale.child(
            div()
                .flex()
                .items_baseline()
                .gap(px(12.))
                .child(
                    div()
                        .w(px(90.))
                        .text_size(px(10.))
                        .text_color(c.text_muted)
                        .child(format!("{name} {size}px")),
                )
                .child(
                    div()
                        .text_size(px(size))
                        .text_color(c.text_strong)
                        .child("Dock magnification and window previews"),
                ),
        );
    }
    type_scale = type_scale.child(
        div()
            .mt(px(4.))
            .font_family(t.typography.mono.clone())
            .text_size(px(t.typography.small))
            .text_color(c.text)
            .child("Mono — #b853ca 0.85 12px  (Cascadia Mono)"),
    );

    let shadow_box = |name: &str, shadow: gpui::BoxShadow| {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .w(px(120.))
                    .h(px(60.))
                    .rounded(px(t.radii.md))
                    .bg(c.overlay)
                    .border_1()
                    .border_color(c.border)
                    .shadow(vec![shadow]),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(c.text_muted)
                    .child(name.to_owned()),
            )
    };
    let shadows = div()
        .flex()
        .gap(px(34.))
        .pb(px(30.))
        .child(shadow_box("focus-ring", t.shadows.focus_ring.clone()))
        .child(shadow_box("danger-ring", t.shadows.danger_ring.clone()))
        .child(shadow_box("overlay", t.shadows.overlay.clone()));

    div()
        .child(section(
            t,
            "Radii",
            "--radius-sm / control / --radius / --radius-lg",
        ))
        .child(radii)
        .child(section(
            t,
            "Typography",
            "Segoe UI Variable Text, Cascadia Mono",
        ))
        .child(type_scale)
        .child(section(t, "Shadows", "ring and overlay"))
        .child(shadows)
        .into_any_element()
}
