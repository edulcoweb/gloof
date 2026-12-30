//! Page « Scroll area ».

use crate::scroll_area::ScrollArea;
use crate::tokens::Tokens;
use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use super::Gallery;
use super::layout::section;

fn rows(t: &Tokens, count: usize) -> Vec<AnyElement> {
    (0..count)
        .map(|index| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(px(34.))
                .px(px(12.))
                .border_b_1()
                .border_color(t.colors.border_subtle)
                .child(format!("Setting {index:02}"))
                .child(
                    div()
                        .font_family(t.typography.mono.clone())
                        .text_size(px(11.))
                        .text_color(t.colors.text_muted)
                        .child(format!("{}", index * 7 % 100)),
                )
                .into_any_element()
        })
        .collect()
}

pub fn render(_gallery: &Gallery, t: &Tokens, _cx: &mut Context<Gallery>) -> AnyElement {
    div()
        .child(section(
            t,
            "Scroll area",
            "wheel or touchpad · drag the thumb · focus then arrows, PageUp/Down, Home/End",
        ))
        .child(
            div()
                .flex()
                .gap(px(24.))
                .child(
                    ScrollArea::new("scroll-long")
                        .w(px(420.))
                        .h(px(360.))
                        .border_1()
                        .border_color(t.colors.border_subtle)
                        .rounded(px(t.radii.md))
                        .bg(t.colors.surface)
                        .children(rows(t, 40)),
                )
                .child(
                    ScrollArea::new("scroll-short")
                        .w(px(300.))
                        .h(px(360.))
                        .border_1()
                        .border_color(t.colors.border_subtle)
                        .rounded(px(t.radii.md))
                        .bg(t.colors.surface)
                        .children(rows(t, 6)),
                ),
        )
        .child(
            div()
                .mt(px(8.))
                .text_color(t.colors.text_muted)
                .child("Left: 40 rows (scrollbar). Right: 6 rows that fit (no scrollbar)."),
        )
        .into_any_element()
}
